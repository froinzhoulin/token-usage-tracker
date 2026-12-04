//! 网关风控守卫：内存滑动窗口 RPM 限流 + 日/月预算告警与熔断。

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rusqlite::{params, Connection};

use super::store::{GatewayConfig, ProxyVirtualKey};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardDecision {
    Allow,
    Warn(String),
    Block(String),
}

/// 滑动窗口（60s）RPM 计数器，key = 0 表示全局，key > 0 表示对应 virtual_key_id。
#[derive(Default)]
pub struct RateLimiter {
    buckets: Mutex<HashMap<i64, VecDeque<Instant>>>,
}

impl RateLimiter {
    pub fn check_and_record(&self, bucket_key: i64, limit: i64) -> bool {
        if limit <= 0 {
            return true;
        }
        let now = Instant::now();
        let window = Duration::from_secs(60);
        let mut map = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        let q = map.entry(bucket_key).or_default();
        while let Some(&front) = q.front() {
            if now.duration_since(front) >= window {
                q.pop_front();
            } else {
                break;
            }
        }
        if (q.len() as i64) >= limit {
            return false;
        }
        q.push_back(now);
        true
    }
}

/// 查询当前 UTC 今日 / 本月的已消耗费用（USD）。
fn query_spent_usd(conn: &Connection, virtual_key_id: Option<i64>, since_iso: &str) -> f64 {
    if let Some(vk_id) = virtual_key_id {
        conn.query_row(
            "SELECT COALESCE(SUM(COALESCE(cost_usd, 0.0)), 0.0)
             FROM proxy_request_log
             WHERE virtual_key_id = ?1 AND recorded_at >= ?2",
            params![vk_id, since_iso],
            |r| r.get::<_, f64>(0),
        )
        .unwrap_or(0.0)
    } else {
        conn.query_row(
            "SELECT COALESCE(SUM(COALESCE(cost_usd, 0.0)), 0.0)
             FROM usage_record
             WHERE recorded_at >= ?1",
            params![since_iso],
            |r| r.get::<_, f64>(0),
        )
        .unwrap_or(0.0)
    }
}

fn read_opt_f64_setting(conn: &Connection, key: &str) -> Option<f64> {
    conn.query_row(
        "SELECT value FROM kv_settings WHERE key = ?1",
        params![key],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|s| s.trim().parse::<f64>().ok())
    .filter(|v| *v > 0.0 && v.is_finite())
}

/// 执行完整的 RPM + 预算检查。
pub fn evaluate(
    conn: &Connection,
    limiter: &RateLimiter,
    cfg: &GatewayConfig,
    vkey: Option<&ProxyVirtualKey>,
) -> GuardDecision {
    // 1. 全局 RPM 限流
    if cfg.global_rpm > 0 && !limiter.check_and_record(0, cfg.global_rpm) {
        return GuardDecision::Block(format!(
            "已触发全局 RPM 限流（上限 {}/分钟）",
            cfg.global_rpm
        ));
    }
    // 2. 虚拟 Key 独立 RPM 限流
    if let Some(vk) = vkey {
        if let Some(limit) = vk.rpm_limit {
            if limit > 0 && !limiter.check_and_record(vk.id, limit) {
                return GuardDecision::Block(format!(
                    "虚拟 Key「{}」已触发 RPM 限流（上限 {}/分钟）",
                    vk.name, limit
                ));
            }
        }
    }

    let now = chrono::Utc::now();
    let day_start = now.format("%Y-%m-%dT00:00:00.000Z").to_string();
    let month_start = now.format("%Y-%m-01T00:00:00.000Z").to_string();

    let mut warnings = Vec::new();

    // 3. 虚拟 Key 独立日/月预算
    if let Some(vk) = vkey {
        if let Some(daily) = vk.daily_budget_usd {
            let spent = query_spent_usd(conn, Some(vk.id), &day_start);
            if spent >= daily {
                let msg = format!(
                    "虚拟 Key「{}」今日花费 ${:.4} 已达日预算 ${:.2}",
                    vk.name, spent, daily
                );
                if vk.budget_action == "block" {
                    return GuardDecision::Block(msg);
                }
                warnings.push(msg);
            }
        }
        if let Some(monthly) = vk.monthly_budget_usd {
            let spent = query_spent_usd(conn, Some(vk.id), &month_start);
            if spent >= monthly {
                let msg = format!(
                    "虚拟 Key「{}」本月花费 ${:.4} 已达月预算 ${:.2}",
                    vk.name, spent, monthly
                );
                if vk.budget_action == "block" {
                    return GuardDecision::Block(msg);
                }
                warnings.push(msg);
            }
        }
    }

    // 4. 全局日/月预算（复用设置页配置的 daily_budget_usd / monthly_budget_usd）
    if let Some(daily) = read_opt_f64_setting(conn, "daily_budget_usd") {
        let spent = query_spent_usd(conn, None, &day_start);
        if spent >= daily {
            let msg = format!("全局今日花费 ${:.4} 已达日预算 ${:.2}", spent, daily);
            if cfg.budget_action == "block" {
                return GuardDecision::Block(msg);
            }
            warnings.push(msg);
        }
    }
    if let Some(monthly) = read_opt_f64_setting(conn, "monthly_budget_usd") {
        let spent = query_spent_usd(conn, None, &month_start);
        if spent >= monthly {
            let msg = format!("全局本月花费 ${:.4} 已达月预算 ${:.2}", spent, monthly);
            if cfg.budget_action == "block" {
                return GuardDecision::Block(msg);
            }
            warnings.push(msg);
        }
    }

    if warnings.is_empty() {
        GuardDecision::Allow
    } else {
        GuardDecision::Warn(warnings.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpm_limiter_enforces_limit() {
        let limiter = RateLimiter::default();
        assert!(limiter.check_and_record(1, 2));
        assert!(limiter.check_and_record(1, 2));
        assert!(!limiter.check_and_record(1, 2));
        // 不同 bucket 互不影响
        assert!(limiter.check_and_record(2, 1));
    }
}
