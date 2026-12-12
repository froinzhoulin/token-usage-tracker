//! 反向代理网关端到端集成测试：
//! - 兼容 `/api/v1/ping` 与 `/api/v1/usage`
//! - 混合鉴权（本地虚拟 Key、透传、局域网 `0.0.0.0` 拦截）
//! - 模型通配符路由 + 模型名重写 + 主渠道 500 自动 Failover 切换
//! - 单渠道多 Key 轮询（v2.3 Key Pool）与 429 自动换 Key
//! - 虚拟 Key 模型白名单 / 渠道白名单（v2.3）
//! - Anthropic → OpenAI（流式 & 非流式）与 OpenAI → Anthropic 双向协议互转
//! - 流式「首个内容」门槛：产出内容前失败可换渠道；放行后失败如实报错
//! - 失败分类：限流冷却并换渠道；400/401 不冷却也不换渠道；组级总预算耗尽返回 504
//! - 会话亲和：对话留在回答过它的渠道上；回答失败后丢弃亲和
//! - 请求日志记录选路原因

use std::sync::{Arc, Mutex};

use axum::routing::post;
use axum::{Json, Router};
use bytes::Bytes;
use rusqlite::Connection;
use serde_json::{json, Value};

use token_usage_tracker_lib::db;
use token_usage_tracker_lib::gateway::guard::RateLimiter;
use token_usage_tracker_lib::gateway::router::ChannelHealth;
use token_usage_tracker_lib::gateway::server::{build_router, GatewayAppState};
use token_usage_tracker_lib::gateway::store::{
    self, ProxyChannelInput, ProxyGroupInput, ProxyRouteInput, ProxyVirtualKeyInput,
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
    gateway_state_with_budget(conn, token_usage_tracker_lib::gateway::server::WALK_BUDGET_SECS)
}

fn gateway_state_with_budget(conn: &Arc<Mutex<Connection>>, walk_budget_secs: u64) -> GatewayAppState {
    GatewayAppState {
        conn: Arc::clone(conn),
        http: reqwest::Client::new(),
        limiter: Arc::new(RateLimiter::default()),
        health: Arc::new(ChannelHealth::default()),
        key_cursor: Arc::new(Mutex::new(std::collections::HashMap::new())),
        rounds: Arc::new(token_usage_tracker_lib::gateway::smooth::SmoothRounds::new()),
        affinity: Arc::new(token_usage_tracker_lib::gateway::affinity::Affinity::new(Arc::clone(conn))),
        walk_budget_secs,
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

// ===========================================================================
// 流式「首个内容」门槛
// ===========================================================================

/// 注册一个渠道 + 一把虚拟 Key，返回明文 Key。
fn single_channel(
    conn: &Arc<Mutex<Connection>>,
    slug: &str,
    base_url: String,
    api_key: Option<&str>,
) -> String {
    let c = conn.lock().unwrap();
    store::upsert_channel(
        &c,
        ProxyChannelInput {
            id: None,
            name: slug.into(),
            slug: slug.into(),
            protocol: "openai".into(),
            base_url,
            api_key: api_key.map(|s| s.to_string()),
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
    store::create_virtual_key(&c, test_vkey_input())
        .unwrap()
        .plain_key
}

fn test_vkey_input() -> ProxyVirtualKeyInput {
    ProxyVirtualKeyInput {
        id: None,
        name: "Stream Key".into(),
        source_tag: None,
        project: None,
        enabled: Some(true),
        rpm_limit: None,
        daily_budget_usd: None,
        monthly_budget_usd: None,
        budget_action: None,
        allowed_models: None,
        allowed_channel_ids: None,
    }
}

const OK_SSE: &str = "data: {\"id\":\"c1\",\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"},\"finish_reason\":null}]}\n\n\
                     data: {\"id\":\"c1\",\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2}}\n\n\
                     data: [DONE]\n\n";

/// 上游 HTTP 200，但流里第一个事件就是 error —— 属于「产出内容前失败」，
/// 客户端一个字节都没收到，应换到备用渠道，拿到一份完整的回答。
#[tokio::test]
async fn stream_inband_error_before_content_fails_over() {
    let conn = setup_memory_db();

    let bad = spawn_axum(Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            axum::response::Response::builder()
                .status(200)
                .header("content-type", "text/event-stream")
                .body(axum::body::Body::from(
                    "data: {\"error\":{\"message\":\"upstream is out of credit\"}}\n\n",
                ))
                .unwrap()
        }),
    ))
    .await;
    let good = spawn_axum(Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            axum::response::Response::builder()
                .status(200)
                .header("content-type", "text/event-stream")
                .body(axum::body::Body::from(OK_SSE))
                .unwrap()
        }),
    ))
    .await;

    let vkey = {
        let c = conn.lock().unwrap();
        let ch_bad = store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: "Bad".into(),
                slug: "bad".into(),
                protocol: "openai".into(),
                base_url: bad,
                api_key: Some("sk-bad".into()),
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
                name: "Good".into(),
                slug: "good".into(),
                protocol: "openai".into(),
                base_url: good,
                api_key: Some("sk-good".into()),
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
                name: "r".into(),
                match_type: "model_exact".into(),
                match_pattern: "deepseek-chat".into(),
                target_channel_id: ch_bad.id,
                fallback_channel_ids: Some(vec![ch_good.id]),
                rewrite_model: None,
                priority: Some(10),
                enabled: Some(true),
                lb_strategy: None,
            },
        )
        .unwrap();
        store::create_virtual_key(&c, test_vkey_input())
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
            "stream": true,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status().as_u16(), 200);
    let text = resp.text().await.unwrap();
    assert!(
        text.contains("hello"),
        "应拿到备用渠道的完整回答, got: {text}"
    );
    assert!(
        text.contains("[DONE]"),
        "流应正常结束, got: {text}"
    );
    assert!(
        !text.contains("upstream is out of credit"),
        "客户端不应看到失败渠道的错误, got: {text}"
    );

    let c = conn.lock().unwrap();
    let logs = store::list_request_logs(&c, 10, None, None, false).unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].channel_name.as_deref(), Some("Good"));
    assert!(
        logs[0].failover_trace.iter().any(|t| t.contains("Bad")),
        "failover_trace 应记录切换: {:?}",
        logs[0].failover_trace
    );
}

/// 唯一渠道在产出内容前就失败：没有候选可换，客户端应拿到 502 的 JSON 错误，
/// 而不是一份空的 200 流。
#[tokio::test]
async fn stream_failure_before_content_returns_502() {
    let conn = setup_memory_db();
    let bad = spawn_axum(Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            axum::response::Response::builder()
                .status(200)
                .header("content-type", "text/event-stream")
                .body(axum::body::Body::from("event: error\ndata: {\"type\":\"error\"}\n\n"))
                .unwrap()
        }),
    ))
    .await;

    let vkey = single_channel(&conn, "only", bad, Some("sk-only"));

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{gw_url}/v1/chat/completions"))
        .header("Authorization", format!("Bearer {vkey}"))
        .json(&json!({
            "model": "deepseek-chat",
            "stream": true,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(
        resp.status().as_u16(),
        502,
        "无候选可换时应返回 502, 而不是 200 空流"
    );
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    assert!(ct.contains("json"), "应是 JSON 错误, got content-type: {ct}");
}

/// 流已经放行（客户端收到了内容）之后上游才失败：不能换人，也不能发正常结束事件。
/// 客户端应收到错误事件，且日志记为失败。
#[tokio::test]
async fn stream_failure_after_content_reports_error_not_clean_end() {
    let conn = setup_memory_db();

    // 必须分两个 chunk、且中间有间隔：门槛只扣住第一个 chunk。
    // 若内容与 error 在同一个 chunk 里，门槛会判为「产出内容前失败」并换渠道/返回 502 ——
    // 那是更安全的路径（客户端一个字节都没收到），由上一个测试覆盖。
    let flaky = spawn_axum(Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            let first = "data: {\"id\":\"c1\",\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"},\"finish_reason\":null}]}\n\n";
            let second = "data: {\"error\":{\"message\":\"boom\"}}\n\n";
            let body = futures_util::stream::unfold(0u8, move |state| async move {
                match state {
                    0 => Some((Ok::<Bytes, std::io::Error>(Bytes::from(first)), 1)),
                    1 => {
                        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                        Some((Ok(Bytes::from(second)), 2))
                    }
                    _ => None,
                }
            });
            axum::response::Response::builder()
                .status(200)
                .header("content-type", "text/event-stream")
                .body(axum::body::Body::from_stream(body))
                .unwrap()
        }),
    ))
    .await;

    let vkey = single_channel(&conn, "flaky", flaky, Some("sk-flaky"));

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{gw_url}/v1/chat/completions"))
        .header("Authorization", format!("Bearer {vkey}"))
        .json(&json!({
            "model": "deepseek-chat",
            "stream": true,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status().as_u16(), 200, "响应头已经发出，无法改状态码");
    let text = resp.text().await.unwrap();
    assert!(text.contains("partial"), "已发出的内容应保留, got: {text}");
    assert!(
        !text.contains("[DONE]"),
        "绝不能发正常结束事件, got: {text}"
    );
    assert!(
        text.contains("\"error\""),
        "应如实告知客户端出错, got: {text}"
    );

    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    let c = conn.lock().unwrap();
    let logs = store::list_request_logs(&c, 10, None, None, false).unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].status_code, 502, "放行后失败应记为失败");
    assert!(
        logs[0]
            .error_message
            .as_deref()
            .unwrap_or("")
            .contains("已向客户端发出部分内容"),
        "错误信息应说明内容被截断: {:?}",
        logs[0].error_message
    );
}

/// 正常的流不能被门槛改变：内容原样送达并正常结束。
#[tokio::test]
async fn stream_normal_flow_unchanged_by_gate() {
    let conn = setup_memory_db();
    let good = spawn_axum(Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            axum::response::Response::builder()
                .status(200)
                .header("content-type", "text/event-stream")
                .body(axum::body::Body::from(OK_SSE))
                .unwrap()
        }),
    ))
    .await;

    let vkey = single_channel(&conn, "ok", good, Some("sk-ok"));

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{gw_url}/v1/chat/completions"))
        .header("Authorization", format!("Bearer {vkey}"))
        .json(&json!({
            "model": "deepseek-chat",
            "stream": true,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status().as_u16(), 200);
    let text = resp.text().await.unwrap();
    assert!(text.contains("hello"), "got: {text}");
    assert!(text.contains("[DONE]"), "got: {text}");
    assert!(!text.contains("\"error\""), "正常流不应有错误事件, got: {text}");

    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    let c = conn.lock().unwrap();
    let logs = store::list_request_logs(&c, 10, None, None, false).unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].status_code, 200);
    assert_eq!(logs[0].prompt_tokens, Some(5));
    assert_eq!(logs[0].completion_tokens, Some(2));
}

// ===========================================================================
// 平滑加权轮询
// ===========================================================================

/// 权重 3:1 的两个渠道，8 次请求应稳定按 6:2 分布且每个周期内比例精确 ——
/// 随机抽签做不到这一点（小样本下会聚团）。
#[tokio::test]
async fn weighted_route_spreads_smoothly() {
    let conn = setup_memory_db();
    let up_a = spawn_axum(echo_key_upstream()).await;
    let up_b = spawn_axum(echo_key_upstream()).await;

    let vkey = {
        let c = conn.lock().unwrap();
        let ch_a = store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: "Heavy".into(),
                slug: "heavy".into(),
                protocol: "openai".into(),
                base_url: up_a,
                api_key: Some("sk-heavy".into()),
                provider_code: Some("deepseek".into()),
                priority: Some(10),
                weight: Some(3),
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
                name: "Light".into(),
                slug: "light".into(),
                protocol: "openai".into(),
                base_url: up_b,
                api_key: Some("sk-light".into()),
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
        store::upsert_route(
            &c,
            ProxyRouteInput {
                id: None,
                name: "weighted".into(),
                match_type: "model_exact".into(),
                match_pattern: "deepseek-chat".into(),
                // 备用链留空：候选只有这两个，权重才有意义
                target_channel_id: ch_a.id,
                fallback_channel_ids: Some(vec![ch_b.id]),
                rewrite_model: None,
                priority: Some(10),
                enabled: Some(true),
                lb_strategy: Some("weighted".into()),
            },
        )
        .unwrap();
        store::create_virtual_key(&c, test_vkey_input())
            .unwrap()
            .plain_key
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();

    let mut seq = Vec::new();
    for _ in 0..8 {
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
        // 上游回显自己的 Key，据此判断是哪个渠道
        let auth = body["choices"][0]["message"]["content"].as_str().unwrap();
        seq.push(if auth.contains("sk-heavy") { "H" } else { "L" });
    }

    let heavy = seq.iter().filter(|x| **x == "H").count();
    assert_eq!(heavy, 6, "权重 3 应得 6/8: {seq:?}");
    assert_eq!(seq.iter().filter(|x| **x == "L").count(), 2, "{seq:?}");
    // 周期为 4，且每个周期内比例精确
    assert_eq!(&seq[..4], &seq[4..], "应按周期 4 重复: {seq:?}");
    for w in seq.windows(4) {
        assert_eq!(
            w.iter().filter(|x| **x == "H").count(),
            3,
            "每个周期应恰好 3 个 H: {seq:?}"
        );
    }
    // 随机抽签可能出现的聚团形态
    assert_ne!(seq, vec!["H", "H", "H", "H", "L", "L", "L", "L"]);
}

/// 冷却中的渠道不参与加权轮询；它恢复后接回自己的份额。
#[tokio::test]
async fn weighted_route_skips_cooling_channel() {
    let conn = setup_memory_db();
    let up_a = spawn_axum(echo_key_upstream()).await;
    let up_b = spawn_axum(echo_key_upstream()).await;

    let (vkey, heavy_id) = {
        let c = conn.lock().unwrap();
        let ch_a = store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: "Heavy".into(),
                slug: "heavy".into(),
                protocol: "openai".into(),
                base_url: up_a,
                api_key: Some("sk-heavy".into()),
                provider_code: Some("deepseek".into()),
                priority: Some(10),
                weight: Some(3),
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
                name: "Light".into(),
                slug: "light".into(),
                protocol: "openai".into(),
                base_url: up_b,
                api_key: Some("sk-light".into()),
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
        store::upsert_route(
            &c,
            ProxyRouteInput {
                id: None,
                name: "weighted".into(),
                match_type: "model_exact".into(),
                match_pattern: "deepseek-chat".into(),
                target_channel_id: ch_a.id,
                fallback_channel_ids: Some(vec![ch_b.id]),
                rewrite_model: None,
                priority: Some(10),
                enabled: Some(true),
                lb_strategy: Some("weighted".into()),
            },
        )
        .unwrap();
        let k = store::create_virtual_key(&c, test_vkey_input())
            .unwrap()
            .plain_key;
        (k, ch_a.id)
    };

    let state = gateway_state(&conn);
    // 让 Heavy 进入冷却
    state.health.mark_unhealthy(heavy_id, 30);
    let gw_url = spawn_axum(build_router(state)).await;
    let client = reqwest::Client::new();

    for _ in 0..4 {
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
        let auth = body["choices"][0]["message"]["content"].as_str().unwrap();
        assert!(
            auth.contains("sk-light"),
            "Heavy 冷却中，应全部走 Light, got: {auth}"
        );
    }
}

/// failover 策略不受加权影响：严格按列表顺序，不轮转。
#[tokio::test]
async fn failover_strategy_keeps_listed_order() {
    let conn = setup_memory_db();
    let up_a = spawn_axum(echo_key_upstream()).await;
    let up_b = spawn_axum(echo_key_upstream()).await;

    let vkey = {
        let c = conn.lock().unwrap();
        let ch_a = store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: "Primary".into(),
                slug: "primary".into(),
                protocol: "openai".into(),
                base_url: up_a,
                api_key: Some("sk-primary".into()),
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
                name: "Backup".into(),
                slug: "backup".into(),
                protocol: "openai".into(),
                base_url: up_b,
                api_key: Some("sk-backup".into()),
                provider_code: Some("deepseek".into()),
                priority: Some(10),
                weight: Some(5),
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
                name: "failover".into(),
                match_type: "model_exact".into(),
                match_pattern: "deepseek-chat".into(),
                target_channel_id: ch_a.id,
                fallback_channel_ids: Some(vec![ch_b.id]),
                rewrite_model: None,
                priority: Some(10),
                enabled: Some(true),
                lb_strategy: Some("failover".into()),
            },
        )
        .unwrap();
        store::create_virtual_key(&c, test_vkey_input())
            .unwrap()
            .plain_key
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();

    for _ in 0..4 {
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
        let auth = body["choices"][0]["message"]["content"].as_str().unwrap();
        assert!(
            auth.contains("sk-primary"),
            "failover 策略应始终先用主渠道（即使备用权重更高）, got: {auth}"
        );
    }
}

// ===========================================================================
// 路由组
// ===========================================================================

/// 回显收到的模型名的上游 —— 用于验证组成员指定的模型真的发到了上游。
fn echo_model_upstream() -> Router {
    Router::new().route(
        "/v1/chat/completions",
        post(|Json(body): Json<Value>| async move {
            let model = body["model"].as_str().unwrap_or("").to_string();
            json!({
                "id": "chatcmpl-echo-model",
                "object": "chat.completion",
                "model": model,
                "choices": [{
                    "index": 0,
                    "message": {"role": "assistant", "content": model},
                    "finish_reason": "stop"
                }],
                "usage": {"prompt_tokens": 10, "completion_tokens": 5}
            })
            .to_string()
        }),
    )
}

fn add_channel(conn: &Arc<Mutex<Connection>>, slug: &str, base_url: String, models: Vec<String>) -> i64 {
    let c = conn.lock().unwrap();
    store::upsert_channel(
        &c,
        ProxyChannelInput {
            id: None,
            name: slug.into(),
            slug: slug.into(),
            protocol: "openai".into(),
            base_url,
            api_key: Some(format!("sk-{slug}")),
            provider_code: Some("deepseek".into()),
            priority: Some(10),
            weight: Some(1),
            enabled: Some(true),
            timeout_secs: Some(10),
            extra_headers_json: None,
            models: Some(models),
        },
    )
    .unwrap()
    .id
}

/// 请求 `group/<slug>`：按成员顺序选渠道，且上游收到的是成员指定的模型。
#[tokio::test]
async fn route_group_serves_first_member_with_its_model() {
    let conn = setup_memory_db();
    let up_a = spawn_axum(echo_model_upstream()).await;
    let up_b = spawn_axum(echo_model_upstream()).await;

    let ch_a = add_channel(&conn, "a", up_a, vec!["model-a".into()]);
    let ch_b = add_channel(&conn, "b", up_b, vec!["model-b".into()]);

    let vkey = {
        let c = conn.lock().unwrap();
        store::upsert_group(
            &c,
            ProxyGroupInput {
                id: None,
                name: "写代码".into(),
                slug: "coding".into(),
                description: None,
                enabled: Some(true),
                members: vec![
                    store::GroupMemberInput { channel_id: ch_a, model: "model-a".into() },
                    store::GroupMemberInput { channel_id: ch_b, model: "model-b".into() },
                ],
            },
        )
        .unwrap();
        store::create_virtual_key(&c, test_vkey_input()).unwrap().plain_key
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();
    let body: Value = client
        .post(format!("{gw_url}/v1/chat/completions"))
        .header("Authorization", format!("Bearer {vkey}"))
        .json(&json!({
            "model": "group/coding",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(
        body["choices"][0]["message"]["content"], "model-a",
        "上游收到的应是第一个成员的模型，而不是客户端请求的 group/coding"
    );
}

/// 主成员不可用时按成员顺序切到下一个，客户端仍然只看到组名。
#[tokio::test]
async fn route_group_fails_over_to_next_member() {
    let conn = setup_memory_db();
    let bad = spawn_axum(Router::new().route(
        "/v1/chat/completions",
        post(|| async { (axum::http::StatusCode::INTERNAL_SERVER_ERROR, "down") }),
    ))
    .await;
    let good = spawn_axum(echo_model_upstream()).await;

    let ch_bad = add_channel(&conn, "bad", bad, vec!["model-bad".into()]);
    let ch_good = add_channel(&conn, "good", good, vec!["model-good".into()]);

    let vkey = {
        let c = conn.lock().unwrap();
        store::upsert_group(
            &c,
            ProxyGroupInput {
                id: None,
                name: "带备用".into(),
                slug: "with-backup".into(),
                description: None,
                enabled: Some(true),
                members: vec![
                    store::GroupMemberInput { channel_id: ch_bad, model: "model-bad".into() },
                    store::GroupMemberInput { channel_id: ch_good, model: "model-good".into() },
                ],
            },
        )
        .unwrap();
        store::create_virtual_key(&c, test_vkey_input()).unwrap().plain_key
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{gw_url}/v1/chat/completions"))
        .header("Authorization", format!("Bearer {vkey}"))
        .json(&json!({
            "model": "group/with-backup",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(
        body["choices"][0]["message"]["content"], "model-good",
        "应切到第二个成员，并用它自己的模型"
    );

    let c = conn.lock().unwrap();
    let logs = store::list_request_logs(&c, 10, None, None, false).unwrap();
    assert_eq!(logs.len(), 1);
    assert!(
        logs[0].failover_trace.iter().any(|t| t.contains("bad")),
        "failover_trace 应记录成员切换: {:?}",
        logs[0].failover_trace
    );
}

/// 组名出现在 /v1/models 里，Agent 可以自动发现。
#[tokio::test]
async fn route_group_listed_in_models_endpoint() {
    let conn = setup_memory_db();
    let up = spawn_axum(echo_model_upstream()).await;
    let ch = add_channel(&conn, "a", up, vec!["model-a".into()]);

    let vkey = {
        let c = conn.lock().unwrap();
        store::upsert_group(
            &c,
            ProxyGroupInput {
                id: None,
                name: "每日编程".into(),
                slug: "daily".into(),
                description: None,
                enabled: Some(true),
                members: vec![store::GroupMemberInput { channel_id: ch, model: "model-a".into() }],
            },
        )
        .unwrap();
        store::create_virtual_key(&c, test_vkey_input()).unwrap().plain_key
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();
    let body: Value = client
        .get(format!("{gw_url}/v1/models"))
        .header("Authorization", format!("Bearer {vkey}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let ids: Vec<&str> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert!(ids.contains(&"group/daily"), "组名应可见: {ids:?}");
}

/// 不存在的组返回 502，而不是悄悄落到其它路由规则上。
#[tokio::test]
async fn unknown_group_is_not_silently_routed_elsewhere() {
    let conn = setup_memory_db();
    let up = spawn_axum(echo_model_upstream()).await;
    let ch = add_channel(&conn, "a", up, vec!["model-a".into()]);

    // 一条会匹配任意 group-* 的规则：组解析必须优先于它，且未知组不能落到它上面
    {
        let c = conn.lock().unwrap();
        store::upsert_route(
            &c,
            ProxyRouteInput {
                id: None,
                name: "catch-all".into(),
                match_type: "model_glob".into(),
                match_pattern: "group-*".into(),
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
    let vkey = {
        let c = conn.lock().unwrap();
        store::create_virtual_key(&c, test_vkey_input()).unwrap().plain_key
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{gw_url}/v1/chat/completions"))
        .header("Authorization", format!("Bearer {vkey}"))
        .json(&json!({
            "model": "group/nope",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status().as_u16(),
        502,
        "未知组应明确失败，不能被通配规则兜住"
    );
}

/// 禁用的组不再解析；成员全部被删的组也是。
#[tokio::test]
async fn disabled_group_is_not_resolved() {
    let conn = setup_memory_db();
    let up = spawn_axum(echo_model_upstream()).await;
    let ch = add_channel(&conn, "a", up, vec!["model-a".into()]);

    let vkey = {
        let c = conn.lock().unwrap();
        store::upsert_group(
            &c,
            ProxyGroupInput {
                id: None,
                name: "停用的组".into(),
                slug: "off".into(),
                description: None,
                enabled: Some(false),
                members: vec![store::GroupMemberInput { channel_id: ch, model: "model-a".into() }],
            },
        )
        .unwrap();
        store::create_virtual_key(&c, test_vkey_input()).unwrap().plain_key
    };

    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{gw_url}/v1/chat/completions"))
        .header("Authorization", format!("Bearer {vkey}"))
        .json(&json!({
            "model": "group/off",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_ne!(resp.status().as_u16(), 200, "禁用的组不应被解析");
}

// ===========================================================================
// 失败分类（对齐 magpie：不是所有失败都该冷却，也不是所有失败都该换渠道）
// ===========================================================================

/// 恒返回指定状态与正文的最小上游，并统计被调用了几次。
fn status_upstream(
    calls: Arc<std::sync::atomic::AtomicUsize>,
    status: u16,
    body: &'static str,
) -> Router {
    Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let calls = Arc::clone(&calls);
            async move {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                (
                    axum::http::StatusCode::from_u16(status).unwrap(),
                    body.to_string(),
                )
            }
        }),
    )
}

/// 两个渠道 + 一条模型精确路由（策略由参数决定）+ 一把虚拟 Key。
fn two_channel_route(
    conn: &Arc<Mutex<Connection>>,
    up_a: String,
    up_b: String,
    strategy: &str,
) -> (String, i64, i64) {
    let c = conn.lock().unwrap();
    let mk = |slug: &str, base_url: String| {
        store::upsert_channel(
            &c,
            ProxyChannelInput {
                id: None,
                name: slug.into(),
                slug: slug.into(),
                protocol: "openai".into(),
                base_url,
                api_key: Some(format!("sk-{slug}")),
                provider_code: Some("deepseek".into()),
                priority: Some(10),
                weight: Some(1),
                enabled: Some(true),
                timeout_secs: Some(10),
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap()
    };
    let ch_a = mk("a", up_a);
    let ch_b = mk("b", up_b);
    store::upsert_route(
        &c,
        ProxyRouteInput {
            id: None,
            name: "r".into(),
            match_type: "model_exact".into(),
            match_pattern: "deepseek-chat".into(),
            target_channel_id: ch_a.id,
            fallback_channel_ids: Some(vec![ch_b.id]),
            rewrite_model: None,
            priority: Some(10),
            enabled: Some(true),
            lb_strategy: Some(strategy.into()),
        },
    )
    .unwrap();
    let key = store::create_virtual_key(&c, test_vkey_input())
        .unwrap()
        .plain_key;
    (key, ch_a.id, ch_b.id)
}

async fn ask(gw_url: &str, vkey: &str, session: Option<&str>) -> reqwest::Response {
    let client = reqwest::Client::new();
    let mut req = client
        .post(format!("{gw_url}/v1/chat/completions"))
        .header("Authorization", format!("Bearer {vkey}"))
        .json(&json!({
            "model": "deepseek-chat",
            "messages": [{"role": "user", "content": "hi"}]
        }));
    if let Some(s) = session {
        req = req.header("x-session-id", s);
    }
    req.send().await.unwrap()
}

/// 400：请求自己的错 —— 不冷却主渠道、不换备用渠道，上游的回应如实交给客户端。
#[tokio::test]
async fn request_fault_400_is_passed_through_without_failover() {
    let conn = setup_memory_db();
    let bad_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let good_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let bad = spawn_axum(status_upstream(
        Arc::clone(&bad_calls),
        400,
        r#"{"error":{"message":"invalid request: tools[0].input_schema is invalid"}}"#,
    ))
    .await;
    let good = spawn_axum(status_upstream(
        Arc::clone(&good_calls),
        200,
        r#"{"id":"ok","model":"deepseek-chat","choices":[{"index":0,"message":{"role":"assistant","content":"ok"}}],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#,
    ))
    .await;
    let (vkey, a_id, _b_id) = two_channel_route(&conn, bad, good, "failover");

    let state = gateway_state(&conn);
    let health = Arc::clone(&state.health);
    let gw_url = spawn_axum(build_router(state)).await;

    let resp = ask(&gw_url, &vkey, None).await;
    assert_eq!(resp.status().as_u16(), 400, "上游的 400 应如实转告");
    let text = resp.text().await.unwrap();
    assert!(text.contains("input_schema"), "got: {text}");
    assert_eq!(bad_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(
        good_calls.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "请求自己的错，换谁都一样，不该去问备用渠道"
    );
    assert!(!health.is_in_cooldown(a_id), "400 不是账号的错，不该冷却");

    let c = conn.lock().unwrap();
    let logs = store::list_request_logs(&c, 10, None, None, false).unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].status_code, 400);
    assert_eq!(logs[0].route_code.as_deref(), Some("rule"));
    assert!(
        logs[0]
            .failover_trace
            .iter()
            .any(|t| t.contains("请求被上游拒绝")),
        "{:?}",
        logs[0].failover_trace
    );
}

/// 401：Key 的问题 —— 池里只有一把 Key 时如实转告，不冷却整个渠道，也不换渠道。
#[tokio::test]
async fn auth_failure_with_single_key_rests_nobody() {
    let conn = setup_memory_db();
    let bad_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let good_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let bad = spawn_axum(status_upstream(
        Arc::clone(&bad_calls),
        401,
        r#"{"error":{"message":"invalid api key"}}"#,
    ))
    .await;
    let good = spawn_axum(status_upstream(
        Arc::clone(&good_calls),
        200,
        r#"{"id":"ok","model":"deepseek-chat","choices":[],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#,
    ))
    .await;
    let (vkey, a_id, _b_id) = two_channel_route(&conn, bad, good, "failover");

    let state = gateway_state(&conn);
    let health = Arc::clone(&state.health);
    let gw_url = spawn_axum(build_router(state)).await;

    let resp = ask(&gw_url, &vkey, None).await;
    assert_eq!(resp.status().as_u16(), 401);
    assert_eq!(good_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(!health.is_in_cooldown(a_id), "401 只说明这把 Key 不行");
}

/// 429：限流 —— 冷却主渠道并换备用渠道，客户端拿到 200。
#[tokio::test]
async fn rate_limit_rests_the_channel_and_fails_over() {
    let conn = setup_memory_db();
    let bad = spawn_axum(status_upstream(
        Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        429,
        r#"{"error":{"message":"Rate limit reached"}}"#,
    ))
    .await;
    let good = spawn_axum(echo_key_upstream()).await;
    let (vkey, a_id, _b_id) = two_channel_route(&conn, bad, good, "failover");

    let state = gateway_state(&conn);
    let health = Arc::clone(&state.health);
    let gw_url = spawn_axum(build_router(state)).await;

    let resp = ask(&gw_url, &vkey, None).await;
    assert_eq!(resp.status().as_u16(), 200);
    assert!(health.is_in_cooldown(a_id), "限流应让渠道冷却");

    let c = conn.lock().unwrap();
    let logs = store::list_request_logs(&c, 10, None, None, false).unwrap();
    assert_eq!(logs[0].channel_name.as_deref(), Some("b"));
    assert!(
        logs[0].failover_trace.iter().any(|t| t.contains("限流")),
        "{:?}",
        logs[0].failover_trace
    );
    let reason = logs[0].route_reason.as_deref().unwrap_or("");
    assert!(reason.contains("路由规则") && reason.contains("故障转移"), "{reason}");
}

/// 组级总预算：第一个候选耗尽了预算，第二个候选不再去问，网关自己报 504 并说明是预算耗尽。
#[tokio::test]
async fn walk_budget_exhausted_returns_504_without_asking_the_rest() {
    let conn = setup_memory_db();
    let slow = spawn_axum(Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            json!({"id": "late", "choices": [], "usage": {"prompt_tokens": 1, "completion_tokens": 1}})
                .to_string()
        }),
    ))
    .await;
    let good_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let good = spawn_axum(status_upstream(
        Arc::clone(&good_calls),
        200,
        r#"{"id":"ok","choices":[],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#,
    ))
    .await;
    let (vkey, _a, _b) = two_channel_route(&conn, slow, good, "failover");

    let gw_url = spawn_axum(build_router(gateway_state_with_budget(&conn, 1))).await;
    let resp = ask(&gw_url, &vkey, None).await;
    assert_eq!(resp.status().as_u16(), 504);
    let text = resp.text().await.unwrap();
    assert!(text.contains("总预算"), "错误应说明是预算耗尽, got: {text}");
    assert_eq!(
        good_calls.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "预算已耗尽，不该再去问第二个候选"
    );

    let c = conn.lock().unwrap();
    let logs = store::list_request_logs(&c, 10, None, None, false).unwrap();
    assert_eq!(logs[0].status_code, 504);
}

// ===========================================================================
// 会话亲和（weighted 路由）
// ===========================================================================

/// 回显收到的 Authorization 头，并报出「值得留」的缓存量；流式请求返回 SSE。
fn cache_echo_upstream() -> Router {
    Router::new().route(
        "/v1/chat/completions",
        post(|headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            if body["stream"].as_bool().unwrap_or(false) {
                let sse = format!(
                    "data: {{\"id\":\"c1\",\"model\":\"m\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{auth}\"}}}}]}}\n\n\
                     data: {{\"id\":\"c1\",\"model\":\"m\",\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":5000,\"completion_tokens\":5,\"prompt_tokens_details\":{{\"cached_tokens\":4000}}}}}}\n\n\
                     data: [DONE]\n\n"
                );
                axum::response::Response::builder()
                    .status(200)
                    .header("content-type", "text/event-stream")
                    .body(axum::body::Body::from(sse))
                    .unwrap()
            } else {
                axum::response::Response::builder()
                    .status(200)
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(
                        json!({
                            "id": "chatcmpl-cache",
                            "object": "chat.completion",
                            "model": "deepseek-chat",
                            "choices": [{
                                "index": 0,
                                "message": {"role": "assistant", "content": auth},
                                "finish_reason": "stop"
                            }],
                            "usage": {
                                "prompt_tokens": 5000,
                                "completion_tokens": 5,
                                "prompt_tokens_details": {"cached_tokens": 4000}
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap()
            }
        }),
    )
}

/// 权重 1:1 的两个渠道本来会轮流回答；同一个会话的对话留在回答过它的那个渠道上。
#[tokio::test]
async fn conversation_stays_on_the_channel_that_answered_it() {
    let conn = setup_memory_db();
    let up_a = spawn_axum(cache_echo_upstream()).await;
    let up_b = spawn_axum(cache_echo_upstream()).await;
    let (vkey, a_id, _b_id) = two_channel_route(&conn, up_a, up_b, "weighted");
    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let client = reqwest::Client::new();

    let mut seq = Vec::new();
    for i in 0..6 {
        let body: Value = client
            .post(format!("{gw_url}/v1/chat/completions"))
            .header("Authorization", format!("Bearer {vkey}"))
            .header("x-session-id", "s-1")
            .json(&json!({
                "model": "deepseek-chat",
                "messages": [
                    {"role": "user", "content": "hi"},
                    {"role": "assistant", "content": "yo"},
                    {"role": "user", "content": format!("turn {i}")}
                ]
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let auth = body["choices"][0]["message"]["content"].as_str().unwrap();
        seq.push(if auth.contains("sk-a") { "A" } else { "B" });
    }
    assert_eq!(
        seq,
        vec!["A", "A", "A", "A", "A", "A"],
        "对话应留在回答过它的渠道上（否则会 A、B 轮流）"
    );

    // 流式回答同样记亲和：还是留在 A
    let sse = client
        .post(format!("{gw_url}/v1/chat/completions"))
        .header("Authorization", format!("Bearer {vkey}"))
        .header("x-session-id", "s-1")
        .json(&json!({
            "model": "deepseek-chat",
            "stream": true,
            "messages": [
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": "yo"},
                {"role": "user", "content": "stream please"}
            ]
        }))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(sse.contains("sk-a"), "流式请求也应留在 A, got: {sse}");
    assert!(sse.contains("[DONE]"));

    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    let c = conn.lock().unwrap();
    let stuck: i64 = c
        .query_row(
            "SELECT channel_id FROM proxy_affinity WHERE conv_key LIKE '%|hdr:x-session-id:s-1'",
            [],
            |r| r.get(0),
        )
        .expect("应有一条亲和记录");
    assert_eq!(stuck, a_id);

    let logs = store::list_request_logs(&c, 10, None, None, false).unwrap();
    assert_eq!(logs.len(), 7);
    let reason = logs[0].route_reason.as_deref().unwrap_or("");
    assert!(reason.contains("会话亲和"), "{reason}");
    assert!(reason.contains("缓存值得留"), "{reason}");
    assert_eq!(logs[0].route_code.as_deref(), Some("rule"));
}

/// 回答过对话的渠道后来答不上来：丢掉亲和，Agent 的重试按路由走而不是回到它身上。
#[tokio::test]
async fn affinity_is_dropped_when_the_answerer_fails() {
    let conn = setup_memory_db();
    let failing = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let failing_h = Arc::clone(&failing);
    let up = spawn_axum(Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let failing = Arc::clone(&failing_h);
            async move {
                if failing.load(std::sync::atomic::Ordering::SeqCst) {
                    return (
                        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                        "down".to_string(),
                    );
                }
                (
                    axum::http::StatusCode::OK,
                    json!({
                        "id": "ok",
                        "model": "deepseek-chat",
                        "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}}],
                        "usage": {"prompt_tokens": 5000, "completion_tokens": 5,
                                  "prompt_tokens_details": {"cached_tokens": 4000}}
                    })
                    .to_string(),
                )
            }
        }),
    ))
    .await;
    // 两个渠道都指向这个可控上游，走 weighted 路由（亲和只作用于它）
    let (vkey, a_id, _b_id) = two_channel_route(&conn, up.clone(), up, "weighted");
    let gw_url = spawn_axum(build_router(gateway_state(&conn))).await;
    let sticks = |c: &Connection| -> Option<i64> {
        c.query_row(
            "SELECT channel_id FROM proxy_affinity WHERE conv_key LIKE '%|hdr:x-session-id:s-2'",
            [],
            |r| r.get(0),
        )
        .ok()
    };

    let ok = ask(&gw_url, &vkey, Some("s-2")).await;
    assert_eq!(ok.status().as_u16(), 200);
    assert_eq!(
        sticks(&conn.lock().unwrap()),
        Some(a_id),
        "回答成功应记下亲和（第一轮轮到 a）"
    );

    failing.store(true, std::sync::atomic::Ordering::SeqCst);
    let failed = ask(&gw_url, &vkey, Some("s-2")).await;
    assert_eq!(failed.status().as_u16(), 500, "两个候选都失败：如实转告最后一个上游的错误");
    assert_eq!(
        sticks(&conn.lock().unwrap()),
        None,
        "渠道答不上来，应丢弃这个对话在它身上的亲和"
    );
}
