//! The unattended test: `tools/test.ps1 -Auto`, with nobody at the keyboard.
//!
//! The script writes `autotest.txt` into the mod's data folder and starts
//! the game and `bc_coop_bot join --auto`. The mod reads the file once, when it
//! loads, and deletes it, so the next ordinary game is not a test. Then:
//!
//! 1. it waits until this player stands in the world (free roam, no
//!    cutscene or loading screen) for a while;
//! 2. it hosts, and waits for the bot to join;
//! 3. the bot runs its tour; each step's mark arrives here, and the mod
//!    watches what the step should show: the stand-in there and following,
//!    the bot's flags, health and stars coming through, its quick lines,
//!    gifts and asks arriving. It says yes to the bot's ask to come, and
//!    presses the interact key while the bot is down, to revive it;
//! 4. after the tour's last step (or when the bot leaves, or time runs
//!    out) it judges each step, writes the checks to the log under
//!    `autotest` and to `autotest-result.txt` beside it, and leaves the
//!    session. The script then closes the game and checks the log.
//!
//! It hosts as the settings say (port and session code): the script reads
//! them from `settings.txt` for the bot. The file has one setting a line
//! (all optional): `world_minutes 10` (to get into the world), `join_minutes 10` (for the
//! bot to join), `minutes 30` (for the whole test), and any number of
//! `run COMMAND` lines (`run objects booms on`), run once the bot is here:
//! the experimental switches are off otherwise. They are kept in
//! `extras.txt` like any switch; the script puts that file back.
//!
//! With `join ADDRESS` in the file the test is the guest's instead
//! (`tools/test.ps1 -AutoGuest`): the bot hosts, this game joins it, and the
//! bot's tour is its street, mission, fire, door and weather steps
//! ([`GUEST_EXPECTED`]). Those are judged by [`judge_world`], from what this
//! game has in its world and reads back ([`World`]), not from what arrived.
//!
//! Some steps need a player who moves (riding along needs a car); those are
//! skipped, and say so. The judging is [`judge`], which knows nothing of the
//! game and is tested below.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use coop_net::{Event, Outcome, PlayerState, activity, flags};
use larp_mod_api::{Guid, Mod, Vector3};

use crate::debug::{self, dlog};
use crate::partner::Counts;

/// The file that asks for a test, in the mod's data folder.
const ASK_FILE: &str = "autotest.txt";
/// The file the result goes to, beside it.
const RESULT_FILE: &str = "autotest-result.txt";
/// How long this player must stand in the world before the test hosts: the
/// game streams the street in after the loading screen goes.
const SETTLE: Duration = Duration::from_secs(15);
/// How long after the tour's last step the test ends.
const AFTER_LAST: Duration = Duration::from_secs(3);
/// How often the interact key is pressed while the bot is down.
const PRESS_EVERY: Duration = Duration::from_millis(1500);
/// The tour's last step, as the bot names it.
const LAST_STEP: &str = "done";
/// An explosion or fire the bot asks for nearer this player than this is
/// a warning: the host makes it for real, and it could hurt this player.
const ASK_NEAR: f32 = 5.0;

/// What `autotest.txt` asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub world_wait: Duration,
    pub join_wait: Duration,
    pub total: Duration,
    /// Commands run once the bot is here, as typed after `mod coop`.
    pub runs: Vec<Vec<String>>,
    /// The bot hosts here and this game joins it; `None`: this game hosts.
    pub join: Option<String>,
}

impl Default for Plan {
    fn default() -> Plan {
        Plan { world_wait: Duration::from_secs(600), join_wait: Duration::from_secs(600), total: Duration::from_secs(1800), runs: Vec::new(), join: None }
    }
}

/// Reads the file's lines; unknown or broken ones are left at the default.
pub fn parse_plan(text: &str) -> Plan {
    let mut p = Plan::default();
    for line in text.lines() {
        let mut w = line.split_whitespace();
        let (Some(key), Some(value)) = (w.next(), w.next()) else { continue };
        let mins = || value.parse::<u64>().ok().filter(|n| (1..=180).contains(n)).map(|n| Duration::from_secs(n * 60));
        match key {
            "world_minutes" => p.world_wait = mins().unwrap_or(p.world_wait),
            "join_minutes" => p.join_wait = mins().unwrap_or(p.join_wait),
            "minutes" => p.total = mins().unwrap_or(p.total),
            "join" => p.join = Some(value.to_owned()),
            "run" => p.runs.push(line.split_whitespace().skip(1).map(str::to_owned).collect()),
            _ => {}
        }
    }
    p
}

/// `tour 3/23: jumping` -> `jumping`.
pub fn step_of_mark(note: &str) -> Option<&str> {
    let rest = note.strip_prefix("tour ")?;
    let (count, name) = rest.split_once(": ")?;
    let (i, n) = count.split_once('/')?;
    (i.parse::<u32>().is_ok() && n.parse::<u32>().is_ok()).then_some(name.trim())
}

/// What the test asks of the rest of the mod this frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Want {
    /// Host, as the settings say.
    Host,
    /// Join the bot at this address.
    Join(String),
    /// The interact key, as if pressed.
    Press,
    /// A feature's command, as if typed after `mod coop`.
    Command(Vec<String>),
    Leave,
}

/// What this game sees this frame.
pub struct Look<'a> {
    pub me: Option<&'a PlayerState>,
    /// This game plays a protagonist (its model is Jason's or Lucia's).
    pub protagonist: bool,
    pub connected: bool,
    pub them: Option<&'a PlayerState>,
    pub them_age: Option<Duration>,
    pub stand_in: Option<Guid>,
    pub stand_in_pos: Option<Vector3>,
    pub their_car: Option<Guid>,
    pub their_car_pos: Option<Vector3>,
    pub counts: &'a Counts,
    /// Explosions and fires made here for the guest, this game run.
    pub booms_made: u64,
    pub fires_made: u64,
    /// The host's world here, in the guest's test.
    pub world: Option<World>,
}

/// The host's world as this game, the guest, has it now. The first five are
/// how many there are; the next ones count up over the game run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct World {
    pub peds: usize,
    pub cars: usize,
    /// Copies whose siren the game says is on.
    pub sirens: usize,
    /// Copies of the host's fires.
    pub fires: usize,
    /// Blips on mission copies.
    pub blips: usize,
    pub deaths: u64,
    /// Copies put in their place outright, for having fallen behind.
    pub snaps: u64,
    pub faced: u64,
    pub tasks: u64,
    pub car_changes: u64,
    pub booms_shown: u64,
    /// Fires started here that the game counted burning a moment later.
    pub fires_burning: u64,
    pub doors_heard: u64,
    pub doors_matched: u64,
    /// Locks and open ratios set on this game's doors.
    pub doors_set: u64,
    pub doors_held: u64,
    pub props_matched: u64,
    pub props_not_found: u64,
    /// What the game reads: rain 0 to 1, wind in m/s.
    pub rain: Option<f32>,
    pub wind: Option<f32>,
}

/// What one step of the tour showed.
#[derive(Clone, Debug, Default)]
pub struct Tally {
    pub name: String,
    pub frames: u32,
    /// Frames with their state less than a second old.
    pub fresh: u32,
    pub stand_in: u32,
    pub their_car: u32,
    /// Metres between the stand-in and where they say they are, on foot.
    pub dist: Vec<f32>,
    /// The same for the copy of their car, while they drive.
    pub car_dist: Vec<f32>,
    /// Every flag seen on them.
    pub flags: u16,
    /// Flags seen on them at the step's end (to tell a revive).
    pub flags_last: u16,
    pub health_min: Option<i32>,
    pub wanted_max: u8,
    pub my_wanted_max: u8,
    /// This player's stars at the step's last frame.
    pub my_wanted_last: u8,
    pub waypoint: bool,
    /// [`activity`] values seen on them, one bit each.
    pub activities: u8,
    pub signals: u32,
    pub gifts: u32,
    pub asks: u32,
    /// The guest's explosion asks (`Event::BoomAsked`) and fire asks
    /// (`Event::HazardAsked`) that reached the features this step.
    pub boom_asks: u32,
    pub fire_asks: u32,
    /// The nearest of those to this player, metres on the ground.
    pub ask_near: Option<f32>,
    /// Explosions and fires the game made for the guest this step. `None`
    /// before the step's first frame.
    pub booms_made: Option<u64>,
    pub fires_made: Option<u64>,
    /// The two counters at the step's first frame.
    made_start: Option<(u64, u64)>,
    /// The host's world at the step's first and last frames, and the most
    /// peds, cars, sirens, fires and blips there were at once.
    pub world_start: Option<World>,
    pub world_end: World,
    pub world_most: World,
    /// When the step began, and how long it has lasted.
    started: Option<Instant>,
    pub secs: f64,
    pub missions_started: u32,
    pub missions_ended: Vec<Outcome>,
    pub counts_start: Counts,
    pub counts_end: Counts,
    pub ped_start: Option<Guid>,
    pub ped_end: Option<Guid>,
}

impl Tally {
    fn new(name: &str, counts: &Counts, ped: Option<Guid>) -> Tally {
        Tally { name: name.to_owned(), counts_start: counts.clone(), counts_end: counts.clone(), ped_start: ped, ped_end: ped, ..Tally::default() }
    }

    fn sample(&mut self, look: &Look) {
        self.frames += 1;
        self.secs = self.started.get_or_insert_with(Instant::now).elapsed().as_secs_f64();
        self.counts_end = look.counts.clone();
        self.ped_end = look.stand_in;
        let (booms, fires) = *self.made_start.get_or_insert((look.booms_made, look.fires_made));
        self.booms_made = Some(look.booms_made.saturating_sub(booms));
        self.fires_made = Some(look.fires_made.saturating_sub(fires));
        if let Some(w) = look.world {
            self.world_start.get_or_insert(w);
            self.world_end = w;
            let most = &mut self.world_most;
            most.peds = most.peds.max(w.peds);
            most.cars = most.cars.max(w.cars);
            most.sirens = most.sirens.max(w.sirens);
            most.fires = most.fires.max(w.fires);
            most.blips = most.blips.max(w.blips);
            most.rain = w.rain.into_iter().chain(most.rain).reduce(f32::max);
            most.wind = w.wind.into_iter().chain(most.wind).reduce(f32::max);
        }
        if look.them_age.is_some_and(|a| a < Duration::from_secs(1)) {
            self.fresh += 1;
        }
        if look.stand_in.is_some() {
            self.stand_in += 1;
        }
        if look.their_car.is_some() {
            self.their_car += 1;
        }
        if let Some(me) = look.me {
            self.my_wanted_max = self.my_wanted_max.max(me.wanted);
            self.my_wanted_last = me.wanted;
        }
        let Some(t) = look.them else { return };
        self.flags |= t.flags;
        self.flags_last = t.flags;
        if t.health > 0 {
            self.health_min = Some(self.health_min.map_or(t.health, |h| h.min(t.health)));
        }
        self.wanted_max = self.wanted_max.max(t.wanted);
        self.waypoint |= t.waypoint.is_some();
        if t.activity <= activity::MAX {
            self.activities |= 1 << t.activity;
        }
        let flat = |v: Vector3| ((v.x - t.pos[0]).powi(2) + (v.y - t.pos[1]).powi(2)).sqrt();
        match (&t.vehicle, look.stand_in_pos, look.their_car_pos) {
            (None, Some(p), _) => self.dist.push(flat(p)),
            (Some(_), _, Some(c)) => self.car_dist.push(flat(c)),
            _ => {}
        }
    }

    /// An ask at `pos`: how near this player it is.
    fn ask_from(&mut self, me: Option<&PlayerState>, pos: [f32; 3]) {
        if let Some(me) = me {
            let d = (pos[0] - me.pos[0]).hypot(pos[1] - me.pos[1]);
            self.ask_near = Some(self.ask_near.map_or(d, |n| n.min(d)));
        }
    }

    /// How far one of the world's counters went up in this step.
    fn world_delta(&self, f: impl Fn(&World) -> u64) -> u64 {
        self.world_start.map_or(0, |s| f(&self.world_end).saturating_sub(f(&s)))
    }

    fn delta(&self, f: impl Fn(&Counts) -> u64) -> u64 {
        f(&self.counts_end).saturating_sub(f(&self.counts_start))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    Pass,
    Skip,
    Warn,
    Fail,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Pass => "PASS",
            Verdict::Skip => "SKIP",
            Verdict::Warn => "WARN",
            Verdict::Fail => "FAIL",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub name: String,
    pub verdict: Verdict,
    pub detail: String,
}

fn check(name: &str, verdict: Verdict, detail: impl Into<String>) -> Check {
    Check { name: name.to_owned(), verdict, detail: detail.into() }
}

fn pass_if(name: &str, ok: bool, yes: &str, no: &str) -> Check {
    if ok { check(name, Verdict::Pass, yes) } else { check(name, Verdict::Fail, no) }
}

fn median(v: &[f32]) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(f32::total_cmp);
    Some(s[s.len() / 2])
}

fn ratio(n: u32, of: u32) -> f32 {
    if of == 0 { 0.0 } else { n as f32 / of as f32 }
}

/// The steps a tour must have run (the bot's `TOUR` when it joins).
pub const EXPECTED: &[&str] = &[
    "walking", "running", "jumping", "aiming", "shooting", "hurt", "wanted", "wanted gone", "waypoint", "down", "riding", "quick line", "ping", "gift", "bring", "fast car", "loading screen",
    "swimming", "diving", "melee", "mission", "free roam", "boom ask", "fire ask", "done",
];

/// The steps of the bot's tour when it hosts with nobody at the keyboard.
pub const GUEST_EXPECTED: &[&str] = &[
    "crowd", "crowd dead", "crowd police", "mission start", "mission passed", "mission again", "mission failed", "explosion", "pickup", "crowd shooting", "car detail", "cowering", "fire", "door", "weather",
    "crowd off", "street", "done",
];

/// The bot's crowd of 12: walkers and drivers, and their cars.
const CROWD_PEDS: usize = 12;
const CROWD_CARS: usize = 6;
/// The bot's `weather` step: this much rain read here counts as raining.
const RAINS: f32 = 0.15;
const RAIN_SENT: f32 = 0.8;
const WIND_SENT: f32 = 12.0;
/// How much the wind has to rise in the step (m/s): this game's own may be
/// near the host's before anything is set.
const WIND_RISE: f32 = 0.3;

/// One step of the guest's test. `None`: nothing to judge (`done`).
fn judge_world(t: &Tally) -> Option<Check> {
    let name = t.name.as_str();
    let most = &t.world_most;
    let end = &t.world_end;
    if t.world_start.is_none() && name != LAST_STEP {
        return Some(check(name, Verdict::Fail, "this game's world was never looked at in the step"));
    }
    Some(match name {
        "crowd" => {
            let seen = format!("{} of {CROWD_PEDS} people and {} of {CROWD_CARS} cars were there at once", most.peds, most.cars);
            let v = match (most.peds, most.cars) {
                (0, _) => Verdict::Fail,
                (p, c) if p >= CROWD_PEDS && c >= CROWD_CARS => Verdict::Pass,
                _ => Verdict::Warn,
            };
            check(name, v, seen)
        }
        // The host's real street, as an earlier run recorded it.
        "street" => {
            let there = most.peds + most.cars;
            if there == 0 {
                return Some(check(name, Verdict::Skip, "no copies: the bot had no recorded street (run -Auto first)"));
            }
            let rate = t.world_delta(|w| w.snaps) as f64 / t.secs.max(1.0) / there as f64 * 60.0;
            let says = format!("{} people and {} cars of a real street at once; each jumped {rate:.1} times a minute", most.peds, most.cars);
            check(name, if rate <= 2.0 { Verdict::Pass } else if rate <= 10.0 { Verdict::Warn } else { Verdict::Fail }, says)
        }
        "crowd dead" => pass_if(name, t.world_delta(|w| w.deaths) > 0, "a copy died with the host's", "no copy died"),
        "crowd police" => pass_if(name, most.sirens > 0, "the game says a copy's siren is on", "no copy's siren is on"),
        "mission start" | "mission again" => match (t.missions_started, most.blips) {
            (0, _) => check(name, Verdict::Fail, "the host's mission start never arrived"),
            (_, 0) => check(name, Verdict::Fail, "the mission start arrived, but no copy got a blip"),
            (_, n) => check(name, Verdict::Pass, format!("the mission start arrived, and {n} copies had a blip")),
        },
        "mission passed" | "mission failed" => {
            let want = if name == "mission passed" { Outcome::Passed } else { Outcome::Failed };
            match t.missions_ended.as_slice() {
                [] => check(name, Verdict::Fail, "the mission's end never arrived"),
                [o] if *o == want && end.blips == 0 => check(name, Verdict::Pass, "the outcome arrived and the blips went"),
                [o] if *o == want => check(name, Verdict::Fail, format!("the outcome arrived, but {} blip(s) stayed", end.blips)),
                other => check(name, Verdict::Fail, format!("heard {other:?}, not one {want:?}")),
            }
        }
        "explosion" => match t.world_delta(|w| w.booms_shown) {
            0 => check(name, Verdict::Fail, "the host's explosion was not shown"),
            1 => check(name, Verdict::Pass, "the host's explosion was shown once"),
            n => check(name, Verdict::Warn, format!("the host's one explosion was shown {n} times")),
        },
        // The bot's pickup and door are of made-up models: this game can only
        // look for them.
        "pickup" => match (t.world_delta(|w| w.props_matched), t.world_delta(|w| w.props_not_found)) {
            (0, 0) => check(name, Verdict::Fail, "this game never looked for the host's pickup"),
            (0, _) => check(name, Verdict::Pass, "this game looked for the host's pickup (a made-up model: none to find)"),
            _ => check(name, Verdict::Warn, "this game matched a made-up model to something"),
        },
        "crowd shooting" => pass_if(name, t.world_delta(|w| w.faced) > 0, "the shooter's copy turned to its target (drawn shots are off)", "no copy turned to its target"),
        "car detail" => pass_if(name, t.world_delta(|w| w.car_changes) > 0, "a car copy's doors, tyres, windows or lights were set", "no car copy was changed"),
        "cowering" => pass_if(name, t.world_delta(|w| w.tasks) > 0, "a copy was given the host's task", "no copy was given a task"),
        "fire" => match (most.fires, t.world_delta(|w| w.fires_burning)) {
            (0, _) => check(name, Verdict::Fail, "the host's fire was not copied"),
            (_, 0) => check(name, Verdict::Fail, "a copy was started, but the game counted no fire there"),
            _ => check(name, Verdict::Pass, "the host's fire was copied, and the game counted it burning"),
        },
        "door" => match (t.world_delta(|w| w.doors_heard), t.world_delta(|w| w.doors_matched)) {
            (0, _) => check(name, Verdict::Fail, "the host's door never arrived"),
            (_, 0) => check(name, Verdict::Pass, "the host's door arrived (a made-up model: no door here to move)"),
            _ if t.world_delta(|w| w.doors_held) > 0 => check(name, Verdict::Pass, "this game's own door stood open as the host's"),
            _ if t.world_delta(|w| w.doors_set) > 0 => check(name, Verdict::Fail, "this game set its own door, but it did not stand as the host's"),
            _ => check(name, Verdict::Fail, "this game found its own door, but did not set it"),
        },
        "weather" => {
            // The most, not the last: the next step's weather may be here
            // before its mark. How hard it rains is up to the game's own
            // rain weather, which the bot only makes up a level for.
            // Both have to rise in the step: what was so before proves nothing.
            let start = t.world_start.unwrap_or_default();
            let rose = |from: Option<f32>, to: Option<f32>, by: f32| from.zip(to).is_some_and(|(a, b)| b - a >= by);
            let says = format!(
                "rain went from {:?} to {:?} (the bot's {RAIN_SENT} is not matched, only that it rains), wind from {:?} to {:?} m/s (the host's {WIND_SENT})",
                start.rain, most.rain, start.wind, most.wind
            );
            let rain = rose(start.rain, most.rain, RAINS);
            let wind = rose(start.wind, most.wind, WIND_RISE) && most.wind.is_some_and(|w| (w - WIND_SENT).abs() <= 4.0);
            check(name, if rain && wind { Verdict::Pass } else if rain || wind { Verdict::Warn } else { Verdict::Fail }, says)
        }
        "crowd off" => {
            let left = format!("{} people, {} cars, {} fires and rain {:?} are left", end.peds, end.cars, end.fires, end.rain);
            if end.peds + end.cars + end.fires > 0 {
                check(name, Verdict::Fail, left)
            } else if end.rain.is_some_and(|r| r > 0.25) {
                check(name, Verdict::Warn, left)
            } else {
                check(name, Verdict::Pass, "the copies and the fire are gone, and the rain stopped")
            }
        }
        _ => return None,
    })
}

/// `boom ask` / `fire ask`: the bot (the guest) sent exactly one ask in the
/// step. PASS proves the guest's ask crossed the link, was taken once (three
/// copies are sent) and was handed to the features; with `made` (once a
/// feature counts what it makes) it also proves the game made it. It does
/// not prove the game drew it or what it hurt.
fn judge_ask(name: &str, what: &str, asked: u32, near: Option<f32>, made: Option<u64>) -> Check {
    let at = near.map_or_else(String::new, |d| format!(", {d:.1} m from this player"));
    match (asked, made) {
        (0, _) => check(name, Verdict::Fail, format!("the guest's {what} ask never reached the features")),
        (_, Some(0)) => check(name, Verdict::Fail, format!("the guest's {what} ask arrived{at}, but the game made none")),
        (n, _) if n > 1 => check(name, Verdict::Warn, format!("the guest's one {what} ask arrived {n} times (taken more than once?){at}")),
        _ if near.is_some_and(|d| d < ASK_NEAR) => check(name, Verdict::Warn, format!("the guest's {what} ask arrived{at}: too near this player")),
        (_, Some(n)) => check(name, Verdict::Pass, format!("the guest's {what} ask arrived once{at}, and the game made {n}")),
        (_, None) => check(name, Verdict::Pass, format!("the guest's {what} ask arrived once{at} (what the game made is not counted yet)")),
    }
}

/// Every check, from the steps as they ran.
pub fn judge(steps: &[Tally], guest: bool) -> Vec<Check> {
    let mut out = Vec::new();
    let find = |name: &str| steps.iter().find(|t| t.name == name);
    for name in if guest { GUEST_EXPECTED } else { EXPECTED } {
        if find(name).is_none() {
            out.push(check(name, Verdict::Fail, "the step never ran (the tour stopped before it, or the bot's tour changed)"));
        }
    }

    // The whole run: the link, and the stand-in there.
    let (frames, fresh, there) = steps.iter().filter(|t| t.name != "loading screen").fold((0, 0, 0), |(f, r, s), t| (f + t.frames, r + t.fresh, s + t.stand_in));
    let fr = ratio(fresh, frames);
    out.push(match fr {
        _ if frames == 0 => check("link", Verdict::Fail, "no frames were seen during the tour"),
        r if r >= 0.9 => check("link", Verdict::Pass, format!("their state was fresh in {:.0}% of frames", r * 100.0)),
        r if r >= 0.7 => check("link", Verdict::Warn, format!("their state was fresh in only {:.0}% of frames", r * 100.0)),
        r => check("link", Verdict::Fail, format!("their state was fresh in only {:.0}% of frames", r * 100.0)),
    });
    let sr = ratio(there, frames);
    out.push(match sr {
        r if r >= 0.95 => check("stand-in", Verdict::Pass, format!("there in {:.0}% of frames", r * 100.0)),
        r if r >= 0.8 => check("stand-in", Verdict::Warn, format!("there in only {:.0}% of frames", r * 100.0)),
        r => check("stand-in", Verdict::Fail, format!("there in only {:.0}% of frames", r * 100.0)),
    });
    let failures: u64 = steps.iter().map(|t| t.delta(|c| c.ped_spawn_failures) + t.delta(|c| c.car_spawn_failures)).sum();
    if failures > 0 {
        out.push(check("spawns", Verdict::Warn, format!("{failures} stand-in or car spawn(s) failed")));
    }

    if guest {
        out.extend(steps.iter().filter_map(judge_world));
        return out;
    }

    for t in steps {
        let name = t.name.as_str();
        let c = match name {
            "walking" | "running" => match median(&t.dist) {
                None => check(name, Verdict::Fail, "no stand-in position to compare with theirs"),
                Some(d) if d <= 2.5 => check(name, Verdict::Pass, format!("the stand-in keeps {d:.1} m from where they are (median)")),
                Some(d) if d <= 5.0 => check(name, Verdict::Warn, format!("the stand-in lags {d:.1} m behind (median)")),
                Some(d) => check(name, Verdict::Fail, format!("the stand-in is {d:.1} m from where they are (median)")),
            },
            "jumping" => match (t.flags & flags::JUMPING != 0, t.delta(|c| c.jumps)) {
                (false, _) => check(name, Verdict::Fail, "their jump never came through"),
                (true, 0) => check(name, Verdict::Warn, "their jump came through, but the stand-in did not jump"),
                (true, n) => check(name, Verdict::Pass, format!("the stand-in jumped ({n})")),
            },
            "aiming" => match (t.flags & flags::AIMING != 0, t.delta(|c| c.aims)) {
                (false, _) => check(name, Verdict::Fail, "their aim never came through"),
                (true, 0) => check(name, Verdict::Warn, "their aim came through, but the stand-in did not aim"),
                (true, n) => check(name, Verdict::Pass, format!("the stand-in took their aim ({n} order(s); a bare-handed stand-in only faces the spot)")),
            },
            "shooting" => match t.delta(|c| c.shots) {
                0 => check(name, Verdict::Fail, "the stand-in fired no shots"),
                n => check(name, Verdict::Pass, format!("the stand-in fired {n} shot(s)")),
            },
            "hurt" => match t.health_min {
                Some(h) if h <= 90 => check(name, Verdict::Pass, format!("their health came through ({h})")),
                h => check(name, Verdict::Fail, format!("their health never dropped to 90 (lowest {h:?})")),
            },
            "wanted" => match (t.wanted_max, t.my_wanted_max) {
                (0, _) => check(name, Verdict::Fail, "their stars never came through"),
                (w, 0) => check(name, Verdict::Warn, format!("their {w} stars came through, but this player got none (shared wanted)")),
                (w, mine) => check(name, Verdict::Pass, format!("their {w} stars came through, and this player got {mine}")),
            },
            "wanted gone" => match (t.my_wanted_max, t.my_wanted_last) {
                (0, _) => check(name, Verdict::Skip, "this player had no stars to lose"),
                (_, 0) => check(name, Verdict::Pass, "they lost their stars, and so did this player"),
                (_, left) => check(name, Verdict::Fail, format!("they lost their stars, but this player still has {left}")),
            },
            "waypoint" => pass_if(name, t.waypoint, "their waypoint came through", "their waypoint never came through"),
            "down" => match (t.flags & flags::DOWNED != 0, t.flags_last & flags::DOWNED != 0) {
                (false, _) => check(name, Verdict::Fail, "their going down never came through"),
                (true, true) => check(name, Verdict::Warn, "they went down, but pressing the interact key did not revive them (too far away?)"),
                (true, false) => check(name, Verdict::Pass, "they went down and were revived"),
            },
            "riding" => check(name, Verdict::Skip, "needs this player to drive a car"),
            "quick line" | "ping" => pass_if(name, t.signals > 0, "their signal arrived", "their signal never arrived"),
            "gift" => pass_if(name, t.gifts > 0, "their gift arrived", "their gift never arrived"),
            "bring" => pass_if(name, t.asks > 0, "their ask to come arrived (and was accepted)", "their ask to come never arrived"),
            "fast car" => {
                let snaps = t.delta(|c| c.car_snaps);
                match median(&t.car_dist) {
                    None if t.their_car == 0 => check(name, Verdict::Skip, "no copy of their car (the bot needs a car model: -BotCar)"),
                    None => check(name, Verdict::Warn, "a copy of their car, but no position to compare"),
                    Some(d) if snaps > 10 || d > 15.0 => check(name, Verdict::Fail, format!("the car copy jumped {snaps} time(s), {d:.1} m off (median)")),
                    Some(d) if snaps > 3 || d > 6.0 => check(name, Verdict::Warn, format!("the car copy jumped {snaps} time(s), {d:.1} m off (median)")),
                    Some(d) => check(name, Verdict::Pass, format!("the car copy glides: {snaps} jump(s), {d:.1} m off (median)")),
                }
            }
            "loading screen" => {
                // `deletes` also counts the car copy let go when they come
                // back on foot: the stand-in itself is what must stay.
                let made = t.delta(|c| c.ped_spawns);
                if made > 0 || t.ped_start != t.ped_end {
                    check(name, Verdict::Fail, format!("the stand-in was made again through their silence ({made} spawned)"))
                } else if ratio(t.stand_in, t.frames) < 0.95 {
                    check(name, Verdict::Fail, "the stand-in was gone during their silence")
                } else {
                    check(name, Verdict::Pass, "the stand-in waited through their silence")
                }
            }
            "swimming" => pass_if(name, t.flags & flags::SWIMMING != 0, "their swimming came through", "their swimming never came through"),
            "diving" => pass_if(name, t.flags & flags::DIVING != 0, "their diving came through", "their diving never came through"),
            "melee" => pass_if(name, t.flags & flags::MELEE != 0, "their fighting came through", "their fighting never came through"),
            "mission" => pass_if(name, t.activities & (1 << activity::MISSION) != 0, "their mission came through", "their mission never came through"),
            "free roam" => pass_if(name, t.activities & (1 << activity::FREE) != 0, "their free roam came through", "their free roam never came through"),
            "boom ask" => judge_ask(name, "explosion", t.boom_asks, t.ask_near, t.booms_made),
            "fire ask" => judge_ask(name, "fire", t.fire_asks, t.ask_near, t.fires_made),
            _ => continue,
        };
        out.push(c);
    }
    out
}

enum Phase {
    /// Not asked for.
    Off,
    /// Waiting for this player to stand in the world.
    World { stable_since: Option<Instant> },
    /// Hosting, waiting for the bot.
    Hosting { since: Instant },
    /// The tour is running.
    Running,
    /// Judged and written.
    Done,
}

pub struct AutoTest {
    plan: Plan,
    phase: Phase,
    started: Instant,
    steps: Vec<Tally>,
    /// When the tour's last step began.
    last_step_at: Option<Instant>,
    /// When the last mission event came: it may be here just before the mark
    /// of the step it belongs to.
    mission_at: Option<Instant>,
    /// When their last signal came.
    signal_at: Option<Instant>,
    last_press: Option<Instant>,
    result_path: PathBuf,
}

impl Default for AutoTest {
    fn default() -> AutoTest {
        AutoTest { plan: Plan::default(), phase: Phase::Off, started: Instant::now(), steps: Vec::new(), last_step_at: None, mission_at: None, signal_at: None, last_press: None, result_path: PathBuf::new() }
    }
}

impl AutoTest {
    /// Reads and deletes `autotest.txt`, if there is one.
    pub fn load(m: &Mod) -> AutoTest {
        let dir = m.data_dir();
        let ask = dir.join(ASK_FILE);
        let mut t = AutoTest { result_path: dir.join(RESULT_FILE), ..AutoTest::default() };
        let Ok(text) = std::fs::read_to_string(&ask) else { return t };
        if let Err(e) = std::fs::remove_file(&ask) {
            dlog!(Warn, "autotest", "can't delete {}: {e} (the next game would test again)", ask.display());
        }
        let _ = std::fs::remove_file(&t.result_path);
        t.plan = parse_plan(&text);
        t.phase = Phase::World { stable_since: None };
        dlog!(Info, "autotest", "asked for by {}: {:?}. Waiting for this player to stand in the world", ask.display(), t.plan);
        m.notify("co-op: unattended test: waiting for the world, then hosting for the bot", 8000);
        t
    }

    /// The test is running.
    pub fn active(&self) -> bool {
        !matches!(self.phase, Phase::Off | Phase::Done)
    }

    /// This game is the guest in the test.
    pub fn is_guest(&self) -> bool {
        self.plan.join.is_some()
    }

    /// A mark from the partner: the bot's tour marks each step.
    pub fn on_mark(&mut self, note: &str, counts: &Counts, stand_in: Option<Guid>) {
        if !matches!(self.phase, Phase::Running) {
            return;
        }
        let Some(name) = step_of_mark(note) else { return };
        dlog!(Info, "autotest", "step: {name}");
        if name == LAST_STEP {
            self.last_step_at = Some(Instant::now());
        }
        // From the last step's end, not this one's first frame: what a step
        // asks for may already be done by then.
        let world_start = self.steps.last().filter(|t| t.world_start.is_some()).map(|t| t.world_end);
        let mut next = Tally { world_start, ..Tally::new(name, counts, stand_in) };
        if self.mission_at.is_some_and(|t| t.elapsed() < MARK_LATE)
            && let Some(last) = self.steps.last_mut()
        {
            take_early(last, &mut next);
        }
        if self.signal_at.is_some_and(|t| t.elapsed() < MARK_LATE)
            && let Some(last) = self.steps.last_mut()
        {
            signal_early(last, &mut next);
        }
        self.steps.push(next);
    }

    /// One frame: what this game sees, and the partner's events this frame.
    pub fn step(&mut self, m: &Mod, look: &Look, events: &[Event]) -> Vec<Want> {
        let mut want = Vec::new();
        let now = Instant::now();
        match &mut self.phase {
            Phase::Off | Phase::Done => {}
            Phase::World { stable_since } => {
                let ready = look.protagonist && look.me.is_some_and(|s| s.activity == activity::FREE && !s.scene && !s.dead);
                match (*stable_since, ready) {
                    (_, false) => *stable_since = None,
                    (None, true) => {
                        *stable_since = Some(now);
                        dlog!(Info, "autotest", "this player stands in the world: {} in {} s if it stays so", if self.plan.join.is_some() { "joining" } else { "hosting" }, SETTLE.as_secs());
                    }
                    (Some(at), true) if now.duration_since(at) >= SETTLE => {
                        if let Some(at) = &self.plan.join {
                            dlog!(Info, "autotest", "joining the bot at {at}");
                            want.push(Want::Join(at.clone()));
                        } else {
                            dlog!(Info, "autotest", "hosting for the bot");
                            want.push(Want::Host);
                        }
                        self.phase = Phase::Hosting { since: now };
                    }
                    _ => {}
                }
                if matches!(self.phase, Phase::World { .. }) && self.started.elapsed() >= self.plan.world_wait {
                    let why = format!("this player never stood in the world in {} min (a menu, the title screen or a loading screen?)", self.plan.world_wait.as_secs() / 60);
                    self.finish(m, Some(&why), &mut want);
                }
            }
            Phase::Hosting { since } => {
                if look.connected {
                    dlog!(Info, "autotest", "the bot is here: waiting for its tour");
                    want.extend(self.plan.runs.iter().cloned().map(Want::Command));
                    self.phase = Phase::Running;
                } else if now.duration_since(*since) >= self.plan.join_wait {
                    let why = format!("the bot was never there in {} min", self.plan.join_wait.as_secs() / 60);
                    self.finish(m, Some(&why), &mut want);
                }
            }
            Phase::Running => self.running(m, look, events, now, &mut want),
        }
        if self.active() && self.started.elapsed() >= self.plan.total {
            let why = format!("the test did not end in {} min", self.plan.total.as_secs() / 60);
            self.finish(m, Some(&why), &mut want);
        }
        want
    }

    fn running(&mut self, m: &Mod, look: &Look, events: &[Event], now: Instant, want: &mut Vec<Want>) {
        if events.iter().any(|e| matches!(e, Event::Signal(_))) {
            self.signal_at = Some(now);
        }
        if let Some(t) = self.steps.last_mut() {
            t.sample(look);
            for e in events {
                match e {
                    Event::Signal(_) => t.signals += 1,
                    Event::Gift(_) => t.gifts += 1,
                    Event::Asked { .. } => {
                        t.asks += 1;
                        want.push(Want::Command(vec!["accept".into()]));
                    }
                    Event::BoomAsked(b) => {
                        t.boom_asks += 1;
                        t.ask_from(look.me, b.pos);
                    }
                    Event::MissionStarted { .. } => {
                        t.missions_started += 1;
                        self.mission_at = Some(now);
                    }
                    Event::MissionEnded { outcome, .. } => {
                        t.missions_ended.push(*outcome);
                        self.mission_at = Some(now);
                    }
                    Event::HazardAsked(h) => {
                        t.fire_asks += 1;
                        t.ask_from(look.me, h.pos);
                    }
                    _ => {}
                }
            }
            // The bot is down: press the key to revive it (the prompt shows
            // only near it; it follows this player, so it is near).
            if t.name == "down" && look.them.is_some_and(|s| s.has(flags::DOWNED)) && self.last_press.is_none_or(|p| now.duration_since(p) >= PRESS_EVERY) {
                self.last_press = Some(now);
                want.push(Want::Press);
            }
        }
        if self.last_step_at.is_some_and(|t| now.duration_since(t) >= AFTER_LAST) {
            self.finish(m, None, want);
        } else if !look.connected {
            let at = self.steps.last().map_or("before the tour began".to_owned(), |t| format!("during \"{}\"", t.name));
            self.finish(m, Some(&format!("the bot left {at}")), want);
        }
    }

    /// Judges, writes it all down, and leaves the session.
    fn finish(&mut self, m: &Mod, broke: Option<&str>, want: &mut Vec<Want>) {
        let mut checks = Vec::new();
        if let Some(why) = broke {
            checks.push(check("run", Verdict::Fail, why));
        }
        if !self.steps.is_empty() || broke.is_none() {
            checks.extend(judge(&self.steps, self.plan.join.is_some()));
        }
        let worst = checks.iter().map(|c| c.verdict).max().unwrap_or(Verdict::Fail);
        let result = if worst == Verdict::Fail { "FAIL" } else { "PASS" };
        let count = |v: Verdict| checks.iter().filter(|c| c.verdict == v).count();
        let summary = format!(
            "AUTOTEST RESULT: {result} ({} passed, {} warned, {} skipped, {} failed, in {:.0} s)",
            count(Verdict::Pass),
            count(Verdict::Warn),
            count(Verdict::Skip),
            count(Verdict::Fail),
            self.started.elapsed().as_secs_f32()
        );
        let mut text = format!("result {result}\n");
        for c in &checks {
            dlog!(Info, "autotest", "CHECK {} {}: {}", c.verdict.word(), c.name, c.detail);
            text.push_str(&format!("check {} {}: {}\n", c.verdict.word(), c.name, c.detail));
        }
        dlog!(Info, "autotest", "{summary}");
        text.push_str(&format!("log {}\n", debug::path().map_or_else(String::new, |p| p.display().to_string())));
        debug::flush();
        if let Err(e) = std::fs::write(&self.result_path, text) {
            dlog!(Warn, "autotest", "can't write {}: {e}", self.result_path.display());
        }
        m.notify(&format!("co-op: unattended test {result}"), 10_000);
        want.push(Want::Leave);
        self.phase = Phase::Done;
    }
}

/// How long before its step's mark a mission event or a signal may come.
const MARK_LATE: Duration = Duration::from_millis(500);

/// Moves the mission event that came just before `next`'s mark to it, if it
/// is the kind that step is about and not what `last` was waiting for.
fn take_early(last: &mut Tally, next: &mut Tally) {
    let start = |n: &str| matches!(n, "mission start" | "mission again");
    let end = |n: &str| matches!(n, "mission passed" | "mission failed");
    if start(&next.name) && !start(&last.name) && last.missions_started > 0 {
        last.missions_started -= 1;
        next.missions_started += 1;
    }
    if end(&next.name) && !end(&last.name) {
        next.missions_ended.extend(last.missions_ended.pop());
    }
}

/// The same for a signal: `last` keeps the one it was waiting for.
fn signal_early(last: &mut Tally, next: &mut Tally) {
    let signal = |n: &str| matches!(n, "quick line" | "ping");
    if signal(&next.name) && last.signals > u32::from(signal(&last.name)) {
        last.signals -= 1;
        next.signals += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tally(name: &str) -> Tally {
        Tally { name: name.into(), frames: 100, fresh: 100, stand_in: 100, ..Tally::default() }
    }

    fn all_good() -> Vec<Tally> {
        EXPECTED
            .iter()
            .map(|n| {
                let mut t = tally(n);
                match *n {
                    "walking" | "running" => t.dist = vec![1.0; 10],
                    "jumping" => {
                        t.flags = flags::JUMPING;
                        t.counts_end.jumps = 1;
                    }
                    "aiming" => {
                        t.flags = flags::AIMING;
                        t.counts_end.aims = 1;
                    }
                    "shooting" => t.counts_end.shots = 5,
                    "hurt" => t.health_min = Some(90),
                    "wanted" => {
                        t.wanted_max = 2;
                        t.my_wanted_max = 2;
                    }
                    "wanted gone" => t.my_wanted_max = 2,
                    "waypoint" => t.waypoint = true,
                    "down" => t.flags = flags::DOWNED,
                    "quick line" | "ping" => t.signals = 1,
                    "gift" => t.gifts = 1,
                    "bring" => t.asks = 1,
                    "fast car" => {
                        t.their_car = 100;
                        t.car_dist = vec![2.0; 10];
                    }
                    "swimming" => t.flags = flags::SWIMMING,
                    "diving" => t.flags = flags::DIVING,
                    "melee" => t.flags = flags::MELEE,
                    "mission" => t.activities = 1 << activity::MISSION,
                    "free roam" => t.activities = 1 << activity::FREE,
                    "boom ask" => {
                        t.boom_asks = 1;
                        t.ask_near = Some(15.0);
                    }
                    "fire ask" => {
                        t.fire_asks = 1;
                        t.ask_near = Some(11.0);
                    }
                    _ => {}
                }
                t
            })
            .collect()
    }

    fn verdict_of(checks: &[Check], name: &str) -> Verdict {
        checks.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no check {name}: {checks:?}")).verdict
    }

    #[test]
    fn a_good_tour_passes() {
        let checks = judge(&all_good(), false);
        let bad: Vec<_> = checks.iter().filter(|c| c.verdict >= Verdict::Warn).collect();
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(verdict_of(&checks, "riding"), Verdict::Skip);
    }

    #[test]
    fn a_missing_step_fails() {
        let steps: Vec<Tally> = all_good().into_iter().filter(|t| t.name != "gift").collect();
        assert_eq!(verdict_of(&judge(&steps, false), "gift"), Verdict::Fail);
    }

    #[test]
    fn a_stand_in_made_again_in_silence_fails() {
        let mut steps = all_good();
        let t = steps.iter_mut().find(|t| t.name == "loading screen").unwrap();
        t.counts_end.ped_spawns = 1;
        assert_eq!(verdict_of(&judge(&steps, false), "loading screen"), Verdict::Fail);
    }

    #[test]
    fn a_car_copy_let_go_in_silence_is_fine() {
        let mut steps = all_good();
        steps.iter_mut().find(|t| t.name == "loading screen").unwrap().counts_end.deletes = 1;
        assert_eq!(verdict_of(&judge(&steps, false), "loading screen"), Verdict::Pass);
    }

    #[test]
    fn a_jumping_car_copy_fails_and_no_car_skips() {
        let mut steps = all_good();
        steps.iter_mut().find(|t| t.name == "fast car").unwrap().counts_end.car_snaps = 40;
        assert_eq!(verdict_of(&judge(&steps, false), "fast car"), Verdict::Fail);
        let mut steps = all_good();
        let t = steps.iter_mut().find(|t| t.name == "fast car").unwrap();
        t.their_car = 0;
        t.car_dist.clear();
        assert_eq!(verdict_of(&judge(&steps, false), "fast car"), Verdict::Skip);
    }

    #[test]
    fn a_lagging_stand_in_warns_then_fails() {
        let mut steps = all_good();
        steps[0].dist = vec![4.0; 10];
        assert_eq!(verdict_of(&judge(&steps, false), "walking"), Verdict::Warn);
        steps[0].dist = vec![9.0; 10];
        assert_eq!(verdict_of(&judge(&steps, false), "walking"), Verdict::Fail);
    }

    #[test]
    fn a_stale_link_fails() {
        let mut steps = all_good();
        for t in &mut steps {
            t.fresh = 50;
        }
        assert_eq!(verdict_of(&judge(&steps, false), "link"), Verdict::Fail);
    }

    #[test]
    fn marks_name_their_step() {
        assert_eq!(step_of_mark("tour 3/23: jumping"), Some("jumping"));
        assert_eq!(step_of_mark("tour 12/23: quick line"), Some("quick line"));
        assert_eq!(step_of_mark("car vanished"), None);
        assert_eq!(step_of_mark("tour x/23: jumping"), None);
    }

    #[test]
    fn the_plan_reads_its_file() {
        let p = parse_plan("world_minutes 5\nnonsense\nminutes 0\njoin_minutes 2");
        assert_eq!(p.world_wait, Duration::from_secs(300));
        assert_eq!(p.join_wait, Duration::from_secs(120));
        assert_eq!(p.total, Plan::default().total, "0 is not a length");
        assert_eq!(parse_plan(""), Plan::default());
        assert_eq!(p.join, None, "this game hosts unless told");
        assert_eq!(parse_plan("join 127.0.0.1:30141").join.as_deref(), Some("127.0.0.1:30141"));
        let p = parse_plan("run objects booms on\nrun\nrun objects fires on");
        assert_eq!(p.runs, vec![vec!["objects", "booms", "on"], vec!["objects", "fires", "on"]], "an empty run is no command");
    }

    #[test]
    fn the_bots_tour_is_what_the_test_expects() {
        // The bot's tour lives in crates/bc_coop_bot; this list must follow it
        // (bc_coop_bot's own test checks the other side).
        assert_eq!(EXPECTED.last(), Some(&LAST_STEP));
        assert_eq!(EXPECTED.len(), 25);
    }

    #[test]
    fn the_guests_asks_are_judged_on_arrival_and_later_on_what_was_made() {
        let at = |name: &str, steps: &[Tally]| verdict_of(&judge(steps, false), name);
        let mut steps = all_good();
        assert_eq!(at("boom ask", &steps), Verdict::Pass);
        let t = steps.iter_mut().find(|t| t.name == "boom ask").unwrap();
        t.boom_asks = 0;
        assert_eq!(at("boom ask", &steps), Verdict::Fail, "never arrived");
        let mut steps = all_good();
        steps.iter_mut().find(|t| t.name == "fire ask").unwrap().fire_asks = 3;
        assert_eq!(at("fire ask", &steps), Verdict::Warn, "taken three times");
        let mut steps = all_good();
        steps.iter_mut().find(|t| t.name == "fire ask").unwrap().ask_near = Some(2.0);
        assert_eq!(at("fire ask", &steps), Verdict::Warn, "too near this player");
        // Once a feature counts what it made, nothing made fails.
        let mut steps = all_good();
        steps.iter_mut().find(|t| t.name == "boom ask").unwrap().booms_made = Some(0);
        assert_eq!(at("boom ask", &steps), Verdict::Fail);
        steps.iter_mut().find(|t| t.name == "boom ask").unwrap().booms_made = Some(1);
        assert_eq!(at("boom ask", &steps), Verdict::Pass);
        // An ask in another step is not this step's.
        let mut steps = all_good();
        steps.iter_mut().find(|t| t.name == "fire ask").unwrap().fire_asks = 0;
        steps.iter_mut().find(|t| t.name == "boom ask").unwrap().fire_asks = 1;
        assert_eq!(at("fire ask", &steps), Verdict::Fail);
    }

    #[test]
    fn what_was_made_is_counted_from_the_steps_first_frame() {
        let counts = Counts::default();
        let look = |booms_made, fires_made| Look {
            me: None,
            protagonist: true,
            connected: true,
            them: None,
            them_age: None,
            stand_in: None,
            stand_in_pos: None,
            their_car: None,
            their_car_pos: None,
            counts: &counts,
            booms_made,
            fires_made,
            world: None,
        };
        let mut t = tally("boom ask");
        t.sample(&look(4, 7));
        assert_eq!((t.booms_made, t.fires_made), (Some(0), Some(0)), "made before the step");
        t.sample(&look(5, 7));
        assert_eq!((t.booms_made, t.fires_made), (Some(1), Some(0)));
    }

    /// A guest's tour where every step showed what it should.
    fn good_guest() -> Vec<Tally> {
        GUEST_EXPECTED
            .iter()
            .map(|n| {
                let mut t = Tally { world_start: Some(World::default()), ..tally(n) };
                match *n {
                    "crowd" => (t.world_most.peds, t.world_most.cars) = (12, 6),
                    "crowd dead" => t.world_end.deaths = 1,
                    "crowd police" => t.world_most.sirens = 1,
                    "mission start" | "mission again" => (t.missions_started, t.world_most.blips) = (1, 3),
                    "mission passed" => t.missions_ended = vec![Outcome::Passed],
                    "mission failed" => t.missions_ended = vec![Outcome::Failed],
                    "explosion" => t.world_end.booms_shown = 1,
                    "pickup" => t.world_end.props_not_found = 1,
                    "crowd shooting" => t.world_end.faced = 3,
                    "car detail" => t.world_end.car_changes = 1,
                    "cowering" => t.world_end.tasks = 1,
                    "fire" => (t.world_most.fires, t.world_end.fires_burning) = (1, 1),
                    "door" => t.world_end.doors_heard = 4,
                    "weather" => {
                        t.world_start = Some(World { rain: Some(0.0), wind: Some(8.7), ..World::default() });
                        (t.world_most.rain, t.world_most.wind) = (Some(0.31), Some(9.2));
                    }
                    "crowd off" => t.world_end.rain = Some(0.0),
                    "street" => (t.world_most.peds, t.world_most.cars, t.secs) = (9, 14, 40.0),
                    _ => {}
                }
                t
            })
            .collect()
    }

    #[test]
    fn a_good_guest_tour_passes_and_an_empty_one_fails_every_step() {
        let checks = judge(&good_guest(), true);
        assert!(checks.iter().all(|c| c.verdict == Verdict::Pass), "{checks:?}");
        // Nothing done in the world: no step may pass on arrival alone.
        let bare: Vec<Tally> = GUEST_EXPECTED.iter().map(|n| Tally { world_start: Some(World::default()), ..tally(n) }).collect();
        let checks = judge(&bare, true);
        for name in GUEST_EXPECTED.iter().filter(|n| !matches!(**n, "crowd off" | "street" | "done")) {
            assert_eq!(verdict_of(&checks, name), Verdict::Fail, "{name}");
        }
        let missing: Vec<Tally> = good_guest().into_iter().filter(|t| t.name != "fire").collect();
        assert_eq!(verdict_of(&judge(&missing, true), "fire"), Verdict::Fail);
    }

    #[test]
    fn a_mission_event_just_before_its_mark_is_its_steps() {
        let (mut police, mut start) = (tally("crowd police"), tally("mission start"));
        police.missions_started = 1;
        take_early(&mut police, &mut start);
        assert_eq!((police.missions_started, start.missions_started), (0, 1));
        // A start is no sign of the end.
        let mut passed = tally("mission passed");
        take_early(&mut start, &mut passed);
        assert_eq!((start.missions_started, passed.missions_started, passed.missions_ended.len()), (1, 0, 0));
        start.missions_ended.push(Outcome::Passed);
        take_early(&mut start, &mut passed);
        assert_eq!((start.missions_ended.len(), passed.missions_ended.len()), (0, 1));
    }

    #[test]
    fn a_signal_just_before_its_mark_is_its_steps() {
        let (mut line, mut ping) = (tally("quick line"), tally("ping"));
        line.signals = 1;
        signal_early(&mut line, &mut ping);
        assert_eq!((line.signals, ping.signals), (1, 0), "the line's own");
        line.signals = 2;
        signal_early(&mut line, &mut ping);
        assert_eq!((line.signals, ping.signals), (1, 1));
        let mut gift = tally("gift");
        signal_early(&mut ping, &mut gift);
        assert_eq!((ping.signals, gift.signals), (1, 0));
    }

    #[test]
    fn the_guests_half_done_steps_are_told_apart() {
        let with = |name: &str, change: &dyn Fn(&mut Tally)| {
            let mut steps = good_guest();
            change(steps.iter_mut().find(|t| t.name == name).unwrap());
            verdict_of(&judge(&steps, true), name)
        };
        assert_eq!(with("crowd", &|t| t.world_most.cars = 0), Verdict::Warn, "people, no cars");
        assert_eq!(with("fire", &|t| t.world_end.fires_burning = 0), Verdict::Fail, "started, not burning");
        assert_eq!(with("explosion", &|t| t.world_end.booms_shown = 2), Verdict::Warn, "twice");
        assert_eq!(with("mission passed", &|t| t.world_end.blips = 1), Verdict::Fail, "a blip stayed");
        assert_eq!(with("mission passed", &|t| t.missions_ended = vec![Outcome::Failed]), Verdict::Fail);
        assert_eq!(with("weather", &|t| t.world_most.wind = Some(1.0)), Verdict::Warn, "rain only");
        assert_eq!(with("weather", &|t| t.world_most.wind = Some(8.7)), Verdict::Warn, "near the host's wind before the step");
        assert_eq!(with("weather", &|t| t.world_start = Some(World { rain: Some(0.31), wind: Some(9.2), ..World::default() })), Verdict::Fail, "so before the step");
        assert_eq!(with("street", &|t| t.world_most = World::default()), Verdict::Skip);
        assert_eq!(with("street", &|t| t.world_end.snaps = 1000), Verdict::Fail, "jumping about");
        assert_eq!(with("crowd off", &|t| t.world_end.peds = 1), Verdict::Fail, "a copy stayed");
        assert_eq!(with("crowd off", &|t| t.world_end.rain = Some(0.8)), Verdict::Warn, "still raining");
        // A counter that was up before the step is not this step's.
        assert_eq!(with("crowd dead", &|t| t.world_start = Some(World { deaths: 1, ..World::default() })), Verdict::Fail);
    }

    #[test]
    fn an_ask_is_measured_from_this_player() {
        let mut t = tally("boom ask");
        let me = PlayerState { pos: [0.0, 0.0, 0.0], ..PlayerState::default() };
        t.ask_from(Some(&me), [3.0, 4.0, 9.0]);
        t.ask_from(Some(&me), [30.0, 40.0, 0.0]);
        t.ask_from(None, [0.0, 0.0, 0.0]);
        assert_eq!(t.ask_near, Some(5.0));
    }
}
