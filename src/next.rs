//! `dgx-core next`: moves an open item (and everything under it) to the top
//! of today's note, under its leading [done] items; the save that follows
//! updates the section totals and syncs.

use crate::doc::{file_lines, Doc};
use crate::lines;
use crate::planner::{Error, Planner};
use crate::totals;

impl Planner {
    /// Moves the open item on line INDEX of FILE to the top of the note's
    /// items (lines::top_item_index), then saves its section totals and
    /// syncs. Returns what a timer for it is called.
    pub fn move_to_top(&mut self, file: &str, index: usize) -> Result<String, Error> {
        let path = self.file(file);
        let mut doc = Doc::open(&path)?;
        let line = doc.lines.get(index).cloned().ok_or_else(|| Error::Bad("no such line".into()))?;
        let (_, state, _) = lines::item_parts(&line).ok_or_else(|| Error::Bad("not a bullet line".into()))?;
        if !matches!(state, Some("todo" | "wip")) {
            return Err(Error::Bad(format!("not an open todo: {line}")));
        }
        let label = lines::item_label(&line);
        let end = lines::subtree_end(&doc.lines, index);
        let moved = lines::relevel(&doc.lines[index..end], 1);
        doc.take(index, end);
        let at = lines::top_item_index(&doc.lines);
        doc.insert(at, moved);
        totals::update(&mut doc);
        doc.save()?;
        self.sync()?;
        Ok(label)
    }

    /// `move_to_top` for an editor that just saved: moves LINE at INDEX of
    /// FILE, or when a sync moved it since, the one line like it.
    pub fn move_to_top_line(&mut self, file: &str, index: usize, line: &str) -> Result<String, Error> {
        let lines = file_lines(&self.file(file));
        if lines.get(index).is_some_and(|l| l == line) {
            return self.move_to_top(file, index);
        }
        let same: Vec<usize> = (0..lines.len()).filter(|&i| lines[i] == line).collect();
        match same[..] {
            [index] => self.move_to_top(file, index),
            _ => Err(Error::Bad(format!("{file} changed meanwhile: nothing moved"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::date;

    #[test]
    fn moves_item_and_subtree_under_done() {
        let dir = std::env::temp_dir().join(format!("dgx-next-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("days")).unwrap();
        let note = dir.join("days/2026-12-23.dgx");
        std::fs::write(
            &note,
            "wednesday\n* [done] make bed\n* [todo] first\n* [todo] second {10m}\n** [todo] part\n--\n* log\n12:00 x\n",
        )
        .unwrap();
        let mut planner = Planner::new(&dir, date::day(2026, 12, 23), "12:00");
        assert_eq!(planner.move_to_top("days/2026-12-23.dgx", 3).unwrap(), "second");
        let text = std::fs::read_to_string(&note).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            text,
            "wednesday\n* [done] make bed\n* [todo] second {10m}\n** [todo] part\n* [todo] first\n--\n* log\n12:00 x\n"
        );
    }

    #[test]
    fn promotes_a_nested_item() {
        let dir = std::env::temp_dir().join(format!("dgx-next-nested-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("days")).unwrap();
        let note = dir.join("days/2026-12-23.dgx");
        std::fs::write(&note, "wednesday\n* [todo] parent\n** [todo] child\n* [todo] other\n").unwrap();
        let mut planner = Planner::new(&dir, date::day(2026, 12, 23), "12:00");
        planner.move_to_top("days/2026-12-23.dgx", 2).unwrap();
        let text = std::fs::read_to_string(&note).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(text, "wednesday\n* [todo] child\n* [todo] parent\n* [todo] other\n");
    }
}
