// ---------------------------------------------------------------- time runtime
//
// `format_time`, `parse_time` and `weekday` on times in milliseconds since
// 1970-01-01 00:00 UTC (what `now_ms` gives). One file, used twice like
// html_runtime.rs: compiled programs carry its text, and the reference
// interpreter compiles it (`include!`), so both read and write times alike.
// Plain Rust for editions 2015, 2021 and 2024, without `use` lines.
//
// Patterns: `YYYY` year, `MM` month, `DD` day, `hh` hour (00-23), `mm` minute,
// `ss` second, `SSS` millisecond; every other character stands for itself.
// Times are UTC: add the offset for a local time (Baghdad: 3 * 3_600_000).

/// (year, month 1-12, day 1-31) of a day counted from 1970-01-01
/// (Howard Hinnant's civil-from-days).
#[allow(dead_code)]
fn __rt_civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// Days from 1970-01-01 to a date (days-from-civil).
#[allow(dead_code)]
fn __rt_days(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[allow(dead_code)]
fn __rt_month_days(year: i64, month: i64) -> i64 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The time as text in `pattern`.
#[allow(dead_code)]
pub fn __rt_format_time(ms: i64, pattern: &str) -> String {
    let days = ms.div_euclid(86_400_000);
    let rest = ms.rem_euclid(86_400_000);
    let (year, month, day) = __rt_civil(days);
    let fields: [(&str, String); 7] = [
        ("YYYY", format!("{:04}", year)),
        ("SSS", format!("{:03}", rest % 1_000)),
        ("MM", format!("{:02}", month)),
        ("DD", format!("{:02}", day)),
        ("hh", format!("{:02}", rest / 3_600_000)),
        ("mm", format!("{:02}", rest / 60_000 % 60)),
        ("ss", format!("{:02}", rest / 1_000 % 60)),
    ];
    let mut out = String::new();
    let mut i = 0;
    let bytes = pattern.as_bytes();
    'outer: while i < bytes.len() {
        for (token, value) in fields.iter() {
            if pattern[i..].starts_with(token) {
                out.push_str(value);
                i += token.len();
                continue 'outer;
            }
        }
        let c = pattern[i..].chars().next().unwrap_or(' ');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// The time `text` gives in `pattern`, or `None` when it does not match
/// exactly or names a date that does not exist (2026-02-30).
#[allow(dead_code)]
pub fn __rt_parse_time(text: &str, pattern: &str) -> Option<i64> {
    let (mut year, mut month, mut day) = (1970i64, 1i64, 1i64);
    let (mut hour, mut minute, mut second, mut milli) = (0i64, 0i64, 0i64, 0i64);
    let mut t = 0;
    let mut p = 0;
    let tokens: [(&str, usize); 7] = [
        ("YYYY", 4),
        ("SSS", 3),
        ("MM", 2),
        ("DD", 2),
        ("hh", 2),
        ("mm", 2),
        ("ss", 2),
    ];
    'outer: while p < pattern.len() {
        for (token, width) in tokens.iter() {
            if pattern[p..].starts_with(token) {
                let digits = text.get(t..t + width)?;
                if !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let n: i64 = digits.parse().ok()?;
                match *token {
                    "YYYY" => year = n,
                    "MM" => month = n,
                    "DD" => day = n,
                    "hh" => hour = n,
                    "mm" => minute = n,
                    "ss" => second = n,
                    _ => milli = n,
                }
                t += width;
                p += token.len();
                continue 'outer;
            }
        }
        let c = pattern[p..].chars().next()?;
        if !text.get(t..)?.starts_with(c) {
            return None;
        }
        t += c.len_utf8();
        p += c.len_utf8();
    }
    let valid = t == text.len()
        && (1..=12).contains(&month)
        && day >= 1
        && day <= __rt_month_days(year, month)
        && hour < 24
        && minute < 60
        && second < 60;
    if !valid {
        return None;
    }
    Some(
        __rt_days(year, month, day) * 86_400_000
            + hour * 3_600_000
            + minute * 60_000
            + second * 1_000
            + milli,
    )
}

/// The day of the week: 1 Monday ... 7 Sunday (ISO 8601).
#[allow(dead_code)]
pub fn __rt_weekday(ms: i64) -> u32 {
    // 1970-01-01 was a Thursday (4).
    ((ms.div_euclid(86_400_000) + 3).rem_euclid(7) + 1) as u32
}
