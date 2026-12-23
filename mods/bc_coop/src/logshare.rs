//! Sending a log to the partner, so a player whose game crashed doesn't
//! have to dig the file out and pass it on.
//!
//! At start the mod looks at the game's own crash report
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
    last: Option<LastRun>,
    asked: Option<Which>,
    sending: Option<Sending>,
    told_at: Option<Instant>,
    sent: u32,
    received: u32,
    last_saved: Option<PathBuf>,
}

impl LogShare {
    /// Looks at the previous run once.
    fn check(&mut self, m: &Mod) {
        if self.checked {
            return;
        }
        self.checked = true;
        let Some(current) = debug::path() else { return };
        let Some(dir) = current.parent() else { return };
        let Some(log) = previous_log(dir, &current) else {
            dlog!(Debug, "logshare", "no earlier log to look at");
            return;
        };
        let data = savesync::pick_data(&savesync::candidates(None)).map(|(p, _)| p);
        let crashes = data.map(|d| d.join(savesync::TITLE).join("crashes.log"));
        let span = log_span(&log);
        let crash = match (&crashes, span) {
            (Some(c), Some((from, to))) => fs::read_to_string(c).ok().and_then(|t| crash_within(&t, from, to + CRASH_SLACK_S)),
            _ => None,
        };
        let unclosed = !closed(&log);
        dlog!(
            Info,
            "logshare",
            "the previous run's log {}: {}{}",
            log.display(),
            if crash.is_some() {
                "the game crashed (its crash report is in crashes.log)"
            } else if unclosed {
                "it ended without the mod closing it"
            } else {
                "it ended normally"
            },
            crashes.as_ref().map_or(String::new(), |c| format!(" (crash reports: {})", c.display()))
        );
        if crash.is_some() {
            m.notify("co-op: your last game crashed. `mod coop log send` (or the co-op menu) sends its log to your partner", 10000);
        }
        self.last = Some(LastRun { log, crash, unclosed });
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

/// The newest entry of the game's crash report (entries start with
/// `unix time N, process P`) whose time is within `from..=to`.
pub fn crash_within(text: &str, from: u64, to: u64) -> Option<String> {
    let mut found = None;
    let mut cur: Option<(u64, String)> = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("unix time ") {
            if let Some((t, e)) = cur.take()
                && (from..=to).contains(&t)
            {
                found = Some(e);
            }
            let t = rest.split(',').next().and_then(|n| n.trim().parse::<u64>().ok()).unwrap_or(0);
            cur = Some((t, format!("{line}\n")));
        } else if let Some((_, e)) = &mut cur
            && e.len() < 16 * 1024
        {
            e.push_str(line);
            e.push('\n');
        }
    }
    if let Some((t, e)) = cur
        && (from..=to).contains(&t)
    {
        found = Some(e);
    }
    found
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
