//! dgx-core: a plain-text planner, from the command line.
//!
//!   dgx-core [--root DIR] [--today YYYY-MM-DD] [--time HH:MM]
//!            [--wait SECS | --no-wait] sync
//!   dgx-core ... prepare [YYYY-MM-DD]     (today by default)
//!   dgx-core ... log TEXT...
//!   dgx-core ... clear [monthly]          (monthly: at most once a month)
//!   dgx-core ... add DATE TEXT...         TEXT on DATE in calendar.dgx, then sync
//!   dgx-core ... todo TEXT...             "* [todo] TEXT" in today's note
//!   dgx-core ... todo-next TEXT...        "* [todo] TEXT" at the top of today's items,
//!                                         under its leading [done] items
//!   dgx-core ... list                     today's open todos, after a prepare
//!   dgx-core ... done [TEXT...]           tick today's open todo containing TEXT
//!                                         (no TEXT, in a terminal: pick one); a
//!                                         repeating one moves to its next date
//!   dgx-core ... next [TEXT...]           move today's open todo containing TEXT
//!                                         (no TEXT, in a terminal: pick one) to the
//!                                         top of today's items, under done items
//!   dgx-core ... next-repeat LINE         a repeating item's line moved to its next
//!                                         date, then that date (nothing when it has no
//!                                         repeat or no date); changes no file
//!   dgx-core ... tick FILE NUMBER LINE    tick LINE, at NUMBER (from 1) of the planner's
//!                                         FILE, as done does; prints a repeating one's
//!                                         next date
//!   dgx-core ... calendar FROM TO         calendar.dgx's items from FROM to TO
//!                                         (exclusive) as JSON, repeats included
//!   dgx-core ... save URL                 the page's text to saved/
//!   dgx-core ... syncthing                what the wait for Syncthing sees
//!
//! DIR holds planner/ and saved/; it defaults to $DGX_ROOT, else ~/dgx.
//! Before writing, it waits (up to --wait, $DGX_SYNC_WAIT or 90 seconds) for
//! Syncthing to catch up (gate.rs); a log entry goes to the log inbox instead
//! of waiting. Exit status: 0 done, 1 failed, 3 Syncthing hasn't caught up
//! (nothing changed). `list` still lists then: the note as it is, unprepared.

use dgx_core::date;
use dgx_core::gate;
use dgx_core::web;
use dgx_core::planner::{planner_dir, Op, Planner};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

fn usage() -> ExitCode {
    eprintln!(
        "usage: dgx-core [--root DIR] [--today YYYY-MM-DD] [--time HH:MM] [--wait SECS | --no-wait] \
         sync | prepare [DATE] | log TEXT... | clear [monthly] | add DATE TEXT... | todo TEXT... | todo-next TEXT... | list | done [TEXT...] | next [TEXT...] | next-repeat LINE | tick FILE NUMBER LINE | calendar FROM TO | save URL | syncthing"
    );
    ExitCode::from(1)
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut root: Option<PathBuf> = std::env::var_os("DGX_ROOT").map(PathBuf::from);
    let mut today: Option<date::Day> = None;
    let mut time: Option<String> = None;
    let mut no_wait = false;
    let mut wait_secs: u64 = std::env::var("DGX_SYNC_WAIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(gate::TIMEOUT_SECONDS);
    while args.first().is_some_and(|a| a.starts_with("--")) {
        let flag = args.remove(0);
        if flag == "--no-wait" {
            no_wait = true;
            continue;
        }
        if args.is_empty() {
            return usage();
        }
        let value = args.remove(0);
        match flag.as_str() {
            "--root" => root = Some(PathBuf::from(value)),
            "--today" => match date::parse_iso(&value) {
                Some(d) => today = Some(d),
                None => return usage(),
            },
            "--time" => time = Some(value),
            "--wait" => match value.parse() {
                Ok(n) => wait_secs = n,
                Err(_) => return usage(),
            },
            _ => return usage(),
        }
    }
    let Some(command) = args.first().cloned() else { return usage() };
    let root = root.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("dgx"));
    let today = today.unwrap_or_else(date::today_local);
    if command == "syncthing" {
        return syncthing_status(&planner_dir(&root));
    }
    if command == "save" {
        // a page's text to saved/ (web.rs); a new file, or the same page's
        // again: no waiting for Syncthing
        let result = match (args.get(1).map(String::as_str), args.get(2), args.get(3)) {
            (Some("--html"), Some(file), Some(url)) => std::fs::read(file)
                .map_err(|e| format!("{file}: {e}"))
                .and_then(|b| web::save_html(&root, &String::from_utf8_lossy(&b), url, &date::iso(today))),
            (Some(url), None, None) => web::save_link(&root, url, &date::iso(today)),
            _ => return usage(),
        };
        return match result {
            Ok(path) => {
                let shown = path.strip_prefix(&root).unwrap_or(&path);
                println!("Saved: {}", shown.display());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("dgx-core: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if command == "calendar" {
        // read-only: no wait, no lock
        let (Some(from), Some(to)) = (args.get(1).and_then(|s| date::parse_iso(s)), args.get(2).and_then(|s| date::parse_iso(s)))
        else {
            return usage();
        };
        let planner = Planner::new(planner_dir(&root), today, time.unwrap_or_else(date::time_local));
        print!("{}", planner.calendar_json(from, to));
        return ExitCode::SUCCESS;
    }
    if command == "list" {
        return list(&root, today, time, no_wait, wait_secs);
    }
    if command == "done" {
        let planner = Planner::new(planner_dir(&root), today, time.unwrap_or_else(date::time_local));
        return done(planner, no_wait, wait_secs, &args[1..]);
    }
    if command == "next" {
        let planner = Planner::new(planner_dir(&root), today, time.unwrap_or_else(date::time_local));
        return next_item(planner, no_wait, wait_secs, &args[1..]);
    }
    if command == "next-repeat" {
        // changes no file: no wait, no lock
        let [_, line] = &args[..] else { return usage() };
        if let Some((moved, day)) = dgx_core::done::next_line(line, today) {
            println!("{moved}\n{}", date::note_title(day));
        }
        return ExitCode::SUCCESS;
    }
    if command == "tick" {
        let [_, file, number, line] = &args[..] else { return usage() };
        let Some(index) = number.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) else { return usage() };
        let planner = Planner::new(planner_dir(&root), today, time.unwrap_or_else(date::time_local));
        return tick(planner, no_wait, wait_secs, file, index, line);
    }
    let op = match command.as_str() {
        "sync" => Op::Sync,
        "prepare" => match args.get(1) {
            None => Op::Prepare(today),
            Some(s) => match date::parse_iso(s) {
                Some(d) => Op::Prepare(d),
                None => return usage(),
            },
        },
        "log" => Op::Log(args[1..].join(" ")),
        "todo" if args.len() > 1 => Op::Todo(args[1..].join(" ")),
        "todo-next" if args.len() > 1 => Op::TodoNext(args[1..].join(" ")),
        "add" => match args.get(1).and_then(|s| date::parse_iso(s)) {
            Some(d) if args.len() > 2 => Op::Add(d, args[2..].join(" ")),
            _ => return usage(),
        },
        "clear" => match args.get(1).map(String::as_str) {
            None => Op::Clear,
            Some("monthly") => Op::ClearMonthly,
            Some(_) => return usage(),
        },
        _ => return usage(),
    };
    let mut planner = Planner::new(planner_dir(&root), today, time.unwrap_or_else(date::time_local));
    // Syncthing first (gate.rs): nothing is written over old copies
    if !no_wait {
        if let Op::Log(text) = &op {
            // a log entry doesn't wait: it goes to the inbox
            if let gate::Answer::Waiting(why) | gate::Answer::Offline(why) = gate::ask(&planner.dir) {
                return match planner.log_to_inbox(text) {
                    Ok(entry) => {
                        println!("Logged: {entry} (in the inbox: Syncthing hasn't caught up, {why}; it goes in today's note once it has)");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("dgx-core: {e}");
                        ExitCode::FAILURE
                    }
                };
            }
        } else {
            let say = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
            if let gate::Outcome::NotSynced(why) = gate::wait(&planner.dir, Duration::from_secs(wait_secs), say) {
                eprintln!("dgx-core: Syncthing hasn't caught up ({why}): nothing changed (--no-wait to go ahead)");
                return ExitCode::from(3);
            }
        }
    }
    let lock = planner.lock();
    if let Err(e) = &lock {
        eprintln!("dgx-core: {e}");
        return ExitCode::FAILURE;
    }
    match planner.run(&op) {
        Ok(()) => {
            if let Op::Log(text) = &op {
                let first = dgx_core::prepare::wrap_string(&format!("{} {}", planner.time, text.split_whitespace().collect::<Vec<_>>().join(" ")));
                println!("Logged: {}", first[0]);
            }
            if let Op::Todo(text) = &op {
                println!("Added to today's note: {}", dgx_core::lines::tidy(text));
            }
            if let Op::TodoNext(text) = &op {
                println!("Added to the top of today's note: {}", dgx_core::lines::tidy(text));
            }
            if let Op::Add(d, _) = &op {
                println!("Added to the calendar on {}", date::note_title(*d));
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("dgx-core: {e}");
            ExitCode::from(1)
        }
    }
}

/// `dgx-core list`: prepares today's note (after the wait for Syncthing),
/// then prints its open items. When Syncthing hasn't caught up, it lists
/// the note as it is and says so.
fn list(root: &std::path::Path, today: date::Day, time: Option<String>, no_wait: bool, wait_secs: u64) -> ExitCode {
    let mut planner = Planner::new(planner_dir(root), today, time.unwrap_or_else(date::time_local));
    let say = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    let outcome = if no_wait { gate::Outcome::Go } else { gate::wait(&planner.dir, Duration::from_secs(wait_secs), say) };
    match outcome {
        gate::Outcome::Go => {
            if let Err(e) = planner.lock().and_then(|_lock| planner.prepare(today)) {
                eprintln!("dgx-core: {e}");
                return ExitCode::FAILURE;
            }
        }
        gate::Outcome::NotSynced(why) => {
            eprintln!("dgx-core: Syncthing hasn't caught up ({why}): today's note as it is, not filled in");
        }
    }
    for item in planner.open_items(today) {
        println!("{item}");
    }
    ExitCode::SUCCESS
}

/// `dgx-core done [TEXT...]`: prepares today's note (after the wait for
/// Syncthing), then ticks the open todo whose text contains TEXT (any
/// case), or with no TEXT, the one picked from a numbered list. A [wip]'s
/// timer stops (`timer cancel LABEL`).
fn done(mut planner: Planner, no_wait: bool, wait_secs: u64, words: &[String]) -> ExitCode {
    let fail = |message: String| {
        eprintln!("dgx-core: {message}");
        ExitCode::FAILURE
    };
    let terminal = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    if words.is_empty() && !terminal {
        return fail("done needs the todo's text (or a terminal, to pick it)".into());
    }
    if !no_wait {
        if let gate::Outcome::NotSynced(why) = gate::wait(&planner.dir, Duration::from_secs(wait_secs), terminal) {
            eprintln!("dgx-core: Syncthing hasn't caught up ({why}): nothing changed (--no-wait to go ahead)");
            return ExitCode::from(3);
        }
    }
    let today = planner.today;
    if let Err(e) = planner.lock().and_then(|_lock| planner.prepare(today)) {
        return fail(e.to_string());
    }
    let file = format!("days/{}.dgx", date::iso(today));
    let lines = dgx_core::doc::file_lines(&planner.day_file(today));
    let open = dgx_core::list::open_item_lines(&lines);
    let chosen = if words.is_empty() {
        if open.is_empty() {
            println!("Nothing left to do today");
            return ExitCode::SUCCESS;
        }
        for (k, (_, shown)) in open.iter().enumerate() {
            eprintln!("{:>3}  {shown}", k + 1);
        }
        eprint!("Done (number): ");
        let mut answer = String::new();
        let _ = std::io::stdin().read_line(&mut answer);
        match answer.trim().parse::<usize>().ok().and_then(|n| open.get(n.wrapping_sub(1))) {
            Some(&(index, _)) => index,
            None => return fail("nothing done".into()),
        }
    } else {
        let query = words.join(" ").to_lowercase();
        let found: Vec<&(usize, String)> = open.iter().filter(|(_, shown)| shown.to_lowercase().contains(&query)).collect();
        match found[..] {
            [&(index, _)] => index,
            [] => return fail(format!("no open todo today contains {query:?}")),
            _ => {
                let names: Vec<&str> = found.iter().map(|(_, shown)| shown.trim_start()).collect();
                return fail(format!("{} open todos contain {query:?}: {}", found.len(), names.join(", ")));
            }
        }
    };
    // the note may have changed while the list was showing: the same line again
    let lock = planner.lock();
    let now = dgx_core::doc::file_lines(&planner.day_file(today));
    let Some(index) = now.iter().position(|l| *l == lines[chosen]) else {
        return fail("today's note changed meanwhile: nothing done".into());
    };
    let ticked = match lock.and_then(|_lock| planner.done(&file, index)) {
        Ok(t) => t,
        Err(e) => return fail(e.to_string()),
    };
    match ticked.next {
        Some(next) => println!("Done: {} (next: {})", ticked.label, date::note_title(next)),
        None => println!("Done: {}", ticked.label),
    }
    if ticked.was_wip {
        stop_timer(&ticked.label);
    }
    ExitCode::SUCCESS
}

/// `dgx-core next [TEXT...]`: prepares today's note (after the wait for
/// Syncthing), then moves the open todo whose text contains TEXT (any case),
/// or with no TEXT, the one picked from a numbered list, to the top of the
/// note's items, under its leading [done] items.
fn next_item(mut planner: Planner, no_wait: bool, wait_secs: u64, words: &[String]) -> ExitCode {
    let fail = |message: String| {
        eprintln!("dgx-core: {message}");
        ExitCode::FAILURE
    };
    let terminal = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    if words.is_empty() && !terminal {
        return fail("next needs the todo's text (or a terminal, to pick it)".into());
    }
    if !no_wait {
        if let gate::Outcome::NotSynced(why) = gate::wait(&planner.dir, Duration::from_secs(wait_secs), terminal) {
            eprintln!("dgx-core: Syncthing hasn't caught up ({why}): nothing changed (--no-wait to go ahead)");
            return ExitCode::from(3);
        }
    }
    let today = planner.today;
    if let Err(e) = planner.lock().and_then(|_lock| planner.prepare(today)) {
        return fail(e.to_string());
    }
    let file = format!("days/{}.dgx", date::iso(today));
    let lines = dgx_core::doc::file_lines(&planner.day_file(today));
    let open = dgx_core::list::open_item_lines(&lines);
    let chosen = if words.is_empty() {
        if open.is_empty() {
            println!("Nothing left to do today");
            return ExitCode::SUCCESS;
        }
        for (k, (_, shown)) in open.iter().enumerate() {
            eprintln!("{:>3}  {shown}", k + 1);
        }
        eprint!("Next (number): ");
        let mut answer = String::new();
        let _ = std::io::stdin().read_line(&mut answer);
        match answer.trim().parse::<usize>().ok().and_then(|n| open.get(n.wrapping_sub(1))) {
            Some(&(index, _)) => index,
            None => return fail("nothing moved".into()),
        }
    } else {
        let query = words.join(" ").to_lowercase();
        let found: Vec<&(usize, String)> = open.iter().filter(|(_, shown)| shown.to_lowercase().contains(&query)).collect();
        match found[..] {
            [&(index, _)] => index,
            [] => return fail(format!("no open todo today contains {query:?}")),
            _ => {
                let names: Vec<&str> = found.iter().map(|(_, shown)| shown.trim_start()).collect();
                return fail(format!("{} open todos contain {query:?}: {}", found.len(), names.join(", ")));
            }
        }
    };
    // the note may have changed while the list was showing: the same line again
    let lock = planner.lock();
    let now = dgx_core::doc::file_lines(&planner.day_file(today));
    let Some(index) = now.iter().position(|l| *l == lines[chosen]) else {
        return fail("today's note changed meanwhile: nothing moved".into());
    };
    match lock.and_then(|_lock| planner.move_to_top(&file, index)) {
        Ok(label) => {
            println!("Next: {label}");
            ExitCode::SUCCESS
        }
        Err(e) => fail(e.to_string()),
    }
}

/// `dgx-core tick FILE NUMBER LINE`: ticks a line an editor has just saved.
fn tick(mut planner: Planner, no_wait: bool, wait_secs: u64, file: &str, index: usize, line: &str) -> ExitCode {
    if !no_wait {
        if let gate::Outcome::NotSynced(why) = gate::wait(&planner.dir, Duration::from_secs(wait_secs), false) {
            eprintln!("dgx-core: Syncthing hasn't caught up ({why}): nothing changed (--no-wait to go ahead)");
            return ExitCode::from(3);
        }
    }
    match planner.lock().and_then(|_lock| planner.tick(file, index, line)) {
        Ok(ticked) => {
            if let Some(next) = ticked.next {
                println!("{}", date::note_title(next));
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("dgx-core: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Stops the running timer (dgx-core's `timer`, installed next to this
/// binary) when it was started for LABEL.
fn stop_timer(label: &str) {
    let Some(timer) = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("timer"))) else { return };
    let stopped = std::process::Command::new(timer)
        .args(["cancel", label])
        .output()
        .is_ok_and(|o| o.status.success());
    if stopped {
        println!("Timer stopped: {label}");
    }
}

/// `dgx-core syncthing`: what the wait for Syncthing sees.
fn syncthing_status(dir: &std::path::Path) -> ExitCode {
    match gate::config_for(dir) {
        None => println!("no wait: {} isn't in a folder of this machine's Syncthing ({})", dir.display(),
                         gate::config_file().map_or("no config.xml".into(), |p| p.display().to_string())),
        Some(c) => println!("folder {} at {}, hub {}", c.folder, c.url, c.hub.as_deref().unwrap_or("(none: any device)")),
    }
    match gate::ask(dir) {
        gate::Answer::Off => println!("off"),
        gate::Answer::Ready => println!("caught up"),
        gate::Answer::Waiting(why) | gate::Answer::Offline(why) => {
            println!("not caught up: {why}");
            return ExitCode::from(3);
        }
    }
    ExitCode::SUCCESS
}
