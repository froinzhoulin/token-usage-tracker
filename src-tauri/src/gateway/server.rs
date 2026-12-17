//! Axum 异步反向代理网关核心处理器。
//!
//! - 兼容 `/api/v1/ping`、`/api/v1/usage`、`/doubao/*`
//! - 支持 OpenAI / Anthropic / Gemini 原生透传与用量采集
//! - 支持 OpenAI ↔ Anthropic 非流式 & SSE 流式双向转换
//! - 支持多渠道路由、模型重写、429/5xx 自动 Failover、RPM/预算风控与实时日志

use std::collections::HashMap;
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::Router;
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use rusqlite::Connection;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use crate::collector::UsageReport;
use crate::domain::price::{estimate_cost_usd, price_for_model_any};
use crate::domain::records::{self, NewRecord};

use super::affinity::{self, Affinity};
use super::auth::{self, AuthContext};
use super::classify::{self, Verdict};
use super::crypto;
use super::guard::{self, GuardDecision, RateLimiter};
use super::protocol::translate::{
    anthropic_req_to_openai, anthropic_resp_to_openai, gemini_resp_to_openai,
    openai_req_to_anthropic, openai_req_to_gemini, openai_resp_to_anthropic,
    AnthropicToOpenAiStream, GeminiToOpenAiStream, OpenAiToAnthropicStream,
};
use super::protocol::{
    anthropic, detect_client_protocol, gemini, inspect_request_meta, openai,
    parse_usage_by_protocol, parse_usage_from_sse, ExtractedUsage, Protocol,
};
use super::router::{self, ChannelHealth, RoutePlan, UpstreamTarget};
use super::smooth::SmoothRounds;
use super::store::{self, NewProxyLog};

const MAX_REQ_BODY_BYTES: usize = 16 * 1024 * 1024;

/// 串行尝试候选渠道的总预算（秒）。低于客户端 600 秒放弃的时间：
/// 预算耗尽时由网关报错并说明是预算耗尽，而不是让客户端先超时、冤枉某个渠道。
pub const WALK_BUDGET_SECS: u64 = 540;

/// 剩余预算不到这么久就不再发起新的尝试。
const MIN_BUDGET_LEFT: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct GatewayAppState {
    pub conn: Arc<Mutex<Connection>>,
    pub http: reqwest::Client,
    pub limiter: Arc<RateLimiter>,
    pub health: Arc<ChannelHealth>,
    pub key_cursor: Arc<Mutex<HashMap<i64, usize>>>,
    /// 平滑加权轮询的轮次状态（按路由/渠道分池）
    pub rounds: Arc<SmoothRounds>,
    /// 会话亲和记录（与网关共享同一个连接）
    pub affinity: Arc<Affinity>,
    /// 串行尝试候选渠道的总预算（秒）
    pub walk_budget_secs: u64,
}

pub fn build_router(state: GatewayAppState) -> Router {
    Router::new()
        .route("/", get(handle_root))
        .route("/api/v1/ping", get(handle_ping))
        .route("/api/v1/usage", post(handle_usage_report).options(handle_options))
        .route("/mcp", post(handle_mcp_rpc).options(handle_options))
        .route("/v1/models", get(handle_list_models).options(handle_options))
        .route("/models", get(handle_list_models).options(handle_options))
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
            "mcp": "POST /mcp",
            "models": "GET /v1/models",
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

/// 内置只读 MCP Server 端点（`POST /mcp`，遵循 JSON-RPC 2.0）
async fn handle_mcp_rpc(State(state): State<GatewayAppState>, req: Request) -> Response {
    let headers = req.headers().clone();
    let query = req.uri().query().map(|q| q.to_string());
    let body = match axum::body::to_bytes(req.into_body(), 1024 * 1024).await {
        Ok(b) => b,
        Err(e) => return json_error(StatusCode::BAD_REQUEST, &format!("读取请求体失败: {e}")),
    };
    let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = store::load_config(&conn);
    if let Err((code, msg)) = auth::authenticate(&conn, &cfg.bind_addr, &headers, query.as_deref()) {
        let status = StatusCode::from_u16(code).unwrap_or(StatusCode::UNAUTHORIZED);
        return json_error(status, &msg);
    }
    let resp_val = super::mcp::handle_rpc(&conn, &body);
    with_cors(
        (
            StatusCode::OK,
            [(
                HeaderName::from_static("content-type"),
                HeaderValue::from_static("application/json; charset=utf-8"),
            )],
            resp_val.to_string(),
        )
            .into_response(),
    )
}

/// 聚合 `GET /v1/models`：汇总已启用渠道缓存的模型与精确路由模型，供 OpenCode/Cursor/Cline 等 Agent 自动发现。
/// 若本地尚未配置任何渠道模型，则回退透传到上游。
async fn handle_list_models(State(state): State<GatewayAppState>, req: Request) -> Response {
    let headers = req.headers().clone();
    let query = req.uri().query().map(|q| q.to_string());

    let aggregated: Result<Vec<(String, String)>, Response> = {
        let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
        let cfg = store::load_config(&conn);
        if !cfg.enabled {
            Err(json_error(StatusCode::SERVICE_UNAVAILABLE, "反向代理网关当前已暂停"))
        } else {
            match auth::authenticate(&conn, &cfg.bind_addr, &headers, query.as_deref()) {
                Err((code, msg)) => {
                    let status = StatusCode::from_u16(code).unwrap_or(StatusCode::UNAUTHORIZED);
                    Err(json_error(status, &msg))
                }
                Ok(auth_ctx) => {
                    let allowed_patterns: Vec<String> = auth_ctx
                        .virtual_key()
                        .map(|vk| vk.allowed_models.clone())
                        .unwrap_or_default();
                    let channels = store::list_channels(&conn).unwrap_or_default();
                    let routes = store::list_routes(&conn).unwrap_or_default();
                    let mut seen = std::collections::BTreeMap::<String, String>::new();

                    for ch in channels.iter().filter(|c| c.enabled) {
                        let owner = ch
                            .provider_code
                            .clone()
                            .unwrap_or_else(|| ch.slug.clone());
                        for m in &ch.models {
                            let id = m.trim();
                            if !id.is_empty() {
                                seen.entry(id.to_string()).or_insert_with(|| owner.clone());
                            }
                        }
                    }
                    // 路由组以 group/<slug> 的形式对外可见
                    for g in store::list_groups(&conn).unwrap_or_default() {
                        if g.enabled && !g.members.is_empty() {
                            seen.entry(format!("group/{}", g.slug))
                                .or_insert_with(|| "group".to_string());
                        }
                    }
                    for rt in routes.iter().filter(|r| r.enabled) {
                        if rt.match_type == "model_exact" {
                            let id = rt.match_pattern.trim();
                            if !id.is_empty() {
                                seen.entry(id.to_string()).or_insert_with(|| "route".to_string());
                            }
                        }
                        if let Some(ref rw) = rt.rewrite_model {
                            let id = rw.trim();
                            if !id.is_empty() {
                                seen.entry(id.to_string()).or_insert_with(|| "route".to_string());
                            }
                        }
                    }
                    let filtered: Vec<(String, String)> = if allowed_patterns.is_empty() {
                        seen.into_iter().collect()
                    } else {
                        seen.into_iter()
                            .filter(|(id, _)| {
                                allowed_patterns
                                    .iter()
                                    .any(|pat| router::glob_match(pat, id))
                            })
                            .collect()
                    };
                    Ok(filtered)
                }
            }
        }
    };

    match aggregated {
        Err(resp) => resp,
        Ok(items) if !items.is_empty() => {
            let now = chrono::Utc::now().timestamp();
            let data: Vec<Value> = items
                .into_iter()
                .map(|(id, owned_by)| {
                    json!({
                        "id": id,
                        "object": "model",
                        "created": now,
                        "owned_by": owned_by,
                    })
                })
                .collect();
            let body = json!({
                "object": "list",
                "data": data,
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
        Ok(_) => handle_proxy_request(State(state), req).await,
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

    // 这次请求属于哪个对话（识别不出就不做亲和）
    let conv = affinity::identify(&headers, &body_bytes);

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
                    Some("rejected"),
                    Some("未进入路由：鉴权失败"),
                );
                return json_error(status, &msg);
            }
        };

        let guard_decision = guard::evaluate(&conn, &state.limiter, &cfg, auth_ctx.virtual_key());
        if let GuardDecision::Block(reason) = guard_decision {
            let dedup = format!(
                "guard_block:{}",
                auth_ctx.virtual_key().map(|k| k.id).unwrap_or(0)
            );
            crate::notifier::notify_if_enabled(
                &conn,
                Some(&dedup),
                "Token Usage Tracker · 预算/限流已拦截",
                &reason,
            );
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
                Some("rejected"),
                Some("未进入路由：预算/限流拦截"),
            );
            return json_error(StatusCode::TOO_MANY_REQUESTS, &reason);
        }
        if let GuardDecision::Warn(ref warn_msg) = guard_decision {
            let dedup = format!(
                "guard_warn:{}",
                auth_ctx.virtual_key().map(|k| k.id).unwrap_or(0)
            );
            crate::notifier::notify_if_enabled(
                &conn,
                Some(&dedup),
                "Token Usage Tracker · 预算预警",
                warn_msg,
            );
        }

        // 先用粗略路径识别模型，以便模型路由规则生效
        let prelim_proto = detect_client_protocol(&raw_path);
        let (req_model, is_stream) = inspect_request_meta(prelim_proto, &raw_path, &body_bytes);

        let plan = router::resolve_route(
            &conn,
            &cfg,
            &state.health,
            &state.rounds,
            &raw_path,
            req_model.as_deref(),
            conv.as_ref(),
            &recorded_at,
        );
        let client_proto = detect_client_protocol(&plan.effective_path);
        let (final_model, final_stream) = if client_proto != prelim_proto {
            inspect_request_meta(client_proto, &plan.effective_path, &body_bytes)
        } else {
            (req_model, is_stream)
        };

        // 虚拟 Key 模型白名单校验（allowed_models 非空时启用，支持精确名与 * 通配符）
        if let Some(vk) = auth_ctx.virtual_key() {
            if !vk.allowed_models.is_empty() {
                if let Some(ref m) = final_model {
                    if !model_allowed(vk, Some(m)) {
                        let msg = format!(
                            "虚拟 Key「{}」未授权调用模型 {}（白名单: {}）",
                            vk.name,
                            m,
                            vk.allowed_models.join(", ")
                        );
                        log_rejected_request(
                            &conn,
                            &req_id,
                            &recorded_at,
                            Some(vk),
                            client_proto.as_str(),
                            Some(m.as_str()),
                            403,
                            started_at.elapsed().as_millis() as i64,
                            &msg,
                            Some(plan.how.code()),
                            Some(&route_reason(&plan, None, 0)),
                        );
                        return json_error(StatusCode::FORBIDDEN, &msg);
                    }
                }
            }
        }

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
        let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
        log_rejected_request(
            &conn,
            &req_id,
            &recorded_at,
            auth_ctx.virtual_key(),
            client_proto.as_str(),
            requested_model.as_deref(),
            502,
            started_at.elapsed().as_millis() as i64,
            "没有可用的上游渠道",
            Some(route_plan.how.code()),
            Some(&route_reason(&route_plan, None, 0)),
        );
        return json_error(StatusCode::BAD_GATEWAY, "没有可用的上游渠道");
    }

    // 虚拟 Key 允许的渠道白名单过滤（候选取走后 route_plan 仍要留着记选路原因）
    let mut route_plan = route_plan;
    let mut candidates: Vec<UpstreamTarget> = {
        let all = std::mem::take(&mut route_plan.candidates);
        match auth_ctx.virtual_key() {
            Some(vk) if !vk.allowed_channel_ids.is_empty() => {
                let filtered: Vec<UpstreamTarget> = all
                    .into_iter()
                    .filter(|t| {
                        t.channel_id
                            .map(|cid| vk.allowed_channel_ids.contains(&cid))
                            .unwrap_or(false)
                    })
                    .collect();
                if filtered.is_empty() {
                    let msg = format!(
                        "虚拟 Key「{}」未授权访问当前路由匹配的渠道",
                        vk.name
                    );
                    let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
                    log_rejected_request(
                        &conn,
                        &req_id,
                        &recorded_at,
                        Some(vk),
                        client_proto.as_str(),
                        requested_model.as_deref(),
                        403,
                        started_at.elapsed().as_millis() as i64,
                        &msg,
                        Some(route_plan.how.code()),
                        Some(&route_reason(&route_plan, None, 0)),
                    );
                    return json_error(StatusCode::FORBIDDEN, &msg);
                }
                filtered
            }
            _ => all,
        }
    };

    // 保留对客户端模型名的限制，并对每个候选实际使用的模型执行同一白名单。
    let model_restricted_key = auth_ctx
        .virtual_key()
        .filter(|key| !key.allowed_models.is_empty());
    if let Some(vk) = model_restricted_key {
        candidates.retain(|target| {
            let model = route_plan.rewrite_for(target).or(requested_model.as_deref());
            model_allowed(vk, model)
        });
        if candidates.is_empty() {
            let msg = format!("虚拟 Key「{}」未授权调用当前路由的上游模型", vk.name);
            let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
            log_rejected_request(
                &conn,
                &req_id,
                &recorded_at,
                Some(vk),
                client_proto.as_str(),
                requested_model.as_deref(),
                403,
                started_at.elapsed().as_millis() as i64,
                &msg,
                Some(route_plan.how.code()),
                Some(&route_reason(&route_plan, None, 0)),
            );
            return json_error(StatusCode::FORBIDDEN, &msg);
        }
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

    let ctx = RequestContext {
        req_id,
        recorded_at,
        auth_ctx,
        client_proto,
        requested_model,
        is_stream,
        capture_payload: cfg.capture_payload,
        captured_req_body,
        guard_warn_note,
        plan: route_plan,
    };

    // 2. 按优先级遍历候选渠道（同渠道多 Key 轮询 + 失败分类驱动的换 Key / 换渠道 / 冷却）
    let mut failover_trace: Vec<String> = Vec::new();
    let total_candidates = candidates.len();
    let walk_budget = Duration::from_secs(state.walk_budget_secs);
    // 上游没答上来的最后一个候选（如实转告它的错误时用）
    let mut last_failure: Option<LastFailure> = None;

    'walk: for (attempt_idx, target) in candidates.iter().enumerate() {
        let is_last_channel = attempt_idx + 1 >= total_candidates;
        let upstream_proto = Protocol::from_str(&target.protocol);
        let translated = ctx.client_proto != upstream_proto
            && matches!(
                (ctx.client_proto, upstream_proto),
                (Protocol::Anthropic, Protocol::OpenAI)
                    | (Protocol::OpenAI, Protocol::Anthropic)
                    | (Protocol::OpenAI, Protocol::Gemini)
                    | (Protocol::Anthropic, Protocol::Gemini)
            );

        // 组级总预算：串行尝试不能无限拖下去。预算耗尽时由网关报错并说明是预算耗尽，
        // 而不是让客户端先超时、冤枉某个渠道。
        let budget_left = walk_budget.saturating_sub(started_at.elapsed());
        if attempt_idx > 0 && budget_left < MIN_BUDGET_LEFT {
            let msg = format!(
                "在 {} 秒总预算内没有候选渠道应答（已尝试 {} 个）：{}",
                state.walk_budget_secs,
                attempt_idx,
                failover_trace.join(" | ")
            );
            let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
            let _ = store::insert_request_log(
                &conn,
                &NewProxyLog {
                    request_id: ctx.req_id.clone(),
                    recorded_at: ctx.recorded_at.clone(),
                    virtual_key_id: ctx.auth_ctx.virtual_key().map(|k| k.id),
                    virtual_key_name: ctx.auth_ctx.virtual_key().map(|k| k.name.clone()),
                    client_protocol: ctx.client_proto.as_str().into(),
                    upstream_protocol: upstream_proto.as_str().into(),
                    translated,
                    channel_id: target.channel_id,
                    channel_name: Some(target.channel_name.clone()),
                    requested_model: ctx.requested_model.clone(),
                    status_code: 504,
                    is_stream: ctx.is_stream,
                    ttft_ms: None,
                    total_ms: started_at.elapsed().as_millis() as i64,
                    error_message: Some(msg.clone()),
                    failover_trace: std::mem::take(&mut failover_trace),
                    route_code: Some(ctx.plan.how.code().to_string()),
                    route_reason: Some(route_reason(&ctx.plan, None, attempt_idx)),
                    req_body: ctx.captured_req_body.clone(),
                    ..Default::default()
                },
            );
            return json_error(StatusCode::GATEWAY_TIMEOUT, &msg);
        }

        // 构造目标路径与请求体。组成员用自己的模型覆盖客户端请求的模型名。
        let effective_rewrite = ctx.plan.rewrite_for(target);
        let prepared = prepare_upstream_payload(
            ctx.client_proto,
            upstream_proto,
            &ctx.plan.effective_path,
            &body_bytes,
            effective_rewrite,
            ctx.requested_model.as_deref(),
        )
        .map_err(|error| (StatusCode::BAD_REQUEST, error))
        .and_then(|prepared| {
            if let Some(vk) = ctx
                .auth_ctx
                .virtual_key()
                .filter(|key| !key.allowed_models.is_empty())
            {
                let (path, body, ..) = &prepared;
                let (model, _) = inspect_request_meta(upstream_proto, path, body);
                if !model_allowed(vk, model.as_deref()) {
                    return Err((
                        StatusCode::FORBIDDEN,
                        format!("虚拟 Key「{}」未授权调用当前路由的上游模型", vk.name),
                    ));
                }
            }
            Ok(prepared)
        });
        let (upstream_path, out_body, actual_model, extra_query) = match prepared {
            Ok(res) => res,
            Err((status, e)) => {
                let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
                log_rejected_request(
                    &conn,
                    &ctx.req_id,
                    &ctx.recorded_at,
                    ctx.auth_ctx.virtual_key(),
                    ctx.client_proto.as_str(),
                    ctx.requested_model.as_deref(),
                    status.as_u16().into(),
                    started_at.elapsed().as_millis() as i64,
                    &e,
                    Some(ctx.plan.how.code()),
                    Some(&route_reason(&ctx.plan, None, attempt_idx)),
                );
                return json_error(status, &e);
            }
        };

        // 解析上游 API Key 池（支持多 Key 轮询与 429 换 Key 重试）
        let key_pool = match resolve_upstream_key_pool(target, &ctx.auth_ctx, &state.key_cursor) {
            Ok(pool) => pool,
            Err(e) => {
                failover_trace.push(format!("{}: 密钥解密失败({e})", target.channel_name));
                if is_last_channel {
                    let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = store::insert_request_log(
                        &conn,
                        &NewProxyLog {
                            request_id: ctx.req_id.clone(),
                            recorded_at: ctx.recorded_at.clone(),
                            virtual_key_id: ctx.auth_ctx.virtual_key().map(|k| k.id),
                            virtual_key_name: ctx.auth_ctx.virtual_key().map(|k| k.name.clone()),
                            client_protocol: ctx.client_proto.as_str().into(),
                            upstream_protocol: upstream_proto.as_str().into(),
                            translated,
                            channel_id: target.channel_id,
                            channel_name: Some(target.channel_name.clone()),
                            requested_model: ctx.requested_model.clone(),
                            actual_model,
                            status_code: 500,
                            is_stream: ctx.is_stream,
                            ttft_ms: None,
                            total_ms: started_at.elapsed().as_millis() as i64,
                            error_message: Some(e.clone()),
                            failover_trace: std::mem::take(&mut failover_trace),
                            route_code: Some(ctx.plan.how.code().to_string()),
                            route_reason: Some(route_reason(&ctx.plan, None, attempt_idx)),
                            req_body: ctx.captured_req_body.clone(),
                            ..Default::default()
                        },
                    );
                    return json_error(StatusCode::INTERNAL_SERVER_ERROR, &e);
                }
                continue;
            }
        };

        // 对 Gemini 清理 query 里的本地虚拟 key 参数（避免泄露给上游）
        let base_query = if matches!(ctx.auth_ctx, AuthContext::VirtualKey(_)) {
            strip_query_key(query.as_deref())
        } else {
            query.clone()
        };
        let final_query = match (base_query, extra_query) {
            (Some(a), Some(b)) => Some(format!("{a}&{b}")),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let url = router::build_upstream_url(&target.base_url, &upstream_path, final_query.as_deref());
        // 单次尝试的时间不超过剩余预算：预算快到点时不再开一个完整超时的请求
        let attempt_timeout = Duration::from_secs(target.timeout_secs).min(budget_left);

        let pool_len = key_pool.len();
        for (k_idx, upstream_key_opt) in key_pool.into_iter().enumerate() {
            let is_last_key = k_idx + 1 >= pool_len;

            let mut req_builder = state
                .http
                .request(method.clone(), &url)
                .timeout(attempt_timeout);

            // 注入协议头与透传安全头
            req_builder = attach_upstream_headers(
                req_builder,
                &headers,
                upstream_proto,
                upstream_key_opt.as_deref(),
                target.extra_headers_json.as_deref(),
            );

            if !out_body.is_empty() {
                req_builder = req_builder.body(out_body.clone());
            }

            let upstream_resp = match req_builder.send().await {
                Ok(r) => r,
                Err(e) => {
                    let verdict = classify::classify_transport(e.is_timeout());
                    let err_msg = format!(
                        "{}: {}（{e}）",
                        target.channel_name,
                        verdict.failure.note()
                    );
                    failover_trace.push(err_msg.clone());
                    settle_failure(&state, &ctx, target, verdict);
                    if verdict.try_next && !is_last_channel {
                        break;
                    }
                    let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = store::insert_request_log(
                        &conn,
                        &NewProxyLog {
                            request_id: ctx.req_id.clone(),
                            recorded_at: ctx.recorded_at.clone(),
                            virtual_key_id: ctx.auth_ctx.virtual_key().map(|k| k.id),
                            virtual_key_name: ctx.auth_ctx.virtual_key().map(|k| k.name.clone()),
                            client_protocol: ctx.client_proto.as_str().into(),
                            upstream_protocol: upstream_proto.as_str().into(),
                            translated,
                            channel_id: target.channel_id,
                            channel_name: Some(target.channel_name.clone()),
                            requested_model: ctx.requested_model.clone(),
                            actual_model: actual_model.clone(),
                            status_code: 502,
                            is_stream: ctx.is_stream,
                            ttft_ms: None,
                            total_ms: started_at.elapsed().as_millis() as i64,
                            error_message: Some(err_msg.clone()),
                            failover_trace: std::mem::take(&mut failover_trace),
                            route_code: Some(ctx.plan.how.code().to_string()),
                            route_reason: Some(route_reason(&ctx.plan, None, attempt_idx)),
                            req_body: ctx.captured_req_body.clone(),
                            ..Default::default()
                        },
                    );
                    return json_error(StatusCode::BAD_GATEWAY, &format!("上游请求失败: {err_msg}"));
                }
            };

            let status = upstream_resp.status();
            let status_u16 = status.as_u16();
            let resp_headers = upstream_resp.headers().clone();

            // 失败分类：不是所有失败都该冷却，也不是所有失败都该换渠道。
            // 需要看响应体才能分类的状态（400/422/429/5xx）先把体读出来；其余的先只看
            // 状态码，决定要原样转告时再读。
            if !status.is_success() {
                let mut held_body: Option<Bytes> = None;
                let mut unread_resp: Option<reqwest::Response> = None;
                let verdict = if classify::needs_body(status_u16) {
                    match upstream_resp.bytes().await {
                        Ok(b) => {
                            let v = classify::classify_response(status_u16, &resp_headers, &b);
                            held_body = Some(b);
                            v
                        }
                        // 读不出上游到底说了什么：不敢当它是请求的错，也不当它是账号的错
                        Err(_) => Verdict::AMBIGUOUS,
                    }
                } else {
                    unread_resp = Some(upstream_resp);
                    classify::classify_response(status_u16, &resp_headers, b"")
                };
                let mut trace_msg = format!(
                    "{}: HTTP {status_u16}（{}）",
                    target.channel_name,
                    verdict.failure.note()
                );
                if verdict.rests {
                    trace_msg.push_str(&format!("，冷却 {} 秒", verdict.rest_secs));
                }
                failover_trace.push(trace_msg.clone());

                // 同渠道多 Key：限流 / Key 无效时先换一把 Key
                if verdict.rotate_key && !is_last_key {
                    failover_trace.push(format!(
                        "{}: Key#{} 不可用，自动轮换下一把 Key",
                        target.channel_name,
                        k_idx + 1
                    ));
                    continue;
                }

                settle_failure(&state, &ctx, target, verdict);

                // 换下一个候选
                if verdict.try_next && !is_last_channel {
                    if verdict.rests {
                        if let Ok(conn) = state.conn.lock() {
                            let dedup = format!("failover:{}:{status_u16}", target.channel_name);
                            crate::notifier::notify_if_enabled(
                                &conn,
                                Some(&dedup),
                                "Token Usage Tracker · 上游故障切换",
                                &format!("{trace_msg}，已自动切往备用渠道"),
                            );
                        }
                    }
                    break;
                }

                // 不换渠道（请求自己的错、或这是最后一个候选）：上游的回应如实交给客户端
                let body = match held_body {
                    Some(b) => b,
                    None => match unread_resp {
                        Some(r) => r.bytes().await.unwrap_or_default(),
                        None => Bytes::new(),
                    },
                };
                last_failure = Some(LastFailure {
                    status,
                    headers: resp_headers,
                    body,
                    attempt_idx,
                    target: target.clone(),
                    upstream_proto,
                    translated,
                    actual_model: actual_model.clone(),
                });
                break 'walk;
            }

            if let Some(cid) = target.channel_id {
                state.health.mark_healthy(cid);
            }
            // 实际回答的渠道与轮次选中的不同（亲和把它留在了别处，或故障转移）：把这一轮
            // 改记给实际回答者，轮次统计的才是真实负载。
            if let (Some(ref turn), Some(cid)) = (&ctx.plan.weighted, target.channel_id) {
                let actual = cid.to_string();
                if actual != turn.picked {
                    state.rounds.charge_to(&turn.pool, &turn.picked, &actual);
                }
            }

            // 3A. 流式响应处理（SSE 实时透传或实时双向转换）
            let resp_ct = resp_headers
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_sse_resp = ctx.is_stream || resp_ct.contains("text/event-stream");

            if is_sse_resp {
                // 首个内容门槛：先扣住上游的流，确认它真的开始产出内容再放行。
                // 在这之前失败，客户端一个字节都还没收到，可以安全地换下一个候选。
                let primed = match prime_stream(upstream_resp).await {
                    Ok(p) => p,
                    Err((reason, verdict)) => {
                        let trace_msg = format!(
                            "{}: {reason}（{}）",
                            target.channel_name,
                            verdict.failure.note()
                        );
                        failover_trace.push(trace_msg.clone());
                        if verdict.rotate_key && !is_last_key {
                            // 同一渠道还有别的 Key：先换 Key，不因为一把 Key 冷却整个渠道
                            continue;
                        }
                        settle_failure(&state, &ctx, target, verdict);
                        if verdict.try_next && !is_last_channel {
                            break;
                        }
                        let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = store::insert_request_log(
                            &conn,
                            &NewProxyLog {
                                request_id: ctx.req_id.clone(),
                                recorded_at: ctx.recorded_at.clone(),
                                virtual_key_id: ctx.auth_ctx.virtual_key().map(|k| k.id),
                                virtual_key_name: ctx.auth_ctx.virtual_key().map(|k| k.name.clone()),
                                client_protocol: ctx.client_proto.as_str().into(),
                                upstream_protocol: upstream_proto.as_str().into(),
                                translated,
                                channel_id: target.channel_id,
                                channel_name: Some(target.channel_name.clone()),
                                requested_model: ctx.requested_model.clone(),
                                actual_model: actual_model.clone(),
                                status_code: 502,
                                is_stream: true,
                                ttft_ms: None,
                                total_ms: started_at.elapsed().as_millis() as i64,
                                error_message: Some(trace_msg.clone()),
                                failover_trace: std::mem::take(&mut failover_trace),
                                route_code: Some(ctx.plan.how.code().to_string()),
                                route_reason: Some(route_reason(&ctx.plan, None, attempt_idx)),
                                req_body: ctx.captured_req_body.clone(),
                                ..Default::default()
                            },
                        );
                        return json_error(
                            StatusCode::BAD_GATEWAY,
                            &format!("上游流式响应失败: {trace_msg}"),
                        );
                    }
                };
                return handle_streaming_response(
                    state.clone(),
                    primed,
                    StreamContext {
                        req_id: ctx.req_id.clone(),
                        recorded_at: ctx.recorded_at.clone(),
                        started_at,
                        auth_ctx: ctx.auth_ctx.clone(),
                        client_proto: ctx.client_proto,
                        upstream_proto,
                        translated,
                        target: target.clone(),
                        requested_model: ctx.requested_model.clone(),
                        actual_model,
                        failover_trace: std::mem::take(&mut failover_trace),
                        capture_payload: ctx.capture_payload,
                        captured_req_body: ctx.captured_req_body.clone(),
                        guard_warn_note: ctx.guard_warn_note.clone(),
                        plan: ctx.plan.clone(),
                        attempt_idx,
                    },
                );
            }

            // 3B. 非流式响应处理
            let resp_bytes = match upstream_resp.bytes().await {
                Ok(b) => b,
                Err(e) => {
                    return json_error(StatusCode::BAD_GATEWAY, &format!("读取上游响应失败: {e}"));
                }
            };

            let (final_bytes, usage) = if translated {
                match (ctx.client_proto, upstream_proto) {
                    (Protocol::Anthropic, Protocol::OpenAI) => {
                        match openai_resp_to_anthropic(&resp_bytes, ctx.requested_model.as_deref()) {
                            Ok(pair) => pair,
                            Err(_) => (resp_bytes.to_vec(), ExtractedUsage::default()),
                        }
                    }
                    (Protocol::OpenAI, Protocol::Anthropic) => {
                        match anthropic_resp_to_openai(&resp_bytes, ctx.requested_model.as_deref()) {
                            Ok(pair) => pair,
                            Err(_) => (resp_bytes.to_vec(), ExtractedUsage::default()),
                        }
                    }
                    (Protocol::OpenAI, Protocol::Gemini) => {
                        match gemini_resp_to_openai(&resp_bytes, ctx.requested_model.as_deref()) {
                            Ok(pair) => pair,
                            Err(_) => (resp_bytes.to_vec(), ExtractedUsage::default()),
                        }
                    }
                    (Protocol::Anthropic, Protocol::Gemini) => {
                        match gemini_resp_to_openai(&resp_bytes, ctx.requested_model.as_deref()) {
                            Ok((oai_bytes, g_usage)) => {
                                match openai_resp_to_anthropic(&oai_bytes, ctx.requested_model.as_deref()) {
                                    Ok((ant_bytes, _)) => (ant_bytes, g_usage),
                                    Err(_) => (oai_bytes, g_usage),
                                }
                            }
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
            let captured_resp = if ctx.capture_payload {
                Some(String::from_utf8_lossy(&final_bytes).to_string())
            } else {
                None
            };

            // 会话亲和：这个对话由这个渠道回答了，读写了多少缓存
            remember_conversation(&state, &ctx.plan, target.channel_id, &usage);

            {
                let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
                let cost_usd = record_usage_and_estimate(
                    &conn,
                    &usage,
                    actual_model.as_deref().or(ctx.requested_model.as_deref()),
                    target,
                    &ctx.auth_ctx,
                    &ctx.req_id,
                    &ctx.recorded_at,
                    translated,
                );
                let _ = store::insert_request_log(
                    &conn,
                    &NewProxyLog {
                        request_id: ctx.req_id.clone(),
                        recorded_at: ctx.recorded_at.clone(),
                        virtual_key_id: ctx.auth_ctx.virtual_key().map(|k| k.id),
                        virtual_key_name: ctx.auth_ctx.virtual_key().map(|k| k.name.clone()),
                        client_protocol: ctx.client_proto.as_str().into(),
                        upstream_protocol: upstream_proto.as_str().into(),
                        translated,
                        channel_id: target.channel_id,
                        channel_name: Some(target.channel_name.clone()),
                        requested_model: ctx.requested_model.clone(),
                        actual_model: usage.model.or(actual_model),
                        status_code: status_u16 as i64,
                        is_stream: false,
                        ttft_ms: Some(total_ms),
                        total_ms,
                        prompt_tokens: usage.prompt_tokens,
                        completion_tokens: usage.completion_tokens,
                        cached_tokens: usage.cached_tokens,
                        cost_usd,
                        error_message: ctx.guard_warn_note.clone(),
                        failover_trace: std::mem::take(&mut failover_trace),
                        route_code: Some(ctx.plan.how.code().to_string()),
                        route_reason: Some(route_reason(&ctx.plan, Some(target), attempt_idx)),
                        req_body: ctx.captured_req_body.clone(),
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
    }

    // 所有候选都答不了：最后一个候选的上游回应如实交给客户端（客户端看到的是真实的上游错误），
    // 没有这样的回应时给 502。
    let Some(f) = last_failure else {
        return json_error(StatusCode::BAD_GATEWAY, "所有候选上游渠道均不可用");
    };
    let body = f.body;
    let total_ms = started_at.elapsed().as_millis() as i64;
    let err_msg: String = String::from_utf8_lossy(&body).chars().take(400).collect();
    let captured_resp = ctx.capture_payload.then(|| {
        String::from_utf8_lossy(&body)
            .chars()
            .take(4096)
            .collect::<String>()
    });
    {
        let conn = state.conn.lock().unwrap_or_else(|e| e.into_inner());
        let _ = store::insert_request_log(
            &conn,
            &NewProxyLog {
                request_id: ctx.req_id.clone(),
                recorded_at: ctx.recorded_at.clone(),
                virtual_key_id: ctx.auth_ctx.virtual_key().map(|k| k.id),
                virtual_key_name: ctx.auth_ctx.virtual_key().map(|k| k.name.clone()),
                client_protocol: ctx.client_proto.as_str().into(),
                upstream_protocol: f.upstream_proto.as_str().into(),
                translated: f.translated,
                channel_id: f.target.channel_id,
                channel_name: Some(f.target.channel_name.clone()),
                requested_model: ctx.requested_model.clone(),
                actual_model: f.actual_model.clone(),
                status_code: f.status.as_u16() as i64,
                is_stream: false,
                ttft_ms: Some(total_ms),
                total_ms,
                error_message: Some(err_msg),
                failover_trace: std::mem::take(&mut failover_trace),
                route_code: Some(ctx.plan.how.code().to_string()),
                route_reason: Some(route_reason(&ctx.plan, None, f.attempt_idx)),
                req_body: ctx.captured_req_body.clone(),
                resp_body: captured_resp,
                ..Default::default()
            },
        );
    }
    let mut builder = Response::builder().status(f.status);
    for (k, v) in f.headers.iter() {
        let name = k.as_str().to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "transfer-encoding" | "content-length" | "connection" | "content-encoding"
        ) {
            continue;
        }
        builder = builder.header(k, v);
    }
    let resp = builder
        .body(Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    with_cors(resp)
}

/// 一次请求从头到尾的上下文（多个日志点共用，避免各自 move 字段）。
struct RequestContext {
    req_id: String,
    recorded_at: String,
    auth_ctx: AuthContext,
    client_proto: Protocol,
    requested_model: Option<String>,
    is_stream: bool,
    capture_payload: bool,
    captured_req_body: Option<String>,
    guard_warn_note: Option<String>,
    plan: RoutePlan,
}

/// 最后一个候选的上游失败回应：所有候选都答不了时如实交给客户端。
struct LastFailure {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
    attempt_idx: usize,
    target: UpstreamTarget,
    upstream_proto: Protocol,
    translated: bool,
    actual_model: Option<String>,
}

/// 按分类结果处置一次失败：该冷却的冷却；渠道是回答过这个对话的那个时丢掉亲和。
fn settle_failure(state: &GatewayAppState, ctx: &RequestContext, target: &UpstreamTarget, verdict: Verdict) {
    if verdict.rests {
        if let Some(cid) = target.channel_id {
            state.health.mark_unhealthy(cid, verdict.rest_secs);
        }
    }
    if verdict.failure.is_channel_fault() {
        forget_conversation(state, &ctx.plan, target.channel_id);
    }
}

/// 已通过「首个内容」门槛的上游流：扣住的前缀 + 后续流。
struct PrimedStream {
    status: StatusCode,
    buffered: Vec<Bytes>,
    stream: Pin<Box<dyn Stream<Item = reqwest::Result<Bytes>> + Send>>,
}

/// 这次请求的「选路原因」：怎么路由的、亲和有没有命中、实际由谁回答。
fn route_reason(plan: &RoutePlan, answered: Option<&UpstreamTarget>, attempt_idx: usize) -> String {
    let mut parts = vec![plan.how.describe()];
    if let Some(ref aff) = plan.affinity {
        let why = match aff.why {
            affinity::Why::First => "首次，没有亲和",
            affinity::Why::Turn => "轮内，留在原渠道",
            affinity::Why::Cache => "缓存值得留，留在原渠道",
            affinity::Why::NoCache => "缓存太少，不留",
            affinity::Why::Cold => "缓存已冷，不留",
            affinity::Why::Resting => "原渠道冷却中，不留",
            affinity::Why::Gone => "原渠道已不在候选里",
        };
        parts.push(format!("会话亲和：{why}"));
    }
    if let Some(t) = answered {
        if attempt_idx == 0 {
            parts.push(format!("{} 回答", t.channel_name));
        } else {
            parts.push(format!(
                "故障转移：第 {} 个候选 {} 回答",
                attempt_idx + 1,
                t.channel_name
            ));
        }
    } else {
        parts.push("没有候选成功应答".into());
    }
    parts.join("；")
}

/// 记下这个对话由哪个渠道回答（仅 weighted 路由）。渠道是请求的错（被拒、过长）
/// 时不记：换谁都一样，留着亲和，Agent 重试时还能读回缓存。
fn remember_conversation(
    state: &GatewayAppState,
    plan: &RoutePlan,
    channel_id: Option<i64>,
    usage: &ExtractedUsage,
) {
    if plan.weighted.is_none() {
        return;
    }
    let Some(ref aff) = plan.affinity else {
        return;
    };
    let Some(cid) = channel_id else {
        return;
    };
    if !usage.has_tokens() {
        return;
    }
    let (read, write) = usage.cache_touched();
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    state.affinity.remember(&aff.key, cid, read, write, &now);
}

/// 渠道答不了这个对话时，丢掉它在对话上的亲和记录：Agent 的重试按路由走，
/// 而不是回到刚刚失败的那个渠道。只丢「回答过它的那个渠道」的记录 ——
/// 别的候选失败不关它的事。
fn forget_conversation(state: &GatewayAppState, plan: &RoutePlan, channel_id: Option<i64>) {
    if plan.weighted.is_none() {
        return;
    }
    let Some(ref aff) = plan.affinity else {
        return;
    };
    if aff.channel_id.is_some() && aff.channel_id == channel_id {
        state.affinity.forget(&aff.key);
    }
}

/// 流式响应的「首个内容」门槛：扣住上游的流，直到确认它真的开始产出内容。
///
/// 客户端此时还没有收到任何字节，所以在这之前失败可以安全地换下一个候选渠道，
/// 客户端看到的仍是一次完整的回答。一旦放行（见 `handle_streaming_response`），
/// 再失败就只能如实报错，不能假装正常结束。
///
/// 视为「产出内容前失败」的情况：
///   - 传输层错误（连接被重置、读超时等）
///   - 流里第一个事件就是错误（上游 HTTP 200 却吐了 `event: error` / `{"error":...}`）
///   - 一个字节都没产出就结束
///
/// 已知取舍：门槛是「第一个非空且非错误的 chunk」，而不是「第一个内容块」。
/// 上游若先发 `message_start` 这类引导事件、随后才失败，这里已经放行，
/// 只能如实报错而无法回退。
async fn prime_stream(resp: reqwest::Response) -> Result<PrimedStream, (String, Verdict)> {
    let status = resp.status();
    let mut stream: Pin<Box<dyn Stream<Item = reqwest::Result<Bytes>> + Send>> =
        Box::pin(resp.bytes_stream());
    loop {
        let Some(chunk_res) = stream.next().await else {
            return Err((
                "上游流在产出任何内容前就结束了".to_string(),
                classify::classify_empty(),
            ));
        };
        match chunk_res {
            Err(e) => {
                return Err((
                    format!("上游流在产出内容前中断: {e}"),
                    classify::classify_transport(e.is_timeout()),
                ))
            }
            Ok(c) if c.is_empty() => continue,
            Ok(c) => {
                let text = String::from_utf8_lossy(&c);
                if let Some(reason) = scan_inband_error(&text) {
                    return Err((reason, classify::classify_inband(&text)));
                }
                return Ok(PrimedStream {
                    status,
                    buffered: vec![c],
                    stream,
                });
            }
        }
    }
}

/// 识别流里的带内错误：上游返回 HTTP 200，但在流里吐了错误事件。
fn scan_inband_error(text: &str) -> Option<String> {
    text.lines().find_map(find_inband_error)
}

fn find_inband_error(line: &str) -> Option<String> {
    let t = line.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(rest) = t.strip_prefix("event:") {
        return (rest.trim() == "error").then(|| "上游在流中返回 error 事件".to_string());
    }
    let data = t.strip_prefix("data:")?.trim();
    if data.is_empty() || data == "[DONE]" {
        return None;
    }
    let v: Value = serde_json::from_str(data).ok()?;
    let is_error =
        v.get("type").and_then(|x| x.as_str()) == Some("error") || v.get("error").is_some();
    if !is_error {
        return None;
    }
    let msg = v
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .or_else(|| v.get("error").and_then(|e| e.as_str()))
        .unwrap_or("上游返回错误");
    Some(format!("上游在流中返回错误: {msg}"))
}

/// 逐行扫描流文本，识别带内错误。跨 chunk 的半行留到下一次。
#[derive(Default)]
struct InbandErrorScanner {
    pending: String,
}

impl InbandErrorScanner {
    fn feed(&mut self, text: &str) -> Option<String> {
        self.pending.push_str(text);
        let mut found = None;
        while let Some(nl) = self.pending.find('\n') {
            let line = self.pending[..nl].to_string();
            self.pending.drain(..=nl);
            if found.is_none() {
                found = find_inband_error(&line);
            }
        }
        // 上游一直不发换行时防止无限增长
        if self.pending.len() > 64 * 1024 {
            self.pending.clear();
        }
        found
    }
}

/// 流在放行后失败时发给客户端的错误事件。
///
/// 刻意不发正常的结束事件（`message_stop` / `[DONE]`）—— 那会让客户端
/// 把一份被截断的回答当成完整的。
fn stream_error_event(proto: Protocol, msg: &str) -> String {
    match proto {
        Protocol::Anthropic => format!(
            "event: error\ndata: {}\n\n",
            json!({"type": "error", "error": {"type": "api_error", "message": msg}})
        ),
        Protocol::Gemini => format!(
            "data: {}\n\n",
            json!({"error": {"code": 502, "message": msg, "status": "UNAVAILABLE"}})
        ),
        _ => format!(
            "data: {}\n\n",
            json!({"error": {"message": msg, "type": "upstream_error", "code": "upstream_stream_failed"}})
        ),
    }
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
    plan: RoutePlan,
    attempt_idx: usize,
}

fn handle_streaming_response(
    state: GatewayAppState,
    primed: PrimedStream,
    ctx: StreamContext,
) -> Response {
    let status = primed.status;
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(32);

    tokio::spawn(async move {
        let PrimedStream {
            buffered,
            stream,
            ..
        } = primed;
        let mut byte_stream = stream;
        let mut replay = buffered.into_iter();
        let mut scanner = InbandErrorScanner::default();
        let mut sent_any = false;
        let mut failure: Option<String> = None;
        let mut ttft_ms: Option<i64> = None;
        let mut raw_sse_buf = String::new();
        let mut line_pending = String::new();
        let mut captured_resp = String::new();

        let mut oai_to_ant = if ctx.translated
            && ctx.client_proto == Protocol::Anthropic
            && matches!(ctx.upstream_proto, Protocol::OpenAI | Protocol::Gemini)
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
        let mut gem_to_oai = if ctx.translated
            && ctx.upstream_proto == Protocol::Gemini
            && matches!(ctx.client_proto, Protocol::OpenAI | Protocol::Anthropic)
        {
            Some(GeminiToOpenAiStream::new(ctx.requested_model.as_deref()))
        } else {
            None
        };

        'outer: loop {
            let chunk = match replay.next() {
                Some(c) => c,
                None => match byte_stream.next().await {
                    Some(Ok(c)) => c,
                    Some(Err(e)) => {
                        failure = Some(format!("上游流中断: {e}"));
                        break;
                    }
                    None => break,
                },
            };
            if chunk.is_empty() {
                continue;
            }
            if ttft_ms.is_none() {
                ttft_ms = Some(ctx.started_at.elapsed().as_millis() as i64);
            }

            let text = String::from_utf8_lossy(&chunk);
            // 放行之后仍要看带内错误：上游 HTTP 200 但流里吐了 error 事件
            if let Some(reason) = scanner.feed(&text) {
                failure = Some(reason);
                break;
            }
            if ctx.translated {
                line_pending.push_str(&text);
                while let Some(nl) = line_pending.find('\n') {
                    let line = line_pending[..nl].to_string();
                    line_pending.drain(..=nl);
                    let emitted = if let Some(gst) = gem_to_oai.as_mut() {
                        let oai_sse = gst.feed_sse_line(&line);
                        if let Some(ast) = oai_to_ant.as_mut() {
                            let mut ant_out = String::new();
                            for sub in oai_sse.lines() {
                                ant_out.push_str(&ast.feed_sse_line(sub));
                            }
                            ant_out
                        } else {
                            oai_sse
                        }
                    } else if let Some(st) = oai_to_ant.as_mut() {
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
                            break 'outer;
                        }
                        sent_any = true;
                    }
                }
            } else {
                // 原生透传流：实时零延迟发送给客户端，同时缓存文本供结束后解析 usage
                raw_sse_buf.push_str(&text);
                if ctx.capture_payload && captured_resp.len() < 65_536 {
                    captured_resp.push_str(&text);
                }
                if tx.send(Ok(chunk)).await.is_err() {
                    break 'outer;
                }
                sent_any = true;
            }
        }

        if let Some(reason) = failure.as_deref() {
            // 流在放行之后失败：已经不能换人，也绝不发正常的结束事件 ——
            // 那会让客户端以为回答是完整的。
            let ev = stream_error_event(ctx.client_proto, reason);
            if ctx.capture_payload && captured_resp.len() < 65_536 {
                captured_resp.push_str(&ev);
            }
            let _ = tx.send(Ok(Bytes::from(ev))).await;
        } else if let Some(gst) = gem_to_oai.as_mut() {
            // 流结束收尾（flush 转换器尾部事件）
            let oai_tail = gst.finish();
            let final_tail = if let Some(ast) = oai_to_ant.as_mut() {
                let mut ant_out = String::new();
                for sub in oai_tail.lines() {
                    ant_out.push_str(&ast.feed_sse_line(sub));
                }
                ant_out.push_str(&ast.finish());
                ant_out
            } else {
                oai_tail
            };
            if !final_tail.is_empty() {
                if ctx.capture_payload && captured_resp.len() < 65_536 {
                    captured_resp.push_str(&final_tail);
                }
                let _ = tx.send(Ok(Bytes::from(final_tail))).await;
            }
        } else if let Some(st) = oai_to_ant.as_mut() {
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

        let usage = if let Some(gst) = gem_to_oai {
            gst.usage
        } else if let Some(st) = oai_to_ant {
            st.usage
        } else if let Some(st) = ant_to_oai {
            st.usage
        } else {
            parse_usage_from_sse(ctx.upstream_proto, &raw_sse_buf)
        };

        // 会话亲和：流正常结束才记「这个对话由这个渠道回答了」；
        // 放行之后才失败的（已经不能换人）不记 —— Agent 的重试按路由走，不回到刚失败的那个渠道。
        if failure.is_none() {
            remember_conversation(&state, &ctx.plan, ctx.target.channel_id, &usage);
        } else {
            forget_conversation(&state, &ctx.plan, ctx.target.channel_id);
        }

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
        // 流已经由这个渠道放行：即使后来中断，也是它答的（错误信息里另行说明）
        let answered = Some(&ctx.target);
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
                status_code: if failure.is_some() { 502 } else { status.as_u16() as i64 },
                is_stream: true,
                ttft_ms,
                total_ms,
                prompt_tokens: usage.prompt_tokens,
                completion_tokens: usage.completion_tokens,
                cached_tokens: usage.cached_tokens,
                cost_usd,
                error_message: failure
                    .clone()
                    .map(|r| {
                        if sent_any {
                            format!("{r}（已向客户端发出部分内容）")
                        } else {
                            r
                        }
                    })
                    .or(ctx.guard_warn_note),
                failover_trace: ctx.failover_trace,
                route_code: Some(ctx.plan.how.code().to_string()),
                route_reason: Some(route_reason(&ctx.plan, answered, ctx.attempt_idx)),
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

fn model_allowed(key: &store::ProxyVirtualKey, model: Option<&str>) -> bool {
    model.is_some_and(|model| {
        key.allowed_models
            .iter()
            .any(|pattern| router::glob_match(pattern, model))
    })
}

fn prepare_upstream_payload(
    client_proto: Protocol,
    upstream_proto: Protocol,
    effective_path: &str,
    body: &[u8],
    rewrite_model: Option<&str>,
    requested_model: Option<&str>,
) -> Result<(String, Vec<u8>, Option<String>, Option<String>), String> {
    let actual_model = rewrite_model
        .map(|s| s.to_string())
        .or_else(|| requested_model.map(|s| s.to_string()));

    match (client_proto, upstream_proto) {
        (Protocol::Anthropic, Protocol::OpenAI) => {
            let (out, _) = anthropic_req_to_openai(body, rewrite_model)?;
            Ok(("/v1/chat/completions".to_string(), out, actual_model, None))
        }
        (Protocol::OpenAI, Protocol::Anthropic) => {
            let (out, _) = openai_req_to_anthropic(body, rewrite_model)?;
            Ok(("/v1/messages".to_string(), out, actual_model, None))
        }
        (Protocol::OpenAI, Protocol::Gemini) => {
            let (out, model, stream) = openai_req_to_gemini(body, rewrite_model)?;
            let action = if stream { "streamGenerateContent" } else { "generateContent" };
            let extra_q = if stream { Some("alt=sse".to_string()) } else { None };
            Ok((
                format!("/v1beta/models/{model}:{action}"),
                out,
                Some(model),
                extra_q,
            ))
        }
        (Protocol::Anthropic, Protocol::Gemini) => {
            let (oai_body, _) = anthropic_req_to_openai(body, rewrite_model)?;
            let (out, model, stream) = openai_req_to_gemini(&oai_body, rewrite_model)?;
            let action = if stream { "streamGenerateContent" } else { "generateContent" };
            let extra_q = if stream { Some("alt=sse".to_string()) } else { None };
            Ok((
                format!("/v1beta/models/{model}:{action}"),
                out,
                Some(model),
                extra_q,
            ))
        }
        (_, Protocol::OpenAI) => {
            let is_chat = effective_path.ends_with("/chat/completions");
            let out = if body.is_empty() {
                Vec::new()
            } else {
                openai::prepare_openai_request(body, is_chat, rewrite_model)
            };
            Ok((effective_path.to_string(), out, actual_model, None))
        }
        (_, Protocol::Anthropic) => {
            let out = if body.is_empty() {
                Vec::new()
            } else {
                anthropic::prepare_anthropic_request(body, rewrite_model)
            };
            Ok((effective_path.to_string(), out, actual_model, None))
        }
        (_, Protocol::Gemini) => {
            let path = gemini::rewrite_gemini_path(effective_path, rewrite_model);
            Ok((path, body.to_vec(), actual_model, None))
        }
    }
}

fn resolve_upstream_key_pool(
    target: &UpstreamTarget,
    auth_ctx: &AuthContext,
    cursor_map: &Mutex<HashMap<i64, usize>>,
) -> Result<Vec<Option<String>>, String> {
    if let Some(ref enc) = target.api_key_enc {
        if !enc.is_empty() {
            let mut keys = store::decrypt_key_pool(enc)?;
            if !keys.is_empty() {
                if keys.len() > 1 {
                    let cid = target.channel_id.unwrap_or(0);
                    let mut map = cursor_map.lock().unwrap_or_else(|e| e.into_inner());
                    let idx = *map.get(&cid).unwrap_or(&0) % keys.len();
                    map.insert(cid, idx.wrapping_add(1));
                    keys.rotate_left(idx);
                }
                return Ok(keys.into_iter().map(Some).collect());
            }
        }
    }
    Ok(vec![auth_ctx.client_raw_key().map(|s| s.to_string())])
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
    route_code: Option<&str>,
    route_reason: Option<&str>,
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
            route_code: route_code.map(|s| s.to_string()),
            route_reason: route_reason.map(|s| s.to_string()),
            ..Default::default()
        },
    );
}
