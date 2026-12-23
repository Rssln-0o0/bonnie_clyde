//! Which scripts are missions: a list this game learns as it is played,
//! kept in `missions.txt` in the mod's data folder.
//!
//! The game gives only a script's 32-bit name hash, and there is no
//! mission-flag native in this build, so each script is judged by what it
//! does, from the listings `follow.rs` makes every 2 s:
//!
//! - **Ambient:** running at the first listing of at least two game runs
//!   (or after a save load, which restarts many scripts at once), and
//!   started next to a cutscene or fade at most once. Scripts that run from
//!   the moment the game loads are the world's own.
//! - **Mission (likely):** started during a game run next to a cutscene
//!   or fade (within [`SCENE_NEAR`] before or after): once is enough for a
//!   script not there from the start of game runs, twice for one that is.
//!   Missions open and close with one.
//! - **Unknown:** neither yet.
//!
//! A judgment by hand (`mod coop missions tag <hex> mission|ambient [name]`)
//! always wins, and gives the script a name for the log and the notices.
//! Next come the names and kinds read from the game's own files
//! ([`crate::script_names`]): a known story mission or world script is
//! that, whatever it did; the guesses fill in the rest.
//! `mod coop missions name <hex> <name>` names a script without judging
//! it (no name clears it); `mod coop missions now` puts the mission
//! running now first.
//! The guesses are a start: the log says each, so a wrong one can be put
//! right by hand.
//!
//! [`in_mission`] says whether this game runs a mission now, for the
//! features that care (the companion, notices).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::debug::dlog;

/// The file, in the mod's data folder.
pub const FILE: &str = "missions.txt";
/// A start this close to a cutscene or fade (before or after) counts as
/// next to it.
pub const SCENE_NEAR: Duration = Duration::from_secs(20);
/// Game runs a script must be there from the start of before it is
/// judged ambient.
const AMBIENT_BOOTS: u32 = 2;
/// How often the list is written while it changes.
const SAVE_EVERY: Duration = Duration::from_secs(60);
/// The longest name kept.
const NAME_MAX: usize = 48;
/// The most unknown scripts `missions now` names (the rest are counted).
const NOW_UNKNOWN_MAX: usize = 12;
/// More scripts than this starting between two listings is a save load,
/// a retry or a respawn restarting the world's scripts, not a mission:
/// that listing is taken as a new start of the game run.
const BURST: usize = 8;
/// The most time one listing adds to a script's running time (listings
/// stop while the mod isn't stepping, as on a loading screen).
const RAN_MAX: u64 = 5;

/// What a script is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Unknown,
    Mission,
    Ambient,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Unknown => "unknown",
            Kind::Mission => "mission",
            Kind::Ambient => "ambient",
        }
    }

    fn parse(s: &str) -> Option<Kind> {
        match s.to_ascii_lowercase().as_str() {
            "unknown" | "none" | "clear" => Some(Kind::Unknown),
            "mission" | "m" => Some(Kind::Mission),
            "ambient" | "a" | "world" => Some(Kind::Ambient),
            _ => None,
        }
    }
}

/// What is known of one script.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// Set by hand: wins over the guess.
    pub tagged: Option<Kind>,
    pub name: String,
    /// Times seen starting during a game run.
    pub starts: u32,
    /// Of those, next to a cutscene or fade.
    pub with_scene: u32,
    /// Game runs it was there from the start of.
    pub boots: u32,
    /// Seconds seen running, in all.
    pub secs: u64,
    /// The kind the game's files give it ([`crate::script_names`]); not
    /// written to the file.
    pub known: Kind,
}

impl Entry {
    /// The judgment: by hand, else from what it did.
    pub fn kind(&self) -> Kind {
        if let Some(k) = self.tagged {
            return k;
        }
        if self.known != Kind::Unknown {
            return self.known;
        }
        // A script there from the start of several game runs is the world's
        // own, unless it keeps starting next to cutscenes.
        let ambient = self.boots >= AMBIENT_BOOTS;
        if self.with_scene > 0 && self.starts > 0 && (!ambient || self.with_scene >= 2) {
            Kind::Mission
        } else if ambient {
            Kind::Ambient
        } else {
            Kind::Unknown
        }
    }

    /// How sure: "tagged", "likely" or "guess".
    fn how(&self) -> &'static str {
        if self.tagged.is_some() {
            "tagged"
        } else if self.known != Kind::Unknown {
            "known"
        } else if self.with_scene > 1 || self.boots > AMBIENT_BOOTS {
            "likely"
        } else {
            "guess"
        }
    }
}

/// A start not yet credited with a scene, and when.
struct Pending {
    hash: u32,
    at: Instant,
}

/// The list, and what this game run has seen.
#[derive(Default)]
pub struct Catalog {
    pub entries: BTreeMap<u32, Entry>,
    /// Running at the last listing, and when that was.
    running: BTreeSet<u32>,
    last: Option<Instant>,
    /// The first listing of this game run is done.
    booted: bool,
    pending: Vec<Pending>,
    last_scene: Option<Instant>,
    /// Changed since written, and when it was written.
    dirty: bool,
    saved: Option<Instant>,
    /// Read from the file (once), so writing it keeps what it held.
    loaded: bool,
    /// A read failed (other than a missing file): logged once; retried.
    told_read_error: bool,
}

/// Whether a script judged a mission runs in this game now.
static IN_MISSION: AtomicBool = AtomicBool::new(false);
/// That mission's hash (the first of them), 0 when none.
static MISSION: AtomicU32 = AtomicU32::new(0);

/// That mission's name in the list ("" for none).
static MISSION_NAME: Mutex<String> = Mutex::new(String::new());

/// Whether a mission runs in this game now, as far as the list knows.
pub fn in_mission() -> bool {
    IN_MISSION.load(Ordering::Relaxed)
}

/// The running mission's hash, when one runs.
pub fn mission() -> Option<u32> {
    Some(MISSION.load(Ordering::Relaxed)).filter(|&h| h != 0)
}

/// The running mission's name in the list, "" when it has none (or none runs).
pub fn mission_name() -> String {
    MISSION_NAME.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

impl Catalog {
    /// The entry for `hash`, if any.
    pub fn get(&self, hash: u32) -> Option<&Entry> {
        self.entries.get(&hash)
    }

    /// What `hash` is.
    pub fn kind(&self, hash: u32) -> Kind {
        self.get(hash).map_or(Kind::Unknown, Entry::kind)
    }

    /// `hash`'s name: given by hand, else from the game's files; "" for none.
    pub fn name(&self, hash: u32) -> String {
        match self.get(hash) {
            Some(e) if !e.name.is_empty() => e.name.clone(),
            _ => crate::script_names::known(hash).map(|(n, _)| n.to_owned()).unwrap_or_default(),
        }
    }

    /// `hash` as the log and notices name it: its name, or its hex.
    pub fn label(&self, hash: u32) -> String {
        match self.name(hash) {
            n if !n.is_empty() => format!("{n} ({hash:#010x})"),
            _ => format!("{hash:#010x}"),
        }
    }

    /// The entry for `hash`, made (with what the game's files say of it)
    /// when there is none.
    fn slot(&mut self, hash: u32) -> &mut Entry {
        self.entries.entry(hash).or_insert_with(|| Entry { known: known_kind(hash), ..Entry::default() })
    }

    /// A cutscene or fade is on now: starts near it are credited.
    pub fn scene(&mut self, now: Instant) {
        self.last_scene = Some(now);
        for p in std::mem::take(&mut self.pending) {
            if now.saturating_duration_since(p.at) <= SCENE_NEAR {
                self.credit(p.hash);
            }
        }
    }

    fn credit(&mut self, hash: u32) {
        let (was, now, starts, with_scene) = {
            let e = self.slot(hash);
            let was = e.kind();
            e.with_scene += 1;
            (was, e.kind(), e.starts, e.with_scene)
        };
        self.dirty = true;
        if was != Kind::Mission && now == Kind::Mission {
            dlog!(
                Info,
                "missions",
                "script {} started next to a cutscene or fade: now judged a mission ({starts} starts, {with_scene} with a scene)",
                self.label(hash)
            );
            self.publish();
        }
    }

    /// A listing of this game's scripts. The scripts that started since
    /// the last one (none at the first of a game run).
    pub fn observe(&mut self, list: &[u32], now: Instant) -> Vec<u32> {
        let ran = self
            .last
            .map_or(0, |t| now.saturating_duration_since(t).as_secs())
            .min(RAN_MAX);
        self.last = Some(now);
        let list: BTreeSet<u32> = list.iter().copied().collect();
        let burst = self.booted && list.difference(&self.running).count() > BURST;
        if burst {
            dlog!(
                Info,
                "missions",
                "{} scripts started at once (a save load, retry or respawn?): taken as a new start, not as missions",
                list.difference(&self.running).count()
            );
            self.pending.clear();
            self.last_scene = None;
            self.booted = false;
        }
        if !self.booted {
            self.booted = true;
            for &h in &list {
                self.slot(h).boots += 1;
            }
            self.dirty = true;
            self.running = list;
            self.publish();
            dlog!(
                Info,
                "missions",
                "this game run starts with {} scripts; the list knows {} ({} missions, {} ambient)",
                self.running.len(),
                self.entries.len(),
                self.count(Kind::Mission),
                self.count(Kind::Ambient)
            );
            return Vec::new();
        }
        for h in &self.running {
            if ran > 0
                && list.contains(h)
                && let Some(e) = self.entries.get_mut(h)
            {
                e.secs += ran;
                self.dirty = true;
            }
        }
        let started: Vec<u32> = list.difference(&self.running).copied().collect();
        let stopped: Vec<u32> = self.running.difference(&list).copied().collect();
        self.pending
            .retain(|p| now.saturating_duration_since(p.at) <= SCENE_NEAR);
        for &h in &started {
            self.slot(h).starts += 1;
            self.dirty = true;
            if self
                .last_scene
                .is_some_and(|t| now.saturating_duration_since(t) <= SCENE_NEAR)
            {
                self.credit(h);
            } else {
                self.pending.push(Pending { hash: h, at: now });
            }
            let k = self.kind(h);
            if k != Kind::Ambient {
                dlog!(
                    Info,
                    "missions",
                    "script {} started ({}, {})",
                    self.label(h),
                    k.word(),
                    self.get(h).map_or("guess", Entry::how)
                );
            }
        }
        for &h in &stopped {
            if self.kind(h) == Kind::Mission {
                dlog!(Info, "missions", "mission script {} ended", self.label(h));
            }
        }
        self.running = list;
        self.publish();
        started
    }

    /// Sets [`in_mission`] from what runs now.
    fn publish(&self) {
        let first = self
            .running
            .iter()
            .copied()
            .find(|&h| self.kind(h) == Kind::Mission);
        IN_MISSION.store(first.is_some(), Ordering::Relaxed);
        MISSION.store(first.unwrap_or(0), Ordering::Relaxed);
        *MISSION_NAME.lock().unwrap_or_else(PoisonError::into_inner) = first.map(|h| self.name(h)).unwrap_or_default();
    }

    fn count(&self, k: Kind) -> usize {
        self.entries.values().filter(|e| e.kind() == k).count()
    }

    /// Tags `hash` by hand (`Unknown` clears the tag), with a name when
    /// one is given.
    pub fn tag(&mut self, hash: u32, kind: Kind, name: Option<&str>) {
        let e = self.slot(hash);
        e.tagged = (kind != Kind::Unknown).then_some(kind);
        if let Some(n) = name {
            e.name = clean_name(n);
        }
        self.dirty = true;
        self.publish();
    }

    /// Names `hash` without judging it; an empty name clears it.
    pub fn rename(&mut self, hash: u32, name: &str) {
        self.slot(hash).name = clean_name(name);
        self.dirty = true;
    }

    /// One script with how it was judged and what it did, for `now`.
    fn detail(&self, h: u32) -> String {
        match self.get(h) {
            Some(e) => format!(
                "{} ({}; {} starts, {} next to a scene, {} min seen)",
                self.label(h),
                e.how(),
                e.starts,
                e.with_scene,
                e.secs / 60
            ),
            None => self.label(h),
        }
    }

    /// The scripts running now: the suspected mission first, then the other
    /// missions, the unknown ones (the ones to name or tag) and a count of
    /// the ambient ones.
    pub fn current(&self) -> String {
        if self.running.is_empty() {
            return "no listing yet".into();
        }
        let of = |k: Kind| -> Vec<u32> { self.running.iter().copied().filter(|&h| self.kind(h) == k).collect() };
        let (missions, unknown, ambient) = (of(Kind::Mission), of(Kind::Unknown), of(Kind::Ambient));
        let mut out = String::new();
        match missions.split_first() {
            Some((first, rest)) => {
                let _ = writeln!(out, "MISSION NOW: {}", self.detail(*first));
                if !rest.is_empty() {
                    let _ = writeln!(out, "other missions running: {}", rest.iter().map(|&h| self.detail(h)).collect::<Vec<_>>().join(", "));
                }
            }
            None => {
                let _ = writeln!(out, "no mission running (as far as the list knows)");
            }
        }
        let named: Vec<String> = unknown.iter().take(NOW_UNKNOWN_MAX).map(|&h| self.label(h)).collect();
        let more = unknown.len().saturating_sub(NOW_UNKNOWN_MAX);
        let _ = writeln!(
            out,
            "unknown ({}): {}{}",
            unknown.len(),
            if named.is_empty() { "none".into() } else { named.join(", ") },
            if more > 0 { format!(" and {more} more") } else { String::new() }
        );
        let _ = writeln!(out, "ambient: {} running", ambient.len());
        let _ = write!(out, "name one: mod coop missions name <hex> <name>; judge one: mod coop missions tag <hex> mission|ambient [name]");
        out
    }

    /// One line on the list as a whole.
    pub fn status(&self) -> String {
        format!(
            "{} scripts known: {} missions, {} ambient, {} unknown; {} running now{}",
            self.entries.len(),
            self.count(Kind::Mission),
            self.count(Kind::Ambient),
            self.count(Kind::Unknown),
            self.running.len(),
            match mission() {
                Some(h) => format!(", in mission {}", self.label(h)),
                None => String::new(),
            }
        )
    }

    // ---- The file.

    /// Reads the file once it can; later calls do nothing. Until it is
    /// read, nothing is written (so a file that can't be read is never
    /// overwritten with this run's counts alone).
    pub fn load(&mut self, dir: &Path) {
        if self.loaded {
            return;
        }
        let path = dir.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                self.loaded = true;
                let (entries, bad) = parse(&text);
                // What this run saw before the file was read stays.
                for (h, e) in entries {
                    let mine = self.slot(h);
                    *mine = merge(e, mine);
                }
                dlog!(
                    Info,
                    "missions",
                    "read {} scripts from {}{}",
                    self.entries.len(),
                    path.display(),
                    if bad > 0 { format!(" ({bad} lines not understood, skipped)") } else { String::new() }
                );
                self.publish();
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.loaded = true;
                dlog!(Info, "missions", "no {FILE} yet: the list starts empty");
            }
            Err(e) => {
                if !std::mem::replace(&mut self.told_read_error, true) {
                    dlog!(Warn, "missions", "could not read {} ({e}): not writing it until it can be read", path.display());
                }
            }
        }
    }

    /// Writes the file when it changed and [`SAVE_EVERY`] has passed since
    /// the last write, or at once with `force`.
    pub fn save(&mut self, dir: &Path, now: Instant, force: bool) {
        if !self.loaded
            || !self.dirty
            || (!force
                && self
                    .saved
                    .is_some_and(|t| now.saturating_duration_since(t) < SAVE_EVERY))
        {
            return;
        }
        let path = dir.join(FILE);
        let tmp = dir.join(format!("{FILE}.tmp"));
        let text = render(&self.entries);
        let wrote = std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(&tmp, text))
            .and_then(|()| std::fs::rename(&tmp, &path));
        self.saved = Some(now);
        match wrote {
            Ok(()) => {
                self.dirty = false;
                dlog!(Debug, "missions", "wrote {} scripts to {}", self.entries.len(), path.display());
            }
            Err(e) => dlog!(Warn, "missions", "could not write {}: {e}", path.display()),
        }
    }
}

/// The file's counts and the run's own, added; the run's tag and name
/// when it set them, else the file's.
fn merge(file: Entry, run: &Entry) -> Entry {
    Entry {
        tagged: run.tagged.or(file.tagged),
        name: if run.name.is_empty() { file.name } else { run.name.clone() },
        starts: file.starts + run.starts,
        with_scene: file.with_scene + run.with_scene,
        boots: file.boots + run.boots,
        secs: file.secs + run.secs,
        known: run.known,
    }
}

/// The kind the game's files give `hash`, `Unknown` when they don't.
fn known_kind(hash: u32) -> Kind {
    crate::script_names::known(hash).map_or(Kind::Unknown, |(_, k)| k)
}

fn clean_name(n: &str) -> String {
    let n: String = n.chars().filter(|c| !c.is_control()).take(NAME_MAX).collect();
    // "  #" starts a comment in the file.
    n.replace("  #", " #").trim().to_owned()
}

/// One line per script:
/// `0x1a2b3c4d kind=auto starts=3 scene=2 boots=0 secs=840 name=...  # mission`
/// (the name last, so it may hold spaces; the judgment after `  #`).
fn render(entries: &BTreeMap<u32, Entry>) -> String {
    let mut out = String::from(
        "# gta6coop: which scripts are missions. kind=auto is the mod's judgment (after the #): the game's files, else what the script did;\n\
         # set kind=mission or kind=ambient (and a name=) by hand, or use `mod coop missions tag <hex> mission|ambient [name]`.\n",
    );
    for (h, e) in entries {
        let _ = write!(
            out,
            "{h:#010x} kind={} starts={} scene={} boots={} secs={}",
            e.tagged.map_or("auto", Kind::word),
            e.starts,
            e.with_scene,
            e.boots,
            e.secs
        );
        if !e.name.is_empty() {
            let _ = write!(out, " name={}", e.name);
        }
        let _ = writeln!(out, "  # {}", e.kind().word());
    }
    out
}

/// The entries in `text`, and how many lines were not understood.
fn parse(text: &str) -> (BTreeMap<u32, Entry>, usize) {
    let mut out = BTreeMap::new();
    let mut bad = 0;
    for line in text.lines() {
        let line = line.split("  #").next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (head, name) = match line.split_once(" name=") {
            Some((h, n)) => (h, Some(n)),
            None => (line, None),
        };
        let mut words = head.split_whitespace();
        let Some(hash) = words.next().and_then(parse_hash).filter(|&h| h != 0) else {
            bad += 1;
            continue;
        };
        let mut e = Entry { name: name.map(clean_name).unwrap_or_default(), ..Entry::default() };
        let mut ok = true;
        for w in words {
            let Some((k, v)) = w.split_once('=') else {
                ok = false;
                continue;
            };
            let small = || v.parse::<u32>().unwrap_or(0);
            match k {
                "kind" => e.tagged = if v == "auto" { None } else { Kind::parse(v).filter(|&k| k != Kind::Unknown) },
                "starts" => e.starts = small(),
                "scene" => e.with_scene = small(),
                "boots" => e.boots = small(),
                "secs" => e.secs = v.parse().unwrap_or(0),
                _ => ok = false,
            }
        }
        if !ok {
            bad += 1;
        }
        out.insert(hash, e);
    }
    (out, bad)
}

/// A hash as hex, with or without `0x`.
pub fn parse_hash(s: &str) -> Option<u32> {
    let s = s.trim();
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    u32::from_str_radix(s, 16).ok()
}

/// `mod coop missions ...`: the words after `missions`.
pub fn command(c: &mut Catalog, rest: &[&str]) -> Result<String, String> {
    let lower: Vec<String> = rest.iter().map(|w| w.to_ascii_lowercase()).collect();
    match lower.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] | ["status"] => Ok(c.status()),
        ["now" | "current"] => Ok(c.current()),
        ["list"] => {
            let mut out = String::new();
            for (h, e) in c.entries.iter().filter(|(_, e)| e.kind() != Kind::Ambient) {
                let _ = writeln!(
                    out,
                    "{} {} ({}): {} starts, {} with a scene, {} min",
                    c.label(*h),
                    e.kind().word(),
                    e.how(),
                    e.starts,
                    e.with_scene,
                    e.secs / 60
                );
            }
            Ok(if out.is_empty() { "no missions or unknown scripts yet".into() } else { out.trim_end().to_owned() })
        }
        ["tag", hex, kind, ..] => {
            let hash = parse_hash(hex)
                .filter(|&h| h != 0)
                .ok_or_else(|| format!("not a script hash: {hex} (hex, like 0x1a2b3c4d)"))?;
            let kind = Kind::parse(kind).ok_or_else(|| format!("{kind}: say mission, ambient or unknown"))?;
            // The name keeps its own case.
            let name = (rest.len() > 3).then(|| rest[3..].join(" "));
            c.tag(hash, kind, name.as_deref());
            dlog!(Info, "missions", "script {} tagged {} by hand", c.label(hash), kind.word());
            Ok(format!("script {} is now {}", c.label(hash), kind.word()))
        }
        ["name", hex, ..] => {
            let hash = parse_hash(hex)
                .filter(|&h| h != 0)
                .ok_or_else(|| format!("not a script hash: {hex} (hex, like 0x1a2b3c4d)"))?;
            // The name keeps its own case; none clears it.
            let name = rest[2..].join(" ");
            c.rename(hash, &name);
            dlog!(Info, "missions", "script {hash:#010x} named {:?} by hand ({})", c.get(hash).map_or("", |e| e.name.as_str()), c.kind(hash).word());
            Ok(if name.trim().is_empty() {
                format!("script {hash:#010x} has no name now")
            } else {
                format!("script {} ({})", c.label(hash), c.kind(hash).word())
            })
        }
        _ => Err("mod coop missions [status | now | list | tag <hex> mission|ambient|unknown [name] | name <hex> [name]]".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, s: u64) -> Instant {
        start + Duration::from_secs(s)
    }

    #[test]
    fn the_first_listing_is_the_boot_and_starts_nothing() {
        let t = Instant::now();
        let mut c = Catalog::default();
        assert!(c.observe(&[1, 2], t).is_empty());
        assert_eq!(c.get(1).unwrap().boots, 1);
        assert_eq!(c.observe(&[1, 2, 3], at(t, 2)), vec![3]);
        assert_eq!(c.get(3).unwrap().starts, 1);
    }

    #[test]
    fn a_start_next_to_a_scene_is_a_mission_either_way_round() {
        let t = Instant::now();
        let mut c = Catalog::default();
        c.observe(&[1], t);
        // Scene first, start after.
        c.scene(at(t, 1));
        c.observe(&[1, 5], at(t, 10));
        assert_eq!(c.kind(5), Kind::Mission);
        // Start first, scene after.
        c.observe(&[1, 5, 6], at(t, 40));
        assert_eq!(c.kind(6), Kind::Unknown);
        c.scene(at(t, 50));
        assert_eq!(c.kind(6), Kind::Mission);
        // Too far apart: no credit.
        c.observe(&[1, 5, 6, 7], at(t, 100));
        c.scene(at(t, 130));
        assert_eq!(c.kind(7), Kind::Unknown);
    }

    #[test]
    fn ambient_needs_two_boots_and_no_scene() {
        let t = Instant::now();
        let mut a = Catalog::default();
        a.observe(&[9], t);
        assert_eq!(a.kind(9), Kind::Unknown);
        let mut b = Catalog { entries: a.entries.clone(), ..Catalog::default() };
        b.observe(&[9], t);
        assert_eq!(b.kind(9), Kind::Ambient);
    }

    #[test]
    fn many_starts_at_once_are_a_new_start_not_missions() {
        let t = Instant::now();
        let mut c = Catalog::default();
        c.observe(&[1], t);
        c.scene(at(t, 1));
        let all: Vec<u32> = (1..=20).collect();
        assert!(c.observe(&all, at(t, 3)).is_empty());
        assert_eq!(c.kind(10), Kind::Unknown);
        assert_eq!(c.get(10).unwrap().boots, 1);
        assert_eq!(c.get(10).unwrap().starts, 0);
    }

    /// `regions`: a world script the guess took for a mission in play.
    const REGIONS: u32 = 0x2f44071a;

    #[test]
    fn the_game_files_beat_the_guess_and_a_tag_beats_both() {
        let intro = crate::script_names::KNOWN.iter().find(|k| k.1 == "introprologue").unwrap().0;
        let t = Instant::now();
        let mut c = Catalog::default();
        c.observe(&[1], t);
        c.scene(at(t, 1));
        c.observe(&[1, REGIONS], at(t, 5));
        assert_eq!(c.kind(REGIONS), Kind::Ambient, "next to a scene, but the files say ambient");
        assert_eq!(c.label(REGIONS), "regions (0x2f44071a)");
        // A known mission is one from its first start, no scene needed.
        c.observe(&[1, REGIONS, intro], at(t, 100));
        assert_eq!(c.kind(intro), Kind::Mission);
        assert_eq!(c.get(intro).unwrap().how(), "known");
        // A hand tag wins; clearing it goes back to the files.
        c.tag(REGIONS, Kind::Mission, None);
        assert_eq!(c.kind(REGIONS), Kind::Mission);
        c.tag(REGIONS, Kind::Unknown, None);
        assert_eq!(c.kind(REGIONS), Kind::Ambient);
        // A hand name wins for the label.
        c.rename(REGIONS, "world");
        assert_eq!(c.label(REGIONS), "world (0x2f44071a)");
    }

    #[test]
    fn the_files_kind_survives_loading_and_is_not_written() {
        let mut c = Catalog::default();
        c.observe(&[REGIONS], Instant::now());
        let text = render(&c.entries);
        let line = text.lines().find(|l| l.starts_with("0x2f44071a")).unwrap();
        assert_eq!(line, "0x2f44071a kind=auto starts=0 scene=0 boots=1 secs=0  # ambient");
        let dir = std::env::temp_dir().join(format!("gta6coop-missions-known-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), &text).unwrap();
        let mut d = Catalog::default();
        d.load(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(d.kind(REGIONS), Kind::Ambient);
        assert_eq!(d.get(REGIONS).unwrap().boots, 1);
    }

    #[test]
    fn one_scene_does_not_make_a_boot_script_a_mission() {
        let mut c = Catalog::default();
        c.entries.insert(3, Entry { boots: 3, starts: 1, with_scene: 1, ..Entry::default() });
        assert_eq!(c.kind(3), Kind::Ambient);
        c.entries.get_mut(&3).unwrap().with_scene = 2;
        assert_eq!(c.kind(3), Kind::Mission);
    }

    #[test]
    fn a_tag_wins_and_names_it() {
        let mut c = Catalog::default();
        c.entries.insert(4, Entry { boots: 5, ..Entry::default() });
        assert_eq!(c.kind(4), Kind::Ambient);
        c.tag(4, Kind::Mission, Some("Heist one"));
        assert_eq!(c.kind(4), Kind::Mission);
        assert_eq!(c.label(4), "Heist one (0x00000004)");
        c.tag(4, Kind::Unknown, None);
        assert_eq!(c.kind(4), Kind::Ambient);
    }

    #[test]
    fn the_file_round_trips() {
        let mut m = BTreeMap::new();
        m.insert(
            0xdead_beef,
            Entry { tagged: Some(Kind::Mission), name: "A name with spaces".into(), starts: 3, with_scene: 2, boots: 0, secs: 840, known: Kind::Unknown },
        );
        m.insert(0x10, Entry { boots: 4, secs: 9000, ..Entry::default() });
        let (back, bad) = parse(&render(&m));
        assert_eq!(bad, 0);
        assert_eq!(back, m);
    }

    #[test]
    fn odd_lines_are_skipped_and_counted() {
        let (e, bad) = parse("# hi\nnope\n0x5 kind=ambient wat\n\n0x6 starts=2\n");
        assert_eq!(bad, 2);
        assert_eq!(e.get(&5).unwrap().tagged, Some(Kind::Ambient));
        assert_eq!(e.get(&6).unwrap().starts, 2);
    }

    #[test]
    fn time_running_adds_up() {
        let t = Instant::now();
        let mut c = Catalog::default();
        c.observe(&[1], t);
        c.observe(&[1, 2], at(t, 2));
        c.observe(&[1, 2], at(t, 4));
        c.observe(&[1, 2], at(t, 6));
        assert_eq!(c.get(2).unwrap().secs, 4);
        assert_eq!(c.get(1).unwrap().secs, 6);
        // A long gap adds only a little.
        c.observe(&[1, 2], at(t, 600));
        assert_eq!(c.get(2).unwrap().secs, 4 + RAN_MAX);
    }

    #[test]
    fn naming_keeps_the_judgment() {
        let mut c = Catalog::default();
        c.entries.insert(0x2a, Entry { tagged: Some(Kind::Mission), ..Entry::default() });
        assert!(command(&mut c, &["name", "0x2A", "The", "Docks"]).is_ok());
        assert_eq!(c.label(0x2a), "The Docks (0x0000002a)");
        assert_eq!(c.kind(0x2a), Kind::Mission);
        // An unknown script can be named too, and stays unknown.
        assert!(command(&mut c, &["name", "77", "maybe", "a", "heist"]).is_ok());
        assert_eq!(c.kind(0x77), Kind::Unknown);
        assert_eq!(c.get(0x77).unwrap().name, "maybe a heist");
        // No name clears it.
        assert!(command(&mut c, &["name", "0x2a"]).is_ok());
        assert_eq!(c.label(0x2a), "0x0000002a");
        assert!(command(&mut c, &["name", "nope", "x"]).is_err());
        assert!(command(&mut c, &["name"]).is_err());
    }

    #[test]
    fn now_puts_the_mission_first() {
        let t = Instant::now();
        let mut c = Catalog::default();
        assert_eq!(c.current(), "no listing yet");
        c.entries.insert(1, Entry { boots: 5, ..Entry::default() });
        let unknown: Vec<u32> = (100..120).collect();
        let mut list = vec![1, 7];
        list.extend(&unknown);
        c.observe(&list, t);
        c.tag(7, Kind::Mission, Some("Heist"));
        let now = c.current();
        let first = now.lines().next().unwrap();
        assert!(first.starts_with("MISSION NOW: Heist (0x00000007) (tagged"), "{first}");
        assert!(now.contains("unknown (20): "), "{now}");
        assert!(now.contains(" and 8 more"), "{now}");
        assert!(now.contains("ambient: 1 running"), "{now}");
        c.tag(7, Kind::Unknown, None);
        assert!(c.current().starts_with("no mission running"));
    }

    #[test]
    fn tag_commands_parse() {
        let mut c = Catalog::default();
        assert!(command(&mut c, &["tag", "0x1F", "mission", "The", "Bank"]).is_ok());
        assert_eq!(c.label(0x1f), "The Bank (0x0000001f)");
        assert!(command(&mut c, &["tag", "zz", "mission"]).is_err());
        assert!(command(&mut c, &["tag", "0x2", "maybe"]).is_err());
    }
}
