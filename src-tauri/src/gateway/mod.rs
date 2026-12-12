//! v2.0 异步反向代理网关模块入口与生命周期管理器。

pub mod affinity;
pub mod auth;
pub mod classify;
pub mod crypto;
pub mod guard;
pub mod mcp;
pub mod protocol;
pub mod router;
pub mod server;
pub mod smooth;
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

/// 渠道连通性测试结果（若上游 /models 返回有效列表则自动附带并缓存）
#[derive(Debug, Clone, Serialize)]
pub struct ChannelPingResult {
    pub ok: bool,
    pub status_code: Option<u16>,
    pub latency_ms: u64,
    pub message: String,
    pub models: Vec<String>,
}

/// 渠道官方余额查询结果
#[derive(Debug, Clone, Serialize)]
pub struct ChannelBalanceResult {
    pub ok: bool,
    pub supported: bool,
    pub balance_text: Option<String>,
    pub currency: Option<String>,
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
            key_cursor: Arc::new(Mutex::new(std::collections::HashMap::new())),
            rounds: Arc::new(smooth::SmoothRounds::new()),
            affinity: Arc::new(affinity::Affinity::new(Arc::clone(&self.conn))),
            walk_budget_secs: server::WALK_BUDGET_SECS,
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
    /// 测速并把上游模型列表写回渠道（现有行为）。
    pub async fn ping_channel_async(&self, channel_id: i64) -> Result<ChannelPingResult, String> {
        self.probe_channel_async(channel_id, true).await
    }

    /// 只拉取上游模型列表，不写库 —— 供「导入模型」界面勾选用。
    pub async fn fetch_channel_models_async(
        &self,
        channel_id: i64,
    ) -> Result<ChannelPingResult, String> {
        self.probe_channel_async(channel_id, false).await
    }

    async fn probe_channel_async(
        &self,
        channel_id: i64,
        persist_models: bool,
    ) -> Result<ChannelPingResult, String> {
        let ch_sec = {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            store::get_channel_secret_by_id(&conn, channel_id)?
                .ok_or_else(|| "渠道不存在".to_string())?
        };
        let api_key = match ch_sec.api_key_enc {
            Some(ref enc) if !enc.is_empty() => store::decrypt_key_pool(enc)?.into_iter().next(),
            _ => None,
        };
        let has_key = api_key.is_some();
        let base = ch_sec.channel.base_url.trim_end_matches('/').to_string();
        let proto = ch_sec.channel.protocol.clone();
        let http = self.http.clone();
        let conn_arc = Arc::clone(&self.conn);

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
                        let body_text = resp.text().await.unwrap_or_default();
                        let models = parse_models_from_response(&proto, &body_text);
                        if persist_models && !models.is_empty() {
                            let guard = conn_arc.lock().unwrap_or_else(|e| e.into_inner());
                            let _ = store::update_channel_models(&guard, channel_id, &models);
                        }
                        let msg = if models.is_empty() {
                            format!("连接正常 ({url})")
                        } else {
                            format!("连接正常，发现 {} 个可用模型 ({url})", models.len())
                        };
                        ChannelPingResult {
                            ok: true,
                            status_code: Some(code),
                            latency_ms: ms,
                            message: msg,
                            models,
                        }
                    } else if !has_key && (code == 401 || code == 403) {
                        ChannelPingResult {
                            ok: true,
                            status_code: Some(code),
                            latency_ms: ms,
                            message: format!(
                                "网络可达（透传模式未托管上游 Key，上游返回 HTTP {code} 属正常）({url})"
                            ),
                            models: Vec::new(),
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
                            models: Vec::new(),
                        }
                    }
                }
                Err(e) => ChannelPingResult {
                    ok: false,
                    status_code: None,
                    latency_ms: t0.elapsed().as_millis() as u64,
                    message: format!("连接失败: {e} ({url})"),
                    models: Vec::new(),
                },
            };
            let _ = tx.send(result);
        });

        rx.await.map_err(|_| "连通性测试任务被取消".to_string())
    }

    /// 查询上游渠道官方账户余额（支持 DeepSeek / OpenRouter / 硅基流动 SiliconFlow / Moonshot Kimi）。
    pub async fn check_channel_balance_async(
        &self,
        channel_id: i64,
    ) -> Result<ChannelBalanceResult, String> {
        let ch_sec = {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            store::get_channel_secret_by_id(&conn, channel_id)?
                .ok_or_else(|| "渠道不存在".to_string())?
        };
        let Some(api_key) = ch_sec
            .api_key_enc
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(store::decrypt_key_pool)
            .transpose()?
            .and_then(|v| v.into_iter().next())
        else {
            return Ok(ChannelBalanceResult {
                ok: false,
                supported: true,
                balance_text: None,
                currency: None,
                message: "透传模式未托管上游 API Key，无法代查余额".into(),
            });
        };

        let base_low = ch_sec.channel.base_url.to_ascii_lowercase();
        let prov_low = ch_sec
            .channel
            .provider_code
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let slug_low = ch_sec.channel.slug.to_ascii_lowercase();

        let (kind, url) = if base_low.contains("deepseek.com")
            || prov_low == "deepseek"
            || slug_low == "deepseek"
        {
            ("deepseek", "https://api.deepseek.com/user/balance")
        } else if base_low.contains("openrouter.ai")
            || prov_low == "openrouter"
            || slug_low == "openrouter"
        {
            ("openrouter", "https://openrouter.ai/api/v1/credits")
        } else if base_low.contains("siliconflow")
            || prov_low == "siliconflow"
            || slug_low == "siliconflow"
        {
            ("siliconflow", "https://api.siliconflow.cn/v1/user/info")
        } else if base_low.contains("moonshot.cn")
            || prov_low == "kimi"
            || slug_low == "kimi"
        {
            ("kimi", "https://api.moonshot.cn/v1/users/me/balance")
        } else {
            return Ok(ChannelBalanceResult {
                ok: false,
                supported: false,
                balance_text: None,
                currency: None,
                message: "该厂商暂未提供标准官方余额查询接口（目前支持 DeepSeek / OpenRouter / 硅基流动 / Kimi）".into(),
            });
        };

        let http = self.http.clone();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let resp = http
                .get(url)
                .header("Authorization", format!("Bearer {api_key}"))
                .timeout(Duration::from_secs(12))
                .send()
                .await;
            let res = match resp {
                Ok(r) => {
                    let code = r.status().as_u16();
                    let body = r.text().await.unwrap_or_default();
                    if (200..300).contains(&code) {
                        parse_balance_response(kind, &body)
                    } else {
                        let detail = extract_error_snippet(&body);
                        ChannelBalanceResult {
                            ok: false,
                            supported: true,
                            balance_text: None,
                            currency: None,
                            message: if detail.is_empty() {
                                format!("查询失败 (HTTP {code})")
                            } else {
                                format!("查询失败 (HTTP {code}): {detail}")
                            },
                        }
                    }
                }
                Err(e) => ChannelBalanceResult {
                    ok: false,
                    supported: true,
                    balance_text: None,
                    currency: None,
                    message: format!("网络请求失败: {e}"),
                },
            };
            let _ = tx.send(res);
        });

        rx.await.map_err(|_| "余额查询任务被取消".to_string())
    }
}

pub fn parse_balance_response(kind: &str, body: &str) -> ChannelBalanceResult {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return ChannelBalanceResult {
            ok: false,
            supported: true,
            balance_text: None,
            currency: None,
            message: "余额响应 JSON 解析失败".into(),
        };
    };

    match kind {
        "deepseek" => {
            if let Some(infos) = v.get("balance_infos").and_then(|x| x.as_array()) {
                let mut parts = Vec::new();
                let mut primary_currency = None;
                for info in infos {
                    let cur = info.get("currency").and_then(|s| s.as_str()).unwrap_or("CNY");
                    let total = info
                        .get("total_balance")
                        .and_then(|x| x.as_str().map(|s| s.to_string()).or_else(|| x.as_f64().map(|n| format!("{n:.2}"))))
                        .unwrap_or_else(|| "0".into());
                    if primary_currency.is_none() {
                        primary_currency = Some(cur.to_string());
                    }
                    parts.push(format!("{total} {cur}"));
                }
                if !parts.is_empty() {
                    let text = parts.join(" / ");
                    return ChannelBalanceResult {
                        ok: true,
                        supported: true,
                        balance_text: Some(text.clone()),
                        currency: primary_currency,
                        message: format!("官方余额: {text}"),
                    };
                }
            }
        }
        "openrouter" => {
            if let Some(data) = v.get("data") {
                let total = data.get("total_credits").and_then(|x| x.as_f64()).unwrap_or(0.0);
                let used = data.get("total_usage").and_then(|x| x.as_f64()).unwrap_or(0.0);
                let rem = (total - used).max(0.0);
                let text = format!("${rem:.4} (已用 ${used:.4} / 总额 ${total:.2})");
                return ChannelBalanceResult {
                    ok: true,
                    supported: true,
                    balance_text: Some(text.clone()),
                    currency: Some("USD".into()),
                    message: format!("OpenRouter 余额: {text}"),
                };
            }
        }
        "siliconflow" => {
            if let Some(data) = v.get("data") {
                let total = data
                    .get("totalBalance")
                    .or_else(|| data.get("balance"))
                    .and_then(|x| x.as_str().map(|s| s.to_string()).or_else(|| x.as_f64().map(|n| format!("{n:.2}"))));
                if let Some(t) = total {
                    let text = format!("¥{t}");
                    return ChannelBalanceResult {
                        ok: true,
                        supported: true,
                        balance_text: Some(text.clone()),
                        currency: Some("CNY".into()),
                        message: format!("硅基流动余额: {text}"),
                    };
                }
            }
        }
        "kimi" => {
            if let Some(data) = v.get("data") {
                let avail = data
                    .get("available_balance")
                    .and_then(|x| x.as_f64().map(|n| format!("{n:.2}")).or_else(|| x.as_str().map(|s| s.to_string())));
                if let Some(t) = avail {
                    let text = format!("¥{t}");
                    return ChannelBalanceResult {
                        ok: true,
                        supported: true,
                        balance_text: Some(text.clone()),
                        currency: Some("CNY".into()),
                        message: format!("Kimi 可用余额: {text}"),
                    };
                }
            }
        }
        _ => {}
    }

    ChannelBalanceResult {
        ok: false,
        supported: true,
        balance_text: None,
        currency: None,
        message: "未能从响应中识别余额字段".into(),
    }
}

/// 从上游 `/models` 响应体中提取去重排序后的模型 ID 列表（兼容 OpenAI / Anthropic / Gemini）。
pub fn parse_models_from_response(proto: &str, body: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let mut seen = std::collections::BTreeSet::new();
    if proto == "gemini" {
        if let Some(arr) = v.get("models").and_then(|x| x.as_array()) {
            for item in arr {
                if let Some(name) = item.get("name").and_then(|s| s.as_str()) {
                    let id = name.strip_prefix("models/").unwrap_or(name).trim();
                    if !id.is_empty() {
                        seen.insert(id.to_string());
                    }
                }
            }
        }
    } else if let Some(arr) = v.get("data").and_then(|x| x.as_array()) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|s| s.as_str()) {
                let id = id.trim();
                if !id.is_empty() {
                    seen.insert(id.to_string());
                }
            }
        }
    } else if let Some(arr) = v.get("models").and_then(|x| x.as_array()) {
        for item in arr {
            let id_opt = item
                .get("id")
                .or_else(|| item.get("name"))
                .and_then(|s| s.as_str());
            if let Some(id) = id_opt {
                let id = id.strip_prefix("models/").unwrap_or(id).trim();
                if !id.is_empty() {
                    seen.insert(id.to_string());
                }
            }
        }
    }
    seen.into_iter().take(200).collect()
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

#[cfg(test)]
mod tests {
    use super::{parse_balance_response, parse_models_from_response};

    #[test]
    fn parse_openai_and_anthropic_models() {
        let body = r#"{"object":"list","data":[{"id":"deepseek-chat"},{"id":"deepseek-reasoner"},{"id":"deepseek-chat"}]}"#;
        let models = parse_models_from_response("openai", body);
        assert_eq!(models, vec!["deepseek-chat", "deepseek-reasoner"]);
    }

    #[test]
    fn parse_gemini_models_strips_prefix() {
        let body = r#"{"models":[{"name":"models/gemini-2.5-pro"},{"name":"models/gemini-2.5-flash"}]}"#;
        let models = parse_models_from_response("gemini", body);
        assert_eq!(models, vec!["gemini-2.5-flash", "gemini-2.5-pro"]);
    }

    #[test]
    fn parse_official_balances() {
        let ds = parse_balance_response(
            "deepseek",
            r#"{"is_available":true,"balance_infos":[{"currency":"CNY","total_balance":"42.50"}]}"#,
        );
        assert!(ds.ok);
        assert_eq!(ds.balance_text.as_deref(), Some("42.50 CNY"));

        let or = parse_balance_response(
            "openrouter",
            r#"{"data":{"total_credits":20.0,"total_usage":3.5}}"#,
        );
        assert!(or.ok);
        assert!(or.balance_text.unwrap().contains("$16.5000"));
    }
}
