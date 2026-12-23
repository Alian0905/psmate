//! 告警与提示的测试：退出码归一化、退出告警、重复键计数、端口提示、日志级别。
//! 全部纯逻辑，不碰真实服务和文件系统。

use std::collections::BTreeMap;

use psmate_core::hints::{duplicate_counts, exit_warning, level_of, normalize_exit, port_hint};
use psmate_proto::{Level, Warning};

#[test]
fn signal_exit_becomes_128_plus_n() {
    // 被信号杀记 128 + 信号号，退出码只作兜底（SIGKILL=9 ⇒ 137，SIGTERM=15 ⇒ 143）
    assert_eq!(normalize_exit(Some(0), Some(9)), 137);
    assert_eq!(normalize_exit(Some(1), Some(15)), 143);
    // 没有信号时用退出码；两者都没有按 0
    assert_eq!(normalize_exit(Some(1), None), 1);
    assert_eq!(normalize_exit(Some(0), None), 0);
    assert_eq!(normalize_exit(None, None), 0);
}

#[test]
fn zero_exit_has_no_warning() {
    assert_eq!(exit_warning(0), None);
    assert_eq!(exit_warning(1), Some(Warning::Exited { code: 1 }));
    assert_eq!(exit_warning(137), Some(Warning::Exited { code: 137 }));
}

#[test]
fn duplicates_count_per_key() {
    let keys: Vec<String> = ["a", "a", "b"].iter().map(|s| (*s).to_string()).collect();
    let mut got = duplicate_counts(&keys);
    assert_eq!(got.len(), 1);
    assert_eq!(got.remove("a"), Some(2)); // b 只出现一次，不进结果
    assert!(got.is_empty());

    // 同一键出现三次记 3
    let keys: Vec<String> = ["x", "x", "x"].iter().map(|s| (*s).to_string()).collect();
    assert_eq!(
        duplicate_counts(&keys),
        BTreeMap::from([("x".to_string(), 3)])
    );

    // 全部唯一 ⇒ 空表
    let keys: Vec<String> = ["p", "q"].iter().map(|s| (*s).to_string()).collect();
    assert!(duplicate_counts(&keys).is_empty());
}

#[test]
fn port_hint_takes_last_mention() {
    // vite 依次试端口，最后一处才是现在占的
    let tail = [
        "VITE v5.4.11  ready in 312 ms",
        "Port 5173 is in use, trying another one...",
        "Port 5174 is in use, trying another one...",
        "  ➜  Local:   http://localhost:5174/",
    ];
    assert_eq!(port_hint(&tail), Some(5174));

    // 大小写不敏感
    assert_eq!(port_hint(&["PORT 3000 IS IN USE"]), Some(3000));

    // 超 u16 的数字不是真实端口，整条跳过
    assert_eq!(port_hint(&["Port 99999 is in use"]), None);
    // 跳过非法提及后，后面的合法提及照常生效
    assert_eq!(
        port_hint(&["Port 99999 is in use", "Port 5173 is in use"]),
        Some(5173)
    );

    // 没提端口被占就不给提示；含 port 字样的无关行不算数
    assert_eq!(port_hint(&["listening on http://localhost:8080"]), None);
    assert_eq!(port_hint(&["important: nothing here"]), None);
    assert_eq!(port_hint(&[]), None);
}

#[test]
fn level_rules() {
    // ERROR / Exception / Traceback（大小写不敏感）⇒ Error
    assert_eq!(level_of("[ERROR] out of memory"), Level::Error);
    assert_eq!(
        level_of("java.lang.OutOfMemoryException: heap"),
        Level::Error
    );
    assert_eq!(level_of("Traceback (most recent call last):"), Level::Error);
    assert_eq!(level_of("Error: listen EADDRINUSE"), Level::Error);
    // WARN / WARNING ⇒ Warn
    assert_eq!(
        level_of("(node:123) Warning: --seed is deprecated"),
        Level::Warn
    );
    assert_eq!(level_of("warn: vite config changed"), Level::Warn);
    // 其余 Info
    assert_eq!(level_of("ready in 312 ms"), Level::Info);
    assert_eq!(level_of(""), Level::Info);
}
