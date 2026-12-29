//! Dates as day numbers: days since 1900-01-01, so 2026-12-19 is 46373.
//! That's what `.sync.sexp` holds.

/// A day number.
pub type Day = i64;

/// Days from 1970-01-01 to 1900-01-01.
const EPOCH_1900: i64 = -25567;

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's
/// days_from_civil).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The day number of YEAR-MONTH-DAY. Doesn't check the date.
pub fn day(year: i64, month: i64, day: i64) -> Day {
    days_from_civil(year, month, day) - EPOCH_1900
}

/// The day number of YEAR-MONTH-DAY, or None when there's no such day.
pub fn valid_day(year: i64, month: i64, d: i64) -> Option<Day> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&d) {
        return None;
    }
    let n = day(year, month, d);
    (decode(n) == (year, month, d)).then_some(n)
}

/// (year, month, day) of a day number.
pub fn decode(n: Day) -> (i64, i64, i64) {
    civil_from_days(n + EPOCH_1900)
}

/// 0 is Monday. 1900-01-01 was a Monday.
pub fn weekday(n: Day) -> i64 {
    n.rem_euclid(7)
}

/// "2026-12-19".
pub fn iso(n: Day) -> String {
    let (y, m, d) = decode(n);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The day number of "YYYY-MM-DD", or None.
pub fn parse_iso(s: &str) -> Option<Day> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    valid_day(num(0..4)?, num(5..7)?, num(8..10)?)
}

pub const WEEKDAYS: [&str; 7] =
    ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
pub const MONTHS: [&str; 12] = [
    "january", "february", "march", "april", "may", "june", "july", "august", "september",
    "october", "november", "december",
];

/// "saturday 19 december 2026".
pub fn note_title(n: Day) -> String {
    let (y, m, d) = decode(n);
    format!("{} {} {} {}", WEEKDAYS[weekday(n) as usize], d, MONTHS[(m - 1) as usize], y)
}

/// Today, in local time (the planner's days are local days).
pub fn today_local() -> Day {
    let (y, m, d, _, _) = local_now();
    day(y, m, d)
}

/// "HH:MM" now, in local time.
pub fn time_local() -> String {
    let (_, _, _, h, min) = local_now();
    format!("{h:02}:{min:02}")
}

/// (year, month, day, hour, minute) in local time, from `date` (std has no
/// time zones, and a dependency for this alone isn't worth it).
fn local_now() -> (i64, i64, i64, i64, i64) {
    let out = std::process::Command::new("date")
        .arg("+%Y %m %d %H %M")
        .output()
        .expect("running date");
    let s = String::from_utf8_lossy(&out.stdout);
    let v: Vec<i64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    assert!(v.len() == 5, "unexpected output from date: {s:?}");
    (v[0], v[1], v[2], v[3], v[4])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_numbers() {
        assert_eq!(day(2026, 12, 19), 46373);
        assert_eq!(iso(46373), "2026-12-19");
        assert_eq!(weekday(46373), 5); // saturday
        assert_eq!(note_title(46373), "saturday 19 december 2026");
        assert_eq!(day(1900, 1, 1), 0);
        assert_eq!(weekday(0), 0);
    }

    #[test]
    fn validates() {
        assert_eq!(valid_day(2026, 2, 29), None);
        assert_eq!(valid_day(2028, 2, 29), Some(day(2028, 2, 29)));
        assert_eq!(parse_iso("2026-12-19"), Some(46373));
        assert_eq!(parse_iso("2026-13-01"), None);
    }
}
