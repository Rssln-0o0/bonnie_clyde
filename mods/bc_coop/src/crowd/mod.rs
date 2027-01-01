//! The host's street on the guest: the people and traffic around the two
//! players, as the host's game has them, drawn on the guest's game in place
//! of its own.
//!
//! On the host, every 100 ms, the peds and vehicles near the host and near
//! the guest's stand-in are read (`GET_PED_NEARBY_PEDS`,
//! `GET_PED_NEARBY_VEHICLES`), given a number each, and sent
//! ([`coop_net::Session::send_ents`]), the nearest to the guest first and
//! busy vehicles before parked ones. A hit the guest lands on a copy comes
//! back as [`Event::Impact`] and is dealt to the real one. The host's own
//! ped and car, the guest's stand-in and the copy of the guest's car are
//! never sent: `partner.rs` draws those on each side already.
//!
//! On the guest, near the host (inside 250 m, left past 320 m), the game's
//! own population is turned off, what is left of it nearby is deleted a few
//! a frame, and a copy of each of the host's entities is made, one a frame,
//! and kept where the host says. The host's word wins: a copy the host has
//! dead dies here, a copy that dies here while the host's lives is made
//! again, and health lost here is reported and put back to the host's.
//!
//! Under ViceHook (VODKA) a spawn is made at once but blocks for a few
//! frames, so the guest makes one copy at a time with a gap between. Under
//! larp a spawn is queued and the copy is found by place and model the
//! frames after, one at a time.
//!
//! Several natives used here are not confirmed in this build: the first
//! answer of each is logged once (see `UNTESTED`).

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use coop_net::{Event, ent};
use larp_mod_api::menu::Ui;
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Result4, Vector3};

use crate::debug::dlog;
use crate::feature::{Feature, Frame};
use crate::world;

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
    ("CLEAR_AREA", n::CLEAR_AREA),
    ("_SET_AMBIENT_PED_DENSITY_MULTIPLIER_THIS_FRAME", n::_SET_AMBIENT_PED_DENSITY_MULTIPLIER_THIS_FRAME),
    ("GET_PED_NEARBY_PEDS", n::GET_PED_NEARBY_PEDS),
    ("GET_PED_NEARBY_VEHICLES", n::GET_PED_NEARBY_VEHICLES),
    (
        "_SET_MAX_AMBIENT_PED_DENSITY_MULTIPLIER",
        n::_SET_MAX_AMBIENT_PED_DENSITY_MULTIPLIER,
    ),
    (
        "_SET_VEHICLE_DENSITY_MULTIPLIER_CAP",
        n::_SET_VEHICLE_DENSITY_MULTIPLIER_CAP,
    ),
    ("SET_CREATE_RANDOM_COPS", n::SET_CREATE_RANDOM_COPS),
    ("SET_RANDOM_TRAINS", n::SET_RANDOM_TRAINS),
    ("SET_RANDOM_BOATS", n::SET_RANDOM_BOATS),
    (
        "_SET_PED_DENSITY_MULTIPLIER_THIS_FRAME",
        n::_SET_PED_DENSITY_MULTIPLIER_THIS_FRAME,
    ),
    (
        "SET_SCENARIO_PED_DENSITY_MULTIPLIER_THIS_FRAME",
        n::SET_SCENARIO_PED_DENSITY_MULTIPLIER_THIS_FRAME,
    ),
    (
        "SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME",
        n::SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME,
    ),
    (
        "SET_RANDOM_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME",
        n::SET_RANDOM_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME,
    ),
    (
        "SET_PARKED_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME",
        n::SET_PARKED_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME,
    ),
    ("GET_ENTITY_POPULATION_TYPE", n::GET_ENTITY_POPULATION_TYPE),
    ("IS_ENTITY_A_MISSION_ENTITY", n::IS_ENTITY_A_MISSION_ENTITY),
    ("IS_PED_IN_COMBAT", n::IS_PED_IN_COMBAT),
    ("IS_PED_A_PLAYER", n::IS_PED_A_PLAYER),
    ("IS_PED_RAGDOLL", n::IS_PED_RAGDOLL),
    (
        "GET_VEHICLE_DOOR_LOCK_STATUS",
        n::GET_VEHICLE_DOOR_LOCK_STATUS,
    ),
    ("SET_VEHICLE_DOORS_LOCKED", n::SET_VEHICLE_DOORS_LOCKED),
    (
        "SET_ENTITY_AS_MISSION_ENTITY",
        n::SET_ENTITY_AS_MISSION_ENTITY,
    ),
    // What the people do (see `acts.rs`): named in this build, not yet
    // confirmed live.
    ("GET_CURRENT_TARGET_FOR_PED", n::GET_CURRENT_TARGET_FOR_PED),
    ("IS_PED_SHOOTING", n::IS_PED_SHOOTING),
    ("IS_PED_FLEEING", n::IS_PED_FLEEING),
    ("_IS_PED_COWERING", n::_IS_PED_COWERING),
    ("IS_PED_GOING_INTO_COVER", n::IS_PED_GOING_INTO_COVER),
    ("IS_PED_RUNNING_MOBILE_PHONE_TASK", n::IS_PED_RUNNING_MOBILE_PHONE_TASK),
    ("IS_PED_USING_ANY_SCENARIO", n::IS_PED_USING_ANY_SCENARIO),
    ("TASK_COWER", n::TASK_COWER),
    ("TASK_HANDS_UP", n::TASK_HANDS_UP),
    ("TASK_DUCK", n::TASK_DUCK),
    ("TASK_USE_NEAREST_SCENARIO_TO_COORD_WARP", n::TASK_USE_NEAREST_SCENARIO_TO_COORD_WARP),
    ("CLEAR_PED_TASKS_IMMEDIATELY", n::CLEAR_PED_TASKS_IMMEDIATELY),
    ("SET_ENTITY_HEADING", n::SET_ENTITY_HEADING),
    ("SHOOT_SINGLE_BULLET_BETWEEN_COORDS", n::SHOOT_SINGLE_BULLET_BETWEEN_COORDS),
    // A car's detail.
    ("_GET_VEHICLE_DOOR_ANGLE_RATIO", n::_GET_VEHICLE_DOOR_ANGLE_RATIO),
    ("SET_VEHICLE_DOOR_OPEN", n::SET_VEHICLE_DOOR_OPEN),
    ("SET_VEHICLE_DOOR_SHUT", n::SET_VEHICLE_DOOR_SHUT),
    ("IS_VEHICLE_WINDOW_INTACT", n::IS_VEHICLE_WINDOW_INTACT),
    ("REMOVE_VEHICLE_WINDOW", n::REMOVE_VEHICLE_WINDOW),
    ("SET_VEHICLE_LIGHTS", n::SET_VEHICLE_LIGHTS),
    // Unnamed here, guessed (see `acts.rs`).
    ("IS_VEHICLE_TYRE_BURST (guessed 0522993d57192214)", acts::IS_VEHICLE_TYRE_BURST),
    ("SET_VEHICLE_TYRE_BURST (guessed 7ebef0d1e7e88c8d)", acts::SET_VEHICLE_TYRE_BURST),
    ("SET_VEHICLE_FULLBEAM (guessed 9408ec238c9c66b2)", acts::SET_VEHICLE_FULLBEAM),
    ("SET_VEHICLE_INDICATOR_LIGHTS (guessed 1561a233a564614a)", acts::SET_VEHICLE_INDICATOR_LIGHTS),
];

/// The natives not yet confirmed in this build, by their bit in
/// [`Firsts`]: the first answer of each is logged.
const NEARBY_VEHICLES: u32 = 0;
const POPULATION_TYPE: u32 = 1;
const MISSION_ENTITY: u32 = 2;
const IN_COMBAT: u32 = 3;
const A_PLAYER: u32 = 4;
const LOCK_STATUS: u32 = 5;
const RANDOM_COPS: u32 = 7;
const THIS_FRAME: u32 = 9;
const NEARBY_PEDS: u32 = 8;
/// The setters of `acts.rs`, logged the first time each is used.
const SET_DOOR: u32 = 10;
const SET_TYRE: u32 = 11;
const SET_WINDOW: u32 = 12;
const SET_LIGHTS: u32 = 13;
const SET_FULLBEAM: u32 = 14;
const SET_INDICATORS: u32 = 15;
const HORN_SEEN: u32 = 16;
const TASK_GIVEN: u32 = 17;
const SHOT_DRAWN: u32 = 18;
const SHOT_HURTS: u32 = 19;
const BARE_COPIES: u32 = 20;

mod acts;
mod bubble;
mod guest;
mod host;

pub(crate) use bubble::Bubble;
use guest::{Mirror, Orphan};
use host::Host;

/// The most entries a nearby list may have to be believed.
const NEARBY_MAX: u32 = 256;

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

fn arr(v: Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// Where something at `pos` moving at `vel` is `secs` later (at most 1 s).
fn lead(pos: [f32; 3], vel: [f32; 3], secs: f32) -> Vector3 {
    let s = secs.clamp(0.0, 1.0);
    Vector3::new(
        pos[0] + vel[0] * s,
        pos[1] + vel[1] * s,
        pos[2] + vel[2] * s,
    )
}

/// Reads a script array of guids, as `GET_PED_NEARBY_PEDS` leaves one: at
/// +8 the count (u32), at +10h each entry's size (16), the entries from
/// +28h. Refuses anything of another shape.
///
/// # Safety
/// `addr` is 0 or the address the native wrote, whose header and entries
/// are readable memory.
unsafe fn read_array(addr: u64) -> Result<Vec<Guid>, String> {
    if addr == 0 {
        return Err("no array (null)".into());
    }
    if !plausible_address(addr) {
        return Err(format!("an implausible address {addr:#x}"));
    }
    let base = addr as *const u8;
    // SAFETY: the header is readable by the caller's contract; the reads
    // are unaligned-safe.
    let (count, size) = unsafe {
        (
            std::ptr::read_unaligned(base.add(8).cast::<u32>()),
            std::ptr::read_unaligned(base.add(0x10).cast::<u32>()),
        )
    };
    if count > NEARBY_MAX {
        return Err(format!("an implausible count {count}"));
    }
    if size != 16 {
        return Err(format!("entries of {size} bytes, not 16"));
    }
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        // SAFETY: entry `i` lies within the `count` entries the header
        // announces, checked above to be few and of 16 bytes.
        let (low, high) = unsafe {
            let at = base.add(0x28 + i * 16);
            (
                std::ptr::read_unaligned(at.cast::<u64>()),
                std::ptr::read_unaligned(at.add(8).cast::<u64>()),
            )
        };
        let g = Guid { low, high };
        if g.is_some() {
            out.push(g);
        }
    }
    Ok(out)
}

fn plausible_address(a: u64) -> bool {
    (0x1_0000..0x0000_7fff_ffff_0000).contains(&a) && a.is_multiple_of(8)
}

/// The slots of the buffer `GET_PED_NEARBY_VEHICLES` is given: its second
/// argument is untyped, so it gets room for either a pointer or a list.
const VEHICLE_SLOTS: usize = 0x300;

/// What `GET_PED_NEARBY_VEHICLES` left in its buffer.
#[derive(Debug, PartialEq)]
enum Listed {
    /// Nothing written: nothing near (or a form not understood).
    Empty,
    /// Slot 0 holds a script array's address, as the peds native leaves.
    Pointer(u64),
    /// The buffer itself was filled: a count, then 16-byte guids.
    InPlace(Vec<Guid>),
    Implausible(String),
}

/// Reads the vehicles buffer without following any pointer.
fn parse_listed(buf: &[u64]) -> Listed {
    let Some(&first) = buf.first() else {
        return Listed::Empty;
    };
    if first == 0 {
        return if buf.iter().all(|&w| w == 0) {
            Listed::Empty
        } else {
            Listed::Implausible("slot 0 empty but the buffer written".into())
        };
    }
    if first <= u64::from(NEARBY_MAX) {
        let count = first as usize;
        // The entries after a 16-byte header (its second half empty), or
        // straight after the count.
        for start in [2usize, 1] {
            let end = start + count * 2;
            if end > buf.len() || (start == 2 && buf[1] != 0) {
                continue;
            }
            let guids: Vec<Guid> = buf[start..end]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|w| Guid {
                    low: w[0],
                    high: w[1],
                })
                .collect();
            if guids.iter().all(|g| g.is_some()) {
                return Listed::InPlace(guids);
            }
        }
        return Listed::Implausible(format!("a count of {count} without that many entries"));
    }
    if plausible_address(first) {
        return Listed::Pointer(first);
    }
    Listed::Implausible(format!("slot 0 is {first:#x}"))
}

/// Lists what is near a ped. The vehicles native is untested: the first
/// form it answers in is logged, and anything implausible switches it off
/// for the session.
#[derive(Default)]
struct Lister {
    vehicles_off: bool,
    form_logged: bool,
}

impl Lister {
    fn list(&mut self, m: &Mod, ped: Guid, vehicles: bool) -> Result<Vec<Guid>, String> {
        if vehicles {
            self.vehicles(m, ped)
        } else {
            peds_near(m, ped)
        }
    }

    fn vehicles(&mut self, m: &Mod, ped: Guid) -> Result<Vec<Guid>, String> {
        if self.vehicles_off {
            return Err("switched off for this session".into());
        }
        let mut buf = vec![0u64; VEHICLE_SLOTS];
        if nat!(
            m,
            GET_PED_NEARBY_VEHICLES,
            &Args::new().guid(ped).ptr(buf.as_mut_ptr())
        )
        .is_none()
        {
            return Err("the call did not run".into());
        }
        let (got, form) = match parse_listed(&buf) {
            Listed::Empty => (Ok(Vec::new()), None),
            // SAFETY: the game put this address where a script array's goes;
            // `read_array` checks its header before reading entries.
            Listed::Pointer(a) => (
                unsafe { read_array(a) },
                Some("slot 0 points at a script array"),
            ),
            Listed::InPlace(list) => (Ok(list), Some("the buffer was filled in place")),
            Listed::Implausible(why) => (Err(why), None),
        };
        match &got {
            Ok(list) => {
                if let Some(form) = form.filter(|_| !self.form_logged) {
                    self.form_logged = true;
                    dlog!(
                        Info,
                        "crowd",
                        "GET_PED_NEARBY_VEHICLES answers: {form} ({} vehicles; not yet confirmed in this build)",
                        list.len()
                    );
                }
            }
            Err(why) => {
                self.vehicles_off = true;
                dlog!(
                    Warn,
                    "crowd",
                    "GET_PED_NEARBY_VEHICLES gave {why}: not called again this session (no vehicles shared or cleared)"
                );
            }
        }
        got
    }
}

/// The vehicles the game lists near `ped`, outside the crowd (for probes).
pub(crate) fn vehicles_near(m: &Mod, ped: Guid) -> Result<Vec<Guid>, String> {
    Lister::default().vehicles(m, ped)
}

/// The peds the game lists near `ped` (`GET_PED_NEARBY_PEDS`, tested).
pub(crate) fn peds_near(m: &Mod, ped: Guid) -> Result<Vec<Guid>, String> {
    let mut out: u64 = 0;
    if nat!(
        m,
        GET_PED_NEARBY_PEDS,
        &Args::new().guid(ped).ptr(&raw mut out).int(-1)
    )
    .is_none()
    {
        return Err("the call did not run".into());
    }
    // SAFETY: `out` is what the native left: still 0, or the address of the
    // script array it filled, which `read_array` checks for shape before
    // reading entries.
    unsafe { read_array(out) }
}

/// How long a deleted entity is remembered, never to be deleted again: the
/// game tears one down over several frames, and a second delete crashes it.
const DELETED_FOR: Duration = Duration::from_secs(5);

/// Whether `g` may be deleted: not one of `protect` (this player, their
/// vehicle, the stand-in, the copy of the partner's car) and not deleted
/// within [`DELETED_FOR`].
fn may_delete(g: Guid, protect: &[Guid], recent: &HashMap<Guid, Instant>, now: Instant) -> bool {
    g.is_some()
        && !protect.contains(&g)
        && recent
            .get(&g)
            .is_none_or(|t| now.saturating_duration_since(*t) > DELETED_FOR)
}

/// Every delete goes through here.
#[derive(Default)]
struct Reaper {
    me: Option<Guid>,
    protect: Vec<Guid>,
    recent: HashMap<Guid, Instant>,
}

impl Reaper {
    /// The entities never to be deleted this frame.
    fn guard(&mut self, m: &Mod, me: Option<Guid>, also: &[Option<Guid>]) {
        self.me = me;
        self.protect.clear();
        self.protect.extend(me);
        self.protect
            .extend(me.and_then(|p| world::vehicle_of(m, p)));
        self.protect.extend(also.iter().flatten());
        let now = Instant::now();
        self.recent
            .retain(|_, t| now.saturating_duration_since(*t) <= DELETED_FOR);
    }

    /// Protected, or deleted a moment ago.
    fn spared(&self, g: Guid) -> bool {
        !may_delete(g, &self.protect, &self.recent, Instant::now())
    }

    /// Deletes `g` unless spared, or a vehicle this player is in.
    fn delete(&mut self, m: &Mod, g: Guid, vehicle: bool) -> bool {
        if self.spared(g)
            || (vehicle
                && self
                    .me
                    .is_some_and(|me| world::vehicle_of(m, me) == Some(g)))
        {
            return false;
        }
        self.recent.insert(g, Instant::now());
        world::delete(m, g, vehicle);
        true
    }
}

/// `IS_ENTITY_A_MISSION_ENTITY`; `None` when the call did not run.
pub(crate) fn mission_entity(m: &Mod, e: Guid) -> Option<bool> {
    nat!(m, IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(e)).map(|r| r.bool())
}

/// Hides one of this game's own entities (or shows it again): out of
/// sight, held still (so it can't fall through the map without collision)
/// and without collision.
fn hide(m: &Mod, g: Guid, hidden: bool) {
    if hidden {
        world::freeze(m, g, true);
        world::set_visible(m, g, false);
        world::set_collision(m, g, false);
    } else {
        world::set_collision(m, g, true);
        world::set_visible(m, g, true);
        world::freeze(m, g, false);
    }
}

/// Hidden entities checked for still being there per look.
const HIDDEN_CHECKS: usize = 32;

/// The first answer of each untested native, logged once.
#[derive(Default)]
struct Firsts(u32);

impl Firsts {
    fn log(&mut self, bit: u32, name: &str, what: impl FnOnce() -> String) {
        if self.0 & (1 << bit) == 0 {
            self.0 |= 1 << bit;
            dlog!(
                Info,
                "crowd",
                "{name} first answer: {} (not yet confirmed in this build)",
                what()
            );
        }
    }
}

/// The crowd's parts that rest on natives not yet confirmed here, each to
/// be switched off on its own (`mod coop crowd <part> on|off`, kept between
/// games). Both sides use them: the host to read, the guest to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Parts {
    /// Whom the host's people aim at; the copies face it (gap 2).
    aim: bool,
    /// The copies' shots drawn toward it. Off by default: the bullet is
    /// owned by a copy without a gun, close to the +0x558f29b crash of a
    /// ped without an inventory, and TESTED.md confirms the drawn bullet
    /// only from a ped holding the weapon.
    shots: bool,
    /// Those aimed at this player (the guest) hurt them here (with `shots`;
    /// off by default with it).
    hurt: bool,
    /// A gun in a copy's hand. Off: in this build a gun in the hand of a
    /// ped without an inventory (a spawnPed or CREATE_PED ped, so every
    /// copy) crashes the game (larp-image+0x558f29b, game-map-notes.md).
    arm: bool,
    /// A car's doors, tyres, windows and lights (gap 3).
    cars: bool,
    /// What the people are busy with (gap 7).
    tasks: bool,
}

impl Default for Parts {
    fn default() -> Self {
        Parts {
            aim: true,
            shots: false,
            hurt: false,
            arm: false,
            cars: true,
            tasks: true,
        }
    }
}

/// The parts by their command word and kept key.
const PARTS: [(&str, &str, &str); 6] = [
    ("aim", "crowd_aim", "the copies face whom the host's people aim at"),
    ("shots", "crowd_shots", "the copies' shots are drawn (off by default: a gun-less copy's bullet may crash this build)"),
    ("hurt", "crowd_hurt", "drawn shots aimed at the guest hurt the guest (in the guest's game only; needs shots)"),
    ("arm", "crowd_arm", "copies hold their guns (crashes this build: a ped without an inventory)"),
    ("cars", "crowd_cars", "cars' doors, tyres, windows and lights"),
    ("tasks", "crowd_tasks", "people's tasks (cowering, cover, scenarios, hands up)"),
];

impl Parts {
    fn get(&mut self, word: &str) -> Option<&mut bool> {
        Some(match word {
            "aim" => &mut self.aim,
            "shots" => &mut self.shots,
            "hurt" => &mut self.hurt,
            "arm" => &mut self.arm,
            "cars" => &mut self.cars,
            "tasks" => &mut self.tasks,
            _ => return None,
        })
    }
}

/// The reads of natives not confirmed in this build (see [`acts::Trial`]).
struct Trials {
    target: acts::Trial,
    flee: acts::Trial,
    cower: acts::Trial,
    cover: acts::Trial,
    phone: acts::Trial,
    scenario: acts::Trial,
    window: acts::Trial,
    tyre: acts::Trial,
    door: acts::Trial,
    /// The guessed setters the guest calls on car copies.
    setters: acts::Setters,
}

impl Default for Trials {
    fn default() -> Self {
        use acts::Trial;
        Trials {
            target: Trial::new("GET_CURRENT_TARGET_FOR_PED"),
            flee: Trial::new("IS_PED_FLEEING"),
            cower: Trial::new("_IS_PED_COWERING"),
            cover: Trial::new("IS_PED_GOING_INTO_COVER"),
            phone: Trial::new("IS_PED_RUNNING_MOBILE_PHONE_TASK"),
            scenario: Trial::new("IS_PED_USING_ANY_SCENARIO"),
            window: Trial::new("IS_VEHICLE_WINDOW_INTACT"),
            tyre: Trial::new("IS_VEHICLE_TYRE_BURST (guessed)"),
            door: Trial::new("_GET_VEHICLE_DOOR_ANGLE_RATIO"),
            setters: acts::Setters::default(),
        }
    }
}

/// What the crowd has done, for the dump.
#[derive(Default)]
struct Counts {
    rounds: u64,
    sent: u64,
    impacts_taken: u64,
    ped_hits: u64,
    ped_deaths: u64,
    reactions: u64,
    spawned: u64,
    spawn_failures: u64,
    removed: u64,
    remodelled: u64,
    respawns: u64,
    lost: u64,
    deaths: u64,
    snaps: u64,
    /// Of those, for being too high or low, and of vehicles.
    snaps_height: u64,
    snaps_cars: u64,
    impacts_sent: u64,
    cleared: u64,
    /// Entities of this game's street found round peds further out.
    found_far: u64,
    /// Times one of this game's street was left alone while in sight.
    waited_in_sight: u64,
    bubble_in: u64,
    bubble_out: u64,
    /// Host: targets read and mapped; peds sent with a task; vehicles sent
    /// with a door open, a tyre burst or a window smashed.
    targets: u64,
    tasks_sent: u64,
    cars_marked: u64,
    /// Host: vehicle look reads and ped task reads put off to a later round
    /// by the per-round cap.
    looks_waited: u64,
    tasks_waited: u64,
    /// Guest: hits on copies not sent because this player's own blast or
    /// fire there was asked of the host (`asked.rs`), which decides.
    impacts_asked: u64,
    /// Guest: copies turned to their target, shots drawn (and of them, at
    /// this player with damage), tasks given, car changes made.
    faced: u64,
    shots: u64,
    shots_hurting: u64,
    tasks_given: u64,
    car_changes: u64,
}

pub struct Crowd {
    pub(crate) roam: Option<bool>,
    pub(crate) nearby: bool,
    roster: Option<(u32, Vec<u16>)>,
    last_roster: Option<u32>,
    refresh_at: Option<Instant>,
    refresh_pending: bool,
    pub(crate) repairs: u64,
    /// This player's switch: on the host, whether its street is sent; on
    /// the guest, whether the host's is shown.
    on: bool,
    host: Host,
    copies: HashMap<u16, Mirror>,
    orphans: Vec<Orphan>,
    bubble: Bubble,
    /// The population is turned off here (and must be turned back on).
    thinned: bool,
    thinned_at: Option<Instant>,
    last_spawn: Option<Instant>,
    /// Who stood where the copy asked for last was to come.
    asked_beside: Vec<Guid>,
    turn: usize,
    doomed: VecDeque<(Guid, bool)>,
    /// This game's own entities hidden near the host (whether a vehicle).
    /// They are never deleted: deleting what the game's population owns
    /// is what likely crashed guests in 0.2.0.
    hidden: HashMap<Guid, bool>,
    hidden_turn: usize,
    /// Which peds further out the street is next looked for round.
    probe_turn: usize,
    /// When the host's last round came, and whether its going quiet is
    /// logged.
    last_round: Option<Instant>,
    quiet_logged: bool,
    /// This player's speed, m/s, at the last guest step.
    speed: f32,
    cleared_at: Option<Instant>,
    searched_at: Option<Instant>,
    lead: f32,
    rtt_at: Option<Instant>,
    /// Population types of the first few entities deleted, logged.
    types_logged: u8,
    firsts: Firsts,
    counts: Counts,
    lister: Lister,
    reaper: Reaper,
    missing_since: Option<Instant>,
    /// When this player last entered the host's street, and the warm-up
    /// step reached since ([`guest::warmup`]).
    entered_at: Option<Instant>,
    /// When the street round this player was cleared on entering.
    area_cleared_at: Option<Instant>,
    warm: u8,
    /// Whether holding protagonist copies back is logged.
    protagonists_capped: bool,
    parts: Parts,
    trials: Trials,
}

impl Default for Crowd {
    fn default() -> Self {
        Crowd {
            // Off until switched on: on VODKA each copy made holds the
            // guest's game for about 0.3-0.45 s, so a street filling up
            // stutters (logs of 2026-12-18).
            on: false,
            roam: None,
            nearby: false,
            roster: None,
            last_roster: None,
            refresh_at: None,
            refresh_pending: false,
            repairs: 0,
            host: Host::default(),
            copies: HashMap::new(),
            orphans: Vec::new(),
            bubble: Bubble::default(),
            thinned: false,
            thinned_at: None,
            last_spawn: None,
            asked_beside: Vec::new(),
            turn: 0,
            doomed: VecDeque::new(),
            hidden: HashMap::new(),
            hidden_turn: 0,
            probe_turn: 0,
            last_round: None,
            quiet_logged: false,
            speed: 0.0,
            cleared_at: None,
            searched_at: None,
            lead: 0.05,
            rtt_at: None,
            types_logged: 0,
            firsts: Firsts::default(),
            counts: Counts::default(),
            lister: Lister::default(),
            reaper: Reaper::default(),
            missing_since: None,
            entered_at: None,
            area_cleared_at: None,
            warm: 0,
            protagonists_capped: false,
            parts: Parts::default(),
            trials: Trials::default(),
        }
    }
}

impl Crowd {
    pub(crate) fn reset_parts(&mut self) {
        self.parts = Parts::default();
    }

    // A local reunion during the cooldown should still get a full roster.
    // Coalesce repeated requests without allowing peers to bypass throttling.
    pub(crate) fn recover(&mut self, session: &coop_net::Session, hosting: bool) {
        self.refresh_pending = self.roam == Some(true);
        if self.refresh_pending { self.refresh(session, hosting); }
    }

    pub(crate) fn refresh(&mut self, session: &coop_net::Session, hosting: bool) {
        if self.roam != Some(true) || self.refresh_at.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        self.refresh_at = Some(Instant::now());
        if hosting { self.host.force = true; } else if !session.request_refresh() { return; }
        self.refresh_pending = false;
        self.repairs += 1;
    }

    pub(crate) fn hit_here(&self, m: &Mod, me: Guid, id: u16) -> bool {
        self.copies.get(&id).and_then(|c| c.have()).is_some_and(|g| world::damaged_by(m, me, g))
    }

    fn effective_parts(&self) -> Parts {
        // Never inherit an old experimental "arm" or "hurt" setting in
        // free roam. Some runners create stand-ins without inventories.
        if self.roam.is_some() { Parts::default() } else { self.parts }
    }

    /// On the host: whether its street is offered (`WorldState::crowd`).
    pub(crate) fn cleanup_pending(&self) -> bool {
        !self.orphans.is_empty() || self.thinned || !self.copies.is_empty() || !self.host.tracked.is_empty()
    }

    pub(crate) fn outcomes(&self) -> (u64, u64, u64) {
        (self.counts.ped_hits, self.counts.ped_deaths, self.counts.reactions)
    }

    pub(crate) fn encounters(&self) -> String {
        let c = &self.counts;
        format!("ped_hit_events={}\nped_death_transitions={}\nped_threat_transitions={}\nped_tasks_given={}\n",
            c.ped_hits, c.ped_deaths, c.reactions, c.tasks_given)
    }

    pub fn sharing(&self) -> bool {
        self.roam.unwrap_or(self.on)
    }

    /// The guest's copies and what was done to them, for `autotest.rs`.
    pub fn world_seen(&self, m: &Mod, w: &mut crate::autotest::World) {
        for (c, g) in self.copies.values().filter_map(|c| c.have().map(|g| (c, g))) {
            if c.vehicle() {
                w.cars += 1;
                w.sirens += usize::from(c.ent.has(ent::SIREN) && crate::world::siren_on(m, g));
            } else {
                w.peds += 1;
            }
        }
        w.deaths = self.counts.deaths;
        w.snaps = self.counts.snaps;
        w.faced = self.counts.faced;
        w.tasks = self.counts.tasks_given;
        w.car_changes = self.counts.car_changes;
    }

    fn parts_text(&self) -> String {
        let mut p = self.effective_parts();
        PARTS
            .iter()
            .map(|(w, _, _)| format!("{w} {}", if p.get(w).is_some_and(|v| *v) { "on" } else { "off" }))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The guard without a frame: this player and their vehicle, and the
    /// stand-in and car copy last known (they may still be about).
    fn keep_guard(&mut self, m: &Mod, me: Option<Guid>) {
        let last: Vec<Option<Guid>> = self.reaper.protect.iter().copied().map(Some).collect();
        self.reaper.guard(m, me, &last);
    }
}

impl Feature for Crowd {
    fn name(&self) -> &'static str {
        "crowd"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        if self.refresh_pending && self.nearby && !f.local_scene && self.roam == Some(true)
            && f.partner.state_age.is_some_and(|age| age <= crate::roam::HIT_WINDOW)
        {
            self.refresh(f.session, f.hosting);
        }
        self.reaper.guard(m, f.me, &[f.stand_in, f.their_car]);
        if f.hosting {
            if self.thinned || !self.copies.is_empty() {
                self.shutdown(m, "hosting now");
            }
            if self.sharing() {
                self.host_step(m, f);
            } else if !self.host.tracked.is_empty() {
                self.host.clear();
            }
        } else {
            if !self.host.tracked.is_empty() {
                self.host.clear();
            }
            self.guest_step(m, f);
        }
        None
    }

    fn idle(&mut self, m: &Mod, me: Option<Guid>) {
        if self.thinned || !self.copies.is_empty() || !self.orphans.is_empty() {
            self.keep_guard(m, me);
        }
        if self.thinned || !self.copies.is_empty() {
            self.shutdown(m, "not connected");
        }
        if !self.host.tracked.is_empty() {
            self.host.clear();
        }
        self.find_orphans(m, me);
    }

    fn on_event(&mut self, m: &Mod, f: &Frame, e: &Event) {
        if self.roam == Some(true) {
            match e {
                Event::Refresh if f.hosting => self.refresh(f.session, true),
                Event::Roster { round, ids } if !f.hosting && self.nearby &&
                    self.last_roster.is_none_or(|old| coop_net::newer(*round, old)) => {
                    self.last_roster = Some(*round);
                    self.roster = Some((*round, ids.clone()));
                }
                _ => {}
            }
        }
        if let Event::Impact {
            ent,
            amount,
            weapon,
        } = e
            && f.hosting
            && self.sharing()
        {
            let mut source = None;
            if self.roam.is_some() {
                // The host continues streaming at long range. Do not apply late
                // guest impacts to an unrelated street or after a scene switch.
                if !self.nearby || f.local_scene || f.partner.state_age.is_none_or(|age| age > crate::roam::HIT_WINDOW)
                    || f.them.is_none_or(|s| s.dead || s.scene || s.has(coop_net::flags::DOWNED | coop_net::flags::SPECTATING))
                {
                    return;
                }
                source = f.stand_in.filter(|&g| Some(g) != f.me && crate::world::exists(m, g) && !crate::world::is_dead(m, g));
            }
            self.impact(m, *ent, *amount, *weapon, source);
        }
    }

    fn menu(&mut self, ui: &mut Ui, _connected: bool) {
        ui.info("NPC weapons and shots", "May crash the game");
        for (word, _, what) in PARTS {
            if let Some(v) = self.parts.get(word)
                && ui.toggle(&format!("  Street: {what}"), v)
            {
                dlog!(Info, "crowd", "street part {word} switched {} from the menu", if *v { "on" } else { "off" });
            }
        }
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        let [first, rest @ ..] = words else {
            return None;
        };
        if !first.eq_ignore_ascii_case("crowd") {
            return None;
        }
        let word = rest.first().map(|w| w.to_ascii_lowercase());
        Some(match (word.as_deref(), rest.len()) {
            (None, _) | (Some("status"), 1) => Ok(self.describe()),
            (Some("on"), 1) => {
                self.on = true;
                Ok("street sharing on: the host sends its people and traffic, the guest shows them near the host".into())
            }
            (Some("off"), 1) => {
                self.on = false;
                Ok("street sharing off: each game keeps its own street".into())
            }
            (Some(part), 2) if self.parts.get(part).is_some() => {
                let on = match rest[1].to_ascii_lowercase().as_str() {
                    "on" => true,
                    "off" => false,
                    _ => return Some(Err(format!("use: crowd {part} on | off"))),
                };
                if let Some(v) = self.parts.get(part) {
                    *v = on;
                }
                let what = PARTS.iter().find(|p| p.0 == part).map_or("", |p| p.2);
                dlog!(Info, "crowd", "street part {part} switched {} by command", if on { "on" } else { "off" });
                Ok(format!("street part {part} {}: {what}", if on { "on" } else { "off" }))
            }
            _ => Err("use: crowd on | off | status | <aim|shots|hurt|arm|cars|tasks> on|off".into()),
        })
    }

    fn reset(&mut self, m: &Mod, me: Option<Guid>) {
        self.roster = None;
        self.last_roster = None;
        self.refresh_at = None;
        self.refresh_pending = false;
        self.keep_guard(m, me);
        self.missing_since = None;
        self.shutdown(m, "the session ended");
        self.host.clear();
        self.bubble = Bubble::default();
        self.last_spawn = None;
        self.find_orphans(m, me);
    }

    fn natives(&self) -> &'static [(&'static str, u64)] {
        NATIVES
    }

    fn experimental(&self) -> bool {
        true
    }

    fn kept(&self) -> Vec<(&'static str, String)> {
        let mut parts = self.parts;
        let mut out = vec![("crowd", self.on.to_string())];
        for (word, key, _) in PARTS {
            if let Some(v) = parts.get(word) {
                out.push((key, v.to_string()));
            }
        }
        out
    }

    fn restore(&mut self, key: &str, value: &str) {
        if key == "crowd" {
            self.on = value == "true";
        }
        if let Some((word, _, _)) = PARTS.iter().find(|p| p.1 == key)
            && let Some(v) = self.parts.get(word)
        {
            *v = value == "true";
        }
    }

    fn describe(&self) -> String {
        let c = &self.counts;
        let peds = self
            .copies
            .values()
            .filter(|c| !c.vehicle() && c.have().is_some())
            .count();
        let cars = self
            .copies
            .values()
            .filter(|c| c.vehicle() && c.have().is_some())
            .count();
        format!(
            "sharing {}; host: {} sent in {} rounds (last {}, {} followed), hits taken {}; guest: copies {peds} peds {cars} vehicles of {} heard, made {}, failed {}, removed {}, remodelled {}, remade {}, lost {}, killed {}, snaps {}, hits sent {} ({} left to the host's own blast or fire), own street hidden {} ({} found round peds further out, {} waits while in sight), street entered {} left {}; aims: {} targets sent, {} faced, {} shots drawn ({} at this player, hurting), tasks {} sent {} given, cars {} marked {} changed, reads put off {} looks {} tasks; parts {}{}",
            if self.sharing() { "on" } else { "off" },
            c.sent,
            c.rounds,
            self.host.last_sent,
            self.host.tracked.len(),
            c.impacts_taken,
            self.copies.len(),
            c.spawned,
            c.spawn_failures,
            c.removed,
            c.remodelled,
            c.respawns,
            c.lost,
            c.deaths,
            c.snaps,
            c.impacts_sent,
            c.impacts_asked,
            c.cleared,
            c.found_far,
            c.waited_in_sight,
            c.bubble_in,
            c.bubble_out,
            c.targets,
            c.faced,
            c.shots,
            c.shots_hurting,
            c.tasks_sent,
            c.tasks_given,
            c.cars_marked,
            c.car_changes,
            c.looks_waited,
            c.tasks_waited,
            self.parts_text(),
            if self.thinned {
                "; this game's street is off"
            } else {
                ""
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_and_just_deleted_entities_are_never_deleted() {
        let g = |n: u64| Guid { low: n, high: 1 };
        let now = Instant::now() + Duration::from_secs(60);
        let mut recent = HashMap::new();
        recent.insert(g(2), now - Duration::from_secs(1));
        recent.insert(g(3), now - Duration::from_secs(6));
        let protect = [g(9), g(10)];
        assert!(may_delete(g(1), &protect, &recent, now));
        assert!(
            !may_delete(g(9), &protect, &recent, now),
            "this player, their car, the stand-in, their car copy"
        );
        assert!(
            !may_delete(g(2), &protect, &recent, now),
            "deleted a moment ago"
        );
        assert!(may_delete(g(3), &protect, &recent, now), "long enough ago");
        assert!(!may_delete(Guid::NONE, &protect, &recent, now));
    }

    #[test]
    fn the_vehicles_buffer_is_read_in_either_form() {
        let mut buf = vec![0u64; 16];
        assert_eq!(parse_listed(&buf), Listed::Empty);
        buf[0] = 0x0000_01a0_1234_5678;
        assert_eq!(parse_listed(&buf), Listed::Pointer(0x0000_01a0_1234_5678));
        // In place: a count, a 16-byte header, then guids.
        let mut buf = vec![0u64; 16];
        buf[0] = 2;
        buf[2..6].copy_from_slice(&[1, 2, 3, 4]);
        assert_eq!(
            parse_listed(&buf),
            Listed::InPlace(vec![Guid { low: 1, high: 2 }, Guid { low: 3, high: 4 }])
        );
        // Or straight after the count.
        let mut buf = vec![0u64; 16];
        buf[0] = 1;
        buf[1..3].copy_from_slice(&[7, 8]);
        assert_eq!(
            parse_listed(&buf),
            Listed::InPlace(vec![Guid { low: 7, high: 8 }])
        );
        // A count with nothing behind it, an odd pointer, or a stray write.
        let mut buf = vec![0u64; 16];
        buf[0] = 3;
        assert!(matches!(parse_listed(&buf), Listed::Implausible(_)));
        buf[0] = 0x0000_01a0_1234_5679;
        assert!(matches!(parse_listed(&buf), Listed::Implausible(_)));
        buf[0] = 0;
        buf[5] = 1;
        assert!(matches!(parse_listed(&buf), Listed::Implausible(_)));
    }

    #[test]
    fn leading_is_capped_at_a_second() {
        let p = lead([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], 5.0);
        assert!((p.x - 10.0).abs() < 1e-4);
        let p = lead([1.0, 2.0, 3.0], [10.0, 0.0, 0.0], -1.0);
        assert_eq!((p.x, p.y, p.z), (1.0, 2.0, 3.0));
    }

    /// A script array laid out as the game leaves one.
    fn array(count: u32, size: u32, guids: &[(u64, u64)]) -> Vec<u64> {
        let mut words = vec![0u64; 5 + guids.len() * 2];
        words[1] = u64::from(count);
        words[2] = u64::from(size);
        for (i, (low, high)) in guids.iter().enumerate() {
            words[5 + i * 2] = *low;
            words[6 + i * 2] = *high;
        }
        words
    }

    #[test]
    fn script_arrays_are_read_and_checked() {
        let words = array(3, 16, &[(1, 2), (0, 0), (5, 6)]);
        // SAFETY: the buffer holds the header and the three entries.
        let got = unsafe { read_array(words.as_ptr() as u64) }.unwrap();
        assert_eq!(
            got,
            vec![Guid { low: 1, high: 2 }, Guid { low: 5, high: 6 }],
            "empty entries are left out"
        );

        let words = array(2, 8, &[(1, 2), (3, 4)]);
        // SAFETY: as above; the size check refuses before any entry is read.
        assert!(unsafe { read_array(words.as_ptr() as u64) }.is_err());
        let words = array(NEARBY_MAX + 1, 16, &[]);
        // SAFETY: the count check refuses before any entry is read.
        assert!(unsafe { read_array(words.as_ptr() as u64) }.is_err());
        // SAFETY: refused before any read.
        assert!(unsafe { read_array(0) }.is_err());
        // SAFETY: refused before any read.
        assert!(unsafe { read_array(0x10) }.is_err());
    }

    #[test]
    fn commands() {
        let mut c = Crowd::default();
        assert!(!c.sharing(), "off by default");
        assert_eq!(c.kept()[0], ("crowd", "false".to_owned()));
        assert!(c.kept().contains(&("crowd_arm", "false".to_owned())), "guns in copies' hands start off");
        assert!(c.kept().contains(&("crowd_hurt", "false".to_owned())), "hurt starts off");
        assert!(c.kept().contains(&("crowd_shots", "false".to_owned())), "drawn shots start off");
        for on in ["crowd_aim", "crowd_cars", "crowd_tasks"] {
            assert!(c.kept().contains(&(on, "true".to_owned())), "{on} starts on");
        }
        c.restore("crowd", "true");
        assert!(c.sharing(), "a kept switch is read back");
        assert!(c.command(&["switch"]).is_none());
        assert!(c.command(&["crowd", "off"]).unwrap().is_ok());
        assert!(!c.sharing());
        assert!(c.command(&["CROWD", "On"]).unwrap().is_ok());
        assert!(c.sharing());
        assert!(
            c.command(&["crowd"])
                .unwrap()
                .unwrap()
                .starts_with("sharing on")
        );
        assert!(c.command(&["crowd", "status"]).unwrap().is_ok());
        assert!(c.command(&["crowd", "maybe"]).unwrap().is_err());
        // The parts, each on its own, kept and read back.
        assert!(c.command(&["crowd", "shots", "on"]).unwrap().is_ok());
        assert!(c.parts.shots && c.parts.aim && !c.parts.hurt);
        assert!(c.command(&["crowd", "shots", "maybe"]).unwrap().is_err());
        assert!(c.kept().contains(&("crowd_shots", "true".to_owned())));
        assert!(c.command(&["crowd", "aim", "off"]).unwrap().is_ok());
        assert!(!c.parts.aim);
        let mut d = Crowd::default();
        d.restore("crowd_shots", "true");
        d.restore("crowd_arm", "true");
        assert_eq!(d.parts, Parts { shots: true, arm: true, ..Parts::default() });
        assert!(d.describe().contains("shots on, hurt off"));
        assert!(Crowd::default().describe().contains("aim on, shots off, hurt off, arm off, cars on, tasks on"));
    }
}
