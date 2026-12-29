//! timer: a countdown from the shell.
//!
//!   timer [MINUTES] [LABEL...]   start one (5 minutes by default; 2.5 works),
//!                                 replacing the running one; the shell
//!                                 gets its prompt back at once
//!   timer status                  time left
//!   timer cancel [LABEL]          stop it (with LABEL: only when it was
//!                                 started for LABEL, as `dgx-core done`
//!                                 does when it ticks a [wip])
//!
//! It runs on in the background (its own process group: Ctrl-C or closing
//! the terminal doesn't stop it). When it ends it prints a line in the
//! terminal it was started from, when that's still open, and plays the sound
//! file in $DGX_BELL (afplay on macOS; the first of paplay, pw-play, aplay on
//! Linux), or without one rings the terminal's bell.
//! The running timer is in ~/.cache/dgx-core/timer ("pid end label").

use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_MINUTES: f64 = 5.0;
const LINUX_PLAYERS: [&str; 3] = ["paplay", "pw-play", "aplay"];

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn state_file() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache"))
        .join("dgx-core")
        .join("timer")
}

struct Running {
    pid: i32,
    end: u64,
    label: String,
}

fn read_running() -> Option<Running> {
    let text = std::fs::read_to_string(state_file()).ok()?;
    let mut parts = text.trim_end_matches('\n').splitn(3, ' ');
    let r = Running {
        pid: parts.next()?.parse().ok()?,
        end: parts.next()?.parse().ok()?,
        label: parts.next().unwrap_or("").to_string(),
    };
    // still running, and still a timer (the pid wasn't reused)
    let alive = Command::new("ps")
        .args(["-p", &r.pid.to_string(), "-o", "command="])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("--run"))
        .unwrap_or(false);
    alive.then_some(r)
}

extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

fn stop(r: &Running) {
    // SAFETY: sends SIGTERM to the timer's own process
    unsafe { kill(r.pid, 15) };
    let _ = std::fs::remove_file(state_file());
}

/// MINUTES: digits, maybe with a fraction.
fn parse_minutes(s: &str) -> Option<f64> {
    let (whole, frac) = s.split_once('.').unwrap_or((s, "0"));
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    (digits(whole) && digits(frac)).then(|| s.parse().ok()).flatten()
}

/// SECONDS as people say it: 25 minutes, 1 hour 30 minutes.
fn duration_text(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let unit = |n: u64, what: &str| (n > 0).then(|| format!("{n} {what}{}", if n == 1 { "" } else { "s" }));
    [unit(h, "hour"), unit(m, "minute"), unit(s, "second")].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// The local time SECONDS from now, HH:MM (std has no time zones: `date`).
fn local_clock_in(seconds: u64) -> String {
    let out = Command::new("date").arg("+%H %M %S").output().ok();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let n: Vec<u64> = text.split_whitespace().filter_map(|w| w.parse().ok()).collect();
    if n.len() != 3 {
        return "?".into();
    }
    let t = (n[0] * 3600 + n[1] * 60 + n[2] + seconds) % 86400;
    format!("{:02}:{:02}", t / 3600, t / 60 % 60)
}

fn bell() -> Option<PathBuf> {
    std::env::var_os("DGX_BELL").map(PathBuf::from).filter(|p| p.is_file())
}

fn installed(program: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {program}")])
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// A line in the terminal, and a sound: $DGX_BELL, else the terminal's bell.
fn ring(label: &str) {
    let sound = bell();
    let text = if label.is_empty() { "Time's up".to_string() } else { format!("Time's up: {label}") };
    let _ = writeln!(std::io::stderr(), "\n⏲ {text}{}", if sound.is_some() { "" } else { "\x07" });
    let Some(sound) = sound else { return };
    let player = if cfg!(target_os = "macos") { Some("afplay") } else { LINUX_PLAYERS.into_iter().find(|p| installed(p)) };
    if let Some(player) = player {
        let _ = Command::new(player).arg(sound).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// The timer itself, in the background: waits until END (by the wall clock,
/// so time asleep counts), then rings.
fn run(end: u64, label: &str) -> ExitCode {
    loop {
        let t = now();
        if t >= end {
            break;
        }
        std::thread::sleep(Duration::from_secs((end - t).min(1)));
    }
    // replaced meanwhile (and not stopped): don't ring
    if read_running().is_some_and(|r| r.pid != std::process::id() as i32) {
        return ExitCode::SUCCESS;
    }
    let _ = std::fs::remove_file(state_file());
    ring(label);
    ExitCode::SUCCESS
}

fn usage() -> ExitCode {
    eprintln!("usage: timer [MINUTES] [LABEL...]   (5 minutes by default; 2.5 works)\n       timer status | cancel [LABEL]");
    ExitCode::from(1)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--run") => {
            let end = args.get(1).and_then(|e| e.parse().ok()).unwrap_or(0);
            return run(end, &args[2..].join(" "));
        }
        Some("-h" | "--help" | "help") => return usage(),
        Some("status" | "s") => {
            return match read_running() {
                Some(r) => {
                    let left = r.end.saturating_sub(now());
                    let label = if r.label.is_empty() { String::new() } else { format!(": {}", r.label) };
                    println!("⏲ {} left, until {}{label}", clock(left), local_clock_in(left));
                    ExitCode::SUCCESS
                }
                None => {
                    println!("No timer running");
                    ExitCode::from(1)
                }
            };
        }
        Some("cancel" | "stop") => {
            // with a label, only the timer started for it
            let only = (args.len() > 1).then(|| args[1..].join(" "));
            return match read_running() {
                Some(r) if only.as_ref().is_none_or(|l| *l == r.label) => {
                    stop(&r);
                    println!("Timer cancelled");
                    ExitCode::SUCCESS
                }
                Some(_) => {
                    println!("The running timer is for something else");
                    ExitCode::from(1)
                }
                None => {
                    println!("No timer running");
                    ExitCode::from(1)
                }
            };
        }
        _ => {}
    }
    let (minutes, label) = match args.first() {
        None => (DEFAULT_MINUTES, String::new()),
        Some(first) => match parse_minutes(first) {
            Some(m) => (m, args[1..].join(" ")),
            None => {
                eprintln!("timer: {first:?} isn't a number of minutes");
                return usage();
            }
        },
    };
    let seconds = (minutes * 60.0).round() as u64;
    if seconds == 0 {
        eprintln!("timer: not a number of minutes");
        return usage();
    }
    // starting a timer replaces the running one
    let replaced = read_running();
    if let Some(r) = &replaced {
        stop(r);
    }
    let end = now() + seconds;
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("timer"));
    let mut cmd = Command::new(exe);
    cmd.arg("--run").arg(end.to_string());
    if !label.is_empty() {
        cmd.arg(&label);
    }
    // its own process group: the shell's Ctrl-C and hangup don't reach it;
    // stderr stays the terminal, for the "Time's up" line
    let child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).process_group(0).spawn();
    let child = match child {
        Ok(c) => c,
        Err(e) => {
            eprintln!("timer: couldn't start: {e}");
            return ExitCode::FAILURE;
        }
    };
    let state = state_file();
    if let Some(dir) = state.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&state, format!("{} {end} {label}\n", child.id()));
    let for_label = if label.is_empty() { String::new() } else { format!(" for {label}") };
    let was = replaced.map_or(String::new(), |r| {
        format!(" (replacing the one with {} left)", clock(r.end.saturating_sub(now())))
    });
    println!("⏲ {}{for_label}, until {}{was}", duration_text(seconds), local_clock_in(seconds));
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes() {
        assert_eq!(parse_minutes("25"), Some(25.0));
        assert_eq!(parse_minutes("2.5"), Some(2.5));
        assert_eq!(parse_minutes("2."), None);
        assert_eq!(parse_minutes("-1"), None);
        assert_eq!(parse_minutes("abc"), None);
    }

    #[test]
    fn texts() {
        assert_eq!(duration_text(150), "2 minutes 30 seconds");
        assert_eq!(duration_text(5400), "1 hour 30 minutes");
        assert_eq!(clock(299), "4:59");
        assert_eq!(clock(3700), "1:01:40");
    }
}
