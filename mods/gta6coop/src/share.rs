//! Giving the partner health, armour, ammo, or the weapon in hand, from the
//! menu while standing next to them.
//!
//! Health is handed over: what the partner gets is taken from this player,
//! never below half their most. Ammo and weapons are copied: this player
//! keeps theirs. This game has no armour natives the mod can use, so armour
//! is refused with a reason (and a gift of it from an older build is only
//! noted).

use std::time::{Duration, Instant};

use coop_net::{Event, Gift, MAX_GIFT, PlayerState, flags};
use larp_mod_api::menu::Ui;
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Result4};

use crate::debug::dlog;
use crate::feature::{Feature, Frame};
use crate::world;

/// Partners must be this close to give (m).
const REACH_M: f32 = 5.0;
/// What the menu gives at a time.
const HEALTH_STEP: i32 = 25;
const ARMOUR_STEP: i32 = 25;
/// Ammo when the clip size is not known, and the bounds of a gift of it.
const AMMO_DEFAULT: i32 = 60;
const AMMO_MIN: i32 = 12;
const AMMO_MAX: i32 = 120;
/// Ammo that comes with a given weapon.
const WEAPON_AMMO: i32 = 60;
/// How long after a weapon arrives to check that it did.
const WEAPON_CHECK: Duration = Duration::from_millis(1500);

/// Calls native `NAME` and counts the call in the log (as `world.rs`).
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

/// What this player asked to give, done in the next `step`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Give {
    Health(i32),
    Armour(i32),
    Ammo,
    Weapon,
}

#[derive(Default)]
pub struct Share {
    asked: Option<Give>,
    /// A weapon given to this player, to check for once it has had time to arrive.
    arriving: Option<(u32, i32, Instant, bool)>,
    health_given: i32,
    health_got: i32,
    ammo_given: u32,
    ammo_got: u32,
    weapons_given: u32,
    weapons_got: u32,
}

/// Why the two cannot trade now, if they cannot.
pub fn why_not(me: Option<&PlayerState>, them: Option<&PlayerState>, downed: bool) -> Result<(), &'static str> {
    let (Some(me), Some(them)) = (me, them) else { return Err("your partner isn't in the world yet") };
    if downed || me.dead {
        return Err("you are down");
    }
    if them.dead || them.has(flags::DOWNED) {
        return Err("your partner is down: revive them first");
    }
    if me.vehicle.is_some() || them.vehicle.is_some() {
        return Err("not from a vehicle: get out first");
    }
    let gap = ((me.pos[0] - them.pos[0]).powi(2) + (me.pos[1] - them.pos[1]).powi(2) + (me.pos[2] - them.pos[2]).powi(2)).sqrt();
    if gap > REACH_M {
        return Err("stand next to your partner (within 5 m)");
    }
    Ok(())
}

/// How much of `want` this player can hand over: never below half `max`.
pub fn health_to_give(health: i32, max: i32, want: i32) -> i32 {
    want.min(health - max / 2).clamp(0, MAX_GIFT)
}

/// Health after `amount` more, never past `max` (and never less than now).
pub fn health_after(health: i32, max: i32, amount: i32) -> i32 {
    health.saturating_add(amount.max(0)).min(max).max(health)
}

/// Ammo for a gift: a clip of `clip` rounds (if known), within bounds.
pub fn ammo_gift(clip: Option<i32>) -> i32 {
    clip.filter(|c| *c > 0).map_or(AMMO_DEFAULT, |c| c.clamp(AMMO_MIN, AMMO_MAX))
}

/// A weapon this player can share: a known one, not bare hands.
fn shareable(weapon: u32) -> bool {
    weapon != 0 && weapon != world::UNARMED
}

/// The words of `give health|armour [n]`, `give ammo`, `give weapon`.
pub fn parse(words: &[&str]) -> Result<Give, String> {
    const USAGE: &str = "give health|armour [n], give ammo, give weapon";
    let amount = |rest: &[&str], default: i32| match rest {
        [] => Ok(default),
        [n] => n.parse::<i32>().ok().filter(|n| (1..=MAX_GIFT).contains(n)).ok_or_else(|| format!("{n} is not an amount (1 to {MAX_GIFT})")),
        _ => Err(USAGE.to_owned()),
    };
    let Some((what, rest)) = words.split_first() else { return Err(USAGE.to_owned()) };
    match what.to_ascii_lowercase().as_str() {
        "health" | "hp" => amount(rest, HEALTH_STEP).map(Give::Health),
        "armour" | "armor" => amount(rest, ARMOUR_STEP).map(Give::Armour),
        "ammo" if rest.is_empty() => Ok(Give::Ammo),
        "weapon" | "gun" if rest.is_empty() => Ok(Give::Weapon),
        _ => Err(USAGE.to_owned()),
    }
}

/// See [`world::give_weapon`].
fn give_by_descriptor(m: &Mod, ped: Guid, weapon: u32, ammo: i32) {
    crate::world::give_weapon(m, ped, weapon, ammo);
}

fn has_weapon(m: &Mod, ped: Guid, weapon: u32) -> bool {
    nat!(m, HAS_PED_GOT_WEAPON, &Args::new().guid(ped).int(weapon as i32).int(0).bool(false)).is_some_and(|r| r.bool())
}

fn clip_size(m: &Mod, ped: Guid, weapon: u32) -> Option<i32> {
    nat!(m, GET_MAX_AMMO_IN_CLIP, &Args::new().guid(ped).int(weapon as i32)).map(|r| r.int())
}

/// The ammo type `weapon` takes, and how much of it `ped` carries.
fn ammo_of(m: &Mod, ped: Guid, weapon: u32) -> Option<(i32, i32)> {
    let kind = nat!(m, GET_PED_AMMO_TYPE_FROM_WEAPON, &Args::new().guid(ped).int(weapon as i32))?.int();
    if kind == 0 {
        return None;
    }
    let count = nat!(m, GET_PED_AMMO_BY_TYPE, &Args::new().guid(ped).int(kind))?.int();
    Some((kind, count))
}

impl Share {
    fn give(&mut self, m: &Mod, f: &Frame, what: Give) {
        let say = |text: &str| m.notify(&format!("co-op: {text}"), 3500);
        if let Give::Armour(_) = what {
            say("armour can't be given: this game has no armour natives the mod can use");
            return;
        }
        if let Err(why) = why_not(f.me_state, f.them, f.downed) {
            say(&format!("can't give now: {why}"));
            return;
        }
        let Some(me) = f.me else { return };
        let name = &f.partner.name;
        match what {
            Give::Health(want) => {
                let (Some(health), Some(max)) = (world::health(m, me), world::max_health(m, me)) else {
                    say("can't read your health");
                    return;
                };
                let amount = health_to_give(health, max, want);
                if amount <= 0 {
                    say("you need more than half your health to give some");
                    return;
                }
                if !f.session.send_give(Gift::Health { amount }) {
                    say("could not send it");
                    return;
                }
                world::set_health(m, me, health - amount);
                let now = world::health(m, me);
                dlog!(Info, "share", "gave {name} {amount} health: mine {health} -> {now:?} (max {max})");
                self.health_given += amount;
                say(&format!("gave {name} {amount} health"));
            }
            Give::Ammo => {
                let weapon = world::weapon(m, me);
                if !shareable(weapon) {
                    say("hold a gun to give ammo for it");
                    return;
                }
                let clip = clip_size(m, me, weapon);
                let amount = ammo_gift(clip);
                dlog!(Info, "share", "ammo for {weapon:#x}: clip {clip:?}, giving {amount}");
                if f.session.send_give(Gift::Ammo { weapon, amount }) {
                    self.ammo_given += 1;
                    say(&format!("gave {name} {amount} rounds"));
                } else {
                    say("could not send it");
                }
            }
            Give::Weapon => {
                let weapon = world::weapon(m, me);
                if !shareable(weapon) {
                    say("hold a weapon to give a copy of it");
                    return;
                }
                if f.session.send_give(Gift::Weapon { weapon, ammo: WEAPON_AMMO }) {
                    dlog!(Info, "share", "gave {name} weapon {weapon:#x} with {WEAPON_AMMO} rounds");
                    self.weapons_given += 1;
                    say(&format!("gave {name} a copy of your weapon"));
                } else {
                    say("could not send it");
                }
            }
            Give::Armour(_) => {}
        }
    }

    fn receive(&mut self, m: &Mod, f: &Frame, gift: &Gift) {
        let name = &f.partner.name;
        let say = |text: &str| m.notify(&format!("co-op: {text}"), 4000);
        let Some(me) = f.me else {
            dlog!(Info, "share", "{name} gave {gift:?} before this player was in the world: dropped");
            return;
        };
        match *gift {
            Gift::Health { amount } => {
                if f.downed {
                    dlog!(Info, "share", "{name} gave {amount} health while this player is down: not applied");
                    say(&format!("{name} tried to give you health: get revived first"));
                    return;
                }
                let (Some(health), Some(max)) = (world::health(m, me), world::max_health(m, me)) else {
                    dlog!(Info, "share", "{name} gave {amount} health: could not read this player's health");
                    return;
                };
                let to = health_after(health, max, amount);
                world::set_health(m, me, to);
                let now = world::health(m, me);
                dlog!(Info, "share", "{name} gave {amount} health: {health} -> {now:?} (set {to}, max {max})");
                self.health_got += to - health;
                say(&format!("{name} gave you {} health", to - health));
            }
            Gift::Armour { amount } => {
                dlog!(Info, "share", "{name} gave {amount} armour: this game has no armour natives, not applied");
                say(&format!("{name} tried to give you armour (not possible in this game)"));
            }
            Gift::Ammo { weapon, amount } => {
                let before = ammo_of(m, me, weapon);
                let mut added = false;
                if let Some((kind, count)) = before {
                    nat!(m, SET_PED_AMMO_BY_TYPE, &Args::new().guid(me).int(kind).int(count.saturating_add(amount)).int(0));
                    let after = ammo_of(m, me, weapon);
                    dlog!(Info, "share", "{name} gave {amount} rounds for {weapon:#x}: type {kind:#x}, {count} -> {:?}", after.map(|a| a.1));
                    added = after.is_some_and(|a| a.1 > count);
                } else {
                    dlog!(Info, "share", "{name} gave {amount} rounds for {weapon:#x}: no ammo type read");
                }
                if !added && has_weapon(m, me, weapon) {
                    // The same weapon again with ammo asked for.
                    give_by_descriptor(m, me, weapon, amount);
                    dlog!(Info, "share", "ammo by type did not take: gave the weapon again with {amount} rounds; after {:?}", ammo_of(m, me, weapon).map(|a| a.1));
                    added = true;
                }
                self.ammo_got += 1;
                if added {
                    say(&format!("{name} gave you {amount} rounds"));
                } else {
                    say(&format!("{name} gave you ammo for a weapon you don't carry"));
                }
            }
            Gift::Weapon { weapon, ammo } => {
                let had = has_weapon(m, me, weapon);
                give_by_descriptor(m, me, weapon, ammo);
                dlog!(Info, "share", "{name} gave weapon {weapon:#x} with {ammo} rounds (had it: {had})");
                self.arriving = Some((weapon, ammo, Instant::now(), false));
                self.weapons_got += 1;
                say(&format!("{name} gave you a weapon"));
            }
        }
    }

    /// Checks that a given weapon arrived, gives it again without ammo once
    /// if not (weapons that take none refuse ammo), and puts it in hand.
    fn check_arrival(&mut self, m: &Mod, me: Option<Guid>) {
        let Some((weapon, ammo, at, retried)) = self.arriving else { return };
        if at.elapsed() < WEAPON_CHECK {
            return;
        }
        self.arriving = None;
        let Some(me) = me else { return };
        if world::equip(m, me, weapon, false) {
            dlog!(Info, "share", "weapon {weapon:#x} arrived and is in hand");
        } else if !retried && ammo > 0 {
            dlog!(Info, "share", "weapon {weapon:#x} did not arrive with ammo: trying without");
            give_by_descriptor(m, me, weapon, 0);
            self.arriving = Some((weapon, 0, Instant::now(), true));
        } else {
            dlog!(Info, "share", "weapon {weapon:#x} never arrived");
            m.notify("co-op: the weapon didn't arrive (this game may not have it free to give)", 4000);
        }
    }
}

impl Feature for Share {
    fn name(&self) -> &'static str {
        "share"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        if let Some(what) = self.asked.take() {
            self.give(m, f, what);
        }
        self.check_arrival(m, f.me);
        None
    }

    fn on_event(&mut self, m: &Mod, f: &Frame, e: &Event) {
        if let Event::Gift(g) = e {
            self.receive(m, f, g);
        }
    }

    fn menu(&mut self, ui: &mut Ui, connected: bool) {
        if !connected {
            return;
        }
        let mut asked = None;
        ui.submenu("Give my partner", |ui| {
            if ui.button(&format!("Give {HEALTH_STEP} health")) {
                asked = Some(Give::Health(HEALTH_STEP));
            }
            if ui.button(&format!("Give {ARMOUR_STEP} armour")) {
                asked = Some(Give::Armour(ARMOUR_STEP));
            }
            if ui.button("Give ammo for the weapon in hand") {
                asked = Some(Give::Ammo);
            }
            if ui.button("Give the weapon in hand") {
                asked = Some(Give::Weapon);
            }
        });
        if asked.is_some() {
            self.asked = asked;
        }
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        let (first, rest) = words.split_first()?;
        if !first.eq_ignore_ascii_case("give") {
            return None;
        }
        Some(parse(rest).map(|g| {
            self.asked = Some(g);
            format!("giving {g:?}").to_lowercase()
        }))
    }

    fn idle(&mut self, _m: &Mod, _me: Option<Guid>) {
        self.asked = None;
    }

    fn reset(&mut self, _m: &Mod, _me: Option<Guid>) {
        self.asked = None;
        self.arriving = None;
    }

    fn natives(&self) -> &'static [(&'static str, u64)] {
        &[
            ("GET_MAX_AMMO_IN_CLIP", n::GET_MAX_AMMO_IN_CLIP),
            ("GET_PED_AMMO_BY_TYPE", n::GET_PED_AMMO_BY_TYPE),
            ("GET_PED_AMMO_TYPE_FROM_WEAPON", n::GET_PED_AMMO_TYPE_FROM_WEAPON),
            ("HAS_PED_GOT_WEAPON", n::HAS_PED_GOT_WEAPON),
            ("SET_PED_AMMO_BY_TYPE", n::SET_PED_AMMO_BY_TYPE),
            ("_GIVE_WEAPON_TO_PED_BY_DESCRIPTOR", n::_GIVE_WEAPON_TO_PED_BY_DESCRIPTOR),
        ]
    }

    fn describe(&self) -> String {
        format!(
            "health given {} got {}, ammo given {} got {}, weapons given {} got {}",
            self.health_given, self.health_got, self.ammo_given, self.ammo_got, self.weapons_given, self.weapons_got
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coop_net::Vehicle;

    fn at(pos: [f32; 3]) -> PlayerState {
        PlayerState { pos, health: 200, max_health: 200, ..Default::default() }
    }

    #[test]
    fn health_never_below_half() {
        assert_eq!(health_to_give(200, 200, 25), 25);
        assert_eq!(health_to_give(110, 200, 25), 10);
        assert_eq!(health_to_give(100, 200, 25), 0);
        assert_eq!(health_to_give(50, 200, 25), 0);
        assert_eq!(health_to_give(200, 200, 500), 100);
    }

    #[test]
    fn health_capped_at_max() {
        assert_eq!(health_after(100, 200, 25), 125);
        assert_eq!(health_after(190, 200, 25), 200);
        assert_eq!(health_after(210, 200, 25), 210);
        assert_eq!(health_after(100, 200, -5), 100);
    }

    #[test]
    fn ammo_amounts() {
        assert_eq!(ammo_gift(None), AMMO_DEFAULT);
        assert_eq!(ammo_gift(Some(0)), AMMO_DEFAULT);
        assert_eq!(ammo_gift(Some(30)), 30);
        assert_eq!(ammo_gift(Some(6)), AMMO_MIN);
        assert_eq!(ammo_gift(Some(500)), AMMO_MAX);
    }

    #[test]
    fn who_can_give() {
        let (a, b) = (at([0.0, 0.0, 0.0]), at([3.0, 0.0, 0.0]));
        assert_eq!(why_not(Some(&a), Some(&b), false), Ok(()));
        assert!(why_not(Some(&a), None, false).is_err());
        assert!(why_not(Some(&a), Some(&b), true).is_err());
        assert!(why_not(Some(&a), Some(&at([10.0, 0.0, 0.0])), false).is_err());
        let down = PlayerState { flags: flags::DOWNED, ..b.clone() };
        assert!(why_not(Some(&a), Some(&down), false).is_err());
        let dead = PlayerState { dead: true, ..b.clone() };
        assert!(why_not(Some(&a), Some(&dead), false).is_err());
        let driving = PlayerState { vehicle: Some(Vehicle::default()), ..a.clone() };
        assert!(why_not(Some(&driving), Some(&b), false).is_err());
    }

    #[test]
    fn give_words() {
        assert_eq!(parse(&["health"]), Ok(Give::Health(HEALTH_STEP)));
        assert_eq!(parse(&["health", "40"]), Ok(Give::Health(40)));
        assert_eq!(parse(&["Armor", "10"]), Ok(Give::Armour(10)));
        assert_eq!(parse(&["ammo"]), Ok(Give::Ammo));
        assert_eq!(parse(&["weapon"]), Ok(Give::Weapon));
        assert!(parse(&["health", "0"]).is_err());
        assert!(parse(&["health", "lots"]).is_err());
        assert!(parse(&["ammo", "5"]).is_err());
        assert!(parse(&[]).is_err());
        assert!(parse(&["money"]).is_err());
    }
}
