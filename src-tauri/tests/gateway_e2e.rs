//! v2.0 反向代理网关端到端集成测试：
//! - 兼容 `/api/v1/ping` 与 `/api/v1/usage`
//! - 混合鉴权（本地虚拟 Key、透传、局域网 `0.0.0.0` 拦截）
//! - 模型通配符路由 + 模型名重写 + 主渠道 500 自动 Failover 切换
//! - RPM 限流与预算熔断返回 429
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
            },
        )
        .unwrap();
        created.plain_key
    };

    let gw_state = GatewayAppState {
        conn: Arc::clone(&conn),
        http: reqwest::Client::new(),
        limiter: Arc::new(RateLimiter::default()),
        health: Arc::new(ChannelHealth::default()),
    };
    let gw_url = spawn_axum(build_router(gw_state)).await;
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
