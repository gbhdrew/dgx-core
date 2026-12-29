//! Clearing past months: calendar items over before the 1st of this month
//! move to calendar-archive.dgx, under "* cleared DATE". An item moves when
//! every date in it and the lines under it is before this month, and none of
//! them repeats (+1w ...). Each moved item's copy stays in its day note as a
//! plain item (its id goes), and the item leaves .sync.sexp, so a sync
//! doesn't delete the copy.

use crate::date::{self, Day};
use crate::doc::{self, Doc};
use crate::lines::{self, item_parts, line_id, split_id, subtree_end};
use crate::planner::{Error, Planner};
use crate::sexp::{self, Sexp};
use crate::when;
use std::collections::HashSet;
use std::fs;

/// The last day any date on LINE covers, a range's end included.
fn last_day(line: &str, today: Day) -> Option<Day> {
    when::line_dates(line, today).iter().map(|f| f.date + f.span).max()
}

/// LINE has a repeat: +1w, ++2d, .+1m ...
pub fn has_repeat(line: &str) -> bool {
    crate::calendar::line_repeat(line).is_some()
}

/// (start, end) of each outermost calendar item over before MONTH_START.
fn past_ranges(lines: &[String], month_start: Day, today: Day) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let end = lines::end_index(lines);
    let mut i = 0;
    while i < end {
        let sub_end = (item_parts(&lines[i]).is_some() && last_day(&lines[i], today).is_some())
            .then(|| subtree_end(lines, i));
        let past = sub_end.is_some_and(|e| {
            lines[i..e]
                .iter()
                .all(|l| !(last_day(l, today).is_some_and(|d| d >= month_start) || has_repeat(l)))
        });
        match sub_end {
            Some(e) if past => {
                ranges.push((i, e));
                i = e;
            }
            _ => i += 1,
        }
    }
    ranges
}

/// LINE without its sync id.
fn without_id(line: &str) -> String {
    if line_id(line).is_some() {
        split_id(line).0.trim_end_matches(' ').to_string()
    } else {
        line.to_string()
    }
}

impl Planner {
    /// Moves calendar items over before this month to calendar-archive.dgx;
    /// how many moved.
    pub fn clear_past_months(&mut self) -> Result<usize, Error> {
        let today = self.today;
        let (_, _, day) = date::decode(today);
        let month_start = today - (day - 1);
        let path = self.calendar_file();
        let mut calendar = Doc::open(&path)?;
        let ranges = past_ranges(&calendar.lines, month_start, today);
        if ranges.is_empty() {
            return Ok(0);
        }
        // copies stay in their notes, without their ids; the items leave the sync state
        let copies = self.copy_notes();
        let mut gone = HashSet::new();
        for &(start, end) in &ranges {
            for line in &calendar.lines[start..end] {
                if let Some(id) = line_id(line) {
                    if let Some(&note) = copies.iter().find(|(i, _)| i == id).map(|(_, n)| n) {
                        let mut copy = Doc::open(&self.day_file(note))?;
                        if let Some(i) = copy.lines.iter().position(|l| line_id(l) == Some(id)) {
                            copy.lines[i] = without_id(&copy.lines[i]);
                            copy.save()?;
                        }
                    }
                    gone.insert(id.to_string());
                }
            }
        }
        self.drop_from_state(&gone)?;
        let mut taken: Vec<Vec<String>> = ranges.iter().rev().map(|&(s, e)| calendar.take(s, e)).collect();
        taken.reverse();
        calendar.save()?;
        let mut archive = Doc::open(&self.file("calendar-archive.dgx"))?;
        let mut new = vec![format!("* cleared {}", date::iso(today))];
        for item in &taken {
            let plain: Vec<String> = item.iter().map(|l| without_id(l)).collect();
            new.extend(lines::relevel(&plain, 2));
        }
        archive.insert(usize::MAX, new);
        archive.save()?;
        Ok(ranges.len())
    }

    /// clear_past_months, the first time it's called in a month; how many
    /// items moved.
    pub fn maybe_clear_past_months(&mut self) -> Result<usize, Error> {
        let month = date::iso(self.today)[..7].to_string();
        let marker = self.file(".cleared-month");
        let last = fs::read_to_string(&marker).unwrap_or_default();
        if last.trim_matches([' ', '\n']) == month {
            return Ok(0);
        }
        let moved = self.clear_past_months()?;
        doc::write_atomic(&marker, &format!("{month}\n"))?;
        Ok(moved)
    }

    /// (id, note) of the first copy of each id in the notes, oldest first.
    fn copy_notes(&self) -> Vec<(String, Day)> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for d in self.note_files() {
            for line in doc::file_lines(&self.day_file(d)) {
                if let Some(c) = crate::sync::copy_entry(&line, d) {
                    if seen.insert(c.id.clone()) {
                        out.push((c.id, d));
                    }
                }
            }
        }
        out
    }

    /// .sync.sexp without the records of IDS, the rest as they were.
    fn drop_from_state(&self, ids: &HashSet<String>) -> Result<(), Error> {
        let path = self.sync_state_file();
        let records = fs::read_to_string(&path)
            .ok()
            .and_then(|t| sexp::parse(&t).ok())
            .and_then(|v| v.as_list().map(<[Sexp]>::to_vec))
            .unwrap_or_default();
        // one record per id, the last one's fields in the first one's place
        let mut kept: Vec<(String, Sexp)> = Vec::new();
        for r in records {
            let Some(id) = r.as_list().and_then(|l| l.first()).and_then(Sexp::as_str).map(str::to_string) else {
                continue;
            };
            match kept.iter_mut().find(|(k, _)| *k == id) {
                Some(slot) => slot.1 = r,
                None => kept.push((id, r)),
            }
        }
        kept.retain(|(id, _)| !ids.contains(id));
        let list = Sexp::List(kept.into_iter().map(|(_, r)| r).collect());
        doc::write_atomic(&path, &list.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats() {
        assert!(has_repeat("gym +1w @dec 19"));
        assert!(has_repeat(".+2d x"));
        assert!(has_repeat("x ++3m"));
        assert!(!has_repeat("a+1w"));
        assert!(!has_repeat("x +1wk"));
        assert!(!has_repeat("x +w"));
    }
}
