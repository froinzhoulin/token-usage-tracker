//! 本机 SQLite 检测器共用的只读连接、文件指纹与时间转换工具。

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

/// 文件指纹(db 与其 `-wal`): 用于跳过"文件没变"的轮询。
pub type FileStamp = (u64, u64, u64, u64);

fn one_file(p: &Path) -> (u64, u64) {
    match std::fs::metadata(p) {
        Ok(m) => {
            let t = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            (m.len(), t)
        }
        Err(_) => (0, 0),
    }
}

pub fn stamp(db: &Path) -> FileStamp {
    let (dl, dt) = one_file(db);
    let mut wal = db.as_os_str().to_os_string();
    wal.push("-wal");
    let (wl, wt) = one_file(Path::new(&wal));
    (dl, dt, wl, wt)
}

/// 只读打开 SQLite。
///
/// WAL 库在写入方退出、`-shm` 被回收后只读打开可能被拒(SQLITE_CANTOPEN);
/// 此时退化为普通打开 —— 调用方依然只执行 SELECT, 不会改动数据源。
pub fn open_readonly(path: &Path) -> rusqlite::Result<Connection> {
    let conn = match Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        Ok(c) => c,
        Err(_) => Connection::open(path)?,
    };
    let _ = conn.busy_timeout(Duration::from_millis(1500));
    Ok(conn)
}

pub fn has_table(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |_| Ok(()),
    )
    .is_ok()
}

/// 毫秒 epoch → 固定宽度 UTC ISO8601。非法值返回 None。
pub fn ms_to_rfc3339(ms: i64) -> Option<String> {
    if ms <= 0 {
        return None;
    }
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn empty_to_none(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}
