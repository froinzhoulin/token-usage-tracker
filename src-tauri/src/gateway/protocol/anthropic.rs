//! Anthropic Messages API (`/v1/messages`) 原生协议解析。

use serde_json::{json, Value};

use super::ExtractedUsage;

/// 若指定了 `rewrite_model`，改写 Anthropic 请求体中的 `model` 字段。
pub fn prepare_anthropic_request(body: &[u8], rewrite_model: Option<&str>) -> Vec<u8> {
    let Some(m) = rewrite_model else {
        return body.to_vec();
    };
    let Ok(mut v) = serde_json::from_slice::<Value>(body) else {
        return body.to_vec();
    };
    v["model"] = json!(m);
    serde_json::to_vec(&v).unwrap_or_else(|_| body.to_vec())
}

/// 解析 Anthropic 非流式响应或流式 SSE 事件 (`message_start` / `message_delta`) 中的 usage。
///
/// 口径与本应用 Claude Code 检测器一致：
/// - `prompt_tokens = input_tokens + cache_creation_input_tokens + cache_read_input_tokens`
/// - `cached_tokens = cache_read_input_tokens`
/// - `completion_tokens = output_tokens`
pub fn parse_usage(v: &Value) -> Option<ExtractedUsage> {
    // 流式 message_start: { "type": "message_start", "message": { "id": ..., "model": ..., "usage": {...} } }
    if v.get("type").and_then(|t| t.as_str()) == Some("message_start") {
        let msg = v.get("message")?;
        let usage = msg.get("usage")?;
        return extract_anthropic_usage_obj(
            usage,
            msg.get("model").and_then(|m| m.as_str()),
            msg.get("id").and_then(|i| i.as_str()),
        );
    }

    // 流式 message_delta: { "type": "message_delta", "usage": { "output_tokens": 123 } }
    if v.get("type").and_then(|t| t.as_str()) == Some("message_delta") {
        let usage = v.get("usage")?;
        return extract_anthropic_usage_obj(usage, None, None);
    }

    // 非流式完整响应: { "id": "msg_...", "model": "...", "usage": { ... } }
    if let Some(usage) = v.get("usage") {
        return extract_anthropic_usage_obj(
            usage,
            v.get("model").and_then(|m| m.as_str()),
            v.get("id").and_then(|i| i.as_str()),
        );
    }

    None
}

fn extract_anthropic_usage_obj(
    usage: &Value,
    model: Option<&str>,
    req_id: Option<&str>,
) -> Option<ExtractedUsage> {
    let input = usage.get("input_tokens").and_then(|x| x.as_i64());
    let cache_create = usage
        .get("cache_creation_input_tokens")
        .and_then(|x| x.as_i64());
    let cache_read = usage
        .get("cache_read_input_tokens")
        .and_then(|x| x.as_i64());
    let output = usage.get("output_tokens").and_then(|x| x.as_i64());

    let prompt = if input.is_some() || cache_create.is_some() || cache_read.is_some() {
        Some(input.unwrap_or(0) + cache_create.unwrap_or(0) + cache_read.unwrap_or(0))
    } else {
        None
    };

    if prompt.is_none() && output.is_none() {
        return None;
    }

    Some(ExtractedUsage {
        model: model.map(|s| s.to_string()),
        request_id: req_id.map(|s| s.to_string()),
        prompt_tokens: prompt,
        completion_tokens: output,
        cached_tokens: cache_read,
        cache_write_tokens: cache_create,
    })
}

#[cfg(test)]
mod tests {
    use crate::gateway::protocol::{parse_usage_from_sse, Protocol};

    #[test]
    fn parses_anthropic_sse_stream() {
        let sse = r#"
event: message_start
data: {"type":"message_start","message":{"id":"msg_01","model":"claude-sonnet-4-5","usage":{"input_tokens":100,"cache_creation_input_tokens":50,"cache_read_input_tokens":200,"output_tokens":1}}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hi"}}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":42}}
"#;
        let u = parse_usage_from_sse(Protocol::Anthropic, sse);
        assert_eq!(u.model.as_deref(), Some("claude-sonnet-4-5"));
        assert_eq!(u.request_id.as_deref(), Some("msg_01"));
        assert_eq!(u.prompt_tokens, Some(350));
        assert_eq!(u.cached_tokens, Some(200));
        assert_eq!(u.completion_tokens, Some(42));
    }
}
