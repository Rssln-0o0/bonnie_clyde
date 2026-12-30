//! The native self-test: one press from the menu tries, on this player and
//! their own car, each native the co-op features use that nobody has seen
//! work in this game build yet, and says which work: on screen (top right)
//! and in the log.
//!
//! Everything is put back afterwards: the money, the siren, the blip, and
//! the police stars (cleared only if there were none before).

use std::time::{Duration, Instant};

use larp_mod_api::panel::{Panel, Surface};
use larp_mod_api::{Guid, Mod, Tone, Vector3};

use crate::debug::dlog;
use crate::{team, vicehook, world};

/// When each later check runs, after the start.
const CHECK_AT: Duration = Duration::from_secs(2);
const CLEARED_AT: Duration = Duration::from_secs(3);
const END_AT: Duration = Duration::from_secs(8);
/// How long the results stay on screen.
const SHOW_FOR: Duration = Duration::from_secs(25);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Works,
    Fails,
    /// Read, or for the eye to judge.
    Note,
}

#[derive(Default)]
pub struct SelfTest {
    started: Option<Instant>,
    stage: u8,
    results: Vec<(String, Outcome)>,
    blip: Option<i32>,
    car: Option<Guid>,
    siren_was: Option<bool>,
    wanted_before: Option<u8>,
    done_at: Option<Instant>,
}

/// The verdict on a native from what it gave.
fn verdict<T>(got: Option<T>) -> Outcome {
    if got.is_some() { Outcome::Works } else { Outcome::Fails }
}

impl SelfTest {
    /// Whether the self-test (or its results) is on screen.
    pub fn running(&self) -> bool {
        self.done_at.is_none_or(|t| t.elapsed() < SHOW_FOR)
    }

    fn add(&mut self, line: String, outcome: Outcome) {
        let word = match outcome {
            Outcome::Works => "WORKS",
            Outcome::Fails => "FAILS",
            Outcome::Note => "note",
        };
        dlog!(Info, "selftest", "{word}: {line}");
        self.results.push((line, outcome));
    }

    /// One frame. False once it is over and its results have been shown.
    pub fn step(&mut self, m: &Mod, me: Option<Guid>, down_setting: i32) -> bool {
        if !self.running() {
            m.hide_panel(Surface::Hud);
            return false;
        }
        let Some(me) = me else {
            if self.started.is_none() && self.stage < 4 {
                self.add("no player in the world yet: try again in a moment".into(), Outcome::Fails);
                self.finish(m);
            }
            return true;
        };
        let started = *self.started.get_or_insert_with(Instant::now);
        let at = world::coords(m, me).unwrap_or(Vector3::new(0.0, 0.0, 0.0));
        let since = started.elapsed();
        match self.stage {
            0 => {
                dlog!(Info, "selftest", "started");
                self.first(m, me, at, down_setting);
                self.stage = 1;
                self.show(m);
            }
            1 if since >= CHECK_AT => {
                self.second(m, me);
                self.stage = 2;
                self.show(m);
            }
            2 if since >= CLEARED_AT => {
                if self.wanted_before == Some(0) {
                    let now = world::wanted(m, me);
                    self.add(format!("stars cleared again: {now:?} left"), if now == Some(0) { Outcome::Works } else { Outcome::Fails });
                }
                if let (Some(car), Some(was)) = (self.car, self.siren_was) {
                    let back = world::siren_on(m, car) == was;
                    self.add(format!("siren put back: {}", if back { "yes" } else { "no" }), if back { Outcome::Works } else { Outcome::Fails });
                }
                self.stage = 3;
                self.show(m);
            }
            3 if since >= END_AT => {
                if let Some(b) = self.blip.take() {
                    world::remove_blip(m, b);
                    let gone = !world::blip_exists(m, b);
                    self.add(format!("removing the blip: {}", if gone { "gone" } else { "still there" }), if gone { Outcome::Works } else { Outcome::Fails });
                }
                self.finish(m);
            }
            _ => {}
        }
        // A name over the player's head, for the eye to judge.
        if self.stage < 4
            && let Some((x, y)) = world::screen_point(m, Vector3::new(at.x, at.y, at.z + 1.15))
        {
            vicehook::label("co-op name tag test", x, y - 0.03, 1.0, 0x7EC8_FFFF);
        }
        true
    }

    /// Everything that can be read or set at once.
    fn first(&mut self, m: &Mod, me: Guid, at: Vector3, down_setting: i32) {
        match (world::health(m, me), world::max_health(m, me)) {
            (Some(h), Some(max)) if max > 0 => {
                let t = team::threshold(max, down_setting);
                self.add(format!("health {h} of {max}: you would go down at {t}"), Outcome::Works);
            }
            (h, max) => self.add(format!("health not readable ({h:?} of {max:?}): no revive"), Outcome::Fails),
        }
        self.add(format!("weapon in hand {:08x}, aiming {}", world::weapon(m, me), world::free_aiming(m)), Outcome::Note);
        // Money: one dollar on, read back, and off again.
        match world::money(m, me) {
            None => self.add("money not readable: no shared money".into(), Outcome::Fails),
            Some(v) => {
                world::set_money(m, me, v + 1);
                let plus = world::money(m, me);
                world::set_money(m, me, v);
                let back = world::money(m, me);
                let works = plus == Some(v + 1) && back == Some(v);
                self.add(format!("money ${v}: +$1 read {plus:?}, put back {back:?}"), if works { Outcome::Works } else { Outcome::Fails });
            }
        }
        // Police: a report now, the stars read in a moment.
        self.wanted_before = world::wanted(m, me);
        match self.wanted_before {
            None => self.add("stars not readable: no shared wanted level".into(), Outcome::Fails),
            Some(w) => {
                world::raise_wanted(m, me, w.saturating_add(1));
                self.add(format!("{w} stars; asked for one more (result follows)"), Outcome::Note);
            }
        }
        // A blip with a name, at your feet.
        self.blip = world::add_blip(m, at, true);
        match self.blip {
            Some(b) => {
                world::label_blip(m, b, "co-op self-test");
                let there = world::blip_exists(m, b);
                self.add(format!("blip {b} at your feet (named \"co-op self-test\"?)"), if there { Outcome::Works } else { Outcome::Fails });
            }
            None => self.add("the game gave no blip: no partner on the map".into(), Outcome::Fails),
        }
        let point = world::screen_point(m, Vector3::new(at.x, at.y, at.z + 1.15));
        self.add(format!("screen point over your head {point:?}"), verdict(point));
        if crate::runtime::custom_hud() {
            self.add("\"co-op name tag test\" over your head?".into(), Outcome::Note);
        } else {
            self.add("names over heads need VODKA (ViceHook)".into(), Outcome::Note);
        }
        self.add(format!("your waypoint: {:?}", world::waypoint(m).map(|w| (w.x.round(), w.y.round()))), Outcome::Note);
        // Bring and catch-up land on the game's safe spot next to the target:
        // each way of asking, so a run shows which this build answers.
        let probe = Vector3::new(at.x + 2.0, at.y, at.z);
        let tries: Vec<String> = world::SAFE_SPOT_TRIES
            .iter()
            .map(|&(g, f)| {
                let how = format!("{}{}", if g { "ground" } else { "free" }, if f != 0 { format!("+{f}") } else { String::new() });
                match world::safe_spot_with(m, probe, g, f) {
                    Some(s) => format!("{how} {:.1} m off, {:+.1} m up", ((s.x - probe.x).powi(2) + (s.y - probe.y).powi(2)).sqrt(), s.z - at.z),
                    None => format!("{how} none"),
                }
            })
            .collect();
        let any = tries.iter().any(|s| !s.ends_with("none"));
        self.add(format!("safe spot 2 m away: {}", tries.join("; ")), if any { Outcome::Works } else { Outcome::Fails });
        match world::ground_z(m, probe) {
            Some(z) => self.add(format!("ground 2 m away at {:+.1} m from your feet (bring's fallback)", z - at.z), if (z - at.z).abs() < 3.0 { Outcome::Works } else { Outcome::Fails }),
            None => self.add("no ground found 2 m away: bring lands on the planned spot as it is".into(), Outcome::Fails),
        }
        // The car: its details, and the siren flipped.
        self.car = world::vehicle_of(m, me);
        match self.car {
            None => self.add("not in a car: siren skipped (sit in one, run it again)".into(), Outcome::Note),
            Some(car) => {
                self.add(format!("car: doors {:06b}, engine {}, body {:?}", world::open_doors(m, car), world::engine_running(m, car), world::body(m, car)), Outcome::Note);
                let was = world::siren_on(m, car);
                self.siren_was = Some(was);
                world::set_siren(m, car, !was);
            }
        }
    }

    /// The results of the report and the siren, then both put back.
    fn second(&mut self, m: &Mod, me: Guid) {
        if let Some(before) = self.wanted_before {
            let after = world::wanted(m, me);
            let works = after.is_some_and(|a| a > before);
            self.add(format!("police report: {before} -> {after:?} stars"), if works { Outcome::Works } else { Outcome::Fails });
            if before == 0 {
                world::clear_wanted(m, me);
            }
        }
        if let (Some(car), Some(was)) = (self.car, self.siren_was) {
            let now = world::siren_on(m, car);
            self.add(format!("siren switched: {was} -> {now} (no siren: stays off)"), if now != was { Outcome::Works } else { Outcome::Fails });
            world::set_siren(m, car, was);
        }
    }

    fn finish(&mut self, m: &Mod) {
        self.stage = 4;
        self.done_at = Some(Instant::now());
        let works = self.results.iter().filter(|(_, o)| *o == Outcome::Works).count();
        let fails = self.results.iter().filter(|(_, o)| *o == Outcome::Fails).count();
        dlog!(Info, "selftest", "done: {works} work, {fails} fail");
        m.notify(&format!("co-op self-test: {works} work, {fails} fail (top right, and in the log)"), 6000);
        self.show(m);
    }

    fn show(&self, m: &Mod) {
        let mut p = Panel::new(58);
        p.title(if self.stage >= 4 { "Co-op self-test: done" } else { "Co-op self-test: running..." });
        for (line, outcome) in &self.results {
            let (mark, tone) = match outcome {
                Outcome::Works => ("ok ", Tone::Good),
                Outcome::Fails => ("NO ", Tone::RED),
                Outcome::Note => ("   ", Tone::Dim),
            };
            p.text(format!(" {mark}{line}"), tone);
        }
        m.show_panel(Surface::Hud, &p);
    }
}
