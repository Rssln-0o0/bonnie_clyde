//! bc_coop_bot: a fake second player, for testing bc_coop alone.
//!
//! It speaks the mod's own link (coop-net), so to the game it is just
//! another player: it joins a game that hosts (or hosts, for a game to
//! join), plays the other protagonist and moves around the real player,
//! from the positions the game sends it. Typed commands make trouble on
//! purpose (lag, lost updates, a frozen PC, a cutscene, death) and the bot
//! keeps a log in the mod's format, so `tools/merge_logs.py` merges it
//! with the game's.
//!
//!     bc_coop_bot join [ADDRESS]   the game hosts (default 127.0.0.1:30140)
//!     bc_coop_bot host [PORT]      the game joins this PC
//!
//! It runs no game code, so it tests the link and the game's side of it,
//! not a second copy of the game.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, Write};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

mod crowd;
mod heard;

use crowd::{Crowd, Who};

use coop_net::{Ask, Boom, DEFAULT_PORT, Hazard, LOG_CHUNK, MAX_LOG, Drive, Event, Gift, LINES, Me, MissionBlip, Outcome, PROTOCOL, PlayerState, Role, Rules, Session, Signal, Status, Test, Timing, Vehicle, WorldState, activity, clean_code, clean_name, clean_note, flags, wall_ms};

/// Story protagonist model hashes, as the mod has them (`world.rs`).
const JASON: u64 = 0xfbf1_dae4_1545_b75d;
const LUCIA: u64 = 0x6b13_b6b4_3f95_9856;
/// A street walker's model, seen in the game (2026-12-18, near the
/// beach at -1267, 813): the crowd's default ped.
const STREET_PED: u64 = 0xc938_b3b0_2e22_482c;

/// How often the bot reads the link: often, so its round trips are not
/// longer than the game's.
const TICK: Duration = Duration::from_millis(10);
/// How often it sends its state: 20 a second, as the game does.
const SEND_EVERY: Duration = Duration::from_millis(50);
/// How often the clock offset goes in the log (merge_logs.py needs it).
const OFFSET_EVERY: Duration = Duration::from_secs(5);
/// How often a status line is printed.
const STATUS_EVERY: Duration = Duration::from_secs(15);
/// Farther than this from where it should be, the bot jumps there.
const CATCH_UP: f32 = 60.0;
/// How long `teleport` keeps the bot away.
const AWAY: Duration = Duration::from_secs(5);
/// The bot's health, as the game's players have it.
const MAX_HEALTH: i32 = 200;
/// How long a `jump` lasts.
const JUMP_FOR: Duration = Duration::from_millis(700);
/// A pistol, for `weapon` without a hash.
const PISTOL: u32 = 0x362c_337e;
/// The bot's most armour.
const MAX_ARMOUR: i32 = 100;
/// Ammo in a `give ammo` or `give weapon` without a number.
const GIFT_AMMO: i32 = 60;
/// How long the bot "thinks" before agreeing to come to the player.
const BRING_AFTER: Duration = Duration::from_secs(2);
/// How far ahead of the bot `ping` marks a spot.
const PING_AHEAD: f32 = 10.0;
/// `sendlog`: parts sent per round, and how often a round goes.
const LOG_PARTS_PER_ROUND: usize = 20;
const LOG_ROUND_EVERY: Duration = Duration::from_millis(50);
/// A log from the game that stopped coming for this long is taken as it is.
const LOG_QUIET: Duration = Duration::from_secs(5);
/// How often the crowd's sending goes in the log.
const CROWD_LOG_EVERY: Duration = Duration::from_secs(1);
/// How often a running `mission` sends its blips, as the mod's host does.
const MISSION_BLIPS_EVERY: Duration = Duration::from_secs(1);
/// The name `mission` gives a mission without one.
const MISSION_NAME: &str = "The Bot Job";
/// `cause boom` / `cause fire`: how far beyond the bot, away from the
/// player, the bot's own explosion and fire are.
const CAUSE_BOOM_AWAY: f32 = 12.0;
const CAUSE_FIRE_AWAY: f32 = 8.0;
/// `cause ...` goes this long after the command, so in the tour it lands
/// after the step's mark (the game counts it in the right step).
const CAUSE_AFTER: Duration = Duration::from_secs(1);

/// One step of the `tour`: the commands it runs, how long it lasts, and
/// what the player should see.
struct Step {
    name: &'static str,
    cmds: &'static [&'static str],
    secs: u64,
    see: &'static str,
}

/// Every co-op feature in turn, for a player testing alone: they watch,
/// and press the mark key when something looks wrong.
const TOUR: &[Step] = &[
    Step { name: "walking", cmds: &["calm", "dead off", "down off", "health 200", "aim off", "wanted 0", "waypoint off", "follow"], secs: 12, see: "it walks up behind you. Walk, then run: it keeps up at your pace" },
    Step { name: "running", cmds: &["circle"], secs: 12, see: "it runs circles round you" },
    Step { name: "jumping", cmds: &["still", "jump"], secs: 6, see: "it jumps once" },
    Step { name: "aiming", cmds: &["aim on"], secs: 10, see: "it raises a pistol, aimed ahead of it" },
    Step { name: "shooting", cmds: &["shoot 5"], secs: 8, see: "five shots: flash, tracers, sound. Nobody is hurt" },
    Step { name: "hurt", cmds: &["aim off", "health 90"], secs: 8, see: "the health bar in the corner panel drops below half" },
    Step { name: "wanted", cmds: &["health 200", "wanted 2"], secs: 15, see: "two stars on it; you get police stars within a few seconds (shared wanted on)" },
    Step { name: "wanted gone", cmds: &["wanted 0"], secs: 12, see: "its stars go, and yours with them" },
    Step { name: "waypoint", cmds: &["waypoint"], secs: 10, see: "a waypoint blip 60 m north of you, with its name" },
    Step { name: "down", cmds: &["waypoint off", "down on"], secs: 30, see: "it kneels, DOWN over its head; walk up and press H to revive it" },
    Step { name: "riding", cmds: &["down off", "ride"], secs: 30, see: "get in a car and drive: it sits beside you in it" },
    Step { name: "quick line", cmds: &["follow", "say 4"], secs: 8, see: "its quick line \"On my way\" on your screen" },
    Step { name: "ping", cmds: &["ping"], secs: 10, see: "a marker on a spot 10 m ahead of it" },
    Step { name: "gift", cmds: &["give health 50"], secs: 8, see: "it gives you 50 health (shown even when you are full)" },
    Step { name: "bring", cmds: &["still", "bring"], secs: 20, see: "it asks you to come to it: walk off a little, then say yes: you are moved to where it stands" },
    Step { name: "fast car", cmds: &["fast on"], secs: 30, see: "it drives a car at 35 m/s in a wide circle round where you stood: the copy glides along, no jumps (needs a car model: get in a car once first)" },
    Step { name: "loading screen", cmds: &["fast off", "follow", "quiet 25"], secs: 32, see: "it goes silent for 25 s as on a loading screen: it stands frozen where it was and is NOT deleted and made again; then it carries on" },
    Step { name: "swimming", cmds: &["still", "swim on"], secs: 10, see: "it says it swims: where there is water, the stand-in stays with it (on land, the game's log says \"they swim\")" },
    Step { name: "diving", cmds: &["swim dive"], secs: 10, see: "it dives: the stand-in is held with it, and the log says \"they dive\"" },
    Step { name: "melee", cmds: &["swim off", "melee on"], secs: 8, see: "it fights hand to hand: the game's log says so (the stand-in does not swing yet)" },
    Step { name: "mission", cmds: &["melee off", "follow", "activity mission"], secs: 8, see: "its label says it is in a mission" },
    Step { name: "free roam", cmds: &["activity free"], secs: 6, see: "its label is back to free roaming" },
    Step { name: "done", cmds: &["follow"], secs: 1, see: "back to following. Send both logs" },
];

/// The host's street on the guest, when the bot hosts: run before the
/// tour's last step.
const CROWD_TOUR: &[Step] = &[
    Step { name: "crowd", cmds: &["crowd 12"], secs: 30, see: "12 people and cars (6 cars with drivers, 6 walking) appear 30-80 m round you, and none of your own street: your own peds and traffic go" },
    Step { name: "crowd dead", cmds: &["crowd kill"], secs: 10, see: "one of the walking people drops dead" },
    Step { name: "crowd police", cmds: &["crowd cops"], secs: 12, see: "one of the cars becomes a police car, siren on" },
    Step { name: "mission start", cmds: &["mission The Bot Job"], secs: 15, see: "a notice that the host started a mission (The Bot Job), and blips on one car and two of the walking people" },
    Step { name: "mission passed", cmds: &["mission pass"], secs: 8, see: "a \"Mission passed\" notice, and those blips go" },
    Step { name: "mission again", cmds: &["mission Second Try"], secs: 10, see: "a notice for Second Try, and the blips come back" },
    Step { name: "mission failed", cmds: &["mission fail"], secs: 8, see: "a \"Mission failed\" notice, and the blips go" },
    Step { name: "explosion", cmds: &["crowd boom"], secs: 8, see: "an explosion 15 m north of you, seen and heard, hurting nobody (objects booms on)" },
    Step { name: "pickup", cmds: &["crowd pickup"], secs: 20, see: "with objects on (mod coop objects on): the game's log looks for its own pickup 3 m east of you; walk over it and the bot prints COLLECTED" },
    Step { name: "crowd shooting", cmds: &["crowd 12", "crowd shoot"], secs: 10, see: "one walking person draws a pistol and shoots at you (aim and target sent: the copy's shots come your way)" },
    Step { name: "car detail", cmds: &["crowd lights"], secs: 12, see: "one car drives with its lights on full beam and the left indicator blinking, the driver's door and boot open, a burst tyre and a smashed window; its horn sounds one second in four" },
    Step { name: "cowering", cmds: &["crowd cower"], secs: 8, see: "one person near you stops and cowers" },
    Step { name: "fire", cmds: &["crowd fire"], secs: 12, see: "a small fire 10 m south of you, from the host's hazards (fires sync on)" },
    Step { name: "door", cmds: &["crowd door"], secs: 10, see: "the game's log looks for its own door 4 m south-west of you and opens it (a made-up model: none is found unless you give crowd door HEX)" },
    Step { name: "weather", cmds: &["weather rain", "rain 0.8", "wind 12"], secs: 30, see: "heavy rain and a 12 m/s wind blowing west, from the host's world" },
    Step { name: "crowd off", cmds: &["crowd off", "rain 0", "wind 0", "weather 939fde02"], secs: 15, see: "the copies go, the fire goes out, the door shuts, the rain stops, and your own street comes back" },
    Step { name: "street", cmds: &["crowd replay"], secs: 45, see: "the street an earlier run recorded from a real host (nothing without one)" },
];

/// The guest's own world changes, when the bot joins: the host's game makes
/// them for real. Run before the tour's last step.
const GUEST_TOUR: &[Step] = &[
    Step { name: "boom ask", cmds: &["follow", "cause boom"], secs: 8, see: "the bot sets off an explosion 12 m beyond it, away from you; your game makes it for real (objects booms on)" },
    Step { name: "fire ask", cmds: &["cause fire"], secs: 10, see: "the bot starts a small fire 8 m beyond it, away from you; your game starts it for real (fires sync on)" },
];

/// The tour's steps: with the crowd ones when the bot hosts, the guest's
/// asks when it joins.
///
/// Unattended (`--auto`) a hosting bot runs only the crowd ones: the rest is
/// the same as when it joins, and has its own run.
fn tour_steps(hosting: bool, auto: bool) -> Vec<&'static Step> {
    let (last, rest) = TOUR.split_last().expect("the tour has steps");
    let mut steps: Vec<&Step> = if hosting && auto { Vec::new() } else { rest.iter().collect() };
    steps.extend(if hosting { CROWD_TOUR } else { GUEST_TOUR });
    steps.push(last);
    steps
}

fn model_of(role: Role) -> u64 {
    match role {
        Role::Jason => JASON,
        Role::Lucia => LUCIA,
    }
}

// ---------------------------------------------------------------- movement

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// A few metres behind the player.
    Follow,
    /// Walking circles around the player.
    Circle,
    /// Driving circles in a car (one the player was seen in, or `--car`).
    Drive,
    /// A copy of the player, beside them: walks, drives, gets in and out.
    Mirror,
    /// In the passenger seat of the car the player drives; following on
    /// foot.
    Ride,
    /// Standing where it was.
    Still,
}

impl Mode {
    fn parse(text: &str) -> Option<Mode> {
        Some(match text.trim().to_ascii_lowercase().as_str() {
            "follow" => Mode::Follow,
            "circle" => Mode::Circle,
            "drive" => Mode::Drive,
            "mirror" => Mode::Mirror,
            "ride" => Mode::Ride,
            "still" | "stand" => Mode::Still,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Mode::Follow => "follow",
            Mode::Circle => "circle",
            Mode::Drive => "drive",
            Mode::Mirror => "mirror",
            Mode::Ride => "ride",
            Mode::Still => "still",
        }
    }
}

/// The gait flag for a speed on foot, as the game would set it.
fn gait_flag(speed: f32) -> u16 {
    if speed < 0.35 {
        0
    } else if speed < 2.2 {
        flags::WALKING
    } else if speed < 5.2 {
        flags::RUNNING
    } else {
        flags::SPRINTING
    }
}

/// The unit vector a heading faces (the game's: degrees, 0 north, counter-
/// clockwise, so 90 is west).
fn forward(heading: f32) -> (f32, f32) {
    let r = heading.to_radians();
    (-r.sin(), r.cos())
}

/// The heading of a movement on the ground.
fn heading_of(vx: f32, vy: f32) -> f32 {
    (-vx).atan2(vy).to_degrees().rem_euclid(360.0)
}

/// Distance on the ground.
fn dist2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The spot `metres` beyond `bot`, on the side away from `player` (north of
/// the bot when they stand on one spot), at the bot's height.
fn away_from(bot: [f32; 3], player: [f32; 3], metres: f32) -> [f32; 3] {
    let (dx, dy) = (bot[0] - player[0], bot[1] - player[1]);
    let d = dx.hypot(dy);
    let (ux, uy) = if d > 0.1 { (dx / d, dy / d) } else { (0.0, 1.0) };
    [bot[0] + ux * metres, bot[1] + uy * metres, bot[2]]
}

// ---------------------------------------------------------------- commands

#[derive(Clone, Debug, PartialEq)]
enum Cmd {
    Help,
    Status,
    Mode(Mode),
    Lag(u32),
    Jitter(u32),
    Loss(u32),
    Calm,
    Freeze(f32),
    Quiet(f32),
    /// Drive mode at road speed in a wide circle (on), or slow (off).
    Fast(bool),
    Scene(Option<bool>),
    Dead(Option<bool>),
    Role(Role),
    Model(u64),
    Car(u64),
    Mark(String),
    Teleport,
    Insane,
    Time(u8, u8),
    Aim(Option<bool>),
    Shoot(u8),
    Suppressor(Option<bool>),
    Roam(Option<bool>),
    Reload,
    Weapon(u32),
    Jump,
    Wanted(u8),
    /// `None`: no waypoint; `Some(None)`: 60 m north of the player.
    Waypoint(Option<Option<[f32; 2]>>),
    Down(Option<bool>),
    Health(i32),
    Hurt(i32),
    Revive,
    Money(i32),
    Rule(String, bool),
    Tour(bool),
    /// Ask the player to come to the bot.
    Bring,
    /// Mark a spot ahead of the bot on the player's map.
    Ping,
    /// Send one of [`LINES`].
    Say(u8),
    Give(GiveWhat),
    /// Ask to drive the player's car.
    Wheel,
    /// An [`activity`] value to send.
    Activity(u8),
    Armour(i32),
    Crowd(CrowdCmd),
    /// When joining: the bot's own explosion or fire, for the host to make.
    Cause(CauseCmd),
    /// When hosting: the rain sent (0 to 1), or none.
    Rain(Option<f32>),
    /// The weather type sent (a 32-bit name hash).
    Weather(Option<u32>),
    /// When hosting: the wind sent (m/s, and where it blows to), or none.
    Wind(Option<(f32, Option<f32>)>),
    /// When hosting: a mission starts (with a name) or ends.
    Mission(MissionCmd),
    /// In the water: 0 no, 1 swimming, 2 diving.
    Swim(u8),
    Melee(Option<bool>),
    /// Send a file (the bot's own log without a path) to the game.
    SendLog(Option<String>),
    Rejoin,
    Quit,
}

/// `crowd ...`: the host's street, when the bot hosts.
#[derive(Clone, Copy, Debug, PartialEq)]
enum CrowdCmd {
    /// Start, with this many (or as many as before).
    On(Option<usize>),
    Off,
    /// The street an earlier run recorded from a real host ([`heard`]).
    Replay,
    Kill,
    Cops,
    Car(u64),
    Ped(u64),
    /// A pickup 3 m east of the player (of this model).
    Pickup(Option<u64>),
    /// An object the host moved, 6 m west of the player.
    Prop(Option<u64>),
    /// An explosion 15 m north of the player (of this type).
    Boom(Option<i32>),
    /// A walker shoots at the player (aim and target).
    Shoot,
    /// A car with lights, indicator, horn, open doors, a burst tyre and a
    /// smashed window.
    Lights,
    /// A walker on its phone.
    Phone,
    Cower,
    /// A small fire 10 m south of the player (a [`Hazard`] round).
    Fire,
    /// A door 4 m south-west of the player, open (of this model).
    Door(Option<u64>),
}

/// `cause ...`: what the bot's own game did, when it joins.
#[derive(Clone, Copy, Debug, PartialEq)]
enum CauseCmd {
    /// An explosion (of this type) beyond the bot.
    Boom(Option<i32>),
    /// A small fire beyond the bot.
    Fire,
}

fn parse_cause(arg: &str) -> Result<CauseCmd, String> {
    let (what, rest) = arg.split_once(char::is_whitespace).map_or((arg, ""), |(w, r)| (w, r.trim()));
    Ok(match what.to_ascii_lowercase().as_str() {
        "boom" | "explosion" => CauseCmd::Boom(if rest.is_empty() { None } else { Some(rest.parse::<i32>().ok().filter(|k| (-1..=coop_net::MAX_BOOM_KIND).contains(k)).ok_or("cause boom TYPE: -1 to 255")?) }),
        "fire" if rest.is_empty() => CauseCmd::Fire,
        _ => return Err("cause boom [TYPE] or cause fire".into()),
    })
}

/// `rain N` (0 to 1) or `rain off`.
fn parse_rain(arg: &str) -> Result<Option<f32>, String> {
    if arg.eq_ignore_ascii_case("off") {
        return Ok(None);
    }
    arg.parse::<f32>().ok().filter(|r| (0.0..=1.0).contains(r)).map(Some).ok_or_else(|| "rain 0 to 1, or rain off".into())
}

/// `wind SPEED [DIR]` (m/s, degrees as headings) or `wind off`.
fn parse_wind(arg: &str) -> Result<Option<(f32, Option<f32>)>, String> {
    const HOW: &str = "wind SPEED [DIRECTION] (0 to 100 m/s, -360 to 360 degrees), or wind off";
    if arg.eq_ignore_ascii_case("off") {
        return Ok(None);
    }
    let mut it = arg.split_whitespace();
    let speed = it.next().and_then(|w| w.parse::<f32>().ok()).filter(|w| (0.0..=100.0).contains(w)).ok_or(HOW)?;
    let dir = match it.next() {
        None => None,
        Some(d) => Some(d.parse::<f32>().ok().filter(|d| (-360.0..=360.0).contains(d)).ok_or(HOW)?),
    };
    if it.next().is_some() {
        return Err(HOW.into());
    }
    Ok(Some((speed, dir)))
}

/// `mission ...`: the host's mission, when the bot hosts.
#[derive(Clone, Debug, PartialEq)]
enum MissionCmd {
    Start(String),
    End(Outcome),
}

fn parse_mission(arg: &str) -> MissionCmd {
    match arg.to_ascii_lowercase().as_str() {
        "pass" | "passed" | "win" => MissionCmd::End(Outcome::Passed),
        "fail" | "failed" | "lose" => MissionCmd::End(Outcome::Failed),
        "end" | "off" | "stop" => MissionCmd::End(Outcome::Unknown),
        "" => MissionCmd::Start(MISSION_NAME.to_owned()),
        _ => MissionCmd::Start(coop_net::clean_mission_name(arg)),
    }
}

/// A script hash for a mission name: Jenkins one-at-a-time, as the game
/// hashes its names (never 0).
fn joaat(text: &str) -> u32 {
    let mut h: u32 = 0;
    for b in text.to_ascii_lowercase().bytes() {
        h = h.wrapping_add(u32::from(b));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h = h.wrapping_add(h << 15);
    h.max(1)
}

/// joaat("RAIN"), as the game's weather types are named.
const RAIN_WEATHER: u32 = 0x54a6_9840;

/// `HEX,X,Y,Z`: a door's model and where it stands.
fn parse_door(s: &str) -> Option<(u64, [f32; 3])> {
    let (model, at) = s.split_once(',')?;
    let at: Vec<f32> = at.split(',').map(|c| c.trim().parse().ok()).collect::<Option<_>>()?;
    Some((parse_hex(model).filter(|m| *m != 0)?, at.try_into().ok()?))
}

fn parse_crowd(arg: &str) -> Result<CrowdCmd, String> {
    const HOW: &str = "crowd [N], crowd off, crowd kill, crowd cops, crowd car HEX, crowd ped HEX, crowd pickup [HEX], crowd prop [HEX], crowd boom [TYPE], crowd shoot, crowd lights, crowd phone, crowd cower, crowd fire or crowd door [HEX]";
    let (what, rest) = arg.split_once(char::is_whitespace).map_or((arg, ""), |(w, r)| (w, r.trim()));
    let hex = || parse_hex(rest).filter(|h| *h != 0).ok_or_else(|| format!("crowd {what} needs a hex model hash"));
    Ok(match what.to_ascii_lowercase().as_str() {
        "" | "on" => CrowdCmd::On(None),
        "off" | "stop" => CrowdCmd::Off,
        "replay" => CrowdCmd::Replay,
        "kill" | "dead" => CrowdCmd::Kill,
        "cops" | "cop" | "police" => CrowdCmd::Cops,
        "car" => CrowdCmd::Car(hex()?),
        "ped" => CrowdCmd::Ped(hex()?),
        "pickup" => CrowdCmd::Pickup(if rest.is_empty() { None } else { Some(hex()?) }),
        "prop" | "object" => CrowdCmd::Prop(if rest.is_empty() { None } else { Some(hex()?) }),
        "shoot" | "shooter" => CrowdCmd::Shoot,
        "lights" | "detail" => CrowdCmd::Lights,
        "phone" => CrowdCmd::Phone,
        "cower" => CrowdCmd::Cower,
        "fire" => CrowdCmd::Fire,
        "door" | "gate" => CrowdCmd::Door(if rest.is_empty() { None } else { Some(hex()?) }),
        "boom" | "explosion" => CrowdCmd::Boom(if rest.is_empty() { None } else { Some(rest.parse::<i32>().ok().filter(|k| (-1..=coop_net::MAX_BOOM_KIND).contains(k)).ok_or("crowd boom TYPE: -1 to 255")?) }),
        n => match n.parse::<usize>() {
            Ok(0) => CrowdCmd::Off,
            Ok(n) => CrowdCmd::On(Some(n.min(crowd::MAX))),
            Err(_) => return Err(HOW.into()),
        },
    })
}

/// What `give` sends. Ammo and weapons use the bot's weapon, read when sent.
#[derive(Clone, Copy, Debug, PartialEq)]
enum GiveWhat {
    Health(i32),
    Armour(i32),
    Ammo(i32),
    Weapon,
}

const HELP: &str = "\
commands:
  follow | circle | drive | mirror | ride | still   how the bot moves (ride: beside you in your car)
  aim [on|off] / shoot [N] / weapon [HEX]    raise a weapon, fire N shots, hold a weapon (pistol)
  suppressor [on|off] / reload               change shot playback or simulate a two-second reload
  roam [on|off]                               advertise Free Roam for a single-client world test
  jump                                       jump once
  wanted N                                   have N police stars (shared wanted level)
  waypoint [X Y | off]                       set a waypoint (60 m north of you without X Y)
  down [on|off] / health N                   be down (needs reviving) / have N health of 200
  hurt N                                     hit YOU for N health (friendly fire)
  revive                                     revive YOU when you are down
  money N                                    send you $N (shared money)
  rule ff|wanted|revive|money on|off         the rules, when the bot hosts
  bring                                      ask YOU to come to the bot (say yes: you are moved to it)
  ping                                       mark a spot 10 m ahead of the bot on your map
  say N                                      a quick line (0 to 7: wait, follow, help, go, on my way, got it, look, get in)
  give health|armour N / give ammo [N] / give weapon   give YOU something (ammo and weapon: the bot's weapon)
  wheel                                      ask to drive the car you are both in
  activity free|mission|cutscene|paused|loading   what the bot says it is doing
  armour N                                   have N armour of 100
  crowd [N] / crowd off                      when hosting: N (12, up to 48) fake people and cars round you, as the host's street
  crowd kill / crowd cops                    one of them drops dead / one car turns police, siren on
  crowd car HEX / crowd ped HEX              the models they use (default: your last car, a street walker)
  mission [NAME]                             when hosting: start a mission; some of the crowd become its people and cars, with blips
  mission pass|fail|end                      when hosting: the mission ends (passed, failed, or just ended)
  crowd pickup [HEX] / crowd prop [HEX]      when hosting: a pickup 3 m east of you / an object the host moved, 6 m west
  crowd boom [TYPE]                          when hosting: an explosion 15 m north of you (TYPE -1 unknown, the default)
  crowd shoot / crowd lights / crowd phone   when hosting: a walker shoots at you / a car with lights, indicator, horn, open doors / a walker on its phone
  crowd fire / crowd door [HEX]              when hosting: a small fire 10 m south of you / a door 4 m south-west of you, open
  rain N|off / wind SPEED [DIR]|off          when hosting: the rain (0 to 1) and wind (m/s, heading it blows to) sent
  cause boom [TYPE] / cause fire             when joining: the bot's own explosion / fire beyond it, away from you (your game makes it for real)
  swim on|off|dive / melee [on|off]          swim, dive, or fight hand to hand
  sendlog [PATH]                             send a file to the game (default: the bot's own log)
  tour [off]                                 every co-op feature in turn (about 3 minutes), marked in both logs
  lag MS / jitter MS / loss PCT              slow, uneven or lost position updates
  calm                                       lag, jitter and loss back to 0
  freeze SECS                                the bot's PC hangs: nothing sent or answered
  quiet SECS                                 no positions, but still answers (a loading screen)
  fast [off]                                 drive at 35 m/s in a wide circle (the car copy should glide)
  scene [on|off] / dead [on|off]             in a cutscene / dead
  role jason|lucia                           play the other one
  model HEX / car HEX                        send this model hash / drive this car (0 for none)
  teleport                                   jump 300 m away for 5 s
  insane                                     send one impossible position
  mark [NOTE]                                mark a moment in both logs
  time HH:MM                                 the clock sent to a guest (when hosting)
  status / rejoin / quit                     (quit leaves cleanly; Ctrl+C makes the game time out)";

fn parse_hex(text: &str) -> Option<u64> {
    let t = text.trim();
    let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    u64::from_str_radix(&t.replace('_', ""), 16).ok()
}

fn parse_switch(arg: &str) -> Result<Option<bool>, String> {
    match arg {
        "" => Ok(None),
        "on" | "yes" | "1" => Ok(Some(true)),
        "off" | "no" | "0" => Ok(Some(false)),
        _ => Err(format!("\"{arg}\": on or off")),
    }
}

fn parse_time(text: &str) -> Option<(u8, u8)> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m) = (h.parse::<u8>().ok()?, m.parse::<u8>().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// `health N`, `armour N`, `ammo [N]` or `weapon`, after `give`.
fn parse_give(arg: &str) -> Result<GiveWhat, String> {
    const HOW: &str = "give health N, give armour N, give ammo [N] or give weapon";
    let (what, n) = arg.split_once(char::is_whitespace).map_or((arg, ""), |(w, n)| (w, n.trim()));
    let amount = |default: Option<i32>| match (n, default) {
        ("", Some(d)) => Ok(d),
        _ => n.parse::<i32>().ok().filter(|a| (1..=coop_net::MAX_GIFT).contains(a)).ok_or_else(|| format!("{HOW} (N from 1 to {})", coop_net::MAX_GIFT)),
    };
    Ok(match what.to_ascii_lowercase().as_str() {
        "health" | "hp" => GiveWhat::Health(amount(None)?),
        "armour" | "armor" => GiveWhat::Armour(amount(None)?),
        "ammo" => GiveWhat::Ammo(amount(Some(GIFT_AMMO))?),
        "weapon" | "gun" if n.is_empty() => GiveWhat::Weapon,
        _ => return Err(HOW.into()),
    })
}

/// An [`activity`] value by name.
fn parse_activity(arg: &str) -> Option<u8> {
    Some(match arg.to_ascii_lowercase().as_str() {
        "free" | "roam" => activity::FREE,
        "mission" => activity::MISSION,
        "cutscene" | "scene" => activity::CUTSCENE,
        "paused" | "pause" => activity::PAUSED,
        "loading" => activity::LOADING,
        _ => return None,
    })
}

/// The compass point a movement on the ground heads for ("north", "south-
/// west", ...), in the game's axes (x east, y north).
fn compass(dx: f32, dy: f32) -> &'static str {
    const POINTS: [&str; 8] = ["east", "north-east", "north", "north-west", "west", "south-west", "south", "south-east"];
    let deg = dy.atan2(dx).to_degrees().rem_euclid(360.0);
    POINTS[((deg + 22.5) / 45.0) as usize % 8]
}

fn parse_cmd(line: &str) -> Result<Cmd, String> {
    let line = line.trim();
    let (word, arg) = line.split_once(char::is_whitespace).map_or((line, ""), |(w, a)| (w, a.trim()));
    let word = word.to_ascii_lowercase();
    let num = |what: &str| arg.parse::<u32>().map_err(|_| format!("{word} needs {what}"));
    let secs = || arg.parse::<f32>().ok().filter(|s| s.is_finite() && *s > 0.0 && *s <= 3600.0).ok_or_else(|| format!("{word} needs seconds, up to 3600"));
    if let Some(mode) = Mode::parse(&word) {
        return Ok(Cmd::Mode(mode));
    }
    Ok(match word.as_str() {
        "help" | "?" => Cmd::Help,
        "status" | "s" => Cmd::Status,
        "lag" => Cmd::Lag(num("milliseconds")?.min(10_000)),
        "jitter" => Cmd::Jitter(num("milliseconds")?.min(10_000)),
        "loss" => Cmd::Loss(num("a percentage")?.min(100)),
        "calm" => Cmd::Calm,
        "freeze" => Cmd::Freeze(secs()?),
        "quiet" => Cmd::Quiet(secs()?),
        "fast" => Cmd::Fast(!arg.eq_ignore_ascii_case("off")),
        "scene" => Cmd::Scene(parse_switch(arg)?),
        "dead" => Cmd::Dead(parse_switch(arg)?),
        "role" => Cmd::Role(Role::parse(arg).ok_or("role jason or role lucia")?),
        "model" => Cmd::Model(parse_hex(arg).ok_or("model needs a hex hash")?),
        "car" => Cmd::Car(parse_hex(arg).ok_or("car needs a hex hash")?),
        "mark" => Cmd::Mark(arg.to_owned()),
        "teleport" | "tp" => Cmd::Teleport,
        "insane" => Cmd::Insane,
        "time" => {
            let (h, m) = parse_time(arg).ok_or("time HH:MM")?;
            Cmd::Time(h, m)
        }
        "aim" => Cmd::Aim(parse_switch(arg)?),
        "suppressor" => Cmd::Suppressor(parse_switch(arg)?),
        "roam" => Cmd::Roam(parse_switch(arg)?),
        "reload" if arg.is_empty() => Cmd::Reload,
        "shoot" | "fire" => Cmd::Shoot(if arg.is_empty() { 1 } else { num("a number of shots")?.clamp(1, 30) as u8 }),
        "weapon" | "gun" => Cmd::Weapon(if arg.is_empty() { PISTOL } else { parse_hex(arg).and_then(|w| u32::try_from(w).ok()).ok_or("weapon needs a hex hash (32 bits)")? }),
        "jump" => Cmd::Jump,
        "wanted" | "stars" => Cmd::Wanted(num("a number of stars")?.min(5) as u8),
        "waypoint" | "wp" => match arg {
            "off" | "none" => Cmd::Waypoint(None),
            "" => Cmd::Waypoint(Some(None)),
            xy => {
                let mut it = xy.split_whitespace().map(str::parse::<f32>);
                match (it.next(), it.next()) {
                    (Some(Ok(x)), Some(Ok(y))) if x.is_finite() && y.is_finite() => Cmd::Waypoint(Some(Some([x, y]))),
                    _ => return Err("waypoint X Y, waypoint, or waypoint off".into()),
                }
            }
        },
        "down" => Cmd::Down(parse_switch(arg)?),
        "health" | "hp" => Cmd::Health(num("health, 0 to 200")?.min(MAX_HEALTH as u32) as i32),
        "hurt" | "hit" => Cmd::Hurt(num("the health to take")?.clamp(1, 1000) as i32),
        "revive" => Cmd::Revive,
        "money" | "pay" => Cmd::Money(num("dollars")?.clamp(1, coop_net::MAX_PAYOUT as u32) as i32),
        "rule" => {
            let (which, on) = arg.split_once(char::is_whitespace).ok_or("rule ff|wanted|revive|money on|off")?;
            let which = which.to_ascii_lowercase();
            if !matches!(which.as_str(), "ff" | "wanted" | "revive" | "money") {
                return Err("rule ff, wanted, revive or money".into());
            }
            Cmd::Rule(which, parse_switch(on.trim())?.ok_or("rule ... on or off")?)
        }
        "tour" | "demo" => Cmd::Tour(parse_switch(arg)?.unwrap_or(true)),
        "bring" | "come" => Cmd::Bring,
        "ping" | "spot" => Cmd::Ping,
        "say" | "line" => Cmd::Say(arg.parse::<u8>().ok().filter(|n| usize::from(*n) < LINES.len()).ok_or_else(|| format!("say 0 to {}", LINES.len() - 1))?),
        "give" => Cmd::Give(parse_give(arg)?),
        "wheel" => Cmd::Wheel,
        "activity" => Cmd::Activity(parse_activity(arg).ok_or("activity free, mission, cutscene, paused or loading")?),
        "armour" | "armor" => Cmd::Armour(num("armour, 0 to 100")?.min(MAX_ARMOUR as u32) as i32),
        "crowd" | "street" => Cmd::Crowd(parse_crowd(arg)?),
        "cause" => Cmd::Cause(parse_cause(arg)?),
        "weather" => Cmd::Weather(match arg {
            "off" => None,
            "rain" => Some(RAIN_WEATHER),
            hex => Some(parse_hex(hex).and_then(|h| u32::try_from(h).ok()).ok_or("weather rain, HEX or off")?),
        }),
        "rain" => Cmd::Rain(parse_rain(arg)?),
        "wind" => Cmd::Wind(parse_wind(arg)?),
        "mission" | "job" => Cmd::Mission(parse_mission(arg)),
        "swim" => Cmd::Swim(match arg {
            "" | "on" => 1,
            "off" => 0,
            "dive" | "under" => 2,
            _ => return Err("swim on, swim off or swim dive".into()),
        }),
        "melee" | "fight" => Cmd::Melee(parse_switch(arg)?),
        "sendlog" => Cmd::SendLog((!arg.is_empty()).then(|| arg.to_owned())),
        "rejoin" | "reconnect" => Cmd::Rejoin,
        "quit" | "exit" | "bye" | "q" => Cmd::Quit,
        _ => return Err(format!("unknown command \"{word}\" (help lists them)")),
    })
}

// ---------------------------------------------------------------- the log

/// A log in the mod's own line format, so merge_logs.py reads it.
struct Log {
    file: Option<File>,
    path: Option<PathBuf>,
    start: Instant,
}

/// `2026-12-14T00:50:12.345Z` (as the mod's `debug::utc`).
fn utc(unix_ms: u64) -> String {
    let secs = unix_ms / 1000;
    let (days, rest) = ((secs / 86_400) as i64, secs % 86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", rest / 3600, rest % 3600 / 60, rest % 60, unix_ms % 1000)
}

impl Log {
    fn open(dir: &std::path::Path) -> Log {
        let now = utc(wall_ms());
        let stamp = format!("{}{}{}-{}{}{}", &now[0..4], &now[5..7], &now[8..10], &now[11..13], &now[14..16], &now[17..19]);
        let path = dir.join(format!("bc_coop_bot-{stamp}.log"));
        let file = std::fs::create_dir_all(dir).and_then(|()| File::create(&path));
        match file {
            Ok(f) => Log { file: Some(f), path: Some(path), start: Instant::now() },
            Err(e) => {
                eprintln!("no log: could not write {}: {e}", path.display());
                Log { file: None, path: None, start: Instant::now() }
            }
        }
    }

    fn line(&mut self, level: &str, area: &str, msg: &str) {
        let Some(f) = &mut self.file else { return };
        let since = self.start.elapsed().as_millis() as u64;
        let _ = writeln!(f, "{} +{}.{:03} {level} {area:<8} {msg}", utc(wall_ms()), since / 1000, since % 1000);
    }

    fn debug(&mut self, area: &str, msg: &str) {
        self.line("DEBUG", area, msg);
    }

    fn info(&mut self, area: &str, msg: &str) {
        self.line("INFO ", area, msg);
    }

    fn warn(&mut self, area: &str, msg: &str) {
        self.line("WARN ", area, msg);
    }

    /// Logged and printed.
    fn say(&mut self, area: &str, msg: &str) {
        self.info(area, msg);
        println!("{msg}");
    }
}

// ---------------------------------------------------------------- the bot

#[derive(Clone, Debug)]
struct Settings {
    /// `None`: join `target`. `Some(port)`: host on it.
    host_port: Option<u16>,
    target: SocketAddr,
    name: String,
    role: Role,
    code: String,
    mode: Mode,
    car: Option<u64>,
    door: Option<(u64, [f32; 3])>,
    time: (u8, u8),
    log_dir: PathBuf,
    /// No port forwarding: hosting, punch this address; joining, bind
    /// [`DEFAULT_PORT`] so the host's punches arrive.
    punch: Option<IpAddr>,
    /// When hosting: start with a crowd of this many.
    crowd: Option<usize>,
    /// `--auto MINUTES`: run the tour by itself once the game is there,
    /// then quit; give up after this long (see [`Auto`]).
    auto: Option<Duration>,
}

/// `--auto`: the bot's part of `tools/test.ps1 -Auto`, with nobody at
/// either end. It keeps trying the link until the game is there (a game
/// can take minutes to load), lets the stand-in settle, runs the tour, and
/// quits. The exit code says how it went.
#[derive(Debug, Default)]
struct Auto {
    /// When the link first came up.
    connected_at: Option<Instant>,
    /// The tour has been started.
    toured: bool,
    /// When the tour ended, for a short wait before leaving.
    over_at: Option<Instant>,
    last_try: Option<Instant>,
}

/// `--auto`: how long the link has to be up before the tour starts (the
/// stand-in appears and the game sees the bot standing).
const AUTO_SETTLE: Duration = Duration::from_secs(10);
/// `--auto`: how long after the tour the bot stays, so the game logs its last step.
const AUTO_LINGER: Duration = Duration::from_secs(5);
/// `--auto`: how often a closed link is tried again while waiting for the game.
const AUTO_RETRY: Duration = Duration::from_secs(5);

/// `--auto` exit codes, for `tools/test.ps1`.
mod exit {
    /// The tour ran to its end.
    pub const DONE: i32 = 0;
    /// The link dropped during the tour (the game crashed or left).
    pub const LOST: i32 = 3;
    /// The game never came, or the tour did not finish in time.
    pub const TIMEOUT: i32 = 4;
}

/// A file going to the game with `sendlog`.
struct LogOut {
    id: u32,
    name: String,
    data: Vec<u8>,
    next: usize,
    parts: usize,
    last: Option<Instant>,
}

struct Bot {
    set: Settings,
    session: Option<Session>,
    log: Log,
    role: Role,
    model: u64,
    mode: Mode,

    /// The real player, as last heard.
    anchor: Option<PlayerState>,
    pos: [f32; 3],
    vel: [f32; 3],
    heading: f32,
    placed: bool,
    angle: f32,
    centre: Option<[f32; 3]>,
    still_at: Option<[f32; 3]>,
    away: Option<(Instant, [f32; 3])>,
    car: Option<u64>,
    told_no_car: bool,
    /// Drive mode fast: 35 m/s in a 120 m circle, for the car copy's smoothing.
    drive_fast: bool,
    scene: bool,
    dead: bool,
    aiming: bool,
    weapon: u32,
    shots: u8,
    suppressed: bool,
    roam: bool,
    quiet_shots: u8,
    reload_until: Option<Instant>,
    jump_until: Option<Instant>,
    wanted: u8,
    waypoint: Option<[f32; 3]>,
    down: bool,
    health: i32,
    armour: i32,
    /// An [`activity`] value, sent with each state.
    activity: u8,
    /// The player asked the bot to come: when it agrees, the ask's id, and
    /// where to go.
    bring: Option<(Instant, u32, [f32; 3])>,
    /// The bot's recent asks, by id, to name them when answered.
    asked: VecDeque<(u32, &'static str)>,
    rules: Rules,
    /// The tour: the next step, and when it is due.
    tour: Option<(usize, Instant)>,

    lag_ms: u32,
    jitter_ms: u32,
    loss_pct: u32,
    queue: VecDeque<(Instant, PlayerState)>,
    frozen_until: Option<Instant>,
    quiet_until: Option<Instant>,
    insane: bool,
    rng: u64,

    mark_id: u32,
    game_secs: f32,
    last_world: Instant,
    last_step: Instant,
    last_offset: Option<Instant>,
    last_status: Instant,
    session_id: Option<u64>,
    told_waiting: bool,
    told_closed: bool,
    sent: u64,
    dropped: u64,

    /// The host's street (`crowd`), and when its last round went.
    crowd: Crowd,
    last_crowd: Instant,
    last_crowd_log: Option<Instant>,
    /// Said once each: the crowd waits for the player, or for a car model.
    told_crowd_wait: bool,
    told_crowd_no_car: bool,
    /// When hosting: the mission running (its script hash, name, and
    /// whether the game has been told), the blips it puts on the crowd, and
    /// when they last went.
    mission: Option<(u32, String, bool)>,
    mission_blips: Vec<MissionBlip>,
    mission_round: u32,
    last_mission_blips: Option<Instant>,
    log_out: Option<LogOut>,
    /// The host's objects and pickups (`crowd pickup`, `crowd prop`), and
    /// when their last round went.
    props: crowd::Props,
    last_props: Instant,
    /// The host's fires (`crowd fire`) and doors (`crowd door`), and when
    /// their last rounds went.
    hazards: crowd::Hazards,
    last_hazards: Instant,
    /// When joining: what the host sends of its world, and when it was last logged.
    heard: heard::Heard,
    /// When hosting: a recorded street being sent, from when.
    replay: Option<(Instant, heard::Rounds)>,
    last_heard: Instant,
    doors: crowd::Doors,
    last_doors: Instant,
    /// When hosting: the rain and wind sent with the world (`rain`, `wind`).
    weather: Option<u32>,
    rain: Option<f32>,
    wind: Option<f32>,
    wind_dir: Option<f32>,
    /// When joining: the bot's own explosions and fires to ask the host for,
    /// and when (`cause`); the fire numbers it gives.
    causes: Vec<(Instant, CauseCmd)>,
    cause_id: u16,
    /// 0 on land, 1 swimming, 2 diving.
    swim: u8,
    melee: bool,
    /// `--auto`'s progress.
    auto: Auto,
    started: Instant,
}

fn timing() -> Timing {
    // As the game under ViceHook: a minute of silence before giving up, so
    // a loading screen on either side does not end the session.
    Timing { peer_timeout: Duration::from_secs(60), give_up: Duration::from_secs(60), ..Timing::default() }
}

impl Bot {
    fn new(set: Settings) -> Bot {
        let mut log = Log::open(&set.log_dir);
        log.info("bot", &format!("bc_coop test bot {}, protocol {PROTOCOL}", env!("CARGO_PKG_VERSION")));
        log.info("bot", &format!("settings: name \"{}\", role {}, mode {}", set.name, set.role.name(), set.mode.name()));
        let now = Instant::now();
        let mut bot = Bot {
            role: set.role,
            model: model_of(set.role),
            mode: set.mode,
            car: set.car,
            game_secs: f32::from(set.time.0) * 3600.0 + f32::from(set.time.1) * 60.0,
            set,
            session: None,
            log,
            anchor: None,
            pos: [0.0; 3],
            vel: [0.0; 3],
            heading: 0.0,
            placed: false,
            angle: 0.0,
            centre: None,
            still_at: None,
            away: None,
            told_no_car: false,
            drive_fast: false,
            scene: false,
            dead: false,
            aiming: false,
            weapon: 0,
            shots: 0,
            suppressed: false,
            roam: true,
            quiet_shots: 0,
            reload_until: None,
            jump_until: None,
            wanted: 0,
            waypoint: None,
            down: false,
            health: MAX_HEALTH,
            armour: 0,
            activity: activity::FREE,
            bring: None,
            asked: VecDeque::new(),
            rules: Rules::default(),
            tour: None,
            lag_ms: 0,
            jitter_ms: 0,
            loss_pct: 0,
            queue: VecDeque::new(),
            frozen_until: None,
            quiet_until: None,
            insane: false,
            rng: wall_ms() | 1,
            mark_id: 0,
            last_world: now,
            last_step: now,
            last_offset: None,
            last_status: now,
            session_id: None,
            told_waiting: false,
            told_closed: false,
            sent: 0,
            dropped: 0,
            crowd: Crowd::default(),
            last_crowd: now,
            last_crowd_log: None,
            told_crowd_wait: false,
            told_crowd_no_car: false,
            mission: None,
            mission_blips: Vec::new(),
            mission_round: 0,
            last_mission_blips: None,
            log_out: None,
            props: crowd::Props::default(),
            last_props: now,
            hazards: crowd::Hazards::default(),
            last_hazards: now,
            heard: heard::Heard::default(),
            replay: None,
            last_heard: now,
            doors: crowd::Doors::default(),
            last_doors: now,
            weather: None,
            rain: None,
            wind: None,
            wind_dir: None,
            causes: Vec::new(),
            cause_id: 0,
            swim: 0,
            melee: false,
            auto: Auto::default(),
            started: now,
        };
        if let Some(n) = bot.set.crowd {
            bot.command(Cmd::Crowd(CrowdCmd::On(Some(n))), now);
        }
        bot.connect();
        bot
    }

    /// A bot that opens no link (for tests).
    #[cfg(test)]
    fn new_offline(set: Settings) -> Bot {
        let mut bot = Bot::new(set);
        bot.close();
        bot
    }

    fn me(&self) -> Me {
        Me { name: self.set.name.clone(), role: Some(self.role), code: self.set.code.clone(), version: format!("bc_coop_bot {}", env!("CARGO_PKG_VERSION")) }
    }

    fn connect(&mut self) {
        let made = match (self.set.host_port, self.set.punch) {
            (Some(port), Some(ip)) => Session::host_punch(port, self.me(), timing(), Drive::Polled, SocketAddr::new(ip, DEFAULT_PORT)),
            (Some(port), None) => Session::host_on(port, self.me(), timing(), Drive::Polled),
            (None, Some(_)) => Session::join_punch(self.set.target, DEFAULT_PORT, self.me(), timing(), Drive::Polled),
            (None, None) => Session::join_on(self.set.target, self.me(), timing(), Drive::Polled),
        };
        match made {
            Ok(s) => {
                let msg = match self.set.host_port {
                    Some(_) => format!("hosting on UDP port {}: in the game, join this PC's address (127.0.0.1 on this PC)", s.port()),
                    None => format!("joining {} as {} (\"{}\")", self.set.target, self.role.name(), self.set.name),
                };
                self.log.say("net", &msg);
                self.session = Some(s);
            }
            Err(e) => {
                let msg = format!("could not open the link: {e}");
                self.log.warn("net", &msg);
                println!("{msg}");
            }
        }
        self.session_id = None;
        self.told_waiting = false;
        self.told_closed = false;
        self.queue.clear();
    }

    fn close(&mut self) {
        if let Some(mut s) = self.session.take() {
            s.close();
            self.drain(&s);
        }
    }

    fn random(&mut self) -> u32 {
        // xorshift64: good enough for dropping packets.
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 32) as u32
    }

    /// The link's trace and events, into the log.
    fn drain(&mut self, s: &Session) {
        for line in s.trace() {
            self.log.debug("net", &line);
        }
        for e in s.events() {
            match e {
                Event::Combat { .. } => continue, // Session::events normalizes these.
                Event::Joined { name, role } => self.log.say(
                    "net",
                    &format!(
                        "{name} joined, playing {}",
                        role.map_or("nobody yet", Role::name)
                    ),
                ),
                Event::Left { name, reason } => {
                    self.log.say("net", &format!("{name} left: {reason}"))
                }
                Event::Impact { ent, amount, weapon } => self.impact(ent, amount, weapon),
                Event::Style { .. } | Event::Refresh | Event::Snapshots { .. } | Event::Roster { .. } => {}
                Event::Site(change) => self.log.debug("site", &format!("{change:?}")),
                Event::Collected { prop } => self.collected(prop),
                Event::Boom(b) => self.log.say("crowd", &format!("the game's host sent an explosion (type {}) at ({:.1}, {:.1}, {:.1})", b.kind, b.pos[0], b.pos[1], b.pos[2])),
                Event::LogReceived { name, bytes, missing } => self.log_received(&name, &bytes, missing),
                Event::BoomAsked(b) => self.log.say("crowd", &format!("the guest asked for an explosion (type {}) at ({:.1}, {:.1}, {:.1})", b.kind, b.pos[0], b.pos[1], b.pos[2])),
                Event::HazardAsked(h) => self.log.say("crowd", &format!("the guest asked for a fire at ({:.1}, {:.1}, {:.1})", h.pos[0], h.pos[1], h.pos[2])),
                e @ (Event::SaveAsked
                | Event::SaveOffered(_)
                | Event::SaveWanted { .. }
                | Event::SaveDone { .. }) => self.log.say(
                    "net",
                    &format!("world sync (not handled by the bot): {e:?}"),
                ),
                Event::RoleChanged { name, role } => self.log.say(
                    "net",
                    &format!("{name} now plays {}", role.map_or("nobody", Role::name)),
                ),
                Event::Mark { name, id, note } => {
                    let note = if note.is_empty() { "(no note)".to_owned() } else { note };
                    self.log.say("mark", &format!("MARK #{id} by {name} (received): {note}"));
                }
                Event::Failed(why) => self.log.say("net", &format!("the link failed: {why}")),
                Event::Asked { id, ask } => self.asked_by_player(s, id, ask),
                Event::Answered { to, yes } => {
                    let what = self.asked.iter().find(|(id, _)| *id == to).map_or("an ask", |(_, w)| *w);
                    self.log.say("team", &format!("you said {} to the bot's ask #{to} ({what})", if yes { "yes" } else { "no" }));
                }
                Event::Signal(signal) => self.signalled(signal),
                Event::Gift(gift) => self.gifted(gift),
                // The field test needs a second real game: the bot can't
                // teleport, drive or press keys, so it says no at once.
                Event::Test(Test::Start { .. }) => {
                    self.log.say("test", "the field test needs a second copy of the game: the bot can't run it (use `tour` instead)");
                    s.send_test(Test::Stop { why: "the bot can't run the field test: it needs a second real game".into() });
                }
                Event::Test(t) => self.log.debug("test", &format!("{t:?}")),
                Event::NpcHit { .. } if !self.roam || s.hosting() => continue,
                Event::NpcHit { amount, .. } | Event::Hit { amount, .. } => {
                    let hit = match e {
                        Event::Hit { weapon, .. } => format!("you hit the bot for {amount} (weapon {weapon:08x})"),
                        Event::NpcHit { attacker, .. } => format!("NPC {attacker} hit the bot for {amount}"),
                        _ => unreachable!(),
                    };
                    if self.down || self.dead {
                        self.log.say("team", &format!("{hit}, but it is already down"));
                        continue;
                    }
                    self.health = (self.health - amount).max(0);
                    self.log.say("team", &format!("{hit}: health {} of {MAX_HEALTH}", self.health));
                    if self.health <= MAX_HEALTH / 2 + 10 {
                        if self.rules.revive {
                            self.down = true;
                            self.health = MAX_HEALTH / 2 + 10;
                            self.log.say("team", "the bot is DOWN: walk up to it and press the interact key (H) to revive it");
                        } else {
                            self.dead = true;
                            self.log.say("team", "the bot died (revive is off)");
                        }
                    }
                }
                Event::Revived => {
                    if self.down {
                        self.down = false;
                        self.health = MAX_HEALTH * 3 / 4;
                        self.log.say("team", "you revived the bot");
                    } else {
                        self.log.say("team", "you sent a revive, but the bot is not down");
                    }
                }
                Event::Payout { amount } => self.log.say("team", &format!("you shared ${amount} with the bot")),
                Event::MissionStarted { script, name, .. } => self.log.say("mission", &format!("your game started a mission: {} ({script:#010x})", if name.is_empty() { "no name" } else { &name })),
                Event::MissionEnded { script, outcome, reason } => self.log.say("mission", &format!("your game's mission {script:#010x} {} ({reason})", outcome.word())),
            }
        }
    }

    /// The game hit its copy of one of the bot's entities (the crowd).
    fn impact(&mut self, id: u16, amount: i32, weapon: u32) {
        let ped = self.crowd_ped().unwrap_or(0);
        let msg = match self.crowd.impact(id, amount, ped) {
            Some((Who::Car(i), left, _)) => format!("IMPACT: you hit crowd car #{id} (car {}) for {amount} (weapon {weapon:08x}): body {left} of {}", i + 1, crowd::CAR_BODY),
            Some((Who::Driver(i), left, _)) => format!("IMPACT: you hit crowd driver #{id} (of car {}) for {amount} (weapon {weapon:08x}): health {left} of {}", i + 1, crowd::PED_HEALTH),
            Some((Who::Walker(_), left, died)) => format!("IMPACT: you hit crowd ped #{id} for {amount} (weapon {weapon:08x}): health {left} of {}{}", crowd::PED_HEALTH, if died { ": it is DEAD now" } else { "" }),
            None => format!("IMPACT: you hit entity #{id} for {amount} (weapon {weapon:08x}), which is not one of the bot's crowd"),
        };
        self.log.say("crowd", &msg);
    }

    /// The game took one of the bot's pickups: the bot (the host) decides.
    fn collected(&mut self, id: u16) {
        let msg = match self.props.collect(id) {
            Ok(model) => format!("COLLECTED: you took pickup #{id} ({model:016x}); the bot (the host) says yes: it goes"),
            Err(why) => format!("COLLECTED: you took #{id}, refused: {why}"),
        };
        self.log.say("crowd", &msg);
    }

    /// The next round of the host's objects, when due.
    fn props_tick(&mut self, s: &Session, now: Instant, connected: bool) {
        if !s.hosting() || !connected || now.duration_since(self.last_props) < crowd::PROPS_EVERY {
            return;
        }
        self.last_props = now;
        if let Some((round, list)) = self.props.next_round() {
            s.send_props(round, &list);
        }
    }

    /// The game sent its log: saved beside the bot's.
    /// The next round of the host's fires, when due.
    fn hazards_tick(&mut self, s: &Session, now: Instant, connected: bool) {
        if !s.hosting() || !connected || now.duration_since(self.last_hazards) < crowd::HAZARDS_EVERY {
            return;
        }
        self.last_hazards = now;
        if let Some((round, list)) = self.hazards.next_round() {
            let packets = s.send_hazards(round, &list);
            if round % 10 == 1 {
                self.log.debug("crowd", &format!("hazard round {round}: {} fire(s) in {packets} packet(s)", list.len()));
            }
        }
    }

    /// The next round of the host's doors: once a second, and at once on a change.
    fn doors_tick(&mut self, s: &Session, now: Instant, connected: bool) {
        if !s.hosting() || !connected || (!self.doors.changed && now.duration_since(self.last_doors) < crowd::DOORS_EVERY) {
            return;
        }
        self.last_doors = now;
        if let Some((round, list)) = self.doors.next_round() {
            s.send_doors(round, &list);
        }
    }

    /// When joining: the bot's own explosions and fires that are due, asked
    /// of the host, beyond the bot and away from the player.
    fn causes_tick(&mut self, s: &Session, now: Instant, connected: bool) {
        if self.causes.is_empty() || !self.causes.iter().any(|(due, _)| *due <= now) {
            return;
        }
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.causes).into_iter().partition(|(due, _)| *due <= now);
        self.causes = later;
        let player = self.anchor.as_ref().map_or(self.pos, |a| a.pos);
        for (_, c) in due {
            let (what, at, sent) = match c {
                CauseCmd::Boom(kind) => {
                    let at = away_from(self.pos, player, CAUSE_BOOM_AWAY);
                    let b = Boom { pos: at, kind: kind.unwrap_or(-1), scale: 1.0 };
                    let contact = coop_net::combat::Contact::Blast { boom: b.clone(), request: true };
                    (format!("an explosion (type {})", b.kind), at, connected && combat_report(s, contact))
                }
                CauseCmd::Fire => {
                    self.cause_id = self.cause_id.wrapping_add(1).max(1);
                    let at = away_from(self.pos, player, CAUSE_FIRE_AWAY);
                    let h = Hazard { id: self.cause_id, kind: coop_net::hazard::FIRE, pos: at, scale: crowd::FIRE_SCALE, ..Hazard::default() };
                    (format!("a small fire (#{})", h.id), at, connected && s.send_hazard_ask(&h))
                }
            };
            self.log.say(
                "world",
                &format!("the bot's game made {what} at ({:.1}, {:.1}, {:.1}), {:.0} m from you{}", at[0], at[1], at[2], dist2(at, player), if sent { ": asked your game to make it for real" } else { " [not sent: not connected]" }),
            );
        }
    }

    fn log_received(&mut self, name: &str, bytes: &[u8], missing: u16) {
        let who = self.session.as_ref().and_then(|s| s.view().partner).map_or_else(|| "the game".to_owned(), |p| p.name);
        // The link checked the name; checked again, as it names a file.
        let safe = !name.is_empty() && name.len() <= coop_net::MAX_LOG_NAME && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        if !safe {
            self.log.say("log", &format!("{who} sent a log named {name:?} ({} bytes): not a name the bot saves as a file", bytes.len()));
            return;
        }
        let path = self.set.log_dir.join(format!("partner-{name}"));
        match std::fs::create_dir_all(&self.set.log_dir).and_then(|()| std::fs::write(&path, bytes)) {
            Ok(()) => self.log.say("log", &format!("{who} sent their log {name} ({} bytes, {missing} parts missing): saved to {}", bytes.len(), path.display())),
            Err(e) => self.log.say("log", &format!("{who} sent their log {name} ({} bytes, {missing} parts missing), but it could not be saved to {}: {e}", bytes.len(), path.display())),
        }
    }

    /// The model the crowd's peds use: `crowd ped HEX`, else a street
    /// walker of the game's own. (The protagonist the player is not was
    /// used before: several of them stopped the mod under ViceHook.)
    fn crowd_ped(&self) -> Option<u64> {
        self.anchor.as_ref()?;
        Some(self.crowd.ped_model.unwrap_or(STREET_PED))
    }

    /// The model the crowd's cars use: `crowd car HEX`, else the last car
    /// the player was in (or `car HEX`).
    fn crowd_car(&self) -> Option<u64> {
        self.crowd.car_model.or(self.car)
    }

    fn crowd_command(&mut self, c: CrowdCmd) {
        if self.set.host_port.is_none() && c != CrowdCmd::Off {
            self.log.say("crowd", "the crowd is the host's street: it works only when the bot hosts (bc_coop_bot host)");
            return;
        }
        let ped = self.crowd_ped().unwrap_or(0);
        match c {
            CrowdCmd::On(n) => {
                self.crowd.start(n.unwrap_or(self.crowd.n));
                self.told_crowd_wait = false;
                self.told_crowd_no_car = false;
                let (cars, walkers) = crowd::split(self.crowd.n);
                let car = self.crowd_car().map_or_else(|| "none known yet: get in a car once, or crowd car HEX".to_owned(), |m| format!("{m:016x}"));
                let ped = self.crowd_ped().map_or_else(|| "known once your game sends its player".to_owned(), |m| format!("{m:016x}"));
                self.log.say(
                    "crowd",
                    &format!(
                        "crowd on: {cars} cars with drivers and {walkers} people walking, 30-80 m round you, a round every {} ms (car model {car}; ped model {ped}). Your game should hide its own street near you and show these",
                        crowd::ROUND_EVERY.as_millis()
                    ),
                );
            }
            CrowdCmd::Replay => match heard::load(&self.set.log_dir) {
                Some(r) => {
                    self.log.say("crowd", &format!("replaying {} rounds of a real host's street", r.len()));
                    self.replay = Some((Instant::now(), r));
                }
                None => self.log.say("crowd", "no recorded street: join a game that shares its crowd first"),
            },
            CrowdCmd::Off => {
                self.replay = None;
                let was = self.crowd.on;
                self.crowd.stop();
                self.props.clear();
                self.hazards.clear();
                self.doors.clear();
                self.log.say("crowd", if was { "crowd off: the copies should go and your own street come back" } else { "the crowd is off" });
            }
            CrowdCmd::Kill => match self.crowd.on.then(|| self.crowd.kill(ped)).flatten() {
                Some(id) => self.log.say("crowd", &format!("crowd ped #{id} is DEAD now: it should drop where it walks")),
                None => self.log.say("crowd", "nobody to mark dead: the crowd is off, not round you yet, or every walker is dead"),
            },
            CrowdCmd::Cops => match self.crowd.on.then(|| self.crowd.cop()).flatten() {
                Some(id) => self.log.say("crowd", &format!("crowd car #{id} is a police car now, siren on (its driver too)")),
                None => self.log.say("crowd", "no car left to make police (or the crowd is off)"),
            },
            CrowdCmd::Car(m) => {
                self.crowd.car_model = Some(m);
                self.told_crowd_no_car = false;
                self.log.say("crowd", &format!("crowd cars are {m:016x} now"));
            }
            CrowdCmd::Ped(m) => {
                self.crowd.ped_model = Some(m);
                self.log.say("crowd", &format!("crowd peds are {m:016x} now"));
            }
            CrowdCmd::Pickup(model) | CrowdCmd::Prop(model) => {
                let Some(at) = self.anchor.as_ref().map(|a| a.pos) else {
                    self.log.say("crowd", "no position from your game yet: join first");
                    return;
                };
                let pickup = matches!(c, CrowdCmd::Pickup(_));
                let (made, what) = if pickup {
                    (self.props.pickup(model.unwrap_or(crowd::SOME_PICKUP), [at[0] + 3.0, at[1], at[2]]), "a pickup 3 m east of you")
                } else {
                    (self.props.moved(model.unwrap_or(crowd::SOME_PROP), [at[0] - 6.0, at[1], at[2]], [at[0] - 6.0, at[1] + 2.0, at[2]]), "an object moved 2 m north, 6 m west of you")
                };
                let note = if model.is_none() { " (a made-up model: your game finds none of its own; give a real hash to see one)" } else { "" };
                match made {
                    Some(id) => self.log.say("crowd", &format!("#{id}: {what}{note}. Needs objects on in the game (mod coop objects on)")),
                    None => self.log.say("crowd", &format!("already {} objects out: crowd off clears them", crowd::MAX_PROPS)),
                }
            }
            CrowdCmd::Shoot => {
                self.crowd.shooting = true;
                let id = crowd::walker_id(self.crowd.shooter());
                self.log.say("crowd", &format!("crowd ped #{id} shoots at you: COMBAT and SHOOTING, a pistol, aim at your chest, target the guest{}", if self.crowd.on { "" } else { " (once the crowd is on)" }));
            }
            CrowdCmd::Lights => match self.crowd.detailed_car() {
                Some(i) => {
                    self.crowd.detail = true;
                    self.log.say("crowd", &format!("crowd car #{} has its lights on full beam, the left indicator on, the horn one second in four, the driver's door and boot open, a burst tyre and a smashed window", crowd::car_id(i)));
                }
                None => self.log.say("crowd", "no car in the crowd to light up"),
            },
            CrowdCmd::Phone | CrowdCmd::Cower => {
                let (task, what) = if matches!(c, CrowdCmd::Cower) { (coop_net::ent::task::COWER, "cowers (task COWER)") } else { (coop_net::ent::task::PHONE, "is on its phone (task PHONE)") };
                self.crowd.phoning = true;
                self.crowd.still_task = task;
                self.crowd.phone_t = self.crowd.t;
                self.log.say("crowd", &format!("crowd ped #{} stands and {what}", crowd::walker_id(self.crowd.phoner())));
            }
            CrowdCmd::Fire | CrowdCmd::Door(_) => {
                let Some(at) = self.anchor.as_ref().map(|a| a.pos) else {
                    self.log.say("crowd", "no position from your game yet: join first");
                    return;
                };
                if let CrowdCmd::Door(model) = c {
                    // A real one of the map, if `--door` named it.
                    if let Some((model, pos)) = self.set.door.filter(|_| model.is_none()) {
                        self.doors.open(model, pos);
                        self.log.say("crowd", &format!("the door {model:016x} at ({:.1}, {:.1}, {:.1}) is open now", pos[0], pos[1], pos[2]));
                        return;
                    }
                    let pos = [at[0] - 4.0, at[1] - 4.0, at[2]];
                    let note = if model.is_none() { " (a made-up model: your game finds no door of its own; give a real hash to see one)" } else { "" };
                    if self.doors.open(model.unwrap_or(crowd::SOME_DOOR), pos) {
                        self.log.say("crowd", &format!("a door 4 m south-west of you is open now{note}"));
                    } else {
                        self.log.say("crowd", &format!("already {} doors open: crowd off shuts them", coop_net::MAX_DOORS));
                    }
                } else {
                    match self.hazards.fire([at[0], at[1] - 10.0, at[2]]) {
                        Some(id) => self.log.say("crowd", &format!("fire #{id}: a small fire 10 m south of you, sent in the host's hazard rounds")),
                        None => self.log.say("crowd", &format!("already {} fires: crowd off puts them out", coop_net::MAX_HAZARDS)),
                    }
                }
            }
            CrowdCmd::Boom(kind) => {
                let Some(at) = self.anchor.as_ref().map(|a| a.pos) else {
                    self.log.say("crowd", "no position from your game yet: join first");
                    return;
                };
                let b = crowd::boom(at, 15.0, kind.unwrap_or(-1));
                let contact = coop_net::combat::Contact::Blast { boom: b.clone(), request: false };
                let sent = self.session.as_ref().is_some_and(|s| combat_report(s, contact));
                self.log.say("crowd", &format!("an explosion (type {}) 15 m north of you{}", b.kind, if sent { ": you should see and hear it, unhurt" } else { " [not sent]" }));
            }
        }
    }

    fn mission_command(&mut self, c: MissionCmd) {
        if self.set.host_port.is_none() {
            self.log.say("mission", "a mission is the host's: it works only when the bot hosts (bc_coop_bot host)");
            return;
        }
        let sent = |s: bool| if s { "" } else { " [not sent: nobody joined yet]" };
        match c {
            MissionCmd::Start(name) => {
                if let Some((h, old, _)) = self.mission.take() {
                    let s = self.session.as_ref().is_some_and(|s| s.send_mission_end(h, Outcome::Unknown, "another mission started"));
                    self.log.say("mission", &format!("{old} ended first{}", sent(s)));
                }
                let script = joaat(&name);
                let s = self.session.as_ref().is_some_and(|s| s.send_mission_start(script, &name, wall_ms()));
                let ids = self.crowd.mark_mission();
                self.mission_blips = ids.iter().map(|&ent| MissionBlip { ent, sprite: 0 }).collect();
                self.last_mission_blips = None;
                let crowd = if self.crowd.on {
                    format!("crowd {} are its people and cars now, with blips (#{} has none: the driver)", ids.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(", "), crowd::driver_id(0))
                } else {
                    "no blips: the crowd is off (crowd 12 first)".to_owned()
                };
                self.log.say("mission", &format!("mission \"{name}\" ({script:#010x}) started{}: your game should say so; {crowd}", sent(s)));
                self.mission = Some((script, name, s));
            }
            MissionCmd::End(outcome) => {
                let Some((script, name, _)) = self.mission.take() else {
                    self.log.say("mission", "no mission runs: start one with mission [NAME]");
                    return;
                };
                let s = self.session.as_ref().is_some_and(|s| s.send_mission_end(script, outcome, "the bot said so"));
                self.crowd.mission.clear();
                self.mission_blips.clear();
                if let Some(s) = &self.session {
                    self.mission_round = self.mission_round.wrapping_add(1);
                    s.send_mission_blips(self.mission_round, &[]);
                }
                self.log.say("mission", &format!("mission \"{name}\" {}{}: your game should say so and take its blips off", outcome.word(), sent(s)));
            }
        }
    }

    /// The running mission's blips, once a second, while the game is there.
    fn mission_tick(&mut self, s: &Session, now: Instant, connected: bool) {
        if self.mission.is_none() || !s.hosting() || !connected || self.last_mission_blips.is_some_and(|t| now.duration_since(t) < MISSION_BLIPS_EVERY) {
            return;
        }
        self.last_mission_blips = Some(now);
        if let Some((script, name, told @ false)) = &mut self.mission
            && s.send_mission_start(*script, name, wall_ms())
        {
            *told = true;
            self.log.say("mission", &format!("told your game that mission \"{name}\" runs"));
        }
        self.mission_round = self.mission_round.wrapping_add(1);
        let blips: Vec<MissionBlip> = if self.crowd.on { self.mission_blips.clone() } else { Vec::new() };
        s.send_mission_blips(self.mission_round, &blips);
    }

    /// A round of the crowd, when it is due and the game has joined.
    /// Sends the recorded street's rounds as they come due.
    fn replay_tick(&mut self, s: &Session, now: Instant, connected: bool) {
        let Some((from, rounds)) = &mut self.replay else { return };
        if !s.hosting() || !connected {
            return;
        }
        let ms = now.saturating_duration_since(*from).as_millis() as u64;
        while rounds.front().is_some_and(|r| r.0 <= ms) {
            if let Some((_, ents)) = rounds.pop_front() {
                self.crowd.round = self.crowd.round.wrapping_add(1);
                s.send_ents(self.crowd.round, &ents);
            }
        }
        if rounds.is_empty() {
            self.replay = None;
            self.log.say("crowd", "the recorded street is over");
        }
    }

    fn crowd_tick(&mut self, s: &Session, now: Instant, connected: bool) {
        if !self.crowd.on || !s.hosting() || !connected || now.duration_since(self.last_crowd) < crowd::ROUND_EVERY {
            return;
        }
        let dt = now.duration_since(self.last_crowd).as_secs_f32().min(0.5);
        self.last_crowd = now;
        let (Some(at), Some(ped)) = (self.anchor.as_ref().map(|a| a.pos), self.crowd_ped()) else {
            if !self.told_crowd_wait {
                self.told_crowd_wait = true;
                self.log.say("crowd", "the crowd waits for your game's position (and a ped model: crowd ped HEX)");
            }
            return;
        };
        self.crowd.player = Some(at);
        let car = self.crowd_car();
        if car.is_none() && !self.told_crowd_no_car {
            self.told_crowd_no_car = true;
            self.log.say("crowd", "no car model known yet: only the walkers go out. Get in a car once (the bot remembers it) or type crowd car HEX");
        }
        let first = self.crowd.centre.is_none();
        if self.crowd.follow(at) {
            self.log.say("crowd", &format!("you went over {:.0} m from the crowd: it moves to you at ({:.1}, {:.1}, {:.1})", crowd::RECENTRE, at[0], at[1], at[2]));
        }
        self.crowd.t += dt;
        self.crowd.round = self.crowd.round.wrapping_add(1);
        let ents = self.crowd.ents(car, ped);
        let packets = s.send_ents(self.crowd.round, &ents);
        self.crowd.sent += ents.len() as u64;
        self.crowd.packets += packets as u64;
        if first {
            let list: Vec<String> = ents
                .iter()
                .map(|e| format!("#{} {} {:x}{}", e.id, if e.kind == coop_net::ent::VEHICLE { "car" } else { "ped" }, e.model, e.car.map_or(String::new(), |c| format!(" in #{c}"))))
                .collect();
            self.log.info("crowd", &format!("first round, round ({:.1}, {:.1}, {:.1}): {}", at[0], at[1], at[2], list.join(", ")));
        }
        if self.last_crowd_log.is_none_or(|t| now.duration_since(t) >= CROWD_LOG_EVERY) {
            self.last_crowd_log = Some(now);
            let cars = ents.iter().filter(|e| e.kind == coop_net::ent::VEHICLE).count();
            let dead = ents.iter().filter(|e| e.has(coop_net::ent::DEAD)).count();
            let c = self.crowd.centre.unwrap_or(at);
            self.log.debug(
                "crowd",
                &format!(
                    "round {}: {} entities ({cars} cars, {} peds, {dead} dead, {} police cars) in {packets} packet(s) round ({:.1}, {:.1}, {:.1}); {} sent in {} packets in all",
                    self.crowd.round,
                    ents.len(),
                    ents.len() - cars,
                    self.crowd.cops.len(),
                    c[0],
                    c[1],
                    c[2],
                    self.crowd.sent,
                    self.crowd.packets
                ),
            );
        }
    }

    /// Starts sending a file to the game in parts.
    fn send_log(&mut self, path: Option<String>) {
        let Some(path) = path.map(PathBuf::from).or_else(|| self.log.path.clone()) else {
            self.log.say("log", "the bot has no log file to send: sendlog PATH");
            return;
        };
        let data = match std::fs::read(&path) {
            Ok(d) => d,
            Err(e) => {
                self.log.say("log", &format!("could not read {}: {e}", path.display()));
                return;
            }
        };
        // The newest end of it, when it is longer than a log may be.
        let data = data[data.len().saturating_sub(MAX_LOG)..].to_vec();
        let raw = path.file_name().map_or_else(|| "log".to_owned(), |n| n.to_string_lossy().into_owned());
        let mut name: String = raw.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
        name.truncate(coop_net::MAX_LOG_NAME);
        let parts = data.len().div_ceil(LOG_CHUNK).max(1);
        let id = (wall_ms() as u32) | 1;
        self.log.say("log", &format!("sending {} ({} bytes) as {name} in {parts} parts", path.display(), data.len()));
        self.log_out = Some(LogOut { id, name, data, next: 0, parts, last: None });
    }

    /// The next parts of a file going to the game.
    fn send_log_tick(&mut self, s: &Session, now: Instant) {
        let Some(out) = &mut self.log_out else { return };
        if out.last.is_some_and(|t| now.duration_since(t) < LOG_ROUND_EVERY) {
            return;
        }
        out.last = Some(now);
        let end = (out.next + LOG_PARTS_PER_ROUND).min(out.parts);
        for part in out.next..end {
            let chunk = &out.data[(part * LOG_CHUNK).min(out.data.len())..((part + 1) * LOG_CHUNK).min(out.data.len())];
            if !s.send_log_part(out.id, part as u16, out.parts as u16, &out.name, chunk) {
                let msg = format!("sendlog stopped at part {part} of {}: nobody connected", out.parts);
                self.log_out = None;
                self.log.say("log", &msg);
                return;
            }
        }
        out.next = end;
        if end >= out.parts {
            let msg = format!("sent {} in {} parts", out.name, out.parts);
            self.log_out = None;
            self.log.say("log", &msg);
        }
    }

    /// The player asks the bot something: it comes when asked (after a
    /// moment's thought) and lets them drive.
    fn asked_by_player(&mut self, s: &Session, id: u32, ask: Ask) {
        match ask {
            Ask::BringYou { pos } => {
                self.bring = Some((Instant::now() + BRING_AFTER, id, pos));
                self.log.say("team", &format!("you asked the bot to come to ({:.1}, {:.1}, {:.1}): it says yes in {} s", pos[0], pos[1], pos[2], BRING_AFTER.as_secs()));
            }
            Ask::TakeWheel => {
                let sent = s.send_answer(id, true);
                self.log.say("team", &format!("you asked to drive: the bot says yes{}", if sent { "" } else { " [not sent]" }));
            }
        }
    }

    /// A ping or a quick line from the player.
    fn signalled(&mut self, signal: Signal) {
        match signal {
            Signal::Spot { pos } => {
                let (dx, dy) = (pos[0] - self.pos[0], pos[1] - self.pos[1]);
                self.log.say("team", &format!("you pinged a spot {:.0} m {} of the bot ({:.1}, {:.1}, {:.1})", dx.hypot(dy), compass(dx, dy), pos[0], pos[1], pos[2]));
            }
            Signal::Line { line } => {
                let text = LINES.get(usize::from(line)).copied().unwrap_or("?");
                self.log.say("team", &format!("you say: \"{text}\""));
            }
        }
    }

    /// Something the player gave the bot: health and armour count.
    fn gifted(&mut self, gift: Gift) {
        let msg = match gift {
            Gift::Health { amount } => {
                self.health = (self.health + amount).min(MAX_HEALTH);
                format!("you gave the bot {amount} health: {} of {MAX_HEALTH}", self.health)
            }
            Gift::Armour { amount } => {
                self.armour = (self.armour + amount).min(MAX_ARMOUR);
                format!("you gave the bot {amount} armour: {} of {MAX_ARMOUR}", self.armour)
            }
            Gift::Ammo { weapon, amount } => format!("you gave the bot {amount} rounds for {weapon:08x}"),
            Gift::Weapon { weapon, ammo } => format!("you gave the bot weapon {weapon:08x} with {ammo} rounds"),
        };
        self.log.say("team", &msg);
    }

    /// The bot agrees to come to the player, once it has thought about it.
    fn bring_tick(&mut self, s: &Session, now: Instant) {
        let Some((due, id, pos)) = self.bring else { return };
        if now < due {
            return;
        }
        self.bring = None;
        let sent = s.send_answer(id, true);
        self.pos = pos;
        self.still_at = Some(pos);
        self.placed = true;
        self.log.say("team", &format!("the bot said yes and came to ({:.1}, {:.1}, {:.1}){}", pos[0], pos[1], pos[2], if sent { "" } else { " [answer not sent]" }));
    }

    /// Asks the player something; remembers it to name the answer.
    fn ask(&mut self, ask: Ask, what: &'static str) {
        let id = self.session.as_ref().and_then(|s| s.send_ask(ask));
        match id {
            Some(id) => {
                if self.asked.len() >= 16 {
                    self.asked.pop_front();
                }
                self.asked.push_back((id, what));
                self.log.say("team", &format!("asked you #{id}: {what}"));
            }
            None => self.log.say("team", &format!("could not ask ({what}) [not connected]")),
        }
    }

    /// Sends a signal; says what went.
    fn signal(&mut self, signal: Signal, what: &str) {
        let sent = self.session.as_ref().is_some_and(|s| s.send_signal(signal));
        self.log.say("team", &format!("{what}{}", if sent { "" } else { " [not connected]" }));
    }

    /// Gives the player something; ammo and weapons are the bot's weapon.
    fn give(&mut self, what: GiveWhat) {
        let weapon = if self.weapon == 0 { PISTOL } else { self.weapon };
        let gift = match what {
            GiveWhat::Health(amount) => Gift::Health { amount },
            GiveWhat::Armour(amount) => Gift::Armour { amount },
            GiveWhat::Ammo(amount) => Gift::Ammo { weapon, amount },
            GiveWhat::Weapon => Gift::Weapon { weapon, ammo: GIFT_AMMO },
        };
        let sent = self.session.as_ref().is_some_and(|s| s.send_give(gift.clone()));
        self.log.say("team", &format!("gave you {gift:?}{}", if sent { "" } else { " [not connected]" }));
    }

    /// Carries out a typed command. False: quit.
    fn command(&mut self, cmd: Cmd, now: Instant) -> bool {
        self.log.info("cmd", &format!("{cmd:?}"));
        match cmd {
            Cmd::Help => println!("{HELP}"),
            Cmd::Status => self.status(),
            Cmd::Mode(mode) => {
                self.mode = mode;
                self.centre = None;
                self.still_at = Some(self.pos);
                self.told_no_car = false;
                self.log.say("bot", &format!("mode {}", mode.name()));
            }
            Cmd::Lag(ms) => {
                self.lag_ms = ms;
                self.log.say("bot", &format!("position updates now {ms} ms late"));
            }
            Cmd::Jitter(ms) => {
                self.jitter_ms = ms;
                self.log.say("bot", &format!("position updates now up to {ms} ms uneven"));
            }
            Cmd::Loss(pct) => {
                self.loss_pct = pct;
                self.log.say("bot", &format!("{pct}% of position updates now lost"));
            }
            Cmd::Calm => {
                (self.lag_ms, self.jitter_ms, self.loss_pct) = (0, 0, 0);
                self.log.say("bot", "no more lag, jitter or loss");
            }
            Cmd::Freeze(secs) => {
                self.frozen_until = Some(now + Duration::from_secs_f32(secs));
                self.log.say("bot", &format!("frozen for {secs} s: nothing sent or answered (the game gives up after 60 s)"));
            }
            Cmd::Fast(on) => {
                self.drive_fast = on;
                self.mode = Mode::Drive;
                self.log.say("bot", if on { "driving fast: 35 m/s in a 120 m circle. Watch the car copy: it should glide, not jump (the log counts car snaps)" } else { "driving slowly again" });
            }
            Cmd::Quiet(secs) => {
                self.quiet_until = Some(now + Duration::from_secs_f32(secs));
                self.log.say("bot", &format!("no positions for {secs} s; pings still answered"));
            }
            Cmd::Scene(on) => {
                self.scene = on.unwrap_or(!self.scene);
                self.log.say("bot", &format!("in a cutscene: {}", self.scene));
            }
            Cmd::Dead(on) => {
                self.dead = on.unwrap_or(!self.dead);
                self.log.say("bot", &format!("dead: {}", self.dead));
            }
            Cmd::Role(role) => {
                self.role = role;
                self.model = model_of(role);
                if let Some(s) = &self.session {
                    s.set_role(Some(role));
                }
                self.log.say("bot", &format!("now playing {} (model {:016x})", role.name(), self.model));
            }
            Cmd::Model(model) => {
                self.model = model;
                self.log.say("bot", &format!("now sending model {model:016x}"));
            }
            Cmd::Car(car) => {
                self.car = (car != 0).then_some(car);
                self.log.say("bot", &format!("car {car:016x}"));
            }
            Cmd::Mark(note) => {
                self.mark_id += 1;
                let id = self.mark_id;
                let note = clean_note(&note);
                let told = self.session.as_ref().is_some_and(|s| s.send_mark(id, &note));
                let shown = if note.is_empty() { "(no note)" } else { &note };
                self.log.say("mark", &format!("MARK #{id} by {} (here): {shown}{}", self.set.name, if told { "" } else { " [not connected: only in this log]" }));
            }
            Cmd::Teleport => {
                let mut far = self.pos;
                far[0] += 300.0;
                self.away = Some((now + AWAY, far));
                self.log.say("bot", "300 m away for 5 s");
            }
            Cmd::Insane => {
                self.insane = true;
                self.log.say("bot", "the next position is impossible (the game should drop it and count it)");
            }
            Cmd::Time(h, m) => {
                self.game_secs = f32::from(h) * 3600.0 + f32::from(m) * 60.0;
                let note = if self.set.host_port.is_some() { "" } else { " (sent only when hosting)" };
                self.log.say("bot", &format!("clock {h:02}:{m:02}{note}"));
            }
            Cmd::Aim(on) => {
                self.aiming = on.unwrap_or(!self.aiming);
                if self.aiming && self.weapon == 0 {
                    self.weapon = PISTOL;
                }
                self.log.say("bot", &format!("aiming: {} (weapon {:08x})", self.aiming, self.weapon));
            }
            Cmd::Roam(on) => {
                self.roam = on.unwrap_or(!self.roam);
                self.log.say("bot", &format!("free roam {}", self.roam));
            }
            Cmd::Suppressor(on) => {
                self.suppressed = on.unwrap_or(!self.suppressed);
                self.log.say("bot", &format!("suppressor {}", self.suppressed));
            }
            Cmd::Reload => {
                if self.weapon == 0 {
                    self.weapon = PISTOL;
                }
                self.reload_until = Some(now + Duration::from_secs(2));
                self.log.say("bot", "reload");
            }
            Cmd::Shoot(n) => {
                if self.weapon == 0 {
                    self.weapon = PISTOL;
                }
                self.reload_until = None;
                if self.suppressed {
                    self.quiet_shots = self.quiet_shots.saturating_add(n);
                } else {
                    self.shots = self.shots.saturating_add(n);
                }
                self.log.say("bot", &format!("{n} shot(s), suppressed {}", self.suppressed));
            }
            Cmd::Weapon(w) => {
                if self.weapon != w {
                    self.suppressed = false;
                    self.shots = 0;
                    self.quiet_shots = 0;
                    self.reload_until = None;
                }
                self.weapon = w;
                self.log.say("bot", &format!("holding {w:08x}"));
            }
            Cmd::Jump => {
                self.jump_until = Some(now + JUMP_FOR);
                self.log.say("bot", "jump");
            }
            Cmd::Wanted(n) => {
                self.wanted = n;
                self.log.say("bot", &format!("{n} police stars{}", if self.rules.shared_wanted { "" } else { " (shared wanted is off in the rules the bot knows)" }));
            }
            Cmd::Waypoint(w) => {
                self.waypoint = match w {
                    None => None,
                    Some(Some([x, y])) => Some([x, y, 0.0]),
                    Some(None) => self.anchor.as_ref().map(|a| [a.pos[0], a.pos[1] + 60.0, a.pos[2]]),
                };
                self.log.say("bot", &format!("waypoint {:?}", self.waypoint));
            }
            Cmd::Down(on) => {
                self.down = on.unwrap_or(!self.down);
                if self.down {
                    self.health = MAX_HEALTH / 2 + 10;
                    // With nobody to walk up to it, it goes down in reach.
                    if let Some(a) = self.anchor.as_ref().filter(|_| self.set.auto.is_some()) {
                        let (fx, fy) = forward(a.heading);
                        self.pos = [a.pos[0] + fx * 1.5, a.pos[1] + fy * 1.5, a.pos[2]];
                    }
                }
                self.log.say("team", &format!("down: {}{}", self.down, if self.down { " (revive it with the interact key, H)" } else { "" }));
            }
            Cmd::Health(h) => {
                self.health = h;
                self.log.say("bot", &format!("health {h} of {MAX_HEALTH}"));
            }
            Cmd::Hurt(n) => {
                let contact = coop_net::combat::Contact::Player {
                    amount: n, weapon: PISTOL, trace: coop_net::combat::Trace::Native,
                };
                let sent = self.session.as_ref().is_some_and(|s| combat_report(s, contact));
                self.log.say("team", &format!("hit you for {n}{}", if sent { " (counts only with friendly fire on)" } else { " [not connected]" }));
            }
            Cmd::Revive => {
                let sent = self.session.as_ref().is_some_and(|s| s.send_revive());
                self.log.say("team", &format!("revive sent{}", if sent { "" } else { " [not connected]" }));
            }
            Cmd::Money(n) => {
                let sent = self.session.as_ref().is_some_and(|s| s.send_payout(n));
                self.log.say("team", &format!("${n} sent{}", if sent { " (counts only with shared money on)" } else { " [not sent]" }));
            }
            Cmd::Rule(which, on) => {
                match which.as_str() {
                    "ff" => self.rules.friendly_fire = on,
                    "wanted" => self.rules.shared_wanted = on,
                    "revive" => self.rules.revive = on,
                    _ => self.rules.share_money = on,
                }
                let note = if self.set.host_port.is_some() { "" } else { " (the bot joined: the game's rules count; this only changes how the bot acts)" };
                self.log.say("bot", &format!("rules now {:?}{note}", self.rules));
            }
            Cmd::Tour(on) => {
                if on {
                    let steps = tour_steps(self.set.host_port.is_some(), self.set.auto.is_some());
                    let total: u64 = steps.iter().map(|s| s.secs).sum();
                    self.tour = Some((0, now));
                    self.log.say("tour", &format!("starting: {} steps, about {} s. Watch the bot; press the mark key (Home on VODKA) when something looks wrong", steps.len(), total));
                } else if self.tour.take().is_some() {
                    self.log.say("tour", "stopped");
                }
            }
            Cmd::Bring => self.ask(Ask::BringYou { pos: self.pos }, "come to the bot"),
            Cmd::Ping => {
                let (fx, fy) = forward(self.heading);
                let pos = [self.pos[0] + fx * PING_AHEAD, self.pos[1] + fy * PING_AHEAD, self.pos[2]];
                self.signal(Signal::Spot { pos }, &format!("pinged a spot {PING_AHEAD:.0} m ahead of the bot ({:.1}, {:.1}, {:.1})", pos[0], pos[1], pos[2]));
            }
            Cmd::Say(line) => {
                let text = LINES.get(usize::from(line)).copied().unwrap_or("?");
                self.signal(Signal::Line { line }, &format!("said \"{text}\""));
            }
            Cmd::Give(what) => self.give(what),
            Cmd::Wheel => self.ask(Ask::TakeWheel, "let the bot drive"),
            Cmd::Activity(a) => {
                self.activity = a;
                self.log.say("bot", &format!("now {}", activity::name(a)));
            }
            Cmd::Armour(n) => {
                self.armour = n;
                self.log.say("bot", &format!("armour {n} of {MAX_ARMOUR}"));
            }
            Cmd::Crowd(c) => self.crowd_command(c),
            Cmd::Cause(c) => {
                if self.set.host_port.is_some() {
                    self.log.say("world", "cause is the guest's: a host makes its own explosions and fires (it works only when the bot joins)");
                } else {
                    self.causes.push((now + CAUSE_AFTER, c));
                }
            }
            Cmd::Weather(w) => {
                self.weather = w;
                self.log.say("world", &format!("weather {}", w.map_or("not sent".to_owned(), |w| format!("{w:08x}"))));
            }
            Cmd::Rain(r) => {
                self.rain = r;
                let note = if self.set.host_port.is_some() { "" } else { " (sent only when hosting)" };
                self.log.say("world", &format!("rain {}{note}", r.map_or("not sent".to_owned(), |r| format!("{r:.2}"))));
            }
            Cmd::Wind(w) => {
                (self.wind, self.wind_dir) = w.map_or((None, None), |(speed, dir)| (Some(speed), dir));
                let note = if self.set.host_port.is_some() { "" } else { " (sent only when hosting)" };
                let what = match w {
                    None => "not sent".to_owned(),
                    Some((speed, Some(dir))) => format!("{speed:.1} m/s blowing to heading {dir:.0}"),
                    Some((speed, None)) => format!("{speed:.1} m/s"),
                };
                self.log.say("world", &format!("wind {what}{note}"));
            }
            Cmd::Mission(c) => self.mission_command(c),
            Cmd::Swim(how) => {
                self.swim = how;
                self.log.say("bot", ["out of the water", "swimming", "diving"][usize::from(how.min(2))]);
            }
            Cmd::Melee(on) => {
                self.melee = on.unwrap_or(!self.melee);
                self.log.say("bot", &format!("fighting hand to hand: {}", self.melee));
            }
            Cmd::SendLog(path) => self.send_log(path),
            Cmd::Rejoin => {
                self.close();
                self.log.say("net", "starting the link again");
                self.connect();
            }
            Cmd::Quit => {
                self.close();
                self.log.say("bot", "bye");
                return false;
            }
        }
        true
    }

    /// `--auto`: one look at how the run is going. `Some(code)` when the
    /// bot is done and should exit with it.
    fn auto_tick(&mut self, now: Instant) -> Option<i32> {
        let deadline = self.set.auto?;
        let connected = self.session.as_ref().is_some_and(|s| s.view().status == Status::Connected);
        if now.duration_since(self.started) >= deadline {
            let why = if self.auto.connected_at.is_none() { "the game never joined" } else { "the tour did not finish" };
            self.log.warn("auto", &format!("{why} in {} min: giving up", deadline.as_secs() / 60));
            self.command(Cmd::Quit, now);
            return Some(exit::TIMEOUT);
        }
        if !self.auto.toured {
            if connected {
                let at = *self.auto.connected_at.get_or_insert_with(|| {
                    self.log.say("auto", &format!("the game is here: the tour starts in {} s", AUTO_SETTLE.as_secs()));
                    now
                });
                if now.duration_since(at) >= AUTO_SETTLE && self.anchor.is_some() {
                    self.auto.toured = true;
                    self.command(Cmd::Tour(true), now);
                }
            } else {
                // Not there yet: a joining link gives up after a minute, so
                // it is started again until the game hosts.
                self.auto.connected_at = None;
                let closed = self.session.as_ref().is_none_or(|s| matches!(s.view().status, Status::Closed(_)));
                if closed && self.auto.last_try.is_none_or(|t| now.duration_since(t) >= AUTO_RETRY) {
                    self.auto.last_try = Some(now);
                    self.close();
                    self.connect();
                }
            }
            return None;
        }
        if self.tour.is_some() {
            if !connected && self.session.as_ref().is_some_and(|s| matches!(s.view().status, Status::Closed(_))) {
                self.log.warn("auto", "the link closed during the tour (did the game crash or leave?)");
                self.command(Cmd::Quit, now);
                return Some(exit::LOST);
            }
            return None;
        }
        if self.auto.over_at.is_none() && self.set.host_port.is_none() {
            match self.heard.save(&self.set.log_dir) {
                Ok(n) => self.log.say("auto", &format!("recorded {n} rounds of the host's street, for -AutoGuest")),
                Err(e) => self.log.warn("auto", &format!("could not keep the host's street: {e}")),
            }
            for (verdict, what) in self.heard.report() {
                self.log.say("auto", &format!("HEARD {verdict} {what}"));
            }
        }
        let over = *self.auto.over_at.get_or_insert(now);
        if now.duration_since(over) >= AUTO_LINGER {
            self.log.say("auto", "the tour is over: leaving");
            self.command(Cmd::Quit, now);
            return Some(exit::DONE);
        }
        None
    }

    fn status(&mut self) {
        let Some(s) = &self.session else {
            println!("status: no link (rejoin to try again)");
            return;
        };
        let view = s.view();
        let st = s.stats();
        let who = match &view.partner {
            Some(p) => format!("\"{}\" ({}) at {}, heard {:.1} s ago", p.name, p.role.map_or("?", Role::name), p.addr, p.heard_ago.as_secs_f32()),
            None => "nobody".to_owned(),
        };
        let rtt = st.rtt_avg_ms.map_or("-".to_owned(), |r| format!("{r:.1} ms"));
        let line = format!(
            "status: {:?} with {who} | round trip {rtt} | sent {} positions, {} lost on purpose, got {} | bot {} at ({:.1}, {:.1}, {:.1}) | lag {} ms, jitter {} ms, loss {}%",
            view.status, self.sent, self.dropped, st.states, self.mode.name(), self.pos[0], self.pos[1], self.pos[2], self.lag_ms, self.jitter_ms, self.loss_pct
        );
        let line = if self.crowd.on { format!("{line} | crowd {} ({} entities sent in {} rounds)", self.crowd.n, self.crowd.sent, self.crowd.round) } else { line };
        let line = match &self.mission {
            Some((h, name, _)) => format!("{line} | mission \"{name}\" ({h:#010x}), {} blips", self.mission_blips.len()),
            None => line,
        };
        self.log.info("status", &line);
        println!("{line}");
    }

    /// Notes what the host sends of its world.
    fn hear(&mut self, s: &Session, world: Option<WorldState>, now: Instant) {
        self.heard.ents(s.take_ents(), now);
        self.heard.props(s.take_props());
        self.heard.hazards(s.take_hazards());
        for line in self.heard.doors(s.take_doors()) {
            self.log.info("heard", &line);
        }
        if let Some(w) = world {
            self.heard.rain = w.rain;
            self.heard.wind = w.wind;
        }
        if now.duration_since(self.last_heard) >= heard::SAY_EVERY {
            self.last_heard = now;
            self.log.info("heard", &self.heard.line());
        }
    }

    /// One frame. `dt` is the time since the last one.
    fn tick(&mut self, now: Instant, dt: f32) {
        if let Some(until) = self.frozen_until {
            if now < until {
                return;
            }
            self.frozen_until = None;
            self.log.say("bot", "unfrozen");
        }
        self.tour_tick(now);
        let Some(s) = self.session.take() else { return };
        s.poll();
        self.drain(&s);
        self.bring_tick(&s, now);
        let view = s.view();
        if !s.hosting() {
            self.hear(&s, view.partner.as_ref().and_then(|p| p.world), now);
        }
        let stats = s.stats();

        match &view.status {
            Status::Closed(why) => {
                if !self.told_closed {
                    self.told_closed = true;
                    self.log.say("net", &format!("the link is closed ({why}): type rejoin to start it again"));
                }
                self.session = Some(s);
                return;
            }
            Status::Connected => {}
            _ => {
                if !self.told_waiting && self.set.host_port.is_some() {
                    self.told_waiting = true;
                    println!("waiting for the game to join...");
                }
            }
        }
        if let Some(id) = stats.session_id
            && view.status == Status::Connected
            && self.session_id != Some(id)
        {
            self.session_id = Some(id);
            self.log.say("net", &format!("connected, session {id:016x}"));
        }

        if let Some(p) = view.partner.as_ref().and_then(|p| p.state.clone()) {
            if self.anchor.is_none() {
                self.log.say("bot", &format!("got your position: ({:.1}, {:.1}, {:.1}); {} from here", p.pos[0], p.pos[1], p.pos[2], self.mode.name()));
            }
            if p.has(flags::DOWNED) && !self.anchor.as_ref().is_some_and(|a| a.has(flags::DOWNED)) {
                self.log.say("team", "you are DOWN: type revive to get up");
            }
            if p.wanted != self.anchor.as_ref().map_or(0, |a| a.wanted) {
                self.log.info("team", &format!("you have {} police stars", p.wanted));
            }
            if p.shots > 0 {
                self.log.debug("bot", &format!("you fired {} shot(s) at {:?}", p.shots, p.aim));
            }
            if let Some(v) = &p.vehicle
                && self.car != Some(v.model)
            {
                self.car = Some(v.model);
                self.log.info("bot", &format!("you are in {:016x}: drive mode will use it", v.model));
            }
            self.anchor = Some(p);
        }

        // The host's clock, about 30 times real time as the game runs it.
        self.game_secs = (self.game_secs + dt * 30.0).rem_euclid(86_400.0);
        if s.hosting() && now.duration_since(self.last_world) >= Duration::from_secs(1) {
            self.last_world = now;
            let t = self.game_secs as u32;
            s.send_world(&WorldState {
                hour: (t / 3600) as u8,
                minute: (t / 60 % 60) as u8,
                second: (t % 60) as u8,
                weather: self.weather.map(|w| (w, w, 1.0)),
                rules: self.rules,
                crowd: self.crowd.on || self.replay.is_some(),
                rain: self.rain,
                wind: self.wind,
                wind_dir: self.wind_dir,
                ..WorldState::default()
            });
        } else if !s.hosting()
            && let Some(r) = view.partner.as_ref().and_then(|p| p.world.as_ref()).map(|w| w.rules)
            && r != self.rules
        {
            self.rules = r;
            self.log.info("bot", &format!("the game's rules: {r:?}"));
        }

        let connected = view.status == Status::Connected;
        self.crowd_tick(&s, now, connected);
        self.replay_tick(&s, now, connected);
        self.mission_tick(&s, now, connected);
        self.props_tick(&s, now, connected);
        self.hazards_tick(&s, now, connected);
        self.doors_tick(&s, now, connected);
        self.causes_tick(&s, now, connected);
        self.send_log_tick(&s, now);
        s.end_quiet_log(LOG_QUIET);

        if now.duration_since(self.last_step) >= SEND_EVERY {
            let step_dt = now.duration_since(self.last_step).as_secs_f32().min(0.5);
            self.last_step = now;
            if let Some(state) = self.step(now, step_dt) {
                self.send(&s, state, now);
            }
        }
        while let Some((due, _)) = self.queue.front() {
            if *due > now {
                break;
            }
            let Some((_, state)) = self.queue.pop_front() else { break };
            if s.send_state(&state).is_some() {
                self.sent += 1;
            }
        }

        if let Some(offset) = stats.clock_offset_ms
            && self.last_offset.is_none_or(|t| now.duration_since(t) >= OFFSET_EVERY)
        {
            self.last_offset = Some(now);
            self.log.info(
                "clock",
                &format!(
                    "clock-offset offset_ms={offset} rtt_ms={:.1} session={:016x} (partner's clock minus this PC's)",
                    stats.clock_offset_rtt_ms.unwrap_or(0.0),
                    stats.session_id.unwrap_or(0)
                ),
            );
        }
        self.session = Some(s);
        if now.duration_since(self.last_status) >= STATUS_EVERY && view.status == Status::Connected {
            self.last_status = now;
            self.status();
        }
    }

    /// The tour's next step, when it is due: its commands, a mark in both
    /// logs, and what to look for.
    fn tour_tick(&mut self, now: Instant) {
        let Some((i, due)) = self.tour else { return };
        if now < due {
            return;
        }
        let steps = tour_steps(self.set.host_port.is_some(), self.set.auto.is_some());
        let Some(step) = steps.get(i) else {
            self.tour = None;
            self.log.say("tour", "over");
            return;
        };
        for line in step.cmds {
            match parse_cmd(line) {
                Ok(cmd) => {
                    self.command(cmd, now);
                }
                Err(e) => self.log.warn("tour", &format!("step {:?}: {e}", step.name)),
            }
        }
        self.command(Cmd::Mark(format!("tour {}/{}: {}", i + 1, steps.len(), step.name)), now);
        self.log.say("tour", &format!("{}/{} {} ({} s): {}", i + 1, steps.len(), step.name.to_uppercase(), step.secs, step.see));
        self.tour = Some((i + 1, now + Duration::from_secs(step.secs)));
    }

    /// Queues a state to send, after any lag; or drops it on purpose.
    fn send(&mut self, s: &Session, state: PlayerState, now: Instant) {
        if self.quiet_until.is_some_and(|t| now < t) {
            return;
        }
        if self.quiet_until.take().is_some() {
            self.log.say("bot", "sending positions again");
        }
        if self.insane {
            self.insane = false;
            let bad = PlayerState { pos: [1.0e9, 0.0, 0.0], ..state };
            if s.send_state(&bad).is_some() {
                self.sent += 1;
            }
            return;
        }
        if self.loss_pct > 0 && self.random() % 100 < self.loss_pct {
            self.dropped += 1;
            return;
        }
        let extra = if self.jitter_ms > 0 { self.random() % (self.jitter_ms + 1) } else { 0 };
        self.queue.push_back((now + Duration::from_millis(u64::from(self.lag_ms + extra)), state));
    }

    /// Moves the bot and gives the state to send, once it knows where the
    /// player is.
    fn step(&mut self, now: Instant, dt: f32) -> Option<PlayerState> {
        let a = self.anchor.clone()?;
        if !self.placed {
            self.placed = true;
            let (fx, fy) = forward(a.heading);
            self.pos = [a.pos[0] - fx * 3.0, a.pos[1] - fy * 3.0, a.pos[2]];
            self.heading = a.heading;
            self.still_at = Some(self.pos);
        }
        let mut vehicle = None;
        let before = self.pos;

        if let Some((until, far)) = self.away {
            if now < until {
                self.pos = far;
                self.vel = [0.0; 3];
                return Some(self.state(None, now));
            }
            self.away = None;
            self.log.say("bot", "back from far away");
        }

        match self.mode {
            Mode::Follow => {
                let (fx, fy) = forward(a.heading);
                let target = [a.pos[0] - fx * 3.0, a.pos[1] - fy * 3.0, a.pos[2]];
                let d = dist2(self.pos, target);
                if d > CATCH_UP {
                    self.log.info("bot", &format!("{d:.0} m behind: jumping to you"));
                    self.pos = target;
                } else if d > 0.3 {
                    let speed = (d * 2.0).min(7.0);
                    let step = (speed * dt).min(d);
                    self.pos[0] += (target[0] - self.pos[0]) / d * step;
                    self.pos[1] += (target[1] - self.pos[1]) / d * step;
                }
                self.pos[2] = a.pos[2];
                let (dx, dy) = (a.pos[0] - self.pos[0], a.pos[1] - self.pos[1]);
                if dx.abs() + dy.abs() > 0.1 {
                    self.heading = heading_of(dx, dy);
                }
            }
            Mode::Circle => self.circle(a.pos, 5.0, 2.0, dt),
            Mode::Drive => {
                let centre = *self.centre.get_or_insert(a.pos);
                match self.car {
                    Some(model) => {
                        let (radius, speed) = if self.drive_fast { (120.0, 35.0) } else { (20.0, 12.0) };
                        self.circle(centre, radius, speed, dt);
                        // Its velocity along the circle, as a real car's state has.
                        let (fx, fy) = forward(self.heading);
                        // Engine running, driver's door shut, a light dent.
                        vehicle = Some(Vehicle { instance: 1, entering: false, plate: None, model, seat: -1, pos: self.pos, rot: [0.0, 0.0, self.heading], vel: [fx * speed, fy * speed, 0.0], doors: 0, engine: true, body: Some(0.9), siren: false });
                    }
                    None => {
                        if !self.told_no_car {
                            self.told_no_car = true;
                            self.log.say("bot", "drive needs a car: get in one in the game once (the bot remembers it), or type car HEX. Walking circles until then.");
                        }
                        self.circle(a.pos, 5.0, 2.0, dt);
                    }
                }
            }
            Mode::Mirror => {
                // Four metres to the player's right.
                let (fx, fy) = forward(a.heading);
                self.pos = [a.pos[0] + fy * 4.0, a.pos[1] - fx * 4.0, a.pos[2]];
                self.heading = a.heading;
                vehicle = a.vehicle.as_ref().map(|v| {
                    let (fx, fy) = forward(v.rot[2]);
                    let pos = [v.pos[0] + fy * 4.0, v.pos[1] - fx * 4.0, v.pos[2]];
                    Vehicle { pos, ..v.clone() }
                });
                if let Some(v) = &vehicle {
                    self.pos = v.pos;
                }
            }
            Mode::Ride => match a.vehicle.as_ref().filter(|v| !v.entering && v.seat == -1) {
                // Beside the player, in their car.
                Some(v) => {
                    self.pos = v.pos;
                    self.heading = v.rot[2];
                    vehicle = Some(Vehicle { seat: 0, doors: 0, engine: false, body: None, siren: false, ..v.clone() });
                }
                None => {
                    let (fx, fy) = forward(a.heading);
                    self.pos = [a.pos[0] + fy * 1.5, a.pos[1] - fx * 1.5, a.pos[2]];
                    self.heading = a.heading;
                }
            },
            Mode::Still => {
                self.pos = *self.still_at.get_or_insert(self.pos);
            }
        }
        if self.down || self.dead {
            // Down or dead where it fell.
            self.pos = before;
            vehicle = None;
        }
        if dt > 0.0 {
            self.vel = [(self.pos[0] - before[0]) / dt, (self.pos[1] - before[1]) / dt, 0.0];
            if self.vel[0].hypot(self.vel[1]) > 100.0 {
                self.vel = [0.0; 3];
            }
        }
        if let Some(v) = &mut vehicle {
            v.vel = self.vel;
        }
        Some(self.state(vehicle, now))
    }

    /// Counter-clockwise round `centre`.
    fn circle(&mut self, centre: [f32; 3], radius: f32, speed: f32, dt: f32) {
        self.angle = (self.angle + speed / radius * dt).rem_euclid(std::f32::consts::TAU);
        let (c, s) = (self.angle.cos(), self.angle.sin());
        self.pos = [centre[0] + radius * c, centre[1] + radius * s, centre[2]];
        // The tangent is (-sin, cos).
        self.heading = heading_of(-s, c);
    }

    /// What goes out: where it is, and what it does. Shots are sent once.
    fn state(&mut self, vehicle: Option<Vehicle>, now: Instant) -> PlayerState {
        let mut f = 0;
        let on_foot = vehicle.is_none();
        if on_foot {
            f |= gait_flag(self.vel[0].hypot(self.vel[1]));
        }
        if self.jump_until.is_some_and(|t| now < t) {
            f |= flags::JUMPING;
        } else {
            self.jump_until = None;
        }
        let shots = std::mem::take(&mut self.shots);
        let quiet_shots = std::mem::take(&mut self.quiet_shots);
        if self.reload_until.is_some_and(|until| now < until) {
            f |= flags::RELOADING;
        }
        if self.aiming {
            f |= flags::AIMING;
        }
        if shots > 0 || quiet_shots > 0 {
            f |= flags::SHOOTING;
        }
        if self.down {
            f |= flags::DOWNED;
        }
        if on_foot && self.swim > 0 {
            // Swimming, not walking.
            f &= !(flags::WALKING | flags::RUNNING | flags::SPRINTING);
            f |= flags::SWIMMING;
            if self.swim > 1 {
                f |= flags::DIVING;
            }
        }
        if on_foot && self.melee {
            f |= flags::MELEE;
        }
        // Ten metres ahead, at chest height.
        let (fx, fy) = forward(self.heading);
        let aim = (self.aiming || shots > 0 || quiet_shots > 0).then(|| [self.pos[0] + fx * 10.0, self.pos[1] + fy * 10.0, self.pos[2] + 0.5]);
        PlayerState {
            pos: self.pos,
            vel: if self.down { [0.0; 3] } else { self.vel },
            heading: self.heading,
            model: self.model,
            vehicle,
            parked: None,
            scene: self.scene,
            dead: self.dead,
            flags: f,
            weapon: self.weapon,
            suppressed: self.suppressed,
            quiet_shots,
            aim,
            shots,
            health: if self.dead { 0 } else { self.health },
            max_health: MAX_HEALTH,
            wanted: self.wanted,
            waypoint: self.waypoint,
            activity: self.activity,
            roam: if self.roam { 1023 } else { 0 },
            loot: None,
            armour: if self.dead { 0 } else { self.armour },
        }
    }
}

// ---------------------------------------------------------------- start

const USAGE: &str = "\
bc_coop_bot: a fake second player for testing bc_coop alone.

  bc_coop_bot join [ADDRESS]   the game hosts; the bot joins (default 127.0.0.1:30140)
  bc_coop_bot host [PORT]      the bot hosts (default port 30140); the game joins 127.0.0.1

options:
  --role jason|lucia        who the bot plays (default lucia)
  --name NAME               its name (default \"<role> bot\")
  --code CODE               the session code, if the host has one
  --mode follow|circle|drive|mirror|still   how it moves (default follow)
  --car HEX                 the car drive mode uses (default: the last one you were in)
  --time HH:MM              when hosting: the game clock it starts at (default 12:00)
  --crowd N                 when hosting: send N (1 to 48) fake people and cars as the host's street
  --door HEX,X,Y,Z          hosting: the door the tour opens (a real one of the map)
  --log DIR                 where its log goes (default bot-logs, beside where it runs)
  --auto MINUTES            nobody at the keyboard: wait for the game, run the tour, quit
                            (exit 0 done, 3 link lost during it, 4 no game or not done in time)
  --punch IP                no port forwarding: hosting, punch towards IP (the game joins from
                            port 30140); joining, join from port 30140 (the host punches it) and,
                            with no ADDRESS, join IP";

fn parse_addr(text: &str) -> Result<SocketAddr, String> {
    let t = text.trim();
    if let Ok(a) = t.parse::<SocketAddr>() {
        return Ok(a);
    }
    if let Ok(ip) = t.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, DEFAULT_PORT));
    }
    let with_port = if t.contains(':') { t.to_owned() } else { format!("{t}:{DEFAULT_PORT}") };
    with_port.to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or_else(|| format!("\"{t}\" is not an address"))
}

fn parse_args(args: &[String]) -> Result<Settings, String> {
    let mut it = args.iter();
    let verb = it.next().ok_or("join or host?")?;
    let hosting = match verb.as_str() {
        "join" => false,
        "host" => true,
        "help" | "-h" | "--help" => return Err(String::new()),
        other => return Err(format!("\"{other}\": join or host")),
    };
    let mut set = Settings {
        host_port: hosting.then_some(DEFAULT_PORT),
        target: SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT)),
        name: String::new(),
        role: Role::Lucia,
        code: String::new(),
        mode: Mode::Follow,
        car: None,
        time: (12, 0),
        log_dir: PathBuf::from("bot-logs"),
        door: None,
        punch: None,
        crowd: None,
        auto: None,
    };
    let mut target_given = false;
    while let Some(arg) = it.next() {
        let mut value = || it.next().cloned().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--role" => set.role = Role::parse(&value()?).ok_or("--role jason or lucia")?,
            "--name" => set.name = value()?,
            "--code" => set.code = clean_code(&value()?),
            "--mode" => set.mode = Mode::parse(&value()?).ok_or("--mode follow, circle, drive, mirror or still")?,
            "--car" => set.car = Some(parse_hex(&value()?).ok_or("--car needs a hex hash")?),
            "--door" => set.door = Some(parse_door(&value()?).ok_or("--door needs HEX,X,Y,Z")?),
            "--time" => set.time = parse_time(&value()?).ok_or("--time HH:MM")?,
            "--log" => set.log_dir = PathBuf::from(value()?),
            "--crowd" => {
                let v = value()?;
                let n = v.trim().parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(|| format!("--crowd needs a number from 1 to {}, not \"{v}\"", crowd::MAX))?;
                set.crowd = Some(n.min(crowd::MAX));
            }
            "--auto" => {
                let v = value()?;
                let mins = v.trim().parse::<u64>().ok().filter(|n| (1..=120).contains(n)).ok_or_else(|| format!("--auto needs minutes, 1 to 120, not \"{v}\""))?;
                set.auto = Some(Duration::from_secs(mins * 60));
            }
            "--punch" => {
                let v = value()?;
                set.punch = Some(v.trim().parse::<IpAddr>().map_err(|_| format!("--punch needs an IP address, not \"{v}\""))?);
            }
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other if hosting => set.host_port = Some(other.parse::<u16>().map_err(|_| format!("\"{other}\" is not a port"))?),
            other => {
                set.target = parse_addr(other)?;
                target_given = true;
            }
        }
    }
    if let Some(ip) = set.punch
        && !hosting
        && !target_given
    {
        set.target = SocketAddr::new(ip, DEFAULT_PORT);
    }
    if set.crowd.is_some() && !hosting {
        return Err("--crowd works only with host: the crowd is the host's street".into());
    }
    if set.name.is_empty() {
        set.name = format!("{} bot", set.role.name());
    }
    set.name = clean_name(&set.name);
    Ok(set)
}

fn combat_report(s: &Session, contact: coop_net::combat::Contact) -> bool {
    let Some(snapshot) = s.view().partner.and_then(|p| p.state_seq) else { return false };
    s.send_combat(coop_net::combat::Combat { snapshot, wall: coop_net::wall_ms(), contact })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let set = match parse_args(&args) {
        Ok(s) => s,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("{e}\n");
            }
            eprintln!("{USAGE}");
            std::process::exit(if e.is_empty() { 0 } else { 2 });
        }
    };

    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let mut bot = Bot::new(set);
    if let Some(p) = &bot.log.path {
        println!("log: {}", p.display());
    }
    println!("type help for commands, quit to leave");
    let mut last = Instant::now();
    loop {
        let now = Instant::now();
        while let Ok(line) = rx.try_recv() {
            if line.trim().is_empty() {
                continue;
            }
            match parse_cmd(&line) {
                Ok(cmd) => {
                    if !bot.command(cmd, now) {
                        return;
                    }
                }
                Err(e) => println!("{e}"),
            }
        }
        bot.tick(now, now.duration_since(last).as_secs_f32().min(0.5));
        if let Some(code) = bot.auto_tick(now) {
            std::process::exit(code);
        }
        last = now;
        let spent = now.elapsed();
        if spent < TICK {
            std::thread::sleep(TICK - spent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_match_the_game() {
        let (x, y) = forward(0.0);
        assert!(x.abs() < 1e-6 && (y - 1.0).abs() < 1e-6, "0 is north");
        let (x, y) = forward(90.0);
        assert!((x + 1.0).abs() < 1e-6 && y.abs() < 1e-6, "90 is west");
        for h in [0.0, 45.0, 90.0, 180.0, 270.0, 359.0] {
            let (x, y) = forward(h);
            assert!((heading_of(x, y) - h).abs() < 1e-3, "{h}");
        }
    }

    #[test]
    fn commands_parse() {
        assert_eq!(parse_cmd("lag 200"), Ok(Cmd::Lag(200)));
        assert_eq!(parse_cmd(" LOSS 150 "), Ok(Cmd::Loss(100)));
        assert_eq!(parse_cmd("circle"), Ok(Cmd::Mode(Mode::Circle)));
        assert_eq!(parse_cmd("scene"), Ok(Cmd::Scene(None)));
        assert_eq!(parse_cmd("dead off"), Ok(Cmd::Dead(Some(false))));
        assert_eq!(parse_cmd("role jason"), Ok(Cmd::Role(Role::Jason)));
        assert_eq!(parse_cmd("model 0x6b13_b6b4_3f95_9856"), Ok(Cmd::Model(LUCIA)));
        assert_eq!(parse_cmd("mark car vanished"), Ok(Cmd::Mark("car vanished".into())));
        assert_eq!(parse_cmd("time 21:30"), Ok(Cmd::Time(21, 30)));
        assert!(parse_cmd("time 25:00").is_err());
        assert!(parse_cmd("freeze").is_err());
        assert!(parse_cmd("fly").is_err());
    }

    #[test]
    fn coop_commands_parse() {
        assert_eq!(parse_cmd("ride"), Ok(Cmd::Mode(Mode::Ride)));
        assert_eq!(parse_cmd("aim on"), Ok(Cmd::Aim(Some(true))));
        assert_eq!(parse_cmd("shoot"), Ok(Cmd::Shoot(1)));
        assert_eq!(parse_cmd("shoot 99"), Ok(Cmd::Shoot(30)));
        assert_eq!(parse_cmd("weapon"), Ok(Cmd::Weapon(PISTOL)));
        assert_eq!(parse_cmd("wanted 9"), Ok(Cmd::Wanted(5)));
        assert_eq!(parse_cmd("waypoint"), Ok(Cmd::Waypoint(Some(None))));
        assert_eq!(parse_cmd("waypoint 10 -20.5"), Ok(Cmd::Waypoint(Some(Some([10.0, -20.5])))));
        assert_eq!(parse_cmd("waypoint off"), Ok(Cmd::Waypoint(None)));
        assert!(parse_cmd("waypoint here").is_err());
        assert_eq!(parse_cmd("hurt 40"), Ok(Cmd::Hurt(40)));
        assert_eq!(parse_cmd("money 500"), Ok(Cmd::Money(500)));
        assert_eq!(parse_cmd("rule ff on"), Ok(Cmd::Rule("ff".into(), true)));
        assert!(parse_cmd("rule speed on").is_err());
        assert!(parse_cmd("rule ff").is_err());
        assert_eq!(parse_cmd("tour"), Ok(Cmd::Tour(true)));
        assert_eq!(parse_cmd("tour off"), Ok(Cmd::Tour(false)));
    }

    #[test]
    fn every_tour_step_is_a_command_the_bot_knows() {
        for step in TOUR.iter().chain(CROWD_TOUR).chain(GUEST_TOUR) {
            for line in step.cmds {
                assert!(parse_cmd(line).is_ok(), "step {:?}: {line:?}", step.name);
            }
        }
    }

    #[test]
    fn the_tour_runs_its_steps_in_order() {
        let mut bot = Bot::new_offline(settings("tour"));
        let now = Instant::now();
        bot.command(Cmd::Tour(true), now);
        bot.tour_tick(now);
        assert_eq!(bot.mode, Mode::Follow);
        assert_eq!(bot.tour.map(|(i, _)| i), Some(1));
        bot.tour_tick(now);
        assert_eq!(bot.tour.map(|(i, _)| i), Some(1), "not due yet");
        let mut t = now;
        for _ in 1..tour_steps(false, false).len() {
            t += Duration::from_secs(60);
            bot.tour_tick(t);
        }
        assert_eq!(bot.mode, Mode::Follow, "the last step follows again");
        bot.tour_tick(t + Duration::from_secs(60));
        assert!(bot.tour.is_none(), "over");
    }

    #[test]
    fn free_roam_bot_can_simulate_mismatched_settings() {
        let mut bot = Bot::new_offline(settings("roam"));
        let now = Instant::now();
        for (command, expected) in [("roam on", 1023), ("roam off", 0)] {
            bot.command(parse_cmd(command).unwrap(), now);
            assert_eq!(bot.state(None, now).roam, expected);
        }
    }

    #[test]
    fn bot_can_exercise_weapon_replication_without_a_second_game() {
        let mut bot = Bot::new_offline(settings("weapons"));
        let now = Instant::now();
        for input in ["suppressor on", "shoot 3"] {
            bot.command(parse_cmd(input).unwrap(), now);
        }
        let s = bot.state(None, now);
        assert_eq!((s.suppressed, s.shots, s.quiet_shots), (true, 0, 3));
        assert!(s.has(flags::SHOOTING) && s.aim.is_some());
        bot.command(parse_cmd("reload").unwrap(), now);
        let s = bot.state(None, now);
        assert_eq!(s.quiet_shots, 0);
        assert!(s.has(flags::RELOADING));
        assert!(!bot.state(None, now + Duration::from_secs(2)).has(flags::RELOADING));
    }

    #[test]
    fn the_state_says_what_the_bot_does() {
        let mut bot = Bot::new_offline(settings("state"));
        let now = Instant::now();
        bot.vel = [0.0, 6.0, 0.0];
        assert!(bot.state(None, now).has(flags::SPRINTING));
        bot.vel = [0.0, 1.0, 0.0];
        assert!(bot.state(None, now).has(flags::WALKING));
        bot.command(Cmd::Shoot(3), now);
        let s = bot.state(None, now);
        assert_eq!(s.shots, 3);
        assert!(s.has(flags::SHOOTING) && s.aim.is_some() && s.weapon == PISTOL);
        assert_eq!(bot.state(None, now).shots, 0, "shots go out once");
        bot.command(Cmd::Down(Some(true)), now);
        let s = bot.state(None, now);
        assert!(s.has(flags::DOWNED) && s.vel == [0.0; 3]);
        bot.command(Cmd::Wanted(2), now);
        assert_eq!(bot.state(None, now).wanted, 2);
        bot.command(Cmd::Down(Some(false)), now);
        bot.command(Cmd::Swim(2), now);
        bot.command(Cmd::Melee(Some(true)), now);
        let s = bot.state(None, now);
        assert!(s.has(flags::SWIMMING) && s.has(flags::DIVING) && s.has(flags::MELEE) && !s.has(flags::WALKING), "{:#x}", s.flags);
        bot.command(Cmd::Swim(0), now);
        bot.command(Cmd::Melee(None), now);
        let s = bot.state(None, now);
        assert!(!s.has(flags::SWIMMING) && !s.has(flags::DIVING) && !s.has(flags::MELEE));
        assert!(bot.state(None, now).is_sane());
    }

    #[test]
    fn arguments_parse() {
        let a = |s: &str| parse_args(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
        let s = a("join").unwrap();
        assert_eq!((s.host_port, s.target.port(), s.role, s.name.as_str()), (None, DEFAULT_PORT, Role::Lucia, "Lucia bot"));
        let s = a("join 192.168.1.20 --role jason --mode circle").unwrap();
        assert_eq!((s.target.to_string().as_str(), s.role, s.mode), ("192.168.1.20:30140", Role::Jason, Mode::Circle));
        let s = a("host 31000 --time 06:15").unwrap();
        assert_eq!((s.host_port, s.time), (Some(31000), (6, 15)));
        assert!(a("join --mode fly").is_err());
        assert!(a("watch").is_err());
    }

    #[test]
    fn log_times_are_right() {
        assert_eq!(utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(utc(1_765_673_412_345), "2025-12-14T00:50:12.345Z");
    }

    fn settings(dir: &str) -> Settings {
        Settings {
            host_port: None,
            target: SocketAddr::from(([127, 0, 0, 1], 0)),
            name: "Lucia bot".into(),
            role: Role::Lucia,
            code: String::new(),
            mode: Mode::Follow,
            car: None,
            door: None,
            time: (12, 0),
            log_dir: std::env::temp_dir().join(format!("bc_coop_bot-test-{dir}-{}", std::process::id())),
            punch: None,
            crowd: None,
            auto: None,
        }
    }

    fn quick() -> Timing {
        Timing { peer_timeout: Duration::from_millis(400), give_up: Duration::from_secs(5), hello_every: Duration::from_millis(50), ping_every: Duration::from_millis(100), rejoin_after: Duration::from_millis(100), ..Timing::default() }
    }

    #[test]
    fn the_tour_is_what_the_mods_autotest_expects() {
        // mods/bc_coop/src/autotest.rs `EXPECTED`: change both together.
        let names: Vec<&str> = tour_steps(false, true).iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            [
                "walking", "running", "jumping", "aiming", "shooting", "hurt", "wanted", "wanted gone", "waypoint", "down", "riding", "quick line", "ping", "gift", "bring", "fast car",
                "loading screen", "swimming", "diving", "melee", "mission", "free roam", "boom ask", "fire ask", "done",
            ]
        );
        // And `GUEST_EXPECTED`, when the bot hosts.
        let names: Vec<&str> = tour_steps(true, true).iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            [
                "crowd", "crowd dead", "crowd police", "mission start", "mission passed", "mission again", "mission failed", "explosion", "pickup", "crowd shooting", "car detail", "cowering", "fire", "door",
                "weather", "crowd off", "street", "done",
            ]
        );
    }

    #[test]
    fn world_commands_parse() {
        assert_eq!(parse_cmd("cause boom"), Ok(Cmd::Cause(CauseCmd::Boom(None))));
        assert_eq!(parse_cmd("cause boom 2"), Ok(Cmd::Cause(CauseCmd::Boom(Some(2)))));
        assert!(parse_cmd("cause boom 300").is_err());
        assert_eq!(parse_cmd("cause fire"), Ok(Cmd::Cause(CauseCmd::Fire)));
        assert!(parse_cmd("cause flood").is_err());
        assert!(parse_cmd("cause").is_err());
        assert_eq!(parse_cmd("rain 0.8"), Ok(Cmd::Rain(Some(0.8))));
        assert_eq!(parse_cmd("weather rain"), Ok(Cmd::Weather(Some(RAIN_WEATHER))));
        assert_eq!(parse_cmd("weather off"), Ok(Cmd::Weather(None)));
        assert_eq!(parse_door("00000000000000ff,-1.5,2,3.25"), Some((0xff, [-1.5, 2.0, 3.25])));
        assert_eq!(parse_door("0,1,2,3"), None);
        assert_eq!(parse_door("ff,1,2"), None);
        assert_eq!(parse_cmd("rain off"), Ok(Cmd::Rain(None)));
        assert!(parse_cmd("rain 2").is_err());
        assert_eq!(parse_cmd("wind 12 90"), Ok(Cmd::Wind(Some((12.0, Some(90.0))))));
        assert_eq!(parse_cmd("wind 3"), Ok(Cmd::Wind(Some((3.0, None)))));
        assert_eq!(parse_cmd("wind off"), Ok(Cmd::Wind(None)));
        assert!(parse_cmd("wind 500").is_err());
        assert!(parse_cmd("wind 5 north").is_err());
        assert_eq!(parse_cmd("crowd shoot"), Ok(Cmd::Crowd(CrowdCmd::Shoot)));
        assert_eq!(parse_cmd("crowd lights"), Ok(Cmd::Crowd(CrowdCmd::Lights)));
        assert_eq!(parse_cmd("crowd phone"), Ok(Cmd::Crowd(CrowdCmd::Phone)));
        assert_eq!(parse_cmd("crowd cower"), Ok(Cmd::Crowd(CrowdCmd::Cower)));
        assert_eq!(parse_cmd("crowd fire"), Ok(Cmd::Crowd(CrowdCmd::Fire)));
        assert_eq!(parse_cmd("crowd door"), Ok(Cmd::Crowd(CrowdCmd::Door(None))));
        assert_eq!(parse_cmd("crowd door 0xd00d"), Ok(Cmd::Crowd(CrowdCmd::Door(Some(0xd00d)))));
        assert_eq!(parse_cmd("crowd car 0xabcd"), Ok(Cmd::Crowd(CrowdCmd::Car(0xabcd))), "crowd car still names the model");
    }

    #[test]
    fn the_bots_own_world_changes_are_away_from_the_player() {
        // Behind the player (south): the spot is farther south.
        let at = away_from([0.0, -3.0, 5.0], [0.0, 0.0, 6.0], 12.0);
        assert_eq!(at, [0.0, -15.0, 5.0]);
        assert!((dist2(at, [0.0, 0.0, 6.0]) - 15.0).abs() < 1e-4);
        // On the same spot: north of the bot.
        assert_eq!(away_from([1.0, 1.0, 0.0], [1.0, 1.0, 0.0], 8.0), [1.0, 9.0, 0.0]);
    }

    #[test]
    fn auto_reads_its_minutes() {
        let a = |s: &str| parse_args(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
        assert_eq!(a("join --auto 20").unwrap().auto, Some(Duration::from_secs(1200)));
        assert_eq!(a("join").unwrap().auto, None);
        assert!(a("join --auto 0").is_err());
        assert!(a("join --auto soon").is_err());
    }

    #[test]
    fn team_commands_parse() {
        assert_eq!(parse_cmd("bring"), Ok(Cmd::Bring));
        assert_eq!(parse_cmd("ping"), Ok(Cmd::Ping));
        assert_eq!(parse_cmd("say 4"), Ok(Cmd::Say(4)));
        assert!(parse_cmd(&format!("say {}", LINES.len())).is_err());
        assert!(parse_cmd("say hi").is_err());
        assert_eq!(parse_cmd("give health 50"), Ok(Cmd::Give(GiveWhat::Health(50))));
        assert_eq!(parse_cmd("give armor 25"), Ok(Cmd::Give(GiveWhat::Armour(25))));
        assert_eq!(parse_cmd("give ammo"), Ok(Cmd::Give(GiveWhat::Ammo(GIFT_AMMO))));
        assert_eq!(parse_cmd("give ammo 90"), Ok(Cmd::Give(GiveWhat::Ammo(90))));
        assert_eq!(parse_cmd("give weapon"), Ok(Cmd::Give(GiveWhat::Weapon)));
        assert!(parse_cmd("give health").is_err());
        assert!(parse_cmd("give health 0").is_err());
        assert!(parse_cmd("give cake 5").is_err());
        assert_eq!(parse_cmd("wheel"), Ok(Cmd::Wheel));
        assert_eq!(parse_cmd("activity mission"), Ok(Cmd::Activity(activity::MISSION)));
        assert_eq!(parse_cmd("activity free"), Ok(Cmd::Activity(activity::FREE)));
        assert_eq!(parse_cmd("activity loading"), Ok(Cmd::Activity(activity::LOADING)));
        assert!(parse_cmd("activity dancing").is_err());
        assert_eq!(parse_cmd("armour 250"), Ok(Cmd::Armour(MAX_ARMOUR)));
    }

    #[test]
    fn compass_points_match_the_game_axes() {
        assert_eq!(compass(0.0, 5.0), "north");
        assert_eq!(compass(5.0, 0.0), "east");
        assert_eq!(compass(-5.0, -5.0), "south-west");
        assert_eq!(compass(-5.0, 0.1), "west");
        assert_eq!(compass(1.0, -1.0), "south-east");
    }

    #[test]
    fn punch_arguments_parse() {
        let a = |s: &str| parse_args(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
        let s = a("host --punch 203.0.113.7").unwrap();
        assert_eq!((s.host_port, s.punch), (Some(DEFAULT_PORT), Some("203.0.113.7".parse().unwrap())));
        let s = a("join --punch 203.0.113.7").unwrap();
        assert_eq!(s.target.to_string(), "203.0.113.7:30140");
        let s = a("join 198.51.100.2:31000 --punch 198.51.100.2").unwrap();
        assert_eq!(s.target.to_string(), "198.51.100.2:31000");
        assert!(a("join --punch nowhere").is_err());
    }

    #[test]
    fn the_bot_answers_asks_and_takes_signals_and_gifts() {
        let host = Session::host_on(0, Me { name: "Jason".into(), role: Some(Role::Jason), code: String::new(), version: String::new() }, quick(), Drive::Thread).unwrap();
        let mut set = settings("team");
        set.target = SocketAddr::from(([127, 0, 0, 1], host.port()));
        let dir = set.log_dir.clone();
        let mut bot = Bot::new(set);
        let at = [100.0, 200.0, 10.0];
        assert!(run(&mut bot, &host, at, |h, _| h.view().partner.is_some_and(|p| p.state.is_some())));

        bot.command(Cmd::Health(100), Instant::now());
        assert!(host.send_give(Gift::Health { amount: 50 }));
        assert!(host.send_signal(Signal::Line { line: 4 }));
        assert!(host.send_signal(Signal::Spot { pos: [100.0, 260.0, 10.0] }));
        let wheel = host.send_ask(Ask::TakeWheel).unwrap();
        let yes = |ev: &Vec<Event>, id| ev.contains(&Event::Answered { to: id, yes: true });
        assert!(run(&mut bot, &host, at, |_, ev| yes(ev, wheel)), "the bot never let the player drive");
        assert_eq!(bot.health, 150);

        // Come to me: a yes after a moment, and the bot is there.
        let spot = [150.0, 250.0, 12.0];
        let bring = host.send_ask(Ask::BringYou { pos: spot }).unwrap();
        bot.command(Cmd::Mode(Mode::Still), Instant::now());
        let asked_at = Instant::now();
        assert!(run(&mut bot, &host, at, |_, ev| yes(ev, bring)), "the bot never came");
        assert!(asked_at.elapsed() >= BRING_AFTER - Duration::from_millis(100));
        assert!(dist2(bot.pos, spot) < 0.1, "{:?}", bot.pos);

        // The bot's own: an ask, a line, a gift and an activity reach the host.
        bot.command(Cmd::Activity(activity::MISSION), Instant::now());
        bot.command(Cmd::Bring, Instant::now());
        bot.command(Cmd::Say(1), Instant::now());
        bot.command(Cmd::Give(GiveWhat::Armour(30)), Instant::now());
        let all = run(&mut bot, &host, at, |h, ev| {
            ev.iter().any(|e| matches!(e, Event::Asked { ask: Ask::BringYou { .. }, .. }))
                && ev.contains(&Event::Signal(Signal::Line { line: 1 }))
                && ev.contains(&Event::Gift(Gift::Armour { amount: 30 }))
                && h.view().partner.and_then(|p| p.state).is_some_and(|s| s.activity == activity::MISSION)
        });
        assert!(all, "the host did not get everything the bot sent");

        bot.command(Cmd::Quit, Instant::now());
        let log = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("you say: \"On my way\""), "{text}");
        assert!(text.contains("m north of the bot"), "{text}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Runs the bot against a host that stands at `at`, until `done` or 5 s.
    fn run(bot: &mut Bot, host: &Session, at: [f32; 3], mut done: impl FnMut(&Session, &mut Vec<Event>) -> bool) -> bool {
        let start = Instant::now();
        let mut last = start;
        let mut events = Vec::new();
        let me = PlayerState { pos: at, heading: 0.0, model: JASON, ..Default::default() };
        while start.elapsed() < Duration::from_secs(5) {
            host.send_state(&me);
            let now = Instant::now();
            bot.tick(now, now.duration_since(last).as_secs_f32());
            last = now;
            events.extend(host.events());
            if done(host, &mut events) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn the_bot_joins_and_follows_the_player() {
        let host = Session::host_on(0, Me { name: "Jason".into(), role: Some(Role::Jason), code: String::new(), version: String::new() }, quick(), Drive::Thread).unwrap();
        let mut set = settings("follow");
        set.target = SocketAddr::from(([127, 0, 0, 1], host.port()));
        let dir = set.log_dir.clone();
        let mut bot = Bot::new(set);

        let at = [100.0, 200.0, 10.0];
        let followed = run(&mut bot, &host, at, |h, _| {
            h.view().partner.and_then(|p| p.state.map(|s| (p.role, s))).is_some_and(|(role, s)| {
                role == Some(Role::Lucia) && s.model == LUCIA && dist2(s.pos, [100.0, 197.0, 10.0]) < 1.0 && (s.pos[2] - 10.0).abs() < 1e-3
            })
        });
        assert!(followed, "the host never saw the bot behind it: {:?}", host.view());

        // Every update lost: nothing new arrives.
        bot.command(Cmd::Loss(100), Instant::now());
        std::thread::sleep(Duration::from_millis(100));
        let seq = host.view().partner.and_then(|p| p.state_seq);
        let start = Instant::now();
        let mut last = start;
        while start.elapsed() < Duration::from_millis(300) {
            let now = Instant::now();
            bot.tick(now, now.duration_since(last).as_secs_f32());
            last = now;
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(host.view().partner.and_then(|p| p.state_seq), seq);
        assert!(bot.dropped > 0);

        // A mark reaches the host.
        bot.command(Cmd::Calm, Instant::now());
        bot.command(Cmd::Mark("test".into()), Instant::now());
        let marked = run(&mut bot, &host, at, |_, ev| ev.iter().any(|e| matches!(e, Event::Mark { note, .. } if note == "test")));
        assert!(marked);

        // A frozen bot is timed out.
        bot.command(Cmd::Freeze(2.0), Instant::now());
        let left = run(&mut bot, &host, at, |_, ev| ev.iter().any(|e| matches!(e, Event::Left { .. })));
        assert!(left, "the host never timed out the frozen bot");

        bot.command(Cmd::Quit, Instant::now());
        let log = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("settings: name \"Lucia bot\""));
        assert!(text.contains("MARK #1 by Lucia bot (here): test"));
        assert!(text.contains("connected, session "));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn crowd_commands_parse() {
        assert_eq!(parse_cmd("crowd"), Ok(Cmd::Crowd(CrowdCmd::On(None))));
        assert_eq!(parse_cmd("crowd 20"), Ok(Cmd::Crowd(CrowdCmd::On(Some(20)))));
        assert_eq!(parse_cmd("crowd 500"), Ok(Cmd::Crowd(CrowdCmd::On(Some(crowd::MAX)))));
        assert_eq!(parse_cmd("crowd 0"), Ok(Cmd::Crowd(CrowdCmd::Off)));
        assert_eq!(parse_cmd("crowd off"), Ok(Cmd::Crowd(CrowdCmd::Off)));
        assert_eq!(parse_cmd("crowd kill"), Ok(Cmd::Crowd(CrowdCmd::Kill)));
        assert_eq!(parse_cmd("crowd cops"), Ok(Cmd::Crowd(CrowdCmd::Cops)));
        assert_eq!(parse_cmd("crowd car 0xABCD"), Ok(Cmd::Crowd(CrowdCmd::Car(0xabcd))));
        assert_eq!(parse_cmd("crowd ped 1234"), Ok(Cmd::Crowd(CrowdCmd::Ped(0x1234))));
        assert!(parse_cmd("crowd car").is_err());
        assert!(parse_cmd("crowd dance").is_err());
        assert_eq!(parse_cmd("crowd pickup"), Ok(Cmd::Crowd(CrowdCmd::Pickup(None))));
        assert_eq!(parse_cmd("crowd pickup 0xab"), Ok(Cmd::Crowd(CrowdCmd::Pickup(Some(0xab)))));
        assert_eq!(parse_cmd("crowd prop"), Ok(Cmd::Crowd(CrowdCmd::Prop(None))));
        assert_eq!(parse_cmd("crowd boom"), Ok(Cmd::Crowd(CrowdCmd::Boom(None))));
        assert_eq!(parse_cmd("crowd boom 7"), Ok(Cmd::Crowd(CrowdCmd::Boom(Some(7)))));
        assert!(parse_cmd("crowd boom 999").is_err());
        assert_eq!(parse_cmd("swim"), Ok(Cmd::Swim(1)));
        assert_eq!(parse_cmd("swim dive"), Ok(Cmd::Swim(2)));
        assert_eq!(parse_cmd("swim off"), Ok(Cmd::Swim(0)));
        assert!(parse_cmd("swim fast").is_err());
        assert_eq!(parse_cmd("melee"), Ok(Cmd::Melee(None)));
        assert_eq!(parse_cmd("melee off"), Ok(Cmd::Melee(Some(false))));
        assert_eq!(parse_cmd("sendlog"), Ok(Cmd::SendLog(None)));
        assert_eq!(parse_cmd("sendlog C:\\x.log"), Ok(Cmd::SendLog(Some("C:\\x.log".into()))));
        let a = |s: &str| parse_args(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
        assert_eq!(a("host --crowd 12").unwrap().crowd, Some(12));
        assert_eq!(a("host --crowd 99").unwrap().crowd, Some(crowd::MAX));
        assert!(a("host --crowd 0").is_err());
        assert!(a("join --crowd 12").is_err(), "only the host has a street");
    }

    #[test]
    fn mission_commands_parse() {
        assert_eq!(parse_cmd("mission"), Ok(Cmd::Mission(MissionCmd::Start(MISSION_NAME.into()))));
        assert_eq!(parse_cmd("mission  The Heist "), Ok(Cmd::Mission(MissionCmd::Start("The Heist".into()))));
        assert_eq!(parse_cmd("mission pass"), Ok(Cmd::Mission(MissionCmd::End(Outcome::Passed))));
        assert_eq!(parse_cmd("mission FAIL"), Ok(Cmd::Mission(MissionCmd::End(Outcome::Failed))));
        assert_eq!(parse_cmd("mission end"), Ok(Cmd::Mission(MissionCmd::End(Outcome::Unknown))));
        let long = "x".repeat(100);
        assert_eq!(parse_cmd(&format!("mission {long}")), Ok(Cmd::Mission(MissionCmd::Start("x".repeat(coop_net::MAX_MISSION_NAME)))));
        // The game's own hash for a known name, and never 0.
        assert_eq!(joaat("adder"), 0xb779_a091);
        assert_ne!(joaat(""), 0);
    }

    #[test]
    fn a_hosting_bot_runs_a_mission_with_blips() {
        let mut set = settings("mission");
        set.host_port = Some(0);
        set.crowd = Some(4);
        let dir = set.log_dir.clone();
        let mut bot = Bot::new(set);
        bot.command(Cmd::Crowd(CrowdCmd::Car(0xabcd)), Instant::now());
        // Started before the game joins: it is told once it does.
        bot.command(Cmd::Mission(MissionCmd::Start("The Heist".into())), Instant::now());
        let port = bot.session.as_ref().unwrap().port();
        let guest = Session::join_on(SocketAddr::from(([127, 0, 0, 1], port)), Me { name: "Jason".into(), role: Some(Role::Jason), code: String::new(), version: String::new() }, quick(), Drive::Thread).unwrap();
        let mut last = Instant::now();
        let mut events = Vec::new();
        let mut ents = Vec::new();
        let mut tick = |bot: &mut Bot, events: &mut Vec<Event>, ents: &mut Vec<coop_net::Ent>| {
            guest.send_state(&PlayerState { pos: [50.0, 60.0, 7.0], model: JASON, ..Default::default() });
            let now = Instant::now();
            bot.tick(now, now.duration_since(last).as_secs_f32());
            last = now;
            events.extend(guest.events());
            if let Some((_, e)) = guest.take_ents().pop() {
                *ents = e;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let blips = vec![crowd::car_id(0), crowd::walker_id(0), crowd::walker_id(1)];
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) && !(events.iter().any(|e| matches!(e, Event::MissionStarted { .. })) && guest.host_mission_blips().is_some_and(|(_, b)| !b.is_empty()) && !ents.is_empty()) {
            tick(&mut bot, &mut events, &mut ents);
        }
        let started = events.iter().find_map(|e| match e {
            Event::MissionStarted { script, name, wall } => Some((*script, name.clone(), *wall)),
            _ => None,
        });
        let (script, name, wall) = started.expect("the start never came");
        assert_eq!((script, name.as_str()), (joaat("The Heist"), "The Heist"));
        assert!(wall > 1_700_000_000_000, "the host's clock: {wall}");
        let (_, got) = guest.host_mission_blips().expect("no blips");
        assert_eq!(got.iter().map(|b| b.ent).collect::<Vec<_>>(), blips);
        let flagged: Vec<u16> = ents.iter().filter(|e| e.has(coop_net::ent::MISSION)).map(|e| e.id).collect();
        assert_eq!(flagged.len(), 4, "the car, its driver and two walkers: {flagged:?}");

        bot.command(Cmd::Mission(MissionCmd::End(Outcome::Failed)), Instant::now());
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) && !(events.iter().any(|e| matches!(e, Event::MissionEnded { .. })) && guest.host_mission_blips().is_some_and(|(_, b)| b.is_empty())) {
            tick(&mut bot, &mut events, &mut ents);
        }
        assert!(events.contains(&Event::MissionEnded { script: joaat("The Heist"), outcome: Outcome::Failed, reason: "the bot said so".into() }), "{events:?}");
        assert_eq!(guest.host_mission_blips().map(|(_, b)| b), Some(vec![]), "the blips go with it");
        assert!(bot.crowd.mission.is_empty());
        bot.command(Cmd::Quit, Instant::now());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_hosting_tour_shows_the_crowd() {
        let join = tour_steps(false, false);
        let host = tour_steps(true, false);
        assert_eq!(join.len(), TOUR.len() + GUEST_TOUR.len());
        assert!(join.iter().any(|s| s.name == "boom ask") && join.iter().any(|s| s.name == "fire ask"));
        assert!(!host.iter().any(|s| s.name == "boom ask"), "a host asks nobody");
        assert_eq!(host.len(), TOUR.len() + CROWD_TOUR.len());
        assert_eq!(host.last().map(|s| s.name), Some("done"));
        assert!(host.iter().any(|s| s.name == "crowd"));
        assert!(host.iter().any(|s| s.name == "pickup") && host.iter().any(|s| s.name == "explosion"));
        assert!(join.iter().any(|s| s.name == "swimming") && join.iter().any(|s| s.name == "melee"));
        for step in CROWD_TOUR {
            for line in step.cmds {
                assert!(parse_cmd(line).is_ok(), "step {:?}: {line:?}", step.name);
            }
        }
    }

    #[test]
    fn a_hosting_bot_sends_a_crowd_takes_hits_and_sends_its_log() {
        let mut set = settings("crowd");
        set.host_port = Some(0);
        set.crowd = Some(4);
        let dir = set.log_dir.clone();
        let mut bot = Bot::new(set);
        assert!(bot.crowd.on, "--crowd starts it");
        bot.command(Cmd::Crowd(CrowdCmd::Car(0xabcd)), Instant::now());
        let port = bot.session.as_ref().unwrap().port();
        let guest = Session::join_on(SocketAddr::from(([127, 0, 0, 1], port)), Me { name: "Jason".into(), role: Some(Role::Jason), code: String::new(), version: String::new() }, quick(), Drive::Thread).unwrap();

        let mut last = Instant::now();
        let mut tick = |bot: &mut Bot| {
            guest.send_state(&PlayerState { pos: [50.0, 60.0, 7.0], model: JASON, ..Default::default() });
            let now = Instant::now();
            bot.tick(now, now.duration_since(last).as_secs_f32());
            last = now;
            std::thread::sleep(Duration::from_millis(10));
        };
        let start = Instant::now();
        let mut got = Vec::new();
        while start.elapsed() < Duration::from_secs(5) && !(got.len() == 6 && guest.view().partner.and_then(|p| p.world).is_some_and(|w| w.crowd)) {
            tick(&mut bot);
            if let Some((_, ents)) = guest.take_ents().pop() {
                got = ents;
            }
        }
        assert_eq!(got.len(), 6, "2 cars, 2 drivers, 2 walkers: {got:?}");
        assert!(got.iter().all(|e| e.is_sane() && (e.kind == coop_net::ent::VEHICLE) == (e.model == 0xabcd)));
        assert!(got.iter().filter(|e| e.kind == coop_net::ent::PED).all(|e| e.model == STREET_PED), "a street walker, never a protagonist");

        // The guest shoots a walker dead; the next rounds say so.
        let walker = crowd::walker_id(0);
        assert!(guest.send_impact(walker, 500, PISTOL));
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) && !bot.crowd.dead.contains_key(&walker) {
            tick(&mut bot);
        }
        assert!(bot.crowd.dead.contains_key(&walker), "the impact never arrived");

        // Its own log goes to the game whole.
        bot.command(Cmd::SendLog(None), Instant::now());
        let start = Instant::now();
        let mut received = None;
        while start.elapsed() < Duration::from_secs(5) && received.is_none() {
            tick(&mut bot);
            received = guest.events().into_iter().find_map(|e| match e {
                Event::LogReceived { name, bytes, missing } => Some((name, bytes, missing)),
                _ => None,
            });
        }
        let (name, bytes, missing) = received.expect("the log never arrived");
        assert!(name.starts_with("bc_coop_bot-") && missing == 0, "{name} {missing}");
        assert!(String::from_utf8_lossy(&bytes).contains("IMPACT: you hit crowd ped #200"));

        bot.command(Cmd::Crowd(CrowdCmd::Off), Instant::now());
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) && guest.view().partner.and_then(|p| p.world).is_some_and(|w| w.crowd) {
            tick(&mut bot);
        }
        assert!(!guest.view().partner.and_then(|p| p.world).unwrap().crowd, "crowd off reaches the guest");
        bot.command(Cmd::Quit, Instant::now());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_hosting_bot_sends_pickups_and_explosions_and_hears_collections() {
        let mut set = settings("props");
        set.host_port = Some(0);
        let dir = set.log_dir.clone();
        let mut bot = Bot::new(set);
        let port = bot.session.as_ref().unwrap().port();
        let guest = Session::join_on(SocketAddr::from(([127, 0, 0, 1], port)), Me { name: "Jason".into(), role: Some(Role::Jason), code: String::new(), version: String::new() }, quick(), Drive::Thread).unwrap();
        let mut last = Instant::now();
        let mut tick = |bot: &mut Bot| {
            guest.send_state(&PlayerState { pos: [50.0, 60.0, 7.0], model: JASON, ..Default::default() });
            let now = Instant::now();
            bot.tick(now, now.duration_since(last).as_secs_f32());
            last = now;
            std::thread::sleep(Duration::from_millis(10));
        };
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) && bot.anchor.is_none() {
            tick(&mut bot);
        }
        bot.command(Cmd::Crowd(CrowdCmd::Pickup(Some(0xabc))), Instant::now());
        bot.command(Cmd::Crowd(CrowdCmd::Boom(Some(4))), Instant::now());
        let start = Instant::now();
        let (mut props, mut booms) = (Vec::new(), Vec::new());
        while start.elapsed() < Duration::from_secs(5) && (props.is_empty() || booms.is_empty()) {
            tick(&mut bot);
            if let Some((_, p)) = guest.take_props().pop() {
                props = p;
            }
            booms.extend(guest.events().into_iter().filter_map(|e| if let Event::Boom(b) = e { Some(b) } else { None }));
        }
        assert_eq!(props.len(), 1, "{props:?}");
        assert_eq!((props[0].kind, props[0].model, props[0].pos), (coop_net::prop::PICKUP, 0xabc, [53.0, 60.0, 7.0]));
        assert_eq!(booms, vec![coop_net::Boom { pos: [50.0, 75.0, 7.0], kind: 4, scale: 1.0 }]);

        // The game takes it: the bot says COLLECTED and the next rounds say it is gone.
        assert!(guest.send_collect(props[0].id));
        let start = Instant::now();
        let mut gone = false;
        while start.elapsed() < Duration::from_secs(5) && !gone {
            tick(&mut bot);
            gone = guest.take_props().iter().any(|(_, p)| p.iter().any(|q| q.has(coop_net::prop::GONE)));
        }
        assert!(gone, "the pickup never went");
        bot.command(Cmd::Quit, Instant::now());
        let log = std::fs::read_dir(&dir).unwrap().filter_map(Result::ok).map(|e| std::fs::read_to_string(e.path()).unwrap_or_default()).collect::<String>();
        assert!(log.contains("COLLECTED: you took pickup"), "{log}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_hosting_bot_sends_the_clock() {
        let mut set = settings("host");
        set.host_port = Some(0);
        set.time = (21, 30);
        let dir = set.log_dir.clone();
        let mut bot = Bot::new(set);
        let port = bot.session.as_ref().unwrap().port();
        let guest = Session::join_on(SocketAddr::from(([127, 0, 0, 1], port)), Me { name: "Jason".into(), role: Some(Role::Jason), code: String::new(), version: String::new() }, quick(), Drive::Thread).unwrap();

        let start = Instant::now();
        let mut last = start;
        let mut world = None;
        while start.elapsed() < Duration::from_secs(5) && world.is_none() {
            guest.send_state(&PlayerState { pos: [5.0, 5.0, 5.0], model: JASON, ..Default::default() });
            let now = Instant::now();
            bot.tick(now, now.duration_since(last).as_secs_f32());
            last = now;
            world = guest.view().partner.and_then(|p| p.world);
            std::thread::sleep(Duration::from_millis(10));
        }
        let world = world.expect("the guest never got the clock");
        assert_eq!((world.hour, world.minute), (21, 30));
        bot.command(Cmd::Quit, Instant::now());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A joining bot's own explosion and fire reach a real host session as
    /// asks, once each, beyond the bot and away from the player.
    #[test]
    fn a_joining_bot_asks_the_host_for_its_explosion_and_fire() {
        let host = Session::host_on(0, Me { name: "Jason".into(), role: Some(Role::Jason), code: String::new(), version: String::new() }, quick(), Drive::Thread).unwrap();
        let mut set = settings("cause");
        set.target = SocketAddr::from(([127, 0, 0, 1], host.port()));
        let dir = set.log_dir.clone();
        let mut bot = Bot::new(set);
        let at = [100.0, 200.0, 10.0];
        assert!(run(&mut bot, &host, at, |h, _| h.view().partner.is_some_and(|p| p.state.is_some())));
        let asked = Instant::now();
        bot.command(Cmd::Cause(CauseCmd::Boom(Some(2))), asked);
        bot.command(Cmd::Cause(CauseCmd::Fire), asked);
        let mut events = Vec::new();
        assert!(run(&mut bot, &host, at, |_, ev| {
            events = ev.clone();
            ev.iter().any(|e| matches!(e, Event::BoomAsked(_))) && ev.iter().any(|e| matches!(e, Event::HazardAsked(_)))
        }));
        assert!(asked.elapsed() >= CAUSE_AFTER, "sent after the step's mark");
        std::thread::sleep(Duration::from_millis(200));
        events.extend(host.events());
        let booms: Vec<&Boom> = events.iter().filter_map(|e| if let Event::BoomAsked(b) = e { Some(b) } else { None }).collect();
        let fires: Vec<&Hazard> = events.iter().filter_map(|e| if let Event::HazardAsked(h) = e { Some(h) } else { None }).collect();
        assert_eq!((booms.len(), fires.len()), (1, 1), "each once: {events:?}");
        assert_eq!((booms[0].kind, fires[0].kind), (2, coop_net::hazard::FIRE));
        // The bot follows 3 m behind (south of) the player, who faces north.
        assert!((dist2(booms[0].pos, at) - (3.0 + CAUSE_BOOM_AWAY)).abs() < 1.0, "{:?}", booms[0].pos);
        assert!((dist2(fires[0].pos, at) - (3.0 + CAUSE_FIRE_AWAY)).abs() < 1.0, "{:?}", fires[0].pos);
        assert!(booms[0].pos[1] < at[1] && fires[0].pos[1] < at[1], "on the bot's side, away from the player");
        bot.command(Cmd::Quit, Instant::now());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_hosting_bot_does_not_ask() {
        let mut bot = Bot::new_offline(Settings { host_port: Some(0), ..settings("cause-host") });
        bot.command(Cmd::Cause(CauseCmd::Fire), Instant::now());
        assert!(bot.causes.is_empty());
    }

    /// A hosting bot fills the new entity fields, sends a fire, an open door,
    /// rain and wind; a real guest session gets them all.
    #[test]
    fn a_hosting_bot_sends_shooters_car_detail_phones_fires_doors_and_weather() {
        let mut set = settings("world8");
        set.host_port = Some(0);
        set.crowd = Some(12);
        let dir = set.log_dir.clone();
        let mut bot = Bot::new(set);
        bot.command(Cmd::Crowd(CrowdCmd::Car(0xabcd)), Instant::now());
        let port = bot.session.as_ref().unwrap().port();
        let guest = Session::join_on(SocketAddr::from(([127, 0, 0, 1], port)), Me { name: "Jason".into(), role: Some(Role::Jason), code: String::new(), version: String::new() }, quick(), Drive::Thread).unwrap();
        let me = [50.0, 60.0, 7.0];
        let mut last = Instant::now();
        let mut tick = |bot: &mut Bot| {
            guest.send_state(&PlayerState { pos: me, model: JASON, ..Default::default() });
            let now = Instant::now();
            bot.tick(now, now.duration_since(last).as_secs_f32());
            last = now;
            std::thread::sleep(Duration::from_millis(10));
        };
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) && bot.anchor.is_none() {
            tick(&mut bot);
        }
        for line in ["crowd shoot", "crowd lights", "crowd phone", "crowd fire", "crowd door", "rain 0.8", "wind 12 90"] {
            bot.command(parse_cmd(line).unwrap(), Instant::now());
        }
        let (mut ents, mut fires, mut doors, mut world) = (Vec::new(), None, None, None);
        let mut ents_round = 0;
        let start = Instant::now();
        let done = |ents: &Vec<coop_net::Ent>, f: &Option<Vec<Hazard>>, d: &Option<Vec<coop_net::Door>>, w: &Option<WorldState>| {
            ents.iter().any(|e| e.target == coop_net::ent::TARGET_GUEST && e.aim.is_some()) && f.as_ref().is_some_and(|f| !f.is_empty()) && d.as_ref().is_some_and(|d| !d.is_empty()) && w.is_some_and(|w| w.rain.is_some())
        };
        while start.elapsed() < Duration::from_secs(5) && !done(&ents, &fires, &doors, &world) {
            tick(&mut bot);
            // A round may come in several packets: keep the newest round whole.
            for (r, batch) in guest.take_ents() {
                if r != ents_round {
                    ents_round = r;
                    ents.clear();
                }
                ents.extend(batch);
            }
            if let Some((_, f)) = guest.take_hazards().pop() {
                fires = Some(f);
            }
            if let Some((_, d)) = guest.take_doors().pop() {
                doors = Some(d);
            }
            world = guest.view().partner.and_then(|p| p.world);
        }
        assert!(done(&ents, &fires, &doors, &world), "ents {ents:?}, fires {fires:?}, doors {doors:?}, world {world:?}");
        let shooter = ents.iter().find(|e| e.target == coop_net::ent::TARGET_GUEST).unwrap();
        assert!(shooter.has(coop_net::ent::SHOOTING) && shooter.weapon == crowd::SHOOTER_WEAPON);
        assert_eq!(shooter.aim, Some([me[0], me[1], me[2] + 0.5]), "aimed at the player's chest");
        assert!(ents.iter().any(|e| e.kind == coop_net::ent::VEHICLE && e.has(coop_net::ent::LIGHTS) && e.has(coop_net::ent::INDICATOR_LEFT) && e.doors == crowd::DETAIL_DOORS && e.tyres != 0 && e.windows != 0));
        assert!(ents.iter().any(|e| e.task == coop_net::ent::task::PHONE));
        let fires = fires.unwrap();
        assert_eq!((fires.len(), fires[0].kind, fires[0].pos), (1, coop_net::hazard::FIRE, [50.0, 50.0, 7.0]));
        assert_eq!(doors.unwrap(), vec![coop_net::Door { model: crowd::SOME_DOOR, pos: [46.0, 56.0, 7.0], state: coop_net::door::OPEN, open: 1.0 }]);
        let w = world.unwrap();
        assert_eq!((w.rain, w.wind, w.wind_dir), (Some(0.8), Some(12.0), Some(90.0)));

        // Crowd off: the fire goes out and the door shuts (an empty round of each).
        bot.command(Cmd::Crowd(CrowdCmd::Off), Instant::now());
        let (mut out, mut shut) = (false, false);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) && !(out && shut) {
            tick(&mut bot);
            out |= guest.take_hazards().iter().any(|(_, f)| f.is_empty());
            shut |= guest.take_doors().iter().any(|(_, d)| d.is_empty());
        }
        assert!(out && shut, "fire out {out}, door shut {shut}");
        bot.command(Cmd::Quit, Instant::now());
        let _ = std::fs::remove_dir_all(dir);
    }
}
