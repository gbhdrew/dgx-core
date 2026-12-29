//! `dgx-core list`: a day's open todos, for the shell.

use crate::date::Day;
use crate::doc;
use crate::lines;
use crate::planner::Planner;

impl Planner {
    /// D's note's open items, as `open_items` gives them.
    pub fn open_items(&self, d: Day) -> Vec<String> {
        open_items(&doc::file_lines(&self.day_file(d)))
    }
}

/// The [todo] and [wip] items in LINES, without their sync ids: one line
/// each, indented two spaces per level below the top, "[wip] " before
/// items in progress.
pub fn open_items(lines: &[String]) -> Vec<String> {
    open_item_lines(lines).into_iter().map(|(_, shown)| shown).collect()
}

/// (index, how `open_items` shows it) of each [todo] and [wip] item in LINES.
pub fn open_item_lines(lines: &[String]) -> Vec<(usize, String)> {
    lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| match lines::item_parts(line)? {
            (stars, Some(state @ ("todo" | "wip")), text) => {
                let indent = "  ".repeat(stars - 1);
                let mark = if state == "wip" { "[wip] " } else { "" };
                Some((index, format!("{indent}{mark}{}", lines::split_id(text).0)))
            }
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_items_only() {
        let note: Vec<String> = [
            "saturday 19 december 2026",
            "",
            "* [done] nap",
            "* [todo] 16:00 studio ~vi1s",
            "--",
            "* [wip] recycling",
            "** [todo] glass",
            "** [done] paper",
            "* plain bullet",
            "* log",
            "15:36 a log line",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(open_items(&note), ["16:00 studio", "[wip] recycling", "  glass"]);
    }
}
