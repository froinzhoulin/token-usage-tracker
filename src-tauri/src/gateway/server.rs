//! Axum 异步反向代理网关核心处理器。
//!
//! - 兼容 `/api/v1/ping`、`/api/v1/usage`、`/doubao/*`
//! - 支持 OpenAI / Anthropic / Gemini 原生透传与用量采集
//! - 支持 OpenAI ↔ Anthropic 非流式 & SSE 流式双向转换
//! - 支持多渠道路由、模型重写、429/5xx 自动 Failover、RPM/预算风控与实时日志

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::Router;
use bytes::Bytes;
use futures_util::StreamExt;
use rusqlite::Connection;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use crate::collector::UsageReport;
use crate::domain::price::{estimate_cost_usd, price_for_model_any};
use crate::domain::records::{self, NewRecord};

use super::auth::{self, AuthContext};
use super::crypto;
use super::guard::{self, GuardDecision, RateLimiter};
use super::protocol::translate::{
    anthropic_req_to_openai, anthropic_resp_to_openai, openai_req_to_anthropic,
    openai_resp_to_anthropic, AnthropicToOpenAiStream, OpenAiToAnthropicStream,
};
use super::protocol::{
    anthropic, detect_client_protocol, gemini, inspect_request_meta, openai,
    parse_usage_by_protocol, parse_usage_from_sse, ExtractedUsage, Protocol,
};
use super::router::{self, ChannelHealth, UpstreamTarget};
use super::store::{self, NewProxyLog};

const MAX_REQ_BODY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
pub struct GatewayAppState {
    pub conn: Arc<Mutex<Connection>>,
    pub http: reqwest::Client,
    pub limiter: Arc<RateLimiter>,
    pub health: Arc<ChannelHealth>,
}

pub fn build_router(state: GatewayAppState) -> Router {
    Router::new()
        .route("/", get(handle_root))
        .route("/api/v1/ping", get(handle_ping))
        .route("/api/v1/usage", post(handle_usage_report).options(handle_options))
        .fallback(any(handle_proxy_request))
        .with_state(state)
}

fn with_cors(mut resp: Response) -> Response {
    let h = resp.headers_mut();
    h.insert(
        HeaderName::from_static("access-control-allow-origin"),
        HeaderValue::from_static("*"),
    );
    h.insert(
        HeaderName::from_static("access-control-allow-methods"),
        HeaderValue::from_static("GET, POST, PUT, DELETE, PATCH, OPTIONS"),
    );
    h.insert(
        HeaderName::from_static("access-control-allow-headers"),
        HeaderValue::from_static("*"),
    );
    resp
}

fn json_error(status: StatusCode, msg: &str) -> Response {
    let body = json!({
        "error": {
            "message": msg,
            "type": "gateway_error",
            "code": status.as_u16()
        }
    })
    .to_string();
    let resp = (
        status,
        [(
            HeaderName::from_static("content-type"),
            HeaderValue::from_static("application/json; charset=utf-8"),
        )],
        body,
    )
        .into_response();
    with_cors(resp)
}

async fn handle_options() -> Response {
    with_cors(StatusCode::NO_CONTENT.into_response())
}

async fn handle_root() -> Response {
    let body = json!({
        "service": "token-usage-tracker-gateway",
        "version": env!("CARGO_PKG_VERSION"),
        "endpoints": {
            "ping": "GET /api/v1/ping",
            "usage_report": "POST /api/v1/usage",
            "openai": "/v1/chat/completions",
            "anthropic": "/v1/messages",
            "gemini": "/gemini/v1beta/models/{model}:generateContent",
            "channel_prefix": "/p/{slug}/..."
        }
    })
    .to_string();
    with_cors(
        (
            StatusCode::OK,
            [(
                HeaderName::from_static("content-type"),
                HeaderValue::from_static("application/json; charset=utf-8"),
            )],
            body,
        )
            .into_response(),
    )
}

async fn handle_ping() -> Response {
    let body = json!({
        "ok": true,
        "service": "token-usage-tracker",
        "version": env!("CARGO_PKG_VERSION")
    })
    .to_string();
    with_cors(
        (
            StatusCode::OK,
            [(
                HeaderName::from_static("content-type"),
                HeaderValue::from_static("application/json; charset=utf-8"),
            )],
            body,
        )
            .into_response(),
    )
}

/// 兼容 v1.1.0 的 `POST /api/v1/usage` 手动/脚本上报接口
async fn handle_usage_report(State(state): State<GatewayAppState>, body: Bytes) -> Response {
    let report: UsageReport = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => return json_error(StatusCode::BAD_REQUEST, &format!("JSON 解析失败: {e}")),
    };
    let model = report.model_name.or(report.model).filter(|s| !s.trim().is_empty());
    let Some(model) = model else {
        return json_error(StatusCode::BAD_REQUEST, "缺少必填字段 model_name");
    };
    let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
    let rate: f64 = conn
        .query_row(
            "SELECT value FROM kv_settings WHERE key='usd_cny_rate'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(7.1);

    let (cost_usd, cost_source) = if let Some(u) = report.cost_usd {
        (Some(u), Some("official".to_string()))
    } else if let Some(c) = report.cost_cny {
        (Some(c / rate), Some("official".to_string()))
    } else {
        (None, None)
    };

    let rec = NewRecord {
        recorded_at: report
            .recorded_at
            .unwrap_or_else(|| chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        source: "collector".into(),
        provider_code: report.provider_code.or(report.provider),
        model_name: Some(model),
        session_id: report.session_id,
        request_id: report.request_id,
        prompt_tokens: report.prompt_tokens,
        completion_tokens: report.completion_tokens,
        cached_tokens: report.cached_tokens,
        cost_usd,
        cost_source,
        project: None,
        tags: None,
        note: report.note,
    };

    match records::insert(&conn, &rec, None) {
        Ok(Some(id)) => with_cors(
            (
                StatusCode::OK,
                [(
                    HeaderName::from_static("content-type"),
                    HeaderValue::from_static("application/json; charset=utf-8"),
                )],
                json!({"ok": true, "id": id, "deduplicated": false}).to_string(),
            )
                .into_response(),
        ),
        Ok(None) => with_cors(
            (
                StatusCode::OK,
                [(
                    HeaderName::from_static("content-type"),
                    HeaderValue::from_static("application/json; charset=utf-8"),
                )],
                json!({"ok": true, "deduplicated": true}).to_string(),
            )
                .into_response(),
        ),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &format!("入库失败: {e}")),
    }
}

/// 反向代理主入口
async fn handle_proxy_request(State(state): State<GatewayAppState>, req: Request) -> Response {
    if req.method() == Method::OPTIONS {
        return handle_options().await;
    }

    let started_at = Instant::now();
    let req_id = crypto::generate_request_id();
    let recorded_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

    let method = req.method().clone();
    let uri = req.uri().clone();
    let raw_path = uri.path().to_string();
    let query = uri.query().map(|q| q.to_string());
    let headers = req.headers().clone();

    let body_bytes = match axum::body::to_bytes(req.into_body(), MAX_REQ_BODY_BYTES).await {
        Ok(b) => b,
        Err(e) => return json_error(StatusCode::BAD_REQUEST, &format!("读取请求体失败: {e}")),
    };

    // 1. 短持锁读取配置、鉴权、风控与路由计划
    let (cfg, auth_ctx, guard_decision, requested_model, is_stream, client_proto, route_plan) = {
        let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
        let cfg = store::load_config(&conn);

        if !cfg.enabled {
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "反向代理网关当前已暂停");
        }

        let auth_ctx = match auth::authenticate(&conn, &cfg.bind_addr, &headers, query.as_deref()) {
            Ok(a) => a,
            Err((code, msg)) => {
                let status = StatusCode::from_u16(code).unwrap_or(StatusCode::UNAUTHORIZED);
                log_rejected_request(
                    &conn,
                    &req_id,
                    &recorded_at,
                    None,
                    detect_client_protocol(&raw_path).as_str(),
                    None,
                    code as i64,
                    started_at.elapsed().as_millis() as i64,
                    &msg,
                );
                return json_error(status, &msg);
            }
        };

        let guard_decision = guard::evaluate(&conn, &state.limiter, &cfg, auth_ctx.virtual_key());
        if let GuardDecision::Block(reason) = guard_decision {
            log_rejected_request(
                &conn,
                &req_id,
                &recorded_at,
                auth_ctx.virtual_key(),
                detect_client_protocol(&raw_path).as_str(),
                None,
                429,
                started_at.elapsed().as_millis() as i64,
                &reason,
            );
            return json_error(StatusCode::TOO_MANY_REQUESTS, &reason);
        }

        // 先用粗略路径识别模型，以便模型路由规则生效
        let prelim_proto = detect_client_protocol(&raw_path);
        let (req_model, is_stream) = inspect_request_meta(prelim_proto, &raw_path, &body_bytes);

        let plan = router::resolve_route(
            &conn,
            &cfg,
            &state.health,
            &raw_path,
            req_model.as_deref(),
        );
        let client_proto = detect_client_protocol(&plan.effective_path);
        let (final_model, final_stream) = if client_proto != prelim_proto {
            inspect_request_meta(client_proto, &plan.effective_path, &body_bytes)
        } else {
            (req_model, is_stream)
        };

        (
            cfg,
            auth_ctx,
            guard_decision,
            final_model,
            final_stream,
            client_proto,
            plan,
        )
    };

    if route_plan.candidates.is_empty() {
        return json_error(StatusCode::BAD_GATEWAY, "没有可用的上游渠道");
    }

    let captured_req_body = if cfg.capture_payload {
        Some(String::from_utf8_lossy(&body_bytes).to_string())
    } else {
        None
    };

    let guard_warn_note = match guard_decision {
        GuardDecision::Warn(w) => Some(w),
        _ => None,
    };

    // 2. 按优先级遍历候选渠道（支持 429/5xx/网络异常 自动 Failover）
    let mut failover_trace: Vec<String> = Vec::new();
    let total_candidates = route_plan.candidates.len();

    for (attempt_idx, target) in route_plan.candidates.iter().enumerate() {
        let is_last = attempt_idx + 1 >= total_candidates;
        let upstream_proto = Protocol::from_str(&target.protocol);
        let translated = client_proto != upstream_proto
            && matches!(
                (client_proto, upstream_proto),
                (Protocol::Anthropic, Protocol::OpenAI) | (Protocol::OpenAI, Protocol::Anthropic)
            );

        // 构造目标路径与请求体
        let (upstream_path, out_body, actual_model) = match prepare_upstream_payload(
            client_proto,
            upstream_proto,
            &route_plan.effective_path,
            &body_bytes,
            route_plan.rewrite_model.as_deref(),
            requested_model.as_deref(),
        ) {
            Ok(res) => res,
            Err(e) => {
                let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
                log_rejected_request(
                    &conn,
                    &req_id,
                    &recorded_at,
                    auth_ctx.virtual_key(),
                    client_proto.as_str(),
                    requested_model.as_deref(),
                    400,
                    started_at.elapsed().as_millis() as i64,
                    &e,
                );
                return json_error(StatusCode::BAD_REQUEST, &e);
            }
        };

        // 解析上游 API Key（优先渠道加密托管 Key，其次透传客户端 Key）
        let upstream_key = match resolve_upstream_key(target, &auth_ctx) {
            Ok(k) => k,
            Err(e) => {
                failover_trace.push(format!("{}: 密钥解密失败({e})", target.channel_name));
                if is_last {
                    return json_error(StatusCode::INTERNAL_SERVER_ERROR, &e);
                }
                continue;
            }
        };

        // 对 Gemini 清理 query 里的本地虚拟 key 参数（避免泄露给上游）
        let clean_query = if matches!(auth_ctx, AuthContext::VirtualKey(_)) {
            strip_query_key(query.as_deref())
        } else {
            query.clone()
        };
        let url = router::build_upstream_url(&target.base_url, &upstream_path, clean_query.as_deref());

        let mut req_builder = state
            .http
            .request(method.clone(), &url)
            .timeout(Duration::from_secs(target.timeout_secs));

        // 注入协议头与透传安全头
        req_builder = attach_upstream_headers(
            req_builder,
            &headers,
            upstream_proto,
            upstream_key.as_deref(),
            target.extra_headers_json.as_deref(),
        );

        if !out_body.is_empty() {
            req_builder = req_builder.body(out_body);
        }

        let upstream_resp = match req_builder.send().await {
            Ok(r) => r,
            Err(e) => {
                let err_msg = format!("{}: 网络/超时错误({e})", target.channel_name);
                failover_trace.push(err_msg.clone());
                if let Some(cid) = target.channel_id {
                    state.health.mark_unhealthy(cid, 30);
                }
                if !is_last {
                    continue;
                }
                let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
                let _ = store::insert_request_log(
                    &conn,
                    &NewProxyLog {
                        request_id: req_id,
                        recorded_at,
                        virtual_key_id: auth_ctx.virtual_key().map(|k| k.id),
                        virtual_key_name: auth_ctx.virtual_key().map(|k| k.name.clone()),
                        client_protocol: client_proto.as_str().into(),
                        upstream_protocol: upstream_proto.as_str().into(),
                        translated,
                        channel_id: target.channel_id,
                        channel_name: Some(target.channel_name.clone()),
                        requested_model,
                        actual_model,
                        status_code: 502,
                        is_stream,
                        ttft_ms: None,
                        total_ms: started_at.elapsed().as_millis() as i64,
                        error_message: Some(err_msg.clone()),
                        failover_trace,
                        req_body: captured_req_body,
                        ..Default::default()
                    },
                );
                return json_error(StatusCode::BAD_GATEWAY, &format!("上游请求失败: {err_msg}"));
            }
        };

        let status = upstream_resp.status();
        let status_u16 = status.as_u16();

        // 遇到 429 或 5xx 且还有备用渠道 → 冷却并自动 Failover
        if (status_u16 == 429 || status_u16 >= 500) && !is_last {
            failover_trace.push(format!("{}: HTTP {status_u16} 触发切换", target.channel_name));
            if let Some(cid) = target.channel_id {
                state.health.mark_unhealthy(cid, 30);
            }
            continue;
        }

        if status.is_success() {
            if let Some(cid) = target.channel_id {
                state.health.mark_healthy(cid);
            }
        }

        // 3A. 流式响应处理（SSE 实时透传或实时双向转换）
        let resp_ct = upstream_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_sse_resp =
            status.is_success() && (is_stream || resp_ct.contains("text/event-stream"));

        if is_sse_resp {
            return handle_streaming_response(
                state.clone(),
                upstream_resp,
                StreamContext {
                    req_id,
                    recorded_at,
                    started_at,
                    auth_ctx,
                    client_proto,
                    upstream_proto,
                    translated,
                    target: target.clone(),
                    requested_model,
                    actual_model,
                    failover_trace,
                    capture_payload: cfg.capture_payload,
                    captured_req_body,
                    guard_warn_note,
                },
            );
        }

        // 3B. 非流式响应处理
        let resp_headers = upstream_resp.headers().clone();
        let resp_bytes = match upstream_resp.bytes().await {
            Ok(b) => b,
            Err(e) => {
                return json_error(StatusCode::BAD_GATEWAY, &format!("读取上游响应失败: {e}"));
            }
        };

        let (final_bytes, usage) = if status.is_success() && translated {
            match (client_proto, upstream_proto) {
                (Protocol::Anthropic, Protocol::OpenAI) => {
                    match openai_resp_to_anthropic(&resp_bytes, requested_model.as_deref()) {
                        Ok(pair) => pair,
                        Err(_) => (resp_bytes.to_vec(), ExtractedUsage::default()),
                    }
                }
                (Protocol::OpenAI, Protocol::Anthropic) => {
                    match anthropic_resp_to_openai(&resp_bytes, requested_model.as_deref()) {
                        Ok(pair) => pair,
                        Err(_) => (resp_bytes.to_vec(), ExtractedUsage::default()),
                    }
                }
                _ => (resp_bytes.to_vec(), ExtractedUsage::default()),
            }
        } else {
            let u = serde_json::from_slice::<Value>(&resp_bytes)
                .ok()
                .and_then(|v| parse_usage_by_protocol(upstream_proto, &v))
                .unwrap_or_default();
            (resp_bytes.to_vec(), u)
        };

        let total_ms = started_at.elapsed().as_millis() as i64;
        let err_msg = if status.is_success() {
            guard_warn_note
        } else {
            Some(
                String::from_utf8_lossy(&resp_bytes)
                    .chars()
                    .take(400)
                    .collect(),
            )
        };

        let captured_resp = if cfg.capture_payload {
            Some(String::from_utf8_lossy(&final_bytes).to_string())
        } else {
            None
        };

        {
            let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
            let cost_usd = record_usage_and_estimate(
                &conn,
                &usage,
                actual_model.as_deref().or(requested_model.as_deref()),
                target,
                &auth_ctx,
                &req_id,
                &recorded_at,
                translated,
            );
            let _ = store::insert_request_log(
                &conn,
                &NewProxyLog {
                    request_id: req_id,
                    recorded_at,
                    virtual_key_id: auth_ctx.virtual_key().map(|k| k.id),
                    virtual_key_name: auth_ctx.virtual_key().map(|k| k.name.clone()),
                    client_protocol: client_proto.as_str().into(),
                    upstream_protocol: upstream_proto.as_str().into(),
                    translated,
                    channel_id: target.channel_id,
                    channel_name: Some(target.channel_name.clone()),
                    requested_model,
                    actual_model: usage.model.or(actual_model),
                    status_code: status_u16 as i64,
                    is_stream: false,
                    ttft_ms: Some(total_ms),
                    total_ms,
                    prompt_tokens: usage.prompt_tokens,
                    completion_tokens: usage.completion_tokens,
                    cached_tokens: usage.cached_tokens,
                    cost_usd,
                    error_message: err_msg,
                    failover_trace,
                    req_body: captured_req_body,
                    resp_body: captured_resp,
                },
            );
        }

        let mut builder = Response::builder().status(status);
        for (k, v) in resp_headers.iter() {
            let name = k.as_str().to_ascii_lowercase();
            if matches!(
                name.as_str(),
                "transfer-encoding" | "content-length" | "connection" | "content-encoding"
            ) {
                continue;
            }
            builder = builder.header(k, v);
        }
        if translated {
            builder = builder.header("content-type", "application/json; charset=utf-8");
        }
        let resp = builder
            .body(Body::from(final_bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
        return with_cors(resp);
    }

    json_error(StatusCode::BAD_GATEWAY, "所有候选上游渠道均不可用")
}

struct StreamContext {
    req_id: String,
    recorded_at: String,
    started_at: Instant,
    auth_ctx: AuthContext,
    client_proto: Protocol,
    upstream_proto: Protocol,
    translated: bool,
    target: UpstreamTarget,
    requested_model: Option<String>,
    actual_model: Option<String>,
    failover_trace: Vec<String>,
    capture_payload: bool,
    captured_req_body: Option<String>,
    guard_warn_note: Option<String>,
}

fn handle_streaming_response(
    state: GatewayAppState,
    upstream_resp: reqwest::Response,
    ctx: StreamContext,
) -> Response {
    let status = upstream_resp.status();
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(32);

    tokio::spawn(async move {
        let mut byte_stream = upstream_resp.bytes_stream();
        let mut ttft_ms: Option<i64> = None;
        let mut raw_sse_buf = String::new();
        let mut line_pending = String::new();
        let mut captured_resp = String::new();

        let mut oai_to_ant = if ctx.translated
            && ctx.client_proto == Protocol::Anthropic
            && ctx.upstream_proto == Protocol::OpenAI
        {
            Some(OpenAiToAnthropicStream::new(ctx.requested_model.as_deref()))
        } else {
            None
        };
        let mut ant_to_oai = if ctx.translated
            && ctx.client_proto == Protocol::OpenAI
            && ctx.upstream_proto == Protocol::Anthropic
        {
            Some(AnthropicToOpenAiStream::new(ctx.requested_model.as_deref()))
        } else {
            None
        };

        while let Some(chunk_res) = byte_stream.next().await {
            let Ok(chunk) = chunk_res else {
                break;
            };
            if chunk.is_empty() {
                continue;
            }
            if ttft_ms.is_none() {
                ttft_ms = Some(ctx.started_at.elapsed().as_millis() as i64);
            }

            let text = String::from_utf8_lossy(&chunk);
            if ctx.translated {
                line_pending.push_str(&text);
                while let Some(nl) = line_pending.find('\n') {
                    let line = line_pending[..nl].to_string();
                    line_pending.drain(..=nl);
                    let emitted = if let Some(st) = oai_to_ant.as_mut() {
                        st.feed_sse_line(&line)
                    } else if let Some(st) = ant_to_oai.as_mut() {
                        st.feed_sse_line(&line)
                    } else {
                        String::new()
                    };
                    if !emitted.is_empty() {
                        if ctx.capture_payload && captured_resp.len() < 65_536 {
                            captured_resp.push_str(&emitted);
                        }
                        if tx.send(Ok(Bytes::from(emitted))).await.is_err() {
                            break;
                        }
                    }
                }
            } else {
                // 原生透传流：实时零延迟发送给客户端，同时缓存文本供结束后解析 usage
                raw_sse_buf.push_str(&text);
                if ctx.capture_payload && captured_resp.len() < 65_536 {
                    captured_resp.push_str(&text);
                }
                if tx.send(Ok(chunk)).await.is_err() {
                    break;
                }
            }
        }

        // 流结束收尾（flush 转换器尾部事件）
        if let Some(st) = oai_to_ant.as_mut() {
            let tail = st.finish();
            if !tail.is_empty() {
                if ctx.capture_payload && captured_resp.len() < 65_536 {
                    captured_resp.push_str(&tail);
                }
                let _ = tx.send(Ok(Bytes::from(tail))).await;
            }
        } else if let Some(st) = ant_to_oai.as_mut() {
            let tail = st.finish();
            if !tail.is_empty() {
                if ctx.capture_payload && captured_resp.len() < 65_536 {
                    captured_resp.push_str(&tail);
                }
                let _ = tx.send(Ok(Bytes::from(tail))).await;
            }
        }

        let usage = if let Some(st) = oai_to_ant {
            st.usage
        } else if let Some(st) = ant_to_oai {
            st.usage
        } else {
            parse_usage_from_sse(ctx.upstream_proto, &raw_sse_buf)
        };

        let total_ms = ctx.started_at.elapsed().as_millis() as i64;
        let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
        let cost_usd = record_usage_and_estimate(
            &conn,
            &usage,
            ctx.actual_model
                .as_deref()
                .or(ctx.requested_model.as_deref()),
            &ctx.target,
            &ctx.auth_ctx,
            &ctx.req_id,
            &ctx.recorded_at,
            ctx.translated,
        );
        let _ = store::insert_request_log(
            &conn,
            &NewProxyLog {
                request_id: ctx.req_id,
                recorded_at: ctx.recorded_at,
                virtual_key_id: ctx.auth_ctx.virtual_key().map(|k| k.id),
                virtual_key_name: ctx.auth_ctx.virtual_key().map(|k| k.name.clone()),
                client_protocol: ctx.client_proto.as_str().into(),
                upstream_protocol: ctx.upstream_proto.as_str().into(),
                translated: ctx.translated,
                channel_id: ctx.target.channel_id,
                channel_name: Some(ctx.target.channel_name.clone()),
                requested_model: ctx.requested_model,
                actual_model: usage.model.or(ctx.actual_model),
                status_code: status.as_u16() as i64,
                is_stream: true,
                ttft_ms,
                total_ms,
                prompt_tokens: usage.prompt_tokens,
                completion_tokens: usage.completion_tokens,
                cached_tokens: usage.cached_tokens,
                cost_usd,
                error_message: ctx.guard_warn_note,
                failover_trace: ctx.failover_trace,
                req_body: ctx.captured_req_body,
                resp_body: if ctx.capture_payload {
                    Some(captured_resp)
                } else {
                    None
                },
            },
        );
    });

    let stream = ReceiverStream::new(rx);
    let resp = Response::builder()
        .status(status)
        .header("content-type", "text/event-stream; charset=utf-8")
        .header("cache-control", "no-cache")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    with_cors(resp)
}

fn prepare_upstream_payload(
    client_proto: Protocol,
    upstream_proto: Protocol,
    effective_path: &str,
    body: &[u8],
    rewrite_model: Option<&str>,
    requested_model: Option<&str>,
) -> Result<(String, Vec<u8>, Option<String>), String> {
    let actual_model = rewrite_model
        .map(|s| s.to_string())
        .or_else(|| requested_model.map(|s| s.to_string()));

    match (client_proto, upstream_proto) {
        (Protocol::Anthropic, Protocol::OpenAI) => {
            let (out, _) = anthropic_req_to_openai(body, rewrite_model)?;
            Ok(("/v1/chat/completions".to_string(), out, actual_model))
        }
        (Protocol::OpenAI, Protocol::Anthropic) => {
            let (out, _) = openai_req_to_anthropic(body, rewrite_model)?;
            Ok(("/v1/messages".to_string(), out, actual_model))
        }
        (_, Protocol::OpenAI) => {
            let is_chat = effective_path.ends_with("/chat/completions");
            let out = if body.is_empty() {
                Vec::new()
            } else {
                openai::prepare_openai_request(body, is_chat, rewrite_model)
            };
            Ok((effective_path.to_string(), out, actual_model))
        }
        (_, Protocol::Anthropic) => {
            let out = if body.is_empty() {
                Vec::new()
            } else {
                anthropic::prepare_anthropic_request(body, rewrite_model)
            };
            Ok((effective_path.to_string(), out, actual_model))
        }
        (_, Protocol::Gemini) => {
            let path = gemini::rewrite_gemini_path(effective_path, rewrite_model);
            Ok((path, body.to_vec(), actual_model))
        }
    }
}

fn resolve_upstream_key(
    target: &UpstreamTarget,
    auth_ctx: &AuthContext,
) -> Result<Option<String>, String> {
    if let Some(ref enc) = target.api_key_enc {
        if !enc.is_empty() {
            return crypto::decrypt_secret(enc).map(Some);
        }
    }
    Ok(auth_ctx.client_raw_key().map(|s| s.to_string()))
}

fn attach_upstream_headers(
    mut builder: reqwest::RequestBuilder,
    client_headers: &HeaderMap,
    upstream_proto: Protocol,
    upstream_key: Option<&str>,
    extra_headers_json: Option<&str>,
) -> reqwest::RequestBuilder {
    let mut has_anthropic_ver = false;
    for (k, v) in client_headers.iter() {
        let name = k.as_str().to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "host"
                | "content-length"
                | "connection"
                | "accept-encoding"
                | "transfer-encoding"
                | "authorization"
                | "x-api-key"
                | "x-goog-api-key"
        ) {
            continue;
        }
        if upstream_proto != Protocol::Anthropic && name.starts_with("anthropic-") {
            continue;
        }
        if name == "anthropic-version" {
            has_anthropic_ver = true;
        }
        if let Ok(val) = v.to_str() {
            builder = builder.header(k.as_str(), val);
        }
    }

    if let Some(key) = upstream_key {
        match upstream_proto {
            Protocol::OpenAI => {
                builder = builder.header("Authorization", format!("Bearer {key}"));
            }
            Protocol::Anthropic => {
                builder = builder.header("x-api-key", key);
            }
            Protocol::Gemini => {
                builder = builder.header("x-goog-api-key", key);
            }
        }
    }

    if upstream_proto == Protocol::Anthropic && !has_anthropic_ver {
        builder = builder.header("anthropic-version", "2023-06-01");
    }

    if let Some(extra) = extra_headers_json {
        if let Ok(map) = serde_json::from_str::<HashMap<String, String>>(extra) {
            for (k, v) in map {
                builder = builder.header(k, v);
            }
        }
    }
    builder
}

fn strip_query_key(query: Option<&str>) -> Option<String> {
    let q = query?;
    let kept: Vec<&str> = q
        .split('&')
        .filter(|pair| !pair.starts_with("key=") && !pair.is_empty())
        .collect();
    if kept.is_empty() {
        None
    } else {
        Some(kept.join("&"))
    }
}

#[allow(clippy::too_many_arguments)]
fn record_usage_and_estimate(
    conn: &Connection,
    usage: &ExtractedUsage,
    fallback_model: Option<&str>,
    target: &UpstreamTarget,
    auth_ctx: &AuthContext,
    req_id: &str,
    recorded_at: &str,
    translated: bool,
) -> Option<f64> {
    let model = usage.model.as_deref().or(fallback_model)?;
    if !usage.has_tokens() {
        return None;
    }
    let provider_code = router::infer_provider(target.provider_code.as_deref(), Some(model));
    let source = auth_ctx
        .virtual_key()
        .map(|k| k.source_tag.clone())
        .unwrap_or_else(|| target.source_hint.clone());
    let project = auth_ctx.virtual_key().and_then(|k| k.project.clone());
    let note = if translated {
        format!("反向代理[{} · 协议转换]", target.channel_name)
    } else {
        format!("反向代理[{}]", target.channel_name)
    };

    let dedup_id = usage
        .request_id
        .clone()
        .unwrap_or_else(|| req_id.to_string());

    let est_cost = price_for_model_any(conn, model)
        .ok()
        .flatten()
        .and_then(|p| {
            estimate_cost_usd(
                &p,
                usage.prompt_tokens,
                usage.completion_tokens,
                usage.cached_tokens,
            )
        });

    let rec = NewRecord {
        recorded_at: recorded_at.to_string(),
        source,
        provider_code,
        model_name: Some(model.to_string()),
        session_id: None,
        request_id: Some(dedup_id),
        prompt_tokens: usage.prompt_tokens,
        completion_tokens: usage.completion_tokens,
        cached_tokens: usage.cached_tokens,
        cost_usd: est_cost,
        cost_source: est_cost.map(|_| "computed".to_string()),
        project,
        tags: None,
        note: Some(note),
    };
    let _ = records::insert(conn, &rec, None);
    est_cost
}

#[allow(clippy::too_many_arguments)]
fn log_rejected_request(
    conn: &Connection,
    req_id: &str,
    recorded_at: &str,
    vkey: Option<&store::ProxyVirtualKey>,
    client_proto: &str,
    requested_model: Option<&str>,
    status_code: i64,
    total_ms: i64,
    reason: &str,
) {
    let _ = store::insert_request_log(
        conn,
        &NewProxyLog {
            request_id: req_id.to_string(),
            recorded_at: recorded_at.to_string(),
            virtual_key_id: vkey.map(|k| k.id),
            virtual_key_name: vkey.map(|k| k.name.clone()),
            client_protocol: client_proto.to_string(),
            upstream_protocol: client_proto.to_string(),
            translated: false,
            requested_model: requested_model.map(|s| s.to_string()),
            status_code,
            total_ms,
            error_message: Some(reason.to_string()),
            ..Default::default()
        },
    );
}
