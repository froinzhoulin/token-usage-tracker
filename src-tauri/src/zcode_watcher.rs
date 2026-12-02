//! ZCode 本机用量自动检测器。
//!
//! ZCode 的 CLI/桌面端共用 `~/.zcode/cli/db/db.sqlite`, 其中 `model_usage`
//! 表保存逐次模型调用的用量:
//!   - `input_tokens` 已包含缓存命中(与 Codex/WorkBuddy 口径一致)
//!   - `output_tokens` / `reasoning_tokens` 分列
//!   - `cache_read_input_tokens` / `cache_creation_input_tokens`
//!   - `started_at` / `completed_at` 为毫秒 epoch
//!   - `provider_id` / `model_id` 用于归因
//!
//! 口径:
//! ```text
//! prompt     = input_tokens
//! completion = output_tokens + reasoning_tokens
//! cached     = cache_read_input_tokens
//! ```
//!
//! 检测器只读打开 ZCode 库, 按 `model_usage.id` 去重, 每 3 秒扫描一次;
//! 文件指纹未变化时跳过查询。旧版本没有 `model_usage` 时回退到 `turn_usage`
//! (按轮聚合, 不含模型名)。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::Connection;
use serde_json::Value;

use crate::domain::records::NewRecord;
use crate::watcher_support::{
    empty_to_none, has_table, ms_to_rfc3339, now_iso, open_readonly, stamp, FileStamp,
};

pub const DEFAULT_POLL_MS: u64 = 3000;
pub const SOURCE: &str = "zcode";

#[derive(Clone, serde::Serialize)]
pub struct WatcherInfo {
    pub zcode_home: String,
    pub db_path: String,
    pub started: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct ZcodeUsage {
    usage_id: String,
    session_id: String,
    model: Option<String>,
    provider: Option<String>,
    attempt_index: i64,
    prompt: i64,
    completion: i64,
    cached: i64,
    reasoning: i64,
    recorded_at: i64,
    project: Option<String>,
}

fn push_candidate(out: &mut Vec<PathBuf>, p: PathBuf) {
    if !out.contains(&p) {
        out.push(p);
    }
}

fn push_home_candidates(out: &mut Vec<PathBuf>, home: &Path) {
    push_candidate(out, home.join("db.sqlite"));
    push_candidate(out, home.join("db").join("db.sqlite"));
    push_candidate(out, home.join("cli").join("db").join("db.sqlite"));
}

/// 按优先级列出可能的 ZCode 库路径(只列路径, 不保证存在)。
fn candidate_db_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();

    for key in ["ZCODE_HOME", "ZCODE_DATA"] {
        if let Ok(v) = std::env::var(key) {
            let p = PathBuf::from(v);
            if p.is_file() {
                push_candidate(&mut out, p);
            } else {
                push_home_candidates(&mut out, &p);
            }
        }
    }

    if let Some(home) = dirs::home_dir() {
        push_home_candidates(&mut out, &home.join(".zcode"));
    }

    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            push_home_candidates(&mut out, &PathBuf::from(appdata).join("ZCode"));
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            push_home_candidates(&mut out, &PathBuf::from(local).join("ZCode"));
        }
    }

    #[cfg(target_os = "macos")]
    if let Some(home) = dirs::home_dir() {
        push_home_candidates(
            &mut out,
            &home
                .join("Library")
                .join("Application Support")
                .join("ZCode"),
        );
    }

    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        push_home_candidates(&mut out, &PathBuf::from(xdg).join("zcode"));
    }

    out
}

/// 当前实际存在的库文件; 不存在返回 None。
pub fn resolve_db_path() -> Option<PathBuf> {
    candidate_db_paths().into_iter().find(|p| p.is_file())
}

fn home_of(db: &Path) -> String {
    let mut dir = db.parent();
    if dir
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("db"))
    {
        dir = dir.and_then(|p| p.parent());
    }
    if dir
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("cli"))
    {
        dir = dir.and_then(|p| p.parent());
    }
    dir.map(|p| p.display().to_string()).unwrap_or_default()
}

/// 组装给前端的状态信息(实时解析路径)。
pub fn info(started: bool, start_error: Option<&str>) -> WatcherInfo {
    let candidates = candidate_db_paths();
    let found = candidates.iter().find(|p| p.is_file()).cloned();
    let db_path = found
        .clone()
        .or_else(|| candidates.first().cloned())
        .unwrap_or_default();
    let error = if let Some(e) = start_error {
        Some(e.to_string())
    } else if found.is_none() {
        let where_ = candidates
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("、");
        Some(format!("未找到 db.sqlite（已查找：{where_}）"))
    } else {
        None
    };
    WatcherInfo {
        zcode_home: home_of(&db_path),
        db_path: db_path.display().to_string(),
        started,
        error,
    }
}

fn json_i64(v: Option<&Value>) -> i64 {
    v.and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
        .unwrap_or(0)
        .max(0)
}

fn parse_raw_usage(raw: Option<&str>) -> (i64, i64, i64, i64) {
    let Some(raw) = raw else {
        return (0, 0, 0, 0);
    };
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return (0, 0, 0, 0);
    };
    (
        json_i64(v.get("inputTokens").or_else(|| v.get("input_tokens"))),
        json_i64(v.get("outputTokens").or_else(|| v.get("output_tokens"))),
        json_i64(
            v.get("reasoningTokens")
                .or_else(|| v.get("reasoning_tokens")),
        ),
        json_i64(
            v.get("cacheReadTokens")
                .or_else(|| v.get("cache_read_input_tokens"))
                .or_else(|| v.get("cacheReadInputTokens")),
        ),
    )
}

/// 把 `account:bigmodel-*` / `account:zai-*` 归一成 zhipu, 其它 provider 原样保留。
fn normalize_provider(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let s = s.strip_prefix("account:").unwrap_or(s);
    let low = s.to_ascii_lowercase();
    if low.contains("bigmodel") || low.contains("zhipu") || low.contains("zai") {
        Some("zhipu".to_string())
    } else {
        Some(s.to_string())
    }
}

fn session_dirs(conn: &Connection) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if !has_table(conn, "session") {
        return out;
    }
    let Ok(mut stmt) = conn.prepare("SELECT id, directory FROM session") else {
        return out;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?.unwrap_or_default(),
        ))
    }) else {
        return out;
    };
    for r in rows.flatten() {
        if !r.1.trim().is_empty() {
            out.insert(r.0, r.1);
        }
    }
    out
}

/// 读取 `model_usage` (新版本 ZCode)。
fn read_model_usage(conn: &Connection) -> Result<Vec<ZcodeUsage>, String> {
    let dirs = session_dirs(conn);
    let mut stmt = conn
        .prepare(
            "SELECT id, logical_request_id, attempt_index, session_id,
                    provider_id, model_id,
                    input_tokens, output_tokens, reasoning_tokens,
                    cache_read_input_tokens, cache_creation_input_tokens,
                    raw_usage_json, started_at, completed_at
               FROM model_usage
              WHERE completed_at IS NOT NULL",
        )
        .map_err(|e| format!("查询 model_usage 失败: {e}"))?;
    let mut rows = stmt
        .query([])
        .map_err(|e| format!("读取 model_usage 失败: {e}"))?;

    let mut out = Vec::new();
    while let Some(row) = rows
        .next()
        .map_err(|e| format!("遍历 model_usage 失败: {e}"))?
    {
        let id: Option<String> = row.get(0).ok();
        let logical_id: Option<String> = row.get(1).ok();
        let attempt_index: i64 = row.get::<_, Option<i64>>(2).unwrap_or(None).unwrap_or(0);
        let session_id: String = row.get(3).unwrap_or_default();
        let provider_raw: Option<String> = row.get(4).ok();
        let model: Option<String> = row
            .get::<_, Option<String>>(5)
            .ok()
            .flatten()
            .and_then(|s| empty_to_none(&s));
        let mut input = row.get::<_, Option<i64>>(6).unwrap_or(None).unwrap_or(0);
        let mut output = row.get::<_, Option<i64>>(7).unwrap_or(None).unwrap_or(0);
        let mut reasoning = row.get::<_, Option<i64>>(8).unwrap_or(None).unwrap_or(0);
        let mut cache_read = row.get::<_, Option<i64>>(9).unwrap_or(None).unwrap_or(0);
        let _cache_write = row.get::<_, Option<i64>>(10).unwrap_or(None).unwrap_or(0);
        let raw: Option<String> = row.get(11).ok();
        let started_at = row.get::<_, Option<i64>>(12).unwrap_or(None).unwrap_or(0);
        let completed_at = row.get::<_, Option<i64>>(13).unwrap_or(None).unwrap_or(0);

        // 兼容旧版本: token 列全空时从 raw_usage_json 兜底。
        if input == 0 && output == 0 && reasoning == 0 && cache_read == 0 {
            let (ri, ro, rr, rc) = parse_raw_usage(raw.as_deref());
            input = ri;
            output = ro;
            reasoning = rr;
            cache_read = rc;
        }

        let prompt = input.max(0);
        let completion = output.max(0).saturating_add(reasoning.max(0));
        if prompt <= 0 && completion <= 0 {
            continue;
        }

        let usage_id = id
            .and_then(|s| empty_to_none(&s))
            .or_else(|| {
                let logical = logical_id.as_deref().unwrap_or("logical");
                Some(format!("anon|{session_id}|{logical}|{attempt_index}"))
            })
            .unwrap_or_default();

        out.push(ZcodeUsage {
            usage_id,
            session_id: session_id.clone(),
            model,
            provider: provider_raw.as_deref().and_then(normalize_provider),
            attempt_index,
            prompt,
            completion,
            cached: cache_read.max(0),
            reasoning: reasoning.max(0),
            recorded_at: if completed_at > 0 {
                completed_at
            } else {
                started_at
            },
            project: dirs.get(&session_id).cloned(),
        });
    }
    Ok(out)
}

/// 旧版本兜底: 按轮聚合的 `turn_usage` (没有模型名/厂商)。
fn read_turn_usage(conn: &Connection) -> Result<Vec<ZcodeUsage>, String> {
    let dirs = session_dirs(conn);
    let mut stmt = conn
        .prepare(
            "SELECT turn_id, session_id, input_tokens, output_tokens, reasoning_tokens,
                    cache_read_input_tokens, cache_creation_input_tokens,
                    started_at, completed_at
               FROM turn_usage
              WHERE completed_at IS NOT NULL",
        )
        .map_err(|e| format!("查询 turn_usage 失败: {e}"))?;
    let mut rows = stmt
        .query([])
        .map_err(|e| format!("读取 turn_usage 失败: {e}"))?;

    let mut out = Vec::new();
    while let Some(row) = rows
        .next()
        .map_err(|e| format!("遍历 turn_usage 失败: {e}"))?
    {
        let turn_id: String = row.get(0).unwrap_or_default();
        let session_id: String = row.get(1).unwrap_or_default();
        let input = row.get::<_, Option<i64>>(2).unwrap_or(None).unwrap_or(0);
        let output = row.get::<_, Option<i64>>(3).unwrap_or(None).unwrap_or(0);
        let reasoning = row.get::<_, Option<i64>>(4).unwrap_or(None).unwrap_or(0);
        let cache_read = row.get::<_, Option<i64>>(5).unwrap_or(None).unwrap_or(0);
        let _cache_write = row.get::<_, Option<i64>>(6).unwrap_or(None).unwrap_or(0);
        let started_at = row.get::<_, Option<i64>>(7).unwrap_or(None).unwrap_or(0);
        let completed_at = row.get::<_, Option<i64>>(8).unwrap_or(None).unwrap_or(0);

        let prompt = input.max(0);
        let completion = output.max(0).saturating_add(reasoning.max(0));
        if prompt <= 0 && completion <= 0 {
            continue;
        }
        let usage_id = format!("turn|{session_id}|{turn_id}");
        out.push(ZcodeUsage {
            usage_id,
            session_id: session_id.clone(),
            model: None,
            provider: None,
            attempt_index: 0,
            prompt,
            completion,
            cached: cache_read.max(0),
            reasoning: reasoning.max(0),
            recorded_at: if completed_at > 0 {
                completed_at
            } else {
                started_at
            },
            project: dirs.get(&session_id).cloned(),
        });
    }
    Ok(out)
}

fn read_usage(path: &Path) -> Result<Vec<ZcodeUsage>, String> {
    let conn = open_readonly(path).map_err(|e| format!("{} 打开失败: {e}", path.display()))?;
    if has_table(&conn, "model_usage") {
        match read_model_usage(&conn) {
            Ok(rows) => return Ok(rows),
            Err(e) => eprintln!(
                "[zcode-watcher] {} model_usage 读取失败: {e}",
                path.display()
            ),
        }
    }
    if has_table(&conn, "turn_usage") {
        return read_turn_usage(&conn);
    }
    Err(format!("{} 缺少 model_usage/turn_usage 表", path.display()))
}

fn insert_row(conn: &Connection, u: &ZcodeUsage) -> rusqlite::Result<bool> {
    let mut note = "ZCode 自动检测".to_string();
    if u.attempt_index > 0 {
        note.push_str(&format!(" · 第 {} 次尝试", u.attempt_index + 1));
    }
    if u.reasoning > 0 {
        note.push_str(&format!(" · 推理 {} tokens", u.reasoning));
    }

    let rec = NewRecord {
        recorded_at: ms_to_rfc3339(u.recorded_at).unwrap_or_else(now_iso),
        source: SOURCE.into(),
        provider_code: u.provider.clone(),
        model_name: u.model.clone(),
        session_id: empty_to_none(&u.session_id),
        request_id: Some(format!("zcode|{}", u.usage_id)),
        prompt_tokens: Some(u.prompt),
        completion_tokens: Some(u.completion),
        cached_tokens: Some(u.cached),
        cost_usd: None,
        cost_source: None,
        project: u.project.clone(),
        tags: None,
        note: Some(note),
    };
    Ok(crate::domain::records::insert(conn, &rec, None)?.is_some())
}

fn apply(conn: &Connection, rows: &[ZcodeUsage]) -> Result<usize, String> {
    if rows.is_empty() {
        return Ok(0);
    }
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let mut added = 0usize;
    for u in rows {
        if insert_row(&tx, u).map_err(|e| e.to_string())? {
            added += 1;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(added)
}

/// 单轮扫描: 读取给定 ZCode 库并入库, 返回新增条数。
pub fn scan_once(conn: &Connection, db: &Path) -> Result<usize, String> {
    let rows = read_usage(db)?;
    apply(conn, &rows)
}

/// 启动后台检测线程(每 poll_ms 扫描一次)。
pub fn start_watcher(
    conn: Arc<Mutex<Connection>>,
    poll_ms: u64,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("zcode-watcher".into())
        .spawn(move || {
            let mut last: Option<(PathBuf, FileStamp)> = None;
            while !stop.load(Ordering::Relaxed) {
                if let Some(db) = resolve_db_path() {
                    let current_stamp = stamp(&db);
                    let changed = match &last {
                        Some((p, s)) => p != &db || s != &current_stamp,
                        None => true,
                    };
                    if changed {
                        match read_usage(&db) {
                            Ok(rows) => {
                                if let Ok(guard) = conn.lock() {
                                    match apply(&guard, &rows) {
                                        Ok(_) => last = Some((db, current_stamp)),
                                        Err(e) => eprintln!("[zcode-watcher] {e}"),
                                    }
                                }
                            }
                            Err(e) => eprintln!("[zcode-watcher] {e}"),
                        }
                    }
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
        .map_err(|e| format!("ZCode 检测线程启动失败: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn app_db(dir: &Path) -> Connection {
        let conn = db::open(&dir.join("app.db")).unwrap();
        db::migrate(&conn).unwrap();
        conn
    }

    fn zcode_db(path: &Path) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT);
             CREATE TABLE model_usage (
                 id TEXT PRIMARY KEY,
                 logical_request_id TEXT,
                 attempt_index INTEGER,
                 session_id TEXT,
                 provider_id TEXT,
                 model_id TEXT,
                 input_tokens INTEGER,
                 output_tokens INTEGER,
                 reasoning_tokens INTEGER,
                 cache_read_input_tokens INTEGER,
                 cache_creation_input_tokens INTEGER,
                 raw_usage_json TEXT,
                 started_at INTEGER,
                 completed_at INTEGER
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session(id, directory) VALUES('sess_1', 'C:\\work\\zcode')",
            [],
        )
        .unwrap();
    }

    fn insert_usage(
        path: &Path,
        id: &str,
        input: Option<i64>,
        output: Option<i64>,
        reasoning: Option<i64>,
        cache_read: Option<i64>,
        raw: Option<&str>,
        ts: i64,
    ) {
        let conn = Connection::open(path).unwrap();
        conn.execute(
            "INSERT INTO model_usage
                 (id, logical_request_id, attempt_index, session_id, provider_id, model_id,
                  input_tokens, output_tokens, reasoning_tokens, cache_read_input_tokens,
                  cache_creation_input_tokens, raw_usage_json, started_at, completed_at)
             VALUES (?1, 'logical-1', 0, 'sess_1', 'account:zai-start-plan', 'GLM-5.3-Flash',
                     ?2, ?3, ?4, ?5, 0, ?6, ?7, ?7)",
            rusqlite::params![id, input, output, reasoning, cache_read, raw, ts],
        )
        .unwrap();
    }

    #[test]
    fn scans_model_usage_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("db.sqlite");
        zcode_db(&db_path);
        insert_usage(
            &db_path,
            "usage_1",
            Some(100),
            Some(20),
            Some(5),
            Some(40),
            None,
            1_790_000_000_000,
        );
        let conn = app_db(dir.path());

        assert_eq!(scan_once(&conn, &db_path).unwrap(), 1);
        let (source, prompt, completion, cached, model, provider, project): (
            String,
            i64,
            i64,
            i64,
            String,
            String,
            String,
        ) = conn
            .query_row(
                "SELECT source, prompt_tokens, completion_tokens, cached_tokens,
                        model_name, provider_code, project
                   FROM usage_record",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(source, "zcode");
        assert_eq!(prompt, 100);
        assert_eq!(completion, 25, "output 20 + reasoning 5");
        assert_eq!(cached, 40);
        assert_eq!(model, "GLM-5.3-Flash");
        assert_eq!(provider, "zhipu");
        assert_eq!(project, "C:\\work\\zcode");

        assert_eq!(
            scan_once(&conn, &db_path).unwrap(),
            0,
            "同一 usage.id 不应重复入库"
        );
    }

    #[test]
    fn falls_back_to_raw_usage_json() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("db.sqlite");
        zcode_db(&db_path);
        insert_usage(
            &db_path,
            "usage_raw",
            None,
            None,
            None,
            None,
            Some(r#"{"inputTokens":11,"outputTokens":3,"reasoningTokens":2,"cacheReadTokens":4}"#),
            1_790_000_000_000,
        );
        let conn = app_db(dir.path());
        assert_eq!(scan_once(&conn, &db_path).unwrap(), 1);

        let (prompt, completion, cached): (i64, i64, i64) = conn
            .query_row(
                "SELECT prompt_tokens, completion_tokens, cached_tokens FROM usage_record",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((prompt, completion, cached), (11, 5, 4));
    }

    #[test]
    fn skips_zero_token_rows() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("db.sqlite");
        zcode_db(&db_path);
        insert_usage(
            &db_path,
            "usage_zero",
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            None,
            1_790_000_000_000,
        );
        let conn = app_db(dir.path());
        assert_eq!(scan_once(&conn, &db_path).unwrap(), 0);
    }

    #[test]
    fn falls_back_to_turn_usage_for_old_schema() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("db.sqlite");
        let zc = Connection::open(&db_path).unwrap();
        zc.execute_batch(
            "CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT);
             CREATE TABLE turn_usage (
                 turn_id TEXT,
                 session_id TEXT,
                 input_tokens INTEGER,
                 output_tokens INTEGER,
                 reasoning_tokens INTEGER,
                 cache_read_input_tokens INTEGER,
                 cache_creation_input_tokens INTEGER,
                 started_at INTEGER,
                 completed_at INTEGER
             );
             INSERT INTO session(id, directory) VALUES('sess_old', 'C:\\old');
             INSERT INTO turn_usage VALUES('turn_1', 'sess_old', 50, 10, 2, 20, 0, 1790000000000, 1790000001000);",
        )
        .unwrap();
        drop(zc);
        let conn = app_db(dir.path());

        assert_eq!(scan_once(&conn, &db_path).unwrap(), 1);
        let (source, prompt, completion, cached, model): (String, i64, i64, i64, Option<String>) =
            conn.query_row(
                "SELECT source, prompt_tokens, completion_tokens, cached_tokens, model_name
                   FROM usage_record",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(source, "zcode");
        assert_eq!(prompt, 50);
        assert_eq!(completion, 12);
        assert_eq!(cached, 20);
        assert_eq!(model, None);
    }

    /// 端到端(手动触发): 扫描真实 ZCode db.sqlite 到临时库, 核对两次扫描不重复。
    /// 运行: cargo test --lib scan_real_zcode_home -- --ignored --nocapture
    #[test]
    #[ignore]
    fn scan_real_zcode_home() {
        let Some(db_path) = resolve_db_path() else {
            eprintln!("[zcode-e2e] skip: 未找到 db.sqlite");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let conn = app_db(dir.path());
        let first = scan_once(&conn, &db_path).unwrap();
        let (calls, prompt, completion, cached, with_cost): (i64, i64, i64, i64, i64) = conn
            .query_row(
                "SELECT COUNT(*),
                        COALESCE(SUM(prompt_tokens),0),
                        COALESCE(SUM(completion_tokens),0),
                        COALESCE(SUM(cached_tokens),0),
                        SUM(CASE WHEN cost_usd IS NOT NULL THEN 1 ELSE 0 END)
                   FROM usage_record WHERE source='zcode'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        let second = scan_once(&conn, &db_path).unwrap();
        eprintln!("[zcode-e2e] db = {}", db_path.display());
        eprintln!(
            "[zcode-e2e] 首次新增={first} 二次新增={second} 调用={calls} prompt={prompt} completion={completion} cached={cached} 有费用={with_cost}"
        );
        assert!(calls > 0, "应至少入库一条 ZCode 用量");
        assert_eq!(second, 0, "第二轮不应新增");
    }
}
