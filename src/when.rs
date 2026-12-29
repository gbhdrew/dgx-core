//! Dates written on lines: @oct 14, @oct 14 15:00, @2026-10-14, due:oct 20,
//! and ranges @dec 23 - @dec 26. A date without a year is the one nearest to
//! today.

use crate::date::{self, Day, MONTHS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateKind {
    /// @...: the item happens then (it gets a copy in that day's note).
    At,
    /// due:...: a deadline (copies nothing).
    Due,
}

/// A date on a line. START / END are byte
/// offsets in the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: DateKind,
    pub date: Day,
    pub time: Option<String>,
    /// Days after DATE a range lasts; 0 for a single day.
    pub span: i64,
    /// Written without a year.
    pub short: bool,
    pub start: usize,
    pub end: usize,
}

/// 1 to 12 for a month name or its first three (or more) letters.
pub fn month_number(name: &str) -> Option<i64> {
    let name = name.to_lowercase();
    if name.chars().count() < 3 {
        return None;
    }
    MONTHS.iter().position(|m| m.starts_with(&name)).map(|i| i as i64 + 1)
}

/// The date on MONTH / DAY nearest to TODAY, in last, this or next year
/// (on a tie, the earlier one).
pub fn nearest_date(today: Day, month: i64, day: i64) -> Option<Day> {
    let (year, _, _) = date::decode(today);
    (year - 1..=year + 1)
        .filter_map(|y| date::valid_day(y, month, day))
        .min_by_key(|d| (d - today).abs())
}

/// DATE plus MONTHS, on the same day (or the month's last day).
pub fn add_months(d: Day, months: i64) -> Day {
    let (y, m, day) = date::decode(d);
    let index = 12 * y + (m - 1) + months;
    let (year, month) = (index.div_euclid(12), index.rem_euclid(12) + 1);
    (1..=day).rev().find_map(|dd| date::valid_day(year, month, dd)).expect("a valid day")
}

/// How DATE (and TIME) is written on an item: @oct 14 15:00, or
/// @2026-10-14 when the short form would mean another year.
pub fn date_token(today: Day, d: Day, time: Option<&str>) -> String {
    let (_, m, day) = date::decode(d);
    let body = if nearest_date(today, m, day) == Some(d) {
        format!("{} {}", &MONTHS[(m - 1) as usize][..3], day)
    } else {
        date::iso(d)
    };
    match time {
        Some(t) => format!("@{body} {t}"),
        None => format!("@{body}"),
    }
}

/// date_token, or a range "@oct 10 - @oct 14" when SPAN is more than 0.
pub fn range_token(today: Day, d: Day, time: Option<&str>, span: i64) -> String {
    if span > 0 {
        format!("{} - {}", date_token(today, d, time), date_token(today, d + span, None))
    } else {
        date_token(today, d, time)
    }
}

/// A word character: alphanumeric (Unicode) or _.
fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The ASCII digits at I, how many (at most MAX).
fn digit_run(b: &[u8], i: usize, max: usize) -> usize {
    b[i.min(b.len())..].iter().take(max).take_while(|c| c.is_ascii_digit()).count()
}

/// (?: (\d{1,2}:\d{2}))? then \b, from I: the end, and the time when taken.
/// The time is tried first (greedy), then without it.
fn time_then_boundary(line: &str, i: usize) -> Option<(usize, Option<(usize, usize)>)> {
    let b = line.as_bytes();
    let boundary = |at: usize| match line[at..].chars().next() {
        None => true,
        Some(c) => !word_char(c),
    };
    if b.get(i) == Some(&b' ') {
        let h = digit_run(b, i + 1, 2);
        for hl in (1..=h).rev() {
            let colon = i + 1 + hl;
            if b.get(colon) == Some(&b':') && digit_run(b, colon + 1, 2) == 2 {
                let end = colon + 3;
                if boundary(end) {
                    return Some((end, Some((i + 1, end))));
                }
            }
        }
    }
    boundary(i).then_some((i, None))
}

/// A date starting at byte START, if any:
/// (prefix "@" or "due:", year / month / day groups or month name / day,
/// time, end).
struct Raw<'a> {
    at: bool,
    iso: Option<(&'a str, &'a str, &'a str)>,
    named: Option<(&'a str, &'a str)>,
    time: Option<&'a str>,
    end: usize,
}

fn match_at(line: &str, start: usize) -> Option<Raw<'_>> {
    // (?<![\w@])
    if let Some(prev) = line[..start].chars().next_back() {
        if word_char(prev) || prev == '@' {
            return None;
        }
    }
    let rest = &line[start..];
    let (at, mut i) = if rest.starts_with('@') {
        (true, start + 1)
    } else if rest.len() >= 4 && rest.as_bytes()[..4].eq_ignore_ascii_case(b"due:") {
        (false, start + 4)
    } else {
        return None;
    };
    let b = line.as_bytes();
    let finish = |raw_end: usize| time_then_boundary(line, raw_end);
    // (\d{4})-(\d{1,2})-(\d{1,2})
    if digit_run(b, i, 4) == 4 && b.get(i + 4) == Some(&b'-') {
        let ms = i + 5;
        for ml in (1..=digit_run(b, ms, 2)).rev() {
            if b.get(ms + ml) != Some(&b'-') {
                continue;
            }
            let ds = ms + ml + 1;
            for dl in (1..=digit_run(b, ds, 2)).rev() {
                if let Some((end, time)) = finish(ds + dl) {
                    return Some(Raw {
                        at,
                        iso: Some((&line[i..i + 4], &line[ms..ms + ml], &line[ds..ds + dl])),
                        named: None,
                        time: time.map(|(s, e)| &line[s..e]),
                        end,
                    });
                }
            }
        }
    }
    // ([a-z]{3,9}) (\d{1,2})
    let letters = b[i..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
    if (3..=9).contains(&letters) && b.get(i + letters) == Some(&b' ') {
        let name = &line[i..i + letters];
        i += letters + 1;
        for dl in (1..=digit_run(b, i, 2)).rev() {
            if let Some((end, time)) = finish(i + dl) {
                return Some(Raw {
                    at,
                    iso: None,
                    named: Some((name, &line[i..i + dl])),
                    time: time.map(|(s, e)| &line[s..e]),
                    end,
                });
            }
        }
    }
    None
}

/// Each date written on LINE, before ranges are merged.
pub fn line_date_tokens(line: &str, today: Day) -> Vec<Found> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < line.len() {
        if let Some(raw) = match_at(line, i) {
            let num = |s: &str| s.parse::<i64>().unwrap_or(0);
            let date = match (raw.iso, raw.named) {
                (Some((y, m, d)), _) => date::valid_day(num(y), num(m), num(d)),
                (_, Some((name, d))) => month_number(name).and_then(|m| nearest_date(today, m, num(d))),
                _ => None,
            };
            if let Some(date) = date {
                found.push(Found {
                    kind: if raw.at { DateKind::At } else { DateKind::Due },
                    date,
                    time: raw.time.map(str::to_string),
                    span: 0,
                    short: raw.iso.is_none(),
                    start: i,
                    end: raw.end,
                });
            }
            // the scan goes on after the match, a date or not
            i = raw.end.max(i + 1);
        } else {
            i += line[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    found
}

/// The dates on LINE, with "@a - @b" ranges merged into one date with a
/// span. An end without a year before its start is in
/// the next year.
pub fn line_dates(line: &str, today: Day) -> Vec<Found> {
    let mut dates = line_date_tokens(line, today).into_iter().peekable();
    let mut merged = Vec::new();
    while let Some(a) = dates.next() {
        let joined = dates.peek().is_some_and(|b| {
            a.kind == DateKind::At && b.kind == DateKind::At && is_dash(&line[a.end..b.start])
        });
        if joined {
            let b = dates.next().unwrap();
            let mut end = b.date;
            if end < a.date && b.short {
                end = add_months(end, 12);
            }
            merged.push(Found { span: (end - a.date).max(0), end: b.end, short: a.short, ..a });
        } else {
            merged.push(a);
        }
    }
    merged
}

/// `^\s*[-–]\s*$`
fn is_dash(between: &str) -> bool {
    let t = between.trim_matches(crate::lines::is_ws);
    t == "-" || t == "–"
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: Day = 46373; // 2026-12-19

    #[test]
    fn finds_dates() {
        let f = line_dates("dentist @dec 19 15:00 and due:Jan 5", TODAY);
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].kind, f[0].date, f[0].time.as_deref()), (DateKind::At, TODAY, Some("15:00")));
        assert_eq!(&"dentist @dec 19 15:00 and due:Jan 5"[f[0].start..f[0].end], "@dec 19 15:00");
        assert_eq!((f[1].kind, date::iso(f[1].date)), (DateKind::Due, "2027-01-05".to_string()));
    }

    #[test]
    fn ranges_and_years() {
        let f = line_dates("trip @dec 28 - @jan 3", TODAY);
        assert_eq!((f.len(), f[0].span), (1, 6));
        let f = line_dates("x @2026-10-14", TODAY);
        assert_eq!(date::iso(f[0].date), "2026-10-14");
        assert!(!f[0].short);
    }

    #[test]
    fn boundaries() {
        assert!(line_dates("a@dec 19", TODAY).is_empty()); // \w before
        assert!(line_dates("@dec 123", TODAY).is_empty()); // \b after
        let f = line_dates("@dec 19 15:00x", TODAY); // time dropped, \b at 19
        assert_eq!((f.len(), f[0].time.as_deref()), (1, None));
        assert!(line_dates("@home 12", TODAY).is_empty()); // not a month
        assert_eq!(line_dates("@DEC 19", TODAY).len(), 1);
    }

    #[test]
    fn tokens() {
        assert_eq!(date_token(TODAY, TODAY, Some("15:00")), "@dec 19 15:00");
        let far = date::day(2027, 9, 1);
        assert_eq!(date_token(TODAY, far, None), "@2027-09-01");
        assert_eq!(range_token(TODAY, date::day(2026, 12, 23), None, 3), "@dec 23 - @dec 26");
        assert_eq!(add_months(date::day(2026, 1, 31), 1), date::day(2026, 2, 28));
    }
}
