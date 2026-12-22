//! 时间和内存的显示格式（定稿 R-13、原型 app.js 的 rel 与 fmtMB）。
//! 时间差文案中英文两套，跟随系统语言；15 秒内「刚刚」，12 小时往后
//! 按本地时区的自然日显示「今天/昨天/M月D日」。本地时区换算用 libc 的
//! localtime_r，属于纯换算，不是 AGENTS.md 里禁止的进程/端口/文件系统操作。

use psmate_proto::Lang;

const SECOND: i64 = 1_000;
const MINUTE: i64 = 60_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 86_400_000;

/// 英文月份三字母缩写，tm_mon 从 0 起。
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// 相对时间（定稿 R-13）：差值 15 秒内「刚刚」/"just now"，然后
/// 「N 秒前」/"Ns ago"、"N 分钟前"/"Nm ago"、"N 小时前"/"Nh ago"（到 12 小时），
/// 再往后中文「今天 HH:MM」「昨天 HH:MM」「M月D日」，英文 "HH:MM"
/// "Yesterday HH:MM" "Mon DD"（月份三字母缩写）。今天、昨天按本机本地时区
/// 的自然日判定；文案和阈值对齐原型 app.js 的 rel()。
pub fn rel_time(now_ms: i64, t_ms: i64, lang: Lang) -> String {
    let diff = now_ms - t_ms;
    let (just_now, secs, mins, hours) = match lang {
        Lang::Zh => ("刚刚", " 秒前", " 分钟前", " 小时前"),
        Lang::En => ("just now", "s ago", "m ago", "h ago"),
    };
    if diff < 15 * SECOND {
        return just_now.to_string();
    }
    if diff < MINUTE {
        return format!("{}{secs}", diff / SECOND);
    }
    if diff < HOUR {
        return format!("{}{mins}", diff / MINUTE);
    }
    if diff < 12 * HOUR {
        return format!("{}{hours}", diff / HOUR);
    }
    // 12 小时往后：换成本地时区的日历时刻，按自然日分档。
    let t = local_tm(t_ms.div_euclid(SECOND));
    let hm = format!("{:02}:{:02}", t.tm_hour, t.tm_min);
    // 昨天 = now 减一天的自然日，跨月跨年也对（原型 app.js 的做法）。
    let yesterday = local_tm((now_ms - DAY).div_euclid(SECOND));
    let today = local_tm(now_ms.div_euclid(SECOND));
    let same_day = |a: &libc::tm, b: &libc::tm| {
        a.tm_year == b.tm_year && a.tm_mon == b.tm_mon && a.tm_mday == b.tm_mday
    };
    if same_day(&t, &today) {
        match lang {
            Lang::Zh => format!("今天 {hm}"),
            Lang::En => hm,
        }
    } else if same_day(&t, &yesterday) {
        match lang {
            Lang::Zh => format!("昨天 {hm}"),
            Lang::En => format!("Yesterday {hm}"),
        }
    } else {
        match lang {
            Lang::Zh => format!("{}月{}日", t.tm_mon + 1, t.tm_mday),
            Lang::En => format!("{} {}", MONTHS[t.tm_mon as usize], t.tm_mday),
        }
    }
}

/// Unix 秒 ⇒ 本地时区的日历时间。换算失败时保留零值，退化成 1970-01-01。
fn local_tm(secs: i64) -> libc::tm {
    let mut tm = libc::tm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 0,
        tm_mon: 0,
        tm_year: 0,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
        tm_gmtoff: 0,
        tm_zone: std::ptr::null_mut(),
    };
    let secs = secs as libc::time_t;
    unsafe {
        libc::localtime_r(&secs, &mut tm);
    }
    tm
}

/// 内存显示（定稿 R-13、原型 fmtMB）：按十进制 MB（1 MB = 1_000_000 字节），
/// 1000 MB 起显示 GB 一位小数，否则整数 MB（四舍五入，对齐原型的
/// Math.round）；中英文同格式，纯数字加单位。
pub fn fmt_mb(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else {
        format!("{} MB", mb.round() as u64)
    }
}
