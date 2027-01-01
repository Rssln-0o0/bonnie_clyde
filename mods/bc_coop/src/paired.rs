//! Optional, local-only comparison of two reports. Existing shared marks
//! align independently started recordings. Never retain the mark payload.
use std::collections::VecDeque;
use std::fmt::Write;
use std::time::{Duration, Instant};

const LIMIT: usize = 64;
const METRICS: [&str; 18] = [
    "slow_motion_samples",
    "large_car_corrections",
    "car_placements",
    "ped_placements",
    "unstable_holds",
    "roll_angles",
    "took_wheel",
    "gave_wheel",
    "cosmetic_deferrals",
    "door_transitions",
    "door_verified",
    "door_failed",
    "npc_hits",
    "npc_deaths",
    "npc_reactions",
    "site_verified",
    "site_exhausted",
    "wanted_changes",
];
type Values = [u64; METRICS.len()];

pub(crate) fn values(c: &crate::Coop) -> Values {
    let partner = &c.partner.counts;
    let (took, gave) = c.features.wheel.transfers();
    let (changed, verified, failed) = c.features.doors.outcomes();
    let (hits, deaths, reactions) = c.features.crowd.outcomes();
    let (sites, exhausted) = c.features.objects.outcomes();
    [
        c.transit.slow_windows,
        c.transit.large_corrections,
        partner.car_snaps,
        partner.snaps,
        partner.unstable_holds,
        partner.roll_angles,
        took,
        gave,
        c.features.appearance.deferrals(),
        changed,
        verified,
        failed,
        hits,
        deaths,
        reactions,
        sites,
        exhausted,
        c.team.counts.wanted_changes,
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cancel {
    Timeout,
    ChangedCar,
    Driver,
    Unsafe,
    SeatTaken,
    WrongSeat,
    TooFar,
    Left,
    Interrupted,
    Refused,
}

impl Cancel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Timeout => "Boarding timed out",
            Self::ChangedCar => "Vehicle changed",
            Self::Driver => "Driver changed",
            Self::Unsafe => "Wait for a safe stop",
            Self::SeatTaken => "Passenger seat taken",
            Self::WrongSeat => "Seat changed",
            Self::TooFar => "Vehicle out of reach",
            Self::Left => "Left the vehicle",
            Self::Interrupted => "Ride interrupted",
            Self::Refused => "Entry unavailable",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ride {
    Requested(i32),
    Observed(Option<i8>),
    Confirmed(i32),
    Cancelled(Cancel),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Start,
    Joined,
    Left,
    CallbackGap,
    Held,
    Resumed,
    StreamResumed,
    Stall,
    MarkSent,
    MarkReceived,
    LocalDriver,
    RemoteDriver,
    LocalPassenger,
    RemotePassenger,
    LocalExit,
    RemoteExit,
    Ride(Ride),
    CorrectionAfterResume,
    VehicleChanged,
}

#[derive(Default)]
pub(crate) struct Paired {
    start: Option<Instant>,
    last: Option<Values>,
    totals: Values,
    rows: VecDeque<(u64, Phase)>,
    omitted: u64,
    stale: bool,
    stalled: bool,
    resumed: Option<Instant>,
    roles: Option<[u8; 2]>,
    requested: u64,
    confirmed: u64,
    cancelled: [u64; 10],
    observations: [u64; 4],
    target: Option<i32>,
    last_observed: Option<Option<i8>>,
    changes: [u64; 2],
    holds: u64,
    stalls: u64,
    callback_gaps: u64,
    tick: Option<Instant>,
    resuming: bool,
    corrections: u64,
}

impl Paired {
    pub fn on(&self) -> bool {
        self.start.is_some()
    }

    pub fn enable(&mut self, on: bool) {
        *self = Self::default();
        if on {
            self.start = Some(Instant::now());
            self.note(Phase::Start);
        }
    }

    pub fn note(&mut self, event: Phase) {
        let Some(start) = self.start else { return };
        match event {
            Phase::Joined | Phase::Left => {
                self.roles = None;
                self.stale = false;
                self.stalled = false;
                self.tick = None;
                self.resuming = false;
                self.last = None;
                self.resumed = None;
            }
            Phase::Held => self.holds += 1,
            Phase::Stall => self.stalls += 1,
            Phase::CallbackGap => self.callback_gaps += 1,
            Phase::Resumed | Phase::StreamResumed => self.resumed = Some(Instant::now()),
            Phase::CorrectionAfterResume => self.corrections += 1,
            _ => {}
        }
        if self.rows.len() == LIMIT {
            self.rows.pop_front();
            self.omitted += 1;
        }
        self.rows
            .push_back((start.elapsed().as_millis() as u64, event));
    }

    pub fn ride(&mut self, event: Ride) {
        if !self.on() {
            return;
        }
        match event {
            Ride::Requested(seat) => {
                self.requested += 1;
                self.target = Some(seat);
                self.last_observed = None;
            }
            Ride::Observed(seat) => {
                if self.target.is_none() || self.last_observed == Some(seat) {
                    return;
                }
                self.last_observed = Some(seat);
                self.observations[match seat {
                    None => 0,
                    Some(-1) => 1,
                    Some(n) if Some(i32::from(n)) == self.target => 2,
                    _ => 3,
                }] += 1;
            }
            Ride::Confirmed(_) => {
                self.confirmed += 1;
                self.target = None;
            }
            Ride::Cancelled(reason) => {
                self.cancelled[reason as usize] += 1;
                self.target = None;
            }
        }
        self.note(Phase::Ride(event));
    }

    // Wall-clock callback spacing. A gap alone does not identify the cause.
    pub fn tick(&mut self, now: Instant) {
        if !self.on() {
            return;
        }
        if self
            .tick
            .replace(now)
            .is_some_and(|t| now.saturating_duration_since(t) >= Duration::from_millis(250))
        {
            self.note(Phase::CallbackGap);
        }
    }

    pub fn stream(&mut self, age: Option<Duration>, stalled: bool, resumed: bool) {
        if !self.on() {
            return;
        }
        let stale = age.is_some_and(|t| t > Duration::from_millis(350));
        if stalled && !self.stalled {
            self.note(Phase::Stall);
        }
        if stale && !self.stale {
            self.note(Phase::Held);
        }
        if resumed && !self.resuming {
            self.note(Phase::StreamResumed);
        } else if self.stale && !stale && age.is_some() {
            self.note(Phase::Resumed);
        }
        self.resuming = resumed;
        self.stale = stale;
        self.stalled = stalled;
    }

    pub fn seats(&mut self, seats: [Option<i8>; 2]) {
        if !self.on() {
            return;
        }
        let next = seats.map(|v| match v {
            None => 0,
            Some(-1) => 1,
            _ => 2,
        });
        let Some(prev) = self.roles.replace(next) else {
            return;
        };
        for i in 0..2 {
            if next[i] == prev[i] {
                continue;
            }
            if next[i] == 1 || prev[i] == 1 {
                self.changes[i] += 1;
            }
            self.note(match (i, next[i]) {
                (0, 1) => Phase::LocalDriver,
                (1, 1) => Phase::RemoteDriver,
                (0, 2) => Phase::LocalPassenger,
                (1, 2) => Phase::RemotePassenger,
                (0, _) => Phase::LocalExit,
                _ => Phase::RemoteExit,
            });
        }
    }

    pub fn sample(&mut self, values: Values) {
        if !self.on() {
            return;
        }
        let Some(previous) = self.last.replace(values) else {
            return;
        };
        let mut corrected = false;
        for (i, value) in values.into_iter().enumerate() {
            let change = value.checked_sub(previous[i]).unwrap_or(value);
            self.totals[i] += change;
            corrected |= (1..=3).contains(&i) && change > 0;
        }
        if let Some(t) = self.resumed {
            if t.elapsed() > Duration::from_secs(1) {
                self.resumed = None;
            } else if corrected {
                self.note(Phase::CorrectionAfterResume);
                self.resumed = None;
            }
        }
    }

    pub fn append(&self, out: &mut String) {
        let Some(start) = self.start else { return };
        let _ = writeln!(
            out,
            "paired_ms={}\npaired_older_events={}",
            start.elapsed().as_millis(),
            self.omitted
        );
        let _ = writeln!(out, "paired_callback_gaps_250ms={}", self.callback_gaps);
        for (key, n) in METRICS.iter().zip(self.totals) {
            let _ = writeln!(out, "paired_{key}={n}");
        }
        let _ = writeln!(
            out,
            "paired_stalls={}\npaired_stale_holds={}\npaired_corrected_resumes={}\npaired_local_driver_changes={}\npaired_remote_driver_changes={}\npaired_requests={}\npaired_confirmations={}",
            self.stalls,
            self.holds,
            self.corrections,
            self.changes[0],
            self.changes[1],
            self.requested,
            self.confirmed
        );
        for (key, n) in ["unknown", "driver", "requested", "other"]
            .iter()
            .zip(self.observations)
        {
            let _ = writeln!(out, "paired_seat_{key}={n}");
        }
        use Cancel::*;
        for why in [
            Timeout,
            ChangedCar,
            Driver,
            Unsafe,
            SeatTaken,
            WrongSeat,
            TooFar,
            Left,
            Interrupted,
            Refused,
        ] {
            let _ = writeln!(
                out,
                "paired_cancel_{why:?}={}",
                self.cancelled[why as usize]
            );
        }
        for (ms, phase) in &self.rows {
            let _ = writeln!(out, "paired_event_ms={ms},{phase:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_gap_and_network_resume_are_independent() {
        let mut p = Paired::default();
        p.enable(true);
        let t = Instant::now();
        for n in [0, 249, 499, 500] {
            p.tick(t + Duration::from_millis(n));
            p.stream(Some(Duration::ZERO), false, true);
        }
        p.note(Phase::Left);
        p.tick(t + Duration::from_secs(10));
        let mut report = String::new();
        p.append(&mut report);
        assert_eq!(report.matches(",StreamResumed").count(), 1);
        assert!(report.contains("paired_callback_gaps_250ms=1\n"));
        assert!(report.contains("paired_stalls=0\n"));
    }

    #[test]
    fn off_by_default_and_opt_out_erases_history() {
        let mut p = Paired::default();
        for on in [false, true, false] {
            p.enable(on);
            p.note(Phase::MarkReceived);
            let mut s = String::new();
            p.append(&mut s);
            assert_eq!(s.contains("MarkReceived"), on);
            assert_eq!(s.is_empty(), !on);
        }
    }

    #[test]
    fn repeated_frames_do_not_count_as_attempts_or_new_holds() {
        let mut p = Paired::default();
        p.enable(true);
        p.sample([12; METRICS.len()]);
        p.ride(Ride::Requested(0));
        for _ in 0..50 {
            p.ride(Ride::Observed(Some(-1)));
            p.stream(Some(Duration::from_secs(2)), true, false);
        }
        p.ride(Ride::Cancelled(Cancel::WrongSeat));
        p.stream(Some(Duration::ZERO), false, true);
        p.sample([13; METRICS.len()]);
        p.sample([14; METRICS.len()]);
        assert_eq!(
            (p.holds, p.stalls, p.corrections, p.requested),
            (1, 1, 1, 1)
        );
        assert_eq!(p.observations, [0, 1, 0, 0]);
        assert_eq!(p.cancelled[Cancel::WrongSeat as usize], 1);
        assert_eq!(p.totals, [2; METRICS.len()]);
    }

    #[test]
    fn bounded_events_keep_totals_and_do_not_bridge_reconnect() {
        let mut p = Paired::default();
        p.enable(true);
        p.seats([Some(-1), Some(0)]);
        p.seats([Some(0), Some(-1)]);
        p.note(Phase::Left);
        p.seats([None, None]);
        for _ in 0..100 {
            p.note(Phase::MarkSent);
        }
        assert_eq!(p.changes, [1, 1]);
        assert_eq!(p.rows.len(), LIMIT);
        assert!(p.omitted > 0);
    }
}
