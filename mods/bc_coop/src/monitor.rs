//! Link and replica checks with bounded visibility recovery. Never move either real player.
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
    Invisible,
    Disabled,
    Distant,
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
    last_repair: Option<Instant>,
    restored_visibility: bool,
    observed: Option<Guid>,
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
            Health::Distant => "Outside visibility check range",
            Health::Disabled => "Replica disabled by settings",
            Health::Invisible => "Replica hidden by game",
            Health::Missing => "Replica unavailable",
        }
    }

    pub fn replica_status(&self, spawned: bool) -> u16 {
        match self.health {
            Health::Live if spawned && self.fault.is_none() => crate::roam::REPLICA_PRESENT,
            Health::Invisible | Health::Missing | Health::Drift | Health::Disabled => crate::roam::REPLICA_FAULT,
            _ => 0,
        }
    }

    pub fn manual_due(&mut self) -> bool {
        let now = Instant::now();
        if self.last_repair.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(10)) {
            return false;
        }
        self.last_repair = Some(now);
        true
    }

    pub fn repair_due(&mut self) -> bool {
        self.repair_at(Instant::now())
    }

    pub fn repair_candidate(&self) -> bool {
        !self.repaired && matches!(self.health, Health::Missing | Health::Invisible | Health::Drift)
    }

    fn repair_at(&mut self, now: Instant) -> bool {
        if self.health == Health::Live && self.fault.is_none() { self.repaired = false; }
        if self.last_repair.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(10)) {
            return false;
        }
        if self.repair_candidate() {
            self.repaired = true;
            self.last_repair = Some(now);
            return true;
        }
        false
    }

    pub fn paused(&mut self) {
        self.health = Health::Loading;
        self.fault = None;
        self.error = None;
        self.restored_visibility = false;
    }

    pub fn disconnected(&mut self, recover: bool) {
        self.repaired = false;
        self.restored_visibility = false;
        self.last_repair = None;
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

    fn observe_target(&mut self, ped: Option<Guid>) {
        if self.observed != ped {
            self.observed = ped;
            self.last_sample = None;
            self.restored_visibility = false;
            self.fault = None;
            self.error = None;
        }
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
        nearby: bool,
    ) -> bool {
        // A previous entity's fault duration says nothing about its replacement.
        self.observe_target(ped);
        let now = Instant::now();
        if self
            .last_sample
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(250))
        {
            return false;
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
            } else if peer.stalled() || peer.state_age.is_none() {
                Health::Stale
            } else if skip_replica {
                Health::Disabled
            } else if !nearby {
                Health::Distant
            } else if s.dead || s.has(flags::DOWNED | flags::SPECTATING) {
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
                    // Query only nearby, on-foot stand-ins. A missing native
                    // means unknown visibility, never a reason to respawn.
                    Some(_) if s.vehicle.is_none() && peer.state_age.is_some_and(|age| age <= crate::roam::HIT_WINDOW)
                        && ped.is_some_and(|g| world::visible(m, g) == Some(false)) => Some(Health::Invisible),
                    _ => None,
                };
                if issue != Some(Health::Invisible) {
                    self.restored_visibility = false;
                } else if !self.restored_visibility && let Some(g) = ped {
                    self.restored_visibility = true;
                    world::set_visible(m, g, true);
                    dlog!(Info, "sync", "restoring visibility of live partner {g}");
                }
                self.sustained(issue, now)
            }
        } else if now.duration_since(*self.waiting_since.get_or_insert(now))
            >= Duration::from_secs(8)
        {
            Health::Stale
        } else {
            Health::Waiting
        };
        if !matches!(next, Health::Live | Health::Drift | Health::Missing | Health::Invisible) {
            self.fault = None;
            self.restored_visibility = false;
        }
        if next == Health::Live && self.fault.is_none() { self.repaired = false; }
        if matches!(next, Health::Silent | Health::Stale) && peer.state.is_some() {
            self.recovering = true;
        }
        // Distance or disabled replicas do not prevent live state recovery.
        // A single late packet must not trigger a restoration notice.
        if self.recovering && matches!(next, Health::Live | Health::Distant | Health::Disabled)
            && peer.state_age.is_some_and(|age| age <= crate::roam::HIT_WINDOW)
        {
            self.recovering = false;
            self.recoveries += 1;
            m.notify("Co-op link restored. Receiving live player state", 3500);
        }
        if self.health == next {
            return true;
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
            Health::Stale | Health::Silent | Health::Drift | Health::Missing | Health::Invisible
        ) {
            self.warnings += 1;
            if self
                .last_notice
                .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(15))
            {
                self.last_notice = Some(now);
                m.notify(&format!("Co-op: {}. See Diagnostics", self.label()), 3500);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replica_status_never_claims_a_spawn_during_loading_or_pending_faults() {
        let mut m = Monitor { health: Health::Live, ..Default::default() };
        assert_eq!(m.replica_status(false), 0);
        assert_eq!(m.replica_status(true), crate::roam::REPLICA_PRESENT);
        m.fault = Some((Health::Invisible, Instant::now()));
        assert_eq!(m.replica_status(true), 0);
        m.health = Health::Invisible;
        assert_eq!(m.replica_status(true), crate::roam::REPLICA_FAULT);
        m.paused();
        assert_eq!(m.replica_status(true), 0);
    }

    #[test]
    fn manual_and_automatic_repairs_share_a_cooldown() {
        let mut m = Monitor::default();
        assert!(m.manual_due());
        assert!(!m.manual_due());
        m.health = Health::Missing;
        assert!(!m.repair_due());
        assert!(m.repair_at(m.last_repair.unwrap() + Duration::from_secs(10)));
    }

    #[test]
    fn repair_is_latched_until_a_healthy_sample() {
        let mut monitor = Monitor { health: Health::Drift, ..Default::default() };
        assert!(monitor.repair_due());
        assert!(!monitor.repair_due());
        monitor.health = Health::Live;
        assert!(!monitor.repair_due());
        monitor.health = Health::Invisible;
        let at = monitor.last_repair.unwrap();
        assert!(!monitor.repair_at(at + Duration::from_secs(9)));
        assert!(monitor.repair_at(at + Duration::from_secs(10)));
        assert!(!monitor.repair_due());
        monitor.disconnected(false);
        monitor.health = Health::Distant;
        assert!(!monitor.repair_due());
        monitor.health = Health::Disabled;
        assert!(!monitor.repair_due());
        monitor.health = Health::Missing;
        assert!(monitor.repair_due());
    }

    #[test]
    fn a_replacement_does_not_inherit_an_invisibility_timer() {
        let now = Instant::now();
        let mut m = Monitor::default();
        m.observe_target(Some(Guid { low: 1, high: 0 }));
        m.sustained(Some(Health::Invisible), now);
        assert_eq!(m.sustained(Some(Health::Invisible), now + Duration::from_secs(3)), Health::Invisible);
        m.observe_target(Some(Guid { low: 2, high: 0 }));
        assert_eq!(m.sustained(Some(Health::Invisible), now + Duration::from_secs(4)), Health::Live);
        assert_eq!(m.replica_status(true), 0);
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
