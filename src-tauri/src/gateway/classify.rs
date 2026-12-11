//! 上游失败分类：不是所有失败都该冷却，也不是所有失败都该换渠道。
//!
//! 对齐 magpie 的做法（`fallback.go` / `gateway.go`）：
//!   - 限流、配额/余额耗尽、上游过载、上游超时、网络中断、其它 5xx：
//!     这个渠道此刻答不了 —— 冷却它，换下一个候选；
//!   - 401 / 403：是 Key 的问题 —— 只在渠道内换一把 Key，不冷却整个渠道；
//!   - 400 / 422 与安全拒绝：是请求本身的错，不是账号的错 —— 谁都不冷却，
//!     也不换渠道，上游的回应如实交给客户端；
//!   - 上下文过长：换谁都一样长 —— 如实转告，让 Agent 自己压缩；
//!   - 上游没有这个模型：换下一个可能就有，但不冷却（它只是不供这个模型）。
//!
//! 冷却时长从 [`REST_BASE_SECS`] 起，连续失败由 `ChannelHealth` 按 1→2→5→10 倍退避；
//! 上游自己说了要等多久（`Retry-After`）就听它的。

use axum::http::HeaderMap;

/// 冷却的基础时长（秒）。
pub const REST_BASE_SECS: u64 = 60;

/// 上游自己说的等待时间（`Retry-After`）最多听这么久。
pub const MAX_RETRY_AFTER_SECS: u64 = 60 * 60;

/// 失败属于哪一类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// 限流
    Rate,
    /// 配额或余额耗尽
    Quota,
    /// 上游过载
    Overloaded,
    /// 上游超时
    Timeout,
    /// 连接失败或中途断开
    Transport,
    /// Key 无效（401 / 403）
    Auth,
    /// 上游没有这个模型
    ModelMissing,
    /// 请求被上游拒绝（参数、内容、安全策略）—— 不是账号的错
    Refused,
    /// 上下文过长
    TooLong,
    /// 其它上游错误
    Other,
}

impl Failure {
    pub fn as_str(self) -> &'static str {
        match self {
            Failure::Rate => "rate",
            Failure::Quota => "quota",
            Failure::Overloaded => "overloaded",
            Failure::Timeout => "timeout",
            Failure::Transport => "transport",
            Failure::Auth => "auth",
            Failure::ModelMissing => "model-missing",
            Failure::Refused => "refused",
            Failure::TooLong => "too-long",
            Failure::Other => "other",
        }
    }

    /// 给人看的一句话（写进 failover 轨迹）。
    pub fn note(self) -> &'static str {
        match self {
            Failure::Rate => "限流",
            Failure::Quota => "配额/余额耗尽",
            Failure::Overloaded => "上游过载",
            Failure::Timeout => "上游超时",
            Failure::Transport => "网络中断",
            Failure::Auth => "Key 无效",
            Failure::ModelMissing => "上游没有这个模型",
            Failure::Refused => "请求被上游拒绝",
            Failure::TooLong => "上下文过长",
            Failure::Other => "上游错误",
        }
    }

    /// 是不是渠道/账号的错。是的话才丢弃这个对话在它身上的亲和记录 ——
    /// 请求自己的错（被拒、过长）换谁都一样，留着亲和，Agent 重试时还能读回缓存。
    pub fn is_channel_fault(self) -> bool {
        !matches!(self, Failure::Refused | Failure::TooLong)
    }
}

/// 对一次失败的处置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verdict {
    pub failure: Failure,
    /// 冷却这个渠道
    pub rests: bool,
    /// 冷却多久（秒）；实际时长由 `ChannelHealth` 按连续失败次数放大
    pub rest_secs: u64,
    /// 同一渠道里换一把 Key 再试
    pub rotate_key: bool,
    /// 换下一个候选渠道
    pub try_next: bool,
}

impl Verdict {
    pub fn of(failure: Failure, retry_after: Option<u64>) -> Self {
        let (rests, rotate_key, try_next) = match failure {
            Failure::Rate | Failure::Quota => (true, true, true),
            Failure::Overloaded | Failure::Timeout | Failure::Transport | Failure::Other => {
                (true, false, true)
            }
            Failure::ModelMissing => (false, false, true),
            Failure::Auth => (false, true, false),
            Failure::Refused | Failure::TooLong => (false, false, false),
        };
        Self {
            failure,
            rests,
            rest_secs: retry_after.unwrap_or(REST_BASE_SECS),
            rotate_key,
            try_next,
        }
    }

    /// 读不出上游到底说了什么（错误体超大或读断了）时：不敢当它是请求的错，
    /// 也不当它是账号的错 —— 不冷却，但换下一个问问。
    pub const AMBIGUOUS: Verdict = Verdict {
        failure: Failure::Other,
        rests: false,
        rest_secs: REST_BASE_SECS,
        rotate_key: false,
        try_next: true,
    };
}

/// 这次失败要不要读上游的响应体才能分类。
/// 只看状态码就够的（401/402/403/404/408/451 等）不必读。
pub fn needs_body(status: u16) -> bool {
    matches!(status, 400 | 422 | 429) || status >= 500
}

/// 按状态码、响应头与（可选的）响应体给一次上游失败分类。
pub fn classify_response(status: u16, headers: &HeaderMap, body: &[u8]) -> Verdict {
    let text = error_text(body);
    let failure = match status {
        // 400 / 422 大多是请求自己的错；只有上游明说是配额或没有这个模型时才换人
        400 | 422 => {
            if has_any(&text, TOO_LONG) {
                Failure::TooLong
            } else if has_any(&text, QUOTA) {
                Failure::Quota
            } else if has_any(&text, MODEL_MISSING) {
                Failure::ModelMissing
            } else {
                Failure::Refused
            }
        }
        401 | 403 => Failure::Auth,
        402 => Failure::Quota,
        404 => Failure::ModelMissing,
        408 => Failure::Timeout,
        429 => {
            if has_any(&text, RATE) {
                Failure::Rate
            } else if has_any(&text, QUOTA) {
                Failure::Quota
            } else {
                Failure::Rate
            }
        }
        // 451：上游因内容或地区不提供服务，是请求的错
        451 => Failure::Refused,
        s if s >= 500 => {
            if s == 529 || has_any(&text, OVERLOADED) {
                Failure::Overloaded
            } else if s == 504 || s == 524 || has_any(&text, TIMEOUT) {
                Failure::Timeout
            } else if has_any(&text, QUOTA) {
                Failure::Quota
            } else {
                Failure::Other
            }
        }
        // 其余 4xx（以及少见的 3xx）：当作请求本身的问题，如实转告
        _ => Failure::Refused,
    };
    Verdict::of(failure, retry_after_secs(headers))
}

/// 传输层失败（连接不上、超时、中途断开）。`timeout` 为真时算上游超时。
pub fn classify_transport(timeout: bool) -> Verdict {
    Verdict::of(
        if timeout {
            Failure::Timeout
        } else {
            Failure::Transport
        },
        None,
    )
}

/// 上游 HTTP 200，但流里第一个事件就是错误：按它说的话分类。
pub fn classify_inband(text: &str) -> Verdict {
    let text = text.to_ascii_lowercase();
    let failure = if has_any(&text, REFUSED) {
        // 安全过滤 / 内容策略：不是账号的错，谁都不冷却
        Failure::Refused
    } else if has_any(&text, TOO_LONG) {
        // 上下文过长：换谁都一样长
        Failure::TooLong
    } else if has_any(&text, RATE) {
        Failure::Rate
    } else if has_any(&text, QUOTA) {
        Failure::Quota
    } else if has_any(&text, AUTH) {
        Failure::Auth
    } else if has_any(&text, OVERLOADED) {
        Failure::Overloaded
    } else {
        Failure::Other
    };
    Verdict::of(failure, None)
}

/// 流在产出任何内容前就结束了：上游没答上来。
pub fn classify_empty() -> Verdict {
    Verdict::of(Failure::Other, None)
}

/// 读上游自己说的等待时间（`Retry-After: <秒>`）。
pub fn retry_after_secs(headers: &HeaderMap) -> Option<u64> {
    let raw = headers.get("retry-after")?.to_str().ok()?.trim();
    raw.parse::<u64>()
        .ok()
        .map(|s| s.min(MAX_RETRY_AFTER_SECS))
}

/// 把响应体变成可匹配的小写文本：优先取错误信息字段，取不到就用正文（截断）。
fn error_text(body: &[u8]) -> String {
    const MAX: usize = 8 * 1024;
    let head = &body[..body.len().min(MAX)];
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(head) {
        if let Some(msg) = v
            .get("error")
            .and_then(|e| {
                e.get("message")
                    .and_then(|m| m.as_str())
                    .or_else(|| e.as_str())
            })
            .or_else(|| v.get("message").and_then(|m| m.as_str()))
            .or_else(|| v.get("detail").and_then(|m| m.as_str()))
        {
            return msg.to_ascii_lowercase();
        }
    }
    String::from_utf8_lossy(head).to_ascii_lowercase()
}

fn has_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| text.contains(n))
}

const RATE: &[&str] = &[
    "rate limit",
    "rate_limit",
    "ratelimit",
    "too many requests",
    "requests per",
    "slow down",
    "限流",
    "频率",
    "频繁",
    "速率",
];

const QUOTA: &[&str] = &[
    "insufficient_quota",
    "insufficient quota",
    "insufficient_balance",
    "insufficient balance",
    "insufficient credit",
    "insufficient fund",
    "insufficient funds",
    "exceeded your current quota",
    "exceeded your quota",
    "quota",
    "out of credit",
    "out of credits",
    "out of balance",
    "no balance",
    "credit balance is too low",
    "billing",
    "payment required",
    "usage limit",
    "plan limit",
    "spending limit",
    "balance",
    "余额",
    "额度",
    "欠费",
    "配额",
    "套餐",
    "用量上限",
];

const OVERLOADED: &[&str] = &[
    "overloaded",
    "overload",
    "server is busy",
    "model is busy",
    "high demand",
    "capacity",
    "过载",
    "繁忙",
    "负载过高",
];

const TIMEOUT: &[&str] = &[
    "timeout",
    "timed out",
    "deadline exceeded",
    "超时",
];

const TOO_LONG: &[&str] = &[
    "context_length_exceeded",
    "context length exceeded",
    "prompt is too long",
    "maximum context",
    "context window",
    "reduce the length",
    "input is too large",
    "request too large",
    "too long",
    "上下文过长",
    "上下文长度",
    "超出最大",
    "太长",
    "超长",
    "过长",
];

const MODEL_MISSING: &[&str] = &[
    "model_not_found",
    "model not found",
    "no such model",
    "unknown model",
    "unsupported model",
    "does not exist",
    "is not supported",
    "模型不存在",
    "不支持的模型",
    "未找到模型",
];

/// 上游在流里对这份内容的安全拒绝（不是账号的错）。
const REFUSED: &[&str] = &[
    "content policy",
    "content_policy",
    "content filter",
    "content_filter",
    "safety",
    "flagged",
    "moderation",
    "refusal",
    "内容安全",
    "安全策略",
    "违规",
    "敏感",
];

const AUTH: &[&str] = &[
    "invalid api key",
    "invalid_api_key",
    "incorrect api key",
    "invalid authentication",
    "unauthorized",
    "authentication",
    "密钥",
    "鉴权",
];

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    }

    fn kind(status: u16, body: &str) -> Failure {
        classify_response(status, &HeaderMap::new(), body.as_bytes()).failure
    }

    #[test]
    fn rate_limit_rests_rotates_and_moves_on() {
        let v = classify_response(429, &HeaderMap::new(), b"");
        assert_eq!(v.failure, Failure::Rate);
        assert!(v.rests && v.rotate_key && v.try_next);
        assert_eq!(v.rest_secs, REST_BASE_SECS);
    }

    #[test]
    fn quota_words_turn_a_429_into_quota_exhaustion() {
        let v = classify_response(
            429,
            &HeaderMap::new(),
            br#"{"error":{"message":"You exceeded your current quota"}}"#,
        );
        assert_eq!(v.failure, Failure::Quota);
        assert!(v.rests && v.rotate_key && v.try_next);
        // 明说是限流的仍是限流，哪怕句子里也有 quota
        assert_eq!(
            kind(429, r#"{"error":{"message":"Rate limit reached for gpt-4o"}}"#),
            Failure::Rate
        );
    }

    #[test]
    fn auth_only_rotates_the_key() {
        for status in [401, 403] {
            let v = classify_response(status, &HeaderMap::new(), b"invalid api key");
            assert_eq!(v.failure, Failure::Auth);
            assert!(v.rotate_key, "应换 Key");
            assert!(!v.rests, "不该冷却整个渠道");
            assert!(!v.try_next, "不该换渠道");
        }
    }

    #[test]
    fn request_faults_rest_nobody_and_move_nobody() {
        for body in [
            r#"{"error":{"message":"invalid request: tools[0].input_schema is invalid"}}"#,
            r#"{"error":{"message":"Your request was flagged by our content policy"}}"#,
            "",
        ] {
            let v = classify_response(400, &HeaderMap::new(), body.as_bytes());
            assert_eq!(v.failure, Failure::Refused, "body: {body}");
            assert!(!v.rests && !v.rotate_key && !v.try_next);
        }
        let v = classify_response(422, &HeaderMap::new(), b"unprocessable");
        assert_eq!(v.failure, Failure::Refused);
        assert!(!v.rests && !v.try_next);
    }

    #[test]
    fn too_long_is_the_same_everywhere() {
        let v = classify_response(
            400,
            &HeaderMap::new(),
            br#"{"error":{"code":"context_length_exceeded","message":"This model's maximum context length is 200000 tokens"}}"#,
        );
        assert_eq!(v.failure, Failure::TooLong);
        assert!(!v.rests && !v.try_next);
        assert!(!v.failure.is_channel_fault());
    }

    #[test]
    fn a_400_that_says_quota_or_missing_model_moves_on() {
        assert_eq!(
            kind(400, r#"{"error":{"message":"账户余额不足，请充值"}}"#),
            Failure::Quota
        );
        assert_eq!(
            kind(400, r#"{"error":{"message":"The model `x` does not exist"}}"#),
            Failure::ModelMissing
        );
        let v = classify_response(404, &HeaderMap::new(), b"");
        assert_eq!(v.failure, Failure::ModelMissing);
        assert!(v.try_next && !v.rests, "只是不供这个模型，不该冷却");
    }

    #[test]
    fn server_faults_rest_and_move_on_without_rotating_keys() {
        assert_eq!(kind(500, "internal error"), Failure::Other);
        assert_eq!(kind(502, "bad gateway"), Failure::Other);
        assert_eq!(kind(503, "service unavailable"), Failure::Other);
        assert_eq!(
            kind(529, r#"{"error":{"message":"server_is_overloaded"}}"#),
            Failure::Overloaded
        );
        assert_eq!(kind(500, "upstream overloaded"), Failure::Overloaded);
        assert_eq!(kind(504, "gateway timeout"), Failure::Timeout);
        assert_eq!(kind(408, ""), Failure::Timeout);
        for f in [
            Failure::Other,
            Failure::Overloaded,
            Failure::Timeout,
            Failure::Transport,
        ] {
            let v = Verdict::of(f, None);
            assert!(v.rests && v.try_next && !v.rotate_key, "{f:?}");
        }
    }

    #[test]
    fn legal_refusal_is_the_requests_fault() {
        let v = classify_response(451, &HeaderMap::new(), b"");
        assert_eq!(v.failure, Failure::Refused);
        assert!(!v.rests && !v.try_next);
    }

    #[test]
    fn retry_after_is_honoured_and_capped() {
        let v = classify_response(429, &headers(&[("retry-after", "90")]), b"");
        assert_eq!(v.rest_secs, 90);
        let v = classify_response(429, &headers(&[("retry-after", "999999")]), b"");
        assert_eq!(v.rest_secs, MAX_RETRY_AFTER_SECS);
        // 不是数字的不认
        let v = classify_response(
            429,
            &headers(&[("retry-after", "Wed, 21 Oct 2026 07:28:00 GMT")]),
            b"",
        );
        assert_eq!(v.rest_secs, REST_BASE_SECS);
    }

    #[test]
    fn only_ambiguous_statuses_need_the_body() {
        for s in [400, 422, 429, 500, 503] {
            assert!(needs_body(s), "{s}");
        }
        for s in [401, 402, 403, 404, 408, 451, 413] {
            assert!(!needs_body(s), "{s}");
        }
    }

    #[test]
    fn transport_and_inband_failures() {
        assert_eq!(classify_transport(true).failure, Failure::Timeout);
        assert_eq!(classify_transport(false).failure, Failure::Transport);
        assert_eq!(classify_inband("upstream is out of credit").failure, Failure::Quota);
        assert_eq!(classify_inband("rate limit exceeded").failure, Failure::Rate);
        assert_eq!(classify_inband("invalid api key provided").failure, Failure::Auth);
        assert_eq!(classify_inband("boom").failure, Failure::Other);
        assert_eq!(classify_empty().failure, Failure::Other);
    }

    #[test]
    fn inband_refusals_rest_nobody() {
        for msg in [
            "Your request was flagged by our content policy",
            "blocked by safety filter",
            "stop_reason: refusal",
            "内容安全策略不允许",
        ] {
            let v = classify_inband(msg);
            assert_eq!(v.failure, Failure::Refused, "msg: {msg}");
            assert!(!v.rests && !v.rotate_key && !v.try_next, "msg: {msg}");
        }
        assert_eq!(
            classify_inband("prompt is too long for this model").failure,
            Failure::TooLong
        );
    }

    #[test]
    fn error_text_prefers_the_message_field() {
        // 正文里碰巧出现 quota 字样不算：只认错误信息
        assert_eq!(
            kind(
                400,
                r#"{"error":{"message":"invalid value for field"},"note":"quota"}"#
            ),
            Failure::Refused
        );
    }
}
