pub mod antigravity_watcher;
pub mod autostart;
pub mod claude_code_watcher;
pub mod codex_watcher;
pub mod collector;
pub mod commands;
pub mod db;
pub mod domain;
pub mod doubao_watcher;
pub mod dsh_watcher;
pub mod gateway;
pub mod hermes_watcher;
pub mod ide_watchers;
pub mod mimo_watcher;
pub mod notifier;
pub mod proxy;
pub mod watcher_support;
pub mod workbuddy_watcher;
pub mod zcode_watcher;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, WindowEvent};

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // 初始化本地 SQLite（存放于系统应用数据目录，非程序安装目录）
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let db_path = data_dir.join("tracker.db");
            let conn = db::open(&db_path)?;
            db::migrate(&conn)?;
            let db = db::Db::new(conn, db_path.clone());
            let shared_conn = db.shared();

            // 初始化本地加密主密钥并启动 v2.0 异步反向代理网关（兼容 /api/v1/usage 与 /doubao）
            {
                let _ = gateway::crypto::init_master_key(&data_dir);
                let gw_mgr = gateway::GatewayManager::new(shared_conn)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
                app.manage(gw_mgr);
            }

            // 创建系统托盘（支持常驻后台保持反向代理与自动采集不断连）
            {
                let show_i = MenuItem::with_id(app, "tray_show", "显示主窗口", true, None::<&str>)?;
                let reload_i = MenuItem::with_id(app, "tray_reload_gw", "重载反向代理网关", true, None::<&str>)?;
                let quit_i = MenuItem::with_id(app, "tray_quit", "彻底退出", true, None::<&str>)?;
                let menu = Menu::with_items(app, &[&show_i, &reload_i, &quit_i])?;

                let mut tray_builder = TrayIconBuilder::with_id("main_tray")
                    .tooltip("Token Usage Tracker · 本地用量与安全 API 网关")
                    .menu(&menu)
                    .show_menu_on_left_click(false)
                    .on_menu_event(|app_handle, event| match event.id.as_ref() {
                        "tray_show" => {
                            if let Some(win) = app_handle.get_webview_window("main") {
                                let _ = win.unminimize();
                                let _ = win.show();
                                let _ = win.set_focus();
                            }
                        }
                        "tray_reload_gw" => {
                            if let Some(gw) = app_handle.try_state::<gateway::GatewayManager>() {
                                let _ = gw.reload();
                            }
                        }
                        "tray_quit" => {
                            app_handle.exit(0);
                        }
                        _ => {}
                    })
                    .on_tray_icon_event(|tray, event| {
                        if let TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        } = event
                        {
                            let app_handle = tray.app_handle();
                            if let Some(win) = app_handle.get_webview_window("main") {
                                let _ = win.unminimize();
                                let _ = win.show();
                                let _ = win.set_focus();
                            }
                        }
                    });
                if let Some(icon) = app.default_window_icon().cloned() {
                    tray_builder = tray_builder.icon(icon);
                }
                let _ = tray_builder.build(app);

                // 若通过开机自启 --minimized 启动，静默驻留托盘不弹窗口
                if std::env::args().any(|a| a == "--minimized") {
                    if let Some(win) = app.get_webview_window("main") {
                        let _ = win.hide();
                    }
                }
            }

            // 启动 DSH 本机用量自动检测
            {
                let dsh_home = std::env::var("DSH_HOME")
                    .ok()
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        std::env::var("HOME")
                            .ok()
                            .map(|h| std::path::PathBuf::from(h).join(".dsh"))
                    })
                    .or_else(|| {
                        std::env::var("USERPROFILE")
                            .ok()
                            .map(|h| std::path::PathBuf::from(h).join(".dsh"))
                    });
                if let Some(home) = dsh_home {
                    if home.join("storages").join("session_projcache").join("sessions").is_dir() {
                        let stop = Arc::new(AtomicBool::new(false));
                        let conn = db.shared();
                        let _ = dsh_watcher::start_watcher(
                            conn,
                            home,
                            dsh_watcher::DEFAULT_POLL_MS,
                            Arc::clone(&stop),
                        );
                        app.manage(DshWatcherState { stop });
                    }
                }
            }

            // 启动 Claude Code 本机用量自动检测(对齐 DSH watcher 体验)
            {
                let claude_home = std::env::var("CLAUDE_HOME")
                    .ok()
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        std::env::var("USERPROFILE")
                            .ok()
                            .map(|h| std::path::PathBuf::from(h).join(".claude"))
                    })
                    .or_else(|| {
                        std::env::var("HOME")
                            .ok()
                            .map(|h| std::path::PathBuf::from(h).join(".claude"))
                    });
                let mut cc_info = claude_code_watcher::WatcherInfo {
                    claude_home: String::new(),
                    started: false,
                    error: None,
                };
                if let Some(home) = claude_home {
                    cc_info.claude_home = home.display().to_string();
                    if home.join("projects").is_dir() {
                        let stop = Arc::new(AtomicBool::new(false));
                        let conn = db.shared();
                        match claude_code_watcher::start_watcher(
                            conn,
                            home.clone(),
                            claude_code_watcher::DEFAULT_POLL_MS,
                            Arc::clone(&stop),
                        ) {
                            Ok(()) => {
                                cc_info.started = true;
                                app.manage(ClaudeCodeWatcherState { stop });
                            }
                            Err(e) => cc_info.error = Some(e),
                        }
                    } else {
                        cc_info.error = Some("未找到 ~/.claude/projects 目录".into());
                    }
                } else {
                    cc_info.error = Some("未定位到 ~/.claude 路径".into());
                }
                app.manage(ClaudeCodeWatcherInfo(Arc::new(Mutex::new(Some(cc_info)))));
            }

            // 启动 Codex 本机用量自动检测(读取 ~/.codex/sessions 的 rollout jsonl)
            {
                let codex_home = std::env::var("CODEX_HOME")
                    .ok()
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        std::env::var("USERPROFILE")
                            .ok()
                            .map(|h| std::path::PathBuf::from(h).join(".codex"))
                    })
                    .or_else(|| {
                        std::env::var("HOME")
                            .ok()
                            .map(|h| std::path::PathBuf::from(h).join(".codex"))
                    });
                let mut cx_info = codex_watcher::WatcherInfo {
                    codex_home: String::new(),
                    started: false,
                    error: None,
                };
                if let Some(home) = codex_home {
                    cx_info.codex_home = home.display().to_string();
                    if home.join("sessions").is_dir() {
                        let stop = Arc::new(AtomicBool::new(false));
                        let conn = db.shared();
                        match codex_watcher::start_watcher(
                            conn,
                            home.clone(),
                            codex_watcher::DEFAULT_POLL_MS,
                            Arc::clone(&stop),
                        ) {
                            Ok(()) => {
                                cx_info.started = true;
                                app.manage(CodexWatcherState { stop });
                            }
                            Err(e) => cx_info.error = Some(e),
                        }
                    } else {
                        cx_info.error = Some("未找到 ~/.codex/sessions 目录".into());
                    }
                } else {
                    cx_info.error = Some("未定位到 ~/.codex 路径".into());
                }
                app.manage(CodexWatcherInfo(Arc::new(Mutex::new(Some(cx_info)))));
            }

            // 启动 WorkBuddy 本机用量自动检测(读取 ~/.workbuddy/projects 的会话 jsonl)
            {
                let wb_home = std::env::var("WORKBUDDY_HOME")
                    .ok()
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        std::env::var("USERPROFILE")
                            .ok()
                            .map(|h| std::path::PathBuf::from(h).join(".workbuddy"))
                    })
                    .or_else(|| {
                        std::env::var("HOME")
                            .ok()
                            .map(|h| std::path::PathBuf::from(h).join(".workbuddy"))
                    });
                let mut wb_info = workbuddy_watcher::WatcherInfo {
                    workbuddy_home: String::new(),
                    started: false,
                    error: None,
                };
                if let Some(home) = wb_home {
                    wb_info.workbuddy_home = home.display().to_string();
                    if home.join("projects").is_dir() {
                        let stop = Arc::new(AtomicBool::new(false));
                        let conn = db.shared();
                        match workbuddy_watcher::start_watcher(
                            conn,
                            home.clone(),
                            workbuddy_watcher::DEFAULT_POLL_MS,
                            Arc::clone(&stop),
                        ) {
                            Ok(()) => {
                                wb_info.started = true;
                                app.manage(WorkBuddyWatcherState { stop });
                            }
                            Err(e) => wb_info.error = Some(e),
                        }
                    } else {
                        wb_info.error = Some("未找到 ~/.workbuddy/projects 目录".into());
                    }
                } else {
                    wb_info.error = Some("未定位到 ~/.workbuddy 路径".into());
                }
                app.manage(WorkBuddyWatcherInfo(Arc::new(Mutex::new(Some(wb_info)))));
            }

            // 启动 Hermes Agent 本机用量自动检测(读取 state.db 的累计用量, 水位线取增量)。
            // 线程常驻并每轮重新读设置: 免安装版在设置页指定数据目录后无需重启即可生效。
            {
                let stop = Arc::new(AtomicBool::new(false));
                let conn = db.shared();
                let start_error = match hermes_watcher::start_watcher(
                    conn,
                    hermes_watcher::DEFAULT_POLL_MS,
                    Arc::clone(&stop),
                ) {
                    Ok(()) => None,
                    Err(e) => Some(e),
                };
                app.manage(HermesWatcherState { stop, start_error });
            }

            // 启动 MiMo Code 本机用量自动检测(读取 mimocode.db 的 assistant 消息 tokens)。
            {
                let stop = Arc::new(AtomicBool::new(false));
                let conn = db.shared();
                let start_error = match mimo_watcher::start_watcher(
                    conn,
                    mimo_watcher::DEFAULT_POLL_MS,
                    Arc::clone(&stop),
                ) {
                    Ok(()) => None,
                    Err(e) => Some(e),
                };
                app.manage(MimoWatcherState { stop, start_error });
            }

            // 启动 ZCode 本机用量自动检测(读取 db.sqlite 的 model_usage)。
            {
                let stop = Arc::new(AtomicBool::new(false));
                let conn = db.shared();
                let start_error = match zcode_watcher::start_watcher(
                    conn,
                    zcode_watcher::DEFAULT_POLL_MS,
                    Arc::clone(&stop),
                ) {
                    Ok(()) => None,
                    Err(e) => Some(e),
                };
                app.manage(ZcodeWatcherState { stop, start_error });
            }

            // 启动豆包本机检测(支持 Agent 轨迹自动检测 + 明文 JSONL + 火山方舟透明代理专用通道)。
            {
                let stop = Arc::new(AtomicBool::new(false));
                let conn = db.shared();
                let start_error = match doubao_watcher::start_watcher(
                    conn,
                    doubao_watcher::DEFAULT_POLL_MS,
                    Arc::clone(&stop),
                ) {
                    Ok(()) => None,
                    Err(e) => Some(e),
                };
                app.manage(DoubaoWatcherState { stop, start_error });
            }

            // 启动 Antigravity 本机用量自动检测(读取 ~/.gemini/antigravity/brain/*/logs/transcript.jsonl)。
            {
                let stop = Arc::new(AtomicBool::new(false));
                let conn = db.shared();
                let start_error = match antigravity_watcher::start_watcher(
                    conn,
                    antigravity_watcher::DEFAULT_POLL_MS,
                    Arc::clone(&stop),
                ) {
                    Ok(()) => None,
                    Err(e) => Some(e),
                };
                app.manage(AntigravityWatcherState { stop, start_error });
            }

            // 启动 Qoder / Trae / Cursor 本机用量自动检测(只读 SQLite + JSONL)。
            {
                let stop = Arc::new(AtomicBool::new(false));
                let start_error = ide_watchers::start_watcher(
                    ide_watchers::IdeKind::Qoder,
                    db.shared(),
                    ide_watchers::DEFAULT_POLL_MS,
                    Arc::clone(&stop),
                )
                .err();
                app.manage(QoderWatcherState { stop, start_error });
            }
            {
                let stop = Arc::new(AtomicBool::new(false));
                let start_error = ide_watchers::start_watcher(
                    ide_watchers::IdeKind::Trae,
                    db.shared(),
                    ide_watchers::DEFAULT_POLL_MS,
                    Arc::clone(&stop),
                )
                .err();
                app.manage(TraeWatcherState { stop, start_error });
            }
            {
                let stop = Arc::new(AtomicBool::new(false));
                let start_error = ide_watchers::start_watcher(
                    ide_watchers::IdeKind::Cursor,
                    db.shared(),
                    ide_watchers::DEFAULT_POLL_MS,
                    Arc::clone(&stop),
                )
                .err();
                app.manage(CursorWatcherState { stop, start_error });
            }

            app.manage(db);

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let close_to_tray = window
                    .app_handle()
                    .try_state::<db::Db>()
                    .and_then(|db| {
                        let conn = db.lock().ok()?;
                        conn.query_row(
                            "SELECT value FROM kv_settings WHERE key = 'close_to_tray'",
                            [],
                            |r| r.get::<_, String>(0),
                        )
                        .ok()
                    })
                    .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
                    .unwrap_or(true);
                if close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::collector_status::collector_status,
            commands::health::health,
            commands::records::list_records,
            commands::records::add_record,
            commands::records::update_record,
            commands::records::delete_record,
            commands::stats::usage_overview,
            commands::stats::usage_trend,
            commands::stats::usage_distribution,
            commands::stats::dashboard,
            commands::stats::analytics_insights,
            commands::stats::session_timeline,
            commands::stats::usage_hourly_trend,
            commands::stats::known_models,
            commands::price::list_prices,
            commands::price::upsert_custom_price,
            commands::price::recompute_missing_costs,
            commands::price::sync_prices_from_url,
            commands::import_::preview_csv,
            commands::import_::import_csv,
            commands::export::export_data,
            commands::export::write_text_file,
            commands::export::write_binary_file,
            commands::settings::get_settings,
            commands::settings::set_settings,
            commands::settings::send_test_notification,
            commands::settings::check_app_update,
            commands::settings::backup_db,
            commands::settings::restore_db,
            commands::agent_config::agent_config_status,
            commands::agent_config::agent_apply_config,
            commands::agent_config::agent_rollback_config,
            commands::agent_config::agent_set_model,
            commands::claude_code::claude_code_status,
            commands::codex::codex_status,
            commands::workbuddy::workbuddy_status,
            commands::hermes::hermes_status,
            commands::mimo::mimo_status,
            commands::zcode::zcode_status,
            commands::doubao::doubao_status,
            commands::antigravity::antigravity_status,
            commands::ide::qoder_status,
            commands::ide::trae_status,
            commands::ide::cursor_status,
            commands::gateway::gateway_status,
            commands::gateway::gateway_get_config,
            commands::gateway::gateway_save_config,
            commands::gateway::gateway_reload,
            commands::gateway::gateway_metrics,
            commands::gateway::gateway_channel_health,
            commands::gateway::gateway_list_channels,
            commands::gateway::gateway_upsert_channel,
            commands::gateway::gateway_delete_channel,
            commands::gateway::gateway_ping_channel,
            commands::gateway::gateway_check_balance,
            commands::gateway::gateway_list_routes,
            commands::gateway::gateway_upsert_route,
            commands::gateway::gateway_delete_route,
            commands::gateway::gateway_list_groups,
            commands::gateway::gateway_upsert_group,
            commands::gateway::gateway_delete_group,
            commands::gateway::gateway_fetch_channel_models,
            commands::gateway::gateway_list_virtual_keys,
            commands::gateway::gateway_create_virtual_key,
            commands::gateway::gateway_update_virtual_key,
            commands::gateway::gateway_delete_virtual_key,
            commands::gateway::gateway_list_logs,
            commands::gateway::gateway_get_log_detail,
            commands::gateway::gateway_clear_logs,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

/// collector 运行状态(managed state)
pub struct CollectorState {
    pub info: Arc<Mutex<Option<collector::CollectorInfo>>>,
    pub stop: Arc<AtomicBool>,
}

impl Drop for CollectorState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// DSH watcher 运行状态(managed state)
pub struct DshWatcherState {
    pub stop: Arc<AtomicBool>,
}

impl Drop for DshWatcherState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Claude Code watcher 运行状态(managed state)
pub struct ClaudeCodeWatcherState {
    pub stop: Arc<AtomicBool>,
}

impl Drop for ClaudeCodeWatcherState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Claude Code watcher 启动信息(供前端展示)
pub struct ClaudeCodeWatcherInfo(pub Arc<Mutex<Option<claude_code_watcher::WatcherInfo>>>);

/// Codex watcher 运行状态(managed state)
pub struct CodexWatcherState {
    pub stop: Arc<AtomicBool>,
}

impl Drop for CodexWatcherState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Codex watcher 启动信息(供前端展示)
pub struct CodexWatcherInfo(pub Arc<Mutex<Option<codex_watcher::WatcherInfo>>>);

/// WorkBuddy watcher 运行状态(managed state)
pub struct WorkBuddyWatcherState {
    pub stop: Arc<AtomicBool>,
}

impl Drop for WorkBuddyWatcherState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// WorkBuddy watcher 启动信息(供前端展示)
pub struct WorkBuddyWatcherInfo(pub Arc<Mutex<Option<workbuddy_watcher::WatcherInfo>>>);

/// Hermes Agent watcher 运行状态(managed state)
pub struct HermesWatcherState {
    pub stop: Arc<AtomicBool>,
    /// 线程启动失败原因(None = 线程在跑)
    pub start_error: Option<String>,
}

impl Drop for HermesWatcherState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// MiMo Code watcher 运行状态(managed state)
pub struct MimoWatcherState {
    pub stop: Arc<AtomicBool>,
    /// 线程启动失败原因(None = 线程在跑)
    pub start_error: Option<String>,
}

impl Drop for MimoWatcherState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// ZCode watcher 运行状态(managed state)
pub struct ZcodeWatcherState {
    pub stop: Arc<AtomicBool>,
    /// 线程启动失败原因(None = 线程在跑)
    pub start_error: Option<String>,
}

impl Drop for ZcodeWatcherState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// 豆包 watcher 运行状态(managed state)
pub struct DoubaoWatcherState {
    pub stop: Arc<AtomicBool>,
    /// 线程启动失败原因(None = 线程在跑)
    pub start_error: Option<String>,
}

impl Drop for DoubaoWatcherState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Antigravity watcher 运行状态(managed state)
pub struct AntigravityWatcherState {
    pub stop: Arc<AtomicBool>,
    pub start_error: Option<String>,
}

impl Drop for AntigravityWatcherState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Qoder watcher 运行状态(managed state)
pub struct QoderWatcherState {
    pub stop: Arc<AtomicBool>,
    pub start_error: Option<String>,
}

impl Drop for QoderWatcherState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Trae watcher 运行状态(managed state)
pub struct TraeWatcherState {
    pub stop: Arc<AtomicBool>,
    pub start_error: Option<String>,
}

impl Drop for TraeWatcherState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Cursor watcher 运行状态(managed state)
pub struct CursorWatcherState {
    pub stop: Arc<AtomicBool>,
    pub start_error: Option<String>,
}

impl Drop for CursorWatcherState {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
