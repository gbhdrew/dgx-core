//! Waiting for Syncthing before writing planner files.
//!
//! A planner can be kept on several machines with Syncthing. One that has been
//! asleep or off has old copies of the notes until Syncthing brings them up to
//! date; writing in that moment leaves a .sync-conflict copy, and carry-over
//! or the sync could work from old notes. So before it writes, dgx-core asks
//! the local Syncthing (its REST API, with the key from this machine's
//! config.xml) whether the planner's folder has caught up:
//! - the hub, an always-on machine named in $DGX_SYNC_HUB (or, without one,
//!   any device), has been connected for SETTLE_SECONDS: Syncthing exchanges
//!   file lists on connecting. Counted from when the connection started, or
//!   from when dgx-core first noticed the machine had slept, if that's later
//!   (a connection from before the sleep can look connected for a while). On
//!   the hub itself there's nothing to wait for
//! - the folder has been idle for IDLE_SECONDS, with nothing to fetch
//!   (leaving out items Syncthing failed to sync, which would hold it back
//!   for good)
//!
//! The connection's start and the folder's last state change answer this from
//! one look, so a run that's up to date doesn't wait. No Syncthing config, or
//! a planner outside its folders: nothing to wait for.

use crate::date;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The hub's Syncthing device name ($DGX_SYNC_HUB), when there is one.
fn hub_name() -> Option<String> {
    std::env::var("DGX_SYNC_HUB").ok().filter(|h| !h.is_empty())
}

pub const SETTLE_SECONDS: f64 = 10.0;
pub const IDLE_SECONDS: f64 = 2.0;
/// How long a command waits before giving up ($DGX_SYNC_WAIT).
pub const TIMEOUT_SECONDS: u64 = 90;
/// After giving up, runs in the next half hour don't wait again (offline,
/// on a trip): they look once and go on or give up.
pub const OFFLINE_SECONDS: f64 = 1800.0;

/// The local Syncthing, for the folder holding the planner.
#[derive(Debug, Clone)]
pub struct Config {
    pub url: String,
    pub key: String,
    pub folder: String,
    /// The hub's device id; None without a hub, or when no device has its name.
    pub hub: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// Nothing to wait for.
    Off,
    Ready,
    /// Not caught up, and why: Syncthing is busy, or the hub only just
    /// connected.
    Waiting(String),
    /// Can't catch up for now, and why: the hub isn't connected, or
    /// Syncthing isn't answering.
    Offline(String),
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".cache")).join("dgx-core")
}

// --- config.xml

/// The value of attribute NAME in TAG (`<folder id="..." ...>`), unescaped.
fn attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!(" {name}=\"");
    let at = tag.find(&needle).or_else(|| tag.find(&format!("\t{name}=\"")).or_else(|| tag.find(&format!("\n{name}=\""))))?;
    let rest = &tag[at + needle.len()..];
    Some(unescape(&rest[..rest.find('"')?]))
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// Each `<NAME ...>` start tag in XML.
fn tags<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name}");
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = xml[from..].find(&open) {
        let start = from + i;
        let after = xml[start + open.len()..].chars().next();
        if after.is_some_and(char::is_whitespace) {
            if let Some(end) = xml[start..].find('>') {
                out.push(&xml[start..start + end + 1]);
            }
        }
        from = start + open.len();
    }
    out
}

fn element(xml: &str, name: &str) -> Option<String> {
    let start = xml.find(&format!("<{name}>"))? + name.len() + 2;
    let end = xml[start..].find(&format!("</{name}>"))? + start;
    Some(unescape(xml[start..end].trim()))
}

/// This machine's Syncthing config.xml, if any ($DGX_SYNCTHING_CONFIG first).
pub fn config_file() -> Option<PathBuf> {
    let h = home();
    std::env::var_os("DGX_SYNCTHING_CONFIG")
        .map(PathBuf::from)
        .into_iter()
        .chain([
            h.join("Library/Application Support/Syncthing/config.xml"),
            h.join(".local/state/syncthing/config.xml"),
            h.join(".config/syncthing/config.xml"),
        ])
        .find(|p| p.is_file())
}

fn expand(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None if path == "~" => home(),
        None => PathBuf::from(path),
    }
}

/// The local Syncthing and the folder holding DIR (the deepest one), from
/// config.xml's text; None when DIR isn't in a folder, or there's no API key.
pub fn parse_config(xml: &str, dir: &Path, hub_name: Option<&str>) -> Option<Config> {
    let gui_start = xml.find("<gui")?;
    let gui_end = xml[gui_start..].find("</gui>")? + gui_start;
    let gui = &xml[gui_start..gui_end];
    let tls = tags(gui, "gui").first().and_then(|t| attr(t, "tls")).as_deref() == Some("true");
    let address = element(gui, "address")?;
    let key = element(gui, "apikey")?;
    let dir = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let folder = tags(xml, "folder")
        .into_iter()
        .filter_map(|t| {
            let id = attr(t, "id").filter(|i| !i.is_empty())?;
            let path = expand(&attr(t, "path")?);
            let path = fs::canonicalize(&path).unwrap_or(path);
            dir.starts_with(&path).then(|| (path.components().count(), id))
        })
        .max_by_key(|(depth, _)| *depth)?
        .1;
    let hub = tags(xml, "device")
        .into_iter()
        .find(|t| hub_name.is_some() && attr(t, "name").as_deref() == hub_name)
        .and_then(|t| attr(t, "id"));
    let scheme = if tls { "https" } else { "http" };
    let address = address.strip_prefix("0.0.0.0:").map_or(address.clone(), |port| format!("127.0.0.1:{port}"));
    Some(Config { url: format!("{scheme}://{address}"), key, folder, hub })
}

pub fn config_for(dir: &Path) -> Option<Config> {
    let xml = fs::read_to_string(config_file()?).ok()?;
    parse_config(&xml, dir, hub_name().as_deref())
}

// --- JSON (just enough for Syncthing's answers)

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn num(&self) -> f64 {
        match self {
            Json::Num(n) => *n,
            _ => 0.0,
        }
    }
    fn str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
}

pub fn parse_json(text: &str) -> Option<Json> {
    let mut p = JsonParser { b: text.as_bytes(), i: 0 };
    let v = p.value()?;
    p.ws();
    (p.i == p.b.len()).then_some(v)
}

struct JsonParser<'a> {
    b: &'a [u8],
    i: usize,
}

impl JsonParser<'_> {
    fn ws(&mut self) {
        while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn eat(&mut self, s: &str) -> bool {
        if self.b[self.i..].starts_with(s.as_bytes()) {
            self.i += s.len();
            true
        } else {
            false
        }
    }
    fn value(&mut self) -> Option<Json> {
        self.ws();
        match *self.b.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut fields = Vec::new();
                self.ws();
                if self.eat("}") {
                    return Some(Json::Obj(fields));
                }
                loop {
                    self.ws();
                    let Json::Str(k) = self.string()? else { return None };
                    self.ws();
                    if !self.eat(":") {
                        return None;
                    }
                    fields.push((k, self.value()?));
                    self.ws();
                    if self.eat("}") {
                        return Some(Json::Obj(fields));
                    }
                    if !self.eat(",") {
                        return None;
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.eat("]") {
                    return Some(Json::Arr(items));
                }
                loop {
                    items.push(self.value()?);
                    self.ws();
                    if self.eat("]") {
                        return Some(Json::Arr(items));
                    }
                    if !self.eat(",") {
                        return None;
                    }
                }
            }
            b'"' => self.string(),
            b't' => self.eat("true").then_some(Json::Bool(true)),
            b'f' => self.eat("false").then_some(Json::Bool(false)),
            b'n' => self.eat("null").then_some(Json::Null),
            _ => {
                let start = self.i;
                while self.i < self.b.len() && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                    self.i += 1;
                }
                std::str::from_utf8(&self.b[start..self.i]).ok()?.parse().ok().map(Json::Num)
            }
        }
    }
    fn string(&mut self) -> Option<Json> {
        if !self.eat("\"") {
            return None;
        }
        let mut out = Vec::new();
        loop {
            let c = *self.b.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok().map(Json::Str),
                b'\\' => {
                    let e = *self.b.get(self.i)?;
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'u' => {
                            let hex = std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?;
                            self.i += 4;
                            let c = char::from_u32(u32::from_str_radix(hex, 16).ok()?).unwrap_or('\u{fffd}');
                            out.extend(c.to_string().as_bytes());
                        }
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
    }
}

/// Seconds since 1970 for an RFC 3339 time ("2026-12-19T13:13:12-05:00",
/// fractions and Z allowed).
pub fn parse_time(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[10] != b'T' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let d = date::valid_day(n(0..4)?, n(5..7)?, n(8..10)?)?;
    let days_1970 = d - date::day(1970, 1, 1);
    let mut secs = (days_1970 * 86400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?) as f64;
    let mut i = 19;
    if b[i] == b'.' {
        let start = i;
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        secs += s[start..i].parse::<f64>().unwrap_or(0.0);
    }
    match b.get(i)? {
        b'Z' | b'z' => Some(secs),
        sign @ (b'+' | b'-') => {
            let off = (n(i + 1..i + 3)? * 3600 + n(i + 4..i + 6)? * 60) as f64;
            Some(if *sign == b'+' { secs - off } else { secs + off })
        }
        _ => None,
    }
}

// --- sleep

#[cfg(target_os = "linux")]
fn suspended_seconds() -> Option<f64> {
    #[repr(C)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }
    extern "C" {
        fn clock_gettime(clock: i32, ts: *mut Timespec) -> i32;
    }
    let read = |clock| {
        let mut ts = Timespec { sec: 0, nsec: 0 };
        // SAFETY: clock_gettime writes one timespec
        (unsafe { clock_gettime(clock, &mut ts) } == 0).then(|| ts.sec as f64 + ts.nsec as f64 / 1e9)
    };
    // CLOCK_BOOTTIME (7) counts time asleep, CLOCK_MONOTONIC (1) doesn't
    Some(read(7)? - read(1)?)
}

/// When the machine last woke, as far as can be told: macOS knows
/// (kern.waketime); on Linux, the time asleep since boot (BOOTTIME -
/// MONOTONIC) is remembered between runs, and the first run that finds it
/// grown counts as the wake (a little late, so waiting a little long).
#[cfg(target_os = "macos")]
fn last_wake(_state: &mut GateState) -> Option<f64> {
    let out = Command::new("sysctl").args(["-n", "kern.waketime"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let at = text.find("sec = ")? + 6;
    let digits: String = text[at..].chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

#[cfg(target_os = "linux")]
fn last_wake(state: &mut GateState) -> Option<f64> {
    let asleep = suspended_seconds()?;
    if state.asleep.is_none_or(|before| asleep > before + 1.0) {
        // first run, or slept since the last one
        if state.asleep.is_some() {
            state.woke = Some(now());
        }
        state.asleep = Some(asleep);
    }
    state.woke
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn last_wake(_state: &mut GateState) -> Option<f64> {
    None
}

/// What runs remember (~/.cache/dgx-core/HASH.gate): the time asleep seen
/// last, when a wake was noticed, when a run gave up waiting.
#[derive(Debug, Default)]
struct GateState {
    asleep: Option<f64>,
    woke: Option<f64>,
    gave_up: Option<f64>,
}

impl GateState {
    fn path(folder: &str) -> PathBuf {
        let hash = folder.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
        cache_dir().join(format!("{hash:016x}.gate"))
    }
    fn load(folder: &str) -> GateState {
        let mut s = GateState::default();
        for line in fs::read_to_string(Self::path(folder)).unwrap_or_default().lines() {
            let Some((k, v)) = line.split_once(' ') else { continue };
            let v = v.parse().ok();
            match k {
                "asleep" => s.asleep = v,
                "woke" => s.woke = v,
                "gave-up" => s.gave_up = v,
                _ => {}
            }
        }
        s
    }
    fn save(&self, folder: &str) {
        let mut text = String::new();
        for (k, v) in [("asleep", self.asleep), ("woke", self.woke), ("gave-up", self.gave_up)] {
            if let Some(v) = v {
                text.push_str(&format!("{k} {v}\n"));
            }
        }
        let _ = fs::create_dir_all(cache_dir());
        let _ = crate::doc::write_atomic(&Self::path(folder), &text);
    }
}

// --- asking

fn get(config: &Config, path: &str) -> Result<Json, String> {
    let mut child = Command::new("curl")
        .args(["-sS", "-m", "2", "-k", "-H", "@-"])
        .arg(format!("{}{path}", config.url))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't run curl: {e}"))?;
    // the key goes on stdin, not the command line (where ps shows it)
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "X-API-Key: {}", config.key);
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Syncthing isn't answering ({})", err.trim().trim_start_matches("curl: ")));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_json(&text).ok_or_else(|| format!("Syncthing's answer isn't JSON: {}", text.chars().take(80).collect::<String>()))
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Whether the folder has caught up, from Syncthing's answers.
pub fn judge(connections: &Json, status: &Json, hub: Option<&str>, hub_name: &str, woke: Option<f64>, now: f64) -> Answer {
    let conns: Vec<(&str, &Json)> = match connections.get("connections") {
        Some(Json::Obj(c)) => c.iter().map(|(k, v)| (k.as_str(), v)).collect(),
        _ => Vec::new(),
    };
    let up = |c: &Json| c.get("connected") == Some(&Json::Bool(true));
    let started = |c: &Json| c.get("startedAt").and_then(Json::str).and_then(parse_time).unwrap_or(now);
    // since when the hub (or, with no hub to ask for, any device) is connected
    let since: Option<f64> = match hub.map(|h| conns.iter().find(|(id, _)| *id == h)) {
        Some(Some((_, c))) => up(c).then(|| started(c)),
        // a hub that isn't among the connections is this machine (Syncthing
        // lists every other device it knows): the others catch up with it,
        // it has nothing to wait for.
        Some(None) => return Answer::Ready,
        None => conns.iter().filter(|(_, c)| up(c)).map(|(_, c)| started(c)).reduce(f64::min),
    };
    let Some(since) = since else {
        return Answer::Offline(match hub {
            Some(_) => format!("{hub_name} isn't connected"),
            None => "no device is connected".into(),
        });
    };
    let since = woke.map_or(since, |w| since.max(w));
    if now - since < SETTLE_SECONDS {
        return Answer::Waiting(format!("connected {}s ago", (now - since).max(0.0) as i64));
    }
    let state = status.get("state").and_then(Json::str).unwrap_or("?");
    let need = status.get("needFiles").map_or(0.0, Json::num) + status.get("needDeletes").map_or(0.0, Json::num)
        - status.get("pullErrors").map_or(0.0, Json::num);
    if need > 0.0 {
        return Answer::Waiting(format!("{} to fetch", need as i64));
    }
    if state != "idle" {
        return Answer::Waiting(format!("the folder is {state}"));
    }
    let idle_since = status.get("stateChanged").and_then(Json::str).and_then(parse_time).unwrap_or(0.0);
    if now - idle_since < IDLE_SECONDS {
        return Answer::Waiting("the folder just went idle".into());
    }
    Answer::Ready
}

/// One look: has the folder holding DIR caught up?
pub fn ask(dir: &Path) -> Answer {
    let Some(config) = config_for(dir) else { return Answer::Off };
    let mut state = GateState::load(&config.folder);
    let woke = last_wake(&mut state);
    state.save(&config.folder);
    let hub_name = hub_name().unwrap_or_default();
    let answer = (|| {
        let connections = get(&config, "/rest/system/connections")?;
        let status = get(&config, &format!("/rest/db/status?folder={}", encode(&config.folder)))?;
        Ok::<_, String>(judge(&connections, &status, config.hub.as_deref(), &hub_name, woke, now()))
    })();
    answer.unwrap_or_else(Answer::Offline)
}

pub enum Outcome {
    /// Caught up, nothing to wait for, or the person said go ahead.
    Go,
    /// Gave up (or was told to stop): why.
    NotSynced(String),
}

/// Waits until the folder holding DIR has caught up, at most TIMEOUT. With
/// SAY, tells the person (on stderr) and lets them answer: Enter goes ahead
/// anyway, "s" stops. While offline (the hub not connected) after a run
/// gave up in the last OFFLINE_SECONDS, this one doesn't wait: it looks once.
pub fn wait(dir: &Path, timeout: Duration, say: bool) -> Outcome {
    let first = ask(dir);
    let folder = config_for(dir).map(|c| c.folder).unwrap_or_default();
    let mut state = GateState::load(&folder);
    let reason = match first {
        Answer::Off | Answer::Ready => {
            forget_giving_up(dir);
            return Outcome::Go;
        }
        Answer::Offline(why) if state.gave_up.is_some_and(|t| now() - t < OFFLINE_SECONDS) => {
            return Outcome::NotSynced(why);
        }
        Answer::Waiting(why) | Answer::Offline(why) => why,
    };
    // --wait 0: just the look (and it isn't giving up on a wait)
    if timeout.is_zero() {
        return Outcome::NotSynced(reason);
    }
    let reply = say.then(|| {
        eprintln!("Waiting for Syncthing to catch up ({reason}). Enter: go ahead anyway, s Enter: stop");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            if std::io::stdin().read_line(&mut line).is_ok_and(|n| n > 0) {
                let _ = tx.send(line.trim().to_lowercase());
            }
        });
        rx
    });
    let start = std::time::Instant::now();
    let mut reason = reason;
    loop {
        if let Some(rx) = &reply {
            if let Ok(line) = rx.recv_timeout(Duration::from_secs(2)) {
                return if line.starts_with('s') { Outcome::NotSynced(reason) } else { Outcome::Go };
            }
        } else {
            std::thread::sleep(Duration::from_secs(2));
        }
        match ask(dir) {
            Answer::Off | Answer::Ready => {
                forget_giving_up(dir);
                if say {
                    eprintln!("Synced: up to date");
                }
                return Outcome::Go;
            }
            Answer::Waiting(why) | Answer::Offline(why) => reason = why,
        }
        if start.elapsed() >= timeout {
            state.gave_up = Some(now());
            state.save(&folder);
            return Outcome::NotSynced(reason);
        }
    }
}

fn forget_giving_up(dir: &Path) {
    if let Some(c) = config_for(dir) {
        let mut state = GateState::load(&c.folder);
        if state.gave_up.take().is_some() {
            state.save(&c.folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(parse_time("1970-01-01T00:00:10-05:00"), Some(18010.0));
        assert_eq!(parse_time("1970-01-01T01:00:00.5+01:00"), Some(0.5));
    }

    #[test]
    fn config() {
        let xml = r#"<configuration><folder id="abc" label="x" path="/tmp"><device id="H"></device></folder>
            <device id="HUB1" name="hub" compression="metadata"></device>
            <gui enabled="true" tls="false"><address>127.0.0.1:8384</address><apikey>k</apikey></gui></configuration>"#;
        let c = parse_config(xml, Path::new("/tmp"), Some("hub")).unwrap();
        assert_eq!((c.url.as_str(), c.folder.as_str(), c.hub.as_deref()), ("http://127.0.0.1:8384", "abc", Some("HUB1")));
        assert!(parse_config(xml, Path::new("/nowhere-else"), Some("hub")).is_none());
    }

    #[test]
    fn judging() {
        let conn = |at: &str, up: bool| {
            parse_json(&format!(r#"{{"connections":{{"HUB1":{{"connected":{up},"startedAt":"{at}"}}}}}}"#)).unwrap()
        };
        let status = |state: &str, at: &str, need: i32| {
            parse_json(&format!(r#"{{"state":"{state}","stateChanged":"{at}","needFiles":{need},"needDeletes":0,"pullErrors":0}}"#)).unwrap()
        };
        let t = |s: &str| parse_time(s).unwrap();
        let now = t("2026-12-19T12:00:00Z");
        let old = "2026-12-19T11:00:00Z";
        let hub = Some("HUB1");
        assert_eq!(judge(&conn(old, true), &status("idle", old, 0), hub, "hub", None, now), Answer::Ready);
        assert!(matches!(judge(&conn(old, false), &status("idle", old, 0), hub, "hub", None, now), Answer::Offline(_)));
        assert!(matches!(judge(&conn("2026-12-19T11:59:55Z", true), &status("idle", old, 0), hub, "hub", None, now), Answer::Waiting(_)));
        assert!(matches!(judge(&conn(old, true), &status("syncing", old, 3), hub, "hub", None, now), Answer::Waiting(_)));
        assert!(matches!(judge(&conn(old, true), &status("idle", "2026-12-19T11:59:59Z", 0), hub, "hub", None, now), Answer::Waiting(_)));
        // woke 5 s ago: an old connection doesn't count yet
        assert!(matches!(judge(&conn(old, true), &status("idle", old, 0), hub, "hub", Some(now - 5.0), now), Answer::Waiting(_)));
        // on the hub (not in its own connections): ready, others connected or not
        assert_eq!(judge(&conn(old, false), &status("syncing", old, 3), Some("ME"), "hub", None, now), Answer::Ready);
        // no hub known: any device
        assert!(matches!(judge(&conn(old, false), &status("idle", old, 0), None, "hub", None, now), Answer::Offline(_)));
    }
}
