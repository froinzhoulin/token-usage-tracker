//! OpenAI 兼容协议解析（Chat Completions & Responses API）。

use serde_json::{json, Value};

use super::ExtractedUsage;

/// 若请求为 OpenAI 流式 Chat Completions，自动注入 `stream_options.include_usage = true`；
/// 若指定了 `rewrite_model`，同步改写 `model` 字段。
pub fn prepare_openai_request(
    body: &[u8],
    is_chat_completions: bool,
    rewrite_model: Option<&str>,
) -> Vec<u8> {
    let Ok(mut v) = serde_json::from_slice::<Value>(body) else {
        return body.to_vec();
    };
    if let Some(m) = rewrite_model {
        v["model"] = json!(m);
    }
    let is_stream = v.get("stream").and_then(|s| s.as_bool()).unwrap_or(false);
    if is_stream && is_chat_completions {
        let mut opts = v
            .get("stream_options")
            .cloned()
            .unwrap_or_else(|| json!({"include_usage": true}));
        if opts.get("include_usage").and_then(|x| x.as_bool()) != Some(true) {
            opts["include_usage"] = json!(true);
        }
        v["stream_options"] = opts;
    }
    serde_json::to_vec(&v).unwrap_or_else(|_| body.to_vec())
}

/// 解析 OpenAI Chat Completions / Responses API 的 usage 字段。
pub fn parse_usage(v: &Value) -> Option<ExtractedUsage> {
    let root = if v.get("usage").is_some() {
        v
    } else if let Some(resp) = v.get("response") {
        resp
    } else {
        return None;
    };
    let usage = root.get("usage")?;
    let prompt = usage
        .get("prompt_tokens")
        .and_then(|x| x.as_i64())
        .or_else(|| usage.get("input_tokens").and_then(|x| x.as_i64()));
    let completion = usage
        .get("completion_tokens")
        .and_then(|x| x.as_i64())
        .or_else(|| usage.get("output_tokens").and_then(|x| x.as_i64()));
    if prompt.is_none() && completion.is_none() {
        return None;
    }
    let cached = usage
        .get("prompt_cache_hit_tokens")
        .and_then(|x| x.as_i64())
        .or_else(|| {
            usage
                .get("prompt_tokens_details")
                .and_then(|d| d.get("cached_tokens"))
                .and_then(|x| x.as_i64())
        })
        .or_else(|| {
            usage
                .get("input_tokens_details")
                .and_then(|d| d.get("cached_tokens"))
                .and_then(|x| x.as_i64())
        });
    Some(ExtractedUsage {
        model: root
            .get("model")
            .and_then(|m| m.as_str())
            .map(|s| s.to_string()),
        request_id: root
            .get("id")
            .and_then(|i| i.as_str())
            .map(|s| s.to_string()),
        prompt_tokens: prompt,
        completion_tokens: completion,
        cached_tokens: cached,
        cache_write_tokens: None,
    })
}
