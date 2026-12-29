//! Section totals, updated whenever a note is saved: each "--" line gets the
//! total of the time budgets ({25m}) after it, up to the next "--" line
//! ("-- / 2h55m"), or once any of them is [done], what's left ("-- / 1h20m
//! left"). A section only gets a total once each of its [todo], [wip] and
//! [done] bullets has a budget, on its own line or on a line nested under it.

use crate::doc::Doc;
use crate::lines::{self, item_parts, Kind};

/// Brings each "--" line of DOC's lines up to date.
pub fn update(doc: &mut Doc) {
    for (index, line) in section_total_lines(&doc.lines) {
        doc.replace_line(index, line);
    }
}

/// (index, new line) for each "--" line in LINES whose total is out of date.
pub fn section_total_lines(lines: &[String]) -> Vec<(usize, String)> {
    let mut section = Section::default();
    let mut changes = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        match lines::kind(line) {
            Kind::Break => {
                section.close_todos(None);
                section.finish(lines, &mut changes);
                section = Section { break_index: Some(index), ..Section::default() };
            }
            kind => {
                let state = item_parts(line).and_then(|p| p.1);
                if let Kind::Bullet(stars) = kind {
                    section.close_todos(Some(stars));
                    if state.is_some() {
                        section.todos.push((stars, false));
                    }
                    if section.done_level.is_some_and(|level| stars <= level) {
                        section.done_level = None;
                    }
                    if section.done_level.is_none() && state == Some("done") {
                        section.done_level = Some(stars);
                    }
                }
                if let Some(seconds) = budget_seconds(line) {
                    for todo in &mut section.todos {
                        todo.1 = true;
                    }
                    section.total += seconds;
                    if section.done_level.is_some() {
                        section.done += seconds;
                    }
                }
            }
        }
    }
    section.close_todos(None);
    section.finish(lines, &mut changes);
    changes
}

/// What's been read of one section.
#[derive(Default)]
struct Section {
    break_index: Option<usize>,
    total: i64,
    done: i64,
    /// The stars of the [done] bullet whose lines are being read.
    done_level: Option<usize>,
    /// (stars, budgeted) of each todo bullet the lines being read are under,
    /// innermost last.
    todos: Vec<(usize, bool)>,
    /// Some todo bullet in the section has no budget.
    unbudgeted: bool,
}

impl Section {
    /// Ends the todo bullets that end before a bullet of STARS stars.
    fn close_todos(&mut self, stars: Option<usize>) {
        while let Some(&(level, budgeted)) = self.todos.last() {
            if stars.is_some_and(|s| s > level) {
                break;
            }
            self.todos.pop();
            if !budgeted {
                self.unbudgeted = true;
            }
        }
    }

    fn finish(&self, lines: &[String], changes: &mut Vec<(usize, String)>) {
        let Some(index) = self.break_index else { return };
        let line = &lines[index];
        let bare = match lines::section_total_start(line) {
            Some(at) => &line[..at],
            None => line.as_str(),
        }
        .trim_end_matches(' ');
        let new = if self.total == 0 || self.unbudgeted {
            bare.to_string()
        } else if self.done == 0 {
            format!("{bare} / {}", format_duration(self.total))
        } else {
            format!("{bare} / {} left", format_duration(self.total - self.done))
        };
        if new != *line {
            changes.push((index, new));
        }
    }
}

/// The time budget on LINE ({25m}, {1h30m}, {1.5h}) in seconds, or None.
pub fn budget_seconds(line: &str) -> Option<i64> {
    budgets(line).into_iter().find_map(|b| b.seconds)
}

/// A match of the budget pattern,
/// `\{\s*(?:(\d+(?:\.\d+)?)\s*h)?\s*(?:(\d+(?:\.\d+)?)\s*m)?\s*\}`.
pub struct Budget {
    pub start: usize,
    pub end: usize,
    /// None for "{}" and the like, which match but hold no budget.
    pub seconds: Option<i64>,
}

/// Each match of the budget pattern in LINE, left to right.
pub fn budgets(line: &str) -> Vec<Budget> {
    let b = line.as_bytes();
    let mut found = Vec::new();
    let mut p = 0;
    while p < b.len() {
        match (b[p] == b'{').then(|| budget_at(b, p)).flatten() {
            Some(budget) => {
                p = budget.end;
                found.push(budget);
            }
            None => p += 1,
        }
    }
    found
}

fn budget_at(b: &[u8], start: usize) -> Option<Budget> {
    let ws = |mut i: usize| {
        while i < b.len() && lines::is_ws(b[i] as char) {
            i += 1;
        }
        i
    };
    // a number, then spaces, then UNIT: (value, end)
    let part = |i: usize, unit: u8| -> Option<(f64, usize)> {
        let digits = |mut j: usize| {
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            j
        };
        let mut j = digits(i);
        if j == i {
            return None;
        }
        if b.get(j) == Some(&b'.') && b.get(j + 1).is_some_and(u8::is_ascii_digit) {
            j = digits(j + 1);
        }
        let value: f64 = std::str::from_utf8(&b[i..j]).ok()?.parse().ok()?;
        let k = ws(j);
        (b.get(k) == Some(&unit)).then_some((value, k + 1))
    };
    let mut i = ws(start + 1);
    let hours = part(i, b'h');
    if let Some((_, end)) = hours {
        i = end;
    }
    i = ws(i);
    let minutes = part(i, b'm');
    if let Some((_, end)) = minutes {
        i = end;
    }
    i = ws(i);
    (b.get(i) == Some(&b'}')).then(|| Budget {
        start,
        end: i + 1,
        seconds: (hours.is_some() || minutes.is_some()).then(|| {
            round_half_even(3600.0 * hours.map_or(0.0, |h| h.0) + 60.0 * minutes.map_or(0.0, |m| m.0))
        }),
    })
}

/// SECONDS as 45m, 2h or 2h55m, rounded to the minute.
fn format_duration(seconds: i64) -> String {
    let minutes = round_half_even(seconds as f64 / 60.0);
    let (h, m) = (minutes.div_euclid(60), minutes.rem_euclid(60));
    match (h, m) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m}m"),
    }
}

/// Rounds; halves go to the even neighbour.
fn round_half_even(x: f64) -> i64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 && r as i64 % 2 != 0 {
        (r - x.signum()) as i64
    } else {
        r as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn budget_parsing() {
        assert_eq!(budget_seconds("* x {25m}"), Some(1500));
        assert_eq!(budget_seconds("* x {1h30m}"), Some(5400));
        assert_eq!(budget_seconds("* x {1.5h}"), Some(5400));
        assert_eq!(budget_seconds("* x { 2 h 5 m }"), Some(7500));
        assert_eq!(budget_seconds("* x {} {10m}"), Some(600));
        assert_eq!(budget_seconds("* x {5}"), None);
        assert_eq!(budgets("a {} b {3m}").len(), 2);
    }

    #[test]
    fn totals() {
        let note = lines(&[
            "title",
            "--",
            "* [done] a {30m}",
            "* [todo] b {1h}",
            "** notes {15m}",
            "-- / 9h",
            "* [todo] no budget",
            "* [todo] c {10m}",
            "--",
            "* [todo] d {1h}",
        ]);
        let changes = section_total_lines(&note);
        assert_eq!(changes, [(1, "-- / 1h15m left".to_string()), (5, "--".to_string()), (8, "-- / 1h".to_string())]);
    }

    #[test]
    fn rounding() {
        assert_eq!(round_half_even(2.5), 2);
        assert_eq!(round_half_even(3.5), 4);
        assert_eq!(round_half_even(-2.5), -2);
        assert_eq!(format_duration(90), "2m");
        assert_eq!(format_duration(150), "2m");
        assert_eq!(format_duration(3600), "1h");
    }
}
