//! Outline lines: bullets, todo states, sync ids, and where things go in a
//! day note.

/// What a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// "* ", "** " ...: the number of stars.
    Bullet(usize),
    /// A line starting with "--".
    Break,
    Plain,
}

/// Whitespace: space, tab, newline, return, page.
pub fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

fn stars_of(line: &str) -> usize {
    line.bytes().take_while(|&b| b == b'*').count()
}

pub fn kind(line: &str) -> Kind {
    let stars = stars_of(line);
    if stars > 0 {
        match line[stars..].chars().next() {
            None => return Kind::Bullet(stars),
            Some(c) if is_ws(c) => return Kind::Bullet(stars),
            _ => {}
        }
    }
    if line.starts_with("--") {
        Kind::Break
    } else {
        Kind::Plain
    }
}

/// A bullet line's parts (`^(\*+)\s+(?:\[(todo|wip|done)\]\s*)?(.*?)\s*$`):
/// stars, "todo" / "wip" / "done" or None, and the text, without the
/// whitespace at its end.
pub fn item_parts(line: &str) -> Option<(usize, Option<&'static str>, &str)> {
    let stars = stars_of(line);
    if stars == 0 {
        return None;
    }
    let rest = &line[stars..];
    let trimmed = rest.trim_start_matches(is_ws);
    if trimmed.len() == rest.len() {
        return None; // "*foo", or "*" alone
    }
    for state in ["todo", "wip", "done"] {
        if let Some(after) = trimmed
            .strip_prefix('[')
            .and_then(|t| t.strip_prefix(state))
            .and_then(|t| t.strip_prefix(']'))
        {
            return Some((stars, Some(state), after.trim_start_matches(is_ws).trim_end_matches(is_ws)));
        }
    }
    Some((stars, None, trimmed.trim_end_matches(is_ws)))
}

/// TEXT without its sync id and the whitespace before it, and the id
/// (`\s+~([0-9a-z]{4})\s*$`).
pub fn split_id(text: &str) -> (&str, Option<&str>) {
    let t = text.trim_end_matches(is_ws);
    if t.len() >= 6 {
        let id = &t[t.len() - 4..];
        let head = &t[..t.len() - 4];
        if id.bytes().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()) {
            if let Some(head) = head.strip_suffix('~') {
                let before = head.trim_end_matches(is_ws);
                if before.len() < head.len() {
                    return (before, Some(id));
                }
            }
        }
    }
    (text, None)
}

/// The sync id at the end of a bullet line.
pub fn line_id(line: &str) -> Option<&str> {
    item_parts(line)?;
    split_id(line).1
}

/// LINE's text without its stars, state, time budget or sync id:
/// what a timer for it is called.
pub fn item_label(line: &str) -> String {
    let mut text = line;
    let stars = stars_of(text);
    let after = &text[stars..];
    let trimmed = after.trim_start_matches(is_ws);
    if stars > 0 && trimmed.len() < after.len() {
        text = trimmed;
        if let Some(rest) = ["[todo]", "[wip]", "[done]"].iter().find_map(|s| text.strip_prefix(s)) {
            text = rest.trim_start_matches(is_ws);
        }
    }
    let mut out = String::new();
    let mut from = 0;
    for b in crate::totals::budgets(text) {
        out.push_str(&text[from..b.start]);
        from = b.end;
    }
    out.push_str(&text[from..]);
    // \s~[0-9a-z]{4}\s*$
    let t = out.trim_end_matches(is_ws);
    let without_id = match t.len().checked_sub(6) {
        Some(at) if t.is_char_boundary(at)
            && is_ws(t[at..].chars().next().unwrap_or('x'))
            && t[at + 1..].starts_with('~')
            && t[at + 2..].bytes().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()) =>
        {
            &t[..at]
        }
        _ => out.as_str(),
    };
    without_id.trim_matches(' ').to_string()
}

/// Runs of 2+ whitespace as one space, and no spaces at the ends.
pub fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if is_ws(c) && chars.peek().is_some_and(|&n| is_ws(n)) {
            while chars.peek().is_some_and(|&n| is_ws(n)) {
                chars.next();
            }
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out.trim_matches(' ').to_string()
}

/// Where a "-- " line's time total starts (" / 2h55m", " / 1h20m left"),
/// the leftmost match, or None.
pub fn section_total_start(line: &str) -> Option<usize> {
    let b = line.as_bytes();
    let ws = |i: usize| i < b.len() && is_ws(b[i] as char);
    let digits = |mut i: usize| {
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        i
    };
    'start: for start in 0..b.len() {
        if !ws(start) {
            continue;
        }
        let mut i = start;
        while ws(i) {
            i += 1;
        }
        if i >= b.len() || b[i] != b'/' {
            continue;
        }
        i += 1;
        if !ws(i) {
            continue;
        }
        while ws(i) {
            i += 1;
        }
        if i >= b.len() || !b[i].is_ascii_digit() {
            continue;
        }
        // (?:\d+h)?(?:\d+m)?
        let d = digits(i);
        if d < b.len() && b[d] == b'h' {
            i = d + 1;
        }
        let d = digits(i);
        if d > i && d < b.len() && b[d] == b'm' {
            i = d + 1;
        }
        // (?:\s+left)?
        let mut j = i;
        while ws(j) {
            j += 1;
        }
        if j > i && line[j..].starts_with("left") {
            i = j + 4;
        }
        // \s*$
        let mut k = i;
        while ws(k) {
            k += 1;
        }
        if k == b.len() {
            return Some(start);
        }
        continue 'start;
    }
    None
}

/// A "--" line with nothing on it but, perhaps, its total.
pub fn is_bare_break(line: &str) -> bool {
    let base = match section_total_start(line) {
        Some(at) => &line[..at],
        None => line,
    };
    base.trim_matches(' ') == "--"
}

/// Where lines go to be added at the end: before a final empty line.
pub fn end_index(lines: &[String]) -> usize {
    match lines.last() {
        Some(l) if l.is_empty() => lines.len() - 1,
        _ => lines.len(),
    }
}

/// Just after the item starting at INDEX: the next bullet at its level or
/// higher, the next -- line, or the end.
pub fn subtree_end(lines: &[String], index: usize) -> usize {
    let stars = item_parts(&lines[index]).map_or(0, |p| p.0);
    let end = end_index(lines);
    for (i, line) in lines.iter().enumerate().take(end).skip(index + 1) {
        match kind(line) {
            Kind::Break => return i,
            Kind::Bullet(s) if s <= stars => return i,
            _ => {}
        }
    }
    end.max(index + 1)
}

/// The top-level bullet whose text is TEXT, any case.
pub fn find_heading(lines: &[String], text: &str) -> Option<usize> {
    lines.iter().position(|line| {
        matches!(item_parts(line), Some((1, None, item)) if item.to_lowercase() == text.to_lowercase())
    })
}

fn trimmed_is(line: &str, text: &str) -> bool {
    line.trim_matches(' ').to_lowercase() == text
}

/// The log's heading: "* log", or a "-- log" line.
pub fn find_log(lines: &[String]) -> Option<usize> {
    find_heading(lines, "log").or_else(|| lines.iter().position(|l| trimmed_is(l, "-- log")))
}

/// "-- carried over", or a "* carried over" bullet.
pub fn find_carried(lines: &[String]) -> Option<usize> {
    lines
        .iter()
        .position(|l| trimmed_is(l, "-- carried over"))
        .or_else(|| find_heading(lines, "carried over"))
}

/// The bare -- line just above INDEX when there is one, else INDEX.
pub fn block_start(lines: &[String], index: Option<usize>) -> Option<usize> {
    let i = index?;
    Some(if i >= 1 && is_bare_break(&lines[i - 1]) { i - 1 } else { i })
}

/// Where new items go in a day note: before its log and carried-over sections.
pub fn note_item_index(lines: &[String]) -> usize {
    [
        block_start(lines, find_log(lines)),
        find_carried(lines),
    ]
    .into_iter()
    .flatten()
    .min()
    .unwrap_or_else(|| end_index(lines))
}

/// Where an item moved to the top of a day note goes (as `next` and
/// `todo-next`): just after the leading [done] items, before the first
/// top-level item that isn't [done], or before the note's log and
/// carried-over sections when every item is done.
pub fn top_item_index(lines: &[String]) -> usize {
    let limit = note_item_index(lines);
    for (i, line) in lines.iter().enumerate().take(limit) {
        match item_parts(line) {
            Some((1, Some("done"), _)) => {}
            Some((1, _, _)) => return i,
            _ => {}
        }
    }
    limit
}

/// LINES (an item) with its bullet at LEVEL and its sub-bullets moved as
/// much.
pub fn relevel(lines: &[String], level: usize) -> Vec<String> {
    let Some(first) = lines.first() else { return Vec::new() };
    let first_stars = item_parts(first).map_or(level, |p| p.0) as i64;
    let delta = level as i64 - first_stars;
    lines
        .iter()
        .map(|line| match item_parts(line) {
            Some((stars, _, _)) => {
                let n = (stars as i64 + delta).max(1) as usize;
                format!("{}{}", "*".repeat(n), &line[stars..])
            }
            None => line.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn kinds() {
        assert_eq!(kind("** x"), Kind::Bullet(2));
        assert_eq!(kind("*"), Kind::Bullet(1));
        assert_eq!(kind("*x"), Kind::Plain);
        assert_eq!(kind("-- / 2h"), Kind::Break);
        assert_eq!(kind("text"), Kind::Plain);
    }

    #[test]
    fn parts_and_ids() {
        assert_eq!(item_parts("* [todo] 15:00 dentist ~k3f9"), Some((1, Some("todo"), "15:00 dentist ~k3f9")));
        assert_eq!(item_parts("** plain  "), Some((2, None, "plain")));
        assert_eq!(item_parts("* [todo]x"), Some((1, Some("todo"), "x")));
        assert_eq!(item_label("* [wip] write intro {1m} ~ab12"), "write intro");
        assert_eq!(item_label("** [todo] gym {45m} +1w ~9ter"), "gym  +1w");
        assert_eq!(item_label("* plain"), "plain");
        assert_eq!(item_parts("*"), None);
        assert_eq!(split_id("dentist ~k3f9"), ("dentist", Some("k3f9")));
        assert_eq!(split_id("dentist  ~k3f9 "), ("dentist", Some("k3f9")));
        assert_eq!(split_id("dentist~k3f9"), ("dentist~k3f9", None));
        assert_eq!(line_id("* [done] x ~ab12"), Some("ab12"));
        assert_eq!(line_id("x ~ab12"), None);
    }

    #[test]
    fn tidies() {
        assert_eq!(tidy("  gym  +1w "), "gym +1w");
        assert_eq!(tidy("a\tb"), "a\tb");
        assert_eq!(tidy("a \tb"), "a b");
    }

    #[test]
    fn totals() {
        assert!(is_bare_break("--"));
        assert!(is_bare_break("-- / 2h55m"));
        assert!(is_bare_break("-- / 1h20m left"));
        assert!(is_bare_break("-- "));
        assert!(!is_bare_break("-- log"));
        assert!(!is_bare_break("-- / 2"));
    }

    #[test]
    fn note_sections() {
        let note = v(&["title", "", "* a", "--", "* log", "12:00 x", ""]);
        assert_eq!(note_item_index(&note), 3);
        let plain = v(&["title", "", "* a", ""]);
        assert_eq!(note_item_index(&plain), 3);
        let item = v(&["*** x", "text", "**** y"]);
        assert_eq!(relevel(&item, 1), v(&["* x", "text", "** y"]));
    }

    #[test]
    fn top_item_goes_under_done_items() {
        let note = v(&[
            "saturday 19 december 2026",
            "",
            "* [done] make bed",
            "* [done] laundry",
            "-- 9:30",
            "* [done] walk",
            "** [done] shoes",
            "* [todo] mop",
            "* [done] shower",
            "* log",
            "12:00 x",
        ]);
        assert_eq!(top_item_index(&note), 7);
        let all_done = v(&["title", "* [done] a", "--", "* [done] b", "* log", "x"]);
        assert_eq!(top_item_index(&all_done), 4);
        let empty = v(&["title", "", "--", "* log", "x"]);
        assert_eq!(top_item_index(&empty), 2);
    }
}
