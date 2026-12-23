//! Free roam is selected before connecting. Keep preferences separate from
//! the temporary session overrides, so disconnect never changes settings.
use std::time::Duration;
use coop_net::PlayerState;
use crate::crowd::Bubble;

pub const ENABLED: u8 = 1;
pub const PROPS: u8 = 2;
pub const DOORS: u8 = 4;
pub const COMBAT: u8 = 8;
pub const SITES: u8 = 16;
pub const HIT_WINDOW: Duration = Duration::from_millis(750);
const FRESH: Duration = Duration::from_secs(3);

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub enum Phase {
    #[default]
    Waiting,
    Mismatch,
    Stale,
    Separate,
    Near,
    Edge,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting for both players",
            Self::Mismatch => "Partner needs Free Roam enabled on the same build",
            Self::Stale => "Partner update delayed. Local world restored",
            Self::Separate => "Separate streets. Move within 250 m to share",
            Self::Near => "Nearby world sync enabled",
            Self::Edge => "Near shared street limit (320 m)",
        }
    }
}

#[derive(Default)]
pub struct Roam {
    pub enabled: bool,
    pub phase: Phase,
    pub channels: u8,
    area: Bubble,
    live: std::collections::VecDeque<(u32, std::time::Instant)>,
    // Keep the guard through loading screens and distance changes.
    pub guard_story: bool,
}

impl Roam {
    pub fn reset(&mut self) {
        *self = Self { enabled: self.enabled, ..Self::default() };
    }

    pub fn update(&mut self, me: Option<&PlayerState>, peer: Option<&PlayerState>, age: Option<Duration>) {
        self.channels = 0;
        if !self.enabled || peer.is_some_and(|p| p.roam & ENABLED == 0) {
            self.guard_story = false;
        } else if me.is_some_and(|p| p.roam & ENABLED != 0)
            && peer.is_some() && age.is_some_and(|d| d <= FRESH)
        {
            self.guard_story = true;
        }
        let phase = match (me, peer) {
            (Some(a), Some(b)) if self.enabled => {
                if b.roam & ENABLED == 0 {
                    Phase::Mismatch
                } else if age.is_none_or(|d| d > FRESH) {
                    Phase::Stale
                } else if a.scene || b.scene || a.roam & ENABLED == 0 {
                    Phase::Waiting
                } else {
                    let d = (a.pos[0] - b.pos[0]).hypot(a.pos[1] - b.pos[1]);
                    self.area.update(Some(d));
                    // Host keeps sending while apart. The guest's local bubble
                    // decides when to draw copies without a second handshake.
                    self.channels = a.roam & b.roam;
                    if !self.area.inside { Phase::Separate }
                    else if d >= 280.0 { Phase::Edge }
                    else { Phase::Near }
                }
            }
            _ => Phase::Waiting,
        };
        if self.channels == 0 {
            self.area.update(None);
        }
        self.phase = phase;
        if !self.combat() || !me.is_some_and(|s| !s.dead && !s.has(coop_net::flags::DOWNED | coop_net::flags::SPECTATING)) {
            self.live.clear();
        }
    }

    pub fn combat(&self) -> bool {
        self.sharing_nearby() && self.channels & COMBAT != 0
    }

    // Only accept hits against a real snapshot from this continuous live interval.
    pub fn note_sent(&mut self, seq: u32) {
        if self.combat() {
            if self.live.len() >= 64 {
                self.live.pop_front();
            }
            self.live.push_back((seq, std::time::Instant::now()));
        }
    }

    pub fn invalidate_hits(&mut self) {
        self.live.clear();
    }

    pub fn accepts(&self, snapshot: u32) -> bool {
        self.combat() && self.live.iter().any(|&(seq, at)| seq == snapshot && at.elapsed() <= HIT_WINDOW)
    }

    pub fn sharing_nearby(&self) -> bool {
        matches!(self.phase, Phase::Near | Phase::Edge)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_require_a_recent_live_snapshot_and_two_capable_peers() {
        let mut r = Roam { enabled: true, ..Default::default() };
        let mut me = PlayerState { roam: ENABLED | COMBAT, ..Default::default() };
        let mut peer = PlayerState { roam: ENABLED, ..Default::default() };
        r.update(Some(&me), Some(&peer), Some(Duration::ZERO));
        assert!(!r.combat());
        peer.roam |= COMBAT;
        r.update(Some(&me), Some(&peer), Some(Duration::ZERO));
        r.note_sent(10);
        assert!(r.accepts(10) && !r.accepts(11));
        r.live.front_mut().unwrap().1 -= HIT_WINDOW + Duration::from_millis(1);
        assert!(!r.accepts(10));
        r.note_sent(11);
        me.flags |= coop_net::flags::DOWNED;
        r.update(Some(&me), Some(&peer), Some(Duration::ZERO));
        me.flags = 0;
        r.update(Some(&me), Some(&peer), Some(Duration::ZERO));
        assert!(!r.accepts(11));
        r.note_sent(12);
        peer.pos[0] = 400.0;
        r.update(Some(&me), Some(&peer), Some(Duration::ZERO));
        peer.pos[0] = 0.0;
        r.update(Some(&me), Some(&peer), Some(Duration::ZERO));
        assert!(!r.accepts(12));
    }

    #[test]
    fn mission_guard_follows_session_membership_and_ignores_distance() {
        let mut r = Roam { enabled: true, ..Default::default() };
        let a = PlayerState { roam: ENABLED, ..Default::default() };
        let mut b = PlayerState { pos: [3500.0, 0.0, 0.0], ..Default::default() };
        r.update(Some(&a), Some(&b), Some(Duration::ZERO));
        assert!(!r.guard_story);
        b.roam = ENABLED;
        r.update(Some(&a), Some(&b), Some(Duration::ZERO));
        assert!(r.guard_story && !r.sharing_nearby());
        r.update(None, None, None);
        assert!(r.guard_story);
        r.reset();
        assert!(!r.guard_story);
    }

    #[test]
    fn temporary_profile_does_not_change_saved_feature_switches() {
        let mut features = crate::feature::Features::default();
        let original = crate::feature::kept_now(&features);
        let mask = features.offer();
        features.set_roam(Some(mask));
        assert!(features.crowd.sharing());
        assert_eq!(features.objects.roam, Some(true));
        assert_eq!(features.doors.roam, Some(true));
        assert_eq!(crate::feature::kept_now(&features), original);
        features.set_roam(Some(0));
        assert!(!features.crowd.sharing());
        features.set_roam(None);
        assert_eq!(features.crowd.roam, None);
        assert_eq!(crate::feature::kept_now(&features), original);
    }

    #[test]
    fn both_players_must_opt_in_and_the_link_must_be_fresh() {
        let mut r = Roam { enabled: true, ..Default::default() };
        let a = PlayerState { roam: ENABLED | PROPS | DOORS, ..Default::default() };
        let mut b = PlayerState::default();
        r.update(Some(&a), Some(&b), Some(Duration::ZERO));
        assert_eq!((r.phase, r.channels), (Phase::Mismatch, 0));
        b.roam = ENABLED | DOORS;
        r.update(Some(&a), Some(&b), Some(Duration::ZERO));
        assert_eq!((r.phase, r.channels), (Phase::Near, ENABLED | DOORS));
        b.pos[0] = 300.0;
        r.update(Some(&a), Some(&b), Some(Duration::ZERO));
        assert_eq!(r.phase, Phase::Edge);
        r.update(Some(&a), Some(&b), Some(Duration::from_secs(4)));
        assert_eq!((r.phase, r.channels), (Phase::Stale, 0));
        r.update(Some(&a), Some(&b), Some(Duration::ZERO));
        assert_eq!(r.phase, Phase::Separate);
        assert!(!r.sharing_nearby());
        b.pos[0] = 249.0;
        r.update(Some(&a), Some(&b), Some(Duration::ZERO));
        assert!(r.sharing_nearby());
        b.scene = true;
        r.update(Some(&a), Some(&b), Some(Duration::ZERO));
        assert_eq!((r.phase, r.channels), (Phase::Waiting, 0));
        r.reset();
        assert!(r.enabled && r.channels == 0);
    }
}
