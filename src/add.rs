//! Adding items: `dgx-core add DATE TEXT...` puts one in calendar.dgx, then
//! runs the sync that copies it into DATE's note; `todo` and `todo-next` put
//! one in today's note.

use crate::date::Day;
use crate::doc::Doc;
use crate::lines::{self, find_heading, subtree_end};
use crate::planner::{Error, Planner};
use crate::when::{self, DateKind};

/// The heading new calendar items go under.
pub const CATEGORY: &str = "scheduled";

impl Planner {
    /// Adds TEXT on D under CATEGORY in calendar.dgx, with its time (18:00,
    /// 6pm) after the date, then syncs. An @date typed in TEXT wins over D.
    /// Returns the bullet's text.
    pub fn add_to_calendar(&mut self, d: Day, text: &str) -> Result<String, Error> {
        let text = lines::tidy(text);
        let typed_date = when::line_dates(&text, self.today).iter().any(|f| f.kind == DateKind::At);
        let item = if typed_date {
            text
        } else {
            let (text, time) = split_time(&text);
            if text.is_empty() {
                return Err(Error::Bad("nothing to add".into()));
            }
            format!("{text} {}", when::date_token(self.today, d, time.as_deref()))
        };
        let mut calendar = Doc::open(&self.calendar_file())?;
        let bullet = format!("** {item}");
        match find_heading(&calendar.lines, CATEGORY) {
            Some(heading) => {
                let at = subtree_end(&calendar.lines, heading);
                calendar.insert(at, vec![bullet]);
            }
            None => {
                let at = lines::end_index(&calendar.lines);
                calendar.insert(at, vec![format!("* {CATEGORY}"), bullet]);
            }
        }
        calendar.save()?;
        self.sync()?;
        Ok(item)
    }
}

impl Planner {
    /// Adds "* [todo] TEXT" to today's note, where new items go (before its
    /// log and carried-over sections), then updates the section totals and
    /// syncs. Returns the new line.
    pub fn add_todo(&mut self, text: &str) -> Result<String, Error> {
        self.add_todo_with(text, false)
    }

    /// As `add_todo`, but at the top of today's items, under
    /// its leading [done] items (lines::top_item_index).
    pub fn add_todo_next(&mut self, text: &str) -> Result<String, Error> {
        self.add_todo_with(text, true)
    }

    fn add_todo_with(&mut self, text: &str, top: bool) -> Result<String, Error> {
        let text = lines::tidy(text);
        if text.is_empty() {
            return Err(Error::Bad("nothing to add".into()));
        }
        self.prepare(self.today)?;
        let mut note = Doc::open(&self.day_file(self.today))?;
        let line = format!("* [todo] {text}");
        let at = if top {
            lines::top_item_index(&note.lines)
        } else {
            lines::note_item_index(&note.lines)
        };
        note.insert(at, vec![line.clone()]);
        crate::totals::update(&mut note);
        note.save()?;
        self.sync()?;
        Ok(line)
    }
}

/// TEXT without its time, and the time as "18:00", for a time written
/// 18:00, 6pm or 6:30pm; a bare number isn't a time
/// (`(?i)(?:^|(?<=\s))(\d{1,2})(?::(\d{2}))?\s*(am|pm)?(?=\s|$)`).
pub fn split_time(text: &str) -> (String, Option<String>) {
    let b = text.as_bytes();
    let mut p = 0;
    while p < b.len() {
        if p > 0 && !lines::is_ws(b[p - 1] as char) {
            p += 1;
            continue;
        }
        let Some(m) = time_at(b, p) else {
            p += 1;
            continue;
        };
        let valid = (m.minute.is_some() || m.half.is_some())
            && m.minute.unwrap_or(0) < 60
            && match m.half {
                Some(_) => (1..=12).contains(&m.hour),
                None => m.hour < 24,
            };
        if valid {
            let hour = match m.half {
                Some(pm) => m.hour % 12 + if pm { 12 } else { 0 },
                None => m.hour,
            };
            let rest = lines::tidy(&format!("{} {}", &text[..p], &text[m.end..]));
            return (rest, Some(format!("{hour:02}:{:02}", m.minute.unwrap_or(0))));
        }
        p = m.end.max(p + 1);
    }
    (text.to_string(), None)
}

/// A match of the time pattern starting at P.
struct TimeMatch {
    hour: u32,
    minute: Option<u32>,
    /// Some(true) for pm, Some(false) for am.
    half: Option<bool>,
    end: usize,
}

/// The pattern at P, tried in the regex's order (greedy first).
fn time_at(b: &[u8], p: usize) -> Option<TimeMatch> {
    let digits = b[p..].iter().take(2).take_while(|c| c.is_ascii_digit()).count();
    let number = |from: usize, to: usize| std::str::from_utf8(&b[from..to]).ok()?.parse::<u32>().ok();
    for nd in (1..=digits).rev() {
        let after_hour = p + nd;
        let colon = b.get(after_hour) == Some(&b':')
            && b.get(after_hour + 1..after_hour + 3).is_some_and(|m| m.iter().all(u8::is_ascii_digit));
        let minute_options: &[bool] = if colon { &[true, false] } else { &[false] };
        for &with_minute in minute_options {
            let after_minute = if with_minute { after_hour + 3 } else { after_hour };
            let spaces = b[after_minute..].iter().take_while(|&&c| lines::is_ws(c as char)).count();
            for ws in (0..=spaces).rev() {
                let at = after_minute + ws;
                let half = b.get(at..at + 2).and_then(|h| match h.to_ascii_lowercase().as_slice() {
                    b"am" => Some(false),
                    b"pm" => Some(true),
                    _ => None,
                });
                let options: Vec<(Option<bool>, usize)> = match half {
                    Some(h) => vec![(Some(h), at + 2), (None, at)],
                    None => vec![(None, at)],
                };
                for (half, end) in options {
                    if b.get(end).is_none_or(|&c| lines::is_ws(c as char)) {
                        return Some(TimeMatch {
                            hour: number(p, after_hour)?,
                            minute: if with_minute { number(after_hour + 1, after_hour + 3) } else { None },
                            half,
                            end,
                        });
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::date;

    #[test]
    fn times() {
        let t = |s: &str| {
            let (text, time) = split_time(s);
            (text, time.unwrap_or_default())
        };
        assert_eq!(t("dinner 18:00"), ("dinner".into(), "18:00".into()));
        assert_eq!(t("dinner at 6pm with Jo"), ("dinner at with Jo".into(), "18:00".into()));
        assert_eq!(t("call 6:30 PM"), ("call".into(), "18:30".into()));
        assert_eq!(t("12am flight"), ("flight".into(), "00:00".into()));
        assert_eq!(t("3 friends"), ("3 friends".into(), String::new()));
        assert_eq!(t("room 123"), ("room 123".into(), String::new()));
        assert_eq!(t("25:00 nope 9:15"), ("25:00 nope".into(), "09:15".into()));
    }

    #[test]
    fn adds_a_todo_before_the_log() {
        let dir = std::env::temp_dir().join(format!("dgx-todo-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("days")).unwrap();
        std::fs::write(dir.join("calendar.dgx"), "calendar\n").unwrap();
        std::fs::write(
            dir.join("days/2026-12-19.dgx"),
            "saturday 19 december 2026\n* [todo] first\n--\n* [todo] a {10m}\n-- / 10m\n* log\n12:00 x\n",
        )
        .unwrap();
        let mut planner = Planner::new(&dir, date::day(2026, 12, 19), "12:00");
        assert_eq!(planner.add_todo("  buy  milk {5m} ").unwrap(), "* [todo] buy milk {5m}");
        let note = std::fs::read_to_string(dir.join("days/2026-12-19.dgx")).unwrap();
        assert!(note.contains("-- / 15m\n* [todo] a {10m}\n* [todo] buy milk {5m}\n--\n* log"), "{note}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn adds_under_scheduled() {
        let dir = std::env::temp_dir().join(format!("dgx-add-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("days")).unwrap();
        std::fs::write(dir.join("days/2026-12-24.dgx"), "thursday 24 december 2026\n").unwrap();
        std::fs::write(dir.join("calendar.dgx"), "* health\n** gp @jan 2\n* scheduled\n** old @jan 3\n* bdays\n").unwrap();
        let today = date::day(2026, 12, 19);
        let mut planner = Planner::new(&dir, today, "12:00");
        let item = planner.add_to_calendar(date::day(2026, 12, 24), "dinner 6pm").unwrap();
        assert_eq!(item, "dinner @dec 24 18:00");
        let text = std::fs::read_to_string(dir.join("calendar.dgx")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[3].starts_with("** old @jan 3"), "{text}");
        assert!(lines[4].starts_with("** dinner @dec 24 18:00"), "{text}");
        assert_eq!(lines[5], "* bdays");
        let note = std::fs::read_to_string(dir.join("days/2026-12-24.dgx")).unwrap();
        assert!(note.contains("* 18:00 dinner ~"), "{note}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn adds_next_under_done_items() {
        let dir = std::env::temp_dir().join(format!("dgx-todo-next-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("days")).unwrap();
        std::fs::write(dir.join("calendar.dgx"), "calendar\n").unwrap();
        std::fs::write(
            dir.join("days/2026-12-19.dgx"),
            "saturday 19 december 2026\n* [done] make bed\n* [todo] first\n* [todo] second\n--\n* log\n12:00 x\n",
        )
        .unwrap();
        let mut planner = Planner::new(&dir, date::day(2026, 12, 19), "12:00");
        assert_eq!(planner.add_todo_next("  do  this {5m} ").unwrap(), "* [todo] do this {5m}");
        let note = std::fs::read_to_string(dir.join("days/2026-12-19.dgx")).unwrap();
        assert_eq!(
            note,
            "saturday 19 december 2026\n* [done] make bed\n* [todo] do this {5m}\n* [todo] first\n* [todo] second\n--\n* log\n12:00 x\n"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
