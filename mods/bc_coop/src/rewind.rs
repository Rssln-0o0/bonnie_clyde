//! Receiver-owned pose history. Reconstruction never moves a live entity.
//! Snapshot IDs are authoritative for identity. Clock estimates only refine time.
use crate::{roam::HIT_WINDOW, world};
use coop_net::{
    Event, NetStats, PlayerState,
    combat::{Combat, Contact, Point, Trace},
};
use larp_mod_api::{Guid, Mod, Vector3};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq, Clone, Copy)]
enum Zone {
    Head,
    Torso,
    Limb,
    Vehicle,
    Native,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pose {
    at: Instant,
    pos: Point,
    vel: Point,
    yaw: f32,
    head: Option<Point>,
    car: bool,
    seated: bool,
}
fn add(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] + b[i])
}
fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}
fn scale(a: Point, t: f32) -> Point {
    a.map(|v| v * t)
}
fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn len(a: Point) -> f32 {
    dot(a, a).sqrt()
}
fn dist(a: Point, b: Point) -> f32 {
    len(sub(a, b))
}
fn usable_head(root: Point, head: Point) -> bool {
    (0.35..=1.15).contains(&(head[2] - root[2]))
        && (head[0] - root[0]).hypot(head[1] - root[1]) < 0.65
}
impl Pose {
    pub fn entity(e: &coop_net::Ent, at: Instant) -> Self {
        Self {
            at,
            pos: e.pos,
            vel: e.vel,
            yaw: e.rot[2],
            car: e.kind == coop_net::ent::VEHICLE,
            seated: e.car.is_some(),
            head: None,
        }
    }
    // Candidate tag from the local SDK test notes. Some builds return the root
    // for an unknown bone. Never use it without a plausible offset.
    fn player(m: &Mod, ped: Guid, s: &PlayerState, at: Instant) -> Self {
        let head = if m.native_exists(larp_mod_api::natives::GET_PED_BONE_COORDS) {
            larp_mod_api::script::ped::get_ped_bone_coords(m, ped, 21030, Vector3::new(0., 0., 0.))
                .map(|v| [v.x, v.y, v.z])
                .filter(|h| usable_head(s.pos, *h))
        } else {
            None
        };
        Self {
            pos: s.pos,
            vel: s.vel,
            yaw: s.heading,
            head,
            car: false,
            seated: s.vehicle.is_some(),
            at,
        }
    }
    pub fn contiguous(self, next: Self) -> bool {
        self.car == next.car
            && self.seated == next.seated
            && !discontinuity(self.pos, self.at, next.pos, next.at)
    }
    fn projected(mut self, when: Instant) -> Self {
        let dt = when
            .saturating_duration_since(self.at)
            .as_secs_f32()
            .min(0.18);
        let d = scale(
            self.vel,
            dt.min((if self.car || self.seated { 6. } else { 1.2 }) / len(self.vel).max(0.1)),
        );
        self.pos = add(self.pos, d);
        self.head = self.head.map(|h| add(h, d));
        self
    }
    // Overlapping spheres approximate head, chest, pelvis and paired extremities.
    fn volumes(self) -> [(Zone, Point, f32); 9] {
        let (x, y) = world::forward(self.yaw);
        let local = |side: f32, front: f32, z: f32| {
            add(self.pos, [side * y + front * x, -side * x + front * y, z])
        };
        if self.car {
            let mut a = [(Zone::Vehicle, self.pos, 1.35); 9];
            a[1].1 = local(0., 1.45, 0.);
            a[2].1 = local(0., -1.45, 0.);
            return a;
        }
        let drop = if self.seated { 0.25 } else { 0. };
        let leg = if self.seated { 0.4 } else { 0. };
        [
            (
                Zone::Head,
                self.head.unwrap_or(local(0., 0., 0.75 - drop)),
                0.19,
            ),
            (Zone::Torso, local(0., 0., 0.4 - drop), 0.32),
            (Zone::Torso, local(0., 0., 0.04 - drop), 0.29),
            (Zone::Limb, local(-0.35, 0., 0.29 - drop), 0.18),
            (Zone::Limb, local(0.35, 0., 0.29 - drop), 0.18),
            (Zone::Limb, local(-0.15, leg, -0.3), 0.2),
            (Zone::Limb, local(0.15, leg, -0.3), 0.2),
            (Zone::Limb, local(-0.18, leg, -0.63), 0.18),
            (Zone::Limb, local(0.18, leg, -0.63), 0.18),
        ]
    }
    fn intersects(self, trace: Trace, pad: f32) -> Option<Zone> {
        let (origin, axis, reach, width) = match trace {
            Trace::Native => return Some(Zone::Native),
            Trace::Ray { origin, aim, .. } => {
                let d = sub(aim, origin);
                let length = len(d);
                if length < 0.1 {
                    return None;
                }
                (origin, scale(d, 1. / length), 500., 0.)
            }
            Trace::Swing { origin, heading } => {
                let (x, y) = world::forward(heading);
                (add(origin, [0., 0., 0.35]), [x, y, 0.], 2.05, 0.55)
            }
        };
        let mut hit = None;
        let mut nearest = f32::INFINITY;
        for (zone, center, radius) in self.volumes() {
            let rel = sub(center, origin);
            let t = dot(rel, axis);
            if t < 0. || t > reach + radius {
                continue;
            }
            let radial = sub(rel, scale(axis, t.min(reach)));
            let r = radius + width + pad;
            let depth = r * r - dot(radial, radial);
            if depth >= 0. && t - depth.sqrt() < nearest {
                nearest = t - depth.sqrt();
                hit = Some(zone);
            }
        }
        hit
    }
    fn blast(self, center: Point, radius: f32) -> bool {
        self.volumes()
            .iter()
            .any(|(_, p, r)| dist(*p, center) <= radius + r)
    }
}

pub(crate) fn pose_at(
    samples: &VecDeque<(u32, Pose)>,
    seq: u32,
    when: Instant,
    now: Instant,
) -> Option<Pose> {
    let i = samples.iter().position(|(id, _)| *id == seq)?;
    let mut p = samples[i].1;
    // The original reference must belong to this life, even if interpolation
    // advances beyond a later live-session boundary.
    let reference_at = p.at;
    if now.saturating_duration_since(p.at) > HIT_WINDOW {
        return None;
    }
    // Use subsequent local samples only inside the same continuous life.
    for &(_, next) in samples.iter().skip(i + 1) {
        if next.at <= when {
            p = next;
            continue;
        }
        let dt = next.at.duration_since(p.at).as_secs_f32();
        if dt > 0. && dt < 0.2 {
            let t = when.saturating_duration_since(p.at).as_secs_f32() / dt;
            let lerp = |a, b| add(a, scale(sub(b, a), t));
            p.pos = lerp(p.pos, next.pos);
            p.head = p.head.zip(next.head).map(|(a, b)| lerp(a, b));
            p.yaw += ((next.yaw - p.yaw + 180.).rem_euclid(360.) - 180.) * t;
            p.at = reference_at;
            return Some(p);
        }
        break;
    }
    let mut result = p.projected(when);
    result.at = reference_at;
    Some(result)
}

// A native explosion has a single damage scale. Compare the set of known
// actors before asking the engine to run it against today's positions.
#[derive(Default)]
pub(crate) struct Exposure {
    pub inside: u64,
    pub entered: u64,
}
impl Exposure {
    pub fn check(
        &mut self,
        samples: &VecDeque<(u32, Pose)>,
        start: Instant,
        when: Instant,
        now: Instant,
        center: Point,
        radius: f32,
    ) {
        let Some(&(seq, _)) = samples
            .iter()
            .rev()
            .find(|(_, p)| p.at >= start && p.at <= when)
        else {
            return;
        };
        let Some(past) = pose_at(samples, seq, when, now) else {
            return;
        };
        if past.blast(center, radius) {
            self.inside += 1;
        } else if samples.back().is_some_and(|(_, p)| p.blast(center, radius)) {
            self.entered += 1;
        }
    }
    fn visual_only(&self, host_then: bool, host_now: bool) -> bool {
        !host_then && (host_now || (self.entered > 0 && self.inside == 0))
    }
}

type Identity = (u64, Option<(u64, u32, i8)>);
fn identity(s: &PlayerState) -> Identity {
    (
        s.model,
        s.vehicle.as_ref().map(|v| (v.model, v.instance, v.seat)),
    )
}
fn discontinuity(old: Point, at: Instant, new: Point, now: Instant) -> bool {
    let gap = now.saturating_duration_since(at);
    gap > HIT_WINDOW || dist(old, new) > 8. + 150. * gap.as_secs_f32()
}
type Owner = (Guid, Identity);
#[derive(Default)]
pub(crate) struct Ledger {
    owner: Option<Owner>,
    peer: Option<Identity>,
    started: Option<Instant>,
    local: VecDeque<(u32, Pose)>,
    remote: VecDeque<(u32, Instant, Point)>,
    pub accepted: u64,
    pub stale: u64,
    pub missed: u64,
    pub fallback: u64,
    pub head: u64,
    pub torso: u64,
    pub limb: u64,
    pub swings: u64,
    pub rays: u64,
    pub blasts: u64,
    pub visual_only: u64,
    pub crowd_exposed: u64,
    pub crowd_entered: u64,
    pub quiet_rays: u64,
    pub clock_fallback: u64,
}
fn age(stats: &NetStats, wall: u64, now: u64, queued: Duration) -> Option<(Duration, bool)> {
    if queued > HIT_WINDOW {
        return None;
    }
    if let (Some(offset), Some(rtt), Some(_)) = (
        stats.clock_offset_ms,
        stats.clock_offset_rtt_ms,
        stats.live_rtt(),
    ) && rtt.is_finite()
        && (0.0..=500.).contains(&rtt)
    {
        let elapsed = i128::from(now) + i128::from(offset) - i128::from(wall);
        let tolerance = (rtt * 0.5 + 25.).min(200.) as i128;
        if elapsed < -tolerance || elapsed > HIT_WINDOW.as_millis() as i128 {
            return None;
        }
        return Some((
            Duration::from_millis(elapsed.max(0) as u64).max(queued),
            false,
        ));
    }
    let transit =
        Duration::from_millis((stats.live_rtt().unwrap_or_default() * 0.5).clamp(0., 300.) as u64);
    (queued + transit <= HIT_WINDOW).then_some((queued + transit, true))
}
impl Ledger {
    pub fn clear(&mut self) {
        self.owner = None;
        self.peer = None;
        self.started = None;
        self.local.clear();
        self.remote.clear();
    }
    pub fn sample(&mut self, m: &Mod, ped: Guid, state: &PlayerState, seq: u32) {
        let now = Instant::now();
        let id = (ped, identity(state));
        if self.owner.is_some_and(|last| last != id)
            || self
                .local
                .back()
                .is_some_and(|(_, p)| discontinuity(p.pos, p.at, state.pos, now))
        {
            self.clear();
        }
        self.owner = Some(id);
        self.started.get_or_insert(now);
        if self.local.len() >= 24 {
            self.local.pop_front();
        }
        self.local
            .push_back((seq, Pose::player(m, ped, state, now)));
    }
    pub fn observe(&mut self, p: &coop_net::PartnerView, now: Instant) {
        if let (Some(seq), Some(age), Some(s)) = (p.state_seq, p.state_age, p.state.as_ref())
            && age <= HIT_WINDOW
            && self.remote.back().is_none_or(|v| v.0 != seq)
        {
            let id = identity(s);
            let at = now.checked_sub(age).unwrap_or(now);
            if self.peer.is_some_and(|last| last != id)
                || self
                    .remote
                    .back()
                    .is_some_and(|(_, t, pos)| discontinuity(*pos, *t, s.pos, at))
            {
                self.clear();
            }
            self.peer = Some(id);
            if self.remote.len() >= 24 {
                self.remote.pop_front();
            }
            self.remote.push_back((seq, at, s.pos));
        }
    }
    fn player_pose(&self, seq: u32, when: Instant, now: Instant) -> Option<Pose> {
        pose_at(&self.local, seq, when, now)
    }
    pub fn validate(
        &mut self,
        mut data: Combat,
        received: Instant,
        stats: &NetStats,
        crowd: &crate::crowd::Crowd,
    ) -> Option<Event> {
        let now = Instant::now();
        let Some((elapsed, estimated)) = age(
            stats,
            data.wall,
            coop_net::wall_ms(),
            now.saturating_duration_since(received),
        ) else {
            self.stale += 1;
            return None;
        };
        self.clock_fallback += u64::from(estimated);
        let when = now.checked_sub(elapsed)?;
        let Some((_, _, source)) = self
            .remote
            .iter()
            .filter(|(_, t, _)| now.saturating_duration_since(*t) <= HIT_WINDOW)
            .min_by_key(|(_, t, _)| t.max(&when).duration_since(*t.min(&when)))
        else {
            self.stale += 1;
            return None;
        };
        let source = *source;
        let reference = data.snapshot;
        let target = match &data.contact {
            Contact::Entity { ent, model, .. } => crowd
                .historical(*ent, *model, reference, when, now)
                .filter(|p| self.started.is_some_and(|start| p.at >= start)),
            _ => self.player_pose(reference, when, now),
        };
        let Some(target) = target else {
            self.stale += 1;
            return None;
        };
        match &mut data.contact {
            Contact::Player { trace, .. } | Contact::Entity { trace, .. } => {
                let pad = (0.12 + stats.jitter_ms.unwrap_or(0.) * 0.003).min(0.32);
                let valid = match *trace {
                    Trace::Ray { origin, quiet, .. } => {
                        self.rays += 1;
                        self.quiet_rays += u64::from(quiet);
                        dist(origin, source) <= 15.
                    }
                    Trace::Swing { origin, .. } => {
                        self.swings += 1;
                        dist(origin, source) <= 4.
                    }
                    Trace::Native => dist(source, target.pos) <= 500.,
                };
                let Some(zone) = valid.then(|| target.intersects(*trace, pad)).flatten() else {
                    self.missed += 1;
                    return None;
                };
                match zone {
                    Zone::Head => self.head += 1,
                    Zone::Torso => self.torso += 1,
                    Zone::Limb => self.limb += 1,
                    Zone::Native => self.fallback += 1,
                    Zone::Vehicle => {}
                }
            }
            Contact::Blast { boom, request } => {
                if *request && dist(source, boom.pos) > 140. {
                    self.missed += 1;
                    return None;
                }
                let radius = crate::objects::asked_boom_reach(boom.kind);
                let exposed = target.blast(boom.pos, radius);
                self.blasts += u64::from(exposed);
                if !*request {
                    // Host-to-guest playback is always cosmetic.
                    boom.scale = 0.;
                } else {
                    let mut actors = Exposure::default();
                    if let Some(start) = self.started {
                        actors = crowd.blast_exposure(start, when, now, boom.pos, radius);
                    }
                    self.crowd_exposed += actors.inside;
                    self.crowd_entered += actors.entered;
                    let host_now = self
                        .local
                        .back()
                        .is_some_and(|(_, p)| p.blast(boom.pos, radius));
                    if actors.visual_only(exposed, host_now) {
                        boom.scale = 0.;
                        self.visual_only += 1;
                    }
                }
            }
            Contact::Npc { .. } => {} // victim also checks the recent live snapshot and HP ledger
        }
        self.accepted += 1;
        Some(data.event())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pose(y: f32, at: Instant) -> Pose {
        Pose {
            pos: [0., y, 0.],
            at,
            yaw: 0.,
            head: None,
            car: false,
            seated: false,
            vel: [0.; 3],
        }
    }
    fn ray(z: f32) -> Trace {
        Trace::Ray {
            origin: [0., 0., z],
            aim: [0., 60., z],
            quiet: true,
        }
    }
    fn stats() -> NetStats {
        NetStats {
            clock_offset_ms: Some(1000),
            clock_offset_rtt_ms: Some(120.),
            rtt_avg_ms: Some(230.),
            last_pong: Some(Instant::now()),
            ..Default::default()
        }
    }
    #[test]
    fn rejects_invalid_head_and_distinguishes_hit_regions() {
        assert!(!usable_head([0.; 3], [0.; 3]));
        assert!(!usable_head([0.; 3], [0., 0., f32::NAN]));
        assert!(usable_head([0.; 3], [0., 0., 0.75]));
        let target = pose(10., Instant::now());
        assert_eq!(target.intersects(ray(0.8), 0.), Some(Zone::Head));
        assert_eq!(target.intersects(ray(0.3), 0.), Some(Zone::Torso));
        assert_eq!(target.intersects(ray(-0.3), 0.), Some(Zone::Limb));
        assert_eq!(target.intersects(ray(3.), 0.), None);
        assert_eq!(pose(-10., Instant::now()).intersects(ray(0.3), 0.), None);
    }
    #[test]
    fn moving_entity_uses_only_the_referenced_track() {
        let now = Instant::now();
        let at = now - Duration::from_millis(120);
        let a = pose(8., at);
        let b = pose(9., now);
        assert!(a.contiguous(b));
        assert!(!a.contiguous(pose(100., now)));
        assert!(!a.contiguous(Pose { seated: true, ..b }));
        let samples = VecDeque::from([(11, a), (12, b)]);
        let mid = pose_at(&samples, 11, now - Duration::from_millis(60), now).unwrap();
        assert!((mid.pos[1] - 8.5).abs() < 0.001);
        assert_eq!(pose_at(&samples, 11, now, now).unwrap().at, at);
        assert!(pose_at(&samples, 10, now, now).is_none());
    }
    #[test]
    fn sweep_checks_reach_and_facing() {
        let swing = Trace::Swing {
            origin: [0.; 3],
            heading: 0.,
        };
        let at = Instant::now();
        assert!(pose(1.5, at).intersects(swing, 0.).is_some());
        assert!(pose(-1.5, at).intersects(swing, 0.).is_none());
        assert!(pose(5., at).intersects(swing, 0.).is_none());
    }
    #[test]
    fn replay_clock_uses_peer_minus_local_and_bounds_uncertainty() {
        let s = stats();
        assert_eq!(
            age(&s, 10885, 10000, Duration::ZERO),
            Some((Duration::from_millis(115), false))
        );
        assert_eq!(age(&s, 10000, 10000, Duration::ZERO), None);
        assert_eq!(age(&s, u64::MAX, 10000, Duration::ZERO), None);
        assert_eq!(age(&s, 10885, 10000, Duration::from_secs(1)), None);
        assert_eq!(
            age(&NetStats::default(), 10, 10000, Duration::ZERO),
            Some((Duration::ZERO, true))
        );
    }
    #[test]
    fn rewind_interpolates_and_forgets_previous_life() {
        let mut book = Ledger::default();
        let now = Instant::now();
        book.local
            .push_back((u32::MAX, pose(10., now - Duration::from_millis(100))));
        book.local.push_back((0, pose(12., now)));
        let hit = book
            .player_pose(u32::MAX, now - Duration::from_millis(50), now)
            .unwrap();
        assert!((hit.pos[1] - 11.).abs() < 0.001);
        assert!(book.player_pose(2, now, now).is_none());
        assert!(
            book.player_pose(0, now, now + Duration::from_secs(1))
                .is_none()
        );
        book.clear();
        assert!(book.player_pose(0, now, now).is_none());
    }
    #[test]
    fn blast_rewinds_tracked_actors_without_fabricating_damage() {
        let now = Instant::now();
        let start = now - Duration::from_millis(150);
        let when = start + Duration::from_millis(5);
        let crossing = VecDeque::from([(4, pose(12., start)), (5, pose(9., now))]);
        let mut actors = Exposure::default();
        actors.check(&crossing, start, when, now, [0.; 3], 10.);
        assert_eq!((actors.inside, actors.entered), (0, 1));
        assert!(actors.visual_only(false, false));
        assert!(!actors.visual_only(true, true));
        let present = VecDeque::from([(3, pose(1., start))]);
        actors.check(&present, start, when, now, [0.; 3], 10.);
        assert_eq!(actors.inside, 1);
        assert!(!actors.visual_only(false, false));
        assert!(actors.visual_only(false, true));
        let mut stale = Exposure::default();
        stale.check(&present, when, when, now, [0.; 3], 10.);
        assert_eq!(stale.inside, 0);
    }
    #[test]
    fn crossing_into_blast_after_detonation_cannot_authorize_new_damage() {
        let mut book = Ledger::default();
        let now = Instant::now();
        book.remote.push_back((1, now, [1., 1., 0.]));
        book.local
            .push_back((10, pose(25., now - Duration::from_millis(300))));
        book.local.push_back((11, pose(1., now)));
        let data = Combat {
            snapshot: 10,
            wall: coop_net::wall_ms() + 720,
            contact: Contact::Blast {
                request: true,
                boom: coop_net::Boom {
                    pos: [0.; 3],
                    kind: 0,
                    scale: 1.,
                },
            },
        };
        let Some(Event::BoomAsked(boom)) =
            book.validate(data, now, &stats(), &crate::crowd::Crowd::default())
        else {
            panic!("missing explosion")
        };
        assert_eq!(boom.scale, 0.);
        assert_eq!(book.visual_only, 1);
    }
    #[test]
    fn delayed_ray_checks_when_the_shot_happened_and_expires_on_interrupt() {
        let mut book = Ledger::default();
        let now = Instant::now();
        let fired = now - Duration::from_millis(270);
        let then = pose(10., fired);
        let current = Pose {
            pos: [4., 10., 0.],
            at: now,
            ..then
        };
        book.local = VecDeque::from([(5, then), (6, current)]);
        book.remote.push_back((10, fired, [0.; 3]));
        let data = Combat {
            snapshot: 5,
            wall: coop_net::wall_ms(),
            contact: Contact::Player {
                amount: 8,
                weapon: 12,
                trace: ray(0.3),
            },
        };
        let crowd = crate::crowd::Crowd::default();
        assert!(current.intersects(ray(0.3), 0.32).is_none());
        assert!(matches!(
            book.validate(data.clone(), fired, &NetStats::default(), &crowd),
            Some(Event::Hit { amount: 8, .. })
        ));
        book.clear();
        assert!(
            book.validate(data, now, &NetStats::default(), &crowd)
                .is_none()
        );
        assert_eq!(book.stale, 1);
    }
    #[test]
    fn historical_shot_keeps_observed_damage_without_replaying_sound() {
        let mut book = Ledger::default();
        let now = Instant::now();
        book.remote.push_back((2, now, [0.; 3]));
        book.local.push_back((5, pose(12., now)));
        let mut data = Combat {
            snapshot: 5,
            wall: coop_net::wall_ms(),
            contact: Contact::Player {
                amount: 18,
                weapon: 42,
                trace: ray(0.3),
            },
        };
        let crowd = crate::crowd::Crowd::default();
        assert_eq!(
            book.validate(data.clone(), now, &NetStats::default(), &crowd),
            Some(Event::Hit {
                amount: 18,
                weapon: 42
            })
        );
        data.contact = Contact::Player {
            amount: 18,
            weapon: 42,
            trace: ray(4.),
        };
        assert!(
            book.validate(data, now, &NetStats::default(), &crowd)
                .is_none()
        );
    }
}
