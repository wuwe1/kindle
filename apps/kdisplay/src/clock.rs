//! 本地时间：UTC + 固定偏移（kdisplay.sh 设置 KINDLE_UTC_OFFSET_MIN，默认 +480 即 UTC+8）。

use std::time::{SystemTime, UNIX_EPOCH};

/// 当前分钟数（自 1970 年起），用来判断时钟是否需要刷新
pub fn minute() -> i64 {
    now_secs() / 60
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// 本地时间 = UTC + 固定偏移（kdisplay.sh 设置 KINDLE_UTC_OFFSET_MIN，默认 +480 即 UTC+8）。
///
/// 不用 libc 的 localtime_r：musl ≥1.2 的 time_t 是 64 位，而 libc crate 在这个目标上仍按 32 位声明，
/// 调用会读错参数（和 evdev 事件要手工解析是同一个问题，见 eink::input）。
#[derive(Debug, PartialEq, Eq)]
pub struct Local {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub min: u32,
    pub sec: u32,
    /// 0 = 星期日
    pub wday: usize,
}

pub fn local(t: i64) -> Local {
    let offset: i64 = std::env::var("KINDLE_UTC_OFFSET_MIN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(480);
    to_civil(t + offset * 60)
}

/// Unix 秒 → 公历日期时间（Howard Hinnant 的 civil_from_days 算法）
fn to_civil(t: i64) -> Local {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    Local {
        year,
        month,
        day,
        hour: (secs / 3600) as u32,
        min: (secs % 3600 / 60) as u32,
        sec: (secs % 60) as u32,
        wday: (days + 4).rem_euclid(7) as usize, // 1970-01-01 是星期四
    }
}

/// 日志用的时间戳，如 2026-12-04 14:37:05
pub fn stamp() -> String {
    let t = local(now_secs());
    format!(
        "{}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.year, t.month, t.day, t.hour, t.min, t.sec
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(
            to_civil(0),
            Local {
                year: 1970,
                month: 1,
                day: 1,
                hour: 0,
                min: 0,
                sec: 0,
                wday: 4
            }
        );
        // 2026-12-04 06:03 UTC，星期五
        assert_eq!(
            to_civil(1_796_364_180),
            Local {
                year: 2026,
                month: 12,
                day: 4,
                hour: 6,
                min: 3,
                sec: 0,
                wday: 5
            }
        );
        // 闰年 2024-02-29 23:59 UTC，星期四
        assert_eq!(
            to_civil(1_709_251_140),
            Local {
                year: 2024,
                month: 2,
                day: 29,
                hour: 23,
                min: 59,
                sec: 0,
                wday: 4
            }
        );
    }
}
