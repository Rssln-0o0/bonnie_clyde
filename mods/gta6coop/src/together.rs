//! Getting together:
//!
//! - **Bring my partner here.** One player asks ([`Ask::BringYou`] with
//!   where they stand); the other sees "press the interact key to come" for
//!   15 s. If they press it they are moved two metres from the asker and say
//!   yes; if they let it run out, or decline, they say no. Nobody is moved
//!   while in a vehicle, down, or in a cutscene: they say no, and why.
//! - **Catch up after a cutscene.** On the guest only: when the host's
//!   cutscene or loading screen ends, or the guest's own does, and the host
//!   is far away on foot, the guest is offered a jump to them for 15 s.
//!
//! Teleports are done as `go_to_partner` in `commands.rs` does them
//! (`game::teleport`, half a metre above the ground); no new natives.

use std::time::{Duration, Instant};

use coop_net::{Ask, Event, PlayerState, activity, flags};
use larp_mod_api::menu::Ui;
use larp_mod_api::{Mod, Vector3, game, vk};

use crate::debug::{self, dlog};
use crate::feature::{Feature, Frame};
use crate::hud;
use crate::world;

/// The asker gives up waiting for an answer after this.
const ASK_WAIT: Duration = Duration::from_secs(20);
/// The one asked has this long to say yes.
const ANSWER_WITHIN: Duration = Duration::from_secs(15);
/// A catch-up offer stays open this long.
const OFFER_FOR: Duration = Duration::from_secs(15);
/// The host must be farther than this (m) for a catch-up to be offered.
const CATCH_UP_M: f32 = 100.0;
/// How far (m) from the spot a player is put.
const NEAR_M: f32 = 2.0;
/// Put this high (m) above the spot, to land on the ground.
const ABOVE_M: f32 = 0.5;
/// The farthest across the game's safe spot may be from the planned one.
const SAFE_MAX_M: f32 = 6.0;
/// The farthest up or down it may be.
const SAFE_MAX_UP_M: f32 = 3.0;

/// What has happened, for dumps and the summary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub asks_sent: u32,
    pub they_said_yes: u32,
    pub they_said_no: u32,
    pub no_answer: u32,
    pub asks_received: u32,
    pub accepted: u32,
    pub declined: u32,
    pub catch_ups_offered: u32,
    pub catch_ups_taken: u32,
}

/// An ask this player sent and waits on.
struct Sent {
    id: u32,
    at: Instant,
}

/// An ask from the partner, open for an answer.
struct Incoming {
    id: u32,
    pos: [f32; 3],
    at: Instant,
}

#[derive(Default)]
pub struct Together {
    /// Queued from the menu or a command, done in the next `step`.
    want_bring: bool,
    /// `Some(yes)`: answer the open ask (the `accept` / `decline` commands).
    want_answer: Option<bool>,
    want_catch_up: bool,
    sent: Option<Sent>,
    incoming: Option<Incoming>,
    offer: Option<Instant>,
    /// Whether the host, and this player, were last seen in a cutscene or
    /// loading; `None` before the first look.
    host_busy: Option<bool>,
    me_busy: Option<bool>,
    pub counts: Counts,
}

/// A key's name for a prompt (as `settings.txt` writes it).
pub fn key_label(key: u32) -> String {
    match key {
        k if (vk::F1..=vk::F12).contains(&k) => format!("F{}", k - vk::F1 + 1),
        vk::HOME => "Home".into(),
        vk::END => "End".into(),
        vk::INSERT => "Insert".into(),
        vk::DELETE => "Delete".into(),
        vk::PAGE_UP => "PageUp".into(),
        vk::PAGE_DOWN => "PageDown".into(),
        k => char::from_u32(k).filter(char::is_ascii_alphanumeric).map_or_else(|| "the interact key".into(), String::from),
    }
}

/// In a cutscene or a loading screen (or a fade).
pub fn busy(scene: bool, act: u8) -> bool {
    scene || act == activity::CUTSCENE || act == activity::LOADING
}

/// A cutscene or loading screen just ended.
pub fn ended(was: Option<bool>, now: bool) -> bool {
    was == Some(true) && !now
}

/// Whole seconds left of `within`, rounded up; `None` once it has run out.
pub fn secs_left(since: Duration, within: Duration) -> Option<u64> {
    within.checked_sub(since).filter(|d| !d.is_zero()).map(|d| d.as_secs() + u64::from(d.subsec_nanos() > 0))
}

/// Why this player cannot be moved to their partner now, if they cannot.
pub fn why_cannot_go(in_vehicle: bool, downed: bool, in_scene: bool) -> Option<&'static str> {
    if downed {
        Some("you are down")
    } else if in_vehicle {
        Some("you are in a vehicle")
    } else if in_scene {
        Some("you are in a cutscene")
    } else {
        None
    }
}

/// What a catch-up offer depends on.
#[derive(Clone, Copy, Debug, Default)]
pub struct CatchUp {
    pub enabled: bool,
    pub hosting: bool,
    /// Metres to the host.
    pub distance: f32,
    pub host_in_vehicle: bool,
    pub host_down: bool,
    pub host_busy: bool,
    pub me_in_vehicle: bool,
    pub me_down: bool,
    pub me_busy: bool,
}

/// Whether to offer a jump to the host, or why not.
pub fn catch_up_offer(c: &CatchUp) -> Result<(), &'static str> {
    if !c.enabled {
        Err("catch-up is off")
    } else if c.hosting {
        Err("this player hosts")
    } else if c.host_busy {
        Err("the host is still in a cutscene or loading")
    } else if c.me_busy {
        Err("this player is still in a cutscene or loading")
    } else if !c.distance.is_finite() || c.distance <= CATCH_UP_M {
        Err("the host is close enough")
    } else if c.host_in_vehicle {
        Err("the host is in a vehicle")
    } else if c.host_down {
        Err("the host is down")
    } else if c.me_in_vehicle {
        Err("this player is in a vehicle")
    } else if c.me_down {
        Err("this player is down")
    } else {
        Ok(())
    }
}

/// Where to put a player who comes to `pos`: [`NEAR_M`] short of it on the
/// way from `from` (or to its north when `from` is unknown or on top of
/// it), a little above the ground.
pub fn arrive_at(pos: [f32; 3], from: Option<[f32; 3]>) -> [f32; 3] {
    let (dx, dy) = from
        .map(|f| (f[0] - pos[0], f[1] - pos[1]))
        .and_then(|(dx, dy)| {
            let len = (dx * dx + dy * dy).sqrt();
            (len > 0.1).then(|| (dx / len, dy / len))
        })
        .unwrap_or((0.0, 1.0));
    [pos[0] + dx * NEAR_M, pos[1] + dy * NEAR_M, pos[2] + ABOVE_M]
}

/// [`NEAR_M`] behind someone at `pos` facing `heading` (as `go_to_partner`).
pub fn behind(pos: [f32; 3], heading: f32) -> [f32; 3] {
    let (dx, dy) = world::forward(heading);
    [pos[0] - dx * NEAR_M, pos[1] - dy * NEAR_M, pos[2] + ABOVE_M]
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn vec(p: [f32; 3]) -> Vector3 {
    Vector3::new(p[0], p[1], p[2])
}

/// This player's position: fresh from the game, else the last sample.
fn my_pos(m: &Mod, f: &Frame) -> Option<[f32; 3]> {
    f.me.and_then(|p| world::coords(m, p)).map(|v| [v.x, v.y, v.z]).or_else(|| f.me_state.map(|s| s.pos))
}

fn me_in_vehicle(m: &Mod, f: &Frame) -> bool {
    f.me_state.is_some_and(|s| s.vehicle.is_some()) || f.me.is_some_and(|p| world::vehicle_of(m, p).is_some())
}

fn me_in_scene(f: &Frame) -> bool {
    f.local_scene || f.me_state.is_some_and(|s| busy(s.scene, s.activity))
}

/// The spot to land on: the game's safe spot for `planned` when it is close
/// (within [`SAFE_MAX_M`] across and [`SAFE_MAX_UP_M`] up or down, so a
/// spot on another floor or across a wall isn't taken); else `planned` on
/// the ground under it (`ground`, when within [`SAFE_MAX_UP_M`]); else
/// `planned` as it is.
fn landing(planned: [f32; 3], safe: Option<[f32; 3]>, ground: Option<f32>) -> ([f32; 3], &'static str) {
    if let Some(s) = safe
        && flat(s, planned) <= SAFE_MAX_M
        && (s[2] - planned[2]).abs() <= SAFE_MAX_UP_M
    {
        return ([s[0], s[1], s[2] + ABOVE_M], "the game's safe spot");
    }
    let on_ground = ground
        .filter(|g| (g + ABOVE_M - planned[2]).abs() <= SAFE_MAX_UP_M)
        .map(|g| [planned[0], planned[1], g + ABOVE_M]);
    match (safe.is_some(), on_ground) {
        (true, Some(p)) => (p, "the planned spot on the ground (the game's safe spot was too far)"),
        (false, Some(p)) => (p, "the planned spot on the ground (the game found no safe spot)"),
        (true, None) => (planned, "the planned spot (safe spot too far, no ground found)"),
        (false, None) => (planned, "the planned spot (no safe spot, no ground found)"),
    }
}

/// Moves this player to `to`, or the game's safe spot next to it; a line
/// for the log either way.
fn teleport(m: &Mod, f: &Frame, to: [f32; 3]) -> Result<String, &'static str> {
    let me = f.me.ok_or("you are not in the world yet")?;
    let from = world::coords(m, me);
    let near = vec([to[0], to[1], to[2] - ABOVE_M]);
    let safe = world::safe_spot(m, near).map(|v| [v.x, v.y, v.z]);
    let ground = world::ground_z(m, near);
    let (to, which) = landing(to, safe, ground);
    game::teleport(m, me, vec(to)).ok_or("the game did not move you")?;
    Ok(format!("moved from {} to {} ({which})", from.map_or("?".into(), debug::v), debug::a3(to)))
}

impl Together {
    /// Sends the queued "bring my partner here".
    fn send_bring(&mut self, m: &Mod, f: &Frame) {
        self.want_bring = false;
        let name = &f.partner.name;
        if self.sent.is_some() {
            m.notify(&format!("co-op: already waiting for {name}"), 3000);
            return;
        }
        let Some(pos) = my_pos(m, f) else {
            dlog!(Info, "together", "bring: not sent, this player is not in the world");
            m.notify("co-op: you are not in the world yet", 3000);
            return;
        };
        match f.session.send_ask(Ask::BringYou { pos }) {
            Some(id) => {
                self.counts.asks_sent += 1;
                self.sent = Some(Sent { id, at: Instant::now() });
                dlog!(Info, "together", "bring: asked {name} to come to {} (ask #{id})", debug::a3(pos));
                m.notify(&format!("co-op: asked {name} to come to you"), 3000);
            }
            None => {
                dlog!(Info, "together", "bring: the ask was not sent (nobody to ask, or a bad position {})", debug::a3(pos));
                m.notify(&format!("co-op: could not ask {name}"), 3000);
            }
        }
    }

    /// Answers the open ask: `yes` moves this player first.
    fn answer(&mut self, m: &Mod, f: &Frame, yes: bool, why_no: &str) {
        let Some(ask) = self.incoming.take() else { return };
        let name = &f.partner.name;
        let mut said = yes;
        if yes {
            let blocked = why_cannot_go(me_in_vehicle(m, f), f.downed, me_in_scene(f));
            if let Some(why) = blocked {
                said = false;
                dlog!(Info, "together", "ask #{} from {name}: refused, {why}", ask.id);
                m.notify(&format!("co-op: you cannot go to {name}: {why}. Told them no."), 5000);
            } else {
                let to = arrive_at(ask.pos, my_pos(m, f));
                match teleport(m, f, to) {
                    Ok(line) => {
                        self.counts.accepted += 1;
                        dlog!(Info, "together", "ask #{} from {name}: accepted, {line}", ask.id);
                        m.notify(&format!("co-op: you are with {name}"), 3000);
                    }
                    Err(why) => {
                        said = false;
                        dlog!(Info, "together", "ask #{} from {name}: accepted but not moved: {why}", ask.id);
                        m.notify(&format!("co-op: could not go to {name}: {why}"), 5000);
                    }
                }
            }
        } else {
            dlog!(Info, "together", "ask #{} from {name}: no ({why_no})", ask.id);
            m.notify(&format!("co-op: told {name} no ({why_no})"), 3000);
        }
        if !said {
            self.counts.declined += 1;
        }
        let sent = f.session.send_answer(ask.id, said);
        dlog!(Debug, "together", "answer {said} to ask #{} sent: {sent}", ask.id);
    }

    /// Watches for cutscenes ending, and opens a catch-up offer if fit.
    fn watch_scenes(&mut self, m: &Mod, f: &Frame) {
        let me_now = me_in_scene(f);
        let me_ended = ended(self.me_busy, me_now);
        self.me_busy = Some(me_now);
        if f.hosting {
            self.host_busy = None;
            return;
        }
        let Some(them) = f.them else { return };
        let host_now = busy(them.scene, them.activity);
        let host_ended = ended(self.host_busy, host_now);
        self.host_busy = Some(host_now);
        if !(me_ended || host_ended) || self.offer.is_some() {
            return;
        }
        let c = self.catch_up_facts(m, f, them, host_now, me_now);
        let who = if host_ended { "the host's" } else { "this player's" };
        match catch_up_offer(&c) {
            Ok(()) => {
                self.offer = Some(Instant::now());
                self.counts.catch_ups_offered += 1;
                dlog!(Info, "together", "catch-up: {who} cutscene ended, host {:.0} m away: offered", c.distance);
            }
            Err(why) => dlog!(Info, "together", "catch-up: {who} cutscene ended, not offered: {why} ({:.0} m)", c.distance),
        }
    }

    fn catch_up_facts(&self, m: &Mod, f: &Frame, them: &PlayerState, host_busy: bool, me_busy: bool) -> CatchUp {
        CatchUp {
            enabled: f.settings.catch_up,
            hosting: f.hosting,
            distance: my_pos(m, f).map_or(f32::NAN, |p| flat(p, them.pos)),
            host_in_vehicle: them.vehicle.is_some(),
            host_down: them.flags & flags::DOWNED != 0 || them.dead,
            host_busy,
            me_in_vehicle: me_in_vehicle(m, f),
            me_down: f.downed,
            me_busy,
        }
    }

    /// Jumps to the host now, for an open offer.
    fn take_catch_up(&mut self, m: &Mod, f: &Frame) {
        self.offer = None;
        let name = &f.partner.name;
        let Some(them) = f.them else { return };
        if them.vehicle.is_some() {
            dlog!(Info, "together", "catch-up: not taken, {name} got in a vehicle");
            m.notify(&format!("co-op: {name} is in a vehicle now: wait until they are on foot"), 4000);
            return;
        }
        if let Some(why) = why_cannot_go(me_in_vehicle(m, f), f.downed, me_in_scene(f)) {
            dlog!(Info, "together", "catch-up: not taken, {why}");
            m.notify(&format!("co-op: cannot jump to {name}: {why}"), 4000);
            return;
        }
        match teleport(m, f, behind(them.pos, them.heading)) {
            Ok(line) => {
                self.counts.catch_ups_taken += 1;
                dlog!(Info, "together", "catch-up: taken, {line}");
                m.notify(&format!("co-op: you are with {name}"), 3000);
            }
            Err(why) => {
                dlog!(Info, "together", "catch-up: failed, {why}");
                m.notify(&format!("co-op: could not jump to {name}: {why}"), 4000);
            }
        }
    }
}

impl Feature for Together {
    fn name(&self) -> &'static str {
        "together"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        let name = f.partner.name.clone();
        let key = key_label(f.settings.interact_key);
        // The interact key serves one prompt a frame.
        let mut interact = f.interact;
        if self.want_bring {
            self.send_bring(m, f);
        }
        self.watch_scenes(m, f);

        // The partner's ask comes first: it is urgent and has a deadline.
        if let Some(ask) = &self.incoming {
            let left = secs_left(ask.at.elapsed(), ANSWER_WITHIN);
            if let Some(yes) = self.want_answer.take() {
                self.answer(m, f, yes, "you declined");
            } else if left.is_none() {
                self.answer(m, f, false, "no answer in time");
            } else if interact {
                interact = false;
                self.answer(m, f, true, "");
            } else if let Some(left) = left {
                let why = why_cannot_go(me_in_vehicle(m, f), f.downed, me_in_scene(f));
                let line = match why {
                    Some(why) => format!("{name} asks you to come to them, but {why} ({left} s)"),
                    None => format!("{name} asks you to come to them: press {key} ({left} s)"),
                };
                return Some((line, true));
            }
        }
        self.want_answer = None;

        if let Some(at) = self.offer {
            match secs_left(at.elapsed(), OFFER_FOR) {
                None => {
                    self.offer = None;
                    self.want_catch_up = false;
                    dlog!(Info, "together", "catch-up: offer ran out");
                }
                Some(left) => {
                    if interact || self.want_catch_up {
                        self.want_catch_up = false;
                        self.take_catch_up(m, f);
                    } else if let Some(them) = f.them {
                        let away = my_pos(m, f).map_or_else(|| "far".to_owned(), |p| hud::distance_text(flat(p, them.pos)));
                        return Some((format!("Press {key} to jump to {name} ({away} away, {left} s)"), false));
                    }
                }
            }
        }
        self.want_catch_up = false;

        if let Some(sent) = &self.sent {
            match secs_left(sent.at.elapsed(), ASK_WAIT) {
                None => {
                    dlog!(Info, "together", "bring: no answer from {name} to ask #{} in {} s: gave up", sent.id, ASK_WAIT.as_secs());
                    self.sent = None;
                    self.counts.no_answer += 1;
                    m.notify(&format!("co-op: {name} did not answer"), 3000);
                }
                Some(left) => return Some((format!("Waiting for {name} to come ({left} s)"), false)),
            }
        }
        None
    }

    fn idle(&mut self, m: &Mod, _me: Option<larp_mod_api::Guid>) {
        if self.want_bring {
            self.want_bring = false;
            dlog!(Info, "together", "bring: dropped, no partner");
            m.notify("co-op: no partner to bring", 3000);
        }
        self.want_answer = None;
        self.want_catch_up = false;
    }

    fn on_event(&mut self, m: &Mod, f: &Frame, e: &Event) {
        let name = &f.partner.name;
        match e {
            Event::Asked { id, ask: Ask::BringYou { pos } } => {
                self.counts.asks_received += 1;
                if let Some(old) = self.incoming.take() {
                    dlog!(Info, "together", "ask #{} from {name} replaced by #{id}: no to the old one", old.id);
                    f.session.send_answer(old.id, false);
                }
                dlog!(Info, "together", "{name} asks this player to come to {} (ask #{id})", debug::a3(*pos));
                self.incoming = Some(Incoming { id: *id, pos: *pos, at: Instant::now() });
            }
            Event::Answered { to, yes } if self.sent.as_ref().is_some_and(|s| s.id == *to) => {
                self.sent = None;
                if *yes {
                    self.counts.they_said_yes += 1;
                    dlog!(Info, "together", "bring: {name} said yes to ask #{to}");
                    m.notify(&format!("co-op: {name} came to you"), 4000);
                } else {
                    self.counts.they_said_no += 1;
                    dlog!(Info, "together", "bring: {name} said no to ask #{to}");
                    m.notify(&format!("co-op: {name} did not come (said no, or could not)"), 4000);
                }
            }
            _ => {}
        }
    }

    fn menu(&mut self, ui: &mut Ui, connected: bool) {
        if !connected {
            return;
        }
        if self.incoming.is_some() {
            if ui.button("Go to my partner (they asked)") {
                self.want_answer = Some(true);
            }
            if ui.button("Say no to my partner") {
                self.want_answer = Some(false);
            }
        }
        if self.offer.is_some() && ui.button("Jump to the host now") {
            self.want_catch_up = true;
        }
        if ui.button_with("Bring my partner here", if self.sent.is_some() { "waiting" } else { "" }) {
            self.want_bring = true;
        }
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        Some(match words.first().copied()? {
            "bring" if self.sent.is_some() => Err("already waiting for your partner's answer".into()),
            "bring" => {
                self.want_bring = true;
                Ok("asking your partner to come to you".into())
            }
            "accept" | "decline" if self.incoming.is_none() => Err("nobody has asked you to come".into()),
            "accept" => {
                self.want_answer = Some(true);
                Ok("going to your partner".into())
            }
            "decline" => {
                self.want_answer = Some(false);
                Ok("telling your partner no".into())
            }
            "catchup" if self.offer.is_none() => Err("no catch-up offer is open".into()),
            "catchup" => {
                self.want_catch_up = true;
                Ok("jumping to the host".into())
            }
            _ => return None,
        })
    }

    fn reset(&mut self, _m: &Mod, _me: Option<larp_mod_api::Guid>) {
        if self.sent.is_some() || self.incoming.is_some() || self.offer.is_some() {
            dlog!(Info, "together", "reset: dropped the open asks and offers");
        }
        let counts = self.counts;
        *self = Self { counts, ..Self::default() };
    }

    fn describe(&self) -> String {
        let c = &self.counts;
        format!(
            "asks sent {} (yes {}, no {}, unanswered {}), received {} (accepted {}, declined {}), catch-ups offered {} taken {}",
            c.asks_sent, c.they_said_yes, c.they_said_no, c.no_answer, c.asks_received, c.accepted, c.declined, c.catch_ups_offered, c.catch_ups_taken
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit() -> CatchUp {
        CatchUp { enabled: true, distance: 250.0, ..CatchUp::default() }
    }

    #[test]
    fn catch_up_offered_only_when_fit() {
        assert_eq!(catch_up_offer(&fit()), Ok(()));
        let no = |c: CatchUp| catch_up_offer(&c).is_err();
        assert!(no(CatchUp { enabled: false, ..fit() }));
        assert!(no(CatchUp { hosting: true, ..fit() }));
        assert!(no(CatchUp { distance: 100.0, ..fit() }), "100 m is close enough");
        assert!(no(CatchUp { distance: f32::NAN, ..fit() }), "unknown distance");
        assert!(no(CatchUp { host_in_vehicle: true, ..fit() }));
        assert!(no(CatchUp { host_down: true, ..fit() }));
        assert!(no(CatchUp { host_busy: true, ..fit() }));
        assert!(no(CatchUp { me_in_vehicle: true, ..fit() }));
        assert!(no(CatchUp { me_down: true, ..fit() }));
        assert!(no(CatchUp { me_busy: true, ..fit() }));
        assert_eq!(catch_up_offer(&CatchUp { distance: 100.5, ..fit() }), Ok(()));
    }

    #[test]
    fn scenes_end_on_the_falling_edge() {
        assert!(ended(Some(true), false));
        assert!(!ended(Some(false), false));
        assert!(!ended(Some(true), true));
        assert!(!ended(None, false), "the first look is not an end");
        assert!(busy(true, activity::FREE));
        assert!(busy(false, activity::CUTSCENE));
        assert!(busy(false, activity::LOADING));
        assert!(!busy(false, activity::MISSION));
        assert!(!busy(false, activity::PAUSED));
    }

    #[test]
    fn time_left_rounds_up_and_runs_out() {
        let s = Duration::from_secs;
        assert_eq!(secs_left(s(0), ANSWER_WITHIN), Some(15));
        assert_eq!(secs_left(Duration::from_millis(14_100), ANSWER_WITHIN), Some(1));
        assert_eq!(secs_left(s(15), ANSWER_WITHIN), None);
        assert_eq!(secs_left(s(40), ASK_WAIT), None);
        assert_eq!(secs_left(Duration::from_millis(500), ASK_WAIT), Some(20));
    }

    #[test]
    fn going_is_refused_with_a_reason() {
        assert_eq!(why_cannot_go(false, false, false), None);
        assert_eq!(why_cannot_go(true, false, false), Some("you are in a vehicle"));
        assert_eq!(why_cannot_go(false, true, false), Some("you are down"));
        assert_eq!(why_cannot_go(false, false, true), Some("you are in a cutscene"));
        assert_eq!(why_cannot_go(true, true, true), Some("you are down"));
    }

    #[test]
    fn the_safe_spot_is_taken_only_when_close() {
        let planned = [10.0, 0.0, 5.5];
        // Close: taken, lifted like the planned spot.
        let (to, why) = landing(planned, Some([12.0, 1.0, 5.2]), Some(1.0));
        assert_eq!(to, [12.0, 1.0, 5.2 + ABOVE_M]);
        assert_eq!(why, "the game's safe spot");
        // Too far across, or another floor: the planned spot.
        assert_eq!(landing(planned, Some([20.0, 0.0, 5.0]), None).0, planned);
        assert_eq!(landing(planned, Some([10.0, 0.0, 12.0]), None).0, planned);
        // None found.
        assert_eq!(landing(planned, None, None).0, planned);
        // No safe spot but ground just below: put on it.
        let (to, why) = landing(planned, None, Some(4.0));
        assert_eq!(to, [10.0, 0.0, 4.0 + ABOVE_M]);
        assert!(why.contains("on the ground"), "{why}");
        // Ground far below (a roof edge, a bridge): not taken.
        assert_eq!(landing(planned, None, Some(-20.0)).0, planned);
    }

    #[test]
    fn arriving_lands_two_metres_short() {
        let to = arrive_at([10.0, 0.0, 5.0], Some([110.0, 0.0, 9.0]));
        assert!((to[0] - 12.0).abs() < 1e-4 && to[1].abs() < 1e-4 && (to[2] - 5.5).abs() < 1e-4, "{to:?}");
        let to = arrive_at([10.0, 0.0, 5.0], None);
        assert!((flat(to, [10.0, 0.0, 5.0]) - NEAR_M).abs() < 1e-4, "{to:?}");
        let to = arrive_at([10.0, 0.0, 5.0], Some([10.0, 0.0, 5.0]));
        assert!((flat(to, [10.0, 0.0, 5.0]) - NEAR_M).abs() < 1e-4, "on top of it: {to:?}");
        let b = behind([0.0, 0.0, 0.0], 0.0);
        assert!(b[0].abs() < 1e-4 && (b[1] + NEAR_M).abs() < 1e-4 && (b[2] - ABOVE_M).abs() < 1e-4, "{b:?}");
    }

    #[test]
    fn key_labels() {
        assert_eq!(key_label(vk::key('h')), "H");
        assert_eq!(key_label(vk::F1), "F1");
        assert_eq!(key_label(vk::HOME), "Home");
        assert_eq!(key_label(0x05), "the interact key");
    }

    #[test]
    fn commands_need_something_open() {
        let mut t = Together::default();
        assert!(t.command(&["accept"]).is_some_and(|r| r.is_err()));
        assert!(t.command(&["decline"]).is_some_and(|r| r.is_err()));
        assert!(t.command(&["catchup"]).is_some_and(|r| r.is_err()));
        assert!(t.command(&["bring"]).is_some_and(|r| r.is_ok()));
        assert!(t.want_bring);
        assert!(t.command(&["other"]).is_none());
        t.incoming = Some(Incoming { id: 1, pos: [0.0; 3], at: Instant::now() });
        assert!(t.command(&["accept"]).is_some_and(|r| r.is_ok()));
        assert_eq!(t.want_answer, Some(true));
    }
}
