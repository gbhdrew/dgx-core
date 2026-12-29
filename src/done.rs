//! `dgx-core done`: ticks an open item, straight to [done], then updates the
//! section totals and syncs. A repeating item (+1w) moves to its next date as
//! a [todo] instead:
//! - its date on its own line (calendar.dgx, or any dated item): the date
//!   becomes the next one;
//! - a note's copy of a calendar item: the calendar item gets the next date,
//!   the note keeps a [done] line (without the repeat or the id) as a
//!   record, and the sync moves the copy to that day's note.

use crate::calendar::line_repeat;
use crate::date::Day;
use crate::doc::{file_lines, Doc};
use crate::lines::{self, item_parts, split_id};
use crate::planner::{Error, Planner};
use crate::sync::CalEntry;
use crate::totals;
use crate::when::{self, DateKind};

impl Planner {
    /// Ticks the open item on line INDEX of FILE (relative to the planner),
    /// then saves it with its section totals and syncs.
    pub fn done(&mut self, file: &str, index: usize) -> Result<Ticked, Error> {
        let path = self.file(file);
        let mut doc = Doc::open(&path)?;
        let line = doc.lines.get(index).cloned().ok_or_else(|| Error::Bad("no such line".into()))?;
        let (stars, state, rest) = item_parts(&line).ok_or_else(|| Error::Bad("not a bullet line".into()))?;
        let was_wip = state == Some("wip");
        if !matches!(state, Some("todo" | "wip")) {
            return Err(Error::Bad(format!("not an open todo: {line}")));
        }
        let label = lines::item_label(&line);
        let (rest, id) = split_id(rest);
        let mut next = None;
        if let Some(repeat) = line_repeat(rest) {
            if let Some((moved, d)) = next_line(&line, self.today) {
                doc.replace_line(index, moved);
                next = Some(d);
            } else if let Some(entry) = id.and_then(|id| self.calendar_entry(id)) {
                // a note's copy of a calendar item
                if let Some(date) = entry.date {
                    let d = repeat.next_date(date, self.today);
                    let record = format!("{} [done] {}", "*".repeat(stars), crate::calendar::without_repeat(rest));
                    doc.insert(index, vec![lines::tidy(&record)]);
                    let moved = CalEntry { date: Some(d), state: Some("todo".into()), ..entry };
                    self.rewrite_calendar_item(id.unwrap_or_default(), &moved)?;
                    next = Some(d);
                }
            }
        }
        if next.is_none() {
            doc.replace_line(index, with_state(&line, "done"));
        }
        totals::update(&mut doc);
        doc.save()?;
        self.sync()?;
        // the sync may have changed the note (a copy moved out of it):
        // its totals again
        let mut doc = Doc::open(&path)?;
        totals::update(&mut doc);
        doc.save()?;
        Ok(Ticked { label, was_wip, next })
    }

    /// `done` for an editor: ticks LINE, at INDEX of FILE when the editor
    /// saved it. A sync may have moved it since: then the one line like it.
    pub fn tick(&mut self, file: &str, index: usize, line: &str) -> Result<Ticked, Error> {
        let lines = file_lines(&self.file(file));
        if lines.get(index).is_some_and(|l| l == line) {
            return self.done(file, index);
        }
        let same: Vec<usize> = (0..lines.len()).filter(|&i| lines[i] == line).collect();
        match same[..] {
            [index] => self.done(file, index),
            _ => Err(Error::Bad(format!("{file} changed meanwhile: nothing done"))),
        }
    }
}

/// A repeating item's LINE moved to its next date, as a [todo], and that
/// date. None when it has no repeat, or no date of its own.
pub fn next_line(line: &str, today: Day) -> Option<(String, Day)> {
    let (_, _, rest) = item_parts(line)?;
    let repeat = line_repeat(split_id(rest).0)?;
    let found = when::line_dates(line, today).into_iter().find(|f| f.kind == DateKind::At)?;
    let next = repeat.next_date(found.date, today);
    let before = line[..found.start].replacen("[wip]", "[todo]", 1);
    let token = when::range_token(today, next, found.time.as_deref(), found.span);
    Some((format!("{before}{token}{}", &line[found.end..]), next))
}

/// What `done` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticked {
    /// What a timer for the item is called.
    pub label: String,
    /// It was [wip]: a timer for it should stop.
    pub was_wip: bool,
    /// A repeating item's next date, when it moved there instead.
    pub next: Option<Day>,
}

/// LINE with its [todo] / [wip] / [done] replaced by STATE, right after
/// the stars.
fn with_state(line: &str, state: &str) -> String {
    let stars = line.bytes().take_while(|&b| b == b'*').count();
    let after = &line[stars..];
    let trimmed = after.trim_start_matches(lines::is_ws);
    let rest = ["[todo]", "[wip]", "[done]"]
        .iter()
        .find_map(|s| trimmed.strip_prefix(s))
        .filter(|_| trimmed.len() < after.len())
        .unwrap_or(after);
    format!("{} [{state}]{rest}", &line[..stars])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::date;

    #[test]
    fn next_lines() {
        let today = date::day(2026, 12, 23);
        let next = |line| next_line(line, today).map(|(l, d)| (l, date::iso(d)));
        let moved = |line: &str, day: &str| Some((line.to_string(), day.to_string()));
        assert_eq!(next("** [todo] gym +1w @dec 23 12:00 ~wncm"), moved("** [todo] gym +1w @dec 30 12:00 ~wncm", "2026-12-30"));
        assert_eq!(next("* [wip] gym {25m} ++1w @dec 1"), moved("* [todo] gym {25m} ++1w @dec 29", "2026-12-29"));
        assert_eq!(next("* [todo] 12:00 gym +1w ~wncm"), None);
        assert_eq!(next("* [todo] gym @dec 23"), None);
        assert_eq!(next("gym +1w @dec 23"), None);
    }

    #[test]
    fn ticks_only_the_same_line() {
        let dir = std::env::temp_dir().join(format!("dgx-tick-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("days")).unwrap();
        let note = dir.join("days/2026-12-23.dgx");
        let mut planner = Planner::new(&dir, date::day(2026, 12, 23), "12:00");
        std::fs::write(&note, "wednesday\n* new\n* [todo] a\n* [todo] b\n* [todo] b\n").unwrap();
        assert!(planner.tick("days/2026-12-23.dgx", 1, "* [todo] b").is_err());
        assert!(planner.tick("days/2026-12-23.dgx", 1, "* [todo] a").is_ok());
        assert!(planner.tick("days/2026-12-23.dgx", 4, "* [todo] b").is_ok());
        let text = std::fs::read_to_string(&note).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(text, "wednesday\n* new\n* [done] a\n* [todo] b\n* [done] b\n");
    }

    #[test]
    fn states() {
        assert_eq!(with_state("* [todo] dishes", "done"), "* [done] dishes");
        assert_eq!(with_state("**  [wip]  x {5m}", "done"), "** [done]  x {5m}");
    }
}
