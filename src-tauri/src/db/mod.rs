use rusqlite::Connection;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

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
const SCHEMA_VERSION: u32 = 7;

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
}
