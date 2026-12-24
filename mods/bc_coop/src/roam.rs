//! Free roam is selected before connecting. Keep preferences separate from
//! the temporary session overrides, so disconnect never changes settings.
use std::time::Duration;
use coop_net::PlayerState;
use crate::crowd::Bubble;

pub const ENABLED: u16 = 1;
pub const PROPS: u16 = 2;
pub const DOORS: u16 = 4;
pub const COMBAT: u16 = 8;
pub const SITES: u16 = 16;
pub const PLAYER: u16 = 32;
pub const WEAPONS: u16 = 64;
pub const CARS: u16 = 128;
pub const STREET: u16 = 256;
pub const POLICE: u16 = 512;
pub const PAYMENTS: u16 = 1024;
pub const APPEARANCE: u16 = 2048;
pub const OPTIONS: &[(&str, u16)] = &[
    ("Partner replica", PLAYER), ("Weapons", WEAPONS), ("Partner vehicles", CARS),
    ("Street traffic and NPCs", STREET), ("Shared pursuit", POLICE),
    ("NPC damage", COMBAT), ("Objects and pickups", PROPS), ("Doors", DOORS), ("Robbery sites", SITES),
];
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
    pub channels: u16,
    pub disabled: u16,
    pub payments: bool,
    pub resync: bool,
    pub refresh_partner: bool,
    area: Bubble,
    hits: std::collections::VecDeque<(u16, i32, u32)>,
    pub health: Option<i32>,
    pub suppressed: u64,
    live: std::collections::VecDeque<(u32, std::time::Instant)>,
    // Keep the guard through loading screens and distance changes.
    pub guard_story: bool,
}

impl Roam {
    pub fn reset(&mut self) {
        *self = Self { enabled: self.enabled, disabled: self.disabled, payments: self.payments, ..Self::default() };
    }

    pub fn offer(&self, available: u16) -> u16 {
        let mut mask = available & !self.disabled;
        if mask & STREET == 0 || mask & PLAYER == 0 { mask &= !COMBAT; }
        if mask & PLAYER == 0 { mask &= !APPEARANCE; }
        if mask & PROPS == 0 { mask &= !SITES; }
        if self.payments { mask |= PAYMENTS; }
        mask
    }

    pub fn allows(&self, bit: u16) -> bool {
        !self.enabled || self.channels & bit != 0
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
            self.health = None;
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
        self.health = None;
        self.live.clear();
    }

    pub fn first_hit(&mut self, key: (u16, i32, u32)) -> bool {
        if self.hits.contains(&key) { return false; }
        if self.hits.len() == 128 { self.hits.pop_front(); }
        self.hits.push_back(key);
        true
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
    fn switches_require_dependencies_and_both_payment_votes() {
        let mut a = Roam { disabled: STREET | PROPS, ..Default::default() };
        let b = Roam::default();
        let mask = ENABLED | PLAYER | COMBAT | STREET | SITES | PROPS;
        assert_eq!(a.offer(mask), ENABLED | PLAYER);
        a.payments = true;
        assert_eq!(a.offer(mask) & b.offer(mask) & PAYMENTS, 0);
        assert!(a.first_hit((3, 20, 5)));
        assert!(!a.first_hit((3, 20, 5)));
        assert!(a.first_hit((3, 20, 6)));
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
    fn appearance_requires_both_preferences_and_a_partner_replica() {
        use crate::feature::Feature;
        let mut features = crate::feature::Features::default();
        let off = features.offer();
        assert_eq!(off & APPEARANCE, 0);
        features.appearance.restore("sync_appearance", "true");
        let on = features.offer();
        assert_ne!(on & APPEARANCE, 0);
        assert_eq!(off & on & APPEARANCE, 0);
        let mut host = Roam { disabled: PLAYER, ..Default::default() };
        assert_eq!(host.offer(on) & APPEARANCE, 0);
        host.disabled = CARS;
        assert_ne!(host.offer(on) & APPEARANCE, 0);
        assert_eq!(host.offer(on) & CARS, 0);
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
