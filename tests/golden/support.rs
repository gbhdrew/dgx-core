//! Golden cases: planner folders before and after some operations
//! (cases/NAME/{input,expected,case.txt}). dgx-core runs the operations in
//! case.txt on a copy of the input and must end up with the expected files.
//!
//! Compared byte for byte, except:
//! - sync ids made during the case are random, so ids that aren't in the
//!   input are renamed new1, new2, ... in the order they first appear
//!   (files by path, then lines), on both sides
//! - .sync.sexp is compared as data: the order of its records, and of each
//!   record's fields, doesn't matter

use dgx_core::date::{self, Day};
use dgx_core::lines;
use dgx_core::planner::{Error, Planner};
use dgx_core::sexp::{self, Sexp};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub enum Outcome {
    Pass,
    /// What differs, for a person to read.
    Fail(String),
    Error(String),
}

/// tests/golden/cases.
pub fn cases_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/cases")
}

/// A step of a case: a line of its case.txt, an operation's name, then its
/// arguments as strings ("...", with \" and \\).
pub enum Step {
    /// Pins today.
    Today(Day),
    /// Pins the clock for log entries ("HH:MM").
    Time(String),
    Sync,
    Prepare(Day),
    Log(String),
    Clear,
    /// Ticks the one line of a planner file containing a text.
    Done(String, String),
}

pub fn parse_op_line(line: &str) -> Result<Step, Error> {
    let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
    let args = strings(rest)?;
    let arg = |k: usize| args.get(k).cloned().ok_or_else(|| Error::Bad(format!("{name}: missing argument")));
    let day = |s: String| date::parse_iso(&s).ok_or_else(|| Error::Bad(format!("bad date {s:?}")));
    Ok(match name {
        "today" => Step::Today(day(arg(0)?)?),
        "time" => Step::Time(arg(0)?),
        "sync" => Step::Sync,
        "prepare" => Step::Prepare(day(arg(0)?)?),
        "log" => Step::Log(arg(0)?),
        "clear" => Step::Clear,
        "done" => Step::Done(arg(0)?, arg(1)?),
        _ => return Err(Error::Bad(format!("unknown operation {name:?}"))),
    })
}

fn strings(s: &str) -> Result<Vec<String>, Error> {
    let mut out = Vec::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if c != '"' {
            return Err(Error::Bad(format!("expected a string, found {c:?}")));
        }
        let mut v = String::new();
        loop {
            match chars.next() {
                None => return Err(Error::Bad("unclosed string".into())),
                Some('"') => break,
                Some('\\') => v.extend(chars.next()),
                Some(c) => v.push(c),
            }
        }
        out.push(v);
    }
    Ok(out)
}

fn run(planner: &mut Planner, step: Step) -> Result<(), Error> {
    match step {
        Step::Today(d) => planner.today = d,
        Step::Time(t) => planner.time = t,
        Step::Sync => planner.sync()?,
        Step::Prepare(d) => planner.prepare(d)?,
        Step::Log(text) => planner.log(&text)?,
        Step::Clear => {
            planner.clear_past_months()?;
        }
        Step::Done(file, text) => {
            let lines = dgx_core::doc::file_lines(&planner.file(&file));
            let found: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].contains(&text)).collect();
            let [index] = found[..] else {
                return Err(Error::Bad(format!("{file}: {} lines contain {text:?}", found.len())));
            };
            planner.done(&file, index)?;
        }
    }
    Ok(())
}

pub fn case_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.path().join("case.txt").exists())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

pub fn run_case(dir: &Path, name: &str) -> Outcome {
    try_case(&dir.join(name), name).unwrap_or_else(|e| Outcome::Error(e.to_string()))
}

fn try_case(case: &Path, name: &str) -> Result<Outcome, Error> {
    let work = std::env::temp_dir().join(format!("dgx-golden-{}-{}", std::process::id(), name));
    let _ = fs::remove_dir_all(&work);
    copy_dir(&case.join("input"), &work)?;
    let result = (|| {
        let mut planner = Planner::new(&work, 0, "12:00");
        for line in fs::read_to_string(case.join("case.txt"))?.lines() {
            if !line.trim().is_empty() {
                run(&mut planner, parse_op_line(line)?)?;
            }
        }
        compare(&case.join("input"), &case.join("expected"), &work)
    })();
    let _ = fs::remove_dir_all(&work);
    result
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Relative paths of the files under DIR, sorted.
fn files(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        if let Ok(rd) = fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(base, &p, out);
                } else if let Ok(rel) = p.strip_prefix(base) {
                    out.push(rel.to_string_lossy().into_owned());
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn is_state_file(path: &str) -> bool {
    path.ends_with(".sexp")
}

fn read(dir: &Path, rel: &str) -> String {
    fs::read_to_string(dir.join(rel)).unwrap_or_default()
}

fn state_ids(text: &str) -> Vec<String> {
    sexp::parse(text)
        .ok()
        .and_then(|v| v.as_list().map(|records| {
            records
                .iter()
                .filter_map(|r| r.as_list()?.first()?.as_str().map(str::to_string))
                .collect()
        }))
        .unwrap_or_default()
}

fn ids_in(dir: &Path) -> HashSet<String> {
    let mut ids = HashSet::new();
    for rel in files(dir) {
        let text = read(dir, &rel);
        if is_state_file(&rel) {
            ids.extend(state_ids(&text));
        } else {
            ids.extend(text.lines().filter_map(lines::line_id).map(str::to_string));
        }
    }
    ids
}

/// DIR's files, with the ids not in KNOWN renamed (see the module doc).
fn normalized(dir: &Path, known: &HashSet<String>) -> BTreeMap<String, String> {
    let mut renames: HashMap<String, String> = HashMap::new();
    let rename = |id: &str, renames: &mut HashMap<String, String>| -> String {
        if known.contains(id) {
            return id.to_string();
        }
        let n = renames.len() + 1;
        renames.entry(id.to_string()).or_insert_with(|| format!("new{n}")).clone()
    };
    let all = files(dir);
    let mut out = BTreeMap::new();
    // .dgx files first, then the state file, so the names follow the notes
    for rel in all.iter().filter(|r| !is_state_file(r)) {
        let text = read(dir, rel);
        let mut fixed = String::with_capacity(text.len());
        for (k, line) in text.split('\n').enumerate() {
            if k > 0 {
                fixed.push('\n');
            }
            match lines::line_id(line) {
                Some(id) if !known.contains(id) => {
                    let new = rename(id, &mut renames);
                    let at = line.rfind(&format!("~{id}")).unwrap();
                    fixed.push_str(&line[..at + 1]);
                    fixed.push_str(&new);
                    fixed.push_str(&line[at + 5..]);
                }
                _ => fixed.push_str(line),
            }
        }
        out.insert(rel.clone(), fixed);
    }
    for rel in all.iter().filter(|r| is_state_file(r)) {
        let text = read(dir, rel);
        out.insert(rel.clone(), canonical_state(&text, |id| rename(id, &mut renames)));
    }
    out
}

/// .sync.sexp as sorted lines: one record per line, its fields sorted.
fn canonical_state(text: &str, mut rename: impl FnMut(&str) -> String) -> String {
    let Ok(v) = sexp::parse(text) else {
        return format!("(unreadable) {text}");
    };
    let mut records: Vec<String> = v
        .as_list()
        .unwrap_or(&[])
        .iter()
        .map(|r| {
            let items = r.as_list().unwrap_or(&[]);
            let id = items.first().and_then(Sexp::as_str).map(&mut rename).unwrap_or_default();
            let mut fields: Vec<String> = items[1.min(items.len())..]
                .chunks(2)
                .map(|kv| kv.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" "))
                .collect();
            fields.sort();
            format!("{id:?} {}", fields.join(" "))
        })
        .collect();
    records.sort();
    records.join("\n")
}

pub fn compare(input: &Path, expected: &Path, actual: &Path) -> Result<Outcome, Error> {
    let known = ids_in(input);
    let want = normalized(expected, &known);
    let got = normalized(actual, &known);
    let mut problems = Vec::new();
    for (rel, w) in &want {
        match got.get(rel) {
            None => problems.push(format!("missing {rel}")),
            Some(g) if g != w => problems.push(format!("{rel} differs:\n{}", first_difference(w, g))),
            _ => {}
        }
    }
    for rel in got.keys().filter(|r| !want.contains_key(*r)) {
        problems.push(format!("unexpected {rel}"));
    }
    Ok(if problems.is_empty() { Outcome::Pass } else { Outcome::Fail(problems.join("\n")) })
}

fn first_difference(want: &str, got: &str) -> String {
    let w: Vec<&str> = want.split('\n').collect();
    let g: Vec<&str> = got.split('\n').collect();
    let at = w.iter().zip(&g).position(|(a, b)| a != b).unwrap_or(w.len().min(g.len()));
    let show = |v: &[&str]| v.iter().skip(at).take(3).map(|l| format!("    {l:?}")).collect::<Vec<_>>().join("\n");
    format!("  line {}: expected\n{}\n  got\n{}", at + 1, show(&w), show(&g))
}
