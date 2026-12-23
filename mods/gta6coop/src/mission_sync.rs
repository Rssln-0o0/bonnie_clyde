//! The mission channel, host to guest: the guest hears when the host's game
//! starts and ends a mission, and sees blips on its copies of the host's
//! mission people and cars.
//!
//! **On the host.** The mission list (`missions.rs`) says which running
//! script is a mission ([`missions::mission`]); when that changes, the
//! guest is told ([`Session::send_mission_start`]), with the list's name
//! for it. A guest joining in the middle of a mission is told at once.
//! There is no native that says how a mission ended, so the host guesses
//! ([`judge`]) from what comes after the script stops:
//!
//! - the same mission starting again within [`RETRY_WITHIN`] (a retry), or
//!   the host dead from [`DEATH_BEFORE`] before the end on: **failed**;
//! - the game saving within [`SAVE_WITHIN`] (an autosave): **passed**;
//! - a cutscene or fade within [`SCENE_WITHIN`], and no retry: **passed**;
//! - otherwise: **ended** (unknown).
//!
//! A cutscene or fade also comes with a failure's retry, so a pass by
//! cutscene alone waits out [`RETRY_WITHIN`] before it is told.
//!
//! The host also sends, about once a second, which of the mission entities
//! it sends the guest (`crowd/` marks them [`coop_net::ent::MISSION`])
//! have a blip on its map: `GET_BLIP_FROM_ENTITY`, then `DOES_BLIP_EXIST`.
//! Both are not yet confirmed in this build: their first answers are
//! logged, and when they make no sense the host sends every mission entity
//! while a mission runs instead. The blip's sprite can't be read in this
//! build (there is no `GET_BLIP_SPRITE`), so it goes as 0.
//!
//! **On the guest.** A notice for each start and end, and a blip on each
//! copy the host's list names (`BLIP_ADD_FOR_ENTITY`, not yet confirmed:
//! after [`ENTITY_BLIP_FAILS`] failures it falls back to a map marker
//! moved to the copy, as the partner's blip is). The blips go when the
//! mission ends, the street copies go (crowd off), the session ends, or
//! `mod coop mission blips off`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use coop_net::{Event, MissionBlip, Outcome, Session};
use larp_mod_api::menu::Ui;
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Result4};

use crate::debug::dlog;
use crate::feature::{Feature, Frame};
use crate::{missions, world};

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
    ("GET_BLIP_FROM_ENTITY", n::GET_BLIP_FROM_ENTITY),
    ("DOES_BLIP_EXIST", n::DOES_BLIP_EXIST),
    ("BLIP_ADD_FOR_ENTITY", n::BLIP_ADD_FOR_ENTITY),
    ("SET_BLIP_SPRITE", n::SET_BLIP_SPRITE),
];

/// A mission that stopped and starts again this soon was failed and retried.
pub const RETRY_WITHIN: Duration = Duration::from_secs(30);
/// The host dead this long before the end (or any time after) failed it.
pub const DEATH_BEFORE: Duration = Duration::from_secs(10);
/// A save this soon after the end is the game's autosave for a pass.
pub const SAVE_WITHIN: Duration = Duration::from_secs(30);
/// A cutscene or fade this soon after the end closes a pass (or a fail).
pub const SCENE_WITHIN: Duration = Duration::from_secs(8);
/// How often the host reads and sends its mission blips.
const BLIPS_EVERY: Duration = Duration::from_secs(1);
/// The most entities whose blip is read a round.
const READS_PER_ROUND: usize = coop_net::MAX_MISSION_BLIPS;
/// Reads in a row that name a blip `DOES_BLIP_EXIST` denies, with none ever
/// confirmed, before the host stops reading blips for the game run.
const BAD_READS: u32 = 40;
/// How often the guest's blips are put right.
const GUEST_EVERY: Duration = Duration::from_millis(250);
/// After a mission's end, the host's blips are not shown again for this long
/// (its last rounds may still be on their way).
const HOLD_AFTER_END: Duration = Duration::from_secs(3);
/// `BLIP_ADD_FOR_ENTITY` failing this often, with no success yet, turns
/// entity blips off for the game run (map markers are used instead).
const ENTITY_BLIP_FAILS: u32 = 3;
/// `BLIP_ADD_FOR_ENTITY`'s first argument: the same style the partner's
/// marker uses (`world::add_blip`).
const BLIP_STYLE: u32 = 0x1936_5607;

/// What the host has seen since a mission script stopped.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Facts {
    /// How long ago it stopped.
    pub since: Duration,
    /// The host was dead from [`DEATH_BEFORE`] before the end on.
    pub died: bool,
    /// How long after the end a cutscene or fade began, if one has.
    pub scene_after: Option<Duration>,
    /// How long after the end the game saved, if it has.
    pub saved_after: Option<Duration>,
    /// The same mission started again.
    pub restarted: bool,
    /// Another mission started (or the guest is leaving): decide now with
    /// what is known.
    pub now: bool,
}

/// The guess at how a mission ended, and why; `None` while it is too soon
/// to say.
pub fn judge(f: &Facts) -> Option<(Outcome, &'static str)> {
    if f.restarted && f.since <= RETRY_WITHIN {
        return Some((Outcome::Failed, "it started again straight away (a retry)"));
    }
    if f.died {
        return Some((Outcome::Failed, "the host was wasted"));
    }
    if f.saved_after.is_some_and(|d| d <= SAVE_WITHIN) {
        return Some((Outcome::Passed, "the game saved right after"));
    }
    if f.since < RETRY_WITHIN && !f.now {
        return None;
    }
    if f.scene_after.is_some_and(|d| d <= SCENE_WITHIN) {
        return Some((Outcome::Passed, "a cutscene or fade came right after"));
    }
    Some((Outcome::Unknown, "no cutscene, save or death after it"))
}

/// The notice the guest sees for a mission's start.
pub fn start_notice(host: &str, script: u32, name: &str) -> String {
    format!("co-op: {host} started a mission: {}", label(script, name))
}

/// The notice the guest sees for a mission's end.
pub fn end_notice(host: &str, script: u32, name: &str, outcome: Outcome) -> String {
    let what = match outcome {
        Outcome::Passed => "Mission passed",
        Outcome::Failed => "Mission failed",
        Outcome::Unknown => "Mission ended",
    };
    format!("co-op: {what} ({}, {host}'s game)", label(script, name))
}

/// A mission as the notices name it: its name, else its hash in hex.
pub fn label(script: u32, name: &str) -> String {
    if name.is_empty() { format!("{script:#010x}") } else { name.to_owned() }
}

/// On the host: what to send as this round's blips. With the blip natives
/// working, the entities that have a blip; without, every mission entity,
/// but only while a mission runs.
pub fn host_blips(ents: &[(u16, Option<bool>)], reading: bool, in_mission: bool) -> Vec<MissionBlip> {
    ents.iter()
        .filter(|(_, has)| if reading { *has == Some(true) } else { in_mission })
        .map(|&(ent, _)| MissionBlip { ent, sprite: 0 })
        .take(coop_net::MAX_MISSION_BLIPS)
        .collect()
}

/// The mission running on the host, as told.
#[derive(Clone, Debug)]
struct Running {
    script: u32,
    name: String,
    /// The host's clock when it was first seen.
    wall: u64,
    told: bool,
}

/// A mission that stopped, waiting for its verdict.
#[derive(Clone, Debug)]
struct Ending {
    script: u32,
    name: String,
    at: Instant,
    scene_after: Option<Duration>,
    saved_after: Option<Duration>,
    died: bool,
}

/// The host's reading of its own blips.
#[derive(Default)]
struct Reader {
    /// Given up, and why.
    off: Option<String>,
    told_first: bool,
    confirmed: bool,
    bad_in_row: u32,
}

impl Reader {
    /// Whether `g` has a blip on the host's map; `None` unread.
    fn has_blip(&mut self, m: &Mod, g: Guid) -> Option<bool> {
        if self.off.is_some() {
            return None;
        }
        let Some(r) = nat!(m, GET_BLIP_FROM_ENTITY, &Args::new().guid(g).int(0)) else {
            self.give_up("GET_BLIP_FROM_ENTITY did not run");
            return None;
        };
        let h = r.int();
        let exists = h != 0 && world::blip_exists(m, h);
        if !self.told_first {
            self.told_first = true;
            dlog!(Info, "mission", "GET_BLIP_FROM_ENTITY first answer: {h:#x}, DOES_BLIP_EXIST {exists} (not yet confirmed in this build)");
        }
        if exists {
            if !self.confirmed {
                dlog!(Info, "mission", "the host's mission blips can be read (blip {h:#x})");
            }
            self.confirmed = true;
            self.bad_in_row = 0;
        } else if h != 0 && !self.confirmed {
            self.bad_in_row += 1;
            if self.bad_in_row >= BAD_READS {
                self.give_up("GET_BLIP_FROM_ENTITY names blips that don't exist");
                return None;
            }
        }
        Some(exists)
    }

    fn give_up(&mut self, why: &str) {
        if self.off.is_none() {
            dlog!(Warn, "mission", "not reading the host's blips for this game run: {why}; sending every mission entity while a mission runs instead");
            self.off = Some(why.to_owned());
        }
    }
}

/// One blip on a copy of the host's mission entity.
struct Shown {
    copy: Guid,
    blip: i32,
    /// A map marker moved to the copy, not a blip on it.
    marker: bool,
}

pub struct MissionSync {
    /// The guest shows blips on the host's mission entities.
    blips: bool,
    // Host.
    running: Option<Running>,
    ending: Option<Ending>,
    dead_at: Option<Instant>,
    scene_on: bool,
    save: Option<u64>,
    saved_at: Option<Instant>,
    reader: Reader,
    host_ents: Vec<(u16, Guid)>,
    blip_round: u32,
    blips_at: Option<Instant>,
    // Guest.
    host_mission: Option<(u32, String)>,
    copies: Vec<(u16, Guid)>,
    shown: HashMap<u16, Shown>,
    hold_until: Option<Instant>,
    guest_at: Option<Instant>,
    entity_blips_off: bool,
    entity_blip_ok: bool,
    entity_blip_fails: u32,
    told_sprite: bool,
    // Counts, for the summary.
    started: u32,
    ended: [u32; 3],
    blips_added: u32,
}

impl Default for MissionSync {
    fn default() -> Self {
        MissionSync {
            blips: true,
            running: None,
            ending: None,
            dead_at: None,
            scene_on: false,
            save: None,
            saved_at: None,
            reader: Reader::default(),
            host_ents: Vec::new(),
            blip_round: 0,
            blips_at: None,
            host_mission: None,
            copies: Vec::new(),
            shown: HashMap::new(),
            hold_until: None,
            guest_at: None,
            entity_blips_off: false,
            entity_blip_ok: false,
            entity_blip_fails: 0,
            told_sprite: false,
            started: 0,
            ended: [0; 3],
            blips_added: 0,
        }
    }
}

fn outcome_index(o: Outcome) -> usize {
    match o {
        Outcome::Passed => 0,
        Outcome::Failed => 1,
        Outcome::Unknown => 2,
    }
}

impl MissionSync {
    /// On the guest: how many blips are on mission copies now.
    pub fn shown(&self) -> usize {
        self.shown.len()
    }

    /// From `lib.rs` each frame: the crowd's mission entities (on the host
    /// the ones it sends, on the guest its copies of them).
    pub fn feed(&mut self, hosting: bool, ents: Vec<(u16, Guid)>) {
        if hosting {
            self.host_ents = ents;
        } else {
            self.copies = ents;
        }
    }

    /// From `lib.rs` on the host: this game's newest save stamp.
    pub fn saw_save(&mut self, stamp: Option<u64>) {
        if stamp != self.save {
            if self.save.is_some() && stamp.is_some() {
                self.saved_at = Some(Instant::now());
            }
            self.save = stamp;
        }
    }

    // ---- The host.

    fn host_step(&mut self, m: &Mod, f: &Frame, now: Instant) {
        if f.me_state.is_some_and(|s| s.dead) {
            self.dead_at = Some(now);
        }
        let scene = f.local_scene;
        if let Some(e) = &mut self.ending {
            if scene && !self.scene_on && e.scene_after.is_none() {
                e.scene_after = Some(now.saturating_duration_since(e.at));
            }
            if let Some(t) = self.saved_at.filter(|&t| t >= e.at)
                && e.saved_after.is_none()
            {
                e.saved_after = Some(t.saturating_duration_since(e.at));
            }
            if self.dead_at.is_some_and(|t| t + DEATH_BEFORE >= e.at) {
                e.died = true;
            }
        }
        self.scene_on = scene;

        let mission = missions::mission();
        if self.running.as_ref().map(|r| r.script) != mission {
            if let Some(old) = self.running.take() {
                // Another mission's end still waiting is decided now.
                self.decide(f.session, true, false);
                dlog!(Info, "mission", "the host's mission {} stopped: guessing how it ended", label(old.script, &old.name));
                self.ending = Some(Ending {
                    script: old.script,
                    name: old.name,
                    at: now,
                    scene_after: scene.then_some(Duration::ZERO),
                    saved_after: None,
                    died: self.dead_at.is_some_and(|t| now.saturating_duration_since(t) <= DEATH_BEFORE),
                });
            }
            if let Some(h) = mission {
                let retry = self.ending.as_ref().is_some_and(|e| e.script == h);
                self.decide(f.session, true, retry);
                self.running = Some(Running { script: h, name: missions::mission_name(), wall: coop_net::wall_ms(), told: false });
                self.started += 1;
            }
        }
        if let Some(r) = &mut self.running
            && !r.told
            && f.session.send_mission_start(r.script, &r.name, r.wall)
        {
            r.told = true;
            dlog!(Info, "mission", "told the guest the host's mission {} started", label(r.script, &r.name));
        }
        self.decide(f.session, false, false);
        self.send_blips(m, f.session, now);
    }

    /// Sends the verdict on the mission that stopped, once [`judge`] has one
    /// (`now`: has to now; `restarted`: it started again).
    fn decide(&mut self, session: &Session, now: bool, restarted: bool) {
        let Some(e) = &self.ending else { return };
        let facts = Facts {
            since: e.at.elapsed(),
            died: e.died,
            scene_after: e.scene_after,
            saved_after: e.saved_after,
            restarted,
            now,
        };
        let Some((outcome, why)) = judge(&facts) else { return };
        let sent = session.send_mission_end(e.script, outcome, why);
        dlog!(
            Info,
            "mission",
            "the host's mission {} {} ({why}; {facts:?}){}",
            label(e.script, &e.name),
            outcome.word(),
            if sent { "" } else { ": not told, nobody there" }
        );
        self.ended[outcome_index(outcome)] += 1;
        self.ending = None;
    }

    fn send_blips(&mut self, m: &Mod, session: &Session, now: Instant) {
        if self.blips_at.is_some_and(|t| now.saturating_duration_since(t) < BLIPS_EVERY) {
            return;
        }
        self.blips_at = Some(now);
        let read: Vec<(u16, Option<bool>)> = self
            .host_ents
            .iter()
            .take(READS_PER_ROUND)
            .map(|&(id, g)| (id, self.reader.has_blip(m, g)))
            .collect();
        let blips = host_blips(&read, self.reader.off.is_none(), missions::in_mission());
        self.blip_round = self.blip_round.wrapping_add(1);
        session.send_mission_blips(self.blip_round, &blips);
    }

    // ---- The guest.

    fn on_started(&mut self, m: &Mod, host: &str, script: u32, name: &str) {
        dlog!(Info, "mission", "{host} started a mission: {} ({script:#010x})", label(script, name));
        m.notify(&start_notice(host, script, name), 8000);
        self.host_mission = Some((script, name.to_owned()));
        self.hold_until = None;
        self.started += 1;
    }

    fn on_ended(&mut self, m: &Mod, host: &str, script: u32, outcome: Outcome, reason: &str) {
        let name = self.host_mission.take().filter(|(h, _)| *h == script).map(|(_, n)| n).unwrap_or_default();
        dlog!(Info, "mission", "{host}'s mission {} {} ({reason})", label(script, &name), outcome.word());
        m.notify(&end_notice(host, script, &name, outcome), 8000);
        self.ended[outcome_index(outcome)] += 1;
        self.clear_blips(m);
        self.hold_until = Some(Instant::now() + HOLD_AFTER_END);
    }

    fn guest_step(&mut self, m: &Mod, f: &Frame, now: Instant) {
        if self.guest_at.is_some_and(|t| now.saturating_duration_since(t) < GUEST_EVERY) {
            return;
        }
        self.guest_at = Some(now);
        let held = self.hold_until.is_some_and(|t| now < t);
        let want: HashMap<u16, (Guid, u32)> = match f.session.host_mission_blips() {
            Some((_, list)) if self.blips && !held => {
                let copies: HashMap<u16, Guid> = self.copies.iter().copied().collect();
                list.iter().filter_map(|b| copies.get(&b.ent).map(|&g| (b.ent, (g, b.sprite)))).collect()
            }
            _ => HashMap::new(),
        };
        // Gone, remade, or removed by the game: taken off (and put back below).
        let stale: Vec<u16> = self
            .shown
            .iter()
            .filter(|(id, s)| want.get(id).is_none_or(|(g, _)| *g != s.copy) || !world::blip_exists(m, s.blip))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            if let Some(s) = self.shown.remove(&id) {
                world::remove_blip(m, s.blip);
            }
        }
        for (id, (g, sprite)) in want {
            match self.shown.get(&id) {
                Some(s) if s.marker => {
                    if let Some(at) = world::coords(m, g) {
                        world::move_blip(m, s.blip, at);
                    }
                }
                Some(_) => {}
                None => {
                    if let Some(s) = self.add_blip(m, g, sprite) {
                        self.blips_added += 1;
                        if self.blips_added == 1 {
                            dlog!(Info, "mission", "first blip on a copy of the host's mission entity {id} ({})", if s.marker { "a map marker" } else { "on the entity" });
                        }
                        self.shown.insert(id, s);
                    }
                }
            }
        }
    }

    /// A blip on copy `g`: on the entity, or a marker where it is.
    fn add_blip(&mut self, m: &Mod, g: Guid, sprite: u32) -> Option<Shown> {
        if !self.entity_blips_off {
            let h = nat!(m, BLIP_ADD_FOR_ENTITY, &Args::new().int(BLIP_STYLE as i32).guid(g).int(0).int(0).guid(Guid::NONE).int(0))
                .map(|r| r.int())
                .unwrap_or(0);
            let ok = h != 0 && world::blip_exists(m, h);
            if !self.entity_blip_ok && (ok || self.entity_blip_fails == 0) {
                dlog!(Info, "mission", "BLIP_ADD_FOR_ENTITY first answer: {h:#x}, exists {ok} (not yet confirmed in this build)");
            }
            if ok {
                self.entity_blip_ok = true;
                if sprite != 0 {
                    nat!(m, SET_BLIP_SPRITE, &Args::new().int(h).int(sprite as i32).bool(false));
                    if !self.told_sprite {
                        self.told_sprite = true;
                        dlog!(Info, "mission", "SET_BLIP_SPRITE {sprite} on blip {h:#x} (not yet confirmed in this build)");
                    }
                }
                world::label_blip(m, h, "Host's mission");
                return Some(Shown { copy: g, blip: h, marker: false });
            }
            if h != 0 {
                world::remove_blip(m, h);
            }
            if !self.entity_blip_ok {
                self.entity_blip_fails += 1;
                if self.entity_blip_fails >= ENTITY_BLIP_FAILS {
                    self.entity_blips_off = true;
                    dlog!(Warn, "mission", "BLIP_ADD_FOR_ENTITY gave no blip {ENTITY_BLIP_FAILS} times: using map markers on the host's mission entities for this game run");
                }
            }
        }
        let at = world::coords(m, g)?;
        let h = world::add_blip(m, at, false)?;
        world::label_blip(m, h, "Host's mission");
        Some(Shown { copy: g, blip: h, marker: true })
    }

    fn clear_blips(&mut self, m: &Mod) {
        for (_, s) in self.shown.drain() {
            world::remove_blip(m, s.blip);
        }
    }

    fn status(&self) -> String {
        let host = match (&self.running, &self.ending) {
            (Some(r), _) => format!("host mission now {}", label(r.script, &r.name)),
            (None, Some(e)) => format!("host mission {} ended {:.0} s ago, verdict pending", label(e.script, &e.name), e.at.elapsed().as_secs_f32()),
            (None, None) => "no host mission now".into(),
        };
        let guest = match &self.host_mission {
            Some((h, n)) => format!("the host's mission {}", label(*h, n)),
            None => "no host mission heard".into(),
        };
        format!(
            "{host}; as guest: {guest}; blips {} ({} shown, {} added, {}); host blip reading {}; started {}, passed {}, failed {}, ended {}",
            if self.blips { "on" } else { "off" },
            self.shown.len(),
            self.blips_added,
            if self.entity_blips_off { "map markers" } else { "on entities" },
            match &self.reader.off {
                Some(why) => format!("off ({why})"),
                None if self.reader.confirmed => "works".into(),
                None => "not confirmed yet".into(),
            },
            self.started,
            self.ended[0],
            self.ended[1],
            self.ended[2],
        )
    }
}

impl Feature for MissionSync {
    fn name(&self) -> &'static str {
        "mission"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        let now = Instant::now();
        if f.hosting {
            if !self.shown.is_empty() {
                self.clear_blips(m);
            }
            self.host_step(m, f, now);
        } else {
            self.guest_step(m, f, now);
        }
        None
    }

    fn idle(&mut self, m: &Mod, _me: Option<Guid>) {
        if !self.shown.is_empty() {
            self.clear_blips(m);
        }
    }

    fn on_event(&mut self, m: &Mod, f: &Frame, e: &Event) {
        if f.hosting {
            return;
        }
        let host = f.partner.name.as_str();
        match e {
            Event::MissionStarted { script, name, .. } => self.on_started(m, host, *script, name),
            Event::MissionEnded { script, outcome, reason } => self.on_ended(m, host, *script, *outcome, reason),
            _ => {}
        }
    }

    fn menu(&mut self, ui: &mut Ui, _connected: bool) {
        if ui.toggle("Blips on the host's mission people and cars", &mut self.blips) {
            dlog!(Info, "mission", "mission blips switched {} from the menu", if self.blips { "on" } else { "off" });
        }
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        let [first, rest @ ..] = words else {
            return None;
        };
        if !first.eq_ignore_ascii_case("mission") {
            return None;
        }
        let rest: Vec<String> = rest.iter().map(|w| w.to_ascii_lowercase()).collect();
        let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
        Some(match rest.as_slice() {
            [] | ["status"] => Ok(self.status()),
            ["blips", on @ ("on" | "off")] => {
                self.blips = *on == "on";
                dlog!(Info, "mission", "mission blips switched {on}");
                Ok(if self.blips {
                    "mission blips on: the copies of the host's mission people and cars get a blip".into()
                } else {
                    "mission blips off".into()
                })
            }
            _ => Err("use: mission status | blips on|off".into()),
        })
    }

    fn reset(&mut self, m: &Mod, _me: Option<Guid>) {
        self.clear_blips(m);
        // What this game run learned about the natives, the switch and the
        // counts stay; the missions in play go.
        let old = std::mem::take(self);
        *self = MissionSync {
            blips: old.blips,
            reader: old.reader,
            entity_blips_off: old.entity_blips_off,
            entity_blip_ok: old.entity_blip_ok,
            entity_blip_fails: old.entity_blip_fails,
            told_sprite: old.told_sprite,
            started: old.started,
            ended: old.ended,
            blips_added: old.blips_added,
            save: old.save,
            ..MissionSync::default()
        };
    }

    fn natives(&self) -> &'static [(&'static str, u64)] {
        NATIVES
    }

    fn experimental(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        self.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn a_retry_or_a_death_is_a_failure_at_once() {
        let f = Facts { since: secs(12), restarted: true, scene_after: Some(secs(1)), ..Facts::default() };
        assert_eq!(judge(&f).map(|v| v.0), Some(Outcome::Failed));
        let f = Facts { since: secs(1), died: true, saved_after: Some(secs(1)), ..Facts::default() };
        assert_eq!(judge(&f).map(|v| v.0), Some(Outcome::Failed), "a death wins over a save");
        // A restart long after is just playing it again.
        let f = Facts { since: secs(45), restarted: true, now: true, ..Facts::default() };
        assert_eq!(judge(&f).map(|v| v.0), Some(Outcome::Unknown));
    }

    #[test]
    fn a_save_soon_after_is_a_pass_at_once() {
        let f = Facts { since: secs(5), saved_after: Some(secs(4)), ..Facts::default() };
        assert_eq!(judge(&f).map(|v| v.0), Some(Outcome::Passed));
        let f = Facts { since: secs(31), saved_after: Some(secs(31)), ..Facts::default() };
        assert_eq!(judge(&f).map(|v| v.0), Some(Outcome::Unknown), "too late to be its autosave");
    }

    #[test]
    fn a_cutscene_after_waits_for_a_retry_then_passes() {
        let f = Facts { since: secs(3), scene_after: Some(secs(2)), ..Facts::default() };
        assert_eq!(judge(&f), None, "a failure's retry may still come");
        let f = Facts { since: RETRY_WITHIN, ..f };
        assert_eq!(judge(&f).map(|v| v.0), Some(Outcome::Passed));
        let f = Facts { since: secs(3), scene_after: Some(secs(2)), now: true, ..Facts::default() };
        assert_eq!(judge(&f).map(|v| v.0), Some(Outcome::Passed), "another mission started: decided now");
        let f = Facts { since: RETRY_WITHIN, scene_after: Some(secs(20)), ..Facts::default() };
        assert_eq!(judge(&f).map(|v| v.0), Some(Outcome::Unknown), "a scene long after is something else");
    }

    #[test]
    fn nothing_after_is_unknown_once_the_wait_is_over() {
        assert_eq!(judge(&Facts { since: secs(10), ..Facts::default() }), None);
        assert_eq!(judge(&Facts { since: secs(30), ..Facts::default() }).map(|v| v.0), Some(Outcome::Unknown));
    }

    #[test]
    fn notices_name_the_mission_or_its_hash() {
        assert_eq!(start_notice("Hana", 0x1a2b, "The Bank"), "co-op: Hana started a mission: The Bank");
        assert_eq!(start_notice("Hana", 0x1a2b, ""), "co-op: Hana started a mission: 0x00001a2b");
        assert_eq!(end_notice("Hana", 1, "X", Outcome::Passed), "co-op: Mission passed (X, Hana's game)");
        assert_eq!(end_notice("Hana", 1, "X", Outcome::Failed), "co-op: Mission failed (X, Hana's game)");
        assert_eq!(end_notice("Hana", 1, "", Outcome::Unknown), "co-op: Mission ended (0x00000001, Hana's game)");
    }

    #[test]
    fn the_host_sends_blipped_entities_or_all_of_them_in_a_mission() {
        let ents = [(1, Some(true)), (2, Some(false)), (3, None)];
        let ids = |v: Vec<MissionBlip>| v.into_iter().map(|b| b.ent).collect::<Vec<_>>();
        assert_eq!(ids(host_blips(&ents, true, false)), vec![1]);
        assert_eq!(ids(host_blips(&ents, false, true)), vec![1, 2, 3]);
        assert!(host_blips(&ents, false, false).is_empty());
        let many: Vec<(u16, Option<bool>)> = (1..=100).map(|i| (i, Some(true))).collect();
        assert_eq!(host_blips(&many, true, true).len(), coop_net::MAX_MISSION_BLIPS);
    }
}
