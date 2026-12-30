//! The co-op log: a detailed text file per game session, for finding bugs
//! after a test. Each player sends theirs; `tools/merge_logs.py` lines the
//! two up into one timeline.
//!
//! A line reads
//!
//! ```text
//! 2026-12-14T00:50:12.345Z +12.345 INFO  partner  stand-in 6b13b6b43f959856 is here
//! ```
//!
//! the UTC time on this PC, seconds since the log started, the level, the
//! part of the mod, and what happened. `debug` (the default) adds a snapshot
//! of both players once a second; `trace` adds every order and packet.
//!
//! Writing goes through a line-buffered file, so a crash loses at most the
//! line being written. Warnings and errors also go to larp's own log.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::fs::{self, File};
use std::io::{LineWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use larp_mod_api::{Mod, Vector3};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error = 0,
    Warn = 1,
    Info = 2,
    Debug = 3,
    Trace = 4,
}

impl Level {
    pub const ALL: [Level; 5] = [Level::Error, Level::Warn, Level::Info, Level::Debug, Level::Trace];

    pub fn name(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warn => "warn",
            Level::Info => "info",
            Level::Debug => "debug",
            Level::Trace => "trace",
        }
    }

    pub fn parse(text: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.name().eq_ignore_ascii_case(text.trim()))
    }

    fn tag(self) -> &'static str {
        match self {
            Level::Error => "ERROR",
            Level::Warn => "WARN ",
            Level::Info => "INFO ",
            Level::Debug => "DEBUG",
            Level::Trace => "TRACE",
        }
    }
}

/// Logs a line if its level is on: `dlog!(Info, "area", "x is {}", x)`.
/// The message is only formatted when it will be written.
macro_rules! dlog {
    ($level:ident, $area:expr, $($arg:tt)*) => {
        if $crate::debug::enabled($crate::debug::Level::$level) {
            $crate::debug::emit($crate::debug::Level::$level, $area, format_args!($($arg)*));
        }
    };
}
pub(crate) use dlog;

/// Older `bc_coop-*.log` files beyond this many are deleted when one starts.
const KEEP_FILES: usize = 20;
/// Past this size only info and above is written, so a forgotten trace
/// level cannot fill the disk.
const SOFT_CAP_BYTES: u64 = 256 * 1024 * 1024;
/// Lines kept in memory for `mod coop log tail`.
const RECENT: usize = 400;

static LEVEL: AtomicU8 = AtomicU8::new(Level::Debug as u8);
static LOG: Mutex<Option<Logger>> = Mutex::new(None);

struct Logger {
    file: Option<LineWriter<File>>,
    path: Option<PathBuf>,
    start: Instant,
    bytes: u64,
    capped: bool,
    recent: VecDeque<String>,
    counts: [u64; 5],
    /// For mirroring warnings to larp's log, from the game thread only.
    larp: Mod,
    game_thread: ThreadId,
    /// Per native: calls, failures.
    natives: BTreeMap<&'static str, (u64, u64)>,
}

fn lock() -> MutexGuard<'static, Option<Logger>> {
    LOG.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn enabled(level: Level) -> bool {
    level as u8 <= LEVEL.load(Ordering::Relaxed)
}

pub fn level() -> Level {
    Level::ALL[usize::from(LEVEL.load(Ordering::Relaxed)).min(4)]
}

pub fn set_level(level: Level) {
    LEVEL.store(level as u8, Ordering::Relaxed);
}

pub fn unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// `2026-12-14T00:50:12.345Z` for a time in Unix milliseconds.
pub fn utc(unix_ms: u64) -> String {
    let secs = unix_ms / 1000;
    let (days, rest) = (secs / 86_400, secs % 86_400);
    let (y, mo, d) = civil(days as i64);
    format!("{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", rest / 3600, rest % 3600 / 60, rest % 60, unix_ms % 1000)
}

/// `20261214-005012` for file names.
fn stamp(unix_ms: u64) -> String {
    let t = utc(unix_ms);
    format!("{}{}{}-{}{}{}", &t[0..4], &t[5..7], &t[8..10], &t[11..13], &t[14..16], &t[17..19])
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian
/// (Howard Hinnant's `civil_from_days`).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// One formatted line, without the newline.
pub fn format_line(unix_ms: u64, since_start_ms: u64, level: Level, area: &str, msg: &str) -> String {
    // A message of several lines (a panic's backtrace) keeps the margin, so
    // every line of the file still starts with a time.
    let mut out = format!("{} +{}.{:03} {} {:<8} ", utc(unix_ms), since_start_ms / 1000, since_start_ms % 1000, level.tag(), area);
    let margin = out.len();
    for (i, part) in msg.lines().enumerate() {
        if i > 0 {
            out.push('\n');
            out.push_str(&" ".repeat(margin - 2));
            out.push_str("| ");
        }
        out.push_str(part);
    }
    out
}

/// Starts a new log file in `<data dir>/logs`. Without a file (the folder
/// cannot be made) lines are still kept in memory and warnings still reach
/// larp's log.
pub fn open(m: &Mod, level: Level) -> Option<PathBuf> {
    set_level(level);
    let dir = m.data_dir().join("logs");
    let made = fs::create_dir_all(&dir).and_then(|()| {
        prune(&dir);
        let path = dir.join(format!("bc_coop-{}.log", stamp(unix_ms())));
        File::create(&path).map(|f| (path, LineWriter::new(f)))
    });
    let (path, file) = match made {
        Ok((p, f)) => (Some(p), Some(f)),
        Err(e) => {
            m.log(&format!("bc_coop: no log file in {}: {e}", dir.display()));
            (None, None)
        }
    };
    *lock() = Some(Logger {
        file,
        path: path.clone(),
        start: Instant::now(),
        bytes: 0,
        capped: false,
        recent: VecDeque::new(),
        counts: [0; 5],
        larp: m.clone(),
        game_thread: std::thread::current().id(),
        natives: BTreeMap::new(),
    });
    path
}

/// Deletes the oldest of our own log files beyond [`KEEP_FILES`] - 1.
fn prune(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut ours: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("bc_coop-") && n.ends_with(".log")))
        .collect();
    // The names sort by time.
    ours.sort();
    let extra = ours.len().saturating_sub(KEEP_FILES - 1);
    for old in &ours[..extra] {
        let _ = fs::remove_file(old);
    }
}

pub fn emit(level: Level, area: &str, args: fmt::Arguments<'_>) {
    let mut guard = lock();
    write_line(&mut guard, level, area, &args.to_string());
}

fn write_line(guard: &mut Option<Logger>, level: Level, area: &str, msg: &str) {
    let Some(l) = guard.as_mut() else { return };
    if l.capped && level > Level::Info {
        return;
    }
    let line = format_line(unix_ms(), l.start.elapsed().as_millis() as u64, level, area, msg);
    l.counts[level as usize] += 1;
    if let Some(f) = &mut l.file {
        if writeln!(f, "{line}").is_ok() {
            l.bytes += line.len() as u64 + 1;
        }
        if !l.capped && l.bytes > SOFT_CAP_BYTES {
            l.capped = true;
            let _ = writeln!(f, "{}", format_line(unix_ms(), l.start.elapsed().as_millis() as u64, Level::Warn, "log", "the log passed 256 MB: from here only info, warnings and errors"));
        }
    }
    if level <= Level::Warn && std::thread::current().id() == l.game_thread {
        l.larp.log(&format!("bc_coop {} {area}: {msg}", level.name()));
    }
    if l.recent.len() >= RECENT {
        l.recent.pop_front();
    }
    l.recent.push_back(line);
}

pub fn flush() {
    if let Some(Some(l)) = LOG.try_lock().ok().as_deref_mut().map(|g| g.as_mut())
        && let Some(f) = &mut l.file
    {
        let _ = f.flush();
    }
}

/// Counts a native call; the first failure of each native is a warning.
pub fn native(name: &'static str, ok: bool) {
    let mut guard = lock();
    let Some(l) = guard.as_mut() else { return };
    let e = l.natives.entry(name).or_insert((0, 0));
    e.0 += 1;
    if ok {
        return;
    }
    e.1 += 1;
    if e.1 == 1 {
        write_line(
            &mut guard,
            Level::Warn,
            "native",
            &format!("{name} failed for the first time (not in this game build, or called outside a tick); later failures are counted"),
        );
    }
}

/// Natives that failed at least once: name, calls, failures.
pub fn native_failures() -> Vec<(&'static str, u64, u64)> {
    lock().as_ref().map_or_else(Vec::new, |l| l.natives.iter().filter(|(_, c)| c.1 > 0).map(|(n, c)| (*n, c.0, c.1)).collect())
}

/// Native calls so far.
pub fn native_calls() -> u64 {
    lock().as_ref().map_or(0, |l| l.natives.values().map(|c| c.0).sum())
}

pub fn path() -> Option<PathBuf> {
    lock().as_ref().and_then(|l| l.path.clone())
}

/// Lines written so far at each level, error first.
pub fn counts() -> [u64; 5] {
    lock().as_ref().map_or([0; 5], |l| l.counts)
}

/// The last `n` lines.
pub fn recent(n: usize) -> Vec<String> {
    lock().as_ref().map_or_else(Vec::new, |l| l.recent.iter().rev().take(n).rev().cloned().collect())
}

/// What the log holds so far, for the end of the file and the console.
pub fn summary() -> String {
    let c = counts();
    let mut s = format!("{} errors, {} warnings, {} info, {} debug, {} trace lines; {} native calls", c[0], c[1], c[2], c[3], c[4], native_calls());
    let failed = native_failures();
    if failed.is_empty() {
        s.push_str(", none failed");
    } else {
        for (name, calls, fails) in failed {
            s.push_str(&format!("\n{name}: {fails} of {calls} calls failed"));
        }
    }
    s
}

/// Writes the summary and closes the file.
pub fn close(why: &str) {
    dlog!(Info, "log", "closing ({why}). Summary: {}", summary());
    flush();
    *lock() = None;
}

/// Puts panics in the log: larp catches a mod's panics and goes on, which
/// would otherwise hide them.
#[cfg(any(not(wingvin), unified))]
pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let msg = format!("on thread {:?}: {info}\n{}", thread.name().unwrap_or("?"), std::backtrace::Backtrace::force_capture());
        // try_lock: the panic may have happened while writing a line.
        if let Ok(mut guard) = LOG.try_lock() {
            write_line(&mut guard, Level::Error, "panic", &msg);
            if let Some(Some(f)) = guard.as_mut().map(|l| l.file.as_mut()) {
                let _ = f.flush();
            }
        }
        default(info);
    }));
}

/// Back to the default hook before the DLL goes (the hook's code is in it).
#[cfg(any(not(wingvin), unified))]
pub fn remove_panic_hook() {
    drop(std::panic::take_hook());
}

/// A position for the log: `(12.34, -5.60, 30.00)`.
pub fn v(p: Vector3) -> String {
    format!("({:.2}, {:.2}, {:.2})", p.x, p.y, p.z)
}

pub fn a3(p: [f32; 3]) -> String {
    format!("({:.2}, {:.2}, {:.2})", p[0], p[1], p[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_times_are_right() {
        assert_eq!(utc(0), "1970-01-01T00:00:00.000Z");
        // 2026-12-14 00:50:12.345 UTC
        assert_eq!(utc(1_797_209_412_345), "2026-12-14T00:50:12.345Z");
        // A leap day.
        assert_eq!(utc(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(stamp(1_797_209_412_345), "20261214-005012");
    }

    #[test]
    fn lines_keep_their_margin() {
        let line = format_line(0, 1_234, Level::Warn, "net", "one\ntwo");
        let mut parts = line.lines();
        assert_eq!(parts.next(), Some("1970-01-01T00:00:00.000Z +1.234 WARN  net      one"));
        let second = parts.next().unwrap();
        assert!(second.ends_with("| two"), "{second:?}");
        assert_eq!(second.find('|'), Some("1970-01-01T00:00:00.000Z +1.234 WARN  net      ".len() - 2));
    }

    #[test]
    fn levels_parse_and_order() {
        assert_eq!(Level::parse("TRACE"), Some(Level::Trace));
        assert_eq!(Level::parse("loud"), None);
        assert!(Level::Error < Level::Debug);
    }
}
