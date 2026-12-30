//! Frame-local admission for expensive background discovery. Never gate
//! transport, replica playback, tracked entities, event handling or cleanup.
use std::cell::Cell;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Job {
    Crowd,
    Objects,
    Doors,
}

const JOBS: [Job; 3] = [Job::Crowd, Job::Objects, Job::Doors];
const SOFT_LIMIT: Duration = Duration::from_millis(3);

#[derive(Default)]
struct Queue {
    pending: Cell<u8>,
    turn: usize,
    reserved: Option<Job>,
    taken: Cell<bool>,
}

impl Queue {
    fn begin(&mut self) {
        // Renew requests each frame. A disappeared job can cost at most
        // one unused slot and cannot leave behind a stale reservation.
        let pending = self.pending.take();
        self.taken.set(false);
        self.reserved = None;
        for offset in 0..JOBS.len() {
            let i = (self.turn + offset) % JOBS.len();
            if pending & (1 << i) != 0 {
                self.reserved = Some(JOBS[i]);
                self.turn = (i + 1) % JOBS.len();
                break;
            }
        }
    }

    fn claim(&self, job: Job, late: bool) -> bool {
        // Permit a reserved job even under sustained load. A hard time
        // cutoff would starve discovery on the machines needing it most.
        if !self.taken.get() && self.reserved.map_or(!late, |next| next == job) {
            self.taken.set(true);
            true
        } else {
            self.pending.set(self.pending.get() | (1 << job as usize));
            false
        }
    }
}

#[derive(Default)]
struct Cost {
    calls: u64,
    total: Duration,
    peak: Duration,
    starts: Cell<u64>,
    delays: Cell<u64>,
}

#[derive(Default)]
pub(crate) struct Budget {
    queue: Queue,
    start: Option<Instant>,
    pressure: u8,
    loaded: bool,
    congested: bool,
    far: bool,
    fast: bool,
    fight: Option<Instant>,
    costs: [Cost; 3],
}

impl Budget {
    pub(crate) fn network_pressure(&mut self, on: bool) {
        self.congested = on;
    }

    pub(crate) fn observe(&mut self, ms: f32) {
        // Measure our own work. A capped 30 FPS game is not itself overload.
        self.pressure = if ms >= 4.0 {
            (self.pressure + 3).min(30)
        } else {
            self.pressure.saturating_sub(1)
        };
        if self.pressure >= 12 {
            self.loaded = true;
        }
        if self.pressure == 0 {
            self.loaded = false;
        }
    }

    pub(crate) fn begin(&mut self, start: Instant, nearby: bool, fast: bool, fighting: bool) {
        self.queue.begin();
        self.start = Some(start);
        self.far = !nearby;
        self.fast = fast;
        if fighting {
            self.fight = Some(start);
        } else if self
            .fight
            .is_some_and(|t| start.saturating_duration_since(t) >= Duration::from_secs(1))
        {
            self.fight = None;
        }
    }

    // Pace background broadcasts separately from discovery and cleanup.
    pub(crate) fn broadcast(&self, job: Job, normal: Duration) -> Duration {
        if !self.congested || self.fight.is_some() { return normal; }
        match job {
            Job::Crowd if !self.fast => normal + normal / 4,
            Job::Doors => normal + normal / 2,
            _ => normal,
        }
    }

    pub(crate) fn interval(&self, job: Job, normal: Duration) -> Duration {
        let factor = match job {
            Job::Crowd if self.far => 4,
            Job::Crowd if self.fight.is_some() => 1,
            Job::Doors if self.far || self.fast => 3,
            _ if self.loaded || self.fast || self.far || self.fight.is_some() => 2,
            _ => 1,
        };
        // Slow optional scans only. Tracked changes, reservations, player
        // updates, event delivery and combat retain their own deadlines.
        let floor = if self.congested && !(job == Job::Crowd && self.fight.is_some()) { 2 } else { 1 };
        normal * u32::max(factor, floor)
    }

    pub(crate) fn claim(&self, job: Job) -> bool {
        let late = self.start.is_some_and(|t| t.elapsed() >= SOFT_LIMIT);
        let granted = self.queue.claim(job, late);
        let cost = &self.costs[job as usize];
        let counter = if granted { &cost.starts } else { &cost.delays };
        counter.set(counter.get() + 1);
        granted
    }

    pub(crate) fn record(&mut self, job: Job, elapsed: Duration) {
        let cost = &mut self.costs[job as usize];
        cost.calls += 1;
        cost.total += elapsed;
        cost.peak = cost.peak.max(elapsed);
    }

    pub(crate) fn summary(&self) -> String {
        use std::fmt::Write;
        let mut line = format!(
            "loaded={} far={} fast={} combat={}",
            self.loaded,
            self.far,
            self.fast,
            self.fight.is_some()
        );
        for job in JOBS {
            let c = &self.costs[job as usize];
            if c.calls == 0 {
                let _ = write!(line, " {job:?}[starts={} deferred={} avg_ms=unknown peak_ms=unknown]",
                    c.starts.get(), c.delays.get());
                continue;
            }
            let _ = write!(
                line,
                " {job:?}[starts={} deferred={} avg_ms={:.3} peak_ms={:.3}]",
                c.starts.get(),
                c.delays.get(),
                c.total.as_secs_f64() * 1000.0 / c.calls.max(1) as f64,
                c.peak.as_secs_f64() * 1000.0
            );
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_pressure_preserves_combat_cadence() {
        let mut b=Budget::default();
        b.network_pressure(true);
        b.begin(Instant::now(),true,false,false);
        let tick=Duration::from_millis(100);
        assert_eq!(b.broadcast(Job::Crowd,tick),Duration::from_millis(125));
        b.begin(Instant::now(),true,false,true);
        assert_eq!(b.broadcast(Job::Crowd,tick),tick);
        let base=Duration::from_millis(50);
        assert_eq!(b.interval(Job::Crowd,base),base);
        assert_eq!(b.interval(Job::Doors,base),base*2);
    }

    #[test]
    fn sustained_overrun_still_serves_all_waiters() {
        let mut q = Queue::default();
        for expected in [
            None,
            Some(Job::Crowd),
            Some(Job::Objects),
            Some(Job::Doors),
            Some(Job::Crowd),
        ] {
            q.begin();
            let mut granted = JOBS.into_iter().filter(|&j| q.claim(j, true));
            assert_eq!(granted.next(), expected);
            assert_eq!(granted.next(), None);
        }
    }

    #[test]
    fn abandoned_reservation_expires() {
        let mut q = Queue::default();
        q.begin();
        assert!(q.claim(Job::Objects, false));
        assert!(!q.claim(Job::Doors, false));
        q.begin();
        assert!(!q.claim(Job::Crowd, false));
        q.begin();
        assert!(q.claim(Job::Crowd, false));
    }

    #[test]
    fn pressure_recovers_and_combat_keeps_nearby_discovery_responsive() {
        let mut b = Budget::default();
        let now = Instant::now();
        let base = Duration::from_millis(100);
        b.begin(now, true, false, false);
        b.observe(8.0);
        assert!(!b.loaded);
        for _ in 0..3 {
            b.observe(8.0);
        }
        assert_eq!(b.interval(Job::Crowd, base), base * 2);
        b.begin(now, true, true, true);
        assert_eq!(b.interval(Job::Crowd, base), base);
        assert_eq!(b.interval(Job::Doors, base), base * 3);
        b.begin(now, false, false, false);
        assert_eq!(b.interval(Job::Crowd, base), base * 4);
        for _ in 0..12 {
            b.observe(1.0);
        }
        b.begin(now + Duration::from_secs(1), true, false, false);
        for j in JOBS {
            assert_eq!(b.interval(j, base), base);
        }
    }
}
