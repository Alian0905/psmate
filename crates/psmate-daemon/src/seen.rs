//! 新发现跟踪（定稿 F-01）：服务键首次出现时刻的登记簿。
//!
//! 引擎启动后第一轮采样见到的键视为早已存在，不标「新发现」；之后才出现
//! 的键，从首次出现起 9 秒内算新。容器和 brew 服务不参与标新，由 Engine
//! 侧控制不调用 [`Seen::observe`]。

use std::collections::BTreeMap;

/// 新发现的时间窗：键首次出现后 9 秒内标新（定稿 F-01「9 秒后消失」）。
const NEW_WINDOW_MS: i64 = 9_000;

/// 一个键的登记条目。
struct Entry {
    /// 首次出现的时刻。
    first_seen_ms: i64,
    /// 有没有标新资格：首轮见到的键是 false。
    eligible: bool,
}

/// 服务键的新发现登记簿。
pub struct Seen {
    first_seen: BTreeMap<String, Entry>,
}

impl Seen {
    /// 空的登记簿。
    pub fn new() -> Seen {
        Seen {
            first_seen: BTreeMap::new(),
        }
    }

    /// 登记一个首轮见到的键：永远不标新。
    pub fn seed_key(&mut self, key: &str, now_ms: i64) {
        self.first_seen.entry(key.to_string()).or_insert(Entry {
            first_seen_ms: now_ms,
            eligible: false,
        });
    }

    /// 登记一个键的本次出现，返回这行要不要标「新发现」：
    /// 新键立即登记并标新；已有键在首次出现后 9 秒内仍标新。
    pub fn observe(&mut self, key: &str, now_ms: i64) -> bool {
        match self.first_seen.get(key) {
            Some(entry) => entry.eligible && now_ms - entry.first_seen_ms < NEW_WINDOW_MS,
            None => {
                self.first_seen.insert(
                    key.to_string(),
                    Entry {
                        first_seen_ms: now_ms,
                        eligible: true,
                    },
                );
                true
            }
        }
    }
}

impl Default for Seen {
    fn default() -> Self {
        Seen::new()
    }
}

#[cfg(test)]
mod tests {
    use super::Seen;

    #[test]
    fn seed_then_observe_never_marks_new() {
        let mut seen = Seen::new();
        seen.seed_key("abc", 1_000);
        assert!(!seen.observe("abc", 1_100));
        assert!(!seen.observe("abc", 9_000));
        assert!(!seen.observe("abc", 99_000));
    }

    #[test]
    fn fresh_key_is_new_only_within_nine_seconds() {
        let mut seen = Seen::new();
        assert!(seen.observe("new", 1_000));
        assert!(seen.observe("new", 9_999));
        assert!(!seen.observe("new", 10_000));
    }
}
