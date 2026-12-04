//! v2.0 异步反向代理网关模块入口与生命周期管理器。

pub mod auth;
pub mod crypto;
pub mod guard;
pub mod protocol;
pub mod router;
pub mod server;
pub mod store;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde::Serialize;
use tokio::sync::oneshot;

use self::guard::RateLimiter;
use self::router::ChannelHealth;
use self::server::GatewayAppState;

/// 网关运行状态快照（供前端展示与兼容旧 collector_status）
#[derive(Debug, Clone, Serialize)]
pub struct GatewayStatus {
    pub running: bool,
    pub enabled: bool,
    pub bind_addr: String,
    pub port: u16,
    pub base_url: String,
    pub error: Option<String>,
}

/// 渠道连通性测试结果
#[derive(Debug, Clone, Serialize)]
pub struct ChannelPingResult {
    pub ok: bool,
    pub status_code: Option<u16>,
    pub latency_ms: u64,
    pub message: String,
}

struct RunningHandle {
    shutdown_tx: oneshot::Sender<()>,
}

/// 持有专用 Tokio 运行时与热重载能力的网关管理器
pub struct GatewayManager {
    conn: Arc<Mutex<Connection>>,
    runtime: tokio::runtime::Runtime,
    http: reqwest::Client,
    limiter: Arc<RateLimiter>,
    health: Arc<ChannelHealth>,
    running: Mutex<Option<RunningHandle>>,
    status: Mutex<GatewayStatus>,
}

impl GatewayManager {
    pub fn new(conn: Arc<Mutex<Connection>>) -> Result<Self, String> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("tut-gateway")
            .build()
            .map_err(|e| format!("初始化网关异步运行时失败: {e}"))?;

        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))?;

        let cfg = {
            let guard = conn.lock().unwrap_or_else(|e| e.into_inner());
            store::load_config(&guard)
        };

        let mgr = Self {
            conn,
            runtime,
            http,
            limiter: Arc::new(RateLimiter::default()),
            health: Arc::new(ChannelHealth::default()),
            running: Mutex::new(None),
            status: Mutex::new(GatewayStatus {
                running: false,
                enabled: cfg.enabled,
                bind_addr: cfg.bind_addr.clone(),
                port: cfg.port,
                base_url: format!("http://127.0.0.1:{}", cfg.port),
                error: None,
            }),
        };

        if cfg.enabled {
            let _ = mgr.start();
        }
        Ok(mgr)
    }

    pub fn status(&self) -> GatewayStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn stop(&self) {
        if let Some(handle) = self.running.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.shutdown_tx.send(());
        }
        let mut st = self.status.lock().unwrap_or_else(|e| e.into_inner());
        st.running = false;
    }

    pub fn start(&self) -> Result<GatewayStatus, String> {
        self.stop();

        let cfg = {
            let guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            store::load_config(&guard)
        };

        if !cfg.enabled {
            let mut st = self.status.lock().unwrap_or_else(|e| e.into_inner());
            st.running = false;
            st.enabled = false;
            st.bind_addr = cfg.bind_addr;
            st.port = cfg.port;
            st.base_url = format!("http://127.0.0.1:{}", cfg.port);
            st.error = None;
            return Ok(st.clone());
        }

        let addr = format!("{}:{}", cfg.bind_addr, cfg.port);
        let state = GatewayAppState {
            conn: Arc::clone(&self.conn),
            http: self.http.clone(),
            limiter: Arc::clone(&self.limiter),
            health: Arc::clone(&self.health),
        };
        let app = server::build_router(state);

        let bind_res = self.runtime.block_on(async {
            tokio::net::TcpListener::bind(&addr).await
        });

        match bind_res {
            Ok(listener) => {
                let bound_port = listener
                    .local_addr()
                    .map(|a| a.port())
                    .unwrap_or(cfg.port);
                let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

                self.runtime.spawn(async move {
                    let _ = axum::serve(listener, app)
                        .with_graceful_shutdown(async {
                            let _ = shutdown_rx.await;
                        })
                        .await;
                });

                *self.running.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(RunningHandle { shutdown_tx });

                let mut st = self.status.lock().unwrap_or_else(|e| e.into_inner());
                st.running = true;
                st.enabled = true;
                st.bind_addr = cfg.bind_addr.clone();
                st.port = bound_port;
                st.base_url = format!("http://127.0.0.1:{bound_port}");
                st.error = None;
                Ok(st.clone())
            }
            Err(e) => {
                let err_msg = format!("端口 {} 绑定失败: {e}", cfg.port);
                let mut st = self.status.lock().unwrap_or_else(|e| e.into_inner());
                st.running = false;
                st.enabled = cfg.enabled;
                st.bind_addr = cfg.bind_addr;
                st.port = cfg.port;
                st.base_url = format!("http://127.0.0.1:{}", cfg.port);
                st.error = Some(err_msg.clone());
                Err(err_msg)
            }
        }
    }

    pub fn reload(&self) -> Result<GatewayStatus, String> {
        self.start()
    }

    /// 渠道连通性测试（在网关专用运行时上异步执行，不阻塞主线程，检查可达性与密钥有效性）
    pub async fn ping_channel_async(&self, channel_id: i64) -> Result<ChannelPingResult, String> {
        let ch_sec = {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            store::get_channel_secret_by_id(&conn, channel_id)?
                .ok_or_else(|| "渠道不存在".to_string())?
        };
        let api_key = match ch_sec.api_key_enc {
            Some(ref enc) if !enc.is_empty() => Some(crypto::decrypt_secret(enc)?),
            _ => None,
        };
        let has_key = api_key.is_some();
        let base = ch_sec.channel.base_url.trim_end_matches('/').to_string();
        let proto = ch_sec.channel.protocol.clone();
        let http = self.http.clone();

        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let t0 = Instant::now();
            let (url, req) = match proto.as_str() {
                "anthropic" => {
                    let url = if router::base_has_version_suffix(&base) {
                        format!("{base}/models")
                    } else {
                        format!("{base}/v1/models")
                    };
                    let mut r = http
                        .get(&url)
                        .header("anthropic-version", "2023-06-01")
                        .timeout(Duration::from_secs(12));
                    if let Some(k) = api_key {
                        r = r.header("x-api-key", k);
                    }
                    (url, r)
                }
                "gemini" => {
                    let url = if router::base_has_version_suffix(&base) {
                        format!("{base}/models")
                    } else {
                        format!("{base}/v1beta/models")
                    };
                    let mut r = http.get(&url).timeout(Duration::from_secs(12));
                    if let Some(k) = api_key {
                        r = r.header("x-goog-api-key", k);
                    }
                    (url, r)
                }
                _ => {
                    let url = if router::base_has_version_suffix(&base) {
                        format!("{base}/models")
                    } else {
                        format!("{base}/v1/models")
                    };
                    let mut r = http.get(&url).timeout(Duration::from_secs(12));
                    if let Some(k) = api_key {
                        r = r.header("Authorization", format!("Bearer {k}"));
                    }
                    (url, r)
                }
            };

            let result = match req.send().await {
                Ok(resp) => {
                    let code = resp.status().as_u16();
                    let ms = t0.elapsed().as_millis() as u64;
                    if resp.status().is_success() {
                        ChannelPingResult {
                            ok: true,
                            status_code: Some(code),
                            latency_ms: ms,
                            message: format!("连接正常 ({url})"),
                        }
                    } else if !has_key && (code == 401 || code == 403) {
                        ChannelPingResult {
                            ok: true,
                            status_code: Some(code),
                            latency_ms: ms,
                            message: format!(
                                "网络可达（透传模式未托管上游 Key，上游返回 HTTP {code} 属正常）({url})"
                            ),
                        }
                    } else {
                        let body_text = resp.text().await.unwrap_or_default();
                        let detail = extract_error_snippet(&body_text);
                        let msg = if detail.is_empty() {
                            format!("上游返回 HTTP {code} ({url})")
                        } else {
                            format!("上游返回 HTTP {code}: {detail} ({url})")
                        };
                        ChannelPingResult {
                            ok: false,
                            status_code: Some(code),
                            latency_ms: ms,
                            message: msg,
                        }
                    }
                }
                Err(e) => ChannelPingResult {
                    ok: false,
                    status_code: None,
                    latency_ms: t0.elapsed().as_millis() as u64,
                    message: format!("连接失败: {e} ({url})"),
                },
            };
            let _ = tx.send(result);
        });

        rx.await.map_err(|_| "连通性测试任务被取消".to_string())
    }
}

fn extract_error_snippet(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if let Some(msg) = v
            .get("error")
            .and_then(|e| e.get("message").or_else(|| e.as_str().map(|_| e)))
            .and_then(|m| m.as_str())
            .or_else(|| v.get("message").and_then(|m| m.as_str()))
        {
            return msg.chars().take(200).collect();
        }
    }
    trimmed.chars().take(200).collect()
}

impl Drop for GatewayManager {
    fn drop(&mut self) {
        self.stop();
    }
}
