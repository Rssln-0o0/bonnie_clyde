//! Probes: try natives the game's code only hints at, on command, and log
//! what they did. What they have found so far, and what was ruled out, is in
//! docs/game-map-notes.md: read it before probing anything again.
//!
//! `mod coop probe ...` (on VODKA: the menu's **Type a command...**):
//!
//! - `traffic off [a b]` / `traffic on`: DISABLE_/ENABLE_AMBIENT_ROAD_POPULATION,
//!   with the vehicles near this player counted now and 10 s later.
//! - `generators off|on [radius]`: SET_ALL_VEHICLE_GENERATORS_ACTIVE_IN_AREA
//!   round this player, counted the same way.
//! - `clothes`: the inventory id of this player and of the nearest other ped.
//! - `auto`: the three above in turn (about a minute; see [`plan`]). Traffic
//!   and generators are judged by the new vehicles that turn up near this
//!   player with them on and off. `stop` ends it and switches traffic and
//!   generators back on.
//! - `native <hash> [arg...]`: any native of this build, with `me`, `car`,
//!   `ped` (the nearest other ped), `here` (this player's place), `i:N`,
//!   `f:X`, `b:0|1`, `h:HEX` (a 32-bit hash) or `q:HEX` (64 bits) as
//!   arguments: for trying a new candidate without a new build.
//!
//! The work waits for the next frame with a player in the world. Calling a
//! native the game does not expect can crash it: these only ever run when
//! typed.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Result4, Vector3};

use crate::debug::{self, dlog};
use crate::feature::{Feature, Frame};
use crate::world;

/// How long after a traffic or generator switch the vehicles are counted again.
const RECOUNT_AFTER: Duration = Duration::from_secs(10);

/// One argument of `probe native`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Arg {
    Me,
    Car,
    Ped,
    Here,
    Int(i32),
    Float(f32),
    Bool(bool),
    Hash(u32),
    U64(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Job {
    Traffic { off: bool, a: bool, b: bool },
    Generators { on: bool, radius: f32 },
    Clothes,
    Native { hash: u64, args: Vec<Arg> },
    Auto,
    Stop,
}

/// One step of `probe auto`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Step {
    /// A probe, at once.
    Run(Job),
    /// Count the new vehicles that turn up near this player for a while.
    Watch(&'static str, Duration),
    Summary,
}

/// How long each traffic window counts new vehicles.
pub(crate) const WATCH: Duration = Duration::from_secs(20);
/// How often the vehicles are counted in a window.
const SAMPLE_EVERY: Duration = Duration::from_secs(1);

/// The steps of `probe auto`, in order.
pub(crate) fn plan() -> Vec<Step> {
    vec![
        Step::Run(Job::Clothes),
        Step::Watch("traffic on", WATCH),
        Step::Run(Job::Traffic { off: true, a: true, b: true }),
        Step::Watch("traffic off", WATCH),
        Step::Run(Job::Traffic { off: false, a: false, b: false }),
        Step::Run(Job::Generators { on: false, radius: 200.0 }),
        Step::Watch("generators off", WATCH),
        Step::Run(Job::Generators { on: true, radius: 200.0 }),
        Step::Summary,
    ]
}

/// What a window with something switched off says, against the one with
/// everything on: `on` and `off` new vehicles in the same time.
pub(crate) fn verdict(on: usize, off: usize) -> &'static str {
    if on < 4 {
        "can't tell: too few new vehicles even with everything on (try a busier road)"
    } else if off * 3 <= on {
        "WORKS: far fewer new vehicles with it off"
    } else if off * 3 <= on * 2 {
        "maybe: somewhat fewer new vehicles with it off"
    } else {
        "no effect seen"
    }
}

/// `probe auto` under way.
struct Auto {
    steps: Vec<Step>,
    at: usize,
    entered: Option<Instant>,
    /// The vehicles near at the start of a window, and all seen since.
    start: HashSet<(u64, u64)>,
    seen: HashSet<(u64, u64)>,
    next_sample: Option<Instant>,
    counts: Vec<(&'static str, usize)>,
    lines: Vec<String>,
}

#[derive(Default)]
pub struct Probe {
    queue: Vec<Job>,
    /// A vehicle count to take again: when, what for, and the count before.
    recount: Option<(Instant, String, usize)>,
    ran: u32,
    auto: Option<Auto>,
}

const USAGE: &str = "probe auto | probe stop | probe traffic off [a b] | probe traffic on | probe generators off|on [radius] | probe clothes | probe native <hash> [me|car|ped|here|i:N|f:X|b:0|1|h:HEX|q:HEX ...]";

fn hex(s: &str) -> Option<u64> {
    u64::from_str_radix(s.trim_start_matches("0x"), 16).ok()
}

fn flag(s: &str) -> Option<bool> {
    match s {
        "1" | "true" | "on" => Some(true),
        "0" | "false" | "off" => Some(false),
        _ => None,
    }
}

pub(crate) fn parse_arg(s: &str) -> Result<Arg, String> {
    let bad = || format!("`{s}`: me, car, ped, here, i:N, f:X, b:0|1, h:HEX or q:HEX");
    Ok(match s {
        "me" => Arg::Me,
        "car" => Arg::Car,
        "ped" => Arg::Ped,
        "here" => Arg::Here,
        _ => match s.split_once(':') {
            Some(("i", v)) => Arg::Int(v.parse().map_err(|_| bad())?),
            Some(("f", v)) => Arg::Float(v.parse().map_err(|_| bad())?),
            Some(("b", v)) => Arg::Bool(flag(v).ok_or_else(bad)?),
            Some(("h", v)) => Arg::Hash(u32::try_from(hex(v).ok_or_else(bad)?).map_err(|_| bad())?),
            Some(("q", v)) => Arg::U64(hex(v).ok_or_else(bad)?),
            _ => return Err(bad()),
        },
    })
}

/// The words after `probe`.
pub(crate) fn parse(words: &[&str]) -> Result<Job, String> {
    Ok(match words {
        ["traffic", "off"] => Job::Traffic { off: true, a: true, b: true },
        ["traffic", "off", a, b] => Job::Traffic {
            off: true,
            a: flag(a).ok_or("traffic off <0|1> <0|1>")?,
            b: flag(b).ok_or("traffic off <0|1> <0|1>")?,
        },
        ["traffic", "on"] => Job::Traffic { off: false, a: false, b: false },
        ["generators", on @ ("on" | "off")] => Job::Generators { on: *on == "on", radius: 200.0 },
        ["generators", on @ ("on" | "off"), r] => Job::Generators {
            on: *on == "on",
            radius: r.parse::<f32>().ok().filter(|r| (1.0..=2000.0).contains(r)).ok_or("the radius is 1 to 2000 m")?,
        },
        ["clothes"] => Job::Clothes,
        ["auto"] => Job::Auto,
        ["stop"] | ["auto", "stop"] => Job::Stop,
        ["native", h, args @ ..] => Job::Native {
            hash: hex(h).ok_or("native <hash in hex> [args]")?,
            args: args.iter().map(|a| parse_arg(a)).collect::<Result<_, _>>()?,
        },
        _ => return Err(USAGE.into()),
    })
}

fn call(m: &Mod, hash: u64, args: &Args) -> Option<Result4> {
    let r = m.call(hash, args);
    debug::native("probe", r.is_some());
    r
}

fn count_vehicles(m: &Mod, me: Guid) -> Option<usize> {
    crate::crowd::vehicles_near(m, me).ok().map(|l| l.len())
}

fn nearest_other_ped(m: &Mod, me: Guid) -> Option<Guid> {
    let at = world::coords(m, me)?;
    crate::crowd::peds_near(m, me)
        .ok()?
        .into_iter()
        .filter(|p| *p != me)
        .filter_map(|p| world::coords(m, p).map(|c| (p, world::flat_distance(c, at))))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(p, _)| p)
}

fn vehicle_set(m: &Mod, me: Guid) -> HashSet<(u64, u64)> {
    crate::crowd::vehicles_near(m, me).map(|l| l.into_iter().map(|g| (g.low, g.high)).collect()).unwrap_or_default()
}

fn called(r: Option<&Result4>) -> &'static str {
    if r.is_some() { "called" } else { "could not be called" }
}

impl Probe {
    pub(crate) fn pending(&self) -> bool {
        !self.queue.is_empty() || self.auto.is_some() || self.recount.is_some()
    }

    fn run(&mut self, m: &Mod, me: Option<Guid>) {
        let Some(me) = me else {
            return;
        };
        if let Some((at, what, before)) = &self.recount
            && at.elapsed() >= RECOUNT_AFTER
        {
            let now = count_vehicles(m, me);
            dlog!(Info, "probe", "{what}: vehicles near this player {before} before, {now:?} {} s after", RECOUNT_AFTER.as_secs());
            m.notify(&format!("probe: {what}: vehicles near {before} before, {now:?} after"), 6000);
            self.recount = None;
        }
        if let Some(mut a) = self.auto.take()
            && self.drive(m, me, &mut a)
        {
            self.auto = Some(a);
        }
        for job in std::mem::take(&mut self.queue) {
            self.ran += 1;
            let text = self.job(m, me, &job);
            dlog!(Info, "probe", "{job:?}: {text}");
            m.notify(&format!("probe: {text}"), 6000);
            debug::flush();
        }
    }

    /// One frame of `probe auto`; false once it is over.
    fn drive(&mut self, m: &Mod, me: Guid, a: &mut Auto) -> bool {
        let now = Instant::now();
        let Some(step) = a.steps.get(a.at).cloned() else {
            return false;
        };
        let first = a.entered.is_none();
        let entered = *a.entered.get_or_insert(now);
        let total = a.steps.len();
        let done = match step {
            Step::Run(job) => {
                let text = self.job(m, me, &job);
                dlog!(Info, "probe", "auto {}/{total} {job:?}: {text}", a.at + 1);
                a.lines.push(format!("{job:?}: {text}"));
                true
            }
            Step::Watch(label, long) => {
                if first {
                    a.start = vehicle_set(m, me);
                    a.seen = a.start.clone();
                    a.next_sample = Some(now + SAMPLE_EVERY);
                    m.notify(&format!("probe auto: counting new vehicles, {label}, {} s", long.as_secs()), 4000);
                }
                if a.next_sample.is_some_and(|t| now >= t) {
                    a.seen.extend(vehicle_set(m, me));
                    a.next_sample = Some(now + SAMPLE_EVERY);
                }
                let over = now.duration_since(entered) >= long;
                if over {
                    let new = a.seen.difference(&a.start).count();
                    dlog!(Info, "probe", "auto {}/{total}: {label}: {new} new vehicles near in {} s ({} near at the start)", a.at + 1, long.as_secs(), a.start.len());
                    a.counts.push((label, new));
                }
                over
            }
            Step::Summary => {
                let on = a.counts.iter().find(|(l, _)| *l == "traffic on").map_or(0, |c| c.1);
                let mut out = vec![format!("{} probes run", a.lines.len())];
                for (label, new) in &a.counts {
                    if *label != "traffic on" {
                        out.push(format!("{label}: {new} new vehicles against {on} with everything on: {}", verdict(on, *new)));
                    }
                }
                for l in &out {
                    dlog!(Info, "probe", "auto summary: {l}");
                }
                m.notify(&format!("probe auto done: {}", out[1..].join(" | ")), 15_000);
                debug::flush();
                true
            }
        };
        if done {
            a.at += 1;
            a.entered = None;
        }
        a.at < a.steps.len()
    }

    fn job(&mut self, m: &Mod, me: Guid, job: &Job) -> String {
        match job {
            Job::Traffic { off, a, b } => {
                let before = count_vehicles(m, me).unwrap_or(0);
                let (r, what) = if *off {
                    (call(m, n::DISABLE_AMBIENT_ROAD_POPULATION, &Args::new().bool(*a).bool(*b)), format!("DISABLE_AMBIENT_ROAD_POPULATION({a}, {b})"))
                } else {
                    (call(m, n::ENABLE_AMBIENT_ROAD_POPULATION, &Args::new()), "ENABLE_AMBIENT_ROAD_POPULATION".to_owned())
                };
                let text = format!("{what} {}; {before} vehicles near now, counted again in {} s", called(r.as_ref()), RECOUNT_AFTER.as_secs());
                self.recount = Some((Instant::now(), what, before));
                text
            }
            Job::Generators { on, radius } => {
                let Some(at) = world::coords(m, me) else {
                    return "no place for this player".into();
                };
                let min = Vector3::new(at.x - radius, at.y - radius, at.z - 100.0);
                let max = Vector3::new(at.x + radius, at.y + radius, at.z + 100.0);
                let before = count_vehicles(m, me).unwrap_or(0);
                let r = call(m, n::SET_ALL_VEHICLE_GENERATORS_ACTIVE_IN_AREA, &Args::new().vector(min).vector(max).bool(*on));
                let what = format!("SET_ALL_VEHICLE_GENERATORS_ACTIVE_IN_AREA {radius:.0} m round this player, {}", if *on { "on" } else { "off" });
                let text = format!("{what} {}; {before} vehicles near now, counted again in {} s", called(r.as_ref()), RECOUNT_AFTER.as_secs());
                self.recount = Some((Instant::now(), what, before));
                text
            }
            Job::Clothes => {
                let inv = |p: Guid| call(m, n::_INVENTORY_GET_INVENTORY_ID_FROM_PED, &Args::new().guid(p)).map(|r| r.uint());
                let mine = inv(me);
                let Some(other) = nearest_other_ped(m, me) else {
                    return format!("this player's inventory {mine:#x?}; no other ped near");
                };
                let theirs = inv(other);
                let model = world::model_of(m, other).map_or("?".into(), |h| format!("{h:016x}"));
                format!("this player's inventory {mine:#x?}; nearest ped {other} (model {model}) inventory {theirs:#x?}")
            }
            Job::Auto => {
                self.auto = Some(Auto {
                    steps: plan(),
                    at: 0,
                    entered: None,
                    start: HashSet::new(),
                    seen: HashSet::new(),
                    next_sample: None,
                    counts: Vec::new(),
                    lines: Vec::new(),
                });
                format!(
                    "auto test started (about {} s): stay put beside a busy road. `probe stop` ends it",
                    3 * WATCH.as_secs()
                )
            }
            Job::Stop => {
                let was = self.auto.take().is_some();
                call(m, n::ENABLE_AMBIENT_ROAD_POPULATION, &Args::new());
                if let Some(at) = world::coords(m, me) {
                    let r = 200.0;
                    call(m, n::SET_ALL_VEHICLE_GENERATORS_ACTIVE_IN_AREA, &Args::new().vector(Vector3::new(at.x - r, at.y - r, at.z - 100.0)).vector(Vector3::new(at.x + r, at.y + r, at.z + 100.0)).bool(true));
                }
                format!("{}traffic and generators switched back on", if was { "auto test stopped; " } else { "" })
            }
            Job::Native { hash, args } => {
                let Some(info) = larp_mod_api::catalog::info(*hash) else {
                    return format!("{hash:016x} is not a native of this build: not called");
                };
                let mut a = Args::new();
                for arg in args {
                    a = match arg {
                        Arg::Me => a.guid(me),
                        Arg::Car => match world::vehicle_of(m, me) {
                            Some(c) => a.guid(c),
                            None => return "`car`: sit in a car first".into(),
                        },
                        Arg::Ped => match nearest_other_ped(m, me) {
                            Some(p) => a.guid(p),
                            None => return "`ped`: no other ped near".into(),
                        },
                        Arg::Here => match world::coords(m, me) {
                            Some(v) => a.vector(v),
                            None => return "`here`: no place for this player".into(),
                        },
                        Arg::Int(v) => a.int(*v),
                        Arg::Float(v) => a.float(*v),
                        Arg::Bool(v) => a.bool(*v),
                        Arg::Hash(v) => a.hash(*v),
                        Arg::U64(v) => a.u64(*v),
                    };
                }
                match call(m, *hash, &a) {
                    None => format!("{hash:016x} ({}) -> {}: could not be called", info.args, info.result),
                    Some(r) => format!(
                        "{hash:016x} ({}) -> {}: int {} ({:#x}), float {}, bool {}, guid {}",
                        info.args,
                        info.result,
                        r.int(),
                        r.uint(),
                        r.float(),
                        r.bool(),
                        r.guid()
                    ),
                }
            }
        }
    }
}

impl Feature for Probe {
    fn name(&self) -> &'static str {
        "probe"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        self.run(m, f.me);
        None
    }

    fn idle(&mut self, m: &Mod, me: Option<Guid>) {
        self.run(m, me);
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        let ["probe", rest @ ..] = words else {
            return None;
        };
        Some(match parse(rest) {
            Ok(job) => {
                let text = format!("queued: {job:?} (runs on the next frame with you in the world)");
                self.queue.push(job);
                Ok(text)
            }
            Err(e) => Err(e),
        })
    }

    fn natives(&self) -> &'static [(&'static str, u64)] {
        &[
            ("DISABLE_AMBIENT_ROAD_POPULATION", n::DISABLE_AMBIENT_ROAD_POPULATION),
            ("ENABLE_AMBIENT_ROAD_POPULATION", n::ENABLE_AMBIENT_ROAD_POPULATION),
            ("SET_ALL_VEHICLE_GENERATORS_ACTIVE_IN_AREA", n::SET_ALL_VEHICLE_GENERATORS_ACTIVE_IN_AREA),
            ("_INVENTORY_GET_INVENTORY_ID_FROM_PED", n::_INVENTORY_GET_INVENTORY_ID_FROM_PED),
        ]
    }

    fn describe(&self) -> String {
        format!("{} probes run{}", self.ran, if self.auto.is_some() { ", auto test under way" } else { "" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_words_parse() {
        assert_eq!(parse(&["traffic", "off"]), Ok(Job::Traffic { off: true, a: true, b: true }));
        assert_eq!(parse(&["traffic", "off", "0", "1"]), Ok(Job::Traffic { off: true, a: false, b: true }));
        assert_eq!(parse(&["traffic", "on"]), Ok(Job::Traffic { off: false, a: false, b: false }));
        assert_eq!(parse(&["generators", "off"]), Ok(Job::Generators { on: false, radius: 200.0 }));
        assert!(parse(&["generators", "off", "5000"]).is_err());
        assert_eq!(parse(&["clothes"]), Ok(Job::Clothes));
        assert!(parse(&["dance"]).is_err());
    }

    #[test]
    fn the_auto_test_switches_back_on_what_it_switched_off() {
        let steps = plan();
        assert_eq!(steps.first(), Some(&Step::Run(Job::Clothes)));
        assert_eq!(steps.last(), Some(&Step::Summary));
        let pos = |s: &Step| steps.iter().position(|x| x == s).unwrap();
        assert!(pos(&Step::Watch("traffic on", WATCH)) < pos(&Step::Run(Job::Traffic { off: true, a: true, b: true })));
        assert!(pos(&Step::Run(Job::Traffic { off: true, a: true, b: true })) < pos(&Step::Run(Job::Traffic { off: false, a: false, b: false })));
        assert!(pos(&Step::Run(Job::Generators { on: false, radius: 200.0 })) < pos(&Step::Run(Job::Generators { on: true, radius: 200.0 })));
        assert_eq!(parse(&["auto"]), Ok(Job::Auto));
        assert_eq!(parse(&["stop"]), Ok(Job::Stop));
        assert_eq!(parse(&["auto", "stop"]), Ok(Job::Stop));
    }

    #[test]
    fn verdicts_need_enough_traffic_and_a_clear_drop() {
        assert!(verdict(2, 0).starts_with("can't tell"));
        assert!(verdict(12, 2).starts_with("WORKS"));
        assert!(verdict(12, 7).starts_with("maybe"));
        assert!(verdict(12, 11).starts_with("no effect"));
    }

    #[test]
    fn native_arguments_parse() {
        assert_eq!(
            parse(&["native", "0x10bb3cfc3250a9d5", "car", "i:3", "f:1.5", "b:1", "h:ff", "q:0x10"]),
            Ok(Job::Native {
                hash: 0x10bb_3cfc_3250_a9d5,
                args: vec![Arg::Car, Arg::Int(3), Arg::Float(1.5), Arg::Bool(true), Arg::Hash(0xff), Arg::U64(0x10)],
            })
        );
        assert!(parse_arg("x:1").is_err());
        assert!(parse_arg("h:1ffffffff").is_err());
        assert!(parse(&["native", "zz"]).is_err());
    }
}
