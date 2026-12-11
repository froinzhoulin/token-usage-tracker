//! 会话亲和：一个对话留在回答过它的那个渠道上。
//!
//! 上游缓存的是**整个对话**。换渠道意味着整段历史要重新发送、按全价重付，
//! 而缓存命中率正是本应用的核心指标之一 —— 一次跳转就让账本上的缓存统计失真。
//!
//! 对话标识（按优先级）：
//!   1. 客户端在请求头里声明的会话 ID（Claude Code / OpenCode / Codex /
//!      WorkBuddy / DSH / MiniMax Code 等各自用自己的头）；
//!   2. 否则用「对话开头」的哈希：消息序列走到**第一个非 user 的轮次**为止
//!      （跳过 system / developer）。已被回答过至少一次的对话，前缀是稳定的。
//!      只含一条 user 消息时返回 `None` —— 两个对话可以以同样的话开头，
//!      此时无法区分，不做亲和。
//!
//! 只作用于 weighted 路由。failover 路由主渠道恒在首位，亲和会把对话错误地
//! 钉在备用渠道上（主渠道恢复后本该回去），所以不介入。
//!
//! 留不留由 magpie 那套「值不值得留」决定（`why`）：
//!   - 轮内（Agent 正在回传工具结果）一定留 —— 工具循环跑在同一个渠道上；
//!   - 跨轮只在缓存值得留（读 + 写 ≥ [`CACHE_WORTH`]）且还没冷（[`cold_after`]）时留；
//!   - 回答过它的渠道正在冷却、或已不在候选里，就按路由走，不硬留。
//!
//! 亲和记录持久化在 SQLite（迁移 v9），重启不会把对话甩给别的渠道 ——
//! 那时上游的缓存还在原来那个渠道上。

use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// 亲和记录的有效期。超过这个时间没再说话，对话大概率已经冷了。
pub const HOLD_FOR_SECS: i64 = 30 * 60;

/// 各家 Agent 用来声明会话的头（按可靠性排序）。
const SESSION_HEADERS: [&str; 9] = [
    "x-claude-code-session-id",
    "x-opencode-session",
    "x-conversation-id",
    "x-deepseek-harness-session-id",
    "x-mavis-session-id",
    "x-session-affinity",
    "x-session-id",
    "session_id",
    "session-id",
];

/// 读 + 写达到这么多 Token，这个对话才值得跨轮留在原渠道。
/// 太小的话，换渠道重发一遍的代价还不如不去管它。
pub const CACHE_WORTH: i64 = 1024;

/// 上游在不被读取的情况下把提示缓存留多久：Anthropic 与 OpenAI 都是五分钟，
/// 是最短的一个。
pub const CACHE_COLD_SECS: i64 = 5 * 60;

/// DeepSeek 自己的 API 把缓存留得久得多（官方文档：通常几小时到几天，
/// 实测 26 分钟空闲后仍读回 98–99%），所以对它放宽到一小时。
pub const DEEPSEEK_COLD_SECS: i64 = 60 * 60;

/// 这个对话该不该留在原渠道上，以及为什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// 没人回答过它：按路由走
    First,
    /// 轮内：Agent 正在回传工具结果
    Turn,
    /// 跨轮，缓存值得留且还没冷
    Cache,
    /// 跨轮，但缓存太少，不值得留
    NoCache,
    /// 跨轮，但缓存已经冷了
    Cold,
    /// 回答过它的渠道正在冷却
    Resting,
    /// 回答过它的渠道已不在候选里（被停用、移出路由或删除）
    Gone,
}

impl Why {
    /// 判定为「留」时，才把回答过它的渠道提到首位。
    pub fn kept(self) -> bool {
        matches!(self, Why::Turn | Why::Cache)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Why::First => "first",
            Why::Turn => "turn",
            Why::Cache => "cache",
            Why::NoCache => "no-cache",
            Why::Cold => "cold",
            Why::Resting => "resting",
            Why::Gone => "gone",
        }
    }
}

/// 上游把缓存留多久不被读取就冷掉（按渠道的 Base URL 判断）。
pub fn cold_after(base_url: &str) -> i64 {
    let low = base_url.to_ascii_lowercase();
    if low.contains("api.deepseek.com") {
        DEEPSEEK_COLD_SECS
    } else {
        CACHE_COLD_SECS
    }
}

/// 判定这个对话该不该留在 `stick` 指向的渠道上。
///
/// - `present`：那个渠道还在本次的候选里；
/// - `resting`：它正在冷却；
/// - `within`：这是同一轮里的请求（工具结果回传）；
/// - `cold_secs`：那个渠道的上游把缓存留多久；
/// - `now`：RFC3339 当前时间。
pub fn why(
    stick: Option<&Stick>,
    present: bool,
    resting: bool,
    within: bool,
    cold_secs: i64,
    now: &str,
) -> Why {
    let Some(s) = stick else {
        return Why::First;
    };
    if !present {
        return Why::Gone;
    }
    if resting {
        return Why::Resting;
    }
    if within {
        return Why::Turn;
    }
    if s.cache_read + s.cache_write < CACHE_WORTH {
        return Why::NoCache;
    }
    // 时间解析不了就不留：凭猜测把对话钉在一个渠道上没意义
    match age_secs(&s.at, now) {
        Some(age) if age <= cold_secs => Why::Cache,
        _ => Why::Cold,
    }
}

/// `at` 距离 `now` 过了多少秒；任一解析不了返回 `None`。
fn age_secs(at: &str, now: &str) -> Option<i64> {
    let a = chrono::DateTime::parse_from_rfc3339(at).ok()?;
    let n = chrono::DateTime::parse_from_rfc3339(now).ok()?;
    Some((n - a).num_seconds())
}

/// 一次请求所属的对话：标识 + 是否处在同一轮里。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub key: String,
    /// Agent 正在回传工具结果：这一轮还没结束
    pub within: bool,
}

/// 识别这次请求属于哪个对话。返回 `None` 表示无法识别，不做亲和。
pub fn identify(headers: &axum::http::HeaderMap, body: &[u8]) -> Option<Conversation> {
    // 正文只解析一次：标识与「是否轮内」都从同一个 Value 上取
    let v: Value = serde_json::from_slice(body).ok()?;
    let within = within_turn_of(&v);
    for name in SESSION_HEADERS {
        if let Some(h) = headers.get(name).and_then(|h| h.to_str().ok()) {
            let h = h.trim();
            if !h.is_empty() && h.len() <= 256 {
                return Some(Conversation {
                    key: format!("hdr:{name}:{h}"),
                    within,
                });
            }
        }
    }
    Some(Conversation {
        key: opening_hash_of(&v)?,
        within,
    })
}

/// 算出这次请求属于哪个对话（只要标识）。返回 `None` 表示无法识别，不做亲和。
pub fn conversation_id(headers: &axum::http::HeaderMap, body: &[u8]) -> Option<String> {
    identify(headers, body).map(|c| c.key)
}

/// 这是不是同一轮里的请求：最后一条消息是工具结果（Agent 把工具输出回传给模型）。
fn within_turn_of(v: &Value) -> bool {
    let list = v
        .get("messages")
        .and_then(|m| m.as_array())
        .or_else(|| v.get("input").and_then(|m| m.as_array()))
        .or_else(|| v.get("contents").and_then(|m| m.as_array()));
    list.and_then(|l| l.last())
        .map(is_tool_result)
        .unwrap_or(false)
}

/// 这条消息是不是工具结果。各协议的写法：
/// OpenAI Chat 的 `role: "tool"`、Responses 的 `type: "function_call_output"`、
/// Anthropic 的 user 消息里 `type: "tool_result"` 块、Gemini 的 `functionResponse`。
fn is_tool_result(item: &Value) -> bool {
    let ty = item.get("type").and_then(|t| t.as_str()).unwrap_or("");
    if ty == "tool_result" || ty == "function_call_output" {
        return true;
    }
    if item.get("role").and_then(|r| r.as_str()) == Some("tool") {
        return true;
    }
    if let Some(parts) = item.get("content").and_then(|c| c.as_array()) {
        if parts
            .iter()
            .any(|p| p.get("type").and_then(|t| t.as_str()) == Some("tool_result"))
        {
            return true;
        }
    }
    if let Some(parts) = item.get("parts").and_then(|c| c.as_array()) {
        if parts.iter().any(|p| p.get("functionResponse").is_some()) {
            return true;
        }
    }
    false
}

/// 「对话开头」的哈希：消息序列走到第一个非 user 轮次为止。
fn opening_hash_of(v: &Value) -> Option<String> {
    let list = v
        .get("messages")
        .and_then(|m| m.as_array())
        .or_else(|| v.get("input").and_then(|m| m.as_array()))
        .or_else(|| v.get("contents").and_then(|m| m.as_array()))?;

    let mut hasher = Sha256::new();
    let mut n = 0usize;
    for item in list {
        let role = item.get("role").and_then(|r| r.as_str()).unwrap_or("");
        if role == "system" || role == "developer" {
            continue;
        }
        if n > 0 {
            hasher.update(b"\n");
        }
        n += 1;
        hasher.update(strip_cache_marks(item).to_string().as_bytes());
        if role != "user" {
            // 只有一条消息时（首次提问）没有"开头"可认：两个对话可以以同样的话开头
            return (n > 1).then(|| {
                let digest = hasher.finalize();
                let hex: String = digest.iter().take(12).map(|b| format!("{b:02x}")).collect();
                format!("hist:{hex}")
            });
        }
    }
    None
}

/// 去掉 `cache_control` 标记 —— 它会随轮次变化，不该影响对话标识。
fn strip_cache_marks(v: &Value) -> Value {
    match v {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| k.as_str() != "cache_control")
                .map(|(k, val)| (k.clone(), strip_cache_marks(val)))
                .collect(),
        ),
        Value::Array(arr) => Value::Array(arr.iter().map(strip_cache_marks).collect()),
        other => other.clone(),
    }
}

/// 亲和记录表（迁移 v9）。
pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS proxy_affinity (
            conv_key    TEXT PRIMARY KEY,
            channel_id  INTEGER NOT NULL,
            updated_at  TEXT NOT NULL,
            cache_read  INTEGER NOT NULL DEFAULT 0,
            cache_write INTEGER NOT NULL DEFAULT 0
         )",
        [],
    )?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_proxy_affinity_time ON proxy_affinity(updated_at)",
        [],
    )?;
    Ok(())
}

/// 一次亲和命中的记录。
#[derive(Debug, Clone, PartialEq)]
pub struct Stick {
    pub channel_id: i64,
    /// 这次回答从上游缓存读了多少 Token
    pub cache_read: i64,
    /// 这次回答往上游缓存写了多少 Token
    pub cache_write: i64,
    /// 这次回答的时间（RFC3339）
    pub at: String,
}

/// 亲和存储。与网关共享同一个连接。
pub struct Affinity {
    conn: Arc<Mutex<Connection>>,
}

impl Affinity {
    pub fn new(conn: Arc<Mutex<Connection>>) -> Self {
        Self { conn }
    }

    /// 查这个对话上次是哪个渠道回答的。未命中或已过期返回 `None`。
    pub fn lookup(&self, conv_key: &str, now: &str) -> Option<Stick> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        lookup_in(&conn, conv_key, now)
    }

    /// 记下这个对话由哪个渠道回答。
    pub fn remember(
        &self,
        conv_key: &str,
        channel_id: i64,
        cache_read: i64,
        cache_write: i64,
        now: &str,
    ) {
        let cutoff = cutoff_iso(now);
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let _ = conn.execute(
            "INSERT INTO proxy_affinity(conv_key, channel_id, updated_at, cache_read, cache_write)
             VALUES(?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(conv_key) DO UPDATE SET
                channel_id = excluded.channel_id,
                updated_at = excluded.updated_at,
                cache_read = excluded.cache_read,
                cache_write = excluded.cache_write",
            params![conv_key, channel_id, now, cache_read, cache_write],
        );
        // 顺手清掉过期的，表中只留活跃对话
        let _ = conn.execute(
            "DELETE FROM proxy_affinity WHERE updated_at < ?1",
            params![cutoff],
        );
    }

    /// 丢弃这个对话的亲和（例如它回答失败了）。
    pub fn forget(&self, conv_key: &str) {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let _ = conn.execute(
            "DELETE FROM proxy_affinity WHERE conv_key = ?1",
            params![conv_key],
        );
    }
}

/// 在一条已经持有的连接上查亲和记录 —— 路由解析期间连接已被锁住，
/// 不能走 `Affinity::lookup` 再锁一次。
pub fn lookup_in(conn: &Connection, conv_key: &str, now: &str) -> Option<Stick> {
    let cutoff = cutoff_iso(now);
    conn.query_row(
        "SELECT channel_id, cache_read, cache_write, updated_at FROM proxy_affinity
         WHERE conv_key = ?1 AND updated_at >= ?2",
        params![conv_key, cutoff],
        |r| {
            Ok(Stick {
                channel_id: r.get(0)?,
                cache_read: r.get(1)?,
                cache_write: r.get(2)?,
                at: r.get(3)?,
            })
        },
    )
    .ok()
}

/// `now`（RFC3339）往前推一个有效期，得到过期界线。
fn cutoff_iso(now: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(now) {
        Ok(dt) => (dt - chrono::Duration::seconds(HOLD_FOR_SECS))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        // 解析不了就不淘汰（保守：宁可多留，不可误删）
        Err(_) => now.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderValue};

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

    fn now() -> String {
        chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    }

    #[test]
    fn session_header_wins() {
        let h = headers(&[("x-claude-code-session-id", "abc-123")]);
        let body = br#"{"messages":[{"role":"user","content":"hi"},{"role":"assistant","content":"yo"}]}"#;
        assert_eq!(
            conversation_id(&h, body).as_deref(),
            Some("hdr:x-claude-code-session-id:abc-123")
        );
    }

    #[test]
    fn empty_session_header_falls_through_to_hash() {
        let h = headers(&[("x-session-id", "   ")]);
        let body = br#"{"messages":[{"role":"user","content":"hi"},{"role":"assistant","content":"yo"}]}"#;
        let id = conversation_id(&h, body).unwrap();
        assert!(id.starts_with("hist:"), "got {id}");
    }

    #[test]
    fn first_turn_alone_has_no_identity() {
        // 只有一条 user 消息：两个对话可以以同样的话开头，无法区分
        let body = br#"{"messages":[{"role":"user","content":"hi"}]}"#;
        assert_eq!(conversation_id(&HeaderMap::new(), body), None);
    }

    #[test]
    fn opening_hash_is_stable_as_conversation_grows() {
        let turn1 = br#"{"messages":[
            {"role":"user","content":"hi"},
            {"role":"assistant","content":"yo"}
        ]}"#;
        // 同一对话的下一轮：前缀不变，后面多了新的轮次
        let turn2 = br#"{"messages":[
            {"role":"user","content":"hi"},
            {"role":"assistant","content":"yo"},
            {"role":"user","content":"more"},
            {"role":"assistant","content":"ok"}
        ]}"#;
        let a = conversation_id(&HeaderMap::new(), turn1).unwrap();
        let b = conversation_id(&HeaderMap::new(), turn2).unwrap();
        assert_eq!(a, b, "同一对话的标识应稳定");
    }

    #[test]
    fn different_openings_differ() {
        let a = conversation_id(
            &HeaderMap::new(),
            br#"{"messages":[{"role":"user","content":"hi"},{"role":"assistant","content":"yo"}]}"#,
        )
        .unwrap();
        let b = conversation_id(
            &HeaderMap::new(),
            br#"{"messages":[{"role":"user","content":"bye"},{"role":"assistant","content":"yo"}]}"#,
        )
        .unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn system_and_developer_messages_are_skipped() {
        let with_sys = br#"{"messages":[
            {"role":"system","content":"you are a bot"},
            {"role":"user","content":"hi"},
            {"role":"assistant","content":"yo"}
        ]}"#;
        let without = br#"{"messages":[
            {"role":"user","content":"hi"},
            {"role":"assistant","content":"yo"}
        ]}"#;
        assert_eq!(
            conversation_id(&HeaderMap::new(), with_sys),
            conversation_id(&HeaderMap::new(), without),
            "system 消息不应影响对话标识"
        );
    }

    #[test]
    fn cache_control_marks_do_not_change_identity() {
        let plain = br#"{"messages":[
            {"role":"user","content":"hi"},
            {"role":"assistant","content":"yo"}
        ]}"#;
        let marked = br#"{"messages":[
            {"role":"user","content":[{"type":"text","text":"hi","cache_control":{"type":"ephemeral"}}]},
            {"role":"assistant","content":"yo"}
        ]}"#;
        let a = conversation_id(&HeaderMap::new(), plain);
        let b = conversation_id(&HeaderMap::new(), marked);
        // 两种写法内容不同（字符串 vs 数组），不强求相等；
        // 但同一个对话加上 cache_control 后必须保持稳定
        let marked2 = br#"{"messages":[
            {"role":"user","content":[{"type":"text","text":"hi","cache_control":{"type":"ephemeral"}}]},
            {"role":"assistant","content":"yo"},
            {"role":"user","content":"more"}
        ]}"#;
        assert_eq!(b, conversation_id(&HeaderMap::new(), marked2));
        assert!(a.is_some());
    }

    #[test]
    fn gemini_contents_are_supported() {
        let body = br#"{"contents":[
            {"role":"user","parts":[{"text":"hi"}]},
            {"role":"model","parts":[{"text":"yo"}]}
        ]}"#;
        let id = conversation_id(&HeaderMap::new(), body).unwrap();
        assert!(id.starts_with("hist:"), "got {id}");
    }

    #[test]
    fn malformed_body_yields_none() {
        assert_eq!(conversation_id(&HeaderMap::new(), b"not json"), None);
        assert_eq!(conversation_id(&HeaderMap::new(), br#"{"model":"x"}"#), None);
    }

    #[test]
    fn overlong_header_is_ignored() {
        let long = "x".repeat(1000);
        let h = headers(&[("x-session-id", &long)]);
        let body = br#"{"messages":[{"role":"user","content":"hi"},{"role":"assistant","content":"yo"}]}"#;
        let id = conversation_id(&h, body).unwrap();
        assert!(id.starts_with("hist:"), "超长的头应被忽略, got {id}");
    }

    // ---------------- 存储 ----------------

    fn store() -> (Affinity, Arc<Mutex<Connection>>) {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();
        migrate(&conn).unwrap();
        let shared = Arc::new(Mutex::new(conn));
        (Affinity::new(Arc::clone(&shared)), shared)
    }

    #[test]
    fn remember_then_lookup() {
        let (a, _c) = store();
        let t = now();
        assert_eq!(a.lookup("k1", &t), None);
        a.remember("k1", 7, 100, 20, &t);
        let s = a.lookup("k1", &t).unwrap();
        assert_eq!(s.channel_id, 7);
        assert_eq!(s.cache_read, 100);
        assert_eq!(s.cache_write, 20);
    }

    #[test]
    fn remember_overwrites_previous_channel() {
        let (a, _c) = store();
        let t = now();
        a.remember("k1", 7, 0, 0, &t);
        a.remember("k1", 9, 0, 0, &t);
        assert_eq!(a.lookup("k1", &t).unwrap().channel_id, 9);
    }

    #[test]
    fn expired_stick_is_not_returned() {
        let (a, _c) = store();
        let old = "2026-01-01T00:00:00.000Z";
        let t = now();
        a.remember("k1", 7, 0, 0, old);
        assert_eq!(a.lookup("k1", &t), None, "超过有效期不应命中");
    }

    #[test]
    fn lookup_refreshes_within_window() {
        let (a, _c) = store();
        let t = chrono::Utc::now();
        let earlier = (t - chrono::Duration::seconds(HOLD_FOR_SECS - 60))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let now_s = t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        a.remember("k1", 7, 0, 0, &earlier);
        assert_eq!(
            a.lookup("k1", &now_s).map(|s| s.channel_id),
            Some(7),
            "有效期内应命中"
        );
    }

    #[test]
    fn forget_removes_stick() {
        let (a, _c) = store();
        let t = now();
        a.remember("k1", 7, 0, 0, &t);
        a.forget("k1");
        assert_eq!(a.lookup("k1", &t), None);
    }

    #[test]
    fn expired_rows_are_pruned_on_write() {
        let (a, c) = store();
        let old = "2026-01-01T00:00:00.000Z";
        let t = now();
        a.remember("stale", 1, 0, 0, old);
        a.remember("fresh", 2, 0, 0, &t);
        let n: i64 = c
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM proxy_affinity", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "过期记录应在写入时被清理");
    }

    #[test]
    fn conversations_are_independent() {
        let (a, _c) = store();
        let t = now();
        a.remember("k1", 7, 0, 0, &t);
        a.remember("k2", 9, 0, 0, &t);
        assert_eq!(a.lookup("k1", &t).unwrap().channel_id, 7);
        assert_eq!(a.lookup("k2", &t).unwrap().channel_id, 9);
    }

    #[test]
    fn unparsable_now_does_not_delete_everything() {
        let (a, c) = store();
        let t = now();
        a.remember("k1", 7, 0, 0, &t);
        // now 解析不了时 cutoff 回退为 now 本身，不应把记录全清掉
        a.remember("k2", 8, 0, 0, "not-a-date");
        let n: i64 = c
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM proxy_affinity", [], |r| r.get(0))
            .unwrap();
        assert!(n >= 1, "不应因时间解析失败而清空");
    }

    // ---------------- 判定：留不留 ----------------

    fn stick(read: i64, write: i64, age: i64) -> Stick {
        let at = (chrono::Utc::now() - chrono::Duration::seconds(age))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        Stick {
            channel_id: 7,
            cache_read: read,
            cache_write: write,
            at,
        }
    }

    #[test]
    fn nobody_answered_is_first() {
        assert_eq!(why(None, false, false, false, CACHE_COLD_SECS, &now()), Why::First);
    }

    #[test]
    fn within_a_turn_always_stays() {
        // 缓存再少、离开再久，轮内也不动：工具循环要跑在同一个渠道上
        let s = stick(0, 0, 3600);
        assert_eq!(
            why(Some(&s), true, false, true, CACHE_COLD_SECS, &now()),
            Why::Turn
        );
    }

    #[test]
    fn worth_keeping_and_warm_stays() {
        let s = stick(900, 200, 60);
        assert_eq!(
            why(Some(&s), true, false, false, CACHE_COLD_SECS, &now()),
            Why::Cache
        );
        assert!(Why::Cache.kept());
    }

    #[test]
    fn written_counts_with_read() {
        // 首轮没读到缓存、只写了进去：下一轮留在原地才读得到
        let s = stick(0, 2000, 30);
        assert_eq!(
            why(Some(&s), true, false, false, CACHE_COLD_SECS, &now()),
            Why::Cache
        );
    }

    #[test]
    fn too_little_cache_does_not_stay() {
        let s = stick(1000, 23, 10);
        assert_eq!(
            why(Some(&s), true, false, false, CACHE_COLD_SECS, &now()),
            Why::NoCache
        );
        assert!(!Why::NoCache.kept());
    }

    #[test]
    fn cold_cache_does_not_stay() {
        let s = stick(5000, 0, CACHE_COLD_SECS + 1);
        assert_eq!(
            why(Some(&s), true, false, false, CACHE_COLD_SECS, &now()),
            Why::Cold
        );
        // DeepSeek 把缓存留得久：同样的间隔对它还不算冷
        assert_eq!(
            why(Some(&s), true, false, false, DEEPSEEK_COLD_SECS, &now()),
            Why::Cache
        );
    }

    #[test]
    fn resting_or_gone_channel_does_not_hold_the_conversation() {
        let s = stick(5000, 0, 10);
        assert_eq!(
            why(Some(&s), true, true, true, CACHE_COLD_SECS, &now()),
            Why::Resting
        );
        assert_eq!(
            why(Some(&s), false, false, true, CACHE_COLD_SECS, &now()),
            Why::Gone
        );
        assert!(!Why::Resting.kept() && !Why::Gone.kept());
    }

    #[test]
    fn unparsable_time_does_not_stay() {
        let s = Stick {
            channel_id: 7,
            cache_read: 5000,
            cache_write: 0,
            at: "not-a-date".into(),
        };
        assert_eq!(
            why(Some(&s), true, false, false, CACHE_COLD_SECS, &now()),
            Why::Cold
        );
    }

    #[test]
    fn deepseek_keeps_its_cache_longer() {
        assert_eq!(cold_after("https://api.deepseek.com"), DEEPSEEK_COLD_SECS);
        assert_eq!(cold_after("https://API.DeepSeek.com/v1"), DEEPSEEK_COLD_SECS);
        assert_eq!(cold_after("https://api.anthropic.com"), CACHE_COLD_SECS);
        assert_eq!(cold_after("https://openrouter.ai/api/v1"), CACHE_COLD_SECS);
    }

    // ---------------- 轮内识别 ----------------

    #[test]
    fn identifies_tool_results_in_each_protocol() {
        let openai = br#"{"messages":[{"role":"user","content":"hi"},{"role":"assistant","tool_calls":[]},{"role":"tool","tool_call_id":"1","content":"42"}]}"#;
        assert!(identify(&HeaderMap::new(), openai).unwrap().within);

        let responses = br#"{"input":[{"role":"user","content":"hi"},{"type":"function_call_output","call_id":"1","output":"42"}]}"#;
        assert!(identify(&HeaderMap::new(), responses).unwrap().within);

        let anthropic = br#"{"messages":[{"role":"user","content":"hi"},{"role":"assistant","content":[{"type":"tool_use","id":"1"}]},{"role":"user","content":[{"type":"tool_result","tool_use_id":"1","content":"42"}]}]}"#;
        assert!(identify(&HeaderMap::new(), anthropic).unwrap().within);

        let gemini = br#"{"contents":[{"role":"user","parts":[{"text":"hi"}]},{"role":"model","parts":[{"functionCall":{}}]},{"role":"user","parts":[{"functionResponse":{}}]}]}"#;
        assert!(identify(&HeaderMap::new(), gemini).unwrap().within);
    }

    #[test]
    fn a_new_user_turn_is_not_within() {
        let body = br#"{"messages":[
            {"role":"user","content":"hi"},
            {"role":"assistant","content":[],"tool_calls":[]},
            {"role":"tool","tool_call_id":"1","content":"42"},
            {"role":"user","content":"next question"}
        ]}"#;
        let c = identify(&HeaderMap::new(), body).unwrap();
        assert!(!c.within, "用户又说话了，是新的一轮");
        assert!(c.key.starts_with("hist:"));
    }

    #[test]
    fn header_conversation_also_reports_whether_it_is_within_a_turn() {
        let h = headers(&[("x-session-id", "s-1")]);
        let body = br#"{"messages":[{"role":"user","content":"hi"},{"role":"assistant","content":"yo"},{"role":"tool","tool_call_id":"1","content":"42"}]}"#;
        let c = identify(&h, body).unwrap();
        assert_eq!(c.key, "hdr:x-session-id:s-1");
        assert!(c.within);
    }

    #[test]
    fn lookup_in_reads_what_lookup_wrote() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();
        let t = now();
        assert_eq!(lookup_in(&conn, "k1", &t), None);
        let shared = Arc::new(Mutex::new(conn));
        Affinity::new(Arc::clone(&shared)).remember("k1", 7, 300, 40, &t);
        let s = lookup_in(&shared.lock().unwrap(), "k1", &t).unwrap();
        assert_eq!(s.channel_id, 7);
        assert_eq!(s.cache_read, 300);
        assert_eq!(s.cache_write, 40);
        assert_eq!(s.at, t);
    }
}
