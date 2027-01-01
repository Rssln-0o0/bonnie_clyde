//! Sending a log to the partner, so a player whose game crashed doesn't
//! have to dig the file out and pass it on.
//!
//! During active callbacks the mod checks the game's own crash report
//! (`<data>/7952987A/crashes.log`): when its newest entry falls within the
//! previous run's log, that run crashed, and once a partner is here the
//! player is told so. `mod coop log send` (or the menu) sends that log,
//! the crash report at its top, to the partner; `mod coop log send current`
//! sends this run's. Nothing is sent without the player asking. The partner's
//! game keeps it as `logs/partner-<name>-<file>`.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use coop_net::{Event, LOG_CHUNK, MAX_LOG, MAX_LOG_NAME};
use larp_mod_api::menu::Ui;
use larp_mod_api::{Guid, Mod};

use crate::debug::{self, dlog};
use crate::feature::{Feature, Frame};
use crate::savesync;

/// Parts sent each frame, and the pause before the second pass (sent twice
/// over UDP, so a lost part has a second chance).
const PARTS_PER_FRAME: usize = 8;
const SECOND_PASS_AFTER: Duration = Duration::from_millis(800);
/// A log from the partner that stops coming is kept as far as it came.
const QUIET_FOR: Duration = Duration::from_secs(6);
/// How long the "your last game crashed" line stays on the HUD.
const TELL_FOR: Duration = Duration::from_secs(20);
/// A crash entry may come this long after the log's last line.
const CRASH_SLACK_S: u64 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Last,
    Current,
}

struct Sending {
    id: u32,
    name: String,
    bytes: Vec<u8>,
    next: usize,
    pass: u8,
    pass_done: Option<Instant>,
}

impl Sending {
    fn parts(&self) -> usize {
        self.bytes.len().div_ceil(LOG_CHUNK).max(1)
    }
}

/// The previous run: its log, and the game's crash report if it crashed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastRun {
    pub log: PathBuf,
    pub crash: Option<String>,
    /// The log has no "closing" line: the game stopped without the mod
    /// being told (a crash, or the process killed).
    pub unclosed: bool,
}

#[derive(Default)]
pub struct LogShare {
    checked: bool,
    inspecting: Option<Inspection>,
    slices: u64,
    inspect_us: u64,
    peak_us: u64,
    last: Option<LastRun>,
    asked: Option<Which>,
    sending: Option<Sending>,
    told_at: Option<Instant>,
    sent: u32,
    received: u32,
    last_saved: Option<PathBuf>,
}

impl LogShare {
    pub(crate) fn timing(&self) -> String {
        format!("previous_log_slices={}\nprevious_log_total_us={}\nprevious_log_peak_us={}\nprevious_log_complete={}\n",
            self.slices, self.inspect_us, self.peak_us, self.checked)
    }

    fn check(&mut self, m: &Mod) {
        if self.checked { return; }
        let start = Instant::now();
        self.inspect(m);
        let us = start.elapsed().as_micros() as u64;
        self.slices += 1;
        self.inspect_us += us;
        self.peak_us = self.peak_us.max(us);
    }

    fn inspect(&mut self, m: &Mod) {
        if let Some(job) = &mut self.inspecting {
            match job.advance() {
                Ok(false) => return,
                Ok(true) => {
                    if let Some(last) = &mut self.last {
                        last.crash = job.found.take();
                    }
                }
                Err(_) => dlog!(Warn, "logshare", "previous crash history could not be read"),
            }
            self.inspecting = None;
            self.checked = true;
        } else {
            self.checked = true;
            let Some(current) = debug::path() else { return };
            let Some(log) = current.parent().and_then(|dir| previous_log(dir, &current)) else { return };
            let span = log_span(&log);
            self.last = Some(LastRun { unclosed: !closed(&log), log, crash: None });
            if let Some((from, to)) = span
                && let Some((dir, _)) = savesync::pick_data(&savesync::candidates(None))
                && let Ok(file) = fs::File::open(dir.join(savesync::TITLE).join("crashes.log"))
                && let Ok(meta) = file.metadata()
                && meta.is_file() && meta.len() != 0
            {
                self.inspecting = Some(Inspection::new(file, meta.len(), from, to.saturating_add(CRASH_SLACK_S)));
                self.checked = false;
                return;
            }
        }
        let Some(LastRun { crash, unclosed, .. }) = &self.last else { return };
        dlog!(Info, "logshare", "previous run: unclosed={unclosed}, matching crash={}", crash.is_some());
        if crash.is_some() {
            m.notify("co-op: your last game crashed. `mod coop log send` (or the co-op menu) sends its log to your partner", 10000);
        }
    }

    fn start(&mut self, which: Which) -> Result<String, String> {
        let (path, header) = match which {
            Which::Current => (debug::path().ok_or("this run has no log file")?, String::new()),
            Which::Last => {
                let last = self.last.as_ref().ok_or("there is no earlier log")?;
                let header = match &last.crash {
                    Some(c) => format!("[bc_coop: the game crashed during this run; its crash report:]\n{c}\n[bc_coop: the log follows]\n"),
                    None if last.unclosed => "[bc_coop: this run ended without the mod closing its log]\n".to_owned(),
                    None => String::new(),
                };
                (last.log.clone(), header)
            }
        };
        debug::flush();
        let tail = read_tail(&path, MAX_LOG.saturating_sub(header.len())).map_err(|e| format!("could not read {}: {e}", path.display()))?;
        let mut bytes = header.into_bytes();
        bytes.extend_from_slice(&tail);
        let name = log_name(&path);
        let id = (debug::unix_ms() as u32) | 1;
        let s = Sending { id, name: name.clone(), bytes, next: 0, pass: 0, pass_done: None };
        let msg = format!("sending {name} ({} KB, {} parts) to your partner", s.bytes.len() / 1024, s.parts());
        self.sending = Some(s);
        Ok(msg)
    }

    fn pump(&mut self, m: &Mod, f: &Frame) {
        let Some(s) = &mut self.sending else { return };
        if let Some(t) = s.pass_done {
            if t.elapsed() < SECOND_PASS_AFTER {
                return;
            }
            s.pass_done = None;
        }
        let parts = s.parts();
        for _ in 0..PARTS_PER_FRAME {
            if s.next >= parts {
                break;
            }
            let from = (s.next * LOG_CHUNK).min(s.bytes.len());
            let to = (from + LOG_CHUNK).min(s.bytes.len());
            if !f.session.send_log_part(s.id, s.next as u16, parts as u16, &s.name, &s.bytes[from..to]) {
                dlog!(Warn, "logshare", "the partner went away: {} not sent", s.name);
                self.sending = None;
                return;
            }
            s.next += 1;
        }
        if s.next >= parts {
            s.pass += 1;
            if s.pass >= 2 {
                dlog!(Info, "logshare", "sent {} ({} bytes) to {}", s.name, s.bytes.len(), f.partner.name);
                m.notify(&format!("co-op: your log went to {}", f.partner.name), 5000);
                self.sent += 1;
                self.sending = None;
            } else {
                s.next = 0;
                s.pass_done = Some(Instant::now());
            }
        }
    }

    fn keep(&mut self, m: &Mod, f: &Frame, name: &str, bytes: &[u8], missing: u16) {
        let dir = debug::path().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| m.data_dir().join("logs"));
        let who = safe(&f.partner.name);
        let path = dir.join(format!("partner-{who}-{}", safe(name)));
        match fs::create_dir_all(&dir).and_then(|()| fs::write(&path, bytes)) {
            Ok(()) => {
                self.received += 1;
                dlog!(Info, "logshare", "{} sent their log {name}: {} bytes, {missing} parts missing; kept as {}", f.partner.name, bytes.len(), path.display());
                m.notify(&format!("co-op: {} sent their log: kept as {}", f.partner.name, path.display()), 10000);
                self.last_saved = Some(path);
            }
            Err(e) => dlog!(Warn, "logshare", "could not keep {}'s log {name} in {}: {e}", f.partner.name, path.display()),
        }
    }
}

impl Feature for LogShare {
    fn name(&self) -> &'static str {
        "logshare"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        self.check(m);
        f.session.end_quiet_log(QUIET_FOR);
        if matches!(self.asked, Some(Which::Last)) && !self.checked {
            return Some(("Checking previous log...".into(), false));
        }
        if let Some(which) = self.asked.take() {
            match self.start(which) {
                Ok(msg) => {
                    dlog!(Info, "logshare", "{msg}");
                    m.notify(&format!("co-op: {msg}"), 5000);
                }
                Err(e) => {
                    dlog!(Warn, "logshare", "{e}");
                    m.notify(&format!("co-op: {e}"), 6000);
                }
            }
        }
        self.pump(m, f);
        if self.last.as_ref().is_some_and(|l| l.crash.is_some()) && self.sent == 0 && self.sending.is_none() {
            let at = *self.told_at.get_or_insert_with(Instant::now);
            if at.elapsed() < TELL_FOR {
                return Some(("Your last game crashed: `mod coop log send` sends its log to your partner".into(), false));
            }
        }
        self.sending.as_ref().map(|s| (format!("Sending your log: {} %", (usize::from(s.pass) * s.parts() + s.next) * 50 / s.parts()), false))
    }

    fn idle(&mut self, m: &Mod, _me: Option<Guid>) {
        self.check(m);
    }

    fn on_event(&mut self, m: &Mod, f: &Frame, e: &Event) {
        if let Event::LogReceived { name, bytes, missing } = e {
            self.keep(m, f, name, bytes, *missing);
        }
    }

    fn menu(&mut self, ui: &mut Ui, connected: bool) {
        if !connected {
            return;
        }
        let crashed = self.last.as_ref().is_some_and(|l| l.crash.is_some());
        let mut ask = None;
        ui.submenu("Send a log to my partner", |ui| {
            if ui.button(if crashed { "My last game's log (it crashed)" } else { "My last game's log" }) {
                ask = Some(Which::Last);
            }
            if ui.button("This game's log") {
                ask = Some(Which::Current);
            }
        });
        if ask.is_some() {
            self.asked = ask;
        }
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        let lower: Vec<String> = words.iter().map(|w| w.to_ascii_lowercase()).collect();
        let lower: Vec<&str> = lower.iter().map(String::as_str).collect();
        match lower.as_slice() {
            ["log", "send"] | ["log", "send", "last"] => {
                self.asked = Some(Which::Last);
                Some(Ok("sending your last game's log to your partner (when connected)".into()))
            }
            ["log", "send", "current" | "this"] => {
                self.asked = Some(Which::Current);
                Some(Ok("sending this game's log to your partner (when connected)".into()))
            }
            ["log", "send", ..] => Some(Err("log send [last|current]".into())),
            _ => None,
        }
    }

    fn reset(&mut self, _m: &Mod, _me: Option<Guid>) {
        self.asked = None;
        self.inspecting = None;
        self.sending = None;
    }

    fn describe(&self) -> String {
        format!(
            "previous run: {}; logs sent {}, received {}{}",
            match &self.last {
                None => "not looked at".to_owned(),
                Some(l) if l.crash.is_some() => format!("crashed ({})", l.log.display()),
                Some(l) if l.unclosed => format!("ended without closing ({})", l.log.display()),
                Some(l) => format!("ended normally ({})", l.log.display()),
            },
            self.sent,
            self.received,
            self.last_saved.as_ref().map_or(String::new(), |p| format!(", last kept {}", p.display()))
        )
    }
}

/// The newest `bc_coop-*.log` in `dir` other than `current`, leaving out one
/// written in the last minute (a second game on this PC, still running).
fn previous_log(dir: &Path, current: &Path) -> Option<PathBuf> {
    let live = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < Duration::from_secs(60));
    let mut logs: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p != current && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("bc_coop-") && n.ends_with(".log")))
        .filter(|p| !live(p))
        .collect();
    logs.sort();
    logs.pop()
}

/// A log's first line's time and its file's last change, unix seconds.
fn log_span(log: &Path) -> Option<(u64, u64)> {
    let mut head = String::new();
    fs::File::open(log).ok()?.take(256).read_to_string(&mut head).ok()?;
    let from = parse_iso(head.get(..24)?)?;
    let to = fs::metadata(log).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some((from, to.max(from)))
}

/// `2026-12-17T14:26:48.965Z` as unix seconds.
pub fn parse_iso(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    // Days from civil (Howard Hinnant).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + h * 3600 + mi * 60 + se).ok()
}

// Snapshot the file length so later appends cannot prolong this check.
const SLICE: usize = 32 * 1024;
const ENTRY: usize = 16 * 1024;
struct Inspection {
    file: fs::File,
    left: u64,
    buf: Vec<u8>,
    carry: usize,
    from: u64,
    to: u64,
    found: Option<String>,
}

impl Inspection {
    fn new(file: fs::File, left: u64, from: u64, to: u64) -> Self {
        Self { file, left, buf: vec![0; SLICE + ENTRY + 64], carry: 0, from, to, found: None }
    }

    fn advance(&mut self) -> std::io::Result<bool> {
        let n = self.left.min(SLICE as u64) as usize;
        self.left -= n as u64;
        self.file.seek(SeekFrom::Start(self.left))?;
        let start = SLICE - n;
        self.file.read_exact(&mut self.buf[start..SLICE])?;
        // The following block supplies the end of an entry split by a read.
        // Its first header cannot be accepted until its preceding newline
        // is known, unless this is the beginning of the file.
        let window = String::from_utf8_lossy(&self.buf[start..SLICE + self.carry]);
        self.found = newest(&window, self.left == 0, self.from, self.to);
        if self.found.is_some() || self.left == 0 { return Ok(true); }
        self.carry = ENTRY + 64;
        self.buf.copy_within(0..self.carry, SLICE);
        Ok(false)
    }
}

fn newest(text: &str, first: bool, from: u64, to: u64) -> Option<String> {
    let headers = text.rmatch_indices("\nunix time ").map(|(i, _)| i + 1)
        .chain((first && text.starts_with("unix time ")).then_some(0));
    let mut end = text.len();
    for begin in headers {
        let entry = &text[begin..end];
        end = begin;
        if entry[10..].split([',', '\n']).next().and_then(|n| n.trim().parse::<u64>().ok())
            .is_some_and(|t| (from..=to).contains(&t)) {
            let mut n = entry.len().min(ENTRY);
            while !entry.is_char_boundary(n) { n -= 1; }
            let mut found = entry[..n].replace("\r\n", "\n");
            if found.len() < ENTRY && !found.ends_with('\n') { found.push('\n'); }
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
fn crash_within(text: &str, from: u64, to: u64) -> Option<String> {
    newest(text, true, from, to)
}

/// The log was closed by the mod (its "closing" line is near the end).
fn closed(log: &Path) -> bool {
    read_tail(log, 8 * 1024).is_ok_and(|t| String::from_utf8_lossy(&t).contains(" log      closing ("))
}

/// The last `max` bytes of a file.
fn read_tail(path: &Path, max: usize) -> std::io::Result<Vec<u8>> {
    let mut f = fs::File::open(path)?;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(max as u64)))?;
    let mut out = Vec::new();
    f.take(max as u64).read_to_end(&mut out)?;
    Ok(out)
}

/// A file name safe to send and to write: `[A-Za-z0-9._-]`, at most
/// [`MAX_LOG_NAME`] long, not starting or ending with a dot.
fn safe(s: &str) -> String {
    let mut out: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
    out.truncate(MAX_LOG_NAME);
    let out = out.trim_matches('.').to_owned();
    if out.is_empty() { "log".to_owned() } else { out }
}

fn log_name(path: &Path) -> String {
    safe(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundaries_and_long_lines_preserve_newest_matching_entry() {
        let text = "unix time 10, process 1\r\nold\nunix time 15, process 2\r\nnew é\nunix time 21, process 3\nlater";
        assert_eq!(newest(text, true, 10, 20).as_deref(), Some("unix time 15, process 2\nnew é\n"));
        assert!(newest("unix time 10\npartial", false, 0, 20).is_none());
        let huge = format!("unix time 5\n{}", "é".repeat(SLICE));
        assert!(newest(&huge, true, 1, 10).unwrap().len() <= ENTRY);
    }

    #[test]
    fn inspection_limits_each_read_and_ignores_later_appends() {
        let dir = std::env::temp_dir().join(format!("bc-inspect-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fixture");
        let entry = "unix time 5, process 2\nin range é\n";
        for split in 0..=entry.len() {
            let mut text = format!("old\n{entry}unix time 30\n");
            text.push_str(&"x".repeat(SLICE + 4 + split - text.len()));
            fs::write(&path, format!("{text}unix time 6\nappended")).unwrap();
            let mut job = Inspection::new(fs::File::open(&path).unwrap(), text.len() as u64, 0, 10);
            assert!(!job.advance().unwrap());
            assert_eq!(job.left, text.len() as u64 - SLICE as u64);
            assert!(job.advance().unwrap());
            assert_eq!(job.found.as_deref(), Some(entry));
        }
        fs::write(&path, format!("{}\nunix time 7\nlast", "x".repeat(SLICE * 2))).unwrap();
        let file = fs::File::open(&path).unwrap();
        let mut job = Inspection::new(file, fs::metadata(&path).unwrap().len(), 1, 10);
        assert!(job.advance().unwrap() && job.left > 0);
        assert_eq!(job.found.as_deref(), Some("unix time 7\nlast\n"));
        drop(job);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn iso_times_parse() {
        assert_eq!(parse_iso("1970-01-01T00:00:00.000Z"), Some(0));
        // `date -d @1797497121` is 2026-12-17T08:45:21Z.
        assert_eq!(parse_iso("2026-12-17T08:45:21.123Z"), Some(1_797_497_121));
        assert_eq!(parse_iso("2026-13-17T08:45:21Z"), None);
        assert_eq!(parse_iso("not a time at all, no"), None);
    }

    #[test]
    fn the_crash_entry_inside_the_run_is_found() {
        let text = "unix time 100, process 1\nlarp: boom\n  #0 x\n\nunix time 500, process 2\nlarp: crash two\n  #0 y\nunix time 900, process 3\nlater\n";
        let got = crash_within(text, 400, 600).unwrap();
        assert!(got.starts_with("unix time 500, process 2"));
        assert!(got.contains("crash two") && !got.contains("later"));
        assert_eq!(crash_within(text, 0, 50), None);
        assert!(crash_within(text, 850, 1000).unwrap().contains("later"));
        // Two in the span: the newest.
        assert!(crash_within(text, 0, 600).unwrap().contains("crash two"));
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe("bc_coop-20261217-142648.log"), "bc_coop-20261217-142648.log");
        assert_eq!(safe("../../evil name"), "_.._evil_name");
        assert_eq!(safe(""), "log");
        assert_eq!(safe("Player One"), "Player_One");
        assert!(safe(&"x".repeat(200)).len() <= MAX_LOG_NAME);
    }

    #[test]
    fn the_previous_log_is_the_newest_other_one_and_its_tail_is_read() {
        let dir = std::env::temp_dir().join(format!("bc_coop-logshare-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for n in ["bc_coop-20261201-000000.log", "bc_coop-20261217-142648.log", "bc_coop-20261217-160000.log", "partner-x-coop.log"] {
            fs::write(dir.join(n), format!("2026-12-17T14:26:48.965Z +0.000 INFO  mod      {n}\n")).unwrap();
            let old = std::time::SystemTime::now() - Duration::from_secs(600);
            fs::File::options().write(true).open(dir.join(n)).unwrap().set_modified(old).unwrap();
        }
        let current = dir.join("bc_coop-20261217-160000.log");
        let prev = previous_log(&dir, &current).unwrap();
        assert!(prev.ends_with("bc_coop-20261217-142648.log"));
        assert_eq!(log_span(&prev).unwrap().0, parse_iso("2026-12-17T14:26:48Z").unwrap());
        assert!(!closed(&prev));
        fs::write(&prev, "a\n2026-12-17T15:00:00.000Z +1.0 INFO  log      closing (unloaded). Summary\n").unwrap();
        assert!(closed(&prev));
        assert_eq!(read_tail(&prev, 8).unwrap(), b"Summary\n");
        let _ = fs::remove_dir_all(&dir);
    }
}
