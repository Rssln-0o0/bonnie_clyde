//! Story flow: what each player is doing (free roam, mission, cutscene,
//! paused, loading) on the HUD, with mission end notices both ways, and an
//! offer to switch character when the story makes both players the same
//! protagonist.
//!
//! What this game build can tell: a loading screen
//! (`GET_IS_LOADING_SCREEN_ACTIVE`), a faded-out screen
//! (`IS_SCREEN_FADED_OUT`), a character switch in progress
//! (`IS_PLAYER_SWITCH_IN_PROGRESS`) and, by the game timer standing still
//! while frames go on (`GET_GAME_TIMER`), the pause menu. None of these are
//! confirmed in this build yet, so the first answer of each is logged. The
//! catalogue has no mission flag (no `GET_MISSION_FLAG`), so a mission is
//! never reported from this game for now; the notices for it are ready for
//! when one is found. Whether a mission was passed or failed is a guess
//! either way: "failed" when the player was dead or down in its last 10 s.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use coop_net::{Role, activity, flags};
use larp_mod_api::menu::Ui;
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Result4, game};

use crate::debug::dlog;
use crate::feature::{Feature, Frame};
use crate::{sync, world};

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
    ("GET_GAME_TIMER", n::GET_GAME_TIMER),
    ("GET_IS_LOADING_SCREEN_ACTIVE", n::GET_IS_LOADING_SCREEN_ACTIVE),
    ("IS_PLAYER_SWITCH_IN_PROGRESS", n::IS_PLAYER_SWITCH_IN_PROGRESS),
    ("IS_SCREEN_FADED_OUT", n::IS_SCREEN_FADED_OUT),
    ("SET_PLAYER_MODEL", n::SET_PLAYER_MODEL),
];

/// How long the slower reads are kept before they are read again.
const READ_EVERY: Duration = Duration::from_millis(200);
/// The game timer standing still this long, while frames go on, reads as paused.
const PAUSED_AFTER: Duration = Duration::from_millis(300);
/// How long a change of the partner's activity shows on the HUD.
const NOTICE_FOR: Duration = Duration::from_secs(8);
/// Dead or down this close to a mission's end reads as a failure.
const FAIL_WINDOW: Duration = Duration::from_secs(10);
/// How long the offer to switch character stands.
const OFFER_FOR: Duration = Duration::from_secs(20);
/// How long a model may take to load before the switch gives up.
const LOAD_FOR: Duration = Duration::from_secs(5);
/// How long after `SET_PLAYER_MODEL` the player's model is looked at.
const CHECK_AFTER: Duration = Duration::from_millis(1500);
const CHECK_UNTIL: Duration = Duration::from_secs(4);

/// What the natives said about this game, before a cutscene is counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Reads {
    loading: bool,
    faded_out: bool,
    switching: bool,
    paused: bool,
    mission: bool,
}

/// The activity these reads and the cutscene flag add up to. A loading
/// screen or fade comes first (a cutscene often starts and ends with one),
/// then the pause menu (the gameplay camera stops there, which looks like a
/// cutscene), then a cutscene, then a mission.
fn classify(r: Reads, scene: bool) -> u8 {
    if r.loading || r.faded_out || r.switching {
        activity::LOADING
    } else if r.paused {
        activity::PAUSED
    } else if scene {
        activity::CUTSCENE
    } else if r.mission {
        activity::MISSION
    } else {
        activity::FREE
    }
}

/// The reads kept between samples, and what has been logged.
#[derive(Default)]
struct Probe {
    reads: Reads,
    read_at: Option<Instant>,
    /// The game timer and when it last moved.
    timer: Option<i32>,
    timer_moved: Option<Instant>,
    /// The natives whose first answer has been logged (by index in `NATIVES`).
    told: u8,
    last: Option<u8>,
}

thread_local! {
    static PROBE: RefCell<Probe> = RefCell::new(Probe::default());
}

impl Probe {
    /// Logs the first answer (or refusal) of an untested native once.
    fn first(&mut self, bit: u8, name: &str, answer: Option<bool>) {
        if self.told & (1 << bit) == 0 {
            self.told |= 1 << bit;
            match answer {
                Some(v) => dlog!(Info, "story", "{name} answers ({v} now; not yet confirmed in this build)"),
                None => dlog!(Warn, "story", "{name} could not be called: that part of the activity is never reported"),
            }
        }
    }

    fn read(&mut self, m: &Mod, now: Instant) {
        if self.read_at.is_some_and(|t| now.duration_since(t) < READ_EVERY) {
            return;
        }
        self.read_at = Some(now);
        let loading = nat!(m, GET_IS_LOADING_SCREEN_ACTIVE, &Args::new()).map(|r| r.bool());
        self.first(0, "GET_IS_LOADING_SCREEN_ACTIVE", loading);
        let faded = nat!(m, IS_SCREEN_FADED_OUT, &Args::new()).map(|r| r.bool());
        self.first(1, "IS_SCREEN_FADED_OUT", faded);
        let switching = nat!(m, IS_PLAYER_SWITCH_IN_PROGRESS, &Args::new()).map(|r| r.bool());
        self.first(2, "IS_PLAYER_SWITCH_IN_PROGRESS", switching);
        if self.told & (1 << 3) == 0 {
            self.told |= 1 << 3;
            dlog!(Info, "story", "no mission-flag native in this build's catalogue: a mission is not reported from this game");
        }
        self.reads = Reads {
            loading: loading.unwrap_or(false),
            faded_out: faded.unwrap_or(false),
            switching: switching.unwrap_or(false),
            paused: self.reads.paused,
            mission: false,
        };
    }

    /// The pause menu, from the game timer standing still: read every
    /// sample, as the timer moves on between them.
    fn paused(&mut self, m: &Mod, now: Instant) -> bool {
        let timer = game::game_timer(m);
        crate::debug::native("GET_GAME_TIMER", timer.is_some());
        self.first(4, "GET_GAME_TIMER", timer.map(|t| t != 0));
        let Some(t) = timer else { return false };
        if self.timer != Some(t) {
            self.timer = Some(t);
            self.timer_moved = Some(now);
            return false;
        }
        self.timer_moved.is_some_and(|at| now.duration_since(at) >= PAUSED_AFTER)
    }
}

/// What the story has this player doing now (a [`coop_net::activity`]
/// value). `scene`: a cutscene, as `sync.rs` reads it. Cheap enough for each
/// sample: the slower reads are kept for 200 ms. Changes are logged once.
pub fn activity(m: &Mod, scene: bool) -> u8 {
    PROBE.with_borrow_mut(|p| {
        let now = Instant::now();
        p.read(m, now);
        p.reads.paused = p.paused(m, now);
        let a = classify(p.reads, scene);
        if p.last != Some(a) {
            dlog!(Info, "story", "this player is {} now ({:?}, cutscene {scene})", activity::name(a), p.reads);
            p.last = Some(a);
        }
        a
    })
}

/// The HUD words for a player starting `a`.
fn notice(name: &str, a: u8) -> String {
    match a {
        activity::MISSION => format!("{name} started a mission"),
        activity::CUTSCENE => format!("{name} is in a cutscene"),
        activity::PAUSED => format!("{name} is paused"),
        activity::LOADING => format!("{name} is loading"),
        _ => format!("{name} is free roaming again"),
    }
}

/// "failed" when the player was dead or down within the last 10 s of a
/// mission, otherwise "ended": the game does not say which it was.
fn end_word(bad_at: Option<Instant>, now: Instant) -> &'static str {
    if bad_at.is_some_and(|t| now.saturating_duration_since(t) <= FAIL_WINDOW) { "failed" } else { "ended" }
}

/// What happened to a mission in one update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mission {
    Started,
    /// `failed` is a guess (see [`end_word`]).
    Ended { failed: bool },
}

/// One player's activity over time.
#[derive(Default)]
struct Watch {
    last: Option<u8>,
    /// When it last changed, for the notice (not set by a first FREE).
    since: Option<Instant>,
    in_mission: bool,
    /// When the player was last seen dead or down.
    bad_at: Option<Instant>,
}

impl Watch {
    /// A new reading. A mission ends only on FREE: a cutscene, pause or
    /// fade in between does not end it.
    fn update(&mut self, a: u8, bad: bool, now: Instant) -> Option<Mission> {
        if bad {
            self.bad_at = Some(now);
        }
        if self.last != Some(a) {
            if self.last.is_some() || a != activity::FREE {
                self.since = Some(now);
            }
            self.last = Some(a);
        }
        match a {
            activity::MISSION if !self.in_mission => {
                self.in_mission = true;
                Some(Mission::Started)
            }
            activity::FREE if self.in_mission => {
                self.in_mission = false;
                Some(Mission::Ended { failed: end_word(self.bad_at, now) == "failed" })
            }
            _ => None,
        }
    }

    /// The HUD line about this player: always while paused or loading,
    /// and for a while after any other change.
    fn line(&self, name: &str, now: Instant) -> Option<String> {
        let a = self.last?;
        let fresh = self.since.is_some_and(|t| now.saturating_duration_since(t) < NOTICE_FOR);
        (matches!(a, activity::PAUSED | activity::LOADING) || fresh).then(|| notice(name, a))
    }
}

/// The character to switch to, or why not now.
fn may_switch(mine: Option<Role>, scene: bool, in_vehicle: bool, downed: bool, dead: bool) -> Result<Role, &'static str> {
    let mine = mine.ok_or("the mod does not know which character you play")?;
    if scene {
        Err("not during a cutscene")
    } else if in_vehicle {
        Err("get out of the vehicle first")
    } else if downed || dead {
        Err("not while you are down")
    } else {
        Ok(mine.other())
    }
}

/// Whether the offer to switch shows now.
fn offer_open(same: bool, gave_up: bool, since: Option<Instant>, now: Instant) -> bool {
    same && !gave_up && since.is_some_and(|t| now.saturating_duration_since(t) < OFFER_FOR)
}

fn model_of_role(r: Role) -> u64 {
    match r {
        Role::Jason => world::JASON,
        Role::Lucia => world::LUCIA,
    }
}

/// A character switch under way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Switch {
    #[default]
    Idle,
    Loading { to: Role, at: Instant },
    Checking { to: Role, at: Instant },
}

#[derive(Default)]
pub struct Story {
    them: Watch,
    mine: Watch,
    /// Both play the same character: since when, and whether the switch
    /// already failed for this pairing.
    same_since: Option<Instant>,
    same: bool,
    gave_up: bool,
    switch: Switch,
    /// Asked for from the menu or the command.
    wanted: bool,
    notices: u32,
    tried: u32,
    switched: u32,
}

impl Story {
    fn start_switch(&mut self, m: &Mod, to: Role) {
        dlog!(Info, "story", "switching this player to {} (experimental, SET_PLAYER_MODEL is untested)", to.name());
        m.notify(&format!("co-op: switching to {}...", to.name()), 3000);
        self.tried += 1;
        self.switch = Switch::Loading { to, at: Instant::now() };
    }

    fn give_up(&mut self, m: &Mod, to: Role, why: &str) {
        dlog!(Warn, "story", "switch to {} failed: {why}", to.name());
        m.notify(&format!("co-op: switch to {} in the game yourself", to.name()), 8000);
        self.gave_up = true;
        self.switch = Switch::Idle;
    }

    /// Moves a switch under way on, checking it is still safe.
    fn drive_switch(&mut self, m: &Mod, f: &Frame, safe: Result<Role, &'static str>) {
        match self.switch {
            Switch::Idle => {}
            Switch::Loading { to, at } => {
                if let Err(why) = safe {
                    dlog!(Info, "story", "switch to {} called off: {why}", to.name());
                    m.notify(&format!("co-op: switch called off: {why}"), 5000);
                    self.switch = Switch::Idle;
                    return;
                }
                let model = model_of_role(to);
                if world::load_model(m, model) {
                    let r = nat!(m, SET_PLAYER_MODEL, &Args::new().int(0).u64(model).bool(false));
                    dlog!(Info, "story", "SET_PLAYER_MODEL(0, {model:#x}, false) {}", if r.is_some() { "called" } else { "could not be called" });
                    if r.is_none() {
                        self.give_up(m, to, "SET_PLAYER_MODEL could not be called");
                        return;
                    }
                    self.switch = Switch::Checking { to, at: Instant::now() };
                } else if at.elapsed() >= LOAD_FOR {
                    self.give_up(m, to, "the model did not load in 5 s");
                }
            }
            Switch::Checking { to, at } => {
                if at.elapsed() < CHECK_AFTER {
                    return;
                }
                let model = game::player_ped(m).and_then(|p| world::model_of(m, p));
                if model == Some(model_of_role(to)) {
                    dlog!(Info, "story", "switch worked: the player is {} now (ped {:?} before)", to.name(), f.me);
                    m.notify(&format!("co-op: you play {} now", to.name()), 5000);
                    self.switched += 1;
                    self.switch = Switch::Idle;
                } else if at.elapsed() >= CHECK_UNTIL {
                    self.give_up(m, to, &format!("the player's model is still {model:#x?}"));
                }
            }
        }
    }
}

impl Feature for Story {
    fn name(&self) -> &'static str {
        "story"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        let now = Instant::now();
        let name = f.partner.name.as_str();

        // The partner's activity, and their missions.
        if let Some(t) = f.them {
            let a = if t.activity > activity::MAX { activity::FREE } else { t.activity };
            let was = self.them.last;
            let bad = t.dead || t.flags & flags::DOWNED != 0;
            let event = self.them.update(a, bad, now);
            if was != Some(a) {
                dlog!(Info, "story", "{name} is {} now", activity::name(a));
            }
            match event {
                Some(Mission::Ended { failed }) => {
                    let word = if failed { "failed" } else { "ended" };
                    dlog!(Info, "story", "{name}'s mission {word} (passed or failed is a guess: failed when dead or down in its last 10 s)");
                    m.notify(&format!("co-op: {name}'s mission {word}"), 6000);
                    self.notices += 1;
                }
                Some(Mission::Started) => dlog!(Info, "story", "{name} started a mission"),
                None => {}
            }
        }

        // This player's own missions: told here only; the partner's game sees them in the activity.
        if let Some(s) = f.me_state {
            let bad = s.dead || f.downed;
            match self.mine.update(s.activity, bad, now) {
                Some(Mission::Ended { failed }) => {
                    let word = if failed { "failed" } else { "ended" };
                    dlog!(Info, "story", "this player's mission {word} (a guess, as above)");
                    m.notify(&format!("co-op: your mission {word}"), 6000);
                    self.notices += 1;
                }
                Some(Mission::Started) => dlog!(Info, "story", "this player started a mission"),
                None => {}
            }
        }

        // Both the same character: offer a switch.
        let from_model = f.me_state.and_then(|s| sync::role_of_model(s.model));
        let mine = from_model.or(f.settings.role);
        let same = mine.is_some() && mine == f.partner.role;
        if same != self.same {
            self.same = same;
            if same {
                self.same_since = Some(now);
                dlog!(Info, "story", "{name} now plays {} as this player does: offering a switch", mine.map_or("?", Role::name));
            } else {
                self.same_since = None;
                self.gave_up = false;
            }
        }
        let in_vehicle = f.me_state.is_some_and(|s| s.vehicle.is_some());
        let dead = f.me_state.is_some_and(|s| s.dead);
        let safe = may_switch(mine, f.local_scene, in_vehicle, f.downed, dead);
        if self.wanted {
            self.wanted = false;
            match (self.switch, safe) {
                (Switch::Idle, Ok(to)) => self.start_switch(m, to),
                (Switch::Idle, Err(why)) => m.notify(&format!("co-op: can't switch now: {why}"), 5000),
                _ => {}
            }
        }
        self.drive_switch(m, f, safe);

        if self.switch == Switch::Idle
            && offer_open(self.same, self.gave_up, self.same_since, now)
            && let Ok(to) = safe
        {
            if f.interact {
                self.same_since = None;
                self.start_switch(m, to);
            } else {
                let key = crate::key_name(f.settings.interact_key);
                return Some((format!("{name} now plays {}: press {key} to switch to {}", to.other().name(), to.name()), true));
            }
        }

        self.them.line(name, now).map(|l| (l, false))
    }

    fn menu(&mut self, ui: &mut Ui, connected: bool) {
        if connected && ui.button("Switch to the other character (experimental)") {
            self.wanted = true;
        }
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        match words {
            [w] if w.eq_ignore_ascii_case("switch") => {
                self.wanted = true;
                Some(Ok("switching to the other character (experimental) while connected, unless in a cutscene, a vehicle or down".into()))
            }
            _ => None,
        }
    }

    fn reset(&mut self, _m: &Mod, _me: Option<Guid>) {
        let (notices, tried, switched) = (self.notices, self.tried, self.switched);
        *self = Story { notices, tried, switched, ..Story::default() };
    }

    fn natives(&self) -> &'static [(&'static str, u64)] {
        NATIVES
    }

    fn describe(&self) -> String {
        format!(
            "partner {}, me {}; mission notices {}; switches tried {}, worked {}{}",
            self.them.last.map_or("unknown", activity::name),
            self.mine.last.map_or("unknown", activity::name),
            self.notices,
            self.tried,
            self.switched,
            if self.gave_up { "; gave up on switching for this pairing" } else { "" }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_beats_pause_beats_cutscene_beats_mission() {
        let r = Reads { loading: true, paused: true, mission: true, ..Reads::default() };
        assert_eq!(classify(r, true), activity::LOADING);
        assert_eq!(classify(Reads { faded_out: true, ..Reads::default() }, false), activity::LOADING);
        assert_eq!(classify(Reads { paused: true, mission: true, ..Reads::default() }, true), activity::PAUSED);
        assert_eq!(classify(Reads { mission: true, ..Reads::default() }, true), activity::CUTSCENE);
        assert_eq!(classify(Reads { mission: true, ..Reads::default() }, false), activity::MISSION);
        assert_eq!(classify(Reads::default(), false), activity::FREE);
    }

    #[test]
    fn notices_name_the_player() {
        assert_eq!(notice("Ann", activity::MISSION), "Ann started a mission");
        assert_eq!(notice("Ann", activity::CUTSCENE), "Ann is in a cutscene");
        assert_eq!(notice("Ann", activity::PAUSED), "Ann is paused");
    }

    #[test]
    fn a_mission_fails_only_with_a_recent_death() {
        let t0 = Instant::now();
        assert_eq!(end_word(None, t0), "ended");
        assert_eq!(end_word(Some(t0), t0 + Duration::from_secs(3)), "failed");
        assert_eq!(end_word(Some(t0), t0 + Duration::from_secs(30)), "ended");
    }

    #[test]
    fn a_mission_ends_on_free_roam_not_on_a_cutscene() {
        let t0 = Instant::now();
        let mut w = Watch::default();
        assert_eq!(w.update(activity::FREE, false, t0), None);
        assert_eq!(w.line("Ann", t0), None, "a first free roam is no news");
        assert_eq!(w.update(activity::MISSION, false, t0), Some(Mission::Started));
        assert_eq!(w.update(activity::CUTSCENE, false, t0), None);
        assert_eq!(w.update(activity::MISSION, true, t0), None);
        let later = t0 + Duration::from_secs(5);
        assert_eq!(w.update(activity::FREE, false, later), Some(Mission::Ended { failed: true }));
        assert_eq!(w.update(activity::MISSION, false, later), Some(Mission::Started));
        let much_later = later + Duration::from_secs(60);
        assert_eq!(w.update(activity::FREE, false, much_later), Some(Mission::Ended { failed: false }));
    }

    #[test]
    fn the_hud_line_lasts_a_while_except_when_paused() {
        let t0 = Instant::now();
        let mut w = Watch::default();
        w.update(activity::CUTSCENE, false, t0);
        assert_eq!(w.line("Ann", t0).as_deref(), Some("Ann is in a cutscene"));
        assert_eq!(w.line("Ann", t0 + Duration::from_secs(9)), None);
        w.update(activity::PAUSED, false, t0);
        assert_eq!(w.line("Ann", t0 + Duration::from_secs(60)).as_deref(), Some("Ann is paused"));
    }

    #[test]
    fn switching_is_never_offered_when_unsafe() {
        assert_eq!(may_switch(Some(Role::Jason), false, false, false, false), Ok(Role::Lucia));
        assert!(may_switch(None, false, false, false, false).is_err());
        assert!(may_switch(Some(Role::Jason), true, false, false, false).is_err());
        assert!(may_switch(Some(Role::Jason), false, true, false, false).is_err());
        assert!(may_switch(Some(Role::Jason), false, false, true, false).is_err());
        assert!(may_switch(Some(Role::Jason), false, false, false, true).is_err());
    }

    #[test]
    fn the_offer_stands_for_twenty_seconds() {
        let t0 = Instant::now();
        assert!(offer_open(true, false, Some(t0), t0 + Duration::from_secs(5)));
        assert!(!offer_open(true, false, Some(t0), t0 + Duration::from_secs(21)));
        assert!(!offer_open(true, true, Some(t0), t0));
        assert!(!offer_open(false, false, Some(t0), t0));
        assert!(!offer_open(true, false, None, t0));
    }
}
