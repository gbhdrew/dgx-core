//! The calendar sync: a calendar item with a date has a copy in that day's
//! note; both lines end in the same id ("~k3f9"). Each sync compares the
//! calendar item, its copy and the last synced version of the item
//! (planner/.sync.sexp), so it can tell which side changed:
//! - state, text and time: the changed side wins; if both changed, the note
//! - the date: a new date in the calendar moves the copy to that day's
//!   note; a copy moved to another day's note changes the calendar date
//! - deleting either one deletes the other; removing the date from the
//!   calendar item deletes the copy and makes it an undated item
//! - a copy only goes into a note that exists; an unfinished item whose
//!   days all passed without a copy goes into today's note
//!
//! The order items are handled in matters, since copies going into the same
//! note land in that order: the ids in the order they first appear in
//! .sync.sexp, then the calendar, then the notes (oldest first), reversed.
//! .sync.sexp is written in that order too.

use crate::date::{self, Day};
use crate::doc::{self, Doc};
use crate::lines::{self, item_parts, line_id, split_id, subtree_end, tidy};
use crate::planner::{Error, Planner};
use crate::sexp::{self, Sexp};
use crate::when::{self, DateKind};
use std::collections::{HashMap, HashSet};
use std::fs;

/// A calendar bullet with a date or an id.
#[derive(Debug, Clone)]
pub struct CalEntry {
    pub id: Option<String>,
    pub stars: usize,
    pub state: Option<String>,
    pub text: String,
    pub date: Option<Day>,
    pub time: Option<String>,
    pub span: i64,
}

/// A copy in a day note.
#[derive(Debug, Clone)]
pub struct Copy {
    pub id: String,
    pub stars: usize,
    pub state: Option<String>,
    pub text: String,
    pub time: Option<String>,
    pub note: Day,
}

/// What the last sync recorded about an item (a .sync.sexp record).
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub state: Option<String>,
    pub text: Option<String>,
    pub time: Option<String>,
    pub date: Option<Day>,
    pub note: Option<Day>,
    /// Written with :NOTE first (an item that had a copy) or last.
    pub note_first: bool,
}

pub fn calendar_entry(line: &str, today: Day) -> Option<CalEntry> {
    let (stars, state, rest) = item_parts(line)?;
    let (rest, id) = split_id(rest);
    let found = when::line_dates(rest, today).into_iter().find(|f| f.kind == DateKind::At);
    if id.is_none() && found.is_none() {
        return None;
    }
    let text = match &found {
        Some(f) => tidy(&format!("{}{}", &rest[..f.start], &rest[f.end..])),
        None => tidy(rest),
    };
    Some(CalEntry {
        id: id.map(str::to_string),
        stars,
        state: state.map(str::to_string),
        text,
        date: found.as_ref().map(|f| f.date),
        time: found.as_ref().and_then(|f| f.time.clone()),
        span: found.as_ref().map_or(0, |f| f.span),
    })
}

/// `^(\d{1,2}:\d{2})(?:\s+(.*))?$`: a copy's time and the text after it.
fn leading_time(text: &str) -> Option<(&str, &str)> {
    let b = text.as_bytes();
    let h = b.iter().take(2).take_while(|c| c.is_ascii_digit()).count();
    if h == 0 || b.get(h) != Some(&b':') || b.len() < h + 3 || !b[h + 1..h + 3].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let after = &text[h + 3..];
    if after.is_empty() {
        return Some((&text[..h + 3], ""));
    }
    let rest = after.trim_start_matches(lines::is_ws);
    (rest.len() < after.len()).then_some((&text[..h + 3], rest))
}

pub fn copy_entry(line: &str, note: Day) -> Option<Copy> {
    let (stars, state, rest) = item_parts(line)?;
    let (rest, id) = split_id(rest);
    let id = id?;
    let tidied = tidy(rest);
    let (time, text) = match leading_time(&tidied) {
        Some((t, text)) => (Some(t.to_string()), tidy(text)),
        None => (None, tidied.clone()),
    };
    Some(Copy { id: id.to_string(), stars, state: state.map(str::to_string), text, time, note })
}

fn state_prefix(state: &Option<String>) -> String {
    state.as_ref().map_or(String::new(), |s| format!("[{s}] "))
}

/// A calendar item's line.
pub fn calendar_line(today: Day, e: &CalEntry) -> String {
    let stars = "*".repeat(e.stars);
    let state = state_prefix(&e.state);
    match e.date {
        Some(d) => {
            let token = when::range_token(today, d, e.time.as_deref(), e.span);
            let id = e.id.as_ref().map_or(String::new(), |id| format!(" ~{id}"));
            tidy(&format!("{stars} {state}{} {token}{id}", e.text))
        }
        None => tidy(&format!("{stars} {state}{}", e.text)),
    }
}

/// A copy's line.
pub fn copy_line(stars: usize, state: &Option<String>, time: &Option<String>, text: &str, id: &str) -> String {
    let time = time.as_ref().map_or(String::new(), |t| format!("{t} "));
    tidy(&format!("{} {}{time}{text} ~{id}", "*".repeat(stars), state_prefix(state)))
}

fn id_index(lines: &[String], id: &str) -> Option<usize> {
    lines.iter().position(|l| line_id(l) == Some(id))
}

/// A map that keeps the order its keys first appeared in.
struct Ordered<T> {
    keys: Vec<String>,
    map: HashMap<String, T>,
}

impl<T> Ordered<T> {
    fn new() -> Self {
        Ordered { keys: Vec::new(), map: HashMap::new() }
    }

    /// Adds KEY unless it's there (the first one wins).
    fn add_first(&mut self, key: &str, value: T) {
        if !self.map.contains_key(key) {
            self.keys.push(key.to_string());
            self.map.insert(key.to_string(), value);
        }
    }

    /// Sets KEY, keeping its place when it's there (the last value wins).
    fn set(&mut self, key: &str, value: T) {
        if self.map.insert(key.to_string(), value).is_none() {
            self.keys.push(key.to_string());
        }
    }
}

/// A random id that isn't taken.
struct Ids(u64);

impl Ids {
    fn seeded() -> Ids {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        Ids(t ^ (std::process::id() as u64).rotate_left(32) | 1)
    }

    fn next(&mut self, taken: &HashSet<String>) -> String {
        const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
        loop {
            let id: String = (0..4)
                .map(|_| {
                    // xorshift64
                    self.0 ^= self.0 << 13;
                    self.0 ^= self.0 >> 7;
                    self.0 ^= self.0 << 17;
                    CHARS[(self.0 % 36) as usize] as char
                })
                .collect();
            if !taken.contains(&id) {
                return id;
            }
        }
    }
}

fn record_from_sexp(fields: &[Sexp]) -> Record {
    let mut r = Record { state: None, text: None, time: None, date: None, note: None, note_first: false };
    for kv in fields.chunks(2) {
        let (Sexp::Sym(key), Some(v)) = (&kv[0], kv.get(1)) else { continue };
        let s = || v.as_str().map(str::to_string);
        match key.as_str() {
            ":STATE" => r.state = s(),
            ":TEXT" => r.text = s(),
            ":TIME" => r.time = s(),
            ":DATE" => r.date = v.as_int(),
            ":NOTE" => r.note = v.as_int(),
            _ => {}
        }
    }
    r
}

fn record_to_sexp(id: &str, r: &Record) -> Sexp {
    let s = |v: &Option<String>| v.as_ref().map_or_else(Sexp::nil, |x| Sexp::Str(x.clone()));
    let n = |v: Option<Day>| v.map_or_else(Sexp::nil, Sexp::Int);
    let k = |name: &str| Sexp::Sym(name.into());
    let mut items = vec![Sexp::Str(id.into())];
    if r.note_first {
        items.extend([k(":NOTE"), n(r.note)]);
    }
    items.extend([
        k(":STATE"),
        s(&r.state),
        k(":TEXT"),
        s(&r.text),
        k(":TIME"),
        s(&r.time),
        k(":DATE"),
        n(r.date),
    ]);
    if !r.note_first {
        items.extend([k(":NOTE"), n(r.note)]);
    }
    Sexp::List(items)
}

/// The field of the merged item: the side that changed since the last
/// sync (BASE: None without a record), the note's when both did. A field the record lacks is nil.
fn merge(base: Option<&Option<String>>, calendar: &Option<String>, copy: &Option<String>) -> Option<String> {
    if calendar == copy {
        calendar.clone()
    } else if base.is_some_and(|b| b == calendar) {
        copy.clone()
    } else if base.is_some_and(|b| b == copy) {
        calendar.clone()
    } else {
        copy.clone()
    }
}

impl Planner {
    fn read_state(&self) -> Ordered<Record> {
        let mut table = Ordered::new();
        let Ok(text) = fs::read_to_string(self.sync_state_file()) else { return table };
        if let Ok(v) = sexp::parse(&text) {
            for record in v.as_list().unwrap_or(&[]) {
                if let Some(items) = record.as_list() {
                    if let Some(id) = items.first().and_then(Sexp::as_str) {
                        table.set(id, record_from_sexp(&items[1..]));
                    }
                }
            }
        }
        table
    }

    fn write_state(&self, synced: &Ordered<Record>) -> Result<(), Error> {
        let list = Sexp::List(synced.keys.iter().map(|id| record_to_sexp(id, &synced.map[id])).collect());
        doc::write_atomic(&self.sync_state_file(), &list.to_string())?;
        Ok(())
    }

    /// (date, path) of each day note, oldest first.
    pub fn note_files(&self) -> Vec<Day> {
        let mut days: Vec<Day> = fs::read_dir(self.dir.join("days"))
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        if name.starts_with('.') || name.starts_with('#') || name.contains(".sync-conflict-") {
                            return None;
                        }
                        date::parse_iso(name.strip_suffix(".dgx")?)
                    })
                    .collect()
            })
            .unwrap_or_default();
        days.sort();
        days
    }

    fn day_exists(&self, d: Day) -> bool {
        self.day_file(d).exists()
    }

    fn note_copies(&self) -> Ordered<Copy> {
        let mut table = Ordered::new();
        for day in self.note_files() {
            for line in doc::file_lines(&self.day_file(day)) {
                if let Some(c) = copy_entry(&line, day) {
                    let id = c.id.clone();
                    table.add_first(&id, c);
                }
            }
        }
        table
    }

    fn calendar_entries(&self) -> Ordered<CalEntry> {
        let mut table = Ordered::new();
        for line in doc::file_lines(&self.calendar_file()) {
            if let Some(e) = calendar_entry(&line, self.today) {
                if let Some(id) = e.id.clone() {
                    table.add_first(&id, e);
                }
            }
        }
        table
    }

    /// Gives an id to each dated, unfinished calendar item without one (or
    /// with one already used above it).
    fn assign_calendar_ids(&self, taken: &mut HashSet<String>, ids: &mut Ids) -> Result<(), Error> {
        let mut cal = Doc::open(&self.calendar_file())?;
        let mut seen = HashSet::new();
        for index in 0..cal.lines.len() {
            let Some(entry) = calendar_entry(&cal.lines[index], self.today) else { continue };
            match &entry.id {
                Some(id) if !seen.contains(id) => {
                    seen.insert(id.clone());
                }
                _ if entry.date.is_some() && entry.state.as_deref() != Some("done") => {
                    let id = ids.next(&taken.union(&seen).cloned().collect());
                    taken.insert(id.clone());
                    seen.insert(id.clone());
                    let line = calendar_line(self.today, &CalEntry { id: Some(id), ..entry });
                    cal.replace_line(index, line);
                }
                _ => {}
            }
        }
        cal.save()?;
        Ok(())
    }

    /// The calendar item with ID.
    pub(crate) fn calendar_entry(&self, id: &str) -> Option<CalEntry> {
        self.calendar_entries().map.remove(id)
    }

    /// Rewrites the calendar line with ENTRY's id (or OLD_ID) from ENTRY.
    pub(crate) fn rewrite_calendar_item(&self, old_id: &str, entry: &CalEntry) -> Result<(), Error> {
        let mut cal = Doc::open(&self.calendar_file())?;
        if let Some(i) = id_index(&cal.lines, old_id) {
            cal.replace_line(i, calendar_line(self.today, entry));
            cal.save()?;
        }
        Ok(())
    }

    fn delete_calendar_item(&self, id: &str) -> Result<(), Error> {
        let mut cal = Doc::open(&self.calendar_file())?;
        if let Some(i) = id_index(&cal.lines, id) {
            let end = subtree_end(&cal.lines, i);
            cal.take(i, end);
            cal.save()?;
        }
        Ok(())
    }

    fn calendar_item_lines(&self, id: &str) -> Vec<String> {
        let lines = doc::file_lines(&self.calendar_file());
        match id_index(&lines, id) {
            Some(i) => lines[i..subtree_end(&lines, i)].to_vec(),
            None => Vec::new(),
        }
    }

    /// Adds a copy to DAY's note, with the lines under ITEM's bullet.
    fn insert_copy(&self, day: Day, line: String, item: &[String]) -> Result<(), Error> {
        let mut note = Doc::open(&self.day_file(day))?;
        let at = lines::note_item_index(&note.lines);
        let mut new = vec![line];
        new.extend(lines::relevel(item, 1).into_iter().skip(1));
        note.insert(at, new);
        note.save()?;
        Ok(())
    }

    /// Deletes the copy with ID from DAY's note, returning its lines.
    fn take_copy(&self, day: Day, id: &str) -> Result<Vec<String>, Error> {
        let mut note = Doc::open(&self.day_file(day))?;
        let Some(i) = id_index(&note.lines, id) else { return Ok(Vec::new()) };
        let end = subtree_end(&note.lines, i);
        let taken = note.take(i, end);
        note.save()?;
        Ok(taken)
    }

    fn rewrite_copy(&self, day: Day, id: &str, state: &Option<String>, time: &Option<String>, text: &str) -> Result<(), Error> {
        let mut note = Doc::open(&self.day_file(day))?;
        if let Some(i) = id_index(&note.lines, id) {
            let stars = item_parts(&note.lines[i]).map_or(1, |p| p.0);
            note.replace_line(i, copy_line(stars, state, time, text, id));
            note.save()?;
        }
        Ok(())
    }

    /// The day whose note gets the copy of an item on D lasting SPAN more
    /// days: today while it's going on, else its first day.
    fn copy_day(&self, d: Day, span: i64) -> Day {
        if d < self.today && self.today < d + span + 1 {
            self.today
        } else {
            d
        }
    }

    /// Brings the calendar item and the copy with ID in line; the new
    /// record, or None when the item is gone.
    fn sync_item(&self, id: &str, base: Option<&Record>, cal: Option<&CalEntry>, copy: Option<&Copy>) -> Result<Option<Record>, Error> {
        let today = self.today;
        match (cal, copy) {
            // date removed in the calendar
            (Some(c), _) if c.date.is_none() => {
                if let Some(cp) = copy {
                    self.take_copy(cp.note, id)?;
                }
                self.rewrite_calendar_item(id, &CalEntry { id: None, ..c.clone() })?;
                Ok(None)
            }
            (Some(c), Some(cp)) => {
                let cdate = c.date.unwrap();
                let span = c.span;
                let note_date = cp.note;
                let d = if cdate <= note_date && note_date <= cdate + span {
                    cdate
                } else if base.is_some_and(|b| b.date != Some(cdate)) {
                    cdate
                } else {
                    note_date
                };
                let state = merge(base.map(|b| &b.state), &c.state, &cp.state);
                let text = merge(base.map(|b| &b.text), &Some(c.text.clone()), &Some(cp.text.clone()))
                    .unwrap_or_default();
                let time = merge(base.map(|b| &b.time), &c.time, &cp.time);
                if !(state == c.state && text == c.text && time == c.time && Some(d) == c.date) {
                    let entry = CalEntry {
                        id: Some(id.to_string()),
                        stars: c.stars,
                        state: state.clone(),
                        text: text.clone(),
                        date: Some(d),
                        time: time.clone(),
                        span,
                    };
                    self.rewrite_calendar_item(id, &entry)?;
                }
                let mut note = Some(note_date);
                if !(d <= note_date && note_date <= d + span) {
                    let item = self.take_copy(note_date, id)?;
                    let day = self.copy_day(d, span);
                    if self.day_exists(day) {
                        self.insert_copy(day, copy_line(1, &state, &time, &text, id), &item)?;
                        note = Some(day);
                    } else {
                        note = None;
                    }
                } else if !(state == cp.state && text == cp.text && time == cp.time) {
                    self.rewrite_copy(note_date, id, &state, &time, &text)?;
                }
                Ok(Some(Record { state, text: Some(text), time, date: Some(d), note, note_first: true }))
            }
            // copy deleted from its note
            (Some(_), None) if base.is_some_and(|b| b.note.is_some()) => {
                self.delete_calendar_item(id)?;
                Ok(None)
            }
            (Some(c), None) => {
                let mut d = c.date.unwrap();
                let span = c.span;
                let mut note = None;
                if c.state.as_deref() != Some("done") {
                    // over (all of its days passed) without ever getting a copy
                    if d + span < today && self.day_exists(today) {
                        d = today;
                        self.rewrite_calendar_item(id, &CalEntry { date: Some(today), ..c.clone() })?;
                    }
                    let day = self.copy_day(d, span);
                    if self.day_exists(day) {
                        let item = self.calendar_item_lines(id);
                        self.insert_copy(day, copy_line(1, &c.state, &c.time, &c.text, id), &item)?;
                        note = Some(day);
                    }
                }
                Ok(Some(Record {
                    state: c.state.clone(),
                    text: Some(c.text.clone()),
                    time: c.time.clone(),
                    date: Some(d),
                    note,
                    note_first: false,
                }))
            }
            // calendar item deleted
            (None, Some(cp)) if base.is_some() => {
                self.take_copy(cp.note, id)?;
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    /// Syncs calendar.dgx with the day notes.
    pub fn sync(&mut self) -> Result<(), Error> {
        if !self.calendar_file().exists() {
            return Ok(());
        }
        let base = self.read_state();
        let mut taken: HashSet<String> = base.keys.iter().cloned().collect();
        taken.extend(self.note_copies().keys);
        self.assign_calendar_ids(&mut taken, &mut Ids::seeded())?;
        let calendar = self.calendar_entries();
        let copies = self.note_copies();
        let mut order: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        for id in base.keys.iter().chain(&calendar.keys).chain(&copies.keys) {
            if seen.insert(id.clone()) {
                order.push(id.clone());
            }
        }
        order.reverse();
        let mut synced = Ordered::new();
        for id in &order {
            if let Some(r) = self.sync_item(id, base.map.get(id), calendar.map.get(id), copies.map.get(id))? {
                synced.set(id, r);
            }
        }
        self.write_state(&synced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: Day = 46373;

    #[test]
    fn calendar_entries_and_lines() {
        let e = calendar_entry("** gym @dec 19 +1w", TODAY).unwrap();
        assert_eq!((e.text.as_str(), e.date, e.id.as_deref()), ("gym +1w", Some(TODAY), None));
        let line = calendar_line(TODAY, &CalEntry { id: Some("ab12".into()), ..e });
        assert_eq!(line, "** gym +1w @dec 19 ~ab12");
        let r = calendar_entry("** trip @dec 23 - @dec 26 ~x1y2", TODAY).unwrap();
        assert_eq!((r.span, r.id.as_deref()), (3, Some("x1y2")));
        assert!(calendar_entry("** [todo] taxes due:jan 15", TODAY).is_none());
    }

    #[test]
    fn copies() {
        let c = copy_entry("* [done] 15:00 dentist ~qwym", TODAY).unwrap();
        assert_eq!((c.time.as_deref(), c.text.as_str(), c.state.as_deref()), (Some("15:00"), "dentist", Some("done")));
        assert_eq!(copy_line(1, &c.state, &c.time, &c.text, &c.id), "* [done] 15:00 dentist ~qwym");
        let c = copy_entry("* pay rent ~ab12", TODAY).unwrap();
        assert_eq!((c.time, c.text.as_str()), (None, "pay rent"));
    }

    #[test]
    fn merges() {
        let (a, b, c) = (Some("a".to_string()), Some("b".to_string()), Some("c".to_string()));
        assert_eq!(merge(Some(&a), &b, &c), c); // both changed: the note
        assert_eq!(merge(Some(&a), &b, &a), b); // only the calendar changed
        assert_eq!(merge(None, &b, &c), c); // no record: the note
        assert_eq!(merge(Some(&None), &None, &b), b); // nil in the record
    }
}
