//! A day's note made and filled in, and the log.
//!
//! Preparing DATE's note: a new note gets its title; then
//! - today: unfinished [todo] / [wip] items of the last 7 days' notes move to
//!   its "-- carried over" section (not rhythm items)
//! - from today on, when the note is new or has only its title: the rhythm
//!   items due that day (rhythm.dgx)
//! - today: every-N rhythm items that came due
//!
//! then the calendar sync, and, for today, the entries in the log inbox.

use crate::date::{self, Day, WEEKDAYS};
use crate::doc::{self, Doc};
use crate::lines::{self, item_parts, kind, relevel, subtree_end, Kind};
use crate::planner::{Error, Planner};
use std::fs;
use std::path::PathBuf;

/// Days back that carry-over looks.
pub const CARRY_DAYS: Day = 7;

/// Notes and log lines are wrapped at this many characters.
pub const WRAP_COLUMN: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rule {
    Daily,
    Weekdays,
    Weekends,
    Days(Vec<i64>),
    Every(i64),
}

/// A rhythm.dgx heading's rule.
pub fn parse_rule(heading: &str) -> Option<Rule> {
    let h = heading.trim_matches(' ').to_lowercase();
    match h.as_str() {
        "daily" => return Some(Rule::Daily),
        "weekday" | "weekdays" => return Some(Rule::Weekdays),
        "weekend" | "weekends" => return Some(Rule::Weekends),
        _ => {}
    }
    if let Some(n) = h.strip_prefix("every") {
        let digits = n.trim_start_matches(lines::is_ws);
        if digits.len() < n.len() && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return digits.parse().ok().map(Rule::Every);
        }
    }
    // split at "[\s,]+": a run of separators splits once; an empty
    // piece at the start stays (and fails), empty ones at the end go
    let mut words: Vec<String> = vec![String::new()];
    let mut in_sep = false;
    for c in h.chars() {
        if lines::is_ws(c) || c == ',' {
            if !in_sep {
                words.push(String::new());
            }
            in_sep = true;
        } else {
            words.last_mut().unwrap().push(c);
            in_sep = false;
        }
    }
    while words.last().is_some_and(|w| w.is_empty()) {
        words.pop();
    }
    let days: Option<Vec<i64>> = words.iter().map(|w| name_index(w, &WEEKDAYS)).collect();
    match days {
        Some(d) if !d.is_empty() => Some(Rule::Days(d)),
        _ => None,
    }
}

/// The index in NAMES of the one NAME is the first three (or more) letters
/// of.
pub fn name_index(name: &str, names: &[&str]) -> Option<i64> {
    let name = name.to_lowercase();
    if name.chars().count() < 3 {
        return None;
    }
    names.iter().position(|n| n.starts_with(&name)).map(|i| i as i64)
}

/// A rhythm item: its text, its lines (the bullet and what's under it), its rule.
pub struct RhythmItem {
    pub text: String,
    pub lines: Vec<String>,
    pub rule: Rule,
}

/// Just after the carried-over section starting at INDEX: the next -- line
/// or the end; for a bullet, its subtree's end.
fn carried_end(lines: &[String], index: usize) -> usize {
    if item_parts(&lines[index]).is_some() {
        return subtree_end(lines, index);
    }
    let end = lines::end_index(lines);
    (index + 1..end).find(|&i| kind(&lines[i]) == Kind::Break).unwrap_or(end.max(index + 1))
}

/// Where a new carried-over section goes.
fn carried_index(lines: &[String]) -> usize {
    [
        lines::block_start(lines, lines::find_log(lines)),
    ]
    .into_iter()
    .flatten()
    .min()
    .unwrap_or_else(|| lines::end_index(lines))
}

/// (start, end) of each outermost item whose bullet line passes KEEP.
fn item_ranges(lines: &[String], keep: impl Fn(&str) -> bool) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if item_parts(&lines[i]).is_some() && keep(&lines[i]) {
            let end = subtree_end(lines, i);
            ranges.push((i, end));
            i = end;
        } else {
            i += 1;
        }
    }
    ranges
}

fn has_item(lines: &[String], text: &str) -> bool {
    let text = text.to_lowercase();
    lines.iter().any(|l| item_parts(l).is_some_and(|(_, _, item)| item.to_lowercase() == text))
}

/// Where to break LINE: the last space with at most WRAP_COLUMN characters
/// before it, past the bullet / indent at its start.
/// A char index.
fn wrap_position(line: &[char]) -> Option<usize> {
    let stars = line.iter().take_while(|&&c| c == '*').count();
    let spaces_after = |from: usize| line[from..].iter().take_while(|&&c| c == ' ').count();
    let prefix_end = if stars > 0 && spaces_after(stars) > 0 {
        stars + spaces_after(stars)
    } else {
        spaces_after(0)
    };
    let space = line[..line.len().min(WRAP_COLUMN + 1)].iter().rposition(|&c| c == ' ')?;
    (prefix_end <= space).then_some(space)
}

/// LINE as lines of at most WRAP_COLUMN characters (a word longer than that
/// stays whole).
pub fn wrap_string(line: &str) -> Vec<String> {
    let mut line: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    while line.len() > WRAP_COLUMN {
        let Some(space) = wrap_position(&line) else { break };
        out.push(line[..space].iter().collect());
        let mut rest: Vec<char> = line[space + 1..].to_vec();
        // a space in front of what would read as a bullet
        if rest.first() == Some(&'*') || rest.starts_with(&['-', '-']) {
            rest.insert(0, ' ');
        }
        line = rest;
    }
    out.push(line.into_iter().collect());
    out
}

/// Runs of whitespace as one space (`\s+` → " ").
fn squeeze(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_ws = false;
    for c in text.chars() {
        if lines::is_ws(c) {
            if !in_ws {
                out.push(' ');
            }
            in_ws = true;
        } else {
            out.push(c);
            in_ws = false;
        }
    }
    out
}

/// Adds LINES at the top of NOTE's log, making the log after the day's
/// items when there is none.
pub fn log_add(note: &mut Doc, new: Vec<String>) {
    match lines::find_log(&note.lines) {
        Some(start) => note.insert(start + 1, new),
        None => {
            let at = lines::note_item_index(&note.lines);
            let mut block = vec!["--".to_string(), "* log".to_string()];
            block.extend(new);
            note.insert(at, block);
        }
    }
}

/// (date, "HH:MM text") from an inbox file's text.
pub fn inbox_entry(text: &str) -> Option<(Day, String)> {
    let line = text.trim_matches([' ', '\t', '\n', '\r']);
    if line.contains('\n') {
        return None; // `.` doesn't match a newline
    }
    let b = line.as_bytes();
    let digits = |r: std::ops::Range<usize>| b.get(r.clone()).is_some_and(|s| s.iter().all(u8::is_ascii_digit));
    let shape = b.len() > 17
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10)
        && b[10] == b' '
        && digits(11..13)
        && b[13] == b':'
        && digits(14..16)
        && b[16] == b' ';
    if !shape || line[17..].trim_matches(lines::is_ws).is_empty() {
        return None;
    }
    let n = |r: std::ops::Range<usize>| line[r].parse::<i64>().unwrap();
    let day = date::valid_day(n(0..4), n(5..7), n(8..10))?;
    Some((day, squeeze(&line[11..])))
}

impl Planner {
    pub fn rhythm_file(&self) -> PathBuf {
        self.file("rhythm.dgx")
    }

    /// Each rhythm.dgx item, in file order.
    pub fn rhythm_items(&self) -> Vec<RhythmItem> {
        let lines = doc::file_lines(&self.rhythm_file());
        let mut rule = None;
        let mut items = Vec::new();
        for i in 0..lines.len() {
            match item_parts(&lines[i]) {
                Some((1, _, text)) => rule = parse_rule(text),
                Some((2, _, text)) if !text.is_empty() => {
                    if let Some(r) = &rule {
                        items.push(RhythmItem {
                            text: text.to_string(),
                            lines: lines[i..subtree_end(&lines, i)].to_vec(),
                            rule: r.clone(),
                        });
                    }
                }
                _ => {}
            }
        }
        items
    }

    /// TEXT was ticked [done] in one of the DAYS notes up to D.
    fn done_within(&self, text: &str, days: Day, d: Day) -> bool {
        let text = text.to_lowercase();
        (0..days).any(|i| {
            doc::file_lines(&self.day_file(d - i)).iter().any(|l| {
                matches!(item_parts(l), Some((_, Some("done"), item)) if item.to_lowercase() == text)
            })
        })
    }

    /// The rhythm ITEM goes on D; every-N items only on today.
    fn rhythm_due(&self, item: &RhythmItem, d: Day) -> bool {
        let weekday = date::weekday(d);
        match &item.rule {
            Rule::Daily => true,
            Rule::Weekdays => weekday < 5,
            Rule::Weekends => weekday >= 5,
            Rule::Days(days) => days.contains(&weekday),
            Rule::Every(n) => d == self.today && !self.done_within(&item.text, *n, d),
        }
    }

    fn add_rhythm_items(&self, note: &mut Doc, d: Day, only_every: bool) {
        let mut new = Vec::new();
        for item in self.rhythm_items() {
            if (only_every && !matches!(item.rule, Rule::Every(_)))
                || !self.rhythm_due(&item, d)
                || has_item(&note.lines, &item.text)
            {
                continue;
            }
            new.push(format!("* [todo] {}", item.text));
            new.extend(relevel(&item.lines, 1).into_iter().skip(1));
        }
        let at = lines::note_item_index(&note.lines);
        note.insert(at, new);
    }

    /// Moves the unfinished items of the last CARRY_DAYS notes into NOTE's
    /// carried-over section.
    fn carry_over(&self, note: &mut Doc, d: Day) -> Result<(), Error> {
        let rhythm: Vec<String> = self.rhythm_items().into_iter().map(|i| i.text.to_lowercase()).collect();
        let mut carried: Vec<Vec<String>> = Vec::new();
        for day in d - CARRY_DAYS..d {
            let path = self.day_file(day);
            if !path.exists() {
                continue;
            }
            let mut old = Doc::open(&path)?;
            let ranges = item_ranges(&old.lines, |line| {
                matches!(item_parts(line), Some((_, Some("todo" | "wip"), text))
                         if !rhythm.contains(&text.to_lowercase()))
            })
;
            let mut taken: Vec<Vec<String>> = ranges.iter().rev().map(|&(s, e)| old.take(s, e)).collect();
            taken.reverse();
            carried.extend(taken);
            // an emptied carried-over heading goes too
            if let Some(h) = lines::find_carried(&old.lines) {
                if carried_end(&old.lines, h) == h + 1 {
                    old.take(h, h + 1);
                }
            }
            old.save()?;
        }
        if carried.is_empty() {
            return Ok(());
        }
        let new: Vec<String> = carried.iter().flat_map(|item| relevel(item, 1)).collect();
        match lines::find_carried(&note.lines) {
            Some(h) => {
                let at = carried_end(&note.lines, h);
                note.insert(at, new);
            }
            None => {
                let at = carried_index(&note.lines);
                let mut block = vec!["-- carried over".to_string()];
                block.extend(new);
                note.insert(at, block);
            }
        }
        Ok(())
    }

    /// Makes sure D's note exists and is filled in, syncs the calendar, and
    /// for today picks up the log inbox.
    pub fn prepare(&mut self, d: Day) -> Result<(), Error> {
        let path = self.day_file(d);
        let today = self.today;
        let new = !path.exists();
        if new {
            doc::write_atomic(&path, &format!("{}\n", date::note_title(d)))?;
        }
        let mut note = Doc::open(&path)?;
        // new, or nothing in it yet but its title
        let unfilled = new || note.lines.iter().skip(1).all(|l| l.trim().is_empty());
        if d == today {
            self.carry_over(&mut note, d)?;
        }
        if unfilled && d >= today {
            self.add_rhythm_items(&mut note, d, false);
        }
        if d == today {
            self.add_rhythm_items(&mut note, d, true);
        }
        note.save()?;
        self.sync()?;
        if d == today && !self.picking_up {
            self.pick_up_inbox()?;
        }
        Ok(())
    }

    /// Adds each planner/log-inbox/*.txt entry to its day's log, oldest
    /// first, deleting its file.
    fn pick_up_inbox(&mut self) -> Result<(), Error> {
        let dir = self.file("log-inbox");
        let mut files: Vec<(String, PathBuf)> = match fs::read_dir(&dir) {
            Ok(rd) => rd
                .flatten()
                .filter(|e| e.path().is_file())
                .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
                .filter(|(n, _)| n.ends_with(".txt"))
                .collect(),
            Err(_) => return Ok(()),
        };
        files.sort();
        self.picking_up = true;
        let result = (|| {
            for (_, path) in files {
                let entry = fs::read_to_string(&path).ok().and_then(|t| inbox_entry(&t));
                if let Some((d, text)) = entry {
                    self.prepare(d)?;
                    let mut note = Doc::open(&self.day_file(d))?;
                    log_add(&mut note, wrap_string(&text));
                    note.save()?;
                }
                // a file that isn't an entry goes too, so it isn't retried forever
                let _ = fs::remove_file(&path);
            }
            Ok(())
        })();
        self.picking_up = false;
        result
    }

    /// Puts TEXT, at the time, in the log inbox (planner/log-inbox/): a
    /// file of its own, which can't clash with
    /// anything, added to its day's log when today's note is next prepared.
    /// Returns the entry.
    pub fn log_to_inbox(&self, text: &str) -> Result<String, Error> {
        let text = squeeze(text.trim_matches(' '));
        if text.is_empty() {
            return Err(Error::Bad("nothing to log".into()));
        }
        let entry = format!("{} {} {}", date::iso(self.today), self.time, text);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos() as u64 ^ d.as_secs());
        let suffix: String = (0..6)
            .scan(nanos ^ (std::process::id() as u64) << 20, |x, _| {
                *x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                Some(b"abcdefghijklmnopqrstuvwxyz0123456789"[((*x >> 33) % 36) as usize] as char)
            })
            .collect();
        let name = format!("{}T{}-{suffix}.txt", date::iso(self.today), self.time.replace(':', "-"));
        doc::write_atomic(&self.file("log-inbox").join(name), &format!("{entry}\n"))?;
        Ok(format!("{} {}", self.time, text))
    }

    /// Adds TEXT, at the time, to the log in today's note.
    pub fn log(&mut self, text: &str) -> Result<(), Error> {
        let text = squeeze(text.trim_matches(' '));
        if text.is_empty() {
            return Err(Error::Bad("nothing to log".into()));
        }
        let new = wrap_string(&format!("{} {}", self.time, text));
        self.prepare(self.today)?;
        let mut note = Doc::open(&self.day_file(self.today))?;
        log_add(&mut note, new);
        note.save()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules() {
        assert_eq!(parse_rule("Daily"), Some(Rule::Daily));
        assert_eq!(parse_rule("every 3"), Some(Rule::Every(3)));
        assert_eq!(parse_rule("sat sun"), Some(Rule::Days(vec![5, 6])));
        assert_eq!(parse_rule("mon, wed"), Some(Rule::Days(vec![0, 2])));
        assert_eq!(parse_rule("plans"), None);
        assert_eq!(parse_rule("every"), None);
    }

    #[test]
    fn wraps() {
        let long = format!("14:32 {}", "word ".repeat(30).trim_end());
        let lines = wrap_string(&long);
        assert!(lines.len() == 2 && lines[0].chars().count() <= 100);
        assert_eq!(lines.join(" "), long);
        assert_eq!(wrap_string("short"), vec!["short"]);
    }

    #[test]
    fn inbox() {
        assert_eq!(inbox_entry("2026-12-19 14:05  hi   there\n"), Some((46373, "14:05 hi there".into())));
        assert_eq!(inbox_entry("2026-12-19 14:05 "), None);
        assert_eq!(inbox_entry("2026-02-30 14:05 x"), None);
    }
}
