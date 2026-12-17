//! 多级路由引擎、通配符匹配、模型名重写与渠道冷却/故障切换调度。

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rusqlite::Connection;

use super::affinity::{self, Conversation, Why};
use super::smooth::SmoothRounds;
use super::store::{self, GatewayConfig, ProxyChannelSecret};

pub const DOUBAO_UPSTREAM: &str = "https://ark.cn-beijing.volces.com/api/v3";

/// 冷却时长随连续失败次数放大的倍数（magpie 的探测阶梯：1、2、5、10 分钟）。
/// 一直失败就少去打扰它；它恢复后接回自己的份额。
const REST_LADDER: [u64; 4] = [1, 2, 5, 10];

/// 两次失败隔了这么久以上，就算作新的一轮，退避从头算起。
const REST_RESET_AFTER: Duration = Duration::from_secs(30 * 60);

/// 一个渠道此刻的冷却状态。
struct Rest {
    until: Instant,
    /// 连续失败次数（从 1 起）
    strikes: u32,
    /// 上一次失败的时间
    last_failure: Instant,
}

/// 渠道短暂冷却跟踪器：某渠道答不了时让它歇一会儿，优先切备用渠道。
///
/// 冷却不是一刀切的 30 秒：同一渠道连续失败时按 [`REST_LADDER`] 退避，
/// 一小时后还没好就一直是 10 倍；恢复一次就清零。
#[derive(Default)]
pub struct ChannelHealth {
    rests: Mutex<HashMap<i64, Rest>>,
}

impl ChannelHealth {
    /// 让渠道冷却 `secs` 秒起（实际时长按连续失败次数放大）。
    pub fn mark_unhealthy(&self, channel_id: i64, secs: u64) {
        let now = Instant::now();
        let mut map = self.rests.lock().unwrap_or_else(|e| e.into_inner());
        // 太久没再失败的渠道当作新的一轮，状态不留
        map.retain(|_, r| now.duration_since(r.last_failure) < REST_RESET_AFTER);
        let strikes = match map.get(&channel_id) {
            Some(prev) => prev.strikes.saturating_add(1),
            None => 1,
        };
        let factor = REST_LADDER[(strikes as usize - 1).min(REST_LADDER.len() - 1)];
        map.insert(
            channel_id,
            Rest {
                until: now + Duration::from_secs(secs.saturating_mul(factor)),
                strikes,
                last_failure: now,
            },
        );
    }

    pub fn mark_healthy(&self, channel_id: i64) {
        let mut map = self.rests.lock().unwrap_or_else(|e| e.into_inner());
        map.remove(&channel_id);
    }

    /// 渠道此刻是否在冷却。
    ///
    /// 冷却到期后记录留着：一直答不上来的渠道下次失败要接着往上升，
    /// 而不是每次到期都从头算起。只有它真的答上来一次（`mark_healthy`）才清零。
    pub fn is_in_cooldown(&self, channel_id: i64) -> bool {
        let map = self.rests.lock().unwrap_or_else(|e| e.into_inner());
        map.get(&channel_id)
            .map(|rest| Instant::now() < rest.until)
            .unwrap_or(false)
    }

    /// 这个渠道连续失败了几次（没在冷却时为 0）。
    #[cfg(test)]
    fn strikes(&self, channel_id: i64) -> u32 {
        let map = self.rests.lock().unwrap_or_else(|e| e.into_inner());
        map.get(&channel_id).map(|r| r.strikes).unwrap_or(0)
    }

    /// 冷却还剩多久（没在冷却时为 `None`）。
    #[cfg(test)]
    fn cooldown_left(&self, channel_id: i64) -> Option<Duration> {
        let map = self.rests.lock().unwrap_or_else(|e| e.into_inner());
        map.get(&channel_id)
            .and_then(|r| r.until.checked_duration_since(Instant::now()))
    }
}

/// 这次请求是怎么路由到候选列表上的。
#[derive(Debug, Clone)]
pub enum How {
    /// `/p/<slug>/...` 显式指定渠道
    ChannelPrefix(String),
    /// `group/<slug>` 路由组
    Group(String),
    /// 自定义路由规则
    Rule {
        id: i64,
        name: String,
        strategy: String,
    },
    /// 内置快捷前缀（`/doubao`、`/anthropic`、`/gemini`、`/openai`）
    BuiltinPrefix(String),
    /// 按客户端协议自动匹配同协议渠道
    AutoProtocol,
    /// 没有任何渠道可匹配，回退到全局默认上游
    DefaultUpstream,
}

impl How {
    /// 机器可读的代码（写进日志，供筛选）。
    pub fn code(&self) -> &'static str {
        match self {
            How::ChannelPrefix(_) => "prefix",
            How::Group(_) => "group",
            How::Rule { .. } => "rule",
            How::BuiltinPrefix(_) => "builtin",
            How::AutoProtocol => "auto",
            How::DefaultUpstream => "default",
        }
    }

    /// 给人看的一句话。
    pub fn describe(&self) -> String {
        match self {
            How::ChannelPrefix(slug) => format!("路径前缀 /p/{slug}"),
            How::Group(slug) => format!("路由组 group/{slug}（按成员顺序）"),
            How::Rule { id, name, strategy } => {
                let s = if strategy == "weighted" {
                    "加权轮询"
                } else {
                    "主备"
                };
                format!("路由规则 #{id}「{name}」（{s}）")
            }
            How::BuiltinPrefix(p) => format!("内置前缀 {p}"),
            How::AutoProtocol => "按协议自动匹配渠道".into(),
            How::DefaultUpstream => "回退到全局默认上游".into(),
        }
    }
}

/// 这次请求的会话亲和结论：对话标识、判定结果、回答过它的渠道。
#[derive(Debug, Clone)]
pub struct AffinityDecision {
    pub key: String,
    pub why: Why,
    /// 回答过它的渠道；`Why::First` 时为 `None`
    pub channel_id: Option<i64>,
}

/// 解析后的单次上游转发候选目标
#[derive(Debug, Clone)]
pub struct UpstreamTarget {
    pub channel_id: Option<i64>,
    pub channel_name: String,
    pub protocol: String,
    pub base_url: String,
    pub api_key_enc: Option<String>,
    pub provider_code: Option<String>,
    pub timeout_secs: u64,
    pub weight: i64,
    pub extra_headers_json: Option<String>,
    pub source_hint: String,
    /// 路由组成员指定的模型：覆盖客户端请求里的模型名。
    /// 非组成员为 None，沿用路由重写或客户端请求的模型。
    pub model_override: Option<String>,
}

/// 路由解析结果：包含剥离前缀后的有效路径、重写后的模型名，以及按优先级排列的候选上游列表（支持 Failover）
#[derive(Debug, Clone)]
pub struct RoutePlan {
    pub effective_path: String,
    pub rewrite_model: Option<String>,
    pub candidates: Vec<UpstreamTarget>,
    /// 本次加权轮询选中了谁（仅 weighted 路由有值）。
    /// 实际回答的候选与它不同时，用它把这一轮改记给实际回答者。
    pub weighted: Option<WeightedTurn>,
    /// 这次请求是怎么路由到这些候选上的（写进日志的「选路原因」）
    pub how: How,
    /// 会话亲和的结论（仅 weighted 路由、且对话可识别时有值）
    pub affinity: Option<AffinityDecision>,
}

impl RoutePlan {
    pub fn rewrite_for<'a>(&'a self, target: &'a UpstreamTarget) -> Option<&'a str> {
        target.model_override.as_deref().or(self.rewrite_model.as_deref())
    }

    fn new(
        effective_path: String,
        rewrite_model: Option<String>,
        candidates: Vec<UpstreamTarget>,
        how: How,
    ) -> Self {
        Self {
            effective_path,
            rewrite_model,
            candidates,
            weighted: None,
            how,
            affinity: None,
        }
    }
}

/// 一次加权轮询的记录：池名 + 这一轮选中的成员。
#[derive(Debug, Clone)]
pub struct WeightedTurn {
    pub pool: String,
    pub picked: String,
}

/// 成员在轮次里的 id：渠道用主键，合成候选用下标。
pub fn round_id(t: &UpstreamTarget, index: usize) -> String {
    t.channel_id
        .map(|id| id.to_string())
        .unwrap_or_else(|| format!("#{index}"))
}

/// 简单通配符匹配（支持 `*` 匹配任意字符，`?` 匹配单个字符，大小写不敏感）
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_idx, mut match_idx) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn channel_to_target(s: &ProxyChannelSecret) -> UpstreamTarget {
    let source_hint = if s.channel.provider_code.as_deref() == Some("doubao")
        || s.channel.slug == "doubao"
    {
        "doubao".to_string()
    } else {
        "proxy".to_string()
    };
    UpstreamTarget {
        channel_id: Some(s.channel.id),
        channel_name: s.channel.name.clone(),
        protocol: s.channel.protocol.clone(),
        base_url: s.channel.base_url.clone(),
        api_key_enc: s.api_key_enc.clone(),
        provider_code: s.channel.provider_code.clone(),
        timeout_secs: s.channel.timeout_secs.max(5) as u64,
        weight: s.channel.weight.max(1),
        extra_headers_json: s.channel.extra_headers_json.clone(),
        source_hint,
        model_override: None,
    }
}

/// 把下标 `idx` 的候选提到首位。排序策略只负责排序：结果必须仍是候选的一个排列，
/// 否则（越界、重复、panic）退回列表原序并记一笔 —— 失败开放，每个候选仍然都会被尝试。
fn promote(list: &mut Vec<UpstreamTarget>, idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    if idx >= list.len() {
        eprintln!("[gateway-router] 排序给出了越界下标 {idx}/{}，退回原序", list.len());
        return false;
    }
    let before = list.clone();
    let first = list.remove(idx);
    list.insert(0, first);
    if is_permutation(&before, list) {
        true
    } else {
        eprintln!("[gateway-router] 排序结果不是候选的排列，退回原序");
        *list = before;
        false
    }
}

/// `after` 是不是 `before` 的一个排列（按渠道 id 与名称逐个比对）。
fn is_permutation(before: &[UpstreamTarget], after: &[UpstreamTarget]) -> bool {
    before.len() == after.len()
        && before.iter().all(|b| {
            after
                .iter()
                .filter(|a| a.channel_id == b.channel_id && a.channel_name == b.channel_name)
                .count()
                == 1
        })
}

/// 按渠道 weight 做平滑加权轮询（NGINX smooth weighted round-robin），
/// 选出本次主渠道放在列表首位，其余保持原顺序作为 Failover 备选。
///
/// 旧的实现是按权重随机抽签：比例只在长期平均上成立，小样本下会聚团。
/// 平滑轮询让权重 3:1 的两个渠道稳定按 a,a,b,a 轮转。
/// 冷却中的渠道已由调用方剔除，不参与本轮；它恢复后接回自己的份额。
///
/// 策略自己 panic 时退回列表原序（失败开放），此时返回空串表示这一轮没有选中谁。
fn apply_weighted_order(
    list: &mut Vec<UpstreamTarget>,
    rounds: &SmoothRounds,
    pool: &str,
) -> String {
    let ids: Vec<String> = list.iter().enumerate().map(|(i, t)| round_id(t, i)).collect();
    let weights: Vec<i64> = list.iter().map(|t| t.weight).collect();
    let resting = vec![false; list.len()];
    let chosen = match catch_unwind(AssertUnwindSafe(|| {
        rounds.pick(pool, &ids, &weights, &resting)
    })) {
        Ok(pick) => pick.unwrap_or(0),
        Err(_) => {
            eprintln!("[gateway-router] 加权轮询 panic（pool={pool}），退回原序");
            return String::new();
        }
    };
    if !promote(list, chosen) {
        return String::new();
    }
    ids.get(chosen).cloned().unwrap_or_default()
}

/// 会话亲和：把回答过这个对话的渠道提到候选首位（前提是判定为「留」）。
///
/// 只作用于 weighted 路由。failover 路由主渠道恒在首位，亲和会把对话错误地
/// 钉在备用渠道上（主渠道恢复后本该回去），所以不介入。
///
/// 记录按路由隔离（`scope`）：同一个会话 ID 走两条不同的路由（主对话与标题生成
/// 之类）是两段对话，各留各的渠道，不会互相覆盖。
fn apply_affinity(
    conn: &Connection,
    health: &ChannelHealth,
    healthy: &mut Vec<UpstreamTarget>,
    cooled: &[UpstreamTarget],
    conv: Option<&Conversation>,
    scope: &str,
    now: &str,
) -> Option<AffinityDecision> {
    let conv = conv?;
    let key = format!("{scope}|{}", conv.key);
    let Some(stick) = affinity::lookup_in(conn, &key, now) else {
        // 没人回答过它：按路由走
        return Some(AffinityDecision {
            key,
            why: Why::First,
            channel_id: None,
        });
    };
    let in_healthy = healthy
        .iter()
        .position(|t| t.channel_id == Some(stick.channel_id));
    let in_cooled = cooled
        .iter()
        .find(|t| t.channel_id == Some(stick.channel_id));
    let present = in_healthy.is_some() || in_cooled.is_some();
    let resting = in_cooled.is_some() || health.is_in_cooldown(stick.channel_id);
    let base_url = in_healthy
        .map(|i| healthy[i].base_url.as_str())
        .or_else(|| in_cooled.map(|t| t.base_url.as_str()))
        .unwrap_or("");
    let why = affinity::why(
        Some(&stick),
        present,
        resting,
        conv.within,
        affinity::cold_after(base_url),
        now,
    );
    if why.kept() {
        if let Some(i) = in_healthy {
            promote(healthy, i);
        }
    }
    Some(AffinityDecision {
        key,
        why,
        channel_id: Some(stick.channel_id),
    })
}

/// 根据路径、请求模型、配置与渠道健康度生成路由计划。
///
/// `conv` 是这次请求所属的对话（识别不出则为 `None`），`now` 是 RFC3339 当前时间。
pub fn resolve_route(
    conn: &Connection,
    cfg: &GatewayConfig,
    health: &ChannelHealth,
    rounds: &SmoothRounds,
    raw_path: &str,
    requested_model: Option<&str>,
    conv: Option<&Conversation>,
    now: &str,
) -> RoutePlan {
    let channels = store::list_channels_with_secrets(conn).unwrap_or_default();
    let routes = store::list_routes(conn).unwrap_or_default();

    let enabled_channels: HashMap<i64, &ProxyChannelSecret> = channels
        .iter()
        .filter(|c| c.channel.enabled)
        .map(|c| (c.channel.id, c))
        .collect();

    // 1. 显式 `/p/<slug>/...` 路径直接定向到指定渠道
    if let Some(rest) = raw_path.strip_prefix("/p/") {
        let mut parts = rest.splitn(2, '/');
        let slug = parts.next().unwrap_or("").to_ascii_lowercase();
        let sub_path = match parts.next() {
            Some(p) if !p.is_empty() => format!("/{p}"),
            _ => "/".to_string(),
        };
        if let Some(ch) = channels
            .iter()
            .find(|c| c.channel.enabled && c.channel.slug == slug)
        {
            return RoutePlan::new(
                sub_path,
                None,
                vec![channel_to_target(ch)],
                How::ChannelPrefix(slug),
            );
        }
    }

    // 1.5 路由组：客户端请求 `group/<slug>` 时，按成员顺序给出候选，
    //     每个候选带上自己的模型。组名带前缀，不会和真实模型名撞车。
    //
    // 只要模型名带 `group/` 前缀就由这里接管 —— 组不存在、已禁用、或成员全部
    // 不可用时都返回空候选（调用方给 502），绝不落到下面的路由规则或自动路由上。
    // 否则一个拼错的组名会被某条通配规则悄悄兜住，用户以为组在生效。
    if let Some(slug) = requested_model
        .and_then(|m| m.trim().strip_prefix("group/"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let mut healthy = Vec::new();
        let mut cooled = Vec::new();
        if let Some(group) = store::find_enabled_group_by_slug(conn, slug).unwrap_or(None) {
            for member in &group.members {
                if let Some(ch) = enabled_channels.get(&member.channel_id) {
                    let mut target = channel_to_target(ch);
                    target.model_override = Some(member.model.clone());
                    if health.is_in_cooldown(member.channel_id) {
                        cooled.push(target);
                    } else {
                        healthy.push(target);
                    }
                }
            }
        }
        healthy.extend(cooled);
        return RoutePlan::new(
            raw_path.to_string(),
            None,
            healthy,
            How::Group(slug.to_string()),
        );
    }

    // 2. 遍历已启用的自定义路由规则（按 priority ASC）
    for route in routes.iter().filter(|r| r.enabled) {
        let mut matched = false;
        let mut stripped_path = raw_path.to_string();

        match route.match_type.as_str() {
            "prefix" => {
                let pat = route.match_pattern.trim_end_matches('/');
                if !pat.is_empty() && (raw_path == pat || raw_path.starts_with(&format!("{pat}/"))) {
                    matched = true;
                    let rest = &raw_path[pat.len()..];
                    stripped_path = if rest.is_empty() {
                        "/".to_string()
                    } else {
                        rest.to_string()
                    };
                }
            }
            "model_exact" => {
                if let Some(m) = requested_model {
                    if m.eq_ignore_ascii_case(route.match_pattern.trim()) {
                        matched = true;
                    }
                }
            }
            "model_glob" => {
                if let Some(m) = requested_model {
                    if glob_match(route.match_pattern.trim(), m) {
                        matched = true;
                    }
                }
            }
            _ => {}
        }

        if matched {
            let mut chain_ids = Vec::with_capacity(1 + route.fallback_channel_ids.len());
            chain_ids.push(route.target_channel_id);
            for fid in &route.fallback_channel_ids {
                if !chain_ids.contains(fid) {
                    chain_ids.push(*fid);
                }
            }
            let mut healthy_list = Vec::new();
            let mut cooled_list = Vec::new();
            for cid in chain_ids {
                if let Some(ch) = enabled_channels.get(&cid) {
                    let target = channel_to_target(ch);
                    if health.is_in_cooldown(cid) {
                        cooled_list.push(target);
                    } else {
                        healthy_list.push(target);
                    }
                }
            }
            let mut weighted = None;
            let mut affinity = None;
            if route.lb_strategy == "weighted" {
                let pool = format!("route/{}", route.id);
                let picked = apply_weighted_order(&mut healthy_list, rounds, &pool);
                affinity = apply_affinity(
                    conn,
                    health,
                    &mut healthy_list,
                    &cooled_list,
                    conv,
                    &pool,
                    now,
                );
                weighted = Some(WeightedTurn { pool, picked });
            }
            healthy_list.extend(cooled_list);
            if !healthy_list.is_empty() {
                let mut plan = RoutePlan::new(
                    stripped_path,
                    route.rewrite_model.clone(),
                    healthy_list,
                    How::Rule {
                        id: route.id,
                        name: route.name.clone(),
                        strategy: route.lb_strategy.clone(),
                    },
                );
                plan.weighted = weighted;
                plan.affinity = affinity;
                return plan;
            }
        }
    }

    // 3. 兼容内置快捷前缀：/doubao/*、/anthropic/*、/gemini/*、/openai/*
    if let Some(rest) = raw_path.strip_prefix("/doubao") {
        let effective = if rest.is_empty() { "/" } else { rest }.to_string();
        if let Some(ch) = channels
            .iter()
            .find(|c| c.channel.enabled && c.channel.slug == "doubao")
        {
            return RoutePlan::new(
                effective,
                None,
                vec![channel_to_target(ch)],
                How::BuiltinPrefix("/doubao".into()),
            );
        }
        let low = cfg.collector_upstream.to_ascii_lowercase();
        let base_url = if low.contains("volces.com") || low.contains("volcengine") {
            cfg.collector_upstream.clone()
        } else {
            DOUBAO_UPSTREAM.to_string()
        };
        return RoutePlan::new(
            effective,
            None,
            vec![UpstreamTarget {
                channel_id: None,
                channel_name: "豆包 (内置通道)".into(),
                protocol: "openai".into(),
                base_url,
                api_key_enc: None,
                provider_code: Some("doubao".into()),
                timeout_secs: 120,
                weight: 1,
                extra_headers_json: None,
                source_hint: "doubao".into(),
                model_override: None,
            }],
            How::BuiltinPrefix("/doubao".into()),
        );
    }

    for (prefix, slug, proto, default_url, provider) in [
        (
            "/anthropic",
            "anthropic",
            "anthropic",
            "https://api.anthropic.com",
            "anthropic",
        ),
        (
            "/gemini",
            "gemini",
            "gemini",
            "https://generativelanguage.googleapis.com",
            "google",
        ),
        (
            "/openai",
            "openai",
            "openai",
            "https://api.openai.com",
            "openai",
        ),
    ] {
        if let Some(rest) = raw_path.strip_prefix(prefix) {
            let effective = if rest.is_empty() { "/" } else { rest }.to_string();
            if let Some(ch) = channels
                .iter()
                .find(|c| c.channel.enabled && (c.channel.slug == slug || c.channel.protocol == proto))
            {
                return RoutePlan::new(
                    effective,
                    None,
                    vec![channel_to_target(ch)],
                    How::BuiltinPrefix(prefix.to_string()),
                );
            }
            return RoutePlan::new(
                effective,
                None,
                vec![UpstreamTarget {
                    channel_id: None,
                    channel_name: format!("{slug} (默认上游)"),
                    protocol: proto.into(),
                    base_url: default_url.into(),
                    api_key_enc: None,
                    provider_code: Some(provider.into()),
                    timeout_secs: 120,
                    weight: 1,
                    extra_headers_json: None,
                    source_hint: "proxy".into(),
                    model_override: None,
                }],
                How::BuiltinPrefix(prefix.to_string()),
            );
        }
    }

    // 4. 自动按客户端协议路径匹配已启用的同协议渠道（优先匹配与请求模型厂商一致的渠道，并避开冷却渠道）
    let order_by_health = |list: Vec<&ProxyChannelSecret>| -> Vec<UpstreamTarget> {
        let mut healthy = Vec::new();
        let mut cooled = Vec::new();
        for ch in list {
            let target = channel_to_target(ch);
            if health.is_in_cooldown(ch.channel.id) {
                cooled.push(target);
            } else {
                healthy.push(target);
            }
        }
        healthy.extend(cooled);
        healthy
    };

    if raw_path.starts_with("/v1/messages") {
        let matched: Vec<&ProxyChannelSecret> = channels
            .iter()
            .filter(|c| c.channel.enabled && c.channel.protocol == "anthropic")
            .collect();
        if !matched.is_empty() {
            return RoutePlan::new(
                raw_path.to_string(),
                None,
                order_by_health(matched),
                How::AutoProtocol,
            );
        }
    } else if raw_path.starts_with("/v1beta/models") {
        let matched: Vec<&ProxyChannelSecret> = channels
            .iter()
            .filter(|c| c.channel.enabled && c.channel.protocol == "gemini")
            .collect();
        if !matched.is_empty() {
            return RoutePlan::new(
                raw_path.to_string(),
                None,
                order_by_health(matched),
                How::AutoProtocol,
            );
        }
    } else {
        let openai_channels: Vec<&ProxyChannelSecret> = channels
            .iter()
            .filter(|c| c.channel.enabled && c.channel.protocol == "openai")
            .collect();
        if !openai_channels.is_empty() {
            let inferred_provider = infer_provider(None, requested_model);
            let ordered: Vec<&ProxyChannelSecret> = if let Some(ref prov) = inferred_provider {
                let mut preferred = Vec::new();
                let mut others = Vec::new();
                for ch in openai_channels {
                    let matches_prov = ch
                        .channel
                        .provider_code
                        .as_deref()
                        .map(|p| p.eq_ignore_ascii_case(prov))
                        .unwrap_or(false)
                        || ch.channel.slug.eq_ignore_ascii_case(prov)
                        || infer_provider_from_url(&ch.channel.base_url)
                            .as_deref()
                            .map(|p| p.eq_ignore_ascii_case(prov))
                            .unwrap_or(false);
                    if matches_prov {
                        preferred.push(ch);
                    } else {
                        others.push(ch);
                    }
                }
                preferred.extend(others);
                preferred
            } else {
                openai_channels
            };
            return RoutePlan::new(
                raw_path.to_string(),
                None,
                order_by_health(ordered),
                How::AutoProtocol,
            );
        }
    }

    // 5. 最终回退：兼容 v1.1.0 全局 collector_upstream
    let base = cfg.collector_upstream.trim_end_matches('/').to_string();
    let provider_code = infer_provider_from_url(&base);
    let source_hint = if provider_code.as_deref() == Some("doubao") {
        "doubao".to_string()
    } else {
        "proxy".to_string()
    };
    RoutePlan::new(
        raw_path.to_string(),
        None,
        vec![UpstreamTarget {
            channel_id: None,
            channel_name: "全局默认上游".into(),
            protocol: "openai".into(),
            base_url: base,
            api_key_enc: None,
            provider_code,
            timeout_secs: 120,
            weight: 1,
            extra_headers_json: None,
            source_hint,
            model_override: None,
        }],
        How::DefaultUpstream,
    )
}

pub fn infer_provider_from_url(base_url: &str) -> Option<String> {
    let low = base_url.to_ascii_lowercase();
    if low.contains("volces.com") || low.contains("volcengine") || low.contains("doubao") {
        Some("doubao".into())
    } else if low.contains("deepseek") {
        Some("deepseek".into())
    } else if low.contains("moonshot") || low.contains("kimi") {
        Some("kimi".into())
    } else if low.contains("bigmodel") || low.contains("zhipu") {
        Some("zhipu".into())
    } else if low.contains("openai") {
        Some("openai".into())
    } else if low.contains("anthropic") {
        Some("anthropic".into())
    } else if low.contains("googleapis.com") || low.contains("gemini") {
        Some("google".into())
    } else if low.contains("mimo") {
        Some("mimo".into())
    } else {
        None
    }
}

pub fn infer_provider(provider_hint: Option<&str>, model: Option<&str>) -> Option<String> {
    if let Some(p) = provider_hint {
        if !p.trim().is_empty() {
            return Some(p.to_string());
        }
    }
    let m = model?.to_ascii_lowercase();
    if m.starts_with("doubao") || m.starts_with("ep-") {
        Some("doubao".into())
    } else if m.starts_with("deepseek") {
        Some("deepseek".into())
    } else if m.starts_with("gpt-") || m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4") {
        Some("openai".into())
    } else if m.starts_with("claude") {
        Some("anthropic".into())
    } else if m.starts_with("gemini") {
        Some("google".into())
    } else if m.starts_with("glm") {
        Some("zhipu".into())
    } else if m.starts_with("kimi") || m.starts_with("moonshot") {
        Some("kimi".into())
    } else if m.starts_with("mimo") {
        Some("mimo".into())
    } else {
        None
    }
}

/// 判断 Base URL 末尾是否已包含 API 版本段（如 `/v1`、`/api/v3`、`/api/paas/v4`）。
pub fn base_has_version_suffix(base: &str) -> bool {
    let trimmed = base.trim_end_matches('/');
    let Some(last) = trimmed.rsplit('/').next() else {
        return false;
    };
    matches!(
        last.to_ascii_lowercase().as_str(),
        "v1" | "v2" | "v3" | "v4" | "v1beta"
    )
}

/// 拼接上游完整 URL（自动处理 `/v1`、`/api/v3`、`/api/paas/v4` 与客户端多余 `/v1/` 的去重）
pub fn build_upstream_url(base_url: &str, effective_path: &str, query: Option<&str>) -> String {
    let base = base_url.trim_end_matches('/');
    let rel = if base_has_version_suffix(base) && effective_path.starts_with("/v1/") {
        &effective_path[3..]
    } else {
        effective_path
    };
    let mut url = format!("{base}{rel}");
    if let Some(q) = query {
        if !q.is_empty() {
            url.push('?');
            url.push_str(q);
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn glob_match_works() {
        assert!(glob_match("claude-*", "claude-sonnet-4-5"));
        assert!(glob_match("deepseek-*", "DeepSeek-Reasoner"));
        assert!(glob_match("*", "anything"));
        assert!(glob_match("gpt-4?", "gpt-4o"));
        assert!(!glob_match("claude-*", "gpt-4o"));
    }

    #[test]
    fn build_url_dedups_v1() {
        assert_eq!(
            build_upstream_url("https://ark.cn-beijing.volces.com/api/v3", "/v1/chat/completions", None),
            "https://ark.cn-beijing.volces.com/api/v3/chat/completions"
        );
        assert_eq!(
            build_upstream_url("https://api.openai.com/v1", "/v1/chat/completions", None),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            build_upstream_url("https://open.bigmodel.cn/api/paas/v4", "/v1/chat/completions", None),
            "https://open.bigmodel.cn/api/paas/v4/chat/completions"
        );
        assert_eq!(
            build_upstream_url("https://api.deepseek.com", "/v1/chat/completions", None),
            "https://api.deepseek.com/v1/chat/completions"
        );
    }

    #[test]
    fn auto_routes_openai_path_to_matching_enabled_channel() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();

        store::upsert_channel(
            &conn,
            store::ProxyChannelInput {
                id: None,
                name: "OpenAI 官方".into(),
                slug: "openai".into(),
                protocol: "openai".into(),
                base_url: "https://api.openai.com".into(),
                api_key: Some("sk-openai-test-123456".into()),
                provider_code: Some("openai".into()),
                priority: Some(10),
                weight: None,
                enabled: Some(true),
                timeout_secs: None,
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap();

        let ds = store::upsert_channel(
            &conn,
            store::ProxyChannelInput {
                id: None,
                name: "DeepSeek 官方".into(),
                slug: "deepseek".into(),
                protocol: "openai".into(),
                base_url: "https://api.deepseek.com".into(),
                api_key: Some("sk-deepseek-test-123456".into()),
                provider_code: Some("deepseek".into()),
                priority: Some(100),
                weight: None,
                enabled: Some(true),
                timeout_secs: None,
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap();

        let cfg = store::load_config(&conn);
        let health = ChannelHealth::default();
        let plan = resolve_route(
            &conn,
            &cfg,
            &health,
            &SmoothRounds::new(),
            "/v1/chat/completions",
            Some("deepseek-chat"),
            None,
            &now_iso(),
        );

        assert_eq!(plan.candidates.len(), 2);
        assert_eq!(plan.candidates[0].channel_id, Some(ds.id));
        assert!(plan.candidates[0].api_key_enc.is_some());
        assert_eq!(plan.how.code(), "auto");
        assert!(plan.affinity.is_none());
    }

    fn now_iso() -> String {
        chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    }

    fn target(id: i64) -> UpstreamTarget {
        UpstreamTarget {
            channel_id: Some(id),
            channel_name: format!("ch-{id}"),
            protocol: "openai".into(),
            base_url: "https://api.deepseek.com".into(),
            api_key_enc: None,
            provider_code: Some("deepseek".into()),
            timeout_secs: 60,
            weight: 1,
            extra_headers_json: None,
            source_hint: "proxy".into(),
            model_override: None,
        }
    }

    #[test]
    fn cooldown_backs_off_with_repeated_failures() {
        let h = ChannelHealth::default();
        // 连续失败：60 秒 → 120 秒 → 300 秒 → 600 秒，之后一直是 600 秒
        for (n, secs) in [(1, 60), (2, 120), (3, 300), (4, 600), (5, 600)] {
            h.mark_unhealthy(1, 60);
            assert_eq!(h.strikes(1), n);
            let left = h.cooldown_left(1).expect("应在冷却中");
            assert!(
                left > Duration::from_secs(secs - 1) && left <= Duration::from_secs(secs),
                "第 {n} 次失败应冷却约 {secs} 秒, 实际 {} 秒",
                left.as_secs()
            );
        }
        // 别的渠道不受影响
        assert!(!h.is_in_cooldown(2));
        // 恢复一次就清零
        h.mark_healthy(1);
        assert!(!h.is_in_cooldown(1));
        assert_eq!(h.strikes(1), 0);
    }

    #[test]
    fn a_rest_that_expires_without_an_answer_does_not_reset_the_ladder() {
        let h = ChannelHealth::default();
        // 冷却 0 秒：立刻到期，但渠道并没有答上来
        h.mark_unhealthy(1, 0);
        assert!(!h.is_in_cooldown(1));
        // 紧接着又失败：接着往上升（第二次，2 倍），而不是从头算起
        h.mark_unhealthy(1, 60);
        assert_eq!(h.strikes(1), 2);
        let left = h.cooldown_left(1).unwrap();
        assert!(
            left > Duration::from_secs(119) && left <= Duration::from_secs(120),
            "应冷却约 120 秒, 实际 {} 秒",
            left.as_secs()
        );
        // 答上来一次才清零
        h.mark_healthy(1);
        h.mark_unhealthy(1, 60);
        assert_eq!(h.strikes(1), 1);
    }

    #[test]
    fn retry_after_is_the_floor_not_the_ceiling() {
        let h = ChannelHealth::default();
        // 上游说等 90 秒：第一次就按 90 秒歇
        h.mark_unhealthy(1, 90);
        let left = h.cooldown_left(1).unwrap();
        assert!(left > Duration::from_secs(89) && left <= Duration::from_secs(90));
        // 紧接着又失败：按倍数放大，而不是退回基础时长
        h.mark_unhealthy(1, 90);
        let left = h.cooldown_left(1).unwrap();
        assert!(left > Duration::from_secs(179) && left <= Duration::from_secs(180));
    }

    #[test]
    fn promote_keeps_a_permutation_and_refuses_bad_indexes() {
        let mut list = vec![target(1), target(2), target(3)];
        assert!(promote(&mut list, 2));
        let ids: Vec<_> = list.iter().map(|t| t.channel_id).collect();
        assert_eq!(ids, vec![Some(3), Some(1), Some(2)]);
        assert!(promote(&mut list, 0), "已经在首位");
        // 越界：退回原序
        assert!(!promote(&mut list, 7));
        let ids: Vec<_> = list.iter().map(|t| t.channel_id).collect();
        assert_eq!(ids, vec![Some(3), Some(1), Some(2)]);
    }

    #[test]
    fn promote_detects_a_non_permutation() {
        let before = vec![target(1), target(2), target(3)];
        // 伪造一个「排序后」的结果：丢了 3、重复了 1
        let after = vec![target(2), target(1), target(1)];
        assert!(!is_permutation(&before, &after));
        assert!(is_permutation(&before, &[target(2), target(3), target(1)]));
    }

    fn channel(conn: &Connection, name: &str) -> store::ProxyChannel {
        store::upsert_channel(
            conn,
            store::ProxyChannelInput {
                id: None,
                name: name.into(),
                slug: name.to_ascii_lowercase(),
                protocol: "openai".into(),
                base_url: "https://api.deepseek.com".into(),
                api_key: Some(format!("sk-{}-123456", name.to_ascii_lowercase())),
                provider_code: Some("deepseek".into()),
                priority: Some(10),
                weight: Some(1),
                enabled: Some(true),
                timeout_secs: None,
                extra_headers_json: None,
                models: None,
            },
        )
        .unwrap()
    }

    /// 两个渠道 + 一条路由，策略由参数决定。
    fn two_channel_route(strategy: &str) -> (Arc<Mutex<Connection>>, i64, i64) {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();
        let a = channel(&conn, "A");
        let b = channel(&conn, "B");
        store::upsert_route(
            &conn,
            store::ProxyRouteInput {
                id: None,
                name: "r".into(),
                match_type: "model_exact".into(),
                match_pattern: "deepseek-chat".into(),
                target_channel_id: a.id,
                fallback_channel_ids: Some(vec![b.id]),
                rewrite_model: None,
                priority: Some(10),
                enabled: Some(true),
                lb_strategy: Some(strategy.into()),
            },
        )
        .unwrap();
        (Arc::new(Mutex::new(conn)), a.id, b.id)
    }

    /// 两个渠道的 weighted 路由：对话留在回答过它的渠道上，哪怕轮到另一个。
    ///
    /// 注意：写亲和记录时不能持有连接锁 —— `remember` 自己会去锁同一把锁。
    #[test]
    fn weighted_route_keeps_a_conversation_on_its_answerer() {
        let (shared, a_id, b_id) = two_channel_route("weighted");
        let health = ChannelHealth::default();
        let rounds = SmoothRounds::new();
        let now = now_iso();
        let conv = Conversation {
            key: "hdr:x-session-id:s1".into(),
            within: false,
        };
        let mid_turn = Conversation {
            key: conv.key.clone(),
            within: true,
        };
        let route = |conn: &Connection, c: Option<&Conversation>| {
            resolve_route(
                conn,
                &store::load_config(conn),
                &health,
                &rounds,
                "/v1/chat/completions",
                Some("deepseek-chat"),
                c,
                &now,
            )
        };

        // 没人回答过：按轮次走，第一轮是 A
        let key = {
            let conn = shared.lock().unwrap();
            let plan = route(&conn, Some(&conv));
            assert_eq!(plan.candidates[0].channel_id, Some(a_id));
            let aff = plan.affinity.expect("对话可识别，应有亲和结论");
            assert_eq!(aff.why, Why::First);
            assert_eq!(aff.channel_id, None);
            assert_eq!(plan.how.code(), "rule");
            // 记录按路由隔离
            assert!(
                aff.key.starts_with("route/") && aff.key.ends_with("|hdr:x-session-id:s1"),
                "got {}",
                aff.key
            );
            aff.key
        };

        // B 回答过它、缓存值得留：之后每一轮都留在 B（轮次会轮到 A，亲和把 B 留在首位）
        let sticks = affinity::Affinity::new(Arc::clone(&shared));
        sticks.remember(&key, b_id, 3000, 200, &now);
        {
            let conn = shared.lock().unwrap();
            let mut saw_round_pick_a = false;
            for _ in 0..4 {
                let p = route(&conn, Some(&conv));
                assert_eq!(p.candidates[0].channel_id, Some(b_id));
                let aff = p.affinity.as_ref().unwrap();
                assert_eq!(aff.why, Why::Cache);
                assert_eq!(aff.channel_id, Some(b_id));
                // 轮次选中的是 A：这一轮实际由 B 回答，server 会改记给 B
                if p.weighted.as_ref().unwrap().picked == a_id.to_string() {
                    saw_round_pick_a = true;
                }
            }
            assert!(saw_round_pick_a, "四轮里应至少有一轮轮到 A");
        }

        // 缓存太少：不值得留
        sticks.remember(&key, b_id, 10, 20, &now);
        {
            let conn = shared.lock().unwrap();
            let p = route(&conn, Some(&conv));
            assert_eq!(p.affinity.as_ref().unwrap().why, Why::NoCache);
        }

        // 轮内：工具结果回传，缓存再少也留着
        {
            let conn = shared.lock().unwrap();
            let p = route(&conn, Some(&mid_turn));
            assert_eq!(p.candidates[0].channel_id, Some(b_id));
            assert_eq!(p.affinity.as_ref().unwrap().why, Why::Turn);
        }

        // 缓存值得留，但 B 冷却中：不硬留，按轮次走
        sticks.remember(&key, b_id, 3000, 200, &now);
        health.mark_unhealthy(b_id, 60);
        {
            let conn = shared.lock().unwrap();
            let p = route(&conn, Some(&conv));
            assert_eq!(p.candidates[0].channel_id, Some(a_id));
            assert_eq!(p.affinity.as_ref().unwrap().why, Why::Resting);
        }

        // 识别不出对话：不做亲和
        {
            let conn = shared.lock().unwrap();
            let p = route(&conn, None);
            assert!(p.affinity.is_none());
        }
    }

    /// failover 路由不介入亲和：主渠道恒在首位，对话不会钉在备用渠道上。
    #[test]
    fn failover_route_ignores_affinity() {
        let (shared, a_id, b_id) = two_channel_route("failover");
        let now = now_iso();
        let conv = Conversation {
            key: "hist:abc".into(),
            within: true,
        };
        // failover 路由不查亲和：这条记录写在哪都不影响它
        affinity::Affinity::new(Arc::clone(&shared)).remember("route/any|hist:abc", b_id, 9000, 0, &now);
        let conn = shared.lock().unwrap();
        let p = resolve_route(
            &conn,
            &store::load_config(&conn),
            &ChannelHealth::default(),
            &SmoothRounds::new(),
            "/v1/chat/completions",
            Some("deepseek-chat"),
            Some(&conv),
            &now,
        );
        assert_eq!(p.candidates[0].channel_id, Some(a_id), "主渠道恒在首位");
        assert!(p.affinity.is_none());
        assert!(p.weighted.is_none());
    }

    /// 同一个会话走两条不同的加权路由（主对话与标题生成之类）：各留各的渠道，互不覆盖。
    #[test]
    fn two_routes_keep_separate_sticks_for_one_session() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();
        let a = channel(&conn, "A");
        let b = channel(&conn, "B");
        let route_of = |model: &str, target: i64, fallback: i64| {
            store::upsert_route(
                &conn,
                store::ProxyRouteInput {
                    id: None,
                    name: format!("r-{model}"),
                    match_type: "model_exact".into(),
                    match_pattern: model.into(),
                    target_channel_id: target,
                    fallback_channel_ids: Some(vec![fallback]),
                    rewrite_model: None,
                    priority: Some(10),
                    enabled: Some(true),
                    lb_strategy: Some("weighted".into()),
                },
            )
            .unwrap()
        };
        let r1 = route_of("m1", a.id, b.id);
        route_of("m2", b.id, a.id);
        let shared = Arc::new(Mutex::new(conn));

        let now = now_iso();
        let conv = Conversation {
            key: "hdr:x-session-id:same".into(),
            within: false,
        };
        // 路由 r1 下，这个对话由 A 回答过
        affinity::Affinity::new(Arc::clone(&shared))
            .remember(&format!("route/{}|{}", r1.id, conv.key), a.id, 5000, 0, &now);

        let conn = shared.lock().unwrap();
        let cfg = store::load_config(&conn);
        let health = ChannelHealth::default();
        let p1 = resolve_route(
            &conn, &cfg, &health, &SmoothRounds::new(), "/v1/chat/completions",
            Some("m1"), Some(&conv), &now,
        );
        assert_eq!(p1.candidates[0].channel_id, Some(a.id), "r1 下应留在 A");
        assert_eq!(p1.affinity.as_ref().unwrap().why, Why::Cache);

        let p2 = resolve_route(
            &conn, &cfg, &health, &SmoothRounds::new(), "/v1/chat/completions",
            Some("m2"), Some(&conv), &now,
        );
        assert_eq!(
            p2.affinity.as_ref().unwrap().why,
            Why::First,
            "r2 下没人回答过它，不该被 r1 的记录影响"
        );
        assert_eq!(p2.candidates[0].channel_id, Some(b.id), "r2 按自己的轮次走");
    }

}
