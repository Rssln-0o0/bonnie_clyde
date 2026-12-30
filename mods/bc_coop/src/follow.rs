//! The guest follows the host's story: both games list the script threads
//! they run every 2 s, the host sends its list, and the guest compares.
//!
//! A script the host starts that the guest's game does not run is usually a
//! mission: the guest is told once, to stay close or follow the host's save.
//! A script the guest's game starts that the host's does not run may be the
//! guest starting a mission of their own: they are warned. What both ran at
//! the first comparison, or have both run since, is never news, and nor is
//! a difference that lasts under 3 s (scripts flicker).
//!
//! The listing (`SCRIPT_THREAD_ITERATOR_RESET`,
//! `SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID`, `_GET_HASH_OF_THREAD`) is not
//! confirmed in this build: the first answers are logged, and after three
//! listings in a row that make no sense it is not called again.
//!
//! Larp only: strict mode (`mod coop follow strict on`) refuses, on the
//! guest, a script start the host is not running, that was not running at
//! the start, and that the player has not allowed. Under ViceHook (VODKA)
//! the game cannot refuse a script start, so strict mode is not offered.
//!
//! The VODKA path (`follow_strict_vodka` in `settings.txt`, Settings menu;
//! off by default): on the guest, a script that started after the first
//! comparison, that the host's game does not run, that was not running at
//! the start nor has run on both, that was not allowed by hand, and that the
//! mission list judges a **mission** (by hand or by its guess; never an
//! ambient or unknown one) is, after it has run for 3 s:
//! - **log**: only named in the log, as what would be ended;
//! - **exit**: asked to end with `_REQUEST_THREAD_EXIT` on each of its
//!   threads (found with the thread iterator), up to 3 times 10 s apart;
//! - **terminate**: as exit, then `TERMINATE_THREAD` as a last resort.
//!
//! Never while the guest has no player, is in a cutscene, fade, loading
//! screen or the pause menu, nor for 15 s after; never more than one end
//! every 5 s, nor more than 30 a game run. Every step is logged, the native
//! named and the log flushed before each call. Anything odd (a native that
//! can't be called, a script still running after `TERMINATE_THREAD`) turns
//! it off for the game run.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::menu::Ui;
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Result4};

use coop_net::activity;

use crate::debug::{self, dlog};
use crate::feature::{Feature, Frame};
use crate::missions::{self, Kind};

/// Calls native `NAME` and counts the call, and any failure, in the log.
macro_rules! nat {
    ($m:expr, $name:ident, $args:expr) => {
        call($m, n::$name, stringify!($name), $args)
    };
}

fn call(m: &Mod, hash: u64, name: &'static str, args: &Args) -> Option<Result4> {
    let r = m.call(hash, args);
    crate::debug::native(name, r.is_some());
    r
}

const NATIVES: &[(&str, u64)] = &[
    (
        "SCRIPT_THREAD_ITERATOR_RESET",
        n::SCRIPT_THREAD_ITERATOR_RESET,
    ),
    (
        "SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID",
        n::SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID,
    ),
    ("_GET_HASH_OF_THREAD", n::_GET_HASH_OF_THREAD),
    ("_REQUEST_THREAD_EXIT", n::_REQUEST_THREAD_EXIT),
    ("TERMINATE_THREAD", n::TERMINATE_THREAD),
];

/// `follow_strict_vodka` in `settings.txt`: what the guest does about its
/// own mission scripts the host isn't running, where a script start can't
/// be refused (VODKA). Off by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Vodka {
    #[default]
    Off,
    /// Say in the log what would be ended.
    Log,
    /// Ask it to end (`_REQUEST_THREAD_EXIT`).
    Exit,
    /// Ask it to end, then `TERMINATE_THREAD` when it doesn't.
    Terminate,
}

impl Vodka {
    pub const ALL: [Vodka; 4] = [Vodka::Off, Vodka::Log, Vodka::Exit, Vodka::Terminate];
    pub const LABELS: [&'static str; 4] = ["Off", "Log only", "Ask to exit", "Exit, then terminate (save first)"];

    pub fn word(self) -> &'static str {
        match self {
            Vodka::Off => "off",
            Vodka::Log => "log",
            Vodka::Exit => "exit",
            Vodka::Terminate => "terminate",
        }
    }

    pub fn parse(s: &str) -> Option<Vodka> {
        Vodka::ALL.into_iter().find(|v| v.word().eq_ignore_ascii_case(s.trim()))
    }

    pub fn describe(self) -> &'static str {
        match self {
            Vodka::Off => "left alone",
            Vodka::Log => "named in the log only",
            Vodka::Exit => "asked to end (_REQUEST_THREAD_EXIT)",
            Vodka::Terminate => "asked to end, then terminated (TERMINATE_THREAD) as a last resort",
        }
    }
}

/// A script is asked to end at most this often, and this many times.
const EXIT_WAIT: Duration = Duration::from_secs(10);
const EXIT_TRIES: u32 = 3;
/// At most one end (of any script) this often.
const END_EVERY: Duration = Duration::from_secs(5);
/// Nothing is ended for this long after a cutscene, fade, loading screen or
/// pause on the guest.
const CALM_FOR: Duration = Duration::from_secs(15);
/// Ends asked for in one game run before the VODKA path stops.
const MAX_ENDS: u32 = 30;
/// More threads of one script than this is odd: not ended.
const MAX_THREADS_OF_ONE: usize = 4;

/// What is known of one script the guest runs and the host doesn't.
#[derive(Clone, Copy, Debug)]
pub struct Case {
    pub kind: Kind,
    /// The host's game runs it.
    pub host_runs: bool,
    /// Running at the first comparison, or run by both since.
    pub shared: bool,
    /// Allowed by hand (`mod coop follow allow <hex>`).
    pub allowed: bool,
    /// The guest is loading, in a cutscene, fade or pause, or was lately.
    pub busy: bool,
    pub mode: Vodka,
    /// Times it was asked to exit, and how long ago the last ask (or the
    /// terminate) was.
    pub exits: u32,
    pub since_last: Option<Duration>,
    pub terminated: bool,
}

/// What to do about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Never ended, and why.
    Leave(&'static str),
    /// Not now, and why.
    Wait(&'static str),
    /// Name it in the log (mode log).
    Log,
    Exit,
    Terminate,
    /// Asked enough: left running.
    GiveUp,
}

/// The VODKA path's decision for one script. Pure, so it is tested
/// without the game.
pub fn decide(c: &Case) -> End {
    if c.mode == Vodka::Off {
        End::Leave("follow_strict_vodka is off")
    } else if c.kind != Kind::Mission {
        End::Leave("not judged a mission")
    } else if c.host_runs {
        End::Leave("the host runs it")
    } else if c.shared {
        End::Leave("running at the start or run by both")
    } else if c.allowed {
        End::Leave("allowed by hand")
    } else if c.busy {
        End::Wait("loading, a cutscene, fade or pause")
    } else if c.mode == Vodka::Log {
        End::Log
    } else if c.since_last.is_some_and(|d| d < EXIT_WAIT) {
        End::Wait("waiting for it to end")
    } else if c.exits < EXIT_TRIES {
        End::Exit
    } else if c.mode == Vodka::Terminate && !c.terminated {
        End::Terminate
    } else {
        End::GiveUp
    }
}

/// Whether the guest is too busy for a script to be ended: no player, a
/// cutscene or fade, or (from its own sample) loading, a cutscene or the
/// pause menu. No sample counts as busy.
pub fn guest_busy(has_player: bool, local_scene: bool, act: Option<u8>) -> bool {
    !has_player
        || local_scene
        || act.is_none_or(|a| matches!(a, activity::LOADING | activity::CUTSCENE | activity::PAUSED))
}

/// What has been done about one script.
#[derive(Clone, Copy, Debug, Default)]
struct Ending {
    exits: u32,
    last: Option<Instant>,
    terminated: bool,
    logged: bool,
    gave_up: bool,
    /// The last wait logged, so each is logged once.
    waited: Option<&'static str>,
}

/// Walks the thread iterator for the threads of script `want`: their ids.
fn collect_ids(
    mut next: impl FnMut() -> Option<i32>,
    mut hash_of: impl FnMut(i32) -> Option<u32>,
    want: u32,
) -> Result<Vec<i32>, String> {
    let mut out = Vec::new();
    for _ in 0..MAX_THREADS {
        let id = next().ok_or("SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID could not be called")?;
        if id == 0 {
            return Ok(out);
        }
        if hash_of(id).ok_or("_GET_HASH_OF_THREAD could not be called")? == want {
            out.push(id);
        }
    }
    Err(format!("the thread iterator did not end in {MAX_THREADS} steps"))
}

/// The thread ids of script `want` in this game now.
fn threads_of(m: &Mod, want: u32) -> Result<Vec<i32>, String> {
    nat!(m, SCRIPT_THREAD_ITERATOR_RESET, &Args::new())
        .ok_or("SCRIPT_THREAD_ITERATOR_RESET could not be called")?;
    collect_ids(
        || nat!(m, SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID, &Args::new()).map(|r| r.int()),
        |id| nat!(m, _GET_HASH_OF_THREAD, &Args::new().int(id)).map(|r| r.uint()),
        want,
    )
}

/// How often each game lists its scripts (and the host sends its list).
const LIST_EVERY: Duration = Duration::from_secs(2);
/// The most threads one listing walks before it counts as never ending.
const MAX_THREADS: usize = 512;
/// A difference must last this long to be news.
const STEADY_FOR: Duration = Duration::from_secs(3);
/// The host's list is not compared with once it is this old.
const HOST_STALE: Duration = Duration::from_secs(10);
/// Listings in a row that make no sense before listing stops.
const BAD_LISTINGS: u8 = 3;
/// Refusals kept for the log between two steps.
const MAX_REFUSED: usize = 256;

/// Walks the thread iterator: `next` gives the next thread id (0 at the
/// end), `hash_of` a thread's script hash. The hashes sorted and without
/// repeats, or why the listing makes no sense.
fn collect(
    mut next: impl FnMut() -> Option<i32>,
    mut hash_of: impl FnMut(i32) -> Option<u32>,
) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    for ids in 0..MAX_THREADS {
        let id = next().ok_or("SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID could not be called")?;
        if id == 0 {
            if ids == 0 {
                return Err("the thread iterator listed no threads".into());
            }
            if out.is_empty() {
                return Err(format!("all {ids} threads have script hash 0"));
            }
            out.sort_unstable();
            out.dedup();
            return Ok(out);
        }
        let h = hash_of(id).ok_or("_GET_HASH_OF_THREAD could not be called")?;
        if h != 0 {
            out.push(h);
        }
    }
    Err(format!(
        "the thread iterator did not end in {MAX_THREADS} steps"
    ))
}

// This script can persist across many minutes of free roam. Only the exact
// instance seen at session start can carry over. Never change the launch filter.
const RED_INTRO: u32 = 0x7cb678f2;

#[derive(Default)]
struct IntroThreads {
    first: Option<i32>,
    multiple: bool,
}

impl IntroThreads {
    fn record(&mut self, id: i32, hash: u32) {
        if hash == RED_INTRO && self.first.replace(id).is_some() {
            self.multiple = true;
        }
    }

    fn single(&self) -> Option<i32> {
        self.first.filter(|&id| id > 0 && !self.multiple)
    }
}

fn list_threads(m: &Mod, intro: &mut IntroThreads) -> Result<Vec<u32>, String> {
    nat!(m, SCRIPT_THREAD_ITERATOR_RESET, &Args::new())
        .ok_or("SCRIPT_THREAD_ITERATOR_RESET could not be called")?;
    collect(
        || nat!(m, SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID, &Args::new()).map(|r| r.int()),
        |id| {
            let hash = nat!(m, _GET_HASH_OF_THREAD, &Args::new().int(id))?.uint();
            intro.record(id, hash);
            Some(hash)
        },
    )
}

/// Lists this game's scripts every [`LIST_EVERY`], and stops for good when
/// the listing keeps making no sense.
#[derive(Default)]
struct Lister {
    carried_intro: Option<i32>,
    last: Option<Instant>,
    /// The first listing has been logged.
    told: bool,
    /// Listings in a row that made no sense.
    bad: u8,
    /// Why listing stopped, once it has.
    off: Option<String>,
    /// Listings that worked.
    good: u32,
}

impl Lister {
    fn observe_intro(&mut self, current: Option<i32>, initial: bool) {
        if initial {
            self.carried_intro = current;
            if let Some(id) = current {
                dlog!(Info, "roam", "billionaireredintro already present at session start, thread {id}");
            }
        } else if self.carried_intro.is_some() && current != self.carried_intro {
            self.carried_intro = None;
            dlog!(Info, "roam", "initial billionaireredintro thread lost or changed, restoring full guard");
        }
    }

    fn carried(&self, hash: u32, catalog: &missions::Catalog) -> bool {
        hash == RED_INTRO && self.carried_intro.is_some()
            && catalog.get(hash).is_none_or(|entry| entry.tagged.is_none())
    }

    /// A new listing, when one is due and the listing still works.
    fn list(&mut self, m: &Mod, now: Instant) -> Option<Vec<u32>> {
        if self.off.is_some()
            || self
                .last
                .is_some_and(|t| now.duration_since(t) < LIST_EVERY)
        {
            return None;
        }
        self.last = Some(now);
        let mut intro = IntroThreads::default();
        let result = list_threads(m, &mut intro);
        self.observe_intro(result.is_ok().then(|| intro.single()).flatten(), false);
        match result {
            Ok(list) => {
                if !self.told {
                    self.told = true;
                    let first: Vec<String> =
                        list.iter().take(8).map(|h| format!("{h:#010x}")).collect();
                    dlog!(
                        Info,
                        "follow",
                        "script thread listing works: {} scripts ({} ...) (not yet confirmed in this build)",
                        list.len(),
                        first.join(", ")
                    );
                }
                self.bad = 0;
                self.good += 1;
                Some(list)
            }
            Err(why) => {
                self.bad += 1;
                dlog!(
                    Warn,
                    "follow",
                    "script thread listing made no sense ({}/{BAD_LISTINGS}): {why}",
                    self.bad
                );
                if self.bad >= BAD_LISTINGS {
                    dlog!(
                        Warn,
                        "follow",
                        "no longer listing scripts: following the host's story is off for this game session"
                    );
                    self.off = Some(why);
                }
                None
            }
        }
    }
}

/// A difference worth telling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum News {
    /// The host started a script this game does not run.
    HostStarted(u32),
    /// This game started a script the host does not run.
    GuestStarted(u32),
}

/// One side's new differences: since when each has been seen, and which
/// were told (once per appearance).
#[derive(Default)]
struct Side {
    since: HashMap<u32, Instant>,
    told: BTreeSet<u32>,
}

impl Side {
    /// Takes the differences now; the ones steady for [`STEADY_FOR`] and not
    /// yet told.
    fn update(&mut self, now_diff: &BTreeSet<u32>, now: Instant) -> Vec<u32> {
        self.since.retain(|h, _| now_diff.contains(h));
        self.told.retain(|h| now_diff.contains(h));
        let mut out = Vec::new();
        for &h in now_diff {
            let at = *self.since.entry(h).or_insert(now);
            if now.saturating_duration_since(at) >= STEADY_FOR && self.told.insert(h) {
                out.push(h);
            }
        }
        out
    }
}

/// The comparison of the host's scripts with the guest's.
#[derive(Default)]
struct Tracker {
    /// Learned at the first comparison.
    learned: bool,
    /// What each side ran at the first comparison.
    host_base: BTreeSet<u32>,
    guest_base: BTreeSet<u32>,
    /// Scripts both sides have run at some comparison: never news.
    common: BTreeSet<u32>,
    /// The last lists compared.
    host: BTreeSet<u32>,
    guest: BTreeSet<u32>,
    host_side: Side,
    guest_side: Side,
}

impl Tracker {
    /// Compares the latest lists; what is news now.
    fn compare(&mut self, host: &[u32], guest: &[u32], now: Instant) -> Vec<News> {
        self.host = host.iter().copied().collect();
        self.guest = guest.iter().copied().collect();
        self.common
            .extend(self.host.intersection(&self.guest).copied());
        if !self.learned {
            self.learned = true;
            self.host_base = self.host.clone();
            self.guest_base = self.guest.clone();
            return Vec::new();
        }
        let (host_new, guest_new) = (self.new_host_only(), self.new_guest_only());
        let mut out: Vec<News> = self
            .host_side
            .update(&host_new, now)
            .into_iter()
            .map(News::HostStarted)
            .collect();
        out.extend(
            self.guest_side
                .update(&guest_new, now)
                .into_iter()
                .map(News::GuestStarted),
        );
        out
    }

    /// Scripts only the host runs, started since the first comparison.
    fn new_host_only(&self) -> BTreeSet<u32> {
        self.host
            .difference(&self.guest)
            .filter(|h| !self.common.contains(h) && !self.host_base.contains(h))
            .copied()
            .collect()
    }

    /// Scripts only the guest runs, started since the first comparison.
    fn new_guest_only(&self) -> BTreeSet<u32> {
        self.guest
            .difference(&self.host)
            .filter(|h| !self.common.contains(h) && !self.guest_base.contains(h))
            .copied()
            .collect()
    }

    /// Scripts that are never refused in strict mode: the guest's at the
    /// start, and what both have run.
    fn known(&self) -> BTreeSet<u32> {
        self.guest_base.union(&self.common).copied().collect()
    }
}

/// What strict mode decides with, shared with the script-start filter
/// (which runs inside the game's script update, so calls no natives).
struct Strict {
    blocked: Option<BTreeSet<u32>>,
    on: bool,
    /// The host's latest list, while there is a fresh one (guest only).
    host: Option<BTreeSet<u32>>,
    known: BTreeSet<u32>,
    allowed: BTreeSet<u32>,
    /// Refused since the last step, for the log.
    refused: Vec<u32>,
    refusals: u32,
}

static STRICT: Mutex<Strict> = Mutex::new(Strict {
    blocked: None,
    on: false,
    host: None,
    known: BTreeSet::new(),
    allowed: BTreeSet::new(),
    refused: Vec::new(),
    refusals: 0,
});
/// The filter is registered with the game (once: it stays until unload).
static REGISTERED: AtomicBool = AtomicBool::new(false);

fn strict() -> MutexGuard<'static, Strict> {
    STRICT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether strict mode lets script `hash` start. Everything starts while it
/// is off or there is no fresh host list (hosting, not connected, the
/// host's listing broken).
fn may_start(
    hash: u32,
    on: bool,
    host: Option<&BTreeSet<u32>>,
    known: &BTreeSet<u32>,
    allowed: &BTreeSet<u32>,
) -> bool {
    let Some(host) = host.filter(|_| on) else {
        return true;
    };
    host.contains(&hash) || known.contains(&hash) || allowed.contains(&hash)
}

/// The script-start filter.
fn filter(hash: u32) -> bool {
    // Never wait in the game's script update: allow when busy.
    let Ok(mut s) = STRICT.try_lock() else {
        return true;
    };
    let ok = match &s.blocked {
        Some(set) => !set.contains(&hash) || s.allowed.contains(&hash),
        None => may_start(hash, s.on, s.host.as_ref(), &s.known, &s.allowed),
    };
    if !ok {
        s.refusals += 1;
        if s.refused.len() < MAX_REFUSED {
            s.refused.push(hash);
        }
    }
    ok
}

/// A hash typed by the player: hex, with or without `0x`.
fn parse_hash(s: &str) -> Option<u32> {
    let s = s.trim();
    let s = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u32::from_str_radix(s, 16).ok()
}

fn hex_list(set: &BTreeSet<u32>) -> String {
    if set.is_empty() {
        "none".into()
    } else {
        set.iter()
            .map(|h| format!("{h:#010x}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Default)]
pub struct Follow {
    /// On-screen notices when a script starts in one game only (off by
    /// default: the mission channel already tells the host's missions, and
    /// unknown scripts show as hex). The log has them either way.
    notices: bool,
    lister: Lister,
    guarded_script: Option<u32>,
    tracker: Tracker,
    /// Host: the round last sent.
    round: u32,
    /// Guest: the host's round last seen, and when it changed.
    host_round: Option<u32>,
    host_at: Option<Instant>,
    /// Logged once each: no host list yet, the host's list went stale.
    told_waiting: bool,
    told_stale: bool,
    /// Strict mode asked for: register the filter at the next step.
    want_filter: bool,
    host_started: u32,
    guest_started: u32,
    /// Which scripts are missions (see `missions.rs`), learned from this
    /// game's own listings, connected or not.
    catalog: missions::Catalog,
    /// When a cutscene or fade was last looked for while not connected.
    scene_checked: Option<Instant>,
    /// `follow_strict_vodka`, as last read from the settings.
    vodka: Vodka,
    /// Why the VODKA path is off for the game run, once it is.
    vodka_off: Option<String>,
    /// The guest's own scripts it is dealing with.
    ending: BTreeMap<u32, Ending>,
    /// When anything was last ended, and when the guest was last busy.
    last_end: Option<Instant>,
    busy_at: Option<Instant>,
    /// What it has done this game run.
    would_end: u32,
    exits_asked: u32,
    terminates: u32,
    ended_after: u32,
    /// The natives whose first answer has been logged.
    told_exit: bool,
    told_terminate: bool,
}

/// How often a cutscene or fade is looked for while not connected.
const SCENE_CHECK_EVERY: Duration = Duration::from_millis(500);

/// Only selected story chains and explicit player tags. Proximity to a
/// cutscene is not evidence enough to interrupt an open-world encounter.
fn story_set(catalog: &missions::Catalog) -> BTreeSet<u32> {
    let mut blocked = BTreeSet::new();
    for &(hash, name, kind) in crate::script_names::KNOWN {
        if kind == Kind::Mission && ["intro", "airportheist", "bankheist", "billionaire", "finalchapter", "finalecontinue"]
            .iter().any(|prefix| name.starts_with(*prefix))
        {
            blocked.insert(hash);
        }
    }
    for (&hash, entry) in &catalog.entries {
        match entry.tagged {
            Some(Kind::Mission) => { blocked.insert(hash); }
            Some(_) => { blocked.remove(&hash); }
            None => {}
        }
    }
    blocked
}

impl Follow {
    pub fn begin_roam(&mut self, m: &Mod) {
        self.lister.last = None;
        self.lister.carried_intro = None;
        if self.lister.off.is_none() {
            let mut intro = IntroThreads::default();
            match list_threads(m, &mut intro) {
                Ok(_) => self.lister.observe_intro(intro.single(), true),
                Err(why) => dlog!(Warn, "roam", "no initial script snapshot: {why}"),
            }
        }
    }

    pub fn release_roam_guard(&self) {
        strict().blocked = None;
    }

    /// No result between scans. Never close the connection or kill a script.
    pub fn free_roam_step(&mut self, m: &Mod, scene: bool) -> Option<crate::roam::Guard> {
        use crate::roam::Guard;
        let now = Instant::now();
        let first = strict().blocked.is_none();
        if first {
            self.catalog.load(&m.data_dir());
            self.want_filter = true;
            self.register(m);
            self.lister.last = None;
        }
        if self.log_refusals() {
            m.notify("Story missions are unsupported in co-op. Mission start blocked.", 8000);
        }
        let mine = self.lister.list(m, now);
        if first || mine.is_some() {
            let blocked = story_set(&self.catalog);
            strict().blocked = Some(blocked);
        }
        if self.lister.off.is_some() {
            return Some(Guard::Unavailable);
        }
        let mine = mine?;
        self.learn(m, scene, Some(&mine), now);
        let s = strict();
        let running = mine.iter().copied().find(|h| {
            s.blocked.as_ref().is_some_and(|b| b.contains(h)) && !s.allowed.contains(h)
                && !self.lister.carried(*h, &self.catalog)
        });
        drop(s);
        if let Some(h) = running && self.guarded_script != Some(h) {
            dlog!(Info, "roam", "sync paused for story script {}", self.catalog.label(h));
        }
        self.guarded_script = running;
        Some(if running.is_some() { Guard::Story } else { Guard::Clear })
    }

    /// Feeds this game's listing (and whether a cutscene or fade is on) to
    /// the mission list, and writes it now and then.
    fn learn(&mut self, m: &Mod, scene: bool, mine: Option<&[u32]>, now: Instant) {
        if scene {
            self.catalog.scene(now);
        }
        if let Some(mine) = mine {
            let dir = m.data_dir();
            self.catalog.load(&dir);
            self.catalog.observe(mine, now);
            self.catalog.save(&dir, now, false);
        }
    }

    fn host_step(&mut self, f: &Frame, mine: &[u32]) {
        self.round = self.round.wrapping_add(1);
        f.session.send_scripts(self.round, mine);
        if self.round == 1 {
            dlog!(
                Info,
                "follow",
                "sending this game's {} scripts to the guest every 2 s",
                mine.len()
            );
        }
    }

    fn guest_step(&mut self, m: &Mod, f: &Frame, mine: &[u32], now: Instant) {
        let host = f.session.host_scripts().filter(|(_, l)| !l.is_empty());
        let Some((round, host)) = host else {
            if !self.told_waiting {
                self.told_waiting = true;
                dlog!(
                    Info,
                    "follow",
                    "no script list from the host yet (an older host, or its listing does not work)"
                );
            }
            strict().host = None;
            return;
        };
        if self.host_round != Some(round) {
            self.host_round = Some(round);
            self.host_at = Some(now);
            self.told_stale = false;
        }
        if self
            .host_at
            .is_some_and(|t| now.saturating_duration_since(t) > HOST_STALE)
        {
            if !self.told_stale {
                self.told_stale = true;
                dlog!(
                    Info,
                    "follow",
                    "the host's script list (round {round}) is over {} s old: not comparing",
                    HOST_STALE.as_secs()
                );
            }
            strict().host = None;
            return;
        }
        let first = !self.tracker.learned;
        let news = self.tracker.compare(&host, mine, now);
        if first {
            dlog!(
                Info,
                "follow",
                "baseline: host runs {}, this game {}, both {}; only the host: {}; only this game: {}",
                self.tracker.host_base.len(),
                self.tracker.guest_base.len(),
                self.tracker.common.len(),
                hex_list(
                    &self
                        .tracker
                        .host_base
                        .difference(&self.tracker.guest_base)
                        .copied()
                        .collect()
                ),
                hex_list(
                    &self
                        .tracker
                        .guest_base
                        .difference(&self.tracker.host_base)
                        .copied()
                        .collect()
                ),
            );
        }
        {
            let mut s = strict();
            s.host = Some(self.tracker.host.clone());
            s.known = self.tracker.known();
        }
        let name = f.partner.name.as_str();
        for n in news {
            match n {
                News::HostStarted(h) => {
                    self.host_started += 1;
                    let (kind, label) = (self.catalog.kind(h), self.catalog.label(h));
                    dlog!(
                        Info,
                        "follow",
                        "{name} started script {label}, which this game does not run ({})",
                        kind.word()
                    );
                    match kind {
                        Kind::Mission if self.notices => m.notify(&format!("co-op: {name} started a mission ({label}): stay close / follow {name}'s save"), 8000),
                        Kind::Unknown if self.notices => m.notify(&format!("co-op: {name} started something you don't have running (script {label}): stay close / follow {name}'s save"), 8000),
                        _ => {}
                    }
                }
                News::GuestStarted(h) => {
                    self.guest_started += 1;
                    let (kind, label) = (self.catalog.kind(h), self.catalog.label(h));
                    dlog!(
                        Info,
                        "follow",
                        "this game started script {label}, which {name}'s does not run ({})",
                        kind.word()
                    );
                    match kind {
                        Kind::Mission if self.notices => m.notify(&format!("co-op: you started a mission {name} isn't in ({label})"), 8000),
                        Kind::Unknown if self.notices => m.notify(&format!("co-op: you started something {name} isn't running (script {label})"), 8000),
                        _ => {}
                    }
                }
            }
        }
        self.vodka_step(m, mine, now);
    }

    /// The VODKA path: see the module's doc and [`decide`].
    fn vodka_step(&mut self, m: &Mod, mine: &[u32], now: Instant) {
        if self.vodka == Vodka::Off || self.vodka_off.is_some() {
            self.ending.clear();
            return;
        }
        let running: BTreeSet<u32> = mine.iter().copied().collect();
        // What ended since: the answer to an ask.
        let gone: Vec<u32> = self.ending.keys().copied().filter(|h| !running.contains(h)).collect();
        for h in gone {
            let Some(e) = self.ending.remove(&h) else { continue };
            if e.exits > 0 || e.terminated {
                self.ended_after += 1;
                let label = self.catalog.label(h);
                let ago = e.last.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
                dlog!(
                    Info,
                    "follow",
                    "vodka: script {label} ended {ago:.0} s after {} (after {} exit asks): that native works in this build",
                    if e.terminated { "TERMINATE_THREAD" } else { "_REQUEST_THREAD_EXIT" },
                    e.exits
                );
                m.notify(&format!("co-op: ended your own mission {label} (the host isn't in it)"), 6000);
            }
        }
        let busy = self.busy_at.is_some_and(|t| now.saturating_duration_since(t) < CALM_FOR);
        let known = self.tracker.known();
        let allowed = strict().allowed.clone();
        let steady: Vec<u32> = self
            .tracker
            .new_guest_only()
            .into_iter()
            .filter(|h| {
                self.tracker
                    .guest_side
                    .since
                    .get(h)
                    .is_some_and(|t| now.saturating_duration_since(*t) >= STEADY_FOR)
            })
            .chain(self.ending.keys().copied().filter(|h| running.contains(h)))
            .collect::<BTreeSet<u32>>()
            .into_iter()
            .collect();
        for h in steady {
            let e = self.ending.get(&h).copied().unwrap_or_default();
            let kind = self.catalog.kind(h);
            let case = Case {
                kind,
                host_runs: self.tracker.host.contains(&h),
                shared: known.contains(&h),
                allowed: allowed.contains(&h),
                busy,
                mode: self.vodka,
                exits: e.exits,
                since_last: e.last.map(|t| now.saturating_duration_since(t)),
                terminated: e.terminated,
            };
            let label = self.catalog.label(h);
            match decide(&case) {
                End::Leave(why) => {
                    if self.ending.remove(&h).is_some() {
                        dlog!(Info, "follow", "vodka: leaving script {label} alone now: {why}");
                    }
                }
                End::Wait(why) => {
                    let e = self.ending.entry(h).or_default();
                    if e.waited != Some(why) {
                        e.waited = Some(why);
                        dlog!(Debug, "follow", "vodka: script {label} (mission, not run by the host): not now, {why}");
                    }
                }
                End::Log => {
                    let e = self.ending.entry(h).or_default();
                    if !std::mem::replace(&mut e.logged, true) {
                        self.would_end += 1;
                        dlog!(Info, "follow", "vodka (log only): would end your own mission script {label}: the host isn't running it (set follow_strict_vodka exit to end it)");
                    }
                }
                End::GiveUp => {
                    if e.terminated {
                        self.vodka_switch_off(format!("script {label} still runs {} s after TERMINATE_THREAD", EXIT_WAIT.as_secs()));
                        return;
                    }
                    let e = self.ending.entry(h).or_default();
                    if !std::mem::replace(&mut e.gave_up, true) {
                        dlog!(Info, "follow", "vodka: script {label} still runs after {} exit asks: left running (follow_strict_vodka terminate would end it)", e.exits);
                        m.notify(&format!("co-op: your own mission {label} would not end: leave it by hand"), 8000);
                    }
                }
                how @ (End::Exit | End::Terminate) => {
                    if self.last_end.is_some_and(|t| now.saturating_duration_since(t) < END_EVERY) {
                        continue;
                    }
                    if self.exits_asked + self.terminates >= MAX_ENDS {
                        self.vodka_switch_off(format!("{MAX_ENDS} ends asked for this game run"));
                        return;
                    }
                    self.last_end = Some(now);
                    let terminate = how == End::Terminate;
                    match self.end_script(m, h, &label, terminate, e.exits + 1) {
                        Err(why) => {
                            self.vodka_switch_off(why);
                            return;
                        }
                        Ok(0) => {
                            dlog!(Info, "follow", "vodka: script {label} has no thread now (it ended)");
                        }
                        Ok(_) => {
                            let e = self.ending.entry(h).or_default();
                            e.last = Some(now);
                            e.waited = None;
                            if terminate {
                                e.terminated = true;
                                self.terminates += 1;
                            } else {
                                e.exits += 1;
                                self.exits_asked += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    /// Asks each thread of script `h` to end (or terminates it). The
    /// threads it was asked of, or why the game's answers make no sense.
    fn end_script(&mut self, m: &Mod, h: u32, label: &str, terminate: bool, attempt: u32) -> Result<usize, String> {
        let ids = threads_of(m, h)?;
        if ids.len() > MAX_THREADS_OF_ONE {
            return Err(format!("script {label} has {} threads (more than {MAX_THREADS_OF_ONE}): not ending it", ids.len()));
        }
        let name = if terminate { "TERMINATE_THREAD" } else { "_REQUEST_THREAD_EXIT" };
        for &id in &ids {
            dlog!(
                Info,
                "follow",
                "vodka: about to call {name}({id}) on your own mission script {label} ({}): the host isn't running it",
                if terminate { "last resort".to_owned() } else { format!("ask {attempt}/{EXIT_TRIES}") }
            );
            debug::flush();
            let r = if terminate {
                nat!(m, TERMINATE_THREAD, &Args::new().int(id))
            } else {
                nat!(m, _REQUEST_THREAD_EXIT, &Args::new().int(id))
            };
            if r.is_none() {
                return Err(format!("{name} could not be called"));
            }
            let told = if terminate { &mut self.told_terminate } else { &mut self.told_exit };
            if !std::mem::replace(told, true) {
                dlog!(Info, "follow", "vodka: {name} ran (not yet confirmed in this build: whether the script ends shows in the next listings)");
            }
        }
        Ok(ids.len())
    }

    fn vodka_switch_off(&mut self, why: String) {
        dlog!(Warn, "follow", "vodka: {why}: no longer ending scripts this game run");
        self.vodka_off = Some(why);
        self.ending.clear();
    }

    fn vodka_status(&self) -> String {
        match &self.vodka_off {
            Some(why) => format!("vodka {} but off for this run ({why})", self.vodka.word()),
            None => format!(
                "vodka {}: would end {}, exit asks {}, terminates {}, ended after an ask {}",
                self.vodka.word(),
                self.would_end,
                self.exits_asked,
                self.terminates,
                self.ended_after
            ),
        }
    }

    /// Logs the strict-mode refusals since the last step.
    fn log_refusals(&self) -> bool {
        let refused = std::mem::take(&mut strict().refused);
        let any = !refused.is_empty();
        for h in refused {
            dlog!(
                Info,
                "follow",
                "session script filter refused {h:#010x}"
            );
        }
        any
    }

    /// Registers the script-start filter once strict mode is asked for.
    fn register(&mut self, m: &Mod) {
        if !std::mem::take(&mut self.want_filter) || !crate::runtime::script_filter() {
            return;
        }
        if !REGISTERED.swap(true, Ordering::SeqCst) {
            m.on_script_start(filter);
            dlog!(
                Info,
                "follow",
                "strict mode: script-start filter registered"
            );
        }
    }

    fn status(&self) -> String {
        let s = strict();
        let mode = if !crate::runtime::script_filter() {
            "unavailable on this loader".to_owned()
        } else {
            format!(
                "{} ({} allowed by hand, {} refused)",
                if s.on { "on" } else { "off" },
                s.allowed.len(),
                s.refusals
            )
        };
        format!(
            "{}; host lists {}, this game {}; new host-only now {}, guest-only now {}; told host-started {}, guest-started {}; strict {mode}; {}; missions: {}",
            match &self.lister.off {
                Some(why) => format!("listing off ({why})"),
                None if self.lister.good == 0 => "listing not yet working".into(),
                None => format!("{} listings", self.lister.good),
            },
            self.tracker.host.len(),
            self.tracker.guest.len(),
            self.tracker.new_host_only().len(),
            self.tracker.new_guest_only().len(),
            self.host_started,
            self.guest_started,
            self.vodka_status(),
            self.catalog.status(),
        )
    }

    fn list(&self) -> String {
        let t = &self.tracker;
        if !t.learned {
            return "no comparison yet (needs both games' lists while connected as the guest)"
                .into();
        }
        let host_only: BTreeSet<u32> = t.host.difference(&t.guest).copied().collect();
        let guest_only: BTreeSet<u32> = t.guest.difference(&t.host).copied().collect();
        let old = |set: &BTreeSet<u32>, base: &BTreeSet<u32>| -> BTreeSet<u32> {
            set.iter()
                .filter(|h| base.contains(h) || t.common.contains(h))
                .copied()
                .collect()
        };
        format!(
            "host-only, new: {}\nhost-only, since the start: {}\nguest-only, new: {}\nguest-only, since the start: {}",
            hex_list(&t.new_host_only()),
            hex_list(&old(&host_only, &t.host_base)),
            hex_list(&t.new_guest_only()),
            hex_list(&old(&guest_only, &t.guest_base)),
        )
    }
}

impl Feature for Follow {
    fn name(&self) -> &'static str {
        "follow"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        self.register(m);
        self.log_refusals();
        let now = Instant::now();
        if self.vodka != f.settings.follow_strict_vodka {
            self.vodka = f.settings.follow_strict_vodka;
            dlog!(Info, "follow", "follow_strict_vodka {}: as the guest, your own mission scripts the host isn't running are {}", self.vodka.word(), self.vodka.describe());
        }
        if guest_busy(f.me.is_some(), f.local_scene, f.me_state.map(|s| s.activity)) {
            self.busy_at = Some(now);
        }
        let mine = self.lister.list(m, now);
        self.learn(m, f.local_scene, mine.as_deref(), now);
        let mine = mine?;
        if f.hosting {
            self.host_step(f, &mine);
        } else {
            self.guest_step(m, f, &mine, now);
        }
        None
    }

    fn idle(&mut self, m: &Mod, _me: Option<Guid>) {
        strict().blocked = None;
        let now = Instant::now();
        let scene = self
            .scene_checked
            .is_none_or(|t| now.saturating_duration_since(t) >= SCENE_CHECK_EVERY)
            && {
                self.scene_checked = Some(now);
                crate::world::watching_scene(m)
            };
        let mine = self.lister.list(m, now);
        self.learn(m, scene, mine.as_deref(), now);
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        let (first, rest) = words.split_first()?;
        if first.eq_ignore_ascii_case("missions") {
            return Some(missions::command(&mut self.catalog, rest));
        }
        if !first.eq_ignore_ascii_case("follow") {
            return None;
        }
        let rest: Vec<String> = rest.iter().map(|w| w.to_ascii_lowercase()).collect();
        let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
        Some(match rest.as_slice() {
            [] | ["status"] => Ok(self.status()),
            ["list"] => Ok(self.list()),
            ["notices", on @ ("on" | "off")] => {
                self.notices = *on == "on";
                Ok(format!("notices when a script starts in one game only: {on}"))
            }
            ["strict", on @ ("on" | "off")] => {
                let on = *on == "on";
                if on && !crate::runtime::script_filter() {
                    Err("strict mode is unavailable on this loader: the game cannot refuse a script start there; the host's new scripts are still watched and told. See follow_strict_vodka in settings.txt (Settings > Experimental probes)".into())
                } else {
                    strict().on = on;
                    self.want_filter |= on;
                    dlog!(
                        Info,
                        "follow",
                        "strict mode {}",
                        if on { "on" } else { "off" }
                    );
                    Ok(if on {
                        "strict: as the guest, script starts the host isn't running are refused (allow one with `mod coop follow allow <hex>`)".into()
                    } else {
                        "strict mode off".into()
                    })
                }
            }
            ["allow", hex] => match parse_hash(hex) {
                Some(h) if h != 0 => {
                    strict().allowed.insert(h);
                    dlog!(Info, "follow", "script {h:#010x} allowed by hand");
                    Ok(format!("script {h:#010x} may start"))
                }
                _ => Err(format!("not a script hash: {hex} (hex, like 0x1a2b3c4d)")),
            },
            _ => Err("mod coop follow [status | list | strict on|off | allow <hex>]".into()),
        })
    }

    fn reset(&mut self, m: &Mod, _me: Option<Guid>) {
        strict().blocked = None;
        strict().host = None;
        self.catalog.save(&m.data_dir(), Instant::now(), true);
        let (lister, want_filter, host_started, guest_started, catalog) = (
            std::mem::take(&mut self.lister),
            self.want_filter,
            self.host_started,
            self.guest_started,
            std::mem::take(&mut self.catalog),
        );
        let (vodka, vodka_off, would_end, exits_asked, terminates, ended_after, told_exit, told_terminate) = (
            self.vodka,
            self.vodka_off.take(),
            self.would_end,
            self.exits_asked,
            self.terminates,
            self.ended_after,
            self.told_exit,
            self.told_terminate,
        );
        *self = Follow {
            lister,
            want_filter,
            host_started,
            guest_started,
            catalog,
            vodka,
            vodka_off,
            would_end,
            exits_asked,
            terminates,
            ended_after,
            told_exit,
            told_terminate,
            ..Follow::default()
        };
    }

    fn natives(&self) -> &'static [(&'static str, u64)] {
        NATIVES
    }

    fn experimental(&self) -> bool {
        true
    }

    fn menu(&mut self, ui: &mut Ui, _connected: bool) {
        if ui.toggle("Notices when a script starts in one game", &mut self.notices) {
            dlog!(Info, "follow", "script notices {}", if self.notices { "on" } else { "off" });
        }
    }

    fn kept(&self) -> Vec<(&'static str, String)> {
        vec![("follow_notices", self.notices.to_string())]
    }

    fn restore(&mut self, key: &str, value: &str) {
        if key == "follow_notices" {
            self.notices = value == "true";
        }
    }

    fn describe(&self) -> String {
        self.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(v: &[u32]) -> BTreeSet<u32> {
        v.iter().copied().collect()
    }

    /// A listing of these ids and hashes.
    fn run(threads: &[(i32, u32)]) -> Result<Vec<u32>, String> {
        let mut it = threads.iter().map(|t| t.0).chain(std::iter::once(0));
        collect(
            || it.next(),
            |id| threads.iter().find(|t| t.0 == id).map(|t| t.1),
        )
    }

    #[test]
    fn a_listing_is_sorted_without_repeats_or_zeros() {
        assert_eq!(run(&[(5, 30), (6, 10), (7, 30), (8, 0)]), Ok(vec![10, 30]));
    }

    #[test]
    fn nonsense_listings_are_errors() {
        assert!(run(&[]).is_err(), "no threads");
        assert!(run(&[(1, 0), (2, 0)]).is_err(), "only zero hashes");
        assert!(collect(|| Some(7), |_| Some(1)).is_err(), "never ends");
        assert!(collect(|| None, |_| Some(1)).is_err(), "cannot be called");
        assert!(
            collect(|| Some(7), |_| None).is_err(),
            "hash cannot be called"
        );
    }

    #[test]
    fn the_first_comparison_is_the_baseline() {
        let t0 = Instant::now();
        let mut t = Tracker::default();
        assert!(t.compare(&[1, 2, 3], &[1, 2, 4], t0).is_empty());
        // What differed at the start stays quiet.
        assert!(
            t.compare(&[1, 2, 3], &[1, 2, 4], t0 + STEADY_FOR * 2)
                .is_empty()
        );
        assert_eq!(t.known(), set(&[1, 2, 4]));
    }

    #[test]
    fn a_new_host_script_is_told_once_after_it_settles() {
        let t0 = Instant::now();
        let s = Duration::from_secs(1);
        let mut t = Tracker::default();
        t.compare(&[1, 2], &[1, 2], t0);
        assert!(
            t.compare(&[1, 2, 9], &[1, 2], t0 + 2 * s).is_empty(),
            "too fresh"
        );
        assert_eq!(
            t.compare(&[1, 2, 9], &[1, 2], t0 + 5 * s),
            vec![News::HostStarted(9)]
        );
        assert!(
            t.compare(&[1, 2, 9], &[1, 2], t0 + 7 * s).is_empty(),
            "told once"
        );
        // It ends, and starts again later: news again.
        t.compare(&[1, 2], &[1, 2], t0 + 9 * s);
        t.compare(&[1, 2, 9], &[1, 2], t0 + 11 * s);
        assert_eq!(
            t.compare(&[1, 2, 9], &[1, 2], t0 + 14 * s),
            vec![News::HostStarted(9)]
        );
    }

    #[test]
    fn a_flicker_is_never_told() {
        let t0 = Instant::now();
        let s = Duration::from_secs(1);
        let mut t = Tracker::default();
        t.compare(&[1], &[1], t0);
        t.compare(&[1, 9], &[1], t0 + 2 * s);
        t.compare(&[1], &[1], t0 + 4 * s);
        assert!(
            t.compare(&[1, 9], &[1], t0 + 6 * s).is_empty(),
            "the clock starts again after a gap"
        );
    }

    #[test]
    fn a_guest_script_the_host_lacks_is_a_warning() {
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.compare(&[1], &[1], t0);
        t.compare(&[1], &[1, 7], t0);
        assert_eq!(
            t.compare(&[1], &[1, 7], t0 + STEADY_FOR),
            vec![News::GuestStarted(7)]
        );
    }

    #[test]
    fn what_both_have_run_is_never_news() {
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.compare(&[1], &[1], t0);
        // Both start 5 (the guest followed); then the guest's ends first.
        t.compare(&[1, 5], &[1, 5], t0);
        assert!(t.compare(&[1, 5], &[1], t0 + STEADY_FOR * 3).is_empty());
        assert!(t.known().contains(&5));
    }

    #[test]
    fn existing_intro_survives_join_but_new_story_threads_still_pause_roam() {
        let mut catalog = missions::Catalog::default();
        let blocked = story_set(&catalog);
        let mut lister = Lister::default();
        assert!(blocked.contains(&RED_INTRO));
        lister.observe_intro(Some(42), true);
        for _ in 0..194 {
            lister.observe_intro(Some(42), false);
            assert!(lister.carried(RED_INTRO, &catalog));
        }
        assert!(!lister.carried(0x09c642ee, &catalog));
        catalog.tag(RED_INTRO, Kind::Mission, None);
        assert!(!lister.carried(RED_INTRO, &catalog));
    }

    #[test]
    fn intro_cannot_acquire_or_regain_an_exception_mid_session() {
        let catalog = missions::Catalog::default();
        for (initial, next) in [(None, Some(42)), (Some(42), None), (Some(42), Some(43))] {
            let mut lister = Lister::default();
            lister.observe_intro(initial, true);
            lister.observe_intro(next, false);
            lister.observe_intro(Some(42), false);
            assert!(!lister.carried(RED_INTRO, &catalog));
        }
        let mut threads = IntroThreads::default();
        threads.record(7, 0x09c642ee);
        threads.record(42, RED_INTRO);
        assert_eq!(threads.single(), Some(42));
        threads.record(43, RED_INTRO);
        assert_eq!(threads.single(), None);
    }

    #[test]
    fn free_roam_preserves_robberies_camps_and_unknown_scripts() {
        let mut c = missions::Catalog::default();
        let blocked = story_set(&c);
        assert!(blocked.contains(&0x09c642ee));
        for hash in [0x84386a09, 0x96c8a5c5, 0xf88ecfb8, 0xabcdef12] {
            assert!(!blocked.contains(&hash));
        }
        c.tag(0x09c642ee, Kind::Ambient, None);
        c.tag(0xabcdef12, Kind::Mission, None);
        let changed = story_set(&c);
        assert!(!changed.contains(&0x09c642ee));
        assert!(changed.contains(&0xabcdef12));
    }

    #[test]
    fn strict_mode_refuses_only_the_unknown() {
        let host = set(&[1, 2]);
        let known = set(&[3]);
        let allowed = set(&[4]);
        assert!(may_start(9, false, Some(&host), &known, &allowed), "off");
        assert!(may_start(9, true, None, &known, &allowed), "no host list");
        assert!(may_start(1, true, Some(&host), &known, &allowed));
        assert!(may_start(3, true, Some(&host), &known, &allowed));
        assert!(may_start(4, true, Some(&host), &known, &allowed));
        assert!(!may_start(9, true, Some(&host), &known, &allowed));
    }

    fn case(kind: Kind, host_runs: bool, mode: Vodka, busy: bool) -> Case {
        Case {
            kind,
            host_runs,
            shared: false,
            allowed: false,
            busy,
            mode,
            exits: 0,
            since_last: None,
            terminated: false,
        }
    }

    #[test]
    fn vodka_ends_only_missions_the_host_lacks_when_calm() {
        use End::*;
        let kinds = [Kind::Mission, Kind::Ambient, Kind::Unknown];
        for kind in kinds {
            for host_runs in [false, true] {
                for mode in Vodka::ALL {
                    for busy in [false, true] {
                        let d = decide(&case(kind, host_runs, mode, busy));
                        let want = if mode == Vodka::Off || kind != Kind::Mission || host_runs {
                            "leave"
                        } else if busy {
                            "wait"
                        } else if mode == Vodka::Log {
                            "log"
                        } else {
                            "exit"
                        };
                        let got = match d {
                            Leave(_) => "leave",
                            Wait(_) => "wait",
                            Log => "log",
                            Exit => "exit",
                            Terminate => "terminate",
                            GiveUp => "give up",
                        };
                        assert_eq!(got, want, "{kind:?} host_runs {host_runs} {mode:?} busy {busy}");
                    }
                }
            }
        }
    }

    #[test]
    fn vodka_never_ends_shared_or_allowed_scripts() {
        let c = Case { shared: true, ..case(Kind::Mission, false, Vodka::Terminate, false) };
        assert!(matches!(decide(&c), End::Leave(_)));
        let c = Case { allowed: true, ..case(Kind::Mission, false, Vodka::Terminate, false) };
        assert!(matches!(decide(&c), End::Leave(_)));
    }

    #[test]
    fn vodka_asks_three_times_then_terminates_only_when_set() {
        let wait = Some(EXIT_WAIT / 2);
        let late = Some(EXIT_WAIT * 2);
        let exit = case(Kind::Mission, false, Vodka::Exit, false);
        assert_eq!(decide(&Case { exits: 1, since_last: wait, ..exit }), End::Wait("waiting for it to end"));
        assert_eq!(decide(&Case { exits: 1, since_last: late, ..exit }), End::Exit);
        assert_eq!(decide(&Case { exits: EXIT_TRIES, since_last: late, ..exit }), End::GiveUp);
        let term = Case { mode: Vodka::Terminate, ..exit };
        assert_eq!(decide(&Case { exits: EXIT_TRIES, since_last: late, ..term }), End::Terminate);
        assert_eq!(decide(&Case { exits: EXIT_TRIES, since_last: wait, terminated: true, ..term }), End::Wait("waiting for it to end"));
        assert_eq!(decide(&Case { exits: EXIT_TRIES, since_last: late, terminated: true, ..term }), End::GiveUp);
    }

    #[test]
    fn the_guest_is_busy_without_a_player_or_in_a_scene() {
        assert!(!guest_busy(true, false, Some(activity::FREE)));
        assert!(!guest_busy(true, false, Some(activity::MISSION)));
        assert!(guest_busy(false, false, Some(activity::FREE)));
        assert!(guest_busy(true, true, Some(activity::FREE)));
        assert!(guest_busy(true, false, None), "no sample is busy");
        for a in [activity::LOADING, activity::CUTSCENE, activity::PAUSED] {
            assert!(guest_busy(true, false, Some(a)));
        }
    }

    #[test]
    fn thread_ids_of_one_script() {
        let threads = [(5, 30), (6, 10), (7, 30)];
        let mut it = threads.iter().map(|t| t.0).chain(std::iter::once(0));
        let ids = collect_ids(|| it.next(), |id| threads.iter().find(|t| t.0 == id).map(|t| t.1), 30);
        assert_eq!(ids, Ok(vec![5, 7]));
        assert!(collect_ids(|| Some(1), |_| Some(1), 1).is_err(), "never ends");
        assert!(collect_ids(|| None, |_| Some(1), 1).is_err());
        assert_eq!(collect_ids(|| Some(0), |_| Some(1), 1), Ok(vec![]));
    }

    #[test]
    fn vodka_modes_parse() {
        for v in Vodka::ALL {
            assert_eq!(Vodka::parse(v.word()), Some(v));
        }
        assert_eq!(Vodka::parse(" EXIT "), Some(Vodka::Exit));
        assert_eq!(Vodka::parse("kill"), None);
        assert_eq!(Vodka::default(), Vodka::Off);
    }

    #[test]
    fn hashes_parse_as_hex() {
        assert_eq!(parse_hash("0x1A2b3c4D"), Some(0x1a2b_3c4d));
        assert_eq!(parse_hash("ff"), Some(0xff));
        assert_eq!(parse_hash("zz"), None);
        assert_eq!(parse_hash("0x123456789"), None);
    }

    #[test]
    fn commands_are_the_follow_words_only() {
        let mut f = Follow::default();
        assert!(f.command(&["wheel"]).is_none());
        assert!(f.command(&["follow", "status"]).is_some_and(|r| r.is_ok()));
        assert!(f.command(&["follow", "list"]).is_some_and(|r| r.is_ok()));
        assert!(!f.notices, "script notices off by default");
        assert!(f.command(&["follow", "notices", "on"]).is_some_and(|r| r.is_ok()));
        assert!(f.notices);
        assert!(
            f.command(&["follow", "allow", "nope"])
                .is_some_and(|r| r.is_err())
        );
        assert!(f.command(&["follow", "dance"]).is_some_and(|r| r.is_err()));
    }
}
