//! Antigravity 本机用量自动检测器。
//!
//! 增量扫描 `~/.gemini/antigravity/brain/<conversation_id>/.system_generated/logs/transcript.jsonl`
//! (可用 `ANTIGRAVITY_HOME` 覆盖根目录):
//! - 每条 `source = "MODEL"` / 含 `input_tokens` 或 `output_tokens` 的记录代表一次真实模型调用;
//! - 经实测 `input_tokens` 为未命中缓存的输入 token, `cache_read_tokens` 为缓存命中输入 token,
//!   故入库口径为:
//!     `prompt_tokens = input_tokens + cache_read_tokens`
//!     `cached_tokens = cache_read_tokens`
//!     `completion_tokens = output_tokens`
//! - 按 `antigravity|<conversation_id>|<step_index>` 去重, 重启不重复计数。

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
use crate::watcher_support::{empty_to_none, now_iso};

pub const DEFAULT_POLL_MS: u64 = 3000;
pub const SOURCE: &str = "antigravity";

#[derive(Clone, serde::Serialize)]
pub struct WatcherInfo {
    pub home: String,
    pub transcript_count: usize,
    pub started: bool,
    pub error: Option<String>,
}

fn push_unique(out: &mut Vec<PathBuf>, p: PathBuf) {
    if !out.contains(&p) {
        out.push(p);
    }
}

fn candidate_homes() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for key in ["ANTIGRAVITY_HOME", "ANTIGRAVITY_DATA"] {
        if let Ok(v) = std::env::var(key) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                push_unique(&mut out, PathBuf::from(trimmed));
            }
        }
    }
    if let Some(home) = dirs::home_dir() {
        push_unique(&mut out, home.join(".gemini").join("antigravity"));
    }
    out
}

fn collect_transcripts(homes: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for h in homes {
        let brain = if h.join("brain").is_dir() {
            h.join("brain")
        } else {
            h.clone()
        };
        let Ok(entries) = std::fs::read_dir(&brain) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let conv_id = entry.file_name().to_string_lossy().to_string();
            let logs_dir = dir.join(".system_generated").join("logs");
            let primary = logs_dir.join("transcript.jsonl");
            let fallback = logs_dir.join("transcript_full.jsonl");
            let chosen = if primary.is_file() {
                Some(primary)
            } else if fallback.is_file() {
                Some(fallback)
            } else {
                None
            };
            if let Some(p) = chosen {
                if !seen.contains(&p) {
                    seen.push(p.clone());
                    out.push((conv_id, p));
                }
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

pub fn info(started: bool, start_error: Option<&str>) -> WatcherInfo {
    let homes = candidate_homes();
    let transcripts = collect_transcripts(&homes);
    let home_str = homes
        .iter()
        .find(|h| h.join("brain").is_dir() || h.exists())
        .or_else(|| homes.first())
        .map(|p| p.display().to_string())
        .unwrap_or_default();

    if let Some(e) = start_error {
        return WatcherInfo {
            home: home_str,
            transcript_count: transcripts.len(),
            started: false,
            error: Some(e.to_string()),
        };
    }

    if transcripts.is_empty() && !homes.iter().any(|h| h.join("brain").is_dir()) {
        return WatcherInfo {
            home: home_str,
            transcript_count: 0,
            started: false,
            error: Some("未找到 ~/.gemini/antigravity/brain 目录".into()),
        };
    }

    WatcherInfo {
        home: home_str,
        transcript_count: transcripts.len(),
        started,
        error: None,
    }
}

fn json_i64(v: Option<&Value>) -> Option<i64> {
    v.and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
        .filter(|n| *n >= 0)
}

fn infer_provider(model: Option<&str>) -> Option<String> {
    let m = model?.to_ascii_lowercase();
    if m.starts_with("gemini") || m.starts_with("gemma") {
        Some("google".into())
    } else if m.starts_with("claude") {
        Some("anthropic".into())
    } else if m.starts_with("gpt-") || m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4") {
        Some("openai".into())
    } else if m.starts_with("deepseek") {
        Some("deepseek".into())
    } else {
        None
    }
}

fn parse_line(line: &str, conv_id: &str, line_no: usize) -> Option<NewRecord> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let input = json_i64(v.get("input_tokens")).unwrap_or(0);
    let cache_read = json_i64(v.get("cache_read_tokens")).unwrap_or(0);
    let output = json_i64(v.get("output_tokens")).unwrap_or(0);
    if input <= 0 && cache_read <= 0 && output <= 0 {
        return None;
    }

    let prompt = input + cache_read;
    let cached = if cache_read > 0 { Some(cache_read) } else { None };
    let model = v.get("model").and_then(|x| x.as_str()).and_then(empty_to_none);
    let step = json_i64(v.get("step_index"))
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("L{line_no}"));
    let recorded_at = v
        .get("created_at")
        .and_then(|x| x.as_str())
        .and_then(empty_to_none)
        .unwrap_or_else(now_iso);

    Some(NewRecord {
        recorded_at,
        source: SOURCE.into(),
        provider_code: infer_provider(model.as_deref()),
        model_name: model,
        session_id: Some(conv_id.to_string()),
        request_id: Some(format!("antigravity|{conv_id}|{step}")),
        prompt_tokens: Some(prompt),
        completion_tokens: Some(output),
        cached_tokens: cached,
        cost_usd: None,
        cost_source: None,
        project: None,
        tags: None,
        note: None,
    })
}

fn scan_transcript_file(
    conn: &Connection,
    conv_id: &str,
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
                if let Some(rec) = parse_line(&buf, conv_id, *line_count) {
                    batch.push(rec);
                }
            }
            Err(_) => break,
        }
    }

    if batch.is_empty() {
        return 0;
    }

    let use_tx = batch.len() > 1;
    if use_tx {
        let _ = conn.execute_batch("BEGIN IMMEDIATE");
    }
    let mut added = 0usize;
    for rec in &batch {
        if let Ok(Some(_)) = crate::domain::records::insert(conn, rec, None) {
            added += 1;
        }
    }
    if use_tx {
        let _ = conn.execute_batch("COMMIT");
    }
    added
}

fn scan_homes_once(
    conn: &Connection,
    homes: &[PathBuf],
    offsets: &mut HashMap<PathBuf, (u64, usize)>,
) -> usize {
    let mut added = 0usize;
    for (conv_id, path) in collect_transcripts(homes) {
        let (off, lines) = offsets.entry(path.clone()).or_insert((0, 0));
        added += scan_transcript_file(conn, &conv_id, &path, off, lines);
    }
    added
}

pub fn start_watcher(
    conn: Arc<Mutex<Connection>>,
    poll_ms: u64,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("antigravity-watcher".into())
        .spawn(move || {
            let mut offsets: HashMap<PathBuf, (u64, usize)> = HashMap::new();
            while !stop.load(Ordering::Relaxed) {
                let homes = candidate_homes();
                if let Ok(guard) = conn.lock() {
                    let _ = scan_homes_once(&guard, &homes, &mut offsets);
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
        .map_err(|e| format!("Antigravity 检测线程启动失败: {e}"))?;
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
    fn scans_transcript_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir
            .path()
            .join("brain")
            .join("conv-abc")
            .join(".system_generated")
            .join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        let p = logs.join("transcript.jsonl");
        let mut f = File::create(&p).unwrap();
        writeln!(f, r#"{{"step_index":0,"source":"SYSTEM","type":"SYSTEM_MESSAGE","created_at":"2026-12-01T00:00:00Z","content":"hi"}}"#).unwrap();
        writeln!(f, r#"{{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-12-01T00:00:05Z","model":"gemini-4-neon","input_tokens":4000,"cache_read_tokens":6000,"output_tokens":500}}"#).unwrap();
        drop(f);

        let conn = test_db();
        let homes = vec![dir.path().to_path_buf()];
        let mut offsets = HashMap::new();
        assert_eq!(scan_homes_once(&conn, &homes, &mut offsets), 1);
        assert_eq!(scan_homes_once(&conn, &homes, &mut offsets), 0);

        let (prov, model, prompt, comp, cached): (String, String, i64, i64, i64) = conn
            .query_row(
                "SELECT provider_code, model_name, prompt_tokens, completion_tokens, cached_tokens FROM usage_record WHERE source='antigravity'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(prov, "google");
        assert_eq!(model, "gemini-4-neon");
        assert_eq!((prompt, comp, cached), (10000, 500, 6000));
    }

    #[test]
    #[ignore]
    fn scan_real_antigravity_home() {
        let homes = candidate_homes();
        let trajs = collect_transcripts(&homes);
        println!("discovered {} Antigravity transcripts", trajs.len());
        let conn = test_db();
        let mut offsets = HashMap::new();
        let n1 = scan_homes_once(&conn, &homes, &mut offsets);
        let n2 = scan_homes_once(&conn, &homes, &mut offsets);
        let (cnt, prompt, comp, cached): (i64, i64, i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(prompt_tokens),0), COALESCE(SUM(completion_tokens),0), COALESCE(SUM(cached_tokens),0)
                 FROM usage_record WHERE source='antigravity'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        println!("scan1={n1}, scan2={n2}, rows={cnt}, prompt={prompt}, completion={comp}, cached={cached}");
        assert_eq!(n2, 0);
    }
}
