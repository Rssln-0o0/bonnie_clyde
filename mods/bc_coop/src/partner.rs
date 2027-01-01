//! The other player's stand-in: a ped of their model (Jason or Lucia) that
//! this game spawns and steers after the states their game sends, and a
//! copy of their car while they drive.
//!
//! The approach is SixM's (`mods/sixm/src/puppets.rs`, `walk.rs`,
//! `combat.rs`, GPL-3.0-or-later): spawn it, find the new ped by place and
//! model, keep it obedient, walk it with go-to tasks toward where the player
//! is heading and snap it into place when it falls too far behind. On top:
//! their gait, jumps and climbs, the weapon in their hand, their aim and
//! their shots (seen and heard, never hurting anyone here), their death, and
//! kneeling while they are down.
//!
//! Cars: a copy of theirs follows theirs, with its doors, engine, body and
//! siren. When they sit beside you in your own car, their stand-in sits in
//! your car (no copy); when you sit in the copy of theirs, you ride along.
//! Seats can change hands (see `wheel.rs`): when they take the wheel of the
//! car you sit in, their stand-in drives it and it is moved after them like
//! a copy; when you take the wheel of the copy of theirs, it becomes yours.
//!
//! When the link drops, the stand-in can be held where it is (frozen, not
//! hurt, no orders) until they are back ([`Partner::hold`]).

use std::time::{Duration, Instant};

use coop_net::{PlayerState, Role, Rules, Vehicle, flags};
use larp_mod_api::{Guid, Mod, Vector3};

use crate::debug::{self, dlog};
use crate::world::{self, Spawned};

/// How long a spawned ped or car has to turn up before it is asked for again.
/// Written in the data folder just before `CLONE_PED`, and removed once
/// the game has lived on [`CLONE_SURVIVED`] after it. Found at the next
/// copy, it means the copy crashed the game: it becomes [`CLONE_CRASHED`],
/// and the player is not copied again while that file is there.
const CLONE_MARK: &str = "clone_pending.txt";
const CLONE_CRASHED: &str = "clone_crashed.txt";
const CLONE_SURVIVED: Duration = Duration::from_secs(10);
/// The same for the game's own `CREATE_PED` under ViceHook (see
/// [`world::create_ped`]): found at the next stand-in, spawnPed is used.
const CREATE_MARK: &str = "create_ped_pending.txt";
const CREATE_CRASHED: &str = "create_ped_crashed.txt";

/// Whether `CREATE_PED` under ViceHook crashed the game before (as for
/// [`clone_crashed_before`]).
fn create_crashed_before() -> bool {
    let dir = crate::vicehook::data_folder();
    let crashed = dir.join(CREATE_CRASHED);
    let mark = dir.join(CREATE_MARK);
    if mark.exists() {
        let _ = std::fs::rename(&mark, &crashed);
    }
    crashed.exists()
}

/// How long the phone must be away before the player is copied.
const PHONE_SETTLE: Duration = Duration::from_secs(3);

fn write_clone_mark() -> Instant {
    let path = crate::vicehook::data_folder().join(CLONE_MARK);
    let _ = std::fs::write(&path, "CLONE_PED was called and the game had not yet lived on 10 s after it\n");
    Instant::now()
}

fn clear_clone_mark(marked: Option<Instant>) {
    if marked.is_some() {
        let _ = std::fs::remove_file(crate::vicehook::data_folder().join(CLONE_MARK));
    }
}

/// Whether a copy crashed the game before: a mark left by an earlier run
/// (turned into [`CLONE_CRASHED`] here), or that file already.
fn clone_crashed_before() -> bool {
    let dir = crate::vicehook::data_folder();
    let crashed = dir.join(CLONE_CRASHED);
    let mark = dir.join(CLONE_MARK);
    if mark.exists() {
        let _ = std::fs::rename(&mark, &crashed);
    }
    crashed.exists()
}

/// How long after the join the first stand-in is made.
const FIRST_STAND_IN_DELAY: Duration = Duration::from_secs(3);
const FIND_FOR: Duration = Duration::from_secs(3);
/// How long after a failed spawn before trying again.
const RETRY_AFTER: Duration = Duration::from_secs(3);
/// Radius in which a requested entity is looked for (m).
const FIND_RADIUS: f32 = 4.0;
/// States older than this: the stand-in stands still.
const STALE: Duration = Duration::from_secs(2);
/// States older than this: the stand-in is held where it is.
const GONE: Duration = Duration::from_secs(15);
/// On foot, further than this from where it should be: put it there (m).
const SNAP_M: f32 = 6.0;
const SNAP_Z_M: f32 = 3.0;
/// A car further than this from where it should be: put it there (m), or
/// further at speed: [`CAR_SNAP_S`] seconds of their travel.
const CAR_SNAP_M: f32 = 10.0;
const CAR_SNAP_S: f32 = 0.6;
/// The most a car copy is pushed beyond their velocity to close a gap (m/s).
const CAR_PULL_MAX: f32 = 8.0;
/// Their state is played this far ahead at most (s): an older one is not
/// guessed further.
pub const PREDICT_MAX_S: f32 = 0.5;
/// A state is sampled up to this long before it is sent (half the 50 ms
/// sampling gap).
pub const SAMPLE_DELAY_S: f32 = 0.025;
/// How far ahead (s) the stand-in aims along the player's velocity.
const LEAD_S: f32 = 1.2;
const MAX_LEAD_M: f32 = 2.5;
/// Above this horizontal speed the player counts as moving (m/s).
const MOVING_MPS: f32 = 0.35;
/// Standing, further than this from the spot: walk to it (m).
const ARRIVE_M: f32 = 0.6;
/// Standing, turned more than this from the player: turn (degrees).
const TURN_DEG: f32 = 25.0;
/// The least time between two go-to orders, and the target move that
/// warrants a new one sooner.
pub const ORDER_EVERY: Duration = Duration::from_millis(250);
const ORDER_MOVE_M: f32 = 1.5;
/// Seat changes are tried at most this often.
const SEAT_EVERY: Duration = Duration::from_secs(1);
/// After a jump or climb, no go-to orders for this long: one given in the
/// air cuts the jump short (SixM).
pub const AIRBORNE: Duration = Duration::from_millis(1200);
/// How often a missing weapon is asked for again, and how many times.
const EQUIP_EVERY: Duration = Duration::from_millis(300);
const EQUIP_TRIES: u32 = 20;
/// How long a real gun must have been in the stand-in's hand before it may
/// aim: the aiming task on a ped without one crashes the game (see
/// `world::go_aiming`).
const ARMED_FOR: Duration = Duration::from_millis(500);
/// Shots drawn from one state at most (a burst from an automatic).
const MAX_SHOTS: u8 = 6;

fn replay_count(s: &PlayerState, held: u32) -> u8 {
    if held == 0 || held == world::UNARMED || held != s.weapon || s.suppressed
        || s.dead || s.scene || s.has(flags::DOWNED) || s.has(flags::SPECTATING)
        || s.has(flags::RELOADING) || s.aim.is_none()
    {
        return 0;
    }
    s.shots.min(MAX_SHOTS)
}

/// A reload may span several snapshots. Wait for equip confirmation, then
/// ask once. A rejected request must not restart the task every frame.
#[derive(Default)]
struct Reload {
    attempted: Option<u32>,
    active: bool,
}

impl Reload {
    fn request(&mut self, s: &PlayerState, armed: bool) -> bool {
        if !s.has(flags::RELOADING) || s.dead || s.scene || s.has(flags::DOWNED)
            || s.has(flags::SPECTATING) || s.weapon == 0 || s.weapon == world::UNARMED
        {
            *self = Self::default();
            return false;
        }
        if self.attempted != Some(s.weapon) {
            self.active = false;
            if armed {
                self.attempted = Some(s.weapon);
                return true;
            }
        }
        false
    }
}
/// Their car within this of yours, same model, them in a passenger seat:
/// they are riding in yours (m).
const RIDE_MATCH_M: f32 = 8.0;
/// Once riding: how far behind (s) their reported place may run, and the
/// most it may be off (m). At 40 m/s their place was seen 8 m and more
/// behind the car.
const RIDE_LAG_S: f32 = 0.75;
const RIDE_KEEP_MAX_M: f32 = 45.0;
/// How often a copy's doors, engine, body and siren are put right again.
const LOOKS_EVERY: Duration = Duration::from_secs(3);
/// While they are down, the stand-in kneels again this often.
const KNEEL_EVERY: Duration = Duration::from_millis(1400);
/// Both games may put their own player at the wheel of the same car for
/// this long (a driver swap under way: one player has moved over, the
/// other's state has not caught up) before a copy of theirs is made after
/// all.
const CLAIM_GRACE: Duration = Duration::from_secs(6);

/// What the on-foot stand-in should do this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    /// Put it exactly there.
    Snap { at: Vector3, heading: f32 },
    /// Walk, run or sprint there (`speed` 1, 2 or 3).
    Go { to: Vector3, speed: f32, heading: Option<f32> },
    /// Go to `to` with the weapon raised at `at`; standing still, `to` is
    /// out of reach above them ([`world::STAND`]) so the task holds.
    Aim { to: Vector3, at: Vector3, speed: f32 },
    /// Turn on the spot.
    Turn(f32),
    /// Nothing to do.
    Hold,
}

/// The go-to speed for a player moving at `mps`: walk, run or sprint.
pub fn gait(mps: f32) -> f32 {
    if mps < 2.2 {
        1.0
    } else if mps < 5.2 {
        2.0
    } else {
        3.0
    }
}

/// Their gait as their game says it, else from their speed.
pub fn gait_of(s: &PlayerState, mps: f32) -> f32 {
    if s.has(flags::SPRINTING) {
        3.0
    } else if s.has(flags::RUNNING) {
        2.0
    } else if s.has(flags::WALKING) {
        1.0
    } else {
        gait(mps)
    }
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

fn angle_between(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

const FOOT_FRESH: Duration = Duration::from_millis(350);
const MAX_DRIFT: f32 = 8.5;

#[derive(Default)]
struct Pursuit {
    last: Option<(u32, Instant)>,
    anchor: Option<(Instant, Vector3, Vector3, Vector3)>,
    pace: u8,
    beyond: Option<Instant>,
    correction: Option<Instant>,
}

impl Pursuit {
    fn corrected(&mut self, now: Instant, totals: &mut Counts) {
        // Keep the sample clock across corrections. Count only active playback.
        if self.last.is_some() {
            totals.foot_corrections += 1;
            if self.correction.is_some_and(|t| now.saturating_duration_since(t) <= Duration::from_secs(5)) {
                totals.foot_repeats += 1;
            }
            self.correction = Some(now);
        }
        self.anchor = None;
        self.pace = 0;
        self.beyond = None;
    }

    // Infer an unobstructed run from actual forward travel. Re-rendering
    // the same packet cannot prove progress or extend the grace period.
    fn observe(&mut self, now: Instant, at: Vector3, s: &PlayerState,
        sample: Option<(&PlayerState, u32)>, totals: &mut Counts) -> u8 {
        let Some((raw, seq)) = sample else {
            *self = Self::default();
            return 0;
        };
        let target = v3(s.pos);
        let gap = world::flat_distance(at, target);
        let raw_gap = world::flat_distance(at, v3(raw.pos));
        let fresh = self.last.is_none_or(|(prev, _)| seq != prev);
        if fresh {
            if let Some((_, when)) = self.last {
                let elapsed = now.saturating_duration_since(when);
                if elapsed <= FOOT_FRESH {
                    totals.foot_active += elapsed;
                } else {
                    *self = Self::default();
                }
            }
            self.last = Some((seq, now));
            totals.foot_samples += 1;
            totals.foot_raw_over += u64::from(raw_gap > SNAP_M);
            totals.foot_render_over += u64::from(gap > SNAP_M);
        }
        let speed = s.vel[0].hypot(s.vel[1]);
        let forward = |v: Vector3| (v.x * s.vel[0] + v.y * s.vel[1]) / speed.max(MOVING_MPS);
        let ordinary = |p: &PlayerState| !p.dead && !p.scene && p.vehicle.is_none()
            && !p.has(flags::AIMING | flags::SHOOTING | flags::RELOADING | flags::MELEE
                | flags::CLIMBING | flags::JUMPING | flags::FALLING | flags::RAGDOLL
                | flags::SWIMMING | flags::DIVING | flags::DOWNED | flags::SPECTATING);
        if !ordinary(raw) || !ordinary(s) || speed <= MOVING_MPS
            || forward(v3(raw.vel)) <= MOVING_MPS || (target.z - at.z).abs() > 1.25
            || gap.max(raw_gap) > MAX_DRIFT || world::flat_distance(v3(raw.pos), target) > 2.0
            || forward(Vector3::new(target.x - at.x, target.y - at.y, 0.)) < gap * 0.85 {
            self.anchor = None;
            self.pace = 0;
            self.beyond = None;
            return 0;
        }
        if gap > SNAP_M {
            if now.saturating_duration_since(*self.beyond.get_or_insert(now)) >= Duration::from_millis(900) {
                self.pace = 0;
                return 0;
            }
        } else if gap < 5.5 {
            self.beyond = None;
        }
        if gap < 1.5 { self.pace = 0; }
        if !fresh { return self.pace; }
        let next = (now, at, v3(raw.pos), v3(s.vel));
        let Some((when, was, src, vel)) = self.anchor else {
            self.anchor = Some(next);
            return 0;
        };
        let dt = now.saturating_duration_since(when).as_secs_f32();
        let travel = |a: Vector3, b: Vector3| forward(Vector3::new(b.x-a.x, b.y-a.y, 0.));
        if dt > 0.4 || forward(vel) < 0.85 * vel.x.hypot(vel.y)
            || world::flat_distance(src, v3(raw.pos)) > 1.0 + dt * 12.0 {
            self.anchor = Some(next);
            self.pace = 0;
        } else if dt >= 0.12 {
            self.anchor = Some(next);
            let progress = travel(was, at);
            totals.foot_progress_m += progress.max(0.);
            let previous = self.pace;
            self.pace = if progress < dt * 0.5 || travel(src, v3(raw.pos)) < dt * 0.35 {
                0
            } else if gap >= 4.5 || (gap >= 3.5 && previous == 3) {
                3
            } else if gap >= 2.5 || (gap >= 1.5 && previous > 0) {
                2
            } else {
                0
            };
            totals.foot_catchups += u64::from(previous == 0 && self.pace > 0);
        }
        self.pace
    }
}

/// Decides the on-foot order from where the stand-in is and the player's
/// latest state. Pure, so it is tested without the game.
pub fn foot_order(ped_at: Vector3, ped_heading: f32, s: &PlayerState) -> Order {
    paced_order(ped_at, ped_heading, s, 0)
}

fn paced_order(ped_at: Vector3, ped_heading: f32, s: &PlayerState, pace: u8) -> Order {
    let at = v3(s.pos);
    let vel = v3(s.vel);
    let flat_speed = (vel.x * vel.x + vel.y * vel.y).sqrt();
    let limit = if pace > 0 { MAX_DRIFT } else { SNAP_M };
    if world::flat_distance(ped_at, at) > limit || (ped_at.z - at.z).abs() > SNAP_Z_M {
        return Order::Snap { at, heading: s.heading };
    }
    let moving = flat_speed > MOVING_MPS;
    // Keep the walking target ahead of the task refresh interval. At
    // sprint speed a fixed 1.2 s target could overshoot a corner by 9 m.
    let lead = LEAD_S.min(MAX_LEAD_M / flat_speed.max(MOVING_MPS));
    let ahead = Vector3::new(at.x + vel.x * lead, at.y + vel.y * lead, at.z);
    if let Some(aim) = s.aim.filter(|_| s.has(flags::AIMING) || s.has(flags::SHOOTING)) {
        let (to, speed) = if moving {
            (ahead, gait_of(s, flat_speed).min(2.0))
        } else if world::flat_distance(ped_at, at) > ARRIVE_M {
            (at, 1.0)
        } else {
            (Vector3::new(ped_at.x, ped_at.y, ped_at.z + world::STAND), 1.0)
        };
        return Order::Aim { to, at: v3(aim), speed };
    }
    if moving {
        // Native gait 3 is already a sprint. Never inject velocity into a ped.
        let speed = gait_of(s, flat_speed).max(f32::from(pace));
        return Order::Go { to: ahead, speed, heading: None };
    }
    if world::flat_distance(ped_at, at) > ARRIVE_M {
        let speed = if world::flat_distance(ped_at, at) > 3.0 { 2.0 } else { 1.0 };
        return Order::Go { to: at, speed, heading: Some(s.heading) };
    }
    if angle_between(ped_heading, s.heading) > TURN_DEG {
        return Order::Turn(s.heading);
    }
    Order::Hold
}

/// Whether `order` is new enough, against the last one given `since` ago,
/// to be given: the game's tasks restart when given again, and a ped given
/// the same go-to every frame stutters.
pub fn worth_giving(last: Option<(Duration, Order)>, order: Order) -> bool {
    let moved = |a: Vector3, b: Vector3| world::flat_distance(a, b) > ORDER_MOVE_M || (a.z - b.z).abs() > ORDER_MOVE_M;
    match (last, order) {
        (_, Order::Hold) => false,
        (_, Order::Snap { .. }) => true,
        (None, _) => true,
        (Some((since, Order::Go { to: was, speed: s0, heading: old })), Order::Go { to, speed, heading }) => {
            // Respond to gait transitions promptly without restarting an
            // unchanged movement task on every received frame.
            (old.is_none() && heading.is_some())
                || (since >= Duration::from_millis(100) && (s0 != speed || old.is_some() != heading.is_some()))
                || (since >= ORDER_EVERY && moved(was, to)) || since >= ORDER_EVERY * 4
        }
        (Some((since, Order::Aim { to: was, at: was_at, speed: s0 })), Order::Aim { to, at, speed }) => {
            (since >= ORDER_EVERY && (s0 != speed || moved(was, to) || moved(was_at, at))) || since >= ORDER_EVERY * 8
        }
        (Some((since, _)), _) => since >= ORDER_EVERY,
    }
}

/// Retire the outstanding go-to with one final short walking task. Hold
/// alone leaves the old sprint destination active.
fn settle(last: Option<Order>, next: Order, s: &PlayerState) -> Order {
    if matches!(last, Some(Order::Go { heading: None, .. }))
        && matches!(next, Order::Hold | Order::Turn(_))
        && !s.has(flags::SWIMMING | flags::DIVING | flags::JUMPING | flags::CLIMBING
            | flags::FALLING | flags::RAGDOLL | flags::MELEE | flags::RELOADING | flags::DOWNED)
    {
        Order::Go { to: v3(s.pos), speed: 1.0, heading: Some(s.heading) }
    } else {
        next
    }
}

#[derive(Clone, Copy)]
struct Boarding {
    car: Guid,
    seat: i8,
    start: Instant,
    confirmed: Option<Instant>,
}

impl Boarding {
    fn wait(&mut self, entering: bool, speed: f32, now: Instant) -> bool {
        if speed > 1.5 || now.duration_since(self.start) >= Duration::from_secs(3) {
            return false;
        }
        entering || now.duration_since(*self.confirmed.get_or_insert(now)) < Duration::from_millis(650)
    }
}

/// Whether their car (`theirs`, they in seat `seat`) is the car this
/// player drives (`mine`: its model and place): they ride with us. Their
/// place lags a little behind, so `reach` (see [`ride_reach`]) grows with
/// speed once they ride.
pub fn rides_with_me(theirs: &Vehicle, mine: Option<(u64, Vector3)>, reach: f32) -> bool {
    theirs.seat != -1 && same_car(theirs, mine, reach)
}

/// Whether their car is `mine` (its model and place), whatever the seat.
fn same_car(theirs: &Vehicle, mine: Option<(u64, Vector3)>, reach: f32) -> bool {
    mine.is_some_and(|(model, at)| model == theirs.model && world::flat_distance(at, v3(theirs.pos)) < reach)
}

/// How far their reported place may be from the car they ride in, at
/// `speed` m/s: [`RIDE_MATCH_M`] to start, then their lag at that speed
/// on top, up to [`RIDE_KEEP_MAX_M`].
pub fn ride_reach(riding: bool, speed: f32) -> f32 {
    if riding { (RIDE_MATCH_M + speed.max(0.0) * RIDE_LAG_S).min(RIDE_KEEP_MAX_M) } else { RIDE_MATCH_M }
}

/// How the car they report stands to a car of this player's (the one this
/// player sits in, or just got out of with them still in it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shared {
    /// They sit beside the driver: the stand-in sits in this player's car.
    Ride,
    /// They are at the wheel of it: the stand-in drives this player's car,
    /// which is moved after their state like a copy.
    Drive,
    /// Both games have their own player at the wheel of it: a driver swap
    /// on its way, one state behind the other.
    BothAtWheel,
    /// Another car: a copy of theirs.
    No,
}

/// Whether their car (`theirs`) is the car of this player's described by
/// `mine` (its model and place; `i_drive`: this player is at its wheel),
/// and how they sit in it. `reach` as for [`rides_with_me`].
pub fn shared_car(theirs: &Vehicle, mine: Option<(u64, Vector3)>, i_drive: bool, reach: f32) -> Shared {
    if !same_car(theirs, mine, reach) {
        Shared::No
    } else if rides_with_me(theirs, mine, reach) {
        Shared::Ride
    } else if i_drive {
        Shared::BothAtWheel
    } else {
        Shared::Drive
    }
}

/// Whether this player, in `my_car` at `my_seat`, has taken the wheel of
/// `copy`, the copy of their car: it is this player's car from now on.
pub fn adopts_copy(copy: Option<Guid>, my_car: Option<Guid>, my_seat: Option<i8>) -> bool {
    copy.is_some() && copy == my_car && my_seat == Some(-1)
}

/// The model to show for a player: theirs if this game has it, else the
/// protagonist of their role.
pub fn model_for(m: &Mod, s: &PlayerState, role: Option<Role>) -> u64 {
    let fallback = match role {
        Some(Role::Lucia) => world::LUCIA,
        _ => world::JASON,
    };
    if s.model != 0 && world::model_valid(m, s.model) == Some(true) { s.model } else { fallback }
}

fn unique_spawn(candidates: impl Iterator<Item = Guid>, before: &[Guid], exclude: Option<Guid>) -> Option<Guid> {
    let mut new = candidates.filter(|g| Some(*g) != exclude && !before.contains(g));
    let first = new.next()?;
    new.next().is_none().then_some(first)
}

/// Never choose between two possible spawn results based only on proximity.
fn find_spawn(m: &Mod, at: Vector3, model: u64, before: &[Guid], exclude: Option<Guid>, cars: bool) -> Option<Guid> {
    let list = world::spawn_area(m, at, FIND_RADIUS, cars)?;
    unique_spawn(list.into_iter().filter(|g| world::model_of(m, *g) == Some(model)), before, exclude)
}

fn changed_car(model: u64, instance: u32, next: &Vehicle) -> bool {
    model != next.model || instance != next.instance
}

#[derive(Debug)]
enum Slot {
    Empty,
    /// Asked for; `before` is a same-model entity that was already there, so
    /// it is not mistaken for ours; `made`, the entity when the host made
    /// it at once (ViceHook).
    /// `clone`: a copy of the player (see [`world::clone_ped`]); it turns up
    /// where the player stands, so then `at` is there.
    Asked { model: u64, at: Vector3, since: Instant, before: Option<Guid>, made: Option<Guid>, clone: bool },
    Have { guid: Guid, model: u64 },
    Failed { since: Instant },
}

impl Slot {
    // A queued request has no trustworthy handle until it resolves.
    fn verified(&self, m: &Mod) -> Option<Guid> {
        let (g, model) = match *self {
            Self::Have { guid, model } | Self::Asked { made: Some(guid), model, .. } => (guid, model),
            _ => return None,
        };
        (g.is_some() && world::exists(m, g) && world::model_of(m, g) == Some(model)).then_some(g)
    }

    fn describe(&self) -> String {
        match self {
            Slot::Empty => "none".into(),
            Slot::Asked { model, since, .. } => format!("asked for {model:016x} {:.1} s ago", since.elapsed().as_secs_f32()),
            Slot::Have { guid, model } => format!("{guid} ({model:016x})"),
            Slot::Failed { since } => format!("failed {:.1} s ago", since.elapsed().as_secs_f32()),
        }
    }

    fn guid(&self) -> Option<Guid> {
        if let Slot::Have { guid, .. } = self { Some(*guid) } else { None }
    }
}

/// What the stand-in has done, for the log.
#[derive(Clone, Debug, Default)]
pub struct Counts {
    pub ped_spawns: u64,
    pub ped_spawn_failures: u64,
    pub car_spawns: u64,
    pub car_spawn_failures: u64,
    pub vanished: u64,
    pub snaps: u64,
    pub foot_active: Duration,
    pub foot_corrections: u64,
    pub foot_repeats: u64,
    pub foot_catchups: u64,
    pub foot_raw_over: u64,
    pub foot_render_over: u64,
    pub foot_samples: u64,
    pub foot_progress_m: f32,
    pub unstable_holds: u64,
    pub roll_angles: u64,
    pub car_snaps: u64,
    pub orders: u64,
    pub seat_tries: u64,
    pub deletes: u64,
    pub jumps: u64,
    pub climbs: u64,
    pub shots: u64,
    pub quiet_shots: u64,
    pub skipped_shots: u64,
    pub reloads: u64,
    pub aims: u64,
    pub weapon_changes: u64,
    pub hits_sent: u64,
    pub deaths: u64,
    pub rides: u64,
    /// Times they took the wheel of this player's car.
    pub drives_mine: u64,
    /// Times this player took the wheel of the copy of theirs (kept it).
    pub adopted: u64,
    /// Times the stand-in was held through a dropped link.
    pub holds: u64,
    pub repairs: u64,
    pub retained: u64,
}

/// The copy's details as last put on it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Looks {
    doors: u8,
    engine: bool,
    body: Option<f32>,
    siren: bool,
}

fn body_due(want: Option<f32>, applied: Option<f32>) -> bool {
    want.is_some_and(|b| applied.is_none_or(|was| (was - b).abs() > 0.02))
}


/// A loading transition needs two distinct good network samples. Replaying
/// the last sample at render rate must never count as recovery.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    #[default]
    Open,
    Loading,
    Interrupted,
    Settling(u32),
}

impl Gate {
    fn advance(self, loading: bool, gap: bool, fresh: Option<u32>) -> Self {
        if loading { return Self::Loading; }
        if gap { return Self::Interrupted; }
        match (self, fresh) {
            (Self::Open, _) => Self::Open,
            (Self::Settling(first), Some(seq)) if coop_net::newer(seq, first) => Self::Open,
            (Self::Settling(_), Some(_)) => self,
            (_, Some(seq)) => Self::Settling(seq),
            (_, None) => Self::Interrupted,
        }
    }
}

#[derive(Default)]
struct Lifecycle {
    gate: Gate,
    far: bool,
    interior: Option<(Instant, Guid, bool)>,
    last_check: Option<Instant>,
    next_lookup: Option<Instant>,
    seq: Option<u32>,
    change: Option<(u64, u32)>,
    reunited: bool,
    lost_at: Option<Instant>,
    retries: u32,
}

impl Lifecycle {
    fn distance(&mut self, metres: f32) {
        let was_far = self.far;
        self.far = metres > if was_far { 350.0 } else { 450.0 };
        self.reunited |= was_far && !self.far;
    }

    fn confirm_change(&mut self, model: u64) -> bool {
        let Some(seq) = self.seq else { return false };
        if self.change.is_some_and(|(wanted, first)| wanted == model && coop_net::newer(seq, first)) {
            self.change = None;
            return true;
        }
        self.change = Some((model, seq));
        false
    }

    fn lookup_due(&mut self, now: Instant) -> bool {
        if self.next_lookup.is_some_and(|at| now < at) { return false; }
        self.next_lookup = Some(now + Duration::from_millis(100));
        true
    }

    fn lost(&mut self, now: Instant) {
        self.retries = if self.lost_at.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(10)) {
            (self.retries + 1).min(4)
        } else { 0 };
        self.lost_at = Some(now);
    }

    fn cooling(&self, now: Instant) -> bool {
        self.lost_at.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(250 << self.retries))
    }
}


pub struct Partner {
    stream: Lifecycle,
    before_peds: Vec<Guid>,
    ped: Slot,
    car: Slot,
    copy_instance: u32,
    before_cars: Vec<Guid>,
    left_at: Option<Instant>,
    plate_window: crate::car_style::PlateWindow,
    parked: bool,
    last_order: Option<(Instant, Order)>,
    last_seat_try: Option<Instant>,
    boarding: Option<Boarding>,
    hidden: bool,
    stale: bool,
    /// Waiting for a model to load, and since when (logged once).
    loading: Option<(u64, Instant)>,
    /// Copying the player failed once: plain spawns from then on.
    no_clone: bool,
    /// When the first stand-in of this session was wanted: it is made
    /// [`FIRST_STAND_IN_DELAY`] later, not in the join's own frame.
    first_wanted: Option<Instant>,
    /// When this run wrote [`CLONE_MARK`] before a `CLONE_PED`.
    clone_marked: Option<Instant>,
    /// Last time a device task made cloning unsafe.
    device_seen: Option<Instant>,
    /// The game's `CREATE_PED` under ViceHook failed once (or crashed the
    /// game before): spawnPed from then on.
    no_create: bool,
    /// When this run wrote [`CREATE_MARK`].
    create_marked: Option<Instant>,
    /// The stand-in being made comes from `CREATE_PED` under ViceHook.
    created: bool,
    /// The stand-in came from `CREATE_PED` under ViceHook: it has the
    /// game's own brain, which brakes a car the mod moves unless told to
    /// drive on (see [`world::drive_on`]).
    has_brain: bool,
    /// The car the stand-in was told to drive on in.
    driving_on: Option<Guid>,
    /// Their previous flags, for the moment a jump or climb starts.
    prev_flags: u16,
    motion: FootMotion,
    pursuit: Pursuit,
    /// No go-to orders until then (mid-jump).
    airborne_until: Option<Instant>,
    /// The weapon in the stand-in's hand, and the one being put there.
    weapon_shown: u32,
    equipping: Option<(u32, u32, Instant)>,
    checked_weapon: Option<Instant>,
    reload: Reload,
    /// Since when a real gun is surely in the stand-in's hand (put there and
    /// seen to be); `None` while it is bare-handed or one is on its way.
    armed_since: Option<Instant>,
    /// The stand-in was made by ViceHook's spawnPed (not a copy of the
    /// player): it has no inventory, and a weapon put in its hand crashes
    /// the game (a read of 0 at larp-image+0x558f29b, 2026-12-19: fresh
    /// Jason/Lucia and street peds alike). It is left bare-handed.
    bare: bool,
    bare_logged: bool,
    /// Their death is shown (the stand-in was let die).
    shown_dead: bool,
    last_kneel: Option<Instant>,
    /// Friendly fire: the stand-in can be hurt, and the health it is kept at.
    vulnerable: Option<i32>,
    /// Hits this player landed on the stand-in, for lib to send.
    pub hits: Vec<(i32, u32)>,
    pub npc_hit: Option<(u16, i32)>,
    original_group: Option<u32>,
    /// The copy's details, as last set, and when.
    stability: Stability,
    exclusive: Option<(Guid, Guid)>,
    pub(crate) approved_driver: Option<Guid>,
    looks: Option<(Looks, Instant)>,
    /// They sit in this player's own car.
    riding_mine: bool,
    /// They are at the wheel of this player's own car (it is moved after
    /// their state).
    driving_mine: bool,
    /// The car (this player's) they ride in or drive: still theirs to sit
    /// in once this player gets out, so no copy is made on top of it.
    ride_car: Option<Guid>,
    /// Both games have their player at the wheel of the same car, since
    /// then (see [`CLAIM_GRACE`]), and whether giving up on it was logged.
    claimed: Option<(Instant, bool)>,
    /// The link dropped: the stand-in and the copy wait, frozen, for them
    /// to be back.
    held: bool,
    /// The story's own ped of their character stands for them now (see
    /// `companion.rs`): the stand-in is hidden and given no orders.
    pub stand_aside: bool,
    pub counts: Counts,
}

#[derive(Default)]
struct Stability {
    key: Option<(Guid, u32)>,
    recovering: bool,
    last: Option<u32>,
    stable: u8,
}

impl Stability {
    fn observe(&mut self, key: (Guid, u32), seq: Option<u32>, local_ok: bool, rot: [f32; 3]) -> bool {
        if self.key != Some(key) {
            *self = Self { key: Some(key), ..Self::default() };
        }
        let limit = if self.recovering { 35.0 } else { 55.0 };
        if !local_ok || !rot.iter().all(|n| n.is_finite())
            || rot[0].abs() >= limit || rot[1].abs() >= limit {
            self.recovering = true;
            self.stable = 0;
            self.last = seq;
            return false;
        }
        if self.recovering && seq.is_some() && self.last != seq {
            self.last = seq;
            self.stable += 1;
            self.recovering = self.stable < 3;
        }
        !self.recovering
    }
}

impl Default for Partner {
    fn default() -> Self {
        Partner {
            stream: Lifecycle::default(),
            before_peds: Vec::new(),
            ped: Slot::Empty,
            car: Slot::Empty,
            copy_instance: 0,
            before_cars: Vec::new(),
            left_at: None,
            plate_window: Default::default(),
            parked: false,
            last_order: None,
            last_seat_try: None,
            boarding: None,
            hidden: false,
            stale: false,
            loading: None,
            no_clone: false,
            first_wanted: None,
            clone_marked: None,
            device_seen: None,
            no_create: false,
            create_marked: None,
            created: false,
            has_brain: false,
            driving_on: None,
            prev_flags: 0,
            motion: FootMotion::default(),
            pursuit: Pursuit::default(),
            airborne_until: None,
            weapon_shown: 0,
            equipping: None,
            checked_weapon: None,
            reload: Reload::default(),
            armed_since: None,
            bare: false,
            bare_logged: false,
            shown_dead: false,
            last_kneel: None,
            vulnerable: None,
            hits: Vec::new(),
            npc_hit: None,
            original_group: None,
            stability: Stability::default(),
            exclusive: None,
            approved_driver: None,
            looks: None,
            riding_mine: false,
            driving_mine: false,
            ride_car: None,
            claimed: None,
            held: false,
            stand_aside: false,
            counts: Counts::default(),
        }
    }
}

impl Partner {

    pub fn interior_loading(&mut self, m: &Mod, player: Guid) -> bool {
        if let Some((at, who, loading)) = self.stream.interior
            && who == player && at.elapsed() < Duration::from_millis(250) {
            return loading;
        }
        let loading = world::interior_loading(m, player);
        self.stream.interior = Some((Instant::now(), player, loading));
        loading
    }

    pub fn prepare(&mut self, loading: bool, gap: bool, fresh: Option<u32>, distance: Option<f32>) -> bool {
        let old = self.stream.gate;
        let gate = old.advance(loading, gap, fresh);
        if gate != old {
            dlog!(Info, "partner", "stream {old:?} -> {gate:?}");
            self.stream.change = None;
            self.stream.gate = gate;
            if gate == Gate::Open {
                self.stream.reunited = true;
                self.stream.next_lookup = None;
                // A loading screen must not consume an outstanding spawn's search window.
                for slot in [&mut self.ped, &mut self.car] {
                    if let Slot::Asked { since, .. } = slot { *since = Instant::now(); }
                }
            }
        }
        if fresh.is_none() { self.stream.change = None; }
        self.stream.seq = fresh;
        if gate == Gate::Open && let Some(d) = distance {
            self.stream.distance(d);
        }
        gate != Gate::Open
    }

    pub fn take_reunion(&mut self) -> bool {
        std::mem::take(&mut self.stream.reunited)
    }

    pub fn suspended(&self) -> bool {
        self.held || self.stream.gate != Gate::Open
    }

    /// A local protagonist switch can change which handle is player-controlled.
    /// Relinquish it without touching the entity.
    pub fn protect_player(&mut self, local: Guid) -> bool {
        if self.ped() != Some(local) { return false; }
        self.forget_ped();
        self.stream.change = None;
        self.stream.lost(Instant::now());
        self.last_seat_try = None;
        self.driving_on = None;
        true
    }

    pub fn boarding(&self) -> bool {
        self.boarding.is_some()
    }

    pub fn pending(&self) -> bool {
        matches!(self.ped, Slot::Asked { .. }) || self.stream.change.is_some()
    }

    pub fn lifecycle(&self) -> &'static str {
        match self.stream.gate {
            Gate::Loading => "Loading",
            Gate::Interrupted => "Waiting for updates",
            Gate::Settling(_) => "Confirming recovery",
            Gate::Open if self.held => "Suspended",
            Gate::Open if self.stream.change.is_some() => "Checking model",
            Gate::Open if self.stream.far && self.ped().is_none() => "Tracking at distance",
            Gate::Open => match self.ped {
                Slot::Empty if self.stream.cooling(Instant::now()) => "Respawn cooldown",
                Slot::Empty => "Waiting for spawn",
                Slot::Asked { .. } => "Spawning",
                Slot::Failed { .. } => "Waiting to retry",
                Slot::Have { .. } if self.shown_dead => "Awaiting revival",
                Slot::Have { .. } if self.hidden => "Hidden",
                Slot::Have { .. } if self.boarding.is_some() => "Boarding",
                Slot::Have { .. } => "Active",
            },
        }
    }

    pub fn car_status(&self) -> &'static str {
        if self.riding_mine || self.driving_mine { return "Shared vehicle"; }
        match self.car {
            Slot::Empty => "None",
            Slot::Asked { .. } => "Spawning",
            Slot::Failed { .. } => "Waiting to retry",
            Slot::Have { .. } if self.held => "Suspended",
            Slot::Have { .. } if self.parked => "Parked",
            Slot::Have { .. } => "Active",
        }
    }

    /// Never reset the car, the negotiated role, or crash fallback flags
    /// when just the pedestrian needs repair.
    pub fn refresh_ped(&mut self, m: &Mod, me: Option<Guid>) {
        self.release_ped(m, me);
        self.stream.change = None;
        self.stream.lost(Instant::now());
        self.counts.repairs += 1;
    }

    fn release_ped(&mut self, m: &Mod, me: Option<Guid>) {
        if let Some(guid) = self.ped.verified(m)
            && Some(guid) != me && !self.before_peds.contains(&guid) {
            world::delete(m, guid, false);
            self.counts.deletes += 1;
        }
        self.before_peds.clear();
        self.forget_ped();
        self.driving_on = None;
        self.last_seat_try = None;
        self.created = false;
        self.has_brain = false;
    }

    // Reconcile the existing copy through drive() on its next update. Never
    // delete, unseat or spawn anything in response to a manual vehicle request.
    pub(crate) fn refresh_vehicle(&mut self, m: &Mod, me: Guid, v: &Vehicle) -> bool {
        if self.parked || self.driving_mine || self.riding_mine || self.claimed.is_some()
            || self.boarding() || self.pending() || self.suspended() || self.left_at.is_some()
            || !Self::refreshable_driver(v, self.copy_instance) { return false; }
        let Slot::Have { guid: car, model } = self.car else { return false };
        let Some(ped) = self.ped.verified(m).filter(|p| *p != me) else { return false };
        if model != v.model || self.car.verified(m) != Some(car) || self.before_cars.contains(&car)
            || world::vehicle_of(m, me) == Some(car) || !world::vacant_except(m, car, Some(ped))
            || !world::velocity(m, car).is_some_and(|s| s.x.hypot(s.y).hypot(s.z) <= 0.5)
        { return false; }
        self.looks = None;
        self.plate_window = Default::default();
        self.last_seat_try = None;
        self.driving_on = None;
        true
    }

    fn refreshable_driver(v: &Vehicle, instance: u32) -> bool {
        v.instance != 0 && v.instance == instance && v.seat == -1 && !v.entering
            && v.vel[0].hypot(v.vel[1]).hypot(v.vel[2]) <= 0.5
    }

    fn forget_car(&mut self) {
        self.car = Slot::Empty;
        self.copy_instance = 0;
        self.exclusive = None;
        self.approved_driver = None;
        self.stability = Stability::default();
        self.before_cars.clear();
        self.plate_window = Default::default();
        self.parked = false;
        self.looks = None;
        self.boarding = None;
        self.last_seat_try = None;
        self.driving_on = None;
        self.left_at = None;
    }

    fn release_car(&mut self, m: &Mod, me: Option<Guid>, replica: Option<Guid>) {
        if let Some(car) = self.car.verified(m) && !self.before_cars.contains(&car) {
            let replica = replica.filter(|g| Some(*g) != me);
            let occupied = me.is_none() || me.and_then(|p| world::vehicle_of(m, p)) == Some(car)
                || !world::vacant_except(m, car, replica);
            if let Some(ped) = replica { ped_out(m, ped, car); }
            if self.car.verified(m) != Some(car) { self.forget_car(); return; }
            if occupied || !world::vacant_except(m, car, replica) {
                world::set_exclusive_driver(m, car, Guid::NONE);
                world::set_invincible(m, car, false);
                if self.held { world::freeze(m, car, false); }
                if self.hidden {
                    world::set_visible(m, car, true);
                    world::set_collision(m, car, true);
                }
                self.counts.retained += 1;
            } else {
                world::delete(m, car, true);
                self.counts.deletes += 1;
            }
        }
        self.forget_car();
    }

    /// The stand-in, once there is one.
    pub fn ped(&self) -> Option<Guid> {
        self.ped.guid()
    }

    pub(crate) fn protected_ride(&self) -> Option<u32> {
        let pair = (self.car.guid()?, self.ped.guid()?);
        (self.exclusive == Some(pair) && !self.parked && !self.stability.recovering
            && self.approved_driver.is_none()).then_some(self.copy_instance)
    }

    pub(crate) fn unauthorized_driver(&self, car: Option<Guid>, approved: Option<Guid>) -> bool {
        !self.parked && car.is_some() && car == self.car.guid() && approved != car
    }

    pub fn copy_instance(&self) -> Option<u32> {
        self.car.guid().map(|_| self.copy_instance)
    }

    pub fn car(&self) -> Option<Guid> {
        self.car.guid()
    }

    /// One frame: brings the stand-in in line with `state`.
    #[allow(clippy::too_many_arguments)]
    pub fn step(&mut self, m: &Mod, me: Option<Guid>, state: Option<&PlayerState>, view: &coop_net::PartnerView, role: Option<Role>, local_scene: bool, rules: Rules, crowd: Option<&crate::crowd::Crowd>) {
        let (Some(s), Some(age)) = (state, view.state_age) else {
            self.pursuit = Pursuit::default();
            return;
        };
        if view.stream_resumed || local_scene || self.held || self.stand_aside || s.scene
            || s.dead || s.vehicle.is_some() || age > FOOT_FRESH {
            self.pursuit = Pursuit::default();
            self.motion = FootMotion::default();
        }
        // Both replica paths receive one presentation pose from Transit.
        let mut ahead = s.clone();
        self.motion.filter(&mut ahead, Instant::now(), local_scene || self.held || self.stand_aside || age > FOOT_FRESH);
        let s = &ahead;
        if self.held {
            // A loading screen can invalidate handles while replication is on hold.
            self.forget_vanished(m);
            if age > STALE {
                // Still nothing new: everything waits where it is (`GONE`
                // does not apply; lib removes the stand-in when it gives up).
                self.adopt_while_held(m, me);
                return;
            }
            self.resume(m, age);
        } else if age <= GONE {
            self.forget_vanished(m);
        }
        if age > GONE {
            // Usually a loading screen: under ViceHook their game sends
            // nothing then. The stand-in waits where it is, as through a
            // dropped link, rather than being deleted and made again (which
            // holds this game for a moment); the link's own timeout ends it.
            if !matches!((&self.ped, &self.car), (Slot::Empty, Slot::Empty)) {
                dlog!(Info, "partner", "nothing new from them for {:.1} s (a loading screen?): the stand-in waits where it is", age.as_secs_f32());
                self.hold(m);
            }
            return;
        }
        let hide = s.scene || local_scene || self.stand_aside;
        if !self.ped_ready(m, me, s, role) {
            return;
        }
        let Slot::Have { guid: ped, .. } = self.ped else { return };
        self.set_hidden(m, ped, hide, s.scene, local_scene);
        let active = !hide && !s.dead && !self.shown_dead && age <= STALE && !s.has(flags::DOWNED | flags::SPECTATING);
        let crowd = crowd.filter(|_| active);
        self.combat_group(m, ped, me.filter(|_| crowd.is_some()));
        // Read a lethal hit before life() replaces a dead stand-in.
        self.damage(m, me, ped, active && rules.friendly_fire, crowd);
        if self.life(m, ped, s) {
            return;
        }
        if hide {
            self.reload = Reload::default();
            // Forget the last order: when it comes back, it is placed
            // where they are (they are further than a snap away by then,
            // or close enough to walk).
            self.last_order = None;
            return;
        }
        let stale = age > STALE;
        if stale != self.stale {
            self.stale = stale;
            if stale {
                dlog!(Info, "partner", "their latest state is {:.1} s old: the stand-in waits", age.as_secs_f32());
            } else {
                self.last_order = None;
                self.reload = Reload::default();
                self.looks = None;
                dlog!(Info, "partner", "states arriving again: the stand-in follows");
            }
        }
        if stale { return; }
        if age > Duration::from_millis(350) && s.vehicle.as_ref().is_some_and(|v| v.seat == -1) {
            // No new seat, task or transform decisions from a stale driver.
            let car = self.car.guid().or(self.ride_car.filter(|_| self.driving_mine));
            if let Some(car) = car.filter(|g| world::upright(m, *g)
                && world::ped_in_seat(m, *g, -1) == Some(ped)) {
                world::set_velocity(m, car, Vector3::new(0.,0.,0.));
            }
            self.boarding = None;
            self.driving_on = None;
            return;
        }
        match &s.vehicle {
            Some(v) => {
                self.reload = Reload::default();
                self.checked_weapon = None;
                self.left_at = None;
                if self.parked {
                    self.parked = false;
                    self.last_seat_try = None;
                    self.looks = None;
                }
                self.drive(m, me, ped, v);
            }
            None => {
                // Seat and transform reads can disappear for one or two
                // snapshots during boarding. Do not destroy a car on that gap.
                if (!matches!(self.car, Slot::Empty) || self.riding_mine || self.driving_mine)
                    && self.left_at.get_or_insert_with(Instant::now).elapsed() < Duration::from_millis(160) {
                    return;
                }
                if let Some(b) = self.boarding.take() {
                    if world::vehicle_of(m, ped) == Some(b.car) && self.car.guid() != Some(b.car) {
                        world::leave_vehicle(m, ped, b.car);
                        self.airborne_until = Some(Instant::now() + AIRBORNE);
                    } else {
                        world::stop(m, ped);
                    }
                    self.last_order = None;
                }
                // Preserve a passenger's exact replica across a brief exit/re-entry.
                // Never zero its velocity just because a seat sample disappeared.
                if s.parked.is_none() && !self.parked
                    && let Some(car) = self.car.guid()
                    && me.and_then(|p| world::vehicle_of(m, p)) == Some(car)
                    && world::ped_in_seat(m, car, -1) == Some(ped)
                    && self.left_at.is_some_and(|at| at.elapsed() < Duration::from_millis(650))
                { return; }
                if s.parked == Some(self.copy_instance) && let Some(car) = self.car.guid() {
                    if !self.parked {
                        ped_out(m, ped, car);
                        world::set_exclusive_driver(m, car, Guid::NONE);
                        world::set_velocity(m, car, Vector3::new(0.0, 0.0, 0.0));
                        world::set_engine(m, car, false);
                        self.last_order = None;
                        self.driving_on = None;
                        self.exclusive = None;
                        self.parked = true;
                    }
                    if me.is_some() && world::ped_in_seat(m, car, -1) == me {
                        self.adopt(m, car);
                        self.parked = false;
                    }
                } else {
                    self.parked = false;
                    self.drop_car(m, me, ped);
                }
                self.walk(m, ped, s, view);
            }
        }
        self.prev_flags = s.flags;
    }

    /// Deletes the stand-in, and its car unless this player sits in it.
    pub fn remove(&mut self, m: &Mod, me: Option<Guid>) {
        let replica = self.ped.verified(m);
        self.release_car(m, me, replica);
        self.release_ped(m, me);
        let counts = std::mem::take(&mut self.counts);
        clear_clone_mark(self.clone_marked.take());
        if self.create_marked.take().is_some() {
            let _ = std::fs::remove_file(crate::vicehook::data_folder().join(CREATE_MARK));
        }
        *self = Partner { counts, no_clone: self.no_clone, no_create: self.no_create, ..Partner::default() };
    }

    /// Whether the stand-in is held through a dropped link (see [`hold`]).
    ///
    /// [`hold`]: Partner::hold
    pub fn held(&self) -> bool {
        self.held
    }

    /// The link dropped: the stand-in, and the copy of their car, stay where
    /// they are, frozen and unhurt, with no orders, until a fresh state comes
    /// ([`step`] then carries on) or [`remove`] is called.
    ///
    /// A stand-in in this player's own car stays seated (the car is not
    /// frozen; if they were driving it, it is braked to a stop).
    ///
    /// [`step`]: Partner::step
    /// [`remove`]: Partner::remove
    pub fn hold(&mut self, m: &Mod) {
        self.motion = FootMotion::default();
        self.pursuit = Pursuit::default();
        if self.held {
            return;
        }
        self.held = true;
        self.exclusive = None;
        self.driving_on = None;
        self.boarding = None;
        self.counts.holds += 1;
        self.equipping = None;
        self.checked_weapon = None;
        self.armed_since = None;
        self.reload = Reload::default();
        self.airborne_until = None;
        let in_mine = self.ride_car.filter(|_| self.riding_mine || self.driving_mine);
        if let Slot::Have { guid: ped, .. } = self.ped {
            self.combat_group(m, ped, None);
            self.vulnerable = None;
            world::set_invincible(m, ped, true);
            let seated = world::vehicle_of(m, ped);
            if seated.is_none() {
                world::stop(m, ped);
                world::freeze(m, ped, true);
            }
            if let (Some(car), true) = (in_mine, self.driving_mine) && world::upright(m, car) {
                world::halt(m, car, 8.0, 5);
            }
            dlog!(
                Info,
                "partner",
                "updates interrupted: holding the stand-in {ped} where it is ({}), frozen and unhurt, until they are back",
                match (seated, in_mine) {
                    (Some(c), Some(mine)) if c == mine => "seated in your car, which is not frozen",
                    (Some(_), _) => "seated in the copy of their car",
                    _ => "on foot",
                }
            );
        } else {
            dlog!(Info, "partner", "the link dropped: there is no stand-in to hold (ped {})", self.ped.describe());
        }
        if let Slot::Have { guid: car, .. } = self.car
            && world::upright(m, car) {
            world::set_velocity(m, car, Vector3::new(0.0, 0.0, 0.0));
            world::freeze(m, car, true);
            world::set_invincible(m, car, true);
            dlog!(Info, "partner", "holding the copy of their car {car} too");
        }
        // Orders start afresh once they are back.
        self.last_order = None;
        self.last_seat_try = None;
        self.claimed = None;
    }

    /// Keep the existing handles while connected but temporarily without a sample.
    pub fn suspend(&mut self, m: &Mod, me: Option<Guid>, local_scene: bool, remote_scene: bool) {
        if self.ped().is_some() || self.car().is_some() {
            if !self.held || self.hidden != (local_scene || remote_scene) {
                self.forget_vanished(m);
            }
            self.hold(m);
            if let Some(ped) = self.ped() {
                self.set_hidden(m, ped, local_scene || remote_scene, remote_scene, local_scene);
            }
            self.adopt_while_held(m, me);
        }
    }

    /// A fresh state after a hold: everything unfrozen, back to normal.
    fn resume(&mut self, m: &Mod, age: Duration) {
        self.held = false;
        self.last_order = None;
        self.stale = false;
        self.hits.clear();
        self.npc_hit = None;
        self.reload = Reload::default();
        if let Slot::Have { guid: ped, .. } = self.ped {
            world::freeze(m, ped, false);
            world::set_invincible(m, ped, self.vulnerable.is_none());
        }
        if let Slot::Have { guid: car, .. } = self.car {
            world::freeze(m, car, false);
        }
        self.looks = None;
        dlog!(Info, "partner", "they are back (state {:.2} s old): the stand-in carries on", age.as_secs_f32());
        m.log("partner: resumed after interrupted updates");
    }

    /// Held, and this player took the wheel of the frozen copy of their car:
    /// it is theirs (this player's) now, and unfrozen.
    fn adopt_while_held(&mut self, m: &Mod, me: Option<Guid>) {
        let Slot::Have { guid: car, .. } = self.car else { return };
        let my_car = me.and_then(|p| world::vehicle_of(m, p));
        let my_seat = me.zip(my_car).and_then(|(p, c)| world::seat_of(m, p, c));
        if adopts_copy(Some(car), my_car, my_seat) {
            if self.unauthorized_driver(Some(car), self.approved_driver) {
                // Never freeze a locally controlled vehicle during a link hold.
                world::freeze(m, car, false);
                return;
            }
            world::freeze(m, car, false);
            self.adopt(m, car);
        }
    }

    /// This player sits at the wheel of the copy of their car: it is this
    /// player's car from now on, never moved after them nor deleted as the
    /// copy. If they sit in it, the "they ride in your car" path takes over.
    fn adopt(&mut self, m: &Mod, car: Guid) {
        dlog!(Info, "partner", "you drive the copy of their car {car} now: it is yours (no longer moved after their state, never deleted as the copy)");
        m.log("partner: you drive the copy of their car now; it is yours");
        world::set_invincible(m, car, false);
        // Their stand-in was the only one allowed at the wheel.
        world::set_exclusive_driver(m, car, Guid::NONE);
        if self.hidden {
            world::set_visible(m, car, true);
            world::set_collision(m, car, true);
        }
        self.counts.adopted += 1;
        self.forget_car();
    }

    /// One line on the stand-in, for the once-a-second snapshot: what it is,
    /// where, and how far from where their game says they are.
    pub fn describe(&self, m: &Mod, s: Option<&PlayerState>) -> String {
        let mut out = format!("{} / ped {}", self.lifecycle(), self.ped.describe());
        if let Slot::Have { guid, .. } = self.ped
            && let Some(at) = world::coords(m, guid)
        {
            out.push_str(&format!(" at {}", debug::v(at)));
            if let Some(s) = s {
                let target = s.vehicle.as_ref().map_or(s.pos, |v| v.pos);
                out.push_str(&format!(" off by {:.2} m", world::flat_distance(at, v3(target))));
            }
            if let Some(h) = world::heading(m, guid) {
                out.push_str(&format!(" heading {h:.0}"));
            }
            if world::vehicle_of(m, guid).is_some() {
                out.push_str(" (seated)");
            }
            if let Some(h) = world::health(m, guid) {
                out.push_str(&format!(" health {h}"));
            }
        }
        if self.weapon_shown != 0 {
            out.push_str(&format!(" weapon {:08x}", self.weapon_shown));
        }
        out.push_str(&format!("; car {}", self.car.describe()));
        if self.driving_mine {
            out.push_str(" (they drive yours)");
        } else if self.riding_mine {
            out.push_str(" (they ride in yours)");
        }
        if let Some((since, _)) = self.claimed {
            out.push_str(&format!(" (both at the wheel of yours for {:.1} s)", since.elapsed().as_secs_f32()));
        }
        if let Slot::Have { guid, .. } = self.car
            && let Some(at) = world::coords(m, guid)
        {
            out.push_str(&format!(" at {}", debug::v(at)));
            if let Some(v) = s.and_then(|s| s.vehicle.as_ref()) {
                out.push_str(&format!(" off by {:.2} m", world::flat_distance(at, v3(v.pos))));
            }
        }
        if let Some((when, order)) = &self.last_order {
            out.push_str(&format!("; last order {order:?} {:.1} s ago", when.elapsed().as_secs_f32()));
        }
        if self.hidden {
            out.push_str("; hidden");
        }
        if self.vulnerable.is_some() {
            out.push_str("; can be hurt");
        }
        if self.held {
            out.push_str("; held (the link dropped: frozen until they are back)");
        }
        out
    }

    /// The game can remove entities on its own (a mission clean-up, a
    /// loading screen): forget those.
    fn forget_vanished(&mut self, m: &Mod) {
        let now = Instant::now();
        let audit = self.held || self.stream.last_check.is_none_or(|at| now.duration_since(at) >= Duration::from_millis(500));
        if audit { self.stream.last_check = Some(now); }
        let gone = |guid, model| !world::exists(m, guid)
            || (audit && world::model_of(m, guid).is_some_and(|current| current != 0 && current != model));
        if let Slot::Have { guid, model } = self.ped && gone(guid, model) {
            dlog!(Warn, "partner", "lost stand-in {guid}, dropping stale handle");
            self.counts.vanished += 1;
            self.stream.lost(now);
            self.forget_ped();
            self.driving_on = None;
            self.last_seat_try = None;
        }
        if let Slot::Have { guid, model } = self.car && gone(guid, model) {
            dlog!(Warn, "partner", "lost vehicle {guid}, dropping stale handle");
            self.counts.vanished += 1;
            self.stream.lost(now);
            self.forget_car();
        }
    }

    /// A fresh ped of `model` for the stand-in. Under ViceHook the game's own
    /// `CREATE_PED` first: spawnPed's peds have no clothes, so nothing is
    /// drawn (2026-12-19). spawnPed when that failed or crashed before.
    fn fresh_ped(&mut self, m: &Mod, model: u64, at: Vector3, heading: f32) -> Spawned {
        self.created = false;
        if !crate::vicehook::active() || self.no_create {
            return world::request_ped(m, model, at, heading);
        }
        if self.create_marked.is_none() {
            if create_crashed_before() {
                dlog!(Warn, "partner", "CREATE_PED under ViceHook crashed the game before ({CREATE_CRASHED} found): spawnPed from now on; delete it to try again");
                self.no_create = true;
                return world::request_ped(m, model, at, heading);
            }
            let _ = std::fs::write(crate::vicehook::data_folder().join(CREATE_MARK), "CREATE_PED was called and the game had not yet lived on 10 s after it\n");
            self.create_marked = Some(Instant::now());
        }
        dlog!(Info, "partner", "about to call the game's own CREATE_PED under ViceHook for {model:016x} (a crash here is the answer)");
        debug::flush();
        match world::create_ped(m, model, at, heading) {
            Spawned::Refused => {
                dlog!(Warn, "partner", "the game refused CREATE_PED under ViceHook: spawnPed from now on");
                self.no_create = true;
                world::request_ped(m, model, at, heading)
            }
            got => {
                self.created = true;
                got
            }
        }
    }

    /// Everything that belongs to one stand-in ped, forgotten.
    fn forget_ped(&mut self) {
        self.boarding = None;
        self.ped = Slot::Empty;
        self.last_order = None;
        self.hidden = false;
        self.weapon_shown = 0;
        self.equipping = None;
        self.checked_weapon = None;
        self.reload = Reload::default();
        self.armed_since = None;
        self.shown_dead = false;
        self.vulnerable = None;
        self.original_group = None;
        self.airborne_until = None;
        self.prev_flags = 0;
        self.motion = FootMotion::default();
        self.pursuit = Pursuit::default();
        self.last_kneel = None;
    }

    /// Spawns (or respawns, if the model changed) the stand-in ped. True
    /// once there is one of the right model.
    fn ped_ready(&mut self, m: &Mod, me: Option<Guid>, s: &PlayerState, role: Option<Role>) -> bool {
        if self.clone_marked.is_some_and(|t| t.elapsed() > CLONE_SURVIVED) {
            // The game lived on after the copy: the mark goes.
            clear_clone_mark(self.clone_marked.take());
        }
        if self.create_marked.is_some_and(|t| t.elapsed() > CLONE_SURVIVED) {
            self.create_marked = None;
            let _ = std::fs::remove_file(crate::vicehook::data_folder().join(CREATE_MARK));
        }
        let model = model_for(m, s, role);
        let at = v3(s.pos);
        match self.ped {
            Slot::Have { model: have, .. } if have == model => {
                self.stream.change = None;
                return true;
            }
            Slot::Have { guid, model: have } => {
                // Ignore one-frame fallback models and repeated render ticks.
                if self.stream.far || !self.stream.confirm_change(model) { return false; }
                dlog!(Info, "partner", "their model changed {have:016x} -> {model:016x}: replacing the stand-in {guid}");
                self.release_ped(m, me);
                self.stream.lost(Instant::now());
                return false;
            }
            Slot::Failed { since } if since.elapsed() < RETRY_AFTER => return false,
            _ => {}
        }
        if !matches!(self.ped, Slot::Asked { .. })
            && (self.stream.seq.is_none() || self.stream.far || self.stream.cooling(Instant::now())) { return false; }
        match self.ped {
            Slot::Empty | Slot::Failed { .. } => {
                // The first stand-in waits a few seconds after the join, so
                // that a crash it causes is told apart from the rest of the
                // join (the game crashed in the join's frame, 2026-12-18).
                let since = *self.first_wanted.get_or_insert_with(|| {
                    dlog!(Info, "partner", "the first stand-in is made in {} s", FIRST_STAND_IN_DELAY.as_secs());
                    Instant::now()
                });
                if since.elapsed() < FIRST_STAND_IN_DELAY {
                    return false;
                }
                if !world::load_model(m, model) {
                    match self.loading {
                        Some((was, since)) if was == model => {
                            if since.elapsed() > Duration::from_secs(10) {
                                dlog!(Warn, "partner", "model {model:016x} still not loaded after {:.0} s", since.elapsed().as_secs_f32());
                                self.loading = Some((model, Instant::now()));
                            }
                        }
                        _ => {
                            dlog!(Debug, "partner", "loading model {model:016x} (they sent {:016x}, role {role:?})", s.model);
                            self.loading = Some((model, Instant::now()));
                        }
                    }
                    return false;
                }
                if let Some((_, since)) = self.loading.take() {
                    dlog!(Debug, "partner", "model {model:016x} loaded in {:.2} s", since.elapsed().as_secs_f32());
                }
                // They play the same character as this player: a fresh ped
                // of the player's own model comes out invisible, so copy
                // the player instead. The copy turns up where they stand.
                let same = me.filter(|&p| world::model_of(m, p) == Some(model));
                if same.is_some() && !self.no_clone && self.device_seen.is_some_and(|at| at.elapsed() < PHONE_SETTLE) {
                    return false;
                }
                if same.is_some() && !self.no_clone && self.clone_marked.is_none() && clone_crashed_before() {
                    dlog!(Warn, "partner", "CLONE_PED crashed the game before ({} found): plain stand-ins from now, which may be invisible while you both play the same character; delete {} to try copying again", CLONE_MARK, CLONE_CRASHED);
                    self.no_clone = true;
                }
                // CLONE_PED has crashed mid-device task. Check only a pending
                // same-model spawn, without watching UI or running an idle timer.
                if let Some(p) = same.filter(|_| !self.no_clone) {
                    let task = larp_mod_api::natives::IS_PED_RUNNING_MOBILE_PHONE_TASK;
                    if m.native_exists(task)
                        && m.call(task, &larp_mod_api::Args::new().guid(p).int(0)).is_some_and(|r| r.bool())
                    {
                        self.device_seen = Some(Instant::now());
                        return false;
                    }
                }
                let mine = same.filter(|_| !self.no_clone).and_then(|p| world::coords(m, p).map(|c| (p, c)));
                let spot = mine.map_or(at, |(_, c)| c);
                let Some(baseline) = world::spawn_area(m, spot, FIND_RADIUS + 2.0, false) else {
                    self.stream.lost(Instant::now());
                    return false;
                };
                self.before_peds = baseline;
                self.before_peds.extend(me);
                let before = self.before_peds.iter().copied().find(|g| Some(*g) != me && world::model_of(m, *g) == Some(model));
                if let Some(b) = before {
                    dlog!(Info, "partner", "a ped of the same model ({b}) is already at the spot (the story's own Jason/Lucia?): it will not be taken for the stand-in");
                }
                if mine.is_some() {
                    self.clone_marked = Some(write_clone_mark());
                }
                dlog!(Info, "partner", "about to call {} for the stand-in", if mine.is_some() { "CLONE_PED" } else { "CREATE_PED" });
                debug::flush();
                let asked_at = Instant::now();
                let (got, spot, clone) = match mine {
                    Some((p, _)) => match world::clone_ped(m, p) {
                        Spawned::Refused => {
                            dlog!(Warn, "partner", "the game refused CLONE_PED: spawning a plain {model:016x}, which may be invisible since you play the same character");
                            self.no_clone = true;
                            let Some(baseline) = world::spawn_area(m, at, FIND_RADIUS + 2.0, false) else {
                                self.stream.lost(Instant::now());
                                return false;
                            };
                            self.before_peds.extend(baseline);
                            (world::request_ped(m, model, at, s.heading), at, false)
                        }
                        got => {
                            dlog!(Info, "partner", "you both play the same character ({model:016x}): copying your ped (CLONE_PED), since a fresh one of the player's model is invisible");
                            (got, spot, true)
                        }
                    },
                    None => (self.fresh_ped(m, model, at, s.heading), at, false),
                };
                match got {
                    Spawned::Refused => {
                        dlog!(Warn, "partner", "the game refused the stand-in {model:016x} (CREATE_PED / spawnPed)");
                        self.counts.ped_spawn_failures += 1;
                        self.ped = Slot::Failed { since: Instant::now() };
                    }
                    got => {
                        let made = if let Spawned::Made(g) = got { Some(g) } else { None };
                        dlog!(Info, "partner", "asked the game for a stand-in {model:016x} at {}{}", debug::v(spot), made.map_or(String::new(), |g| format!(": made {g} in {:.2} s", asked_at.elapsed().as_secs_f32())));
                        self.ped = Slot::Asked { model, at: spot, since: asked_at, before, made, clone };
                    }
                }
                false
            }
            Slot::Asked { model: asked, at: asked_at, since, before, made, clone } => {
                // Resolve the outstanding request before considering a second spawn.
                if made.is_none() && !self.stream.lookup_due(Instant::now()) { return false; }
                let found = made.or_else(|| find_spawn(m, asked_at, asked, &self.before_peds, me, false));
                if let Some(guid) = found.filter(|g| Some(*g) != me && Some(*g) != before
                    && !self.before_peds.contains(g) && world::exists(m, *g) && world::model_of(m, *g) == Some(asked)) {
                    self.before_peds.clear();
                    world::make_obedient(m, guid);
                    // Their game decides whether they live: ours keeps the
                    // stand-in from dying here and drifting out of step
                    // (hit tracking lifts this, see `damage`).
                    world::set_invincible(m, guid, true);
                    self.forget_ped();
                    self.ped = Slot::Have { guid, model: asked };
                    self.stream.change = None;
                    // A ped spawnPed made has no inventory: a weapon put in
                    // its hand crashes the game (a read of 0 at
                    // larp-image+0x558f29b: fresh Jason/Lucia, and a street
                    // ped too, 2026-12-19). The copy of the player has one.
                    // The game's own CREATE_PED gives a ped with clothes (it
                    // is drawn), but a gun in its hand still crashed the game
                    // (2026-12-19): no inventory either.
                    self.bare = !clone && crate::vicehook::active();
                    self.has_brain = std::mem::take(&mut self.created);
                    self.driving_on = None;
                    if self.has_brain {
                        dlog!(Info, "partner", "the stand-in came from the game's own CREATE_PED (not spawnPed), so it is drawn; it stays bare-handed");
                    }
                    self.counts.ped_spawns += 1;
                    let off = world::coords(m, guid).map_or(-1.0, |p| world::flat_distance(p, asked_at));
                    dlog!(Info, "partner", "stand-in {asked:016x} is here{}: {guid}, {off:.2} m from the spot, after {:.2} s", if clone { " (a copy of you)" } else { "" }, since.elapsed().as_secs_f32());
                    m.log(&format!("partner: stand-in {asked:016x} is here"));
                    return asked == model;
                }
                if since.elapsed() > FIND_FOR && self.created {
                    dlog!(Warn, "partner", "the game's CREATE_PED stand-in did not turn up within {} s: spawnPed from now on", FIND_FOR.as_secs());
                    self.no_create = true;
                    self.created = false;
                    self.ped = Slot::Empty;
                    return false;
                }
                if since.elapsed() > FIND_FOR {
                    dlog!(Warn, "partner", "stand-in {asked:016x} did not turn up within {} s at {}; trying again", FIND_FOR.as_secs(), debug::v(asked_at));
                    m.log(&format!("partner: stand-in {asked:016x} did not turn up; trying again"));
                    self.counts.ped_spawn_failures += 1;
                    if clone {
                        dlog!(Warn, "partner", "the copy of you did not turn up: plain spawns from now on");
                        self.no_clone = true;
                    }
                    self.ped = Slot::Failed { since: Instant::now() };
                }
                false
            }
            Slot::Have { .. } => true,
        }
    }

    /// Their death, shown: the stand-in is let die when they die, and
    /// replaced when they are back. True while there is nothing else to do.
    fn life(&mut self, m: &Mod, ped: Guid, s: &PlayerState) -> bool {
        if s.dead {
            if !self.shown_dead {
                self.shown_dead = true;
                self.counts.deaths += 1;
                dlog!(Info, "partner", "they died: the stand-in {ped} dies too");
                world::stop(m, ped);
                world::set_invincible(m, ped, false);
                world::set_health(m, ped, 0);
            }
            return true;
        }
        if self.shown_dead || world::is_dead(m, ped) {
            dlog!(Info, "partner", "they are alive{}: a fresh stand-in", if self.shown_dead { " again" } else { " but the stand-in died here" });
            if self.ped.verified(m) == Some(ped) {
                world::delete(m, ped, false);
                self.counts.deletes += 1;
            }
            self.stream.lost(Instant::now());
            self.forget_ped();
            return true;
        }
        false
    }

    // Change only our clone. Never rewrite global hostility or the story companion.
    fn combat_group(&mut self, m: &Mod, ped: Guid, host: Option<Guid>) {
        if let Some(host) = host {
            if self.original_group.is_none() && host != ped
                && let Some(old) = world::relationship_group(m, ped)
                && let Some(group) = world::relationship_group(m, host)
            {
                self.original_group = Some(old);
                if old != group {
                    world::set_relationship_group(m, ped, group);
                }
                dlog!(Info, "partner", "combat group {group:08x}, clone now {:?}", world::relationship_group(m, ped));
            }
        } else if let Some(old) = self.original_group.take() {
            world::set_relationship_group(m, ped, old);
        }
    }

    fn damage(&mut self, m: &Mod, me: Option<Guid>, ped: Guid, friendly: bool, crowd: Option<&crate::crowd::Crowd>) {
        let on = friendly || crowd.is_some();
        match (on, self.vulnerable) {
            (true, None) => {
                if world::is_dead(m, ped) {
                    return;
                }
                let keep = world::max_health(m, ped).or_else(|| world::health(m, ped)).unwrap_or(200).max(1);
                world::set_invincible(m, ped, false);
                world::set_health(m, ped, keep);
                world::clear_damage(m, ped);
                self.vulnerable = Some(keep);
                dlog!(Info, "partner", "damage tracking on: the stand-in can be hurt (kept at {keep} health)");
            }
            (false, Some(_)) => {
                world::set_invincible(m, ped, true);
                self.vulnerable = None;
                dlog!(Info, "partner", "damage tracking off: the stand-in cannot be hurt");
            }
            (true, Some(keep)) => {
                let Some(now) = world::health(m, ped) else { return };
                if now < keep {
                    let loss = keep.saturating_sub(now.max(0));
                    let player_hit = me.is_some_and(|p| world::damaged_by(m, ped, p));
                    if friendly && player_hit {
                        let weapon = me.map_or(0, |p| world::weapon(m, p));
                        dlog!(Info, "partner", "you hit them for {loss} health (weapon {weapon:08x})");
                        self.hits.push((loss, weapon));
                        self.counts.hits_sent += 1;
                    } else if !player_hit && crowd.is_some()
                        && !me.and_then(|p| world::vehicle_of(m, p)).is_some_and(|car| world::damaged_by(m, ped, car))
                        && let Some(id) = crowd.and_then(|c| c.attacker(m, ped))
                    {
                        self.npc_hit = Some((id, loss));
                    } else {
                        dlog!(Debug, "partner", "the stand-in lost {loss} health to something else here: not passed on");
                    }
                    if !world::is_dead(m, ped) {
                        world::set_health(m, ped, keep);
                    }
                    world::clear_damage(m, ped);
                }
            }
            (false, None) => {}
        }
    }

    fn set_hidden(&mut self, m: &Mod, ped: Guid, hide: bool, their_scene: bool, our_scene: bool) {
        if self.hidden == hide {
            return;
        }
        self.hidden = hide;
        if hide {
            let why = match (their_scene, our_scene) {
                _ if self.stand_aside => "the story's own ped of their character stands for them",
                (true, true) => "you are both in a cutscene or fade",
                (true, false) => "they are in a cutscene or fade",
                _ => "you are in a cutscene or fade",
            };
            dlog!(Info, "partner", "hiding the stand-in: {why}");
        } else {
            dlog!(Info, "partner", "showing the stand-in again");
        }
        world::set_visible(m, ped, !hide);
        world::set_collision(m, ped, !hide);
        if let Slot::Have { guid, .. } = self.car
            && (!hide || world::vacant_except(m, guid, Some(ped))) {
            world::set_visible(m, guid, !hide);
            world::set_collision(m, guid, !hide);
        }
    }

    /// The weapon in their hand, in the stand-in's.
    fn hold_weapon(&mut self, m: &Mod, ped: Guid, s: &PlayerState) {
        let want = s.weapon;
        if want == 0 {
            self.armed_since = None;
            self.checked_weapon = None;
            return;
        }
        if self.bare {
            if want != world::UNARMED && !self.bare_logged {
                self.bare_logged = true;
                dlog!(Info, "partner", "they hold {want:08x}, but the stand-in stays bare-handed: a ped made by spawnPed has no inventory, and a weapon in its hand crashes the game");
            }
            return;
        }
        if want == self.weapon_shown && self.equipping.is_none()
            && self.checked_weapon.is_some_and(|t| t.elapsed() < EQUIP_EVERY)
            && s.shots == 0 && (!s.has(flags::RELOADING) || self.reload.attempted == Some(want))
        {
            return;
        }
        if let Some((pending, tries, last)) = self.equipping
            && pending == want && tries >= EQUIP_TRIES && last.elapsed() < EQUIP_EVERY
        {
            return;
        }
        let held = world::weapon(m, ped);
        self.checked_weapon = Some(Instant::now());
        if held == want {
            if self.weapon_shown != held {
                self.counts.weapon_changes += 1;
                self.armed_since = None;
                dlog!(Debug, "partner", "confirmed weapon {held:08x}");
            }
            self.weapon_shown = held;
            self.equipping = None;
            if held != world::UNARMED {
                self.armed_since.get_or_insert_with(Instant::now);
            } else {
                self.armed_since = None;
            }
            return;
        }
        self.weapon_shown = held;
        let (tries, last) = match self.equipping {
            Some((w, tries, last)) if w == want => (tries, Some(last)),
            _ => (0, None),
        };
        // A change of weapon is on its way: no aiming until it is in hand.
        self.armed_since = None;
        if tries >= EQUIP_TRIES {
            self.equipping = Some((want, tries, Instant::now()));
            return;
        }
        if last.is_some_and(|t| t.elapsed() < EQUIP_EVERY) {
            return;
        }
        // equip() reports inventory ownership. Check the hand next frame.
        world::equip(m, ped, want, tries == 0);
        self.equipping = Some((want, tries + 1, Instant::now()));
        if tries + 1 == EQUIP_TRIES {
            dlog!(Info, "partner", "last equip request {want:08x}, currently held {held:08x}");
        }
    }

    fn walk(&mut self, m: &Mod, ped: Guid, s: &PlayerState, view: &coop_net::PartnerView) {
        let (Some(at), Some(heading)) = (world::coords(m, ped), world::heading(m, ped)) else {
            dlog!(Debug, "partner", "could not read the stand-in's position or heading");
            return;
        };
        crate::moves::log_changes(self.prev_flags, s.flags);
        let now = Instant::now();
        let pace = self.pursuit.observe(now, at, s, view.state.as_ref().zip(view.state_seq)
            .filter(|_| view.state_age.is_some_and(|age| age <= FOOT_FRESH)), &mut self.counts);
        // In the water a go-to cannot follow them down: see moves.rs.
        let order = crate::moves::water_order(at, s).unwrap_or_else(|| settle(self.last_order.map(|(_, o)| o), paced_order(at, heading, s, pace), s));
        // Down: kneel where they are.
        if s.has(flags::DOWNED) {
            self.reload = Reload::default();
            if let Order::Snap { at: to, heading } = order {
                world::stop(m, ped);
                world::place(m, ped, to, heading);
            }
            if self.last_kneel.is_none_or(|t| t.elapsed() >= KNEEL_EVERY) {
                if self.last_kneel.is_none() {
                    dlog!(Info, "partner", "they are down: the stand-in kneels");
                }
                self.last_kneel = Some(Instant::now());
                world::duck(m, ped, 2000);
            }
            self.last_order = None;
            return;
        }
        if self.last_kneel.take().is_some() {
            dlog!(Info, "partner", "they are up again");
            world::stop(m, ped);
        }
        self.hold_weapon(m, ped, s);
        let armed = !self.bare && self.weapon_shown == s.weapon
            && self.armed_since.is_some_and(|t| t.elapsed() >= ARMED_FOR);
        if self.reload.request(s, armed) {
            self.reload.active = world::reload_replica(m, ped);
            if self.reload.active {
                self.counts.reloads += 1;
                self.last_order = None;
            }
            dlog!(Debug, "partner", "reload {:08x} accepted {}", s.weapon, self.reload.active);
        }
        if s.quiet_shots > 0 {
            self.counts.quiet_shots += u64::from(s.quiet_shots);
            dlog!(Debug, "partner", "{} suppressed shot(s), no local bullet replay", s.quiet_shots);
        }
        if s.shots > 0 {
            let mut played = 0u8;
            if !self.bare && let Some(aim) = s.aim {
                for _ in 0..replay_count(s, self.weapon_shown) {
                    played += u8::from(world::shoot(m, ped, v3(aim), self.weapon_shown));
                }
            }
            self.counts.shots += u64::from(played);
            self.counts.skipped_shots += u64::from(s.shots - played);
            dlog!(Trace, "partner", "replayed {played}/{} shots, wanted {:08x}, held {:08x}", s.shots, s.weapon, self.weapon_shown);
        }
        if self.reload.active && matches!(order, Order::Aim { .. } | Order::Hold | Order::Turn(_)) {
            return;
        }
        // The moment a jump or climb starts.
        let started = |flag: u16| s.has(flag) && self.prev_flags & flag == 0;
        let now = Instant::now();
        let crossing = protected_crossing(at, s, self.airborne_until.is_some_and(|t| now < t));
        if !matches!(order, Order::Snap { .. }) || crossing {
            if started(flags::CLIMBING) && world::flat_distance(at, v3(s.pos)) <= 2.5 && world::climb(m, ped) {
                self.counts.climbs += 1;
                self.last_order = None;
                self.airborne_until = Some(now + Duration::from_millis(2200));
                dlog!(Debug, "partner", "they climb: so does the stand-in");
                return;
            }
            if !s.has(flags::CLIMBING) && started(flags::JUMPING) && world::jump(m, ped) {
                self.counts.jumps += 1;
                self.airborne_until = Some(Instant::now() + AIRBORNE);
                dlog!(Debug, "partner", "they jump: so does the stand-in");
                return;
            }
            if self.airborne_until.is_some_and(|t| now < t)
                && (s.has(flags::CLIMBING | flags::JUMPING | flags::FALLING)
                    || self.prev_flags & (flags::CLIMBING | flags::JUMPING | flags::FALLING) != 0) {
                return;
            }
        }
        self.airborne_until = None;
        if !worth_giving(self.last_order.map(|(when, o)| (when.elapsed(), o)), order) {
            return;
        }
        self.counts.orders += 1;
        match order {
            Order::Snap { at: to, heading } => {
                self.counts.snaps += 1;
                self.pursuit.corrected(now, &mut self.counts);
                dlog!(Debug, "partner", "snap: the stand-in was {:.2} m away ({:.2} m up/down); placed at {}", world::flat_distance(at, to), at.z - to.z, debug::v(to));
                world::stop(m, ped);
                world::place(m, ped, to, heading);
            }
            Order::Go { to, speed, heading } => {
                dlog!(Trace, "partner", "go to {} at gait {speed} (from {}, {:.2} m)", debug::v(to), debug::v(at), world::flat_distance(at, to));
                if world::go_to(m, ped, to, speed, heading).is_none() {
                    dlog!(Debug, "partner", "the go-to order was refused");
                }
            }
            Order::Aim { to, at: aim, speed } => {
                if !matches!(self.last_order, Some((_, Order::Aim { .. }))) {
                    self.counts.aims += 1;
                    dlog!(Debug, "partner", "they aim at {}: so does the stand-in", debug::v(aim));
                }
                let armed = armed && !s.has(flags::RELOADING);
                let near = if to.z > at.z + 1.0 { 0.0 } else { 0.5 };
                let done = if armed { world::go_aiming(m, ped, to, aim, speed, near) } else { world::go_facing(m, ped, to, aim, speed) };
                if done.is_none() {
                    dlog!(Debug, "partner", "the aiming order was refused");
                }
            }
            Order::Turn(h) => {
                dlog!(Trace, "partner", "turn {heading:.0} -> {h:.0}");
                world::set_heading(m, ped, h);
            }
            Order::Hold => {}
        }
        self.last_order = Some((Instant::now(), order));
    }

    /// In a vehicle: they ride in this player's car (the stand-in sits in
    /// it), drive it (the stand-in at its wheel, the car moved after
    /// theirs), or a copy of their car with the stand-in in their seat,
    /// moved after theirs.
    fn drive(&mut self, m: &Mod, me: Option<Guid>, ped: Guid, v: &Vehicle) {
        let at = v3(v.pos);
        let my_car = me.and_then(|p| world::vehicle_of(m, p));
        let my_seat = me.zip(my_car).and_then(|(p, c)| world::seat_of(m, p, c));
        // This player moved to the wheel of the copy of theirs: it is this
        // player's car now (they, once their state says they sit beside,
        // ride in it like in any car of this player's).
        if let Some(copy) = self.car.guid().filter(|_| adopts_copy(self.car.guid(), my_car, my_seat)) {
            // Never treat automatic seat shuffling as consent to a swap.
            if self.unauthorized_driver(Some(copy), self.approved_driver) { return; }
            self.adopt(m, copy);
        }
        // The car of this player's they may sit in: the one this player is
        // in (not the copy of theirs: that one is theirs), or the one this
        // player just got out of with the partner still in it.
        let my_own = my_car.filter(|c| Some(*c) != self.car.guid());
        let left = self.ride_car.filter(|c| my_car.is_none() && world::exists(m, *c));
        let ride = my_own.or(left);
        let mine = ride.and_then(|c| Some((world::model_of(m, c)?, world::coords(m, c)?)));
        let speed = ride.and_then(|c| world::velocity(m, c)).map_or(0.0, |s| (s.x * s.x + s.y * s.y).sqrt());
        let i_drive = my_own.is_some() && my_seat == Some(-1);
        let shared = ride.map_or(Shared::No, |_| shared_car(v, mine, i_drive, ride_reach(self.riding_mine || self.driving_mine, speed)));
        if shared != Shared::BothAtWheel
            && let Some((since, _)) = self.claimed.take()
        {
            dlog!(Info, "partner", "only one of you at the wheel again after {:.1} s ({shared:?})", since.elapsed().as_secs_f32());
        }
        if let Some(car) = ride {
            if matches!(shared, Shared::Drive | Shared::Ride | Shared::BothAtWheel)
                && !self.safe_motion(m, car, ped, v) { return; }
            match shared {
                Shared::Ride | Shared::Drive => {
                    if self.boarding_wait(m, ped, car, v) { return; }
                    self.share(m, me, ped, car, shared == Shared::Drive, v.seat);
                    if self.seat(m, ped, car, v.seat) && shared == Shared::Drive {
                        self.car_looks(m, car, v);
                        self.follow(m, car, v);
                    }
                    return;
                }
                Shared::BothAtWheel => {
                    if v.entering { return; }
                    let (since, warned) = self.claimed.get_or_insert_with(|| {
                        dlog!(Info, "partner", "you and they are both at the wheel of your car {car}: a seat swap under way, waiting up to {} s for their state to catch up", CLAIM_GRACE.as_secs());
                        (Instant::now(), false)
                    });
                    if since.elapsed() < CLAIM_GRACE {
                        self.drop_copy(m, me, ped);
                        // Meanwhile beside this player, as the swap will have it.
                        if world::vehicle_of(m, ped) != Some(car)
                            && let Some(seat) = world::free_passenger_seat(m, car).and_then(|s| i8::try_from(s).ok())
                        {
                            self.seat(m, ped, car, seat);
                        }
                        return;
                    }
                    if !*warned {
                        *warned = true;
                        dlog!(Warn, "partner", "both still at the wheel after {} s: they must drive another car of the same model; a copy of theirs", CLAIM_GRACE.as_secs());
                    }
                }
                Shared::No => {}
            }
        }
        if self.riding_mine || self.driving_mine {
            self.riding_mine = false;
            self.driving_mine = false;
            self.ride_car = None;
            dlog!(Info, "partner", "they are no longer in your car ({:.1} m apart at {speed:.0} m/s)", mine.map_or(-1.0, |(_, c)| world::flat_distance(c, at)));
        }
        // A pending entry can be cancelled or switch seats. Do not create a
        // competing copy of a still-ambient car until the sender is aboard.
        if v.entering && !matches!(self.car, Slot::Have { model, .. }
            if !changed_car(model, self.copy_instance, v)) { return; }
        match self.car {
            Slot::Have { model, guid } if changed_car(model, self.copy_instance, v) => {
                dlog!(Info, "partner", "they changed vehicle ({model:016x} -> {:016x}): replacing the copy {guid}", v.model);
                self.let_go_of_car(m, me, ped, guid);
            }
            Slot::Failed { since } if since.elapsed() < RETRY_AFTER => return,
            _ => {}
        }
        let car = match self.car {
            Slot::Have { guid, .. } => guid,
            Slot::Empty | Slot::Failed { .. } => {
                if self.stream.seq.is_none() || self.stream.far || self.stream.cooling(Instant::now()) { return; }
                if world::load_model(m, v.model) {
                    let Some(baseline) = world::spawn_area(m, at, FIND_RADIUS + 2.0, true) else {
                        self.stream.lost(Instant::now());
                        return;
                    };
                    self.before_cars = baseline;
                    let before = self.before_cars.iter().copied().find(|g| world::model_of(m, *g) == Some(v.model));
                    self.copy_instance = v.instance;
                    self.plate_window = Default::default();
                    if let Some(b) = before {
                        dlog!(Info, "partner", "a vehicle of the same model ({b}) is already at their spot: it will not be taken for the copy");
                    }
                    let asked_at = Instant::now();
                    self.car = match world::request_vehicle(m, v.model, at, v.rot[2]) {
                        Spawned::Refused => {
                            dlog!(Warn, "partner", "the game refused a copy of {:016x} (CREATE_VEHICLE / spawnVehicle)", v.model);
                            self.counts.car_spawn_failures += 1;
                            Slot::Failed { since: Instant::now() }
                        }
                        got => {
                            let made = if let Spawned::Made(g) = got { Some(g) } else { None };
                            dlog!(Info, "partner", "they are in vehicle {:016x} (seat {}): asked for a copy at {}{}", v.model, v.seat, debug::a3(v.pos), made.map_or(String::new(), |g| format!(": made {g} in {:.2} s", asked_at.elapsed().as_secs_f32())));
                            Slot::Asked { model: v.model, at, since: asked_at, before, made, clone: false }
                        }
                    };
                } else if !matches!(self.loading, Some((was, _)) if was == v.model) {
                    dlog!(Debug, "partner", "loading vehicle model {:016x}", v.model);
                    self.loading = Some((v.model, Instant::now()));
                }
                return;
            }
            Slot::Asked { model, at: asked_at, since, before, made, .. } => {
                if made.is_none() && !self.stream.lookup_due(Instant::now()) { return; }
                let found = made.or_else(|| find_spawn(m, asked_at, model, &self.before_cars, my_car, true));
                match found.filter(|g| Some(*g) != before && Some(*g) != my_car
                    && !self.before_cars.contains(g) && world::model_of(m, *g) == Some(model)
                    && world::vacant_except(m, *g, None)) {
                    Some(guid) => {
                        self.before_cars.clear();
                        self.car = Slot::Have { guid, model };
                        self.plate_window = crate::car_style::PlateWindow::spawn(Instant::now());
                        if changed_car(model, self.copy_instance, v) {
                            self.let_go_of_car(m, me, ped, guid);
                            return;
                        }
                        world::set_invincible(m, guid, true);
                        self.last_seat_try = None;
                        self.looks = None;
                        self.counts.car_spawns += 1;
                        dlog!(Info, "partner", "car copy {model:016x} is here: {guid}, after {:.2} s", since.elapsed().as_secs_f32());
                        m.log(&format!("partner: car {model:016x} is here"));
                        guid
                    }
                    None => {
                        if since.elapsed() > FIND_FOR {
                            dlog!(Warn, "partner", "car copy {model:016x} did not turn up within {} s; trying again", FIND_FOR.as_secs());
                            self.counts.car_spawn_failures += 1;
                            self.car = Slot::Failed { since: Instant::now() };
                        }
                        return;
                    }
                }
            }
        };
        if !self.safe_motion(m, car, ped, v) { return; }
        if self.plate_window.active() && !v.entering && v.seat == -1
            && self.copy_instance == v.instance && v.instance != 0 && my_car != Some(car)
            && let Some(text) = &v.plate
            && world::model_of(m,car) == Some(v.model) && world::vacant_except(m,car,Some(ped))
        {
            self.plate_window.run(Instant::now(), car, text);
        }
        if self.boarding_wait(m, ped, car, v) { return; }
        let seated = self.seat(m, ped, car, v.seat);
        if v.seat == -1 {
            if !seated { self.exclusive = None; }
            if seated && self.exclusive != Some((car, ped)) && self.approved_driver != Some(car) {
                // Getting in beside their stand-in puts you in a passenger
                // seat rather than pulling it out.
                if world::set_exclusive_driver(m, car, ped) {
                    self.exclusive = Some((car, ped));
                }
            }
            self.car_looks(m, car, v);
        }
        if self.has_brain && v.seat == -1 && seated {
            let speed = (v.vel[0] * v.vel[0] + v.vel[1] * v.vel[1]).sqrt();
            if speed < 0.5 {
                if self.driving_on.take().is_some() { world::cruise_speed(m, ped, 0.); }
            } else if self.driving_on != Some(car) {
                self.driving_on = Some(car);
                dlog!(Debug, "partner", "the stand-in drives the copy on (TASK_VEHICLE_DRIVE_WANDER), so it does not brake");
                world::drive_on(m, ped, car, speed);
            } else {
                world::cruise_speed(m, ped, speed);
            }
        } else if v.seat != -1 || !seated {
            self.driving_on = None;
        }
        self.follow(m, car, v);
    }

    fn safe_motion(&mut self, m: &Mod, car: Guid, ped: Guid, v: &Vehicle) -> bool {
        let safe = world::upright(m, car) && !world::ejected(m, ped) && world::vehicle_alive(m, car);
        let holding = self.stability.key == Some((car, v.instance)) && self.stability.recovering;
        if self.stability.observe((car, v.instance), self.stream.seq, safe, v.rot) { return true; }
        if !holding {
            self.counts.unstable_holds += 1;
            if v.rot.iter().all(|a| a.is_finite()) && (v.rot[0].abs() >= 55. || v.rot[1].abs() >= 55.) {
                self.counts.roll_angles += 1;
            }
        }
        // Do not pull occupants out, freeze physics or restart tasks during a roll.
        self.boarding = None;
        self.driving_on = None;
        self.last_seat_try = Some(Instant::now());
        self.last_order = None;
        false
    }

    /// Moves `car` (the copy of theirs, or this player's car they drive)
    /// after their reported vehicle: snapped there when far off, else given
    /// their velocity plus a pull toward their place.
    fn follow(&mut self, m: &Mod, car: Guid, v: &Vehicle) {
        let at = v3(v.pos);
        let Some(car_at) = world::coords(m, car) else {
            dlog!(Debug, "partner", "could not read the position of the car they drive");
            return;
        };
        let vel = v3(v.vel);
        let gap = world::flat_distance(car_at, at);
        let speed = (vel.x * vel.x + vel.y * vel.y).sqrt();
        if gap > car_snap_m(speed) || (car_at.z - at.z).abs() > SNAP_Z_M {
            self.counts.car_snaps += 1;
            dlog!(Debug, "partner", "car snap: the copy was {gap:.2} m away ({:.2} m up/down), their speed {:.1} m/s", car_at.z - at.z, (vel.x * vel.x + vel.y * vel.y).sqrt());
            world::place(m, car, at, v.rot[2]);
            world::set_rotation(m, car, v3(v.rot));
            world::drive_at(m, car, vel, speed);
            return;
        }
        // Their velocity, plus a pull toward where they are now: the copy
        // keeps pace and closes small gaps without jumping.
        let (px, py, pz) = pull_toward(car_at, at);
        let corrected = Vector3::new(vel.x + px, vel.y + py, vel.z + pz);
        dlog!(Trace, "partner", "car: gap {gap:.2} m, velocity {} -> {}", debug::v(vel), debug::v(corrected));
        world::set_rotation(m, car, v3(v.rot));
        world::drive_at(m, car, corrected, speed);
    }

    /// They sit in `car`, this player's: at its wheel (`driving`) or beside.
    /// Notes the change, and no copy of theirs is kept on top of it.
    fn share(&mut self, m: &Mod, me: Option<Guid>, ped: Guid, car: Guid, driving: bool, seat: i8) {
        if !self.riding_mine && !self.driving_mine {
            self.counts.rides += 1;
            m.log("partner: riding together");
        }
        if driving && !self.driving_mine {
            self.counts.drives_mine += 1;
            self.looks = None;
            dlog!(Info, "partner", "they took the wheel of your car {car}: the stand-in drives it, and it is moved after their state");
            m.log("partner: they drive your car");
        } else if !driving && !self.riding_mine {
            dlog!(Info, "partner", "they ride in your car {car} (seat {seat}): the stand-in sits in it");
        }
        self.riding_mine = !driving;
        self.driving_mine = driving;
        self.ride_car = Some(car);
        self.drop_copy(m, me, ped);
    }

    fn drop_copy(&mut self, m: &Mod, me: Option<Guid>, ped: Guid) {
        if matches!(self.car, Slot::Empty) { return; }
        if let Slot::Asked { model, at, made: None, since, .. } = self.car {
            if !self.stream.lookup_due(Instant::now()) { return; }
            // Do not abandon a queued car simply because the sender stepped out.
            if let Some(guid) = find_spawn(m, at, model, &self.before_cars, me.and_then(|g| world::vehicle_of(m, g)), true)
                && world::vacant_except(m, guid, None) {
                self.car = Slot::Have { guid, model };
            } else if since.elapsed() < FIND_FOR {
                return;
            }
        }
        self.release_car(m, me, Some(ped));
    }

    /// Entry is a visual cue. Do not move the car or force a seat while
    /// the sender is still opening a door. Keep the direct seat path for
    /// late joins, fast departures and seats the animation cannot reach.
    fn boarding_wait(&mut self, m: &Mod, ped: Guid, car: Guid, v: &Vehicle) -> bool {
        let now = Instant::now();
        let speed = v.vel[0].hypot(v.vel[1]);
        if let Some(b) = &mut self.boarding {
            if (b.car, b.seat) != (car, v.seat) {
                world::stop(m, ped);
                self.boarding = None;
            } else if let Some(occupant) = world::ped_in_seat(m, car, i32::from(v.seat)) {
                if occupant != ped {
                    // A local player or NPC took the seat mid-animation.
                    world::stop(m, ped);
                    self.last_seat_try = Some(now);
                    self.boarding = None;
                    return true;
                }
                if !v.entering { self.boarding = None; }
                return v.entering;
            } else if b.wait(v.entering, speed, now) {
                return true;
            } else if !v.entering {
                self.boarding = None;
                self.last_seat_try = None;
                return false;
            } else {
                return true;
            }
        }
        if !v.entering { return false; }
        if speed <= 1.5 && (self.has_brain || !self.bare)
            && self.last_seat_try.is_none_or(|t| t.elapsed() >= SEAT_EVERY)
        {
            self.last_seat_try = Some(now);
            if i32::from(v.seat) < world::passenger_seats(m, car)
                && world::ped_in_seat(m, car, i32::from(v.seat)).is_none()
                && world::vehicle_of(m, ped).is_none()
                && world::coords(m, ped).zip(world::coords(m, car)).is_some_and(|(a,b)| a.distance(b) <= 6.0)
                && world::board_replica(m, ped, car, v.seat)
            {
                self.last_order = None;
                self.boarding = Some(Boarding { car, seat: v.seat, start: now, confirmed: None });
                dlog!(Debug, "partner", "playing door entry for seat {}", v.seat);
            }
        }
        true
    }

    /// Puts the stand-in in `seat` of `car` (tried at most once a second).
    /// True when it sits there.
    fn seat(&mut self, m: &Mod, ped: Guid, car: Guid, seat: i8) -> bool {
        let now = world::seat_of(m, ped, car);
        if now == Some(seat) {
            return true;
        }
        if self.last_seat_try.is_none_or(|t| t.elapsed() >= SEAT_EVERY) {
            // Someone else sits there (this player, mid seat swap): wait for
            // the states to settle rather than pull them out.
            if let Some(other) = world::ped_in_seat(m, car, i32::from(seat)).filter(|p| *p != ped) {
                self.last_seat_try = Some(Instant::now());
                dlog!(Debug, "partner", "the stand-in should be in seat {seat}, but {other} sits there: waiting (in seat {now:?})");
                return false;
            }
            self.last_seat_try = Some(Instant::now());
            self.counts.seat_tries += 1;
            if !world::seat_empty(m, car, i32::from(seat)) { return false; }
            dlog!(Debug, "partner", "seating the stand-in: in seat {now:?}, should be {seat} (try {})", self.counts.seat_tries);
            world::stop(m, ped);
            world::put_in(m, ped, car, i32::from(seat));
            self.last_order = None;
        }
        false
    }

    /// The copy's doors, engine, body and siren as theirs: set when they
    /// change, and all again every few seconds (the game's own driver AI
    /// can undo them).
    fn car_looks(&mut self, m: &Mod, car: Guid, v: &Vehicle) {
        let mut want = Looks { doors: v.doors, engine: v.engine, body: v.body, siren: v.siren };
        let had = match self.looks {
            Some((had, at)) if had == want && at.elapsed() < LOOKS_EVERY => return,
            Some((had, at)) if at.elapsed() < LOOKS_EVERY => Some(had),
            // First time, or time to put everything right again.
            _ => None,
        };
        for door in 0..world::DOORS {
            let open = want.doors & 1 << door != 0;
            if had.is_none_or(|h| (h.doors & 1 << door != 0) != open) {
                world::set_door(m, car, door, open);
            }
        }
        if had.is_none_or(|h| h.engine != want.engine) {
            world::set_engine(m, car, want.engine);
        }
        let applied = had.and_then(|h| h.body);
        if let Some(b) = want.body && body_due(want.body, applied)
        {
            world::set_body(m, car, b);
        } else {
            want.body = applied;
        }
        if had.is_none_or(|h| h.siren != want.siren) {
            world::set_siren(m, car, want.siren);
        }
        if had.is_some() {
            dlog!(Debug, "partner", "their car: doors {:06b}, engine {}, body {:?}, siren {}", want.doors, want.engine, want.body, want.siren);
        }
        // Partial updates must not postpone the periodic full refresh.
        let refreshed = self.looks.filter(|_| had.is_some()).map_or_else(Instant::now, |(_, at)| at);
        self.looks = Some((want, refreshed));
    }

    /// The copy of their car is no longer theirs: deleted, unless this
    /// player sits in it (then it stays, theirs to drive on).
    fn let_go_of_car(&mut self, m: &Mod, me: Option<Guid>, ped: Guid, car: Guid) {
        debug_assert_eq!(self.car.guid(), Some(car));
        self.release_car(m, me, Some(ped));
        self.last_order = None;
    }

    /// Off foot again: the stand-in out, the car copy gone.
    fn drop_car(&mut self, m: &Mod, me: Option<Guid>, ped: Guid) {
        self.ride_car = None;
        self.claimed = None;
        if self.riding_mine || self.driving_mine {
            self.riding_mine = false;
            self.driving_mine = false;
            dlog!(Info, "partner", "they got out of your car");
            if let Some(car) = world::vehicle_of(m, ped) {
                // Steps out of the door; the snap in `walk` catches it if
                // the game will not let it.
                world::leave_vehicle(m, ped, car);
                self.last_order = None;
                self.airborne_until = Some(Instant::now() + AIRBORNE);
            }
        }
        match self.car {
            Slot::Have { guid, .. } => {
                dlog!(Info, "partner", "they are on foot: letting go of the car copy {guid}");
                self.let_go_of_car(m, me, ped, guid);
            }
            Slot::Asked { .. } | Slot::Failed { .. } => self.drop_copy(m, me, ped),
            Slot::Empty => {}
        }
    }
}

/// Takes `ped` out of `car` before the car goes; gives back the car.
fn ped_out(m: &Mod, ped: Guid, car: Guid) -> Guid {
    if world::vehicle_of(m, ped) == Some(car)
        && let Some(at) = world::coords(m, ped)
    {
        world::stop(m, ped);
        world::place(m, ped, Vector3::new(at.x + 2.0, at.y, at.z), world::heading(m, ped).unwrap_or(0.0));
    }
    car
}

/// Allow a running traversal task to finish across a short ledge. Never
/// protect a large teleport or prolong the deadline from repeated packets.
fn protected_crossing(at: Vector3, s: &PlayerState, active: bool) -> bool {
    active && world::flat_distance(at, v3(s.pos)) <= 2.5
        && (at.z - s.pos[2]).abs() <= 6.0
        && s.has(flags::CLIMBING | flags::JUMPING | flags::FALLING)
}

/// Interpolate only small horizontal corrections. Never interpolate across
/// a scene, a stop, a reversal, a large packet gap or a change of floor.
#[derive(Default)]
struct FootMotion {
    last: Option<(Instant, [f32; 3], [f32; 3])>,
}

impl FootMotion {
    fn filter(&mut self, p: &mut PlayerState, now: Instant, inactive: bool) {
        let old = self.last.take();
        if inactive || p.vehicle.is_some() || p.scene || p.dead
            || p.has(flags::CLIMBING | flags::JUMPING | flags::FALLING | flags::RAGDOLL
                | flags::SWIMMING | flags::DIVING | flags::DOWNED | flags::SPECTATING)
            || p.vel[0].hypot(p.vel[1]) <= MOVING_MPS {
            return;
        }
        if let Some((last, pos, vel)) = old {
            let dt = now.saturating_duration_since(last).as_secs_f32();
            if dt < 0.2 && (p.pos[2] - pos[2]).abs() < 0.5
                && (p.pos[0] - pos[0]).hypot(p.pos[1] - pos[1]) < 2.0
                && vel[0] * p.vel[0] + vel[1] * p.vel[1] > 0.0 {
                let weight = 1.0 - (-dt / 0.065).exp();
                for k in 0..2 {
                    let expected = pos[k] + vel[k] * dt;
                    p.pos[k] = expected + (p.pos[k] - expected) * weight;
                }
            }
        }
        self.last = Some((now, p.pos, p.vel));
    }
}

/// Their state moved `lead_s` seconds on along their velocity (on foot
/// and in a vehicle).
pub fn predicted(s: &PlayerState, lead_s: f32) -> PlayerState {
    let mut p = s.clone();
    let step = |pos: &mut [f32; 3], vel: [f32; 3]| {
        for k in 0..3 {
            pos[k] += vel[k] * lead_s;
        }
    };
    if s.vehicle.is_some() || s.has(flags::SWIMMING | flags::DIVING) {
        step(&mut p.pos, s.vel);
    } else if !s.has(flags::CLIMBING | flags::JUMPING | flags::FALLING | flags::RAGDOLL) {
        let lead = lead_s.min(0.18).min(1.2 / s.vel[0].hypot(s.vel[1]).max(MOVING_MPS));
        p.pos[0] += s.vel[0] * lead;
        p.pos[1] += s.vel[1] * lead;
    }
    if let Some(v) = &mut p.vehicle {
        step(&mut v.pos, v.vel);
    }
    p
}

/// How far a car copy may be from where it should be before it is put
/// there: more at speed, where a state's age is many metres.
pub fn car_snap_m(speed: f32) -> f32 {
    CAR_SNAP_M.max(speed * CAR_SNAP_S)
}

/// The push (m/s) that closes the gap from `from` to `to`, at most
/// [`CAR_PULL_MAX`] across and half that up and down.
pub fn pull_toward(from: Vector3, to: Vector3) -> (f32, f32, f32) {
    let pull = 1.5;
    let (mut x, mut y) = ((to.x - from.x) * pull, (to.y - from.y) * pull);
    let flat = (x * x + y * y).sqrt();
    if flat > CAR_PULL_MAX {
        x *= CAR_PULL_MAX / flat;
        y *= CAR_PULL_MAX / flat;
    }
    let z = ((to.z - from.z) * pull).clamp(-CAR_PULL_MAX / 2.0, CAR_PULL_MAX / 2.0);
    (x, y, z)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_local_player_handle_is_relinquished_without_deletion() {
        let guid = Guid { low: 17, high: 1 };
        let mut p = Partner { ped: Slot::Have { guid, model: 21 }, ..Default::default() };
        assert!(!p.protect_player(Guid { low: 18, high: 1 }));
        assert!(p.protect_player(guid));
        assert!(p.ped().is_none());
        assert_eq!(p.counts.deletes, 0);
    }

    #[test]
    fn pending_search_is_throttled_but_gets_a_new_window_on_recovery() {
        let now = Instant::now();
        let mut p = Partner::default();
        assert!(p.stream.lookup_due(now));
        assert!(!p.stream.lookup_due(now + Duration::from_millis(99)));
        assert!(p.stream.lookup_due(now + Duration::from_millis(100)));
        p.prepare(true, false, None, None);
        assert!(p.prepare(false, false, Some(5), Some(15.0)));
        assert!(!p.prepare(false, false, Some(6), Some(15.0)));
        assert!(p.stream.next_lookup.is_none());
    }

    #[test]
    fn fades_and_gaps_require_two_distinct_fresh_packets() {
        let mut gate = Gate::Open.advance(true, false, Some(8));
        assert_eq!(gate, Gate::Loading);
        gate = gate.advance(false, true, None);
        assert_eq!(gate, Gate::Interrupted);
        gate = gate.advance(false, false, Some(u32::MAX));
        assert_eq!(gate.advance(false, false, Some(u32::MAX)), gate);
        assert_eq!(gate.advance(false, false, Some(u32::MAX - 1)), gate);
        assert_eq!(gate.advance(false, false, Some(0)), Gate::Open);
        assert_eq!(gate.advance(false, true, Some(0)), Gate::Interrupted);
    }

    #[test]
    fn distant_spawns_have_hysteresis_and_reunion_is_one_shot() {
        let mut p = Partner::default();
        for (metres, far) in [(5000.0, true), (400.0, true), (350.0, false), (400.0, false)] {
            assert!(!p.prepare(false, false, Some(1), Some(metres)));
            assert_eq!(p.stream.far, far);
        }
        assert!(p.take_reunion());
        assert!(!p.take_reunion());
    }

    #[test]
    fn a_model_change_needs_confirmation_from_a_newer_state() {
        let mut stream = Lifecycle { seq: Some(5), ..Default::default() };
        assert!(!stream.confirm_change(8));
        assert!(!stream.confirm_change(8));
        stream.seq = Some(6);
        assert!(!stream.confirm_change(7));
        stream.seq = Some(7);
        assert!(stream.confirm_change(7));
    }

    #[test]
    fn repeated_streaming_losses_back_off_and_recover() {
        let mut s = Lifecycle::default();
        let now = Instant::now();
        for _ in 0..10 { s.lost(now); }
        assert!(s.cooling(now + Duration::from_secs(3)));
        assert!(!s.cooling(now + Duration::from_secs(4)));
        let after = now + Duration::from_secs(11);
        s.lost(after);
        assert!(!s.cooling(after + Duration::from_millis(250)));
    }

    #[test]
    fn manual_vehicle_refresh_requires_a_stationary_matching_driver() {
        let mut v = Vehicle { instance: 9, seat: -1, ..Default::default() };
        assert!(Partner::refreshable_driver(&v, 9));
        assert!(!Partner::refreshable_driver(&v, 8));
        v.vel[0] = 1.0;
        assert!(!Partner::refreshable_driver(&v, 9));
        v.vel[0] = 0.0;
        v.entering = true;
        assert!(!Partner::refreshable_driver(&v, 9));
        v.entering = false;
        v.seat = 0;
        assert!(!Partner::refreshable_driver(&v, 9));
    }

    #[test]
    fn ride_waits_for_driver_protection_after_a_delayed_seat() {
        let car = Guid { low: 1, high: 1 };
        let ped = Guid { low: 2, high: 1 };
        let mut p = Partner { car: Slot::Have { guid: car, model: 77 },
            ped: Slot::Have { guid: ped, model: 99 }, copy_instance: 7, ..Default::default() };
        assert_eq!(p.protected_ride(), None);
        p.exclusive = Some((car, ped));
        assert_eq!(p.protected_ride(), Some(7));
        p.stability.recovering = true;
        assert_eq!(p.protected_ride(), None);
        p.stability.recovering = false;
        p.forget_car();
        assert_eq!(p.protected_ride(), None);
    }

    #[test]
    fn approved_swap_only_applies_to_this_replica() {
        let car = Guid { low: 1, high: 1 };
        let other = Guid { low: 2, high: 1 };
        let p = Partner { car: Slot::Have { guid: car, model: 77 }, ..Default::default() };
        assert!(p.unauthorized_driver(Some(car), None));
        assert!(p.unauthorized_driver(Some(car), Some(other)));
        assert!(!p.unauthorized_driver(Some(other), None));
        assert!(!p.unauthorized_driver(Some(car), Some(car)));
    }

    #[test]
    fn rollover_waits_for_three_distinct_safe_samples() {
        let mut state = Stability::default();
        let key = (Guid { low: 7, high: 1 }, 9);
        assert!(state.observe(key, Some(0), true, [24., 25., 179.]));
        assert!(!state.observe(key, Some(1), true, [-67., 94., -35.]));
        for seq in [Some(2), Some(2), None, Some(3)] {
            assert!(!state.observe(key, seq, true, [0.; 3]));
        }
        assert!(state.observe(key, Some(4), true, [0.; 3]));
        assert!(!state.observe(key, Some(5), false, [0.; 3]));
        assert!(state.observe((key.0, 10), Some(6), true, [0.; 3]));
        assert!(!state.observe(key, Some(7), true, [f32::NAN; 3]));
    }

    #[test]
    fn losing_a_car_invalidates_its_cached_identity_and_seat_state() {
        let mut p = Partner {
            car: Slot::Have { guid: Guid { low: 7, high: 1 }, model: 45 },
            exclusive: Some((Guid::NONE, Guid::NONE)), approved_driver: Some(Guid::NONE),
            copy_instance: 19, last_seat_try: Some(Instant::now()), parked: true, plate_window: crate::car_style::PlateWindow::spawn(Instant::now()),
            ..Default::default()
        };
        assert_eq!(p.copy_instance(), Some(19));
        p.forget_car();
        assert_eq!(p.copy_instance(), None);
        assert!(p.exclusive.is_none() && p.approved_driver.is_none());
        assert!(!p.parked && !p.plate_window.active() && p.last_seat_try.is_none());
    }


    #[test]
    fn queued_spawn_never_steals_the_player_or_a_preexisting_entity() {
        let me = Guid { low: 1, high: 0 };
        let old = Guid { low: 2, high: 0 };
        let copy = Guid { low: 3, high: 0 };
        let other = Guid { low: 4, high: 0 };
        assert_eq!(unique_spawn([old, me].into_iter(), &[old], Some(me)), None);
        assert_eq!(unique_spawn([me, copy, old].into_iter(), &[old], Some(me)), Some(copy));
        assert_eq!(unique_spawn([copy, other].into_iter(), &[old], Some(me)), None);
    }

    #[test]
    fn switching_identical_models_replaces_the_old_copy() {
        let mut v = Vehicle { instance: 3, model: 42, ..Default::default() };
        assert!(changed_car(42, 2, &v));
        assert!(!changed_car(42, 3, &v));
        v.seat = 1;
        assert!(!changed_car(42, 3, &v));
        assert!(changed_car(43, 3, &v));
    }

    #[test]
    fn gradual_car_damage_uses_the_last_applied_value() {
        assert!(!body_due(Some(0.99), Some(1.0)));
        assert!(body_due(Some(0.97), Some(1.0)));
        assert!(body_due(Some(0.5), None));
        assert!(!body_due(None, Some(0.5)));
    }

    #[test]
    fn reload_waits_for_the_weapon_and_only_requests_once() {
        let mut reload = Reload::default();
        let mut s = PlayerState { weapon: world::PISTOL, flags: flags::RELOADING, ..Default::default() };
        assert!(!reload.request(&s, false));
        assert!(reload.request(&s, true));
        assert!(!reload.request(&s, true));
        s.flags = 0;
        assert!(!reload.request(&s, true));
        s.flags = flags::RELOADING;
        assert!(reload.request(&s, true));
        s.flags |= flags::DOWNED;
        assert!(!reload.request(&s, true));
    }

    #[test]
    fn replay_requires_the_correct_weapon_and_audible_shots() {
        let mut s = PlayerState { weapon: 1, shots: 255, aim: Some([1.0; 3]), ..Default::default() };
        assert_eq!(replay_count(&s, 1), MAX_SHOTS);
        assert_eq!(replay_count(&s, 2), 0);
        s.suppressed = true;
        assert_eq!(replay_count(&s, 1), 0);
        s.suppressed = false;
        for flag in [flags::DOWNED, flags::SPECTATING, flags::RELOADING] {
            s.flags = flag;
            assert_eq!(replay_count(&s, 1), 0);
        }
    }

    #[test]
    fn foot_motion_softens_jitter_but_accepts_stops_turns_and_teleports() {
        let t = Instant::now();
        let mut filter = FootMotion::default();
        let mut p = PlayerState { vel: [4., 0., 0.], ..Default::default() };
        filter.filter(&mut p, t, false);
        p.pos[0] = 0.8;
        filter.filter(&mut p, t + Duration::from_millis(50), false);
        assert!(p.pos[0] > 0.2 && p.pos[0] < 0.8);
        for (i, x, vx) in [(2, 0.3, -4.), (3, -12., -4.), (4, -12.1, 0.)] {
            p.pos[0] = x;
            p.vel[0] = vx;
            filter.filter(&mut p, t + Duration::from_millis(50 * i), false);
            assert_eq!(p.pos[0], x);
        }
    }

    #[test]
    fn climbing_uses_real_height_and_a_bounded_grace_period() {
        let here = Vector3::new(0., 0., 0.);
        let mut s = PlayerState { flags: flags::CLIMBING, vel: [8., 0., 7.],
            pos: [0., 0., 4.], ..Default::default() };
        assert_eq!(predicted(&s, 0.5).pos, s.pos);
        assert!(protected_crossing(here, &s, true));
        assert!(!protected_crossing(here, &s, false));
        s.pos[2] = 12.;
        assert!(!protected_crossing(here, &s, true));
        s.flags = 0;
        let ahead = predicted(&s, 0.5);
        assert!(ahead.pos[0] <= 1.2 && ahead.pos[2] == 12.);
    }

    #[test]
    fn a_state_is_played_ahead_by_its_age() {
        let mut st = PlayerState { pos: [0.0, 0.0, 10.0], vel: [40.0, 0.0, 0.0], ..PlayerState::default() };
        st.vehicle = Some(Vehicle { pos: [1.0, 2.0, 3.0], vel: [0.0, -20.0, 0.0], ..Vehicle::default() });
        let p = predicted(&st, 0.25);
        assert_eq!(p.pos, [10.0, 0.0, 10.0]);
        assert_eq!(p.vehicle.unwrap().pos, [1.0, -3.0, 3.0]);
        assert_eq!(predicted(&st, 0.0), st);
    }

    #[test]
    fn a_fast_car_is_snapped_only_when_far_off_and_pulled_gently() {
        assert_eq!(car_snap_m(0.0), CAR_SNAP_M);
        assert_eq!(car_snap_m(40.0), 24.0);
        let (x, y, z) = pull_toward(Vector3::new(0.0, 0.0, 0.0), Vector3::new(30.0, 40.0, 20.0));
        assert!(((x * x + y * y).sqrt() - CAR_PULL_MAX).abs() < 1e-3);
        assert!((x / y - 0.75).abs() < 1e-3, "keeps its direction");
        assert_eq!(z, CAR_PULL_MAX / 2.0);
        let (x, y, _) = pull_toward(Vector3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
        assert_eq!((x, y), (1.5, 0.0), "a small gap is closed as before");
    }

    use super::*;

    fn standing(x: f32, y: f32, heading: f32) -> PlayerState {
        PlayerState { pos: [x, y, 0.0], heading, ..Default::default() }
    }

    fn stride(x: f32) -> PlayerState {
        PlayerState { vel: [6., 0., 0.], flags: flags::SPRINTING, ..standing(x, 0., 0.) }
    }

    #[test]
    fn pursuit_replays_threshold_crossing_without_placing_a_running_replica() {
        let mut p = Pursuit::default();
        let mut totals = Counts::default();
        let start = Instant::now();
        for (seq, gap) in [5.7, 5.9, 6.01, 6.13, 5.8, 4.9].into_iter().enumerate() {
            let at = Vector3::new(seq as f32 * 0.9, 0., 0.);
            let s = stride(at.x + gap);
            let raw = stride(s.pos[0] - 0.3);
            let pace = p.observe(start + Duration::from_millis(seq as u64 * 150),
                at, &s, Some((&raw, seq as u32)), &mut totals);
            assert!(matches!(paced_order(at, 0., &s, pace), Order::Go { speed: 3., .. }));
        }
        assert_eq!((totals.foot_samples, totals.foot_render_over, totals.foot_raw_over), (6, 2, 0));
        assert_eq!(totals.foot_active, Duration::from_millis(750));
        assert!((totals.foot_progress_m - 4.5).abs() < 0.01);
    }

    #[test]
    fn pursuit_requires_real_progress_and_expires_even_while_sprinting() {
        for blocked in [false, true] {
            let mut p = Pursuit::default();
            let mut totals = Counts::default();
            let start = Instant::now();
            let end = if blocked { 2 } else { 8 };
            for seq in 0..=end {
                let at = Vector3::new(if blocked && seq == 2 { 0.9 } else { seq as f32 * 0.9 }, 0., 0.);
                let s = stride(seq as f32 * 0.9 + if seq < 2 { 5.9 } else { 6.1 });
                let now = start + Duration::from_millis(seq as u64 * 150);
                let pace = p.observe(now, at, &s, Some((&s, seq)), &mut totals);
                assert_eq!(matches!(paced_order(at, 0., &s, pace), Order::Snap { .. }), seq == end);
            }
        }
    }

    #[test]
    fn pursuit_steps_up_and_down_without_replaying_packets() {
        let mut p = Pursuit::default();
        let mut totals = Counts::default();
        let start = Instant::now();
        for (i, (gap, expected)) in [(2.4, 0), (2.6, 2), (3.2, 2), (3.9, 2), (4.6, 3), (4.3, 3), (3.4, 2), (2.4, 2), (1.4, 0)].into_iter().enumerate() {
            let x = [0., 0.2, 0.45, 0.70, 0.95, 1.65, 2.95, 4.35, 5.75][i];
            let at = Vector3::new(x, 0., 0.);
            let s = PlayerState { flags: flags::WALKING, vel: [1.6, 0., 0.], ..standing(at.x + gap, 0., 0.) };
            let now = start + Duration::from_millis(i as u64 * 250);
            for _ in 0..3 {
                let pace = p.observe(now, at, &s, Some((&s, i as u32)), &mut totals);
                assert_eq!(pace, expected);
                assert!(matches!(paced_order(at, 0., &s, pace), Order::Go { speed, .. } if speed == expected.max(1) as f32));
            }
        }
        assert_eq!((totals.foot_samples, totals.foot_catchups), (9, 1));
    }

    #[test]
    fn pursuit_resets_for_stops_turns_teleports_aim_and_visibility_loss() {
        let start = Instant::now();
        for next in [standing(5., 0., 0.), PlayerState { vel: [0., 6., 0.], ..stride(6.) },
            stride(23.), PlayerState { flags: flags::AIMING, ..stride(6.) },
            PlayerState { scene: true, ..stride(6.) }] {
            let mut p = Pursuit::default();
            let mut totals = Counts::default();
            let at = Vector3::new(0., 0., 0.);
            p.observe(start, at, &stride(5.), Some((&stride(5.), 1)), &mut totals);
            assert_eq!(p.observe(start + Duration::from_millis(150), Vector3::new(1., 0., 0.),
                &stride(6.), Some((&stride(6.), 2)), &mut totals), 3);
            assert_eq!(p.observe(start + Duration::from_millis(300), at, &next, Some((&next, 3)), &mut totals), 0);
            assert_eq!(p.observe(start + Duration::from_millis(450), at, &stride(6.1), Some((&stride(6.1), 4)), &mut totals), 0);
        }
    }

    #[test]
    fn pursuit_rates_exclude_missing_updates_and_count_repeated_corrections() {
        let mut p = Pursuit::default();
        let mut totals = Counts::default();
        let start = Instant::now();
        for (seq, ms) in [0, 150, 300, 5000, 5150].into_iter().enumerate() {
            let now = start + Duration::from_millis(ms);
            p.observe(now, Vector3::new(0., 0., 0.), &stride(7.), Some((&stride(7.), seq as u32)), &mut totals);
            if seq > 0 { p.corrected(now, &mut totals); }
        }
        assert_eq!((totals.foot_active.as_millis(), totals.foot_corrections, totals.foot_repeats), (450, 4, 2));
    }

    #[test]
    fn far_behind_snaps() {
        let s = standing(10.0, 0.0, 0.0);
        assert_eq!(foot_order(Vector3::new(0.0, 0.0, 0.0), 0.0, &s), Order::Snap { at: Vector3::new(10.0, 0.0, 0.0), heading: 0.0 });
        // Another floor counts as far too.
        let s = PlayerState { pos: [0.5, 0.0, 5.0], ..Default::default() };
        assert!(matches!(foot_order(Vector3::new(0.0, 0.0, 0.0), 0.0, &s), Order::Snap { .. }));
    }

    #[test]
    fn sprint_target_and_stop_do_not_keep_running_past_a_corner() {
        let here = Vector3::new(0., 0., 0.);
        let sprint = PlayerState { vel: [0., 8., 0.], flags: flags::SPRINTING, ..Default::default() };
        let go = foot_order(here, 0., &sprint);
        assert!(matches!(go, Order::Go { to, speed: 3., .. } if to.y == MAX_LEAD_M));
        let stopped = PlayerState::default();
        let final_step = settle(Some(go), Order::Hold, &stopped);
        assert!(matches!(final_step, Order::Go { to, heading: Some(_), .. } if to == here));
        assert!(worth_giving(Some((Duration::ZERO, go)), final_step));
        assert_eq!(settle(Some(final_step), Order::Hold, &stopped), Order::Hold);
        let walk = Order::Go { to: here, speed: 1., heading: None };
        assert!(!worth_giving(Some((Duration::from_millis(50), go)), walk));
        assert!(worth_giving(Some((Duration::from_millis(100), go)), walk));
    }

    #[test]
    fn boarding_grace_ends_when_confirmed_moving_or_timed_out() {
        let start = Instant::now();
        let mut b = Boarding { car: Guid::NONE, seat: 0, start, confirmed: None };
        assert!(b.wait(true, 0., start));
        assert!(b.confirmed.is_none());
        assert!(b.wait(false, 0., start + Duration::from_secs(1)));
        assert!(!b.wait(false, 2., start + Duration::from_secs(1)));
        assert!(!b.wait(false, 0., start + Duration::from_millis(1650)));
        assert!(!b.wait(true, 0., start + Duration::from_secs(3)));
    }

    #[test]
    fn moving_goes_ahead_at_their_pace() {
        let s = PlayerState { pos: [0.0, 0.0, 0.0], vel: [0.0, 6.0, 0.0], ..Default::default() };
        let Order::Go { to, speed, heading } = foot_order(Vector3::new(0.0, -1.0, 0.0), 0.0, &s) else { panic!() };
        assert_eq!(speed, 3.0);
        assert!(to.y > 0.0, "aims ahead of them");
        assert_eq!(heading, None);
    }

    #[test]
    fn their_own_gait_wins_over_their_speed() {
        // Jogging slowly uphill still runs; a fast walk still walks.
        let run = PlayerState { vel: [0.0, 1.5, 0.0], flags: flags::RUNNING, ..Default::default() };
        assert!(matches!(foot_order(Vector3::new(0.0, 0.0, 0.0), 0.0, &run), Order::Go { speed, .. } if speed == 2.0));
        let walk = PlayerState { vel: [0.0, 3.0, 0.0], flags: flags::WALKING, ..Default::default() };
        assert!(matches!(foot_order(Vector3::new(0.0, 0.0, 0.0), 0.0, &walk), Order::Go { speed, .. } if speed == 1.0));
        assert_eq!(gait_of(&PlayerState { flags: flags::SPRINTING, ..Default::default() }, 0.0), 3.0);
    }

    #[test]
    fn aiming_raises_the_weapon_standing_or_moving() {
        let aim = [5.0, 5.0, 1.0];
        let standing = PlayerState { aim: Some(aim), flags: flags::AIMING, ..Default::default() };
        let Order::Aim { to, at, .. } = foot_order(Vector3::new(0.1, 0.0, 0.0), 0.0, &standing) else { panic!() };
        assert_eq!(at, Vector3::new(5.0, 5.0, 1.0));
        assert!(to.z >= world::STAND, "out of reach above, so the task holds");
        let moving = PlayerState { vel: [3.0, 0.0, 0.0], ..standing.clone() };
        let Order::Aim { to, speed, .. } = foot_order(Vector3::new(0.0, 0.0, 0.0), 0.0, &moving) else { panic!() };
        assert!(to.x > 0.0 && to.z < 1.0);
        assert!(speed <= 2.0, "nobody sprints while aiming");
        // An aim point without the aim button is old: ignored.
        let stale = PlayerState { aim: Some(aim), ..Default::default() };
        assert_eq!(foot_order(Vector3::new(0.0, 0.0, 0.0), 0.0, &stale), Order::Hold);
    }

    #[test]
    fn standing_nearby_walks_to_the_spot_then_turns_then_holds() {
        let s = standing(2.0, 0.0, 90.0);
        assert!(matches!(foot_order(Vector3::new(0.0, 0.0, 0.0), 0.0, &s), Order::Go { speed, heading: Some(h), .. } if speed == 1.0 && h == 90.0));
        assert_eq!(foot_order(Vector3::new(2.0, 0.1, 0.0), 0.0, &s), Order::Turn(90.0));
        assert_eq!(foot_order(Vector3::new(2.0, 0.1, 0.0), 80.0, &s), Order::Hold);
    }

    #[test]
    fn orders_are_not_repeated_every_frame() {
        let go = |x: f32| Order::Go { to: Vector3::new(x, 0.0, 0.0), speed: 2.0, heading: None };
        let ms = Duration::from_millis;
        assert!(worth_giving(None, go(0.0)));
        assert!(!worth_giving(Some((ms(10), go(0.0))), go(0.5)));
        assert!(!worth_giving(Some((ms(300), go(0.0))), go(0.5)), "too small a move");
        assert!(worth_giving(Some((ms(300), go(0.0))), go(3.0)));
        assert!(worth_giving(Some((ms(1100), go(0.0))), go(0.5)), "refreshed now and then");
        let aim = |x: f32| Order::Aim { to: Vector3::new(0.0, 0.0, 5.0), at: Vector3::new(x, 10.0, 0.0), speed: 1.0 };
        assert!(!worth_giving(Some((ms(300), aim(0.0))), aim(1.0)));
        assert!(worth_giving(Some((ms(300), aim(0.0))), aim(4.0)), "the aim moved");
        assert!(worth_giving(Some((ms(5), go(0.0))), Order::Snap { at: Vector3::new(0.0, 0.0, 0.0), heading: 0.0 }));
        assert!(!worth_giving(None, Order::Hold));
    }

    #[test]
    fn riding_along_needs_their_passenger_seat_beside_this_players_car() {
        let theirs = Vehicle { model: 7, seat: 0, pos: [1.0, 1.0, 0.0], ..Default::default() };
        let here = Vector3::new(0.0, 0.0, 0.0);
        assert!(rides_with_me(&theirs, Some((7, here)), RIDE_MATCH_M));
        assert!(!rides_with_me(&theirs, Some((8, here)), RIDE_MATCH_M), "another model");
        assert!(!rides_with_me(&theirs, Some((7, Vector3::new(50.0, 0.0, 0.0))), RIDE_MATCH_M), "too far");
        assert!(!rides_with_me(&Vehicle { seat: -1, ..theirs.clone() }, Some((7, here)), RIDE_MATCH_M), "they drive");
        assert!(!rides_with_me(&theirs, None, RIDE_MATCH_M), "this player is on foot");
        // At speed their place lags: still riding 20 m off at 40 m/s.
        let lagging = Vehicle { pos: [20.0, 0.0, 0.0], ..theirs.clone() };
        assert!(!rides_with_me(&lagging, Some((7, here)), ride_reach(false, 40.0)), "not yet riding: 8 m");
        assert!(rides_with_me(&lagging, Some((7, here)), ride_reach(true, 40.0)), "riding: the lag allowed for");
        assert!(ride_reach(true, 500.0) <= RIDE_KEEP_MAX_M);
    }

    #[test]
    fn their_seat_in_this_players_car_decides_ride_drive_or_swap() {
        let here = Some((7, Vector3::new(0.0, 0.0, 0.0)));
        let beside = Vehicle { model: 7, seat: 0, pos: [1.0, 1.0, 0.0], ..Default::default() };
        let wheel = Vehicle { seat: -1, ..beside.clone() };
        // Beside this player, whoever drives.
        assert_eq!(shared_car(&beside, here, true, RIDE_MATCH_M), Shared::Ride);
        assert_eq!(shared_car(&beside, here, false, RIDE_MATCH_M), Shared::Ride);
        // At the wheel of the car this player sits in beside them, or got out of.
        assert_eq!(shared_car(&wheel, here, false, RIDE_MATCH_M), Shared::Drive);
        // Both at the wheel: a swap one state behind.
        assert_eq!(shared_car(&wheel, here, true, RIDE_MATCH_M), Shared::BothAtWheel);
        // Their own car: another model, too far, or this player on foot.
        assert_eq!(shared_car(&wheel, Some((8, Vector3::new(0.0, 0.0, 0.0))), false, RIDE_MATCH_M), Shared::No);
        assert_eq!(shared_car(&wheel, Some((7, Vector3::new(50.0, 0.0, 0.0))), false, RIDE_MATCH_M), Shared::No);
        assert_eq!(shared_car(&wheel, None, false, RIDE_MATCH_M), Shared::No);
        // Driving at speed their place lags: still this car once they drive it.
        let lagging = Vehicle { pos: [20.0, 0.0, 0.0], ..wheel.clone() };
        assert_eq!(shared_car(&lagging, here, false, ride_reach(false, 40.0)), Shared::No);
        assert_eq!(shared_car(&lagging, here, false, ride_reach(true, 40.0)), Shared::Drive);
        // Riding agrees with the older test.
        assert_eq!(shared_car(&beside, here, false, RIDE_MATCH_M) == Shared::Ride, rides_with_me(&beside, here, RIDE_MATCH_M));
    }

    #[test]
    fn the_copy_is_adopted_only_from_its_wheel() {
        let copy = Guid { low: 1, high: 2 };
        let other = Guid { low: 3, high: 4 };
        assert!(adopts_copy(Some(copy), Some(copy), Some(-1)));
        assert!(!adopts_copy(Some(copy), Some(copy), Some(0)), "a passenger rides along");
        assert!(!adopts_copy(Some(copy), Some(copy), None), "seat unknown");
        assert!(!adopts_copy(Some(copy), Some(other), Some(-1)), "another car");
        assert!(!adopts_copy(Some(copy), None, None), "on foot");
        assert!(!adopts_copy(None, None, Some(-1)), "no copy");
    }

    #[test]
    fn headings_compare_across_north() {
        assert!(angle_between(355.0, 5.0) < 11.0);
        assert!(angle_between(0.0, 180.0) > 179.0);
    }

    #[test]
    fn gaits_follow_speed() {
        assert_eq!(gait(1.4), 1.0);
        assert_eq!(gait(4.0), 2.0);
        assert_eq!(gait(7.0), 3.0);
    }
}
