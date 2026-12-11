//! 反向代理网关端到端集成测试：
//! - 兼容 `/api/v1/ping` 与 `/api/v1/usage`
//! - 混合鉴权（本地虚拟 Key、透传、局域网 `0.0.0.0` 拦截）
//! - 模型通配符路由 + 模型名重写 + 主渠道 500 自动 Failover 切换
//! - 单渠道多 Key 轮询（v2.3 Key Pool）与 429 自动换 Key
//! - 虚拟 Key 模型白名单 / 渠道白名单（v2.3）
//! - Anthropic → OpenAI（流式 & 非流式）与 OpenAI → Anthropic 双向协议互转

use std::sync::{Arc, Mutex};

use axum::routing::post;
use axum::{Json, Router};
use rusqlite::Connection;
use serde_json::{json, Value};

use token_usage_tracker_lib::db;
use token_usage_tracker_lib::gateway::guard::RateLimiter;
use token_usage_tracker_lib::gateway::router::ChannelHealth;
use token_usage_tracker_lib::gateway::server::{build_router, GatewayAppState};
use token_usage_tracker_lib::gateway::store::{
    self, ProxyChannelInput, ProxyRouteInput, ProxyVirtualKeyInput,
};

async fn spawn_axum(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", addr.port())
}

fn gateway_state(conn: &Arc<Mutex<Connection>>) -> GatewayAppState {
    GatewayAppState {
        conn: Arc::clone(conn),
        http: reqwest::Client::new(),
        limiter: Arc::new(RateLimiter::default()),
        health: Arc::new(ChannelHealth::default()),
        key_cursor: Arc::new(Mutex::new(std::collections::HashMap::new())),
    }
}

/// 一个最小的 OpenAI 兼容上游：原样回显收到的 Authorization 头，恒成功。
fn echo_key_upstream() -> Router {
    Router::new().route(
        "/v1/chat/completions",
        post(|headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            json!({
                "id": "chatcmpl-echo",
                "object": "chat.completion",
                "model": body["model"],
                "choices": [{
                    "index": 0,
                    "message": {"role": "assistant", "content": auth},
                    "finish_reason": "stop"
                }],
                "usage": {"prompt_tokens": 10, "completion_tokens": 5}
            })
            .to_string()
        }),
    )
}

fn setup_memory_db() -> Arc<Mutex<Connection>> {
    let conn = Connection::open_in_memory().unwrap();
    db::migrate(&conn).unwrap();
    Arc::new(Mutex::new(conn))
}

#[tokio::test]
async fn e2e_failover_translation_auth_and_usage() {
    let conn = setup_memory_db();

    // Mock 失败的主渠道（恒返回 500）
    let mock_fail_url = spawn_axum(Router::new().route(
        "/v1/chat/completions",
        post(|| async { (axum::http::StatusCode::INTERNAL_SERVER_ERROR, "upstream down") }),
    ))
    .await;

    // Mock 成功的 OpenAI 兼容备用渠道（支持非流式与 SSE 流式）
    let mock_oai_url = spawn_axum(Router::new().route(
        "/v1/chat/completions",
        post(|Json(body): Json<Value>| async move {
            let model = body["model"].as_str().unwrap_or("deepseek-chat").to_string();
            let stream = body["stream"].as_bool().unwrap_or(false);
            if stream {
                let sse = format!(
                    "data: {{\"id\":\"chatcmpl-stream-1\",\"model\":\"{model}\",\"choices\":[{{\"index\":0,\"delta\":{{\"reasoning_content\":\"think\"}},\"finish_reason\":null}}]}}\n\n\
                     data: {{\"id\":\"chatcmpl-stream-1\",\"model\":\"{model}\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"world\"}},\"finish_reason\":null}}]}}\n\n\
                     data: {{\"id\":\"chatcmpl-stream-1\",\"model\":\"{model}\",\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":120,\"completion_tokens\":30,\"prompt_tokens_details\":{{\"cached_tokens\":20}}}}}}\n\n\
                     data: [DONE]\n\n"
                );
                axum::response::Response::builder()
                    .status(200)
                    .header("content-type", "text/event-stream")
                    .body(axum::body::Body::from(sse))
                    .unwrap()
            } else {
                let resp = json!({
                    "id": "chatcmpl-nonstream-1",
                    "object": "chat.completion",
                    "model": model,
                    "choices": [{
                        "index": 0,
                        "message": {"role": "assistant", "content": "ok-from-openai"},
                        "finish_reason": "stop"
                    }],
                    "usage": {
                        "prompt_tokens": 100,
                        "completion_tokens": 25,
                        "prompt_tokens_details": {"cached_tokens": 10}
                    }
                });
                axum::response::Response::builder()
                    .status(200)
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(resp.to_string()))
                    .unwrap()
            }
        }),
    ))
    .await;

    // 在 DB 中配置两个渠道、一条模型通配符路由（含重写与 Failover）、一把虚拟 Key
    let vkey_plain = {
        let c = conn.lock().unwrap();
        let ch_bad = store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: "Bad Primary".into(),
                slug: "bad-primary".into(),
                protocol: "openai".into(),
                base_url: mock_fail_url,
                api_key: Some("sk-upstream-bad".into()),
                provider_code: Some("deepseek".into()),
                priority: Some(10),
                weight: Some(1),
                enabled: Some(true),
                timeout_secs: Some(10),
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap();

        let ch_good = store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: "Good Backup".into(),
                slug: "good-backup".into(),
                protocol: "openai".into(),
                base_url: mock_oai_url,
                api_key: Some("sk-upstream-good".into()),
                provider_code: Some("deepseek".into()),
                priority: Some(20),
                weight: Some(1),
                enabled: Some(true),
                timeout_secs: Some(10),
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap();

        store::upsert_route(
            &c,
            ProxyRouteInput {
                id: None,
                name: "Claude to DeepSeek".into(),
                match_type: "model_glob".into(),
                match_pattern: "claude-*".into(),
                target_channel_id: ch_bad.id,
                fallback_channel_ids: Some(vec![ch_good.id]),
                rewrite_model: Some("deepseek-chat".into()),
                priority: Some(10),
                enabled: Some(true),
                lb_strategy: None,
            },
        )
        .unwrap();

        let created = store::create_virtual_key(
            &c,
            ProxyVirtualKeyInput {
                id: None,
                name: "Claude Code Test".into(),
                source_tag: Some("claude_code".into()),
                project: Some("demo-proj".into()),
                enabled: Some(true),
                rpm_limit: Some(50),
                daily_budget_usd: None,
                monthly_budget_usd: None,
                budget_action: Some("block".into()),
                allowed_models: None,
                allowed_channel_ids: None,
            },
        )
        .unwrap();
        created.plain_key
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();

    // 1. 兼容 /api/v1/ping
    let ping: Value = client
        .get(format!("{gw_url}/api/v1/ping"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ping["ok"], true);

    // 2. 发送 Anthropic 非流式请求 → 触发 Failover（bad-primary 500 → good-backup）+ Anthropic↔OpenAI 转换
    let resp = client
        .post(format!("{gw_url}/v1/messages"))
        .header("x-api-key", &vkey_plain)
        .json(&json!({
            "model": "claude-sonnet-4-5",
            "max_tokens": 256,
            "messages": [{"role": "user", "content": "Hello"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["type"], "message");
    assert_eq!(body["content"][0]["text"], "ok-from-openai");
    assert_eq!(body["usage"]["output_tokens"], 25);

    // 3. 发送 Anthropic 流式请求 → 验证 SSE 实时转换为 Anthropic 事件流
    let stream_resp = client
        .post(format!("{gw_url}/v1/messages"))
        .header("x-api-key", &vkey_plain)
        .json(&json!({
            "model": "claude-sonnet-4-5",
            "max_tokens": 256,
            "stream": true,
            "messages": [{"role": "user", "content": "Stream please"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(stream_resp.status().as_u16(), 200);
    let sse_text = stream_resp.text().await.unwrap();
    assert!(sse_text.contains("event: message_start"));
    assert!(sse_text.contains("thinking_delta"));
    assert!(sse_text.contains("text_delta"));
    assert!(sse_text.contains("event: message_stop"));

    // 稍微等待异步流收尾写库
    tokio::time::sleep(std::time::Duration::from_millis(120)).await;

    // 4. 验证 proxy_request_log 与 usage_record 均已准确入库
    {
        let c = conn.lock().unwrap();
        let logs = store::list_request_logs(&c, 20, None, None, false).unwrap();
        assert_eq!(logs.len(), 2);
        assert!(logs.iter().all(|l| l.translated && l.status_code == 200));
        // 第一条请求触发了 Failover 轨迹
        assert!(logs.iter().any(|l| !l.failover_trace.is_empty()));

        let usage_count: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM usage_record WHERE project = 'demo-proj'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(usage_count, 2);
    }

    // 5. 开启局域网模式 0.0.0.0 后，不带虚拟 Key 的请求必须被 401 拒绝
    {
        let c = conn.lock().unwrap();
        let mut cfg = store::load_config(&c);
        cfg.bind_addr = "0.0.0.0".into();
        store::save_config(&c, &cfg).unwrap();
    }
    let lan_resp = client
        .post(format!("{gw_url}/v1/chat/completions"))
        .header("Authorization", "Bearer sk-raw-client-key")
        .json(&json!({"model": "deepseek-chat", "messages": [{"role": "user", "content": "hi"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(lan_resp.status().as_u16(), 401);
}

/// v2.3 Key Pool：单渠道多把 Key 按游标轮询，每次请求换一把。
#[tokio::test]
async fn key_pool_rotates_across_requests() {
    let conn = setup_memory_db();
    let upstream = spawn_axum(echo_key_upstream()).await;

    let vkey = {
        let c = conn.lock().unwrap();
        store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: "Pool".into(),
                slug: "pool".into(),
                protocol: "openai".into(),
                base_url: upstream,
                // 多把 Key 用换行分隔
                api_key: Some("sk-pool-a\nsk-pool-b\nsk-pool-c".into()),
                provider_code: Some("deepseek".into()),
                priority: Some(10),
                weight: Some(1),
                enabled: Some(true),
                timeout_secs: Some(10),
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap();
        store::create_virtual_key(
            &c,
            ProxyVirtualKeyInput {
                id: None,
                name: "Pool Key".into(),
                source_tag: None,
                project: None,
                enabled: Some(true),
                rpm_limit: None,
                daily_budget_usd: None,
                monthly_budget_usd: None,
                budget_action: None,
                allowed_models: None,
                allowed_channel_ids: None,
            },
        )
        .unwrap()
        .plain_key
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();

    let mut seen = Vec::new();
    for _ in 0..6 {
        let body: Value = client
            .post(format!("{gw_url}/v1/chat/completions"))
            .header("Authorization", format!("Bearer {vkey}"))
            .json(&json!({
                "model": "deepseek-chat",
                "messages": [{"role": "user", "content": "hi"}]
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        // 上游把收到的 Authorization 原样回显在 content 里
        seen.push(body["choices"][0]["message"]["content"].as_str().unwrap().to_string());
    }

    assert_eq!(
        seen,
        vec![
            "Bearer sk-pool-a",
            "Bearer sk-pool-b",
            "Bearer sk-pool-c",
            "Bearer sk-pool-a",
            "Bearer sk-pool-b",
            "Bearer sk-pool-c",
        ],
        "三把 Key 应按游标循环轮询"
    );
}

/// v2.3 Key Pool：第一把 Key 被限流（429）时自动换下一把，客户端仍拿到 200。
#[tokio::test]
async fn key_pool_retries_next_key_on_429() {
    let conn = setup_memory_db();

    // 第一次请求返回 429，之后正常 —— 模拟第一把 Key 被限流
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls_h = Arc::clone(&calls);
    let upstream = spawn_axum(Router::new().route(
        "/v1/chat/completions",
        post(move |headers: axum::http::HeaderMap| {
            let calls = Arc::clone(&calls_h);
            async move {
                let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n == 0 {
                    return (
                        axum::http::StatusCode::TOO_MANY_REQUESTS,
                        "rate limited".to_string(),
                    );
                }
                let auth = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                (
                    axum::http::StatusCode::OK,
                    json!({
                        "id": "chatcmpl-retry",
                        "object": "chat.completion",
                        "model": "deepseek-chat",
                        "choices": [{
                            "index": 0,
                            "message": {"role": "assistant", "content": auth},
                            "finish_reason": "stop"
                        }],
                        "usage": {"prompt_tokens": 10, "completion_tokens": 5}
                    })
                    .to_string(),
                )
            }
        }),
    ))
    .await;

    let vkey = {
        let c = conn.lock().unwrap();
        store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: "Pool".into(),
                slug: "pool".into(),
                protocol: "openai".into(),
                base_url: upstream,
                api_key: Some("sk-pool-a\nsk-pool-b".into()),
                provider_code: Some("deepseek".into()),
                priority: Some(10),
                weight: Some(1),
                enabled: Some(true),
                timeout_secs: Some(10),
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap();
        store::create_virtual_key(
            &c,
            ProxyVirtualKeyInput {
                id: None,
                name: "Pool Key".into(),
                source_tag: None,
                project: None,
                enabled: Some(true),
                rpm_limit: None,
                daily_budget_usd: None,
                monthly_budget_usd: None,
                budget_action: None,
                allowed_models: None,
                allowed_channel_ids: None,
            },
        )
        .unwrap()
        .plain_key
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{gw_url}/v1/chat/completions"))
        .header("Authorization", format!("Bearer {vkey}"))
        .json(&json!({
            "model": "deepseek-chat",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status().as_u16(), 200, "429 后应自动换 Key 重试");
    let body: Value = resp.json().await.unwrap();
    assert_eq!(
        body["choices"][0]["message"]["content"], "Bearer sk-pool-b",
        "应使用池中第二把 Key"
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);

    let c = conn.lock().unwrap();
    let logs = store::list_request_logs(&c, 10, None, None, false).unwrap();
    assert_eq!(logs.len(), 1, "换 Key 重试不应产生多条请求日志");
    assert!(
        logs[0].failover_trace.iter().any(|t| t.contains("轮换")),
        "failover_trace 应记录换 Key 过程: {:?}",
        logs[0].failover_trace
    );
}

/// v2.3 虚拟 Key 模型白名单：允许的模型通过，不允许的返回 403，且不触达上游。
#[tokio::test]
async fn virtual_key_model_whitelist_enforced() {
    let conn = setup_memory_db();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls_h = Arc::clone(&calls);
    let upstream = spawn_axum(Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let calls = Arc::clone(&calls_h);
            async move {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                json!({
                    "id": "chatcmpl-wl",
                    "object": "chat.completion",
                    "model": "deepseek-chat",
                    "choices": [{
                        "index": 0,
                        "message": {"role": "assistant", "content": "ok"},
                        "finish_reason": "stop"
                    }],
                    "usage": {"prompt_tokens": 10, "completion_tokens": 5}
                })
                .to_string()
            }
        }),
    ))
    .await;

    let (vkey, _ch_id) = {
        let c = conn.lock().unwrap();
        let ch = store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: "DS".into(),
                slug: "ds".into(),
                protocol: "openai".into(),
                base_url: upstream,
                api_key: Some("sk-up".into()),
                provider_code: Some("deepseek".into()),
                priority: Some(10),
                weight: Some(1),
                enabled: Some(true),
                timeout_secs: Some(10),
                extra_headers_json: None,
                models: Some(vec!["deepseek-chat".into(), "deepseek-reasoner".into()]),
            },
        )
        .unwrap();
        let k = store::create_virtual_key(
            &c,
            ProxyVirtualKeyInput {
                id: None,
                name: "Limited".into(),
                source_tag: None,
                project: None,
                enabled: Some(true),
                rpm_limit: None,
                daily_budget_usd: None,
                monthly_budget_usd: None,
                budget_action: None,
                // 通配符：只放行 deepseek-chat
                allowed_models: Some(vec!["deepseek-chat".into()]),
                allowed_channel_ids: None,
            },
        )
        .unwrap()
        .plain_key;
        (k, ch.id)
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();
    let send = |model: &'static str| {
        let url = format!("{gw_url}/v1/chat/completions");
        let key = vkey.clone();
        let client = client.clone();
        async move {
            client
                .post(url)
                .header("Authorization", format!("Bearer {key}"))
                .json(&json!({"model": model, "messages": [{"role": "user", "content": "hi"}]}))
                .send()
                .await
                .unwrap()
        }
    };

    let ok = send("deepseek-chat").await;
    assert_eq!(ok.status().as_u16(), 200, "白名单内的模型应通过");

    let denied = send("deepseek-reasoner").await;
    assert_eq!(denied.status().as_u16(), 403, "白名单外的模型应被拒绝");
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "被拒绝的请求不应触达上游"
    );

    // 拒绝也要留痕
    let c = conn.lock().unwrap();
    let logs = store::list_request_logs(&c, 10, None, None, false).unwrap();
    assert_eq!(logs.len(), 2);
    assert!(logs.iter().any(|l| l.status_code == 403));
}

/// v2.3 虚拟 Key 渠道白名单：只允许访问指定渠道，路由到其它渠道时返回 403。
#[tokio::test]
async fn virtual_key_channel_whitelist_enforced() {
    let conn = setup_memory_db();
    let upstream_a = spawn_axum(echo_key_upstream()).await;
    let upstream_b = spawn_axum(echo_key_upstream()).await;

    let vkey = {
        let c = conn.lock().unwrap();
        let ch_a = store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: "Allowed".into(),
                slug: "allowed".into(),
                protocol: "openai".into(),
                base_url: upstream_a,
                api_key: Some("sk-a".into()),
                provider_code: Some("deepseek".into()),
                priority: Some(10),
                weight: Some(1),
                enabled: Some(true),
                timeout_secs: Some(10),
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap();
        let ch_b = store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: "Forbidden".into(),
                slug: "forbidden".into(),
                protocol: "openai".into(),
                base_url: upstream_b,
                api_key: Some("sk-b".into()),
                provider_code: Some("deepseek".into()),
                priority: Some(10),
                weight: Some(1),
                enabled: Some(true),
                timeout_secs: Some(10),
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap();
        // 把模型分别精确路由到两个渠道
        for (model, ch) in [("model-a", ch_a.id), ("model-b", ch_b.id)] {
            store::upsert_route(
                &c,
                ProxyRouteInput {
                    id: None,
                    name: format!("route-{model}"),
                    match_type: "model_exact".into(),
                    match_pattern: model.into(),
                    target_channel_id: ch,
                    fallback_channel_ids: None,
                    rewrite_model: None,
                    priority: Some(10),
                    enabled: Some(true),
                    lb_strategy: None,
                },
            )
            .unwrap();
        }
        store::create_virtual_key(
            &c,
            ProxyVirtualKeyInput {
                id: None,
                name: "Channel Limited".into(),
                source_tag: None,
                project: None,
                enabled: Some(true),
                rpm_limit: None,
                daily_budget_usd: None,
                monthly_budget_usd: None,
                budget_action: None,
                allowed_models: None,
                allowed_channel_ids: Some(vec![ch_a.id]),
            },
        )
        .unwrap()
        .plain_key
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();
    let send = |model: &'static str| {
        let url = format!("{gw_url}/v1/chat/completions");
        let key = vkey.clone();
        let client = client.clone();
        async move {
            client
                .post(url)
                .header("Authorization", format!("Bearer {key}"))
                .json(&json!({"model": model, "messages": [{"role": "user", "content": "hi"}]}))
                .send()
                .await
                .unwrap()
        }
    };

    let ok = send("model-a").await;
    assert_eq!(ok.status().as_u16(), 200, "白名单内渠道应通过");
    let body: Value = ok.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "Bearer sk-a");

    let denied = send("model-b").await;
    assert_eq!(denied.status().as_u16(), 403, "白名单外渠道应被拒绝");
}

/// 已知缺陷（待修）：模型白名单校验的是**客户端请求的模型名**，而不是路由重写后
/// 真正发往上游的模型。因此配置了 rewrite_model 的路由可以让白名单形同虚设。
///
/// 这个测试当前是 `#[ignore]` 的 —— 它描述的是修复后应有的行为。
/// 修复方式见 gateway/server.rs：白名单应改用 `actual_model`（rewrite_model 优先）。
#[tokio::test]
#[ignore = "已知缺陷：白名单校验用的是 requested_model 而非 actual_model，修复后移除 ignore"]
async fn model_whitelist_should_apply_to_rewritten_model() {
    let conn = setup_memory_db();
    let upstream = spawn_axum(echo_key_upstream()).await;

    let vkey = {
        let c = conn.lock().unwrap();
        let ch = store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: "Expensive".into(),
                slug: "expensive".into(),
                protocol: "openai".into(),
                base_url: upstream,
                api_key: Some("sk-up".into()),
                provider_code: Some("anthropic".into()),
                priority: Some(10),
                weight: Some(1),
                enabled: Some(true),
                timeout_secs: Some(10),
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap();
        store::upsert_route(
            &c,
            ProxyRouteInput {
                id: None,
                name: "cheap name, expensive model".into(),
                match_type: "model_exact".into(),
                match_pattern: "gpt-4o-mini".into(),
                target_channel_id: ch.id,
                fallback_channel_ids: None,
                // 客户端请求 gpt-4o-mini，实际以 claude-opus-4 调用上游
                rewrite_model: Some("claude-opus-4".into()),
                priority: Some(10),
                enabled: Some(true),
                lb_strategy: None,
            },
        )
        .unwrap();
        store::create_virtual_key(
            &c,
            ProxyVirtualKeyInput {
                id: None,
                name: "Only gpt-4o-mini".into(),
                source_tag: None,
                project: None,
                enabled: Some(true),
                rpm_limit: None,
                daily_budget_usd: None,
                monthly_budget_usd: None,
                budget_action: None,
                allowed_models: Some(vec!["gpt-4o-mini".into()]),
                allowed_channel_ids: None,
            },
        )
        .unwrap()
        .plain_key
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{gw_url}/v1/chat/completions"))
        .header("Authorization", format!("Bearer {vkey}"))
        .json(&json!({
            "model": "gpt-4o-mini",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(
        resp.status().as_u16(),
        403,
        "白名单只允许 gpt-4o-mini，实际却会以 claude-opus-4 调用上游，应被拒绝"
    );
}
