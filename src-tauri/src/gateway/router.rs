//! 多级路由引擎、通配符匹配、模型名重写与渠道冷却/故障切换调度。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rusqlite::Connection;

use super::store::{self, GatewayConfig, ProxyChannelSecret};

pub const DOUBAO_UPSTREAM: &str = "https://ark.cn-beijing.volces.com/api/v3";

/// 渠道短暂冷却跟踪器（某渠道遇到 429/5xx/超时时冷却 30s，优先切备用渠道）
#[derive(Default)]
pub struct ChannelHealth {
    cooldown_until: Mutex<HashMap<i64, Instant>>,
}

impl ChannelHealth {
    pub fn mark_unhealthy(&self, channel_id: i64, secs: u64) {
        let mut map = self.cooldown_until.lock().unwrap_or_else(|e| e.into_inner());
        map.insert(channel_id, Instant::now() + Duration::from_secs(secs));
    }

    pub fn mark_healthy(&self, channel_id: i64) {
        let mut map = self.cooldown_until.lock().unwrap_or_else(|e| e.into_inner());
        map.remove(&channel_id);
    }

    pub fn is_in_cooldown(&self, channel_id: i64) -> bool {
        let mut map = self.cooldown_until.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&until) = map.get(&channel_id) {
            if Instant::now() < until {
                return true;
            }
            map.remove(&channel_id);
        }
        false
    }
}

/// 解析后的单次上游转发候选目标
#[derive(Debug, Clone)]
pub struct UpstreamTarget {
    pub channel_id: Option<i64>,
    pub channel_name: String,
    pub protocol: String,
    pub base_url: String,
    pub api_key_enc: Option<String>,
    pub provider_code: Option<String>,
    pub timeout_secs: u64,
    pub weight: i64,
    pub extra_headers_json: Option<String>,
    pub source_hint: String,
}

/// 路由解析结果：包含剥离前缀后的有效路径、重写后的模型名，以及按优先级排列的候选上游列表（支持 Failover）
#[derive(Debug, Clone)]
pub struct RoutePlan {
    pub effective_path: String,
    pub rewrite_model: Option<String>,
    pub candidates: Vec<UpstreamTarget>,
}

/// 简单通配符匹配（支持 `*` 匹配任意字符，`?` 匹配单个字符，大小写不敏感）
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_idx, mut match_idx) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn channel_to_target(s: &ProxyChannelSecret) -> UpstreamTarget {
    let source_hint = if s.channel.provider_code.as_deref() == Some("doubao")
        || s.channel.slug == "doubao"
    {
        "doubao".to_string()
    } else {
        "proxy".to_string()
    };
    UpstreamTarget {
        channel_id: Some(s.channel.id),
        channel_name: s.channel.name.clone(),
        protocol: s.channel.protocol.clone(),
        base_url: s.channel.base_url.clone(),
        api_key_enc: s.api_key_enc.clone(),
        provider_code: s.channel.provider_code.clone(),
        timeout_secs: s.channel.timeout_secs.max(5) as u64,
        weight: s.channel.weight.max(1),
        extra_headers_json: s.channel.extra_headers_json.clone(),
        source_hint,
    }
}

/// 按渠道 weight 执行加权随机抽签，选出本次主渠道放在列表首位，其余依次作为 Failover 备选。
fn apply_weighted_order(list: &mut Vec<UpstreamTarget>) {
    if list.len() <= 1 {
        return;
    }
    let total_w: i64 = list.iter().map(|t| t.weight.max(1)).sum();
    if total_w <= 0 {
        return;
    }
    use rand::Rng;
    let mut pick = rand::thread_rng().gen_range(0..total_w);
    let mut chosen = 0usize;
    for (idx, item) in list.iter().enumerate() {
        let w = item.weight.max(1);
        if pick < w {
            chosen = idx;
            break;
        }
        pick -= w;
    }
    if chosen > 0 {
        let primary = list.remove(chosen);
        list.insert(0, primary);
    }
}

/// 根据路径、请求模型、配置与渠道健康度生成路由计划。
pub fn resolve_route(
    conn: &Connection,
    cfg: &GatewayConfig,
    health: &ChannelHealth,
    raw_path: &str,
    requested_model: Option<&str>,
) -> RoutePlan {
    let channels = store::list_channels_with_secrets(conn).unwrap_or_default();
    let routes = store::list_routes(conn).unwrap_or_default();

    let enabled_channels: HashMap<i64, &ProxyChannelSecret> = channels
        .iter()
        .filter(|c| c.channel.enabled)
        .map(|c| (c.channel.id, c))
        .collect();

    // 1. 显式 `/p/<slug>/...` 路径直接定向到指定渠道
    if let Some(rest) = raw_path.strip_prefix("/p/") {
        let mut parts = rest.splitn(2, '/');
        let slug = parts.next().unwrap_or("").to_ascii_lowercase();
        let sub_path = match parts.next() {
            Some(p) if !p.is_empty() => format!("/{p}"),
            _ => "/".to_string(),
        };
        if let Some(ch) = channels
            .iter()
            .find(|c| c.channel.enabled && c.channel.slug == slug)
        {
            return RoutePlan {
                effective_path: sub_path,
                rewrite_model: None,
                candidates: vec![channel_to_target(ch)],
            };
        }
    }

    // 2. 遍历已启用的自定义路由规则（按 priority ASC）
    for route in routes.iter().filter(|r| r.enabled) {
        let mut matched = false;
        let mut stripped_path = raw_path.to_string();

        match route.match_type.as_str() {
            "prefix" => {
                let pat = route.match_pattern.trim_end_matches('/');
                if !pat.is_empty() && (raw_path == pat || raw_path.starts_with(&format!("{pat}/"))) {
                    matched = true;
                    let rest = &raw_path[pat.len()..];
                    stripped_path = if rest.is_empty() {
                        "/".to_string()
                    } else {
                        rest.to_string()
                    };
                }
            }
            "model_exact" => {
                if let Some(m) = requested_model {
                    if m.eq_ignore_ascii_case(route.match_pattern.trim()) {
                        matched = true;
                    }
                }
            }
            "model_glob" => {
                if let Some(m) = requested_model {
                    if glob_match(route.match_pattern.trim(), m) {
                        matched = true;
                    }
                }
            }
            _ => {}
        }

        if matched {
            let mut chain_ids = Vec::with_capacity(1 + route.fallback_channel_ids.len());
            chain_ids.push(route.target_channel_id);
            for fid in &route.fallback_channel_ids {
                if !chain_ids.contains(fid) {
                    chain_ids.push(*fid);
                }
            }
            let mut healthy_list = Vec::new();
            let mut cooled_list = Vec::new();
            for cid in chain_ids {
                if let Some(ch) = enabled_channels.get(&cid) {
                    let target = channel_to_target(ch);
                    if health.is_in_cooldown(cid) {
                        cooled_list.push(target);
                    } else {
                        healthy_list.push(target);
                    }
                }
            }
            if route.lb_strategy == "weighted" {
                apply_weighted_order(&mut healthy_list);
            }
            healthy_list.extend(cooled_list);
            if !healthy_list.is_empty() {
                return RoutePlan {
                    effective_path: stripped_path,
                    rewrite_model: route.rewrite_model.clone(),
                    candidates: healthy_list,
                };
            }
        }
    }

    // 3. 兼容内置快捷前缀：/doubao/*、/anthropic/*、/gemini/*、/openai/*
    if let Some(rest) = raw_path.strip_prefix("/doubao") {
        let effective = if rest.is_empty() { "/" } else { rest }.to_string();
        if let Some(ch) = channels
            .iter()
            .find(|c| c.channel.enabled && c.channel.slug == "doubao")
        {
            return RoutePlan {
                effective_path: effective,
                rewrite_model: None,
                candidates: vec![channel_to_target(ch)],
            };
        }
        let low = cfg.collector_upstream.to_ascii_lowercase();
        let base_url = if low.contains("volces.com") || low.contains("volcengine") {
            cfg.collector_upstream.clone()
        } else {
            DOUBAO_UPSTREAM.to_string()
        };
        return RoutePlan {
            effective_path: effective,
            rewrite_model: None,
            candidates: vec![UpstreamTarget {
                channel_id: None,
                channel_name: "豆包 (内置通道)".into(),
                protocol: "openai".into(),
                base_url,
                api_key_enc: None,
                provider_code: Some("doubao".into()),
                timeout_secs: 120,
                weight: 1,
                extra_headers_json: None,
                source_hint: "doubao".into(),
            }],
        };
    }

    for (prefix, slug, proto, default_url, provider) in [
        (
            "/anthropic",
            "anthropic",
            "anthropic",
            "https://api.anthropic.com",
            "anthropic",
        ),
        (
            "/gemini",
            "gemini",
            "gemini",
            "https://generativelanguage.googleapis.com",
            "google",
        ),
        (
            "/openai",
            "openai",
            "openai",
            "https://api.openai.com",
            "openai",
        ),
    ] {
        if let Some(rest) = raw_path.strip_prefix(prefix) {
            let effective = if rest.is_empty() { "/" } else { rest }.to_string();
            if let Some(ch) = channels
                .iter()
                .find(|c| c.channel.enabled && (c.channel.slug == slug || c.channel.protocol == proto))
            {
                return RoutePlan {
                    effective_path: effective,
                    rewrite_model: None,
                    candidates: vec![channel_to_target(ch)],
                };
            }
            return RoutePlan {
                effective_path: effective,
                rewrite_model: None,
                candidates: vec![UpstreamTarget {
                    channel_id: None,
                    channel_name: format!("{slug} (默认上游)"),
                    protocol: proto.into(),
                    base_url: default_url.into(),
                    api_key_enc: None,
                    provider_code: Some(provider.into()),
                    timeout_secs: 120,
                    weight: 1,
                    extra_headers_json: None,
                    source_hint: "proxy".into(),
                }],
            };
        }
    }

    // 4. 自动按客户端协议路径匹配已启用的同协议渠道（优先匹配与请求模型厂商一致的渠道，并避开冷却渠道）
    let order_by_health = |list: Vec<&ProxyChannelSecret>| -> Vec<UpstreamTarget> {
        let mut healthy = Vec::new();
        let mut cooled = Vec::new();
        for ch in list {
            let target = channel_to_target(ch);
            if health.is_in_cooldown(ch.channel.id) {
                cooled.push(target);
            } else {
                healthy.push(target);
            }
        }
        healthy.extend(cooled);
        healthy
    };

    if raw_path.starts_with("/v1/messages") {
        let matched: Vec<&ProxyChannelSecret> = channels
            .iter()
            .filter(|c| c.channel.enabled && c.channel.protocol == "anthropic")
            .collect();
        if !matched.is_empty() {
            return RoutePlan {
                effective_path: raw_path.to_string(),
                rewrite_model: None,
                candidates: order_by_health(matched),
            };
        }
    } else if raw_path.starts_with("/v1beta/models") {
        let matched: Vec<&ProxyChannelSecret> = channels
            .iter()
            .filter(|c| c.channel.enabled && c.channel.protocol == "gemini")
            .collect();
        if !matched.is_empty() {
            return RoutePlan {
                effective_path: raw_path.to_string(),
                rewrite_model: None,
                candidates: order_by_health(matched),
            };
        }
    } else {
        let openai_channels: Vec<&ProxyChannelSecret> = channels
            .iter()
            .filter(|c| c.channel.enabled && c.channel.protocol == "openai")
            .collect();
        if !openai_channels.is_empty() {
            let inferred_provider = infer_provider(None, requested_model);
            let ordered: Vec<&ProxyChannelSecret> = if let Some(ref prov) = inferred_provider {
                let mut preferred = Vec::new();
                let mut others = Vec::new();
                for ch in openai_channels {
                    let matches_prov = ch
                        .channel
                        .provider_code
                        .as_deref()
                        .map(|p| p.eq_ignore_ascii_case(prov))
                        .unwrap_or(false)
                        || ch.channel.slug.eq_ignore_ascii_case(prov)
                        || infer_provider_from_url(&ch.channel.base_url)
                            .as_deref()
                            .map(|p| p.eq_ignore_ascii_case(prov))
                            .unwrap_or(false);
                    if matches_prov {
                        preferred.push(ch);
                    } else {
                        others.push(ch);
                    }
                }
                preferred.extend(others);
                preferred
            } else {
                openai_channels
            };
            return RoutePlan {
                effective_path: raw_path.to_string(),
                rewrite_model: None,
                candidates: order_by_health(ordered),
            };
        }
    }

    // 5. 最终回退：兼容 v1.1.0 全局 collector_upstream
    let base = cfg.collector_upstream.trim_end_matches('/').to_string();
    let provider_code = infer_provider_from_url(&base);
    let source_hint = if provider_code.as_deref() == Some("doubao") {
        "doubao".to_string()
    } else {
        "proxy".to_string()
    };
    RoutePlan {
        effective_path: raw_path.to_string(),
        rewrite_model: None,
        candidates: vec![UpstreamTarget {
            channel_id: None,
            channel_name: "全局默认上游".into(),
            protocol: "openai".into(),
            base_url: base,
            api_key_enc: None,
            provider_code,
            timeout_secs: 120,
            weight: 1,
            extra_headers_json: None,
            source_hint,
        }],
    }
}

pub fn infer_provider_from_url(base_url: &str) -> Option<String> {
    let low = base_url.to_ascii_lowercase();
    if low.contains("volces.com") || low.contains("volcengine") || low.contains("doubao") {
        Some("doubao".into())
    } else if low.contains("deepseek") {
        Some("deepseek".into())
    } else if low.contains("moonshot") || low.contains("kimi") {
        Some("kimi".into())
    } else if low.contains("bigmodel") || low.contains("zhipu") {
        Some("zhipu".into())
    } else if low.contains("openai") {
        Some("openai".into())
    } else if low.contains("anthropic") {
        Some("anthropic".into())
    } else if low.contains("googleapis.com") || low.contains("gemini") {
        Some("google".into())
    } else if low.contains("mimo") {
        Some("mimo".into())
    } else {
        None
    }
}

pub fn infer_provider(provider_hint: Option<&str>, model: Option<&str>) -> Option<String> {
    if let Some(p) = provider_hint {
        if !p.trim().is_empty() {
            return Some(p.to_string());
        }
    }
    let m = model?.to_ascii_lowercase();
    if m.starts_with("doubao") || m.starts_with("ep-") {
        Some("doubao".into())
    } else if m.starts_with("deepseek") {
        Some("deepseek".into())
    } else if m.starts_with("gpt-") || m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4") {
        Some("openai".into())
    } else if m.starts_with("claude") {
        Some("anthropic".into())
    } else if m.starts_with("gemini") {
        Some("google".into())
    } else if m.starts_with("glm") {
        Some("zhipu".into())
    } else if m.starts_with("kimi") || m.starts_with("moonshot") {
        Some("kimi".into())
    } else if m.starts_with("mimo") {
        Some("mimo".into())
    } else {
        None
    }
}

/// 判断 Base URL 末尾是否已包含 API 版本段（如 `/v1`、`/api/v3`、`/api/paas/v4`）。
pub fn base_has_version_suffix(base: &str) -> bool {
    let trimmed = base.trim_end_matches('/');
    let Some(last) = trimmed.rsplit('/').next() else {
        return false;
    };
    matches!(
        last.to_ascii_lowercase().as_str(),
        "v1" | "v2" | "v3" | "v4" | "v1beta"
    )
}

/// 拼接上游完整 URL（自动处理 `/v1`、`/api/v3`、`/api/paas/v4` 与客户端多余 `/v1/` 的去重）
pub fn build_upstream_url(base_url: &str, effective_path: &str, query: Option<&str>) -> String {
    let base = base_url.trim_end_matches('/');
    let rel = if base_has_version_suffix(base) && effective_path.starts_with("/v1/") {
        &effective_path[3..]
    } else {
        effective_path
    };
    let mut url = format!("{base}{rel}");
    if let Some(q) = query {
        if !q.is_empty() {
            url.push('?');
            url.push_str(q);
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_match_works() {
        assert!(glob_match("claude-*", "claude-sonnet-4-5"));
        assert!(glob_match("deepseek-*", "DeepSeek-Reasoner"));
        assert!(glob_match("*", "anything"));
        assert!(glob_match("gpt-4?", "gpt-4o"));
        assert!(!glob_match("claude-*", "gpt-4o"));
    }

    #[test]
    fn build_url_dedups_v1() {
        assert_eq!(
            build_upstream_url("https://ark.cn-beijing.volces.com/api/v3", "/v1/chat/completions", None),
            "https://ark.cn-beijing.volces.com/api/v3/chat/completions"
        );
        assert_eq!(
            build_upstream_url("https://api.openai.com/v1", "/v1/chat/completions", None),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            build_upstream_url("https://open.bigmodel.cn/api/paas/v4", "/v1/chat/completions", None),
            "https://open.bigmodel.cn/api/paas/v4/chat/completions"
        );
        assert_eq!(
            build_upstream_url("https://api.deepseek.com", "/v1/chat/completions", None),
            "https://api.deepseek.com/v1/chat/completions"
        );
    }

    #[test]
    fn auto_routes_openai_path_to_matching_enabled_channel() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();

        store::upsert_channel(
            &conn,
            store::ProxyChannelInput {
                id: None,
                name: "OpenAI 官方".into(),
                slug: "openai".into(),
                protocol: "openai".into(),
                base_url: "https://api.openai.com".into(),
                api_key: Some("sk-openai-test-123456".into()),
                provider_code: Some("openai".into()),
                priority: Some(10),
                weight: None,
                enabled: Some(true),
                timeout_secs: None,
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap();

        let ds = store::upsert_channel(
            &conn,
            store::ProxyChannelInput {
                id: None,
                name: "DeepSeek 官方".into(),
                slug: "deepseek".into(),
                protocol: "openai".into(),
                base_url: "https://api.deepseek.com".into(),
                api_key: Some("sk-deepseek-test-123456".into()),
                provider_code: Some("deepseek".into()),
                priority: Some(100),
                weight: None,
                enabled: Some(true),
                timeout_secs: None,
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap();

        let cfg = store::load_config(&conn);
        let health = ChannelHealth::default();
        let plan = resolve_route(
            &conn,
            &cfg,
            &health,
            "/v1/chat/completions",
            Some("deepseek-chat"),
        );

        assert_eq!(plan.candidates.len(), 2);
        assert_eq!(plan.candidates[0].channel_id, Some(ds.id));
        assert!(plan.candidates[0].api_key_enc.is_some());
    }
}
