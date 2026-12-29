//! A planner file as a vector of lines: the file's text split at newlines
//! (so a final newline is a final empty line).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub struct Doc {
    pub path: PathBuf,
    pub lines: Vec<String>,
    original: String,
}

pub fn split(text: &str) -> Vec<String> {
    text.split('\n').map(str::to_string).collect()
}

/// PATH's lines, empty when it doesn't exist.
pub fn file_lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path).map(|t| split(&t)).unwrap_or_default()
}

impl Doc {
    /// The file at PATH; an empty one when it doesn't exist (saving makes it).
    pub fn open(path: &Path) -> io::Result<Doc> {
        let original = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        Ok(Doc { path: path.to_path_buf(), lines: split(&original), original })
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// Writes the file when its text changed (next to it, then renamed over
    /// it, so it's never half written).
    pub fn save(&self) -> io::Result<()> {
        let text = self.text();
        if text == self.original && self.path.exists() {
            return Ok(());
        }
        write_atomic(&self.path, &text)
    }

    /// Deletes lines START..END and returns them. Taking
    /// through the last line takes the newline before START too.
    pub fn take(&mut self, start: usize, end: usize) -> Vec<String> {
        let end = end.min(self.lines.len());
        if start >= end {
            return Vec::new();
        }
        let taken: Vec<String> = self.lines.drain(start..end).collect();
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        taken
    }

    /// Inserts NEW before line INDEX, or at the end when INDEX is past the
    /// last line, after a newline unless the last line is empty.
    pub fn insert(&mut self, index: usize, new: Vec<String>) {
        if new.is_empty() {
            return;
        }
        if index < self.lines.len() {
            self.lines.splice(index..index, new);
        } else if self.lines.last().is_some_and(|l| l.is_empty()) {
            self.lines.pop();
            self.lines.extend(new);
        } else {
            self.lines.extend(new);
        }
    }

    pub fn replace_line(&mut self, index: usize, line: String) {
        self.lines[index] = line;
    }
}

pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.dgx-core-tmp"));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Doc {
        Doc { path: PathBuf::new(), lines: split(text), original: text.into() }
    }

    #[test]
    fn takes_and_inserts() {
        let mut d = doc("a\nb\nc\n");
        assert_eq!(d.take(1, 2), vec!["b"]);
        assert_eq!(d.text(), "a\nc\n");
        // to the end: the newline before goes too
        let mut d = doc("a\nb");
        d.take(1, 2);
        assert_eq!(d.text(), "a");
        let mut d = doc("a\n");
        d.insert(1, vec!["x".into(), "y".into()]);
        assert_eq!(d.text(), "a\nx\ny\n");
        let mut d = doc("a\n");
        d.insert(5, vec!["x".into()]);
        assert_eq!(d.text(), "a\nx");
        let mut d = doc("a");
        d.insert(5, vec!["x".into()]);
        assert_eq!(d.text(), "a\nx");
    }
}
