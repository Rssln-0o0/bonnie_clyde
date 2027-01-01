//! Process-local wall time. Categories can overlap (e.g. native and model).
//! Never infer game CPU usage or packet loss from callback spacing.
use std::cell::Cell;
use std::fmt::Write;
use std::time::{Duration, Instant};

#[derive(Default, Clone, Copy)]
pub(crate) struct Cost {
    count: u64,
    total: Duration,
    peak: Duration,
}

impl Cost {
    pub fn record(&mut self, elapsed: Duration) {
        self.count += 1;
        self.total += elapsed;
        self.peak = self.peak.max(elapsed);
    }

    fn merge(&mut self, other: Self) {
        self.count += other.count;
        self.total += other.total;
        self.peak = self.peak.max(other.peak);
    }

    fn append(self, out: &mut String, key: &str) {
        let _ = writeln!(out, "{key}_count={}\n{key}_total_us={}\n{key}_peak_us={}",
            self.count, self.total.as_micros(), self.peak.as_micros());
    }
}

// Only time native dispatch on selected callbacks. No allocation, locks,
// native arguments or extra game calls. TLS stays on the calling script.
#[derive(Default, Clone, Copy)]
struct Calls {
    native: Cost,
    models: Cost,
}

thread_local! {
    static SAMPLE: Cell<Option<Calls>> = const { Cell::new(None) };
}

pub(crate) struct Probe {
    start: Instant,
    model: bool,
}

pub(crate) fn probe(model: bool) -> Option<Probe> {
    SAMPLE.with(|s| s.get().map(|_| Probe { start: Instant::now(), model }))
}

impl Drop for Probe {
    fn drop(&mut self) {
        let elapsed = self.start.elapsed();
        SAMPLE.with(|s| {
            if let Some(mut calls) = s.get() {
                if self.model { calls.models.record(elapsed); }
                else { calls.native.record(elapsed); }
                s.set(Some(calls));
            }
        });
    }
}

#[derive(Default)]
pub(crate) struct Pacing {
    pub init: Cost,
    pub log_open: Cost,
    pub providers: Cost,
    pub audit: Cost,
    pub setup: Cost,
    pub poll: Cost,
    pub replica: Cost,
    pub cleanup: Cost,
    pub actions: Cost,
    idle: Cost,
    menu: Cost,
    active: Cost,
    first: Cost,
    outside: Cost,
    last_end: Option<Instant>,
    sample_frames: u64,
    calls: Calls,
    warm: u8,
    idle_ticks: u64,
    slow: u64,
    // Bounded recent slow callbacks (relative callback index and times only).
    spikes: [(u64, u64, u64); 8],
}

impl Pacing {
    pub fn warmup(&mut self) {
        self.warm = 8;
    }

    pub fn begin(&mut self) {
        if self.warm != 0 || self.active.count % 32 == 0 {
            SAMPLE.with(|s| s.set(Some(Calls::default())));
        }
    }

    pub fn disconnected(&mut self, start: Instant, menu: bool) {
        self.last_end = None;
        if menu {
            self.menu.record(start.elapsed());
        } else {
            self.idle_ticks += 1;
            if self.idle_ticks % 64 == 1 { self.idle.record(start.elapsed()); }
        }
    }

    pub fn finish(&mut self, start: Instant, end: Instant) {
        if let Some(calls) = SAMPLE.with(|s| s.take()) {
            self.sample_frames += 1;
            self.calls.native.merge(calls.native);
            self.calls.models.merge(calls.models);
        }
        let elapsed = end.saturating_duration_since(start);
        let outside = self.last_end.map(|last| start.saturating_duration_since(last));
        if let Some(gap) = outside { self.outside.record(gap); }
        self.last_end = Some(end);
        self.active.record(elapsed);
        if self.warm > 0 {
            self.first.record(elapsed);
            self.warm -= 1;
        }
        if elapsed >= Duration::from_millis(10) || outside.is_some_and(|v| v >= Duration::from_millis(250)) {
            self.spikes[self.slow as usize % self.spikes.len()] = (
                self.active.count, elapsed.as_micros() as u64, outside.unwrap_or_default().as_micros() as u64);
            self.slow += 1;
        }
    }

    pub fn report(&self) -> String {
        let mut out = format!("timing_scope=mod_lifetime\nidle_ticks={}\nnative_sample_frames={}\nslow_callbacks={}\n",
            self.idle_ticks, self.sample_frames, self.slow);
        for (key, cost) in [
            ("startup", self.init), ("log_open", self.log_open), ("providers", self.providers),
            ("native_audit", self.audit), ("session_setup", self.setup), ("session_warmup", self.first),
            ("net_poll", self.poll), ("partner_step", self.replica), ("session_cleanup", self.cleanup),
            ("menu_actions", self.actions), ("idle_sample", self.idle), ("offline_ui", self.menu),
            ("active_callback", self.active), ("outside_callback", self.outside),
            ("sampled_native", self.calls.native), ("sampled_model_load", self.calls.models),
        ] { cost.append(&mut out, key); }
        for n in self.slow.saturating_sub(8)..self.slow {
            let (tick, work, gap) = self.spikes[n as usize % 8];
            let _ = writeln!(out, "slow_{}_tick_work_us_outside_us={tick},{work},{gap}", n % 8);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_are_outside_work_and_disconnect_breaks_continuity() {
        let mut p = Pacing::default();
        let t = Instant::now();
        let ms = Duration::from_millis;
        p.warmup();
        p.finish(t, t + ms(3));
        p.finish(t + ms(99003), t + ms(99005));
        assert_eq!((p.outside.peak, p.active.peak, p.first.total), (ms(99000), ms(3), ms(5)));
        assert_eq!(p.spikes[0], (2, 2000, 99000000));
        p.disconnected(t, false);
        p.finish(t + ms(200000), t + ms(200001));
        assert_eq!(p.outside.count, 1);
    }

    #[test]
    fn sampling_has_a_fixed_cost_and_a_bounded_history() {
        let mut p = Pacing::default();
        let start = Instant::now();
        p.warmup();
        for i in 0..64 {
            p.begin();
            drop(probe(false));
            drop(probe(true));
            let t = start + Duration::from_millis(i * 30);
            p.finish(t, t + Duration::from_millis(12));
        }
        assert!(probe(false).is_none());
        assert_eq!((p.first.count, p.sample_frames, p.calls.native.count, p.calls.models.count), (8, 9, 9, 9));
        assert_eq!(p.report().matches("_tick_work_us_outside_us=").count(), 8);
        for _ in 0..640 { p.disconnected(start, false); }
        assert_eq!(p.idle.count, 10);
    }
}
