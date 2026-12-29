//! What the calendar shows: each date written on a bullet in
//! planner/calendar.dgx becomes an item, and repeating items get a copy for
//! each date they repeat on. `dgx-core calendar FROM TO` prints them as JSON,
//! for an editor or a calendar view to draw.

use crate::date::{self, Day};
use crate::doc;
use crate::lines;
use crate::planner::Planner;
use crate::when::{self, DateKind};

/// The heading left out of items' context.
const SCHEDULED_HEADING: &str = "scheduled";

/// Each date written on a bullet in LINES (calendar.dgx), sorted by date
/// and time.
pub fn scheduled_items(lines: &[String], today: Day) -> Vec<Item> {
    let mut parents: Vec<(usize, String)> = Vec::new();
    let mut items = Vec::new();
    for line in lines {
        let Some((stars, state, rest)) = lines::item_parts(line) else { continue };
        parents.retain(|(level, _)| *level < stars);
        let rest = lines::split_id(rest).0;
        let repeat = line_repeat(rest);
        let text = without_repeat(&without_dates(rest, today));
        let context: Vec<String> = parents
            .iter()
            .map(|(_, t)| t.clone())
            .filter(|t| !t.eq_ignore_ascii_case(SCHEDULED_HEADING))
            .collect();
        for found in when::line_dates(rest, today) {
            items.push(Item {
                date: found.date,
                time: found.time,
                span: found.span,
                kind: found.kind,
                state,
                text: text.clone(),
                context: context.clone(),
                repeat,
            });
        }
        parents.push((stars, text));
    }
    items.sort_by_key(|item| (item.date, time_key(item)));
    items
}

/// One item of the calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub date: Day,
    pub time: Option<String>,
    /// Days after DATE a range lasts; 0 for a single day.
    pub span: i64,
    pub kind: DateKind,
    pub state: Option<&'static str>,
    /// The bullet's text without its dates, repeat or sync id.
    pub text: String,
    /// The headings the bullet is under, outermost first, without "scheduled".
    pub context: Vec<String>,
    pub repeat: Option<Repeat>,
}

impl Item {
    fn json(&self) -> String {
        let time = self.time.as_deref().map_or("null".into(), json_string);
        let state = self.state.map_or("null".into(), json_string);
        let kind = match self.kind {
            DateKind::At => "at",
            DateKind::Due => "due",
        };
        let context: Vec<String> = self.context.iter().map(|c| json_string(c)).collect();
        format!(
            "{{\"day\":{},\"date\":\"{}\",\"time\":{time},\"span\":{},\"kind\":\"{kind}\",\"state\":{state},\
             \"text\":{},\"context\":[{}],\"repeat\":{}}}",
            self.date,
            date::iso(self.date),
            self.span,
            json_string(&self.text),
            context.join(","),
            self.repeat.is_some()
        )
    }
}

/// A repeat on an item: +1w, ++2d, .+1m.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Repeat {
    /// "+", "++" or ".+".
    pub kind: &'static str,
    pub n: i64,
    /// 'd', 'w', 'm' or 'y'.
    pub unit: u8,
    /// Byte offsets of the repeat in its text.
    pub start: usize,
    pub end: usize,
}

impl Repeat {
    /// The date an item on DATE moves to when it's done TODAY: +1w one week after DATE, ++1w the first of
    /// its weekly dates after TODAY, .+1w one week after TODAY.
    pub fn next_date(&self, date: Day, today: Day) -> Day {
        match self.kind {
            ".+" => self.nth_date(today, 1),
            "++" if self.n > 0 => (1..).map(|nth| self.nth_date(date, nth)).find(|&d| d > today).unwrap_or(date),
            _ => self.nth_date(date, 1),
        }
    }

    /// The Nth date of an item on DATE with this repeat (0 is DATE). Each is
    /// counted from DATE, so an item on jan 31 stays on each month's last
    /// day.
    pub fn nth_date(&self, date: Day, nth: i64) -> Day {
        let n = nth * self.n;
        match self.unit {
            b'd' => date + n,
            b'w' => date + 7 * n,
            b'm' => when::add_months(date, n),
            _ => when::add_months(date, 12 * n),
        }
    }
}

impl Planner {
    /// `dgx-core calendar FROM TO`: calendar.dgx's items to draw for FROM
    /// to TO (exclusive), repeats included, as JSON:
    /// {"today": DAY, "shown": [...]}.
    pub fn calendar_json(&self, from: Day, to: Day) -> String {
        let items = scheduled_items(&doc::file_lines(&self.calendar_file()), self.today);
        let shown: Vec<String> = with_repeats(&items, from, to).iter().map(Item::json).collect();
        format!("{{\"today\":{},\"shown\":[\n{}]}}\n", self.today, shown.join(",\n"))
    }
}

/// ITEMS, and a copy of each repeating one (not done) for each later date
/// it repeats on that touches START to END (exclusive).
pub fn with_repeats(items: &[Item], start: Day, end: Day) -> Vec<Item> {
    let mut shown = Vec::new();
    for item in items {
        shown.push(item.clone());
        let Some(repeat) = item.repeat.filter(|r| r.n > 0) else { continue };
        if item.kind != DateKind::At || item.state == Some("done") {
            continue;
        }
        for nth in 1.. {
            let d = repeat.nth_date(item.date, nth);
            if d >= end {
                break;
            }
            if d + item.span >= start {
                shown.push(Item { date: d, ..item.clone() });
            }
        }
    }
    shown
}

/// The repeat in TEXT
/// (`(?:^|(?<=\s))(\.\+|\+\+|\+)(\d+)([dwmy])(?=\s|$)`), or None.
pub fn line_repeat(text: &str) -> Option<Repeat> {
    let b = text.as_bytes();
    (0..b.len()).find_map(|p| {
        if p > 0 && !lines::is_ws(b[p - 1] as char) {
            return None;
        }
        let rest = &b[p..];
        let (kind, after) = if rest.starts_with(b".+") {
            (".+", 2)
        } else if rest.starts_with(b"++") {
            ("++", 2)
        } else if rest.starts_with(b"+") {
            ("+", 1)
        } else {
            return None;
        };
        let digits = rest[after..].iter().take_while(|c| c.is_ascii_digit()).count();
        let unit = *rest.get(after + digits)?;
        let fits = digits > 0
            && b"dwmy".contains(&unit)
            && rest.get(after + digits + 1).is_none_or(|&c| lines::is_ws(c as char));
        fits.then(|| Repeat {
            kind,
            n: text[p + after..p + after + digits].parse().unwrap_or(0),
            unit,
            start: p,
            end: p + after + digits + 1,
        })
    })
}

/// TEXT without its repeat.
pub(crate) fn without_repeat(text: &str) -> String {
    match line_repeat(text) {
        Some(r) => lines::tidy(&format!("{}{}", &text[..r.start], &text[r.end..])),
        None => text.to_string(),
    }
}

/// TEXT without its @ and due: dates.
fn without_dates(text: &str, today: Day) -> String {
    let mut out = text.to_string();
    for found in when::line_dates(text, today).iter().rev() {
        out.replace_range(found.start..found.end, "");
    }
    lines::tidy(&out)
}

/// Items with a time first, by time, then the rest.
fn time_key(item: &Item) -> i64 {
    item.time
        .as_deref()
        .and_then(|t| t.split_once(':'))
        .and_then(|(h, m)| Some(h.parse::<i64>().ok()? * 60 + m.parse::<i64>().ok()?))
        .unwrap_or(99999)
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn repeats() {
        assert_eq!(line_repeat("gym +1w @dec 19").map(|r| (r.kind, r.n, r.unit)), Some(("+", 1, b'w')));
        assert_eq!(line_repeat(".+2d x").map(|r| r.kind), Some(".+"));
        assert_eq!(line_repeat("x ++3m").map(|r| (r.kind, r.start, r.end)), Some(("++", 2, 6)));
        assert!(line_repeat("a+1w").is_none());
        assert!(line_repeat("x +1wk").is_none());
        assert!(line_repeat("x +w").is_none());
        assert_eq!(without_repeat("gym +1w today"), "gym today");
    }

    #[test]
    fn items_and_repeats() {
        let today = date::day(2026, 12, 19);
        let cal = lines(&[
            "* scheduled",
            "** trip",
            "*** [todo] flight @dec 23 09:30 ~ab12",
            "** gym @dec 21 +1w",
            "* due:dec 20 [[report]]",
        ]);
        let items = scheduled_items(&cal, today);
        let texts: Vec<_> = items.iter().map(|i| (date::iso(i.date), i.text.as_str())).collect();
        assert_eq!(texts, [("2026-12-20".into(), "[[report]]"), ("2026-12-21".into(), "gym"), ("2026-12-23".into(), "flight")]);
        assert_eq!(items[0].kind, DateKind::Due);
        assert_eq!(items[2].context, ["trip"]);
        assert_eq!(items[2].time.as_deref(), Some("09:30"));
        assert_eq!(items[2].state, Some("todo"));
        let shown = with_repeats(&items, date::day(2026, 12, 1), date::day(2027, 1, 5));
        let gyms: Vec<_> = shown.iter().filter(|i| i.text == "gym").map(|i| date::iso(i.date)).collect();
        assert_eq!(gyms, ["2026-12-21", "2026-12-28", "2027-01-04"]);
    }

    #[test]
    fn json() {
        assert_eq!(json_string("a \"b\" \\ c"), r#""a \"b\" \\ c""#);
    }
}
