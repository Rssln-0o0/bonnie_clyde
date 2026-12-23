//! The field test: an automatic run through the co-op features with a real
//! second player, about two minutes long.
//!
//! The host starts it (menu, or `mod coop fieldtest`). After a 5 s
//! countdown the host's game says when each step starts; both games do
//! their part of it (teleport next to the other, spawn a car, go down,
//! "press" the interact key for the other's prompt, run a feature's
//! command), then check what they see. Each check is sent to the other
//! game, so both show the whole report (top right) and write it to the log
//! under "fieldtest". Either player can stop it at any time.
//!
//! Cars: the host spawns the model saved with `mod coop fieldtest learn
//! car` (sit in a car first), or else the model of the nearest car. The
//! police step runs only once a police car's model has been saved the same
//! way (`learn police`). There is no native for police stars in this game
//! build, so the shared wanted level is not part of the test.

use std::time::{Duration, Instant};

use coop_net::{Event, Gift, PlayerState, Signal, Test, flags};
use larp_mod_api::panel::{Panel, Surface};
use larp_mod_api::{Guid, Mod, Tone, Vector3, game};

use crate::debug::dlog;
use crate::world::{self, Spawned};

/// What the test asks of the rest of the mod.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// A feature's command, as if typed after `mod coop`.
    Command(Vec<String>),
    /// The interact key, as if pressed (for the other player's prompt).
    Press,
    /// Reset this player (unfreeze, heal, hurtable again).
    ResetPlayer,
}

/// What this game sees this frame.
pub struct Look<'a> {
    pub me: Option<Guid>,
    pub them: Option<&'a PlayerState>,
    /// How old their state is.
    pub them_age: Option<Duration>,
    pub stand_in: Option<Guid>,
    pub their_car: Option<Guid>,
    pub downed: bool,
    pub spectating: bool,
    /// The spectate setting is on.
    pub spectate_on: bool,
    /// The host's revive rule.
    pub revive_on: bool,
}

/// The last frame's [`Look`], kept for the checks.
#[derive(Clone, Debug, Default)]
struct Last {
    them_pos: Option<Vector3>,
    them_age: Option<Duration>,
    them_flags: Option<u16>,
    them_seat: Option<i8>,
    them_car_pos: Option<Vector3>,
    stand_in: Option<Guid>,
    their_car: Option<Guid>,
    downed: bool,
    spectate_on: bool,
    revive_on: bool,
}

impl Last {
    fn of(look: &Look) -> Self {
        Self {
            them_pos: look.them.map(|s| v3(s.pos)),
            them_age: look.them_age,
            them_flags: look.them.map(|s| s.flags),
            them_seat: look.them.and_then(|s| s.vehicle.as_ref()).map(|v| v.seat),
            them_car_pos: look.them.and_then(|s| s.vehicle.as_ref()).map(|v| v3(v.pos)),
            stand_in: look.stand_in,
            their_car: look.their_car,
            downed: look.downed,
            spectate_on: look.spectate_on,
            revive_on: look.revive_on,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    Skip,
}

impl Outcome {
    fn code(self) -> u8 {
        match self {
            Outcome::Pass => 0,
            Outcome::Fail => 1,
            Outcome::Skip => 2,
        }
    }

    fn from_code(c: u8) -> Self {
        match c {
            0 => Outcome::Pass,
            1 => Outcome::Fail,
            _ => Outcome::Skip,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Outcome::Pass => "PASS",
            Outcome::Fail => "FAIL",
            Outcome::Skip => "skip",
        }
    }
}

/// The steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Together,
    HostWalks,
    GuestWalks,
    Weapon,
    Health,
    GuestDown,
    HostDown,
    Car,
    Ride,
    Swap,
    Out,
    Police,
    Bring,
    Signals,
    Gifts,
    Tidy,
}

/// Each step in order: what it is, its name on screen, how long it runs (s).
const STEPS: &[(Id, &str, f32)] = &[
    (Id::Together, "get together", 4.0),
    (Id::HostWalks, "host walks", 7.0),
    (Id::GuestWalks, "guest walks", 7.0),
    (Id::Weapon, "host's weapon and shots", 6.0),
    (Id::Health, "host's health", 4.0),
    (Id::GuestDown, "guest goes down, host revives", 10.0),
    (Id::HostDown, "host goes down, guest revives", 10.0),
    (Id::Car, "host drives a car", 9.0),
    (Id::Ride, "guest rides along", 7.0),
    (Id::Swap, "guest takes the wheel", 9.0),
    (Id::Out, "both get out", 6.0),
    (Id::Police, "police car and siren", 8.0),
    (Id::Bring, "host brings the guest", 7.0),
    (Id::Signals, "pings and quick lines", 7.0),
    (Id::Gifts, "host gives health, ammo, a weapon", 8.0),
    (Id::Tidy, "tidy up", 4.0),
];

/// The countdown before the first step.
const COUNTDOWN: Duration = Duration::from_secs(5);
/// How long the report stays on screen afterwards.
const SHOW_FOR: Duration = Duration::from_secs(60);
/// How far a walk goes (m), and how much of it must show.
const WALK_M: f32 = 12.0;
const WALKED_M: f32 = 5.0;
/// A stand-in this close to where its player says it is counts as in the
/// right place (m).
const NEAR_M: f32 = 4.0;
/// How far the test car must drive (m).
const DRIVEN_M: f32 = 12.0;
/// The hurt in the health step.
const HURT: i32 = 40;

/// Things seen during one step; cleared when the next starts.
#[derive(Default)]
struct Mem {
    /// Bits of the once-only actions already done.
    done: u64,
    me_start: Option<Vector3>,
    them_start: Option<Vector3>,
    stand_start: Option<Vector3>,
    flags_seen: u16,
    my_weapon_ok: bool,
    them_weapon_seen: bool,
    stand_weapon_seen: bool,
    shots_seen: bool,
    /// The game counted a shot of this player's (host, weapon step).
    i_shot: bool,
    them_health_start: Option<i32>,
    them_health_low: Option<i32>,
    downed_seen: bool,
    spectate_seen: bool,
    copy: Option<Guid>,
    copy_model_ok: Option<bool>,
    copy_start: Option<Vector3>,
    siren_seen: bool,
    spot: bool,
    line: bool,
    asked: bool,
    gifts: [bool; 3],
    health_mark: Option<i32>,
    health_after: Option<i32>,
    pistol_given: Option<bool>,
    /// A car being spawned: model, place, heading, and whether it was asked for.
    spawning: Option<(u64, Vector3, f32, bool)>,
    spawned: Option<Guid>,
    note: String,
}

/// One line of the report.
#[derive(Clone, Debug)]
struct Line {
    step: u16,
    mine: bool,
    check: String,
    outcome: Outcome,
    note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Off,
    Countdown(Instant),
    Running,
    Done(Instant),
}

pub struct FieldTest {
    phase: Phase,
    host: bool,
    /// The step running and when it started (this game's clock).
    step: Option<(u16, Instant)>,
    /// The step's checks were made.
    checked: bool,
    mem: Mem,
    last: Last,
    lines: Vec<Line>,
    /// The models to spawn: a car and a police car (0: none).
    car_model: u64,
    police_model: u64,
    /// The host's test cars, deleted at the end.
    car: Option<Guid>,
    police: Option<Guid>,
    /// The car the guest drove off in after the swap.
    adopted: Option<Guid>,
    why_stopped: Option<String>,
}

impl Default for FieldTest {
    fn default() -> Self {
        Self {
            phase: Phase::Off,
            host: false,
            step: None,
            checked: false,
            mem: Mem::default(),
            last: Last::default(),
            lines: Vec::new(),
            car_model: 0,
            police_model: 0,
            car: None,
            police: None,
            adopted: None,
            why_stopped: None,
        }
    }
}

fn v3(p: [f32; 3]) -> Vector3 {
    Vector3::new(p[0], p[1], p[2])
}

/// `at` moved `ahead` metres along `heading` and `right` metres to its right.
fn offset(at: Vector3, heading: f32, ahead: f32, right: f32) -> Vector3 {
    let (fx, fy) = world::forward(heading);
    Vector3::new(at.x + fx * ahead + fy * right, at.y + fy * ahead - fx * right, at.z)
}

fn dist(a: Vector3, b: Vector3) -> f32 {
    world::flat_distance(a, b)
}

/// Text cut to what a test message carries.
fn cut(text: &str) -> String {
    let mut t = text.to_owned();
    while t.len() > coop_net::MAX_TEST_TEXT {
        t.pop();
    }
    t
}

/// A check: passed if `ok`.
fn check(name: &str, ok: bool, note: impl Into<String>) -> (String, Outcome, String) {
    (name.to_owned(), if ok { Outcome::Pass } else { Outcome::Fail }, note.into())
}

fn skip(name: &str, why: impl Into<String>) -> (String, Outcome, String) {
    (name.to_owned(), Outcome::Skip, why.into())
}

fn metres(d: Option<f32>) -> String {
    d.map_or("?".to_owned(), |d| format!("{d:.1} m"))
}

/// Totals: passed, failed, skipped.
fn totals(lines: &[Line]) -> (usize, usize, usize) {
    let n = |o| lines.iter().filter(|l| l.outcome == o).count();
    (n(Outcome::Pass), n(Outcome::Fail), n(Outcome::Skip))
}

/// The heading (degrees, 0 north, counter-clockwise) from `from` to `to`.
fn heading_to(from: Vector3, to: Vector3) -> f32 {
    (-(to.x - from.x)).atan2(to.y - from.y).to_degrees().rem_euclid(360.0)
}

impl FieldTest {
    /// Running, or counting down.
    pub fn running(&self) -> bool {
        matches!(self.phase, Phase::Countdown(_) | Phase::Running)
    }

    /// Its panel is on screen (running, or the report afterwards).
    pub fn showing(&self) -> bool {
        match self.phase {
            Phase::Off => false,
            Phase::Done(at) => at.elapsed() < SHOW_FOR,
            _ => true,
        }
    }

    /// A line for `dump` and the session summary.
    pub fn describe(&self) -> String {
        if matches!(self.phase, Phase::Off) && self.lines.is_empty() {
            return String::new();
        }
        let (pass, fail, skipped) = totals(&self.lines);
        format!("field test {:?}: {pass} passed, {fail} failed, {skipped} skipped", self.phase)
    }

    /// The host starts the test. `car` and `police` are the saved models
    /// (0: none saved).
    pub fn start(&mut self, m: &Mod, session: &coop_net::Session, me: Guid, car: u64, police: u64) -> Result<String, String> {
        if self.running() {
            return Err("the field test is already running: `mod coop fieldtest stop` stops it".into());
        }
        let nearest = if car == 0 {
            world::coords(m, me).and_then(|at| world::closest_vehicle(m, at, 80.0, 0)).and_then(|v| world::model_of(m, v)).unwrap_or(0)
        } else {
            0
        };
        *self = Self { host: true, car_model: if car != 0 { car } else { nearest }, police_model: police, ..Self::default() };
        if !session.send_test(Test::Start { steps: STEPS.len() as u16 }) {
            return Err("could not send the start to your partner".into());
        }
        self.phase = Phase::Countdown(Instant::now());
        dlog!(
            Info,
            "fieldtest",
            "started as host: {} steps; car model {:016x} ({}), police model {police:016x}",
            STEPS.len(),
            self.car_model,
            if car != 0 {
                "saved"
            } else if nearest != 0 {
                "the nearest car's"
            } else {
                "none: car steps skipped"
            }
        );
        m.notify("co-op field test: starts in 5 s. It teleports you, spawns cars and sets health. `mod coop fieldtest stop` stops it.", 8000);
        Ok("field test starting in 5 s (about 2 minutes)".into())
    }

    /// Stops the test here and tells the other game.
    pub fn stop(&mut self, m: &Mod, session: Option<&coop_net::Session>, why: &str) {
        if !self.running() {
            return;
        }
        if let Some(s) = session {
            s.send_test(Test::Stop { why: cut(why) });
        }
        self.end(m, why);
    }

    /// The link is gone: stop without telling anyone.
    pub fn abandon(&mut self, m: &Mod) {
        if self.running() {
            self.end(m, "the link went down");
        }
    }

    fn end(&mut self, m: &Mod, why: &str) {
        for car in [self.car.take(), self.police.take(), self.mem.spawned.take()].into_iter().flatten() {
            let mine = game::player_ped(m).and_then(|p| world::vehicle_of(m, p)) == Some(car);
            if world::exists(m, car) && !mine {
                world::delete(m, car, true);
            }
        }
        self.phase = Phase::Done(Instant::now());
        self.why_stopped = Some(why.to_owned());
        let (pass, fail, skipped) = totals(&self.lines);
        dlog!(Info, "fieldtest", "over ({why}): {pass} passed, {fail} failed, {skipped} skipped");
        for l in self.lines.iter().filter(|l| l.outcome != Outcome::Pass) {
            dlog!(Info, "fieldtest", "{}: step {} {} ({}): {} {}", l.outcome.word(), l.step + 1, step_name(l.step), if l.mine { "you" } else { "partner" }, l.check, l.note);
        }
        m.notify(&format!("co-op field test over ({why}): {pass} passed, {fail} failed, {skipped} skipped. Send both logs."), 10_000);
        self.show(m);
    }

    /// A field test message, or an event a step is waiting for.
    pub fn on_event(&mut self, m: &Mod, session: &coop_net::Session, e: &Event) {
        match e {
            Event::Test(Test::Start { steps }) => {
                if self.running() {
                    dlog!(Warn, "fieldtest", "a second start while running: ignored");
                    return;
                }
                if usize::from(*steps) != STEPS.len() {
                    let why = format!("your partner's test has {steps} steps and yours {}: use the same build", STEPS.len());
                    session.send_test(Test::Stop { why: cut(&why) });
                    m.notify(&format!("co-op field test: {why}"), 8000);
                    return;
                }
                *self = Self::default();
                self.phase = Phase::Countdown(Instant::now());
                dlog!(Info, "fieldtest", "started by the host");
                m.notify("co-op field test: your partner started it, it starts in 5 s. It teleports you and sets health. `mod coop fieldtest stop` stops it.", 8000);
            }
            Event::Test(Test::Step { n }) if !self.host && self.running() => {
                if usize::from(*n) >= STEPS.len() {
                    return;
                }
                if self.step.is_some() && !self.checked {
                    self.finish_step(m, session);
                }
                self.phase = Phase::Running;
                self.begin(*n);
            }
            Event::Test(Test::Result { n, check, outcome, note }) if self.showing() => {
                let outcome = Outcome::from_code(*outcome);
                dlog!(Info, "fieldtest", "partner: step {} {}: {} {check} {note}", n + 1, step_name(*n), outcome.word());
                self.lines.push(Line { step: *n, mine: false, check: check.clone(), outcome, note: note.clone() });
            }
            Event::Test(Test::Stop { why }) => {
                if self.running() {
                    if self.step.is_some() && !self.checked {
                        self.finish_step(m, session);
                    }
                    self.end(m, &format!("partner: {why}"));
                } else {
                    m.notify(&format!("co-op field test: {why}"), 8000);
                    dlog!(Info, "fieldtest", "partner: {why}");
                }
            }
            Event::Test(_) => {}
            Event::Signal(Signal::Spot { .. }) => self.mem.spot = true,
            Event::Signal(Signal::Line { .. }) => self.mem.line = true,
            Event::Asked { .. } => self.mem.asked = true,
            Event::Gift(g) => {
                let i = match g {
                    Gift::Health { .. } => 0,
                    Gift::Ammo { .. } => 1,
                    Gift::Weapon { .. } => 2,
                    Gift::Armour { .. } => return,
                };
                self.mem.gifts[i] = true;
            }
            _ => {}
        }
    }

    fn begin(&mut self, n: u16) {
        self.step = Some((n, Instant::now()));
        self.checked = false;
        self.mem = Mem::default();
        dlog!(Info, "fieldtest", "STEP {} of {}: {}", n + 1, STEPS.len(), step_name(n));
    }

    /// One frame: what the step asks of the rest of the mod.
    pub fn step(&mut self, m: &Mod, session: &coop_net::Session, look: &Look) -> Vec<Request> {
        let mut reqs = Vec::new();
        match self.phase {
            Phase::Off => return reqs,
            Phase::Done(at) => {
                if at.elapsed() >= SHOW_FOR {
                    self.phase = Phase::Off;
                    m.hide_panel(Surface::Hud);
                } else {
                    self.show(m);
                }
                return reqs;
            }
            Phase::Countdown(since) => {
                if self.host && since.elapsed() >= COUNTDOWN {
                    self.phase = Phase::Running;
                    self.next_step(m, session);
                }
                self.show(m);
                return reqs;
            }
            Phase::Running => {}
        }
        self.last = Last::of(look);
        let Some((n, since)) = self.step else {
            self.show(m);
            return reqs;
        };
        let (id, _, length) = STEPS[usize::from(n)];
        let t = since.elapsed().as_secs_f32();
        if t < length {
            if let Some(me) = look.me {
                self.watch(m, look, id);
                self.act(m, look, me, id, t, &mut reqs);
            }
        } else if !self.checked {
            self.finish_step(m, session);
        }
        if self.host && self.checked && self.phase == Phase::Running {
            self.next_step(m, session);
        }
        if self.phase == Phase::Running {
            self.show(m);
        }
        reqs
    }

    /// The host moves on to the next step, or ends the test.
    fn next_step(&mut self, m: &Mod, session: &coop_net::Session) {
        let n = self.step.map_or(0, |(n, _)| n + 1);
        if usize::from(n) >= STEPS.len() {
            session.send_test(Test::Stop { why: "done".into() });
            self.end(m, "done");
            return;
        }
        session.send_test(Test::Step { n });
        self.begin(n);
    }

    /// Makes the step's checks, records them and sends them to the partner.
    fn finish_step(&mut self, m: &Mod, session: &coop_net::Session) {
        self.checked = true;
        let Some((n, _)) = self.step else { return };
        for (check, outcome, note) in self.checks(m, STEPS[usize::from(n)].0) {
            let (check, note) = (cut(&check), cut(&note));
            dlog!(Info, "fieldtest", "you: step {} {}: {} {check} {note}", n + 1, step_name(n), outcome.word());
            session.send_test(Test::Result { n, check: check.clone(), outcome: outcome.code(), note: note.clone() });
            self.lines.push(Line { step: n, mine: true, check, outcome, note });
        }
    }

    /// True the first time it is asked at or after `at` seconds into the step.
    fn once(&mut self, t: f32, at: f32, bit: u32) -> bool {
        if t >= at && self.mem.done & (1 << bit) == 0 {
            self.mem.done |= 1 << bit;
            true
        } else {
            false
        }
    }

    /// Spawns a car of `model` beside `me`, over several frames: the car
    /// once it is there.
    fn spawn_car(&mut self, m: &Mod, me: Guid, model: u64) -> Option<Guid> {
        if let Some(car) = self.mem.spawned {
            return Some(car);
        }
        if self.mem.spawning.is_none() {
            let at = world::coords(m, me)?;
            let heading = world::heading(m, me).unwrap_or(0.0);
            self.mem.spawning = Some((model, offset(at, heading, 1.0, 4.0), heading, false));
        }
        let (model, at, heading, asked) = self.mem.spawning?;
        if model == 0 {
            return None;
        }
        if !asked {
            if !world::load_model(m, model) {
                return None;
            }
            match world::request_vehicle(m, model, at, heading) {
                Spawned::Made(g) => {
                    dlog!(Info, "fieldtest", "spawned car {g:?} ({model:016x})");
                    self.mem.spawned = Some(g);
                    return Some(g);
                }
                Spawned::Queued => self.mem.spawning = Some((model, at, heading, true)),
                Spawned::Refused => {
                    self.mem.note = format!("the game refused to spawn {model:016x}");
                    dlog!(Warn, "fieldtest", "{}", self.mem.note);
                    self.mem.spawning = Some((0, at, heading, true));
                    return None;
                }
            }
        }
        let found = world::closest_vehicle(m, at, 8.0, model)?;
        dlog!(Info, "fieldtest", "spawned car {found:?} ({model:016x}), found by place");
        self.mem.spawned = Some(found);
        Some(found)
    }

    /// What is watched all through a step.
    fn watch(&mut self, m: &Mod, look: &Look, id: Id) {
        if let Some(s) = look.them {
            self.mem.flags_seen |= s.flags;
            if s.health > 0 {
                self.mem.them_health_low = Some(self.mem.them_health_low.map_or(s.health, |l| l.min(s.health)));
            }
        }
        let goes_down = (id == Id::HostDown) == self.host;
        match id {
            Id::GuestDown | Id::HostDown if goes_down => self.mem.downed_seen |= look.downed,
            Id::GuestDown | Id::HostDown => self.mem.downed_seen |= look.them.is_some_and(|s| s.flags & flags::DOWNED != 0),
            Id::Weapon if self.host => self.mem.i_shot |= look.me.is_some_and(|g| world::shooting(m, g)),
            Id::Weapon => {
                if let Some(s) = look.them {
                    self.mem.them_weapon_seen |= s.weapon == world::PISTOL;
                    self.mem.shots_seen |= s.shots > 0 || s.flags & flags::SHOOTING != 0;
                }
                if let Some(g) = look.stand_in {
                    self.mem.stand_weapon_seen |= world::weapon(m, g) == world::PISTOL;
                }
            }
            Id::Car | Id::Police if !self.host => {
                if let Some(copy) = look.their_car {
                    self.mem.copy = Some(copy);
                    if let Some(v) = look.them.and_then(|s| s.vehicle.as_ref()) {
                        self.mem.copy_model_ok = Some(world::model_of(m, copy) == Some(v.model));
                        self.mem.siren_seen |= v.siren && world::siren_on(m, copy);
                    }
                }
            }
            _ => {}
        }
    }

    /// The step's actions for this game.
    #[allow(clippy::too_many_lines)]
    fn act(&mut self, m: &Mod, look: &Look, me: Guid, id: Id, t: f32, reqs: &mut Vec<Request>) {
        let host = self.host;
        let my_pos = world::coords(m, me);
        let my_heading = world::heading(m, me).unwrap_or(0.0);
        let them_pos = look.them.map(|s| v3(s.pos));
        let them_heading = look.them.map_or(0.0, |s| s.heading);
        match id {
            Id::Together => {
                if self.once(t, 0.2, 0) {
                    heal(m, me);
                    world::clear_wanted(m, me);
                }
                if !host
                    && self.once(t, 0.4, 1)
                    && let Some(at) = them_pos
                {
                    teleport_facing(m, me, offset(at, them_heading, 3.0, 0.0), at);
                }
            }
            Id::HostWalks | Id::GuestWalks => {
                let walker = (id == Id::HostWalks) == host;
                if self.once(t, 0.5, 0) {
                    self.mem.me_start = my_pos;
                    self.mem.them_start = them_pos;
                    self.mem.stand_start = look.stand_in.and_then(|g| world::coords(m, g));
                    if walker
                        && let Some(at) = my_pos
                        && world::go_to(m, me, offset(at, my_heading, WALK_M, 0.0), 1.0, None).is_none()
                    {
                        self.mem.note = "the walk task was refused".into();
                    }
                }
                if walker && self.once(t, 6.5, 1) {
                    world::stop(m, me);
                }
            }
            Id::Weapon => {
                if !host {
                    return;
                }
                if self.once(t, 0.3, 0) {
                    world::equip(m, me, world::PISTOL, true);
                }
                if (0.4..2.4).contains(&t) && world::equip(m, me, world::PISTOL, false) {
                    self.mem.my_weapon_ok = true;
                }
                // The trigger pulled as the player would, so the shots go
                // the way real ones do (an effect bullet is not counted as
                // the player's shot): three short pulls.
                if [(2.5, 2.7), (3.2, 3.4), (3.9, 4.1)].iter().any(|&(a, b)| (a..b).contains(&t)) {
                    world::press_attack(m);
                }
                if self.once(t, 5.6, 5) {
                    world::equip(m, me, world::UNARMED, false);
                }
            }
            Id::Health => {
                if host {
                    if self.once(t, 0.3, 0)
                        && let Some(max) = world::max_health(m, me)
                    {
                        world::set_health(m, me, max - HURT);
                        self.mem.health_mark = world::health(m, me);
                    }
                    if self.once(t, 3.8, 1) {
                        heal(m, me);
                    }
                } else if self.once(t, 0.1, 0) {
                    self.mem.them_health_start = look.them.map(|s| s.health);
                    self.mem.them_health_low = None;
                }
            }
            Id::GuestDown | Id::HostDown => {
                if !look.revive_on {
                    return;
                }
                let goes_down = (id == Id::HostDown) == host;
                if goes_down {
                    if self.once(t, 0.5, 0) {
                        world::set_health(m, me, 1);
                    }
                    if (2.5..4.5).contains(&t) {
                        self.mem.spectate_seen |= look.spectating;
                    }
                    if self.once(t, 9.6, 1) && !look.downed {
                        heal(m, me);
                    }
                } else {
                    if self.once(t, 3.5, 0)
                        && let Some(g) = look.stand_in
                        && let Some(at) = world::coords(m, g)
                    {
                        let side = offset(at, world::heading(m, g).unwrap_or(0.0), 0.0, 1.2);
                        teleport_facing(m, me, side, at);
                    }
                    let down = look.them.is_some_and(|s| s.flags & flags::DOWNED != 0);
                    for (i, at) in [4.5, 5.2, 5.9, 6.6].into_iter().enumerate() {
                        if self.once(t, at, 2 + i as u32) && down {
                            reqs.push(Request::Press);
                        }
                    }
                }
            }
            Id::Car | Id::Police => {
                let model = if id == Id::Car { self.car_model } else { self.police_model };
                if !host {
                    if self.once(t, 3.4, 0) {
                        self.mem.copy_start = look.their_car.and_then(|g| world::coords(m, g));
                    }
                    return;
                }
                if model == 0 {
                    return;
                }
                let Some(car) = self.spawn_car(m, me, model) else { return };
                if id == Id::Car {
                    self.car = Some(car);
                } else {
                    self.police = Some(car);
                }
                let seated = world::vehicle_of(m, me) == Some(car);
                if !seated && (self.once(t, 1.5, 0) || self.once(t, 2.2, 1)) {
                    world::put_in(m, me, car, -1);
                }
                if id == Id::Car {
                    if self.once(t, 3.4, 2) {
                        self.mem.me_start = world::coords(m, car);
                    }
                    if (3.5..6.5).contains(&t) && seated {
                        let (fx, fy) = world::forward(world::heading(m, car).unwrap_or(0.0));
                        let vz = world::velocity(m, car).map_or(0.0, |v| v.z);
                        world::set_velocity(m, car, Vector3::new(fx * 10.0, fy * 10.0, vz));
                    }
                    if self.once(t, 6.5, 3) {
                        world::halt(m, car, 5.0, 2);
                    }
                } else {
                    if self.once(t, 2.8, 2) {
                        world::set_siren(m, car, true);
                    }
                    if t >= 3.5 {
                        self.mem.siren_seen |= world::siren_on(m, car);
                    }
                    if self.once(t, 6.8, 3) {
                        world::leave_vehicle(m, me, car);
                    }
                }
            }
            Id::Ride => {
                if host {
                    return;
                }
                if self.once(t, 0.5, 0)
                    && let Some(copy) = look.their_car
                    && let Some(at) = world::coords(m, copy)
                {
                    let side = offset(at, world::heading(m, copy).unwrap_or(0.0), 0.0, 2.5);
                    teleport_facing(m, me, side, at);
                }
                for (i, at) in [1.5, 2.5, 3.5].into_iter().enumerate() {
                    if self.once(t, at, 1 + i as u32) && world::vehicle_of(m, me).is_none() {
                        reqs.push(Request::Press);
                    }
                }
            }
            Id::Swap => {
                if host {
                    if let Some(car) = self.car
                        && world::vehicle_of(m, me) == Some(car)
                    {
                        for (i, at) in [2.0, 3.0, 4.0, 5.0].into_iter().enumerate() {
                            if self.once(t, at, i as u32) && world::seat_of(m, me, car) == Some(-1) {
                                reqs.push(Request::Press);
                            }
                        }
                    }
                } else if world::vehicle_of(m, me).is_some() && self.once(t, 0.5, 0) {
                    reqs.push(Request::Command(vec!["wheel".into()]));
                }
            }
            Id::Out => {
                if self.once(t, 0.3, 0)
                    && let Some(v) = world::vehicle_of(m, me)
                {
                    if !host && world::seat_of(m, me, v) == Some(-1) {
                        self.adopted = Some(v);
                    }
                    world::leave_vehicle(m, me, v);
                }
            }
            Id::Bring => {
                if host {
                    if self.once(t, 1.5, 0) {
                        reqs.push(Request::Command(vec!["bring".into()]));
                    }
                    return;
                }
                if self.once(t, 0.3, 0)
                    && let Some(at) = them_pos
                {
                    teleport_facing(m, me, offset(at, them_heading, -40.0, 0.0), at);
                }
                for (i, at) in [3.0, 3.6, 4.2].into_iter().enumerate() {
                    if self.mem.asked && self.once(t, at, 1 + i as u32) {
                        reqs.push(Request::Press);
                    }
                }
            }
            Id::Signals => {
                let (ping, say) = if host { (0.5, 1.5) } else { (3.5, 4.5) };
                if self.once(t, ping, 0) {
                    reqs.push(Request::Command(vec!["ping".into()]));
                }
                if self.once(t, say, 1) {
                    reqs.push(Request::Command(vec!["say".into(), if host { "1".into() } else { "2".into() }]));
                }
            }
            Id::Gifts => {
                if host {
                    if self.once(t, 0.5, 0) {
                        world::equip(m, me, world::PISTOL, true);
                    }
                    if (0.6..1.8).contains(&t) {
                        world::equip(m, me, world::PISTOL, false);
                    }
                    let gifts: [&[&str]; 3] = [&["give", "health", "25"], &["give", "ammo"], &["give", "weapon"]];
                    for (i, (at, words)) in [2.0, 3.5, 5.0].into_iter().zip(gifts).enumerate() {
                        if self.once(t, at, 1 + i as u32) {
                            reqs.push(Request::Command(words.iter().map(|w| (*w).to_owned()).collect()));
                        }
                    }
                    if self.once(t, 7.6, 5) {
                        world::equip(m, me, world::UNARMED, false);
                    }
                    return;
                }
                if self.once(t, 0.3, 0)
                    && let Some(at) = them_pos
                {
                    teleport_facing(m, me, offset(at, them_heading, 2.0, 0.0), at);
                }
                if self.once(t, 0.5, 1)
                    && let Some(max) = world::max_health(m, me)
                {
                    world::set_health(m, me, max - 50);
                }
                if self.once(t, 1.2, 2) {
                    self.mem.health_mark = world::health(m, me);
                }
                if self.once(t, 7.2, 3) {
                    self.mem.health_after = world::health(m, me);
                    self.mem.pistol_given = Some(world::equip(m, me, world::PISTOL, false));
                }
                if self.once(t, 7.6, 4) {
                    world::equip(m, me, world::UNARMED, false);
                    heal(m, me);
                }
            }
            Id::Tidy => {
                if self.once(t, 0.3, 0) {
                    if let Some(v) = world::vehicle_of(m, me) {
                        world::leave_vehicle(m, me, v);
                    }
                    reqs.push(Request::ResetPlayer);
                    world::clear_wanted(m, me);
                }
                if self.once(t, 2.0, 1) {
                    for car in [self.car.take(), self.police.take(), self.adopted.take()].into_iter().flatten() {
                        if world::exists(m, car) && world::vehicle_of(m, me) != Some(car) {
                            world::delete(m, car, true);
                        }
                    }
                    if !host && let Some(at) = them_pos {
                        teleport_facing(m, me, offset(at, them_heading, 3.0, 0.0), at);
                    }
                }
            }
        }
    }

    /// The step's checks, from this game's side.
    #[allow(clippy::too_many_lines)]
    fn checks(&self, m: &Mod, id: Id) -> Vec<(String, Outcome, String)> {
        let host = self.host;
        let me = game::player_ped(m);
        let my_pos = me.and_then(|g| world::coords(m, g));
        let mem = &self.mem;
        let last = &self.last;
        let them_pos = last.them_pos;
        let stand_pos = last.stand_in.and_then(|g| world::coords(m, g));
        let mut out = Vec::new();
        match id {
            Id::Together => {
                let age = last.them_age;
                out.push(check("their state arrives", age.is_some_and(|a| a < Duration::from_secs(1)), format!("{} ms old", age.map_or(-1, |a| a.as_millis() as i64))));
                out.push(check("their stand-in is in your world", last.stand_in.is_some(), ""));
                let off = stand_pos.zip(them_pos).map(|(a, b)| dist(a, b));
                out.push(check("the stand-in is where they are", off.is_some_and(|d| d < NEAR_M), metres(off)));
                let gap = my_pos.zip(them_pos).map(|(a, b)| dist(a, b));
                out.push(check("you stand together", gap.is_some_and(|d| d < 8.0), metres(gap)));
            }
            Id::HostWalks | Id::GuestWalks => {
                let walker = (id == Id::HostWalks) == host;
                if walker {
                    let moved = mem.me_start.zip(my_pos).map(|(a, b)| dist(a, b));
                    let note = if mem.note.is_empty() { metres(moved) } else { format!("{}; {}", metres(moved), mem.note) };
                    out.push(check("the game walked you", moved.is_some_and(|d| d >= WALKED_M), note));
                } else {
                    let they_moved = mem.them_start.zip(them_pos).map(|(a, b)| dist(a, b));
                    if they_moved.is_none_or(|d| d < WALKED_M) {
                        out.push(skip("their stand-in walked with them", format!("they moved only {}", metres(they_moved))));
                    } else {
                        let moved = mem.stand_start.zip(stand_pos).map(|(a, b)| dist(a, b));
                        out.push(check("their stand-in walked with them", moved.is_some_and(|d| d >= WALKED_M), format!("{} of their {}", metres(moved), metres(they_moved))));
                        let off = stand_pos.zip(them_pos).map(|(a, b)| dist(a, b));
                        out.push(check("the stand-in kept up", off.is_some_and(|d| d < NEAR_M), metres(off)));
                        let gait = flags::WALKING | flags::RUNNING | flags::SPRINTING;
                        out.push(check("their walking was reported", mem.flags_seen & gait != 0, format!("flags seen {:04x}", mem.flags_seen)));
                    }
                }
            }
            Id::Weapon => {
                if host {
                    out.push(check("a pistol in your hand", mem.my_weapon_ok, ""));
                    if mem.i_shot {
                        out.push(check("the game counted your shots", true, ""));
                    } else {
                        out.push(skip("the game counted your shots", "the test could not pull the trigger for you: fire a few shots by hand to check"));
                    }
                } else {
                    out.push(check("their pistol reported", mem.them_weapon_seen, ""));
                    out.push(check("their stand-in holds it", mem.stand_weapon_seen, ""));
                    if mem.shots_seen {
                        out.push(check("their shots reported", true, ""));
                    } else {
                        out.push(skip("their shots reported", "none arrived: a real fault only if the host's 'the game counted your shots' passed"));
                    }
                }
            }
            Id::Health => {
                if host {
                    out.push(check("your health was set", mem.health_mark.is_some(), format!("{:?}", mem.health_mark)));
                } else {
                    let (start, low) = (mem.them_health_start, mem.them_health_low);
                    let drop = start.zip(low).map(|(a, b)| a - b);
                    out.push(check("their health drop arrived", drop.is_some_and(|d| (HURT - 15..=HURT + 15).contains(&d)), format!("{start:?} -> {low:?}")));
                }
            }
            Id::GuestDown | Id::HostDown => {
                if !last.revive_on {
                    out.push(skip("going down and reviving", "the host's revive rule is off"));
                    return out;
                }
                if (id == Id::HostDown) == host {
                    out.push(check("you went down at 1 health", mem.downed_seen, ""));
                    if last.spectate_on {
                        out.push(check("the camera watched your partner", mem.spectate_seen, ""));
                    } else {
                        out.push(skip("the camera watched your partner", "spectate is off in Settings"));
                    }
                    let up = !last.downed && me.is_some_and(|g| !world::is_dead(m, g));
                    out.push(check("your partner revived you", up, ""));
                } else {
                    out.push(check("you saw them go down", mem.downed_seen, ""));
                    out.push(check("they are back up", last.them_flags.is_some_and(|f| f & flags::DOWNED == 0), ""));
                }
            }
            Id::Car | Id::Police => {
                let police = id == Id::Police;
                if host {
                    let model = if police { self.police_model } else { self.car_model };
                    if model == 0 {
                        let why = if police { "sit in a police car once and run `mod coop fieldtest learn police`" } else { "no car near you and none saved: `mod coop fieldtest learn car`" };
                        out.push(skip(if police { "police car" } else { "a car" }, why));
                        return out;
                    }
                    let car = if police { self.police } else { self.car };
                    out.push(check("the car was spawned", car.is_some(), mem.note.clone()));
                    if police {
                        out.push(check("its siren went on", mem.siren_seen, ""));
                    } else {
                        let at_wheel = car.zip(me).is_some_and(|(c, g)| world::seat_of(m, g, c) == Some(-1));
                        out.push(check("you are at the wheel", at_wheel, ""));
                        let moved = mem.me_start.zip(car.and_then(|c| world::coords(m, c))).map(|(a, b)| dist(a, b));
                        out.push(check("it drove", moved.is_some_and(|d| d >= DRIVEN_M), metres(moved)));
                    }
                } else {
                    if mem.copy.is_none() && last.them_seat.is_none() {
                        out.push(skip("a copy of their car", "they never got into a car"));
                        return out;
                    }
                    out.push(check("a copy of their car appeared", mem.copy.is_some(), ""));
                    if mem.copy.is_none() {
                        return out;
                    }
                    out.push(check("the copy is the same model", mem.copy_model_ok == Some(true), ""));
                    if police {
                        out.push(check("its siren shows", mem.siren_seen, ""));
                    } else {
                        let now = last.their_car.and_then(|g| world::coords(m, g));
                        let moved = mem.copy_start.zip(now).map(|(a, b)| dist(a, b));
                        out.push(check("the copy drove with them", moved.is_some_and(|d| d >= DRIVEN_M), metres(moved)));
                        let off = now.zip(last.them_car_pos).map(|(a, b)| dist(a, b));
                        out.push(check("the copy is where their car is", off.is_some_and(|d| d < NEAR_M * 1.5), metres(off)));
                    }
                }
            }
            Id::Ride => {
                if host {
                    let Some(car) = self.car else {
                        out.push(skip("riding along", "no test car"));
                        return out;
                    };
                    out.push(check("they report riding", last.them_seat.is_some_and(|s| s != -1), format!("seat {:?}", last.them_seat)));
                    let beside = last.stand_in.is_some_and(|s| world::seat_of(m, s, car).is_some());
                    out.push(check("their stand-in sits in your car", beside, ""));
                } else {
                    let copy = last.their_car;
                    let in_copy = copy.is_some() && me.and_then(|g| world::vehicle_of(m, g)) == copy;
                    out.push(check("you got into their car", in_copy, ""));
                }
            }
            Id::Swap => {
                let car = me.and_then(|g| world::vehicle_of(m, g));
                let seat = car.zip(me).and_then(|(c, g)| world::seat_of(m, g, c));
                if car.is_none() {
                    out.push(skip("swapping seats", "you were not in a car"));
                } else if host {
                    out.push(check("you moved over", seat.is_some_and(|s| s != -1), format!("seat {seat:?}")));
                } else {
                    out.push(check("you took the wheel", seat == Some(-1), format!("seat {seat:?}")));
                }
            }
            Id::Out => {
                out.push(check("you are on foot", me.is_some_and(|g| world::vehicle_of(m, g).is_none()), ""));
                out.push(check("no copy of their car is left", last.their_car.is_none(), ""));
            }
            Id::Bring => {
                if host {
                    let gap = my_pos.zip(them_pos).map(|(a, b)| dist(a, b));
                    out.push(check("they came to you", gap.is_some_and(|d| d < 8.0), metres(gap)));
                } else {
                    out.push(check("their ask arrived", mem.asked, ""));
                }
            }
            Id::Signals => {
                out.push(check("their ping arrived", mem.spot, ""));
                out.push(check("their quick line arrived", mem.line, ""));
            }
            Id::Gifts => {
                if !host {
                    out.push(check("their health gift arrived", mem.gifts[0], ""));
                    let gained = mem.health_mark.zip(mem.health_after).map(|(a, b)| b - a);
                    out.push(check("your health went up", gained.is_some_and(|g| g >= 15), format!("{gained:?}")));
                    out.push(check("their ammo gift arrived", mem.gifts[1], ""));
                    out.push(check("their weapon gift arrived", mem.gifts[2], ""));
                    out.push(check("the pistol is in your hands", mem.pistol_given == Some(true), ""));
                }
            }
            Id::Tidy => out.push(check("you are up and well", !last.downed, "")),
        }
        out
    }

    /// The panel, top right.
    fn show(&self, m: &Mod) {
        let mut p = Panel::new(64);
        match self.phase {
            Phase::Countdown(since) => {
                let left = COUNTDOWN.saturating_sub(since.elapsed()).as_secs() + 1;
                p.title("Co-op field test");
                p.text(format!(" starting in {left} s: let go of the controls"), Tone::Warn);
                p.text(" `mod coop fieldtest stop` stops it", Tone::Dim);
            }
            Phase::Running => {
                let Some((n, since)) = self.step else {
                    p.title("Co-op field test");
                    p.text(" waiting for the host's first step", Tone::Dim);
                    m.show_panel(Surface::Hud, &p);
                    return;
                };
                p.title(format!("Co-op field test: step {} of {}", n + 1, STEPS.len()));
                p.text(format!(" {} ({:.0} s)", step_name(n), since.elapsed().as_secs_f32()), Tone::Good);
                let (pass, fail, skipped) = totals(&self.lines);
                p.text(format!(" so far: {pass} passed, {fail} failed, {skipped} skipped"), Tone::Dim);
                for l in self.lines.iter().rev().take(8) {
                    p.text(line_text(l), tone(l.outcome));
                }
            }
            Phase::Done(_) => {
                let (pass, fail, skipped) = totals(&self.lines);
                p.title("Co-op field test: over");
                let tone_all = if fail == 0 { Tone::Good } else { Tone::Warn };
                p.text(format!(" {}: {pass} passed, {fail} failed, {skipped} skipped", self.why_stopped.as_deref().unwrap_or("done")), tone_all);
                let not_passed = self.lines.iter().filter(|l| l.outcome == Outcome::Fail).chain(self.lines.iter().filter(|l| l.outcome == Outcome::Skip));
                for (i, l) in not_passed.enumerate() {
                    if i >= 16 {
                        p.text(" ... the rest is in the log", Tone::Dim);
                        break;
                    }
                    p.text(line_text(l), tone(l.outcome));
                }
                if fail == 0 && skipped == 0 {
                    p.text(" everything passed", Tone::Good);
                }
            }
            Phase::Off => return,
        }
        m.show_panel(Surface::Hud, &p);
    }
}

fn tone(o: Outcome) -> Tone {
    match o {
        Outcome::Pass => Tone::Good,
        Outcome::Fail => Tone::RED,
        Outcome::Skip => Tone::Dim,
    }
}

fn line_text(l: &Line) -> String {
    let who = if l.mine { "you" } else { "them" };
    let note = if l.note.is_empty() { String::new() } else { format!(" ({})", l.note) };
    format!(" {} {:>2} {who}: {}{note}", l.outcome.word(), l.step + 1, l.check)
}

fn step_name(n: u16) -> &'static str {
    STEPS.get(usize::from(n)).map_or("?", |s| s.1)
}

fn heal(m: &Mod, me: Guid) {
    if let Some(max) = world::max_health(m, me) {
        world::set_health(m, me, max);
    }
}

/// Teleports the player to `to` (a little up, so they land) facing `look_at`.
fn teleport_facing(m: &Mod, me: Guid, to: Vector3, look_at: Vector3) {
    game::teleport(m, me, Vector3::new(to.x, to.y, to.z + 0.4));
    world::set_heading(m, me, heading_to(to, look_at));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_fit_the_message_limits() {
        assert!(STEPS.len() < 200);
        for (_, name, length) in STEPS {
            assert!(*length >= 3.0 && *length <= 15.0, "{name}");
        }
        let total: f32 = STEPS.iter().map(|s| s.2).sum();
        assert!(total < 150.0, "the test should stay near two minutes: {total} s");
    }

    #[test]
    fn offsets_and_headings_agree() {
        let at = Vector3::new(0.0, 0.0, 0.0);
        // Ahead along a heading, then the heading back from there is the opposite.
        for h in [0.0_f32, 45.0, 90.0, 200.0] {
            let p = offset(at, h, 10.0, 0.0);
            assert!((dist(at, p) - 10.0).abs() < 0.01);
            let back = heading_to(p, at);
            let diff = (back - (h + 180.0).rem_euclid(360.0)).abs();
            assert!(diff < 0.1 || (diff - 360.0).abs() < 0.1, "{h}: {back}");
            // To the right is a quarter turn clockwise: heading minus 90.
            let r = offset(at, h, 0.0, 5.0);
            let to_r = heading_to(at, r);
            let want = (h - 90.0).rem_euclid(360.0);
            let d = (to_r - want).abs();
            assert!(d < 0.1 || (d - 360.0).abs() < 0.1, "{h}: right {to_r} want {want}");
        }
    }

    #[test]
    fn outcomes_round_trip() {
        for o in [Outcome::Pass, Outcome::Fail, Outcome::Skip] {
            assert_eq!(Outcome::from_code(o.code()), o);
        }
    }

    #[test]
    fn text_is_cut_to_the_limit() {
        let long = "x".repeat(500);
        assert_eq!(cut(&long).len(), coop_net::MAX_TEST_TEXT);
        assert_eq!(cut("short"), "short");
    }

    #[test]
    fn totals_count_each_outcome() {
        let l = |o| Line { step: 0, mine: true, check: String::new(), outcome: o, note: String::new() };
        let lines = vec![l(Outcome::Pass), l(Outcome::Pass), l(Outcome::Fail), l(Outcome::Skip)];
        assert_eq!(totals(&lines), (2, 1, 1));
    }
}
