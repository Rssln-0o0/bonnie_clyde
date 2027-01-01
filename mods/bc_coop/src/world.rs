// Ported from SixM (https://github.com/traidy2222/sixm), mods/sixm/src/world.rs
// @ bf80927, GPL-3.0-or-later; parts of that file are in turn from
// GotTwoApples (https://github.com/TideOPL/GotTwoApples) by TideOPL,
// GPL-3.0-or-later. Trimmed to what bc_coop uses.

//! The natives bc_coop calls, with the arguments this build of the game
//! takes them with. For upstream live checks see
//! `vendor/larp-mod-api/TESTED.md`.
//!
//! In this build entities are 128-bit guids, model hashes are 64-bit, and
//! angles are radians (0 north, counter-clockwise). This module speaks
//! degrees for headings and converts.
//!
//! The create natives are asynchronous: `CREATE_PED` and `CREATE_VEHICLE`
//! queue a request and the entity turns up a frame or so later, to be found
//! by place and model.

use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Result4, Vector3, game};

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

/// Every native this module calls, to check against the game at load.
pub const NATIVES: &[(&str, u64)] = &[
    ("GET_INTERIOR_FROM_ENTITY", n::GET_INTERIOR_FROM_ENTITY),
    ("IS_INTERIOR_READY", n::IS_INTERIOR_READY),
    ("CLEAR_OVERRIDE_WEATHER", n::CLEAR_OVERRIDE_WEATHER),
    ("CLEAR_PED_TASKS_IMMEDIATELY", n::CLEAR_PED_TASKS_IMMEDIATELY),
    ("CLEAR_WEATHER_TYPE_PERSIST", n::CLEAR_WEATHER_TYPE_PERSIST),
    ("CLONE_PED", n::CLONE_PED),
    ("CREATE_PED", n::CREATE_PED),
    ("CREATE_VEHICLE", n::CREATE_VEHICLE),
    ("DELETE_PED", n::DELETE_PED),
    ("DELETE_VEHICLE", n::DELETE_VEHICLE),
    ("DOES_ENTITY_EXIST", n::DOES_ENTITY_EXIST),
    ("GET_CLOCK_HOURS", n::GET_CLOCK_HOURS),
    ("GET_CLOCK_MINUTES", n::GET_CLOCK_MINUTES),
    ("GET_CLOCK_SECONDS", n::GET_CLOCK_SECONDS),
    ("CREATE_ITEMSET", n::CREATE_ITEMSET),
    ("DESTROY_ITEMSET", n::DESTROY_ITEMSET),
    ("GET_ITEMSET_SIZE", n::GET_ITEMSET_SIZE),
    ("GET_INDEXED_ITEM_IN_ITEMSET", n::GET_INDEXED_ITEM_IN_ITEMSET),
    ("_GET_ENTITIES_NEAR_POINT", n::_GET_ENTITIES_NEAR_POINT),
    ("_GET_OBJECT_FROM_INDEXED_ITEM", n::_GET_OBJECT_FROM_INDEXED_ITEM),
    ("_GET_PED_FROM_INDEXED_ITEM", n::_GET_PED_FROM_INDEXED_ITEM),
    ("_GET_VEHICLE_FROM_INDEXED_ITEM", n::_GET_VEHICLE_FROM_INDEXED_ITEM),
    ("GET_CURR_WEATHER_STATE", n::GET_CURR_WEATHER_STATE),
    ("GET_ENTITY_MODEL", n::GET_ENTITY_MODEL),
    ("GET_ENTITY_ROTATION", n::GET_ENTITY_ROTATION),
    ("GET_ENTITY_VELOCITY", n::GET_ENTITY_VELOCITY),
    ("SET_VEHICLE_FORWARD_SPEED", n::SET_VEHICLE_FORWARD_SPEED),
    ("GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD", n::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD),
    ("GET_PED_IN_VEHICLE_SEAT", n::GET_PED_IN_VEHICLE_SEAT),
    ("GET_SAFE_COORD_FOR_PED", n::GET_SAFE_COORD_FOR_PED),
    ("GET_VEHICLE_PED_IS_USING", n::GET_VEHICLE_PED_IS_USING),
    ("HAS_MODEL_LOADED", n::HAS_MODEL_LOADED),
    ("IS_CINEMATIC_CAM_RENDERING", n::IS_CINEMATIC_CAM_RENDERING),
    ("IS_ENTITY_DEAD", n::IS_ENTITY_DEAD),
    ("IS_GAMEPLAY_CAM_RENDERING", n::IS_GAMEPLAY_CAM_RENDERING),
    ("IS_MODEL_VALID", n::IS_MODEL_VALID),
    ("IS_PED_DEAD_OR_DYING", n::IS_PED_DEAD_OR_DYING),
    ("IS_PED_RAGDOLL", n::IS_PED_RAGDOLL),
    ("IS_SCREEN_FADED_IN", n::IS_SCREEN_FADED_IN),
    ("PAUSE_CLOCK", n::PAUSE_CLOCK),
    ("REQUEST_MODEL", n::REQUEST_MODEL),
    ("SET_BLOCKING_OF_NON_TEMPORARY_EVENTS", n::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS),
    ("SET_CLOCK_TIME", n::SET_CLOCK_TIME),
    ("SET_CURR_WEATHER_STATE", n::SET_CURR_WEATHER_STATE),
    ("SET_ENTITY_AS_MISSION_ENTITY", n::SET_ENTITY_AS_MISSION_ENTITY),
    ("SET_ENTITY_COLLISION", n::SET_ENTITY_COLLISION),
    ("SET_ENTITY_COORDS_NO_OFFSET", n::SET_ENTITY_COORDS_NO_OFFSET),
    ("SET_ENTITY_HEADING", n::SET_ENTITY_HEADING),
    ("SET_ENTITY_ROTATION", n::SET_ENTITY_ROTATION),
    ("SET_ENTITY_VELOCITY", n::SET_ENTITY_VELOCITY),
    ("SET_ENTITY_VISIBLE", n::SET_ENTITY_VISIBLE),
    ("SET_PED_FLEE_ATTRIBUTES", n::SET_PED_FLEE_ATTRIBUTES),
    ("SET_PED_INTO_VEHICLE", n::SET_PED_INTO_VEHICLE),
    ("SET_PED_KEEP_TASK", n::SET_PED_KEEP_TASK),
    ("TASK_GO_STRAIGHT_TO_COORD", n::TASK_GO_STRAIGHT_TO_COORD),
    ("_SET_ENTITY_COORDS_AND_HEADING_NO_OFFSET", n::_SET_ENTITY_COORDS_AND_HEADING_NO_OFFSET),
    ("_SET_WEATHER_TYPE_FROZEN", n::_SET_WEATHER_TYPE_FROZEN),
    // The body.
    ("IS_PED_SPRINTING", n::IS_PED_SPRINTING),
    ("IS_PED_RUNNING", n::IS_PED_RUNNING),
    ("IS_PED_WALKING", n::IS_PED_WALKING),
    ("IS_PED_JUMPING", n::IS_PED_JUMPING),
    ("IS_PED_CLIMBING", n::IS_PED_CLIMBING),
    ("IS_PED_FALLING", n::IS_PED_FALLING),
    ("IS_PED_SWIMMING", n::IS_PED_SWIMMING),
    ("IS_PED_RELOADING", n::IS_PED_RELOADING),
    ("_IS_WEAPON_SILENT", n::_IS_WEAPON_SILENT),
    ("_MAKE_PED_RELOAD", n::_MAKE_PED_RELOAD),
    ("IS_PLAYER_FREE_AIMING", n::IS_PLAYER_FREE_AIMING),
    ("IS_PED_SHOOTING", n::IS_PED_SHOOTING),
    ("GET_CURRENT_PED_WEAPON", n::GET_CURRENT_PED_WEAPON),
    ("_GET_PED_CURRENT_HELD_WEAPON", n::_GET_PED_CURRENT_HELD_WEAPON),
    ("HAS_PED_GOT_WEAPON", n::HAS_PED_GOT_WEAPON),
    ("SET_CURRENT_PED_WEAPON", n::SET_CURRENT_PED_WEAPON),
    ("_GIVE_WEAPON_TO_PED_BY_DESCRIPTOR", n::_GIVE_WEAPON_TO_PED_BY_DESCRIPTOR),
    ("GET_FINAL_RENDERED_CAM_COORD", n::GET_FINAL_RENDERED_CAM_COORD),
    ("GET_FINAL_RENDERED_CAM_ROT", n::GET_FINAL_RENDERED_CAM_ROT),
    ("SHOOT_SINGLE_BULLET_BETWEEN_COORDS", n::SHOOT_SINGLE_BULLET_BETWEEN_COORDS),
    ("SET_CONTROL_VALUE_NEXT_FRAME", n::SET_CONTROL_VALUE_NEXT_FRAME),
    ("TASK_GO_TO_COORD_WHILE_AIMING_AT_COORD", n::TASK_GO_TO_COORD_WHILE_AIMING_AT_COORD),
    ("TASK_JUMP", n::TASK_JUMP),
    ("TASK_CLIMB", n::TASK_CLIMB),
    ("TASK_DUCK", n::TASK_DUCK),
    ("GET_ENTITY_HEALTH", n::GET_ENTITY_HEALTH),
    ("GET_ENTITY_MAX_HEALTH", n::GET_ENTITY_MAX_HEALTH),
    ("SET_ENTITY_HEALTH", n::SET_ENTITY_HEALTH),
    ("APPLY_DAMAGE_TO_PED", n::APPLY_DAMAGE_TO_PED),
    ("HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY", n::HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY),
    ("CLEAR_ENTITY_LAST_DAMAGE_ENTITY", n::CLEAR_ENTITY_LAST_DAMAGE_ENTITY),
    ("FREEZE_ENTITY_POSITION", n::FREEZE_ENTITY_POSITION),
    // Vehicles.
    ("_GET_VEHICLE_DOOR_ANGLE_RATIO", n::_GET_VEHICLE_DOOR_ANGLE_RATIO),
    ("SET_VEHICLE_DOOR_OPEN", n::SET_VEHICLE_DOOR_OPEN),
    ("SET_VEHICLE_DOOR_SHUT", n::SET_VEHICLE_DOOR_SHUT),
    ("_GET_IS_VEHICLE_ENGINE_RUNNING", n::_GET_IS_VEHICLE_ENGINE_RUNNING),
    ("SET_VEHICLE_ENGINE_ON", n::SET_VEHICLE_ENGINE_ON),
    ("BRING_VEHICLE_TO_HALT", n::BRING_VEHICLE_TO_HALT),
    ("NETWORK_RESURRECT_LOCAL_PLAYER", n::NETWORK_RESURRECT_LOCAL_PLAYER),
    ("GET_VEHICLE_BODY_HEALTH", n::GET_VEHICLE_BODY_HEALTH),
    ("SET_VEHICLE_BODY_HEALTH", n::SET_VEHICLE_BODY_HEALTH),
    ("IS_VEHICLE_SIREN_ON", n::IS_VEHICLE_SIREN_ON),
    ("SET_VEHICLE_SIREN", n::SET_VEHICLE_SIREN),
    ("_SET_EMERGENCY_VEHICLE_SIREN_STATE", n::_SET_EMERGENCY_VEHICLE_SIREN_STATE),
    ("GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS", n::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS),
    ("TASK_ENTER_VEHICLE", n::TASK_ENTER_VEHICLE),
    ("IS_PED_GETTING_INTO_A_VEHICLE", n::IS_PED_GETTING_INTO_A_VEHICLE),
    ("GET_VEHICLE_PED_IS_ENTERING", n::GET_VEHICLE_PED_IS_ENTERING),
    ("GET_SEAT_PED_IS_TRYING_TO_ENTER", n::GET_SEAT_PED_IS_TRYING_TO_ENTER),
    ("TASK_LEAVE_VEHICLE", n::TASK_LEAVE_VEHICLE),
    ("TASK_VEHICLE_DRIVE_WANDER", n::TASK_VEHICLE_DRIVE_WANDER),
    ("SET_DRIVE_TASK_CRUISE_SPEED", n::SET_DRIVE_TASK_CRUISE_SPEED),
    ("SET_VEHICLE_EXCLUSIVE_DRIVER", n::SET_VEHICLE_EXCLUSIVE_DRIVER),
    // The police, the map, money, the screen.
    ("GET_PLAYER_WANTED_LEVEL", n::GET_PLAYER_WANTED_LEVEL),
    ("SET_PLAYER_WANTED_LEVEL", SET_PLAYER_WANTED_LEVEL),
    ("CLEAR_PLAYER_WANTED_LEVEL", n::CLEAR_PLAYER_WANTED_LEVEL),
    ("IS_WAYPOINT_ACTIVE", n::IS_WAYPOINT_ACTIVE),
    ("_GET_WAYPOINT_COORDS", n::_GET_WAYPOINT_COORDS),
    ("GET_PED_MONEY", n::GET_PED_MONEY),
    ("SET_PED_MONEY", n::SET_PED_MONEY),
    ("BLIP_ADD_FOR_COORDS", n::BLIP_ADD_FOR_COORDS),
    ("BLIP_ADD_MODIFIER", n::BLIP_ADD_MODIFIER),
    ("DOES_BLIP_EXIST", n::DOES_BLIP_EXIST),
    ("SET_BLIP_COORDS", n::SET_BLIP_COORDS),
    ("REMOVE_BLIP", n::REMOVE_BLIP),
    ("SET_BLIP_LABEL", SET_BLIP_LABEL),
    ("GET_SCREEN_COORD_FROM_WORLD_COORD", n::GET_SCREEN_COORD_FROM_WORLD_COORD),
    ("IS_ENTITY_ON_SCREEN", n::IS_ENTITY_ON_SCREEN),
    ("IS_ENTITY_OCCLUDED", n::IS_ENTITY_OCCLUDED),
];

/// Story protagonist model hashes (from SixM's `ride.rs`).
pub const JASON: u64 = 0xfbf1_dae4_1545_b75d;
pub const LUCIA: u64 = 0x6b13_b6b4_3f95_9856;

/// What a create native needs in its hidden last slot: the type of the box
/// the new entity's id goes into. With 0 the game's next sweep of script
/// memory faults (SixM, 2026-12-09).
const ID_BOX: u64 = 0x8000_0004;

/// A native's argument struct, written at byte offsets and sent as slots.
pub struct Packed {
    bytes: [u8; 8 * 24],
    len: usize,
}

impl Packed {
    pub fn new(slots: usize) -> Self {
        Packed { bytes: [0; 8 * 24], len: slots.min(24) }
    }
    fn put(&mut self, at: usize, b: &[u8]) -> &mut Self {
        if at + b.len() <= self.len * 8 {
            self.bytes[at..at + b.len()].copy_from_slice(b);
        }
        self
    }
    pub fn f32(&mut self, at: usize, v: f32) -> &mut Self {
        self.put(at, &v.to_le_bytes())
    }
    pub fn i32(&mut self, at: usize, v: i32) -> &mut Self {
        self.put(at, &v.to_le_bytes())
    }
    pub fn u64(&mut self, at: usize, v: u64) -> &mut Self {
        self.put(at, &v.to_le_bytes())
    }
    pub fn vector(&mut self, at: usize, v: Vector3) -> &mut Self {
        self.f32(at, v.x).f32(at + 4, v.y).f32(at + 8, v.z)
    }
    /// The struct's slots, after `args`.
    pub fn onto(&self, mut args: Args) -> Args {
        for i in 0..self.len {
            let mut s = [0u8; 8];
            s.copy_from_slice(&self.bytes[i * 8..i * 8 + 8]);
            args = args.u64(u64::from_le_bytes(s));
        }
        args
    }
}

/// Asks for `model` to be loaded; whether it is now.
pub fn load_model(m: &Mod, model: u64) -> bool {
    let _timing = crate::pacing::probe(true);
    if nat!(m, HAS_MODEL_LOADED, &Args::new().u64(model)).is_some_and(|r| r.bool()) {
        return true;
    }
    nat!(m, REQUEST_MODEL, &Args::new().u64(model));
    false
}

/// `IS_MODEL_VALID`; `None` when the call did not run.
pub fn model_valid(m: &Mod, model: u64) -> Option<bool> {
    nat!(m, IS_MODEL_VALID, &Args::new().u64(model)).map(|r| r.bool())
}

pub fn model_of(m: &Mod, entity: Guid) -> Option<u64> {
    nat!(m, GET_ENTITY_MODEL, &Args::new().guid(entity)).map(|r| r.0[0])
}

/// The arguments `CREATE_PED` takes here: 14 slots, network off, p6 on, no
/// spawn preset, the id box last.
fn ped_args(model: u64, at: Vector3, heading_degrees: f32) -> Args {
    Args::new()
        .u64(model)
        .vector(at)
        .float(heading_degrees.to_radians())
        .bool(false)
        .bool(false)
        .bool(true)
        .u64(0)
        .u64(0)
        .u64(0)
        .u64(0)
        .u64(0)
        .u64(0)
        .u64(ID_BOX)
}

/// What asking for an entity gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spawned {
    /// Queued (larp's `CREATE_*`): find it afterwards by place and model.
    Queued,
    /// Made and waited for (ViceHook's `spawnPed` / `spawnVehicle`).
    Made(Guid),
    Refused,
}

/// A ped of `model`: under ViceHook made at once, under larp queued with
/// `CREATE_PED` (find it afterwards with [`closest_ped_of`]).
pub fn request_ped(m: &Mod, model: u64, at: Vector3, heading_degrees: f32) -> Spawned {
    #[cfg(wingvin)]
    if crate::runtime::wingvin() && !crate::wingvin::can_spawn(m, model) { return Spawned::Refused; }
    if crate::vicehook::active() {
        let made = crate::vicehook::spawn_ped(model, at, heading_degrees);
        crate::debug::native("spawnPed", made.is_some());
        return made.map_or(Spawned::Refused, Spawned::Made);
    }
    if nat!(m, CREATE_PED, &ped_args(model, at, heading_degrees)).is_some() { Spawned::Queued } else { Spawned::Refused }
}

/// Queues the game's own `CREATE_PED` even under ViceHook (where
/// [`request_ped`] uses `spawnPed`, whose peds have no clothes, so nothing
/// is drawn): find the ped afterwards with [`closest_ped_of`]. First tried
/// under ViceHook 2026-12-19.
pub fn create_ped(m: &Mod, model: u64, at: Vector3, heading_degrees: f32) -> Spawned {
    #[cfg(wingvin)]
    if crate::runtime::wingvin() && !crate::wingvin::can_spawn(m, model) { return Spawned::Refused; }
    if nat!(m, CREATE_PED, &ped_args(model, at, heading_degrees)).is_some() { Spawned::Queued } else { Spawned::Refused }
}

/// Queues a copy of `ped`, with its look, where it stands: `CLONE_PED(ped,
/// false, true, true, 0, 0)`, live-tested on the player 2026-12-08. Like
/// `CREATE_PED` it only queues: find the copy with [`closest_ped_of`].
///
/// A fresh ped of the player's own model comes out invisible (it has a
/// body to bump into but nothing drawn); a copy of the player keeps their
/// clothes.
pub fn clone_ped(m: &Mod, ped: Guid) -> Spawned {
    let args = Args::new().guid(ped).bool(false).bool(true).bool(true).u64(0).int(0);
    if nat!(m, CLONE_PED, &args).is_some() { Spawned::Queued } else { Spawned::Refused }
}

/// Queues `CREATE_VEHICLE` (a 60h-byte struct: +0 model, +20h position, +30h
/// heading in radians, flags at +18h and +38h as the story sets them): find
/// the vehicle afterwards with [`closest_vehicle`]. ViceHook's `spawnVehicle`
/// is not used: it finds what it made with `GET_CLOSEST_VEHICLE`, which
/// froze the game (docs/game-map-notes.md).
pub fn request_vehicle(m: &Mod, model: u64, at: Vector3, heading_degrees: f32) -> Spawned {
    #[cfg(wingvin)]
    if crate::runtime::wingvin() && !crate::wingvin::can_spawn(m, model) { return Spawned::Refused; }
    let mut s = Packed::new(14);
    s.u64(0, model)
        .u64(0x18, 0xffff_ffff_0000_0000)
        .vector(0x20, at)
        .f32(0x30, heading_degrees.to_radians())
        .u64(0x38, 0xffff_ffff_0001_0000);
    s.u64(0x68, ID_BOX);
    if nat!(m, CREATE_VEHICLE, &s.onto(Args::new())).is_some() { Spawned::Queued } else { Spawned::Refused }
}

/// The nearest ped of `model` to `at` within `radius`, none of `not`.
pub fn closest_ped_of(m: &Mod, at: Vector3, radius: f32, model: u64, not: &[Guid]) -> Option<Guid> {
    nearest_listed(m, at, radius, model, 1, not)
}

/// The nearest object of `model` within `radius` of `at`; no guid for none.
/// Not `GET_CLOSEST_OBJECT_OF_TYPE`, kin to the call [`closest_vehicle`]
/// avoids: it found nothing for a door that stood there.
pub fn closest_object(m: &Mod, at: Vector3, radius: f32, model: u64) -> Guid {
    nearest_listed(m, at, radius, model, LIST_OBJECTS, &[]).unwrap_or(Guid::NONE)
}

/// The people (or the vehicles) within `radius` of `at`, in no order: the
/// game's own listing, which reads nothing of their models.
pub fn listed_near(m: &Mod, at: Vector3, radius: f32, vehicles: bool) -> Vec<Guid> {
    listed(m, at, radius, if vehicles { 2 } else { 1 })
}

/// Free holds on entities (`vicehook::free_holds`) below which nothing is
/// listed: a round of listings, one near each player, takes up to 512, and the game
/// needs some too.
const HOLDS_KEPT: usize = 700;

/// Whether the game has room for another listing.
pub fn room_to_list() -> bool {
    !(crate::vicehook::active() || crate::runtime::vodka()) || crate::vicehook::free_holds(HOLDS_KEPT).is_none_or(|n| n >= HOLDS_KEPT)
}

/// Faster than this (m/s) nobody has the objects round them listed: each
/// listing finds all new ones, passed in a moment.
pub const TOO_FAST_TO_LIST: f32 = 15.0;

fn listed(m: &Mod, at: Vector3, radius: f32, kind: i32) -> Vec<Guid> {
    listing(m, at, radius, kind).0
}

/// Only a complete listing can establish ownership around a queued spawn.
/// Ordinary crowd queries can still use partial results.
pub fn spawn_area(m: &Mod, at: Vector3, radius: f32, cars: bool) -> Option<Vec<Guid>> {
    let (entities, complete) = listing(m, at, radius, if cars { 2 } else { 1 });
    complete.then_some(entities)
}

fn listing(m: &Mod, at: Vector3, radius: f32, kind: i32) -> (Vec<Guid>, bool) {
    if !room_to_list() { return (Vec::new(), false); }
    let Some(set) = nat!(m, CREATE_ITEMSET, &Args::new().bool(true)).map(|r| r.int()).filter(|s| *s != 0 && *s != -1) else {
        return (Vec::new(), false);
    };
    let queried = nat!(m, _GET_ENTITIES_NEAR_POINT, &Args::new().vector(at).float(radius).int(set).int(kind)).is_some();
    let count = nat!(m, GET_ITEMSET_SIZE, &Args::new().int(set)).map(|r| r.int());
    let size = count.unwrap_or(0).clamp(0, 256);
    let mut out = Vec::new();
    for i in 0..size {
        if kind == LIST_OBJECTS {
            out.extend(listed_object(m, set, i));
            continue;
        }
        let Some(item) = nat!(m, GET_INDEXED_ITEM_IN_ITEMSET, &Args::new().int(i).int(set)).map(|r| r.int()).filter(|i| *i != 0) else {
            continue;
        };
        let args = Args::new().int(item);
        let g = if kind == 2 { nat!(m, _GET_VEHICLE_FROM_INDEXED_ITEM, &args) } else { nat!(m, _GET_PED_FROM_INDEXED_ITEM, &args) };
        out.extend(g.map(|r| r.guid()).filter(|g| g.is_some()));
    }
    nat!(m, DESTROY_ITEMSET, &Args::new().int(set));
    let complete = queried && count == Some(size) && size < 256 && out.len() == size as usize;
    (out, complete)
}

/// The nearest of `model` (0: any) in [`listed_near`], none of `not`.
fn nearest_listed(m: &Mod, at: Vector3, radius: f32, model: u64, kind: i32, not: &[Guid]) -> Option<Guid> {
    listed(m, at, radius, kind)
        .into_iter()
        .filter(|g| !not.contains(g) && (model == 0 || model_of(m, *g) == Some(model)))
        .filter_map(|g| Some((g, coords(m, g)?.distance(at))))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(g, _)| g)
}

/// The nearest vehicle of `model` (0: any) within `radius` of `at`. Not
/// `GET_CLOSEST_VEHICLE`: it faults on a vehicle whose model is already let
/// go of, with the lock every native takes held.
pub fn closest_vehicle(m: &Mod, at: Vector3, radius: f32, model: u64) -> Option<Guid> {
    nearest_listed(m, at, radius, model, 2, &[])
}

/// The same, none of `not`.
pub fn closest_vehicle_of(m: &Mod, at: Vector3, radius: f32, model: u64, not: &[Guid]) -> Option<Guid> {
    nearest_listed(m, at, radius, model, 2, not)
}

pub fn exists(m: &Mod, entity: Guid) -> bool {
    nat!(m, DOES_ENTITY_EXIST, &Args::new().guid(entity)).is_some_and(|r| r.bool())
}

/// Keeps `ped` to its tasks: no reactions to shots, threats or bumps, ours
/// to delete.
/// Whether `ped` ignores what goes on around it (gunfire, threats) and
/// only does what it is told. Undone with `false`, unlike
/// [`make_obedient`].
pub fn block_events(m: &Mod, ped: Guid, on: bool) {
    nat!(m, SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, &Args::new().guid(ped).bool(on));
}

pub fn make_obedient(m: &Mod, ped: Guid) {
    nat!(m, SET_ENTITY_AS_MISSION_ENTITY, &Args::new().guid(ped).bool(true).bool(true));
    nat!(m, SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, &Args::new().guid(ped).bool(true));
    nat!(m, SET_PED_KEEP_TASK, &Args::new().guid(ped).int(1));
    nat!(m, SET_PED_FLEE_ATTRIBUTES, &Args::new().guid(ped).int(0).int(0));
}

pub fn set_invincible(m: &Mod, entity: Guid, on: bool) {
    game::set_invincible(m, entity, on);
}

pub fn visible(m: &Mod, entity: Guid) -> Option<bool> {
    if !m.native_exists(n::IS_ENTITY_VISIBLE) { return None; }
    nat!(m, IS_ENTITY_VISIBLE, &Args::new().guid(entity)).map(|r| r.bool())
}

pub fn set_visible(m: &Mod, entity: Guid, on: bool) {
    nat!(m, SET_ENTITY_VISIBLE, &Args::new().guid(entity).bool(on));
}

/// Collision on or off (`SET_ENTITY_COLLISION(entity, on, keep_physics, p3)`).
pub fn set_collision(m: &Mod, entity: Guid, on: bool) {
    nat!(m, SET_ENTITY_COLLISION, &Args::new().guid(entity).bool(on).bool(true).bool(false));
}

/// `TASK_GO_STRAIGHT_TO_COORD(ped, struct)`: +0 target, +10h speed (1 walk,
/// 2 run, 3 sprint), +14h time-out ms (-1 none), +1Ch distance to slide into
/// place, +20h heading to end on in radians (40000: any).
pub fn go_to(m: &Mod, ped: Guid, to: Vector3, speed: f32, end_heading_degrees: Option<f32>) -> Option<()> {
    let mut s = Packed::new(10);
    s.vector(0, to)
        .f32(0x10, speed)
        .i32(0x14, -1)
        .f32(0x1C, 0.25)
        .f32(0x20, end_heading_degrees.map_or(40000.0, f32::to_radians));
    nat!(m, TASK_GO_STRAIGHT_TO_COORD, &s.onto(Args::new().guid(ped))).map(|_| ())
}

/// The nearest spot to `near` where a ped can stand (`GET_SAFE_COORD_FOR_PED`:
/// a navmesh search 25 m round it; read from the handler, title+0x4bce580).
/// `flags` as in GTA V (1 pavement only, 2 not isolated, 4 not interior,
/// 8 not water, ...). None when the game finds none or the answer isn't a
/// real position.
pub fn safe_spot_with(m: &Mod, near: Vector3, on_ground: bool, flags: i32) -> Option<Vector3> {
    // The native writes a Vector3 (16 bytes with its padding).
    let mut out = Vector3::default();
    let found = nat!(m, GET_SAFE_COORD_FOR_PED, &Args::new().vector(near).bool(on_ground).ptr(&mut out).int(flags))?.bool();
    (found && out.x.is_finite() && out.y.is_finite() && out.z.is_finite() && (out.x, out.y, out.z) != (0.0, 0.0, 0.0)).then_some(out)
}

/// The ways bring asks: on the ground or not, flags 0 or 16. On VODKA
/// (selftest, 2026-12-19) "on the ground" often found nothing and "free"
/// answered 5-15 m off, so every way is asked and the nearest kept.
pub const SAFE_SPOT_TRIES: &[(bool, i32)] = &[(true, 0), (false, 0), (true, 16), (false, 16)];

/// The nearest to `near` of the spots every way of [`SAFE_SPOT_TRIES`] found.
pub fn safe_spot(m: &Mod, near: Vector3) -> Option<Vector3> {
    nearest(near, SAFE_SPOT_TRIES.iter().filter_map(|&(g, f)| safe_spot_with(m, near, g, f)))
}

/// The one of `spots` nearest to `to` (straight-line distance).
fn nearest(to: Vector3, spots: impl Iterator<Item = Vector3>) -> Option<Vector3> {
    let d = |s: &Vector3| (s.x - to.x).powi(2) + (s.y - to.y).powi(2) + (s.z - to.z).powi(2);
    spots.min_by(|a, b| d(a).total_cmp(&d(b)))
}

/// The ground's height under `at`, searched from [`GROUND_FROM_M`] above it
/// (`GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD`, as the scripts call it: the
/// point, then out height and out normal). None when there is no ground
/// loaded there.
pub fn ground_z(m: &Mod, at: Vector3) -> Option<f32> {
    let mut z = f32::NAN;
    let mut normal = Vector3::default();
    let from = Vector3::new(at.x, at.y, at.z + GROUND_FROM_M);
    let found = nat!(m, GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD, &Args::new().vector(from).ptr(&mut z).ptr(&mut normal))?.bool();
    (found && z.is_finite() && z != 0.0).then_some(z)
}

/// How far above a point [`ground_z`] starts looking down.
pub const GROUND_FROM_M: f32 = 3.0;

/// Ends `ped`'s tasks at once (`CLEAR_PED_TASKS_IMMEDIATELY`).
pub fn stop(m: &Mod, ped: Guid) {
    nat!(m, CLEAR_PED_TASKS_IMMEDIATELY, &Args::new().guid(ped).bool(false).bool(true));
}

/// Moves `entity` without ground adjustment, keeping its tasks, and turns
/// it to `heading_degrees`.
pub fn place(m: &Mod, entity: Guid, to: Vector3, heading_degrees: f32) {
    let args = Args::new().guid(entity).vector(to).float(heading_degrees.to_radians()).bool(true).int(0).float(0.0);
    if nat!(m, _SET_ENTITY_COORDS_AND_HEADING_NO_OFFSET, &args).is_none() {
        nat!(m, SET_ENTITY_COORDS_NO_OFFSET, &Args::new().guid(entity).vector(to).bool(true).bool(false).int(0).float(0.0));
        set_heading(m, entity, heading_degrees);
    }
}

pub fn set_heading(m: &Mod, entity: Guid, degrees: f32) {
    nat!(m, SET_ENTITY_HEADING, &Args::new().guid(entity).float(degrees.rem_euclid(360.0).to_radians()));
}

/// `entity`'s heading in degrees, 0 to 360.
pub fn heading(m: &Mod, entity: Guid) -> Option<f32> {
    game::heading(m, entity).map(|r| r.to_degrees().rem_euclid(360.0))
}

pub fn coords(m: &Mod, entity: Guid) -> Option<Vector3> {
    game::coords(m, entity).filter(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
}

/// `GET_ENTITY_VELOCITY(entity, 0)`: metres a second, world axes.
pub fn velocity(m: &Mod, entity: Guid) -> Option<Vector3> {
    nat!(m, GET_ENTITY_VELOCITY, &Args::new().guid(entity).int(0))
        .map(|r| r.vector())
        .filter(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
}

pub fn set_velocity(m: &Mod, entity: Guid, v: Vector3) {
    nat!(m, SET_ENTITY_VELOCITY, &Args::new().guid(entity).vector(v));
}

/// [`set_velocity`] for a vehicle that is to move at `speed`: one at rest
/// (with nobody at the wheel, mostly) takes no velocity, but does take a
/// forward speed, and a velocity after that.
pub fn drive_at(m: &Mod, vehicle: Guid, v: Vector3, speed: f32) {
    if speed > 0.5 && velocity(m, vehicle).is_none_or(|v| v.x.hypot(v.y) < 0.1) {
        nat!(m, SET_VEHICLE_FORWARD_SPEED, &Args::new().guid(vehicle).float(speed).bool(false));
    }
    set_velocity(m, vehicle, v);
}

/// (pitch, roll, yaw) in degrees.
pub fn rotation(m: &Mod, entity: Guid) -> Option<Vector3> {
    let r = nat!(m, GET_ENTITY_ROTATION, &Args::new().guid(entity).int(2))?.vector();
    Some(Vector3::new(r.x.to_degrees(), r.y.to_degrees(), r.z.to_degrees()))
}

/// From (pitch, roll, yaw) in degrees.
pub fn set_rotation(m: &Mod, entity: Guid, degrees: Vector3) {
    let r = Vector3::new(degrees.x.to_radians(), degrees.y.to_radians(), degrees.z.to_radians());
    nat!(m, SET_ENTITY_ROTATION, &Args::new().guid(entity).vector(r).int(2).bool(true));
}

/// Only advertise a nearby empty seat. Carjacking is not a boarding cue.
pub fn entering(m: &Mod, ped: Guid, at: Vector3) -> Option<(Guid, i8)> {
    if !nat!(m, IS_PED_GETTING_INTO_A_VEHICLE, &Args::new().guid(ped))?.bool() { return None; }
    let car = nat!(m, GET_VEHICLE_PED_IS_ENTERING, &Args::new().guid(ped).bool(false))?.guid();
    if !car.is_some() || !exists(m, car) || coords(m, car)?.distance(at) > 5.0 { return None; }
    let seat = nat!(m, GET_SEAT_PED_IS_TRYING_TO_ENTER, &Args::new().guid(ped))?.int();
    ((-1..passenger_seats(m, car)).contains(&seat) && ped_in_seat(m, car, seat).is_none()).then_some((car, seat as i8))
}

/// The vehicle `ped` is in or getting into.
pub fn vehicle_of(m: &Mod, ped: Guid) -> Option<Guid> {
    if !game::in_any_vehicle(m, ped).unwrap_or(false) {
        return None;
    }
    let g = nat!(m, GET_VEHICLE_PED_IS_USING, &Args::new().guid(ped).int(0))?.guid();
    g.is_some().then_some(g)
}

/// Who sits in `seat` (-1 the driver's).
pub fn ped_in_seat(m: &Mod, vehicle: Guid, seat: i32) -> Option<Guid> {
    let g = nat!(m, GET_PED_IN_VEHICLE_SEAT, &Args::new().guid(vehicle).int(seat))?.guid();
    g.is_some().then_some(g)
}

/// Cleanup must distinguish an empty seat from a failed native call.
pub fn vacant_except(m: &Mod, car: Guid, replica: Option<Guid>) -> bool {
    let Some(seats) = nat!(m, GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS, &Args::new().guid(car))
        .map(|r| r.int()).filter(|n| (0..=15).contains(n)) else { return false };
    (-1..seats).all(|seat| {
        nat!(m, GET_PED_IN_VEHICLE_SEAT, &Args::new().guid(car).int(seat))
            .is_some_and(|r| !r.guid().is_some() || Some(r.guid()) == replica)
    })
}

/// The seat the ped sits in, trying them all.
pub fn seat_of(m: &Mod, ped: Guid, vehicle: Guid) -> Option<i8> {
    (-1..passenger_seats(m, vehicle) as i8).find(|&seat| ped_in_seat(m, vehicle, i32::from(seat)) == Some(ped))
}

/// Puts `ped` straight into `seat` (`SET_PED_INTO_VEHICLE`), if both are
/// alive and the ped is not falling.
/// Driving styles: swerve around cars, steer around objects, may go the
/// wrong way and take shortcuts; no stopping for cars, people or lights.
const DRIVE_ON: i32 = 0xc0024;

/// `TASK_VEHICLE_DRIVE_WANDER`: `ped` drives `vehicle` on at `speed` m/s
/// without stopping, so the game's own driver doesn't brake against a car
/// the mod moves.
pub fn drive_on(m: &Mod, ped: Guid, vehicle: Guid, speed: f32) {
    nat!(m, TASK_VEHICLE_DRIVE_WANDER, &Args::new().guid(ped).guid(vehicle).float(speed).int(DRIVE_ON).int(0));
}

/// `SET_DRIVE_TASK_CRUISE_SPEED` for a ped given [`drive_on`].
pub fn cruise_speed(m: &Mod, ped: Guid, speed: f32) {
    nat!(m, SET_DRIVE_TASK_CRUISE_SPEED, &Args::new().guid(ped).float(speed));
}

pub fn put_in(m: &Mod, ped: Guid, vehicle: Guid, seat: i32) {
    #[cfg(wingvin)]
    if crate::runtime::wingvin() && !crate::wingvin::seat_free(m, vehicle, seat) { return; }
    let dead = |e: Guid| nat!(m, IS_ENTITY_DEAD, &Args::new().guid(e)).is_none_or(|r| r.bool());
    let ragdoll = nat!(m, IS_PED_RAGDOLL, &Args::new().guid(ped)).is_some_and(|r| r.bool());
    if !ragdoll && !dead(ped) && !dead(vehicle) {
        nat!(m, SET_PED_INTO_VEHICLE, &Args::new().guid(ped).guid(vehicle).int(seat));
    }
}

pub fn is_dead(m: &Mod, ped: Guid) -> bool {
    nat!(m, IS_PED_DEAD_OR_DYING, &Args::new().guid(ped).bool(true)).is_some_and(|r| r.bool())
}

/// Takes a ped out of any vehicle by moving it beside it.
fn out_of_vehicle(m: &Mod, ped: Guid) {
    if game::in_any_vehicle(m, ped) == Some(true)
        && let Some(at) = coords(m, ped)
    {
        game::teleport(m, ped, Vector3::new(at.x + 2.5, at.y, at.z + 0.5));
    }
}

/// Deletes a ped or vehicle of ours. The game tears an entity down over
/// several frames, and a second delete of a ped it is already removing
/// crashes it (SixM, after GotTwoApples), so callers ask once and forget the
/// guid.
pub fn delete(m: &Mod, entity: Guid, vehicle: bool) {
    #[cfg(wingvin)]
    if crate::runtime::wingvin() && !crate::wingvin::can_delete(m, entity, vehicle) { return; }
    if !exists(m, entity) {
        return;
    }
    if !vehicle {
        out_of_vehicle(m, entity);
    }
    let mut var = entity;
    let args = Args::new().ptr(&raw mut var);
    if vehicle {
        nat!(m, DELETE_VEHICLE, &args);
    } else {
        nat!(m, DELETE_PED, &args);
    }
}

pub fn screen_faded_in(m: &Mod) -> bool {
    nat!(m, IS_SCREEN_FADED_IN, &Args::new()).is_some_and(|r| r.bool())
}

/// The game shows a cutscene (or a fade): its gameplay and cinematic
/// cameras are both off the screen, or the screen is not faded in. SixM's
/// `scene.rs` uses the same test.
pub fn watching_scene(m: &Mod) -> bool {
    let gameplay = || nat!(m, IS_GAMEPLAY_CAM_RENDERING, &Args::new()).map(|r| r.bool());
    let cinematic = || nat!(m, IS_CINEMATIC_CAM_RENDERING, &Args::new()).map(|r| r.bool());
    !screen_faded_in(m) || (gameplay() == Some(false) && cinematic() == Some(false))
}

/// Optional local hint. Interior IDs never cross the network.
pub fn interior_loading(m: &Mod, ped: Guid) -> bool {
    if !m.native_exists(n::GET_INTERIOR_FROM_ENTITY) || !m.native_exists(n::IS_INTERIOR_READY) {
        return false;
    }
    let Some(id) = nat!(m, GET_INTERIOR_FROM_ENTITY, &Args::new().guid(ped))
        .map(|r| r.int()).filter(|id| *id > 0) else { return false };
    nat!(m, IS_INTERIOR_READY, &Args::new().int(id)).is_some_and(|r| !r.bool())
}

/// The time of day: hours, minutes, seconds.
pub fn clock(m: &Mod) -> Option<(u8, u8, u8)> {
    let h = nat!(m, GET_CLOCK_HOURS, &Args::new())?.int();
    let min = nat!(m, GET_CLOCK_MINUTES, &Args::new())?.int();
    let s = nat!(m, GET_CLOCK_SECONDS, &Args::new()).map_or(0, |r| r.int());
    let ok = |v: i32, max: i32| (0..max).contains(&v).then_some(v as u8);
    Some((ok(h, 24)?, ok(min, 60)?, ok(s, 60).unwrap_or(0)))
}

pub fn set_clock(m: &Mod, hour: u8, minute: u8, second: u8) {
    nat!(m, SET_CLOCK_TIME, &Args::new().int(i32::from(hour)).int(i32::from(minute)).int(i32::from(second)).bool(false));
}

/// Stops (`true`) or restarts the game's own clock. Stopped, it stays where
/// [`set_clock`] puts it.
pub fn pause_clock(m: &Mod, paused: bool) {
    nat!(m, PAUSE_CLOCK, &Args::new().bool(paused).int(0));
}

/// The weather blend now: from-key, to-key, how far between them.
pub fn weather(m: &Mod) -> Option<(u32, u32, f32)> {
    let (mut a, mut b, mut f) = (0u32, 0u32, f32::NAN);
    nat!(m, GET_CURR_WEATHER_STATE, &Args::new().ptr(&mut a).ptr(&mut b).ptr(&mut f))?;
    (f.is_finite() && (0.0..=1.0).contains(&f) && a != 0 && b != 0).then_some((a, b, f))
}

/// Holds the weather at a blend read from another game with [`weather`].
pub fn set_weather(m: &Mod, a: u32, b: u32, f: f32) -> bool {
    nat!(m, SET_CURR_WEATHER_STATE, &Args::new().hash(a).hash(b).float(f).bool(true)).is_some()
}

/// Lets the game's own weather go on again.
pub fn release_weather(m: &Mod) {
    nat!(m, _SET_WEATHER_TYPE_FROZEN, &Args::new().bool(false));
    nat!(m, CLEAR_OVERRIDE_WEATHER, &Args::new());
    nat!(m, CLEAR_WEATHER_TYPE_PERSIST, &Args::new());
}

// ---- The body: moves, weapons, health (after SixM's world.rs, where each
// call was checked live; see vendor/larp-mod-api/TESTED.md).

fn yes(m: &Mod, hash: u64, name: &'static str, ped: Guid) -> bool {
    call(m, hash, name, &Args::new().guid(ped)).is_some_and(|r| r.bool())
}

/// `flags` bits for how `ped` moves and what its body does.
pub fn body_flags(m: &Mod, ped: Guid) -> u16 {
    use coop_net::flags as f;
    let mut bits = 0;
    if yes(m, n::IS_PED_SPRINTING, "IS_PED_SPRINTING", ped) {
        bits |= f::SPRINTING;
    } else if yes(m, n::IS_PED_RUNNING, "IS_PED_RUNNING", ped) {
        bits |= f::RUNNING;
    } else if yes(m, n::IS_PED_WALKING, "IS_PED_WALKING", ped) {
        bits |= f::WALKING;
    }
    for (hash, name, flag) in [
        (n::IS_PED_JUMPING, "IS_PED_JUMPING", f::JUMPING),
        (n::IS_PED_CLIMBING, "IS_PED_CLIMBING", f::CLIMBING),
        (n::IS_PED_FALLING, "IS_PED_FALLING", f::FALLING),
        (n::IS_PED_SWIMMING, "IS_PED_SWIMMING", f::SWIMMING),
        (n::IS_PED_RAGDOLL, "IS_PED_RAGDOLL", f::RAGDOLL),
        (n::IS_PED_RELOADING, "IS_PED_RELOADING", f::RELOADING),
    ] {
        if yes(m, hash, name, ped) {
            bits |= flag;
        }
    }
    bits
}

/// The aim button is held (`IS_PLAYER_FREE_AIMING(0)`).
pub fn free_aiming(m: &Mod) -> bool {
    nat!(m, IS_PLAYER_FREE_AIMING, &Args::new().int(0)).is_some_and(|r| r.bool())
}

/// True only on the frames a shot leaves: latch it every frame.
pub fn shooting(m: &Mod, ped: Guid) -> bool {
    nat!(m, IS_PED_SHOOTING, &Args::new().guid(ped)).is_some_and(|r| r.bool())
}

/// Bare hands, and the pistol shown when a shooter's weapon is not known.
pub const UNARMED: u32 = 0x5595_784f;
pub const PISTOL: u32 = 0x362c_337e;

/// Type only. This native takes no inventory item, so a detachable
/// suppressor still needs an override. Both new calls await in-game testing.
pub fn silent_type(m: &Mod, weapon: u32) -> Option<bool> {
    if weapon == 0 || weapon == UNARMED || !m.native_exists(n::_IS_WEAPON_SILENT) {
        return None;
    }
    nat!(m, _IS_WEAPON_SILENT, &Args::new().int(weapon as i32)).map(|r| r.bool())
}

/// Only for an inventory-backed stand-in with the expected weapon in hand.
pub fn reload_replica(m: &Mod, ped: Guid) -> bool {
    m.native_exists(n::_MAKE_PED_RELOAD)
        && nat!(m, _MAKE_PED_RELOAD, &Args::new().guid(ped)).is_some_and(|r| r.bool())
}

/// The weapon in `ped`'s hand (a 32-bit hash; unarmed is [`UNARMED`]).
pub fn weapon(m: &Mod, ped: Guid) -> u32 {
    let mut out = 0u64;
    let ok = nat!(m, GET_CURRENT_PED_WEAPON, &Args::new().guid(ped).ptr(&raw mut out).int(0).bool(true)).is_some_and(|r| r.bool());
    if ok && out != 0 {
        return (out & 0xffff_ffff) as u32;
    }
    nat!(m, _GET_PED_CURRENT_HELD_WEAPON, &Args::new().guid(ped)).map_or(0, |r| r.uint())
}

/// Puts `weapon` in `ped`'s hand, giving it first if `give` (it arrives
/// some frames later). True once it is in hand.
pub fn equip(m: &Mod, ped: Guid, weapon: u32, give: bool) -> bool {
    let has = nat!(m, HAS_PED_GOT_WEAPON, &Args::new().guid(ped).int(weapon as i32).int(0).bool(false)).is_some_and(|r| r.bool());
    if has {
        nat!(m, SET_CURRENT_PED_WEAPON, &Args::new().guid(ped).int(weapon as i32).int(1).int(0).int(0).int(0).int(0));
    } else if give && weapon != 0 && weapon != UNARMED {
        // No ammo: the stand-in's shots are only for show.
        give_weapon(m, ped, weapon, 0);
    }
    has
}

/// `_GIVE_WEAPON_TO_PED_BY_DESCRIPTOR` with `ammo` rounds (0: none asked).
/// The 48-byte descriptor in six slots: the weapon in slot 2, and in slot 3
/// the ammo mode (1: a count) with the count in its upper half. The slot
/// after it is 64 bits the handler uses as a pointer: given 0 there, the game
/// crashed reading address 0 (VODKA, 2026-12-19, the first time the bot drew
/// a pistol), so it gets a zeroed buffer of its own.
pub fn give_weapon(m: &Mod, ped: Guid, weapon: u32, ammo: i32) {
    let ammo_slot = if ammo > 0 { 1 | (u64::from(ammo.unsigned_abs()) << 32) } else { 0 };
    let mut out = [0u64; 16];
    let args = Args::new().guid(ped).u64(0).u64(0).u64(weapon.into()).u64(ammo_slot).u64(0).u64(0).ptr(out.as_mut_ptr()).int(0);
    nat!(m, _GIVE_WEAPON_TO_PED_BY_DESCRIPTOR, &args);
}

/// How far along the camera's view the aim point is taken to be (m).
const AIM_REACH: f32 = 60.0;

/// The point the player aims at: along the rendered camera's view.
pub fn aim_point(m: &Mod) -> Option<Vector3> {
    aim_ray(m).map(|(_, at)| at)
}

pub fn aim_ray(m: &Mod) -> Option<(Vector3, Vector3)> {
    let from = nat!(m, GET_FINAL_RENDERED_CAM_COORD, &Args::new())?.vector();
    let rot = nat!(m, GET_FINAL_RENDERED_CAM_ROT, &Args::new().int(2))?.vector();
    // Radians here (x pitch, z heading).
    let (pitch, heading) = (rot.x, rot.z);
    let reach = AIM_REACH * pitch.cos();
    let at = Vector3::new(from.x - heading.sin() * reach, from.y + heading.cos() * reach, from.z + AIM_REACH * pitch.sin());
    (at.x.is_finite() && at.y.is_finite() && at.z.is_finite()).then_some((from, at))
}

/// A shot only seen and heard, with no damage: from `ped`'s chest to `at`.
pub fn shoot(m: &Mod, ped: Guid, at: Vector3, weapon: u32) -> bool {
    if weapon == 0 || weapon == UNARMED {
        return false;
    }
    let Some(p) = coords(m, ped) else { return false };
    let (dx, dy) = (at.x - p.x, at.y - p.y);
    let flat = dx.hypot(dy).max(0.001);
    let from = Vector3::new(p.x + dx / flat * 0.7, p.y + dy / flat * 0.7, p.z + 0.45);
    nat!(m, SHOOT_SINGLE_BULLET_BETWEEN_COORDS, &Args::new().vector(from).vector(at).int(0).bool(true).int(weapon as i32).guid(ped).bool(true).float(-1.0).bool(false)).is_some()
}

/// The attack control held down for the next frame, as if the player
/// pulled the trigger (control 24 in GTA V's numbering, untested in this
/// build: the field test checks whether the game then counts a shot).
pub fn press_attack(m: &Mod) -> bool {
    nat!(m, SET_CONTROL_VALUE_NEXT_FRAME, &Args::new().int(0).int(24).float(1.0)).is_some()
}

/// How far above a standing ped its unreachable go-to is, so an aiming
/// task does not end (and drop the weapon) on arriving (m).
pub const STAND: f32 = 5.0;

/// In place of aiming: walks `ped` to `to`, or turns it where it stands (a
/// standing ped's go-to is out of reach above it, see [`STAND`]), facing `aim`.
pub fn go_facing(m: &Mod, ped: Guid, to: Vector3, aim: Vector3, speed: f32) -> Option<()> {
    let here = coords(m, ped)?;
    let face = heading_towards(here, aim);
    if to.z > here.z + 1.0 {
        set_heading(m, ped, face);
        return Some(());
    }
    go_to(m, ped, to, speed, Some(face))
}

/// The heading from `from` that faces `to`, in degrees as the game has them
/// (0 north, 90 west).
pub fn heading_towards(from: Vector3, to: Vector3) -> f32 {
    (-(to.x - from.x)).atan2(to.y - from.y).to_degrees().rem_euclid(360.0)
}

/// `TASK_GO_TO_COORD_WHILE_AIMING_AT_COORD`: to `to`, weapon raised at
/// `aim`, not firing (1 and flag 16 raise it, found by trying).
///
/// Only with a gun in hand: the task on a bare-handed ped reads a weapon
/// that isn't there and crashes the game (VODKA, 2026-12-19: the bot aimed
/// in the same frame its pistol was sent, before the stand-in held it).
/// Until then the ped walks to `to` (or, standing, turns) facing `aim`.
/// The weapon read here can name a gun handed over this very frame and not
/// yet held, so a caller that knows better (the stand-in) checks first.
pub fn go_aiming(m: &Mod, ped: Guid, to: Vector3, aim: Vector3, speed: f32, near: f32) -> Option<()> {
    let held = weapon(m, ped);
    if held == 0 || held == UNARMED {
        return go_facing(m, ped, to, aim, speed);
    }
    let args = Args::new().guid(ped).vector(to).vector(aim).float(speed).float(near).int(1).int(16).int(0).u64(0).u64(0);
    nat!(m, TASK_GO_TO_COORD_WHILE_AIMING_AT_COORD, &args).map(|_| ())
}

/// `TASK_JUMP(ped)`: the ped alone in this build.
pub fn jump(m: &Mod, ped: Guid) -> bool {
    nat!(m, TASK_JUMP, &Args::new().guid(ped)).is_some()
}

/// `TASK_CLIMB(ped, true)`: a climb or vault.
pub fn climb(m: &Mod, ped: Guid) -> bool {
    nat!(m, TASK_CLIMB, &Args::new().guid(ped).bool(true)).is_some()
}

/// Kneels `ped` for `ms` (`TASK_DUCK`).
pub fn duck(m: &Mod, ped: Guid, ms: i32) {
    nat!(m, TASK_DUCK, &Args::new().guid(ped).int(ms));
}

pub fn health(m: &Mod, entity: Guid) -> Option<i32> {
    nat!(m, GET_ENTITY_HEALTH, &Args::new().guid(entity)).map(|r| r.int())
}

pub fn max_health(m: &Mod, entity: Guid) -> Option<i32> {
    nat!(m, GET_ENTITY_MAX_HEALTH, &Args::new().guid(entity).int(0)).map(|r| r.int()).filter(|h| *h > 0)
}

/// `SET_ENTITY_HEALTH(entity, health, no killer, false, 0)`.
pub fn set_health(m: &Mod, entity: Guid, health: i32) {
    nat!(m, SET_ENTITY_HEALTH, &Args::new().guid(entity).int(health).guid(Guid::NONE).bool(false).int(0));
}

/// Takes `amount` off `ped`'s health as a hit with `weapon`
/// (`APPLY_DAMAGE_TO_PED`, which also makes the game's damage event).
pub fn apply_damage(m: &Mod, ped: Guid, amount: i32, weapon: u32) {
    apply_damage_from(m, ped, amount, weapon, Guid::NONE);
}

pub fn apply_damage_from(m: &Mod, ped: Guid, amount: i32, weapon: u32, source: Guid) {
    let weapon = if weapon == 0 { -1 } else { weapon as i32 };
    nat!(m, APPLY_DAMAGE_TO_PED, &Args::new().guid(ped).int(amount).int(-1).guid(source).bool(false).int(weapon));
}

pub fn relationship_group(m: &Mod, ped: Guid) -> Option<u32> {
    if !m.native_exists(n::GET_PED_RELATIONSHIP_GROUP_HASH) || !m.native_exists(n::SET_PED_RELATIONSHIP_GROUP_HASH) {
        return None;
    }
    nat!(m, GET_PED_RELATIONSHIP_GROUP_HASH, &Args::new().guid(ped)).map(|r| r.uint()).filter(|&g| g != 0)
}

pub fn set_relationship_group(m: &Mod, ped: Guid, group: u32) {
    nat!(m, SET_PED_RELATIONSHIP_GROUP_HASH, &Args::new().guid(ped).int(group as i32));
}

/// Whether `victim` was hurt by `by` since its damage was last cleared.
pub fn damaged_by(m: &Mod, victim: Guid, by: Guid) -> bool {
    nat!(m, HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY, &Args::new().guid(victim).guid(by).bool(true).bool(true)).is_some_and(|r| r.bool())
}

pub fn clear_damage(m: &Mod, entity: Guid) {
    nat!(m, CLEAR_ENTITY_LAST_DAMAGE_ENTITY, &Args::new().guid(entity));
}

pub fn freeze(m: &Mod, entity: Guid, on: bool) {
    nat!(m, FREEZE_ENTITY_POSITION, &Args::new().guid(entity).bool(on));
}

// ---- Vehicles: doors, engine, body, siren, seats.

/// The doors a vehicle can have here.
pub const DOORS: u8 = 6;

/// Which of `vehicle`'s doors are open, a bit each. An answer that can't be
/// a ratio (not finite, or well past 0 to 1) is taken for a shut door.
pub fn open_doors(m: &Mod, vehicle: Guid) -> u8 {
    (0..DOORS).fold(0, |mask, door| {
        let ratio = door_ratio(m, vehicle, door).unwrap_or(0.0);
        if ratio.is_finite() && ratio > 0.1 && ratio <= 1.01 { mask | 1 << door } else { mask }
    })
}

/// `_GET_VEHICLE_DOOR_ANGLE_RATIO` of one door, as the game answers it
/// (unchecked: see `crowd::acts::door_ratio_sane`); `None` when the call
/// did not run.
pub fn door_ratio(m: &Mod, vehicle: Guid, door: u8) -> Option<f32> {
    nat!(m, _GET_VEHICLE_DOOR_ANGLE_RATIO, &Args::new().guid(vehicle).int(door.into())).map(|r| r.float())
}

pub fn set_door(m: &Mod, vehicle: Guid, door: u8, open: bool) {
    let args = Args::new().guid(vehicle).int(door.into()).bool(false);
    if open {
        nat!(m, SET_VEHICLE_DOOR_OPEN, &args.bool(false));
    } else {
        nat!(m, SET_VEHICLE_DOOR_SHUT, &args);
    }
}

pub fn engine_running(m: &Mod, vehicle: Guid) -> bool {
    nat!(m, _GET_IS_VEHICLE_ENGINE_RUNNING, &Args::new().guid(vehicle)).is_some_and(|r| r.bool())
}

/// The last argument stops a seated driver starting it again.
pub fn set_engine(m: &Mod, vehicle: Guid, on: bool) {
    nat!(m, SET_VEHICLE_ENGINE_ON, &Args::new().guid(vehicle).bool(on).bool(true).bool(!on));
}

/// The engine off, as [`set_engine`] leaves it, but free to be started
/// again by whoever sits at the wheel.
pub fn allow_engine_start(m: &Mod, vehicle: Guid) {
    nat!(m, SET_VEHICLE_ENGINE_ON, &Args::new().guid(vehicle).bool(false).bool(true).bool(false));
}

/// `BRING_VEHICLE_TO_HALT(vehicle, stopping distance m, seconds, false, false)`.
pub fn halt(m: &Mod, vehicle: Guid, distance: f32, secs: i32) {
    nat!(m, BRING_VEHICLE_TO_HALT, &Args::new().guid(vehicle).float(distance).int(secs).bool(false).bool(false));
}

/// Brings the dead local player back at `at` (`NETWORK_RESURRECT_LOCAL_PLAYER`;
/// works without a network session, heading in radians: see TESTED.md).
pub fn resurrect(m: &Mod, at: Vector3, heading_degrees: f32) -> bool {
    let args = Args::new().vector(at).float(heading_degrees.to_radians()).int(0).int(0).vector(Vector3::new(0.0, 0.0, 0.0)).bool(false);
    nat!(m, NETWORK_RESURRECT_LOCAL_PLAYER, &args).is_some()
}

/// 0 to 1, as the game reads it back (0.2 + 0.8 of what was set).
pub fn body(m: &Mod, vehicle: Guid) -> Option<f32> {
    nat!(m, GET_VEHICLE_BODY_HEALTH, &Args::new().guid(vehicle)).map(|r| r.float()).filter(|b| b.is_finite())
}

/// Brings a copy's body to `read`, a value read from the other game.
pub fn set_body(m: &Mod, vehicle: Guid, read: f32) {
    let set = ((read - 0.2) / 0.8).clamp(0.0, 1.0);
    nat!(m, SET_VEHICLE_BODY_HEALTH, &Args::new().guid(vehicle).float(set));
}

/// Not live-tested (laid out from IDA).
pub fn siren_on(m: &Mod, vehicle: Guid) -> bool {
    nat!(m, IS_VEHICLE_SIREN_ON, &Args::new().guid(vehicle)).is_some_and(|r| r.bool())
}

/// The kind `_GET_ENTITIES_NEAR_POINT` lists: 1 people, 2 vehicles, 3
/// objects; 0 lists nothing at all. It stops at 256 items.
pub const LIST_OBJECTS: i32 = 3;

/// Item `i` of an item set of objects. The set gives a number, which is no
/// entity id until the second call makes it one.
pub fn listed_object(m: &Mod, set: i32, i: i32) -> Option<Guid> {
    let item = nat!(m, GET_INDEXED_ITEM_IN_ITEMSET, &Args::new().int(i).int(set))?.int();
    if item == 0 {
        return None;
    }
    nat!(m, _GET_OBJECT_FROM_INDEXED_ITEM, &Args::new().int(item)).map(|r| r.guid()).filter(|g| g.is_some())
}

/// The lights bit, and the siren's own state (0 off, 1 to 5 its sounds),
/// which is the one [`siren_on`] reads.
pub fn set_siren(m: &Mod, vehicle: Guid, on: bool) {
    nat!(m, SET_VEHICLE_SIREN, &Args::new().guid(vehicle).bool(on));
    nat!(m, _SET_EMERGENCY_VEHICLE_SIREN_STATE, &Args::new().guid(vehicle).int(i32::from(on)).int(0).int(0));
}

/// Passenger seats `vehicle` has (not counting the driver's).
pub fn passenger_seats(m: &Mod, vehicle: Guid) -> i32 {
    nat!(m, GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS, &Args::new().guid(vehicle)).map_or(1, |r| r.int()).clamp(0, 15)
}

/// An unavailable seat query is never evidence of vacancy.
pub fn seat_empty(m: &Mod, vehicle: Guid, seat: i32) -> bool {
    nat!(m, GET_PED_IN_VEHICLE_SEAT, &Args::new().guid(vehicle).int(seat))
        .is_some_and(|r| !r.guid().is_some())
}

pub fn vehicle_alive(m: &Mod, car: Guid) -> bool {
    nat!(m, IS_ENTITY_DEAD, &Args::new().guid(car)).is_some_and(|r| !r.bool())
}

pub fn upright(m: &Mod, car: Guid) -> bool {
    rotation(m, car).is_some_and(|r| r.x.abs() < 55.0 && r.y.abs() < 55.0)
}

pub fn ejected(m: &Mod, ped: Guid) -> bool {
    nat!(m, IS_PED_RAGDOLL, &Args::new().guid(ped)).is_none_or(|r| r.bool())
}

pub fn boarding_safe(m: &Mod, vehicle: Guid) -> bool {
    rotation(m, vehicle).is_some_and(|r| r.x.abs() <= 35.0 && r.y.abs() <= 35.0)
        && velocity(m, vehicle).is_some_and(|v| v.x.hypot(v.y).hypot(v.z) <= 1.5)
        && vehicle_alive(m, vehicle)
}

/// The first passenger seat nobody sits in.
pub fn free_passenger_seat(m: &Mod, vehicle: Guid) -> Option<i32> {
    let seats = nat!(m, GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS, &Args::new().guid(vehicle))?.int();
    if !(1..=15).contains(&seats) { return None; }
    (0..seats).find(|&seat| seat_empty(m, vehicle, seat))
}

/// One bounded task. Never warp the player into a stale seat on timeout.
pub fn board(m: &Mod, ped: Guid, vehicle: Guid, seat: i32) -> bool {
    seat >= 0 && seat_empty(m, vehicle, seat) &&
        nat!(m, TASK_ENTER_VEHICLE, &Args::new().guid(ped).guid(vehicle).int(3500).int(seat).float(1.0).int(1)).is_some()
}

/// Limit the replica animation so an interrupted entry cannot keep walking
/// towards a car after the peer cancels.
pub fn board_replica(m: &Mod, ped: Guid, car: Guid, seat: i8) -> bool {
    #[cfg(wingvin)]
    if crate::runtime::wingvin() && !crate::wingvin::seat_free(m, car, i32::from(seat)) { return false; }
    nat!(m, TASK_ENTER_VEHICLE, &Args::new().guid(ped).guid(car).int(3000).int(i32::from(seat)).float(1.0).int(1)).is_some()
}

/// `TASK_LEAVE_VEHICLE(ped, vehicle, 0, none, 0, 0)`.
pub fn leave_vehicle(m: &Mod, ped: Guid, vehicle: Guid) {
    nat!(m, TASK_LEAVE_VEHICLE, &Args::new().guid(ped).guid(vehicle).int(0).guid(Guid::NONE).u64(0).int(0));
}

/// Only `driver` may take the driver's seat: someone getting in beside a
/// stand-in is sent to a passenger seat instead of pulling it out.
pub fn set_exclusive_driver(m: &Mod, vehicle: Guid, driver: Guid) -> bool {
    nat!(m, SET_VEHICLE_EXCLUSIVE_DRIVER, &Args::new().guid(vehicle).guid(driver).int(0)).is_some()
}

// ---- The police, the map, money.

/// Police stars on the player's `ped`.
pub fn wanted(m: &Mod, ped: Guid) -> Option<u8> {
    nat!(m, GET_PLAYER_WANTED_LEVEL, &Args::new().guid(ped)).map(|r| r.int().clamp(0, 10) as u8)
}

/// `(player, stars)`, unnamed in the lists (docs/game-map-notes.md): files a
/// crime big enough for that many stars, on top of what the player has.
/// `REPORT_POLICE_SPOTTED_PLAYER` gives a player without stars none.
pub(crate) const SET_PLAYER_WANTED_LEVEL: u64 = 0x88C9_7E5E_37D8_2C5F;

/// Raises `ped`'s wanted level to `stars` (at least one: [`clear_wanted`]
/// takes them away).
pub fn raise_wanted(m: &Mod, ped: Guid, stars: u8) {
    call(m, SET_PLAYER_WANTED_LEVEL, "SET_PLAYER_WANTED_LEVEL", &Args::new().guid(ped).int(i32::from(stars.clamp(1, 5))));
}

pub fn clear_wanted(m: &Mod, ped: Guid) {
    nat!(m, CLEAR_PLAYER_WANTED_LEVEL, &Args::new().guid(ped));
}

/// Where this player's map waypoint is, if one is set.
pub fn waypoint(m: &Mod) -> Option<Vector3> {
    if !nat!(m, IS_WAYPOINT_ACTIVE, &Args::new()).is_some_and(|r| r.bool()) {
        return None;
    }
    nat!(m, _GET_WAYPOINT_COORDS, &Args::new()).map(|r| r.vector()).filter(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite() && v.x.abs() < 100_000.0 && v.y.abs() < 100_000.0)
}

/// The money on `ped`; `None` unread or implausible.
pub fn money(m: &Mod, ped: Guid) -> Option<i64> {
    let raw = nat!(m, GET_PED_MONEY, &Args::new().guid(ped))?.0[0];
    let v = i64::from(raw as u32 as i32);
    (0..=2_000_000_000).contains(&v).then_some(v)
}

pub fn set_money(m: &Mod, ped: Guid, amount: i64) {
    nat!(m, SET_PED_MONEY, &Args::new().guid(ped).int(amount.clamp(0, i64::from(i32::MAX)) as i32));
}

/// A map marker: `BLIP_ADD_FOR_COORDS` with the pause map's companion style
/// and a blue dot on top, as SixM's player markers.
const BLIP_STYLE: u32 = 0x1936_5607;
const BLIP_LOOK: u32 = 0xfaab_68a9;
/// `(handle, text)`: the label shown when the marker is pointed at.
const SET_BLIP_LABEL: u64 = 0x6D50_6409_F43F_5177;

pub fn add_blip(m: &Mod, at: Vector3, blue: bool) -> Option<i32> {
    let h = nat!(m, BLIP_ADD_FOR_COORDS, &Args::new().int(BLIP_STYLE as i32).vector(at))?.int();
    if h == 0 || !blip_exists(m, h) {
        return None;
    }
    if blue {
        nat!(m, BLIP_ADD_MODIFIER, &Args::new().int(h).int(BLIP_LOOK as i32));
    }
    Some(h)
}

pub fn blip_exists(m: &Mod, handle: i32) -> bool {
    nat!(m, DOES_BLIP_EXIST, &Args::new().int(handle)).is_some_and(|r| r.bool())
}

pub fn move_blip(m: &Mod, handle: i32, to: Vector3) {
    nat!(m, SET_BLIP_COORDS, &Args::new().int(handle).vector(to));
}

pub fn remove_blip(m: &Mod, handle: i32) {
    if blip_exists(m, handle) {
        // The title clears a writable 32-bit handle.
        let mut h = handle;
        nat!(m, REMOVE_BLIP, &Args::new().ptr(&mut h));
    }
}

/// The text object the label native reads: at +18h a provider whose
/// fourth method gives the C string (SixM, `playerblips.rs`).
#[repr(C)]
struct LabelProvider {
    methods: *const [usize; 4],
    text: *const std::ffi::c_char,
}

extern "system" fn provided(this: *const LabelProvider, _: u64) -> *const std::ffi::c_char {
    // SAFETY: the title calls it with the provider `label_blip` gave it.
    unsafe { (*this).text }
}

/// Names a marker. The title reads `~` and `<` as markup: they are dropped.
pub fn label_blip(m: &Mod, handle: i32, text: &str) {
    let clean: String = text.chars().filter(|c| !c.is_control() && !matches!(c, '~' | '<' | '>')).take(40).collect();
    let Ok(text) = std::ffi::CString::new(clean) else { return };
    let methods = [0, 0, 0, provided as *const () as usize];
    let provider = LabelProvider { methods: &methods, text: text.as_ptr() };
    let mut object = [0u64, 0, 0, &raw const provider as u64];
    call(m, SET_BLIP_LABEL, "SET_BLIP_LABEL", &Args::new().int(handle).ptr(object.as_mut_ptr()));
}

/// Where `at` lands on the screen (0 to 1 each way), if in front of the
/// camera and not at its edge.
pub fn screen_point(m: &Mod, at: Vector3) -> Option<(f32, f32)> {
    let (mut x, mut y) = (f32::NAN, f32::NAN);
    let seen = nat!(m, GET_SCREEN_COORD_FROM_WORLD_COORD, &Args::new().vector(at).ptr(&mut x).ptr(&mut y)).is_some_and(|r| r.bool());
    (seen && (0.02..=0.98).contains(&x) && (0.02..=0.98).contains(&y)).then_some((x, y))
}

/// On screen and not behind something.
pub fn in_sight(m: &Mod, entity: Guid) -> bool {
    nat!(m, IS_ENTITY_ON_SCREEN, &Args::new().guid(entity)).is_some_and(|r| r.bool()) && nat!(m, IS_ENTITY_OCCLUDED, &Args::new().guid(entity)).is_some_and(|r| !r.bool())
}

/// The way `heading_degrees` faces: (-sin h, cos h).
pub fn forward(heading_degrees: f32) -> (f32, f32) {
    let r = heading_degrees.to_radians();
    (-r.sin(), r.cos())
}

pub fn flat_distance(a: Vector3, b: Vector3) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_face_their_point() {
        let o = Vector3::new(0.0, 0.0, 0.0);
        for (x, y, h) in [(0.0, 1.0, 0.0), (-1.0, 0.0, 90.0), (0.0, -1.0, 180.0), (1.0, 0.0, 270.0)] {
            let got = heading_towards(o, Vector3::new(x, y, 0.0));
            assert!((got - h).abs() < 1e-3, "({x}, {y}): {got}, not {h}");
        }
    }

    #[test]
    fn create_ped_takes_fourteen_slots_ending_in_the_id_box() {
        let args = ped_args(JASON, Vector3::new(1.0, 2.0, 3.0), 90.0);
        assert_eq!(args.slots().len(), 14);
        assert_eq!(args.slots()[0], JASON);
        assert_eq!(args.slots()[13], ID_BOX);
    }

    #[test]
    fn packed_writes_at_byte_offsets_and_ignores_overruns() {
        let mut s = Packed::new(2);
        s.i32(0, -1).f32(4, 1.0).u64(16, 5);
        let args = s.onto(Args::new());
        assert_eq!(args.slots().len(), 2);
        assert_eq!(args.slots()[0] & 0xffff_ffff, 0xffff_ffff);
        assert_eq!((args.slots()[0] >> 32) as u32, 1.0f32.to_bits());
        assert_eq!(args.slots()[1], 0);
    }

    #[test]
    fn the_nearest_safe_spot_wins_whatever_the_order() {
        let at = Vector3::new(0.0, 0.0, 0.0);
        let spots = [Vector3::new(6.3, 0.0, 0.0), Vector3::new(0.0, 5.2, 0.0), Vector3::new(9.8, 0.0, 0.0)];
        let got = nearest(at, spots.into_iter()).unwrap();
        assert_eq!((got.x, got.y), (0.0, 5.2));
        assert!(nearest(at, std::iter::empty()).is_none());
    }

    #[test]
    fn north_is_plus_y_and_ninety_degrees_is_west() {
        let (x, y) = forward(0.0);
        assert!(x.abs() < 1e-6 && (y - 1.0).abs() < 1e-6);
        let (x, y) = forward(90.0);
        assert!((x + 1.0).abs() < 1e-6 && y.abs() < 1e-6);
    }
}
