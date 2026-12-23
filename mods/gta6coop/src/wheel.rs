//! Driver swap: riding in the copy of the partner's car, ask to take the
//! wheel; once they agree, this player drives and they ride.
//!
//! The one who asks sits beside the partner's stand-in in the copy of the
//! partner's car; the one asked drives their own car with the asker's
//! stand-in beside them. On the interact key the one asked moves over to a
//! passenger seat and, once there, answers yes; the asker then moves to
//! the wheel of the copy, which from then on is the asker's own car
//! (`partner.rs` adopts it). Each game's stand-in follows the other
//! player's new seat on its own, from their states: no more messages.
//!
//! Asked while not driving with them aboard, or while the car is moving,
//! the answer is no, with the reason shown.

use std::time::{Duration, Instant};

use coop_net::{Ask, Event};
use larp_mod_api::menu::Ui;
use larp_mod_api::{Guid, Mod, Vector3};

use crate::debug::dlog;
use crate::feature::{Feature, Frame};
use crate::world;

/// How long an ask waits for their answer.
const WAIT_FOR: Duration = Duration::from_secs(20);
/// How long their ask is offered before it is answered no.
const OFFER_FOR: Duration = Duration::from_secs(15);
/// Faster than this (m/s), the wheel is not handed over.
const SLOW_MPS: f32 = 3.0;
/// Moving a player into a seat: tried again this often, given up after.
const MOVE_EVERY: Duration = Duration::from_millis(700);
const MOVE_FOR: Duration = Duration::from_secs(3);
/// A short line (an answer, a refusal) shows this long.
const NOTE_FOR: Duration = Duration::from_secs(5);
/// After a swap, the new seat is kept this long: a player the game takes
/// out of the car meanwhile is put back, at most `KEEP_TRIES` times. (In a
/// field test the host was out of the car 2.4 s after moving over, with
/// nothing from this mod in between.)
const KEEP_FOR: Duration = Duration::from_secs(6);
const KEEP_TRIES: u8 = 3;

/// Whether this player may ask for the wheel: riding (not driving) in the
/// copy of their car.
pub fn may_ask(in_their_car: bool, seat: Option<i8>) -> Result<(), &'static str> {
    match (in_their_car, seat) {
        (false, _) => Err("you are not riding in their car"),
        (true, Some(-1)) => Err("you are already driving"),
        (true, None) => Err("your seat could not be read"),
        (true, Some(_)) => Ok(()),
    }
}

/// Whether this player may hand the wheel over: driving their own car,
/// the partner aboard, (nearly) stopped, not down.
pub fn may_hand_over(driving: bool, they_aboard: bool, speed: f32, downed: bool) -> Result<(), &'static str> {
    if downed {
        Err("you are down")
    } else if !driving {
        Err("you are not driving")
    } else if !they_aboard {
        Err("they are not in your car")
    } else if speed > SLOW_MPS {
        Err("the car is moving: slow down first")
    } else {
        Ok(())
    }
}

/// What the swap has done, for dumps and the summary.
#[derive(Clone, Debug, Default)]
struct Counts {
    asked: u64,
    took: u64,
    refused: u64,
    unanswered: u64,
    offered: u64,
    gave: u64,
    declined: u64,
    /// Put back into the seat after the game took this player out.
    kept: u64,
}

/// The seat a swap just put this player in, kept for a while.
#[derive(Clone, Copy, Debug)]
struct Kept {
    car: Guid,
    seat: i32,
    since: Instant,
    tries: u8,
}

/// A player being moved into a seat: which car, which seat, since when,
/// last tried when; and, for the one asked, the ask to answer once there.
#[derive(Clone, Copy, Debug)]
struct Moving {
    car: Guid,
    seat: i32,
    since: Instant,
    last: Instant,
    answer: Option<u32>,
}

#[derive(Default)]
pub struct Wheel {
    /// The menu or `mod coop wheel` asked for the wheel: sent next step.
    want: bool,
    /// Riding in the copy of their car, so the menu offers the ask.
    can_ask: bool,
    /// This player's ask on its way: its number, since when, in which car.
    waiting: Option<(u32, Instant, Guid)>,
    /// Their ask: its number, and since when.
    offer: Option<(u32, Instant)>,
    /// This player being moved over (to the wheel, or out of it).
    moving: Option<Moving>,
    /// The seat a finished swap put this player in.
    kept: Option<Kept>,
    /// A line to show for a while.
    note: Option<(String, Instant)>,
    counts: Counts,
}

fn speed_of(m: &Mod, car: Guid) -> f32 {
    world::velocity(m, car).map_or(0.0, |v| (v.x * v.x + v.y * v.y + v.z * v.z).sqrt())
}

impl Wheel {
    fn say(&mut self, m: &Mod, line: String) {
        m.notify(&format!("co-op: {line}"), 5000);
        self.note = Some((line, Instant::now()));
    }

    /// Sends the ask, if this player rides in the copy of their car.
    fn ask(&mut self, m: &Mod, f: &Frame) {
        let name = &f.partner.name;
        if self.waiting.is_some() {
            dlog!(Info, "wheel", "already waiting for {name}'s answer");
            return;
        }
        let car = f.me.zip(f.their_car).and_then(|(p, c)| (world::vehicle_of(m, p) == Some(c)).then_some(c));
        let seat = f.me.zip(car).and_then(|(p, c)| world::seat_of(m, p, c));
        if let Err(why) = may_ask(car.is_some(), seat) {
            dlog!(Info, "wheel", "not asking {name} for the wheel: {why} (their car {:?}, your seat {seat:?})", f.their_car);
            self.say(m, format!("can't ask for the wheel: {why}"));
            return;
        }
        let Some(car) = car else { return };
        match f.session.send_ask(Ask::TakeWheel) {
            Some(id) => {
                self.counts.asked += 1;
                self.waiting = Some((id, Instant::now(), car));
                dlog!(Info, "wheel", "asked {name} for the wheel of {car} (ask #{id}, you in seat {seat:?})");
            }
            None => {
                dlog!(Warn, "wheel", "could not ask {name} for the wheel: nobody to ask");
                self.say(m, format!("could not ask {name}"));
            }
        }
    }

    /// Why this player cannot hand the wheel over now, else their car.
    fn hand_over_check(&self, m: &Mod, f: &Frame) -> Result<Guid, &'static str> {
        let me = f.me.ok_or("you are not in the world")?;
        let car = world::vehicle_of(m, me).ok_or("you are not in a car")?;
        let driving = world::seat_of(m, me, car) == Some(-1);
        let aboard = f.stand_in.is_some_and(|s| world::vehicle_of(m, s) == Some(car));
        may_hand_over(driving, aboard, speed_of(m, car), f.downed).map(|()| car)
    }

    /// The key went down on their ask: this player moves to a passenger
    /// seat; the answer goes once they sit there (see [`Wheel::moved`]).
    fn give(&mut self, m: &Mod, f: &Frame, id: u32, car: Guid) {
        let Some(me) = f.me else { return };
        let name = &f.partner.name;
        // A free passenger seat; in a full car (a two-seater), the one the
        // stand-in sits in: it is taken out, and seated at the wheel by
        // `partner.rs` once their state says they drive.
        let seat = match world::free_passenger_seat(m, car) {
            Some(s) => s,
            None => {
                let theirs = f.stand_in.and_then(|s| world::seat_of(m, s, car).map(|seat| (s, seat)));
                let Some((stand_in, seat)) = theirs.filter(|(_, seat)| *seat >= 0) else {
                    dlog!(Info, "wheel", "no passenger seat to move to in {car}: answering {name} no");
                    f.session.send_answer(id, false);
                    self.counts.declined += 1;
                    self.say(m, "no free seat to move over to".to_owned());
                    return;
                };
                dlog!(Info, "wheel", "no free passenger seat in {car}: taking {name}'s stand-in out of seat {seat} so you can move over");
                step_out(m, stand_in);
                i32::from(seat)
            }
        };
        dlog!(Info, "wheel", "you let {name} drive: moving you to seat {seat} of {car} (ask #{id})");
        world::put_in(m, me, car, seat);
        let now = Instant::now();
        self.moving = Some(Moving { car, seat, since: now, last: now, answer: Some(id) });
    }

    /// Their yes came: this player moves to the wheel of the copy of their
    /// car (their stand-in is taken out of it first; `partner.rs` seats it
    /// beside this player and adopts the car).
    fn take(&mut self, m: &Mod, f: &Frame, car: Guid) {
        let Some(me) = f.me else { return };
        if world::vehicle_of(m, me) != Some(car) {
            dlog!(Info, "wheel", "{} said yes, but you are no longer in {car}", f.partner.name);
            self.say(m, format!("{} said yes, but you left the car", f.partner.name));
            return;
        }
        if let Some(driver) = world::ped_in_seat(m, car, -1).filter(|d| *d != me) {
            dlog!(Info, "wheel", "taking {driver} (their stand-in: {}) out of the driver's seat of {car}", f.stand_in == Some(driver));
            step_out(m, driver);
        }
        world::set_exclusive_driver(m, car, Guid::NONE);
        world::put_in(m, me, car, -1);
        let now = Instant::now();
        self.moving = Some(Moving { car, seat: -1, since: now, last: now, answer: None });
        dlog!(Info, "wheel", "{} said yes: moving you to the wheel of {car}", f.partner.name);
    }

    /// A player being moved into a seat: done, tried again, or given up.
    fn moved(&mut self, m: &Mod, f: &Frame) {
        let Some(mv) = self.moving else { return };
        let Some(me) = f.me else { return };
        let name = f.partner.name.clone();
        let seat = world::seat_of(m, me, mv.car);
        if seat.is_some() && seat.map(i32::from) == Some(mv.seat) {
            self.moving = None;
            self.kept = Some(Kept { car: mv.car, seat: mv.seat, since: Instant::now(), tries: 0 });
            dlog!(Info, "wheel", "you sit in seat {} of {} after {:.2} s", mv.seat, mv.car, mv.since.elapsed().as_secs_f32());
            if let Some(id) = mv.answer {
                let sent = f.session.send_answer(id, true);
                self.counts.gave += 1;
                dlog!(Info, "wheel", "answered {name} yes (ask #{id}, sent {sent})");
                self.say(m, format!("{name} drives now"));
            } else {
                self.counts.took += 1;
                self.say(m, format!("you drive now; {name} rides"));
            }
            return;
        }
        if mv.since.elapsed() >= MOVE_FOR {
            self.moving = None;
            dlog!(Warn, "wheel", "could not move you to seat {} of {} within {} s (you are in seat {seat:?})", mv.seat, mv.car, MOVE_FOR.as_secs());
            if let Some(id) = mv.answer {
                f.session.send_answer(id, false);
                self.counts.declined += 1;
                self.say(m, format!("could not move you over: told {name} no"));
            } else {
                self.say(m, "could not move you to the wheel".to_owned());
            }
            return;
        }
        if mv.last.elapsed() >= MOVE_EVERY {
            dlog!(Debug, "wheel", "you are in seat {seat:?}, not {} yet: trying again", mv.seat);
            if mv.answer.is_none()
                && let Some(driver) = world::ped_in_seat(m, mv.car, -1).filter(|d| *d != me)
            {
                dlog!(Debug, "wheel", "{driver} is back at the wheel: taking it out again");
                step_out(m, driver);
            }
            world::put_in(m, me, mv.car, mv.seat);
            self.moving = Some(Moving { last: Instant::now(), ..mv });
        }
    }
}

impl Wheel {
    /// Just after a swap: a player the game took out of the car is put
    /// back in the seat the swap gave them (not once they chose to leave
    /// it for another seat, or the window passed).
    fn keep(&mut self, m: &Mod, f: &Frame) {
        let Some(k) = self.kept else { return };
        let Some(me) = f.me else { return };
        if k.since.elapsed() >= KEEP_FOR || f.downed {
            self.kept = None;
            return;
        }
        match world::vehicle_of(m, me) {
            Some(car) if car == k.car => {}
            Some(other) => {
                dlog!(Info, "wheel", "you are in another car ({other}) after the swap: no longer keeping seat {} of {}", k.seat, k.car);
                self.kept = None;
            }
            None => {
                let taken = world::ped_in_seat(m, k.car, k.seat);
                if !world::exists(m, k.car) || taken.is_some() || k.tries >= KEEP_TRIES {
                    dlog!(Warn, "wheel", "out of {} {:.1} s after the swap, and not put back: car there {}, seat {} taken by {taken:?}, tries {}", k.car, k.since.elapsed().as_secs_f32(), world::exists(m, k.car), k.seat, k.tries);
                    self.kept = None;
                    return;
                }
                let driver = world::ped_in_seat(m, k.car, -1);
                dlog!(Warn, "wheel", "the game took you out of {} {:.1} s after the swap (driver now {driver:?}, stand-in {:?}): back into seat {}", k.car, k.since.elapsed().as_secs_f32(), f.stand_in, k.seat);
                world::put_in(m, me, k.car, k.seat);
                self.counts.kept += 1;
                self.kept = Some(Kept { tries: k.tries + 1, ..k });
            }
        }
    }
}

/// Takes `ped` out of its car, beside it (as `partner.rs` does before a
/// copy is deleted).
fn step_out(m: &Mod, ped: Guid) {
    if let Some(at) = world::coords(m, ped) {
        world::stop(m, ped);
        world::place(m, ped, Vector3::new(at.x + 2.0, at.y, at.z), world::heading(m, ped).unwrap_or(0.0));
    }
}

impl Feature for Wheel {
    fn name(&self) -> &'static str {
        "wheel"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        let name = f.partner.name.clone();
        let car = f.me.zip(f.their_car).and_then(|(p, c)| (world::vehicle_of(m, p) == Some(c)).then_some(c));
        self.can_ask = car.is_some() && f.me.zip(car).and_then(|(p, c)| world::seat_of(m, p, c)).is_some_and(|s| s != -1);
        if std::mem::take(&mut self.want) {
            self.ask(m, f);
        }
        self.keep(m, f);
        if self.moving.is_some() {
            self.moved(m, f);
            if self.moving.is_some() {
                return Some(("Moving over...".to_owned(), false));
            }
        }
        if let Some((id, since, car)) = self.waiting {
            let still_in = f.me.and_then(|p| world::vehicle_of(m, p)) == Some(car);
            if !still_in {
                dlog!(Info, "wheel", "you left {name}'s car: no longer waiting for an answer to ask #{id}");
                self.waiting = None;
            } else if since.elapsed() >= WAIT_FOR {
                self.counts.unanswered += 1;
                dlog!(Info, "wheel", "{name} did not answer ask #{id} within {} s", WAIT_FOR.as_secs());
                self.waiting = None;
                self.say(m, format!("{name} did not answer"));
            } else {
                let left = WAIT_FOR.saturating_sub(since.elapsed()).as_secs();
                return Some((format!("Waiting for {name}... ({left} s)"), false));
            }
        }
        if let Some((id, since)) = self.offer {
            match self.hand_over_check(m, f) {
                Err(why) => {
                    self.offer = None;
                    self.counts.declined += 1;
                    let sent = f.session.send_answer(id, false);
                    dlog!(Info, "wheel", "{name}'s ask #{id} for the wheel answered no: {why} (sent {sent})");
                    self.say(m, format!("can't let {name} drive: {why}"));
                }
                Ok(_) if since.elapsed() >= OFFER_FOR => {
                    self.offer = None;
                    self.counts.declined += 1;
                    let sent = f.session.send_answer(id, false);
                    dlog!(Info, "wheel", "{name}'s ask #{id} for the wheel was not taken up within {} s: answered no (sent {sent})", OFFER_FOR.as_secs());
                    self.say(m, format!("you kept the wheel; {name} was told no"));
                }
                Ok(car) if f.interact => {
                    self.offer = None;
                    self.give(m, f, id, car);
                    return Some(("Moving over...".to_owned(), false));
                }
                Ok(_) => {
                    let key = crate::key_name(f.settings.interact_key);
                    let left = OFFER_FOR.saturating_sub(since.elapsed()).as_secs();
                    return Some((format!("{name} wants to drive: press {key} to let them ({left} s)"), true));
                }
            }
        }
        match &self.note {
            Some((line, at)) if at.elapsed() < NOTE_FOR => Some((line.clone(), false)),
            Some(_) => {
                self.note = None;
                None
            }
            None => None,
        }
    }

    fn on_event(&mut self, m: &Mod, f: &Frame, e: &Event) {
        let name = f.partner.name.clone();
        match *e {
            Event::Asked { id, ask: Ask::TakeWheel } => {
                self.counts.offered += 1;
                if let Some((old, _)) = self.offer.take() {
                    dlog!(Info, "wheel", "{name} asked again (#{id}): the earlier ask #{old} is answered no");
                    f.session.send_answer(old, false);
                }
                if self.moving.is_some() {
                    dlog!(Info, "wheel", "{name} asks for the wheel (#{id}) while you are being moved: no");
                    f.session.send_answer(id, false);
                    self.counts.declined += 1;
                    return;
                }
                match self.hand_over_check(m, f) {
                    Ok(car) => {
                        dlog!(Info, "wheel", "{name} asks to drive your car {car} (ask #{id}): offered for {} s", OFFER_FOR.as_secs());
                        self.offer = Some((id, Instant::now()));
                    }
                    Err(why) => {
                        self.counts.declined += 1;
                        let sent = f.session.send_answer(id, false);
                        dlog!(Info, "wheel", "{name} asks to drive (ask #{id}), but {why}: answered no (sent {sent})");
                        self.say(m, format!("{name} asked to drive, but {why}"));
                    }
                }
            }
            Event::Answered { to, yes } => {
                let Some((id, since, car)) = self.waiting else { return };
                if to != id {
                    return;
                }
                self.waiting = None;
                dlog!(Info, "wheel", "{name} answered ask #{id} for the wheel {} after {:.1} s", if yes { "yes" } else { "no" }, since.elapsed().as_secs_f32());
                if yes {
                    self.take(m, f, car);
                } else {
                    self.counts.refused += 1;
                    self.say(m, format!("{name} keeps the wheel"));
                }
            }
            _ => {}
        }
    }

    fn menu(&mut self, ui: &mut Ui, connected: bool) {
        if connected && self.can_ask && self.waiting.is_none() && ui.button("Ask to take the wheel") {
            self.want = true;
        }
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        match words {
            ["wheel"] => {
                self.want = true;
                Some(Ok("asking your partner for the wheel".to_owned()))
            }
            _ => None,
        }
    }

    fn reset(&mut self, _m: &Mod, _me: Option<Guid>) {
        if self.waiting.is_some() || self.offer.is_some() || self.moving.is_some() {
            dlog!(Info, "wheel", "session over: dropping the ask {:?}, the offer {:?}, the move {:?}", self.waiting.map(|w| w.0), self.offer.map(|o| o.0), self.moving.map(|mv| mv.seat));
        }
        let counts = std::mem::take(&mut self.counts);
        *self = Wheel { counts, ..Wheel::default() };
    }

    fn describe(&self) -> String {
        let c = &self.counts;
        let mut out = format!("asked {} (took the wheel {}, told no {}, unanswered {}); asked {} (gave the wheel {}, said no {}); put back in the seat {}", c.asked, c.took, c.refused, c.unanswered, c.offered, c.gave, c.declined, c.kept);
        if let Some((id, since, _)) = self.waiting {
            out.push_str(&format!("; waiting on ask #{id} for {:.0} s", since.elapsed().as_secs_f32()));
        }
        if let Some((id, since)) = self.offer {
            out.push_str(&format!("; their ask #{id} offered for {:.0} s", since.elapsed().as_secs_f32()));
        }
        if let Some(mv) = self.moving {
            out.push_str(&format!("; moving you to seat {}", mv.seat));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_passenger_in_their_car_may_ask() {
        assert_eq!(may_ask(true, Some(0)), Ok(()));
        assert_eq!(may_ask(true, Some(2)), Ok(()));
        assert!(may_ask(true, Some(-1)).is_err(), "already driving");
        assert!(may_ask(false, Some(0)).is_err(), "another car");
        assert!(may_ask(true, None).is_err(), "seat unknown");
    }

    #[test]
    fn the_wheel_is_handed_over_only_stopped_with_them_aboard() {
        assert_eq!(may_hand_over(true, true, 0.5, false), Ok(()));
        assert_eq!(may_hand_over(true, true, SLOW_MPS, false), Ok(()));
        assert_eq!(may_hand_over(true, true, 10.0, false), Err("the car is moving: slow down first"));
        assert_eq!(may_hand_over(false, true, 0.0, false), Err("you are not driving"));
        assert_eq!(may_hand_over(true, false, 0.0, false), Err("they are not in your car"));
        assert_eq!(may_hand_over(true, true, 0.0, true), Err("you are down"));
    }

    #[test]
    fn the_command_queues_the_ask() {
        let mut w = Wheel::default();
        assert!(w.command(&["wheel"]).is_some_and(|r| r.is_ok()));
        assert!(w.want);
        assert!(w.command(&["bring"]).is_none());
    }
}
