//! 内置只读 MCP Server（挂载于网关 `POST /mcp`，遵循 MCP JSON-RPC 2.0 规范）。
//!
//! 让 Claude Code / Antigravity / Cursor / OpenCode 等 Agent 直接查询本机 Token 消耗、
//! 最烧钱项目/模型、缓存命中率与代理渠道健康指标（纯只读，绝不修改任何数据）。

use rusqlite::Connection;
use serde_json::{json, Value};

use super::store;

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

pub fn handle_rpc(conn: &Connection, body: &[u8]) -> Value {
    let req: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => {
            return json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("Parse error: {e}") }
            });
        }
    };

    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "token-usage-tracker",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "notifications/initialized" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        }),
        "ping" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": [
                    {
                        "name": "get_usage_overview",
                        "description": "查询本机最近 N 天的 LLM Token 用量总览（总调用次数、输入/输出/缓存 Token、缓存命中率、估算费用 USD）",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "days": { "type": "integer", "description": "统计最近天数，默认 7（范围 1-365）" }
                            }
                        }
                    },
                    {
                        "name": "get_top_projects_and_models",
                        "description": "查询最近 N 天消耗最高的项目、软件来源和模型排行",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "days": { "type": "integer", "description": "统计最近天数，默认 7" },
                                "limit": { "type": "integer", "description": "每个维度返回条数，默认 8" }
                            }
                        }
                    },
                    {
                        "name": "get_gateway_channel_health",
                        "description": "查询本地反向代理网关各上游渠道的性能体检（请求数、成功率、平均 TTFT、Failover 次数与百万 Token 均价）",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "hours": { "type": "integer", "description": "统计最近小时数，默认 24" }
                            }
                        }
                    },
                    {
                        "name": "get_recent_usage",
                        "description": "查询本机最近 N 条 LLM 调用明细",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "limit": { "type": "integer", "description": "返回条数，默认 10（最大 50）" }
                            }
                        }
                    }
                ]
            }
        }),
        "tools/call" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call_tool(conn, name, &args) {
                Ok(data) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{
                            "type": "text",
                            "text": serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string())
                        }],
                        "isError": false
                    }
                }),
                Err(msg) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": msg }],
                        "isError": true
                    }
                }),
            }
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {method}") }
        }),
    }
}

fn call_tool(conn: &Connection, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "get_usage_overview" => {
            let days = args.get("days").and_then(|d| d.as_i64()).unwrap_or(7).clamp(1, 365);
            let since = (chrono::Utc::now() - chrono::Duration::days(days))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            conn.query_row(
                "SELECT
                    COUNT(*),
                    COALESCE(SUM(COALESCE(prompt_tokens, 0)), 0),
                    COALESCE(SUM(COALESCE(completion_tokens, 0)), 0),
                    COALESCE(SUM(COALESCE(cached_tokens, 0)), 0),
                    COALESCE(SUM(COALESCE(cost_usd, 0.0)), 0.0)
                 FROM usage_record
                 WHERE recorded_at >= ?1",
                rusqlite::params![since],
                |r| {
                    let count: i64 = r.get(0)?;
                    let prompt: i64 = r.get(1)?;
                    let completion: i64 = r.get(2)?;
                    let cached: i64 = r.get(3)?;
                    let cost_usd: f64 = r.get(4)?;
                    let cache_hit_rate = if prompt > 0 {
                        (cached as f64 / prompt as f64) * 100.0
                    } else {
                        0.0
                    };
                    Ok(json!({
                        "days": days,
                        "record_count": count,
                        "prompt_tokens": prompt,
                        "completion_tokens": completion,
                        "cached_tokens": cached,
                        "total_tokens": prompt + completion,
                        "cache_hit_rate_pct": (cache_hit_rate * 100.0).round() / 100.0,
                        "estimated_cost_usd": (cost_usd * 10000.0).round() / 10000.0
                    }))
                },
            )
            .map_err(|e| e.to_string())
        }
        "get_top_projects_and_models" => {
            let days = args.get("days").and_then(|d| d.as_i64()).unwrap_or(7).clamp(1, 365);
            let limit = args.get("limit").and_then(|d| d.as_i64()).unwrap_or(8).clamp(1, 30);
            let since = (chrono::Utc::now() - chrono::Duration::days(days))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

            let query_group = |col: &str| -> Result<Vec<Value>, String> {
                let sql = format!(
                    "SELECT COALESCE(NULLIF(TRIM({col}), ''), '(未标注)'),
                            COUNT(*),
                            COALESCE(SUM(COALESCE(prompt_tokens,0) + COALESCE(completion_tokens,0)), 0),
                            COALESCE(SUM(COALESCE(cost_usd, 0.0)), 0.0)
                     FROM usage_record
                     WHERE recorded_at >= ?1
                     GROUP BY 1
                     ORDER BY 4 DESC, 3 DESC
                     LIMIT ?2"
                );
                let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map(rusqlite::params![since, limit], |r| {
                        Ok(json!({
                            "name": r.get::<_, String>(0)?,
                            "calls": r.get::<_, i64>(1)?,
                            "total_tokens": r.get::<_, i64>(2)?,
                            "cost_usd": (r.get::<_, f64>(3)? * 10000.0).round() / 10000.0
                        }))
                    })
                    .map_err(|e| e.to_string())?;
                let mut out = Vec::new();
                for item in rows {
                    out.push(item.map_err(|e| e.to_string())?);
                }
                Ok(out)
            };

            Ok(json!({
                "days": days,
                "top_models": query_group("model_name")?,
                "top_projects": query_group("project")?,
                "top_sources": query_group("source")?
            }))
        }
        "get_gateway_channel_health" => {
            let hours = args.get("hours").and_then(|h| h.as_i64()).unwrap_or(24).clamp(1, 24 * 30);
            let stats = store::channel_health_stats(conn, hours)?;
            Ok(json!({ "hours": hours, "channels": stats }))
        }
        "get_recent_usage" => {
            let limit = args.get("limit").and_then(|l| l.as_i64()).unwrap_or(10).clamp(1, 50);
            let mut stmt = conn
                .prepare(
                    "SELECT recorded_at, source, provider_code, model_name,
                            prompt_tokens, completion_tokens, cached_tokens, cost_usd, project
                     FROM usage_record
                     ORDER BY recorded_at DESC
                     LIMIT ?1",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(rusqlite::params![limit], |r| {
                    Ok(json!({
                        "recorded_at": r.get::<_, String>(0)?,
                        "source": r.get::<_, String>(1)?,
                        "provider": r.get::<_, Option<String>>(2)?,
                        "model": r.get::<_, Option<String>>(3)?,
                        "prompt_tokens": r.get::<_, Option<i64>>(4)?,
                        "completion_tokens": r.get::<_, Option<i64>>(5)?,
                        "cached_tokens": r.get::<_, Option<i64>>(6)?,
                        "cost_usd": r.get::<_, Option<f64>>(7)?,
                        "project": r.get::<_, Option<String>>(8)?
                    }))
                })
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item.map_err(|e| e.to_string())?);
            }
            Ok(json!({ "records": out }))
        }
        other => Err(format!("未知工具: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::handle_rpc;
    use rusqlite::Connection;

    #[test]
    fn mcp_initialize_and_tools_list() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();

        let init = handle_rpc(&conn, br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#);
        assert_eq!(init["result"]["serverInfo"]["name"], "token-usage-tracker");

        let list = handle_rpc(&conn, br#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 4);

        let call = handle_rpc(
            &conn,
            br#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_usage_overview","arguments":{"days":7}}}"#,
        );
        assert_eq!(call["result"]["isError"], false);
    }
}
