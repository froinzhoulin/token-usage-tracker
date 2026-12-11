//! Google Gemini API (`/v1beta/models/{model}:generateContent` / `:streamGenerateContent`) 原生协议解析。

use serde_json::Value;

use super::ExtractedUsage;

/// 从 Gemini URL 路径中提取模型名，如 `/v1beta/models/gemini-2.5-pro:streamGenerateContent` → `gemini-2.5-pro`。
pub fn extract_model_from_path(path: &str) -> Option<String> {
    let idx = path.find("/models/")?;
    let rest = &path[idx + "/models/".len()..];
    let model = rest.split(':').next()?.trim();
    if model.is_empty() {
        None
    } else {
        Some(model.to_string())
    }
}

/// 若配置了 `rewrite_model`，替换 Gemini 路径中的模型段。
pub fn rewrite_gemini_path(path: &str, rewrite_model: Option<&str>) -> String {
    let Some(new_model) = rewrite_model else {
        return path.to_string();
    };
    let Some(idx) = path.find("/models/") else {
        return path.to_string();
    };
    let prefix = &path[..idx + "/models/".len()];
    let rest = &path[idx + "/models/".len()..];
    if let Some(colon) = rest.find(':') {
        format!("{prefix}{new_model}{}", &rest[colon..])
    } else {
        format!("{prefix}{new_model}")
    }
}

/// 解析 Gemini 响应中的 `usageMetadata`（兼容 `promptTokenCount`, `candidatesTokenCount`,
/// `thoughtsTokenCount`, `cachedContentTokenCount`）。
pub fn parse_usage(v: &Value) -> Option<ExtractedUsage> {
    let meta = v.get("usageMetadata")?;
    let prompt = meta.get("promptTokenCount").and_then(|x| x.as_i64());
    let cand = meta.get("candidatesTokenCount").and_then(|x| x.as_i64());
    let thoughts = meta.get("thoughtsTokenCount").and_then(|x| x.as_i64());
    let cached = meta
        .get("cachedContentTokenCount")
        .and_then(|x| x.as_i64());

    let completion = if cand.is_some() || thoughts.is_some() {
        Some(cand.unwrap_or(0) + thoughts.unwrap_or(0))
    } else {
        None
    };

    if prompt.is_none() && completion.is_none() {
        return None;
    }

    Some(ExtractedUsage {
        model: v
            .get("modelVersion")
            .and_then(|m| m.as_str())
            .map(|s| s.to_string()),
        request_id: v
            .get("responseId")
            .and_then(|r| r.as_str())
            .map(|s| s.to_string()),
        prompt_tokens: prompt,
        completion_tokens: completion,
        cached_tokens: cached,
        cache_write_tokens: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_and_rewrites_gemini_model() {
        let p = "/v1beta/models/gemini-2.5-flash:streamGenerateContent";
        assert_eq!(extract_model_from_path(p).as_deref(), Some("gemini-2.5-flash"));
        assert_eq!(
            rewrite_gemini_path(p, Some("gemini-2.5-pro")),
            "/v1beta/models/gemini-2.5-pro:streamGenerateContent"
        );
    }

    #[test]
    fn parses_gemini_usage_metadata() {
        let v = serde_json::json!({
            "modelVersion": "gemini-2.5-pro",
            "responseId": "resp_123",
            "usageMetadata": {
                "promptTokenCount": 500,
                "candidatesTokenCount": 120,
                "thoughtsTokenCount": 80,
                "cachedContentTokenCount": 300
            }
        });
        let u = parse_usage(&v).unwrap();
        assert_eq!(u.prompt_tokens, Some(500));
        assert_eq!(u.completion_tokens, Some(200));
        assert_eq!(u.cached_tokens, Some(300));
        assert_eq!(u.model.as_deref(), Some("gemini-2.5-pro"));
    }
}
