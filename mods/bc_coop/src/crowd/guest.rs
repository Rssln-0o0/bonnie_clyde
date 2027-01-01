//! The guest's side of the crowd: inside the bubble its own street is
//! turned off and cleared away, and a copy of each of the host's entities
//! is made, kept where the host says, and hurt or killed as the host's is.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use coop_net::{Ent, MAX_ENTS, PlayerState, ent};
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Vector3};

use super::acts::{self, Aim, Look, TaskStep};
use super::{
    A_PLAYER, BARE_COPIES, Counts, Crowd, Firsts, HIDDEN_CHECKS, HORN_SEEN, MISSION_ENTITY, NEARBY_MAX, NEARBY_PEDS, NEARBY_VEHICLES,
    POPULATION_TYPE, Parts, RANDOM_COPS, Reaper, SET_DOOR, SET_FULLBEAM, SET_INDICATORS, SET_LIGHTS, SET_TYRE, SET_WINDOW, SHOT_DRAWN,
    SHOT_HURTS, TASK_GIVEN, THIS_FRAME, arr, call, hide, lead, mission_entity, v3,
};
use crate::debug::{self, dlog};
use crate::feature::Frame;
use crate::partner::{self, Order};
use crate::world::{self, Spawned};

/// A copy not heard of this long is removed.
pub(super) const STALE: Duration = Duration::from_secs(2);
/// A copy heard of within this is moved; older, it is left where it is.
const FRESH: Duration = Duration::from_millis(500);
/// The most copies kept.
const MAX_COPIES: usize = MAX_ENTS;
/// Copies are made only within this of the guest (m).
const SPAWN_RANGE: f32 = 220.0;
/// The least time between two spawns (ViceHook's block the fiber a while).
const SPAWN_GAP: Duration = Duration::from_millis(150);
/// Under ViceHook a spawn holds the game for a few frames, so copies come
/// slower there, and slower still while this player moves fast (driving
/// through traffic made the guest's game stall for seconds in 0.2.0).
const SPAWN_GAP_VICEHOOK: Duration = Duration::from_millis(450);
const SPAWN_GAP_FAST: Duration = Duration::from_millis(900);
/// This player moves fast above this (m/s): only vehicles are copied,
/// and only nearer ones.
const FAST_MPS: f32 = 15.0;
const SPAWN_RANGE_FAST: f32 = 140.0;
/// At most this many of this game's own entities are hidden at once.
const HIDE_MAX: usize = 256;
/// How many of the nearest waiting copies have their model asked for.
const LOAD_AHEAD: usize = 4;
/// How long a queued (larp) spawn is looked for, and how long a failed copy
/// waits before it is tried again.
const FIND_FOR: Duration = Duration::from_secs(3);
const RETRY_AFTER: Duration = Duration::from_secs(3);
/// A model not loaded this long is given up on for a while, so it does not
/// hold the farther copies back.
const LOAD_FOR: Duration = Duration::from_secs(5);
const MODEL_RETRY: Duration = Duration::from_secs(30);
/// Without this player, the host's world or the two places, everything is
/// held as it is this long before it is all taken down.
const MISSING_GRACE: Duration = Duration::from_secs(2);
/// No round at all from the host for this long: it is quiet (loading), and
/// its copies wait rather than being dropped one by one.
const HOST_QUIET: Duration = Duration::from_secs(1);
const FIND_RADIUS: f32 = 4.0;
/// Copies moved, checked and hurt-tested each frame, in turn.
const MOVE_BUDGET: usize = 24;
/// Copies put in place that are each logged; after them, every hundredth.
const SNAPS_LOGGED: u64 = 1500;
const SNAP_Z_M: f32 = 3.0;
/// How hard a vehicle copy is pulled toward the host's place (1/s).
const PULL: f32 = 1.5;
/// A ped copy is put back in its seat at most this often.
const SEAT_EVERY: Duration = Duration::from_secs(1);
/// After this player hit a copy, how long its death here waits for the
/// host's word before the copy is made again.
const DEAD_GRACE: Duration = Duration::from_millis(1500);
/// A weapon is tried this often, this many times.
const EQUIP_EVERY: Duration = Duration::from_millis(500);
const EQUIP_TRIES: u8 = 10;
/// On-foot orders: given again only this often unless they change.
const ORDER_EVERY: Duration = Duration::from_millis(250);
const ORDER_MOVE_M: f32 = 1.5;
/// The guest's own street near it is looked over this often, and at most
/// this many of its entities are deleted a frame.
const CLEAR_EVERY: Duration = Duration::from_millis(250);
const HIDE_PER_FRAME: usize = 6;
/// How far round this player CLEAR_AREA clears on entering the host's
/// street.
const CLEAR_RADIUS: f32 = 300.0;
/// For this long after that, what is left is hidden even in sight.
const JOIN_HIDE_ALL: Duration = Duration::from_secs(10);
/// Peds further out whose nearby lists are also read, per look.
const PROBES_PER_LOOK: usize = 2;
/// The population switches are set again this often while inside, in case
/// something else turned them back.
const REASSERT_EVERY: Duration = Duration::from_secs(5);
/// The round trip is read this often, to lead copies by half of it.
const RTT_EVERY: Duration = Duration::from_secs(1);
/// A copy whose host's ped shoots draws a shot this often, toward a target
/// at most this far (m).
const SHOT_EVERY: Duration = Duration::from_millis(350);
const SHOT_RANGE: f32 = 120.0;
/// What one drawn shot at this player takes off them (their game's health,
/// about 200 full): theirs to lose, as the host's game cannot hurt them.
const SHOT_DAMAGE: i32 = 8;
/// A task in place is given only to a copy this near its host's place
/// (m), whose host's ped goes slower than this (m/s).
const TASK_NEAR: f32 = 1.5;
const TASK_STILL: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Slot {
    /// Not made yet.
    Empty,
    /// Queued with larp's create native: to be found there.
    Asked {
        at: Vector3,
        since: Instant,
    },
    Have(Guid),
    /// Could not be made, or died here while the host's lives: tried again
    /// from the time held.
    Failed(Instant),
}

pub(super) struct Mirror {
    round: u32,
    pub(super) ent: Ent,
    heard: Instant,
    slot: Slot,
    /// The engine, siren and lock flags as last put on the copy.
    applied: Option<u16>,
    weapon: u32,
    weapon_tries: u8,
    weapon_at: Option<Instant>,
    order: Option<(Instant, Order)>,
    seat_at: Option<Instant>,
    /// A driver's: when it was last told to drive on.
    drive_at: Option<Instant>,
    hit_at: Option<Instant>,
    // Last local baseline, independent of newer incoming host health.
    local_hp: Option<i32>,
    death_reported: bool,
    /// Since when its model has been asked for without loading.
    loading_since: Option<Instant>,
    /// A vehicle copy's doors, tyres, windows and lights as put on it.
    look: Option<Look>,
    /// The task given it here (an `acts::here` value), and when.
    task: u8,
    task_at: Option<Instant>,
    /// Shots drawn, the last when; whether it faces a target now.
    shots: u32,
    shot_at: Option<Instant>,
    facing: bool,
}

impl Mirror {
    fn new(ent: Ent, round: u32, now: Instant) -> Self {
        Mirror {
            round,
            ent,
            heard: now,
            slot: Slot::Empty,
            applied: None,
            weapon: 0,
            weapon_tries: 0,
            weapon_at: None,
            order: None,
            seat_at: None,
            drive_at: None,
            hit_at: None,
            local_hp: None,
            death_reported: false,
            loading_since: None,
            look: None,
            task: ent::task::NONE,
            task_at: None,
            shots: 0,
            shot_at: None,
            facing: false,
        }
    }

    pub(super) fn have(&self) -> Option<Guid> {
        if let Slot::Have(g) = self.slot {
            Some(g)
        } else {
            None
        }
    }

    pub(super) fn vehicle(&self) -> bool {
        self.ent.kind == ent::VEHICLE
    }
}

/// A queued (larp) spawn whose copy was given up while on its way: found
/// and deleted when it turns up.
pub(super) struct Orphan {
    vehicle: bool,
    model: u64,
    at: Vector3,
    since: Instant,
    /// Who stood there before it was asked for.
    beside: Vec<Guid>,
}

/// The copies not heard of for too long.
fn stale_ids(heard: impl Iterator<Item = (u16, Instant)>, now: Instant) -> Vec<u16> {
    let mut out: Vec<u16> = heard
        .filter(|(_, at)| now.saturating_duration_since(*at) > STALE)
        .map(|(id, _)| id)
        .collect();
    out.sort_unstable();
    out
}

/// The order to make waiting copies in: the nearest to the guest first.
fn spawn_order(mut cands: Vec<(u16, f32)>) -> Vec<u16> {
    cands.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    cands.into_iter().map(|(id, _)| id).collect()
}

/// What to tell the host this player took off a copy whose host health is
/// `host` and whose health here is now `here`: all of it when the copy died
/// here, else what was lost, if anything.
fn impact_amount(host: i32, here: i32, dead: bool) -> Option<i32> {
    if dead {
        return Some(if host > 0 { host } else { 1000 });
    }
    let lost = host.saturating_sub(here);
    (host > 0 && lost > 0).then_some(lost)
}

fn local_loss(last: Option<i32>, host: i32, here: i32, dead: bool, reported: bool) -> Option<i32> {
    if dead && reported { return None; }
    if dead { return impact_amount(host, here, true); }
    // Never count a host heal or a previous unconfirmed wound as local damage.
    impact_amount(last.unwrap_or(host), here, false).map(|n| n.min(host)).filter(|n| *n > 0)
}

/// The same for a vehicle's body, read 0 to 1, in thousandths.
fn body_amount(host: f32, here: f32) -> Option<i32> {
    let lost = ((host - here) * 1000.0).round() as i32;
    (lost > 0).then_some(lost)
}

/// What to do about a hit this player landed on a copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Report {
    /// Nothing lost: nothing to tell.
    Nothing,
    /// Tell the host, whose real one takes it.
    Send(i32),
    /// Lost inside a place where this player's own blast or fire was asked
    /// of the host (`asked.rs`): the host's real blast or fire hurts the
    /// real one, so telling it too would hurt it twice.
    Asked,
}

/// `amount` what the copy lost ([`impact_amount`], [`body_amount`]), `asked`
/// whether the copy is inside a place asked for.
fn report(amount: Option<i32>, asked: bool) -> Report {
    match amount {
        None => Report::Nothing,
        Some(_) if asked => Report::Asked,
        Some(a) => Report::Send(a),
    }
}

/// Counts a hit left to the host's own blast or fire, logging the first.
fn note_asked(counts: &mut Counts, id: u16, what: &str) {
    counts.impacts_asked += 1;
    if counts.impacts_asked == 1 {
        dlog!(
            Info,
            "crowd",
            "a hit on the copy of {id} ({what}) is not sent: this player's blast or fire there was asked of the host, whose own decides (counted as left to the host)"
        );
    }
}

/// Whether `order` is worth giving, against the last one given `since` ago
/// (a ped's task restarts when given again; after `partner.rs`).
fn worth_giving(last: Option<(Duration, Order)>, order: Order) -> bool {
    let moved = |a: Vector3, b: Vector3| {
        world::flat_distance(a, b) > ORDER_MOVE_M || (a.z - b.z).abs() > ORDER_MOVE_M
    };
    match (last, order) {
        (_, Order::Hold) => false,
        (_, Order::Snap { .. }) => true,
        (None, _) => true,
        (
            Some((
                since,
                Order::Go {
                    to: was, speed: s0, ..
                },
            )),
            Order::Go { to, speed, .. },
        ) => (since >= ORDER_EVERY && (s0 != speed || moved(was, to))) || since >= ORDER_EVERY * 4,
        (Some((since, _)), _) => since >= ORDER_EVERY,
    }
}

/// The guest's street starts a step at a time after this player enters
/// it, a couple of seconds apart, each step logged (and the log flushed)
/// before it: all at once, in the join's own frame beside the stand-in,
/// the game crashed (0.3.0 test, 2026-12-18) and the log could not say
/// which step it was.
const WARM_STEPS: [&str; 4] = [
    "turning the game's population switches off (density caps, random cops, trains, boats)",
    "setting the *_DENSITY_MULTIPLIER_THIS_FRAME natives to 0 each frame",
    "hiding this game's own people and cars near this player (freeze, invisible, no collision)",
    "making copies of the host's people and cars",
];
const WARM_POPULATION: u8 = 1;
const WARM_DENSITY: u8 = 2;
const WARM_HIDE: u8 = 3;
const WARM_DONE: u8 = 4;
/// Seconds after entering when each step starts.
/// The first comes after the stand-in (made 3 s after the join).
const WARM_AT: [u64; 4] = [6, 8, 10, 12];

/// The warm-up step reached this long after entering the host's street:
/// 0 (nothing yet) to [`WARM_DONE`].
pub(super) fn warmup(since: Duration) -> u8 {
    WARM_AT.iter().filter(|s| since >= Duration::from_secs(**s)).count() as u8
}

/// At most this many copies of Jason's or Lucia's model at once. The bot
/// sends its crowd's walkers as the other protagonist; under ViceHook the
/// 6th such ped (with the stand-in, the 7th) faulted inside VISE's
/// spawnPed and stopped the mod (2026-12-18). A real host's street is of
/// ambient models, so this only holds the odd story ped back.
const PROTAGONIST_COPIES: usize = 2;

fn is_protagonist(model: u64) -> bool {
    model == world::JASON || model == world::LUCIA
}

/// The host's mission entities may take the protagonist copies up to this
/// many (5 of one model, with the stand-in, were made without trouble).
const PROTAGONIST_COPIES_MISSION: usize = 4;
/// Taken off a mission entity's distance so that it is made first.
const MISSION_FIRST: f32 = 100_000.0;

/// Whether one more copy of `model` (one of the host's mission entities,
/// or not) may be made with `made` protagonist copies already about.
fn protagonist_room(made: usize, model: u64, mission: bool) -> bool {
    !is_protagonist(model) || made < if mission { PROTAGONIST_COPIES_MISSION } else { PROTAGONIST_COPIES }
}

/// What a copy's update needs from this frame.
pub(super) struct Ctx {
    now: Instant,
    me: Option<Guid>,
    my_car: Option<Guid>,
    /// Seconds to lead the host's places by (half the round trip).
    lead: f32,
    parts: Parts,
}

impl Crowd {
    pub(super) fn guest_step(&mut self, m: &Mod, f: &Frame) {
        let now = Instant::now();
        let rounds = f.session.take_ents();
        // A negotiated peer announces street sharing in its high-rate
        // player state. Classic mode relies on the slower world broadcast.
        let crowd = self.roam.or_else(|| f.partner.world.map(|w| w.crowd));
        let dist = match (f.me_state, f.them) {
            (Some(a), Some(b)) => Some(world::flat_distance(v3(a.pos), v3(b.pos))),
            _ => None,
        };
        if f.me.is_none() || crowd.is_none() || dist.is_none() {
            let since = *self.missing_since.get_or_insert(now);
            if self.sharing()
                && (self.thinned || !self.copies.is_empty())
                && now.saturating_duration_since(since) < MISSING_GRACE
            {
                // A moment without this player, the host's world or a
                // place: everything is held as it is.
                self.take(m, rounds, now);
                return;
            }
        } else {
            self.missing_since = None;
        }
        let wanted = self.sharing() && crowd == Some(true);
        if let Some(inside) = self.bubble.update(dist.filter(|_| wanted)) {
            if inside {
                self.counts.bubble_in += 1;
                self.entered_at = Some(now);
                self.warm = 0;
                self.area_cleared_at = None;
            } else {
                self.counts.bubble_out += 1;
            }
            dlog!(
                Info,
                "crowd",
                "{} the host's street ({} m from the host)",
                if inside { "entering" } else { "leaving" },
                dist.map_or("?".into(), |d| format!("{d:.0}"))
            );
        }
        let Some(me) = f.me.filter(|_| wanted && self.bubble.inside) else {
            if self.thinned || !self.copies.is_empty() {
                self.shutdown(
                    m,
                    if wanted {
                        "out of the host's street"
                    } else {
                        "not wanted"
                    },
                );
            }
            self.find_orphans(m, f.me);
            return;
        };
        let since = now.saturating_duration_since(*self.entered_at.get_or_insert(now));
        let step = warmup(since);
        while self.warm < step {
            self.warm += 1;
            dlog!(
                Info,
                "crowd",
                "warm-up {}/{}: {}",
                self.warm,
                WARM_DONE,
                WARM_STEPS[self.warm as usize - 1]
            );
            debug::flush();
        }
        if step < WARM_POPULATION {
            // Just entered: the stand-in and the rest of the join go first,
            // the host's rounds are only kept.
            self.take(m, rounds, now);
            return;
        }
        if !self.thinned
            || self
                .thinned_at
                .is_none_or(|t| now.saturating_duration_since(t) > REASSERT_EVERY)
        {
            if !self.thinned {
                dlog!(
                    Info,
                    "crowd",
                    "turning this game's own street off near the host"
                );
            }
            self.set_population(m, false);
            self.thinned = true;
            self.thinned_at = Some(now);
        }
        if step >= WARM_DENSITY {
            self.suppress_this_frame(m);
        }
        self.speed = f.me_state.map_or(0.0, |s| {
            let [x, y, z] = s.vel;
            (x * x + y * y + z * z).sqrt()
        });
        if self
            .rtt_at
            .is_none_or(|t| now.saturating_duration_since(t) > RTT_EVERY)
        {
            self.rtt_at = Some(now);
            self.lead = f
                .session
                .stats()
                .rtt_avg_ms
                .map_or(0.05, |ms| (ms / 2000.0).clamp(0.0, 0.5));
        }

        if !rounds.is_empty() {
            self.last_round = Some(now);
        }
        self.take(m, rounds, now);
        if let Some((round, ids)) = self.roster.take()
            && self.nearby && self.roam == Some(true)
        {
            let expired: Vec<_> = self.copies.iter().filter_map(|(&id, c)| {
                (coop_net::newer(round, c.round) && ids.binary_search(&id).is_err()).then_some(id)
            }).collect();
            for id in expired { self.drop_copy(m, id, "host roster"); }
            if ids.iter().any(|id| !self.copies.contains_key(id)) {
                self.refresh(f.session, false);
            }
        }
        // When the whole host goes quiet (a loading screen there), the copies
        // wait as they are; only ones the host stopped sending are dropped.
        // Quiet means the host sends nothing at all, its player states too: an
        // empty street (no rounds, as the host sends none then) is not quiet.
        let host_quiet = self.last_round.is_some_and(|t| now.saturating_duration_since(t) > HOST_QUIET)
            && f.partner.state_age.is_none_or(|a| a > HOST_QUIET);
        if host_quiet && !self.quiet_logged {
            self.quiet_logged = true;
            dlog!(Info, "crowd", "nothing from the host for {} s: its street waits as it is", HOST_QUIET.as_secs());
        } else if !host_quiet && self.quiet_logged {
            self.quiet_logged = false;
            dlog!(Info, "crowd", "the host's street is coming again");
            for c in self.copies.values_mut() {
                c.heard = now;
            }
        }
        if !host_quiet {
            for id in stale_ids(self.copies.iter().map(|(id, c)| (*id, c.heard)), now) {
                self.drop_copy(m, id, "not heard of");
            }
        }

        let my_car = world::vehicle_of(m, me);
        let me_at = f
            .me_state
            .map(|s| v3(s.pos))
            .or_else(|| world::coords(m, me));
        if let Some(me_at) = me_at.filter(|_| !host_quiet && step >= WARM_DONE) {
            self.spawn_next(m, me_at, now);
        }
        self.find_orphans(m, Some(me));

        let ctx = Ctx {
            now,
            me: Some(me),
            my_car,
            lead: self.lead,
            parts: self.effective_parts(),
        };
        let mut ids: Vec<u16> = self.copies.keys().copied().collect();
        ids.sort_unstable();
        if !ids.is_empty() && !host_quiet {
            let start = self.turn % ids.len();
            let take = ids.len().min(MOVE_BUDGET);
            self.turn = start + take;
            for i in 0..take {
                let id = ids[(start + i) % ids.len()];
                self.update(m, f, id, &ctx);
            }
        }

        if step >= WARM_HIDE {
            if self.area_cleared_at.is_none() {
                self.area_cleared_at = Some(now);
                // Free roam uses the reversible population filter. A broad
                // CLEAR_AREA here could wipe objects in an active encounter.
                if self.roam.is_none() {
                    self.clear_area(m, me);
                }
            }
            self.thin(m, me, now, f.budget);
        }
    }

    /// On entering the host's street, before any copy is made: this
    /// game's own people and cars round this player are cleared out at
    /// once, as far as CLEAR_AREA reaches (much further than the nearby
    /// lists). The mod's own (mission) entities are kept. What is left is
    /// hidden by [`Self::thin`].
    fn clear_area(&mut self, m: &Mod, me: Guid) {
        let Some(at) = world::coords(m, me) else {
            return;
        };
        let count = |c: &mut Self| {
            let peds = c.lister.list(m, me, false).map_or(0, |l| l.len());
            let cars = c.lister.list(m, me, true).map_or(0, |l| l.len());
            (peds, cars)
        };
        let before = count(self);
        let r = nat!(m, CLEAR_AREA, &Args::new().vector(at).float(CLEAR_RADIUS).bool(true));
        let after = count(self);
        dlog!(
            Info,
            "crowd",
            "CLEAR_AREA {:.0} m round this player {}: near them before {} peds {} vehicles, after {} peds {} vehicles (not yet confirmed in this build)",
            CLEAR_RADIUS,
            if r.is_some() { "called" } else { "could not be called" },
            before.0,
            before.1,
            after.0,
            after.1
        );
    }

    /// Takes the host's latest rounds in.
    fn take(&mut self, m: &Mod, rounds: Vec<(u32, Vec<Ent>)>, now: Instant) {
        for (round, ents) in rounds {
            // A delayed packet must not recreate a copy removed by a later roster.
            if self.roam == Some(true) && self.last_roster.is_some_and(|r| coop_net::newer(r, round)) {
                continue;
            }
            for e in ents {
                let room = self.copies.len() < MAX_COPIES;
                match self.copies.get_mut(&e.id) {
                    // Rounds span packets and unchanged entities skip rounds.
                    // Compare per ID before even considering model replacement.
                    Some(c) if !coop_net::newer(round, c.round) => continue,
                    Some(c) if c.ent.model == e.model && c.ent.kind == e.kind => {
                        if e.kind == ent::PED {
                            self.counts.ped_deaths += u64::from(e.has(ent::DEAD) && !c.ent.has(ent::DEAD));
                            self.counts.reactions += u64::from(super::host::threat(e.task) && c.ent.task != e.task);
                        }
                        c.round = round;
                        c.ent = e;
                        c.heard = now;
                    }
                    Some(_) => {
                        let id = e.id;
                        self.drop_copy(m, id, "now of another model");
                        self.counts.remodelled += 1;
                        self.copies.insert(id, Mirror::new(e, round, now));
                    }
                    None if room => {
                        self.copies.insert(e.id, Mirror::new(e, round, now));
                    }
                    None => {}
                }
            }
        }
    }

    /// Makes the nearest waiting copy, or looks for the one queued.
    fn spawn_next(&mut self, m: &Mod, me_at: Vector3, now: Instant) {
        if let Some((&id, at, since, vehicle, model)) =
            self.copies.iter().find_map(|(id, c)| match c.slot {
                Slot::Asked { at, since } => Some((id, at, since, c.vehicle(), c.ent.model)),
                _ => None,
            })
        {
            self.find_asked(m, id, at, since, vehicle, model, now);
            return;
        }
        let fast = self.speed > FAST_MPS;
        let gap = if fast {
            SPAWN_GAP_FAST
        } else if crate::vicehook::active() {
            SPAWN_GAP_VICEHOOK
        } else {
            SPAWN_GAP
        };
        let range = if fast { SPAWN_RANGE_FAST } else { SPAWN_RANGE };
        if self
            .last_spawn
            .is_some_and(|t| now.saturating_duration_since(t) < gap)
        {
            return;
        }
        let have = |cid: u16| self.copies.get(&cid).and_then(Mirror::have);
        let protagonists = self
            .copies
            .values()
            .filter(|c| is_protagonist(c.ent.model) && matches!(c.slot, Slot::Have(_) | Slot::Asked { .. }))
            .count();
        if protagonists >= PROTAGONIST_COPIES && !self.protagonists_capped {
            self.protagonists_capped = true;
            dlog!(
                Warn,
                "crowd",
                "the host sends people of Jason's or Lucia's model: only {PROTAGONIST_COPIES} are copied (VISE's spawnPed faulted on the 6th, 2026-12-18)"
            );
        }
        let cands: Vec<(u16, f32)> = self
            .copies
            .iter()
            .filter(|(_, c)| match c.slot {
                Slot::Empty => true,
                Slot::Failed(retry) => now >= retry,
                _ => false,
            })
            .filter(|(_, c)| {
                !c.ent.has(ent::DEAD) && now.saturating_duration_since(c.heard) < FRESH
            })
            .filter(|(_, c)| c.ent.car.is_none_or(|cid| have(cid).is_some()))
            .filter(|(_, c)| protagonist_room(protagonists, c.ent.model, c.ent.has(ent::MISSION)))
            // Moving fast, people on foot are passed in a moment: only
            // vehicles (and the people in them) are made.
            .filter(|(_, c)| !fast || c.vehicle() || c.ent.car.is_some() || c.ent.has(ent::COMBAT | ent::SHOOTING))
            .map(|(id, c)| (*id, world::flat_distance(v3(c.ent.pos), me_at),
                c.ent.has(ent::MISSION | ent::SIREN | ent::COMBAT | ent::SHOOTING | ent::POLICE)))
            .filter(|(_, d, _)| *d <= range)
            // Prioritize active encounters within the existing spawn radius.
            .map(|(id, d, mission)| (id, if mission { d - MISSION_FIRST } else { d }))
            .collect();
        for id in spawn_order(cands).into_iter().take(LOAD_AHEAD) {
            let Some(c) = self.copies.get(&id) else {
                continue;
            };
            let (kind, model, heading) = (c.ent.kind, c.ent.model, c.ent.rot[2]);
            let car = c
                .ent
                .car
                .and_then(|cid| self.copies.get(&cid))
                .and_then(Mirror::have);
            let pos = c.ent.pos;
            if !world::load_model(m, model) {
                // A model that never loads gives way to the others.
                if let Some(c) = self.copies.get_mut(&id) {
                    let since = *c.loading_since.get_or_insert(now);
                    if now.saturating_duration_since(since) > LOAD_FOR {
                        dlog!(
                            Debug,
                            "crowd",
                            "model {model:016x} of {id} did not load within {} s: left for {} s",
                            LOAD_FOR.as_secs(),
                            MODEL_RETRY.as_secs()
                        );
                        self.counts.spawn_failures += 1;
                        c.loading_since = None;
                        c.slot = Slot::Failed(now + MODEL_RETRY);
                    }
                }
                continue;
            }
            let at = car
                .and_then(|g| world::coords(m, g))
                .map_or(v3(pos), |p| Vector3::new(p.x, p.y, p.z + 2.0));
            self.last_spawn = Some(now);
            let vehicle = kind == ent::VEHICLE;
            // Whoever stands there already is not the copy.
            self.asked_beside = world::listed_near(m, at, FIND_RADIUS, vehicle);
            let got = if vehicle {
                world::request_vehicle(m, model, at, heading)
            } else {
                // Not spawnPed (`request_ped`): its peds are not drawn.
                world::create_ped(m, model, at, heading)
            };
            if let Some(c) = self.copies.get_mut(&id) {
                c.loading_since = None;
            }
            match got {
                Spawned::Made(g) => self.setup(m, id, g, car, vehicle, now),
                Spawned::Queued => {
                    if let Some(c) = self.copies.get_mut(&id) {
                        c.slot = Slot::Asked { at, since: now };
                    }
                }
                Spawned::Refused => {
                    self.counts.spawn_failures += 1;
                    dlog!(Debug, "crowd", "a copy of {id} ({model:016x}) was refused");
                    if let Some(c) = self.copies.get_mut(&id) {
                        c.slot = Slot::Failed(now + RETRY_AFTER);
                    }
                }
            }
            return;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn find_asked(
        &mut self,
        m: &Mod,
        id: u16,
        at: Vector3,
        since: Instant,
        vehicle: bool,
        model: u64,
        now: Instant,
    ) {
        let mut known: Vec<Guid> = self.copies.values().filter_map(Mirror::have).collect();
        known.extend(self.reaper.protect.iter().copied());
        known.extend(self.asked_beside.iter().copied());
        let found = if vehicle {
            world::closest_vehicle_of(m, at, FIND_RADIUS, model, &known)
        } else {
            world::closest_ped_of(m, at, FIND_RADIUS, model, &known)
        };
        match found {
            Some(g) => {
                let car = self
                    .copies
                    .get(&id)
                    .and_then(|c| c.ent.car)
                    .and_then(|cid| self.copies.get(&cid))
                    .and_then(Mirror::have);
                // Taken for this game's own street before it was found.
                self.doomed.retain(|(d, _)| *d != g);
                if self.hidden.remove(&g).is_some() {
                    hide(m, g, false);
                    dlog!(Debug, "crowd", "the copy of {id} had been hidden as this game's own: shown again");
                }
                self.setup(m, id, g, car, vehicle, now);
            }
            None if now.saturating_duration_since(since) > FIND_FOR => {
                self.counts.spawn_failures += 1;
                dlog!(
                    Debug,
                    "crowd",
                    "the copy of {id} ({model:016x}) did not turn up within {} s",
                    FIND_FOR.as_secs()
                );
                if let Some(c) = self.copies.get_mut(&id) {
                    c.slot = Slot::Failed(now + RETRY_AFTER);
                }
                // It may still come: deleted if it does.
                self.orphans.push(Orphan {
                    vehicle,
                    model,
                    at,
                    since: now,
                    beside: self.asked_beside.clone(),
                });
            }
            None => {}
        }
    }

    /// A copy was made: readies it and keeps it.
    fn setup(&mut self, m: &Mod, id: u16, g: Guid, car: Option<Guid>, vehicle: bool, now: Instant) {
        let Some(c) = self.copies.get_mut(&id) else {
            self.reaper.delete(m, g, vehicle);
            return;
        };
        if c.vehicle() {
            nat!(
                m,
                SET_ENTITY_AS_MISSION_ENTITY,
                &Args::new().guid(g).bool(true).bool(true)
            );
            world::set_rotation(m, g, v3(c.ent.rot));
            world::set_velocity(m, g, v3(c.ent.vel));
        } else {
            world::make_obedient(m, g);
            world::set_invincible(m, g, false);
            if c.ent.health > 0 {
                world::set_health(m, g, c.ent.health);
            }
            if let Some(car) = car {
                world::put_in(m, g, car, i32::from(c.ent.seat));
                c.seat_at = Some(now);
            }
        }
        c.local_hp = None;
        c.death_reported = false;
        c.hit_at = None;
        c.slot = Slot::Have(g);
        // A fresh copy: shut, whole and idle.
        c.look = None;
        c.task = ent::task::NONE;
        c.task_at = None;
        c.facing = false;
        self.counts.spawned += 1;
        dlog!(
            Debug,
            "crowd",
            "copy of {id} ({} {:016x}) made: {g}",
            if c.vehicle() { "vehicle" } else { "ped" },
            c.ent.model
        );
    }

    /// Where the copy `c` aims, in this game, and at what: only while its
    /// host's ped fights.
    fn aim_of(&self, m: &Mod, f: &Frame, c: &Mirror, ctx: &Ctx) -> Option<(Vector3, Aim)> {
        if !ctx.parts.aim || c.vehicle() || !c.ent.has(ent::COMBAT) && !c.ent.has(ent::SHOOTING) || c.ent.has(ent::DEAD) {
            return None;
        }
        let aim = acts::resolve(c.ent.target, c.ent.aim);
        let at = match aim {
            Aim::Me => ctx.me.and_then(|g| world::coords(m, g)),
            Aim::Partner => f.stand_in.and_then(|g| world::coords(m, g)),
            Aim::Copy(other) => self
                .copies
                .get(&other)
                .map(|o| o.have().and_then(|g| world::coords(m, g)).unwrap_or(v3(o.ent.pos))),
            Aim::Point(p) => Some(v3(p)),
            Aim::Nothing => None,
        }?;
        Some((at, aim))
    }

    /// Moves one copy after the host's, and checks its health both ways.
    fn update(&mut self, m: &Mod, f: &Frame, id: u16, ctx: &Ctx) {
        let car = self
            .copies
            .get(&id)
            .and_then(|c| c.ent.car)
            .and_then(|cid| self.copies.get(&cid))
            .and_then(Mirror::have);
        let aim = self.copies.get(&id).and_then(|c| self.aim_of(m, f, c, ctx));
        let Some(c) = self.copies.get_mut(&id) else {
            return;
        };
        let Slot::Have(g) = c.slot else { return };
        if !world::exists(m, g) {
            dlog!(Debug, "crowd", "the copy of {id} is gone; making it again");
            self.counts.lost += 1;
            c.slot = Slot::Failed(ctx.now + RETRY_AFTER);
            return;
        }
        if Some(g) == ctx.my_car {
            // This player took it: left alone.
            return;
        }
        if c.vehicle() {
            update_vehicle(m, f, id, c, g, ctx, &mut self.counts, &mut self.firsts, &mut self.trials.setters);
        } else {
            let mut out = Out {
                counts: &mut self.counts,
                reaper: &mut self.reaper,
                firsts: &mut self.firsts,
            };
            update_ped(m, f, id, c, g, car, aim, ctx, &mut out);
        }
    }

    /// Hides what is left of this game's own street near this player, a
    /// few a frame: out of sight and without collision. Nothing the game's
    /// population owns is deleted; with the density at 0 the game lets
    /// those go by itself, and anything still here is shown again when this
    /// player leaves the host's street.
    fn thin(&mut self, m: &Mod, me: Guid, now: Instant, budget: &crate::budget::Budget) {
        use crate::budget::Job;
        if self
            .cleared_at
            .is_none_or(|t| now.saturating_duration_since(t) > CLEAR_EVERY)
        {
            self.cleared_at = Some(now);
            // Forget the hidden ones the game has let go, a few per look.
            let check: Vec<Guid> = self.hidden.keys().copied().skip(self.hidden_turn % self.hidden.len().max(1)).take(HIDDEN_CHECKS).collect();
            self.hidden_turn = self.hidden_turn.wrapping_add(HIDDEN_CHECKS);
            for g in check {
                if !world::exists(m, g) {
                    self.hidden.remove(&g);
                }
            }
            // A hidden car this player got into is shown again.
            if let Some(car) = world::vehicle_of(m, me)
                && self.hidden.remove(&car).is_some()
            {
                hide(m, car, false);
                for s in -1..world::passenger_seats(m, car) {
                    if let Some(p) = world::ped_in_seat(m, car, s)
                        && self.hidden.remove(&p).is_some()
                    {
                        hide(m, p, false);
                    }
                }
                dlog!(Info, "crowd", "this player got into a hidden car {car}: shown again");
            }
        }
        let interval = budget.interval(Job::Crowd, CLEAR_EVERY);
        let discover = self.searched_at.is_none_or(|t| now.saturating_duration_since(t) >= interval)
            && budget.claim(Job::Crowd);
        if !discover && self.doomed.is_empty() { return; }
        let ours: HashSet<Guid> = self.copies.values().filter_map(Mirror::have).collect();
        if discover {
            self.searched_at = Some(now);
            // The game's nearby lists reach only a short way round a ped:
            // asked round this player alone, its street stays in sight a
            // little further out and vanishes as one comes close. So they
            // are also asked round a few peds further out (copies of the
            // host's people and peds already hidden; never a vehicle), a
            // couple a look in turn, which reaches past this player's own.
            let mut far: Vec<Guid> = self
                .copies
                .values()
                .filter(|c| !c.vehicle())
                .filter_map(Mirror::have)
                .chain(self.hidden.iter().filter(|(_, v)| !**v).map(|(g, _)| *g))
                .filter(|g| *g != me)
                .collect();
            far.sort_unstable_by_key(|g| (g.low, g.high));
            far.dedup();
            let mut probes = vec![me];
            if !far.is_empty() {
                for i in 0..PROBES_PER_LOOK.min(far.len()) {
                    probes.push(far[(self.probe_turn + i) % far.len()]);
                }
                self.probe_turn = self.probe_turn.wrapping_add(PROBES_PER_LOOK);
            }
            for (i, probe) in probes.into_iter().enumerate() {
                let mine = i == 0;
                for vehicles in [false, true] {
                    let (bit, name) = if vehicles {
                        (NEARBY_VEHICLES, "GET_PED_NEARBY_VEHICLES")
                    } else {
                        (NEARBY_PEDS, "GET_PED_NEARBY_PEDS")
                    };
                    let list = match self.lister.list(m, probe, vehicles) {
                        Ok(list) => {
                            if mine {
                                self.firsts
                                    .log(bit, name, || format!("{} near this player", list.len()));
                            }
                            list
                        }
                        Err(e) => {
                            if mine {
                                self.firsts.log(bit, name, || format!("nothing read: {e}"));
                            }
                            continue;
                        }
                    };
                    for g in list {
                        if g != me
                            && !ours.contains(&g)
                            && !self.hidden.contains_key(&g)
                            && !self.reaper.spared(g)
                            && !self.doomed.iter().any(|(d, _)| *d == g)
                            && self.doomed.len() < NEARBY_MAX as usize
                        {
                            self.doomed.push_back((g, vehicles));
                            if !mine {
                                self.counts.found_far += 1;
                                if self.counts.found_far == 1 {
                                    dlog!(Info, "crowd", "asking round a ped further out ({probe}) found more of this game's street: the search reaches past this player's own");
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut done = 0;
        while done < HIDE_PER_FRAME && self.hidden.len() < HIDE_MAX {
            let Some((g, vehicle)) = self.doomed.pop_front() else {
                break;
            };
            if ours.contains(&g)
                || self.hidden.contains_key(&g)
                || self.reaper.spared(g)
                || g == me
                || !world::exists(m, g)
            {
                continue;
            }
            done += 1;
            let mission = mission_entity(m, g);
            self.firsts
                .log(MISSION_ENTITY, "IS_ENTITY_A_MISSION_ENTITY", || {
                    format!("{mission:?}")
                });
            if mission != Some(false) {
                continue;
            }
            // Never hidden while this player can see it: it would vanish
            // before their eyes. It is listed again on the next look and
            // goes once it is off screen or behind something.
            // (Right after joining everything goes at once: the street is
            // being swapped for the host's.)
            let joining = self.area_cleared_at.is_some_and(|t| now.saturating_duration_since(t) < JOIN_HIDE_ALL);
            if !joining && world::in_sight(m, g) {
                self.counts.waited_in_sight += 1;
                if self.counts.waited_in_sight == 1 {
                    dlog!(Info, "crowd", "this game's own {} {g} is in sight: it is hidden only once this player looks away", if vehicle { "vehicle" } else { "ped" });
                }
                continue;
            }
            if self.types_logged < 8 {
                self.types_logged += 1;
                let kind =
                    nat!(m, GET_ENTITY_POPULATION_TYPE, &Args::new().guid(g)).map(|r| r.int());
                self.firsts
                    .log(POPULATION_TYPE, "GET_ENTITY_POPULATION_TYPE", || {
                        format!("{kind:?}")
                    });
                let model = world::model_of(m, g).map_or("?".into(), |h| format!("{h:016x}"));
                dlog!(
                    Debug,
                    "crowd",
                    "hiding this game's own {} {g}: model {model}, population type {kind:?}",
                    if vehicle { "vehicle" } else { "ped" }
                );
            }
            if vehicle {
                // The player's own car, or one a copy or the stand-in sits
                // in, stays.
                if self.reaper.me.is_some_and(|p| world::vehicle_of(m, p) == Some(g)) {
                    continue;
                }
                let seats = world::passenger_seats(m, g);
                let people: Vec<Guid> = (-1..seats)
                    .filter_map(|s| world::ped_in_seat(m, g, s))
                    .collect();
                if people
                    .iter()
                    .any(|p| *p == me || ours.contains(p) || self.reaper.spared(*p))
                {
                    continue;
                }
                for p in people {
                    if let std::collections::hash_map::Entry::Vacant(e) = self.hidden.entry(p) {
                        hide(m, p, true);
                        e.insert(false);
                    }
                }
            } else {
                let player = nat!(m, IS_PED_A_PLAYER, &Args::new().guid(g)).map(|r| r.bool());
                self.firsts
                    .log(A_PLAYER, "IS_PED_A_PLAYER", || format!("{player:?}"));
                if player != Some(false) {
                    continue;
                }
                if let Some(car) = world::vehicle_of(m, g)
                    && (ours.contains(&car) || self.reaper.spared(car))
                {
                    continue;
                }
            }
            hide(m, g, true);
            self.hidden.insert(g, vehicle);
            self.counts.cleared += 1;
        }
    }

    /// Shows again every one of this game's own entities hidden here.
    fn unhide_all(&mut self, m: &Mod) {
        if self.hidden.is_empty() {
            return;
        }
        let mut shown = 0;
        for (g, _) in self.hidden.drain() {
            if world::exists(m, g) {
                hide(m, g, false);
                shown += 1;
            }
        }
        dlog!(
            Info,
            "crowd",
            "showed {shown} of this game's own people and vehicles again"
        );
    }

    /// The density multipliers the game resets each frame: 0 while this
    /// player is in the host's street.
    fn suppress_this_frame(&mut self, m: &Mod) {
        let a = nat!(
            m,
            _SET_PED_DENSITY_MULTIPLIER_THIS_FRAME,
            &Args::new().float(0.0)
        );
        nat!(
            m,
            SET_SCENARIO_PED_DENSITY_MULTIPLIER_THIS_FRAME,
            &Args::new().float(0.0)
        );
        nat!(
            m,
            SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME,
            &Args::new().float(0.0)
        );
        nat!(
            m,
            SET_RANDOM_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME,
            &Args::new().float(0.0)
        );
        nat!(
            m,
            SET_PARKED_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME,
            &Args::new().float(0.0)
        );
        // A fourth ped density, for ambient (wandering) peds.
        nat!(
            m,
            _SET_AMBIENT_PED_DENSITY_MULTIPLIER_THIS_FRAME,
            &Args::new().float(0.0)
        );
        self.firsts.log(
            THIS_FRAME,
            "the *_DENSITY_MULTIPLIER_THIS_FRAME natives",
            || if a.is_some() { "called".into() } else { "could not be called".into() },
        );
    }

    /// The population switches: off (`false`) near the host, back on after.
    fn set_population(&mut self, m: &Mod, on: bool) {
        let cap = if on { 1.0 } else { 0.0 };
        nat!(
            m,
            _SET_MAX_AMBIENT_PED_DENSITY_MULTIPLIER,
            &Args::new().float(cap)
        );
        nat!(
            m,
            _SET_VEHICLE_DENSITY_MULTIPLIER_CAP,
            &Args::new().float(cap)
        );
        let cops = nat!(m, SET_CREATE_RANDOM_COPS, &Args::new().bool(on));
        nat!(m, SET_RANDOM_TRAINS, &Args::new().bool(on));
        nat!(m, SET_RANDOM_BOATS, &Args::new().bool(on));
        self.firsts.log(
            RANDOM_COPS,
            "SET_CREATE_RANDOM_COPS / SET_RANDOM_TRAINS / SET_RANDOM_BOATS",
            || {
                if cops.is_some() {
                    "called".into()
                } else {
                    "could not be called".into()
                }
            },
        );
    }

    /// Removes one copy, and the people in it if it is a vehicle. A copy
    /// this player sits in (or the stand-in, or their car) is only
    /// forgotten, never deleted.
    fn drop_copy(&mut self, m: &Mod, id: u16, why: &str) {
        let Some(c) = self.copies.remove(&id) else {
            return;
        };
        self.counts.removed += 1;
        dlog!(Debug, "crowd", "removing the copy of {id}: {why}");
        match c.slot {
            Slot::Have(g) => {
                // A streamed-out handle can be reused. Never delete its replacement.
                if c.vehicle() && (self.reaper.spared(g) || world::model_of(m, g) != Some(c.ent.model)) {
                    return;
                }
                if c.vehicle() {
                    for r in self.copies.values_mut().filter(|r| r.ent.car == Some(id)) {
                        if let Slot::Have(p) = r.slot {
                            self.reaper.delete(m, p, false);
                            r.slot = Slot::Empty;
                        }
                    }
                }
                if c.vehicle() && !world::vacant_except(m, g, None) { return; }
                if !self.reaper.delete(m, g, c.vehicle()) {
                    dlog!(
                        Info,
                        "crowd",
                        "the copy of {id} ({g}) is left in the world, not deleted: this player is in it, or it was deleted a moment ago"
                    );
                }
            }
            Slot::Asked { at, .. } => self.orphans.push(Orphan {
                vehicle: c.vehicle(),
                model: c.ent.model,
                at,
                since: Instant::now(),
                beside: self.asked_beside.clone(),
            }),
            _ => {}
        }
    }

    /// Deletes every copy (but one this player is in) and turns this game's
    /// street back on.
    pub(super) fn shutdown(&mut self, m: &Mod, why: &str) {
        self.last_round = None;
        self.quiet_logged = false;
        self.entered_at = None;
        self.warm = 0;
        self.area_cleared_at = None;
        if !self.copies.is_empty() {
            dlog!(
                Info,
                "crowd",
                "deleting {} copies ({why})",
                self.copies.len()
            );
        }
        let now = Instant::now();
        // People first, so none is left in a deleted vehicle.
        for vehicles in [false, true] {
            for c in self.copies.values().filter(|c| c.vehicle() == vehicles) {
                match c.slot {
                    Slot::Have(g) => {
                        self.reaper.delete(m, g, vehicles);
                    }
                    Slot::Asked { at, .. } => self.orphans.push(Orphan {
                        vehicle: vehicles,
                        model: c.ent.model,
                        at,
                        since: now,
                        beside: self.asked_beside.clone(),
                    }),
                    _ => {}
                }
            }
        }
        self.counts.removed += self.copies.len() as u64;
        self.copies.clear();
        self.searched_at = None;
        self.doomed.clear();
        self.unhide_all(m);
        if self.thinned {
            dlog!(Info, "crowd", "turning this game's own street back on");
            self.set_population(m, true);
            self.thinned = false;
            self.thinned_at = None;
        }
    }

    /// Looks for one queued copy given up on, and deletes it if found.
    pub(super) fn find_orphans(&mut self, m: &Mod, me: Option<Guid>) {
        let now = Instant::now();
        self.orphans
            .retain(|o| now.saturating_duration_since(o.since) <= FIND_FOR);
        let Some(o) = self.orphans.first() else {
            return;
        };
        let not: Vec<Guid> = self
            .copies
            .values()
            .filter_map(Mirror::have)
            .chain(me)
            .chain(self.reaper.protect.iter().copied())
            .chain(o.beside.iter().copied())
            .collect();
        let found = if o.vehicle {
            world::closest_vehicle_of(m, o.at, FIND_RADIUS, o.model, &not)
        } else {
            world::closest_ped_of(m, o.at, FIND_RADIUS, o.model, &not)
        };
        if let Some(g) = found {
            let vehicle = o.vehicle;
            self.reaper.delete(m, g, vehicle);
            self.orphans.remove(0);
        } else {
            // The next one, next frame.
            self.orphans.rotate_left(1);
        }
    }
}

/// What a copy's update may change beside the copy.
struct Out<'a> {
    counts: &'a mut Counts,
    reaper: &'a mut Reaper,
    firsts: &'a mut Firsts,
}

enum DamageSource {
    Player(Guid),
    Vehicle(Guid),
}

fn damage_source(m: &Mod, g: Guid, ctx: &Ctx) -> Option<DamageSource> {
    let me = ctx.me?;
    if world::damaged_by(m, g, me) {
        Some(DamageSource::Player(me))
    } else if ctx.my_car.is_some_and(|car| world::damaged_by(m, g, car)) {
        Some(DamageSource::Vehicle(me))
    } else {
        None
    }
}

fn send_impact(m: &Mod, f: &Frame, c: &Mirror, source: DamageSource, amount: i32) -> bool {
    use coop_net::combat::{Combat, Contact, Trace};
    // A collision must never inherit the timing or aim of a recent drive-by.
    let (weapon, wall, trace) = match source {
        DamageSource::Player(me) => {
            let weapon = world::weapon(m, me);
            let (wall, _, trace) = f.latch.contact(f.me_state, weapon, c.round, false);
            (weapon, wall, trace)
        }
        DamageSource::Vehicle(me) => (world::weapon(m, me), coop_net::wall_ms(), Trace::Native),
    };
    f.session.send_combat(Combat {
        wall,
        snapshot: c.round,
        contact: Contact::Entity { ent: c.ent.id, model: c.ent.model, amount, weapon, trace },
    })
}

/// Health, seat, aim, task and place for a ped copy.
#[allow(clippy::too_many_arguments)]
fn update_ped(
    m: &Mod,
    f: &Frame,
    id: u16,
    c: &mut Mirror,
    g: Guid,
    car: Option<Guid>,
    aim: Option<(Vector3, Aim)>,
    ctx: &Ctx,
    out: &mut Out,
) {
    let Out { counts, reaper, firsts } = out;
    let now = ctx.now;
    if c.ent.has(ent::DEAD) {
        if !world::is_dead(m, g) {
            world::set_health(m, g, 0);
            counts.deaths += 1;
        }
        return;
    }
    let dead = world::is_dead(m, g);
    // Hurt by this player (or the car they drive): told to the host, and
    // the health put back to the host's, whose word it is.
    if let Some(source) = damage_source(m, g, ctx) {
        let here = world::health(m, g).unwrap_or(c.ent.health);
        let amount = local_loss(c.local_hp, c.ent.health, here, dead, c.death_reported)
            .filter(|_| f.effects && now.saturating_duration_since(c.heard) <= crate::roam::HIT_WINDOW);
        let asked = amount.is_some() && world::coords(m, g).is_some_and(|p| crate::asked::near(arr(p)));
        match report(amount, asked) {
            Report::Nothing => {}
            Report::Send(amount) => {
                if send_impact(m, f, c, source, amount) {
                    counts.impacts_sent += 1;
                    counts.ped_hits += 1;
                    c.death_reported = dead;
                }
                c.hit_at = Some(now);
                dlog!(
                    Debug,
                    "crowd",
                    "hit the copy of {id} for {amount} (dead here: {dead})"
                );
            }
            Report::Asked => {
                c.death_reported = dead;
                // Killed here, it waits as if hit for the host's word.
                c.hit_at = Some(now);
                note_asked(counts, id, "a ped");
            }
        }
        world::clear_damage(m, g);
    }
    if dead {
        if c.hit_at
            .is_some_and(|t| now.saturating_duration_since(t) < DEAD_GRACE)
        {
            return;
        }
        // Dead here, alive there: never raised, made again.
        dlog!(
            Debug,
            "crowd",
            "the copy of {id} died here but lives on the host's game: making it again"
        );
        reaper.delete(m, g, false);
        c.slot = Slot::Failed(now + RETRY_AFTER);
        c.order = None;
        counts.respawns += 1;
        return;
    }
    let hp = world::health(m, g);
    // Allow one short round trip before healing a just-hit mirror from a
    // pre-impact packet. The host can still lower HP or confirm death now.
    let waiting = c.hit_at.is_some_and(|t| now.saturating_duration_since(t) < FRESH);
    c.local_hp = if c.ent.health > 0 && hp.is_some_and(|h|
        h > c.ent.health + 1 || (!waiting && h < c.ent.health - 1)) {
        world::set_health(m, g, c.ent.health);
        world::health(m, g)
    } else { hp };
    if c.ent.weapon != 0 && !ctx.parts.arm {
        firsts.log(BARE_COPIES, "copies' guns", || {
            format!(
                "the host's {id} holds {:08x}; copies stay bare-handed (a gun in the hand of a ped without an inventory crashes this build at +0x558f29b; `crowd arm on` to try)",
                c.ent.weapon
            )
        });
    }
    if ctx.parts.arm
        && c.ent.weapon != 0
        && c.ent.weapon != c.weapon
        && c.weapon_tries < EQUIP_TRIES
        && c.weapon_at
            .is_none_or(|t| now.saturating_duration_since(t) >= EQUIP_EVERY)
    {
        c.weapon_at = Some(now);
        c.weapon_tries += 1;
        if world::equip(m, g, c.ent.weapon, true) {
            c.weapon = c.ent.weapon;
            c.weapon_tries = 0;
        }
    }

    // A seat.
    match (c.ent.car, car) {
        (Some(_), Some(car)) => {
            if world::vehicle_of(m, g) != Some(car)
                && c.seat_at
                    .is_none_or(|t| now.saturating_duration_since(t) >= SEAT_EVERY)
            {
                c.seat_at = Some(now);
                world::put_in(m, g, car, i32::from(c.ent.seat));
                c.drive_at = None;
            } else if c.ent.seat == -1 {
                // Told to drive on, as the partner's stand-in is, so that it
                // does not brake.
                let speed = c.ent.vel[0].hypot(c.ent.vel[1]);
                match c.drive_at {
                    None => {
                        c.drive_at = Some(now);
                        world::drive_on(m, g, car, speed.max(5.0));
                    }
                    Some(t) if now.saturating_duration_since(t) >= SEAT_EVERY => {
                        c.drive_at = Some(now);
                        world::cruise_speed(m, g, speed.max(5.0));
                    }
                    Some(_) => {}
                }
            }
            return;
        }
        // Its vehicle's copy is not here (yet).
        (Some(_), None) => return,
        (None, _) => {
            if world::vehicle_of(m, g).is_some() {
                world::stop(m, g);
                world::place(m, g, v3(c.ent.pos), c.ent.rot[2]);
                c.order = None;
                return;
            }
        }
    }

    // On foot: walked after the host's, as the stand-in is.
    let age = now.saturating_duration_since(c.heard);
    if age > FRESH {
        return;
    }
    let (Some(at), Some(heading)) = (world::coords(m, g), world::heading(m, g)) else {
        return;
    };
    let mut state = PlayerState {
        pos: arr(lead(c.ent.pos, c.ent.vel, age.as_secs_f32() + ctx.lead)),
        vel: c.ent.vel,
        heading: c.ent.rot[2],
        ..PlayerState::default()
    };

    // Whom the host's ped fights: faced (in place of the host's heading,
    // taken on the other game), and its shots drawn there.
    match aim {
        Some((target, kind)) => {
            state.heading = world::heading_towards(at, target);
            if !c.facing {
                c.facing = true;
                counts.faced += 1;
                dlog!(Debug, "crowd", "the copy of {id} faces its target ({kind:?}) at {target}");
            }
            if ctx.parts.shots
                && c.ent.has(ent::SHOOTING)
                && c.shot_at.is_none_or(|t| now.saturating_duration_since(t) >= SHOT_EVERY)
                && at.distance(target) <= SHOT_RANGE
            {
                c.shot_at = Some(now);
                let hurts = ctx.parts.hurt && kind == Aim::Me;
                let to = v3(acts::scatter(id, c.shots, arr(target)));
                c.shots = c.shots.wrapping_add(1);
                if acts::shoot(m, g, to, c.ent.weapon, if hurts { SHOT_DAMAGE } else { 0 }) {
                    counts.shots += 1;
                    firsts.log(SHOT_DRAWN, "SHOOT_SINGLE_BULLET_BETWEEN_COORDS from a copy", || {
                        format!("the copy of {id} shot toward {to} ({kind:?}, weapon {:08x})", c.ent.weapon)
                    });
                    if hurts {
                        counts.shots_hurting += 1;
                        firsts.log(SHOT_HURTS, "a copy's shot at this player", || {
                            format!("{SHOT_DAMAGE} damage a shot, in this game only (the host's stand-in of this player cannot be hurt there)")
                        });
                    }
                }
            }
        }
        None => c.facing = false,
    }

    // What the host's ped is busy with, given in place once settled; the
    // host's place always wins.
    let settled = c.ent.vel[0].hypot(c.ent.vel[1]) < TASK_STILL && world::flat_distance(at, v3(c.ent.pos)) < TASK_NEAR;
    let want = if ctx.parts.tasks { c.ent.task } else { ent::task::NONE };
    match acts::task_step(want, c.task, c.task_at.map(|t| now.saturating_duration_since(t)), settled) {
        TaskStep::Keep => {}
        TaskStep::Start(task) => {
            give_task(m, g, task, at, ctx.me);
            counts.tasks_given += 1;
            firsts.log(TASK_GIVEN, "a copy's task", || format!("the copy of {id} is given task {task} at {at} (TASK_COWER / TASK_HANDS_UP / TASK_DUCK / TASK_USE_NEAREST_SCENARIO_TO_COORD_WARP)"));
            c.task = task;
            c.task_at = Some(now);
            c.order = None;
        }
        TaskStep::Clear => {
            world::stop(m, g);
            c.task = ent::task::NONE;
            c.task_at = None;
            c.order = None;
        }
        TaskStep::Drop => {
            c.task = ent::task::NONE;
            c.task_at = None;
        }
    }
    let order = partner::foot_order(at, heading, &state);
    if c.task != ent::task::NONE {
        // Busy in place: only a snap (far off) moves it.
        if let Order::Snap { at: to, heading } = order {
            note_snap(counts, c, id, at, to);
            world::place(m, g, to, heading);
            c.task = ent::task::NONE;
            c.task_at = None;
        }
        return;
    }
    if !worth_giving(
        c.order.map(|(t, o)| (now.saturating_duration_since(t), o)),
        order,
    ) {
        return;
    }
    match order {
        Order::Snap { at: to, heading } => {
            note_snap(counts, c, id, at, to);
            world::place(m, g, to, heading);
        }
        Order::Go { to, speed, heading } => {
            world::go_to(m, g, to, speed, heading);
        }
        Order::Aim { to, speed, .. } => {
            world::go_to(m, g, to, speed, None);
        }
        Order::Turn(h) => world::set_heading(m, g, h),
        Order::Hold => {}
    }
    c.order = Some((now, order));
}

/// Logs what the game says of a car copy left behind.
fn note_stuck(m: &Mod, id: u16, g: Guid, me: Option<Guid>) {
    let yes = |hash: u64, name: &'static str| call(m, hash, name, &Args::new().guid(g)).map(|r| r.bool());
    let driver = world::ped_in_seat(m, g, -1);
    let far = me.and_then(|me| world::coords(m, me)).zip(world::coords(m, g)).map(|(a, b)| world::flat_distance(a, b));
    dlog!(
        Debug,
        "crowd",
        "left behind {id}: static {:?}, frozen {:?}, collision round it {:?}, visible {:?}, driver {}, moving {:?}, {far:?} m from this player",
        yes(n::IS_ENTITY_STATIC, "IS_ENTITY_STATIC"),
        yes(n::_IS_ENTITY_FROZEN, "_IS_ENTITY_FROZEN"),
        yes(n::HAS_COLLISION_LOADED_AROUND_ENTITY, "HAS_COLLISION_LOADED_AROUND_ENTITY"),
        yes(n::IS_ENTITY_VISIBLE, "IS_ENTITY_VISIBLE"),
        driver.is_some(),
        world::velocity(m, g),
    );
}

/// Counts a copy put in its place outright, and logs it (the first
/// [`SNAPS_LOGGED`], then every hundredth).
fn note_snap(counts: &mut Counts, c: &Mirror, id: u16, from: Vector3, to: Vector3) {
    counts.snaps += 1;
    let up = from.z - to.z;
    counts.snaps_height += u64::from(up.abs() > SNAP_Z_M);
    if counts.snaps <= SNAPS_LOGGED || counts.snaps.is_multiple_of(100) {
        let what = if c.vehicle() { "car" } else if c.ent.car.is_some() { "rider" } else { "person" };
        let speed = c.ent.vel[0].hypot(c.ent.vel[1]);
        dlog!(Debug, "crowd", "snap {}: the {what} copy of {id} was {:.1} m away ({up:.1} m up/down) from {to}, theirs at {speed:.1} m/s, heard {} ms ago", counts.snaps, world::flat_distance(from, to), c.heard.elapsed().as_millis());
    }
}

/// Gives a copy standing at `at` a task in place (an `acts::here` value).
/// `me` is this player, whom the copy cowers or puts its hands up to.
fn give_task(m: &Mod, g: Guid, task: u8, at: Vector3, me: Option<Guid>) {
    let from = me.unwrap_or(Guid::NONE);
    match task {
        // The scenario point the host's ped uses is in this game's map
        // too: the nearest one, warped onto, is that one.
        ent::task::SCENARIO => {
            let args = Args::new().guid(g).vector(at).float(TASK_NEAR).int(-1).int(0).int(0).int(0).int(0);
            nat!(m, TASK_USE_NEAREST_SCENARIO_TO_COORD_WARP, &args);
        }
        // As the scripts call them: no end, from the player.
        ent::task::COWER => {
            nat!(m, TASK_COWER, &Args::new().guid(g).int(-1).guid(from).int(0));
        }
        ent::task::HANDS_UP => {
            nat!(m, TASK_HANDS_UP, &Args::new().guid(g).int(-1).guid(from).int(-1).bool(false));
        }
        ent::task::COVER => world::duck(m, g, acts::DUCK_MS),
        _ => {}
    }
}

/// Puts the host's doors, tyres, windows and lights on a vehicle copy,
/// only what changed since last put.
fn apply_look(m: &Mod, id: u16, c: &mut Mirror, g: Guid, counts: &mut Counts, firsts: &mut Firsts, setters: &mut acts::Setters) {
    let want = Look {
        doors: c.ent.doors,
        tyres: c.ent.tyres,
        windows: c.ent.windows,
        lights: c.ent.flags & acts::LIGHT_FLAGS,
    };
    let ch = acts::changes(c.look, want);
    c.look = Some(want);
    if !ch.any() {
        return;
    }
    counts.car_changes += 1;
    dlog!(Debug, "crowd", "vehicle copy {id}: doors {:06b} tyres {:08b} windows {:08b} lights {:#x}", want.doors, want.tyres, want.windows, want.lights);
    for door in 0..world::DOORS {
        if ch.doors & 1 << door != 0 {
            let open = want.doors & 1 << door != 0;
            world::set_door(m, g, door, open);
            firsts.log(SET_DOOR, "SET_VEHICLE_DOOR_OPEN / _SHUT on a copy", || format!("door {door} of {id} {}", if open { "opened" } else { "shut" }));
        }
    }
    for w in 0..8u8 {
        if ch.burst & 1 << w != 0 && !setters.tyre.off {
            let r = setters.tyre.run(|| call(m, acts::SET_VEHICLE_TYRE_BURST, "SET_VEHICLE_TYRE_BURST (guessed)", &Args::new().guid(g).int(w.into()).bool(false).float(1000.0)));
            firsts.log(SET_TYRE, "SET_VEHICLE_TYRE_BURST (guessed 7ebef0d1e7e88c8d)", || format!("tyre {w} of {id}: {}", if r { "called" } else { "not called" }));
        }
        if ch.smash & 1 << w != 0 {
            let r = nat!(m, REMOVE_VEHICLE_WINDOW, &Args::new().guid(g).int(w.into()));
            firsts.log(SET_WINDOW, "REMOVE_VEHICLE_WINDOW", || format!("window {w} of {id}: {}", if r.is_some() { "called" } else { "not called" }));
        }
    }
    let on = |flag: u16| want.lights & flag != 0;
    if ch.lights & ent::LIGHTS != 0 {
        // 2 always on, 0 as the game likes (as in GTA V).
        nat!(m, SET_VEHICLE_LIGHTS, &Args::new().guid(g).int(if on(ent::LIGHTS) { 2 } else { 0 }));
        firsts.log(SET_LIGHTS, "SET_VEHICLE_LIGHTS", || format!("on {id}: {}", on(ent::LIGHTS)));
    }
    if ch.lights & ent::HIGH_BEAMS != 0 && !setters.fullbeam.off {
        let r = setters.fullbeam.run(|| call(m, acts::SET_VEHICLE_FULLBEAM, "SET_VEHICLE_FULLBEAM (guessed)", &Args::new().guid(g).bool(on(ent::HIGH_BEAMS))));
        firsts.log(SET_FULLBEAM, "SET_VEHICLE_FULLBEAM (guessed 9408ec238c9c66b2)", || format!("on {id}: {} ({})", on(ent::HIGH_BEAMS), if r { "called" } else { "not called" }));
    }
    for (flag, which) in [(ent::INDICATOR_LEFT, 1), (ent::INDICATOR_RIGHT, 0)] {
        if ch.lights & flag != 0 && !setters.indicators.off {
            let r = setters.indicators.run(|| call(m, acts::SET_VEHICLE_INDICATOR_LIGHTS, "SET_VEHICLE_INDICATOR_LIGHTS (guessed)", &Args::new().guid(g).int(which).bool(on(flag))));
            firsts.log(SET_INDICATORS, "SET_VEHICLE_INDICATOR_LIGHTS (guessed 1561a233a564614a)", || format!("on {id}: {which} {} ({})", on(flag), if r { "called" } else { "not called" }));
        }
    }
    if ch.lights & ent::HORN != 0 {
        firsts.log(HORN_SEEN, "a copy's horn", || "the host's car sounds its horn: no horn native found in this build, not played".into());
    }
}

/// Body, switches, detail and place for a vehicle copy.
#[allow(clippy::too_many_arguments)]
fn update_vehicle(
    m: &Mod,
    f: &Frame,
    id: u16,
    c: &mut Mirror,
    g: Guid,
    ctx: &Ctx,
    counts: &mut Counts,
    firsts: &mut Firsts,
    setters: &mut acts::Setters,
) {
    let now = ctx.now;
    let host_body = (c.ent.health as f32 / 1000.0).clamp(0.0, 1.0);
    if let Some(here) = world::body(m, g) {
        if let Some(source) = damage_source(m, g, ctx) {
            let amount = body_amount(host_body, here);
            let asked = amount.is_some() && world::coords(m, g).is_some_and(|p| crate::asked::near(arr(p)));
            match report(amount, asked) {
                Report::Nothing => {}
                Report::Send(amount) => {
                    counts.impacts_sent += u64::from(send_impact(m, f, c, source, amount));
                    c.hit_at = Some(now);
                    dlog!(
                        Debug,
                        "crowd",
                        "hit vehicle copy {id}: body {here:.2} against the host's {host_body:.2}"
                    );
                }
                Report::Asked => {
                    c.hit_at = Some(now);
                    note_asked(counts, id, "a vehicle");
                }
            }
            world::clear_damage(m, g);
        }
        if (here - host_body).abs() > 0.02 {
            world::set_body(m, g, host_body);
        }
    }

    let flags = c.ent.flags & (ent::ENGINE | ent::SIREN | ent::LOCKED);
    let changed = c
        .applied
        .map_or(ent::ENGINE | ent::SIREN | ent::LOCKED, |a| a ^ flags);
    if changed & ent::ENGINE != 0 {
        world::set_engine(m, g, flags & ent::ENGINE != 0);
    }
    if changed & ent::SIREN != 0 {
        world::set_siren(m, g, flags & ent::SIREN != 0);
    }
    if changed & ent::LOCKED != 0 {
        nat!(
            m,
            SET_VEHICLE_DOORS_LOCKED,
            &Args::new()
                .guid(g)
                .int(if flags & ent::LOCKED != 0 { 2 } else { 1 })
        );
    }
    c.applied = Some(flags);
    if ctx.parts.cars {
        apply_look(m, id, c, g, counts, firsts, setters);
    }

    if c.ent.has(ent::DEAD) {
        return;
    }
    let age = now.saturating_duration_since(c.heard);
    if age > FRESH {
        return;
    }
    let Some(car_at) = world::coords(m, g) else {
        return;
    };
    let at = lead(c.ent.pos, c.ent.vel, age.as_secs_f32() + ctx.lead);
    let vel = v3(c.ent.vel);
    let gap = world::flat_distance(car_at, at);
    if gap > partner::car_snap_m(vel.x.hypot(vel.y)) || (car_at.z - at.z).abs() > SNAP_Z_M {
        counts.snaps_cars += 1;
        note_snap(counts, c, id, car_at, at);
        if counts.snaps_cars <= SNAPS_LOGGED {
            note_stuck(m, id, g, ctx.me);
        }
        world::place(m, g, at, c.ent.rot[2]);
        world::set_rotation(m, g, v3(c.ent.rot));
        world::drive_at(m, g, vel, vel.x.hypot(vel.y));
        return;
    }
    let speed = (vel.x * vel.x + vel.y * vel.y).sqrt();
    if speed < 0.2 && gap < 0.3 {
        // Parked where it should be: left to settle.
        return;
    }
    let corrected = Vector3::new(
        vel.x + (at.x - car_at.x) * PULL,
        vel.y + (at.y - car_at.y) * PULL,
        vel.z + (at.z - car_at.z) * PULL,
    );
    world::set_rotation(m, g, v3(c.ent.rot));
    world::drive_at(m, g, corrected, speed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_couple_of_protagonist_copies_are_made() {
        let walker = 0x1234_5678_9abc_def0;
        assert!(protagonist_room(0, world::JASON, false));
        assert!(protagonist_room(1, world::LUCIA, false));
        assert!(!protagonist_room(PROTAGONIST_COPIES, world::JASON, false));
        assert!(protagonist_room(PROTAGONIST_COPIES, world::JASON, true));
        assert!(!protagonist_room(PROTAGONIST_COPIES_MISSION, world::JASON, true));
        assert!(protagonist_room(50, walker, false));
    }

    #[test]
    fn the_street_starts_a_step_at_a_time() {
        let at = |ms: u64| warmup(Duration::from_millis(ms));
        assert_eq!(at(0), 0);
        assert_eq!(at(5_999), 0);
        assert_eq!(at(6_000), WARM_POPULATION);
        assert_eq!(at(8_000), WARM_DENSITY);
        assert_eq!(at(10_500), WARM_HIDE);
        assert_eq!(at(12_000), WARM_DONE);
        assert_eq!(at(60_000), WARM_DONE);
        assert_eq!(WARM_STEPS.len(), WARM_DONE as usize);
    }

    #[test]
    fn copies_unheard_for_two_seconds_are_stale() {
        let now = Instant::now() + Duration::from_secs(10);
        let heard = [
            (3, now - Duration::from_millis(2500)),
            (1, now - Duration::from_millis(100)),
            (2, now - Duration::from_secs(5)),
        ];
        assert_eq!(stale_ids(heard.into_iter(), now), vec![2, 3]);
    }

    #[test]
    fn the_nearest_is_made_first() {
        assert_eq!(
            spawn_order(vec![(4, 30.0), (2, 5.0), (9, 5.0), (1, 100.0)]),
            vec![2, 9, 4, 1]
        );
        assert!(spawn_order(Vec::new()).is_empty());
    }

    #[test]
    fn delayed_health_does_not_turn_a_second_hit_into_two_hits() {
        assert_eq!(local_loss(Some(150), 200, 150, false, false), None);
        assert_eq!(local_loss(Some(150), 200, 125, false, false), Some(25));
        assert_eq!(local_loss(Some(150), 150, 0, true, false), Some(150));
        assert_eq!(local_loss(Some(150), 150, 0, true, true), None);
    }

    #[test]
    fn hits_are_what_was_lost_or_all_of_it() {
        assert_eq!(impact_amount(200, 150, false), Some(50));
        assert_eq!(impact_amount(200, 200, false), None);
        assert_eq!(impact_amount(200, 210, false), None, "healed is no hit");
        assert_eq!(impact_amount(180, 0, true), Some(180));
        assert_eq!(
            impact_amount(0, 0, true),
            Some(1000),
            "health unread: a killing blow"
        );
        assert_eq!(impact_amount(0, 50, false), None);
        assert_eq!(body_amount(1.0, 0.75), Some(250));
        assert_eq!(body_amount(0.5, 0.5), None);
    }

    #[test]
    fn hits_inside_an_asked_blast_are_left_to_the_host() {
        assert_eq!(report(impact_amount(200, 150, false), false), Report::Send(50));
        assert_eq!(report(impact_amount(200, 150, false), true), Report::Asked, "the host's real blast hurts it");
        assert_eq!(report(body_amount(1.0, 0.4), true), Report::Asked);
        assert_eq!(report(impact_amount(200, 0, true), true), Report::Asked, "killed here: still the host's word");
        assert_eq!(report(None, true), Report::Nothing);
        assert_eq!(report(None, false), Report::Nothing);
    }

    #[test]
    fn orders_are_not_repeated_every_frame() {
        let go = |x: f32, speed: f32| Order::Go {
            to: Vector3::new(x, 0.0, 0.0),
            speed,
            heading: None,
        };
        assert!(worth_giving(None, go(0.0, 1.0)));
        assert!(!worth_giving(
            Some((Duration::from_millis(50), go(0.0, 1.0))),
            go(3.0, 1.0)
        ));
        assert!(worth_giving(
            Some((ORDER_EVERY, go(0.0, 1.0))),
            go(3.0, 1.0)
        ));
        assert!(!worth_giving(
            Some((ORDER_EVERY, go(0.0, 1.0))),
            go(0.5, 1.0)
        ));
        assert!(worth_giving(
            Some((ORDER_EVERY, go(0.0, 1.0))),
            go(0.5, 2.0)
        ));
        assert!(worth_giving(
            Some((ORDER_EVERY * 4, go(0.0, 1.0))),
            go(0.0, 1.0)
        ));
        assert!(worth_giving(
            Some((Duration::ZERO, go(0.0, 1.0))),
            Order::Snap {
                at: Vector3::new(0.0, 0.0, 0.0),
                heading: 0.0
            }
        ));
        assert!(!worth_giving(None, Order::Hold));
    }
}
