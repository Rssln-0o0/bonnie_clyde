//! Shared trouble, under the host's rules ([`coop_net::Rules`]):
//!
//! - **Wanted**: when your partner has more stars than you, yours are
//!   raised to theirs; when they shake theirs, the stars you got from
//!   them go as well.
//! - **Revive**: at 1 health, or killed outright by one hit, you go down
//!   instead of dying (on your knees, unable to move; a driver's car rolls
//!   to a stop and they get out) and your partner has 45 s to reach you
//!   and press the interact key. A death is caught by bringing the player
//!   back where they fell (`NETWORK_RESURRECT_LOCAL_PLAYER`). Down with
//!   nobody to help (they are down, dead or gone), or bled out: the game's
//!   own death goes ahead.
//! - **Friendly fire**: what you do to their stand-in reaches them (see
//!   `partner.rs`); what they do to yours reaches you here.
//! - **Money**: what you earn is split, half to each.
//!
//! The interact key also gets you into the copy of their car, beside them.

use std::time::{Duration, Instant};

use coop_net::{PlayerState, Rules, Session, flags};
use larp_mod_api::{Guid, Mod, Vector3};

use crate::debug::dlog;
use crate::world;

/// How often the stars are compared.
const WANTED_EVERY: Duration = Duration::from_millis(500);
/// How long after a shared clear the stars are kept off.
const CLEAR_HOLD: Duration = Duration::from_secs(10);
/// Your stars are raised at most this often.
const REPORT_EVERY: Duration = Duration::from_secs(5);
/// How long a downed player has before bleeding out.
pub const BLEED_OUT: Duration = Duration::from_secs(45);
/// How close (m) a partner must be to revive, or a car door to get in.
const REVIVE_M: f32 = 2.5;
const BOARD_M: f32 = 7.0;
/// Allow the bounded entry task time to finish and confirm two peer updates.
const BOARD_FOR: Duration = Duration::from_secs(4);
/// While down: health held, knees bent, this often.
const HOLD_EVERY: Duration = Duration::from_millis(250);
const KNEEL_EVERY: Duration = Duration::from_millis(1400);
/// Money is looked at this often, and an earning smaller than this is left
/// alone (a dollar here and there is not worth a message).
const MONEY_EVERY: Duration = Duration::from_secs(1);
const MIN_SPLIT: i64 = 100;

/// Health at which a player goes down by default: the last there is (this
/// game kills at 0; players were seen alive at 10). A hit that goes
/// straight past it is caught as a death instead.
pub const LAST_HEALTH: i32 = 1;
/// After bleeding out, a death is let through for this long.
const LET_DIE_FOR: Duration = Duration::from_secs(15);
/// A downed driver: the car is braked to a stop, and they get out when it
/// is this slow (m/s), or after [`GET_OUT_AFTER`] anyway.
const STOPPED_MS: f32 = 1.5;
const GET_OUT_AFTER: Duration = Duration::from_secs(5);
/// Asked to get out and still in: asked again after this.
const LEAVE_AGAIN: Duration = Duration::from_secs(3);
/// Frames a death is tried for before the game's own goes ahead.
const CATCH_TRIES: u8 = 3;

/// The health to go down at: `setting` (from `settings.txt`) when it is
/// set, else [`LAST_HEALTH`]; always below the most health there is.
pub fn threshold(max_health: i32, setting: i32) -> i32 {
    let t = if setting > 0 { setting } else { LAST_HEALTH };
    t.min(max_health - 1).max(1)
}

/// Whether to go down now: low enough, alive, and someone to come for you.
pub fn should_go_down(health: i32, threshold: i32, max_health: i32, dead: bool, partner_can_help: bool) -> bool {
    max_health > 0 && !dead && partner_can_help && health <= threshold
}

/// What the shared wanted level asks of this game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WantedStep {
    /// Raise this player's stars to theirs.
    Report,
    /// Their stars are gone: take these too.
    Clear,
    Nothing,
}

/// `mine` and `theirs` now; `theirs_before`, what they had last time.
/// Stars are cleared only when this player has no more than they had, so
/// the stars of this player's own crimes stay.
pub fn wanted_step(mine: u8, theirs: u8, theirs_before: u8) -> WantedStep {
    if theirs > mine {
        WantedStep::Report
    } else if theirs == 0 && theirs_before > 0 && mine > 0 && mine <= theirs_before {
        WantedStep::Clear
    } else {
        WantedStep::Nothing
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pursuit {
    Paused,
    Host,
    Guest,
    Mirror,
}

// The HUD already displays the host's stars. Reporting a second crime
// here can spawn an independent police response on the guest.
fn guest_wanted(mode: Pursuit, mine: u8, theirs: u8, before: u8) -> WantedStep {
    match wanted_step(mine, theirs, before) {
        WantedStep::Report if mode == Pursuit::Mirror => WantedStep::Nothing,
        action => action,
    }
}

/// A guest dropping stars must not end a host chase. Give the guest a
/// moment to see the host's clear before accepting the same stars back.
fn host_wanted(mine: u8, theirs: u8, recent_clear: Option<(Duration, u8)>) -> WantedStep {
    let echo = mine == 0 && recent_clear.is_some_and(|(age, stars)| {
        age < Duration::from_secs(3) && theirs <= stars
    });
    if !echo && theirs > mine { WantedStep::Report } else { WantedStep::Nothing }
}

/// After a clear of `cleared` stars `since` ago: police already standing here
/// may give them straight back. No more than were cleared, soon after, and
/// they still have none: cleared again.
pub fn given_back(mine: u8, theirs: u8, cleared: u8, since: Duration) -> bool {
    theirs == 0 && mine > 0 && mine <= cleared && since < CLEAR_HOLD
}

/// An earning split in two: what this player gives away. `None` when it
/// is too small to split.
pub fn split(gain: i64) -> Option<i32> {
    (gain >= MIN_SPLIT).then(|| i32::try_from(gain / 2).unwrap_or(i32::MAX).min(coop_net::MAX_PAYOUT))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Life {
    Up,
    Down { since: Instant, hold: i32 },
}

/// What the team rules have done, for the log.
#[derive(Clone, Debug, Default)]
pub struct Counts {
    pub reports: u64,
    pub wanted_changes: u64,
    pub clears: u64,
    pub downs: u64,
    pub revived: u64,
    pub revives_given: u64,
    pub bled_out: u64,
    pub hits_taken: u64,
    pub payouts_sent: u64,
    pub payouts_received: u64,
    pub boards: u64,
    pub deaths_caught: u64,
}

/// One frame's view of things.
#[derive(Clone, Copy)]
struct Ride {
    since: Instant,
    car: Guid,
    instance: u32,
    driver: Guid,
    seat: i32,
    observed: Option<u32>,
}

fn passenger_confirmed(observed: &mut Option<u32>, seq: u32, seat: Option<i8>, want: i32) -> bool {
    if want < 0 || seat.map(i32::from) != Some(want) {
        *observed = None;
        return false;
    }
    if let Some(prev) = *observed {
        return coop_net::newer(seq, prev);
    }
    *observed = Some(seq);
    false
}

pub struct Ctx<'a> {
    pub pursuit: Pursuit,
    pub me: Option<Guid>,
    pub them: Option<&'a PlayerState>,
    pub name: &'a str,
    pub stand_in: Option<Guid>,
    pub their_car: Option<Guid>,
    pub ride_sample: Option<(u32, u32)>,
    pub local_driver_car: Option<Guid>,
    pub rules: Rules,
    /// The interact key went down this frame.
    pub interact: bool,
    pub key: &'a str,
}

pub struct Team {
    // For manual reconciliation only. Never feed this back into the payment code.
    pub last_ledger: Option<String>,
    pub payments: bool,
    pub balance_changes: u64,
    observation: Option<(Instant, Guid, i64)>,
    pub loot: crate::loot::Book,
    life: Life,
    last_hold: Option<Instant>,
    last_kneel: Option<Instant>,
    last_wanted: Option<Instant>,
    last_report: Option<Instant>,
    last_local: u8,
    theirs_before: u8,
    /// The last shared clear: when, and how many stars.
    cleared: Option<(Instant, u8)>,
    money: Option<i64>,
    last_money: Option<Instant>,
    /// Money sharing found not to work in this game: off for the session.
    money_broken: bool,
    /// Getting into their car: since when, which car, which seat.
    boarding: Option<Ride>,
    notice: Option<(Instant, String)>,
    pub(crate) ride_hint: bool,
    /// Health a moment ago, for the log when a death comes.
    last_health: Option<i32>,
    was_dead: bool,
    /// Tries at bringing back this death (a few frames); at [`CATCH_TRIES`]
    /// the game's own death goes ahead.
    catch_tries: u8,
    /// Bled out: deaths are let through until then.
    let_die_until: Option<Instant>,
    /// Down at the wheel: the car being stopped, since when.
    stopping: Option<(Guid, Instant, Option<Instant>)>,
    /// From `settings.txt`: the health to go down at (0: automatic) and
    /// how long a downed player lasts.
    down_health: i32,
    bleed_out: Duration,
    pub counts: Counts,
}

impl Default for Team {
    fn default() -> Self {
        Team {
            last_ledger: None,
            payments: false,
            balance_changes: 0,
            observation: None,
            loot: crate::loot::Book::default(),
            life: Life::Up,
            last_hold: None,
            last_kneel: None,
            last_wanted: None,
            last_report: None,
            last_local: 0,
            theirs_before: 0,
            cleared: None,
            money: None,
            last_money: None,
            money_broken: false,
            boarding: None,
            notice: None,
            ride_hint: false,
            last_health: None,
            was_dead: false,
            catch_tries: 0,
            let_die_until: None,
            stopping: None,
            down_health: 0,
            bleed_out: BLEED_OUT,
            counts: Counts::default(),
        }
    }
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

impl Team {
    /// Whether this player is down (sent in their state).
    pub fn downed(&self) -> bool {
        matches!(self.life, Life::Down { .. })
    }

    /// The settings: health to go down at (0: automatic), bleed-out time.
    pub fn configure(&mut self, down_health: i32, bleed_out: Duration) {
        self.down_health = down_health;
        self.bleed_out = bleed_out;
    }

    /// The health this player goes down at, with `max_health`.
    pub fn threshold(&self, max_health: i32) -> i32 {
        threshold(max_health, self.down_health)
    }

    /// Gets this player out of anything the mod did to them: unfrozen,
    /// hurtable again, health full, not down. For when something sticks
    /// (a hot reload while down leaves the player frozen and invincible,
    /// since nothing can be undone while the plugin unloads).
    pub fn reset_player(&mut self, m: &Mod, me: Guid) -> String {
        self.notice = None;
        let was_down = self.downed();
        self.life = Life::Up;
        self.boarding = None;
        if let Some((car, ..)) = self.stopping.take() {
            world::allow_engine_start(m, car);
        }
        world::freeze(m, me, false);
        world::set_invincible(m, me, false);
        world::stop(m, me);
        let before = world::health(m, me);
        if let Some(max) = world::max_health(m, me) {
            world::set_health(m, me, max);
        }
        let line = format!("you are reset: unfrozen, hurtable, health {before:?} -> {:?}{}", world::health(m, me), if was_down { " (you were down)" } else { "" });
        dlog!(Info, "team", "{line}");
        line
    }

    /// One frame. Gives back a line for the HUD, and whether it is urgent.
    pub fn step(&mut self, m: &Mod, session: &Session, c: &Ctx, paired: &mut Paired) -> Option<(String, bool)> {
        self.ride_hint = false;
        let Some(me) = c.me else { self.interrupt_ride(paired); return None; };
        self.watch_death(m, me);
        if c.rules.shared_wanted && c.pursuit != Pursuit::Paused {
            self.wanted(m, me, c);
        } else {
            self.last_report = None;
            self.last_local = 0;
            self.theirs_before = 0;
            self.cleared = None;
        }
        let waiting = self.loot.mine.deposit > 0 && !self.loot.mine.paid;
        if !self.loot.ready {
            self.observation = None;
        } else if self.observation.is_none_or(|(t, _, _)| t.elapsed() >= Duration::from_secs(1)) {
            let previous = self.observation.take();
            if let Some(balance) = world::money(m, me) {
                if let Some((_, who, before)) = previous && who == me && before != balance {
                    self.balance_changes += 1;
                    dlog!(Info, "loot", "balance delta {} (cause unknown), pending={waiting}", balance.saturating_sub(before));
                }
                self.observation = Some((Instant::now(), me, balance));
            }
        }
        let watch = self.payments && self.loot.ready && !self.loot.blocked && !self.downed();
        if watch && (waiting || self.loot.watching_peer()) && !world::is_dead(m, me) {
            self.fence_step(m, me);
        }
        if c.rules.share_money && !self.money_broken && (!waiting || watch) {
            self.money(m, session, me);
        } else {
            self.money = None;
        }
        let prompt = self.life(m, me, c);
        let prompt = prompt.or_else(|| self.revive_them(m, session, me, c));
        if prompt.is_some() || self.downed() {
            self.interrupt_ride(paired);
            return prompt;
        }
        let line = self.ride(m, me, c, paired);
        self.ride_hint = line.is_some();
        line
    }

    /// The partner revived this player.
    pub fn on_revived(&mut self, m: &Mod, me: Option<Guid>, name: &str) {
        let Life::Down { since, hold } = self.life else {
            dlog!(Info, "team", "{name} sent a revive, but you are not down");
            return;
        };
        let Some(me) = me else { return };
        self.counts.revived += 1;
        dlog!(Info, "team", "{name} revived you after {:.1} s down", since.elapsed().as_secs_f32());
        self.get_up(m, me, Some(hold));
        m.notify(&format!("co-op: {name} got you back up"), 4000);
    }

    /// The partner hit this player (friendly fire).
    pub fn on_hit(&mut self, m: &Mod, me: Option<Guid>, rules: Rules, amount: i32, weapon: u32, name: &str) {
        let Some(me) = me else { return };
        if !rules.friendly_fire {
            dlog!(Info, "team", "{name} hit you for {amount}, but friendly fire is off: ignored");
            return;
        }
        if self.downed() {
            dlog!(Debug, "team", "{name} hit you for {amount} while you are down: ignored");
            return;
        }
        self.counts.hits_taken += 1;
        let before = world::health(m, me);
        world::apply_damage(m, me, amount, weapon);
        dlog!(Info, "team", "{name} hit you for {amount} (weapon {weapon:08x}): health {before:?} -> {:?}", world::health(m, me));
    }

    /// The partner split an earning with this player.
    pub fn on_payout(&mut self, m: &Mod, me: Option<Guid>, rules: Rules, amount: i32, name: &str) {
        let Some(me) = me else { return };
        if !rules.share_money || self.money_broken {
            dlog!(Info, "team", "{name} sent ${amount}, but money sharing is off here: not added");
            return;
        }
        let Some(now) = world::money(m, me) else {
            dlog!(Warn, "team", "{name} sent ${amount}, but this game's money could not be read: not added");
            return;
        };
        let want = now + i64::from(amount);
        world::set_money(m, me, want);
        let got = world::money(m, me);
        self.counts.payouts_received += 1;
        // Not an earning of ours: not split again.
        self.money = got;
        self.loot.rebase(me, got);
        dlog!(Info, "team", "{name} shared ${amount}: ${now} -> {got:?} (wanted ${want})");
        m.notify(&format!("co-op: +${amount} from {name}"), 3000);
    }

    /// Never compare a new peer's first sample with the last session's
    /// wanted level or balance. Keep local downed and bleed-out state.
    pub fn peer_left(&mut self) {
        self.notice = None;
        let own = self.loot.mine;
        if own.value > 0 || own.deposit > 0 || self.loot.line().is_some() {
            self.last_ledger = Some(format!("Mine {} bags ${}, deposit ${} ({})",
                own.bags, own.value, own.deposit, if own.paid { "matched" } else { "unconfirmed" }));
        }
        self.observation = None;
        self.payments = false;
        self.loot = crate::loot::Book::default();
        self.money = None;
        self.last_money = None;
        self.last_wanted = None;
        self.last_report = None;
        self.last_local = 0;
        self.theirs_before = 0;
        self.cleared = None;
        self.boarding = None;
    }

    /// Preserve receipt IDs, but never count money earned during a story hold.
    pub fn pause_sync(&mut self, m: &Mod, me: Option<Guid>) {
        let mut ledger = std::mem::take(&mut self.loot);
        ledger.update(None);
        if let Some(player) = me { ledger.rebase(player, None); }
        let broken = self.money_broken;
        self.reset(m, me);
        self.money_broken = broken;
        self.loot = ledger;
    }

    /// Everything back as it was (the session ended).
    pub fn reset(&mut self, m: &Mod, me: Option<Guid>) {
        if let (Life::Down { hold, .. }, Some(me)) = (self.life, me) {
            dlog!(Info, "team", "the session ended while you were down: back up");
            self.get_up(m, me, Some(hold));
        }
        let counts = std::mem::take(&mut self.counts);
        *self = Team { counts, down_health: self.down_health, bleed_out: self.bleed_out, ..Team::default() };
    }

    /// Logs the health seen just before a death; back alive, a new death may
    /// be caught again.
    fn watch_death(&mut self, m: &Mod, me: Guid) {
        let dead = world::is_dead(m, me);
        if dead && !self.was_dead {
            dlog!(Info, "team", "you died; health a moment before: {:?} (max {:?}, down at {:?})", self.last_health, world::max_health(m, me), world::max_health(m, me).map(|max| self.threshold(max)));
        }
        if !dead && self.was_dead {
            self.catch_tries = 0;
        }
        self.was_dead = dead;
        if !dead {
            self.last_health = world::health(m, me);
        }
    }

    fn wanted(&mut self, m: &Mod, me: Guid, c: &Ctx) {
        if self.last_wanted.is_some_and(|t| t.elapsed() < WANTED_EVERY) {
            return;
        }
        self.last_wanted = Some(Instant::now());
        let Some(them) = c.them.filter(|t| !t.dead) else { return };
        let Some(mine) = world::wanted(m, me) else { return };
        let theirs = them.wanted;
        let action = if c.pursuit == Pursuit::Host {
            if mine == 0 && self.last_local > 0 {
                self.cleared = Some((Instant::now(), self.last_local));
                self.last_report = None;
            }
            if theirs == 0 || mine > 0 {
                self.cleared = None;
            }
            host_wanted(mine, theirs, self.cleared.map(|(at, stars)| (at.elapsed(), stars)))
        } else {
            guest_wanted(c.pursuit, mine, theirs, self.theirs_before)
        };
        self.counts.wanted_changes += u64::from(self.last_local != mine);
        self.last_local = mine;
        match action {
            WantedStep::Report if self.last_report.is_none_or(|t| t.elapsed() >= REPORT_EVERY) => {
                self.last_report = Some(Instant::now());
                self.counts.reports += 1;
                world::raise_wanted(m, me, theirs);
                dlog!(Info, "team", "{} has {theirs} stars, you {mine}: yours are raised to theirs (now {:?})", c.name, world::wanted(m, me));
                if mine == 0 {
                    m.notify(&format!("co-op: the police are after {} - and you", c.name), 4000);
                }
            }
            WantedStep::Clear => {
                self.counts.clears += 1;
                self.cleared = Some((Instant::now(), mine));
                world::clear_wanted(m, me);
                dlog!(Info, "team", "{} lost the police: so do you ({mine} stars -> {:?})", c.name, world::wanted(m, me));
                m.notify(&format!("co-op: {} lost the police, and so did you", c.name), 4000);
            }
            _ if c.pursuit != Pursuit::Host => {
                if let Some((at, stars)) = self.cleared
                    && given_back(mine, theirs, stars, at.elapsed())
                {
                    world::clear_wanted(m, me);
                    dlog!(Debug, "team", "the police here gave {mine} stars back {:.1} s after: cleared again -> {:?}", at.elapsed().as_secs_f32(), world::wanted(m, me));
                }
            }
            _ => {}
        }
        self.theirs_before = theirs;
    }

    fn fence_step(&mut self, m: &Mod, me: Guid) {
        let Some(now) = world::money(m, me) else { return };
        let local = self.loot.observe(me, now);
        if self.loot.observe_peer(me, now, local) {
            self.money = Some(now);
        }
        if local {
            // The seller keeps the entire game payment even under classic 50/50 sharing.
            self.money = Some(now);
            m.notify(&format!("Fence payment matched: ${}. Sharing with partner", self.loot.mine.deposit), 4500);
            dlog!(Info, "loot", "matched local batch {} for ${}", self.loot.mine.batch, self.loot.mine.deposit);
        }
        let Some((batch, amount)) = self.loot.due() else { return };
        if self.loot.already_received {
            self.loot.finish(batch, true);
            dlog!(Info, "loot", "already observed ${amount} here for partner batch {batch}");
            return;
        }
        let target = now + i64::from(amount);
        if target > 2_000_000_000 || self.money_broken {
            self.loot.finish(batch, false);
            m.notify("Fence credit stopped: unavailable money access or balance limit", 6000);
            return;
        }
        world::set_money(m, me, target);
        let got = world::money(m, me);
        self.loot.finish(batch, got == Some(target));
        self.money = got;
        self.loot.rebase(me, got);
        dlog!(Info, "loot", "partner batch {batch}, credit ${amount}: {now} -> {got:?}");
        if got == Some(target) {
            m.notify(&format!("Partner fenced loot: +${amount}"), 4500);
        } else {
            self.money_broken = true;
            m.notify("Fence credit could not be verified. Money writes stopped for this session", 7000);
        }
    }

    fn money(&mut self, m: &Mod, session: &Session, me: Guid) {
        if self.last_money.is_some_and(|t| t.elapsed() < MONEY_EVERY) {
            return;
        }
        self.last_money = Some(Instant::now());
        let Some(now) = world::money(m, me) else { return };
        let Some(before) = self.money.replace(now) else {
            dlog!(Debug, "team", "money sharing on: you have ${now}");
            return;
        };
        let Some(half) = split(now - before) else { return };
        let want = now - i64::from(half);
        world::set_money(m, me, want);
        let got = world::money(m, me);
        if got != Some(want) {
            self.money_broken = true;
            dlog!(Warn, "team", "you earned ${}, but taking half off did not work (${now} -> {got:?}, wanted ${want}): money sharing is off for this session", now - before);
            m.notify("co-op: money sharing does not work in this game version; turned off", 6000);
            return;
        }
        self.money = got;
        self.loot.rebase(me, got);
        self.counts.payouts_sent += 1;
        let sent = session.send_payout(half);
        dlog!(Info, "team", "you earned ${}: ${half} goes to your partner (sent {sent})", now - before);
        m.notify(&format!("co-op: earned ${}, half to your partner", now - before), 3000);
    }

    /// Going down, staying down, bleeding out.
    fn life(&mut self, m: &Mod, me: Guid, c: &Ctx) -> Option<(String, bool)> {
        let partner_can_help = c.them.is_some_and(|t| !t.dead && !t.has(flags::DOWNED));
        match self.life {
            Life::Up => {
                if !c.rules.revive {
                    return None;
                }
                let caught = world::is_dead(m, me);
                if caught && !self.catch_death(m, me, partner_can_help) {
                    return None;
                }
                let (Some(h), Some(max)) = (world::health(m, me), world::max_health(m, me)) else { return None };
                let hold = self.threshold(max);
                if !caught && !should_go_down(h, hold, max, false, partner_can_help) {
                    return None;
                }
                self.life = Life::Down { since: Instant::now(), hold };
                self.counts.downs += 1;
                world::set_invincible(m, me, true);
                world::set_health(m, me, hold);
                match world::vehicle_of(m, me) {
                    Some(car) if world::seat_of(m, me, car) == Some(-1) => {
                        // At the wheel: no more driving. Brake to a stop,
                        // then out (see `stop_the_car`).
                        world::set_engine(m, car, false);
                        world::halt(m, car, 8.0, 5);
                        self.stopping = Some((car, Instant::now(), None));
                        dlog!(Info, "team", "down at the wheel: engine off, stopping the car");
                    }
                    // A passenger stays in their seat: the driver can take them along.
                    Some(_) => {}
                    None => {
                        world::freeze(m, me, true);
                        world::duck(m, me, 2000);
                    }
                }
                self.last_kneel = Some(Instant::now());
                let how = if caught { "a hit that would have killed you".to_string() } else { format!("health {h} of {max}") };
                dlog!(Info, "team", "you are down ({how}, held at {hold}); {} has {} s to revive you", c.name, self.bleed_out.as_secs());
                m.notify(&format!("co-op: you are down! {} can revive you", c.name), 6000);
                None
            }
            Life::Down { since, hold } => {
                let left = self.bleed_out.saturating_sub(since.elapsed());
                let why = if left.is_zero() {
                    Some("you bled out")
                } else if !c.rules.revive {
                    Some("the host turned revive off")
                } else if !partner_can_help {
                    Some("nobody is left to revive you")
                } else {
                    None
                };
                if let Some(why) = why {
                    self.counts.bled_out += 1;
                    dlog!(Info, "team", "down for {:.1} s: {why}", since.elapsed().as_secs_f32());
                    self.get_up(m, me, None);
                    self.let_die_until = Some(Instant::now() + LET_DIE_FOR);
                    world::set_health(m, me, 0);
                    m.notify(&format!("co-op: {why}"), 5000);
                    return None;
                }
                self.stop_the_car(m, me);
                if self.last_hold.is_none_or(|t| t.elapsed() >= HOLD_EVERY) {
                    self.last_hold = Some(Instant::now());
                    if world::health(m, me).is_some_and(|h| h != hold) {
                        world::set_health(m, me, hold);
                    }
                }
                if self.stopping.is_none() && world::vehicle_of(m, me).is_none() && self.last_kneel.is_none_or(|t| t.elapsed() >= KNEEL_EVERY) {
                    self.last_kneel = Some(Instant::now());
                    world::duck(m, me, 2000);
                }
                Some((format!("DOWN - {} s. {} can revive you", left.as_secs(), c.name), true))
            }
        }
    }

    /// Up again: revived from `held` health (back with a little more), or
    /// (`None`) let go to die.
    fn get_up(&mut self, m: &Mod, me: Guid, held: Option<i32>) {
        self.life = Life::Up;
        if let Some((car, ..)) = self.stopping.take() {
            world::allow_engine_start(m, car);
        }
        world::freeze(m, me, false);
        world::set_invincible(m, me, false);
        world::stop(m, me);
        if let (Some(hold), Some(max)) = (held, world::max_health(m, me)) {
            world::set_health(m, me, hold + (max - hold).max(0) / 2);
        }
    }

    /// Just killed: brought back where they fell, to go down instead.
    /// False when the death goes ahead: nobody to help, bled out, or the
    /// game would not bring them back (tried for a few frames).
    fn catch_death(&mut self, m: &Mod, me: Guid, partner_can_help: bool) -> bool {
        if !partner_can_help || self.let_die_until.is_some_and(|t| Instant::now() < t) || self.catch_tries >= CATCH_TRIES {
            return false;
        }
        self.catch_tries += 1;
        let Some(at) = world::coords(m, me) else { return false };
        let heading = world::heading(m, me).unwrap_or(0.0);
        let called = world::resurrect(m, at, heading);
        let back = !world::is_dead(m, me);
        dlog!(Info, "team", "a hit killed you: bringing you back where you fell, {} (try {}): called {called}, alive {back}", crate::debug::v(at), self.catch_tries);
        if back {
            self.counts.deaths_caught += 1;
        } else if self.catch_tries >= CATCH_TRIES {
            dlog!(Warn, "team", "the game would not bring you back after {CATCH_TRIES} tries: its own death goes ahead");
        }
        back
    }

    /// Down at the wheel: once the car has (nearly) stopped, out of it, and
    /// on the knees like anyone down.
    fn stop_the_car(&mut self, m: &Mod, me: Guid) {
        let Some((car, since, asked)) = self.stopping else { return };
        if world::vehicle_of(m, me).is_none() {
            self.stopping = None;
            world::allow_engine_start(m, car);
            world::freeze(m, me, true);
            world::duck(m, me, 2000);
            self.last_kneel = Some(Instant::now());
            dlog!(Info, "team", "down: out of the car after {:.1} s", since.elapsed().as_secs_f32());
            return;
        }
        let speed = world::velocity(m, car).map_or(0.0, |v| (v.x * v.x + v.y * v.y + v.z * v.z).sqrt());
        let due = speed <= STOPPED_MS || since.elapsed() >= GET_OUT_AFTER;
        if due && asked.is_none_or(|t| t.elapsed() >= LEAVE_AGAIN) {
            dlog!(Debug, "team", "down: getting out of the car ({speed:.1} m/s, after {:.1} s)", since.elapsed().as_secs_f32());
            world::leave_vehicle(m, me, car);
            self.stopping = Some((car, since, Some(Instant::now())));
        }
    }

    /// The partner is down and this player beside them: revive on the key.
    fn revive_them(&mut self, m: &Mod, session: &Session, me: Guid, c: &Ctx) -> Option<(String, bool)> {
        let them = c.them.filter(|t| t.has(flags::DOWNED) && !t.dead)?;
        if self.downed() || world::vehicle_of(m, me).is_some() {
            return Some((format!("{} is DOWN - get to them", c.name), true));
        }
        let at = c.stand_in.and_then(|g| world::coords(m, g)).unwrap_or_else(|| v3(them.pos));
        let mine = world::coords(m, me)?;
        if world::flat_distance(mine, at) > REVIVE_M || (mine.z - at.z).abs() > 2.0 {
            return Some((format!("{} is DOWN - get to them", c.name), true));
        }
        if c.interact {
            self.counts.revives_given += 1;
            let sent = session.send_revive();
            world::duck(m, me, 1200);
            dlog!(Info, "team", "you revive {} (sent {sent})", c.name);
            m.notify(&format!("co-op: reviving {}", c.name), 3000);
        }
        Some((format!("Press {} to revive {}", c.key, c.name), false))
    }

    /// The copy of their car beside this player, a free seat in it: the
    /// key gets in.
    pub(crate) fn interrupt_ride(&mut self, paired: &mut Paired) {
        if self.boarding.take().is_some() { paired.ride(Outcome::Cancelled(Cancel::Interrupted)); }
        self.notice = None;
    }

    pub(crate) fn passive_notice(&self) -> bool { self.notice.is_some() }

    fn feedback(&mut self, text: String) -> Option<(String, bool)> {
        self.notice = Some((Instant::now(), text.clone()));
        Some((text, false))
    }

    fn cancelled(&mut self, paired: &mut Paired, reason: Cancel) -> Option<(String, bool)> {
        paired.ride(Outcome::Cancelled(reason));
        self.feedback(reason.label().into())
    }

    fn ride(&mut self, m: &Mod, me: Guid, c: &Ctx, paired: &mut Paired) -> Option<(String, bool)> {
        if let Some((at, text)) = &self.notice && at.elapsed() < Duration::from_millis(1500) {
            return Some((text.clone(), false));
        }
        self.notice = None;
        let pending = self.boarding.take();
        // A takeover can invalidate the protected ride before the normal seat check.
        // Use only the seated local sample for the originally requested vehicle.
        if pending.as_ref().is_some_and(|r| Some(r.car) == c.local_driver_car) {
            paired.ride(Outcome::Observed(Some(-1)));
        }
        let (Some(car), Some(driver), Some((instance, seq)), Some(vehicle)) =
            (c.their_car, c.stand_in, c.ride_sample, c.them.and_then(|p| p.vehicle.as_ref()))
        else { return pending.and_then(|_| self.cancelled(paired, Cancel::Interrupted)); };
        if vehicle.instance != instance || instance == 0 || world::model_of(m, car) != Some(vehicle.model) {
            return pending.and_then(|_| self.cancelled(paired, Cancel::ChangedCar));
        }
        if vehicle.entering || vehicle.seat != -1 || world::ped_in_seat(m, car, -1) != Some(driver) {
            return pending.and_then(|_| self.cancelled(paired, Cancel::Driver));
        }
        if world::is_dead(m, me) { return pending.and_then(|_| self.cancelled(paired, Cancel::Interrupted)); }
        let current = world::vehicle_of(m, me);
        if let Some(mut r) = pending {
            if (r.car, r.instance) != (car, instance) || current.is_some_and(|g| g != car) {
                return self.cancelled(paired, Cancel::ChangedCar);
            }
            if r.driver != driver { return self.cancelled(paired, Cancel::Driver); }
            if r.since.elapsed() >= BOARD_FOR { return self.cancelled(paired, Cancel::Timeout); }
            if current == Some(car) {
                let seat = world::seat_of(m, me, car);
                paired.ride(Outcome::Observed(seat));
                if passenger_confirmed(&mut r.observed, seq, seat, r.seat) {
                    paired.ride(Outcome::Confirmed(r.seat));
                    return self.feedback(format!("Passenger seat {} confirmed", r.seat + 1));
                }
                if seat.is_some_and(|s| i32::from(s) != r.seat) {
                    return self.cancelled(paired, Cancel::WrongSeat);
                }
            } else if r.observed.is_some() { return self.cancelled(paired, Cancel::Left); }
            else if !world::boarding_safe(m, car) { return self.cancelled(paired, Cancel::Unsafe); }
            else if !world::seat_empty(m, car, r.seat) { return self.cancelled(paired, Cancel::SeatTaken); }
            else if !world::coords(m, me).zip(world::coords(m, car))
                .is_some_and(|(a,b)| a.distance(b) <= BOARD_M) {
                return self.cancelled(paired, Cancel::TooFar);
            }
            self.boarding = Some(r);
            return Some(("Boarding as passenger".into(), false));
        }
        if current.is_some() || world::coords(m, me)?.distance(world::coords(m, car)?) > BOARD_M
            || !world::boarding_safe(m, car) { return None; }
        let Some(seat) = world::free_passenger_seat(m, car) else {
            return Some(("No passenger seat available".into(), false));
        };
        if c.interact {
            paired.ride(Outcome::Requested(seat));
            if !world::board(m, me, car, seat) { return self.cancelled(paired, Cancel::Refused); }
            self.counts.boards += 1;
            self.boarding = Some(Ride { since: Instant::now(), car, instance, driver, seat, observed: None });
            return Some(("Boarding as passenger".into(), false));
        }
        Some((format!("[{}] Ride as passenger", c.key), false))
    }
}

use crate::paired::{Cancel, Paired, Ride as Outcome};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ride_feedback_is_passive_and_clears_on_disconnect() {
        let mut team = Team::default();
        let mut paired = Paired::default();
        paired.enable(true);
        paired.ride(Outcome::Requested(0));
        let notice = team.cancelled(&mut paired, Cancel::SeatTaken);
        assert_eq!(notice, Some(("Passenger seat taken".into(), false)));
        assert!(team.passive_notice());
        assert!(team.boarding.is_none());
        team.peer_left();
        assert!(!team.passive_notice());
        let mut data = String::new();
        paired.append(&mut data);
        assert!(data.contains("paired_cancel_SeatTaken=1\n"));
    }

    #[test]
    fn ride_requires_exact_seat_and_distinct_samples() {
        let mut seen = None;
        for seat in [Some(-1), None, Some(1), Some(0), Some(0)] {
            assert!(!passenger_confirmed(&mut seen, 9, seat, 0));
        }
        assert!(!passenger_confirmed(&mut seen, 8, Some(0), 0));
        assert!(passenger_confirmed(&mut seen, 10, Some(0), 0));
        assert!(!passenger_confirmed(&mut seen, 11, Some(-1), -1));
    }

    #[test]
    fn reconnect_drops_economy_and_pursuit_baselines() {
        let mut t = Team {
            money: Some(3000),
            theirs_before: 3,
            cleared: Some((Instant::now(), 3)),
            money_broken: true,
            payments: true,
            ..Team::default()
        };
        t.loot.mine.deposit = 3000;
        t.loot.mine.batch = 1;
        t.peer_left();
        assert!(!t.payments);
        assert_eq!(t.loot.mine.deposit, 0);
        assert!(t.last_ledger.as_ref().is_some_and(|line| line.contains("3000")));
        assert_eq!(t.money, None);
        assert_eq!(t.theirs_before, 0);
        assert!(t.cleared.is_none() && t.money_broken);
    }

    #[test]
    fn down_only_with_someone_to_help() {
        assert_eq!(LAST_HEALTH, 1);
        assert!(should_go_down(105, 110, 200, false, true));
        assert!(!should_go_down(150, 110, 200, false, true), "not hurt enough");
        assert!(!should_go_down(105, 110, 200, false, false), "nobody to help: the run fails as usual");
        assert!(!should_go_down(105, 110, 200, true, true), "already dead");
        assert!(!should_go_down(0, 1, 0, false, true), "health unknown");
    }

    #[test]
    fn the_threshold_can_be_set() {
        assert_eq!(threshold(130, 0), 1, "automatic: the last health there is");
        assert_eq!(threshold(200, 130), 130);
        assert_eq!(threshold(200, 500), 199, "never at full health");
        assert_eq!(threshold(1, 0), 1, "never below 1");
    }

    #[test]
    fn host_chase_survives_guest_clear_and_rejects_echoes() {
        assert_eq!(host_wanted(3, 0, None), WantedStep::Nothing);
        assert_eq!(host_wanted(0, 2, None), WantedStep::Report);
        let just_escaped = Some((Duration::from_millis(500), 2));
        assert_eq!(host_wanted(0, 2, just_escaped), WantedStep::Nothing);
        assert_eq!(host_wanted(0, 3, just_escaped), WantedStep::Report);
        assert_eq!(host_wanted(0, 2, Some((Duration::from_secs(4), 2))), WantedStep::Report);
    }

    #[test]
    fn stars_are_shared_both_ways() {
        assert_eq!(guest_wanted(Pursuit::Mirror, 0, 2, 0), WantedStep::Nothing);
        assert_eq!(guest_wanted(Pursuit::Mirror, 2, 0, 2), WantedStep::Clear);
        assert_eq!(guest_wanted(Pursuit::Guest, 0, 2, 0), WantedStep::Report);
        assert_eq!(wanted_step(0, 2, 0), WantedStep::Report);
        assert_eq!(wanted_step(1, 2, 2), WantedStep::Report);
        assert_eq!(wanted_step(2, 2, 2), WantedStep::Nothing);
        // They lost the police: the stars you had from them go.
        assert_eq!(wanted_step(1, 0, 2), WantedStep::Clear);
        // Yours are worse than theirs were: your own doing, they stay.
        assert_eq!(wanted_step(3, 0, 1), WantedStep::Nothing);
        assert_eq!(wanted_step(0, 0, 2), WantedStep::Nothing);
    }

    #[test]
    fn stars_given_straight_back_are_cleared_again() {
        let soon = Duration::from_secs(2);
        assert!(given_back(2, 0, 2, soon));
        assert!(!given_back(3, 0, 2, soon), "worse: this player's own doing");
        assert!(!given_back(2, 1, 2, soon), "they have stars again");
        assert!(!given_back(0, 0, 2, soon));
        assert!(!given_back(2, 0, 2, CLEAR_HOLD), "too long after");
    }

    #[test]
    fn earnings_split_in_half() {
        assert_eq!(split(1000), Some(500));
        assert_eq!(split(101), Some(50));
        assert_eq!(split(99), None);
        assert_eq!(split(-500), None, "spending is not split");
        assert_eq!(split(i64::MAX), Some(coop_net::MAX_PAYOUT));
    }
}
