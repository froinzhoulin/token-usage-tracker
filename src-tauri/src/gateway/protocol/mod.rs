//! 多协议检测、用量提取与跨协议转换模块。

pub mod anthropic;
pub mod gemini;
pub mod openai;
pub mod translate;

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    OpenAI,
    Anthropic,
    Gemini,
}

impl Protocol {
    pub fn as_str(&self) -> &'static str {
        match self {
            Protocol::OpenAI => "openai",
            Protocol::Anthropic => "anthropic",
            Protocol::Gemini => "gemini",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "anthropic" => Protocol::Anthropic,
            "gemini" => Protocol::Gemini,
            _ => Protocol::OpenAI,
        }
    }
}

/// 统一提取出的 Token 用量结构
#[derive(Debug, Clone, Default)]
pub struct ExtractedUsage {
    pub model: Option<String>,
    pub request_id: Option<String>,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub cached_tokens: Option<i64>,
}

impl ExtractedUsage {
    pub fn has_tokens(&self) -> bool {
        self.prompt_tokens.is_some() || self.completion_tokens.is_some()
    }

    /// 合并流式多个事件中的增量用量（例如 Anthropic 的 message_start 与 message_delta）
    pub fn merge(&mut self, other: ExtractedUsage) {
        if other.model.is_some() {
            self.model = other.model;
        }
        if other.request_id.is_some() {
            self.request_id = other.request_id;
        }
        if other.prompt_tokens.is_some() {
            self.prompt_tokens = other.prompt_tokens;
        }
        if other.completion_tokens.is_some() {
            self.completion_tokens = other.completion_tokens;
        }
        if other.cached_tokens.is_some() {
            self.cached_tokens = other.cached_tokens;
        }
    }
}

/// 根据请求路径推断客户端协议
pub fn detect_client_protocol(effective_path: &str) -> Protocol {
    let p = effective_path.to_ascii_lowercase();
    if p.starts_with("/v1/messages") || p.ends_with("/messages") {
        Protocol::Anthropic
    } else if p.contains("/v1beta/models")
        || p.contains(":generatecontent")
        || p.contains(":streamgeneratecontent")
    {
        Protocol::Gemini
    } else {
        Protocol::OpenAI
    }
}

/// 从请求路径和 JSON 请求体中提取 `(model, is_stream)`
pub fn inspect_request_meta(
    proto: Protocol,
    effective_path: &str,
    body: &[u8],
) -> (Option<String>, bool) {
    match proto {
        Protocol::Gemini => {
            let model = gemini::extract_model_from_path(effective_path);
            let is_stream = effective_path
                .to_ascii_lowercase()
                .contains("streamgeneratecontent");
            (model, is_stream)
        }
        Protocol::OpenAI | Protocol::Anthropic => {
            if let Ok(v) = serde_json::from_slice::<Value>(body) {
                let model = v
                    .get("model")
                    .and_then(|m| m.as_str())
                    .map(|s| s.to_string());
                let stream = v.get("stream").and_then(|s| s.as_bool()).unwrap_or(false);
                (model, stream)
            } else {
                (None, false)
            }
        }
    }
}

/// 统一按协议解析单条 JSON（非流式响应体或 SSE 的 data JSON）
pub fn parse_usage_by_protocol(proto: Protocol, v: &Value) -> Option<ExtractedUsage> {
    match proto {
        Protocol::OpenAI => openai::parse_usage(v),
        Protocol::Anthropic => anthropic::parse_usage(v),
        Protocol::Gemini => gemini::parse_usage(v),
    }
}

/// 从完整 SSE 文本中逐行扫描 `data: {...}` 提取最终合并用量
pub fn parse_usage_from_sse(proto: Protocol, sse_text: &str) -> ExtractedUsage {
    let mut acc = ExtractedUsage::default();
    for line in sse_text.lines() {
        let trimmed = line.trim();
        let data = match trimmed.strip_prefix("data:") {
            Some(d) => d.trim(),
            None => continue,
        };
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(data) {
            if let Some(u) = parse_usage_by_protocol(proto, &v) {
                acc.merge(u);
            }
        }
    }
    acc
}
