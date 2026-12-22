//! 告警与提示（定稿 R-9）：退出码归一化、退出告警、重复实例计数、
//! 端口被占提示、日志级别。输入都是现成的行和数字，纯逻辑，不做系统调用。

use std::collections::BTreeMap;

use psmate_proto::{Level, Warning};

/// 归一化退出码：被信号杀的记 128 + 信号号（SIGKILL=9 ⇒ 137，SIGTERM=15 ⇒ 143）；
/// 没有信号时用退出码，两者都没有按 0。
pub fn normalize_exit(code: Option<i32>, signal: Option<i32>) -> i32 {
    match signal {
        Some(n) => 128 + n,
        None => code.unwrap_or(0),
    }
}

/// 非 0 退出码给退出告警，0 没有告警（定稿 R-9：只有托管的有，非 0 才标）。
pub fn exit_warning(code: i32) -> Option<Warning> {
    if code == 0 {
        None
    } else {
        Some(Warning::Exited { code })
    }
}

/// 同一键出现超过一次才算重复实例（定稿 R-9「2 个实例」），返回这些键和次数。
pub fn duplicate_counts(keys: &[String]) -> BTreeMap<String, u32> {
    let mut all: BTreeMap<&str, u32> = BTreeMap::new();
    for key in keys {
        *all.entry(key.as_str()).or_insert(0) += 1;
    }
    all.into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(key, count)| (key.to_string(), count))
        .collect()
}

/// 在日志末尾若干行里找「Port N is in use」（大小写不敏感，N 是数字）。
/// 多处命中取最后一处——vite 依次试端口，最后一处才是现在占的；没有则 None。
pub fn port_hint(tail: &[&str]) -> Option<u16> {
    let mut last = None;
    for line in tail {
        for port in ports_in_line(line) {
            last = Some(port);
        }
    }
    last
}

/// 从一行里按出现顺序找出所有「port N is in use」的 N。
fn ports_in_line(line: &str) -> Vec<u16> {
    let lower = line.to_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("port") {
        let at = from + rel;
        from = at + "port".len();
        // 「port」前面不能是字母数字，免得命中 important、support 这类词
        if lower[..at]
            .bytes()
            .next_back()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        {
            continue;
        }
        // port 后面是空白加数字，数字之后（可隔空白）紧跟 is in use
        let rest = lower[from..].trim_start();
        let digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits_len == 0 || !rest[digits_len..].trim_start().starts_with("is in use") {
            continue;
        }
        // 超出 u16 的数字不是真实端口，跳过这处不整个放弃
        if let Ok(port) = rest[..digits_len].parse::<u16>() {
            found.push(port);
        }
    }
    found
}

/// 日志行级别：含 ERROR / Exception / Traceback（大小写不敏感）⇒ Error；
/// 含 WARN / WARNING ⇒ Warn；其余 Info。Error 优先于 Warn。
pub fn level_of(line: &str) -> Level {
    let lower = line.to_lowercase();
    if lower.contains("error") || lower.contains("exception") || lower.contains("traceback") {
        Level::Error
    } else if lower.contains("warn") {
        Level::Warn
    } else {
        Level::Info
    }
}
