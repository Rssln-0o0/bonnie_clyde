//! What the crowd's people and cars are doing, past where they are: whom a
//! ped aims and shoots at (gap 2 of `docs/world-sync.md`), a car's doors,
//! tyres, windows and lights (gap 3), and a ped's coarse task (gap 7).
//!
//! The pure parts (packing bits, mapping targets, what changed) are here
//! with their tests; so are the natives they need that `world.rs` lacks.
//! Several of those are unnamed in this build and guessed from where their
//! handler sits and how the game's scripts call them (see `NATIVES`): each
//! read is a [`Trial`] that logs its first answers and stops itself after a
//! few that make no sense.

use std::time::Duration;

use coop_net::ent;
use larp_mod_api::{Args, Guid, Mod, Result4, Vector3};

use super::call;
use crate::debug::dlog;
use crate::world;

// ---- Natives without a name in this build, guessed.

/// `IS_VEHICLE_TYRE_BURST (v i i) -> q`, guessed: the only `(v i i)` handler
/// between `IS_VEHICLE_STUCK_TIMER_UP` and `IS_VEHICLE_WINDOW_INTACT`
/// (title+0x4a8aaf0, 42 script calls). Vehicle, wheel, completely.
pub(super) const IS_VEHICLE_TYRE_BURST: u64 = 0x0522_993d_5719_2214;
/// `SET_VEHICLE_TYRE_BURST (v i i f)`, guessed: just before
/// `SET_VEHICLE_TYRES_CAN_BURST` (this build sorts `_` before letters), and
/// the scripts pass 1000.0 last, as GTA V's scripts do (title+0x4a94c70).
pub(super) const SET_VEHICLE_TYRE_BURST: u64 = 0x7ebe_f0d1_e7e8_8c8d;
/// `SET_VEHICLE_FULLBEAM (v i)`, guessed: between `SET_VEHICLE_FORWARD_SPEED`
/// and `SET_VEHICLE_HANDBRAKE`, and called right after `SET_VEHICLE_LIGHTS`
/// in the scripts (title+0x4a93480).
pub(super) const SET_VEHICLE_FULLBEAM: u64 = 0x9408_ec23_8c9c_66b2;
/// `SET_VEHICLE_INDICATOR_LIGHTS (v i i)`, guessed: the only `(v i i)`
/// between `SET_VEHICLE_HAS_UNBREAKABLE_LIGHTS` and
/// `SET_VEHICLE_INDIVIDUAL_DOORS_LOCKED` (title+0x4a938a0). Vehicle,
/// which (0 right, 1 left in GTA V), on.
pub(super) const SET_VEHICLE_INDICATOR_LIGHTS: u64 = 0x1561_a233_a564_614a;

/// The wheels read for burst tyres (front left, front right, rear left,
/// rear right; a bike's are 0 and 4).
pub(super) const WHEELS: [u8; 4] = [0, 1, 4, 5];
/// The windows read for smashed glass (the four side windows, the
/// windscreen, the rear screen).
pub(super) const WINDOWS: [u8; 6] = [0, 1, 2, 3, 6, 7];

/// The bits of `reads` (an index and whether it is so) that are so, for
/// indices under 8.
pub(super) fn bits(reads: impl IntoIterator<Item = (u8, bool)>) -> u8 {
    reads
        .into_iter()
        .filter(|&(i, yes)| yes && i < 8)
        .fold(0, |mask, (i, _)| mask | 1 << i)
}

/// A native whose shape or meaning is not confirmed in this build: its first
/// answers are logged, and it stops being used after [`Trial::MAX_BAD`]
/// answers that make no sense, or when nearly every answer is the unusual
/// one (a guessed yes/no that always says yes is not the native we think).
#[derive(Debug)]
pub(super) struct Trial {
    pub(super) name: &'static str,
    logged: u8,
    bad: u8,
    asked: u32,
    unusual: u32,
    pub(super) off: bool,
}

impl Trial {
    const MAX_BAD: u8 = 5;
    const LOG_FIRST: u8 = 3;
    /// After this many answers, more than 90% unusual ones turn it off.
    const JUDGE_AFTER: u32 = 40;

    pub(super) const fn new(name: &'static str) -> Self {
        Trial {
            name,
            logged: 0,
            bad: 0,
            asked: 0,
            unusual: 0,
            off: false,
        }
    }

    /// Takes one answer: `sane` whether it could be right, `unusual` whether
    /// it is the rare one (a burst tyre, a smashed window, a target). False
    /// when the answer is not to be believed.
    pub(super) fn answer(&mut self, sane: bool, unusual: bool, what: impl FnOnce() -> String) -> bool {
        if self.off {
            return false;
        }
        if self.logged < Self::LOG_FIRST {
            self.logged += 1;
            dlog!(
                Info,
                "crowd",
                "{} answer {}: {}{} (not yet confirmed in this build)",
                self.name,
                self.logged,
                what(),
                if sane { "" } else { ", which makes no sense" }
            );
        }
        if !sane {
            self.bad += 1;
            if self.bad >= Self::MAX_BAD {
                self.off = true;
                dlog!(Warn, "crowd", "{} gave {} answers that make no sense: not used again this session", self.name, self.bad);
            }
            return false;
        }
        self.asked += 1;
        if unusual {
            self.unusual += 1;
        }
        if self.asked == Self::JUDGE_AFTER && self.unusual * 10 > self.asked * 9 {
            self.off = true;
            dlog!(
                Warn,
                "crowd",
                "{} said the unusual thing {} times in {}: not the native it was taken for, not used again this session",
                self.name,
                self.unusual,
                self.asked
            );
            return false;
        }
        true
    }
}

/// A yes/no answer as the game leaves one: the low byte 0 or 1.
pub(super) fn yes_no(r: Result4) -> Option<bool> {
    match r.0[0] & 0xff {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Asks a yes/no native of `trial` with `args`; `None` when it is off, did
/// not run, or answered nonsense. `unusual_when` is the answer that is rare.
pub(super) fn ask(m: &Mod, trial: &mut Trial, hash: u64, args: &Args, unusual_when: bool) -> Option<bool> {
    if trial.off {
        return None;
    }
    let r = call(m, hash, trial.name, args)?;
    let got = yes_no(r);
    trial
        .answer(got.is_some(), got == Some(unusual_when), || format!("{:#x}", r.0[0]))
        .then_some(got)
        .flatten()
}

/// A setter guessed in this build (see `NATIVES`): called until a call fails
/// once, then left alone for the session, with a log line. A guessed hash
/// that the loader refuses, or that errors, is not the native we took it
/// for, and calling it again every change only fills the log (or worse).
#[derive(Debug)]
pub(super) struct Setter {
    pub(super) name: &'static str,
    pub(super) off: bool,
}

impl Setter {
    pub(super) const fn new(name: &'static str) -> Self {
        Setter { name, off: false }
    }

    /// Calls `call` unless switched off; a failure (`None`) switches it off.
    /// Whether it ran.
    pub(super) fn run<T>(&mut self, call: impl FnOnce() -> Option<T>) -> bool {
        if self.off {
            return false;
        }
        if call().is_some() {
            return true;
        }
        self.off = true;
        dlog!(Warn, "crowd", "{} failed: not called again this session", self.name);
        false
    }
}

/// The guessed setters of a car copy's look, each with its own switch.
#[derive(Debug)]
pub(super) struct Setters {
    pub(super) tyre: Setter,
    pub(super) fullbeam: Setter,
    pub(super) indicators: Setter,
}

impl Default for Setters {
    fn default() -> Self {
        Setters {
            tyre: Setter::new("SET_VEHICLE_TYRE_BURST (guessed)"),
            fullbeam: Setter::new("SET_VEHICLE_FULLBEAM (guessed)"),
            indicators: Setter::new("SET_VEHICLE_INDICATOR_LIGHTS (guessed)"),
        }
    }
}

/// Whether a door's angle ratio (`_GET_VEHICLE_DOOR_ANGLE_RATIO`) could be
/// one: finite and about 0 (shut) to 1 (wide open), a little either way.
pub(super) fn door_ratio_sane(ratio: f32) -> bool {
    ratio.is_finite() && (-1.01..=1.01).contains(&ratio)
}

/// Whether a sane door ratio is an open door.
pub(super) fn door_open(ratio: f32) -> bool {
    ratio > 0.1
}

// ---- The host's budget of slower reads.

/// What a vehicle's look turn `turn` reads, a few natives each: doors (6)
/// on its first turn and while it is slow, but only `near` a player (40 m:
/// further out nobody sees a door), tyres (4) on every fourth turn, windows
/// (6) on another. One kind a turn, so a turn costs at most 6 natives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LookRead {
    Nothing,
    Doors,
    Tyres,
    Windows,
}

pub(super) fn look_read(turn: u32, near: bool, slow: bool) -> LookRead {
    match turn % 4 {
        1 => LookRead::Tyres,
        3 => LookRead::Windows,
        _ if near && (turn == 0 || slow) => LookRead::Doors,
        _ => LookRead::Nothing,
    }
}

/// Up to `cap` of `wanting` (ids, in any order), taken in turn by number:
/// those after `*cursor` first, then from the lowest again. The cursor
/// moves to the last one taken, so every one wanting gets its turn within
/// `wanting.len() / cap` rounds, rounded up, however the list changes.
pub(super) fn take_turns(wanting: &[u16], cap: usize, cursor: &mut u16) -> Vec<u16> {
    let mut ids = wanting.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let split = ids.partition_point(|&id| id <= *cursor);
    let taken: Vec<u16> = ids[split..].iter().chain(&ids[..split]).take(cap).copied().collect();
    if let Some(&last) = taken.last() {
        *cursor = last;
    }
    taken
}

// ---- Gap 2: whom a ped aims at.

/// The entities with a meaning of their own on the host, for
/// [`map_target`].
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Roles {
    /// The host's player ped and the car it is in.
    pub(super) me: Option<Guid>,
    pub(super) my_car: Option<Guid>,
    /// The guest's stand-in, the copy of the guest's car, and the story's
    /// own ped of the guest's character while the guest steers it.
    pub(super) stand_in: Option<Guid>,
    pub(super) their_car: Option<Guid>,
    pub(super) companion: Option<Guid>,
}

/// What the host's ped `own` (numbered so) aims at, on the wire: the host,
/// the guest, another followed entity's number, or 0.
pub(super) fn map_target(target: Guid, own: u16, roles: &Roles, id_of: impl Fn(Guid) -> Option<u16>) -> u16 {
    if !target.is_some() {
        return 0;
    }
    let is = |g: Option<Guid>| g == Some(target);
    if is(roles.me) || is(roles.my_car) {
        ent::TARGET_HOST
    } else if is(roles.stand_in) || is(roles.their_car) || is(roles.companion) {
        ent::TARGET_GUEST
    } else {
        id_of(target).filter(|&id| id != own && id != 0 && id <= ent::MAX_ID).unwrap_or(0)
    }
}

/// On the guest: what a copy aims at, in its game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Aim {
    /// This player (the host's ped aims at the guest's stand-in).
    Me,
    /// The host's stand-in here (the host's ped aims at the host).
    Partner,
    /// The copy of another of the host's entities.
    Copy(u16),
    /// Only a point is known.
    Point([f32; 3]),
    Nothing,
}

pub(super) fn resolve(target: u16, aim: Option<[f32; 3]>) -> Aim {
    match target {
        ent::TARGET_GUEST => Aim::Me,
        ent::TARGET_HOST => Aim::Partner,
        0 => aim.map_or(Aim::Nothing, Aim::Point),
        id => Aim::Copy(id),
    }
}

/// How far from the aim point a drawn shot may land (m): the street's
/// gunmen are not marksmen, and their aim was taken on the other game.
const SPREAD: f32 = 0.9;

/// Where the `n`th shot of copy `id` at `at` goes: off the point by up to
/// [`SPREAD`] across and a little up or down, the same each time for the
/// same shot (no randomness to test around).
pub(super) fn scatter(id: u16, n: u32, at: [f32; 3]) -> [f32; 3] {
    let mut h = (u32::from(id) << 16 ^ n).wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    let unit = |b: u32| ((h >> b) & 0xff) as f32 / 255.0 * 2.0 - 1.0;
    [at[0] + unit(0) * SPREAD, at[1] + unit(8) * SPREAD, at[2] + 0.4 + unit(16) * 0.4]
}

/// `SHOOT_SINGLE_BULLET_BETWEEN_COORDS` from `ped`'s chest to `at`, hurting
/// what it hits by `damage` (0: only seen and heard). Live-tested
/// (TESTED.md): it needs the weapon's model loaded, which a ped holding it
/// somewhere near does.
pub(super) fn shoot(m: &Mod, ped: Guid, at: Vector3, weapon: u32, damage: i32) -> bool {
    let Some(p) = world::coords(m, ped) else {
        return false;
    };
    let (dx, dy) = (at.x - p.x, at.y - p.y);
    let flat = dx.hypot(dy).max(0.001);
    let from = Vector3::new(p.x + dx / flat * 0.7, p.y + dy / flat * 0.7, p.z + 0.45);
    let weapon = if weapon == 0 || weapon == world::UNARMED { world::PISTOL } else { weapon };
    let args = Args::new()
        .vector(from)
        .vector(at)
        .int(damage.max(0))
        .bool(true)
        .int(weapon as i32)
        .guid(ped)
        .bool(true)
        .float(-1.0)
        .bool(false);
    call(m, larp_mod_api::natives::SHOOT_SINGLE_BULLET_BETWEEN_COORDS, "SHOOT_SINGLE_BULLET_BETWEEN_COORDS", &args).is_some()
}

// ---- Gap 3: a car's detail.

/// What has been put on a vehicle copy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Look {
    pub(super) doors: u8,
    pub(super) tyres: u8,
    pub(super) windows: u8,
    /// [`LIGHT_FLAGS`] bits.
    pub(super) lights: u16,
}

/// The [`ent`] flags about a vehicle's lights and horn.
pub(super) const LIGHT_FLAGS: u16 =
    ent::LIGHTS | ent::HIGH_BEAMS | ent::INDICATOR_LEFT | ent::INDICATOR_RIGHT | ent::HORN;

/// What to do to a copy so it looks as the host's does, against what was
/// put on it (`None`: a fresh copy, all shut, whole and dark).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Changes {
    /// Doors to move, and whether open, by bit.
    pub(super) doors: u8,
    /// Tyres to burst and windows to smash: never mended here (a copy is
    /// made whole again only by being made again).
    pub(super) burst: u8,
    pub(super) smash: u8,
    /// Light flags that changed.
    pub(super) lights: u16,
}

impl Changes {
    pub(super) fn any(&self) -> bool {
        *self != Changes::default()
    }
}

pub(super) fn changes(applied: Option<Look>, want: Look) -> Changes {
    let was = applied.unwrap_or_default();
    Changes {
        doors: was.doors ^ want.doors,
        burst: want.tyres & !was.tyres,
        smash: want.windows & !was.windows,
        lights: (was.lights ^ want.lights) & LIGHT_FLAGS,
    }
}

// ---- Gap 7: a ped's task.

/// The coarse task of a ped, from what the host's game says of it, the
/// first that holds in this order.
pub(super) fn task_code(cower: bool, flee: bool, cover: bool, phone: bool, scenario: bool) -> u8 {
    use ent::task as t;
    if cower {
        t::COWER
    } else if flee {
        t::FLEE
    } else if cover {
        t::COVER
    } else if phone {
        t::PHONE
    } else if scenario {
        t::SCENARIO
    } else {
        t::NONE
    }
}

/// The task a copy is given here for the host's: fleeing is the copy
/// running after the host's ped (the following does it), the phone has no
/// task native found in this build, sitting is a scenario.
pub(super) fn here(task: u8) -> u8 {
    use ent::task as t;
    match task {
        t::SITTING => t::SCENARIO,
        t::SCENARIO | t::COWER | t::COVER | t::HANDS_UP => task,
        _ => t::NONE,
    }
}

/// Cover is shown as a duck of [`DUCK_MS`], given again this often while
/// it holds. The other tasks run until ended, and are given once (given
/// again, their animation would start over).
pub(super) const TASK_REFRESH: Duration = Duration::from_secs(8);
pub(super) const DUCK_MS: i32 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TaskStep {
    /// Nothing to do.
    Keep,
    /// Give this task (a [`here`] value) now.
    Start(u8),
    /// End the one given (the host's ped stopped it).
    Clear,
    /// The copy must move: the following's orders replace the task, so it
    /// is only forgotten.
    Drop,
}

/// What to do about a copy's task: `want` the host's (an [`ent::task`]),
/// `applied` what was given here (a [`here`] value) `since` ago, and
/// `settled` whether the copy stands where the host's does and that one
/// stands still. Keeping up with the host's place always wins: a task in
/// place is given only to a settled copy.
pub(super) fn task_step(want: u8, applied: u8, since: Option<Duration>, settled: bool) -> TaskStep {
    let want = here(want);
    if want == ent::task::NONE {
        return if applied == ent::task::NONE { TaskStep::Keep } else { TaskStep::Clear };
    }
    if !settled {
        return if applied == ent::task::NONE { TaskStep::Keep } else { TaskStep::Drop };
    }
    if applied != want || (want == ent::task::COVER && since.is_none_or(|s| s >= TASK_REFRESH)) {
        TaskStep::Start(want)
    } else {
        TaskStep::Keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coop_net::ent::task as t;
    use std::collections::HashSet;

    #[test]
    fn bits_are_packed_by_index() {
        assert_eq!(bits([(0, true), (1, false), (4, true), (5, true)]), 0b11_0001);
        assert_eq!(bits([(7, true), (8, true)]), 0x80, "an index past 7 has no bit");
        assert_eq!(bits(Vec::new()), 0);
        // As the host packs them.
        let burst = bits(WHEELS.iter().map(|&w| (w, w == 4)));
        assert_eq!(burst, 1 << 4);
        let smashed = bits(WINDOWS.iter().map(|&w| (w, w == 6 || w == 1)));
        assert_eq!(smashed, 1 << 6 | 1 << 1);
    }

    #[test]
    fn yes_no_reads_the_low_byte() {
        assert_eq!(yes_no(Result4([0, 0, 0, 0])), Some(false));
        assert_eq!(yes_no(Result4([0xdead_0001, 0, 0, 0])), Some(true));
        assert_eq!(yes_no(Result4([7, 0, 0, 0])), None);
    }

    #[test]
    fn a_trial_stops_after_nonsense_or_always_unusual() {
        let mut tr = Trial::new("X");
        for _ in 0..Trial::MAX_BAD - 1 {
            assert!(!tr.answer(false, false, String::new));
        }
        assert!(!tr.off);
        assert!(tr.answer(true, false, String::new));
        assert!(!tr.answer(false, false, String::new));
        assert!(tr.off, "the fifth nonsense answer");
        assert!(!tr.answer(true, false, String::new), "off stays off");

        let mut tr = Trial::new("Y");
        for _ in 0..Trial::JUDGE_AFTER - 1 {
            assert!(tr.answer(true, true, String::new));
        }
        assert!(!tr.answer(true, true, String::new));
        assert!(tr.off, "always the rare answer: not the native we think");

        let mut tr = Trial::new("Z");
        for i in 0..Trial::JUDGE_AFTER * 2 {
            assert!(tr.answer(true, i % 3 == 0, String::new));
        }
        assert!(!tr.off);
    }

    #[test]
    fn a_setter_stops_after_one_failure() {
        let mut s = Setter::new("S");
        let mut calls = 0;
        assert!(s.run(|| {
            calls += 1;
            Some(())
        }));
        assert!(!s.run(|| {
            calls += 1;
            None::<()>
        }));
        assert!(s.off);
        assert!(!s.run(|| {
            calls += 1;
            Some(())
        }), "off for the session");
        assert_eq!(calls, 2, "not called once off");
        let all = Setters::default();
        assert!(!all.tyre.off && !all.fullbeam.off && !all.indicators.off);
    }

    #[test]
    fn door_ratios_are_checked() {
        for r in [0.0, 0.05, 0.5, 1.0, 1.01, -0.01, -1.0] {
            assert!(door_ratio_sane(r), "{r}");
        }
        for r in [f32::NAN, f32::INFINITY, -f32::INFINITY, 1.5, -2.0, 3.4e38] {
            assert!(!door_ratio_sane(r), "{r}");
        }
        assert!(!door_open(0.05) && door_open(0.5));
        // Garbage that would have been taken for an open door is refused
        // by a trial, which stops after five.
        let mut tr = Trial::new("_GET_VEHICLE_DOOR_ANGLE_RATIO");
        for _ in 0..Trial::MAX_BAD {
            assert!(!tr.answer(door_ratio_sane(7.2e9), false, String::new));
        }
        assert!(tr.off);
    }

    #[test]
    fn a_look_turn_reads_one_kind() {
        use LookRead::*;
        assert_eq!(look_read(0, true, false), Doors, "the first turn, near");
        assert_eq!(look_read(0, false, false), Nothing, "far: no doors");
        assert_eq!(look_read(0, false, true), Nothing);
        assert_eq!(look_read(1, false, false), Tyres);
        assert_eq!(look_read(2, true, true), Doors, "slow and near");
        assert_eq!(look_read(2, true, false), Nothing, "moving: doors kept");
        assert_eq!(look_read(3, false, true), Windows);
        assert_eq!(look_read(5, true, true), Tyres);
    }

    #[test]
    fn turns_are_capped_and_go_round() {
        let all: Vec<u16> = (1..=20).collect();
        let mut cursor = 0;
        assert_eq!(take_turns(&all, 6, &mut cursor), vec![1, 2, 3, 4, 5, 6]);
        assert_eq!(take_turns(&all, 6, &mut cursor), vec![7, 8, 9, 10, 11, 12]);
        assert_eq!(take_turns(&all, 6, &mut cursor), vec![13, 14, 15, 16, 17, 18]);
        assert_eq!(take_turns(&all, 6, &mut cursor), vec![19, 20, 1, 2, 3, 4], "round again");
        // Every one gets a turn within ceil(n / cap) rounds, whatever the
        // order given and however the list changes.
        let mut cursor = 0;
        let mut seen = HashSet::new();
        let shuffled: Vec<u16> = (1..=20).rev().collect();
        for _ in 0..3 {
            let t = take_turns(&shuffled, 8, &mut cursor);
            assert!(t.len() <= 8);
            seen.extend(t);
        }
        assert_eq!(seen.len(), 20);
        // One gone, one new past the cursor: no one is skipped.
        let mut cursor = 10;
        assert_eq!(take_turns(&[3, 12, 40, 41], 2, &mut cursor), vec![12, 40]);
        assert_eq!(take_turns(&[3, 41, 50], 2, &mut cursor), vec![41, 50]);
        assert_eq!(take_turns(&[3, 41, 50], 2, &mut cursor), vec![3, 41]);
        // Fewer than the cap: all, once each.
        let mut cursor = 0;
        assert_eq!(take_turns(&[5, 5, 2], 6, &mut cursor), vec![2, 5]);
        assert!(take_turns(&[], 6, &mut cursor).is_empty());
        assert_eq!(cursor, 5, "an empty round leaves the cursor");
    }

    #[test]
    fn targets_map_to_the_players_or_a_number() {
        let g = |n: u64| Guid { low: n, high: 9 };
        let roles = Roles {
            me: Some(g(1)),
            my_car: Some(g(2)),
            stand_in: Some(g(3)),
            their_car: Some(g(4)),
            companion: Some(g(5)),
        };
        let ids = |x: Guid| match x.low {
            10 => Some(7u16),
            11 => Some(42),
            _ => None,
        };
        assert_eq!(map_target(g(1), 42, &roles, ids), ent::TARGET_HOST);
        assert_eq!(map_target(g(2), 42, &roles, ids), ent::TARGET_HOST, "the host's car");
        assert_eq!(map_target(g(3), 42, &roles, ids), ent::TARGET_GUEST);
        assert_eq!(map_target(g(4), 42, &roles, ids), ent::TARGET_GUEST, "the guest's car copy");
        assert_eq!(map_target(g(5), 42, &roles, ids), ent::TARGET_GUEST, "the guest's companion ped");
        assert_eq!(map_target(g(10), 42, &roles, ids), 7);
        assert_eq!(map_target(g(11), 42, &roles, ids), 0, "never itself");
        assert_eq!(map_target(g(12), 42, &roles, ids), 0, "not followed");
        assert_eq!(map_target(Guid::NONE, 42, &roles, ids), 0);
        assert_eq!(map_target(g(1), 42, &Roles::default(), ids), 0, "no roles known");
    }

    #[test]
    fn targets_resolve_on_the_guest() {
        assert_eq!(resolve(ent::TARGET_GUEST, None), Aim::Me);
        assert_eq!(resolve(ent::TARGET_HOST, Some([1.0; 3])), Aim::Partner);
        assert_eq!(resolve(12, None), Aim::Copy(12));
        assert_eq!(resolve(0, Some([1.0, 2.0, 3.0])), Aim::Point([1.0, 2.0, 3.0]));
        assert_eq!(resolve(0, None), Aim::Nothing);
    }

    #[test]
    fn shots_scatter_round_the_point_the_same_each_time() {
        let at = [10.0, 20.0, 5.0];
        let a = scatter(3, 1, at);
        assert_eq!(a, scatter(3, 1, at));
        assert_ne!(a, scatter(3, 2, at));
        for n in 0..200 {
            let p = scatter(9, n, at);
            assert!((p[0] - at[0]).abs() <= SPREAD + 1e-4 && (p[1] - at[1]).abs() <= SPREAD + 1e-4);
            assert!((at[2]..=at[2] + 0.8 + 1e-4).contains(&p[2]), "chest high, give or take");
        }
    }

    #[test]
    fn a_car_is_changed_only_where_it_differs() {
        let want = Look {
            doors: 0b10_0001,
            tyres: 1 << 4,
            windows: 1 << 6,
            lights: ent::LIGHTS | ent::INDICATOR_LEFT,
        };
        // A fresh copy: what is set, and nothing else.
        let c = changes(None, want);
        assert_eq!(c.doors, 0b10_0001);
        assert_eq!((c.burst, c.smash), (1 << 4, 1 << 6));
        assert_eq!(c.lights, ent::LIGHTS | ent::INDICATOR_LEFT);
        // Applied already: nothing.
        assert!(!changes(Some(want), want).any());
        // A door shut, the indicator off, another tyre gone.
        let now = Look {
            doors: 0b00_0001,
            tyres: 1 << 4 | 1,
            lights: ent::LIGHTS,
            ..want
        };
        let c = changes(Some(want), now);
        assert_eq!(c.doors, 0b10_0000, "only the boot moves");
        assert_eq!(c.burst, 1, "only the new tyre");
        assert_eq!(c.smash, 0);
        assert_eq!(c.lights, ent::INDICATOR_LEFT);
        // Mended on the host: not mended here.
        let c = changes(Some(want), Look { tyres: 0, windows: 0, ..want });
        assert!(!c.any());
        // A fresh copy of a plain car: nothing to call at all.
        assert!(!changes(None, Look::default()).any());
    }

    #[test]
    fn task_codes_take_the_first_that_holds() {
        assert_eq!(task_code(false, false, false, false, false), t::NONE);
        assert_eq!(task_code(true, true, true, true, true), t::COWER);
        assert_eq!(task_code(false, true, false, false, true), t::FLEE);
        assert_eq!(task_code(false, false, true, true, false), t::COVER);
        assert_eq!(task_code(false, false, false, true, true), t::PHONE);
        assert_eq!(task_code(false, false, false, false, true), t::SCENARIO);
        assert_eq!(here(t::FLEE), t::NONE, "the following does the running");
        assert_eq!(here(t::PHONE), t::NONE);
        assert_eq!(here(t::SITTING), t::SCENARIO);
        assert_eq!(here(t::HANDS_UP), t::HANDS_UP);
    }

    #[test]
    fn tasks_are_given_on_change_and_lose_to_moving() {
        let s = |ms: u64| Some(Duration::from_millis(ms));
        assert_eq!(task_step(t::NONE, t::NONE, None, true), TaskStep::Keep);
        assert_eq!(task_step(t::COWER, t::NONE, None, true), TaskStep::Start(t::COWER));
        assert_eq!(task_step(t::COWER, t::COWER, s(500), true), TaskStep::Keep, "not every frame");
        assert_eq!(task_step(t::COWER, t::COWER, Some(TASK_REFRESH * 3), true), TaskStep::Keep, "given once");
        assert_eq!(task_step(t::COVER, t::COVER, s(500), true), TaskStep::Keep);
        assert_eq!(task_step(t::COVER, t::COVER, Some(TASK_REFRESH), true), TaskStep::Start(t::COVER), "the duck runs out");
        assert_eq!(task_step(t::HANDS_UP, t::COWER, s(500), true), TaskStep::Start(t::HANDS_UP));
        assert_eq!(task_step(t::NONE, t::COWER, s(500), true), TaskStep::Clear);
        assert_eq!(task_step(t::FLEE, t::COWER, s(500), false), TaskStep::Clear, "fleeing is no task here");
        // The copy has to move: the place wins.
        assert_eq!(task_step(t::SCENARIO, t::NONE, None, false), TaskStep::Keep);
        assert_eq!(task_step(t::SCENARIO, t::SCENARIO, s(10), false), TaskStep::Drop);
        assert_eq!(task_step(t::SITTING, t::NONE, None, true), TaskStep::Start(t::SCENARIO));
    }
}
