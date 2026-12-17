use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::domain::price;

/// 应用持有的 SQLite 连接（单写者多读者由调用方保证）。
/// 内部 Arc 包装, 供 collector 后台线程共享同一连接。
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    pub path: PathBuf,
}

impl Db {
    pub fn new(conn: Connection, path: PathBuf) -> Self {
        Self { conn: Arc::new(Mutex::new(conn)), path }
    }

    pub fn lock(&self) -> std::sync::LockResult<MutexGuard<'_, Connection>> {
        self.conn.lock()
    }

    /// 返回共享连接句柄(供后台线程使用)。
    pub fn shared(&self) -> Arc<Mutex<Connection>> {
        Arc::clone(&self.conn)
    }
}

/// 打开（或创建）数据库并设置连接级 PRAGMA。
pub fn open(path: &std::path::Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "busy_timeout", "5000")?;
    Ok(conn)
}

/// 当前 schema 版本。每次结构变更 +1，并在 migrate 中追加增量脚本。
pub const SCHEMA_VERSION: u32 = 9;

/// 执行增量迁移并 seed 内置价格库。返回迁移后的版本号。
pub fn migrate(conn: &Connection) -> rusqlite::Result<u32> {
    let current: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;

    if current < 1 {
        conn.execute_batch(
            r#"
            -- 键值设置(展示币种/汇率等)
            CREATE TABLE IF NOT EXISTS kv_settings (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            "#,
        )?;
    }

    if current < 2 {
        conn.execute_batch(
            r#"
            -- 厂商
            CREATE TABLE IF NOT EXISTS provider (
                id   INTEGER PRIMARY KEY,
                code TEXT UNIQUE NOT NULL,
                name TEXT NOT NULL
            );

            -- 模型
            CREATE TABLE IF NOT EXISTS model (
                id          INTEGER PRIMARY KEY,
                provider_id INTEGER NOT NULL REFERENCES provider(id),
                name        TEXT NOT NULL,
                builtin     INTEGER NOT NULL DEFAULT 1,
                UNIQUE(provider_id, name)
            );

            -- 单价: 以 currency(默认USD/1M tokens) 计价;
            -- 同一模型允许 builtin 与 custom 两行, custom 优先
            CREATE TABLE IF NOT EXISTS price (
                id                 INTEGER PRIMARY KEY,
                model_id           INTEGER NOT NULL REFERENCES model(id),
                currency           TEXT NOT NULL DEFAULT 'USD',
                input_per_mtok     REAL NOT NULL,
                output_per_mtok    REAL NOT NULL,
                cached_input_per_mtok REAL,
                source             TEXT NOT NULL DEFAULT 'builtin',  -- builtin|custom
                updated_at         TEXT NOT NULL DEFAULT (datetime('now')),
                UNIQUE(model_id, currency, source)
            );

            -- 导入批次 (先于 usage_record 建立, 供其外键引用)
            CREATE TABLE IF NOT EXISTS import_batch (
                id           INTEGER PRIMARY KEY,
                file_name    TEXT,
                imported_at  TEXT NOT NULL DEFAULT (datetime('now')),
                total_rows   INTEGER NOT NULL DEFAULT 0,
                ok_rows      INTEGER NOT NULL DEFAULT 0,
                failed_rows  INTEGER NOT NULL DEFAULT 0,
                mapping_json TEXT
            );

            -- 用量明细(核心)
            CREATE TABLE IF NOT EXISTS usage_record (
                id              INTEGER PRIMARY KEY,
                recorded_at     TEXT NOT NULL,               -- ISO8601 UTC
                source          TEXT NOT NULL,               -- import_csv|import_json|manual|live
                batch_id        INTEGER REFERENCES import_batch(id),
                provider_code   TEXT,
                model_name      TEXT,
                session_id      TEXT,
                request_id      TEXT,
                prompt_tokens   INTEGER,
                completion_tokens INTEGER,
                cached_tokens   INTEGER,
                total_tokens    INTEGER,
                cost_usd        REAL,                        -- 统一换算为 USD
                cost_currency   TEXT NOT NULL DEFAULT 'USD', -- 原始/换算币种标注
                cost_source     TEXT,                        -- official|computed|manual
                project         TEXT,
                tags            TEXT,                        -- JSON 数组字符串
                note            TEXT,
                created_at      TEXT NOT NULL DEFAULT (datetime('now'))
            );

            -- 去重键: 导入时基于 request_id / (recorded_at+model+token 指纹)
            CREATE UNIQUE INDEX IF NOT EXISTS idx_usage_dedup
                ON usage_record(request_id) WHERE request_id IS NOT NULL AND request_id <> '';
            CREATE INDEX IF NOT EXISTS idx_usage_time   ON usage_record(recorded_at);
            CREATE INDEX IF NOT EXISTS idx_usage_model  ON usage_record(provider_code, model_name);
            CREATE INDEX IF NOT EXISTS idx_usage_project ON usage_record(project);

            -- 预算 (M2 使用, 先建结构)
            CREATE TABLE IF NOT EXISTS budget (
                id             INTEGER PRIMARY KEY,
                name           TEXT NOT NULL,
                scope          TEXT NOT NULL DEFAULT 'global', -- global|project|tag|provider
                scope_value    TEXT,
                period         TEXT NOT NULL DEFAULT 'month',   -- day|month|custom
                period_start   TEXT,
                period_end     TEXT,
                limit_type     TEXT NOT NULL,                   -- tokens|cost_usd
                limit_value    REAL NOT NULL,
                thresholds_json TEXT,
                active         INTEGER NOT NULL DEFAULT 1
            );
            "#,
        )?;
    }

    if current < 3 {
        // 修正 Claude Code 检测器的历史写入错误:
        // 早期版本把模型名同时写进 provider_code, 导致明细渲染成
        // "MiniMax-M3 MiniMax-M3"(厂商与模型重复), 并把模型名当成一家厂商计数。
        // 只清理 claude_code 来源中 "provider_code 与 model_name 完全相同" 的行,
        // 不触碰其它来源的数据。
        conn.execute(
            "UPDATE usage_record
                SET provider_code = NULL
              WHERE source = 'claude_code'
                AND provider_code IS NOT NULL
                AND provider_code = model_name",
            [],
        )?;
    }

    if current < 4 {
        // 累计型来源(如 Hermes Agent)的水位线。
        //
        // 这类软件存的是"按 (会话,模型,厂商) 聚合的累计计数", 没有逐次调用明细,
        // 靠文件偏移量无法增量读取。这里记住每个分组上一次已入库的累计值,
        // 下次扫描只入库差额 —— 水位线落在应用库里, 所以应用重启后依然
        // 不会重复计数; 应用未运行期间的用量会在下次扫描时一次性补齐。
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS source_cursor (
                source             TEXT NOT NULL,          -- 检测通道, 如 hermes
                scope              TEXT NOT NULL,          -- 数据源实例(如具体 state.db 路径)
                group_key          TEXT NOT NULL,          -- 会话|模型|厂商
                input_tokens       INTEGER NOT NULL DEFAULT 0,
                output_tokens      INTEGER NOT NULL DEFAULT 0,
                cache_read_tokens  INTEGER NOT NULL DEFAULT 0,
                cache_write_tokens INTEGER NOT NULL DEFAULT 0,
                reasoning_tokens   INTEGER NOT NULL DEFAULT 0,
                cost_usd           REAL    NOT NULL DEFAULT 0,
                updated_at         TEXT    NOT NULL DEFAULT (datetime('now')),
                PRIMARY KEY (source, scope, group_key)
            );
            "#,
        )?;
    }

    if current < 5 {
        // v2.0 反向代理网关核心表: 上游渠道 / 路由规则 / 虚拟 Key / 实时请求日志
        conn.execute_batch(
            r#"
            -- 上游渠道（支持托管加密 API Key 或留空透传客户端 Key）
            CREATE TABLE IF NOT EXISTS proxy_channel (
                id                 INTEGER PRIMARY KEY,
                name               TEXT NOT NULL,
                slug               TEXT UNIQUE NOT NULL,          -- 前缀路由标识, 如 deepseek / anthropic / doubao
                protocol           TEXT NOT NULL DEFAULT 'openai',-- openai | anthropic | gemini
                base_url           TEXT NOT NULL,
                api_key_enc        TEXT,                          -- 加密后的上游 API Key (NULL 表示透传客户端 Key)
                key_hint           TEXT,                          -- 脱敏提示, 如 sk-ab...1234
                provider_code      TEXT,                          -- 归因厂商代码, 如 deepseek / openai / anthropic
                priority           INTEGER NOT NULL DEFAULT 100,  -- 越小优先级越高
                weight             INTEGER NOT NULL DEFAULT 1,
                enabled            INTEGER NOT NULL DEFAULT 1,
                timeout_secs       INTEGER NOT NULL DEFAULT 120,
                extra_headers_json TEXT,                          -- JSON 对象, 附加请求头
                models_json        TEXT,                          -- JSON 数组, 支持的模型列表(展示/参考)
                created_at         TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at         TEXT NOT NULL DEFAULT (datetime('now'))
            );

            -- 路由与模型映射规则
            CREATE TABLE IF NOT EXISTS proxy_route (
                id                       INTEGER PRIMARY KEY,
                name                     TEXT NOT NULL,
                match_type               TEXT NOT NULL,           -- prefix | model_exact | model_glob
                match_pattern            TEXT NOT NULL,           -- 如 /p/deepseek | claude-sonnet-4-5 | deepseek-*
                target_channel_id        INTEGER NOT NULL REFERENCES proxy_channel(id) ON DELETE CASCADE,
                fallback_channel_ids_json TEXT,                   -- JSON 数组 [channel_id, ...]
                rewrite_model            TEXT,                    -- 可选: 重写转发给上游的 model 名
                priority                 INTEGER NOT NULL DEFAULT 100,
                enabled                  INTEGER NOT NULL DEFAULT 1,
                created_at               TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at               TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE INDEX IF NOT EXISTS idx_proxy_route_prio ON proxy_route(enabled, priority, id);

            -- 本地虚拟 Key（用于多客户端归因、局域网鉴权、独立限流与预算风控）
            CREATE TABLE IF NOT EXISTS proxy_virtual_key (
                id                 INTEGER PRIMARY KEY,
                name               TEXT NOT NULL,
                key_hash           TEXT UNIQUE NOT NULL,          -- SHA-256 hex
                key_prefix         TEXT NOT NULL,                 -- 展示前缀, 如 sk-tut-a1b2...
                source_tag         TEXT NOT NULL DEFAULT 'proxy', -- 写入 usage_record.source
                project            TEXT,                          -- 写入 usage_record.project
                enabled            INTEGER NOT NULL DEFAULT 1,
                rpm_limit          INTEGER,                       -- 每分钟最大请求数 (NULL = 不限)
                daily_budget_usd   REAL,                          -- 日预算上限 USD (NULL = 不限)
                monthly_budget_usd REAL,                          -- 月预算上限 USD (NULL = 不限)
                budget_action      TEXT NOT NULL DEFAULT 'warn',  -- warn | block
                created_at         TEXT NOT NULL DEFAULT (datetime('now')),
                last_used_at       TEXT
            );

            -- 实时代理请求日志（元数据默认落盘, 请求/响应正文仅在开启抓包时记录）
            CREATE TABLE IF NOT EXISTS proxy_request_log (
                id                  INTEGER PRIMARY KEY,
                request_id          TEXT NOT NULL,
                recorded_at         TEXT NOT NULL,
                virtual_key_id      INTEGER,
                virtual_key_name    TEXT,
                client_protocol     TEXT NOT NULL,                -- openai | anthropic | gemini
                upstream_protocol   TEXT NOT NULL,                -- openai | anthropic | gemini
                translated          INTEGER NOT NULL DEFAULT 0,   -- 是否发生了跨协议转换
                channel_id          INTEGER,
                channel_name        TEXT,
                requested_model     TEXT,
                actual_model        TEXT,
                status_code         INTEGER NOT NULL,
                is_stream           INTEGER NOT NULL DEFAULT 0,
                ttft_ms             INTEGER,                      -- 首字延迟 (毫秒)
                total_ms            INTEGER NOT NULL DEFAULT 0,   -- 总耗时 (毫秒)
                prompt_tokens       INTEGER,
                completion_tokens   INTEGER,
                cached_tokens       INTEGER,
                cost_usd            REAL,
                error_message       TEXT,
                failover_trace_json TEXT,                         -- JSON 数组记录重试/切换轨迹
                req_body            TEXT,                         -- 可选抓包正文(已脱敏截断)
                resp_body           TEXT                          -- 可选抓包正文(已脱敏截断)
            );
            CREATE INDEX IF NOT EXISTS idx_proxy_log_time ON proxy_request_log(recorded_at DESC);
            CREATE INDEX IF NOT EXISTS idx_proxy_log_status ON proxy_request_log(status_code);
            CREATE INDEX IF NOT EXISTS idx_proxy_log_vkey ON proxy_request_log(virtual_key_id);
            "#,
        )?;
    }

    if current < 6 {
        // v2.2: 虚拟 Key 模型白名单列（NULL 或空数组 = 不限，支持通配符）
        let has_col: bool = conn
            .prepare("PRAGMA table_info(proxy_virtual_key)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .any(|name| name == "allowed_models_json");
        if !has_col {
            conn.execute(
                "ALTER TABLE proxy_virtual_key ADD COLUMN allowed_models_json TEXT",
                [],
            )?;
        }
    }

    if current < 7 {
        // v2.3: 虚拟 Key 允许渠道白名单 + 路由负载均衡策略 (failover | weighted)
        let has_ch_col: bool = conn
            .prepare("PRAGMA table_info(proxy_virtual_key)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .any(|name| name == "allowed_channel_ids_json");
        if !has_ch_col {
            conn.execute(
                "ALTER TABLE proxy_virtual_key ADD COLUMN allowed_channel_ids_json TEXT",
                [],
            )?;
        }
        let has_lb_col: bool = conn
            .prepare("PRAGMA table_info(proxy_route)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .any(|name| name == "lb_strategy");
        if !has_lb_col {
            conn.execute(
                "ALTER TABLE proxy_route ADD COLUMN lb_strategy TEXT NOT NULL DEFAULT 'failover'",
                [],
            )?;
        }
    }

    if current < 8 {
        // v2.4: 路由组 —— 若干「渠道 + 模型」的有序集合，Agent 只需填组名
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS proxy_group (
                id          INTEGER PRIMARY KEY,
                name        TEXT NOT NULL,
                slug        TEXT UNIQUE NOT NULL,
                description TEXT,
                enabled     INTEGER NOT NULL DEFAULT 1,
                created_at  TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at  TEXT NOT NULL DEFAULT (datetime('now'))
             );
             CREATE TABLE IF NOT EXISTS proxy_group_member (
                id         INTEGER PRIMARY KEY,
                group_id   INTEGER NOT NULL REFERENCES proxy_group(id) ON DELETE CASCADE,
                channel_id INTEGER NOT NULL REFERENCES proxy_channel(id) ON DELETE CASCADE,
                model      TEXT NOT NULL,
                position   INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS idx_proxy_group_member
                ON proxy_group_member(group_id, position, id);",
        )?;
    }

    if current < 9 {
        // v2.4: 会话亲和（对话留在回答过它的渠道上）+ 请求日志的「选路原因」
        for col in ["route_code", "route_reason"] {
            let has_col: bool = conn
                .prepare("PRAGMA table_info(proxy_request_log)")?
                .query_map([], |r| r.get::<_, String>(1))?
                .filter_map(|r| r.ok())
                .any(|name| name == col);
            if !has_col {
                conn.execute(
                    &format!("ALTER TABLE proxy_request_log ADD COLUMN {col} TEXT"),
                    [],
                )?;
            }
        }
        crate::gateway::affinity::migrate(conn)?;
    }

    // seed 内置厂商/模型/价格(幂等: 仅当 provider 表为空)
    price::seed_builtin(conn)?;

    // 默认设置
    seed_settings(conn)?;

    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(SCHEMA_VERSION)
}

/// 首次启动写入默认设置(幂等)。
fn seed_settings(conn: &Connection) -> rusqlite::Result<()> {
    let defaults: [(&str, &str); 15] = [
        ("display_currency", "CNY"),
        ("usd_cny_rate", "7.1"),
        ("collector_port", "8765"),
        ("collector_upstream", "https://api.deepseek.com"),
        // 留空 = 自动探测(含运行中的免安装版); 也可固化指定目录
        ("hermes_home", ""),
        // v2.0 反向代理网关默认设置
        ("gateway_enabled", "1"),
        ("gateway_bind_addr", "127.0.0.1"),
        ("gateway_capture_payload", "0"),
        ("gateway_log_retention_days", "7"),
        ("gateway_log_max_rows", "5000"),
        ("gateway_global_rpm", "0"),
        ("gateway_budget_action", "warn"),
        // v2.2 系统托盘、开机自启与桌面通知默认设置
        ("close_to_tray", "1"),
        ("autostart_enabled", "0"),
        ("notify_enabled", "1"),
    ];
    for (k, v) in defaults {
        conn.execute(
            "INSERT OR IGNORE INTO kv_settings(key, value) VALUES(?1, ?2)",
            rusqlite::params![k, v],
        )?;
    }
    Ok(())
}

/// 返回当前 user_version（只读，供诊断）。
pub fn version(conn: &Connection) -> rusqlite::Result<u32> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
}

// ---------------- 备份 / 恢复 ----------------
//
// 应用库以 WAL 模式运行（见 `open`），已提交但未 checkpoint 的事务只存在于
// `tracker.db-wal` 中。因此：
//   - 备份必须走 SQLite 的在线备份 API（它会读 WAL），不能用 `fs::copy` 只拷主文件；
//   - 恢复不能用 `fs::copy` 覆盖正在打开的库文件 —— 旧 `-wal` 帧会被重放到新文件上，
//     读到新旧混合的数据。改为把备份内容写回活连接，WAL 交给 SQLite 处理。

/// 备份到 `dest`。先写同目录临时文件再原子改名，避免留下写了一半的备份。
/// 调用方需持有应用库连接锁（备份期间连接不可被关闭）。
pub fn backup_to(conn: &Connection, dest: &Path) -> Result<(), String> {
    if dest.file_name().is_none() {
        return Err("备份路径缺少文件名".to_string());
    }
    if let Ok(target) = dest.canonicalize() {
        let live = conn.path().and_then(|path| Path::new(path).canonicalize().ok());
        if live.as_ref() == Some(&target) {
            return Err("备份路径不能指向正在使用的数据库".to_string());
        }
    }
    let parent = dest
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| format!("创建备份目录失败: {e}"))?;
    let tmp = tempfile::Builder::new()
        .prefix(".tracker-backup-")
        .tempfile_in(parent)
        .map_err(|e| format!("创建临时备份失败: {e}"))?
        .into_temp_path();

    // 临时库不使用 WAL：单文件交付，不给备份再带一对 -wal/-shm。
    (|| -> rusqlite::Result<()> {
        let mut dst = Connection::open(&tmp)?;
        let backup = Backup::new(conn, &mut dst)?;
        backup.run_to_completion(200, Duration::from_millis(0), None)?;
        drop(backup);
        dst.pragma_update(None, "journal_mode", "DELETE")?;
        dst.close().map_err(|(_, e)| e)?;
        Ok(())
    })()
    .map_err(|e| format!("备份失败: {e}"))?;

    tmp.persist(dest).map_err(|e| format!("写入备份失败: {e}"))
}

/// 校验备份文件：必须是可读的 SQLite、含 `usage_record` 表、且 schema 版本不高于当前程序。
/// 只读打开，不修改备份文件本身。
pub fn validate_backup(path: &Path) -> Result<u32, String> {
    let probe = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("备份文件无法打开: {e}"))?;
    validate_backup_connection(&probe)
}

fn validate_backup_connection(conn: &Connection) -> Result<u32, String> {
    let has: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='usage_record'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("备份文件不是有效的 Token Tracker 数据库: {e}"))?;
    if has == 0 {
        return Err("备份文件中不存在 usage_record 表".to_string());
    }
    let ver = version(conn).map_err(|e| format!("读取备份 schema 版本失败: {e}"))?;
    if ver > SCHEMA_VERSION {
        return Err(format!(
            "备份来自更新的版本（schema v{ver}，当前程序支持到 v{SCHEMA_VERSION}），请先升级应用再恢复"
        ));
    }
    Ok(ver)
}

fn schema_columns(conn: &Connection) -> rusqlite::Result<BTreeSet<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT s.name, c.name FROM sqlite_schema s JOIN pragma_table_info(s.name) c
         WHERE s.type = 'table' AND s.name NOT GLOB 'sqlite_*'",
    )?;
    let columns = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    columns.collect()
}

/// 从备份恢复：把备份文件的内容整体写回**活连接**。
///
/// 不做文件替换 —— 网关与所有 watcher 共享同一个 `Arc<Mutex<Connection>>`，
/// 关不掉连接；而 SQLite 的备份 API 可以在持锁期间整库覆写，WAL 由 SQLite 自己处理，
/// 不会像 `fs::copy` 那样把旧 `-wal` 帧重放到新文件上。
///
/// 调用方需持有应用库连接锁（恢复期间不得有其它写入）。
pub fn restore_into(conn: &mut Connection, src: &Path) -> Result<u32, String> {
    let from = Connection::open_with_flags(
        src,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("备份文件无法打开: {e}"))?;
    validate_backup_connection(&from)?;

    // 空路径让 SQLite 创建自动清理的临时数据库，先在里面完成迁移和校验。
    let mut staged = Connection::open("").map_err(|e| format!("创建临时数据库失败: {e}"))?;
    Backup::new(&from, &mut staged)
        .and_then(|backup| backup.run_to_completion(200, Duration::from_millis(0), None))
        .map_err(|e| format!("读取备份失败: {e}"))?;
    let ver = validate_backup_connection(&staged)?;
    migrate(&staged).map_err(|e| format!("备份数据库迁移失败: {e}"))?;

    let expected = Connection::open_in_memory().map_err(|e| format!("创建参考数据库失败: {e}"))?;
    migrate(&expected).map_err(|e| format!("读取当前数据库结构失败: {e}"))?;
    let expected_columns =
        schema_columns(&expected).map_err(|e| format!("读取当前数据库结构失败: {e}"))?;
    let staged_columns = schema_columns(&staged).map_err(|e| format!("读取备份结构失败: {e}"))?;
    if let Some((table, column)) = expected_columns.difference(&staged_columns).next() {
        return Err(format!("备份数据库缺少字段 {table}.{column}"));
    }
    let check: String = staged
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(|e| format!("备份完整性校验失败: {e}"))?;
    if check != "ok" {
        return Err(format!("备份完整性校验失败: {check}"));
    }

    Backup::new(&staged, conn)
        .and_then(|backup| backup.run_to_completion(200, Duration::from_millis(0), None))
        .map_err(|e| format!("恢复失败: {e}"))?;
    Ok(ver)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v3 迁移: 清空 claude_code 中 provider_code == model_name 的脏数据,
    /// 且不误伤其它来源(它们的厂商与模型本来就不同)。
    #[test]
    fn migration_v3_cleans_claude_provider_dup() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();

        // 模拟旧版本写入的脏数据
        conn.execute(
            "INSERT INTO usage_record(recorded_at, source, provider_code, model_name)
             VALUES('2026-09-10T00:00:00.000Z','claude_code','MiniMax-M3','MiniMax-M3')",
            [],
        )
        .unwrap();
        // 正常数据(厂商与模型不同) —— 不应被改动
        conn.execute(
            "INSERT INTO usage_record(recorded_at, source, provider_code, model_name)
             VALUES('2026-09-10T00:00:00.000Z','dsh','deepseek','deepseek-v4-flash')",
            [],
        )
        .unwrap();

        // 回退版本号, 触发 v3 迁移重跑
        conn.pragma_update(None, "user_version", 2).unwrap();
        migrate(&conn).unwrap();

        let bad: Option<String> = conn
            .query_row(
                "SELECT provider_code FROM usage_record WHERE source='claude_code'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(bad, None, "重复的厂商字段应被清空");

        let good: Option<String> = conn
            .query_row(
                "SELECT provider_code FROM usage_record WHERE source='dsh'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(good.as_deref(), Some("deepseek"), "其它来源不应被误伤");
    }

    fn insert_row(conn: &Connection, rid: &str, tokens: i64) {
        conn.execute(
            "INSERT INTO usage_record(recorded_at, source, model_name, request_id, prompt_tokens)
             VALUES('2026-09-10T00:00:00.000Z','manual','deepseek-v4-flash',?1,?2)",
            rusqlite::params![rid, tokens],
        )
        .unwrap();
    }

    /// 备份必须包含 WAL 中尚未 checkpoint 的提交。
    /// 回归的旧实现是 fs::copy 主文件，会丢掉这部分。
    #[test]
    fn backup_includes_uncommitted_wal_frames() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("tracker.db");
        let dest = dir.path().join("backup.db");

        let conn = open(&live).unwrap();
        migrate(&conn).unwrap();
        insert_row(&conn, "r1", 100);
        conn.pragma_update(None, "wal_checkpoint", "TRUNCATE").unwrap();
        // checkpoint 之后的新提交只存在于 -wal
        insert_row(&conn, "r2", 200);

        backup_to(&conn, &dest).unwrap();
        drop(conn);

        let b = Connection::open(&dest).unwrap();
        let n: i64 = b
            .query_row("SELECT COUNT(*) FROM usage_record", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2, "备份应包含 WAL 中未 checkpoint 的记录");
        let tokens: i64 = b
            .query_row(
                "SELECT prompt_tokens FROM usage_record WHERE request_id='r2'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tokens, 200);
    }

    /// 备份是单文件，不带 -wal/-shm，且不依赖 WAL 模式即可读取。
    #[test]
    fn backup_is_single_file_and_readable() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("tracker.db");
        let dest = dir.path().join("backup.db");

        let conn = open(&live).unwrap();
        migrate(&conn).unwrap();
        insert_row(&conn, "r1", 100);
        backup_to(&conn, &dest).unwrap();
        insert_row(&conn, "r2", 200);
        backup_to(&conn, &dest).unwrap();
        drop(conn);

        let backup = Connection::open_with_flags(&dest, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let count: i64 = backup
            .query_row("SELECT COUNT(*) FROM usage_record", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);
        assert!(!dir.path().join("backup.db-wal").exists(), "备份不应带 -wal");
        assert!(!dir.path().join("backup.db-shm").exists(), "备份不应带 -shm");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    /// 恢复必须整库替换，而不是与当前数据合并。
    #[test]
    fn restore_replaces_whole_database() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("tracker.db");
        let dest = dir.path().join("backup.db");

        let mut conn = open(&live).unwrap();
        migrate(&conn).unwrap();
        insert_row(&conn, "old-1", 100);
        insert_row(&conn, "old-2", 200);
        backup_to(&conn, &dest).unwrap();
        // 备份之后又写入了新数据
        insert_row(&conn, "after-backup", 300);

        let old_backup = Connection::open(&dest).unwrap();
        old_backup.execute("DROP TABLE proxy_affinity", []).unwrap();
        old_backup.pragma_update(None, "user_version", 8).unwrap();
        drop(old_backup);
        assert_eq!(restore_into(&mut conn, &dest).unwrap(), 8);
        assert_eq!(version(&conn).unwrap(), SCHEMA_VERSION);
        assert_eq!(validate_backup(&dest).unwrap(), 8);

        let ids: Vec<String> = conn
            .prepare("SELECT request_id FROM usage_record ORDER BY request_id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(ids, vec!["old-1", "old-2"], "恢复后应只剩备份时的数据");
    }

    /// 恢复后旧连接仍可用（写回活连接，而非替换文件）。
    #[test]
    fn restore_keeps_live_connection_usable() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("tracker.db");
        let dest = dir.path().join("backup.db");

        let mut conn = open(&live).unwrap();
        migrate(&conn).unwrap();
        insert_row(&conn, "r1", 100);
        backup_to(&conn, &dest).unwrap();

        restore_into(&mut conn, &dest).unwrap();
        // 恢复后继续写入应成功
        insert_row(&conn, "r2", 200);
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM usage_record", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn restore_keeps_live_data_when_backup_has_missing_tables() {
        let dir = tempfile::tempdir().unwrap();
        let mut live = open(&dir.path().join("tracker.db")).unwrap();
        migrate(&live).unwrap();
        insert_row(&live, "original", 100);

        for table in ["provider", "budget"] {
            let path = dir.path().join(format!("missing-{table}.db"));
            let backup = Connection::open(&path).unwrap();
            migrate(&backup).unwrap();
            backup.pragma_update(None, "foreign_keys", "OFF").unwrap();
            backup.execute(&format!("DROP TABLE {table}"), []).unwrap();
            drop(backup);

            assert!(restore_into(&mut live, &path).is_err());
            let request_id: String = live
                .query_row("SELECT request_id FROM usage_record", [], |row| row.get(0))
                .unwrap();
            assert_eq!(request_id, "original");
        }
    }

    #[test]
    fn validate_rejects_non_tracker_sqlite() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("other.db");
        let c = Connection::open(&other).unwrap();
        c.execute("CREATE TABLE unrelated(x INTEGER)", []).unwrap();
        c.close().unwrap();

        let err = validate_backup(&other).unwrap_err();
        assert!(err.contains("usage_record"), "got: {err}");
    }

    #[test]
    fn validate_rejects_newer_schema() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("newer.db");
        let c = open(&p).unwrap();
        migrate(&c).unwrap();
        c.pragma_update(None, "user_version", SCHEMA_VERSION + 1).unwrap();
        c.close().unwrap();

        let err = validate_backup(&p).unwrap_err();
        assert!(err.contains("更新的版本"), "got: {err}");
    }
}
