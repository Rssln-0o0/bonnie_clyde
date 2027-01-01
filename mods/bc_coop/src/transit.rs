//! Local presentation history. Never rewind actions or authoritative state.
use crate::partner;
use coop_net::{PlayerState, flags};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Transit {
    samples: VecDeque<(u32, Instant, PlayerState)>,
    pub policy: Policy,
    spacing: f32,
    spread: f32,
    stable: u8,
    delay: f32,
    pub interpolated: u64,
    pub underruns: u64,
    pub large_corrections: u64,
    pub slow_windows: u64,
    slow_seq: Option<u32>,
    last_pose: Option<(u32, [f32; 3], Option<[f32; 3]>)>,
    last_car: Option<(Instant, [f32; 3], [f32; 3])>,
}
fn delta(a: f32, b: f32) -> f32 {
    (b - a + 180.).rem_euclid(360.) - 180.
}
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2])
}
fn compatible(a: &PlayerState, b: &PlayerState, dt: f32) -> bool {
    if dt > 0.35 || a.model != b.model || distance(a.pos, b.pos) > 3. + dt * 120. {
        return false;
    }
    let (av, bv) = match (&a.vehicle, &b.vehicle) {
        (Some(x), Some(y))
            if (x.model, x.instance, x.seat) == (y.model, y.instance, y.seat)
                && !x.entering
                && !y.entering
                && distance(x.pos, y.pos) < 4. + dt * 120. =>
        {
            (x.vel, y.vel)
        }
        (None, None)
            if distance(a.pos, b.pos) < 1.5 + dt * 14. && (a.pos[2] - b.pos[2]).abs() < 1. =>
        {
            (a.vel, b.vel)
        }
        _ => return false,
    };
    let moving = |v: [f32; 3]| v[0].hypot(v[1]) > 0.45;
    moving(av) == moving(bv) && av[0] * bv[0] + av[1] * bv[1] >= 0.
}
fn blend(out: &mut PlayerState, a: &PlayerState, b: &PlayerState, t: f32) {
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let angle = |a: f32, b: f32| a + delta(a, b) * t;
    out.heading = angle(a.heading, b.heading).rem_euclid(360.);
    for k in 0..3 {
        out.pos[k] = lerp(a.pos[k], b.pos[k]);
        out.vel[k] = lerp(a.vel[k], b.vel[k]);
    }
    if let (Some(o), Some(x), Some(y)) = (&mut out.vehicle, &a.vehicle, &b.vehicle) {
        for k in 0..3 {
            o.pos[k] = lerp(x.pos[k], y.pos[k]);
            o.vel[k] = lerp(x.vel[k], y.vel[k]);
            o.rot[k] = angle(x.rot[k], y.rot[k]);
        }
    }
}
#[derive(Default)]
pub(crate) struct Policy {
    band: Option<usize>,
    pressure: bool,
    candidate: (usize, bool),
    votes: u8,
    last: Option<Instant>,
    pub changes: u64,
    pub times: VecDeque<u32>,
}
impl Policy {
    pub fn update(&mut self, s: &coop_net::NetStats, age: Option<Duration>) {
        let Some(rtt) = s.live_rtt() else {
            self.votes = 0;
            self.band = None;
            self.pressure = false;
            self.last = None;
            return;
        };
        if s.last_pong == self.last {
            return;
        }
        self.last = s.last_pong;
        if let Some(ms) = s.rtt_last_ms {
            if self.times.len() == 128 {
                self.times.pop_front();
            }
            self.times.push_back(ms.round() as u32);
        }
        let band = [40., 90., 160., 250.].partition_point(|&x| rtt >= x);
        let jitter = s.jitter_ms.unwrap_or_default();
        let gaps = s.recent_gap_pct.unwrap_or_default();
        let pressure = if self.pressure {
            jitter >= 18. || gaps >= 1.
        } else {
            jitter >= 32. || gaps >= 3. || age.is_some_and(|a| a > Duration::from_millis(200))
        };
        if self.candidate != (band, pressure) {
            self.votes = 0;
            self.candidate = (band, pressure);
        }
        self.votes = self.votes.saturating_add(1);
        let threshold = if self.band.is_none() || pressure && !self.pressure {
            3
        } else {
            6
        };
        if self.votes >= threshold && (self.band != Some(band) || self.pressure != pressure) {
            self.changes += 1;
            self.band = Some(band);
            self.pressure = pressure;
        }
    }
    pub fn label(&self) -> &'static str {
        self.band.map_or("Measuring", |b| {
            [
                "Local",
                "Regional",
                "International",
                "Intercontinental",
                "Extreme latency",
            ][b]
        })
    }
    pub fn busy(&self) -> bool {
        self.pressure
    }
    fn cap(&self) -> f32 {
        self.band
            .map_or(0.100, |b| [0.032, 0.055, 0.080, 0.110, 0.125][b])
            + if self.pressure { 0.035 } else { 0. }
    }
}
impl Transit {
    pub fn delay_ms(&self) -> u32 {
        (self.delay * 1000.).round() as u32
    }
    pub fn clear(&mut self) {
        self.samples.clear();
        self.last_car = None;
        self.last_pose = None;
        self.delay = 0.;
        self.spacing = 0.;
        self.spread = 0.;
        self.stable = 0;
    }
    fn discontinuous(source: &PlayerState) -> bool {
        source.scene
            || source.dead
            || source.has(
                flags::DOWNED
                    | flags::SPECTATING
                    | flags::RAGDOLL
                    | flags::CLIMBING
                    | flags::FALLING
                    | flags::JUMPING,
            )
            || source.vehicle.as_ref().is_some_and(|v| v.entering)
    }
    /// Never run replication or replay actions while draining the receive ring.
    /// blend() copies only continuous fields into the current filtered state.
    pub fn ingest(&mut self, batch: VecDeque<(u32, Instant, PlayerState)>, now: Instant) {
        for (seq, at, sample) in batch {
            if now.saturating_duration_since(at) > Duration::from_millis(350)
                || Self::discontinuous(&sample)
            {
                self.clear();
                continue;
            }
            self.push(seq, at, sample);
        }
    }
    fn push(&mut self, seq: u32, at: Instant, sample: PlayerState) {
        if let Some((previous, last, old)) = self.samples.back() {
            if !coop_net::newer(seq, *previous) || at < *last {
                return;
            }
            let dt = at.duration_since(*last).as_secs_f32();
            let skipped = seq.wrapping_sub(*previous) > 1;
            if !compatible(old, &sample, dt) {
                self.clear();
            } else if dt < 0.003 {
                // A polled backlog can arrive within one clock tick.
                self.samples.pop_back();
            } else {
                // Only accepted packets enter this ring. A gap is real missing
                // coverage, not a reason to divide the observed interval away.
                if self.spacing == 0. {
                    self.spacing = dt.min(0.1);
                }
                let deviation = (dt - self.spacing).abs();
                self.spread += 0.2 * (deviation - self.spread);
                if !skipped {
                    self.spacing += 0.125 * (dt.min(0.15) - self.spacing);
                }
                self.stable = if skipped || deviation > 0.008 {
                    0
                } else {
                    self.stable.saturating_add(1)
                };
                let target = if self.spread < 0.005 && !self.policy.busy() && !skipped {
                    0.
                } else {
                    (self.spacing * if self.policy.busy() { 0.95 } else { 0.55 }
                        + self.spread * 1.5)
                        .min(self.policy.cap())
                };
                if target > self.delay || self.stable >= 8 {
                    self.delay += (target - self.delay).clamp(-0.003, 0.012);
                }
                self.delay = self.delay.min(self.policy.cap());
            }
        }
        if self.samples.len() >= 12 {
            self.samples.pop_front();
        }
        self.samples.push_back((seq, at, sample));
    }
    // A moving car in slow simulation can report full physics velocity
    // while covering much less ground per wall-clock second. Compare two
    // consecutive windows, never a single late packet or a turning chord.
    fn travel_scale(&self) -> f32 {
        let Some((_, end, latest)) = self.samples.back() else { return 1.; };
        let Some(v) = latest.vehicle.as_ref().filter(|v| v.seat == -1) else { return 1.; };
        let speed = v.vel[0].hypot(v.vel[1]);
        if speed < 4. { return 1.; }
        let mut next = (*end, v);
        let mut scale = 0.0_f32;
        let mut windows = 0;
        for (_, at, state) in self.samples.iter().rev().skip(1) {
            let Some(old) = state.vehicle.as_ref() else { return 1.; };
            let dt = next.0.saturating_duration_since(*at).as_secs_f32();
            if dt < 0.12 { continue; }
            let prior = old.vel[0].hypot(old.vel[1]);
            if dt > 0.27 || (prior - speed).abs() > speed * 0.2
                || old.vel[0]*v.vel[0] + old.vel[1]*v.vel[1] < 0.9 * speed * prior {
                return 1.;
            }
            let moved = (old.pos[0]-next.1.pos[0]).hypot(old.pos[1]-next.1.pos[1]);
            scale = scale.max(moved / (dt * speed));
            if scale >= 0.6 { return 1.; }
            windows += 1;
            if windows == 2 { return scale; }
            next = (*at, old);
        }
        1.
    }

    pub fn render(
        &mut self,
        source: &PlayerState,
        seq: u32,
        age: Duration,
        now: Instant,
        rtt: Option<f32>,
    ) -> PlayerState {
        if age > Duration::from_millis(350) {
            // Do not spring back to the last raw sample or keep sending velocity
            // to physics after the prediction window closes.
            let mut held = source.clone();
            if let Some((last, pos, car)) = self.last_pose
                && seq == last
            {
                held.pos = pos;
                if let (Some(v), Some(p)) = (&mut held.vehicle, car) {
                    v.pos = p;
                }
            }
            held.vel = [0.; 3];
            if let Some(v) = &mut held.vehicle {
                v.vel = [0.; 3];
            }
            held.flags &= !flags::SHOOTING;
            held.shots = 0;
            held.quiet_shots = 0;
            self.samples.clear();
            self.last_car = None;
            self.delay = 0.;
            self.spacing = 0.;
            self.spread = 0.;
            self.stable = 0;
            return held;
        }
        if Self::discontinuous(source) {
            self.clear();
            return source.clone();
        }
        if self.samples.back().is_none_or(|v| v.0 != seq) {
            self.push(seq, now.checked_sub(age).unwrap_or(now), source.clone());
        }
        let at = self.samples.back().map_or(now, |v| v.1);
        let mut pose = source.clone();
        let mut extra = (age.as_secs_f32() - self.delay).max(0.);
        if self.delay > 0. {
            let target = now
                .checked_sub(Duration::from_secs_f32(self.delay))
                .unwrap_or(now);
            let mut pairs = self.samples.iter().zip(self.samples.iter().skip(1));
            if let Some(((_, ta, a), (_, tb, b))) =
                pairs.find(|(a, b)| a.1 <= target && target <= b.1)
            {
                let dt = tb.duration_since(*ta).as_secs_f32();
                blend(
                    &mut pose,
                    a,
                    b,
                    target.duration_since(*ta).as_secs_f32() / dt.max(0.001),
                );
                self.interpolated += 1;
                extra = 0.;
            } else if let Some((_, first, oldest)) = self.samples.front()
                && target < *first
            {
                blend(&mut pose, oldest, oldest, 0.);
                extra = 0.;
            } else if extra > 0. {
                self.underruns += 1;
            }
        }
        let lead = (extra + rtt.unwrap_or_default() / 2000. + partner::SAMPLE_DELAY_S)
            .min(partner::PREDICT_MAX_S);
        // Extrapolate only from the selected pose. Limit travel on fast roads.
        let Some(v) = pose.vehicle.as_ref() else {
            let predicted = partner::predicted(&pose, lead);
            self.last_pose = Some((seq, predicted.pos, None));
            return predicted;
        };
        let speed = v.vel[0].hypot(v.vel[1]);
        let mut horizon = lead.min(0.24).min(9. / speed.max(1.));
        let mut accel = [0.; 2];
        let mut turn = 0.;
        if let Some((_, previous, old)) = self.samples.iter().rev().nth(1)
            && let (Some(a), Some(b)) = (&old.vehicle, &source.vehicle)
        {
            let dt = at.saturating_duration_since(*previous).as_secs_f32();
            if (0.02..=0.2).contains(&dt) {
                let change = distance(a.vel, b.vel);
                if change > 6. || b.vel[0].hypot(b.vel[1]) < 0.75 * a.vel[0].hypot(a.vel[1]) {
                    // A sudden brake/impact takes precedence over old buffered velocities.
                    pose = source.clone();
                    horizon = horizon.min(0.05);
                    self.last_car = None;
                } else if speed > 1. && extra > 0. {
                    for (k, value) in accel.iter_mut().enumerate() {
                        *value = ((b.vel[k] - a.vel[k]) / dt).clamp(-12., 8.);
                    }
                    turn = (delta(a.rot[2], b.rot[2]) / dt).clamp(-80., 80.) * horizon;
                }
            }
        }
        let scale = self.travel_scale();
        if scale < 1. {
            if self.slow_seq != Some(seq) {
                self.slow_seq = Some(seq);
                self.slow_windows += 1;
            }
            accel = [0.; 2];
            turn = 0.;
        }
        // Ease out velocity before the existing 350 ms stale pose hold.
        let coast = if source.vehicle.as_ref().is_some_and(|v| v.seat == -1) { ((0.350 - age.as_secs_f32()) / 0.15).clamp(0., 1.) } else { 1. };
        if coast < 1. { accel = [0.; 2]; turn *= coast; }
        let mut result = partner::predicted(&pose, horizon * scale);
        if let Some(car) = &mut result.vehicle {
            for value in car.vel.iter_mut().chain(result.vel.iter_mut()) { *value *= scale * coast; }
            car.rot[2] = (car.rot[2] + turn + 180.).rem_euclid(360.) - 180.;
            for (k, a) in accel.into_iter().enumerate() {
                let adjustment = 0.5 * a * horizon * horizon;
                car.pos[k] += adjustment;
                result.pos[k] += adjustment;
            }
            if let Some((last, pos, vel)) = self.last_car {
                let dt = now.saturating_duration_since(last).as_secs_f32();
                let expected = std::array::from_fn(|i| pos[i] + vel[i] * dt);
                let gap = distance(expected, car.pos);
                if dt < 0.15 && gap > 2. {
                    self.large_corrections += 1;
                }
                if dt < 0.15 && gap < 3. && speed > 1. && (car.pos[2] - expected[2]).abs() < 0.6 {
                    for (k, x) in expected.iter().enumerate().take(2) {
                        let correction = (x - car.pos[k]) * (-dt / 0.055).exp();
                        car.pos[k] += correction;
                        result.pos[k] += correction;
                    }
                }
            }
            self.last_car = Some((now, car.pos, car.vel));
            self.last_pose = Some((seq, result.pos, Some(car.pos)));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn braking_turning_and_holding_never_replay_shots() {
        let mut s = PlayerState {
            vehicle: Some(coop_net::Vehicle {
                vel: [25., 0., 0.],
                seat: -1,
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut t = Transit::default();
        let at = Instant::now();
        let ms = Duration::from_millis;
        t.render(&s, 1, ms(0), at, Some(230.));
        let v = s.vehicle.as_mut().unwrap();
        v.rot[2] = 2.;
        v.pos[0] = 1.25;
        let turning = t.render(&s, 2, ms(10), at + ms(60), Some(230.));
        assert!((2.1..=15.).contains(&turning.vehicle.unwrap().rot[2]));
        let v = s.vehicle.as_mut().unwrap();
        v.vel[0] = 4.;
        v.pos[0] = 2.;
        let car = t
            .render(&s, 3, ms(0), at + ms(100), Some(230.))
            .vehicle
            .unwrap();
        assert!(car.pos[0] <= 2.21);
        s.shots = 1;
        for elapsed in [400, 900] {
            let held = t.render(&s, 3, ms(elapsed), at + ms(elapsed + 100), Some(230.));
            assert_eq!(held.shots, 0);
            let still = held.vehicle.unwrap();
            assert_eq!(still.pos, car.pos);
            assert_eq!(still.vel, [0.; 3]);
        }
    }

    #[test]
    fn slow_drive_scales_motion_without_changing_authoritative_state() {
        let now = Instant::now();
        let mut t = Transit::default();
        let mut s = PlayerState { vehicle: Some(coop_net::Vehicle {
            vel: [20., 0., 0.], seat: -1, instance: 8, ..Default::default()
        }), ..Default::default() };
        for i in 0..=8 {
            let at = now + Duration::from_millis(u64::from(i) * 50);
            s.vehicle.as_mut().unwrap().pos[0] = i as f32 * 0.2;
            let v = t.render(&s, i, Duration::ZERO, at, Some(100.)).vehicle.unwrap();
            if i == 8 { assert!((v.vel[0] - 4.).abs() < 0.01); }
        }
        assert_eq!(s.vehicle.as_ref().unwrap().vel[0],20.);
        for ms in [3500, 61800] {
            let at = now + Duration::from_millis(ms);
            let hold = t.render(&s, 8, Duration::from_millis(ms-400), at, None);
            assert_eq!(hold.vehicle.as_ref().unwrap().vel, [0.; 3]);
            assert_eq!(hold.vehicle.unwrap().instance, 8);
        }
        let v = t.render(&s, 9, Duration::ZERO, now+Duration::from_secs(62), None);
        assert_eq!(v.vehicle.unwrap().vel[0], 20.);
    }

    #[test]
    fn vehicle_prediction_is_bounded_and_resets_on_seat_change() {
        let mut s = PlayerState {
            vehicle: Some(coop_net::Vehicle {
                vel: [80., 0., 0.],
                seat: -1,
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut t = Transit::default();
        let now = Instant::now();
        let ahead = t.render(&s, 1, Duration::ZERO, now, Some(600.));
        assert!(ahead.vehicle.unwrap().pos[0] <= 9.01);
        s.vehicle.as_mut().unwrap().seat = 0;
        t.render(
            &s,
            2,
            Duration::ZERO,
            now + Duration::from_millis(50),
            Some(300.),
        );
        assert_eq!(t.samples.len(), 1);
    }
    #[test]
    fn votes_require_distinct_pongs_and_stable_high_rtt_is_not_pressure() {
        let mut p = Policy::default();
        let mut s = coop_net::NetStats {
            rtt_avg_ms: Some(230.),
            last_pong: Some(Instant::now()),
            ..Default::default()
        };
        for _ in 0..10 {
            p.update(&s, None);
        }
        assert_eq!(p.label(), "Measuring");
        for i in 1..4 {
            s.last_pong = Some(Instant::now() - Duration::from_millis(i));
            p.update(&s, None);
        }
        assert_eq!(p.label(), "Intercontinental");
        assert!(!p.busy());
        s.rtt_avg_ms = Some(70.);
        s.jitter_ms = Some(60.);
        for i in 4..7 {
            s.last_pong = Some(Instant::now() - Duration::from_millis(i));
            p.update(&s, None);
        }
        assert!(p.busy());
        assert_eq!(p.label(), "Regional");
    }
    #[test]
    fn history_uses_packet_time_without_replaying_actions() {
        let now = Instant::now();
        let mut t = Transit::default();
        let mut batch = VecDeque::new();
        for (seq, ms) in [(u32::MAX - 1, 0), (u32::MAX, 50), (0, 100), (2, 205)] {
            let p = PlayerState {
                pos: [ms as f32 / 1000., 0., 0.],
                vel: [1., 0., 0.],
                shots: 1,
                weapon: 91,
                ..Default::default()
            };
            batch.push_back((seq, now + Duration::from_millis(ms), p));
        }
        let end = now + Duration::from_millis(205);
        t.ingest(batch, end);
        assert_eq!(t.samples.len(), 4);
        assert!(t.delay_ms() > 0);
        let clean = PlayerState {
            pos: [0.205, 0., 0.],
            vel: [1., 0., 0.],
            weapon: 7,
            ..Default::default()
        };
        let pose = t.render(&clean, 2, Duration::ZERO, end, Some(230.));
        assert_eq!((pose.shots, pose.weapon), (0, 7));
        assert_eq!(t.interpolated, 1);
        for i in 1..=50 {
            t.push(
                2 + i,
                end + Duration::from_millis(i as u64 * 50),
                clean.clone(),
            );
        }
        assert_eq!(t.samples.len(), 12);
        assert_eq!(t.delay_ms(), 0);
    }
    #[test]
    fn batch_resets_at_intermediate_death_and_ignores_old_sequences() {
        let mut t = Transit::default();
        let now = Instant::now();
        let mut b = VecDeque::new();
        for seq in 0..4 {
            b.push_back((
                seq,
                now + Duration::from_millis(seq as u64 * 40),
                PlayerState {
                    dead: seq == 2,
                    ..Default::default()
                },
            ));
        }
        t.ingest(b, now + Duration::from_millis(120));
        t.push(2, now + Duration::from_millis(150), PlayerState::default());
        assert_eq!(t.samples.len(), 1);
        assert_eq!(t.samples[0].0, 3);
    }
    #[test]
    fn angle_wrap_and_discrete_fields() {
        let a = PlayerState {
            heading: 359.,
            ..Default::default()
        };
        let b = PlayerState {
            heading: 1.,
            shots: 2,
            ..Default::default()
        };
        let mut o = b.clone();
        blend(&mut o, &a, &b, 0.5);
        assert!(o.heading < 0.01);
        assert_eq!(o.shots, 2);
    }
    #[test]
    fn never_blend_teleports_or_stops() {
        let a = PlayerState {
            vel: [3., 0., 0.],
            ..Default::default()
        };
        let mut b = a.clone();
        b.pos[0] = 50.;
        assert!(!compatible(&a, &b, 0.05));
        assert!(!compatible(&a, &PlayerState::default(), 0.05));
    }
}
