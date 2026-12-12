//! 平滑加权轮询（NGINX smooth weighted round-robin）。
//!
//! 取代"按权重随机抽一个"的旧做法。权重 3 和 1 的两个成员，顺序是
//! a, a, b, a 而不是随机的 —— 比例在少数几次请求内就成立，而不是只在
//! 长期平均上成立。对只有几个渠道的本地网关，这个差别是可见的。
//!
//! 三条性质：
//!   - 冷却中的成员被排除在本轮之外，其余成员按自己的权重分摊它的份额，
//!     它恢复后接回自己的份额；
//!   - 已经不在池里的成员会从状态中移除，不会无限增长；
//!   - 权重做饱和求和与封顶，两个 `i64::MAX` 不会让求和溢出。
//!
//! 轮次按 `pool` 名字分开记。命名约定：`route/<id>` 与 `channel/<id>`，
//! 同一渠道出现在不同路由下时各自独立轮转。

use std::collections::HashMap;
use std::sync::Mutex;

/// 单个权重的上限。足够大以表达任何现实配置，同时保证求和不溢出。
pub const MAX_WEIGHT: i64 = 1_000_000;

#[derive(Default)]
struct Round {
    /// 成员 id → 当前权重
    cur: HashMap<String, i64>,
    /// 上一轮选中了谁（供 `charge_to` 改记）
    last: Option<String>,
    /// 上一轮的总权重（供 `charge_to` 改记）
    total: i64,
}

/// 全部轮次的状态。进程内、重启即失 —— 轮转位置不值得持久化。
#[derive(Default)]
pub struct SmoothRounds {
    rounds: Mutex<HashMap<String, Round>>,
}

impl SmoothRounds {
    pub fn new() -> Self {
        Self::default()
    }

    /// 选出 `pool` 这一轮该谁上，返回它在 `ids` 里的下标；全员冷却时返回 `None`。
    ///
    /// `ids` / `weights` / `resting` 三者等长。重复的 id 只保留第一次出现。
    /// 权重为 0 或负数的成员按 1 计（与旧的 `weight.max(1)` 一致）。
    pub fn pick(
        &self,
        pool: &str,
        ids: &[String],
        weights: &[i64],
        resting: &[bool],
    ) -> Option<usize> {
        let n = ids.len();
        debug_assert!(weights.len() == n && resting.len() == n);

        let mut rounds = self.rounds.lock().unwrap_or_else(|e| e.into_inner());
        let round = rounds.entry(pool.to_string()).or_default();

        // 去重后的成员表：重复 id 只算一次
        let mut order: Vec<&str> = Vec::with_capacity(n);
        for id in ids {
            if !order.iter().any(|x| *x == id.as_str()) {
                order.push(id.as_str());
            }
        }

        // 已经不在池里的成员移出状态
        round.cur.retain(|k, _| order.iter().any(|x| *x == k.as_str()));

        let mut best: Option<&str> = None;
        let mut best_cur = i64::MIN;
        let mut total: i64 = 0;

        for id in &order {
            let idx = ids.iter().position(|x| x.as_str() == *id)?;
            if resting.get(idx).copied().unwrap_or(false) {
                continue;
            }
            let w = weights
                .get(idx)
                .copied()
                .unwrap_or(1)
                .clamp(1, MAX_WEIGHT);
            let entry = round.cur.entry((*id).to_string()).or_insert(0);
            *entry = entry.saturating_add(w);
            total = total.saturating_add(w);
            // 严格大于：并列时保留靠前的，行为可预测
            if *entry > best_cur {
                best_cur = *entry;
                best = Some(id);
            }
        }

        let chosen = best?;
        if let Some(v) = round.cur.get_mut(chosen) {
            *v = v.saturating_sub(total);
        }
        round.last = Some(chosen.to_string());
        round.total = total;
        ids.iter().position(|x| x.as_str() == chosen)
    }

    /// 把 `pool` 上一轮记在 `picked` 头上的份额改记给 `kept`。
    ///
    /// 用于"实际回答的不是选中的那个"——例如故障转移到备用渠道，
    /// 或将来会话亲和把对话留在了别处。改记之后轮次统计的才是真实负载。
    /// `kept` 不在池里、或上一轮选中的不是 `picked` 时什么也不做。
    pub fn charge_to(&self, pool: &str, picked: &str, kept: &str) {
        let mut rounds = self.rounds.lock().unwrap_or_else(|e| e.into_inner());
        let Some(round) = rounds.get_mut(pool) else {
            return;
        };
        if round.last.as_deref() != Some(picked) {
            return;
        }
        if !round.cur.contains_key(kept) {
            return;
        }
        if let Some(v) = round.cur.get_mut(picked) {
            *v = v.saturating_add(round.total);
        }
        if let Some(v) = round.cur.get_mut(kept) {
            *v = v.saturating_sub(round.total);
        }
        round.last = Some(kept.to_string());
    }

    /// 清掉 `pool` 的轮次；不给名字则清全部。
    pub fn forget(&self, pool: Option<&str>) {
        let mut rounds = self.rounds.lock().unwrap_or_else(|e| e.into_inner());
        match pool {
            Some(p) => {
                rounds.remove(p);
            }
            None => rounds.clear(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// 权重 3 和 1：8 次里 a 拿 6 次、b 拿 2 次，且分布是平滑的而非随机聚团。
    #[test]
    fn weights_are_spread_smoothly() {
        let r = SmoothRounds::new();
        let ids = ids(&["a", "b"]);
        let weights = [3, 1];
        let resting = [false, false];

        let mut seq = Vec::new();
        let mut count = [0usize; 2];
        for _ in 0..8 {
            let i = r.pick("p", &ids, &weights, &resting).unwrap();
            seq.push(ids[i].clone());
            count[i] += 1;
        }
        assert_eq!(count[0], 6, "权重 3 应得 6/8: {seq:?}");
        assert_eq!(count[1], 2, "权重 1 应得 2/8: {seq:?}");

        // 周期为 4，且每个周期内比例精确（3:1）—— 这才是平滑的含义。
        // 注意不能断言"不聚团"：3:1 的 SWRR 序列是 a,a,b,a,a,a,b,a，
        // 确实会出现连续三次 a（magpie 的注释也是这么写的）。
        assert_eq!(&seq[..4], &seq[4..], "应按周期 4 重复: {seq:?}");
        for w in seq.windows(4) {
            let a = w.iter().filter(|x| x.as_str() == "a").count();
            assert_eq!(a, 3, "每个周期应恰好 3 个 a: {seq:?}");
        }
        // 与随机抽签的区别：不会出现 a,a,a,a,b,b,b,b 这样的聚团
        assert_ne!(seq, vec!["a", "a", "a", "a", "b", "b", "b", "b"]);
    }

    #[test]
    fn equal_weights_round_robin_in_order() {
        let r = SmoothRounds::new();
        let ids = ids(&["a", "b", "c"]);
        let weights = [1, 1, 1];
        let resting = [false, false, false];
        let mut seq = Vec::new();
        for _ in 0..6 {
            let i = r.pick("p", &ids, &weights, &resting).unwrap();
            seq.push(ids[i].as_str());
        }
        assert_eq!(seq, vec!["a", "b", "c", "a", "b", "c"]);
    }

    /// 冷却中的成员不参与轮转；它恢复后接回自己的份额。
    #[test]
    fn resting_member_is_skipped_then_returns() {
        let r = SmoothRounds::new();
        let ids = ids(&["a", "b"]);
        let weights = [1, 1];

        // b 冷却：全部给 a
        for _ in 0..3 {
            let i = r.pick("p", &ids, &weights, &[false, true]).unwrap();
            assert_eq!(ids[i], "a");
        }
        // b 恢复：它接回自己的份额 —— 之后两轮里它拿到一次，不会被继续饿死。
        // 第一轮是 a：b 冷却期间它的当前权重没被累加，双方并列，按列表顺序取 a。
        let i = r.pick("p", &ids, &weights, &[false, false]).unwrap();
        assert_eq!(ids[i], "a", "并列时按列表顺序");
        let i = r.pick("p", &ids, &weights, &[false, false]).unwrap();
        assert_eq!(ids[i], "b", "b 应拿到自己的份额");
    }

    #[test]
    fn all_resting_returns_none() {
        let r = SmoothRounds::new();
        let ids = ids(&["a", "b"]);
        assert_eq!(r.pick("p", &ids, &[1, 1], &[true, true]), None);
    }

    /// 两个 i64::MAX 权重不能溢出（旧实现的 `sum()` 会回绕）。
    #[test]
    fn huge_weights_do_not_overflow() {
        let r = SmoothRounds::new();
        let ids = ids(&["a", "b"]);
        let weights = [i64::MAX, i64::MAX];
        let resting = [false, false];
        for _ in 0..10 {
            assert!(r.pick("p", &ids, &weights, &resting).is_some());
        }
    }

    /// 权重 0 / 负数按 1 计，与旧实现的 `weight.max(1)` 一致。
    #[test]
    fn zero_and_negative_weights_count_as_one() {
        let r = SmoothRounds::new();
        let ids = ids(&["a", "b"]);
        let weights = [0, -5];
        let resting = [false, false];
        let mut seq = Vec::new();
        for _ in 0..4 {
            let i = r.pick("p", &ids, &weights, &resting).unwrap();
            seq.push(ids[i].as_str());
        }
        assert_eq!(seq, vec!["a", "b", "a", "b"]);
    }

    #[test]
    fn pools_are_independent() {
        let r = SmoothRounds::new();
        let ids = ids(&["a", "b"]);
        let weights = [1, 1];
        let resting = [false, false];
        // 两个池各取一次，都应从头开始（a）
        assert_eq!(ids[r.pick("p1", &ids, &weights, &resting).unwrap()], "a");
        assert_eq!(ids[r.pick("p2", &ids, &weights, &resting).unwrap()], "a");
        assert_eq!(ids[r.pick("p1", &ids, &weights, &resting).unwrap()], "b");
    }

    /// 已移除的成员不再占用状态，轮转不受它影响。
    #[test]
    fn removed_member_does_not_affect_rotation() {
        let r = SmoothRounds::new();
        let resting = [false, false];
        // 先让 b 积累一些当前权重
        r.pick("p", &ids(&["a", "b"]), &[1, 1], &resting);
        r.pick("p", &ids(&["a", "b"]), &[1, 1], &resting);
        // 池里只剩 a：应一直选 a
        for _ in 0..3 {
            let one = ids(&["a"]);
            assert_eq!(r.pick("p", &one, &[1], &[false]).unwrap(), 0);
        }
    }

    #[test]
    fn duplicate_ids_counted_once() {
        let r = SmoothRounds::new();
        let ids = ids(&["a", "a", "b"]);
        let weights = [1, 1, 1];
        let resting = [false, false, false];
        let mut count_a = 0;
        for _ in 0..6 {
            let i = r.pick("p", &ids, &weights, &resting).unwrap();
            if ids[i] == "a" {
                count_a += 1;
            }
        }
        // a 与 b 各占一半，而不是 a 因为出现两次而占 2/3
        assert_eq!(count_a, 3);
    }

    /// 实际回答的不是选中的那个时，把这一轮改记给实际回答者。
    #[test]
    fn charge_to_moves_the_turn() {
        let r = SmoothRounds::new();
        let ids = ids(&["a", "b"]);
        let weights = [1, 1];
        let resting = [false, false];

        let i = r.pick("p", &ids, &weights, &resting).unwrap();
        assert_eq!(ids[i], "a");
        // 实际是 b 回答的：这一轮改记给 b
        r.charge_to("p", "a", "b");
        // 下一轮应轮到 a（因为 b 已经"用掉"了这一轮）
        let i = r.pick("p", &ids, &weights, &resting).unwrap();
        assert_eq!(ids[i], "a", "b 已用掉这一轮，下一轮应轮到 a");
    }

    #[test]
    fn charge_to_ignores_mismatched_or_unknown() {
        let r = SmoothRounds::new();
        let ids = ids(&["a", "b"]);
        let weights = [1, 1];
        let resting = [false, false];
        r.pick("p", &ids, &weights, &resting); // 选中 a
        // 上一轮选中的不是 b：忽略
        r.charge_to("p", "b", "a");
        // kept 不在池里：忽略
        r.charge_to("p", "a", "zzz");
        // 不存在的池：忽略
        r.charge_to("nope", "a", "b");
        // 状态未被破坏：下一轮仍应是 b
        let i = r.pick("p", &ids, &weights, &resting).unwrap();
        assert_eq!(ids[i], "b");
    }

    #[test]
    fn forget_clears_state() {
        let r = SmoothRounds::new();
        let ids = ids(&["a", "b"]);
        let weights = [1, 1];
        let resting = [false, false];
        r.pick("p", &ids, &weights, &resting);
        r.forget(Some("p"));
        assert_eq!(ids[r.pick("p", &ids, &weights, &resting).unwrap()], "a");
        r.pick("p", &ids, &weights, &resting);
        r.forget(None);
        assert_eq!(ids[r.pick("p", &ids, &weights, &resting).unwrap()], "a");
    }

    #[test]
    fn single_member_always_wins() {
        let r = SmoothRounds::new();
        let ids = ids(&["only"]);
        for _ in 0..5 {
            assert_eq!(r.pick("p", &ids, &[7], &[false]).unwrap(), 0);
        }
    }

    #[test]
    fn empty_pool_returns_none() {
        let r = SmoothRounds::new();
        assert_eq!(r.pick("p", &[], &[], &[]), None);
    }
}
