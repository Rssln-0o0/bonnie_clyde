//! The host's side of the crowd: every round the peds and vehicles near
//! both players are read, numbered, the ones to send chosen (nearest the
//! guest first, busy vehicles before parked ones) and sent; a hit the guest
//! lands on a copy is dealt to the real one.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use coop_net::{Ent, ent, round2};
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Vector3};

use super::acts::{self, Roles};
use super::{Crowd, IN_COMBAT, LOCK_STATUS, MISSION_ENTITY, NEARBY_PEDS, NEARBY_VEHICLES, arr, call, mission_entity, v3};
use crate::debug::dlog;
use crate::feature::Frame;
use crate::world;

/// How often the host reads and sends its street.
const SAMPLE_EVERY: Duration = Duration::from_millis(100);
/// The most entities sent a round (the link takes up to [`MAX_ENTS`]).
const SEND_CAP: usize = 64;
/// How many entities have their slower facts (health, flags, seat, weapon)
/// read each round: new ones first, then the rest in turn.
const DETAILS_PER_SAMPLE: usize = 24;

pub(super) fn threat(task: u8) -> bool {
    matches!(task, ent::task::FLEE | ent::task::COWER | ent::task::COVER | ent::task::HANDS_UP)
}

fn encounter_tasks(wanted: &[u16], close: &[u16], cursor: &mut u16) -> Vec<u16> {
    if close.is_empty() { return acts::take_turns(wanted, TASKS_PER_SAMPLE, cursor); }
    let mut selected = close.to_vec();
    let rest: Vec<_> = wanted.iter().copied().filter(|id| !close.contains(id)).collect();
    selected.extend(acts::take_turns(&rest, TASKS_PER_SAMPLE - selected.len(), cursor));
    selected
}
/// The most entities followed, and the most started on a round (each costs
/// a few natives a round).
const TRACK_CAP: usize = 96;
const NEW_PER_SAMPLE: usize = 32;
/// When full, the furthest followed entity past this (m from both players)
/// is let go each round to make room.
const EVICT_PAST: f32 = 100.0;
/// A still, unchanged entity is sent this often.
const RESEND_STILL: Duration = Duration::from_millis(500);
/// An entity not in any nearby list this long is forgotten and its number
/// freed.
const FORGET_AFTER: Duration = Duration::from_secs(3);
/// A shot leaves on a single frame: the people in a fight are asked
/// whether they shoot every round, this many a round in turn, and one that
/// did is sent as shooting for this long.
const SHOOT_CHECKS: usize = 8;
const SHOT_LATCH: Duration = Duration::from_millis(600);
/// A vehicle's doors are read only while it goes slower than this (m/s; a
/// moving car keeps the doors last read) and within [`DOORS_NEAR`] of a
/// player, its tyres and windows every fourth look turn, in turn (see
/// [`acts::look_read`]).
const DOORS_BELOW: f32 = 2.0;
const DOORS_NEAR: f32 = 40.0;
/// The most vehicle look reads (doors, tyres or windows: up to 6 natives
/// each) and ped task reads (up to 4 natives each) a round, on top of the
/// slower facts; the rest wait their turn ([`acts::take_turns`]).
const LOOKS_PER_SAMPLE: usize = 6;
const TASKS_PER_SAMPLE: usize = 8;

/// The host's numbers for its entities: 1 to [`ent::MAX_ID`] (never 0, and
/// never the two numbers above, which [`Ent::target`] keeps for the
/// players), each one kept while the entity is, and a freed one not given
/// again until all the others have been gone round, so a guest never takes
/// a new entity for an old copy.
#[derive(Default)]
struct IdBook {
    last: u16,
    used: HashSet<u16>,
}

impl IdBook {
    fn take(&mut self) -> Option<u16> {
        for _ in 0..ent::MAX_ID {
            self.last = if self.last >= ent::MAX_ID { 1 } else { self.last + 1 };
            if self.used.insert(self.last) {
                return Some(self.last);
            }
        }
        None
    }

    fn release(&mut self, id: u16) {
        self.used.remove(&id);
    }
}

/// One of the host's entities, for choosing what to send.
#[derive(Clone, Copy, Debug)]
struct Cand {
    urgent: bool,
    /// Flat distance to the guest (m).
    dist: f32,
    vehicle: bool,
    /// A vehicle with someone at the wheel.
    occupied: bool,
    /// A ped in a vehicle: that vehicle's index among the candidates.
    car: Option<usize>,
    /// In the last round's choice: kept unless a newcomer is clearly nearer.
    sent: bool,
}

/// The distance a candidate is ranked by: one already sent counts as 20%
/// and 15 m nearer, so the choice does not flap at the cut.
fn rank_dist(c: &Cand) -> f32 {
    if c.sent {
        (c.dist * 0.8).min(c.dist - 15.0).max(0.0)
    } else {
        c.dist
    }
}

/// Whether a chosen entity goes in this round: always when it moves or
/// changed, else (standing still, as last sent) twice a second, so the
/// guest hears of each well within its stale time.
fn due_to_send(still_and_same: bool, since_sent: Option<Duration>) -> bool {
    !still_and_same || since_sent.is_none_or(|d| d >= RESEND_STILL)
}

/// Faster than anyone runs (m/s).
const NOT_ON_FOOT: f32 = 9.0;

/// Whether a ped without a vehicle to send is carried by one all the same (a
/// train's passenger): sent alone, its copy would run after it in the air.
fn carried(unseated: bool, vel: [f32; 3]) -> bool {
    unseated || vel[0].hypot(vel[1]) > NOT_ON_FOOT
}

/// Prioritize active fights and sirens, then people and moving traffic,
/// then parked vehicles. Rank by distance within
/// each (those sent last time favoured, see [`rank_dist`]). A vehicle goes with everyone in it, or not at all; a ped in a
/// vehicle goes only with it.
fn choose(cands: &[Cand], cap: usize) -> Vec<usize> {
    let riders = |i: usize| -> Vec<usize> {
        (0..cands.len())
            .filter(|&j| j != i && cands[j].dist.is_finite() && !cands[j].vehicle && cands[j].car == Some(i))
            .collect()
    };
    let mut units: Vec<(u8, f32, usize)> = (0..cands.len())
        .filter(|&i| cands[i].dist.is_finite() && (cands[i].vehicle || cands[i].car.is_none()))
        .map(|i| {
            let c = cands[i];
            let seats = if c.vehicle { riders(i) } else { Vec::new() };
            let urgent = c.urgent || seats.iter().any(|&j| cands[j].urgent);
            let parked = c.vehicle && !c.occupied && seats.is_empty();
            (if urgent { 0 } else if parked { 2 } else { 1 }, rank_dist(&c), i)
        })
        .collect();
    units.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut out = Vec::new();
    for (_, _, i) in units {
        let with = if cands[i].vehicle {
            riders(i)
        } else {
            Vec::new()
        };
        if out.len() + 1 + with.len() > cap {
            continue;
        }
        out.push(i);
        out.extend(with);
    }
    out
}

/// The facts about a host entity read less often.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Detail {
    health: i32,
    pub(super) flags: u16,
    car: Option<Guid>,
    seat: i8,
    /// A ped in something whose seat is not known (a train, say).
    unseated: bool,
    weapon: u32,
    /// A vehicle with someone at the wheel.
    driven: bool,
    /// Whom a ped in a fight aims at, as the host's game has it.
    target: Option<Guid>,
    /// An `ent::task` value.
    task: u8,
    /// A vehicle's open doors, burst tyres and smashed windows (bits).
    doors: u8,
    tyres: u8,
    windows: u8,
}

/// One of the host's entities, followed.
pub(super) struct Tracked {
    pub(super) id: u16,
    kind: u8,
    model: u64,
    seen: Instant,
    pos: [f32; 3],
    rot: [f32; 3],
    vel: [f32; 3],
    /// Unread until its first turn; not sent before.
    pub(super) detail: Option<Detail>,
    /// How many look turns (doors, tyres or windows) a vehicle has had.
    look_turns: u32,
    /// When it was last seen shooting.
    shot_at: Option<Instant>,
    /// When it was last sent, and what it was then.
    sent_at: Option<Instant>,
    sent_as: Option<Ent>,
    history: std::collections::VecDeque<(u32, crate::rewind::Pose)>,
}

#[derive(Default)]
pub(super) struct Host {
    pub(super) force: bool,
    full_at: Option<Instant>,
    ids: IdBook,
    pub(super) tracked: HashMap<Guid, Tracked>,
    by_id: HashMap<u16, Guid>,
    round: u32,
    last: Option<Instant>,
    listed: Option<Instant>,
    turn: usize,
    recent_victim: Option<(u16, Instant)>,
    pub(super) last_sent: usize,
    /// The ids chosen last round.
    pub(super) chosen: HashSet<u16>,
    /// Which of those in a fight is next asked whether it shoots.
    shoot_turn: usize,
    /// The last numbers given a look read and a task read.
    look_cursor: u16,
    task_cursor: u16,
    /// Who sits where, as the vehicles' seats were last read: the game's
    /// list of people nearby misses most drivers.
    seats: HashMap<Guid, (Guid, i8)>,
}

/// Passenger seats read for who sits in them.
const SEATS_READ: i32 = 4;

impl Host {
    fn handoff(&self, cars: [Option<Guid>; 3]) -> bool {
        cars.into_iter().flatten().any(|car|
            self.tracked.get(&car).is_some_and(|t| self.chosen.contains(&t.id)))
    }

    /// Notes `g` is still about, or starts following it if `new` allows
    /// (it counts down the newcomers a round may take) and there is room.
    fn see(&mut self, m: &Mod, g: Guid, kind: u8, now: Instant, new: &mut usize) {
        if let Some(t) = self.tracked.get_mut(&g) {
            t.seen = now;
            return;
        }
        if *new == 0 || self.tracked.len() >= TRACK_CAP {
            return;
        }
        *new -= 1;
        let Some(model) = world::model_of(m, g).filter(|&mo| mo != 0) else {
            return;
        };
        let Some(id) = self.ids.take() else { return };
        self.by_id.insert(id, g);
        self.tracked.insert(
            g,
            Tracked {
                id,
                kind,
                model,
                seen: now,
                pos: [0.0; 3],
                rot: [0.0; 3],
                vel: [0.0; 3],
                detail: None,
                look_turns: 0,
                shot_at: None,
                sent_at: None,
                sent_as: None,
                history: Default::default(),
            },
        );
    }

    fn forget(&mut self, g: Guid) {
        if let Some(t) = self.tracked.remove(&g) {
            self.ids.release(t.id);
            self.by_id.remove(&t.id);
        }
    }

    pub(super) fn clear(&mut self) {
        // The numbering goes on where it was, so a guest never takes a new
        // entity for an old copy.
        let last = self.ids.last;
        *self = Host {
            round: self.round,
            ids: IdBook {
                last,
                used: HashSet::new(),
            },
            ..Host::default()
        };
    }
}

impl Crowd {
    /// Only attribute a loss to an NPC included in the host's latest selection.
    pub(crate) fn attacker(&self, m: &Mod, victim: Guid) -> Option<u16> {
        self.host.tracked.iter().filter_map(|(&g, t)| {
            (t.kind == ent::PED && self.host.chosen.contains(&t.id)
                && world::exists(m, g) && world::damaged_by(m, victim, g)
                && world::model_of(m, g) == Some(t.model)).then_some(t.id)
        }).min()
    }

    pub(super) fn host_step(&mut self, m: &Mod, f: &Frame) {
        let parts = self.effective_parts();
        let now = Instant::now();
        use crate::budget::Job;
        let Some(me) = f.me else { return };
        let interval = f.budget.interval(Job::Crowd, SAMPLE_EVERY);
        let discover = self.host.listed.is_none_or(|t| now.saturating_duration_since(t) >= interval)
            && f.budget.claim(Job::Crowd);
        let sample = self.host.last.is_none_or(|t| now.saturating_duration_since(t) >= f.budget.broadcast(Job::Crowd, SAMPLE_EVERY));
        if !discover && !sample { return; }
        let my_car = world::vehicle_of(m, me);
        // The story's own copy of the guest's character, while the guest
        // steers it (see `companion.rs`): the guest is that ped.
        let protected = [Some(me), f.stand_in, f.their_car, my_car, f.companion, f.parked_car];
        let skip = |g: &Guid| protected.contains(&Some(*g));

        // Who is about: at most a few newcomers a round, and room made by
        // letting the furthest go when full.
        let anchors: [Option<Vector3>; 2] = if sample || self.host.tracked.len() >= TRACK_CAP {
            [Some(me), f.stand_in].map(|g| g.and_then(|g| world::coords(m, g)))
        } else { [None, None] };
        let far = |p: [f32; 3]| {
            anchors.iter().flatten()
                .map(|a| world::flat_distance(v3(p), *a))
                .fold(f32::INFINITY, f32::min)
        };
        if discover && self.host.tracked.len() >= TRACK_CAP
            && let Some((g, d)) = self
                .host
                .tracked
                .iter()
                .map(|(g, t)| (*g, far(t.pos)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
            && d > EVICT_PAST
        {
            self.host.forget(g);
        }
        if discover {
            self.host.listed = Some(now);
            let mut new = NEW_PER_SAMPLE;
            for around in [Some(me), f.stand_in].into_iter().flatten() {
                for (vehicles, kind) in [(false, ent::PED), (true, ent::VEHICLE)] {
                    let (bit, name) = if vehicles {
                        (NEARBY_VEHICLES, "GET_PED_NEARBY_VEHICLES")
                    } else {
                        (NEARBY_PEDS, "GET_PED_NEARBY_PEDS")
                    };
                    match self.lister.list(m, around, vehicles) {
                        Ok(list) => {
                            self.firsts
                                .log(bit, name, || format!("{} listed", list.len()));
                            for g in list.into_iter().filter(|g| !skip(g)) {
                                self.host.see(m, g, kind, now, &mut new);
                            }
                        }
                        Err(e) => self.firsts.log(bit, name, || format!("nothing read: {e}")),
                    }
                }
            }
        }
        // A deferred search must not postpone movement for known entities.
        if !sample { return; }
        self.host.last = Some(now);

        // Where each is, and the forgotten.
        // Remove an old traffic identity as soon as a car becomes player-owned.
        // Reuse the current roster round, not a second spawn or a new wire type.
        let handoff = self.host.handoff([my_car, f.their_car, f.parked_car]);
        let mut gone = Vec::new();
        for (&g, t) in &mut self.host.tracked {
            if now.saturating_duration_since(t.seen) > FORGET_AFTER || skip(&g) {
                gone.push(g);
                continue;
            }
            let Some(at) = world::coords(m, g) else {
                gone.push(g);
                continue;
            };
            t.pos = round2(arr(at));
            t.vel = round2(world::velocity(m, g).map_or([0.0; 3], arr));
            t.rot = if t.kind == ent::VEHICLE {
                round2(world::rotation(m, g).map_or([0.0; 3], arr))
            } else {
                round2([0.0, 0.0, world::heading(m, g).unwrap_or(0.0)])
            };
        }
        for g in gone {
            self.host.forget(g);
        }

        // Who in a fight shoots now: a few a round, in turn.
        if parts.aim {
            let mut fighters: Vec<(u16, Guid)> = self
                .host
                .tracked
                .iter()
                .filter(|(_, t)| t.kind == ent::PED && t.detail.is_some_and(|d| d.flags & ent::COMBAT != 0 && d.flags & ent::DEAD == 0))
                .map(|(g, t)| (t.id, *g))
                .collect();
            fighters.sort_unstable_by_key(|f| f.0);
            if !fighters.is_empty() {
                let start = self.host.shoot_turn % fighters.len();
                let take = fighters.len().min(SHOOT_CHECKS);
                self.host.shoot_turn = start + take;
                for i in 0..take {
                    let g = fighters[(start + i) % fighters.len()].1;
                    if world::shooting(m, g)
                        && let Some(t) = self.host.tracked.get_mut(&g)
                    {
                        t.shot_at = Some(now);
                    }
                }
            }
        }

        // The slower facts, the unread first, then in turn.
        let mut keys: Vec<Guid> = self.host.tracked.keys().copied().collect();
        keys.sort_unstable_by_key(|g| self.host.tracked[g].id);
        // Share the existing read budget. Reserve at most two slots for
        // nearby actors, including a recently hit actor regardless of sorting.
        let mut close = Vec::new();
        if f.effects && self.roam == Some(true) {
            for &g in &keys {
                let t = &self.host.tracked[&g];
                if t.kind != ent::PED || t.detail.is_some_and(|d| d.car.is_some() || d.flags & ent::DEAD != 0) { continue; }
                let distance = anchors.iter().flatten().map(|a| a.distance(v3(t.pos))).fold(f32::INFINITY, f32::min);
                let hit = self.host.recent_victim.is_some_and(|(id, at)| id == t.id && now.saturating_duration_since(at) < Duration::from_secs(2));
                if distance <= 12. || hit { close.push((!hit, distance, g, t.id)); }
            }
            close.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            close.truncate(2);
        }
        let mut due: Vec<Guid> = keys
            .iter()
            .copied()
            .filter(|g| self.host.tracked[g].detail.is_none() && !close.iter().any(|p| p.2 == *g))
            .take(DETAILS_PER_SAMPLE - close.len())
            .collect();
        due.extend(close.iter().map(|p| p.2));
        if !keys.is_empty() {
            let start = self.host.turn % keys.len();
            let room = DETAILS_PER_SAMPLE.saturating_sub(due.len());
            let rest: Vec<Guid> = keys
                .iter()
                .cycle()
                .skip(start)
                .take(keys.len())
                .copied()
                .filter(|g| !due.contains(g))
                .take(room)
                .collect();
            self.host.turn = start + rest.len();
            due.extend(rest);
        }
        // The costlier reads, capped a round and taken in turn: a vehicle's
        // look turn when it has something to read, a ped's task when it may
        // have one (alive and on foot when last read).
        let mut look_wanted = Vec::new();
        let mut task_wanted = Vec::new();
        for g in &due {
            let Some(t) = self.host.tracked.get(g) else { continue };
            if t.kind == ent::VEHICLE {
                let slow = t.vel[0].hypot(t.vel[1]) < DOORS_BELOW;
                let read = acts::look_read(t.look_turns, far(t.pos) < DOORS_NEAR, slow);
                if parts.cars && read != acts::LookRead::Nothing {
                    look_wanted.push(t.id);
                }
            } else if parts.tasks && t.detail.is_none_or(|d| d.flags & ent::DEAD == 0 && d.car.is_none()) {
                task_wanted.push(t.id);
            }
        }
        let looks = acts::take_turns(&look_wanted, LOOKS_PER_SAMPLE, &mut self.host.look_cursor);
        let priority: Vec<_> = close.iter().map(|p| p.3).filter(|id| task_wanted.contains(id)).collect();
        let tasks = encounter_tasks(&task_wanted, &priority, &mut self.host.task_cursor);
        self.counts.looks_waited += (look_wanted.len() - looks.len()) as u64;
        self.counts.tasks_waited += (task_wanted.len() - tasks.len()) as u64;
        let mut new = NEW_PER_SAMPLE;
        for g in due {
            let Some((kind, prev, id, read)) = self.host.tracked.get(&g).map(|t| {
                let slow = t.vel[0].hypot(t.vel[1]) < DOORS_BELOW;
                (t.kind, t.detail, t.id, acts::look_read(t.look_turns, far(t.pos) < DOORS_NEAR, slow))
            }) else {
                continue;
            };
            // A look turn passes when it reads nothing, or when it is taken.
            let look = match read {
                acts::LookRead::Nothing => Some(read),
                _ if looks.contains(&id) => Some(read),
                _ => None,
            };
            let mut d = if kind == ent::VEHICLE {
                self.vehicle_detail(m, g, prev, look)
            } else {
                self.ped_detail(m, g, me, f.stand_in, prev, tasks.contains(&id))
            };
            if kind == ent::VEHICLE {
                self.host.seats.retain(|_, (car, _)| *car != g);
                let last = if d.driven { world::passenger_seats(m, g).min(SEATS_READ) } else { -1 };
                for seat in -1..last {
                    if let Some(p) = world::ped_in_seat(m, g, seat).filter(|p| !skip(p)) {
                        self.host.seats.insert(p, (g, seat as i8));
                        self.host.see(m, p, ent::PED, now, &mut new);
                    }
                }
            } else if d.car.is_none()
                && let Some(&(car, seat)) = self.host.seats.get(&g)
                && world::ped_in_seat(m, car, i32::from(seat)) == Some(g)
            {
                (d.car, d.seat, d.unseated) = (Some(car), seat, false);
            }
            if let Some(car) = d.car.filter(|c| !skip(c)) {
                // A vehicle the lists missed: followed too, to seat its
                // people in.
                self.host.see(m, car, ent::VEHICLE, now, &mut new);
            }
            if let Some(t) = self.host.tracked.get_mut(&g) {
                if kind == ent::PED {
                    self.counts.ped_deaths += u64::from(d.flags & ent::DEAD != 0 && prev.is_some_and(|p| p.flags & ent::DEAD == 0));
                    self.counts.reactions += u64::from(threat(d.task) && prev.is_none_or(|p| p.task != d.task));
                }
                t.detail = Some(d);
                if look.is_some() {
                    t.look_turns = t.look_turns.wrapping_add(1);
                }
            }
        }

        // Choose and send.
        let guest_at = f
            .them
            .map(|s| v3(s.pos))
            .or_else(|| f.me_state.map(|s| v3(s.pos)));
        let Some(guest_at) = guest_at else { return };
        let mut order: Vec<Guid> = Vec::new();
        let mut index: HashMap<Guid, usize> = HashMap::new();
        for (&g, t) in &self.host.tracked {
            if t.detail.is_some() {
                index.insert(g, order.len());
                order.push(g);
            }
        }
        let mut cands = Vec::with_capacity(order.len());
        let mut keep = vec![true; order.len()];
        for (i, g) in order.iter().enumerate() {
            let t = &self.host.tracked[g];
            let d = t.detail.unwrap_or_default();
            let car = match d.car {
                Some(c) if t.kind == ent::PED => match index.get(&c) {
                    Some(&ci) => Some(ci),
                    // In a car not sent (theirs, the host's, or unread yet).
                    None => {
                        keep[i] = false;
                        None
                    }
                },
                _ => None,
            };
            if t.kind == ent::PED && d.car.is_none() && carried(d.unseated, t.vel) {
                keep[i] = false;
            }
            let sent = self.host.chosen.contains(&t.id);
            cands.push(Cand {
                urgent: d.flags & ent::DEAD == 0
                    && (d.flags & (ent::COMBAT | ent::SHOOTING | ent::SIREN | ent::POLICE) != 0
                        || t.shot_at.is_some_and(|at| now.saturating_duration_since(at) < SHOT_LATCH)),
                // One not sent takes no one's place.
                dist: if keep[i] { world::flat_distance(v3(t.pos), guest_at) } else { f32::INFINITY },
                vehicle: t.kind == ent::VEHICLE,
                occupied: d.driven,
                car,
                sent,
            });
        }
        let ids: HashMap<Guid, u16> = self.host.tracked.iter().map(|(g, t)| (*g, t.id)).collect();
        // Where a target is, by what it is on the wire.
        let places: HashMap<u16, [f32; 3]> = self.host.tracked.values().map(|t| (t.id, t.pos)).collect();
        let roles = Roles {
            me: Some(me),
            my_car,
            stand_in: f.stand_in,
            their_car: f.their_car,
            companion: f.companion,
        };
        let host_at = world::coords(m, me).map(arr);
        let guest_ped_at = f.stand_in.and_then(|g| world::coords(m, g)).map(arr).or_else(|| f.them.map(|s| s.pos));
        let full = self.roam == Some(true) && self.host.full_at.is_none_or(|t| {
            t.elapsed() >= Duration::from_millis(if self.host.force { 500 } else { 1500 })
        });
        let busy = f.me_state.is_some_and(|s| s.wanted > 0 || s.has(coop_net::flags::SHOOTING));
        let cap = if self.roam == Some(true) && f.session.stats().rtt_avg_ms.is_some_and(|ms| ms > 180.0) {
            if busy { 48 } else { 32 }
        } else { SEND_CAP };
        let chosen: Vec<usize> = choose(&cands, cap)
            .into_iter()
            .filter(|&i| keep[i])
            .collect();
        self.host.chosen = chosen
            .iter()
            .map(|&i| self.host.tracked[&order[i]].id)
            .collect();
        let round = self.host.round.wrapping_add(1);
        let mut ents = Vec::with_capacity(chosen.len());
        for i in chosen {
            let Some(t) = self.host.tracked.get_mut(&order[i]) else {
                continue;
            };
            let Some(d) = t.detail else { continue };
            let car = d
                .car
                .filter(|_| t.kind == ent::PED)
                .and_then(|c| ids.get(&c).copied());
            let mut flags = d.flags;
            if t.shot_at.is_some_and(|at| now.saturating_duration_since(at) < SHOT_LATCH) && flags & ent::DEAD == 0 {
                flags |= ent::SHOOTING | ent::COMBAT;
            }
            let fighting = flags & (ent::COMBAT | ent::SHOOTING) != 0;
            let tg = d.target.filter(|_| fighting && parts.aim);
            let target = tg.map_or(0, |tg| acts::map_target(tg, t.id, &roles, |x| ids.get(&x).copied()));
            let aim = match target {
                ent::TARGET_HOST => host_at,
                ent::TARGET_GUEST => guest_ped_at,
                0 => tg.and_then(|g| world::coords(m, g)).map(arr),
                id => places.get(&id).copied(),
            }
            .map(round2);
            let e = Ent {
                id: t.id,
                kind: t.kind,
                model: t.model,
                pos: t.pos,
                rot: t.rot,
                vel: t.vel,
                health: d.health,
                flags,
                car,
                seat: if car.is_some() { d.seat } else { 0 },
                weapon: d.weapon,
                aim,
                target,
                doors: d.doors,
                tyres: d.tyres,
                windows: d.windows,
                task: d.task,
            };
            if !e.is_sane() {
                continue;
            }
            // A stopped car can change passengers. A stationary officer can
            // change weapons or aim. Compare the complete wire snapshot.
            let still = t.vel[0].hypot(t.vel[1]) < 0.2 && t.vel[2].abs() < 0.2;
            if cands[i].sent && !full && !due_to_send(
                still && !fighting && t.sent_as.as_ref() == Some(&e),
                t.sent_at.map(|at| now.saturating_duration_since(at)),
            ) {
                continue;
            }
            let pose = crate::rewind::Pose::entity(&e, now);
            if !cands[i].sent || t.history.back().is_some_and(|(_, last)| !last.contiguous(pose))
                || t.sent_as.as_ref().is_some_and(|old| old.car != e.car || old.seat != e.seat
                    || (old.flags ^ e.flags) & ent::DEAD != 0)
            {
                t.history.clear();
            }
            if t.history.len() == 12 { t.history.pop_front(); }
            t.history.push_back((round, pose));
            t.sent_at = Some(now);
            t.sent_as = Some(e.clone());
            if e.target != 0 {
                self.counts.targets += 1;
            }
            if e.task != ent::task::NONE {
                self.counts.tasks_sent += 1;
            }
            if e.doors | e.tyres | e.windows != 0 {
                self.counts.cars_marked += 1;
            }
            ents.push(e);
        }
        let choosing = self.host.chosen.len();
        self.host.round = round;
        if full {
            self.host.force = false;
            self.host.full_at = Some(now);
        }
        if full || (handoff && self.roam == Some(true)) {
            if !f.session.send_roster(self.host.round, self.host.chosen.iter().copied().collect()) {
                self.host.force = true;
            }
        }
        if ents.is_empty() {
            if choosing == 0 && self.host.last_sent != 0 {
                dlog!(
                    Info,
                    "crowd",
                    "nothing of the host's to send now ({} followed)",
                    self.host.tracked.len()
                );
                self.host.last_sent = 0;
            }
            return;
        }
        f.session.send_ents(self.host.round, &ents);
        if self.host.last_sent == 0 {
            dlog!(
                Info,
                "crowd",
                "sending the host's entities: {choosing} chosen ({} followed)",
                self.host.tracked.len()
            );
        }
        
        self.host.last_sent = choosing;
        self.counts.rounds += 1;
        self.counts.sent += ents.len() as u64;
    }

    /// `read_task`: whether its task may be read this round (else the last
    /// read is kept).
    fn ped_detail(&mut self, m: &Mod, g: Guid, me: Guid, guest: Option<Guid>, prev: Option<Detail>, read_task: bool) -> Detail {
        let dead = world::is_dead(m, g);
        let mut flags = 0;
        if dead {
            flags |= ent::DEAD;
        }
        let mission = mission_entity(m, g);
        self.firsts
            .log(MISSION_ENTITY, "IS_ENTITY_A_MISSION_ENTITY", || {
                format!("{mission:?}")
            });
        if mission == Some(true) {
            flags |= ent::MISSION;
        }
        let mut weapon = 0;
        let mut opponent = None;
        if !dead {
            if nat!(m, IS_PED_RAGDOLL, &Args::new().guid(g)).is_some_and(|r| r.bool()) {
                flags |= ent::RAGDOLL;
            }
            // A partner can draw aggro while the host stays out of sight.
            let combat = nat!(m, IS_PED_IN_COMBAT, &Args::new().guid(g).guid(me)).map(|r| r.bool());
            self.firsts
                .log(IN_COMBAT, "IS_PED_IN_COMBAT", || format!("{combat:?}"));
            if combat == Some(true) {
                opponent = Some(me);
            } else if let Some(other) = guest.filter(|p| *p != g && *p != me)
                && nat!(m, IS_PED_IN_COMBAT, &Args::new().guid(g).guid(other)).is_some_and(|r| r.bool())
            {
                opponent = Some(other);
            }
            if opponent.is_some() {
                flags |= ent::COMBAT;
            }
            if world::shooting(m, g) {
                flags |= ent::SHOOTING | ent::COMBAT;
            }
            weapon = world::weapon(m, g);
            if weapon == world::UNARMED {
                weapon = 0;
            }
        }
        let car = world::vehicle_of(m, g);
        let seat = car.and_then(|c| world::seat_of(m, g, c));
        let fighting = flags & (ent::COMBAT | ent::SHOOTING) != 0;
        let target = if !dead && fighting && self.effective_parts().aim {
            self.target_of(m, g).or(opponent)
        } else {
            None
        };
        let task = if dead || car.is_some() || !self.effective_parts().tasks {
            ent::task::NONE
        } else if read_task {
            self.task_of(m, g, fighting)
        } else {
            prev.map_or(ent::task::NONE, |p| p.task)
        };
        Detail {
            health: world::health(m, g).unwrap_or(0).clamp(0, 100_000),
            flags,
            car: car.filter(|_| seat.is_some()),
            unseated: car.is_some() && seat.is_none(),
            seat: seat.unwrap_or(0),
            weapon,
            target,
            task,
            ..Detail::default()
        }
    }

    /// `GET_CURRENT_TARGET_FOR_PED`: whom `ped` fights. Named in this build,
    /// not yet confirmed live: an answer naming nothing that exists (or the
    /// ped itself) makes no sense.
    fn target_of(&mut self, m: &Mod, ped: Guid) -> Option<Guid> {
        if self.trials.target.off {
            return None;
        }
        let r = nat!(m, GET_CURRENT_TARGET_FOR_PED, &Args::new().guid(ped))?;
        let t = r.guid();
        let sane = !t.is_some() || (t != ped && world::exists(m, t));
        self.trials
            .target
            .answer(sane, false, || format!("{t} for {ped}"))
            .then_some(t)
            .filter(|t| t.is_some())
    }

    /// What `ped` is busy with, the first that holds: in a fight only cover
    /// is asked; else cowering, fleeing, the phone, a scenario (one to four
    /// natives). Hands up and sitting have no reader found in this build.
    fn task_of(&mut self, m: &Mod, ped: Guid, fighting: bool) -> u8 {
        let one = Args::new().guid(ped);
        let with_0 = Args::new().guid(ped).int(0);
        let t = &mut self.trials;
        let yes = |r: Option<bool>| r == Some(true);
        if fighting {
            let cover = yes(acts::ask(m, &mut t.cover, n::IS_PED_GOING_INTO_COVER, &one, true));
            return acts::task_code(false, false, cover, false, false);
        }
        if yes(acts::ask(m, &mut t.cower, n::_IS_PED_COWERING, &one, true)) {
            return acts::task_code(true, false, false, false, false);
        }
        if yes(acts::ask(m, &mut t.flee, n::IS_PED_FLEEING, &one, true)) {
            return acts::task_code(false, true, false, false, false);
        }
        let phone = yes(acts::ask(m, &mut t.phone, n::IS_PED_RUNNING_MOBILE_PHONE_TASK, &with_0, true));
        let scenario = !phone && yes(acts::ask(m, &mut t.scenario, n::IS_PED_USING_ANY_SCENARIO, &with_0, true));
        acts::task_code(false, false, false, phone, scenario)
    }

    /// `look`: what its look turn reads this round, `None` when it waits
    /// (the last reads are kept).
    fn vehicle_detail(&mut self, m: &Mod, g: Guid, prev: Option<Detail>, look: Option<acts::LookRead>) -> Detail {
        let mut flags = 0;
        if world::engine_running(m, g) {
            flags |= ent::ENGINE;
        }
        if world::siren_on(m, g) {
            flags |= ent::SIREN;
        }
        let lock = nat!(m, GET_VEHICLE_DOOR_LOCK_STATUS, &Args::new().guid(g)).map(|r| r.int());
        self.firsts
            .log(LOCK_STATUS, "GET_VEHICLE_DOOR_LOCK_STATUS", || {
                format!("{lock:?}")
            });
        if lock.is_some_and(|l| l >= 2) {
            flags |= ent::LOCKED;
        }
        if mission_entity(m, g) == Some(true) {
            flags |= ent::MISSION;
        }
        if world::health(m, g) == Some(0) {
            flags |= ent::DEAD;
        }
        let body = world::body(m, g).unwrap_or(1.0).clamp(0.0, 1.0);
        // Doors, tyres and windows: kept as last read between reads.
        let prev = prev.unwrap_or_default();
        let (mut doors, mut tyres, mut windows) = (prev.doors, prev.tyres, prev.windows);
        if self.effective_parts().cars {
            match look {
                Some(acts::LookRead::Doors) => doors = self.doors_of(m, g).unwrap_or(doors),
                Some(acts::LookRead::Tyres) => tyres = self.tyres_of(m, g).unwrap_or(tyres),
                Some(acts::LookRead::Windows) => windows = self.windows_of(m, g).unwrap_or(windows),
                Some(acts::LookRead::Nothing) | None => {}
            }
        } else {
            (doors, tyres, windows) = (0, 0, 0);
        }
        Detail {
            health: (body * 1000.0).round() as i32,
            flags,
            driven: world::ped_in_seat(m, g, -1).is_some(),
            doors,
            tyres,
            windows,
            ..Detail::default()
        }
    }

    /// The open doors of `vehicle` (`_GET_VEHICLE_DOOR_ANGLE_RATIO`, 6
    /// calls, untried here: a ratio that can't be one is nonsense); `None`
    /// when an answer made no sense or a call did not run (the last read is
    /// kept), none once it is switched off.
    fn doors_of(&mut self, m: &Mod, vehicle: Guid) -> Option<u8> {
        let tr = &mut self.trials.door;
        if tr.off {
            return Some(0);
        }
        let mut reads = Vec::with_capacity(world::DOORS.into());
        for door in 0..world::DOORS {
            let ratio = world::door_ratio(m, vehicle, door)?;
            let sane = acts::door_ratio_sane(ratio);
            if !tr.answer(sane, false, || format!("door {door} of {vehicle}: {ratio}")) {
                return None;
            }
            reads.push((door, acts::door_open(ratio)));
        }
        Some(acts::bits(reads) & 0x3f)
    }

    /// The burst tyres of `vehicle` (the guessed `IS_VEHICLE_TYRE_BURST`, 4
    /// calls); `None` when an answer made no sense (the last read is kept),
    /// none once it is switched off.
    fn tyres_of(&mut self, m: &Mod, vehicle: Guid) -> Option<u8> {
        let tr = &mut self.trials.tyre;
        if tr.off {
            return Some(0);
        }
        let mut reads = Vec::with_capacity(acts::WHEELS.len());
        for w in acts::WHEELS {
            let args = Args::new().guid(vehicle).int(w.into()).bool(false);
            reads.push((w, acts::ask(m, tr, acts::IS_VEHICLE_TYRE_BURST, &args, true)?));
        }
        Some(acts::bits(reads))
    }

    /// The smashed windows of `vehicle` (`IS_VEHICLE_WINDOW_INTACT`, 6 calls).
    fn windows_of(&mut self, m: &Mod, vehicle: Guid) -> Option<u8> {
        let tr = &mut self.trials.window;
        if tr.off {
            return Some(0);
        }
        let mut reads = Vec::with_capacity(acts::WINDOWS.len());
        for w in acts::WINDOWS {
            let args = Args::new().guid(vehicle).int(w.into());
            let intact = acts::ask(m, tr, n::IS_VEHICLE_WINDOW_INTACT, &args, false)?;
            reads.push((w, !intact));
        }
        Some(acts::bits(reads))
    }

    pub(crate) fn blast_exposure(&self, start: Instant, when: Instant, now: Instant, center: [f32; 3], radius: f32) -> crate::rewind::Exposure {
        let mut actors = crate::rewind::Exposure::default();
        for id in &self.host.chosen {
            if let Some(t) = self.host.by_id.get(id).and_then(|g| self.host.tracked.get(g)) {
                actors.check(&t.history, start, when, now, center, radius);
            }
        }
        actors
    }

    pub(crate) fn historical(&self, id: u16, model: u64, round: u32, when: Instant, now: Instant) -> Option<crate::rewind::Pose> {
        let row = self.host.tracked.get(self.host.by_id.get(&id)?)?;
        if row.model != model || !self.host.chosen.contains(&id) { return None; }
        crate::rewind::pose_at(&row.history, round, when, now)
    }

    /// The guest hurt the copy of `id`: the real one takes it.
    pub(super) fn impact(&mut self, m: &Mod, id: u16, amount: i32, weapon: u32, source: Option<Guid>) {
        let Some(&g) = self.host.by_id.get(&id) else {
            dlog!(Debug, "crowd", "a hit on {id}, which is no longer followed");
            return;
        };
        let Some(kind) = self.host.tracked.get(&g).map(|t| t.kind) else {
            return;
        };
        if !world::exists(m, g) || (self.roam.is_some() && (!self.host.chosen.contains(&id)
            || world::model_of(m, g) != self.host.tracked.get(&g).map(|t| t.model))) {
            return;
        }
        self.counts.impacts_taken += 1;
        if kind == ent::VEHICLE {
            let Some(body) = world::body(m, g) else {
                return;
            };
            let to = (body - amount as f32 / 1000.0).max(0.0);
            dlog!(
                Info,
                "crowd",
                "the guest hit vehicle {id} ({g}): body {body:.2} -> {to:.2}"
            );
            world::set_body(m, g, to);
        } else if !world::is_dead(m, g) {
            self.host.recent_victim = Some((id, Instant::now()));
            self.counts.ped_hits += 1;
            dlog!(
                Info,
                "crowd",
                "the guest hit ped {id} ({g}) for {amount} with {weapon:#x}"
            );
            world::apply_damage_from(m, g, amount, weapon, source.filter(|&p| p != g).unwrap_or(Guid::NONE));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crowd::guest::STALE;

    #[test]
    fn encounter_priority_keeps_other_tasks_rotating_inside_budget() {
        let wanted: Vec<u16> = (1..=20).collect();
        let mut cursor = 0;
        let mut seen = HashSet::new();
        for _ in 0..3 {
            let batch = encounter_tasks(&wanted, &[17, 18], &mut cursor);
            assert_eq!(batch.len(), TASKS_PER_SAMPLE);
            assert!(batch.contains(&17) && batch.contains(&18));
            seen.extend(batch);
        }
        assert_eq!(seen.len(), wanted.len());
    }

    #[test]
    fn ids_are_never_zero_and_not_given_twice() {
        let mut b = IdBook::default();
        let a = b.take().unwrap();
        let c = b.take().unwrap();
        assert_ne!(a, 0);
        assert_ne!(a, c);
        b.release(a);
        // A freed number waits for the whole round before coming back.
        assert_ne!(b.take().unwrap(), a);
    }

    #[test]
    fn ids_wrap_before_the_players_numbers_and_skip_the_used() {
        let mut b = IdBook {
            last: ent::MAX_ID - 1,
            used: HashSet::new(),
        };
        assert_eq!(b.take(), Some(ent::MAX_ID));
        b.used.insert(1);
        assert_eq!(b.take(), Some(2), "65534, 65535 and 0 are never given, 1 is in use");
        // A book left past the top (never, but) still comes back in range.
        let mut b = IdBook {
            last: u16::MAX,
            used: HashSet::new(),
        };
        assert_eq!(b.take(), Some(1));
    }

    #[test]
    fn ids_never_reach_the_players_numbers() {
        let mut b = IdBook::default();
        let mut seen = HashSet::new();
        for _ in 0..u32::from(ent::MAX_ID) + 10 {
            let id = b.take().unwrap();
            assert!((1..=ent::MAX_ID).contains(&id), "{id}");
            assert_ne!(id, ent::TARGET_GUEST);
            assert_ne!(id, ent::TARGET_HOST);
            seen.insert(id);
            b.release(id);
        }
        assert_eq!(seen.len(), usize::from(ent::MAX_ID), "every number in turn");
    }

    #[test]
    fn a_full_book_gives_none() {
        let mut b = IdBook {
            last: 0,
            used: (1..=ent::MAX_ID).collect(),
        };
        assert_eq!(b.take(), None);
    }

    fn ped(dist: f32) -> Cand {
        Cand {
            dist,
            vehicle: false,
            urgent: false,
            occupied: false,
            car: None,
            sent: false,
        }
    }

    fn car(dist: f32, occupied: bool) -> Cand {
        Cand {
            dist,
            vehicle: true,
            urgent: false,
            occupied,
            car: None,
            sent: false,
        }
    }

    #[test]
    fn responders_and_fighters_take_capacity_with_their_vehicle() {
        let responder = Cand { car: Some(1), urgent: true, ..ped(40.0) };
        let group = [ped(2.0), car(40.0, true), responder, car(0.5, false)];
        assert_eq!(choose(&group, 2), vec![1, 2]);
        assert_eq!(choose(&group, 1), vec![0]);
        let siren = Cand { urgent: true, ..car(80.0, true) };
        assert_eq!(choose(&[ped(4.0), siren], 1), vec![1]);
        assert!(choose(&[ped(f32::INFINITY)], 1).is_empty());
    }

    #[test]
    fn a_trains_passengers_are_not_sent_on_foot() {
        assert!(carried(true, [0.0; 3]), "in something, no seat found");
        assert!(carried(false, [12.0, 11.0, 0.0]));
        assert!(!carried(false, [5.0, 5.0, -20.0]), "running, or falling");
    }

    #[test]
    fn busy_before_parked_and_near_before_far() {
        let cands = [car(5.0, false), ped(30.0), car(20.0, true), ped(10.0)];
        assert_eq!(choose(&cands, 10), vec![3, 2, 1, 0]);
        assert_eq!(choose(&cands, 2), vec![3, 2]);
    }

    #[test]
    fn a_vehicle_goes_with_its_people_or_not_at_all() {
        let rider = Cand {
            car: Some(0),
            ..ped(1.0)
        };
        let cands = [car(2.0, false), rider, rider, ped(50.0)];
        // Its riders make it busy, so it comes first, with both of them.
        assert_eq!(choose(&cands, 4), vec![0, 1, 2, 3]);
        // No room for the three of them: the lone ped still fits.
        assert_eq!(choose(&cands, 2), vec![3]);
        // A ped in a vehicle is never sent alone.
        assert!(!choose(&cands, 1).contains(&1));
    }

    #[test]
    fn what_was_sent_stays_unless_a_newcomer_is_clearly_nearer() {
        let sent = |dist: f32| Cand {
            sent: true,
            ..ped(dist)
        };
        // 50 m sent against a newcomer at 45 m: kept.
        assert_eq!(choose(&[sent(50.0), ped(45.0)], 1), vec![0]);
        // Against one at 20 m: given up.
        assert_eq!(choose(&[sent(50.0), ped(20.0)], 1), vec![1]);
        // Near ones: the 15 m margin counts.
        assert_eq!(choose(&[sent(10.0), ped(1.0)], 1), vec![0]);
    }

    #[test]
    fn still_entities_are_sent_twice_a_second() {
        assert!(
            due_to_send(false, Some(Duration::ZERO)),
            "moving or changed: every round"
        );
        assert!(due_to_send(true, None), "never sent: now");
        assert!(!due_to_send(true, Some(Duration::from_millis(300))));
        assert!(due_to_send(true, Some(RESEND_STILL)));
        assert!(
            RESEND_STILL < STALE / 2,
            "well within the guest's stale time"
        );
    }

    #[test]
    fn traffic_handoff_uses_only_a_previously_published_handle() {
        let mut h = Host::default();
        let car = Guid { low: 1, high: 8 };
        let other = Guid { low: 2, high: 8 };
        h.tracked.insert(car, Tracked {
            id: 7, model: 45, kind: 0, seen: Instant::now(), pos: [0.; 3],
            rot: [0.; 3], vel: [0.; 3], detail: None, look_turns: 0, shot_at: None,
            sent_at: None, sent_as: None, history: Default::default(),
        });
        assert!(!h.handoff([Some(car), None, None]));
        h.chosen.insert(7);
        assert!(!h.handoff([Some(other), None, None]));
        assert!(h.handoff([None, Some(car), None]));
        assert!(h.handoff([None, None, Some(car)]));
        h.tracked.remove(&car);
        assert!(!h.handoff([Some(car), None, None]));
    }

    #[test]
    fn the_numbering_survives_a_clear() {
        let mut h = Host::default();
        h.ids.take();
        h.ids.take();
        h.clear();
        assert_eq!(h.ids.take(), Some(3));
    }
}
