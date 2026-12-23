//! Melee and swimming, for the stand-in.
//!
//! The sender adds two body bits to each state ([`coop_net::flags::MELEE`],
//! [`coop_net::flags::DIVING`]) from natives not yet confirmed in this
//! build (`IS_PED_IN_MELEE_COMBAT`, `IS_PED_SWIMMING_UNDER_WATER`): the
//! first answer of each is logged, and a native that cannot be called or
//! answers nonsense is switched off for the game run. `SWIMMING` itself was
//! already sent (`world::body_flags`).
//!
//! The receiver (`partner.rs`) keeps the stand-in with them in the water:
//! a go-to task cannot follow a diver down, so a swimming or diving partner
//! is snapped to sooner, in all three axes ([`water_order`]). Melee is only
//! logged for now: the catalogue's melee tasks (`TASK_PUT_PED_DIRECTLY_INTO_MELEE`,
//! `_SET_PED_MELEE_ACTION`) need a target and arguments nobody has tried,
//! and a stand-in swinging at the wrong ped would be worse than none.

use std::sync::Mutex;

use coop_net::{PlayerState, flags};
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Vector3};

use crate::debug::dlog;
use crate::partner::Order;

pub const NATIVES: &[(&str, u64)] = &[
    ("IS_PED_IN_MELEE_COMBAT", n::IS_PED_IN_MELEE_COMBAT),
    ("IS_PED_SWIMMING_UNDER_WATER", n::IS_PED_SWIMMING_UNDER_WATER),
];

/// Samples in a row of "under water" without "swimming" before diving is
/// taken for nonsense (about 5 s at 20 states a second).
const DIVING_ALONE: u32 = 100;
/// Samples in a row of melee before it is taken for nonsense (5 minutes).
const MELEE_FOREVER: u32 = 20 * 300;

/// What the sender knows of the two natives.
struct Sense {
    /// Their first answers are logged.
    told_melee: bool,
    told_diving: bool,
    /// Switched off for the game run, and why.
    melee_off: Option<&'static str>,
    diving_off: Option<&'static str>,
    melee_run: u32,
    diving_alone: u32,
}

static SENSE: Mutex<Sense> = Mutex::new(Sense { told_melee: false, told_diving: false, melee_off: None, diving_off: None, melee_run: 0, diving_alone: 0 });

/// What one native said: `None` when it could not be called.
type Answer = Option<bool>;

impl Sense {
    /// The bits to add, from the natives' answers this sample and the body
    /// bits already read. Pure apart from its own counters.
    fn bits(&mut self, melee: Answer, diving: Answer, body: u16) -> u16 {
        let mut out = 0;
        if self.melee_off.is_none() {
            match melee {
                None => self.melee_off = Some("IS_PED_IN_MELEE_COMBAT could not be called"),
                Some(true) => {
                    self.melee_run += 1;
                    if self.melee_run > MELEE_FOREVER {
                        self.melee_off = Some("IS_PED_IN_MELEE_COMBAT said yes for 5 minutes on end");
                    } else {
                        out |= flags::MELEE;
                    }
                }
                Some(false) => self.melee_run = 0,
            }
        }
        if self.diving_off.is_none() {
            match diving {
                None => self.diving_off = Some("IS_PED_SWIMMING_UNDER_WATER could not be called"),
                Some(true) if body & flags::SWIMMING == 0 => {
                    self.diving_alone += 1;
                    if self.diving_alone > DIVING_ALONE {
                        self.diving_off = Some("IS_PED_SWIMMING_UNDER_WATER said yes out of the water for 5 s");
                    }
                }
                Some(true) => {
                    self.diving_alone = 0;
                    out |= flags::DIVING;
                }
                Some(false) => self.diving_alone = 0,
            }
        }
        out
    }
}

fn ask(m: &Mod, hash: u64, name: &'static str, ped: Guid) -> Answer {
    let r = m.call(hash, &Args::new().guid(ped));
    crate::debug::native(name, r.is_some());
    r.map(|r| r.bool())
}

/// The melee and diving bits for this player's ped, given the body bits
/// already read. Each native is asked only while it is trusted.
pub fn sample(m: &Mod, me: Guid, body: u16) -> u16 {
    let mut s = SENSE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let melee = s.melee_off.is_none().then(|| ask(m, n::IS_PED_IN_MELEE_COMBAT, "IS_PED_IN_MELEE_COMBAT", me)).flatten();
    let diving = s.diving_off.is_none().then(|| ask(m, n::IS_PED_SWIMMING_UNDER_WATER, "IS_PED_SWIMMING_UNDER_WATER", me)).flatten();
    let (melee_was, diving_was) = (s.melee_off, s.diving_off);
    // A native not asked (switched off) is not "could not be called".
    let melee = if melee_was.is_some() { Some(false) } else { melee };
    let diving = if diving_was.is_some() { Some(false) } else { diving };
    if !s.told_melee && melee_was.is_none() {
        s.told_melee = true;
        dlog!(Info, "moves", "IS_PED_IN_MELEE_COMBAT first answer: {melee:?} (not yet confirmed in this build)");
    }
    if !s.told_diving && diving_was.is_none() {
        s.told_diving = true;
        dlog!(Info, "moves", "IS_PED_SWIMMING_UNDER_WATER first answer: {diving:?} (not yet confirmed in this build)");
    }
    let bits = s.bits(melee, diving, body);
    if melee_was.is_none()
        && let Some(why) = s.melee_off
    {
        dlog!(Warn, "moves", "melee is not sent for the rest of this game run: {why}");
    }
    if diving_was.is_none()
        && let Some(why) = s.diving_off
    {
        dlog!(Warn, "moves", "diving is not sent for the rest of this game run: {why}");
    }
    bits
}

/// How far a swimming stand-in may be from them before it is put there
/// (m, all three axes); a diving one sooner, as a go-to cannot take it down.
const SWIM_SNAP_M: f32 = 4.0;
const DIVE_SNAP_M: f32 = 2.5;

/// In the water: the order that keeps the stand-in with them, when the
/// usual on-foot one will not do. `None` on land, or when the usual order
/// (a go-to, which swims at the surface) is fine.
pub fn water_order(ped_at: Vector3, s: &PlayerState) -> Option<Order> {
    if !s.has(flags::SWIMMING) && !s.has(flags::DIVING) {
        return None;
    }
    let at = Vector3::new(s.pos[0], s.pos[1], s.pos[2]);
    let off = ped_at.distance(at);
    if s.has(flags::DIVING) {
        // Under water only placing keeps up; close enough, it floats.
        return Some(if off > DIVE_SNAP_M { Order::Snap { at, heading: s.heading } } else { Order::Hold });
    }
    (off > SWIM_SNAP_M).then_some(Order::Snap { at, heading: s.heading })
}

/// What changed in the water and in melee between two states' bits, to
/// log: a line each.
pub fn changes(prev: u16, now: u16) -> Vec<&'static str> {
    let mut out = Vec::new();
    let started = |f: u16| now & f != 0 && prev & f == 0;
    let stopped = |f: u16| now & f == 0 && prev & f != 0;
    if started(flags::SWIMMING) {
        out.push("they swim: the stand-in follows in the water");
    }
    if stopped(flags::SWIMMING) {
        out.push("they are out of the water");
    }
    if started(flags::DIVING) {
        out.push("they dive: the stand-in is kept with them under water");
    }
    if stopped(flags::DIVING) {
        out.push("they are back at the surface");
    }
    if started(flags::MELEE) {
        out.push("they fight hand to hand (the stand-in does not swing yet)");
    }
    if stopped(flags::MELEE) {
        out.push("their fist fight is over");
    }
    out
}

/// Logs [`changes`] for the stand-in.
pub fn log_changes(prev: u16, now: u16) {
    for line in changes(prev, now) {
        dlog!(Info, "partner", "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sense() -> Sense {
        Sense { told_melee: false, told_diving: false, melee_off: None, diving_off: None, melee_run: 0, diving_alone: 0 }
    }

    #[test]
    fn the_natives_answers_become_bits() {
        let mut s = sense();
        assert_eq!(s.bits(Some(true), Some(false), 0), flags::MELEE);
        assert_eq!(s.bits(Some(false), Some(true), flags::SWIMMING), flags::DIVING);
        assert_eq!(s.bits(Some(false), Some(false), flags::SWIMMING), 0);
    }

    #[test]
    fn a_native_that_cannot_be_called_is_switched_off() {
        let mut s = sense();
        assert_eq!(s.bits(None, Some(true), flags::SWIMMING), flags::DIVING);
        assert!(s.melee_off.is_some() && s.diving_off.is_none());
        assert_eq!(s.bits(Some(true), None, flags::SWIMMING), 0, "both off now");
        assert!(s.diving_off.is_some());
    }

    #[test]
    fn diving_on_dry_land_is_nonsense() {
        let mut s = sense();
        for _ in 0..DIVING_ALONE {
            assert_eq!(s.bits(Some(false), Some(true), 0), 0, "never sent without swimming");
        }
        assert!(s.diving_off.is_none());
        s.bits(Some(false), Some(true), 0);
        assert!(s.diving_off.is_some());
        // A real dive in between starts the count again.
        let mut s = sense();
        for _ in 0..DIVING_ALONE {
            s.bits(Some(false), Some(true), 0);
        }
        s.bits(Some(false), Some(true), flags::SWIMMING);
        s.bits(Some(false), Some(true), 0);
        assert!(s.diving_off.is_none());
    }

    #[test]
    fn endless_melee_is_nonsense() {
        let mut s = sense();
        for _ in 0..MELEE_FOREVER {
            s.bits(Some(true), Some(false), 0);
        }
        assert!(s.melee_off.is_none());
        assert_eq!(s.bits(Some(true), Some(false), 0), 0);
        assert!(s.melee_off.is_some());
    }

    fn state(pos: [f32; 3], bits: u16) -> PlayerState {
        PlayerState { pos, heading: 90.0, flags: bits, ..Default::default() }
    }

    #[test]
    fn on_land_the_usual_order_stands() {
        assert_eq!(water_order(Vector3::new(0.0, 0.0, 0.0), &state([30.0, 0.0, 0.0], flags::RUNNING)), None);
    }

    #[test]
    fn a_swimmer_is_snapped_to_sooner_and_in_depth() {
        let here = Vector3::new(0.0, 0.0, 0.0);
        assert_eq!(water_order(here, &state([2.0, 0.0, 0.0], flags::SWIMMING)), None, "close: swim there");
        assert!(matches!(water_order(here, &state([0.0, 0.0, -5.0], flags::SWIMMING)), Some(Order::Snap { .. })), "5 m down");
        assert_eq!(water_order(here, &state([1.0, 0.0, -1.0], flags::SWIMMING | flags::DIVING)), Some(Order::Hold));
        match water_order(here, &state([0.0, 0.0, -3.0], flags::SWIMMING | flags::DIVING)) {
            Some(Order::Snap { at, heading }) => assert!((at.z + 3.0).abs() < 1e-6 && heading == 90.0),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn changes_are_named_once_each_way() {
        assert!(changes(0, 0).is_empty());
        assert_eq!(changes(0, flags::SWIMMING).len(), 1);
        assert_eq!(changes(flags::SWIMMING, flags::SWIMMING).len(), 0);
        assert_eq!(changes(flags::SWIMMING | flags::DIVING, 0).len(), 2);
        assert_eq!(changes(0, flags::MELEE), vec!["they fight hand to hand (the stand-in does not swing yet)"]);
        assert_eq!(changes(flags::MELEE, 0), vec!["their fist fight is over"]);
    }
}
