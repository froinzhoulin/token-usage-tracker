//! Qoder / Trae / Cursor 本机用量自动检测器。
//!
//! 统一封装三款 AI 编码 IDE/客户端的只读自动检测:
//! - **Qoder / Qoder CN** (`source = "qoder"`):
//!   读取 `%APPDATA%\com.qodercn.app.stable\main.sqlite` / `com.qoder.app.stable\main.sqlite`
//!   中的 `chat_session_messages` 与 `chat_session_context_usage`, 并兼容 `~/.qoder-cn` / `~/.qoder`
//!   下的 `projects/**/*.jsonl`、`sessions/**/*.jsonl`;
//! - **Trae / Trae CN** (`source = "trae"`):
//!   读取 `%APPDATA%\Trae\User\globalStorage\state.vscdb` / `Trae CN\User\globalStorage\state.vscdb`
//!   (及 `workspaceStorage/*/state.vscdb`) 与 `~/.trae/{sessions,projects}/*.jsonl`;
//! - **Cursor** (`source = "cursor"`):
//!   读取 `%APPDATA%\Cursor\User\globalStorage\state.vscdb` 的 `cursorDiskKV` (`bubbleId:%` 条目中的
//!   `tokenCount.inputTokens` / `outputTokens` 与 `modelInfo.modelName`), 并兼容 `~/.cursor/projects/**/*.jsonl`。
//!
//! 全部数据库均以只读方式打开, 文件指纹未变化时跳过查询, 按 `request_id` 幂等去重。

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::Connection;
use serde_json::Value;

use crate::domain::records::NewRecord;
use crate::doubao_watcher::estimate_text_tokens;
use crate::watcher_support::{
    empty_to_none, has_table, ms_to_rfc3339, now_iso, open_readonly, stamp, FileStamp,
};

pub const DEFAULT_POLL_MS: u64 = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdeKind {
    Qoder,
    Trae,
    Cursor,
}

impl IdeKind {
    pub fn source(self) -> &'static str {
        match self {
            IdeKind::Qoder => "qoder",
            IdeKind::Trae => "trae",
            IdeKind::Cursor => "cursor",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            IdeKind::Qoder => "Qoder",
            IdeKind::Trae => "Trae",
            IdeKind::Cursor => "Cursor",
        }
    }
}

#[derive(Clone, serde::Serialize)]
pub struct WatcherInfo {
    pub home: String,
    pub db_path: String,
    pub started: bool,
    pub error: Option<String>,
}

fn push_unique(out: &mut Vec<PathBuf>, p: PathBuf) {
    if !out.contains(&p) {
        out.push(p);
    }
}

fn candidate_db_paths(kind: IdeKind) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let env_keys: &[&str] = match kind {
        IdeKind::Qoder => &["QODER_HOME", "QODER_DATA"],
        IdeKind::Trae => &["TRAE_HOME", "TRAE_DATA"],
        IdeKind::Cursor => &["CURSOR_HOME", "CURSOR_DATA"],
    };
    for key in env_keys {
        if let Ok(v) = std::env::var(key) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if p.is_file() {
                    push_unique(&mut out, p);
                } else {
                    match kind {
                        IdeKind::Qoder => {
                            push_unique(&mut out, p.join("main.sqlite"));
                            push_unique(&mut out, p.join("local.db"));
                        }
                        IdeKind::Trae | IdeKind::Cursor => {
                            push_unique(&mut out, p.join("User").join("globalStorage").join("state.vscdb"));
                            push_unique(&mut out, p.join("state.vscdb"));
                        }
                    }
                }
            }
        }
    }

    #[cfg(windows)]
    if let Ok(appdata) = std::env::var("APPDATA") {
        let base = PathBuf::from(appdata);
        match kind {
            IdeKind::Qoder => {
                push_unique(&mut out, base.join("com.qodercn.app.stable").join("main.sqlite"));
                push_unique(&mut out, base.join("com.qoder.app.stable").join("main.sqlite"));
                push_unique(&mut out, base.join("Qoder CN").join("main.sqlite"));
                push_unique(&mut out, base.join("Qoder").join("main.sqlite"));
                push_unique(&mut out, base.join("Qoder").join("User").join("globalStorage").join("local.db"));
                push_unique(&mut out, base.join("Qoder CN").join("User").join("globalStorage").join("local.db"));
                push_unique(&mut out, base.join("Qoder").join("local.db"));
                push_unique(&mut out, base.join("Qoder CN").join("local.db"));
            }
            IdeKind::Trae => {
                for app_dir in [base.join("Trae CN"), base.join("Trae")] {
                    push_unique(&mut out, app_dir.join("User").join("globalStorage").join("state.vscdb"));
                    collect_workspace_vscdbs(&app_dir.join("User").join("workspaceStorage"), &mut out);
                }
            }
            IdeKind::Cursor => {
                push_unique(&mut out, base.join("Cursor").join("User").join("globalStorage").join("state.vscdb"));
            }
        }
    }

    #[cfg(target_os = "macos")]
    if let Some(home) = dirs::home_dir() {
        let app_sup = home.join("Library").join("Application Support");
        match kind {
            IdeKind::Qoder => {
                push_unique(&mut out, app_sup.join("com.qodercn.app.stable").join("main.sqlite"));
                push_unique(&mut out, app_sup.join("com.qoder.app.stable").join("main.sqlite"));
                push_unique(&mut out, app_sup.join("Qoder").join("local.db"));
            }
            IdeKind::Trae => {
                for app_dir in [app_sup.join("Trae CN"), app_sup.join("Trae")] {
                    push_unique(&mut out, app_dir.join("User").join("globalStorage").join("state.vscdb"));
                    collect_workspace_vscdbs(&app_dir.join("User").join("workspaceStorage"), &mut out);
                }
            }
            IdeKind::Cursor => {
                push_unique(&mut out, app_sup.join("Cursor").join("User").join("globalStorage").join("state.vscdb"));
            }
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(home) = dirs::home_dir() {
        let cfg = home.join(".config");
        match kind {
            IdeKind::Qoder => {
                push_unique(&mut out, cfg.join("com.qodercn.app.stable").join("main.sqlite"));
                push_unique(&mut out, cfg.join("com.qoder.app.stable").join("main.sqlite"));
                push_unique(&mut out, cfg.join("Qoder").join("local.db"));
            }
            IdeKind::Trae => {
                let app_dir = cfg.join("Trae");
                push_unique(&mut out, app_dir.join("User").join("globalStorage").join("state.vscdb"));
                collect_workspace_vscdbs(&app_dir.join("User").join("workspaceStorage"), &mut out);
            }
            IdeKind::Cursor => {
                push_unique(&mut out, cfg.join("Cursor").join("User").join("globalStorage").join("state.vscdb"));
            }
        }
    }

    out
}

fn collect_workspace_vscdbs(ws_root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(ws_root) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path().join("state.vscdb");
        if p.is_file() {
            push_unique(out, p);
        }
    }
}

fn candidate_jsonl_roots(kind: IdeKind) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(home) = dirs::home_dir() else {
        return out;
    };
    let bases: &[&str] = match kind {
        IdeKind::Qoder => &[".qoder-cn", ".qoder"],
        IdeKind::Trae => &[".trae", ".trae-cn"],
        IdeKind::Cursor => &[".cursor"],
    };
    for b in bases {
        let root = home.join(b);
        for sub in ["projects", "sessions", "usage"] {
            let p = root.join(sub);
            if p.is_dir() {
                push_unique(&mut out, p);
            }
        }
    }
    out
}

fn collect_jsonl_files(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = roots.iter().cloned().map(|p| (p, 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        if depth > 4 {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push((p, depth + 1));
            } else if p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("jsonl"))
            {
                files.push(p);
            }
        }
    }
    files.sort();
    files
}

pub fn info(kind: IdeKind, started: bool, start_error: Option<&str>) -> WatcherInfo {
    let dbs = candidate_db_paths(kind);
    let existing_db = dbs.iter().find(|p| p.is_file());
    let jsonl_roots = candidate_jsonl_roots(kind);
    let home = existing_db
        .and_then(|p| p.parent())
        .or_else(|| jsonl_roots.first().map(|p| p.as_path()))
        .or_else(|| dbs.first().and_then(|p| p.parent()))
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let db_path = existing_db
        .map(|p| p.display().to_string())
        .unwrap_or_default();

    if let Some(e) = start_error {
        return WatcherInfo {
            home,
            db_path,
            started: false,
            error: Some(e.to_string()),
        };
    }

    if existing_db.is_none() && jsonl_roots.is_empty() {
        return WatcherInfo {
            home,
            db_path,
            started: false,
            error: Some(format!("未检测到本机 {} 数据目录", kind.display_name())),
        };
    }

    WatcherInfo {
        home,
        db_path,
        started,
        error: None,
    }
}

fn json_i64(v: Option<&Value>) -> Option<i64> {
    v.and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
        .filter(|n| *n >= 0)
}

fn json_str(v: Option<&Value>) -> Option<String> {
    v.and_then(|x| x.as_str()).and_then(empty_to_none)
}

fn infer_provider(model: Option<&str>) -> Option<String> {
    let m = model?.to_ascii_lowercase();
    if m.starts_with("claude") {
        Some("anthropic".into())
    } else if m.starts_with("gpt-") || m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4") {
        Some("openai".into())
    } else if m.starts_with("gemini") {
        Some("google".into())
    } else if m.starts_with("deepseek") {
        Some("deepseek".into())
    } else if m.starts_with("doubao") || m.starts_with("ep-") {
        Some("doubao".into())
    } else if m.starts_with("qwen") {
        Some("qwen".into())
    } else if m.starts_with("glm") {
        Some("zhipu".into())
    } else if m.starts_with("kimi") || m.starts_with("moonshot") {
        Some("kimi".into())
    } else {
        None
    }
}

/// 从通用 JSON 对象中提取 (prompt, completion, cached) token 计数。
fn extract_usage_tuple(v: &Value) -> Option<(i64, i64, Option<i64>)> {
    let u = v
        .get("usage")
        .or_else(|| v.get("tokenUsage"))
        .or_else(|| v.get("token_usage"))
        .or_else(|| v.get("tokenCount"))
        .or_else(|| v.get("tokens"))
        .unwrap_or(v);
    if !u.is_object() {
        return None;
    }
    let prompt = json_i64(u.get("prompt_tokens"))
        .or_else(|| json_i64(u.get("input_tokens")))
        .or_else(|| json_i64(u.get("inputTokens")))
        .or_else(|| json_i64(u.get("promptTokens")))
        .or_else(|| json_i64(u.get("input")))
        .unwrap_or(0);
    let completion = json_i64(u.get("completion_tokens"))
        .or_else(|| json_i64(u.get("output_tokens")))
        .or_else(|| json_i64(u.get("outputTokens")))
        .or_else(|| json_i64(u.get("completionTokens")))
        .or_else(|| json_i64(u.get("output")))
        .unwrap_or(0);
    let cached = json_i64(u.get("cached_tokens"))
        .or_else(|| json_i64(u.get("cache_read_input_tokens")))
        .or_else(|| json_i64(u.get("cacheReadInputTokens")))
        .or_else(|| json_i64(u.get("prompt_cache_hit_tokens")))
        .or_else(|| {
            u.get("prompt_tokens_details")
                .and_then(|d| json_i64(d.get("cached_tokens")))
        })
        .or_else(|| {
            u.get("input_tokens_details")
                .and_then(|d| json_i64(d.get("cached_tokens")))
        });
    if prompt <= 0 && completion <= 0 {
        return None;
    }
    Some((prompt, completion, cached))
}

fn extract_timestamp(v: &Value, fallback_ms: Option<i64>) -> String {
    if let Some(s) = json_str(v.get("recorded_at"))
        .or_else(|| json_str(v.get("created_at")))
        .or_else(|| json_str(v.get("createdAt")))
        .or_else(|| json_str(v.get("timestamp")))
    {
        return s;
    }
    let ms = json_i64(v.get("created_at"))
        .or_else(|| json_i64(v.get("createdAt")))
        .or_else(|| json_i64(v.get("timestamp")))
        .or(fallback_ms)
        .map(|t| if t > 1_000_000_000_000 { t } else { t * 1000 });
    ms.and_then(ms_to_rfc3339).unwrap_or_else(now_iso)
}

/// 扫描 Qoder `main.sqlite` (`chat_session_messages` + `chat_session_context_usage`)。
fn scan_qoder_db(conn: &Connection, db_path: &Path) -> usize {
    let Ok(ro) = open_readonly(db_path) else {
        return 0;
    };
    let mut batch = Vec::new();

    if has_table(&ro, "chat_session_messages") {
        let sql = if has_table(&ro, "chat_sessions") {
            "SELECT m.session_id, m.message_id, m.payload_json, m.created_at, s.model, s.cwd
             FROM chat_session_messages m
             LEFT JOIN chat_sessions s ON s.session_id = m.session_id
             WHERE m.status = 'completed' OR m.status IS NULL"
        } else {
            "SELECT session_id, message_id, payload_json, created_at, NULL, NULL
             FROM chat_session_messages"
        };
        if let Ok(mut stmt) = ro.prepare(sql) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (sess_id, msg_id, payload, created_at, sess_model, cwd) = row;
                    let Ok(v) = serde_json::from_str::<Value>(&payload) else {
                        continue;
                    };
                    let Some((prompt, completion, cached)) = extract_usage_tuple(&v) else {
                        continue;
                    };
                    let model = json_str(v.get("model"))
                        .or_else(|| json_str(v.get("modelId")))
                        .or_else(|| sess_model.as_deref().and_then(empty_to_none));
                    let recorded_at = extract_timestamp(&v, created_at);
                    batch.push(NewRecord {
                        recorded_at,
                        source: IdeKind::Qoder.source().into(),
                        provider_code: infer_provider(model.as_deref()),
                        model_name: model,
                        session_id: Some(sess_id.clone()),
                        request_id: Some(format!("qoder|msg|{sess_id}|{msg_id}")),
                        prompt_tokens: Some(prompt),
                        completion_tokens: Some(completion),
                        cached_tokens: cached,
                        cost_usd: None,
                        cost_source: None,
                        project: cwd.as_deref().and_then(empty_to_none),
                        tags: None,
                        note: None,
                    });
                }
            }
        }
    }

    // Qoder IDE local.db: chat_message 表的 token_info JSON 列
    if has_table(&ro, "chat_message") {
        let sql = "SELECT id, session_id, token_info, model, created_at FROM chat_message WHERE token_info IS NOT NULL";
        if let Ok(mut stmt) = ro.prepare(sql) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                ))
            }) {
                for (msg_id, sess_id, token_info, model_col, created_at) in rows.flatten() {
                    let Ok(v) = serde_json::from_str::<Value>(&token_info) else {
                        continue;
                    };
                    let Some((prompt, completion, cached)) = extract_usage_tuple(&v) else {
                        continue;
                    };
                    let model = model_col
                        .as_deref()
                        .and_then(empty_to_none)
                        .or_else(|| json_str(v.get("model")));
                    batch.push(NewRecord {
                        recorded_at: extract_timestamp(&v, created_at),
                        source: IdeKind::Qoder.source().into(),
                        provider_code: infer_provider(model.as_deref()),
                        model_name: model,
                        session_id: sess_id.as_deref().and_then(empty_to_none),
                        request_id: Some(format!("qoder|cm|{msg_id}")),
                        prompt_tokens: Some(prompt),
                        completion_tokens: Some(completion),
                        cached_tokens: cached,
                        cost_usd: None,
                        cost_source: None,
                        project: None,
                        tags: None,
                        note: None,
                    });
                }
            }
        }
    }

    // 兜底: 若消息表无用量, 检查 chat_session_context_usage 快照
    if batch.is_empty() && has_table(&ro, "chat_session_context_usage") {
        let sql = "SELECT session_id, snapshot_json, updated_at FROM chat_session_context_usage";
        if let Ok(mut stmt) = ro.prepare(sql) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            }) {
                for (sess_id, snap, updated_at) in rows.flatten() {
                    let Ok(v) = serde_json::from_str::<Value>(&snap) else {
                        continue;
                    };
                    let Some((prompt, completion, cached)) = extract_usage_tuple(&v) else {
                        continue;
                    };
                    let model = json_str(v.get("model")).or_else(|| json_str(v.get("modelId")));
                    let recorded_at = extract_timestamp(&v, updated_at);
                    batch.push(NewRecord {
                        recorded_at,
                        source: IdeKind::Qoder.source().into(),
                        provider_code: infer_provider(model.as_deref()),
                        model_name: model,
                        session_id: Some(sess_id.clone()),
                        request_id: Some(format!(
                            "qoder|ctx|{sess_id}|{}",
                            updated_at.unwrap_or(0)
                        )),
                        prompt_tokens: Some(prompt),
                        completion_tokens: Some(completion),
                        cached_tokens: cached,
                        cost_usd: None,
                        cost_source: None,
                        project: None,
                        tags: None,
                        note: Some("Qoder 会话上下文用量快照".into()),
                    });
                }
            }
        }
    }

    insert_batch(conn, &batch)
}

/// 扫描 Cursor `state.vscdb` (`cursorDiskKV` 中的 `bubbleId:%`)。
fn scan_cursor_db(conn: &Connection, db_path: &Path) -> usize {
    let Ok(ro) = open_readonly(db_path) else {
        return 0;
    };
    if !has_table(&ro, "cursorDiskKV") {
        return 0;
    }
    let Ok(mut stmt) = ro.prepare(
        "SELECT key, value FROM cursorDiskKV
         WHERE (key LIKE 'bubbleId:%' OR key LIKE 'bubble:%') AND value IS NOT NULL",
    ) else {
        return 0;
    };
    let mut batch = Vec::new();
    if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
        for (key, raw) in rows.flatten() {
            let Ok(v) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            // Cursor bubble type: 1 = user, 2 = assistant
            if let Some(t) = json_i64(v.get("type")) {
                if t != 2 {
                    continue;
                }
            }
            let Some((prompt, completion, cached)) = extract_usage_tuple(&v) else {
                continue;
            };
            let parts: Vec<&str> = key.split(':').collect();
            let session_id = parts.get(1).map(|s| (*s).to_string());
            let model = v
                .get("modelInfo")
                .and_then(|m| json_str(m.get("modelName")))
                .or_else(|| json_str(v.get("model")))
                .or_else(|| json_str(v.get("modelName")));
            let recorded_at = extract_timestamp(&v, None);
            batch.push(NewRecord {
                recorded_at,
                source: IdeKind::Cursor.source().into(),
                provider_code: infer_provider(model.as_deref()),
                model_name: model,
                session_id,
                request_id: Some(format!("cursor|{key}")),
                prompt_tokens: Some(prompt),
                completion_tokens: Some(completion),
                cached_tokens: cached,
                cost_usd: None,
                cost_source: None,
                project: None,
                tags: None,
                note: None,
            });
        }
    }
    insert_batch(conn, &batch)
}

/// 扫描 Trae `state.vscdb` (`ItemTable` / `cursorDiskKV` 中含 token 用量的会话条目)。
fn scan_trae_db(conn: &Connection, db_path: &Path) -> usize {
    let Ok(ro) = open_readonly(db_path) else {
        return 0;
    };
    let mut batch = Vec::new();
    for table in ["cursorDiskKV", "ItemTable"] {
        if !has_table(&ro, table) {
            continue;
        }
        let sql = format!(
            "SELECT key, value FROM {table}
             WHERE value IS NOT NULL
               AND (value LIKE '%prompt_tokens%' OR value LIKE '%input_tokens%'
                    OR value LIKE '%inputTokens%' OR value LIKE '%tokenUsage%')"
        );
        let Ok(mut stmt) = ro.prepare(&sql) else {
            continue;
        };
        if let Ok(rows) =
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        {
            for (key, raw) in rows.flatten() {
                let Ok(v) = serde_json::from_str::<Value>(&raw) else {
                    continue;
                };
                collect_trae_records(&v, &key, &mut batch);
            }
        };
    }
    insert_batch(conn, &batch)
}

fn collect_trae_records(v: &Value, key: &str, out: &mut Vec<NewRecord>) {
    if let Some((prompt, completion, cached)) = extract_usage_tuple(v) {
        let model = json_str(v.get("model"))
            .or_else(|| json_str(v.get("modelName")))
            .or_else(|| json_str(v.get("model_id")));
        let msg_id = json_str(v.get("id"))
            .or_else(|| json_str(v.get("messageId")))
            .unwrap_or_else(|| key.to_string());
        let sess_id = json_str(v.get("sessionId")).or_else(|| json_str(v.get("session_id")));
        out.push(NewRecord {
            recorded_at: extract_timestamp(v, None),
            source: IdeKind::Trae.source().into(),
            provider_code: infer_provider(model.as_deref()),
            model_name: model,
            session_id: sess_id,
            request_id: Some(format!("trae|{msg_id}")),
            prompt_tokens: Some(prompt),
            completion_tokens: Some(completion),
            cached_tokens: cached,
            cost_usd: None,
            cost_source: None,
            project: json_str(v.get("cwd")).or_else(|| json_str(v.get("project"))),
            tags: None,
            note: None,
        });
        return;
    }
    // 若外层是会话数组/对象(如 messages / turns / list), 向下扫描一层
    for arr_key in ["messages", "turns", "items", "records"] {
        if let Some(arr) = v.get(arr_key).and_then(|x| x.as_array()) {
            for (idx, item) in arr.iter().enumerate() {
                if let Some((prompt, completion, cached)) = extract_usage_tuple(item) {
                    let model = json_str(item.get("model"))
                        .or_else(|| json_str(item.get("modelName")))
                        .or_else(|| json_str(v.get("model")));
                    let item_id = json_str(item.get("id"))
                        .or_else(|| json_str(item.get("messageId")))
                        .unwrap_or_else(|| format!("{key}#{idx}"));
                    out.push(NewRecord {
                        recorded_at: extract_timestamp(item, None),
                        source: IdeKind::Trae.source().into(),
                        provider_code: infer_provider(model.as_deref()),
                        model_name: model,
                        session_id: json_str(v.get("sessionId"))
                            .or_else(|| json_str(v.get("id"))),
                        request_id: Some(format!("trae|{item_id}")),
                        prompt_tokens: Some(prompt),
                        completion_tokens: Some(completion),
                        cached_tokens: cached,
                        cost_usd: None,
                        cost_source: None,
                        project: json_str(v.get("cwd")).or_else(|| json_str(v.get("project"))),
                        tags: None,
                        note: None,
                    });
                }
            }
        }
    }
}

#[derive(Debug, Default)]
struct QoderJsonlCursor {
    offset: u64,
    line_count: usize,
    pending_prompt_tokens: i64,
    pending_assistant_tokens: HashMap<String, i64>,
}

fn estimate_value_tokens(v: &Value) -> i64 {
    match v {
        Value::Null | Value::Bool(_) | Value::Number(_) => 0,
        Value::String(s) => estimate_text_tokens(s),
        Value::Array(arr) => arr.iter().map(estimate_value_tokens).sum(),
        Value::Object(map) => {
            let mut sum = 0i64;
            for (k, val) in map {
                if matches!(
                    k.as_str(),
                    "content" | "text" | "thinking" | "input" | "output" | "arguments" | "result"
                ) {
                    sum += estimate_value_tokens(val);
                }
            }
            sum
        }
    }
}

/// 扫描 Qoder / Qoder CN 的 Claude-Code 风格会话 JSONL (`~/.qoder-cn/projects/**/*.jsonl`)。
/// - 当 `message.usage` 中官方 token 数非 0 时, 直接采用官方精确计数;
/// - 当 Qoder `auto` 模式将 `input_tokens`/`output_tokens` 置 0 但记录了 `credits`/`context_usage_ratio` 时,
///   按增量正文估算输入/输出 token 并在备注标注 `credits` 与上下文占比。
fn scan_qoder_jsonl_file(
    conn: &Connection,
    path: &Path,
    cur: &mut QoderJsonlCursor,
) -> usize {
    let Ok(meta) = std::fs::metadata(path) else {
        return 0;
    };
    if meta.len() < cur.offset {
        cur.offset = 0;
        cur.line_count = 0;
        cur.pending_prompt_tokens = 0;
        cur.pending_assistant_tokens.clear();
    }
    if meta.len() == cur.offset {
        return 0;
    }
    let Ok(mut file) = File::open(path) else {
        return 0;
    };
    if file.seek(SeekFrom::Start(cur.offset)).is_err() {
        return 0;
    }

    let file_tag = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("qoder")
        .to_string();
    let mut reader = BufReader::new(file);
    let mut buf = String::new();
    let mut batch = Vec::new();

    loop {
        buf.clear();
        match reader.read_line(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if !buf.ends_with('\n') {
                    break;
                }
                cur.offset += n as u64;
                cur.line_count += 1;
                let Ok(v) = serde_json::from_str::<Value>(buf.trim()) else {
                    continue;
                };
                let typ = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
                if typ == "user" {
                    let msg = v.get("message").unwrap_or(&v);
                    cur.pending_prompt_tokens += estimate_value_tokens(msg);
                    continue;
                }
                if typ != "assistant" {
                    continue;
                }
                let msg = v.get("message").unwrap_or(&v);
                let msg_id = json_str(msg.get("id"))
                    .or_else(|| json_str(v.get("uuid")))
                    .unwrap_or_else(|| format!("{file_tag}|{}", cur.line_count));
                let est_out = estimate_value_tokens(msg);
                *cur.pending_assistant_tokens.entry(msg_id.clone()).or_insert(0) += est_out;

                let Some(usage) = msg.get("usage").or_else(|| v.get("usage")) else {
                    continue;
                };
                if !usage.is_object() {
                    continue;
                }
                let input = json_i64(usage.get("input_tokens")).unwrap_or(0);
                let cache_create = json_i64(usage.get("cache_creation_input_tokens")).unwrap_or(0);
                let cache_read = json_i64(usage.get("cache_read_input_tokens")).unwrap_or(0);
                let output = json_i64(usage.get("output_tokens")).unwrap_or(0);

                let (prompt, completion, cached, note) = if input > 0 || cache_create > 0 || cache_read > 0 || output > 0 {
                    cur.pending_prompt_tokens = 0;
                    cur.pending_assistant_tokens.remove(&msg_id);
                    (
                        input + cache_create + cache_read,
                        output,
                        if cache_read > 0 { Some(cache_read) } else { None },
                        None,
                    )
                } else {
                    // Qoder auto 模式官方 token 置 0, 用正文估算并记录 credits / context_usage_ratio
                    let est_p = cur.pending_prompt_tokens;
                    cur.pending_prompt_tokens = 0;
                    let est_c = cur.pending_assistant_tokens.remove(&msg_id).unwrap_or(0);
                    let credits = usage.get("credits").and_then(|x| x.as_f64());
                    let ratio = usage.get("context_usage_ratio").and_then(|x| x.as_f64());
                    if est_p <= 0 && est_c <= 0 && credits.is_none() {
                        continue;
                    }
                    let mut parts = vec!["Qoder auto 模式正文估算".to_string()];
                    if let Some(cr) = credits {
                        parts.push(format!("credits={cr:.2}"));
                    }
                    if let Some(rt) = ratio {
                        parts.push(format!("ctx={:.1}%", rt * 100.0));
                    }
                    (est_p.max(0), est_c.max(1), None, Some(parts.join(" · ")))
                };

                let model = json_str(msg.get("model"))
                    .or_else(|| json_str(v.get("model")))
                    .map(|m| if m.eq_ignore_ascii_case("auto") { "qoder-auto".to_string() } else { m });
                let req_id = json_str(usage.get("request_id"))
                    .map(|r| format!("qoder|req|{r}"))
                    .unwrap_or_else(|| format!("qoder|msg|{msg_id}"));

                batch.push(NewRecord {
                    recorded_at: extract_timestamp(&v, None),
                    source: IdeKind::Qoder.source().into(),
                    provider_code: infer_provider(model.as_deref()).or_else(|| Some("qoder".into())),
                    model_name: model,
                    session_id: json_str(v.get("sessionId")).or_else(|| json_str(v.get("session_id"))),
                    request_id: Some(req_id),
                    prompt_tokens: Some(prompt),
                    completion_tokens: Some(completion),
                    cached_tokens: cached,
                    cost_usd: None,
                    cost_source: None,
                    project: json_str(v.get("cwd")).or_else(|| json_str(v.get("project"))),
                    tags: None,
                    note,
                });
            }
            Err(_) => break,
        }
    }

    insert_batch(conn, &batch)
}

fn scan_jsonl_file(
    conn: &Connection,
    kind: IdeKind,
    path: &Path,
    offset: &mut u64,
    line_count: &mut usize,
) -> usize {
    let Ok(meta) = std::fs::metadata(path) else {
        return 0;
    };
    if meta.len() < *offset {
        *offset = 0;
        *line_count = 0;
    }
    if meta.len() == *offset {
        return 0;
    }
    let Ok(mut file) = File::open(path) else {
        return 0;
    };
    if file.seek(SeekFrom::Start(*offset)).is_err() {
        return 0;
    }
    let file_tag = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(kind.source())
        .to_string();
    let mut reader = BufReader::new(file);
    let mut buf = String::new();
    let mut batch = Vec::new();
    loop {
        buf.clear();
        match reader.read_line(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if !buf.ends_with('\n') {
                    break;
                }
                *offset += n as u64;
                *line_count += 1;
                let Ok(v) = serde_json::from_str::<Value>(buf.trim()) else {
                    continue;
                };
                let target = v.get("message").unwrap_or(&v);
                let Some((prompt, completion, cached)) = extract_usage_tuple(target) else {
                    continue;
                };
                let model = json_str(target.get("model")).or_else(|| json_str(v.get("model")));
                let id = json_str(target.get("id"))
                    .or_else(|| json_str(v.get("request_id")))
                    .or_else(|| json_str(v.get("id")))
                    .unwrap_or_else(|| format!("{file_tag}|{}", *line_count));
                batch.push(NewRecord {
                    recorded_at: extract_timestamp(&v, None),
                    source: kind.source().into(),
                    provider_code: infer_provider(model.as_deref()),
                    model_name: model,
                    session_id: json_str(v.get("sessionId")).or_else(|| json_str(v.get("session_id"))),
                    request_id: Some(format!("{}|{id}", kind.source())),
                    prompt_tokens: Some(prompt),
                    completion_tokens: Some(completion),
                    cached_tokens: cached,
                    cost_usd: None,
                    cost_source: None,
                    project: json_str(v.get("cwd")).or_else(|| json_str(v.get("project"))),
                    tags: None,
                    note: None,
                });
            }
            Err(_) => break,
        }
    }
    insert_batch(conn, &batch)
}

fn insert_batch(conn: &Connection, batch: &[NewRecord]) -> usize {
    if batch.is_empty() {
        return 0;
    }
    let use_tx = batch.len() > 1;
    if use_tx {
        let _ = conn.execute_batch("BEGIN IMMEDIATE");
    }
    let mut added = 0usize;
    for rec in batch {
        if let Ok(Some(_)) = crate::domain::records::insert(conn, rec, None) {
            added += 1;
        }
    }
    if use_tx {
        let _ = conn.execute_batch("COMMIT");
    }
    added
}

fn scan_once(
    conn: &Connection,
    kind: IdeKind,
    db_stamps: &mut HashMap<PathBuf, FileStamp>,
    jsonl_offsets: &mut HashMap<PathBuf, (u64, usize)>,
    qoder_cursors: &mut HashMap<PathBuf, QoderJsonlCursor>,
) -> usize {
    let mut added = 0usize;
    for db in candidate_db_paths(kind) {
        if !db.is_file() {
            continue;
        }
        let st = stamp(&db);
        if db_stamps.get(&db) == Some(&st) {
            continue;
        }
        let n = match kind {
            IdeKind::Qoder => scan_qoder_db(conn, &db),
            IdeKind::Trae => scan_trae_db(conn, &db),
            IdeKind::Cursor => scan_cursor_db(conn, &db),
        };
        db_stamps.insert(db, st);
        added += n;
    }

    let roots = candidate_jsonl_roots(kind);
    for path in collect_jsonl_files(&roots) {
        if kind == IdeKind::Qoder {
            let cur = qoder_cursors.entry(path.clone()).or_default();
            added += scan_qoder_jsonl_file(conn, &path, cur);
        } else {
            let (off, lines) = jsonl_offsets.entry(path.clone()).or_insert((0, 0));
            added += scan_jsonl_file(conn, kind, &path, off, lines);
        }
    }
    added
}

pub fn start_watcher(
    kind: IdeKind,
    conn: Arc<Mutex<Connection>>,
    poll_ms: u64,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name(format!("{}-watcher", kind.source()))
        .spawn(move || {
            let mut db_stamps: HashMap<PathBuf, FileStamp> = HashMap::new();
            let mut jsonl_offsets: HashMap<PathBuf, (u64, usize)> = HashMap::new();
            let mut qoder_cursors: HashMap<PathBuf, QoderJsonlCursor> = HashMap::new();
            while !stop.load(Ordering::Relaxed) {
                if let Ok(guard) = conn.lock() {
                    let _ = scan_once(
                        &guard,
                        kind,
                        &mut db_stamps,
                        &mut jsonl_offsets,
                        &mut qoder_cursors,
                    );
                }
                let mut waited = 0u64;
                while waited < poll_ms {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                    waited += 200;
                }
            }
        })
        .map_err(|e| format!("{} 检测线程启动失败: {e}", kind.display_name()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();
        conn
    }

    #[test]
    fn scans_cursor_bubble_kv() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("state.vscdb");
        let src = Connection::open(&db_path).unwrap();
        src.execute_batch(
            "CREATE TABLE cursorDiskKV (key TEXT PRIMARY KEY, value TEXT);
             INSERT INTO cursorDiskKV VALUES (
               'bubbleId:comp1:b1',
               '{\"type\":2,\"tokenCount\":{\"inputTokens\":1200,\"outputTokens\":340},\"modelInfo\":{\"modelName\":\"claude-sonnet-5\"},\"createdAt\":1796210000000}'
             );
             INSERT INTO cursorDiskKV VALUES (
               'bubbleId:comp1:u1',
               '{\"type\":1,\"tokenCount\":{\"inputTokens\":50,\"outputTokens\":0}}'
             );",
        )
        .unwrap();
        drop(src);

        let conn = test_db();
        assert_eq!(scan_cursor_db(&conn, &db_path), 1);
        assert_eq!(scan_cursor_db(&conn, &db_path), 0);
        let (prov, model, p, c): (String, String, i64, i64) = conn
            .query_row(
                "SELECT provider_code, model_name, prompt_tokens, completion_tokens FROM usage_record WHERE source='cursor'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((prov.as_str(), model.as_str(), p, c), ("anthropic", "claude-sonnet-5", 1200, 340));
    }

    #[test]
    fn scans_qoder_main_sqlite() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("main.sqlite");
        let src = Connection::open(&db_path).unwrap();
        src.execute_batch(
            "CREATE TABLE chat_sessions (session_id TEXT PRIMARY KEY, model TEXT, cwd TEXT);
             CREATE TABLE chat_session_messages (session_id TEXT, message_id TEXT, payload_json TEXT, status TEXT, created_at INTEGER);
             INSERT INTO chat_sessions VALUES ('s1', 'qwen3-coder', 'C:/proj');
             INSERT INTO chat_session_messages VALUES (
               's1', 'm1',
               '{\"usage\":{\"input_tokens\":800,\"output_tokens\":200,\"cache_read_input_tokens\":300}}',
               'completed', 1796210000000
             );",
        )
        .unwrap();
        drop(src);

        let conn = test_db();
        assert_eq!(scan_qoder_db(&conn, &db_path), 1);
        assert_eq!(scan_qoder_db(&conn, &db_path), 0);
        let (prov, model, p, c, cached): (String, String, i64, i64, i64) = conn
            .query_row(
                "SELECT provider_code, model_name, prompt_tokens, completion_tokens, cached_tokens FROM usage_record WHERE source='qoder'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!((prov.as_str(), model.as_str(), p, c, cached), ("qwen", "qwen3-coder", 800, 200, 300));
    }

    #[test]
    fn scans_trae_item_table() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("state.vscdb");
        let src = Connection::open(&db_path).unwrap();
        src.execute_batch(
            "CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value TEXT);
             INSERT INTO ItemTable VALUES (
               'trae.chat.session.1',
               '{\"sessionId\":\"t1\",\"model\":\"doubao-seed-code\",\"messages\":[{\"id\":\"tm1\",\"usage\":{\"prompt_tokens\":500,\"completion_tokens\":120}}]}'
             );",
        )
        .unwrap();
        drop(src);

        let conn = test_db();
        assert_eq!(scan_trae_db(&conn, &db_path), 1);
        assert_eq!(scan_trae_db(&conn, &db_path), 0);
        let (prov, model, p, c): (String, String, i64, i64) = conn
            .query_row(
                "SELECT provider_code, model_name, prompt_tokens, completion_tokens FROM usage_record WHERE source='trae'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((prov.as_str(), model.as_str(), p, c), ("doubao", "doubao-seed-code", 500, 120));
    }

    #[test]
    fn scans_qoder_local_db_chat_message_token_info() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("local.db");
        let src = Connection::open(&db_path).unwrap();
        src.execute_batch(
            "CREATE TABLE chat_message (id TEXT PRIMARY KEY, session_id TEXT, token_info TEXT, model TEXT, created_at INTEGER);
             INSERT INTO chat_message VALUES (
               'cm-1', 'qs-1',
               '{\"prompt_tokens\":1500,\"cached_tokens\":400,\"completion_tokens\":250}',
               'qwen3-coder', 1796210000000
             );",
        )
        .unwrap();
        drop(src);

        let conn = test_db();
        assert_eq!(scan_qoder_db(&conn, &db_path), 1);
        assert_eq!(scan_qoder_db(&conn, &db_path), 0);
        let (p, c, cached): (i64, i64, i64) = conn
            .query_row(
                "SELECT prompt_tokens, completion_tokens, cached_tokens FROM usage_record WHERE source='qoder'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((p, c, cached), (1500, 250, 400));
    }

    #[test]
    #[ignore]
    fn scan_real_qoder_home() {
        let conn = test_db();
        let mut db_stamps = HashMap::new();
        let mut jsonl_offsets = HashMap::new();
        let mut qoder_cursors = HashMap::new();
        let n1 = scan_once(&conn, IdeKind::Qoder, &mut db_stamps, &mut jsonl_offsets, &mut qoder_cursors);
        let n2 = scan_once(&conn, IdeKind::Qoder, &mut db_stamps, &mut jsonl_offsets, &mut qoder_cursors);
        let (cnt, prompt, comp, total): (i64, i64, i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(prompt_tokens),0), COALESCE(SUM(completion_tokens),0), COALESCE(SUM(total_tokens),0)
                 FROM usage_record WHERE source='qoder'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        println!("Qoder real scan: scan1={n1}, scan2={n2}, rows={cnt}, prompt={prompt}, completion={comp}, total={total}");
        assert_eq!(n2, 0);
    }
}
