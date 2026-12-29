//! The planner operations: what writes planner files.

use crate::date::{self, Day};
use std::fmt;
use std::path::{Path, PathBuf};

/// One planner operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// calendar.dgx <-> the day notes.
    Sync,
    /// Make / fill in a day's note, then sync.
    Prepare(Day),
    /// "HH:MM TEXT" at the top of today's log.
    Log(String),
    /// Past months' calendar items to the archive.
    Clear,
    /// An item on a day in calendar.dgx, then sync.
    Add(Day, String),
    /// "* [todo] TEXT" in today's note.
    Todo(String),
    /// "* [todo] TEXT" at the top of today's note, under done items.
    TodoNext(String),
    /// Clear, the first time in a month
    /// (planner/.cleared-month holds the month it last ran).
    ClearMonthly,
}

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Bad(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Bad(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// A planner folder and the moment the operations run at.
pub struct Planner {
    pub dir: PathBuf,
    pub today: Day,
    pub time: String,
    /// Picking up the log inbox (it prepares notes, which would pick it up).
    pub(crate) picking_up: bool,
}

impl Planner {
    pub fn new(dir: impl Into<PathBuf>, today: Day, time: impl Into<String>) -> Self {
        Planner { dir: dir.into(), today, time: time.into(), picking_up: false }
    }

    pub fn file(&self, relative: &str) -> PathBuf {
        self.dir.join(relative)
    }

    pub fn day_file(&self, day: Day) -> PathBuf {
        self.dir.join("days").join(format!("{}.dgx", date::iso(day)))
    }

    pub fn calendar_file(&self) -> PathBuf {
        self.file("calendar.dgx")
    }

    pub fn sync_state_file(&self) -> PathBuf {
        self.file(".sync.sexp")
    }

    pub fn run(&mut self, op: &Op) -> Result<(), Error> {
        match op {
            Op::Sync => self.sync(),
            Op::Prepare(d) => self.prepare(*d),
            Op::Log(text) => self.log(text),
            Op::Clear => self.clear_past_months().map(|_| ()),
            Op::Add(d, text) => self.add_to_calendar(*d, text).map(|_| ()),
            Op::Todo(text) => self.add_todo(text).map(|_| ()),
            Op::TodoNext(text) => self.add_todo_next(text).map(|_| ()),
            Op::ClearMonthly => self.maybe_clear_past_months().map(|_| ()),
        }
    }

    /// Waits for, then holds, the planner's lock until the file is dropped.
    /// It lives in the local cache (not the synced planner folder), one per
    /// planner: Syncthing has nothing to copy, and the lock is per machine.
    /// Two runs at once (two saves in a row, two editors) take turns this
    /// way, instead of both adding the same new item.
    pub fn lock(&self) -> Result<std::fs::File, Error> {
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
            .unwrap_or_else(std::env::temp_dir)
            .join("dgx-core");
        std::fs::create_dir_all(&cache)?;
        let dir = std::fs::canonicalize(&self.dir).unwrap_or_else(|_| self.dir.clone());
        // FNV-1a of the planner's path: one lock file per planner
        let hash = dir
            .to_string_lossy()
            .bytes()
            .fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(cache.join(format!("{hash:016x}.lock")))?;
        file.lock()?;
        Ok(file)
    }
}

/// The planner folder of ROOT.
pub fn planner_dir(root: &Path) -> PathBuf {
    root.join("planner")
}
