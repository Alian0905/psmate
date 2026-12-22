//! 时间和内存格式化的测试。时间用固定时间戳构造，不依赖 SystemTime::now：
//! 基准时刻是本地时区的 2026-12-23 14:05，自然日换算走 libc::mktime，
//! 和 rel_time 内部的 localtime_r 用同一套本地时区规则。

use psmate_core::format::{fmt_mb, rel_time};
use psmate_proto::Lang;

/// 本地时区的某天某时刻 ⇒ 毫秒时间戳（测试构造固定时间用）。
fn local_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
    let mut tm = libc::tm {
        tm_sec: 0,
        tm_min: minute as i32,
        tm_hour: hour as i32,
        tm_mday: day as i32,
        tm_mon: month as i32 - 1,
        tm_year: year - 1900,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: -1,
        tm_gmtoff: 0,
        tm_zone: std::ptr::null_mut(),
    };
    let secs = unsafe { libc::mktime(&mut tm) };
    assert!(secs >= 0, "mktime 换算失败");
    secs * 1000
}

/// 当作「今天」的固定基准时刻：本地时区 2026-12-23 14:05。
fn now_ms() -> i64 {
    local_ms(2026, 12, 23, 14, 5)
}

const HOUR: i64 = 3_600_000;

#[test]
fn rel_time_thresholds_zh() {
    let now = now_ms();
    // 阈值两侧各取一个：14 秒/15 秒
    assert_eq!(rel_time(now, now - 14_000, Lang::Zh), "刚刚");
    assert_eq!(rel_time(now, now - 15_000, Lang::Zh), "15 秒前");
    // 60 秒两侧：59 秒/60 秒
    assert_eq!(rel_time(now, now - 59_000, Lang::Zh), "59 秒前");
    assert_eq!(rel_time(now, now - 60_000, Lang::Zh), "1 分钟前");
    // 1 小时两侧：3599 秒/3600 秒
    assert_eq!(rel_time(now, now - 3_599_000, Lang::Zh), "59 分钟前");
    assert_eq!(rel_time(now, now - HOUR, Lang::Zh), "1 小时前");
    // 12 小时两侧：11.9 小时仍是小时前，12 小时整起按自然日（now-12h 是当天 02:05）
    assert_eq!(rel_time(now, now - 42_840_000, Lang::Zh), "11 小时前");
    assert_eq!(rel_time(now, now - 12 * HOUR, Lang::Zh), "今天 02:05");
    // 昨天、更早（M月D日不补零）
    assert_eq!(
        rel_time(now, local_ms(2026, 12, 22, 10, 0), Lang::Zh),
        "昨天 10:00"
    );
    assert_eq!(
        rel_time(now, local_ms(2026, 12, 20, 10, 0), Lang::Zh),
        "12月20日"
    );
    assert_eq!(
        rel_time(now, local_ms(2026, 11, 5, 8, 30), Lang::Zh),
        "11月5日"
    );
}

#[test]
fn rel_time_thresholds_en() {
    let now = now_ms();
    assert_eq!(rel_time(now, now - 14_000, Lang::En), "just now");
    assert_eq!(rel_time(now, now - 15_000, Lang::En), "15s ago");
    assert_eq!(rel_time(now, now - 59_000, Lang::En), "59s ago");
    assert_eq!(rel_time(now, now - 60_000, Lang::En), "1m ago");
    assert_eq!(rel_time(now, now - 3_599_000, Lang::En), "59m ago");
    assert_eq!(rel_time(now, now - HOUR, Lang::En), "1h ago");
    assert_eq!(rel_time(now, now - 42_840_000, Lang::En), "11h ago");
    // 英文今天只显示时刻；昨天的时刻照常带
    assert_eq!(rel_time(now, now - 12 * HOUR, Lang::En), "02:05");
    assert_eq!(
        rel_time(now, local_ms(2026, 12, 22, 10, 0), Lang::En),
        "Yesterday 10:00"
    );
    // 更早用英文月份三字母缩写，日不补零
    assert_eq!(
        rel_time(now, local_ms(2026, 12, 20, 10, 0), Lang::En),
        "Dec 20"
    );
    assert_eq!(
        rel_time(now, local_ms(2026, 11, 5, 8, 30), Lang::En),
        "Nov 5"
    );
}

#[test]
fn locale_picks_language() {
    // 以 zh 开头（不分大小写）⇒ 中文，其余包括空串 ⇒ 英文
    assert_eq!(Lang::from_locale("zh_CN.UTF-8"), Lang::Zh);
    assert_eq!(Lang::from_locale("zh"), Lang::Zh);
    assert_eq!(Lang::from_locale("ZH.tw"), Lang::Zh);
    assert_eq!(Lang::from_locale("en_US"), Lang::En);
    assert_eq!(Lang::from_locale("C"), Lang::En);
    assert_eq!(Lang::from_locale(""), Lang::En);
}

#[test]
fn mb_and_gb() {
    // 中英文同格式，纯数字加单位；MB 按十进制（1 MB = 1_000_000 字节）
    assert_eq!(fmt_mb(486_000_000), "486 MB");
    assert_eq!(fmt_mb(999_000_000), "999 MB");
    assert_eq!(fmt_mb(1_000_000_000), "1.0 GB");
    assert_eq!(fmt_mb(1_843_000_000), "1.8 GB");
    // 486.5 MB 四舍五入进到 487（对齐原型 Math.round，不是截断）
    assert_eq!(fmt_mb(486_500_000), "487 MB");
}
