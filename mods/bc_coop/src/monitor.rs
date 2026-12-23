//! Passive link and replica checks. Never move either real player.
use crate::{debug::dlog, world};
use coop_net::{PartnerView, flags};
use larp_mod_api::{Guid, Mod, Vector3};
use std::time::{Duration, Instant};

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Health {
    #[default]
    Waiting,
    Recovering,
    Live,
    Loading,
    Stale,
    Silent,
    Drift,
    Missing,
}

#[derive(Default)]
pub struct Monitor {
    health: Health,
    recovering: bool,
    fault: Option<(Health, Instant)>,
    last_notice: Option<Instant>,
    last_sample: Option<Instant>,
    waiting_since: Option<Instant>,
    pub error: Option<f32>,
    pub recoveries: u32,
    pub warnings: u32,
    repaired: bool,
}

impl Monitor {
    pub fn label(&self) -> &'static str {
        match self.health {
            Health::Waiting => "Waiting for state",
            Health::Recovering => "Reconnecting",
            Health::Live => "Live",
            Health::Loading => "Loading / scene",
            Health::Stale => "Stale player state",
            Health::Silent => "No packets",
            Health::Drift => "Position mismatch",
            Health::Missing => "Replica unavailable",
        }
    }

    pub fn repair_due(&mut self) -> bool {
        if self.health == Health::Live && self.fault.is_none() { self.repaired = false; }
        if !self.repaired && matches!(self.health, Health::Missing | Health::Drift) {
            self.repaired = true;
            return true;
        }
        false
    }

    pub fn disconnected(&mut self, recover: bool) {
        self.repaired = false;
        self.recovering = recover;
        self.health = if recover {
            Health::Recovering
        } else {
            Health::Waiting
        };
        self.error = None;
        self.fault = None;
        self.last_sample = None;
        self.waiting_since = None;
    }

    fn sustained(&mut self, issue: Option<Health>, now: Instant) -> Health {
        let Some(issue) = issue else {
            self.fault = None;
            return Health::Live;
        };
        let delay = if issue == Health::Missing { 8 } else { 2 };
        if let Some((previous, since)) = self.fault.filter(|(previous, _)| *previous == issue) {
            if now.duration_since(since) >= Duration::from_secs(delay) {
                return previous;
            }
        } else {
            self.fault = Some((issue, now));
        }
        Health::Live
    }

    pub fn sample(
        &mut self,
        m: &Mod,
        peer: &PartnerView,
        ped: Option<Guid>,
        scene: bool,
        skip_replica: bool,
    ) {
        let now = Instant::now();
        if self
            .last_sample
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(250))
        {
            return;
        }
        self.last_sample = Some(now);
        self.error = None;
        if scene || peer.state.is_some() {
            self.waiting_since = None;
        }
        let next = if scene {
            Health::Loading
        } else if peer.heard_ago >= Duration::from_secs(3) {
            Health::Silent
        } else if let Some(s) = &peer.state {
            if s.scene {
                Health::Loading
            } else if peer.state_age.is_none_or(|d| d >= Duration::from_secs(2)) {
                Health::Stale
            } else if skip_replica || s.dead || s.has(flags::DOWNED | flags::SPECTATING) {
                self.sustained(None, now)
            } else {
                let target = s.vehicle.as_ref().map_or(s.pos, |v| v.pos);
                let limit = if s.vehicle.is_some() { 45.0 } else { 12.0 };
                self.error = ped
                    .and_then(|g| world::coords(m, g))
                    .map(|at| at.distance(Vector3::new(target[0], target[1], target[2])));
                let issue = match self.error {
                    None => Some(Health::Missing),
                    Some(d) if d > limit => Some(Health::Drift),
                    _ => None,
                };
                self.sustained(issue, now)
            }
        } else if now.duration_since(*self.waiting_since.get_or_insert(now))
            >= Duration::from_secs(8)
        {
            Health::Stale
        } else {
            Health::Waiting
        };
        if !matches!(next, Health::Live | Health::Drift | Health::Missing) {
            self.fault = None;
        }
        if self.health == next {
            return;
        }
        self.health = next;
        dlog!(
            Info,
            "sync",
            "{}: state age {:?}, error {:?}",
            self.label(),
            peer.state_age,
            self.error
        );
        if matches!(
            next,
            Health::Stale | Health::Silent | Health::Drift | Health::Missing
        ) {
            self.warnings += 1;
            if self
                .last_notice
                .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(15))
            {
                self.last_notice = Some(now);
                m.notify(&format!("Co-op: {}. See Diagnostics", self.label()), 3500);
            }
        } else if next == Health::Live && self.recovering {
            self.recovering = false;
            self.recoveries += 1;
            m.notify("Co-op link restored. Receiving live player state", 3500);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repair_is_latched_until_a_healthy_sample() {
        let mut monitor = Monitor { health: Health::Drift, ..Default::default() };
        assert!(monitor.repair_due());
        assert!(!monitor.repair_due());
        monitor.health = Health::Live;
        assert!(!monitor.repair_due());
        monitor.health = Health::Missing;
        assert!(monitor.repair_due());
    }

    #[test]
    fn transient_drift_does_not_trigger_a_warning() {
        let mut d = Monitor::default();
        let now = Instant::now();
        assert_eq!(d.sustained(Some(Health::Drift), now), Health::Live);
        assert_eq!(
            d.sustained(None, now + Duration::from_secs(1)),
            Health::Live
        );
        assert_eq!(
            d.sustained(Some(Health::Drift), now + Duration::from_secs(3)),
            Health::Live
        );
        assert_eq!(
            d.sustained(Some(Health::Drift), now + Duration::from_secs(5)),
            Health::Drift
        );
        d.disconnected(true);
        assert_eq!(d.health, Health::Recovering);
        assert!(d.fault.is_none());
    }
}
