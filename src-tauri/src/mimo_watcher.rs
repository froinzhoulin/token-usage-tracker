//! MiMo Code 本机用量自动检测器。
//!
//! MiMo Code(小米 MiMo)沿用 OpenCode 的本地 SQLite 结构, 默认数据目录:
//!   - Windows: `~/.local/share/mimocode/mimocode.db`
//!   - 桌面版兼容: `%APPDATA%\Xiaomi MiMo\mimocode\mimocode.db`
//!   - macOS: `~/Library/Application Support/mimocode/mimocode.db`
//!   - Linux: `$XDG_DATA_HOME/mimocode/mimocode.db` 或 `~/.local/share/mimocode/mimocode.db`
//!
//! `message` 表保存会话消息, assistant 行的 `data` JSON 内含:
//! ```json
//! {
//!   "role": "assistant",
//!   "modelID": "mimo-v2.6-pro",
//!   "providerID": "xiaomi",
//!   "cost": 0.012,
//!   "tokens": {
//!     "input": 123, "output": 45, "reasoning": 6,
//!     "cache": { "read": 78, "write": 9 }
//!   },
//!   "time": { "created": 1790000000000, "completed": 1790000001000 }
//! }
//! ```
//!
//! 口径(与 OpenCode 的 total 一致):
//! ```text
//! prompt     = input + cache.read + cache.write
//! completion = output + reasoning
//! cached     = cache.read
//! ```
//!
//! 检测器只读打开 MiMo 库, 按 message.id 去重, 每 3 秒扫描一次;
//! 文件指纹未变化时跳过查询。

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
pub const SOURCE: &str = "mimo";

#[derive(Clone, serde::Serialize)]
pub struct WatcherInfo {
    pub mimo_home: String,
    pub db_path: String,
    pub started: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct MimoUsage {
    message_id: String,
    session_id: String,
    model: Option<String>,
    provider: Option<String>,
    prompt: i64,
    completion: i64,
    cached: i64,
    reasoning: i64,
    cost_usd: f64,
    recorded_at: i64,
    project: Option<String>,
}

fn push_candidate(out: &mut Vec<PathBuf>, p: PathBuf) {
    if !out.contains(&p) {
        out.push(p);
    }
}

fn push_home_candidates(out: &mut Vec<PathBuf>, home: &Path) {
    push_candidate(out, home.join("mimocode.db"));
    push_candidate(out, home.join("data").join("mimocode.db"));
}

/// 按优先级列出可能的 MiMo 数据目录(只列路径, 不保证存在)。
fn candidate_db_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();

    for key in ["MIMOCODE_DATA", "MIMOCODE_HOME", "MIMO_HOME"] {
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
        push_home_candidates(
            &mut out,
            &home.join(".local").join("share").join("mimocode"),
        );
        push_home_candidates(&mut out, &home.join(".mimocode"));
    }

    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            push_home_candidates(
                &mut out,
                &PathBuf::from(appdata).join("Xiaomi MiMo").join("mimocode"),
            );
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            push_home_candidates(&mut out, &local.join("mimocode"));
            push_home_candidates(&mut out, &local.join("Xiaomi MiMo").join("mimocode"));
        }
    }

    #[cfg(target_os = "macos")]
    if let Some(home) = dirs::home_dir() {
        push_home_candidates(
            &mut out,
            &home
                .join("Library")
                .join("Application Support")
                .join("mimocode"),
        );
    }

    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        push_home_candidates(&mut out, &PathBuf::from(xdg).join("mimocode"));
    }

    out
}

/// 当前实际存在的库文件; 不存在返回 None。
pub fn resolve_db_path() -> Option<PathBuf> {
    candidate_db_paths().into_iter().find(|p| p.is_file())
}

fn home_of(db: &Path) -> String {
    db.parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

/// 组装给前端的状态信息(实时解析路径, 支持 MiMo 后装/后启动)。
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
        Some(format!("未找到 mimocode.db（已查找：{where_}）"))
    } else {
        None
    };
    WatcherInfo {
        mimo_home: home_of(&db_path),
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

fn json_f64(v: Option<&Value>) -> f64 {
    v.and_then(|x| x.as_f64().or_else(|| x.as_i64().map(|i| i as f64)))
        .unwrap_or(0.0)
        .max(0.0)
}

fn json_str(v: Option<&Value>) -> Option<String> {
    v.and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

/// 读取一个 MiMo 库里所有已完成的 assistant 用量。
fn read_messages(path: &Path) -> Result<Vec<MimoUsage>, String> {
    let conn = open_readonly(path).map_err(|e| format!("{} 打开失败: {e}", path.display()))?;
    if !has_table(&conn, "message") {
        return Err(format!("{} 缺少 message 表", path.display()));
    }

    let mut stmt = conn
        .prepare(
            "SELECT m.id, m.session_id, m.time_created, m.data, s.directory
               FROM message m
               LEFT JOIN session s ON s.id = m.session_id
              WHERE json_valid(m.data)
                AND json_extract(m.data, '$.role') = 'assistant'
                AND json_extract(m.data, '$.tokens') IS NOT NULL
                AND COALESCE(json_extract(m.data, '$.time.completed'), 0) > 0",
        )
        .map_err(|e| format!("{} 查询 message 失败: {e}", path.display()))?;
    let mut rows = stmt
        .query([])
        .map_err(|e| format!("{} 读取 message 失败: {e}", path.display()))?;

    let mut out = Vec::new();
    while let Some(row) = rows
        .next()
        .map_err(|e| format!("{} 遍历 message 失败: {e}", path.display()))?
    {
        let message_id: String = row.get(0).unwrap_or_default();
        if message_id.trim().is_empty() {
            continue;
        }
        let session_id: String = row.get(1).unwrap_or_default();
        let time_created: i64 = row.get(2).unwrap_or(0);
        let data: String = match row.get(3) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let directory: Option<String> = row.get(4).ok();
        let v: Value = match serde_json::from_str(&data) {
            Ok(v) => v,
            Err(_) => continue, // 跳过损坏行, 不影响其它消息
        };

        let tokens = match v.get("tokens") {
            Some(t) => t,
            None => continue,
        };
        let input = json_i64(tokens.get("input"));
        let output = json_i64(tokens.get("output"));
        let reasoning = json_i64(tokens.get("reasoning"));
        let cache = tokens.get("cache");
        let cache_read = json_i64(cache.and_then(|c| c.get("read")));
        let cache_write = json_i64(cache.and_then(|c| c.get("write")));

        let prompt = input.saturating_add(cache_read).saturating_add(cache_write);
        let completion = output.saturating_add(reasoning);
        if prompt <= 0 && completion <= 0 {
            continue;
        }

        let completed = v
            .get("time")
            .and_then(|t| t.get("completed"))
            .and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
            .filter(|x| *x > 0)
            .unwrap_or(time_created);

        out.push(MimoUsage {
            message_id,
            session_id,
            model: json_str(v.get("modelID")),
            provider: json_str(v.get("providerID")),
            prompt,
            completion,
            cached: cache_read,
            reasoning,
            cost_usd: json_f64(v.get("cost")),
            recorded_at: completed,
            project: directory.and_then(|d| empty_to_none(&d)),
        });
    }
    Ok(out)
}

fn insert_row(conn: &Connection, u: &MimoUsage) -> rusqlite::Result<bool> {
    // 与其它检测通道一致: 单价库有该模型时按本应用单价估算(含用户自定义价),
    // 只有单价库没有时才使用 MiMo 自报的 cost。
    let (cost_usd, cost_source) = if u.cost_usd > 0.0 {
        let priced = match &u.model {
            Some(m) => crate::domain::price::price_for_model_any(conn, m)?.is_some(),
            None => false,
        };
        if priced {
            (None, None)
        } else {
            (Some(u.cost_usd), Some("computed".to_string()))
        }
    } else {
        (None, None)
    };

    let mut note = "MiMo Code 自动检测".to_string();
    if u.reasoning > 0 {
        note.push_str(&format!(" · 推理 {} tokens", u.reasoning));
    }

    let rec = NewRecord {
        recorded_at: ms_to_rfc3339(u.recorded_at).unwrap_or_else(now_iso),
        source: SOURCE.into(),
        provider_code: u.provider.clone(),
        model_name: u.model.clone(),
        session_id: empty_to_none(&u.session_id),
        request_id: Some(format!("mimo|{}", u.message_id)),
        prompt_tokens: Some(u.prompt),
        completion_tokens: Some(u.completion),
        cached_tokens: Some(u.cached),
        cost_usd,
        cost_source,
        project: u.project.clone(),
        tags: None,
        note: Some(note),
    };
    Ok(crate::domain::records::insert(conn, &rec, None)?.is_some())
}

fn apply(conn: &Connection, rows: &[MimoUsage]) -> Result<usize, String> {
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

/// 单轮扫描: 读取给定 MiMo 库并入库, 返回新增条数。
pub fn scan_once(conn: &Connection, db: &Path) -> Result<usize, String> {
    let rows = read_messages(db)?;
    apply(conn, &rows)
}

/// 启动后台检测线程(每 poll_ms 扫描一次)。
///
/// 每轮都重新定位库: MiMo 后安装、桌面版首次启动或数据目录切换后无需重启应用。
pub fn start_watcher(
    conn: Arc<Mutex<Connection>>,
    poll_ms: u64,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("mimo-watcher".into())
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
                        match read_messages(&db) {
                            Ok(rows) => {
                                if let Ok(guard) = conn.lock() {
                                    match apply(&guard, &rows) {
                                        Ok(_) => last = Some((db, current_stamp)),
                                        Err(e) => eprintln!("[mimo-watcher] {e}"),
                                    }
                                }
                            }
                            Err(e) => eprintln!("[mimo-watcher] {e}"),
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
        .map_err(|e| format!("MiMo 检测线程启动失败: {e}"))?;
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

    fn mimo_db(path: &Path) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT);
             CREATE TABLE message (
                 id TEXT PRIMARY KEY,
                 session_id TEXT,
                 time_created INTEGER,
                 data TEXT
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session(id, directory) VALUES('ses_1', 'C:\\work\\demo')",
            [],
        )
        .unwrap();
    }

    fn insert_message(path: &Path, id: &str, ts: i64, json: &str) {
        let conn = Connection::open(path).unwrap();
        conn.execute(
            "INSERT INTO message(id, session_id, time_created, data) VALUES(?1, 'ses_1', ?2, ?3)",
            rusqlite::params![id, ts, json],
        )
        .unwrap();
    }

    fn assistant(
        model: &str,
        input: i64,
        output: i64,
        reasoning: i64,
        read: i64,
        write: i64,
        cost: f64,
        ts: i64,
    ) -> String {
        serde_json::json!({
            "role": "assistant",
            "modelID": model,
            "providerID": "magpie",
            "cost": cost,
            "tokens": {
                "input": input,
                "output": output,
                "reasoning": reasoning,
                "cache": { "read": read, "write": write }
            },
            "time": { "created": ts, "completed": ts + 500 }
        })
        .to_string()
    }

    #[test]
    fn scans_assistant_message_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("mimocode.db");
        mimo_db(&db_path);
        insert_message(
            &db_path,
            "msg_1",
            1_790_000_000_000,
            &assistant("mimo-v2.6-pro", 100, 20, 5, 40, 10, 0.0, 1_790_000_000_000),
        );
        let conn = app_db(dir.path());

        assert_eq!(scan_once(&conn, &db_path).unwrap(), 1);
        let (source, prompt, completion, cached, model, provider, project, cost, cost_source): (
            String,
            i64,
            i64,
            i64,
            String,
            String,
            String,
            Option<f64>,
            Option<String>,
        ) = conn
            .query_row(
                "SELECT source, prompt_tokens, completion_tokens, cached_tokens,
                        model_name, provider_code, project, cost_usd, cost_source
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
                        r.get(7)?,
                        r.get(8)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(source, "mimo");
        assert_eq!(prompt, 150, "input 100 + cache read 40 + cache write 10");
        assert_eq!(completion, 25, "output 20 + reasoning 5");
        assert_eq!(cached, 40);
        assert_eq!(model, "mimo-v2.6-pro");
        assert_eq!(provider, "magpie");
        assert_eq!(project, "C:\\work\\demo");
        let cost = cost.expect("mimo-v2.6-pro 应命中内置价");
        assert!(
            (cost - 6.9744e-5).abs() < 1e-12,
            "应按内置价估算 0.000069744 USD, 实际 {cost}"
        );
        assert_eq!(cost_source.as_deref(), Some("computed"));

        assert_eq!(
            scan_once(&conn, &db_path).unwrap(),
            0,
            "同一 message 不应重复入库"
        );
    }

    #[test]
    fn skips_user_zero_token_and_broken_rows() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("mimocode.db");
        mimo_db(&db_path);
        insert_message(
            &db_path,
            "msg_user",
            1_790_000_000_000,
            r#"{"role":"user","tokens":{"input":999,"output":1}}"#,
        );
        insert_message(
            &db_path,
            "msg_zero",
            1_790_000_000_001,
            &assistant("m", 0, 0, 0, 0, 0, 0.0, 1_790_000_000_001),
        );
        insert_message(&db_path, "msg_bad", 1_790_000_000_002, "{not json");
        let conn = app_db(dir.path());

        assert_eq!(scan_once(&conn, &db_path).unwrap(), 0);
    }

    #[test]
    fn skips_unfinished_assistant_message() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("mimocode.db");
        mimo_db(&db_path);
        insert_message(
            &db_path,
            "msg_running",
            1_790_000_000_000,
            r#"{"role":"assistant","modelID":"mimo-v2.6-pro","tokens":{"input":10,"output":2,"reasoning":0,"cache":{"read":0,"write":0}},"time":{"created":1790000000000}}"#,
        );
        let conn = app_db(dir.path());

        assert_eq!(
            scan_once(&conn, &db_path).unwrap(),
            0,
            "生成中的 assistant 消息不应按部分 tokens 入库"
        );
    }

    #[test]
    fn prefers_app_price_over_reported_cost() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("mimocode.db");
        mimo_db(&db_path);
        insert_message(
            &db_path,
            "msg_price",
            1_790_000_000_000,
            &assistant(
                "deepseek-v4-flash",
                1_000_000,
                1_000_000,
                0,
                0,
                0,
                99.0,
                1_790_000_000_000,
            ),
        );
        let conn = app_db(dir.path());
        assert_eq!(scan_once(&conn, &db_path).unwrap(), 1);

        let (cost, source): (Option<f64>, Option<String>) = conn
            .query_row("SELECT cost_usd, cost_source FROM usage_record", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        let cost = cost.expect("内置价应算出费用");
        assert!(
            (cost - 1.76).abs() < 1e-9,
            "deepseek-v4-flash 应为 1.76 USD, 实际 {cost}"
        );
        assert_eq!(source.as_deref(), Some("computed"));
    }

    /// 端到端(手动触发): 扫描真实 mimocode.db 到临时库, 核对两次扫描不重复。
    /// 运行: cargo test --lib scan_real_mimo_home -- --ignored --nocapture
    #[test]
    #[ignore]
    fn scan_real_mimo_home() {
        let Some(db_path) = resolve_db_path() else {
            eprintln!("[mimo-e2e] skip: 未找到 mimocode.db");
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
                   FROM usage_record WHERE source='mimo'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        let second = scan_once(&conn, &db_path).unwrap();
        eprintln!("[mimo-e2e] db = {}", db_path.display());
        eprintln!(
            "[mimo-e2e] 首次新增={first} 二次新增={second} 调用={calls} prompt={prompt} completion={completion} cached={cached} 有费用={with_cost}"
        );
        assert!(calls > 0, "应至少入库一条 MiMo 用量");
        assert_eq!(second, 0, "第二轮不应新增");
    }
}
