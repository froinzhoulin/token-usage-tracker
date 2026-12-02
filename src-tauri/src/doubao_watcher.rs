//! 豆包(Doubao) 本机检测器。
//!
//! 1) 自动定位本机豆包目录(`DOUBAO_HOME`、`%LOCALAPPDATA%\Doubao`、`%APPDATA%\Doubao`、`~/Doubao`、`~/.doubao`);
//! 2) 若目录下存在明文用量 JSONL(`sessions/*.jsonl`、`usage/*.jsonl`), 自动增量扫描入库(`source = "doubao"`);
//! 3) 若仅检测到豆包桌面端(其 `User Data/sdk_storage/*/im.db` 为加密库, 无法只读明文),
//!    向前端报告已检测到桌面端并引导使用本地透明代理 `http://127.0.0.1:<port>/doubao` 采集火山方舟 API 用量。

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
use crate::watcher_support::{empty_to_none, ms_to_rfc3339, now_iso};

pub const DEFAULT_POLL_MS: u64 = 3000;
pub const SOURCE: &str = "doubao";

#[derive(Clone, serde::Serialize)]
pub struct WatcherInfo {
    pub doubao_home: String,
    pub desktop_detected: bool,
    pub started: bool,
    pub mode: String, // "local" | "proxy" | "none"
    pub error: Option<String>,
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
    let desktop = has_desktop_install(&homes);
    let local_ready = has_any_jsonl(&jsonl_dirs);

    let home_str = desktop
        .as_ref()
        .or_else(|| homes.iter().find(|h| h.exists()))
        .or_else(|| homes.first())
        .map(|p| p.display().to_string())
        .unwrap_or_default();

    if let Some(e) = start_error {
        return WatcherInfo {
            doubao_home: home_str,
            desktop_detected: desktop.is_some(),
            started: false,
            mode: "none".into(),
            error: Some(e.to_string()),
        };
    }

    if local_ready {
        WatcherInfo {
            doubao_home: home_str,
            desktop_detected: desktop.is_some(),
            started,
            mode: "local".into(),
            error: None,
        }
    } else if desktop.is_some() {
        WatcherInfo {
            doubao_home: home_str,
            desktop_detected: true,
            started,
            mode: "proxy".into(),
            error: None,
        }
    } else {
        WatcherInfo {
            doubao_home: home_str,
            desktop_detected: false,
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

/// 启动后台检测线程(每 poll_ms 扫描一次明文 JSONL)。
pub fn start_watcher(
    conn: Arc<Mutex<Connection>>,
    poll_ms: u64,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("doubao-watcher".into())
        .spawn(move || {
            let mut offsets: HashMap<PathBuf, (u64, usize)> = HashMap::new();
            while !stop.load(Ordering::Relaxed) {
                let homes = candidate_homes();
                let dirs = collect_jsonl_dirs(&homes);
                for dir in dirs {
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
                            let (off, lines) = offsets.entry(path.clone()).or_insert((0, 0));
                            if let Ok(guard) = conn.lock() {
                                let _ = scan_jsonl_file(&guard, &path, off, lines);
                            }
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
        .map_err(|e| format!("豆包检测线程启动失败: {e}"))?;
    Ok(())
}
