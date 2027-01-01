//! Host door overrides. Confirmed unlocks remain explicit after closing.
//! Guest proposals reference locked doors in the current host round.
//! Omission releases the override.
//!
//! **Finding the doors (host).** The game has no "list the doors" native.
//! The mission scripts name their doors by a 32-bit hash
//! (`N_b8f41c8fcc445a9f(hash)` gives the door, 9 827 script calls), but the
//! wire names a door by its model and place, and no native that turns a
//! door back into its object is known. So the host goes the other way: it
//! lists the objects near each player (the item-set route `objects.rs`
//! uses, `_GET_ENTITIES_NEAR_POINT`) and asks the door system which of them
//! is a door (`N_00d31bce46639701(entity)`, [`GET_DOOR_FROM_ENTITY`]). A
//! door found so is followed by its handle; its model and where it stood
//! when first seen name it. Doors no mission touches are found too, which
//! costs nothing: they are as the map has them and stay out of the rounds.
//!
//! **The door natives.** None of them has a name in this build's catalogue
//! (the `DOOR_SYSTEM_GET_DOOR_STATE` family of GTA V is not registered by
//! name). They were picked from the scripts' listings (`native_use.txt` and
//! the `.asm` files, see docs/game-map-notes.md) by what the scripts do with
//! them and where they fall in the alphabetical run between
//! `_DOOR_SYSTEM_CHECK_ACTION_FLAG`/`GET_GAMEPLAY_CAM_COORD` (`GET_DOOR_*`)
//! and `_SET_CAM_DOF_PARAMS`/`SET_GAMEPLAY_CAM_SHAKE_AMPLITUDE`
//! (`SET_DOOR_*`):
//!
//! - [`GET_DOOR_OPEN_RATIO`] `568293cb26f4dbbc (door) -> f`: the scripts take
//!   its `abs` and compare it with 0.1, 0.2, 0.9 and -1.0.
//! - [`SET_DOOR_OPEN_RATIO`] `74747c1f19ccfe39 (door, f, i, b)`: swings the
//!   door to the ratio the getter then reads, in about 2 s, and it stays. Its
//!   sister `d86113579ec79365`, the one the scripts call most, swung the same
//!   door the other way (1.0 read back as -1.0; both seen 2026-12-23).
//! - [`GET_DOOR_FLAG`] `582304c39fd40485 (door, flag) -> bool` and
//!   [`SET_DOOR_FLAG`] `e7b4fe10adc1e3b8 (door, flag, on)`: flags 0 to 24,
//!   flag 15 by far the most set (509 of 1 179). Taken for "locked"; `doors
//!   lockflag N` picks another.
//! - `IS_DOOR_CLOSED (door) -> bool` has a name and checks the ratio guess.
//!
//! Every one of them is a guess, so each first answer is logged, answers are
//! sanity-checked, and a few nonsense answers switch the feature off for
//! the game run (with a log line saying which native and why).
//!
//! **Copying them (guest).** For each door of the host's round the guest
//! finds its own: the object of the same model nearest where the host's
//! stands (`the closest listed object`), then its door handle. First it
//! reads that door's own flag and ratio; then it locks it and sets its open
//! ratio like the host's (writing only what differs), and keeps pushing the
//! ratio while the door swings back. A door that drops out of the rounds is
//! given back as the guest's game had it (its own flag and ratio, as read),
//! and on `reset` everything set is undone. A property whose read failed is
//! neither written nor given back. A door pushed open for a moment (a ped
//! walking through) is not sent: it has to stay open [`HELD`] first, or be
//! locked open.
//!
//! **Native budget (host).** A listing's item sets are read
//! [`LISTED_PER_FRAME`] items a frame (a listing takes some frames; the next
//! starts [`SCAN_EVERY`] after the last began, once it is through), and only
//! [`SAMPLED_PER_TICK`] known doors are read per [`SAMPLE_EVERY`], in turn.
//! `IS_DOOR_CLOSED` is asked no more once it agreed [`CLOSED_ENOUGH`] times.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use coop_net::{Door, MAX_DOORS, door, round2};
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Result4, Vector3};

use crate::debug::dlog;
use crate::feature::{Feature, Frame};
use crate::world;

/// Door system natives with no name in this build (see the top). Guessed.
pub const GET_DOOR_FROM_ENTITY: u64 = 0x00d3_1bce_4663_9701;
pub const GET_DOOR_FLAG: u64 = 0x5823_04c3_9fd4_0485;
pub const GET_DOOR_OPEN_RATIO: u64 = 0x5682_93cb_26f4_dbbc;
pub const SET_DOOR_FLAG: u64 = 0xe7b4_fe10_adc1_e3b8;
pub const SET_DOOR_OPEN_RATIO: u64 = 0x7474_7c1f_19cc_fe39;

const NATIVES: &[(&str, u64)] = &[
    ("CREATE_ITEMSET", n::CREATE_ITEMSET),
    ("DESTROY_ITEMSET", n::DESTROY_ITEMSET),
    ("GET_ITEMSET_SIZE", n::GET_ITEMSET_SIZE),
    ("GET_INDEXED_ITEM_IN_ITEMSET", n::GET_INDEXED_ITEM_IN_ITEMSET),
    ("_GET_OBJECT_FROM_INDEXED_ITEM", n::_GET_OBJECT_FROM_INDEXED_ITEM),
    ("_GET_ENTITIES_NEAR_POINT", n::_GET_ENTITIES_NEAR_POINT),
    ("IS_ENTITY_AN_OBJECT", n::IS_ENTITY_AN_OBJECT),
    ("IS_DOOR_CLOSED", n::IS_DOOR_CLOSED),
    ("GET_DOOR_FROM_ENTITY (guess 00d31bce46639701)", GET_DOOR_FROM_ENTITY),
    ("GET_DOOR_FLAG (guess 582304c39fd40485)", GET_DOOR_FLAG),
    ("GET_DOOR_OPEN_RATIO (guess 568293cb26f4dbbc)", GET_DOOR_OPEN_RATIO),
    ("SET_DOOR_FLAG (guess e7b4fe10adc1e3b8)", SET_DOOR_FLAG),
    ("SET_DOOR_OPEN_RATIO (guess 74747c1f19ccfe39)", SET_DOOR_OPEN_RATIO),
];

fn call(m: &Mod, hash: u64, name: &'static str, args: &Args) -> Option<Result4> {
    let r = m.call(hash, args);
    crate::debug::native(name, r.is_some());
    r
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

fn arr(v: Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    v3(a).distance(v3(b))
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

// ---- Checking the guessed natives.

/// The natives checked, by their bit in [`Checks`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nat {
    ItemSet,
    NearPoint,
    AnObject,
    DoorOf,
    Ratio,
    Closed,
    Flag,
    SetFlag,
    SetRatio,
    Closest,
}

impl Nat {
    fn name(self) -> &'static str {
        match self {
            Nat::ItemSet => "CREATE_ITEMSET",
            Nat::NearPoint => "_GET_ENTITIES_NEAR_POINT / GET_ITEMSET_SIZE",
            Nat::AnObject => "IS_ENTITY_AN_OBJECT",
            Nat::DoorOf => "GET_DOOR_FROM_ENTITY (00d31bce46639701)",
            Nat::Ratio => "GET_DOOR_OPEN_RATIO (568293cb26f4dbbc)",
            Nat::Closed => "IS_DOOR_CLOSED",
            Nat::Flag => "GET_DOOR_FLAG (582304c39fd40485)",
            Nat::SetFlag => "SET_DOOR_FLAG (e7b4fe10adc1e3b8)",
            Nat::SetRatio => "SET_DOOR_OPEN_RATIO (74747c1f19ccfe39)",
            Nat::Closest => "the closest listed object",
        }
    }
}

/// Nonsense answers of one native before the feature gives up on it.
const STRIKES: u32 = 5;

/// Each checked native's first answer, logged once, and its nonsense
/// answers counted.
#[derive(Default)]
struct Checks {
    logged: u32,
    strikes: HashMap<u8, u32>,
}

impl Checks {
    fn first(&mut self, nat: Nat, what: impl FnOnce() -> String) {
        let bit = 1 << nat as u32;
        if self.logged & bit == 0 {
            self.logged |= bit;
            dlog!(Info, "doors", "{} first answer: {} (a guess, not yet confirmed in this build)", nat.name(), what());
        }
    }

    /// One nonsense answer of `nat`; `true` once there were too many.
    fn strike(&mut self, nat: Nat) -> bool {
        let s = self.strikes.entry(nat as u8).or_default();
        *s += 1;
        *s >= STRIKES
    }

    fn strikes(&self, nat: Nat) -> u32 {
        self.strikes.get(&(nat as u8)).copied().unwrap_or(0)
    }
}

/// An open ratio the game could give: finite, -1 to 1 (a little slack).
fn sane_ratio(r: f32) -> bool {
    r.is_finite() && r.abs() <= 1.01
}

/// A yes/no answer that is really 0 or 1 (in the low word).
fn sane_bool(raw: u64) -> Option<bool> {
    match raw & 0xffff_ffff {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Whether `IS_DOOR_CLOSED` and the ratio agree: `None` when the ratio is
/// in between (a door closing).
fn agrees(closed: bool, ratio: f32) -> Option<bool> {
    let r = ratio.abs();
    if r <= 0.02 {
        Some(closed)
    } else if r >= 0.3 {
        Some(!closed)
    } else {
        None
    }
}

/// Disagreements between `IS_DOOR_CLOSED` and the ratio, with no agreement
/// at all, before the ratio guess is taken for wrong.
const DISAGREE: u32 = 10;

/// What [`GET_DOOR_FROM_ENTITY`] answers for an object that is no door. Not
/// known: 0, all ones and -1 are taken for it, and so is any handle given
/// in [`SHARED_BY`] different places (a door has one handle of its own; its
/// object is given a new id now and then, so ids tell nothing).
#[derive(Default)]
struct Handles {
    by: HashMap<u64, Vec<[f32; 3]>>,
    none: HashSet<u64>,
}

const SHARED_BY: usize = 3;
/// Further apart than this it is another place (m).
const APART: f32 = 3.0;

impl Handles {
    /// The door of an object at `at` from the native's raw answer, learning the "no
    /// door" answers as they show.
    fn door(&mut self, raw: u64, at: [f32; 3]) -> Option<u64> {
        if raw == 0 || raw == u64::MAX || raw == 0xffff_ffff || self.none.contains(&raw) {
            return None;
        }
        let seen = self.by.entry(raw).or_default();
        if seen.iter().all(|p| dist3(*p, at) > APART) {
            seen.push(at);
        }
        if seen.len() >= SHARED_BY {
            self.by.remove(&raw);
            self.none.insert(raw);
            dlog!(Info, "doors", "door handle {raw:#x} was given in {SHARED_BY} places: taken for \"no door\"");
            return None;
        }
        if self.by.len() > 4096 {
            self.by.clear();
        }
        Some(raw)
    }

    fn is_none(&self, handle: u64) -> bool {
        self.none.contains(&handle)
    }
}

// ---- The host.

/// How often the host lists the objects near the players.
const SCAN_EVERY: Duration = Duration::from_secs(1);
/// How often it reads the doors it knows.
const SAMPLE_EVERY: Duration = Duration::from_millis(250);
/// A round goes at least this often, changed or not.
const SEND_EVERY: Duration = Duration::from_secs(1);
/// How far round each player objects are listed (m).
const SCAN_RADIUS: f32 = 30.0;
/// Doors further than this from both players are let go (m).
const KEEP_RADIUS: f32 = 45.0;
/// A door not listed for this long is let go of.
const UNLISTED_FOR: Duration = Duration::from_secs(5);
/// The most an item set may list, and new objects asked about per scan.
const MAX_LISTED: i32 = 1024;
const PROBES_PER_SCAN: usize = 48;
const PROBES_PER_FRAME: usize = 4;
const CHECKS_PER_FRAME: usize = 4;

fn queue_candidates<T: Copy>(listed: &[T], cursor: &mut usize) -> Vec<T> {
    if listed.is_empty() { return Vec::new(); }
    let start = *cursor % listed.len();
    let take = listed.len().min(PROBES_PER_SCAN);
    *cursor = (start + take) % listed.len();
    listed.iter().cycle().skip(start).take(take).copied().collect()
}
/// Items read from the listing's item sets per frame (all sets together):
/// a full listing of two sets of [`MAX_LISTED`] takes 32 frames.
const LISTED_PER_FRAME: usize = 64;
/// Known doors read per [`SAMPLE_EVERY`], in turn.
const SAMPLED_PER_TICK: usize = 8;
/// `IS_DOOR_CLOSED` is only a check on the ratio guess: asked no more once
/// it agreed this often.
const CLOSED_ENOUGH: u32 = 20;
/// Objects known not to be doors, before the list starts over.
const NOT_DOORS_CAP: usize = 4096;
/// Open this far (either way) counts as open.
const OPEN_MIN: f32 = 0.1;
/// An unlocked door open this long is held open, not just swinging.
const HELD: Duration = Duration::from_millis(1500);
/// Open ratios are sent to this step, so a door at rest isn't "changed".
const RATIO_STEP: f32 = 0.05;

/// One of the host's doors, followed.
#[derive(Clone, Debug)]
struct HostDoor {
    handle: u64,
    /// Its object's id now, and when it was last listed.
    entity: Guid,
    seen: Instant,
    model: u64,
    /// Where it stood when first seen: its name on the wire.
    pos: [f32; 3],
    ratio: f32,
    locked: bool,
    open_since: Option<Instant>,
    unlock: bool,
    pending_unlock: bool,
}

impl HostDoor {
    fn observe_lock(&mut self, value: Option<bool>) -> bool {
        self.pending_unlock = match value {
            Some(true) => { self.locked = true; self.unlock = false; false }
            Some(false) if self.locked && self.pending_unlock => {
                self.locked = false;
                self.unlock = true;
                self.pending_unlock = false;
                return true;
            }
            Some(false) if self.locked => true,
            _ => false,
        };
        false
    }
}

fn requested(round: u32, current: u32, door: &Door, sent: &[Door], guest: [f32; 3]) -> bool {
    round == current && door.is_sane() && door.state == 0 && door.open == 0.
        && dist3(guest, door.pos) <= 3.0
        && sent.iter().any(|d| d.model == door.model && d.pos == door.pos && d.state & door::LOCKED != 0)
}

/// Since when a door is open, from its newest ratio.
fn open_since(prev: Option<Instant>, ratio: f32, now: Instant) -> Option<Instant> {
    (ratio.abs() >= OPEN_MIN).then(|| prev.unwrap_or(now))
}

fn quantise(r: f32) -> f32 {
    let q = (r / RATIO_STEP).round() * RATIO_STEP;
    // -0.0 and 0.0 the same, and never past the ends.
    if q == 0.0 { 0.0 } else { q.clamp(-1.0, 1.0) }
}

/// The door as the wire has it, or `None` when it is as the map has it
/// (shut, or only swinging, and unlocked).
fn wire_state(d: &HostDoor, now: Instant) -> Option<Door> {
    let open = d.ratio.abs() >= OPEN_MIN && (d.locked || d.open_since.is_some_and(|t| now.saturating_duration_since(t) >= HELD));
    let mut state = 0;
    if d.locked {
        state |= door::LOCKED;
    }
    if open {
        state |= door::OPEN;
    }
    (state != 0 || d.unlock).then(|| Door { model: d.model, pos: d.pos, state, open: if open { quantise(d.ratio) } else { 0.0 } })
}

/// A door's name on the wire, as a key: its model and place to the
/// centimetre.
type Key = (u64, [i32; 3]);

fn key(d: &Door) -> Key {
    (d.model, d.pos.map(|c| (c * 100.0).round() as i32))
}

/// The round in a fixed order, so two rounds can be compared.
fn canonical(mut doors: Vec<Door>) -> Vec<Door> {
    doors.sort_by_key(key);
    doors
}

/// One item set of a listing, read a few items a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ItemSet {
    id: i32,
    size: i32,
    next: i32,
}

impl ItemSet {
    fn done(&self) -> bool {
        self.next >= self.size
    }
}

/// A listing of the objects near the players, read over several frames.
/// Its item sets live until it is read through or dropped
/// ([`Doors::drop_listing`], on every reset and give-up).
#[derive(Debug, Default)]
struct Listing {
    sets: Vec<ItemSet>,
    items: Vec<Guid>,
}

fn destroy(m: &Mod, l: &Listing) {
    for s in &l.sets {
        call(m, n::DESTROY_ITEMSET, "DESTROY_ITEMSET", &Args::new().int(s.id));
    }
}

/// The next items to read, at most `budget`, as (set, index), moving the
/// sets on past them.
fn next_items(sets: &mut [ItemSet], budget: usize) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    for s in sets.iter_mut() {
        while !s.done() && out.len() < budget {
            out.push((s.id, s.next));
            s.next += 1;
        }
    }
    out
}

/// Up to `n` of `len` things in turn from `at`: their indices, and where the
/// next turn starts.
fn in_turn(len: usize, at: usize, n: usize) -> (Vec<usize>, usize) {
    if len == 0 {
        return (Vec::new(), 0);
    }
    let start = at % len;
    let take = n.min(len);
    ((0..take).map(|i| (start + i) % len).collect(), (start + take) % len)
}

/// The doors to send within the cap: the nearest to either player first.
fn choose(mut cands: Vec<(f32, Door)>, cap: usize) -> Vec<Door> {
    cands.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| key(&a.1).cmp(&key(&b.1))));
    canonical(cands.into_iter().take(cap).map(|(_, d)| d).collect())
}

// ---- The guest.

/// A round's other packets may come this much later: doors missing from a
/// newer round are let go only after it.
const GRACE: Duration = Duration::from_millis(400);
/// The host said no round for this long: its doors are let go.
const HOST_QUIET: Duration = Duration::from_secs(4);
/// How near where the host's door stands the guest's own must be (m).
const MATCH_RADIUS: f32 = 1.5;
/// Looked for again this long after none was found.
const LOOK_AGAIN: Duration = Duration::from_secs(3);
/// Looks per frame.
const LOOKS_PER_FRAME: usize = 2;
/// The guest only copies doors this near itself (m).
const SHOW_RADIUS: f32 = 80.0;
/// The open ratio is pushed again when the door is this far off it, at most
/// this often.
const RATIO_OFF: f32 = 0.1;
const PUSH_EVERY: Duration = Duration::from_millis(500);
/// Wrong-model answers from `the closest listed object` with no right one
/// before it is taken for talking nonsense.
const WRONG_MODELS: u32 = 20;

/// The host's doors as its rounds say, put together from a round's packets.
#[derive(Default)]
struct Book {
    current: Option<u32>,
    started: Option<Instant>,
    heard: Option<Instant>,
    /// Each door, with the round it was last in.
    doors: HashMap<Key, (Door, u32)>,
}

impl Book {
    /// One packet of round `round`.
    fn take(&mut self, round: u32, doors: Vec<Door>, now: Instant) {
        let newer = self.current.is_none_or(|c| coop_net::newer(round, c));
        let starts = self.current != Some(round);
        if starts {
            if !newer {
                return;
            }
            self.current = Some(round);
            self.started = Some(now);
            self.heard = Some(now);
        } else if self.heard.is_none_or(|t| now.saturating_duration_since(t) > HOST_QUIET) {
            return;
        }
        if doors.is_empty() {
            // An empty batch starting a newer round: every door is as the
            // map has it. One of the round already current says nothing: a
            // late duplicate, or a packet whose doors were all thrown out.
            if starts {
                self.doors.clear();
            }
            return;
        }
        for d in doors {
            let k = key(&d);
            if self.doors.get(&k).is_none_or(|(_, last)| *last != round) {
                self.doors.insert(k, (d, round));
            }
        }
    }

    /// The doors as they should be now; drops the ones left out of the
    /// newest round (after [`GRACE`]) and all of them once the host is quiet.
    fn wanted(&mut self, now: Instant) -> Vec<Door> {
        if self.heard.is_none_or(|t| now.saturating_duration_since(t) > HOST_QUIET) {
            self.doors.clear();
        }
        if let (Some(cur), Some(started)) = (self.current, self.started)
            && now.saturating_duration_since(started) >= GRACE
        {
            self.doors.retain(|_, (_, r)| *r == cur);
        }
        canonical(self.doors.values().map(|(d, _)| d.clone()).collect())
    }

    fn clear(&mut self) {
        *self = Book::default();
    }
}

/// One of the guest's own doors: how it was before this mod touched it, and
/// what this mod set on it since, to be undone.
///
/// The door's own flag and ratio are read when the door is first taken up
/// (`was_*`; `None` until a read worked). A property whose own value is not
/// known is neither written nor given back: a door locked by default in
/// the guest's game stays locked, an open one stays open.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Applied {
    was_locked: Option<bool>,
    was_ratio: Option<f32>,
    /// The lock this mod set, when it differs from the door's own.
    locked: Option<bool>,
    /// The ratio this mod set, when it differs from the door's own.
    open: Option<f32>,
}

impl Applied {
    /// The door as first read, nothing set yet.
    #[cfg(test)]
    fn read(locked: bool, ratio: f32) -> Applied {
        Applied { was_locked: Some(locked), was_ratio: Some(ratio), ..Applied::default() }
    }
}

/// One thing to do to a door.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Lock(bool),
    Ratio(f32),
}

/// What to do to a door set as `applied` to make it as `want`. `now_ratio`
/// is where the door is now (`None`: not read), `pushed` how long since the
/// ratio was last pushed.
fn acts(want: &Door, applied: Applied, now_ratio: Option<f32>, pushed: Option<Duration>) -> Vec<Act> {
    let mut out = Vec::new();
    let lock = want.state & door::LOCKED != 0;
    // As far as known: what this mod set, else the door's own. Not known:
    // left alone until it is.
    if let Some(is) = applied.locked.or(applied.was_locked)
        && is != lock
    {
        out.push(Act::Lock(lock));
    }
    if let Some(was) = applied.was_ratio {
        if want.state & door::OPEN != 0 {
            let off = now_ratio.is_none_or(|r| (r - want.open).abs() > RATIO_OFF);
            let due = pushed.is_none_or(|p| p >= PUSH_EVERY);
            if applied.open.unwrap_or(was) != want.open || (off && due) {
                out.push(Act::Ratio(want.open));
            }
        } else if applied.open.is_some() {
            // The host's is shut again: as this game had it.
            out.push(Act::Ratio(was));
        }
    }
    out
}

/// What gives a door back as this game had it: only what this mod changed,
/// back to what it read before.
fn undo(applied: Applied) -> Vec<Act> {
    let mut out = Vec::new();
    if let (Some(_), Some(was)) = (applied.locked, applied.was_locked) {
        out.push(Act::Lock(was));
    }
    if let (Some(_), Some(was)) = (applied.open, applied.was_ratio) {
        out.push(Act::Ratio(was));
    }
    out
}

/// `applied` after `act` went through. Setting a door back to its own value
/// leaves nothing to undo.
fn after(mut applied: Applied, act: Act) -> Applied {
    match act {
        Act::Lock(on) => applied.locked = (applied.was_locked != Some(on)).then_some(on),
        Act::Ratio(r) => applied.open = (applied.was_ratio != Some(r)).then_some(r),
    }
    applied
}

/// Which of the host's doors the guest takes up and which it lets go.
fn plan(wanted: &[Door], mine: &HashSet<Key>) -> (Vec<Key>, Vec<Key>) {
    let want: HashSet<Key> = wanted.iter().map(key).collect();
    let mut add: Vec<Key> = want.difference(mine).copied().collect();
    let mut drop: Vec<Key> = mine.difference(&want).copied().collect();
    add.sort_unstable();
    drop.sort_unstable();
    (add, drop)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Slot {
    /// Not found yet: looked for (again) from then.
    Look(Instant),
    /// The guest's own door, and when its object was last found there: the
    /// object's id lapses, the handle does not.
    Own { handle: u64, entity: Guid },
}

struct Mine {
    want: Door,
    slot: Slot,
    applied: Applied,
    pushed: Option<Instant>,
    last_check: Option<Instant>,
    seen_locked: bool,
    unlocked_reads: u8,
    requested: Option<u32>,
    pending: Option<bool>,
    failed: u8,
    flag: i32,
}

#[derive(Default)]
struct Counts {
    scans: u64,
    probed: u64,
    repeat: u64,
    stale: u64,
    far: u64,
    expired: u64,
    invalid: u64,
    slices: u64,
    probe_us: u64,
    max_probe_us: u64,
    log_us: u64,
    summaries: u64,
    /// Readings of a guest's door that stood open as the host's.
    held: u64,
    rounds: u64,
    sent: u64,
    taken: u64,
    matched: u64,
    not_found: u64,
    locks: u64,
    ratios: u64,
    undone: u64,
    transitions: u64,
    proposals: u64,
    accepted: u64,
    lock_ok: u64,
    lock_failed: u64,
}

#[derive(Default)]
pub struct Doors {
    pub(crate) roam: Option<bool>,
    on: bool,
    broken: Option<String>,
    /// The door flag taken for "locked" (see the top).
    lock_flag: Option<i32>,
    checks: Checks,
    handles: Handles,
    counts: Counts,
    // The host.
    known: HashMap<u64, HostDoor>,
    unlocked: HashSet<Key>,
    owned: HashMap<Key, (Guid, u64, i32)>,
    not_doors: HashSet<Guid>,
    listing: Option<Listing>,
    deferred: Vec<Guid>,
    probe_cursor: usize,
    guest_cursor: usize,
    scan_objects: usize,
    scan_items: usize,
    last_summary: Option<Instant>,
    sample_at: usize,
    last_scan: Option<Instant>,
    no_anchor: bool,
    last_sample: Option<Instant>,
    last_send: Option<Instant>,
    sent_round: Option<Vec<Door>>,
    round: u32,
    disagree: u32,
    agree: u32,
    no_objects: u32,
    // The guest.
    book: Book,
    mine: HashMap<Key, Mine>,
    wrong_models: u32,
    right_models: u32,
}

/// Listings in a row with items but no object before the lister is taken
/// for talking nonsense.
const NO_OBJECTS: u32 = 30;
/// The flag taken for "locked" when none is chosen.
const LOCK_FLAG: i32 = 15;

impl Doors {
    /// What the guest heard of the host's doors, for `autotest.rs`.
    pub(crate) fn outcomes(&self) -> (u64, u64, u64) {
        let c = &self.counts;
        (c.transitions + c.accepted, c.lock_ok + c.accepted, c.lock_failed)
    }

    pub(crate) fn diagnostics(&self) -> String {
        let c = &self.counts;
        let mut report = format!("door_scans={}\ndoor_probes={}\ndoor_repeated={}\ndoor_stale={}\ndoor_far={}\ndoor_expired={}\ndoor_invalid={}\ndoor_slices={}\ndoor_probe_us={}\ndoor_peak_slice_us={}\ndoor_summaries={}\ndoor_summary_us={}\n",
            c.scans, c.probed, c.repeat, c.stale, c.far, c.expired, c.invalid, c.slices,
            c.probe_us, c.max_probe_us, c.summaries, c.log_us);
        report.push_str(&format!("door_transitions={}\ndoor_proposals={}\ndoor_accepted={}\ndoor_lock_ok={}\ndoor_lock_failed={}\ndoor_matched={}\ndoor_rounds_received={}\n",
            c.transitions, c.proposals, c.accepted, c.lock_ok, c.lock_failed, c.matched, c.taken));
        report
    }

    pub fn world_seen(&self, w: &mut crate::autotest::World) {
        w.doors_heard = self.counts.taken;
        w.doors_matched = self.counts.matched;
        w.doors_set = self.counts.locks + self.counts.ratios;
        w.doors_held = self.counts.held;
    }

    pub(crate) fn available(&self) -> bool {
        self.broken.is_none()
    }

    fn active(&self) -> bool {
        self.roam.unwrap_or(self.on) && self.available()
    }

    fn flag(&self) -> i32 {
        self.lock_flag.unwrap_or(LOCK_FLAG)
    }

    fn give_up(&mut self, m: &Mod, why: String) {
        dlog!(Warn, "doors", "doors are not shared for the rest of this game run: {why}");
        self.broken = Some(why);
        self.release_all(m, "switched off");
        self.forget_host(m);
    }

    /// A nonsense answer of `nat`; gives up after a few.
    fn nonsense(&mut self, m: &Mod, nat: Nat, what: String) {
        dlog!(Debug, "doors", "{} answered nonsense: {what}", nat.name());
        if self.checks.strike(nat) {
            self.give_up(m, format!("{} answered nonsense {STRIKES} times (last: {what})", nat.name()));
        }
    }

    // ---- Door natives, both sides.

    /// The door of `entity`, or `None`; `Err` when the native can't be called.
    fn door_of(&mut self, m: &Mod, entity: Guid) -> Result<Option<u64>, ()> {
        // Asked about the wrong object the native freezes the game.
        if (crate::vicehook::active() || crate::runtime::vodka()) && !crate::vicehook::door_can_be_asked(entity).ok_or(())? {
            return Ok(None);
        }
        let r = call(m, GET_DOOR_FROM_ENTITY, "GET_DOOR_FROM_ENTITY", &Args::new().guid(entity)).map(|r| r.0[0]);
        self.checks.first(Nat::DoorOf, || format!("{r:x?} for object {entity}"));
        let raw = r.ok_or(())?;
        Ok(world::coords(m, entity).and_then(|at| self.handles.door(raw, arr(at))))
    }

    fn ratio(&mut self, m: &Mod, handle: u64) -> Option<f32> {
        let r = call(m, GET_DOOR_OPEN_RATIO, "GET_DOOR_OPEN_RATIO", &Args::new().u64(handle)).map(Result4::float);
        self.checks.first(Nat::Ratio, || format!("{r:?} for door {handle:#x}"));
        match r {
            None => {
                self.give_up(m, format!("{} could not be called", Nat::Ratio.name()));
                None
            }
            Some(r) if !sane_ratio(r) => {
                self.nonsense(m, Nat::Ratio, format!("{r} for door {handle:#x}"));
                None
            }
            Some(r) => Some(r),
        }
    }

    fn locked(&mut self, m: &Mod, handle: u64) -> Option<bool> {
        let flag = self.flag();
        let r = call(m, GET_DOOR_FLAG, "GET_DOOR_FLAG", &Args::new().u64(handle).u64(flag as u64)).map(|r| r.0[0]);
        self.checks.first(Nat::Flag, || format!("{r:x?} for flag {flag} of door {handle:#x}"));
        match r.map(sane_bool) {
            None => {
                self.give_up(m, format!("{} could not be called", Nat::Flag.name()));
                None
            }
            Some(None) => {
                self.nonsense(m, Nat::Flag, format!("{:#x} for flag {flag} of door {handle:#x}", r.unwrap_or(0)));
                None
            }
            Some(b) => b,
        }
    }

    /// Checks the ratio guess against `IS_DOOR_CLOSED` (it has a name).
    fn check_closed(&mut self, m: &Mod, handle: u64, ratio: f32) {
        let closed = call(m, n::IS_DOOR_CLOSED, "IS_DOOR_CLOSED", &Args::new().u64(handle)).map(|r| r.0[0]);
        self.checks.first(Nat::Closed, || format!("{closed:x?} for door {handle:#x} at ratio {ratio:.2}"));
        let Some(closed) = closed.and_then(sane_bool) else { return };
        match agrees(closed, ratio) {
            Some(true) => self.agree += 1,
            Some(false) => {
                self.disagree += 1;
                dlog!(Debug, "doors", "IS_DOOR_CLOSED says {closed} for door {handle:#x} at ratio {ratio:.2}");
                if self.agree == 0 && self.disagree >= DISAGREE {
                    self.give_up(m, format!("IS_DOOR_CLOSED disagreed with {} {DISAGREE} times and never agreed", Nat::Ratio.name()));
                }
            }
            None => {}
        }
    }

    fn act(&mut self, m: &Mod, handle: u64, act: Act) -> bool {
        let r = match act {
            Act::Lock(on) => {
                let flag = self.flag();
                let r = call(m, SET_DOOR_FLAG, "SET_DOOR_FLAG", &Args::new().u64(handle).u64(flag as u64).bool(on));
                self.checks.first(Nat::SetFlag, || format!("{} (flag {flag} {on}, door {handle:#x})", if r.is_some() { "called" } else { "could not be called" }));
                self.counts.locks += u64::from(r.is_some());
                r
            }
            Act::Ratio(ratio) => {
                let r = call(m, SET_DOOR_OPEN_RATIO, "SET_DOOR_OPEN_RATIO", &Args::new().u64(handle).float(ratio).int(0).bool(true));
                self.checks.first(Nat::SetRatio, || format!("{} (ratio {ratio:.2}, door {handle:#x})", if r.is_some() { "called" } else { "could not be called" }));
                self.counts.ratios += u64::from(r.is_some());
                r
            }
        };
        if r.is_none() {
            let nat = if matches!(act, Act::Lock(_)) { Nat::SetFlag } else { Nat::SetRatio };
            self.give_up(m, format!("{} could not be called", nat.name()));
        }
        r.is_some()
    }

    // ---- The host.

    /// Fills an item set with the objects round `at` (as objects.rs does);
    /// its items are read over the next frames ([`Doors::walk`]).
    fn fill(&mut self, m: &Mod, at: Vector3, into: &mut Listing) -> Result<(), String> {
        let set = call(m, n::CREATE_ITEMSET, "CREATE_ITEMSET", &Args::new().bool(true)).map(Result4::int);
        self.checks.first(Nat::ItemSet, || format!("{set:?}"));
        let set = match set {
            None => return Err("CREATE_ITEMSET could not be called".into()),
            Some(s) if s == 0 || s == -1 => return Err(format!("CREATE_ITEMSET gave {s}")),
            Some(s) => s,
        };
        // Owned from here: destroyed with the listing, whatever happens.
        into.sets.push(ItemSet { id: set, size: 0, next: 0 });
        let count = call(m, n::_GET_ENTITIES_NEAR_POINT, "_GET_ENTITIES_NEAR_POINT", &Args::new().vector(at).float(SCAN_RADIUS).int(set).int(world::LIST_OBJECTS)).map(Result4::int);
        let size = call(m, n::GET_ITEMSET_SIZE, "GET_ITEMSET_SIZE", &Args::new().int(set)).map(Result4::int);
        self.checks.first(Nat::NearPoint, || format!("{count:?} / {size:?}"));
        match size {
            None => Err("GET_ITEMSET_SIZE could not be called".into()),
            Some(s) if !(0..=MAX_LISTED).contains(&s) => Err(format!("GET_ITEMSET_SIZE gave {s}")),
            Some(s) => {
                if let Some(last) = into.sets.last_mut() {
                    last.size = s;
                }
                Ok(())
            }
        }
    }

    /// Starts a listing round the players: one item set each.
    fn start_listing(&mut self, m: &Mod, anchors: &[[f32; 3]]) -> Result<(), String> {
        let mut listing = Listing::default();
        for a in anchors {
            if let Err(why) = self.fill(m, v3(*a), &mut listing) {
                destroy(m, &listing);
                return Err(why);
            }
        }
        self.listing = Some(listing);
        Ok(())
    }

    /// Reads the next few items of the listing; `true` once all are read.
    fn walk(&mut self, m: &Mod) -> bool {
        let Some(l) = self.listing.as_mut() else { return true };
        for (set, i) in next_items(&mut l.sets, LISTED_PER_FRAME) {
            if let Some(g) = world::listed_object(m, set, i) {
                l.items.push(g);
            }
        }
        l.sets.iter().all(ItemSet::done)
    }

    /// Lets go of a listing half read, its item sets with it.
    fn drop_listing(&mut self, m: &Mod) {
        self.deferred.clear();
        if let Some(l) = self.listing.take() {
            destroy(m, &l);
        }
    }

    fn host_step(&mut self, m: &Mod, f: &Frame) {
        let now = Instant::now();
        let Some(me) = f.me else { return };
        use crate::budget::Job;
        let interval = f.budget.interval(Job::Doors, SCAN_EVERY);
        let scan = self.deferred.is_empty() && self.listing.is_none() && self.last_scan.is_none_or(|t| now.saturating_duration_since(t) >= interval);
        let sample = self.last_sample.is_none_or(|t| now.saturating_duration_since(t) >= f.budget.broadcast(Job::Doors, SAMPLE_EVERY));
        if self.deferred.is_empty() && self.listing.is_none() && (!scan || self.no_anchor) && !sample { return; }
        let slow = |v: [f32; 3]| v[0].hypot(v[1]) < world::TOO_FAST_TO_LIST;
        let mut anchors: Vec<[f32; 3]> = world::coords(m, me).map(arr).into_iter().filter(|_| world::velocity(m, me).is_none_or(|v| slow(arr(v)))).collect();
        if let Some(them) = f.them.filter(|t| slow(t.vel)) {
            anchors.push(them.pos);
        }
        if anchors.is_empty() {
            // Do not hold native item sets during a high-speed drive.
            self.drop_listing(m);
            self.last_sample = Some(now);
            self.no_anchor = true;
            self.last_scan = None;
            return;
        }
        self.no_anchor = false;
        if scan && world::room_to_list() && f.budget.claim(Job::Doors) {
            self.last_scan = Some(now);
            if let Err(why) = self.start_listing(m, &anchors) {
                self.give_up(m, why);
                return;
            }
        }
        if self.listing.is_some() && self.walk(m) {
            let l = self.listing.take().unwrap_or_default();
            destroy(m, &l);
            self.scan(f, &anchors, l.items);
        }
        if !self.deferred.is_empty() {
            let start = Instant::now();
            self.probe(m, f, &anchors);
            let elapsed = start.elapsed().as_micros() as u64;
            self.counts.slices += 1;
            self.counts.probe_us += elapsed;
            self.counts.max_probe_us = self.counts.max_probe_us.max(elapsed);
            if !self.active() {
                return;
            }
        }
        if sample {
            self.requests(m, f);
            if !self.active() { return; }
            self.last_sample = Some(now);
            self.sample(m, f, &anchors, now);
        }
    }

    /// Finds the doors among the objects a listing near the players gave.
    fn scan(&mut self, f: &Frame, anchors: &[[f32; 3]], listed: Vec<Guid>) {
        self.counts.scans += 1;
        let now = Instant::now();
        let skip: Vec<Guid> = [f.me, f.stand_in, f.their_car].into_iter().flatten().collect();
        let items = listed.len();
        let mut listed: Vec<Guid> = listed.into_iter().filter(|g| !skip.contains(g)).collect();
        listed.sort_unstable_by_key(|g| (g.high, g.low));
        listed.dedup();
        if self.not_doors.len() > NOT_DOORS_CAP {
            self.not_doors.clear();
        }
        self.scan_items = items;
        self.scan_objects = 0;
        let mut unknown = Vec::new();
        let index: HashMap<_, _> = self.known.values().map(|d| (d.entity, d.handle)).collect();
        for g in listed {
            if let Some(d) = index.get(&g).and_then(|h| self.known.get_mut(h)) {
                d.seen = now;
                self.counts.repeat += 1;
                self.scan_objects += 1;
            } else if self.not_doors.contains(&g) {
                self.scan_objects += 1;
            } else {
                unknown.push(g);
            }
        }
        self.deferred = queue_candidates(&unknown, &mut self.probe_cursor);
        if self.scan_objects > 0 { self.no_objects = 0; }
        self.known.retain(|_, d| {
            if self.handles.is_none(d.handle) { self.counts.invalid += 1; }
            else if !anchors.iter().any(|a| flat(*a, d.pos) <= KEEP_RADIUS) { self.counts.far += 1; }
            else if now.saturating_duration_since(d.seen) >= UNLISTED_FOR { self.counts.expired += 1; }
            else { return true; }
            false
        });
    }

    fn probe(&mut self, m: &Mod, f: &Frame, anchors: &[[f32; 3]]) {
        let now = Instant::now();
        for _ in 0..PROBES_PER_FRAME {
            let Some(g) = self.deferred.pop() else { break };
            if [f.me, f.stand_in, f.their_car].contains(&Some(g)) || !world::exists(m, g) {
                self.counts.stale += 1;
                continue;
            }
            let obj = call(m, n::IS_ENTITY_AN_OBJECT, "IS_ENTITY_AN_OBJECT", &Args::new().guid(g)).map(Result4::bool);
            self.checks.first(Nat::AnObject, || format!("{obj:?}"));
            if obj != Some(true) {
                continue;
            }
            self.scan_objects += 1;
            let (Some(model), Some(pos)) = (world::model_of(m, g), world::coords(m, g)) else { continue };
            if model == 0 || !anchors.iter().any(|a| dist3(*a, arr(pos)) <= KEEP_RADIUS)
                || crate::crowd::mission_entity(m, g) != Some(false) {
                self.counts.stale += 1;
                continue;
            }
            self.counts.probed += 1;
            let handle = match self.door_of(m, g) {
                Ok(h) => h,
                Err(()) => {
                    self.give_up(m, format!("{} could not be called", Nat::DoorOf.name()));
                    return;
                }
            };
            let Some(handle) = handle else {
                self.not_doors.insert(g);
                continue;
            };
            if let Some(d) = self.known.get_mut(&handle) {
                if d.model == model && dist3(d.pos, arr(pos)) <= 0.45 {
                    (d.entity, d.seen) = (g, now);
                    self.counts.repeat += 1;
                } else { self.counts.invalid += 1; }
                continue;
            }
            // A door must answer a sane ratio; else it is no door after all.
            let Some(ratio) = self.ratio(m, handle) else {
                if !self.active() {
                    return;
                }
                self.not_doors.insert(g);
                continue;
            };
            let pos = round2(arr(pos));
            self.known.insert(handle, HostDoor { handle, entity: g, seen: now, model, pos, ratio, locked: false, open_since: None, unlock: false, pending_unlock: false });
        }
        if !self.deferred.is_empty() { return; }
        if self.scan_items > 0 && self.scan_objects == 0 {
            self.no_objects += 1;
            if self.no_objects >= NO_OBJECTS {
                self.give_up(m, format!("{NO_OBJECTS} listings in a row had items but no object"));
            }
        } else if self.scan_objects > 0 {
            self.no_objects = 0;
        }
        if self.last_summary.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(30)) {
            self.last_summary = Some(now);
            let start = Instant::now();
            dlog!(Debug, "doors", "discovery totals: {} scans, {} probes, {} repeated, {} tracked",
                self.counts.scans, self.counts.probed, self.counts.repeat, self.known.len());
            self.counts.summaries += 1;
            self.counts.log_us += start.elapsed().as_micros() as u64;
        }
    }

    fn requests(&mut self, m: &Mod, f: &Frame) {
        let queued = f.session.take_doors();
        let Some(peer) = f.them.filter(|p| f.effects && !f.local_scene && !p.scene && !p.dead && p.vehicle.is_none()) else { return };
        for (round, batch) in queued.into_iter().take(4) {
            let [door] = batch.as_slice() else { continue };
            if !requested(round, self.round, door, self.sent_round.as_deref().unwrap_or_default(), peer.pos)
                || self.last_send.is_none_or(|t| t.elapsed() > SEND_EVERY * 2)
                || self.owned.len() >= 128 { continue; }
            let Some(d) = self.known.values().find(|d| d.locked && d.model == door.model && d.pos == door.pos) else { continue };
            let (g, h) = (d.entity, d.handle);
            if self.known.values().any(|other| other.handle != h && other.model == door.model && dist3(other.pos, door.pos) < 0.9)
                || !matches_entity(m, g, door) || self.door_of(m, g) != Ok(Some(h))
                || self.locked(m, h) != Some(true) || !self.active() { continue; }
            if !self.act(m, h, Act::Lock(false)) { return; }
            self.owned.insert(key(door), (g, h, self.flag()));
            if self.locked(m, h) == Some(false) {
                self.counts.accepted += 1;
                if let Some(d) = self.known.get_mut(&h) {
                    d.locked = false;
                    d.unlock = true;
                    d.pending_unlock = false;
                }
            } else {
                self.counts.lock_failed += 1;
            }
            break;
        }
    }

    /// Reads the known doors and sends a round when due or changed.
    fn sample(&mut self, m: &Mod, f: &Frame, anchors: &[[f32; 3]], now: Instant) {
        // A few doors each time, in turn; the others keep what they last read.
        let mut handles: Vec<u64> = self.known.keys().copied().collect();
        handles.sort_unstable();
        let (picked, next) = in_turn(handles.len(), self.sample_at, SAMPLED_PER_TICK);
        self.sample_at = next;
        for handle in picked.into_iter().map(|i| handles[i]) {
            let d = &self.known[&handle];
            let g = d.entity;
            let identity = Door { model: d.model, pos: d.pos, state: 0, open: 0. };
            if !matches_entity(m, g, &identity) || self.door_of(m, g) != Ok(Some(handle)) {
                self.known.remove(&handle);
                self.counts.invalid += 1;
                continue;
            }
            let Some(ratio) = self.ratio(m, handle) else {
                if !self.active() { return; }
                if let Some(d) = self.known.get_mut(&handle) { d.pending_unlock = false; }
                continue;
            };
            let locked = self.locked(m, handle);
            if !self.active() {
                return;
            }
            if self.agree < CLOSED_ENOUGH {
                self.check_closed(m, handle, ratio);
                if !self.active() {
                    return;
                }
            }
            if let Some(d) = self.known.get_mut(&handle) {
                d.ratio = ratio;
                d.open_since = open_since(d.open_since, ratio, now);
                if d.observe_lock(locked) { self.counts.transitions += 1; }
                let k = (d.model, d.pos.map(|v| (v * 100.).round() as i32));
                if locked == Some(true) {
                    self.unlocked.remove(&k);
                    self.owned.remove(&k);
                } else if locked == Some(false) {
                    if d.unlock && self.unlocked.len() < 512 { self.unlocked.insert(k); }
                    d.unlock |= self.unlocked.contains(&k);
                }
            }
        }
        let dist = |p: [f32; 3]| anchors.iter().map(|a| dist3(*a, p)).fold(f32::INFINITY, f32::min);
        let cands: Vec<(f32, Door)> = self.known.values().filter_map(|d| wire_state(d, now).map(|w| (dist(d.pos), w))).collect();
        let round = choose(cands, MAX_DOORS);
        let changed = self.sent_round.as_ref() != Some(&round);
        let due = self.last_send.is_none_or(|t| now.saturating_duration_since(t) >= SEND_EVERY);
        if !(changed || due) {
            return;
        }
        self.round = self.round.wrapping_add(1);
        f.session.send_doors(self.round, &round);
        self.counts.rounds += 1;
        self.counts.sent += round.len() as u64;
        self.last_send = Some(now);
        self.sent_round = Some(round);
    }

    pub(crate) fn refresh_host(&mut self) {
        // Finish any in-progress listing through the normal bounded walker.
        self.last_scan = None;
        self.last_sample = None;
        self.last_send = None;
    }

    fn forget_host(&mut self, m: &Mod) {
        self.drop_listing(m);
        self.sample_at = 0;
        self.no_anchor = false;
        self.last_scan = None;
        self.last_sample = None;
        for ((model, pos), (g, h, flag)) in std::mem::take(&mut self.owned) {
            let d = Door { model, pos: pos.map(|v| v as f32 / 100.), state: 0, open: 0. };
            if matches_entity(m, g, &d) && self.door_of(m, g) == Ok(Some(h))
                && read_flag(m, h, flag) == Some(false) {
                call(m, SET_DOOR_FLAG, "SET_DOOR_FLAG", &Args::new().u64(h).u64(flag as u64).bool(true));
            }
        }
        self.unlocked.clear();
        self.known.clear();
        self.not_doors.clear();
        self.sent_round = None;
        self.last_send = None;
        self.no_objects = 0;
    }

    // ---- The guest.

    fn guest_step(&mut self, m: &Mod, f: &Frame) {
        let now = Instant::now();
        for (round, doors) in f.session.take_doors() {
            self.counts.taken += 1;
            self.book.take(round, doors, now);
        }
        let me_at = f.me_state.map(|s| s.pos);
        let wanted: Vec<Door> = self.book.wanted(now).into_iter().filter(|d| me_at.is_some_and(|p| dist3(p, d.pos) <= SHOW_RADIUS)).collect();
        let mine: HashSet<Key> = self.mine.keys().copied().collect();
        let (add, drop) = plan(&wanted, &mine);
        for k in drop {
            self.release(m, k);
        }
        for d in &wanted {
            let k = key(d);
            if add.contains(&k) {
                self.mine.insert(k, Mine { want: d.clone(), slot: Slot::Look(now), applied: Applied::default(), pushed: None, last_check: None, seen_locked: false, unlocked_reads: 0, requested: None, pending: None, failed: 0, flag: self.flag() });
            } else if let Some(c) = self.mine.get_mut(&k) {
                if (c.want.state ^ d.state) & door::LOCKED != 0 {
                    c.failed = 0;
                    c.pending = None;
                    c.seen_locked = false;
                    c.unlocked_reads = 0;
                }
                c.want = d.clone();
            }
        }
        let mut looks = 0;
        let mut keys: Vec<Key> = self.mine.keys().copied().collect();
        keys.sort_unstable();
        let (batch, next) = in_turn(keys.len(), self.guest_cursor, CHECKS_PER_FRAME);
        self.guest_cursor = next;
        for k in batch.into_iter().map(|i| keys[i]) {
            let Some(c) = self.mine.get(&k) else { continue };
            match c.slot {
                Slot::Look(when) if now >= when && looks < LOOKS_PER_FRAME => {
                    looks += 1;
                    self.look(m, k, now);
                }
                Slot::Own { handle, entity } => self.keep(m, f, k, handle, entity, now),
                Slot::Look(_) => {}
            }
            if !self.active() {
                return;
            }
        }
    }

    /// Finds the guest's own door matching the host's `k`.
    fn look(&mut self, m: &Mod, k: Key, now: Instant) {
        let Some(want) = self.mine.get(&k).map(|c| c.want.clone()) else { return };
        let g = Some(world::closest_object(m, v3(want.pos), MATCH_RADIUS, want.model));
        self.checks.first(Nat::Closest, || format!("{g:?} for {:016x}", want.model));
        let found = match g.filter(|g| g.is_some()) {
            Some(g) if world::model_of(m, g) == Some(want.model) => {
                self.right_models += 1;
                Some(g)
            }
            Some(_) => {
                self.wrong_models += 1;
                None
            }
            None => None,
        };
        if found.is_none() && self.right_models == 0 && self.wrong_models >= WRONG_MODELS {
            self.give_up(m, format!("the closest listed object gave {WRONG_MODELS} objects of another model and none of the one asked"));
            return;
        }
        // Do not let two close, identical leaves resolve to one object.
        let found = found.filter(|&g| matches_entity(m, g, &want)
            && !self.mine.iter().any(|(other, c)| *other != k && c.want.model == want.model
                && dist3(c.want.pos, want.pos) < 0.9));
        let handle = match found.map(|g| self.door_of(m, g)) {
            Some(Err(())) => {
                self.give_up(m, format!("{} could not be called", Nat::DoorOf.name()));
                return;
            }
            Some(Ok(h)) => h,
            None => None,
        };
        let handle = handle.filter(|h| !self.mine.values().any(|v| matches!(v.slot, Slot::Own { handle, .. } if handle == *h)));
        let Some(c) = self.mine.get_mut(&k) else { return };
        match (found, handle) {
            (Some(entity), Some(handle)) => {
                self.counts.matched += 1;
                c.slot = Slot::Own { handle, entity };
            }
            (Some(_), None) => {
                self.counts.not_found += 1;
                c.slot = Slot::Look(now + LOOK_AGAIN);
            }
            (None, _) => {
                self.counts.not_found += 1;
                c.slot = Slot::Look(now + LOOK_AGAIN);
            }
        }
    }

    /// Keeps one of the guest's doors as the host's is.
    fn keep(&mut self, m: &Mod, f: &Frame, k: Key, handle: u64, entity: Guid, now: Instant) {
        let Some(c) = self.mine.get_mut(&k) else { return };
        if c.last_check.is_some_and(|at| now.saturating_duration_since(at) < SAMPLE_EVERY) { return; }
        c.last_check = Some(now);
        let here = matches_entity(m, entity, &c.want) && self.door_of(m, entity) == Ok(Some(handle));
        if !here || self.handles.is_none(handle) {
            if let Some(c) = self.mine.get_mut(&k) {
                // Streamed out (and in again later, as a new object).
                c.slot = Slot::Look(now + LOOK_AGAIN);
                c.applied = Applied::default();
                c.pushed = None;
                c.seen_locked = false;
                c.unlocked_reads = 0;
                c.pending = None;
                c.failed = 0;
                c.requested = None;
            }
            return;
        }
        let Some((want, mut applied, pushed)) = self.mine.get(&k).map(|c| (c.want.clone(), c.applied, c.pushed)) else { return };
        // The door's own state, read before anything is written to it (and
        // again on later frames while a read failed).
        let mut first_ratio = None;
        let Some(actual) = self.locked(m, handle) else {
            if let Some(c) = self.mine.get_mut(&k) {
                c.seen_locked = false;
                c.unlocked_reads = 0;
            }
            return;
        };
        applied.was_locked.get_or_insert(actual);
        let Some(c) = self.mine.get_mut(&k) else { return };
        if let Some(expected) = c.pending.take() {
            if expected == actual {
                self.counts.lock_ok += 1;
                c.failed = 0;
            } else {
                self.counts.lock_failed += 1;
                c.failed = c.failed.saturating_add(1);
            }
        }
        if (want.state & door::LOCKED != 0) == actual { c.failed = 0; }
        if c.failed >= 3 { return; }
        let near = f.effects && f.me_state.is_some_and(|s| !s.dead && !s.scene && s.vehicle.is_none()
            && dist3(s.pos, want.pos) <= 3.);
        if actual || want.state & door::LOCKED == 0 || !near {
            c.seen_locked = actual && near;
            c.unlocked_reads = 0;
        } else if c.seen_locked {
            c.unlocked_reads = c.unlocked_reads.saturating_add(1);
            if c.unlocked_reads >= 2 && c.unlocked_reads <= 10
                && let Some(round) = self.book.current && c.requested != Some(round) {
                f.session.request_unlock(round, want.clone());
                self.counts.proposals += 1;
                c.requested = Some(round);
            }
            if c.unlocked_reads <= 10 { return; }
            c.seen_locked = false;
        }
        if applied.locked.is_some_and(|l| l != actual) { applied.locked = None; }
        if applied.was_ratio.is_none() {
            first_ratio = self.ratio(m, handle);
            applied.was_ratio = first_ratio;
            if !self.active() {
                return;
            }
        }
        let now_ratio = match first_ratio {
            Some(r) => Some(r),
            None if want.state & door::OPEN != 0 => self.ratio(m, handle),
            None => None,
        };
        if !self.active() {
            return;
        }
        if applied.open.is_some() && now_ratio.is_some_and(|r| want.state & door::OPEN != 0 && (r - want.open).abs() <= RATIO_OFF) {
            self.counts.held += 1;
        }
        // Kept up to date before each write, so a give-up part way through
        // undoes exactly what went through.
        if let Some(c) = self.mine.get_mut(&k) {
            c.applied = applied;
        }
        let observed = Applied { locked: Some(actual), ..applied };
        for a in acts(&want, observed, now_ratio, pushed.map(|t| now.saturating_duration_since(t))) {
            if !self.act(m, handle, a) {
                return;
            }
            applied = after(applied, a);
            if let Some(c) = self.mine.get_mut(&k) {
                c.applied = applied;
                if let Act::Lock(on) = a { c.pending = Some(on); }
                if let Act::Ratio(_) = a {
                    c.pushed = Some(now);
                }
            }
        }
    }

    /// Gives one door back as this game had it before: only what this mod
    /// changed, back to the flag and ratio it read first.
    fn release(&mut self, m: &Mod, k: Key) {
        let Some(c) = self.mine.remove(&k) else { return };
        if let Slot::Own { handle, entity } = c.slot
            && matches_entity(m, entity, &c.want) && self.door_of(m, entity) == Ok(Some(handle))
        {
            let mut owned = c.applied;
            if owned.locked.is_some() && read_flag(m, handle, c.flag) != owned.locked { owned.locked = None; }
            if let Some(value) = owned.open
                && call(m, GET_DOOR_OPEN_RATIO, "GET_DOOR_OPEN_RATIO", &Args::new().u64(handle))
                    .is_none_or(|r| !sane_ratio(r.float()) || (r.float() - value).abs() > RATIO_OFF) {
                owned.open = None;
            }
            let steps = undo(owned);
            if !steps.is_empty() {
                self.counts.undone += 1;
            }
            for a in steps {
                // Not through `act`: giving up from here would recurse.
                match a {
                    Act::Lock(on) => call(m, SET_DOOR_FLAG, "SET_DOOR_FLAG", &Args::new().u64(handle).u64(c.flag as u64).bool(on)),
                    Act::Ratio(r) => call(m, SET_DOOR_OPEN_RATIO, "SET_DOOR_OPEN_RATIO", &Args::new().u64(handle).float(r).int(0).bool(true)),
                };
            }
        }
    }

    fn release_all(&mut self, m: &Mod, why: &str) {
        if self.mine.is_empty() {
            return;
        }
        let n = self.mine.len();
        let keys: Vec<Key> = self.mine.keys().copied().collect();
        for k in keys {
            self.release(m, k);
        }
        dlog!(Info, "doors", "gave {n} doors back to the map: {why}");
    }
}

fn matches_entity(m: &Mod, g: Guid, d: &Door) -> bool {
    world::exists(m, g) && world::model_of(m, g) == Some(d.model)
        && call(m, n::IS_ENTITY_AN_OBJECT, "IS_ENTITY_AN_OBJECT", &Args::new().guid(g)).is_some_and(Result4::bool)
        && world::coords(m, g).is_some_and(|p| dist3(arr(p), d.pos) <= 0.45)
        && crate::crowd::mission_entity(m, g) == Some(false)
}

fn read_flag(m: &Mod, h: u64, flag: i32) -> Option<bool> {
    call(m, GET_DOOR_FLAG, "GET_DOOR_FLAG", &Args::new().u64(h).u64(flag as u64))
        .and_then(|r| sane_bool(r.0[0]))
}

impl Feature for Doors {
    fn name(&self) -> &'static str {
        "doors"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        if self.mine.values().any(|c| c.flag != self.flag()) {
            self.release_all(m, "flag changed");
            self.book.clear();
        }
        if !self.active() {
            self.deferred.clear();
            let _ = f.session.take_doors();
            self.release_all(m, "doors are off");
            if !self.known.is_empty() || self.listing.is_some() || !self.owned.is_empty() || !self.unlocked.is_empty() {
                self.forget_host(m);
            }
            self.book.clear();
            return None;
        }
        if f.hosting {
            self.release_all(m, "hosting now");
            self.book.clear();
            if f.effects && !f.local_scene { self.host_step(m, f); }
            else { self.drop_listing(m); let _ = f.session.take_doors(); }
        } else {
            self.deferred.clear();
            if !self.known.is_empty() || self.listing.is_some() || !self.owned.is_empty() || !self.unlocked.is_empty() {
                self.forget_host(m);
            }
            if f.effects && !f.local_scene { self.guest_step(m, f); }
            else { let _ = f.session.take_doors(); }
        }
        None
    }

    fn idle(&mut self, m: &Mod, _me: Option<Guid>) {
        self.deferred.clear();
        self.release_all(m, "not connected");
        if !self.known.is_empty() || self.listing.is_some() || !self.owned.is_empty() || !self.unlocked.is_empty() {
            self.forget_host(m);
        }
        self.book.clear();
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        let [first, rest @ ..] = words else { return None };
        if !first.eq_ignore_ascii_case("doors") {
            return None;
        }
        const HOW: &str = "use: doors [status] | doors on|off | doors lockflag <0-31>|default";
        let rest: Vec<String> = rest.iter().map(|w| w.to_ascii_lowercase()).collect();
        let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
        Some(match rest.as_slice() {
            [] | ["status"] => Ok(self.describe()),
            ["on"] => {
                self.on = true;
                Ok("doors on (experimental): the host sends its locked and held-open doors; the guest sets its own to match".into())
            }
            ["off"] => {
                self.on = false;
                Ok("doors off: each game keeps its own".into())
            }
            ["lockflag", "default"] => {
                self.lock_flag = None;
                Ok(format!("door flag {LOCK_FLAG} is taken for \"locked\" (the default)"))
            }
            ["lockflag", v] => match v.parse::<i32>() {
                Ok(n) if (0..32).contains(&n) => {
                    self.lock_flag = Some(n);
                    Ok(format!("door flag {n} is taken for \"locked\" (both players need the same)"))
                }
                _ => Err(HOW.into()),
            },
            _ => Err(HOW.into()),
        })
    }

    fn reset(&mut self, m: &Mod, _me: Option<Guid>) {
        self.release_all(m, "the session ended");
        self.forget_host(m);
        self.book.clear();
        self.disagree = 0;
        self.agree = 0;
    }

    fn natives(&self) -> &'static [(&'static str, u64)] {
        NATIVES
    }

    fn experimental(&self) -> bool {
        true
    }

    fn kept(&self) -> Vec<(&'static str, String)> {
        vec![("doors_on", self.on.to_string()), ("doors_lockflag", self.lock_flag.map_or_else(String::new, |n| n.to_string()))]
    }

    fn restore(&mut self, key: &str, value: &str) {
        match key {
            "doors_on" => self.on = value == "true",
            "doors_lockflag" => self.lock_flag = value.parse().ok().filter(|n| (0..32).contains(n)),
            _ => {}
        }
    }

    fn describe(&self) -> String {
        let c = &self.counts;
        let state = match (&self.broken, self.active()) {
            (Some(why), _) => format!("off for this game run ({why})"),
            (None, true) => "on".to_owned(),
            (None, false) => "off".to_owned(),
        };
        format!(
            "doors {state} (lock flag {}): host scans {}, objects asked {}, doors followed {}, rounds {}, doors sent {}; guest packets {}, copying {}, own matched {}, none found {}, locks set {}, ratios set {}, given back {}; IS_DOOR_CLOSED agreed {} / disagreed {}; nonsense: ratio {}, flag {}",
            self.flag(),
            c.scans,
            c.probed,
            self.known.len(),
            c.rounds,
            c.sent,
            c.taken,
            self.mine.len(),
            c.matched,
            c.not_found,
            c.locks,
            c.ratios,
            c.undone,
            self.agree,
            self.disagree,
            self.checks.strikes(Nat::Ratio),
            self.checks.strikes(Nat::Flag),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_door(model: u64, x: f32, state: u8, open: f32) -> Door {
        Door { model, pos: [x, 2.0, 3.0], state, open }
    }

    fn host(locked: bool, ratio: f32, open_since: Option<Instant>) -> HostDoor {
        HostDoor { handle: 7, entity: Guid::NONE, seen: Instant::now(), model: 5, pos: [1.0, 2.0, 3.0], ratio, locked, open_since, unlock: false, pending_unlock: false }
    }

    #[test]
    fn unlock_survives_a_brief_swing_and_relock_wins() {
        let now = Instant::now();
        let mut d = host(true, 0.7, Some(now));
        assert!(!d.observe_lock(Some(false)));
        assert!(!d.observe_lock(None));
        assert!(!d.observe_lock(Some(false)));
        d.ratio = 0.;
        assert!(d.observe_lock(Some(false)));
        let w = wire_state(&d, now).unwrap();
        assert_eq!(w.state, 0);
        assert_eq!(acts(&w, Applied::read(true, 0.), None, None), vec![Act::Lock(false)]);
        d.observe_lock(Some(true));
        assert_eq!(wire_state(&d, now).unwrap().state, door::LOCKED);
    }

    #[test]
    fn proposals_require_exact_current_locked_entry_and_proximity() {
        let sent = [a_door(7, 1., door::LOCKED, 0.)];
        let d = a_door(7, 1., 0, 0.);
        assert!(requested(4, 4, &d, &sent, d.pos));
        assert!(!requested(3, 4, &d, &sent, d.pos));
        assert!(!requested(4, 4, &d, &sent, [9.; 3]));
        assert!(!requested(4, 4, &a_door(7, 1.1, 0, 0.), &sent, d.pos));
        assert!(!requested(4, 4, &d, std::slice::from_ref(&d), d.pos));
    }

    #[test]
    fn only_doors_not_as_the_map_has_them_are_sent() {
        let now = Instant::now();
        let long_ago = now.checked_sub(HELD + Duration::from_millis(10));
        assert_eq!(wire_state(&host(false, 0.0, None), now), None, "shut and unlocked");
        let swinging = open_since(None, 0.6, now);
        assert_eq!(wire_state(&host(false, 0.6, swinging), now), None, "pushed open a moment ago");
        if let Some(t) = long_ago {
            let held = wire_state(&host(false, 0.62, Some(t)), now).unwrap();
            assert_eq!(held.state, door::OPEN);
            assert!((held.open - 0.6).abs() < 1e-6, "held open, sent to the step: {}", held.open);
        }
        let shut = wire_state(&host(true, 0.01, None), now).unwrap();
        assert_eq!((shut.state, shut.open), (door::LOCKED, 0.0));
        let both = wire_state(&host(true, -0.98, None), now).unwrap();
        assert_eq!((both.state, both.open), (door::LOCKED | door::OPEN, -1.0), "locked open counts at once");
        assert!(both.is_sane());
    }

    #[test]
    fn a_door_is_open_from_when_it_first_opened() {
        let t = Instant::now();
        let later = t + Duration::from_secs(1);
        assert_eq!(open_since(None, 0.5, t), Some(t));
        assert_eq!(open_since(Some(t), -0.5, later), Some(t), "still open: since then");
        assert_eq!(open_since(Some(t), 0.05, later), None, "shut again");
        assert_eq!(quantise(-0.01), 0.0);
        assert!(quantise(-0.01).is_sign_positive());
        assert_eq!(quantise(1.004), 1.0);
    }

    #[test]
    fn rounds_are_in_a_fixed_order_and_nearest_first_within_the_cap() {
        let a = a_door(1, 0.0, door::LOCKED, 0.0);
        let b = a_door(2, 0.0, door::LOCKED, 0.0);
        let c = a_door(1, 5.0, door::OPEN, 0.5);
        assert_eq!(canonical(vec![c.clone(), b.clone(), a.clone()]), canonical(vec![a.clone(), c.clone(), b.clone()]), "the same round either way");
        let chosen = choose(vec![(30.0, a.clone()), (2.0, b.clone()), (10.0, c.clone())], 2);
        assert_eq!(chosen, canonical(vec![b, c]), "the far one is left out");
    }

    #[test]
    fn a_rounds_packets_add_up_and_a_newer_round_replaces_it() {
        let t = Instant::now();
        let a = a_door(1, 0.0, door::LOCKED, 0.0);
        let b = a_door(2, 0.0, door::OPEN, 0.5);
        let mut book = Book::default();
        book.take(7, vec![a.clone()], t);
        book.take(7, vec![b.clone()], t);
        assert_eq!(book.wanted(t), canonical(vec![a.clone(), b.clone()]), "two packets, one round");
        book.take(8, vec![b.clone()], t + Duration::from_millis(100));
        assert_eq!(book.wanted(t + Duration::from_millis(200)).len(), 2, "a's packet of round 8 may still come");
        assert_eq!(book.wanted(t + Duration::from_millis(100) + GRACE), vec![b.clone()], "round 8 had no a: it is shut now");
        book.take(6, vec![a.clone()], t + Duration::from_millis(600));
        assert_eq!(book.wanted(t + Duration::from_millis(700)), vec![b.clone()], "a late packet of an older round is ignored");
        book.take(9, vec![], t + Duration::from_millis(800));
        assert!(book.wanted(t + Duration::from_millis(800)).is_empty(), "an empty round: all shut at once");
    }

    #[test]
    fn rounds_wrap_round_and_a_quiet_host_lets_go() {
        let t = Instant::now();
        let a = a_door(1, 0.0, door::LOCKED, 0.0);
        let mut book = Book::default();
        book.take(u32::MAX, vec![a.clone()], t);
        book.take(0, vec![a.clone()], t);
        assert_eq!(book.current, Some(0), "0 comes after u32::MAX");
        assert_eq!(book.wanted(t + GRACE), vec![a.clone()]);
        book.take(u32::MAX, vec![a.clone()], t + HOST_QUIET);
        book.take(0, vec![a.clone()], t + HOST_QUIET);
        assert!(book.wanted(t + HOST_QUIET + Duration::from_millis(1)).is_empty(), "nothing heard for a while");
    }

    #[test]
    fn doors_are_taken_up_and_let_go_as_the_rounds_change() {
        let a = a_door(1, 0.0, door::LOCKED, 0.0);
        let b = a_door(2, 0.0, door::OPEN, 0.5);
        let gone = a_door(3, 1.0, 0, 0.0);
        let mine: HashSet<Key> = [key(&a), key(&gone)].into_iter().collect();
        let (add, drop) = plan(&[a.clone(), b.clone()], &mine);
        assert_eq!(add, vec![key(&b)]);
        assert_eq!(drop, vec![key(&gone)]);
        let (add, drop) = plan(&[], &mine);
        assert!(add.is_empty());
        assert_eq!(drop.len(), 2, "an empty round gives every door back");
        assert_ne!(key(&a), key(&a_door(1, 0.01, 0, 0.0)), "a centimetre off is another door");
        assert_eq!(key(&a), key(&a_door(1, 0.001, 1, 0.3)), "the state is not part of its name");
    }

    #[test]
    fn the_guest_locks_opens_and_keeps_pushing_a_door_that_swings_back() {
        let free = Applied::read(false, 0.0);
        let locked = a_door(1, 0.0, door::LOCKED, 0.0);
        assert_eq!(acts(&locked, free, None, None), vec![Act::Lock(true)]);
        let set_lock = after(free, Act::Lock(true));
        assert!(acts(&locked, set_lock, None, None).is_empty(), "done already");
        let open = a_door(1, 0.0, door::OPEN, 0.5);
        assert_eq!(acts(&open, free, Some(0.0), None), vec![Act::Ratio(0.5)]);
        let set = after(free, Act::Ratio(0.5));
        assert_eq!(set.open, Some(0.5));
        assert!(acts(&open, set, Some(0.48), Some(Duration::from_secs(2))).is_empty(), "where it should be");
        assert_eq!(acts(&open, set, Some(0.1), Some(Duration::from_secs(2))), vec![Act::Ratio(0.5)], "swung back: pushed again");
        assert!(acts(&open, set, Some(0.1), Some(Duration::from_millis(100))).is_empty(), "not every frame");
        let both = a_door(1, 0.0, door::LOCKED | door::OPEN, -1.0);
        assert_eq!(acts(&both, set, Some(0.5), None), vec![Act::Lock(true), Act::Ratio(-1.0)], "now locked open the other way");
        let locked_open = after(set, Act::Lock(true));
        assert_eq!(acts(&open, locked_open, Some(0.5), Some(Duration::from_secs(2))), vec![Act::Lock(false)]);
        assert_eq!(acts(&locked, locked_open, None, None), vec![Act::Ratio(0.0)], "the host shut it, still locked: back to the door's own ratio");
    }

    #[test]
    fn the_guests_own_lock_and_ratio_are_given_back_as_they_were() {
        // Locked by default in the guest's game, and the host's is locked too:
        // nothing written, nothing undone.
        let own_locked = Applied::read(true, 0.0);
        let locked = a_door(1, 0.0, door::LOCKED, 0.0);
        assert!(acts(&locked, own_locked, None, None).is_empty(), "already locked: not written");
        assert!(undo(own_locked).is_empty(), "never unlocked on release");
        // The host's is unlocked and held open: unlocked for it, then locked again on release.
        let open = a_door(1, 0.0, door::OPEN, 0.5);
        let done = acts(&open, own_locked, Some(0.0), None).into_iter().fold(own_locked, after);
        assert_eq!((done.locked, done.open), (Some(false), Some(0.5)));
        assert_eq!(undo(done), vec![Act::Lock(true), Act::Ratio(0.0)], "back to locked and shut");
        assert_eq!(undo(done).into_iter().fold(done, after), own_locked, "nothing of this mod's left");
        // Open in the guest's own game: given back open, not shut.
        let own_open = Applied::read(false, 0.8);
        let shut_locked = acts(&locked, own_open, None, None).into_iter().fold(own_open, after);
        assert_eq!(shut_locked.open, None, "the host's is shut: the guest's own ratio is left alone");
        assert_eq!(undo(shut_locked), vec![Act::Lock(false)]);
        let pushed = acts(&open, own_open, Some(0.8), None).into_iter().fold(own_open, after);
        assert_eq!(undo(pushed), vec![Act::Ratio(0.8)], "back to its own 0.8");
        assert_eq!(acts(&locked, pushed, None, None), vec![Act::Lock(true), Act::Ratio(0.8)], "the host's shut again: the guest's back to its own");
        // A read that failed: that property is neither written nor given back.
        let no_flag = Applied { was_ratio: Some(0.0), ..Applied::default() };
        assert!(acts(&locked, no_flag, None, None).is_empty(), "lock not known: not written");
        assert_eq!(acts(&open, no_flag, Some(0.0), None), vec![Act::Ratio(0.5)]);
        let no_ratio = Applied { was_locked: Some(false), ..Applied::default() };
        assert_eq!(acts(&open, no_ratio, Some(0.0), None), vec![], "ratio not known: not written");
        let mut odd = Applied { was_locked: None, was_ratio: None, locked: Some(true), open: Some(0.5) };
        assert!(undo(odd).is_empty(), "nothing known to give back");
        odd.was_ratio = Some(0.2);
        assert_eq!(undo(odd), vec![Act::Ratio(0.2)]);
    }

    #[test]
    fn only_what_was_set_is_undone() {
        let free = Applied::read(false, 0.0);
        assert!(undo(Applied::default()).is_empty(), "nothing read, nothing touched");
        assert!(undo(free).is_empty(), "nothing set, nothing touched");
        assert_eq!(undo(Applied { locked: Some(true), ..free }), vec![Act::Lock(false)]);
        assert_eq!(undo(Applied { open: Some(-0.4), ..free }), vec![Act::Ratio(0.0)]);
        assert_eq!(undo(Applied { locked: Some(true), open: Some(1.0), ..free }), vec![Act::Lock(false), Act::Ratio(0.0)]);
        // The bookkeeping follows each act, so undo matches what was done.
        let want = a_door(1, 0.0, door::LOCKED | door::OPEN, 0.7);
        let applied = acts(&want, free, None, None).into_iter().fold(free, after);
        assert_eq!((applied.locked, applied.open), (Some(true), Some(0.7)));
        assert_eq!(undo(applied).into_iter().fold(applied, after), free, "back to as this game had it");
    }

    #[test]
    fn a_late_duplicate_or_emptied_packet_of_the_current_round_wipes_nothing() {
        let t = Instant::now();
        let a = a_door(1, 0.0, door::LOCKED, 0.0);
        let b = a_door(2, 0.0, door::OPEN, 0.5);
        let mut book = Book::default();
        book.take(7, vec![a.clone(), b.clone()], t);
        // coop-net drops doors it can't take: a duplicate (or garbled) packet
        // of round 7 drained later comes as (7, []).
        book.take(7, vec![], t + Duration::from_millis(50));
        assert_eq!(book.wanted(t + Duration::from_millis(60)), canonical(vec![a.clone(), b.clone()]), "round 7 still has both");
        assert_eq!(book.wanted(t + GRACE + Duration::from_millis(60)), canonical(vec![a.clone(), b.clone()]), "and after the grace too");
        book.take(8, vec![], t + Duration::from_millis(900));
        assert!(book.wanted(t + Duration::from_millis(900)).is_empty(), "an empty batch starting round 8: none");
        book.take(8, vec![a.clone()], t + Duration::from_millis(950));
        book.take(8, vec![], t + Duration::from_millis(960));
        assert_eq!(book.wanted(t + Duration::from_millis(970)), vec![a.clone()], "round 8's own empty duplicate");
    }

    #[test]
    fn a_listing_is_read_a_few_items_a_frame() {
        let mut sets = vec![ItemSet { id: 1, size: 100, next: 0 }, ItemSet { id: 2, size: 30, next: 0 }];
        let mut read = Vec::new();
        let mut frames = 0;
        while !sets.iter().all(ItemSet::done) {
            let got = next_items(&mut sets, LISTED_PER_FRAME);
            assert!(got.len() <= LISTED_PER_FRAME);
            read.extend(got);
            frames += 1;
            assert!(frames < 100);
        }
        assert_eq!(frames, 3, "130 items, 64 a frame");
        assert_eq!(read.len(), 130);
        assert_eq!(read[0], (1, 0));
        assert_eq!(read[99], (1, 99));
        assert_eq!(read[100], (2, 0));
        assert_eq!(read[129], (2, 29));
        assert!(next_items(&mut sets, LISTED_PER_FRAME).is_empty(), "nothing more");
        let mut empty = vec![ItemSet { id: 3, size: 0, next: 0 }];
        assert!(next_items(&mut empty, 64).is_empty() && empty[0].done(), "an empty set is done at once");
        let full = 2 * MAX_LISTED as usize;
        assert!(full.div_ceil(LISTED_PER_FRAME) <= 32, "two full sets well within a second at 60 fps");
    }

    #[test]
    fn deferred_probes_rotate_across_dense_lists() {
        let mut cursor = 0;
        let mut seen = HashSet::new();
        let all: Vec<_> = (0..123).collect();
        for _ in 0..3 {
            let batch = queue_candidates(&all, &mut cursor);
            assert_eq!(batch.len(), 48);
            assert_eq!(batch.chunks(PROBES_PER_FRAME).count(), 12);
            seen.extend(batch);
        }
        assert_eq!(seen.len(), all.len());
        assert!(queue_candidates::<u8>(&[], &mut cursor).is_empty());
    }

    #[test]
    fn known_doors_are_sampled_in_turn() {
        assert_eq!(in_turn(0, 5, 8), (vec![], 0));
        assert_eq!(in_turn(3, 0, 8), (vec![0, 1, 2], 0), "fewer than the cap: all of them");
        assert_eq!(in_turn(20, 0, 8), ((0..8).collect(), 8));
        assert_eq!(in_turn(20, 16, 8), (vec![16, 17, 18, 19, 0, 1, 2, 3], 4), "round the end");
        assert_eq!(in_turn(5, 17, 2), (vec![2, 3], 4), "a cursor past a shrunk list");
        let mut seen = HashSet::new();
        let mut at = 0;
        for _ in 0..3 {
            let (picked, next) = in_turn(20, at, SAMPLED_PER_TICK);
            assert!(picked.len() <= SAMPLED_PER_TICK);
            seen.extend(picked);
            at = next;
        }
        assert_eq!(seen.len(), 20, "every door read within three ticks");
    }

    #[test]
    fn a_handle_given_for_several_objects_means_no_door() {
        let mut h = Handles::default();
        let at = |x: f32| [x * 10.0, 0.0, 0.0];
        assert_eq!(h.door(0, at(1.0)), None);
        assert_eq!(h.door(u64::MAX, at(1.0)), None);
        assert_eq!(h.door(0xffff_ffff, at(1.0)), None);
        for _ in 0..5 {
            assert_eq!(h.door(0x55, at(1.0)), Some(0x55), "the same door, whatever its object's id");
        }
        assert_eq!(h.door(0x66, at(2.0)), Some(0x66));
        assert_eq!(h.door(0x99, at(3.0)), Some(0x99));
        assert_eq!(h.door(0x99, at(4.0)), Some(0x99));
        assert_eq!(h.door(0x99, at(5.0)), None, "three places, one handle: the \"no door\" answer");
        assert!(h.is_none(0x99));
        assert_eq!(h.door(0x99, at(3.0)), None, "from then on");
        assert!(!h.is_none(0x55));
    }

    #[test]
    fn guessed_answers_are_checked() {
        assert!(sane_ratio(0.0) && sane_ratio(-1.0) && sane_ratio(1.005));
        assert!(!sane_ratio(f32::NAN) && !sane_ratio(2.0) && !sane_ratio(-37.0));
        assert_eq!(sane_bool(0), Some(false));
        assert_eq!(sane_bool(0xdead_0000_0000_0001), Some(true), "only the low word");
        assert_eq!(sane_bool(2), None);
        assert_eq!(agrees(true, 0.0), Some(true));
        assert_eq!(agrees(false, -0.8), Some(true));
        assert_eq!(agrees(true, 0.8), Some(false));
        assert_eq!(agrees(false, 0.0), Some(false));
        assert_eq!(agrees(true, 0.1), None, "closing");
        let mut c = Checks::default();
        for _ in 1..STRIKES {
            assert!(!c.strike(Nat::Ratio));
        }
        assert!(!c.strike(Nat::Flag), "counted apart");
        assert!(c.strike(Nat::Ratio), "the fifth");
        assert_eq!(c.strikes(Nat::Ratio), STRIKES);
    }

    #[test]
    fn commands() {
        let mut d = Doors::default();
        assert!(!d.on, "off by default");
        assert!(d.experimental());
        assert!(d.command(&["objects"]).is_none());
        assert!(d.command(&["doors"]).unwrap().unwrap().starts_with("doors off (lock flag 15)"));
        assert!(d.command(&["DOORS", "On"]).unwrap().is_ok());
        assert!(d.on && d.active());
        assert!(d.command(&["doors", "lockflag", "4"]).unwrap().is_ok());
        assert_eq!(d.flag(), 4);
        assert!(d.command(&["doors", "lockflag", "40"]).unwrap().is_err());
        assert!(d.command(&["doors", "dance"]).unwrap().is_err());
        let mut k = Doors::default();
        for (key, v) in &d.kept() {
            k.restore(key, v);
        }
        assert!(k.on);
        assert_eq!(k.flag(), 4);
        assert!(d.command(&["doors", "lockflag", "default"]).unwrap().is_ok());
        assert_eq!(d.flag(), LOCK_FLAG);
        let mut r = Doors::default();
        for (key, v) in &d.kept() {
            r.restore(key, v);
        }
        assert_eq!(r.lock_flag, None, "the default kept as none");
        d.broken = Some("test".into());
        assert!(!d.active());
        assert!(d.describe().contains("off for this game run (test)"));
    }
}
