//! 系统原生桌面通知（预算预警 / Failover 故障切换通知），带冷却去重与后台非阻塞派发。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::Connection;

const DEFAULT_COOLDOWN_SECS: u64 = 300;

static COOLDOWN_MAP: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

fn cooldown_map() -> &'static Mutex<HashMap<String, Instant>> {
    COOLDOWN_MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn should_send(dedup_key: Option<&str>) -> bool {
    let Some(key) = dedup_key.filter(|k| !k.is_empty()) else {
        return true;
    };
    let mut map = cooldown_map().lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if let Some(&until) = map.get(key) {
        if now < until {
            return false;
        }
    }
    map.insert(key.to_string(), now + Duration::from_secs(DEFAULT_COOLDOWN_SECS));
    true
}

pub fn is_notify_enabled(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT value FROM kv_settings WHERE key = 'notify_enabled'",
        [],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
    .unwrap_or(true)
}

/// 若用户开启了桌面通知且未在冷却期内，后台非阻塞弹出系统通知。
pub fn notify_if_enabled(conn: &Connection, dedup_key: Option<&str>, title: &str, body: &str) {
    if !is_notify_enabled(conn) {
        return;
    }
    if !should_send(dedup_key) {
        return;
    }
    let title = title.to_string();
    let body = body.to_string();
    std::thread::spawn(move || {
        let _ = dispatch_os_notification(&title, &body);
    });
}

/// 立即发送一条测试通知（不受冷却去重限制）。
pub fn send_test_notification() -> Result<(), String> {
    std::thread::spawn(|| {
        let _ = dispatch_os_notification(
            "Token Usage Tracker",
            "桌面通知预警已就绪：当预算超限或上游通道触发 Failover 时将及时提醒你。",
        );
    });
    Ok(())
}

#[cfg(target_os = "windows")]
fn escape_ps_single(s: &str) -> String {
    s.replace('\'', "''").replace('\r', " ").replace('\n', " ")
}

#[cfg(target_os = "windows")]
fn dispatch_os_notification(title: &str, body: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let t = escape_ps_single(title);
    let b = escape_ps_single(body);
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; \
         Add-Type -AssemblyName System.Drawing; \
         $n = New-Object System.Windows.Forms.NotifyIcon; \
         $n.Icon = [System.Drawing.SystemIcons]::Information; \
         $n.BalloonTipTitle = '{t}'; \
         $n.BalloonTipText = '{b}'; \
         $n.Visible = $true; \
         $n.ShowBalloonTip(5000); \
         Start-Sleep -Milliseconds 5500; \
         $n.Dispose();"
    );

    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn dispatch_os_notification(_title: &str, _body: &str) -> Result<(), String> {
    Ok(())
}
