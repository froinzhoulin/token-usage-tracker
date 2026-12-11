//! OpenAI `/v1/chat/completions` ↔ Anthropic `/v1/messages` 双向协议转换器。
//!
//! 覆盖：
//! - 非流式请求/响应互转
//! - SSE 流式事件状态机互转（支持 text、thinking/reasoning_content、tool_use/tool_calls、usage）
//! - system 提示词、多轮对话、图片多模态块、stop_reason ↔ finish_reason 映射

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::ExtractedUsage;

// ===========================================================================
// 1. Anthropic Request → OpenAI Request
// ===========================================================================

pub fn anthropic_req_to_openai(
    body: &[u8],
    rewrite_model: Option<&str>,
) -> Result<(Vec<u8>, bool), String> {
    let v: Value =
        serde_json::from_slice(body).map_err(|e| format!("Anthropic 请求体解析失败: {e}"))?;
    let model = rewrite_model
        .map(|s| s.to_string())
        .or_else(|| v.get("model").and_then(|m| m.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| "gpt-4o".to_string());
    let stream = v.get("stream").and_then(|s| s.as_bool()).unwrap_or(false);

    let mut messages: Vec<Value> = Vec::new();

    // system 字段可能是字符串或内容块数组
    if let Some(sys) = v.get("system") {
        let sys_text = match sys {
            Value::String(s) => s.clone(),
            Value::Array(arr) => arr
                .iter()
                .filter_map(|item| item.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        if !sys_text.is_empty() {
            messages.push(json!({"role": "system", "content": sys_text}));
        }
    }

    // 转换 messages
    if let Some(arr) = v.get("messages").and_then(|m| m.as_array()) {
        for msg in arr {
            let role = msg.get("role").and_then(|r| r.as_str()).unwrap_or("user");
            match msg.get("content") {
                Some(Value::String(s)) => {
                    messages.push(json!({"role": role, "content": s}));
                }
                Some(Value::Array(blocks)) => {
                    let mut text_parts: Vec<Value> = Vec::new();
                    let mut tool_calls: Vec<Value> = Vec::new();
                    let mut tool_results: Vec<Value> = Vec::new();

                    for blk in blocks {
                        let btype = blk.get("type").and_then(|t| t.as_str()).unwrap_or("");
                        match btype {
                            "text" => {
                                if let Some(t) = blk.get("text").and_then(|x| x.as_str()) {
                                    text_parts.push(json!({"type": "text", "text": t}));
                                }
                            }
                            "image" => {
                                if let Some(src) = blk.get("source") {
                                    let media = src
                                        .get("media_type")
                                        .and_then(|x| x.as_str())
                                        .unwrap_or("image/png");
                                    if let Some(data) = src.get("data").and_then(|x| x.as_str()) {
                                        text_parts.push(json!({
                                            "type": "image_url",
                                            "image_url": {"url": format!("data:{media};base64,{data}")}
                                        }));
                                    }
                                }
                            }
                            "tool_use" => {
                                let id = blk
                                    .get("id")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("call_0");
                                let name = blk
                                    .get("name")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("unknown");
                                let args = blk
                                    .get("input")
                                    .map(|x| serde_json::to_string(x).unwrap_or_else(|_| "{}".into()))
                                    .unwrap_or_else(|| "{}".into());
                                tool_calls.push(json!({
                                    "id": id,
                                    "type": "function",
                                    "function": {
                                        "name": name,
                                        "arguments": args
                                    }
                                }));
                            }
                            "tool_result" => {
                                let call_id = blk
                                    .get("tool_use_id")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("call_0");
                                let content_str = match blk.get("content") {
                                    Some(Value::String(s)) => s.clone(),
                                    Some(Value::Array(a)) => a
                                        .iter()
                                        .filter_map(|x| x.get("text").and_then(|t| t.as_str()))
                                        .collect::<Vec<_>>()
                                        .join("\n"),
                                    Some(other) => other.to_string(),
                                    None => String::new(),
                                };
                                tool_results.push(json!({
                                    "role": "tool",
                                    "tool_call_id": call_id,
                                    "content": content_str
                                }));
                            }
                            _ => {}
                        }
                    }

                    // 先推送 tool_results（若存在）
                    for tr in tool_results {
                        messages.push(tr);
                    }
                    if !text_parts.is_empty() || !tool_calls.is_empty() {
                        let content_val = if text_parts.is_empty() {
                            Value::Null
                        } else if text_parts.iter().all(|p| p["type"] == "text") {
                            Value::String(
                                text_parts
                                    .iter()
                                    .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            )
                        } else {
                            Value::Array(text_parts)
                        };
                        let mut m = json!({"role": role, "content": content_val});
                        if !tool_calls.is_empty() {
                            m["tool_calls"] = Value::Array(tool_calls);
                        }
                        messages.push(m);
                    }
                }
                _ => {}
            }
        }
    }

    let mut out = json!({
        "model": model,
        "messages": messages,
        "stream": stream
    });
    if stream {
        out["stream_options"] = json!({"include_usage": true});
    }
    if let Some(max_t) = v.get("max_tokens").and_then(|x| x.as_i64()) {
        // DeepSeek Chat 对 max_tokens 有严格上限（[1, 8192]），而 Claude Code 常发送 16384/32000，超限会直接返回 HTTP 400
        let low_model = model.to_ascii_lowercase();
        let clamped = if low_model.starts_with("deepseek-chat") || low_model.starts_with("deepseek-v3") {
            max_t.clamp(1, 8192)
        } else if low_model.starts_with("deepseek-reasoner") {
            max_t.clamp(1, 65536)
        } else {
            max_t.max(1)
        };
        out["max_tokens"] = json!(clamped);
    }
    if let Some(temp) = v.get("temperature") {
        out["temperature"] = temp.clone();
    }
    if let Some(top_p) = v.get("top_p") {
        out["top_p"] = top_p.clone();
    }
    if let Some(stop) = v.get("stop_sequences") {
        out["stop"] = stop.clone();
    }
    if let Some(tools) = v.get("tools").and_then(|t| t.as_array()) {
        let converted: Vec<Value> = tools
            .iter()
            .filter_map(|t| {
                let name = t.get("name")?.as_str()?;
                let desc = t.get("description").and_then(|d| d.as_str()).unwrap_or("");
                let params = t
                    .get("input_schema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
                Some(json!({
                    "type": "function",
                    "function": {
                        "name": name,
                        "description": desc,
                        "parameters": params
                    }
                }))
            })
            .collect();
        if !converted.is_empty() {
            out["tools"] = Value::Array(converted);
        }
    }

    let bytes = serde_json::to_vec(&out).map_err(|e| format!("OpenAI 请求编码失败: {e}"))?;
    Ok((bytes, stream))
}

// ===========================================================================
// 2. OpenAI Non-Streaming Response → Anthropic Response
// ===========================================================================

fn map_finish_reason_to_anthropic(reason: Option<&str>) -> &'static str {
    match reason {
        Some("tool_calls") | Some("function_call") => "tool_use",
        Some("length") => "max_tokens",
        Some("stop") | None => "end_turn",
        _ => "end_turn",
    }
}

pub fn openai_resp_to_anthropic(
    body: &[u8],
    requested_model: Option<&str>,
) -> Result<(Vec<u8>, ExtractedUsage), String> {
    let v: Value =
        serde_json::from_slice(body).map_err(|e| format!("OpenAI 响应解析失败: {e}"))?;
    let usage = super::openai::parse_usage(&v).unwrap_or_default();

    let id = v
        .get("id")
        .and_then(|x| x.as_str())
        .unwrap_or("msg_translated")
        .to_string();
    let model = requested_model
        .map(|s| s.to_string())
        .or_else(|| v.get("model").and_then(|x| x.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| "claude-translated".into());

    let choice = v.get("choices").and_then(|c| c.as_array()).and_then(|a| a.first());
    let msg = choice.and_then(|c| c.get("message"));
    let finish_reason = choice
        .and_then(|c| c.get("finish_reason"))
        .and_then(|x| x.as_str());

    let mut content_blocks: Vec<Value> = Vec::new();
    if let Some(m) = msg {
        if let Some(reasoning) = m.get("reasoning_content").and_then(|r| r.as_str()) {
            if !reasoning.is_empty() {
                content_blocks.push(json!({"type": "thinking", "thinking": reasoning}));
            }
        }
        if let Some(text) = m.get("content").and_then(|c| c.as_str()) {
            if !text.is_empty() {
                content_blocks.push(json!({"type": "text", "text": text}));
            }
        }
        if let Some(tcs) = m.get("tool_calls").and_then(|t| t.as_array()) {
            for tc in tcs {
                let tc_id = tc.get("id").and_then(|x| x.as_str()).unwrap_or("toolu_0");
                let func = tc.get("function");
                let name = func
                    .and_then(|f| f.get("name"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("tool");
                let args_str = func
                    .and_then(|f| f.get("arguments"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("{}");
                let input_val: Value =
                    serde_json::from_str(args_str).unwrap_or_else(|_| json!({}));
                content_blocks.push(json!({
                    "type": "tool_use",
                    "id": tc_id,
                    "name": name,
                    "input": input_val
                }));
            }
        }
    }
    if content_blocks.is_empty() {
        content_blocks.push(json!({"type": "text", "text": ""}));
    }

    let cached = usage.cached_tokens.unwrap_or(0);
    let input_non_cached = (usage.prompt_tokens.unwrap_or(0) - cached).max(0);
    let out = json!({
        "id": id,
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": content_blocks,
        "stop_reason": map_finish_reason_to_anthropic(finish_reason),
        "stop_sequence": Value::Null,
        "usage": {
            "input_tokens": input_non_cached,
            "cache_read_input_tokens": cached,
            "output_tokens": usage.completion_tokens.unwrap_or(0)
        }
    });
    let bytes = serde_json::to_vec(&out).map_err(|e| format!("Anthropic 响应编码失败: {e}"))?;
    Ok((bytes, usage))
}

// ===========================================================================
// 3. OpenAI SSE Stream → Anthropic SSE Stream 状态机
// ===========================================================================

pub struct OpenAiToAnthropicStream {
    msg_id: String,
    model: String,
    started: bool,
    finished: bool,
    next_block_index: usize,
    active_thinking_idx: Option<usize>,
    active_text_idx: Option<usize>,
    /// OpenAI tool_call.index -> Anthropic content_block index
    tool_block_indices: BTreeMap<usize, usize>,
    stop_reason: &'static str,
    pub usage: ExtractedUsage,
}

impl OpenAiToAnthropicStream {
    pub fn new(requested_model: Option<&str>) -> Self {
        Self {
            msg_id: format!("msg_{}", super::super::crypto::generate_request_id()),
            model: requested_model.unwrap_or("claude-translated").to_string(),
            started: false,
            finished: false,
            next_block_index: 0,
            active_thinking_idx: None,
            active_text_idx: None,
            tool_block_indices: BTreeMap::new(),
            stop_reason: "end_turn",
            usage: ExtractedUsage::default(),
        }
    }

    fn emit_event(event: &str, data: &Value) -> String {
        format!("event: {event}\ndata: {}\n\n", data)
    }

    fn ensure_started(&mut self, out: &mut String) {
        if !self.started {
            self.started = true;
            out.push_str(&Self::emit_event(
                "message_start",
                &json!({
                    "type": "message_start",
                    "message": {
                        "id": self.msg_id,
                        "type": "message",
                        "role": "assistant",
                        "model": self.model,
                        "content": [],
                        "stop_reason": Value::Null,
                        "stop_sequence": Value::Null,
                        "usage": {"input_tokens": 0, "output_tokens": 0}
                    }
                }),
            ));
        }
    }

    fn close_thinking_if_open(&mut self, out: &mut String) {
        if let Some(idx) = self.active_thinking_idx.take() {
            out.push_str(&Self::emit_event(
                "content_block_stop",
                &json!({"type": "content_block_stop", "index": idx}),
            ));
        }
    }

    fn close_text_if_open(&mut self, out: &mut String) {
        if let Some(idx) = self.active_text_idx.take() {
            out.push_str(&Self::emit_event(
                "content_block_stop",
                &json!({"type": "content_block_stop", "index": idx}),
            ));
        }
    }

    /// 处理一条 OpenAI SSE `data: ...` 行，返回应写给 Anthropic 客户端的 SSE 文本。
    pub fn feed_sse_line(&mut self, line: &str) -> String {
        let mut out = String::new();
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            return out;
        };
        let data = data.trim();
        if data.is_empty() {
            return out;
        }
        if data == "[DONE]" {
            out.push_str(&self.finish());
            return out;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return out;
        };
        if let Some(id) = v.get("id").and_then(|x| x.as_str()) {
            if !self.started {
                self.msg_id = id.to_string();
            }
        }
        if let Some(u) = super::openai::parse_usage(&v) {
            self.usage.merge(u);
        }

        let Some(choice) = v
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|a| a.first())
        else {
            return out;
        };

        self.ensure_started(&mut out);

        if let Some(delta) = choice.get("delta") {
            // 1. reasoning_content → thinking 块
            if let Some(thinking) = delta.get("reasoning_content").and_then(|x| x.as_str()) {
                if !thinking.is_empty() {
                    let idx = match self.active_thinking_idx {
                        Some(i) => i,
                        None => {
                            let i = self.next_block_index;
                            self.next_block_index += 1;
                            self.active_thinking_idx = Some(i);
                            out.push_str(&Self::emit_event(
                                "content_block_start",
                                &json!({
                                    "type": "content_block_start",
                                    "index": i,
                                    "content_block": {"type": "thinking", "thinking": ""}
                                }),
                            ));
                            i
                        }
                    };
                    out.push_str(&Self::emit_event(
                        "content_block_delta",
                        &json!({
                            "type": "content_block_delta",
                            "index": idx,
                            "delta": {"type": "thinking_delta", "thinking": thinking}
                        }),
                    ));
                }
            }

            // 2. content → text 块
            if let Some(text) = delta.get("content").and_then(|x| x.as_str()) {
                if !text.is_empty() {
                    self.close_thinking_if_open(&mut out);
                    let idx = match self.active_text_idx {
                        Some(i) => i,
                        None => {
                            let i = self.next_block_index;
                            self.next_block_index += 1;
                            self.active_text_idx = Some(i);
                            out.push_str(&Self::emit_event(
                                "content_block_start",
                                &json!({
                                    "type": "content_block_start",
                                    "index": i,
                                    "content_block": {"type": "text", "text": ""}
                                }),
                            ));
                            i
                        }
                    };
                    out.push_str(&Self::emit_event(
                        "content_block_delta",
                        &json!({
                            "type": "content_block_delta",
                            "index": idx,
                            "delta": {"type": "text_delta", "text": text}
                        }),
                    ));
                }
            }

            // 3. tool_calls → tool_use 块
            if let Some(tcs) = delta.get("tool_calls").and_then(|t| t.as_array()) {
                self.close_thinking_if_open(&mut out);
                self.close_text_if_open(&mut out);
                for tc in tcs {
                    let tc_idx = tc.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                    let blk_idx = if let Some(&bi) = self.tool_block_indices.get(&tc_idx) {
                        bi
                    } else {
                        let bi = self.next_block_index;
                        self.next_block_index += 1;
                        self.tool_block_indices.insert(tc_idx, bi);
                        let id = tc
                            .get("id")
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| format!("toolu_{tc_idx}"));
                        let name = tc
                            .get("function")
                            .and_then(|f| f.get("name"))
                            .and_then(|x| x.as_str())
                            .unwrap_or("tool");
                        out.push_str(&Self::emit_event(
                            "content_block_start",
                            &json!({
                                "type": "content_block_start",
                                "index": bi,
                                "content_block": {
                                    "type": "tool_use",
                                    "id": id,
                                    "name": name,
                                    "input": {}
                                }
                            }),
                        ));
                        bi
                    };
                    if let Some(args) = tc
                        .get("function")
                        .and_then(|f| f.get("arguments"))
                        .and_then(|x| x.as_str())
                    {
                        if !args.is_empty() {
                            out.push_str(&Self::emit_event(
                                "content_block_delta",
                                &json!({
                                    "type": "content_block_delta",
                                    "index": blk_idx,
                                    "delta": {"type": "input_json_delta", "partial_json": args}
                                }),
                            ));
                        }
                    }
                }
            }
        }

        if let Some(fr) = choice.get("finish_reason").and_then(|x| x.as_str()) {
            self.stop_reason = map_finish_reason_to_anthropic(Some(fr));
        }

        out
    }

    pub fn finish(&mut self) -> String {
        if self.finished {
            return String::new();
        }
        self.finished = true;
        let mut out = String::new();
        self.ensure_started(&mut out);
        self.close_thinking_if_open(&mut out);
        self.close_text_if_open(&mut out);
        for (_, bi) in std::mem::take(&mut self.tool_block_indices) {
            out.push_str(&Self::emit_event(
                "content_block_stop",
                &json!({"type": "content_block_stop", "index": bi}),
            ));
        }
        out.push_str(&Self::emit_event(
            "message_delta",
            &json!({
                "type": "message_delta",
                "delta": {"stop_reason": self.stop_reason, "stop_sequence": Value::Null},
                "usage": {"output_tokens": self.usage.completion_tokens.unwrap_or(0)}
            }),
        ));
        out.push_str(&Self::emit_event(
            "message_stop",
            &json!({"type": "message_stop"}),
        ));
        out
    }
}

// ===========================================================================
// 4. OpenAI Request → Anthropic Request
// ===========================================================================

pub fn openai_req_to_anthropic(
    body: &[u8],
    rewrite_model: Option<&str>,
) -> Result<(Vec<u8>, bool), String> {
    let v: Value =
        serde_json::from_slice(body).map_err(|e| format!("OpenAI 请求体解析失败: {e}"))?;
    let model = rewrite_model
        .map(|s| s.to_string())
        .or_else(|| v.get("model").and_then(|m| m.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| "claude-sonnet-4-5".to_string());
    let stream = v.get("stream").and_then(|s| s.as_bool()).unwrap_or(false);
    let max_tokens = v
        .get("max_tokens")
        .or_else(|| v.get("max_completion_tokens"))
        .and_then(|x| x.as_i64())
        .unwrap_or(4096);

    let mut system_parts: Vec<String> = Vec::new();
    let mut messages: Vec<Value> = Vec::new();

    if let Some(arr) = v.get("messages").and_then(|m| m.as_array()) {
        for msg in arr {
            let role = msg.get("role").and_then(|r| r.as_str()).unwrap_or("user");
            match role {
                "system" | "developer" => {
                    if let Some(s) = msg.get("content").and_then(|c| c.as_str()) {
                        system_parts.push(s.to_string());
                    }
                }
                "tool" => {
                    let call_id = msg
                        .get("tool_call_id")
                        .and_then(|x| x.as_str())
                        .unwrap_or("toolu_0");
                    let content = msg
                        .get("content")
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    messages.push(json!({
                        "role": "user",
                        "content": [{
                            "type": "tool_result",
                            "tool_use_id": call_id,
                            "content": content
                        }]
                    }));
                }
                "assistant" => {
                    let mut blocks = Vec::new();
                    if let Some(s) = msg.get("content").and_then(|c| c.as_str()) {
                        if !s.is_empty() {
                            blocks.push(json!({"type": "text", "text": s}));
                        }
                    }
                    if let Some(tcs) = msg.get("tool_calls").and_then(|t| t.as_array()) {
                        for tc in tcs {
                            let id = tc.get("id").and_then(|x| x.as_str()).unwrap_or("toolu_0");
                            let name = tc
                                .get("function")
                                .and_then(|f| f.get("name"))
                                .and_then(|x| x.as_str())
                                .unwrap_or("tool");
                            let args_str = tc
                                .get("function")
                                .and_then(|f| f.get("arguments"))
                                .and_then(|x| x.as_str())
                                .unwrap_or("{}");
                            let input: Value =
                                serde_json::from_str(args_str).unwrap_or_else(|_| json!({}));
                            blocks.push(json!({
                                "type": "tool_use",
                                "id": id,
                                "name": name,
                                "input": input
                            }));
                        }
                    }
                    if !blocks.is_empty() {
                        messages.push(json!({"role": "assistant", "content": blocks}));
                    }
                }
                _ => {
                    // user
                    match msg.get("content") {
                        Some(Value::String(s)) => {
                            messages.push(json!({"role": "user", "content": s}));
                        }
                        Some(Value::Array(parts)) => {
                            let mut blocks = Vec::new();
                            for p in parts {
                                if p.get("type").and_then(|t| t.as_str()) == Some("text") {
                                    if let Some(t) = p.get("text").and_then(|x| x.as_str()) {
                                        blocks.push(json!({"type": "text", "text": t}));
                                    }
                                }
                            }
                            if !blocks.is_empty() {
                                messages.push(json!({"role": "user", "content": blocks}));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    let mut out = json!({
        "model": model,
        "max_tokens": max_tokens,
        "messages": messages,
        "stream": stream
    });
    if !system_parts.is_empty() {
        out["system"] = json!(system_parts.join("\n"));
    }
    if let Some(temp) = v.get("temperature") {
        out["temperature"] = temp.clone();
    }
    if let Some(top_p) = v.get("top_p") {
        out["top_p"] = top_p.clone();
    }
    if let Some(tools) = v.get("tools").and_then(|t| t.as_array()) {
        let converted: Vec<Value> = tools
            .iter()
            .filter_map(|t| {
                let f = t.get("function")?;
                let name = f.get("name")?.as_str()?;
                let desc = f.get("description").and_then(|d| d.as_str()).unwrap_or("");
                let schema = f
                    .get("parameters")
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
                Some(json!({
                    "name": name,
                    "description": desc,
                    "input_schema": schema
                }))
            })
            .collect();
        if !converted.is_empty() {
            out["tools"] = Value::Array(converted);
        }
    }

    let bytes = serde_json::to_vec(&out).map_err(|e| format!("Anthropic 请求编码失败: {e}"))?;
    Ok((bytes, stream))
}

// ===========================================================================
// 5. Anthropic Non-Streaming Response → OpenAI Response
// ===========================================================================

fn map_stop_reason_to_openai(reason: Option<&str>) -> &'static str {
    match reason {
        Some("tool_use") => "tool_calls",
        Some("max_tokens") => "length",
        Some("end_turn") | Some("stop_sequence") | None => "stop",
        _ => "stop",
    }
}

pub fn anthropic_resp_to_openai(
    body: &[u8],
    requested_model: Option<&str>,
) -> Result<(Vec<u8>, ExtractedUsage), String> {
    let v: Value =
        serde_json::from_slice(body).map_err(|e| format!("Anthropic 响应解析失败: {e}"))?;
    let usage = super::anthropic::parse_usage(&v).unwrap_or_default();

    let id = v
        .get("id")
        .and_then(|x| x.as_str())
        .unwrap_or("chatcmpl-translated");
    let model = requested_model
        .map(|s| s.to_string())
        .or_else(|| v.get("model").and_then(|x| x.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| "claude-translated".into());

    let mut text_buf = String::new();
    let mut reasoning_buf = String::new();
    let mut tool_calls: Vec<Value> = Vec::new();

    if let Some(blocks) = v.get("content").and_then(|c| c.as_array()) {
        for blk in blocks {
            match blk.get("type").and_then(|t| t.as_str()) {
                Some("text") => {
                    if let Some(t) = blk.get("text").and_then(|x| x.as_str()) {
                        text_buf.push_str(t);
                    }
                }
                Some("thinking") => {
                    if let Some(t) = blk.get("thinking").and_then(|x| x.as_str()) {
                        reasoning_buf.push_str(t);
                    }
                }
                Some("tool_use") => {
                    let tid = blk.get("id").and_then(|x| x.as_str()).unwrap_or("call_0");
                    let name = blk.get("name").and_then(|x| x.as_str()).unwrap_or("tool");
                    let args = blk
                        .get("input")
                        .map(|x| serde_json::to_string(x).unwrap_or_else(|_| "{}".into()))
                        .unwrap_or_else(|| "{}".into());
                    tool_calls.push(json!({
                        "id": tid,
                        "type": "function",
                        "function": {"name": name, "arguments": args}
                    }));
                }
                _ => {}
            }
        }
    }

    let mut msg = json!({
        "role": "assistant",
        "content": if text_buf.is_empty() && !tool_calls.is_empty() { Value::Null } else { json!(text_buf) }
    });
    if !reasoning_buf.is_empty() {
        msg["reasoning_content"] = json!(reasoning_buf);
    }
    if !tool_calls.is_empty() {
        msg["tool_calls"] = Value::Array(tool_calls);
    }

    let prompt_tokens = usage.prompt_tokens.unwrap_or(0);
    let completion_tokens = usage.completion_tokens.unwrap_or(0);
    let out = json!({
        "id": id,
        "object": "chat.completion",
        "created": chrono::Utc::now().timestamp(),
        "model": model,
        "choices": [{
            "index": 0,
            "message": msg,
            "finish_reason": map_stop_reason_to_openai(v.get("stop_reason").and_then(|s| s.as_str()))
        }],
        "usage": {
            "prompt_tokens": prompt_tokens,
            "completion_tokens": completion_tokens,
            "total_tokens": prompt_tokens + completion_tokens,
            "prompt_tokens_details": {
                "cached_tokens": usage.cached_tokens.unwrap_or(0)
            }
        }
    });
    let bytes = serde_json::to_vec(&out).map_err(|e| format!("OpenAI 响应编码失败: {e}"))?;
    Ok((bytes, usage))
}

// ===========================================================================
// 6. Anthropic SSE Stream → OpenAI SSE Stream 状态机
// ===========================================================================

pub struct AnthropicToOpenAiStream {
    chat_id: String,
    model: String,
    created: i64,
    finished: bool,
    tool_index: usize,
    pub usage: ExtractedUsage,
}

impl AnthropicToOpenAiStream {
    pub fn new(requested_model: Option<&str>) -> Self {
        Self {
            chat_id: format!("chatcmpl-{}", super::super::crypto::generate_request_id()),
            model: requested_model.unwrap_or("claude-translated").to_string(),
            created: chrono::Utc::now().timestamp(),
            finished: false,
            tool_index: 0,
            usage: ExtractedUsage::default(),
        }
    }

    fn emit_chunk(&self, delta: Value, finish_reason: Value) -> String {
        let chunk = json!({
            "id": self.chat_id,
            "object": "chat.completion.chunk",
            "created": self.created,
            "model": self.model,
            "choices": [{
                "index": 0,
                "delta": delta,
                "finish_reason": finish_reason
            }]
        });
        format!("data: {chunk}\n\n")
    }

    pub fn feed_sse_line(&mut self, line: &str) -> String {
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            return String::new();
        };
        let data = data.trim();
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return String::new();
        };
        if let Some(u) = super::anthropic::parse_usage(&v) {
            self.usage.merge(u);
        }

        match v.get("type").and_then(|t| t.as_str()) {
            Some("message_start") => {
                if let Some(id) = v.get("message").and_then(|m| m.get("id")).and_then(|x| x.as_str()) {
                    self.chat_id = id.to_string();
                }
                self.emit_chunk(json!({"role": "assistant", "content": ""}), Value::Null)
            }
            Some("content_block_start") => {
                let blk = v.get("content_block");
                if blk.and_then(|b| b.get("type")).and_then(|t| t.as_str()) == Some("tool_use") {
                    let idx = self.tool_index;
                    self.tool_index += 1;
                    let id = blk.and_then(|b| b.get("id")).and_then(|x| x.as_str()).unwrap_or("call_0");
                    let name = blk.and_then(|b| b.get("name")).and_then(|x| x.as_str()).unwrap_or("tool");
                    self.emit_chunk(
                        json!({
                            "tool_calls": [{
                                "index": idx,
                                "id": id,
                                "type": "function",
                                "function": {"name": name, "arguments": ""}
                            }]
                        }),
                        Value::Null,
                    )
                } else {
                    String::new()
                }
            }
            Some("content_block_delta") => {
                let Some(delta) = v.get("delta") else {
                    return String::new();
                };
                match delta.get("type").and_then(|t| t.as_str()) {
                    Some("text_delta") => {
                        let t = delta.get("text").and_then(|x| x.as_str()).unwrap_or("");
                        self.emit_chunk(json!({"content": t}), Value::Null)
                    }
                    Some("thinking_delta") => {
                        let t = delta.get("thinking").and_then(|x| x.as_str()).unwrap_or("");
                        self.emit_chunk(json!({"reasoning_content": t}), Value::Null)
                    }
                    Some("input_json_delta") => {
                        let part = delta
                            .get("partial_json")
                            .and_then(|x| x.as_str())
                            .unwrap_or("");
                        let idx = self.tool_index.saturating_sub(1);
                        self.emit_chunk(
                            json!({
                                "tool_calls": [{
                                    "index": idx,
                                    "function": {"arguments": part}
                                }]
                            }),
                            Value::Null,
                        )
                    }
                    _ => String::new(),
                }
            }
            Some("message_delta") => {
                let stop = v
                    .get("delta")
                    .and_then(|d| d.get("stop_reason"))
                    .and_then(|s| s.as_str());
                self.emit_chunk(json!({}), json!(map_stop_reason_to_openai(stop)))
            }
            Some("message_stop") => self.finish(),
            _ => String::new(),
        }
    }

    pub fn finish(&mut self) -> String {
        if self.finished {
            return String::new();
        }
        self.finished = true;
        let prompt = self.usage.prompt_tokens.unwrap_or(0);
        let comp = self.usage.completion_tokens.unwrap_or(0);
        let usage_chunk = json!({
            "id": self.chat_id,
            "object": "chat.completion.chunk",
            "created": self.created,
            "model": self.model,
            "choices": [],
            "usage": {
                "prompt_tokens": prompt,
                "completion_tokens": comp,
                "total_tokens": prompt + comp,
                "prompt_tokens_details": {
                    "cached_tokens": self.usage.cached_tokens.unwrap_or(0)
                }
            }
        });
        format!("data: {usage_chunk}\n\ndata: [DONE]\n\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anthropic_to_openai_request_with_tools() {
        let req = json!({
            "model": "claude-sonnet-4-5",
            "system": "You are helpful.",
            "max_tokens": 32000,
            "stream": true,
            "messages": [{"role": "user", "content": "Check weather"}],
            "tools": [{
                "name": "get_weather",
                "description": "Get city weather",
                "input_schema": {"type": "object", "properties": {"city": {"type": "string"}}}
            }]
        });
        let (bytes, is_stream) =
            anthropic_req_to_openai(&serde_json::to_vec(&req).unwrap(), Some("deepseek-chat"))
                .unwrap();
        assert!(is_stream);
        let out: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(out["model"], "deepseek-chat");
        assert_eq!(out["max_tokens"], 8192);
        assert_eq!(out["messages"][0]["role"], "system");
        assert_eq!(out["messages"][1]["content"], "Check weather");
        assert_eq!(out["tools"][0]["function"]["name"], "get_weather");
        assert_eq!(out["stream_options"]["include_usage"], true);
    }

    #[test]
    fn openai_sse_to_anthropic_sse_roundtrip() {
        let mut st = OpenAiToAnthropicStream::new(Some("claude-sonnet-4-5"));
        let mut out = String::new();
        out.push_str(&st.feed_sse_line(
            r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{"reasoning_content":"hmm"}}]}"#,
        ));
        out.push_str(&st.feed_sse_line(
            r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{"content":"hello"}}]}"#,
        ));
        out.push_str(&st.feed_sse_line(
            r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":20,"completion_tokens":5}}"#,
        ));
        out.push_str(&st.feed_sse_line("data: [DONE]"));

        assert!(out.contains("event: message_start"));
        assert!(out.contains("thinking_delta"));
        assert!(out.contains("text_delta"));
        assert!(out.contains("event: message_stop"));
        assert_eq!(st.usage.prompt_tokens, Some(20));
        assert_eq!(st.usage.completion_tokens, Some(5));
    }

    #[test]
    fn openai_req_to_anthropic_and_resp_back() {
        let req = json!({
            "model": "gpt-4o",
            "messages": [
                {"role": "system", "content": "Be brief"},
                {"role": "user", "content": "Hi"}
            ]
        });
        let (bytes, stream) =
            openai_req_to_anthropic(&serde_json::to_vec(&req).unwrap(), Some("claude-sonnet-4-5"))
                .unwrap();
        assert!(!stream);
        let out: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(out["model"], "claude-sonnet-4-5");
        assert_eq!(out["system"], "Be brief");

        let ant_resp = json!({
            "id": "msg_99",
            "model": "claude-sonnet-4-5",
            "content": [{"type": "text", "text": "Hello!"}],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 10, "cache_read_input_tokens": 5, "output_tokens": 3}
        });
        let (oai_bytes, usage) =
            anthropic_resp_to_openai(&serde_json::to_vec(&ant_resp).unwrap(), Some("gpt-4o"))
                .unwrap();
        let oai: Value = serde_json::from_slice(&oai_bytes).unwrap();
        assert_eq!(oai["choices"][0]["message"]["content"], "Hello!");
        assert_eq!(oai["choices"][0]["finish_reason"], "stop");
        assert_eq!(usage.prompt_tokens, Some(15));
        assert_eq!(usage.cached_tokens, Some(5));
        assert_eq!(usage.completion_tokens, Some(3));
    }

    #[test]
    fn openai_req_to_gemini_and_resp_back() {
        let req = json!({
            "model": "gpt-4o",
            "stream": false,
            "temperature": 0.5,
            "max_tokens": 256,
            "messages": [
                {"role": "system", "content": "Be concise"},
                {"role": "user", "content": "Say hi"}
            ]
        });
        let (g_bytes, model, stream) =
            openai_req_to_gemini(&serde_json::to_vec(&req).unwrap(), Some("gemini-2.5-flash"))
                .unwrap();
        assert_eq!(model, "gemini-2.5-flash");
        assert!(!stream);
        let g_val: Value = serde_json::from_slice(&g_bytes).unwrap();
        assert_eq!(g_val["systemInstruction"]["parts"][0]["text"], "Be concise");
        assert_eq!(g_val["contents"][0]["role"], "user");

        let g_resp = json!({
            "candidates": [{
                "content": {"role": "model", "parts": [{"text": "Hi there!"}]},
                "finishReason": "STOP"
            }],
            "usageMetadata": {
                "promptTokenCount": 12,
                "candidatesTokenCount": 4,
                "cachedContentTokenCount": 2
            }
        });
        let (oai_bytes, usage) =
            gemini_resp_to_openai(&serde_json::to_vec(&g_resp).unwrap(), Some("gemini-2.5-flash"))
                .unwrap();
        let oai: Value = serde_json::from_slice(&oai_bytes).unwrap();
        assert_eq!(oai["choices"][0]["message"]["content"], "Hi there!");
        assert_eq!(usage.prompt_tokens, Some(12));
        assert_eq!(usage.completion_tokens, Some(4));
        assert_eq!(usage.cached_tokens, Some(2));
    }
}

// ===========================================================================
// 5. OpenAI ↔ Gemini 协议转换（供 OpenAI / Anthropic 客户端无感调用 Gemini）
// ===========================================================================

pub fn openai_req_to_gemini(
    body: &[u8],
    rewrite_model: Option<&str>,
) -> Result<(Vec<u8>, String, bool), String> {
    let v: Value =
        serde_json::from_slice(body).map_err(|e| format!("OpenAI 请求体解析失败: {e}"))?;
    let model = rewrite_model
        .map(|s| s.to_string())
        .or_else(|| v.get("model").and_then(|m| m.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| "gemini-2.5-flash".to_string());
    let stream = v.get("stream").and_then(|s| s.as_bool()).unwrap_or(false);

    let mut sys_parts: Vec<Value> = Vec::new();
    let mut contents: Vec<Value> = Vec::new();

    if let Some(arr) = v.get("messages").and_then(|m| m.as_array()) {
        for msg in arr {
            let role = msg.get("role").and_then(|r| r.as_str()).unwrap_or("user");
            if role == "system" || role == "developer" {
                let text = extract_openai_text(msg.get("content"));
                if !text.is_empty() {
                    sys_parts.push(json!({"text": text}));
                }
                continue;
            }
            if role == "tool" {
                let name = msg
                    .get("name")
                    .and_then(|s| s.as_str())
                    .unwrap_or("tool_result");
                let text = extract_openai_text(msg.get("content"));
                contents.push(json!({
                    "role": "user",
                    "parts": [{
                        "functionResponse": {
                            "name": name,
                            "response": {"content": text}
                        }
                    }]
                }));
                continue;
            }
            let g_role = if role == "assistant" { "model" } else { "user" };
            let mut parts: Vec<Value> = Vec::new();
            let text = extract_openai_text(msg.get("content"));
            if !text.is_empty() {
                parts.push(json!({"text": text}));
            }
            if let Some(tcs) = msg.get("tool_calls").and_then(|x| x.as_array()) {
                for tc in tcs {
                    let fname = tc
                        .get("function")
                        .and_then(|f| f.get("name"))
                        .and_then(|s| s.as_str())
                        .unwrap_or("unknown");
                    let args_str = tc
                        .get("function")
                        .and_then(|f| f.get("arguments"))
                        .and_then(|s| s.as_str())
                        .unwrap_or("{}");
                    let args_val: Value = serde_json::from_str(args_str).unwrap_or_else(|_| json!({}));
                    parts.push(json!({
                        "functionCall": {"name": fname, "args": args_val}
                    }));
                }
            }
            if !parts.is_empty() {
                contents.push(json!({"role": g_role, "parts": parts}));
            }
        }
    }

    let mut out = json!({ "contents": contents });
    if !sys_parts.is_empty() {
        out["systemInstruction"] = json!({"parts": sys_parts});
    }

    let mut gen_cfg = serde_json::Map::new();
    if let Some(t) = v.get("temperature") {
        gen_cfg.insert("temperature".into(), t.clone());
    }
    if let Some(tp) = v.get("top_p") {
        gen_cfg.insert("topP".into(), tp.clone());
    }
    if let Some(mt) = v.get("max_tokens").or_else(|| v.get("max_completion_tokens")) {
        gen_cfg.insert("maxOutputTokens".into(), mt.clone());
    }
    if !gen_cfg.is_empty() {
        out["generationConfig"] = Value::Object(gen_cfg);
    }

    if let Some(tools) = v.get("tools").and_then(|t| t.as_array()) {
        let mut decls = Vec::new();
        for tool in tools {
            if let Some(f) = tool.get("function") {
                let name = f.get("name").and_then(|s| s.as_str()).unwrap_or("");
                if name.is_empty() {
                    continue;
                }
                let mut decl = json!({"name": name});
                if let Some(d) = f.get("description") {
                    decl["description"] = d.clone();
                }
                if let Some(p) = f.get("parameters") {
                    decl["parameters"] = p.clone();
                }
                decls.push(decl);
            }
        }
        if !decls.is_empty() {
            out["tools"] = json!([{"functionDeclarations": decls}]);
        }
    }

    let bytes = serde_json::to_vec(&out).map_err(|e| format!("序列化 Gemini 请求失败: {e}"))?;
    Ok((bytes, model, stream))
}

fn extract_openai_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|blk| blk.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

pub fn gemini_resp_to_openai(
    body: &[u8],
    requested_model: Option<&str>,
) -> Result<(Vec<u8>, ExtractedUsage), String> {
    let v: Value =
        serde_json::from_slice(body).map_err(|e| format!("Gemini 响应体解析失败: {e}"))?;
    let usage = super::gemini::parse_usage(&v).unwrap_or_default();
    let model = requested_model
        .map(|s| s.to_string())
        .or_else(|| usage.model.clone())
        .unwrap_or_else(|| "gemini".to_string());

    let mut text = String::new();
    let mut tool_calls: Vec<Value> = Vec::new();
    let mut finish_reason = "stop";

    if let Some(cand) = v.get("candidates").and_then(|c| c.as_array()).and_then(|a| a.first()) {
        if let Some(parts) = cand
            .get("content")
            .and_then(|c| c.get("parts"))
            .and_then(|p| p.as_array())
        {
            for (idx, part) in parts.iter().enumerate() {
                if let Some(t) = part.get("text").and_then(|s| s.as_str()) {
                    text.push_str(t);
                }
                if let Some(fc) = part.get("functionCall") {
                    let name = fc.get("name").and_then(|s| s.as_str()).unwrap_or("tool");
                    let args = fc
                        .get("args")
                        .map(|a| serde_json::to_string(a).unwrap_or_else(|_| "{}".into()))
                        .unwrap_or_else(|| "{}".into());
                    tool_calls.push(json!({
                        "id": format!("call_gemini_{idx}"),
                        "type": "function",
                        "function": {"name": name, "arguments": args}
                    }));
                }
            }
        }
        finish_reason = match cand.get("finishReason").and_then(|s| s.as_str()) {
            Some("MAX_TOKENS") => "length",
            _ if !tool_calls.is_empty() => "tool_calls",
            _ => "stop",
        };
    }

    let mut msg = json!({
        "role": "assistant",
        "content": if text.is_empty() && !tool_calls.is_empty() { Value::Null } else { Value::String(text) }
    });
    if !tool_calls.is_empty() {
        msg["tool_calls"] = Value::Array(tool_calls);
    }

    let now = chrono::Utc::now().timestamp();
    let out = json!({
        "id": format!("chatcmpl-gem-{now}"),
        "object": "chat.completion",
        "created": now,
        "model": model,
        "choices": [{
            "index": 0,
            "message": msg,
            "finish_reason": finish_reason
        }],
        "usage": {
            "prompt_tokens": usage.prompt_tokens.unwrap_or(0),
            "completion_tokens": usage.completion_tokens.unwrap_or(0),
            "total_tokens": usage.prompt_tokens.unwrap_or(0) + usage.completion_tokens.unwrap_or(0)
        }
    });
    let bytes = serde_json::to_vec(&out).map_err(|e| format!("序列化 OpenAI 响应失败: {e}"))?;
    Ok((bytes, usage))
}

pub struct GeminiToOpenAiStream {
    pub usage: ExtractedUsage,
    model: String,
    id: String,
    created: i64,
    sent_role: bool,
    finished: bool,
}

impl GeminiToOpenAiStream {
    pub fn new(requested_model: Option<&str>) -> Self {
        let now = chrono::Utc::now().timestamp();
        Self {
            usage: ExtractedUsage::default(),
            model: requested_model.unwrap_or("gemini").to_string(),
            id: format!("chatcmpl-gem-{now}"),
            created: now,
            sent_role: false,
            finished: false,
        }
    }

    pub fn feed_sse_line(&mut self, raw_line: &str) -> String {
        let line = raw_line.trim();
        let Some(data) = line.strip_prefix("data:") else {
            return String::new();
        };
        let payload = data.trim();
        if payload.is_empty() || payload == "[DONE]" {
            return String::new();
        }
        let Ok(v) = serde_json::from_str::<Value>(payload) else {
            return String::new();
        };
        if let Some(u) = super::gemini::parse_usage(&v) {
            if u.prompt_tokens.is_some() {
                self.usage.prompt_tokens = u.prompt_tokens;
            }
            if u.completion_tokens.is_some() {
                self.usage.completion_tokens = u.completion_tokens;
            }
            if u.cached_tokens.is_some() {
                self.usage.cached_tokens = u.cached_tokens;
            }
            if u.cache_write_tokens.is_some() {
                self.usage.cache_write_tokens = u.cache_write_tokens;
            }
            if u.model.is_some() {
                self.usage.model = u.model;
            }
        }

        let mut out = String::new();
        if let Some(cand) = v.get("candidates").and_then(|c| c.as_array()).and_then(|a| a.first()) {
            let mut text_delta = String::new();
            let mut tool_calls: Vec<Value> = Vec::new();
            if let Some(parts) = cand
                .get("content")
                .and_then(|c| c.get("parts"))
                .and_then(|p| p.as_array())
            {
                for (idx, part) in parts.iter().enumerate() {
                    if let Some(t) = part.get("text").and_then(|s| s.as_str()) {
                        text_delta.push_str(t);
                    }
                    if let Some(fc) = part.get("functionCall") {
                        let name = fc.get("name").and_then(|s| s.as_str()).unwrap_or("tool");
                        let args = fc
                            .get("args")
                            .map(|a| serde_json::to_string(a).unwrap_or_else(|_| "{}".into()))
                            .unwrap_or_else(|| "{}".into());
                        tool_calls.push(json!({
                            "index": idx,
                            "id": format!("call_gemini_{idx}"),
                            "type": "function",
                            "function": {"name": name, "arguments": args}
                        }));
                    }
                }
            }
            let finish_reason = cand
                .get("finishReason")
                .and_then(|s| s.as_str())
                .map(|r| if r == "MAX_TOKENS" { "length" } else { "stop" });

            if !text_delta.is_empty() || !tool_calls.is_empty() || finish_reason.is_some() {
                let mut delta = serde_json::Map::new();
                if !self.sent_role {
                    delta.insert("role".into(), Value::String("assistant".into()));
                    self.sent_role = true;
                }
                if !text_delta.is_empty() {
                    delta.insert("content".into(), Value::String(text_delta));
                }
                if !tool_calls.is_empty() {
                    delta.insert("tool_calls".into(), Value::Array(tool_calls));
                }
                let chunk = json!({
                    "id": self.id,
                    "object": "chat.completion.chunk",
                    "created": self.created,
                    "model": self.model,
                    "choices": [{
                        "index": 0,
                        "delta": Value::Object(delta),
                        "finish_reason": finish_reason
                    }]
                });
                out.push_str(&format!("data: {}\n\n", chunk));
            }
        }
        out
    }

    pub fn finish(&mut self) -> String {
        if self.finished {
            return String::new();
        }
        self.finished = true;
        let mut out = String::new();
        if self.usage.prompt_tokens.is_some() || self.usage.completion_tokens.is_some() {
            let chunk = json!({
                "id": self.id,
                "object": "chat.completion.chunk",
                "created": self.created,
                "model": self.model,
                "choices": [],
                "usage": {
                    "prompt_tokens": self.usage.prompt_tokens.unwrap_or(0),
                    "completion_tokens": self.usage.completion_tokens.unwrap_or(0),
                    "total_tokens": self.usage.prompt_tokens.unwrap_or(0) + self.usage.completion_tokens.unwrap_or(0)
                }
            });
            out.push_str(&format!("data: {}\n\n", chunk));
        }
        out.push_str("data: [DONE]\n\n");
        out
    }
}
