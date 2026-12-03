//! 豆包(Doubao) 本机检测器。
//!
//! 支持三种本地数据来源(可叠加):
//! 1) **豆包桌面端 Agent / 编程模式轨迹**:
//!    自动扫描 `User Data/<Profile>/.doubao/agent_mode/workspace/.sessions/<conv>/agents/<agent>/system/trajectory.jsonl`。
//!    该文件记录完整 `user` / `tool` / `assistant` 对话与工具调用明文(不含官方 API `usage` 字段),
//!    检测器按每轮增量正文(中英混排估算) + 图片占位估算 Token, 并结合 `User Data/coding/snapshot`
//!    的执行时间范围回填历史时间戳, 按 `(conv, agent, line_no)` 去重入库(`source = "doubao"`, `model = "doubao-agent"`);
//! 2) **明文用量 JSONL**:
//!    若 `DOUBAO_HOME` / `%LOCALAPPDATA%\Doubao` / `~/Doubao` 的 `sessions/`、`usage/`、`logs/` 下存在
//!    含 `usage` 字段的 `.jsonl`, 自动增量扫描入库;
//! 3) **火山方舟透明代理**:
//!    `http://127.0.0.1:<port>/doubao` 转发至火山方舟 Ark API, 精确记录官方返回 usage。

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use rusqlite::Connection;
use serde_json::Value;

use crate::domain::records::NewRecord;
use crate::watcher_support::{empty_to_none, ms_to_rfc3339, now_iso};

pub const DEFAULT_POLL_MS: u64 = 3000;
pub const SOURCE: &str = "doubao";
pub const AGENT_MODEL: &str = "doubao-agent";
/// 每张工具/对话附件图片的保守 Token 估算值
const IMAGE_TOKENS_ESTIMATE: i64 = 256;

#[derive(Clone, serde::Serialize)]
pub struct WatcherInfo {
    pub doubao_home: String,
    pub desktop_detected: bool,
    pub agent_sessions: usize,
    pub started: bool,
    /// "agent" | "local" | "proxy" | "none"
    pub mode: String,
    pub error: Option<String>,
}

#[derive(Debug, Default)]
struct TrajectoryCursor {
    offset: u64,
    line_count: usize,
    pending_prompt_tokens: i64,
}

#[derive(Debug, Clone)]
struct TrajectoryFile {
    path: PathBuf,
    user_data_dir: PathBuf,
    session_id: String,
    agent_id: String,
}

fn push_unique(out: &mut Vec<PathBuf>, p: PathBuf) {
    if !out.contains(&p) {
        out.push(p);
    }
}

fn candidate_homes() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for key in ["DOUBAO_HOME", "DOUBAO_DATA"] {
        if let Ok(v) = std::env::var(key) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                push_unique(&mut out, PathBuf::from(trimmed));
            }
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            push_unique(&mut out, PathBuf::from(local).join("Doubao"));
        }
        if let Ok(appdata) = std::env::var("APPDATA") {
            push_unique(&mut out, PathBuf::from(appdata).join("Doubao"));
        }
    }
    if let Some(home) = dirs::home_dir() {
        push_unique(&mut out, home.join(".doubao"));
        push_unique(&mut out, home.join("Doubao"));
    }
    out
}

fn collect_jsonl_dirs(homes: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for h in homes {
        for sub in ["sessions", "usage", "logs"] {
            let p = h.join(sub);
            if p.is_dir() {
                push_unique(&mut dirs, p);
            }
        }
    }
    dirs
}

/// 定位 `User Data` 目录(支持传入 Doubao 根目录或直接传入 User Data 目录)。
fn collect_user_data_dirs(homes: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for h in homes {
        let ud = h.join("User Data");
        if ud.is_dir() {
            push_unique(&mut out, ud);
        }
        if h.join("Default").join(".doubao").is_dir() {
            push_unique(&mut out, h.clone());
        }
    }
    out
}

/// 扫描 `User Data/<Profile>/.doubao/agent_mode/workspace/.sessions/<conv>/agents/<agent>/system/trajectory.jsonl`。
fn collect_agent_trajectories(homes: &[PathBuf]) -> Vec<TrajectoryFile> {
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for ud in collect_user_data_dirs(homes) {
        let Ok(profiles) = std::fs::read_dir(&ud) else {
            continue;
        };
        for prof in profiles.flatten() {
            let sessions_root = prof
                .path()
                .join(".doubao")
                .join("agent_mode")
                .join("workspace")
                .join(".sessions");
            if !sessions_root.is_dir() {
                continue;
            }
            let Ok(sessions) = std::fs::read_dir(&sessions_root) else {
                continue;
            };
            for sess in sessions.flatten() {
                let sess_path = sess.path();
                if !sess_path.is_dir() {
                    continue;
                }
                let session_id = sess.file_name().to_string_lossy().to_string();
                let agents_dir = sess_path.join("agents");
                let Ok(agents) = std::fs::read_dir(&agents_dir) else {
                    continue;
                };
                for agent in agents.flatten() {
                    let agent_id = agent.file_name().to_string_lossy().to_string();
                    let traj = agent.path().join("system").join("trajectory.jsonl");
                    if traj.is_file() && !seen.contains(&traj) {
                        seen.push(traj.clone());
                        out.push(TrajectoryFile {
                            path: traj,
                            user_data_dir: ud.clone(),
                            session_id: session_id.clone(),
                            agent_id,
                        });
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn has_desktop_install(homes: &[PathBuf]) -> Option<PathBuf> {
    for h in homes {
        if h.join("User Data").is_dir() || h.join("Application").is_dir() {
            return Some(h.clone());
        }
    }
    None
}

fn has_any_jsonl(dirs: &[PathBuf]) -> bool {
    for d in dirs {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_file()
                    && p.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"))
                {
                    return true;
                }
            }
        }
    }
    false
}

/// 组装给前端的状态信息(实时探测)。
pub fn info(started: bool, start_error: Option<&str>) -> WatcherInfo {
    let homes = candidate_homes();
    let jsonl_dirs = collect_jsonl_dirs(&homes);
    let trajectories = collect_agent_trajectories(&homes);
    let desktop = has_desktop_install(&homes);
    let local_ready = has_any_jsonl(&jsonl_dirs);

    let home_str = if let Some(first) = trajectories.first() {
        first
            .user_data_dir
            .join("Default")
            .join(".doubao")
            .join("agent_mode")
            .join("workspace")
            .join(".sessions")
            .display()
            .to_string()
    } else {
        desktop
            .as_ref()
            .or_else(|| homes.iter().find(|h| h.exists()))
            .or_else(|| homes.first())
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    };

    if let Some(e) = start_error {
        return WatcherInfo {
            doubao_home: home_str,
            desktop_detected: desktop.is_some(),
            agent_sessions: trajectories.len(),
            started: false,
            mode: "none".into(),
            error: Some(e.to_string()),
        };
    }

    if !trajectories.is_empty() {
        WatcherInfo {
            doubao_home: home_str,
            desktop_detected: desktop.is_some(),
            agent_sessions: trajectories.len(),
            started,
            mode: "agent".into(),
            error: None,
        }
    } else if local_ready {
        WatcherInfo {
            doubao_home: home_str,
            desktop_detected: desktop.is_some(),
            agent_sessions: 0,
            started,
            mode: "local".into(),
            error: None,
        }
    } else {
        WatcherInfo {
            doubao_home: home_str,
            desktop_detected: desktop.is_some(),
            agent_sessions: 0,
            started,
            mode: "proxy".into(),
            error: None,
        }
    }
}

fn json_i64(v: Option<&Value>) -> Option<i64> {
    v.and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
        .filter(|n| *n >= 0)
}

fn json_str(v: Option<&Value>) -> Option<String> {
    v.and_then(|x| x.as_str()).and_then(empty_to_none)
}

/// 中英混排 Token 估算:
/// - CJK 表意文字与全角标点约 0.65 token/字(约 1.5 字/token)
/// - 英文/代码/JSON 字符约 0.25 token/字符(约 4 字符/token)
pub fn estimate_text_tokens(text: &str) -> i64 {
    if text.is_empty() {
        return 0;
    }
    let mut cjk = 0usize;
    let mut other = 0usize;
    for ch in text.chars() {
        let code = ch as u32;
        if (0x4E00..=0x9FFF).contains(&code)
            || (0x3400..=0x4DBF).contains(&code)
            || (0x3000..=0x303F).contains(&code)
            || (0xFF00..=0xFFEF).contains(&code)
        {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    let est = (cjk as f64 * 0.65 + other as f64 * 0.25).round() as i64;
    est.max(1)
}

fn estimate_message_tokens(v: &Value) -> i64 {
    let mut tokens = 0i64;
    if let Some(content) = v.get("content") {
        match content {
            Value::String(s) => tokens += estimate_text_tokens(s),
            Value::Null => {}
            other => {
                if let Ok(s) = serde_json::to_string(other) {
                    tokens += estimate_text_tokens(&s);
                }
            }
        }
    }
    if let Some(tc) = v.get("tool_calls") {
        if !tc.is_null() {
            if let Ok(s) = serde_json::to_string(tc) {
                tokens += estimate_text_tokens(&s);
            }
        }
    }
    if let Some(imgs) = v.get("image_link_list").and_then(|x| x.as_array()) {
        tokens += (imgs.len() as i64) * IMAGE_TOKENS_ESTIMATE;
    }
    tokens
}

/// 读取 `User Data/coding/snapshot/<uid>/<session_id>/<exec>/*.json` 中的起止时间戳(毫秒)。
fn session_time_bounds_ms(user_data_dir: &Path, session_id: &str) -> Option<(i64, i64)> {
    let snap_root = user_data_dir.join("coding").join("snapshot");
    let Ok(users) = std::fs::read_dir(&snap_root) else {
        return None;
    };
    let mut min_ms: Option<i64> = None;
    let mut max_ms: Option<i64> = None;
    for user_entry in users.flatten() {
        let conv_dir = user_entry.path().join(session_id);
        if !conv_dir.is_dir() {
            continue;
        }
        let Ok(execs) = std::fs::read_dir(&conv_dir) else {
            continue;
        };
        for exec_entry in execs.flatten() {
            let Ok(files) = std::fs::read_dir(exec_entry.path()) else {
                continue;
            };
            for file_entry in files.flatten() {
                let fp = file_entry.path();
                if fp.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                let Ok(raw) = std::fs::read_to_string(&fp) else {
                    continue;
                };
                let Ok(v) = serde_json::from_str::<Value>(&raw) else {
                    continue;
                };
                if let Some(ex) = v.get("execution") {
                    for key in ["startedAtMs", "endedAtMs"] {
                        if let Some(ts) = json_i64(ex.get(key)) {
                            if ts > 1_000_000_000_000 {
                                min_ms = Some(min_ms.map_or(ts, |m| m.min(ts)));
                                max_ms = Some(max_ms.map_or(ts, |m| m.max(ts)));
                            }
                        }
                    }
                }
            }
        }
    }
    match (min_ms, max_ms) {
        (Some(lo), Some(hi)) => Some((lo, hi)),
        _ => None,
    }
}

fn file_mtime_ms(path: &Path) -> Option<i64> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let dur = modified.duration_since(UNIX_EPOCH).ok()?;
    Some(dur.as_millis() as i64)
}

/// 增量扫描单个豆包 Agent 模式 `trajectory.jsonl` 并入库。
fn scan_trajectory_file(
    conn: &Connection,
    tf: &TrajectoryFile,
    cursor: &mut TrajectoryCursor,
) -> usize {
    let Ok(meta) = std::fs::metadata(&tf.path) else {
        return 0;
    };
    if meta.len() < cursor.offset {
        cursor.offset = 0;
        cursor.line_count = 0;
        cursor.pending_prompt_tokens = 0;
    }
    if meta.len() == cursor.offset {
        return 0;
    }
    let is_initial = cursor.offset == 0;
    let Ok(mut file) = File::open(&tf.path) else {
        return 0;
    };
    if file.seek(SeekFrom::Start(cursor.offset)).is_err() {
        return 0;
    }

    let mut reader = BufReader::new(file);
    let mut buf = String::new();
    // (line_no, prompt_tokens, completion_tokens)
    let mut pending_records: Vec<(usize, i64, i64)> = Vec::new();

    loop {
        buf.clear();
        match reader.read_line(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if !buf.ends_with('\n') {
                    // 写入未完成行, 等下一轮
                    break;
                }
                cursor.offset += n as u64;
                cursor.line_count += 1;
                let Ok(v) = serde_json::from_str::<Value>(buf.trim()) else {
                    continue;
                };
                // 若文件本身已包含官方 usage 字段, 优先走精确解析
                if v.get("usage").is_some() {
                    let tag = format!("traj_{}_{}", tf.session_id, tf.agent_id);
                    if let Some(mut rec) = parse_line_record(&buf, &tag, cursor.line_count) {
                        if rec.session_id.is_none() {
                            rec.session_id = Some(tf.session_id.clone());
                        }
                        let _ = crate::domain::records::insert(conn, &rec, None);
                    }
                    continue;
                }
                let role = v.get("role").and_then(|r| r.as_str()).unwrap_or("");
                let tok = estimate_message_tokens(&v);
                if role == "assistant" {
                    let prompt = cursor.pending_prompt_tokens;
                    cursor.pending_prompt_tokens = 0;
                    if prompt > 0 || tok > 0 {
                        pending_records.push((cursor.line_count, prompt, tok));
                    }
                } else if role == "user" || role == "tool" || role == "system" {
                    cursor.pending_prompt_tokens += tok;
                }
            }
            Err(_) => break,
        }
    }

    if pending_records.is_empty() {
        return 0;
    }

    let mtime_ms = file_mtime_ms(&tf.path);
    let bounds = if is_initial {
        session_time_bounds_ms(&tf.user_data_dir, &tf.session_id)
    } else {
        None
    };

    let total = pending_records.len();
    let mut added = 0usize;
    let use_tx = total > 1;
    if use_tx {
        let _ = conn.execute_batch("BEGIN IMMEDIATE");
    }

    for (idx, (line_no, prompt, completion)) in pending_records.into_iter().enumerate() {
        let ts_ms = if let Some((lo, hi)) = bounds {
            if total <= 1 || hi <= lo {
                hi
            } else {
                lo + ((hi - lo) as i128 * idx as i128 / (total as i128 - 1)) as i64
            }
        } else {
            mtime_ms.unwrap_or(0)
        };
        let recorded_at = if ts_ms > 0 {
            ms_to_rfc3339(ts_ms).unwrap_or_else(now_iso)
        } else {
            now_iso()
        };

        let rec = NewRecord {
            recorded_at,
            source: SOURCE.into(),
            provider_code: Some("doubao".into()),
            model_name: Some(AGENT_MODEL.into()),
            session_id: Some(tf.session_id.clone()),
            request_id: Some(format!(
                "doubao|traj|{}|{}|{}",
                tf.session_id, tf.agent_id, line_no
            )),
            prompt_tokens: Some(prompt),
            completion_tokens: Some(completion),
            cached_tokens: None,
            cost_usd: None,
            cost_source: None,
            project: None,
            tags: None,
            note: Some("豆包 Agent 模式轨迹估算(增量正文)".into()),
        };
        if let Ok(Some(_)) = crate::domain::records::insert(conn, &rec, None) {
            added += 1;
        }
    }

    if use_tx {
        let _ = conn.execute_batch("COMMIT");
    }
    added
}

fn parse_line_record(line: &str, file_tag: &str, line_no: usize) -> Option<NewRecord> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let usage = v.get("usage").unwrap_or(&v);
    let prompt = json_i64(usage.get("prompt_tokens"))
        .or_else(|| json_i64(usage.get("input_tokens")))
        .unwrap_or(0);
    let completion = json_i64(usage.get("completion_tokens"))
        .or_else(|| json_i64(usage.get("output_tokens")))
        .unwrap_or(0);
    if prompt <= 0 && completion <= 0 {
        return None;
    }
    let cached = json_i64(usage.get("cached_tokens"))
        .or_else(|| json_i64(usage.get("prompt_cache_hit_tokens")))
        .or_else(|| {
            usage
                .get("prompt_tokens_details")
                .and_then(|d| json_i64(d.get("cached_tokens")))
        })
        .or_else(|| {
            usage
                .get("input_tokens_details")
                .and_then(|d| json_i64(d.get("cached_tokens")))
        });

    let model = json_str(v.get("model")).or_else(|| json_str(v.get("model_name")));
    let req_id = json_str(v.get("request_id"))
        .or_else(|| json_str(v.get("id")))
        .map(|id| format!("doubao|{id}"))
        .or_else(|| Some(format!("doubao|{file_tag}|{line_no}")));

    let recorded_at = json_str(v.get("recorded_at"))
        .or_else(|| json_str(v.get("timestamp")))
        .or_else(|| {
            json_i64(v.get("created_at"))
                .or_else(|| json_i64(v.get("created")))
                .and_then(|ts| {
                    let ms = if ts > 1_000_000_000_000 { ts } else { ts * 1000 };
                    ms_to_rfc3339(ms)
                })
        })
        .unwrap_or_else(now_iso);

    Some(NewRecord {
        recorded_at,
        source: SOURCE.into(),
        provider_code: Some("doubao".into()),
        model_name: model,
        session_id: json_str(v.get("session_id")),
        request_id: req_id,
        prompt_tokens: Some(prompt),
        completion_tokens: Some(completion),
        cached_tokens: cached,
        cost_usd: None,
        cost_source: None,
        project: json_str(v.get("project")).or_else(|| json_str(v.get("cwd"))),
        tags: None,
        note: Some("豆包本地日志自动检测".into()),
    })
}

fn scan_jsonl_file(
    conn: &Connection,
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
        .unwrap_or("doubao")
        .to_string();
    let mut reader = BufReader::new(file);
    let mut buf = String::new();
    let mut added = 0usize;

    loop {
        buf.clear();
        match reader.read_line(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if !buf.ends_with('\n') {
                    // 写入未完成行, 等下一轮
                    break;
                }
                *offset += n as u64;
                *line_count += 1;
                if let Some(rec) = parse_line_record(&buf, &file_tag, *line_count) {
                    if let Ok(Some(_)) = crate::domain::records::insert(conn, &rec, None) {
                        added += 1;
                    }
                }
            }
            Err(_) => break,
        }
    }
    added
}

/// 扫描指定 homes 下的全部豆包本地数据(Agent 轨迹 + 明文用量 JSONL), 供后台循环与测试共用。
fn scan_homes_once(
    conn: &Connection,
    homes: &[PathBuf],
    jsonl_offsets: &mut HashMap<PathBuf, (u64, usize)>,
    traj_cursors: &mut HashMap<PathBuf, TrajectoryCursor>,
) -> usize {
    let mut added = 0usize;

    // 1) 豆包桌面端 Agent 模式 trajectory.jsonl
    for tf in collect_agent_trajectories(homes) {
        let cur = traj_cursors.entry(tf.path.clone()).or_default();
        added += scan_trajectory_file(conn, &tf, cur);
    }

    // 2) 明文用量 JSONL (sessions/usage/logs)
    for dir in collect_jsonl_dirs(homes) {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for entry in rd.flatten() {
                let path = entry.path();
                if !path.is_file()
                    || !path
                        .extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("jsonl"))
                {
                    continue;
                }
                let (off, lines) = jsonl_offsets.entry(path.clone()).or_insert((0, 0));
                added += scan_jsonl_file(conn, &path, off, lines);
            }
        }
    }

    added
}

/// 启动后台检测线程(每 poll_ms 扫描一次豆包 Agent 轨迹与明文 JSONL)。
pub fn start_watcher(
    conn: Arc<Mutex<Connection>>,
    poll_ms: u64,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("doubao-watcher".into())
        .spawn(move || {
            let mut jsonl_offsets: HashMap<PathBuf, (u64, usize)> = HashMap::new();
            let mut traj_cursors: HashMap<PathBuf, TrajectoryCursor> = HashMap::new();
            while !stop.load(Ordering::Relaxed) {
                let homes = candidate_homes();
                if let Ok(guard) = conn.lock() {
                    let _ = scan_homes_once(&guard, &homes, &mut jsonl_offsets, &mut traj_cursors);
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
        .map_err(|e| format!("豆包检测线程启动失败: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn test_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();
        conn
    }

    #[test]
    fn estimates_cjk_and_ascii_tokens() {
        assert_eq!(estimate_text_tokens(""), 0);
        // 10 个中文字符 → round(6.5) = 7
        assert_eq!(estimate_text_tokens("你好世界测试豆包统计"), 7);
        // 40 个 ASCII 字符 → round(10.0) = 10
        assert_eq!(estimate_text_tokens("0123456789012345678901234567890123456789"), 10);
    }

    #[test]
    fn scans_agent_trajectory_incrementally_with_snapshot_timestamps() {
        let dir = tempfile::tempdir().unwrap();
        let ud = dir.path().join("User Data");
        let traj_dir = ud
            .join("Default")
            .join(".doubao")
            .join("agent_mode")
            .join("workspace")
            .join(".sessions")
            .join("38457525415276034")
            .join("agents")
            .join("m_test01")
            .join("system");
        std::fs::create_dir_all(&traj_dir).unwrap();
        let traj_path = traj_dir.join("trajectory.jsonl");

        // 写入两条执行轮次(含 tool 与 image_link_list)
        let mut f = File::create(&traj_path).unwrap();
        writeln!(f, r#"{{"role":"user","content":"帮我写一个快速排序函数"}}"#).unwrap();
        writeln!(
            f,
            r#"{{"role":"assistant","content":"好的，我先查看文件。","tool_calls":[{{"id":"c1","function":{{"name":"read_file","arguments":"{{\"path\":\"a.rs\"}}"}}}}]}}"#
        )
        .unwrap();
        writeln!(
            f,
            r#"{{"role":"tool","tool_call_id":"c1","content":"fn main() {{}}","image_link_list":["https://img.example/1.png"]}}"#
        )
        .unwrap();
        writeln!(
            f,
            r#"{{"role":"assistant","content":"已经帮你写好了快速排序。"}}"#
        )
        .unwrap();
        drop(f);

        // 写入对应 coding/snapshot 时间范围
        let snap_dir = ud
            .join("coding")
            .join("snapshot")
            .join("2689828965593500")
            .join("38457525415276034")
            .join("exec-1");
        std::fs::create_dir_all(&snap_dir).unwrap();
        std::fs::write(
            snap_dir.join("a1.json"),
            r#"{"execution":{"startedAtMs":1796210387000,"endedAtMs":1796212233000}}"#,
        )
        .unwrap();

        let conn = test_db();
        let homes = vec![dir.path().to_path_buf()];
        let mut j_off = HashMap::new();
        let mut t_cur = HashMap::new();

        let n1 = scan_homes_once(&conn, &homes, &mut j_off, &mut t_cur);
        assert_eq!(n1, 2, "两轮 assistant 应生成 2 条记录");

        // 再次扫描不重复入库
        let n2 = scan_homes_once(&conn, &homes, &mut j_off, &mut t_cur);
        assert_eq!(n2, 0, "无新增行不应重复入库");

        // 校验时间戳落入 snapshot 区间且第二条包含图片估算
        let rows: Vec<(String, String, i64, i64)> = conn
            .prepare(
                "SELECT recorded_at, model_name, prompt_tokens, completion_tokens
                 FROM usage_record WHERE source='doubao' ORDER BY id",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].1, AGENT_MODEL);
        assert!(rows[0].0.starts_with("2026-12-02T"), "got {}", rows[0].0);
        assert!(rows[1].2 >= IMAGE_TOKENS_ESTIMATE, "第二轮应含图片估算");

        // 追加第三轮(增量扫描)
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&traj_path)
            .unwrap();
        writeln!(f, r#"{{"role":"user","content":"再补充一下单元测试"}}"#).unwrap();
        writeln!(f, r#"{{"role":"assistant","content":"已补充测试。"}}"#).unwrap();
        drop(f);

        let n3 = scan_homes_once(&conn, &homes, &mut j_off, &mut t_cur);
        assert_eq!(n3, 1, "增量追加 1 轮应只新增 1 条记录");
    }

    #[test]
    fn scans_plain_usage_jsonl() {
        let dir = tempfile::tempdir().unwrap();
        let usage_dir = dir.path().join("usage");
        std::fs::create_dir_all(&usage_dir).unwrap();
        std::fs::write(
            usage_dir.join("ark.jsonl"),
            "{\"id\":\"req-1\",\"model\":\"doubao-seed-1-6\",\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":50,\"prompt_tokens_details\":{\"cached_tokens\":20}}}\n",
        )
        .unwrap();

        let conn = test_db();
        let homes = vec![dir.path().to_path_buf()];
        let mut j_off = HashMap::new();
        let mut t_cur = HashMap::new();

        let n = scan_homes_once(&conn, &homes, &mut j_off, &mut t_cur);
        assert_eq!(n, 1);
        let (p, c, cached): (i64, i64, i64) = conn
            .query_row(
                "SELECT prompt_tokens, completion_tokens, COALESCE(cached_tokens,0) FROM usage_record WHERE source='doubao'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((p, c, cached), (100, 50, 20));
    }

    /// 手动真实数据验证: 用本机真实 %LOCALAPPDATA%\Doubao 数据跑一遍临时库(不碰应用库)。
    /// 运行: `cargo test --lib scan_real_doubao_home -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn scan_real_doubao_home() {
        let homes = candidate_homes();
        let trajs = collect_agent_trajectories(&homes);
        println!("discovered {} trajectory files:", trajs.len());
        for t in &trajs {
            println!("  session={} agent={} path={}", t.session_id, t.agent_id, t.path.display());
        }
        let conn = test_db();
        let mut j_off = HashMap::new();
        let mut t_cur = HashMap::new();
        let added = scan_homes_once(&conn, &homes, &mut j_off, &mut t_cur);
        let added2 = scan_homes_once(&conn, &homes, &mut j_off, &mut t_cur);
        let (cnt, prompt, comp, total): (i64, i64, i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(prompt_tokens),0), COALESCE(SUM(completion_tokens),0), COALESCE(SUM(total_tokens),0)
                 FROM usage_record WHERE source='doubao'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        println!(
            "scan1={added}, scan2={added2} (idempotent), total_rows={cnt}, prompt={prompt}, completion={comp}, total={total}"
        );
        assert_eq!(added2, 0);
    }
}
