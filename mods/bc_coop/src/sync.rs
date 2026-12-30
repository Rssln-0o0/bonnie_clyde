//! What this game tells the other one, and the host's world on the guest.
//!
//! The clock and weather follow SixM's way (`mods/sixm/src/combat.rs`,
//! `world.rs`, GPL-3.0-or-later): stop the guest's clock and set it to the
//! host's once a second, and hold the weather at the host's blend.
//!
//! The calendar date goes along too (`GET_CLOCK_DAY_OF_MONTH`,
//! `GET_CLOCK_MONTH`, `GET_CLOCK_YEAR`, `SET_CLOCK_DATE`). None of those is
//! confirmed in this build yet: the first answers are logged, a date that
//! makes no sense is never sent or set, and the guest stops setting it if
//! three tries in a row do not take.
//!
//! Rain and wind go the same way (`GET_RAIN_LEVEL`, `GET_WIND_SPEED`,
//! `SET_RAIN`, `SET_WIND_SPEED`, all named in the catalogue but untested in
//! this build). The guest holds the host's weather blend already, and the
//! blend may carry the rain and wind by itself: so the guest sets them only
//! when its own reading stays off the host's for two seconds, and from then
//! on follows the host's changes. There is no native to read the wind's
//! direction (none falls between `GET_CURR_WEATHER_STATE` and
//! `GET_WIND_SPEED`) or to set it, so it is not followed. The game takes the
//! stronger of its own wind and the one set: it can be raised, not calmed.
//!
//! The guest's side of rain and wind is experimental and on by default
//! (`air_sync` in `settings.txt`, `mod coop sync air on|off`, the menu's
//! Synchronization > "Follow the host's rain and wind"): with it off the guest
//! never calls those natives, and turning it off gives back what was set.
//! When the host stops sending one of them, the guest lets go of it too.

use std::time::{Duration, Instant};

use coop_net::{PlayerState, Role, Rules, Session, Vehicle, WorldState};
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Result4, Vector3};

use crate::debug::dlog;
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

/// The natives this module calls itself (the rest go through `world.rs`),
/// to check against the game at load.
pub const NATIVES: &[(&str, u64)] = &[
    ("GET_CLOCK_DAY_OF_MONTH", n::GET_CLOCK_DAY_OF_MONTH),
    ("GET_CLOCK_MONTH", n::GET_CLOCK_MONTH),
    ("GET_CLOCK_YEAR", n::GET_CLOCK_YEAR),
    ("SET_CLOCK_DATE", n::SET_CLOCK_DATE),
    ("GET_RAIN_LEVEL", n::GET_RAIN_LEVEL),
    ("GET_WIND_SPEED", n::GET_WIND_SPEED),
    ("SET_RAIN", n::SET_RAIN),
    ("SET_WIND_SPEED", n::SET_WIND_SPEED),
];

/// A calendar date as the game counts it: day of month (1-31), month (0-11),
/// year.
pub type Date = (u8, u8, u16);

/// The years a date may have and still be taken for real.
const YEARS: std::ops::RangeInclusive<i32> = 1900..=2200;
/// Failed tries in a row after which the guest stops setting the date.
const DATE_TRIES: u8 = 3;

/// Days in month `month` (0-11) of `year`.
fn days_in(month: u8, year: u16) -> u8 {
    match month {
        1 if (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400) => {
            29
        }
        1 => 28,
        3 | 5 | 8 | 10 => 30,
        _ => 31,
    }
}

/// The date the three clock reads add up to, if it is a real one.
fn date_of(day: i32, month: i32, year: i32) -> Option<Date> {
    if !(0..12).contains(&month) || !YEARS.contains(&year) {
        return None;
    }
    let (month, year) = (month as u8, year as u16);
    (1..=i32::from(days_in(month, year)))
        .contains(&day)
        .then_some((day as u8, month, year))
}

/// Whether a date from the other game is one to set.
fn date_sane(d: Date) -> bool {
    date_of(i32::from(d.0), i32::from(d.1), i32::from(d.2)).is_some()
}

/// This game's calendar date; `None` when it cannot be read or makes no sense.
/// `raw` gets what the natives said, for the log.
fn read_date(m: &Mod, raw: &mut Option<(i32, i32, i32)>) -> Option<Date> {
    let day = nat!(m, GET_CLOCK_DAY_OF_MONTH, &Args::new())?.int();
    let month = nat!(m, GET_CLOCK_MONTH, &Args::new())?.int();
    let year = nat!(m, GET_CLOCK_YEAR, &Args::new())?.int();
    *raw = Some((day, month, year));
    date_of(day, month, year)
}

/// What the host's game sends with its world besides the clock and weather,
/// from other features (`savesync.rs`, `crowd/`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostExtras {
    /// [`WorldState::save`].
    pub save: Option<u64>,
    /// [`WorldState::crowd`].
    pub crowd: bool,
}

/// What the guest knows about setting the host's date.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DateApply {
    /// Not tried yet.
    #[default]
    Untried,
    /// Set to this; whether it took is looked at next time.
    Set { to: Date, misses: u8 },
    /// Given up: the game does not keep the date set.
    Off,
}

/// How often the host sends, and the guest applies, the world.
const WORLD_EVERY: Duration = Duration::from_secs(1);

fn world_fresh(age: Option<Duration>) -> bool {
    age.is_some_and(|age| age <= WORLD_EVERY * 3)
}

#[test]
fn missing_or_expired_world_is_not_applied() {
    assert!(!world_fresh(None));
    assert!(world_fresh(Some(Duration::from_secs(3))));
    assert!(!world_fresh(Some(Duration::from_millis(3001))));
}

fn arr(v: Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// What only a frame-by-frame look catches: shots (the game says so only on
/// the frame one leaves) and the last aim point.
#[derive(Default)]
pub struct Latch {
    car: CarIdentity,
    stopped: Option<Stop>,
    overrides: std::collections::HashMap<u32, bool>,
    // Only query the native on a change of weapon, including the first shot
    // after a switch between outgoing snapshots.
    observed: Option<(u32, Option<bool>)>,
    loud_weapon: Option<u32>,
    shots: u8,
    quiet: u8,
    aim: Option<Vector3>,
    shot_aim: Option<Vector3>,
    fire: Option<Fire>,
}

pub fn consume_shots(state: &mut PlayerState, seq: Option<u32>, previous: &mut Option<u32>) {
    if seq.is_none() || seq == *previous {
        state.shots = 0;
        state.quiet_shots = 0;
    }
    if seq.is_some() {
        *previous = seq;
    }
}

#[derive(Clone, Copy)]
struct Fire {
    at: Instant,
    wall: u64,
    weapon: u32,
    snapshot: Option<u32>,
    trace: coop_net::combat::Trace,
}

impl Latch {
    // Only reuse a camera ray for the same weapon and a recent native impact.
    pub(crate) fn contact(&self, state: Option<&PlayerState>, weapon: u32, snapshot: u32, player: bool)
        -> (u64, u32, coop_net::combat::Trace) {
        use coop_net::combat::Trace;
        if let Some(s) = state.filter(|s| s.has(coop_net::flags::MELEE) && s.vehicle.is_none()) {
            return (coop_net::wall_ms(), snapshot, Trace::Swing { origin: s.pos, heading: s.heading });
        }
        if let Some(fire) = self.fire.filter(|f| f.weapon == weapon && f.at.elapsed() <= Duration::from_millis(160)) {
            let target = if player { fire.snapshot.unwrap_or(snapshot) } else { snapshot };
            return (fire.wall, target, fire.trace);
        }
        (coop_net::wall_ms(), snapshot, Trace::Native)
    }
    pub(crate) fn forget_contact(&mut self) {
        self.fire = None;
    }

    pub fn suppressed(&self, weapon: u32) -> bool {
        self.override_for(weapon).or_else(|| self.observed
            .filter(|(w, _)| *w == weapon)
            .and_then(|(_, silent)| silent)).unwrap_or(false)
    }

    pub fn override_for(&self, weapon: u32) -> Option<bool> {
        self.overrides.get(&weapon).copied()
    }

    fn observe(&mut self, m: &Mod, weapon: u32) {
        if self.observed.is_none_or(|(w, _)| w != weapon) {
            let silent = world::silent_type(m, weapon);
            self.observed = Some((weapon, silent));
            dlog!(Debug, "weapon", "held {weapon:08x}, silent type {silent:?}, override {:?}", self.override_for(weapon));
        }
    }

    pub fn set_suppressed(&mut self, weapon: u32, mode: Option<bool>) -> Result<(), String> {
        if weapon == 0 || weapon == world::UNARMED {
            return Err("Hold a weapon first".into());
        }
        if let Some(on) = mode {
            self.overrides.insert(weapon, on);
        } else {
            self.overrides.remove(&weapon);
        }
        Ok(())
    }

    fn record(&mut self, weapon: u32) {
        if self.suppressed(weapon) {
            self.quiet = self.quiet.saturating_add(1);
        } else if weapon != 0 && weapon != world::UNARMED {
            if self.loud_weapon != Some(weapon) {
                self.shots = 0;
                self.loud_weapon = Some(weapon);
            }
            self.shots = self.shots.saturating_add(1);
        }
    }

    /// Every frame.
    pub fn frame(&mut self, m: &Mod, me: Guid, snapshot: Option<u32>) {
        let shot = world::shooting(m, me);
        if shot {
            let weapon = world::weapon(m, me);
            self.observe(m, weapon);
            self.record(weapon);
            let ray = world::aim_ray(m);
            self.aim = ray.map(|(_, aim)| aim);
            self.fire = ray.map(|(origin, aim)| Fire {
                at: Instant::now(), wall: coop_net::wall_ms(), weapon, snapshot,
                trace: coop_net::combat::Trace::Ray {
                    origin: arr(origin), aim: arr(aim), quiet: self.suppressed(weapon),
                },
            });
            if self.loud_weapon == Some(weapon) && !self.suppressed(weapon) {
                self.shot_aim = self.aim;
            }
        } else if world::free_aiming(m) {
            self.aim = world::aim_point(m);
        }
    }

    /// A load or scene transition must not fire queued shots on return.
    pub fn interrupt(&mut self) {
        self.fire = None;
        self.stopped = None;
        self.observed = None;
        self.shots = 0;
        self.quiet = 0;
        self.loud_weapon = None;
        self.aim = None;
        self.shot_aim = None;
    }

    /// The shots since the last take, and starts again.
    fn take(&mut self, weapon: u32) -> (u8, u8, Option<Vector3>) {
        // A packet carries one weapon and aim. Never replay an old shot with a new gun.
        let count = std::mem::take(&mut self.shots);
        let loud = self.loud_weapon.take() == Some(weapon) && !self.suppressed(weapon);
        let shot_aim = self.shot_aim.take();
        let current = self.aim.take();
        let aim = if loud { shot_aim } else { current };
        (if loud { count } else { 0 }, std::mem::take(&mut self.quiet), aim)
    }
}

struct Stop {
    instance: u32,
    model: u64,
    at: Vector3,
    since: Instant,
    check: Instant,
}

impl Stop {
    fn from_driver(v: &Vehicle, now: Instant) -> Option<Self> {
        (!v.entering && v.seat == -1 && v.vel.iter().map(|x| x * x).sum::<f32>() < 1.0).then(|| Self {
            instance: v.instance, model: v.model, at: Vector3::new(v.pos[0], v.pos[1], v.pos[2]), since: now, check: now,
        })
    }

    fn nearby(&self, pos: Vector3, now: Instant) -> bool {
        now.duration_since(self.since) < Duration::from_secs(90) && self.at.distance(pos) < 80.0
    }
}

impl Latch {
    pub fn sampled_car(&self) -> Option<Guid> {
        self.car.guid
    }

    pub fn parked_car(&self, state: Option<&PlayerState>) -> Option<Guid> {
        state?.parked.filter(|id| *id == self.car.instance).and(self.car.guid)
    }

    fn parking(&mut self, m: &Mod, pos: Vector3, v: Option<&Vehicle>, scene: bool) -> Option<u32> {
        let now = Instant::now();
        if scene {
            self.stopped = None;
        } else if let Some(v) = v {
            // Approaching the same parked car is reversible until seated.
            if !v.entering || self.stopped.as_ref().is_none_or(|p| p.instance != v.instance || p.model != v.model) {
                self.stopped = Stop::from_driver(v, now);
            }
            return None;
        }
        let stop = self.stopped.as_mut()?;
        let car = self.car.guid?;
        if stop.instance != self.car.instance || !stop.nearby(pos, now) {
            self.stopped = None;
            return None;
        }
        if stop.check <= now {
            stop.check = now + Duration::from_secs(1);
            if !world::exists(m, car) || world::model_of(m, car) != Some(stop.model)
                || world::ped_in_seat(m, car, -1).is_some()
                || world::coords(m, car).is_none_or(|p| p.distance(stop.at) > 3.0) {
                self.stopped = None;
                return None;
            }
        }
        Some(self.car.instance)
    }
}

#[derive(Default)]
struct CarIdentity {
    guid: Option<Guid>,
    instance: u32,
    plate: Option<String>,
    read: Option<Instant>,
}

impl CarIdentity {
    fn observe(&mut self, car: Guid, driver: bool, now: Instant, read: impl FnOnce() -> Option<String>) {
        if self.guid != Some(car) {
            self.guid = Some(car);
            self.instance = self.instance.wrapping_add(1).max(1);
            self.read = None;
            self.plate = None;
        }
        if !driver {
            self.read = None;
            self.plate = None;
            return;
        }
        let interval = if self.plate.is_some() { Duration::from_secs(5) } else { Duration::from_millis(500) };
        if self.read.is_none_or(|last| now.duration_since(last) >= interval) {
            self.read = Some(now);
            if let Some(text) = read() { self.plate = Some(text); }
        }
    }
}

/// This player's state now; `None` until the game has a player in the world.
pub fn sample(m: &Mod, me: Guid, latch: &mut Latch) -> Option<PlayerState> {
    use coop_net::flags as f;
    let Some(pos) = world::coords(m, me) else {
        latch.interrupt();
        return None;
    };
    let seated = world::vehicle_of(m, me).and_then(|car| Some((car, world::seat_of(m, me, car)?)));
    let entering = seated.is_none();
    let vehicle = seated.or_else(|| world::entering(m, me, pos)).and_then(|(car, seat)| {
        let driver = !entering && seat == -1;
        latch.car.observe(car, driver, Instant::now(), || crate::car_style::plate(car));
        Some(Vehicle {
            entering,
            instance: latch.car.instance,
            plate: if driver { latch.car.plate.clone() } else { None },
            model: world::model_of(m, car)?,
            seat,
            pos: arr(world::coords(m, car)?),
            rot: arr(world::rotation(m, car)?),
            vel: arr(world::velocity(m, car).unwrap_or(Vector3::new(0.0, 0.0, 0.0))),
            // The car's own details only from its driver.
            doors: if driver { world::open_doors(m, car) } else { 0 },
            engine: driver && world::engine_running(m, car),
            body: if driver { world::body(m, car) } else { None },
            siren: driver && world::siren_on(m, car),
        })
    });
    let weapon = world::weapon(m, me);
    latch.observe(m, weapon);
    let (shots, quiet_shots, aim) = latch.take(weapon);
    let firing = shots > 0 || quiet_shots > 0;
    let mut flags = world::body_flags(m, me);
    flags |= crate::moves::sample(m, me, flags);
    let aiming = world::free_aiming(m);
    if aiming {
        flags |= f::AIMING;
    }
    if firing {
        flags |= f::SHOOTING;
    }
    let aim = if shots > 0 {
        aim.map(arr)
    } else if aiming || firing {
        aim.or_else(|| world::aim_point(m)).map(arr)
    } else {
        None
    };
    let scene = world::watching_scene(m);
    Some(PlayerState {
        pos: arr(pos),
        vel: arr(world::velocity(m, me).unwrap_or(Vector3::new(0.0, 0.0, 0.0))),
        heading: world::heading(m, me).unwrap_or(0.0),
        model: world::model_of(m, me).unwrap_or(0),
        parked: latch.parking(m, pos, vehicle.as_ref(), scene),
        vehicle,
        scene,
        dead: world::is_dead(m, me),
        flags,
        weapon,
        suppressed: latch.suppressed(weapon),
        roam: 0,
        loot: None,
        quiet_shots,
        aim,
        shots,
        health: world::health(m, me).unwrap_or(0),
        max_health: world::max_health(m, me).unwrap_or(0),
        wanted: world::wanted(m, me).unwrap_or(0),
        waypoint: world::waypoint(m).map(arr),
        // Loading, paused, cutscene or mission: see `story.rs`.
        activity: crate::story::activity(m, scene),
        // This build has no native to read armour (no GET_PED_ARMOUR in the
        // catalogue), so none is sent.
        armour: 0,
    })
}

/// The protagonist this player's model is, if it is one.
pub fn role_of_model(model: u64) -> Option<Role> {
    match model {
        world::JASON => Some(Role::Jason),
        world::LUCIA => Some(Role::Lucia),
        _ => None,
    }
}

/// The host's clock and weather on the guest's game.
#[derive(Default)]
pub struct WorldSync {
    /// Whether this game's clock and weather are held by us now.
    held: bool,
    last: Option<Instant>,
    /// What was last applied (guest) or sent (host), to log changes.
    applied: Option<WorldState>,
    /// The first date answer has been logged (host: the read; guest: the
    /// set taking).
    date_told: bool,
    /// The guest's setting of the host's date.
    date: DateApply,
    /// Rain and wind: read on the host, set on the guest.
    air: Air,
    /// The host's rain and wind last logged.
    air_logged: Option<(Option<f32>, Option<f32>)>,
}

/// Seconds between two times of day, the short way round.
fn clock_gap(a: &WorldState, b: &WorldState) -> u32 {
    let s = |w: &WorldState| u32::from(w.hour) * 3600 + u32::from(w.minute) * 60 + u32::from(w.second);
    let d = s(a).abs_diff(s(b));
    d.min(86_400 - d)
}

/// A weather blend for the log, by the game's names: "AM_Sunny_Sp -> AM_Shower_Clear_Sp at 40%".
fn weather_text(w: Option<(u32, u32, f32)>) -> String {
    match w {
        Some((a, b, _)) if a == b => crate::weather_names::name(a),
        Some((a, b, f)) => format!("{} -> {} at {:.0}%", crate::weather_names::name(a), crate::weather_names::name(b), f * 100.0),
        None => "unreadable".into(),
    }
}

/// The two weathers of a (from, to, how far) transition, without how far:
/// it moves every second.
fn kinds(w: Option<(u32, u32, f32)>) -> Option<(u32, u32)> {
    w.map(|(from, to, _)| (from, to))
}

// ---- Rain and wind.

/// A rain level read from a game, if it is one: 0 to 1, a hair over either
/// end taken as the end.
fn rain_of(raw: f32) -> Option<f32> {
    (raw.is_finite() && (-0.01..=1.01).contains(&raw)).then(|| raw.clamp(0.0, 1.0))
}

/// A wind speed read from a game, if it is one: 0 to 100 m/s.
fn wind_of(raw: f32) -> Option<f32> {
    (raw.is_finite() && (-0.01..=100.0).contains(&raw)).then(|| raw.max(0.0))
}

/// Unanswered or nonsense reads in a row after which the host stops asking.
const READ_TRIES: u8 = 3;

/// The host's reading of one value, which gives up after [`READ_TRIES`] bad
/// answers in a row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Reader {
    /// The first answer has been logged.
    told: bool,
    misses: u8,
    /// Given up: not asked again this session.
    off: bool,
}

/// What a [`Reader`] made of one answer, for the log.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Read {
    /// A value to send.
    Value(f32),
    /// Nothing to send this time (none, or nonsense: the raw answer).
    Miss(Option<f32>),
    /// That miss was the last: the reader is off now.
    GaveUp(Option<f32>),
    /// Off: not asked.
    Off,
}

impl Reader {
    /// Takes the answer `ask` gives (`None`: the native could not be called),
    /// kept only when `sane` makes a value of it.
    fn read(&mut self, ask: impl FnOnce() -> Option<f32>, sane: fn(f32) -> Option<f32>) -> Read {
        if self.off {
            return Read::Off;
        }
        let raw = ask();
        match raw.and_then(sane) {
            Some(v) => {
                self.misses = 0;
                Read::Value(v)
            }
            None => {
                self.misses += 1;
                if self.misses >= READ_TRIES {
                    self.off = true;
                    Read::GaveUp(raw)
                } else {
                    Read::Miss(raw)
                }
            }
        }
    }

    /// [`Reader::read`], logged: the first answer, and giving up.
    fn read_logged(&mut self, name: &str, ask: impl FnOnce() -> Option<f32>, sane: fn(f32) -> Option<f32>) -> Option<f32> {
        let r = self.read(ask, sane);
        let first = !std::mem::replace(&mut self.told, true);
        match r {
            Read::Value(v) => {
                if first {
                    dlog!(Info, "world", "{name} answers {v} (not yet confirmed in this build)");
                }
                Some(v)
            }
            Read::Miss(raw) => {
                if first {
                    dlog!(Warn, "world", "{name} answers {raw:?}, which makes no sense: not sent while that lasts");
                }
                None
            }
            Read::GaveUp(raw) => {
                dlog!(Warn, "world", "{name} answered {raw:?} {READ_TRIES} times in a row: no longer read or sent this session");
                None
            }
            Read::Off => None,
        }
    }
}

/// How far the guest's own value may be from the host's before it is set,
/// and how far the host's must move before it is set again.
#[derive(Clone, Copy, Debug)]
struct Tune {
    off_by: f32,
    step: f32,
    /// Sets in a row (a second apart) that do not read back before the
    /// guest stops setting.
    tries: u8,
}

const RAIN: Tune = Tune { off_by: 0.1, step: 0.05, tries: 5 };
/// Metres a second. The game eases towards a set wind over many seconds.
const WIND: Tune = Tune { off_by: 1.0, step: 0.5, tries: 60 };
/// Seconds in a row the guest's own value must be off the host's before it
/// is set: the blend set this second may not have reached it yet.
const OFF_FOR: u8 = 2;

/// What the guest does about one of the host's values (rain or wind speed).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    /// Left to this game: its weather blend (the host's) gives it. `off` is
    /// how many seconds in a row its own value was not the host's.
    Own { off: u8 },
    /// Set to `to`; whether it took is read next second.
    Set { to: f32, misses: u8 },
    /// Given up: the game does not keep it set.
    Off,
}

impl Default for Hold {
    fn default() -> Self {
        Hold::Own { off: 0 }
    }
}

/// What to do this second.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Leave,
    Set(f32),
    /// Stop setting and give the value back to the game.
    GiveUp,
    /// Nothing of the host's to follow (it sent none, or following rain and
    /// wind is switched off): give back what this game had set.
    LetGo,
}

/// The next [`Hold`] and what to do, with following rain and wind switched
/// `on` or not, the host's `want` (`None`: it sent none, or none that makes
/// sense) and this game's own reading `mine`.
fn plan(hold: Hold, on: bool, want: Option<f32>, mine: Option<f32>, t: Tune) -> (Hold, Step) {
    match want.filter(|_| on) {
        Some(want) => next(hold, mine, want, t),
        None => match hold {
            Hold::Set { .. } => (Hold::Own { off: 0 }, Step::LetGo),
            Hold::Own { .. } => (Hold::Own { off: 0 }, Step::Leave),
            // Given up: let go of already.
            Hold::Off => (Hold::Off, Step::Leave),
        },
    }
}

/// The next [`Hold`] and what to do, from this game's own reading `mine`
/// (`None`: unreadable) and the host's `want`.
fn next(hold: Hold, mine: Option<f32>, want: f32, t: Tune) -> (Hold, Step) {
    let near = |a: f32, b: f32, by: f32| (a - b).abs() <= by;
    match hold {
        Hold::Own { off } => {
            if mine.is_some_and(|v| near(v, want, t.off_by)) {
                (Hold::Own { off: 0 }, Step::Leave)
            } else if off + 1 >= OFF_FOR {
                (Hold::Set { to: want, misses: 0 }, Step::Set(want))
            } else {
                (Hold::Own { off: off + 1 }, Step::Leave)
            }
        }
        Hold::Set { to, misses } => {
            // Unreadable: it cannot be checked, so it is taken to have worked.
            if mine.is_none_or(|v| near(v, to, t.off_by)) {
                if near(want, to, t.step) {
                    (Hold::Set { to, misses: 0 }, Step::Leave)
                } else {
                    (Hold::Set { to: want, misses: 0 }, Step::Set(want))
                }
            } else if misses + 1 >= t.tries {
                (Hold::Off, Step::GiveUp)
            } else {
                (Hold::Set { to: want, misses: misses + 1 }, Step::Set(want))
            }
        }
        Hold::Off => (Hold::Off, Step::Leave),
    }
}

/// What `SET_RAIN` and `SET_WIND_SPEED` are given to let the game's own
/// weather drive them again (GTA V's way; untested in this build).
const LET_GO: f32 = -1.0;

/// The host's rain and wind on the guest, and their reading on the host.
#[derive(Default)]
struct Air {
    rain_read: Reader,
    wind_read: Reader,
    rain: Hold,
    wind: Hold,
    /// The first comparison has been logged.
    rain_told: bool,
    wind_told: bool,
}

fn rain_level(m: &Mod) -> Option<f32> {
    nat!(m, GET_RAIN_LEVEL, &Args::new()).map(|r| r.float())
}

fn wind_speed(m: &Mod) -> Option<f32> {
    nat!(m, GET_WIND_SPEED, &Args::new()).map(|r| r.float())
}

/// This game's rain (0 to 1) and wind (m/s) as it reads them now.
pub fn air_now(m: &Mod) -> (Option<f32>, Option<f32>) {
    (rain_level(m), wind_speed(m))
}

impl Air {
    /// On the host: this game's rain and wind to send.
    fn host(&mut self, m: &Mod) -> (Option<f32>, Option<f32>) {
        let rain = self.rain_read.read_logged("GET_RAIN_LEVEL", || rain_level(m), rain_of);
        let wind = self.wind_read.read_logged("GET_WIND_SPEED", || wind_speed(m), wind_of);
        (rain, wind)
    }

    /// On the guest, after the host's blend is set: the host's rain and wind,
    /// when following them is switched `on`. Off, nothing is read or set, and
    /// only what this game had set is given back.
    fn guest(&mut self, m: &Mod, w: &WorldState, on: bool) {
        let want = w.rain.and_then(rain_of).filter(|_| on);
        let mine = want.and_then(|_| rain_level(m).and_then(rain_of));
        let (hold, step) = plan(self.rain, on, want, mine, RAIN);
        self.rain = Self::apply(m, "SET_RAIN", n::SET_RAIN, "rain", (self.rain, hold), step, mine, want, &mut self.rain_told);
        let want = w.wind.and_then(wind_of).filter(|_| on);
        let mine = want.and_then(|_| wind_speed(m).and_then(wind_of));
        let (hold, step) = plan(self.wind, on, want, mine, WIND);
        self.wind = Self::apply(m, "SET_WIND_SPEED", n::SET_WIND_SPEED, "wind", (self.wind, hold), step, mine, want, &mut self.wind_told);
    }

    /// Does `step` for one value and logs what is worth knowing; the new hold.
    #[allow(clippy::too_many_arguments)]
    fn apply(
        m: &Mod,
        name: &'static str,
        hash: u64,
        what: &str,
        (was, hold): (Hold, Hold),
        step: Step,
        mine: Option<f32>,
        want: Option<f32>,
        told: &mut bool,
    ) -> Hold {
        let Some(want) = want else {
            if step == Step::LetGo {
                call(m, hash, name, &Args::new().float(LET_GO));
                dlog!(Info, "world", "nothing of the host's {what} to follow (it sent none, or following it is off): {name}({LET_GO}), this game's own again");
                // The first comparison is logged again when it comes back.
                *told = false;
            }
            return hold;
        };
        match step {
            Step::LetGo => hold,
            Step::Leave => {
                if !*told && hold == (Hold::Own { off: 0 }) {
                    *told = true;
                    dlog!(Info, "world", "the host's weather blend carries its {what} here: this game reads {mine:?}, the host {want}; not set");
                }
                hold
            }
            Step::Set(v) => {
                if call(m, hash, name, &Args::new().float(v)).is_none() {
                    dlog!(Warn, "world", "{name} could not be called: the host's {what} is not followed");
                    return Hold::Off;
                }
                match was {
                    Hold::Own { .. } => {
                        *told = true;
                        dlog!(
                            Info,
                            "world",
                            "this game's {what} reads {mine:?} under the host's blend, the host's {want}: the blend does not carry it, {name}({v}) (untested in this build)"
                        );
                    }
                    Hold::Set { misses: 0, .. } if matches!(hold, Hold::Set { misses: 0, .. }) => {
                        dlog!(Debug, "world", "host {what} changed: {name}({v})");
                    }
                    _ => dlog!(Debug, "world", "{name}({v}) again: this game read {mine:?}"),
                }
                hold
            }
            Step::GiveUp => {
                dlog!(
                    Warn,
                    "world",
                    "{name} did not take (this game reads {mine:?}, the host {want}): no longer setting the {what}, {name}({LET_GO})"
                );
                call(m, hash, name, &Args::new().float(LET_GO));
                hold
            }
        }
    }

    /// Gives this game's own rain and wind back, where they were set, and
    /// starts the guest's side afresh (the host's readers are kept).
    fn release(&mut self, m: &Mod) {
        for (hold, name, hash) in [(self.rain, "SET_RAIN", n::SET_RAIN), (self.wind, "SET_WIND_SPEED", n::SET_WIND_SPEED)] {
            if matches!(hold, Hold::Set { .. }) {
                call(m, hash, name, &Args::new().float(LET_GO));
                dlog!(Info, "world", "{name}({LET_GO}): this game's own again (untested in this build)");
            }
        }
        *self = self.fresh();
    }

    /// The guest's side as new, with the host's readers as they are.
    fn fresh(&self) -> Air {
        Air { rain_read: self.rain_read, wind_read: self.wind_read, ..Air::default() }
    }
}

/// Whether two readings of one value differ by more than `by` (or one is
/// missing and the other is not), for the host's log.
fn moved(a: Option<f32>, b: Option<f32>, by: f32) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() > by,
        (a, b) => a.is_some() != b.is_some(),
    }
}

impl WorldSync {
    /// Send current rules and weather on reunion without resetting host readers.
    pub(crate) fn refresh_host(&mut self) {
        self.last = None;
    }

    /// On the host: sends the world (clock, weather, date, rain, wind), the rules and
    /// `extras` once a second.
    pub fn host_tick_with(&mut self, m: &Mod, session: &Session, rules: Rules, extras: HostExtras) {
        if self.last.is_some_and(|t| t.elapsed() < WORLD_EVERY) {
            return;
        }
        self.last = Some(Instant::now());
        match world::clock(m) {
            Some((hour, minute, second)) => {
                let date = self.host_date(m);
                let (rain, wind) = self.air.host(m);
                let w = WorldState {
                    hour,
                    minute,
                    second,
                    weather: world::weather(m),
                    rules,
                    date,
                    save: extras.save,
                    crowd: extras.crowd,
                    rain,
                    wind,
                    // No native to read it (see the top of this file).
                    wind_dir: None,
                };
                if self.air_logged.is_none_or(|(rain, wind)| moved(rain, w.rain, RAIN.off_by) || moved(wind, w.wind, WIND.off_by)) {
                    dlog!(Info, "world", "host rain now {:?}, wind {:?} m/s", w.rain, w.wind);
                    self.air_logged = Some((w.rain, w.wind));
                }
                // Only a change of weather, not each step of a transition between two.
                if self.applied.is_none_or(|was| kinds(was.weather) != kinds(w.weather)) {
                    dlog!(Info, "world", "host weather now {} at {hour:02}:{minute:02}:{second:02}", weather_text(w.weather));
                }
                if let Some(was) = self.applied
                    && was.date != w.date
                {
                    dlog!(
                        Info,
                        "world",
                        "host date now {:?} (was {:?})",
                        w.date,
                        was.date
                    );
                }
                dlog!(Trace, "world", "sending {w:?}");
                session.send_world(&w);
                self.applied = Some(w);
            }
            None => dlog!(Debug, "world", "could not read this game's clock to send"),
        }
    }

    /// The host's date to send, logging the first answer of the natives.
    fn host_date(&mut self, m: &Mod) -> Option<Date> {
        let mut raw = None;
        let date = read_date(m, &mut raw);
        if !self.date_told {
            self.date_told = true;
            match (date, raw) {
                (Some(d), _) => dlog!(
                    Info,
                    "world",
                    "GET_CLOCK_DAY_OF_MONTH/MONTH/YEAR answer {d:?} (day, month 0-11, year; not yet confirmed in this build)"
                ),
                (None, Some(r)) => dlog!(
                    Warn,
                    "world",
                    "the clock date natives answer {r:?}, which is not a date: no date is sent while that lasts"
                ),
                (None, None) => dlog!(
                    Warn,
                    "world",
                    "the clock date natives could not be called: no date is sent"
                ),
            }
        }
        date
    }

    /// On the guest: sets the host's date when this game's differs, and
    /// gives up after [`DATE_TRIES`] tries in a row that do not take.
    fn guest_date(&mut self, m: &Mod, host: Option<Date>) {
        let Some(want) = host.filter(|&d| date_sane(d)) else {
            if let Some(d) = host {
                dlog!(
                    Debug,
                    "world",
                    "the host sent a date that makes no sense, not set: {d:?}"
                );
            }
            return;
        };
        if self.date == DateApply::Off {
            return;
        }
        let mut raw = None;
        let mine = read_date(m, &mut raw);
        if mine == Some(want) {
            if let DateApply::Set { to, misses } = self.date
                && to == want
                && misses == 0
                && !self.date_told
            {
                self.date_told = true;
                dlog!(
                    Info,
                    "world",
                    "SET_CLOCK_DATE took: this game's date is the host's {want:?}"
                );
            }
            self.date = match self.date {
                DateApply::Set { to, .. } if to == want => DateApply::Set { to, misses: 0 },
                other => other,
            };
            return;
        }
        // Set before and still not the host's: count a miss.
        let misses = match self.date {
            DateApply::Set { to, misses } if to == want => misses + 1,
            _ => 0,
        };
        if misses >= DATE_TRIES {
            dlog!(
                Warn,
                "world",
                "SET_CLOCK_DATE{want:?} did not take {DATE_TRIES} times (this game reads {raw:?}): no longer setting the date"
            );
            self.date = DateApply::Off;
            return;
        }
        let r = nat!(
            m,
            SET_CLOCK_DATE,
            &Args::new()
                .int(i32::from(want.0))
                .int(i32::from(want.1))
                .int(i32::from(want.2))
        );
        if self.date == DateApply::Untried {
            dlog!(
                Info,
                "world",
                "SET_CLOCK_DATE{want:?} (day, month 0-11, year) {}; this game had {raw:?} (untested in this build)",
                if r.is_some() {
                    "called"
                } else {
                    "could not be called"
                }
            );
        } else if misses == 0 {
            dlog!(
                Info,
                "world",
                "host date changed: setting {want:?}; this game had {raw:?}"
            );
        }
        if r.is_none() {
            dlog!(
                Warn,
                "world",
                "SET_CLOCK_DATE could not be called: the date is not followed"
            );
            self.date = DateApply::Off;
            return;
        }
        self.date = DateApply::Set { to: want, misses };
    }

    /// On the guest: applies the host's world once a second, unless this
    /// game shows a cutscene (the story sets its own time for those). The
    /// host's rain and wind are followed only with `air` on (experimental).
    pub fn guest_tick(&mut self, m: &Mod, host: Option<&WorldState>, age: Option<Duration>, local_scene: bool, air: bool) {
        let Some(w) = host.filter(|_| world_fresh(age)) else {
            if self.held { self.release(m); }
            return;
        };
        if local_scene || self.last.is_some_and(|t| t.elapsed() < WORLD_EVERY) {
            return;
        }
        self.last = Some(Instant::now());
        let mine = world::clock(m).map(|(hour, minute, second)| WorldState {
            hour,
            minute,
            second,
            weather: world::weather(m),
            rules: w.rules,
            ..WorldState::default()
        });
        world::pause_clock(m, true);
        world::set_clock(m, w.hour, w.minute, w.second);
        if let Some((a, b, f)) = w.weather
            && !world::set_weather(m, a, b, f)
        {
            dlog!(Debug, "world", "SET_CURR_WEATHER_STATE refused {}", weather_text(w.weather));
        }
        self.guest_date(m, w.date);
        self.air.guest(m, w, air);
        if !self.held {
            self.held = true;
            dlog!(Info, "world", "following the host's time and weather: {w:?}; this game had {mine:?}");
            m.log("sync: following the host's time and weather");
        } else {
            if let Some(mine) = mine {
                // A paused clock should still read what was set a second ago.
                let gap = clock_gap(&mine, w);
                if gap > 120 {
                    dlog!(Info, "world", "this game's clock had drifted {gap} s from the host's (the story set it?): {mine:?} -> {w:?}");
                }
            }
            if self.applied.is_some_and(|was| kinds(was.weather) != kinds(w.weather)) {
                dlog!(Info, "world", "host weather changed to {}", weather_text(w.weather));
            }
        }
        dlog!(Trace, "world", "applied {w:?}");
        self.applied = Some(*w);
    }

    /// On the guest, when following the host's rain and wind is switched
    /// off: gives back what this game had set of them, and nothing else.
    pub fn release_air(&mut self, m: &Mod) {
        self.air.release(m);
    }

    /// Gives the clock and weather back to this game.
    pub fn release(&mut self, m: &Mod) {
        self.air.release(m);
        if self.held {
            world::pause_clock(m, false);
            world::release_weather(m);
            dlog!(Info, "world", "this game's own time and weather again");
            m.log("sync: this game's own time and weather again");
        }
        *self = WorldSync::default();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parking_excludes_moving_cars_passengers_and_expired_stops() {
        let now = Instant::now();
        let mut v = Vehicle { seat: -1, ..Default::default() };
        let stop = Stop::from_driver(&v, now).unwrap();
        assert!(stop.nearby(Vector3::new(20.0, 0.0, 0.0), now));
        assert!(!stop.nearby(Vector3::new(81.0, 0.0, 0.0), now));
        assert!(!stop.nearby(stop.at, now + Duration::from_secs(90)));
        v.entering = true;
        assert!(Stop::from_driver(&v, now).is_none());
        v.entering = false;
        v.seat = 0;
        assert!(Stop::from_driver(&v, now).is_none());
        v.seat = -1;
        v.vel[1] = 2.0;
        assert!(Stop::from_driver(&v, now).is_none());
    }

    #[test]
    fn plate_is_cached_but_not_carried_to_the_next_vehicle() {
        let mut seen = CarIdentity::default();
        let now = Instant::now();
        let car = Guid { low: 1, high: 5 };
        seen.observe(car, true, now, || Some("ABC  123".into()));
        seen.observe(car, true, now, || panic!("read again"));
        let first = seen.instance;
        assert_ne!(first, 0);
        seen.observe(car, false, now, || panic!("passenger sampled"));
        assert!(seen.plate.is_none());
        seen.observe(car, true, now, || Some("NEW".into()));
        assert_eq!(seen.plate.as_deref(),Some("NEW"));
        assert_eq!(seen.instance,first);
        seen.observe(Guid { low: 2, ..car }, true, now, || None);
        assert_ne!(first, seen.instance);
        assert!(seen.plate.is_none());
    }

    use super::*;

    #[test]
    fn replay_only_once_even_when_rendering_faster_than_the_link() {
        let mut prev = None;
        for (seq, expected) in [(None, 0), (Some(u32::MAX), 1), (Some(u32::MAX), 0), (Some(0), 1)] {
            let mut s = PlayerState { shots: 1, quiet_shots: 1, ..Default::default() };
            consume_shots(&mut s, seq, &mut prev);
            assert_eq!((s.shots, s.quiet_shots), (expected, expected));
        }
    }

    #[test]
    fn contact_keeps_the_shot_snapshot_only_for_its_weapon_and_target_type() {
        use coop_net::combat::Trace;
        let trace = Trace::Ray { origin: [0.; 3], aim: [0., 2., 0.], quiet: true };
        let mut latch = Latch { fire: Some(Fire {
            at: Instant::now(), wall: 99, weapon: 32, snapshot: Some(6), trace,
        }), ..Default::default() };
        assert_eq!(latch.contact(None, 32, 9, true), (99, 6, trace));
        assert_eq!(latch.contact(None, 32, 9, false), (99, 9, trace));
        assert_eq!(latch.contact(None, 33, 9, true).2, Trace::Native);
        let melee = PlayerState { flags: coop_net::flags::MELEE, ..Default::default() };
        assert!(matches!(latch.contact(Some(&melee), 33, 9, true).2, Trace::Swing { .. }));
        latch.fire.as_mut().unwrap().at -= Duration::from_secs(1);
        assert_eq!(latch.contact(None, 32, 9, true).2, Trace::Native);
        latch.interrupt();
        assert!(latch.fire.is_none());
    }

    #[test]
    fn shot_uses_fire_time_aim_and_load_discards_pending_events() {
        let mut l = Latch::default();
        l.record(1);
        l.shot_aim = Some(Vector3::new(1.0, 0.0, 0.0));
        l.aim = Some(Vector3::new(2.0, 0.0, 0.0));
        assert_eq!(l.take(1).2.map(arr), Some([1.0, 0.0, 0.0]));
        l.record(1);
        l.set_suppressed(2, Some(true)).unwrap();
        l.record(2);
        l.interrupt();
        let (shots, quiet, aim) = l.take(1);
        assert_eq!((shots, quiet), (0, 0));
        assert!(aim.is_none() && l.suppressed(2));
    }

    #[test]
    fn model_silence_is_scoped_and_manual_override_wins() {
        let mut l = Latch { observed: Some((1, Some(true))), ..Default::default() };
        assert!(l.suppressed(1));
        assert!(!l.suppressed(2));
        l.set_suppressed(1, Some(false)).unwrap();
        assert!(!l.suppressed(1));
        l.set_suppressed(1, None).unwrap();
        assert!(l.suppressed(1));
        l.observed = Some((1, None));
        assert!(!l.suppressed(1));
    }

    #[test]
    fn quiet_shots_do_not_turn_loud_after_a_switch() {
        let mut l = Latch::default();
        l.set_suppressed(1, Some(true)).unwrap();
        l.record(1);
        l.record(1);
        assert_eq!(l.take(2).0, 0);
        l.record(2);
        let (loud, quiet, _) = l.take(2);
        assert_eq!((loud, quiet), (1, 0));
        l.record(1);
        l.set_suppressed(1, Some(false)).unwrap();
        let (loud, quiet, _) = l.take(1);
        assert_eq!((loud, quiet), (0, 1));
        l.record(1);
        assert_eq!(l.take(1).0, 1);
    }

    #[test]
    fn never_replay_a_stale_or_unknown_weapon_as_a_pistol() {
        let mut l = Latch::default();
        for weapon in [0, world::UNARMED] {
            assert!(l.set_suppressed(weapon, Some(true)).is_err());
            l.record(weapon);
            assert_eq!(l.take(weapon).0, 0);
        }
        l.record(1);
        assert_eq!(l.take(2).0, 0);
        assert_eq!(l.take(1).0, 0);
    }

    #[test]
    fn weather_reads_by_name() {
        assert_eq!(weather_text(Some((1548152657, 1548152657, 0.0))), "AM_Sunny_Sp");
        assert_eq!(weather_text(Some((1548152657, 2316897755, 0.4))), "AM_Sunny_Sp -> AM_Shower_Clear_Sp at 40%");
        assert_eq!(weather_text(None), "unreadable");
    }

    #[test]
    fn the_protagonists_are_recognised() {
        assert_eq!(role_of_model(world::JASON), Some(Role::Jason));
        assert_eq!(role_of_model(world::LUCIA), Some(Role::Lucia));
        assert_eq!(role_of_model(0x1234), None);
    }

    #[test]
    fn clock_gaps_go_the_short_way_round() {
        let at = |hour, minute| WorldState {
            hour,
            minute,
            second: 0,
            weather: None,
            rules: Rules::default(),
            ..WorldState::default()
        };
        assert_eq!(clock_gap(&at(23, 59), &at(0, 1)), 120);
        assert_eq!(clock_gap(&at(12, 0), &at(12, 30)), 1800);
    }

    #[test]
    fn only_real_dates_are_taken() {
        assert_eq!(date_of(17, 11, 2026), Some((17, 11, 2026)));
        assert_eq!(date_of(1, 0, 2026), Some((1, 0, 2026)));
        assert_eq!(date_of(31, 0, 2026), Some((31, 0, 2026)));
        // Months count from 0: 12 is no month, and April (3) has 30 days.
        assert_eq!(date_of(1, 12, 2026), None);
        assert_eq!(date_of(31, 3, 2026), None);
        assert_eq!(date_of(30, 3, 2026), Some((30, 3, 2026)));
        assert_eq!(date_of(0, 5, 2026), None);
        assert_eq!(date_of(-1, -1, -1), None);
        assert_eq!(
            date_of(1, 1, 0),
            None,
            "a year of 0 is a native that answered nothing"
        );
        assert_eq!(date_of(15, 6, 100_000), None);
    }

    #[test]
    fn february_follows_leap_years() {
        assert_eq!(date_of(29, 1, 2024), Some((29, 1, 2024)));
        assert_eq!(date_of(29, 1, 2026), None);
        assert_eq!(date_of(29, 1, 2000), Some((29, 1, 2000)));
        assert_eq!(date_of(29, 1, 2100), None);
    }

    #[test]
    fn a_nonsense_date_from_the_host_is_never_set() {
        assert!(date_sane((17, 11, 2026)));
        assert!(!date_sane((32, 0, 2026)));
        assert!(!date_sane((31, 1, 2026)));
        assert!(!date_sane((1, 12, 2026)));
        assert!(!date_sane((1, 0, 0)));
    }

    #[test]
    fn only_real_rain_and_wind_are_taken() {
        assert_eq!(rain_of(0.0), Some(0.0));
        assert_eq!(rain_of(0.4), Some(0.4));
        assert_eq!(rain_of(1.0), Some(1.0));
        assert_eq!(rain_of(1.005), Some(1.0), "a hair over is the end");
        assert_eq!(rain_of(-0.005), Some(0.0));
        assert_eq!(rain_of(-1.0), None, "-1 is 'not overridden', not a level");
        assert_eq!(rain_of(2.0), None);
        assert_eq!(rain_of(f32::NAN), None);
        assert_eq!(rain_of(f32::INFINITY), None);
        assert_eq!(wind_of(0.0), Some(0.0));
        assert_eq!(wind_of(12.5), Some(12.5));
        assert_eq!(wind_of(-0.001), Some(0.0));
        assert_eq!(wind_of(-1.0), None);
        assert_eq!(wind_of(250.0), None);
        assert_eq!(wind_of(f32::NAN), None);
        // Whatever is taken passes the protocol's own check.
        for raw in [-0.01, 0.0, 0.5, 1.01] {
            let w = WorldState { rain: rain_of(raw), wind: wind_of(raw * 100.0), ..WorldState::default() };
            assert!(w.is_sane(), "{raw}");
        }
    }

    #[test]
    fn the_host_gives_up_reading_after_a_few_bad_answers() {
        let mut r = Reader::default();
        assert_eq!(r.read(|| Some(0.3), rain_of), Read::Value(0.3));
        assert_eq!(r.read(|| Some(7.0), rain_of), Read::Miss(Some(7.0)));
        assert_eq!(r.read(|| None, rain_of), Read::Miss(None));
        // A good answer starts the count again.
        assert_eq!(r.read(|| Some(0.0), rain_of), Read::Value(0.0));
        assert!(matches!(r.read(|| Some(f32::NAN), rain_of), Read::Miss(Some(x)) if x.is_nan()));
        assert_eq!(r.read(|| None, rain_of), Read::Miss(None));
        assert_eq!(r.read(|| None, rain_of), Read::GaveUp(None));
        let mut asked = false;
        assert_eq!(
            r.read(
                || {
                    asked = true;
                    Some(0.5)
                },
                rain_of
            ),
            Read::Off
        );
        assert!(!asked, "off: the native is not called again");
    }

    #[test]
    fn rain_the_blend_carries_is_left_alone() {
        let mut hold = Hold::default();
        for _ in 0..10 {
            let (h, step) = next(hold, Some(0.62), 0.6, RAIN);
            assert_eq!(step, Step::Leave);
            hold = h;
        }
        assert_eq!(hold, Hold::Own { off: 0 });
    }

    #[test]
    fn rain_the_blend_does_not_carry_is_set_after_two_seconds() {
        let (h, step) = next(Hold::default(), Some(0.0), 0.8, RAIN);
        assert_eq!(step, Step::Leave, "the blend set this second may not have reached it yet");
        let (h, step) = next(h, Some(0.0), 0.8, RAIN);
        assert_eq!(step, Step::Set(0.8));
        assert_eq!(h, Hold::Set { to: 0.8, misses: 0 });
        // One second off then back is not enough.
        let (h, _) = next(Hold::default(), Some(0.0), 0.8, RAIN);
        let (h, step) = next(h, Some(0.75), 0.8, RAIN);
        assert_eq!((h, step), (Hold::Own { off: 0 }, Step::Leave));
        // Unreadable here: set (on joining), as nothing says the blend carries it.
        let (h, _) = next(Hold::default(), None, 0.3, RAIN);
        assert_eq!(next(h, None, 0.3, RAIN).1, Step::Set(0.3));
    }

    #[test]
    fn set_rain_follows_only_real_changes() {
        let held = Hold::Set { to: 0.5, misses: 0 };
        assert_eq!(next(held, Some(0.5), 0.53, RAIN), (held, Step::Leave), "a small move is not set");
        assert_eq!(next(held, Some(0.5), 0.7, RAIN), (Hold::Set { to: 0.7, misses: 0 }, Step::Set(0.7)));
        assert_eq!(next(held, None, 0.5, RAIN), (held, Step::Leave), "unreadable: taken to have worked");
    }

    #[test]
    fn rain_that_does_not_take_is_given_up() {
        let mut hold = Hold::Set { to: 1.0, misses: 0 };
        let mut steps = Vec::new();
        for _ in 0..RAIN.tries {
            let (h, step) = next(hold, Some(0.0), 1.0, RAIN);
            steps.push(step);
            hold = h;
        }
        assert_eq!(steps.last(), Some(&Step::GiveUp));
        assert!(steps[..steps.len() - 1].iter().all(|s| *s == Step::Set(1.0)));
        assert_eq!(hold, Hold::Off);
        assert_eq!(next(hold, Some(0.0), 0.2, RAIN), (Hold::Off, Step::Leave));
        // Reading back in time clears the count.
        let (h, _) = next(Hold::Set { to: 1.0, misses: 0 }, Some(0.0), 1.0, RAIN);
        assert_eq!(next(h, Some(0.98), 1.0, RAIN), (Hold::Set { to: 1.0, misses: 0 }, Step::Leave));
    }

    #[test]
    fn wind_uses_its_own_bounds() {
        let held = Hold::Set { to: 8.0, misses: 0 };
        assert_eq!(next(held, Some(8.6), 8.3, WIND).1, Step::Leave);
        assert_eq!(next(held, Some(8.0), 9.0, WIND).1, Step::Set(9.0));
        assert_eq!(next(Hold::Own { off: 0 }, Some(4.5), 5.0, WIND).1, Step::Leave);
    }

    #[test]
    fn switched_off_nothing_is_set_and_what_was_set_is_let_go() {
        // Off: the host's rain is never set, however long this game's differs.
        let mut hold = Hold::default();
        for _ in 0..10 {
            let (h, step) = plan(hold, false, Some(1.0), None, RAIN);
            assert_eq!(step, Step::Leave);
            hold = h;
        }
        assert_eq!(hold, Hold::Own { off: 0 });
        // On, it is set as before; switched off again, it is let go once.
        let (h, _) = plan(hold, true, Some(1.0), Some(0.0), RAIN);
        let (h, step) = plan(h, true, Some(1.0), Some(0.0), RAIN);
        assert_eq!((h, step), (Hold::Set { to: 1.0, misses: 0 }, Step::Set(1.0)));
        let (h, step) = plan(h, false, Some(1.0), Some(1.0), RAIN);
        assert_eq!((h, step), (Hold::Own { off: 0 }, Step::LetGo));
        assert_eq!(plan(h, false, Some(1.0), Some(1.0), RAIN), (Hold::Own { off: 0 }, Step::Leave));
    }

    #[test]
    fn the_host_sending_none_lets_go_of_what_was_set() {
        let held = Hold::Set { to: 8.0, misses: 2 };
        assert_eq!(plan(held, true, None, Some(8.0), WIND), (Hold::Own { off: 0 }, Step::LetGo));
        // Not set by this game: nothing to give back, and the count starts over.
        assert_eq!(plan(Hold::Own { off: 1 }, true, None, Some(0.0), WIND), (Hold::Own { off: 0 }, Step::Leave));
        // Given up: let go of already.
        assert_eq!(plan(Hold::Off, true, None, None, WIND), (Hold::Off, Step::Leave));
        // When it comes back, it waits [`OFF_FOR`] seconds again before setting.
        let (h, step) = plan(Hold::Own { off: 0 }, true, Some(8.0), Some(0.0), WIND);
        assert_eq!((h, step), (Hold::Own { off: 1 }, Step::Leave));
    }

    #[test]
    fn release_starts_the_guest_side_afresh_and_keeps_the_host_readers() {
        let mut air = Air { rain: Hold::Set { to: 0.4, misses: 0 }, wind: Hold::Off, rain_told: true, ..Air::default() };
        air.rain_read.off = true;
        let reader = air.rain_read;
        // `release` itself needs the game; what it leaves behind is this.
        air = air.fresh();
        assert_eq!(air.rain, Hold::Own { off: 0 });
        assert_eq!(air.wind, Hold::Own { off: 0 });
        assert!(!air.rain_told);
        assert_eq!(air.rain_read, reader);
    }

    #[test]
    fn host_logs_only_real_moves() {
        assert!(!moved(Some(0.5), Some(0.55), 0.1));
        assert!(moved(Some(0.5), Some(0.7), 0.1));
        assert!(moved(None, Some(0.0), 0.1));
        assert!(!moved(None, None, 0.1));
    }

    #[test]
    fn the_extras_default_to_nothing() {
        assert_eq!(
            HostExtras::default(),
            HostExtras {
                save: None,
                crowd: false
            }
        );
    }
}
