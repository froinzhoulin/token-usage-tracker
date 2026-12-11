//! 反向代理网关 SQLite 数据访问层（渠道 / 路由 / 虚拟 Key / 实时日志 / 网关设置）。

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::crypto;

// ---------------------------------------------------------------------------
// 网关全局配置
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayConfig {
    pub enabled: bool,
    pub port: u16,
    /// `127.0.0.1` 或 `0.0.0.0`
    pub bind_addr: String,
    pub capture_payload: bool,
    pub log_retention_days: i64,
    pub log_max_rows: i64,
    pub global_rpm: i64,
    /// `warn` | `block`
    pub budget_action: String,
    pub collector_upstream: String,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            port: 8765,
            bind_addr: "127.0.0.1".into(),
            capture_payload: false,
            log_retention_days: 7,
            log_max_rows: 5000,
            global_rpm: 0,
            budget_action: "warn".into(),
            collector_upstream: "https://api.deepseek.com".into(),
        }
    }
}

fn read_kv(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM kv_settings WHERE key = ?1",
        params![key],
        |r| r.get::<_, String>(0),
    )
    .ok()
}

fn write_kv(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT INTO kv_settings(key, value) VALUES(?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn load_config(conn: &Connection) -> GatewayConfig {
    let mut cfg = GatewayConfig::default();
    if let Some(v) = read_kv(conn, "gateway_enabled") {
        cfg.enabled = v != "0" && v.to_ascii_lowercase() != "false";
    }
    if let Some(v) = read_kv(conn, "collector_port").and_then(|s| s.parse::<u16>().ok()) {
        if v > 0 {
            cfg.port = v;
        }
    }
    if let Some(v) = read_kv(conn, "gateway_bind_addr") {
        let t = v.trim();
        if t == "0.0.0.0" || t == "127.0.0.1" {
            cfg.bind_addr = t.to_string();
        }
    }
    if let Some(v) = read_kv(conn, "gateway_capture_payload") {
        cfg.capture_payload = v == "1" || v.to_ascii_lowercase() == "true";
    }
    if let Some(v) = read_kv(conn, "gateway_log_retention_days").and_then(|s| s.parse::<i64>().ok()) {
        cfg.log_retention_days = v.clamp(1, 365);
    }
    if let Some(v) = read_kv(conn, "gateway_log_max_rows").and_then(|s| s.parse::<i64>().ok()) {
        cfg.log_max_rows = v.clamp(100, 100_000);
    }
    if let Some(v) = read_kv(conn, "gateway_global_rpm").and_then(|s| s.parse::<i64>().ok()) {
        cfg.global_rpm = v.max(0);
    }
    if let Some(v) = read_kv(conn, "gateway_budget_action") {
        if v == "block" || v == "warn" {
            cfg.budget_action = v;
        }
    }
    if let Some(v) = read_kv(conn, "collector_upstream") {
        if !v.trim().is_empty() {
            cfg.collector_upstream = v.trim().to_string();
        }
    }
    cfg
}

pub fn save_config(conn: &Connection, cfg: &GatewayConfig) -> Result<(), String> {
    let bind = if cfg.bind_addr.trim() == "0.0.0.0" {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    };
    let action = if cfg.budget_action == "block" {
        "block"
    } else {
        "warn"
    };
    write_kv(conn, "gateway_enabled", if cfg.enabled { "1" } else { "0" })?;
    write_kv(conn, "collector_port", &cfg.port.to_string())?;
    write_kv(conn, "gateway_bind_addr", bind)?;
    write_kv(
        conn,
        "gateway_capture_payload",
        if cfg.capture_payload { "1" } else { "0" },
    )?;
    write_kv(
        conn,
        "gateway_log_retention_days",
        &cfg.log_retention_days.clamp(1, 365).to_string(),
    )?;
    write_kv(
        conn,
        "gateway_log_max_rows",
        &cfg.log_max_rows.clamp(100, 100_000).to_string(),
    )?;
    write_kv(conn, "gateway_global_rpm", &cfg.global_rpm.max(0).to_string())?;
    write_kv(conn, "gateway_budget_action", action)?;
    if !cfg.collector_upstream.trim().is_empty() {
        write_kv(conn, "collector_upstream", cfg.collector_upstream.trim())?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 上游渠道 (proxy_channel)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyChannel {
    pub id: i64,
    pub name: String,
    pub slug: String,
    /// `openai` | `anthropic` | `gemini`
    pub protocol: String,
    pub base_url: String,
    /// 是否有已托管的加密 API Key（绝不向前端返回密文或明文）
    pub has_api_key: bool,
    pub key_hint: Option<String>,
    pub provider_code: Option<String>,
    pub priority: i64,
    pub weight: i64,
    pub enabled: bool,
    pub timeout_secs: i64,
    pub extra_headers_json: Option<String>,
    pub models: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 内部转发使用（包含加密字段）
#[derive(Debug, Clone)]
pub struct ProxyChannelSecret {
    pub channel: ProxyChannel,
    pub api_key_enc: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProxyChannelInput {
    pub id: Option<i64>,
    pub name: String,
    pub slug: String,
    pub protocol: String,
    pub base_url: String,
    /// None = 更新时保持原 Key 不变；Some("") = 清空（改为透传模式）；Some(key) = 加密保存新 Key
    pub api_key: Option<String>,
    pub provider_code: Option<String>,
    pub priority: Option<i64>,
    pub weight: Option<i64>,
    pub enabled: Option<bool>,
    pub timeout_secs: Option<i64>,
    pub extra_headers_json: Option<String>,
    pub models: Option<Vec<String>>,
}

fn normalize_protocol(p: &str) -> Result<String, String> {
    match p.trim().to_ascii_lowercase().as_str() {
        "openai" => Ok("openai".into()),
        "anthropic" => Ok("anthropic".into()),
        "gemini" => Ok("gemini".into()),
        other => Err(format!("不支持的协议类型: {other}（仅支持 openai / anthropic / gemini）")),
    }
}

fn normalize_slug(slug: &str) -> Result<String, String> {
    let s = slug.trim().trim_matches('/').to_ascii_lowercase();
    if s.is_empty() {
        return Err("渠道 slug 不能为空".into());
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("渠道 slug 仅允许字母、数字、连字符和下划线".into());
    }
    Ok(s)
}

fn parse_models(json: Option<String>) -> Vec<String> {
    json.and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default()
}

/// 将多 Key 文本（支持换行或逗号分隔）切分并去重；加密存为 `\n` 拼接文本以兼容单 Key
fn normalize_key_pool(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split(|c| c == '\n' || c == '\r' || c == ',') {
        let s = part.trim();
        if !s.is_empty() && !out.iter().any(|x| x == s) {
            out.push(s.to_string());
        }
    }
    out
}

fn encrypt_key_pool(raw: &str) -> Result<(Option<String>, Option<String>), String> {
    let keys = normalize_key_pool(raw);
    if keys.is_empty() {
        return Ok((None, None));
    }
    let joined = keys.join("\n");
    let enc = crypto::encrypt_secret(&joined)?;
    let hint = if keys.len() == 1 {
        crypto::mask_secret(&keys[0])
    } else {
        format!("{}把Key · {} 等", keys.len(), crypto::mask_secret(&keys[0]))
    };
    Ok((Some(enc), Some(hint)))
}

/// 解密渠道密钥池（兼容单把 Key 与多把 `\n` 分隔的 Key Pool）
pub fn decrypt_key_pool(enc: &str) -> Result<Vec<String>, String> {
    let plain = crypto::decrypt_secret(enc)?;
    Ok(normalize_key_pool(&plain))
}

pub fn list_channels_with_secrets(conn: &Connection) -> Result<Vec<ProxyChannelSecret>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, name, slug, protocol, base_url, api_key_enc, key_hint, provider_code,
                    priority, weight, enabled, timeout_secs, extra_headers_json, models_json,
                    created_at, updated_at
             FROM proxy_channel
             ORDER BY priority ASC, id ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            let enc: Option<String> = r.get(5)?;
            let ch = ProxyChannel {
                id: r.get(0)?,
                name: r.get(1)?,
                slug: r.get(2)?,
                protocol: r.get(3)?,
                base_url: r.get(4)?,
                has_api_key: enc.as_deref().map(|s| !s.is_empty()).unwrap_or(false),
                key_hint: r.get(6)?,
                provider_code: r.get(7)?,
                priority: r.get(8)?,
                weight: r.get(9)?,
                enabled: r.get::<_, i64>(10)? != 0,
                timeout_secs: r.get(11)?,
                extra_headers_json: r.get(12)?,
                models: parse_models(r.get(13)?),
                created_at: r.get(14)?,
                updated_at: r.get(15)?,
            };
            Ok(ProxyChannelSecret {
                channel: ch,
                api_key_enc: enc,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

pub fn list_channels(conn: &Connection) -> Result<Vec<ProxyChannel>, String> {
    Ok(list_channels_with_secrets(conn)?
        .into_iter()
        .map(|s| s.channel)
        .collect())
}

pub fn get_channel_secret_by_id(
    conn: &Connection,
    id: i64,
) -> Result<Option<ProxyChannelSecret>, String> {
    Ok(list_channels_with_secrets(conn)?
        .into_iter()
        .find(|c| c.channel.id == id))
}

pub fn upsert_channel(conn: &Connection, input: ProxyChannelInput) -> Result<ProxyChannel, String> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err("渠道名称不能为空".into());
    }
    let slug = normalize_slug(&input.slug)?;
    let protocol = normalize_protocol(&input.protocol)?;
    let base_url = input.base_url.trim().trim_end_matches('/').to_string();
    if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
        return Err("Base URL 必须以 http:// 或 https:// 开头".into());
    }
    let provider_code = input
        .provider_code
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let priority = input.priority.unwrap_or(100);
    let weight = input.weight.unwrap_or(1).max(1);
    let enabled = if input.enabled.unwrap_or(true) { 1 } else { 0 };
    let timeout_secs = input.timeout_secs.unwrap_or(120).clamp(5, 600);
    let models_json_input = input
        .models
        .map(|m| serde_json::to_string(&m).unwrap_or_else(|_| "[]".into()));

    let id = if let Some(id) = input.id {
        // 更新
        let (enc_opt, hint_opt, existing_models): (Option<String>, Option<String>, Option<String>) =
            match input.api_key {
                None => {
                    // 保持原密文不变
                    conn.query_row(
                        "SELECT api_key_enc, key_hint, models_json FROM proxy_channel WHERE id = ?1",
                        params![id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .map_err(|e| format!("渠道不存在: {e}"))?
                }
                Some(ref k) if k.trim().is_empty() => {
                    let old_models: Option<String> = conn
                        .query_row(
                            "SELECT models_json FROM proxy_channel WHERE id = ?1",
                            params![id],
                            |r| r.get(0),
                        )
                        .map_err(|e| format!("渠道不存在: {e}"))?;
                    (None, None, old_models)
                }
                Some(ref k) => {
                    let old_models: Option<String> = conn
                        .query_row(
                            "SELECT models_json FROM proxy_channel WHERE id = ?1",
                            params![id],
                            |r| r.get(0),
                        )
                        .map_err(|e| format!("渠道不存在: {e}"))?;
                    let (e, h) = encrypt_key_pool(k)?;
                    (e, h, old_models)
                }
            };
        let models_json = models_json_input.or(existing_models);
        conn.execute(
            "UPDATE proxy_channel
             SET name=?1, slug=?2, protocol=?3, base_url=?4, api_key_enc=?5, key_hint=?6,
                 provider_code=?7, priority=?8, weight=?9, enabled=?10, timeout_secs=?11,
                 extra_headers_json=?12, models_json=?13, updated_at=datetime('now')
             WHERE id=?14",
            params![
                name,
                slug,
                protocol,
                base_url,
                enc_opt,
                hint_opt,
                provider_code,
                priority,
                weight,
                enabled,
                timeout_secs,
                input.extra_headers_json,
                models_json,
                id
            ],
        )
        .map_err(|e| format!("更新渠道失败: {e}"))?;
        id
    } else {
        // 新建
        let (enc_opt, hint_opt) = match input.api_key {
            Some(ref k) if !k.trim().is_empty() => encrypt_key_pool(k)?,
            _ => (None, None),
        };
        conn.execute(
            "INSERT INTO proxy_channel(
                name, slug, protocol, base_url, api_key_enc, key_hint, provider_code,
                priority, weight, enabled, timeout_secs, extra_headers_json, models_json
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                name,
                slug,
                protocol,
                base_url,
                enc_opt,
                hint_opt,
                provider_code,
                priority,
                weight,
                enabled,
                timeout_secs,
                input.extra_headers_json,
                models_json_input
            ],
        )
        .map_err(|e| format!("创建渠道失败（检查 slug 是否重复）: {e}"))?;
        conn.last_insert_rowid()
    };

    get_channel_secret_by_id(conn, id)?
        .map(|s| s.channel)
        .ok_or_else(|| "渠道保存后未找到".into())
}

pub fn update_channel_models(conn: &Connection, id: i64, models: &[String]) -> Result<(), String> {
    let json = serde_json::to_string(models).unwrap_or_else(|_| "[]".into());
    conn.execute(
        "UPDATE proxy_channel SET models_json = ?1, updated_at = datetime('now') WHERE id = ?2",
        params![json, id],
    )
    .map_err(|e| format!("更新渠道模型列表失败: {e}"))?;
    Ok(())
}

pub fn delete_channel(conn: &Connection, id: i64) -> Result<(), String> {
    conn.execute("DELETE FROM proxy_channel WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 路由规则 (proxy_route)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyRoute {
    pub id: i64,
    pub name: String,
    /// `prefix` | `model_exact` | `model_glob`
    pub match_type: String,
    pub match_pattern: String,
    pub target_channel_id: i64,
    pub fallback_channel_ids: Vec<i64>,
    pub rewrite_model: Option<String>,
    pub priority: i64,
    pub enabled: bool,
    /// `failover` | `weighted`
    #[serde(default = "default_lb_strategy")]
    pub lb_strategy: String,
    pub created_at: String,
    pub updated_at: String,
}

fn default_lb_strategy() -> String {
    "failover".to_string()
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProxyRouteInput {
    pub id: Option<i64>,
    pub name: String,
    pub match_type: String,
    pub match_pattern: String,
    pub target_channel_id: i64,
    pub fallback_channel_ids: Option<Vec<i64>>,
    pub rewrite_model: Option<String>,
    pub priority: Option<i64>,
    pub enabled: Option<bool>,
    pub lb_strategy: Option<String>,
}

pub fn list_routes(conn: &Connection) -> Result<Vec<ProxyRoute>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, name, match_type, match_pattern, target_channel_id,
                    fallback_channel_ids_json, rewrite_model, priority, enabled,
                    created_at, updated_at, lb_strategy
             FROM proxy_route
             ORDER BY priority ASC, id ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            let fb_json: Option<String> = r.get(5)?;
            let fallback_channel_ids = fb_json
                .and_then(|s| serde_json::from_str::<Vec<i64>>(&s).ok())
                .unwrap_or_default();
            let lb: String = r
                .get::<_, Option<String>>(11)
                .unwrap_or(None)
                .filter(|s| s == "weighted" || s == "failover")
                .unwrap_or_else(default_lb_strategy);
            Ok(ProxyRoute {
                id: r.get(0)?,
                name: r.get(1)?,
                match_type: r.get(2)?,
                match_pattern: r.get(3)?,
                target_channel_id: r.get(4)?,
                fallback_channel_ids,
                rewrite_model: r.get(6)?,
                priority: r.get(7)?,
                enabled: r.get::<_, i64>(8)? != 0,
                lb_strategy: lb,
                created_at: r.get(9)?,
                updated_at: r.get(10)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

pub fn upsert_route(conn: &Connection, input: ProxyRouteInput) -> Result<ProxyRoute, String> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err("路由名称不能为空".into());
    }
    let match_type = match input.match_type.trim() {
        "prefix" | "model_exact" | "model_glob" => input.match_type.trim().to_string(),
        other => return Err(format!("不支持的匹配类型: {other}")),
    };
    let match_pattern = input.match_pattern.trim().to_string();
    if match_pattern.is_empty() {
        return Err("匹配表达式不能为空".into());
    }
    let fb_json = serde_json::to_string(&input.fallback_channel_ids.unwrap_or_default())
        .unwrap_or_else(|_| "[]".into());
    let rewrite = input
        .rewrite_model
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let priority = input.priority.unwrap_or(100);
    let enabled = if input.enabled.unwrap_or(true) { 1 } else { 0 };
    let lb_strategy = match input.lb_strategy.as_deref() {
        Some("weighted") => "weighted",
        _ => "failover",
    };

    let id = if let Some(id) = input.id {
        conn.execute(
            "UPDATE proxy_route
             SET name=?1, match_type=?2, match_pattern=?3, target_channel_id=?4,
                 fallback_channel_ids_json=?5, rewrite_model=?6, priority=?7, enabled=?8,
                 lb_strategy=?9, updated_at=datetime('now')
             WHERE id=?10",
            params![
                name,
                match_type,
                match_pattern,
                input.target_channel_id,
                fb_json,
                rewrite,
                priority,
                enabled,
                lb_strategy,
                id
            ],
        )
        .map_err(|e| format!("更新路由失败: {e}"))?;
        id
    } else {
        conn.execute(
            "INSERT INTO proxy_route(
                name, match_type, match_pattern, target_channel_id,
                fallback_channel_ids_json, rewrite_model, priority, enabled, lb_strategy
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                name,
                match_type,
                match_pattern,
                input.target_channel_id,
                fb_json,
                rewrite,
                priority,
                enabled,
                lb_strategy
            ],
        )
        .map_err(|e| format!("创建路由失败: {e}"))?;
        conn.last_insert_rowid()
    };

    list_routes(conn)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| "路由保存后未找到".into())
}

pub fn delete_route(conn: &Connection, id: i64) -> Result<(), String> {
    conn.execute("DELETE FROM proxy_route WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 虚拟 Key (proxy_virtual_key)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyVirtualKey {
    pub id: i64,
    pub name: String,
    pub key_prefix: String,
    pub source_tag: String,
    pub project: Option<String>,
    pub enabled: bool,
    pub rpm_limit: Option<i64>,
    pub daily_budget_usd: Option<f64>,
    pub monthly_budget_usd: Option<f64>,
    pub budget_action: String,
    #[serde(default)]
    pub allowed_models: Vec<String>,
    #[serde(default)]
    pub allowed_channel_ids: Vec<i64>,
    pub created_at: String,
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProxyVirtualKeyInput {
    pub id: Option<i64>,
    pub name: String,
    pub source_tag: Option<String>,
    pub project: Option<String>,
    pub enabled: Option<bool>,
    pub rpm_limit: Option<i64>,
    pub daily_budget_usd: Option<f64>,
    pub monthly_budget_usd: Option<f64>,
    pub budget_action: Option<String>,
    pub allowed_models: Option<Vec<String>>,
    pub allowed_channel_ids: Option<Vec<i64>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CreatedVirtualKey {
    pub key: ProxyVirtualKey,
    /// 仅在首次创建时返回一次明文，后续不再可见
    pub plain_key: String,
}

fn row_to_vkey(r: &rusqlite::Row) -> rusqlite::Result<ProxyVirtualKey> {
    let allowed_raw: Option<String> = r.get(12).unwrap_or(None);
    let allowed_models: Vec<String> = allowed_raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let allowed_ch_raw: Option<String> = r.get(13).unwrap_or(None);
    let allowed_channel_ids: Vec<i64> = allowed_ch_raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    Ok(ProxyVirtualKey {
        id: r.get(0)?,
        name: r.get(1)?,
        key_prefix: r.get(2)?,
        source_tag: r.get(3)?,
        project: r.get(4)?,
        enabled: r.get::<_, i64>(5)? != 0,
        rpm_limit: r.get(6)?,
        daily_budget_usd: r.get(7)?,
        monthly_budget_usd: r.get(8)?,
        budget_action: r.get(9)?,
        allowed_models,
        allowed_channel_ids,
        created_at: r.get(10)?,
        last_used_at: r.get(11)?,
    })
}

pub fn list_virtual_keys(conn: &Connection) -> Result<Vec<ProxyVirtualKey>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, name, key_prefix, source_tag, project, enabled,
                    rpm_limit, daily_budget_usd, monthly_budget_usd, budget_action,
                    created_at, last_used_at, allowed_models_json, allowed_channel_ids_json
             FROM proxy_virtual_key
             ORDER BY id DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], row_to_vkey).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

pub fn find_virtual_key_by_plain(
    conn: &Connection,
    plain_token: &str,
) -> Result<Option<ProxyVirtualKey>, String> {
    if !plain_token.starts_with("sk-tut-") {
        return Ok(None);
    }
    let hash = crypto::sha256_hex(plain_token);
    conn.query_row(
        "SELECT id, name, key_prefix, source_tag, project, enabled,
                rpm_limit, daily_budget_usd, monthly_budget_usd, budget_action,
                created_at, last_used_at, allowed_models_json, allowed_channel_ids_json
         FROM proxy_virtual_key
         WHERE key_hash = ?1",
        params![hash],
        row_to_vkey,
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn touch_virtual_key_used(conn: &Connection, id: i64) {
    let _ = conn.execute(
        "UPDATE proxy_virtual_key SET last_used_at = datetime('now') WHERE id = ?1",
        params![id],
    );
}

pub fn create_virtual_key(
    conn: &Connection,
    input: ProxyVirtualKeyInput,
) -> Result<CreatedVirtualKey, String> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err("虚拟 Key 名称不能为空".into());
    }
    let (plain, hash, prefix) = crypto::generate_virtual_key();
    let source_tag = input
        .source_tag
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "proxy".into());
    let project = input
        .project
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let enabled = if input.enabled.unwrap_or(true) { 1 } else { 0 };
    let rpm_limit = input.rpm_limit.filter(|v| *v > 0);
    let daily = input.daily_budget_usd.filter(|v| *v > 0.0 && v.is_finite());
    let monthly = input
        .monthly_budget_usd
        .filter(|v| *v > 0.0 && v.is_finite());
    let action = match input.budget_action.as_deref() {
        Some("block") => "block",
        _ => "warn",
    };
    let allowed_clean: Vec<String> = input
        .allowed_models
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let allowed_json = if allowed_clean.is_empty() {
        None
    } else {
        Some(serde_json::to_string(&allowed_clean).unwrap_or_else(|_| "[]".into()))
    };
    let allowed_ch_clean: Vec<i64> = input
        .allowed_channel_ids
        .unwrap_or_default()
        .into_iter()
        .filter(|id| *id > 0)
        .collect();
    let allowed_ch_json = if allowed_ch_clean.is_empty() {
        None
    } else {
        Some(serde_json::to_string(&allowed_ch_clean).unwrap_or_else(|_| "[]".into()))
    };

    conn.execute(
        "INSERT INTO proxy_virtual_key(
            name, key_hash, key_prefix, source_tag, project, enabled,
            rpm_limit, daily_budget_usd, monthly_budget_usd, budget_action,
            allowed_models_json, allowed_channel_ids_json
         ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![
            name, hash, prefix, source_tag, project, enabled, rpm_limit, daily, monthly, action,
            allowed_json, allowed_ch_json
        ],
    )
    .map_err(|e| format!("创建虚拟 Key 失败: {e}"))?;
    let id = conn.last_insert_rowid();
    let key = list_virtual_keys(conn)?
        .into_iter()
        .find(|k| k.id == id)
        .ok_or_else(|| "虚拟 Key 创建后未找到".to_string())?;
    Ok(CreatedVirtualKey {
        key,
        plain_key: plain,
    })
}

pub fn update_virtual_key(
    conn: &Connection,
    input: ProxyVirtualKeyInput,
) -> Result<ProxyVirtualKey, String> {
    let id = input.id.ok_or_else(|| "缺少虚拟 Key ID".to_string())?;
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err("虚拟 Key 名称不能为空".into());
    }
    let source_tag = input
        .source_tag
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "proxy".into());
    let project = input
        .project
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let enabled = if input.enabled.unwrap_or(true) { 1 } else { 0 };
    let rpm_limit = input.rpm_limit.filter(|v| *v > 0);
    let daily = input.daily_budget_usd.filter(|v| *v > 0.0 && v.is_finite());
    let monthly = input
        .monthly_budget_usd
        .filter(|v| *v > 0.0 && v.is_finite());
    let action = match input.budget_action.as_deref() {
        Some("block") => "block",
        _ => "warn",
    };
    let allowed_json = match input.allowed_models {
        Some(list) => {
            let clean: Vec<String> = list
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if clean.is_empty() {
                None
            } else {
                Some(serde_json::to_string(&clean).unwrap_or_else(|_| "[]".into()))
            }
        }
        None => conn
            .query_row(
                "SELECT allowed_models_json FROM proxy_virtual_key WHERE id = ?1",
                params![id],
                |r| r.get::<_, Option<String>>(0),
            )
            .unwrap_or(None),
    };

    let allowed_ch_json = match input.allowed_channel_ids {
        Some(list) => {
            let clean: Vec<i64> = list.into_iter().filter(|cid| *cid > 0).collect();
            if clean.is_empty() {
                None
            } else {
                Some(serde_json::to_string(&clean).unwrap_or_else(|_| "[]".into()))
            }
        }
        None => conn
            .query_row(
                "SELECT allowed_channel_ids_json FROM proxy_virtual_key WHERE id = ?1",
                params![id],
                |r| r.get::<_, Option<String>>(0),
            )
            .unwrap_or(None),
    };

    conn.execute(
        "UPDATE proxy_virtual_key
         SET name=?1, source_tag=?2, project=?3, enabled=?4,
             rpm_limit=?5, daily_budget_usd=?6, monthly_budget_usd=?7, budget_action=?8,
             allowed_models_json=?9, allowed_channel_ids_json=?10
         WHERE id=?11",
        params![
            name, source_tag, project, enabled, rpm_limit, daily, monthly, action,
            allowed_json, allowed_ch_json, id
        ],
    )
    .map_err(|e| format!("更新虚拟 Key 失败: {e}"))?;

    list_virtual_keys(conn)?
        .into_iter()
        .find(|k| k.id == id)
        .ok_or_else(|| "虚拟 Key 不存在".into())
}

pub fn delete_virtual_key(conn: &Connection, id: i64) -> Result<(), String> {
    conn.execute("DELETE FROM proxy_virtual_key WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 实时请求日志 (proxy_request_log)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyRequestLog {
    pub id: i64,
    pub request_id: String,
    pub recorded_at: String,
    pub virtual_key_id: Option<i64>,
    pub virtual_key_name: Option<String>,
    pub client_protocol: String,
    pub upstream_protocol: String,
    pub translated: bool,
    pub channel_id: Option<i64>,
    pub channel_name: Option<String>,
    pub requested_model: Option<String>,
    pub actual_model: Option<String>,
    pub status_code: i64,
    pub is_stream: bool,
    pub ttft_ms: Option<i64>,
    pub total_ms: i64,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub cached_tokens: Option<i64>,
    pub cost_usd: Option<f64>,
    pub error_message: Option<String>,
    pub failover_trace: Vec<String>,
    /// 选路来源的代码：`rule` / `group` / `prefix` / `builtin` / `auto` / `default` / `rejected`
    pub route_code: Option<String>,
    /// 选路原因：怎么路由的、亲和有没有命中、实际由谁回答
    pub route_reason: Option<String>,
    pub req_body: Option<String>,
    pub resp_body: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct NewProxyLog {
    pub request_id: String,
    pub recorded_at: String,
    pub virtual_key_id: Option<i64>,
    pub virtual_key_name: Option<String>,
    pub client_protocol: String,
    pub upstream_protocol: String,
    pub translated: bool,
    pub channel_id: Option<i64>,
    pub channel_name: Option<String>,
    pub requested_model: Option<String>,
    pub actual_model: Option<String>,
    pub status_code: i64,
    pub is_stream: bool,
    pub ttft_ms: Option<i64>,
    pub total_ms: i64,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub cached_tokens: Option<i64>,
    pub cost_usd: Option<f64>,
    pub error_message: Option<String>,
    pub failover_trace: Vec<String>,
    pub route_code: Option<String>,
    pub route_reason: Option<String>,
    pub req_body: Option<String>,
    pub resp_body: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GatewayMetrics {
    pub total_requests_24h: i64,
    pub success_requests_24h: i64,
    pub error_requests_24h: i64,
    pub avg_ttft_ms_24h: Option<f64>,
    pub avg_total_ms_24h: Option<f64>,
    pub total_tokens_24h: i64,
    pub total_cost_usd_24h: f64,
}

const MAX_CAPTURED_BODY_CHARS: usize = 65_536;

fn truncate_body(s: Option<String>) -> Option<String> {
    s.map(|text| {
        if text.len() <= MAX_CAPTURED_BODY_CHARS {
            text
        } else {
            let mut end = MAX_CAPTURED_BODY_CHARS;
            while !text.is_char_boundary(end) && end > 0 {
                end -= 1;
            }
            format!("{}... [truncated]", &text[..end])
        }
    })
}

pub fn insert_request_log(conn: &Connection, entry: &NewProxyLog) -> Result<i64, String> {
    let trace_json = if entry.failover_trace.is_empty() {
        None
    } else {
        serde_json::to_string(&entry.failover_trace).ok()
    };
    let req_b = truncate_body(entry.req_body.clone());
    let resp_b = truncate_body(entry.resp_body.clone());
    conn.execute(
        "INSERT INTO proxy_request_log(
            request_id, recorded_at, virtual_key_id, virtual_key_name,
            client_protocol, upstream_protocol, translated,
            channel_id, channel_name, requested_model, actual_model,
            status_code, is_stream, ttft_ms, total_ms,
            prompt_tokens, completion_tokens, cached_tokens, cost_usd,
            error_message, failover_trace_json, req_body, resp_body,
            route_code, route_reason
         ) VALUES(
            ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25
         )",
        params![
            entry.request_id,
            entry.recorded_at,
            entry.virtual_key_id,
            entry.virtual_key_name,
            entry.client_protocol,
            entry.upstream_protocol,
            if entry.translated { 1 } else { 0 },
            entry.channel_id,
            entry.channel_name,
            entry.requested_model,
            entry.actual_model,
            entry.status_code,
            if entry.is_stream { 1 } else { 0 },
            entry.ttft_ms,
            entry.total_ms,
            entry.prompt_tokens,
            entry.completion_tokens,
            entry.cached_tokens,
            entry.cost_usd,
            entry.error_message,
            trace_json,
            req_b,
            resp_b,
            entry.route_code,
            entry.route_reason
        ],
    )
    .map_err(|e| e.to_string())?;
    let id = conn.last_insert_rowid();

    // 轻量自动清理超量日志（每 50 条触发一次，避免高频写放大）
    if id % 50 == 0 {
        let cfg = load_config(conn);
        let _ = prune_request_logs(conn, cfg.log_retention_days, cfg.log_max_rows);
    }
    Ok(id)
}

pub fn prune_request_logs(
    conn: &Connection,
    retention_days: i64,
    max_rows: i64,
) -> Result<usize, String> {
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(retention_days.max(1)))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut deleted = conn
        .execute(
            "DELETE FROM proxy_request_log WHERE recorded_at < ?1",
            params![cutoff],
        )
        .map_err(|e| e.to_string())?;
    deleted += conn
        .execute(
            "DELETE FROM proxy_request_log
             WHERE id NOT IN (
                 SELECT id FROM proxy_request_log ORDER BY id DESC LIMIT ?1
             )",
            params![max_rows.max(100)],
        )
        .map_err(|e| e.to_string())?;
    Ok(deleted)
}

pub fn list_request_logs(
    conn: &Connection,
    limit: i64,
    status_filter: Option<&str>,
    channel_id: Option<i64>,
    include_bodies: bool,
) -> Result<Vec<ProxyRequestLog>, String> {
    let limit = limit.clamp(1, 500);
    let mut sql = String::from(
        "SELECT id, request_id, recorded_at, virtual_key_id, virtual_key_name,
                client_protocol, upstream_protocol, translated,
                channel_id, channel_name, requested_model, actual_model,
                status_code, is_stream, ttft_ms, total_ms,
                prompt_tokens, completion_tokens, cached_tokens, cost_usd,
                error_message, failover_trace_json, req_body, resp_body,
                route_code, route_reason
         FROM proxy_request_log
         WHERE 1=1",
    );
    if let Some(sf) = status_filter {
        match sf {
            "ok" => sql.push_str(" AND status_code >= 200 AND status_code < 400"),
            "error" => sql.push_str(" AND status_code >= 400"),
            _ => {}
        }
    }
    if let Some(cid) = channel_id {
        sql.push_str(&format!(" AND channel_id = {cid}"));
    }
    sql.push_str(" ORDER BY id DESC LIMIT ?1");

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit], |r| {
            let trace_json: Option<String> = r.get(21)?;
            let failover_trace = trace_json
                .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                .unwrap_or_default();
            Ok(ProxyRequestLog {
                id: r.get(0)?,
                request_id: r.get(1)?,
                recorded_at: r.get(2)?,
                virtual_key_id: r.get(3)?,
                virtual_key_name: r.get(4)?,
                client_protocol: r.get(5)?,
                upstream_protocol: r.get(6)?,
                translated: r.get::<_, i64>(7)? != 0,
                channel_id: r.get(8)?,
                channel_name: r.get(9)?,
                requested_model: r.get(10)?,
                actual_model: r.get(11)?,
                status_code: r.get(12)?,
                is_stream: r.get::<_, i64>(13)? != 0,
                ttft_ms: r.get(14)?,
                total_ms: r.get(15)?,
                prompt_tokens: r.get(16)?,
                completion_tokens: r.get(17)?,
                cached_tokens: r.get(18)?,
                cost_usd: r.get(19)?,
                error_message: r.get(20)?,
                failover_trace,
                req_body: if include_bodies { r.get(22)? } else { None },
                resp_body: if include_bodies { r.get(23)? } else { None },
                route_code: r.get(24)?,
                route_reason: r.get(25)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

pub fn get_request_log_detail(
    conn: &Connection,
    id: i64,
) -> Result<Option<ProxyRequestLog>, String> {
    conn.query_row(
        "SELECT id, request_id, recorded_at, virtual_key_id, virtual_key_name,
                client_protocol, upstream_protocol, translated,
                channel_id, channel_name, requested_model, actual_model,
                status_code, is_stream, ttft_ms, total_ms,
                prompt_tokens, completion_tokens, cached_tokens, cost_usd,
                error_message, failover_trace_json, req_body, resp_body,
                route_code, route_reason
         FROM proxy_request_log
         WHERE id = ?1",
        params![id],
        |r| {
            let trace_json: Option<String> = r.get(21)?;
            let failover_trace = trace_json
                .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                .unwrap_or_default();
            Ok(ProxyRequestLog {
                id: r.get(0)?,
                request_id: r.get(1)?,
                recorded_at: r.get(2)?,
                virtual_key_id: r.get(3)?,
                virtual_key_name: r.get(4)?,
                client_protocol: r.get(5)?,
                upstream_protocol: r.get(6)?,
                translated: r.get::<_, i64>(7)? != 0,
                channel_id: r.get(8)?,
                channel_name: r.get(9)?,
                requested_model: r.get(10)?,
                actual_model: r.get(11)?,
                status_code: r.get(12)?,
                is_stream: r.get::<_, i64>(13)? != 0,
                ttft_ms: r.get(14)?,
                total_ms: r.get(15)?,
                prompt_tokens: r.get(16)?,
                completion_tokens: r.get(17)?,
                cached_tokens: r.get(18)?,
                cost_usd: r.get(19)?,
                error_message: r.get(20)?,
                failover_trace,
                req_body: r.get(22)?,
                resp_body: r.get(23)?,
                route_code: r.get(24)?,
                route_reason: r.get(25)?,
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn clear_request_logs(conn: &Connection) -> Result<usize, String> {
    conn.execute("DELETE FROM proxy_request_log", [])
        .map_err(|e| e.to_string())
}

pub fn metrics_24h(conn: &Connection) -> Result<GatewayMetrics, String> {
    let since = (chrono::Utc::now() - chrono::Duration::hours(24))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    conn.query_row(
        "SELECT
            COUNT(*),
            COALESCE(SUM(CASE WHEN status_code >= 200 AND status_code < 400 THEN 1 ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN status_code >= 400 THEN 1 ELSE 0 END), 0),
            AVG(CASE WHEN ttft_ms IS NOT NULL THEN ttft_ms END),
            AVG(total_ms),
            COALESCE(SUM(COALESCE(prompt_tokens, 0) + COALESCE(completion_tokens, 0)), 0),
            COALESCE(SUM(COALESCE(cost_usd, 0.0)), 0.0)
         FROM proxy_request_log
         WHERE recorded_at >= ?1",
        params![since],
        |r| {
            Ok(GatewayMetrics {
                total_requests_24h: r.get(0)?,
                success_requests_24h: r.get(1)?,
                error_requests_24h: r.get(2)?,
                avg_ttft_ms_24h: r.get(3)?,
                avg_total_ms_24h: r.get(4)?,
                total_tokens_24h: r.get(5)?,
                total_cost_usd_24h: r.get(6)?,
            })
        },
    )
    .map_err(|e| e.to_string())
}

/// 渠道性能体检指标（速度 × 稳定性 × 价格）
#[derive(Debug, Clone, Serialize)]
pub struct ChannelHealthStat {
    pub channel_id: Option<i64>,
    pub channel_name: String,
    pub total_requests: i64,
    pub success_requests: i64,
    pub success_rate: f64,
    pub failover_count: i64,
    pub avg_ttft_ms: Option<f64>,
    pub avg_total_ms: Option<f64>,
    pub total_tokens: i64,
    pub total_cost_usd: f64,
    pub cost_per_mtok_usd: Option<f64>,
}

pub fn channel_health_stats(conn: &Connection, hours: i64) -> Result<Vec<ChannelHealthStat>, String> {
    let since = (chrono::Utc::now() - chrono::Duration::hours(hours.clamp(1, 24 * 90)))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut stmt = conn
        .prepare(
            "SELECT
                channel_id,
                COALESCE(channel_name, '未命名渠道'),
                COUNT(*),
                COALESCE(SUM(CASE WHEN status_code >= 200 AND status_code < 400 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN failover_trace_json IS NOT NULL AND failover_trace_json != '[]' AND failover_trace_json != '' THEN 1 ELSE 0 END), 0),
                AVG(CASE WHEN ttft_ms IS NOT NULL THEN ttft_ms END),
                AVG(total_ms),
                COALESCE(SUM(COALESCE(prompt_tokens, 0) + COALESCE(completion_tokens, 0)), 0),
                COALESCE(SUM(COALESCE(cost_usd, 0.0)), 0.0)
             FROM proxy_request_log
             WHERE recorded_at >= ?1
             GROUP BY channel_id, COALESCE(channel_name, '未命名渠道')
             ORDER BY COUNT(*) DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![since], |r| {
            let total: i64 = r.get(2)?;
            let ok: i64 = r.get(3)?;
            let tokens: i64 = r.get(7)?;
            let cost: f64 = r.get(8)?;
            let success_rate = if total > 0 {
                (ok as f64 / total as f64) * 100.0
            } else {
                0.0
            };
            let cost_per_mtok_usd = if tokens > 0 && cost > 0.0 {
                Some(cost / (tokens as f64 / 1_000_000.0))
            } else {
                None
            };
            Ok(ChannelHealthStat {
                channel_id: r.get(0)?,
                channel_name: r.get(1)?,
                total_requests: total,
                success_requests: ok,
                success_rate,
                failover_count: r.get(4)?,
                avg_ttft_ms: r.get(5)?,
                avg_total_ms: r.get(6)?,
                total_tokens: tokens,
                total_cost_usd: cost,
                cost_per_mtok_usd,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 路由组 (proxy_group / proxy_group_member)
// ---------------------------------------------------------------------------
//
// 一个路由组是若干「渠道 + 模型」的有序集合。Agent 请求 `group/<slug>`，
// 网关按 position 顺序尝试成员：第一个是主模型，其余是备用链。
// 组名带 `group/` 前缀，因此永远不会和真实模型名撞车。

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupMember {
    pub id: i64,
    pub group_id: i64,
    pub channel_id: i64,
    pub channel_name: String,
    pub model: String,
    pub position: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProxyGroup {
    pub id: i64,
    pub name: String,
    pub slug: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub members: Vec<GroupMember>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GroupMemberInput {
    pub channel_id: i64,
    pub model: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProxyGroupInput {
    pub id: Option<i64>,
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub members: Vec<GroupMemberInput>,
}

/// 组 slug 的规则与渠道一致。
fn normalize_group_slug(slug: &str) -> Result<String, String> {
    let s = slug.trim().trim_matches('/').to_ascii_lowercase();
    if s.is_empty() {
        return Err("路由组 slug 不能为空".into());
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("路由组 slug 仅允许字母、数字、连字符和下划线".into());
    }
    Ok(s)
}

fn load_group_members(conn: &Connection, group_id: i64) -> Result<Vec<GroupMember>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT m.id, m.group_id, m.channel_id, c.name, m.model, m.position
             FROM proxy_group_member m
             JOIN proxy_channel c ON c.id = m.channel_id
             WHERE m.group_id = ?1
             ORDER BY m.position ASC, m.id ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![group_id], |r| {
            Ok(GroupMember {
                id: r.get(0)?,
                group_id: r.get(1)?,
                channel_id: r.get(2)?,
                channel_name: r.get(3)?,
                model: r.get(4)?,
                position: r.get(5)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

pub fn list_groups(conn: &Connection) -> Result<Vec<ProxyGroup>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, name, slug, description, enabled, created_at, updated_at
             FROM proxy_group ORDER BY id ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, i64>(4)? != 0,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for item in rows {
        let (id, name, slug, description, enabled, created_at, updated_at) =
            item.map_err(|e| e.to_string())?;
        out.push(ProxyGroup {
            id,
            name,
            slug,
            description,
            enabled,
            members: load_group_members(conn, id)?,
            created_at,
            updated_at,
        });
    }
    Ok(out)
}

pub fn get_group(conn: &Connection, id: i64) -> Result<Option<ProxyGroup>, String> {
    Ok(list_groups(conn)?.into_iter().find(|g| g.id == id))
}

/// 整体保存一个组（成员列表随组一起提交，避免前端维护中间态）。
pub fn upsert_group(conn: &Connection, input: ProxyGroupInput) -> Result<ProxyGroup, String> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err("路由组名称不能为空".into());
    }
    let slug = normalize_group_slug(&input.slug)?;
    let description = input
        .description
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let enabled = if input.enabled.unwrap_or(true) { 1 } else { 0 };

    // 成员校验放在事务外做，避免带着半成品进事务
    let mut members: Vec<(i64, String)> = Vec::new();
    for m in &input.members {
        let model = m.model.trim().to_string();
        if model.is_empty() {
            return Err("路由组成员必须指定模型".into());
        }
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM proxy_channel WHERE id = ?1)",
                params![m.channel_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !exists {
            return Err(format!("渠道 #{} 不存在", m.channel_id));
        }
        // 同一渠道 + 同一模型只保留一次
        if !members.iter().any(|(c, mo)| *c == m.channel_id && *mo == model) {
            members.push((m.channel_id, model));
        }
    }
    if members.is_empty() {
        return Err("路由组至少需要一个成员".into());
    }

    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let id = match input.id {
        Some(id) => {
            tx.execute(
                "UPDATE proxy_group
                 SET name=?1, slug=?2, description=?3, enabled=?4, updated_at=datetime('now')
                 WHERE id=?5",
                params![name, slug, description, enabled, id],
            )
            .map_err(|e| format!("更新路由组失败（检查 slug 是否重复）: {e}"))?;
            tx.execute("DELETE FROM proxy_group_member WHERE group_id = ?1", params![id])
                .map_err(|e| e.to_string())?;
            id
        }
        None => {
            tx.execute(
                "INSERT INTO proxy_group(name, slug, description, enabled)
                 VALUES(?1, ?2, ?3, ?4)",
                params![name, slug, description, enabled],
            )
            .map_err(|e| format!("创建路由组失败（检查 slug 是否重复）: {e}"))?;
            tx.last_insert_rowid()
        }
    };
    for (pos, (channel_id, model)) in members.iter().enumerate() {
        tx.execute(
            "INSERT INTO proxy_group_member(group_id, channel_id, model, position)
             VALUES(?1, ?2, ?3, ?4)",
            params![id, channel_id, model, pos as i64],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;

    get_group(conn, id)?.ok_or_else(|| "路由组保存后未找到".into())
}

pub fn delete_group(conn: &Connection, id: i64) -> Result<(), String> {
    conn.execute("DELETE FROM proxy_group WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 按 slug 查已启用的组（路由解析用）。
pub fn find_enabled_group_by_slug(conn: &Connection, slug: &str) -> Result<Option<ProxyGroup>, String> {
    let id: Option<i64> = conn
        .query_row(
            "SELECT id FROM proxy_group WHERE slug = ?1 AND enabled = 1",
            params![slug.trim().to_ascii_lowercase()],
            |r| r.get(0),
        )
        .ok();
    match id {
        Some(id) => get_group(conn, id),
        None => Ok(None),
    }
}
