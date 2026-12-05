//! 设置: kv_settings 读写; 备份/恢复(借助 tauri-plugin-dialog 由前端选择路径, 写入磁盘由 Rust 完成)。

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::Db;

#[derive(Debug, Serialize, Deserialize)]
pub struct SettingsView {
    pub display_currency: String,
    pub usd_cny_rate: f64,
    /// 透明代理上游地址(如 https://api.deepseek.com)
    pub collector_upstream: String,
    /// Hermes Agent 数据目录(留空 = 自动探测, 含运行中的免安装版)
    #[serde(default)]
    pub hermes_home: String,
    /// 月度预算(USD 口径; None = 未设置)
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    /// 日预算(USD 口径; None = 未设置)
    #[serde(default)]
    pub daily_budget_usd: Option<f64>,
    /// 界面主题: system | light | dark
    #[serde(default = "default_theme")]
    pub theme: String,
    /// 关闭窗口时最小化到系统托盘（默认 true，保持后台网关与采集不断连）
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// 开机自动启动（用户自主开启，默认 false）
    #[serde(default)]
    pub autostart_enabled: bool,
    /// 桌面通知预警（预算告警/熔断与渠道 Failover 提醒，默认 true）
    #[serde(default = "default_true")]
    pub notify_enabled: bool,
}

fn default_theme() -> String {
    "system".to_string()
}

fn default_true() -> bool {
    true
}

#[tauri::command]
pub fn get_settings(db: State<'_, Db>) -> Result<SettingsView, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let upstream = read_setting(&conn, "collector_upstream")
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "https://api.deepseek.com".to_string());
    let parse_opt_f64 = |key: &str| -> Option<f64> {
        read_setting(&conn, key)
            .ok()
            .flatten()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| *v > 0.0 && v.is_finite())
    };
    let theme = read_setting(&conn, "theme")
        .ok()
        .flatten()
        .filter(|s| matches!(s.as_str(), "system" | "light" | "dark"))
        .unwrap_or_else(default_theme);
    let read_bool = |key: &str, default_val: bool| -> bool {
        read_setting(&conn, key)
            .ok()
            .flatten()
            .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
            .unwrap_or(default_val)
    };
    let close_to_tray = read_bool("close_to_tray", true);
    let notify_enabled = read_bool("notify_enabled", true);
    let autostart_enabled = crate::autostart::is_enabled();
    read_setting(&conn, "display_currency")
        .map(|c| SettingsView {
            display_currency: c.unwrap_or_else(|| "CNY".into()),
            usd_cny_rate: read_setting(&conn, "usd_cny_rate")
                .ok()
                .flatten()
                .and_then(|s| s.parse().ok())
                .unwrap_or(7.1),
            collector_upstream: upstream,
            hermes_home: read_setting(&conn, "hermes_home")
                .ok()
                .flatten()
                .unwrap_or_default(),
            monthly_budget_usd: parse_opt_f64("monthly_budget_usd"),
            daily_budget_usd: parse_opt_f64("daily_budget_usd"),
            theme,
            close_to_tray,
            autostart_enabled,
            notify_enabled,
        })
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_settings(db: State<'_, Db>, s: SettingsView) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    write_setting(&conn, "display_currency", &s.display_currency).map_err(|e| e.to_string())?;
    write_setting(&conn, "usd_cny_rate", &s.usd_cny_rate.to_string()).map_err(|e| e.to_string())?;
    let upstream = s.collector_upstream.trim().to_string();
    if upstream.is_empty() {
        write_setting(&conn, "collector_upstream", "https://api.deepseek.com")
            .map_err(|e| e.to_string())?;
    } else {
        write_setting(&conn, "collector_upstream", &upstream).map_err(|e| e.to_string())?;
    }
    // 空字符串 = 恢复自动探测
    write_setting(&conn, "hermes_home", s.hermes_home.trim()).map_err(|e| e.to_string())?;
    let m_budget = s
        .monthly_budget_usd
        .filter(|v| *v > 0.0 && v.is_finite())
        .map(|v| format!("{v:.6}"))
        .unwrap_or_default();
    let d_budget = s
        .daily_budget_usd
        .filter(|v| *v > 0.0 && v.is_finite())
        .map(|v| format!("{v:.6}"))
        .unwrap_or_default();
    write_setting(&conn, "monthly_budget_usd", &m_budget).map_err(|e| e.to_string())?;
    write_setting(&conn, "daily_budget_usd", &d_budget).map_err(|e| e.to_string())?;
    let theme = match s.theme.as_str() {
        "light" | "dark" | "system" => s.theme.as_str(),
        _ => "system",
    };
    write_setting(&conn, "theme", theme).map_err(|e| e.to_string())?;
    write_setting(&conn, "close_to_tray", if s.close_to_tray { "1" } else { "0" })
        .map_err(|e| e.to_string())?;
    write_setting(&conn, "notify_enabled", if s.notify_enabled { "1" } else { "0" })
        .map_err(|e| e.to_string())?;
    write_setting(&conn, "autostart_enabled", if s.autostart_enabled { "1" } else { "0" })
        .map_err(|e| e.to_string())?;
    drop(conn);
    crate::autostart::set_enabled(s.autostart_enabled)?;
    Ok(())
}

#[tauri::command]
pub fn send_test_notification() -> Result<(), String> {
    crate::notifier::send_test_notification()
}

#[derive(Debug, Serialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub release_url: Option<String>,
    pub notes: Option<String>,
    pub message: String,
}

fn parse_semver(v: &str) -> (u64, u64, u64) {
    let clean = v.trim().trim_start_matches('v').split('-').next().unwrap_or("0.0.0");
    let mut parts = clean.split('.').map(|s| s.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

/// 检查 GitHub Releases 最新版本（手动点击触发，默认不后台联网）。
#[tauri::command]
pub async fn check_app_update(repo: String) -> Result<UpdateCheckResult, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let trimmed = repo.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("请填写 GitHub 仓库（如 owner/repo）或 Releases API URL".into());
    }
    let api_url = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://api.github.com/repos/{trimmed}/releases/latest")
    };
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(&api_url)
        .header("User-Agent", format!("token-usage-tracker/{current}"))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("检查更新网络失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("更新源返回 HTTP {}", resp.status().as_u16()));
    }
    let v: serde_json::Value = resp.json().await.map_err(|e| format!("解析响应失败: {e}"))?;
    let tag = v
        .get("tag_name")
        .or_else(|| v.get("version"))
        .and_then(|s| s.as_str())
        .map(|s| s.trim_start_matches('v').to_string());
    let release_url = v
        .get("html_url")
        .or_else(|| v.get("url"))
        .and_then(|s| s.as_str())
        .map(|s| s.to_string());
    let notes = v
        .get("body")
        .and_then(|s| s.as_str())
        .map(|s| s.chars().take(600).collect());

    let Some(latest) = tag else {
        return Ok(UpdateCheckResult {
            current_version: current,
            latest_version: None,
            has_update: false,
            release_url,
            notes,
            message: "未能在响应中识别版本号".into(),
        });
    };

    let has_update = parse_semver(&latest) > parse_semver(&current);
    let message = if has_update {
        format!("发现新版本 v{latest}（当前 v{current}）")
    } else {
        format!("当前已是最新版本 (v{current})")
    };
    Ok(UpdateCheckResult {
        current_version: current,
        latest_version: Some(latest),
        has_update,
        release_url,
        notes,
        message,
    })
}

/// 备份: 将当前数据库复制到 dest_path(由前端 dialog.save 给定)。
#[tauri::command]
pub fn backup_db(db: State<'_, Db>, dest_path: String) -> Result<(), String> {
    // 直接复制 db 文件(未启用 WAL 单独文件更简单; WAL 模式下主文件已含全部提交数据)
    let src = db.path.clone();
    std::fs::copy(&src, &dest_path)
        .map_err(|e| format!("备份失败: {e}"))?;
    Ok(())
}

/// 恢复: 校验源文件后覆盖当前库。Rust 端执行, 返回受影响行数提示前端刷新。
#[tauri::command]
pub fn restore_db(db: State<'_, Db>, src_path: String) -> Result<i64, String> {
    // 校验: 打开的必须是有效的 SQLite 且含 usage_record
    {
        let probe = rusqlite::Connection::open(&src_path).map_err(|e| format!("备份文件无法打开: {e}"))?;
        let has: i64 = probe
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='usage_record'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("备份文件不是有效的 Token Tracker 数据库: {e}"))?;
        if has == 0 {
            return Err("备份文件中不存在 usage_record 表".to_string());
        }
    }
    let src = db.path.clone();
    std::fs::copy(&src_path, &src).map_err(|e| format!("恢复失败: {e}"))?;
    // 记录总数
    let conn = db.lock().map_err(|e| e.to_string())?;
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM usage_record", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    Ok(n)
}

fn read_setting(conn: &rusqlite::Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM kv_settings WHERE key = ?1",
        rusqlite::params![key],
        |r| r.get(0),
    )
    .map(Some)
    .or_else(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => Ok(None),
        other => Err(other),
    })
}

fn write_setting(conn: &rusqlite::Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO kv_settings(key, value) VALUES(?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![key, value],
    )?;
    Ok(())
}
