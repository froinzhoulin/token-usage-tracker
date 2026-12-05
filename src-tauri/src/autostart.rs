//! 开机自动启动管理（Windows 通过当前用户 HKCU\...\Run 维护，无需管理员权限，默认关闭由用户自主开启）。

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(target_os = "windows")]
const RUN_REG_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(target_os = "windows")]
const RUN_VALUE_NAME: &str = "TokenUsageTracker";

#[cfg(target_os = "windows")]
pub fn is_enabled() -> bool {
    let out = std::process::Command::new("reg")
        .args(["query", RUN_REG_KEY, "/v", RUN_VALUE_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    matches!(out, Ok(o) if o.status.success())
}

#[cfg(not(target_os = "windows"))]
pub fn is_enabled() -> bool {
    false
}

#[cfg(target_os = "windows")]
pub fn set_enabled(enable: bool) -> Result<(), String> {
    if enable {
        let exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径: {e}"))?;
        let cmd_val = format!("\"{}\" --minimized", exe.display());
        let out = std::process::Command::new("reg")
            .args([
                "add",
                RUN_REG_KEY,
                "/v",
                RUN_VALUE_NAME,
                "/t",
                "REG_SZ",
                "/d",
                &cmd_val,
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("写入开机自启注册表失败: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("设置开机自启失败: {}", err.trim()));
        }
    } else {
        let _ = std::process::Command::new("reg")
            .args(["delete", RUN_REG_KEY, "/v", RUN_VALUE_NAME, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn set_enabled(_enable: bool) -> Result<(), String> {
    Ok(())
}
