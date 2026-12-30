//! All local sessions use Free Roam. Keep preferences separate from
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
// These two bits describe the sending PC's replica, never shared capabilities.
pub const REPLICA_PRESENT: u16 = 1 << 12;
pub const REPLICA_FAULT: u16 = 1 << 13;
const REPLICA_STATUS: u16 = REPLICA_PRESENT | REPLICA_FAULT;
// Only advertise local holds so the peers cannot echo a pause forever.
const STORY: u16 = 1 << 14;
const MONITOR: u16 = 1 << 15;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    #[default]
    Clear,
    Story,
    Unavailable,
}

impl Guard {
    pub fn signal(self, state: &mut PlayerState) {
        let bit = match self {
            Self::Clear => return,
            Self::Story => STORY,
            Self::Unavailable => MONITOR,
        };
        state.roam = ENABLED | bit;
        state.scene = true;
        state.loot = None;
        state.shots = 0;
        state.quiet_shots = 0;
    }

    fn read(mask: u16) -> Self {
        if mask & MONITOR != 0 { Self::Unavailable }
        else if mask & STORY != 0 { Self::Story }
        else { Self::Clear }
    }
}

pub const OPTIONS: &[(&str, u16)] = &[
    ("Weapons", WEAPONS), ("Partner vehicles", CARS),
    ("Street traffic and NPCs", STREET), ("Shared pursuit", POLICE),
    ("NPC damage", COMBAT), ("Objects and pickups", PROPS), ("Doors", DOORS), ("Robbery sites", SITES),
];
/// Ignore unknown bits so a settings file can never disable player replication
/// or alter mission guard, diagnostics or payment flags.
pub(crate) fn disabled_options(saved: u16) -> u16 {
    OPTIONS.iter().fold(0, |mask, &(_, bit)| mask | (saved & bit))
}

pub const HIT_WINDOW: Duration = Duration::from_millis(750);
const FRESH: Duration = Duration::from_secs(3);

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub enum Phase {
    #[default]
    Waiting,
    StoryHold,
    MonitorHold,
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
            Self::StoryHold => "Story unsupported. Sync paused. Return to Free Roam.",
            Self::MonitorHold => "Mission monitor offline. Sync paused. Restart the affected game.",
            Self::Mismatch => "Legacy partner. Basic sync only",
            Self::Stale => "Partner update delayed. Local world restored",
            Self::Separate => "Separate streets. Move within 250 m to share",
            Self::Near => "Nearby world sync enabled",
            Self::Edge => "Near shared street limit (320 m)",
        }
    }
}

#[derive(PartialEq)]
struct DamageOwner {
    player: larp_mod_api::Guid,
    model: u64,
    vehicle: Option<(u64, u32, i8)>,
}

#[derive(Default)]
pub struct Roam {
    pub phase: Phase,
    pub channels: u16,
    pub disabled: u16,
    pub payments: bool,
    pub resync: bool,
    pub(crate) recovery: crate::recovery::Tools,
    area: Bubble,
    hits: std::collections::VecDeque<(u16, i32, u32)>,
    pub health: Option<i32>,
    losses: std::collections::VecDeque<(std::time::Instant,i32)>,
    pub late_matches: u64,
    pub suppressed: u64,
    live: std::collections::VecDeque<(u32, std::time::Instant, [f32; 3])>,
    owner: Option<DamageOwner>,
    pub displaced_hits: u64,
    pub expired_hits: u64,
    // Keep the guard through loading screens and distance changes.
    pub guard_story: bool,
    pub local_guard: Guard,
    remote_guard: Guard,
    remote_replica: u16,
}

impl Roam {
    pub(crate) fn with_disabled(saved: u16) -> Self {
        Self { disabled: disabled_options(saved), ..Self::default() }
    }

    pub fn reset(&mut self) {
        *self = Self { disabled: self.disabled, payments: self.payments, ..Self::default() };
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
        self.channels & bit != 0
    }

    pub fn update(&mut self, me: Option<&PlayerState>, peer: Option<&PlayerState>, age: Option<Duration>) {
        self.channels = 0;
        self.remote_replica = peer.filter(|_| age.is_some_and(|d| d <= FRESH))
            .map_or(0, |p| p.roam & REPLICA_STATUS);
        if me.is_some_and(|p| p.roam & ENABLED != 0)
            && peer.is_some() && age.is_some_and(|d| d <= FRESH)
        {
            self.guard_story = true;
        }
        let phase = match (me, peer) {
            (Some(a), Some(b)) => {
                if age.is_none_or(|d| d > FRESH) {
                    Phase::Stale
                } else if a.scene || b.scene || a.roam & ENABLED == 0 {
                    Phase::Waiting
                } else if b.roam & ENABLED == 0 {
                    // Classic protocol-10 peers send a zero mask but still
                    // replicate players and cars. Never infer shared world authority.
                    self.channels = a.roam & (PLAYER | CARS);
                    Phase::Mismatch
                } else {
                    let d = (a.pos[0] - b.pos[0]).hypot(a.pos[1] - b.pos[1]);
                    self.area.update(Some(d));
                    // Host keeps sending while apart. The guest's local bubble
                    // decides when to draw copies without a second handshake.
                    self.channels = a.roam & b.roam & !(REPLICA_STATUS | STORY | MONITOR);
                    // Never allow dependent capabilities without their prerequisites.
                    if self.channels & PLAYER == 0 {
                        self.channels &= !(APPEARANCE | COMBAT | WEAPONS | CARS);
                    }
                    if self.channels & STREET == 0 { self.channels &= !COMBAT; }
                    if self.channels & PROPS == 0 { self.channels &= !SITES; }
                    if !self.area.inside { Phase::Separate }
                    else if d >= 280.0 { Phase::Edge }
                    else { Phase::Near }
                }
            }
            _ => Phase::Waiting,
        };
        if self.channels & ENABLED == 0 {
            self.area.update(None);
        }
        self.phase = phase;
        if !self.combat() || !me.is_some_and(|s| !s.dead && !s.has(coop_net::flags::DOWNED | coop_net::flags::SPECTATING)) {
            self.invalidate_hits();
        }
    }

    pub fn remote_status(&self) -> &'static str {
        match self.remote_replica {
            REPLICA_PRESENT => "Spawned",
            REPLICA_FAULT => "Replica problem",
            _ => "No report",
        }
    }

    /// Missing samples and fades do not revoke a previously created replica.
    pub fn suspend_replica(&self) -> bool {
        matches!(self.phase, Phase::Waiting | Phase::Stale)
    }

    pub fn wait_for_stream(&mut self) {
        if self.paused() { return; }
        if self.phase != Phase::Stale { self.phase = Phase::Waiting; }
        self.channels = 0;
        self.invalidate_hits();
    }

    pub fn paused(&self) -> bool {
        matches!(self.phase, Phase::StoryHold | Phase::MonitorHold)
    }

    // None means the scan was not due or failed transiently. Only an actual
    // clear result may release a hold. Keep remote holds across missing states.
    pub fn check_guard(&mut self, scan: Option<Guard>, peer: Option<&PlayerState>) {
        if !self.guard_story {
            self.local_guard = Guard::Clear;
            self.remote_guard = Guard::Clear;
            return;
        }
        if let Some(value) = scan { self.local_guard = value; }
        if let Some(state) = peer { self.remote_guard = Guard::read(state.roam); }
        self.phase = match (self.local_guard, self.remote_guard) {
            (Guard::Unavailable, _) | (_, Guard::Unavailable) => Phase::MonitorHold,
            (Guard::Story, _) | (_, Guard::Story) => Phase::StoryHold,
            _ => return,
        };
        self.channels = 0;
        self.area.update(None);
        self.invalidate_hits();
    }

    pub fn effects_allowed(&self, age: Option<Duration>) -> bool {
        self.sharing_nearby() && age.is_some_and(|age| age <= HIT_WINDOW)
    }

    pub fn combat(&self) -> bool {
        self.sharing_nearby() && self.channels & COMBAT != 0
    }

    // Only accept hits against a real snapshot from this continuous live interval.
    pub fn note_sent(&mut self, seq: u32, pos: [f32; 3]) {
        if self.combat() {
            if self.live.len() >= 64 {
                self.live.pop_front();
            }
            self.live.push_back((seq, std::time::Instant::now(), pos));
        }
    }

    pub fn track_owner(&mut self, player: larp_mod_api::Guid, state: &PlayerState) {
        let next = DamageOwner { player, model: state.model,
            vehicle: state.vehicle.as_ref().map(|v| (v.model, v.instance, v.seat)) };
        let warped = self.live.back().is_some_and(|(_, at, pos)| {
            let [x,y,z] = *pos;
            (state.pos[0]-x).hypot(state.pos[1]-y).hypot(state.pos[2]-z)
                > 8.0 + 150.0 * at.elapsed().as_secs_f32()
        });
        if warped || self.owner.as_ref() != Some(&next) {
            self.invalidate_hits();
            self.owner = Some(next);
        }
    }

    // Observation only. Displacement is not evidence of a hit. Never rewind
    // the game, and never export historical coordinates or entity handles.
    pub fn observe_hit(&mut self, snapshot: u32) {
        if let Some((_,_,then)) = self.live.iter().find(|x| x.0 == snapshot)
            && let Some((_,_,now)) = self.live.back()
            && (then[0]-now[0]).hypot(then[1]-now[1]) > 2.0 {
            self.displaced_hits += 1;
        }
    }

    pub fn invalidate_hits(&mut self) {
        self.health = None;
        self.live.clear();
        self.losses.clear();
    }

    // Receipt time and the referenced local snapshot use the same monotonic clock.
    // A loss is evidence only when the game also identifies the matching NPC.
    pub fn observe_loss(&mut self, hp: Option<i32>, now: std::time::Instant) {
        let old = self.health;
        self.health = hp;
        self.losses.retain(|(t,_)| now.saturating_duration_since(*t) <= HIT_WINDOW);
        match old.zip(hp) {
            Some((before, after)) if before > after => {
                if self.losses.len() >= 24 { self.losses.pop_front(); }
                self.losses.push_back((now, before.saturating_sub(after)));
            }
            Some((before, after)) if before == after => (),
            _ => self.losses.clear(),
        }
    }

    pub fn match_loss(&mut self, snapshot:u32, amount:i32, now:std::time::Instant, window:Duration) -> bool {
        let Some(&(_,sent,_)) = self.live.iter().find(|x| x.0==snapshot) else {return false};
        if amount<=0 || now.saturating_duration_since(sent)>HIT_WINDOW {return false}
        for (at,remaining) in &mut self.losses {
            if *at >= sent && now.saturating_duration_since(*at)<=window.min(HIT_WINDOW) && *remaining>=amount {
                *remaining-=amount;
                if *at<now {self.late_matches+=1;}
                return true;
            }
        }
        false
    }

    pub fn first_hit(&mut self, key: (u16, i32, u32)) -> bool {
        if self.hits.contains(&key) { return false; }
        if self.hits.len() == 128 { self.hits.pop_front(); }
        self.hits.push_back(key);
        true
    }

    pub fn accepts(&self, snapshot: u32) -> bool {
        self.combat() && self.live.iter().any(|&(seq, at, _)| seq == snapshot && at.elapsed() <= HIT_WINDOW)
    }

    pub fn sharing_nearby(&self) -> bool {
        matches!(self.phase, Phase::Near | Phase::Edge)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_keeps_both_players_paused_between_scans_without_echoing() {
        let mut a = Roam::default();
        let mut b = Roam::default();
        let live = PlayerState { roam: ENABLED | STREET | PLAYER | COMBAT, ..Default::default() };
        let tick = |r: &mut Roam, scan, peer: &PlayerState| {
            r.update(Some(&live), Some(peer), Some(Duration::ZERO));
            r.check_guard(scan, Some(peer));
        };
        tick(&mut a, Some(Guard::Story), &live);
        let mut wire = live.clone();
        a.local_guard.signal(&mut wire);
        assert!(wire.scene);
        tick(&mut b, Some(Guard::Clear), &wire);
        assert!(a.paused() && b.paused() && !a.combat() && !b.combat());
        assert_eq!(b.local_guard, Guard::Clear);
        tick(&mut a, None, &live);
        assert!(a.paused());
        tick(&mut a, Some(Guard::Clear), &live);
        tick(&mut b, None, &live);
        assert!(a.combat() && b.combat());
        tick(&mut b, Some(Guard::Unavailable), &live);
        tick(&mut b, None, &live);
        assert_eq!(b.phase, Phase::MonitorHold);
        b.reset();
        assert!(!b.paused() && b.local_guard == Guard::Clear);
    }

    #[test]
    fn simultaneous_story_holds_require_both_clear_and_survive_missing_packets() {
        let mut r = Roam::default();
        let live = PlayerState { roam: ENABLED | PLAYER, ..Default::default() };
        let mut remote = live.clone();
        Guard::Story.signal(&mut remote);
        r.update(Some(&live), Some(&remote), Some(Duration::ZERO));
        r.check_guard(Some(Guard::Story), Some(&remote));
        r.update(Some(&live), None, None);
        r.check_guard(Some(Guard::Clear), None);
        assert!(r.paused());
        Guard::Unavailable.signal(&mut remote);
        r.update(Some(&live), Some(&remote), Some(Duration::ZERO));
        r.check_guard(None, Some(&remote));
        assert_eq!(r.phase, Phase::MonitorHold);
        r.update(Some(&live), Some(&live), Some(Duration::ZERO));
        r.check_guard(None, Some(&live));
        assert!(r.allows(PLAYER) && !r.paused());
    }

    #[test]
    fn ownership_and_teleports_invalidate_combat_history() {
        let mut r=Roam::default();
        let id=larp_mod_api::Guid{low:1,high:0};
        let mut state=PlayerState::default();
        r.track_owner(id,&state);
        r.live.push_back((1,std::time::Instant::now(),[0.;3]));
        r.live.push_back((2,std::time::Instant::now(),[4.,0.,0.]));
        r.observe_hit(1);
        assert_eq!(r.displaced_hits,1);
        state.pos[0]=1000.;
        r.track_owner(id,&state);
        assert!(r.live.is_empty());
        r.live.push_back((3,std::time::Instant::now(),state.pos));
        state.vehicle=Some(coop_net::Vehicle::default());
        r.track_owner(id,&state);
        assert!(r.live.is_empty());
    }

    #[test]
    fn delayed_npc_damage_can_only_consume_matching_loss_once() {
        let mut r=Roam::default();
        let now=std::time::Instant::now();
        r.live.push_back((1,now,[0.;3]));
        r.health=Some(100);
        r.observe_loss(Some(90),now);
        let later=now+Duration::from_millis(140);
        assert!(!r.match_loss(2,10,later,HIT_WINDOW));
        assert!(!r.match_loss(1,10,later,Duration::from_millis(100)));
        assert!(r.match_loss(1,10,later,HIT_WINDOW));
        assert!(!r.match_loss(1,10,later,HIT_WINDOW));
        r.invalidate_hits();
        assert!(r.losses.is_empty());
    }

    #[test]
    fn hits_require_a_recent_live_snapshot_and_two_capable_peers() {
        let mut r = Roam::default();
        let mut me = PlayerState { roam: ENABLED | STREET | PLAYER | COMBAT, ..Default::default() };
        let mut peer = PlayerState { roam: ENABLED, ..Default::default() };
        r.update(Some(&me), Some(&peer), Some(Duration::ZERO));
        assert!(!r.combat());
        peer.roam |= STREET | PLAYER | COMBAT;
        r.update(Some(&me), Some(&peer), Some(Duration::ZERO));
        r.note_sent(10, [0.; 3]);
        assert!(r.accepts(10) && !r.accepts(11));
        r.live.front_mut().unwrap().1 -= HIT_WINDOW + Duration::from_millis(1);
        assert!(!r.accepts(10));
        r.note_sent(11, [0.; 3]);
        me.flags |= coop_net::flags::DOWNED;
        r.update(Some(&me), Some(&peer), Some(Duration::ZERO));
        me.flags = 0;
        r.update(Some(&me), Some(&peer), Some(Duration::ZERO));
        assert!(!r.accepts(11));
        r.note_sent(12, [0.; 3]);
        peer.pos[0] = 400.0;
        r.update(Some(&me), Some(&peer), Some(Duration::ZERO));
        peer.pos[0] = 0.0;
        r.update(Some(&me), Some(&peer), Some(Duration::ZERO));
        assert!(!r.accepts(12));
    }

    #[test]
    fn visibility_does_not_depend_on_host_role_or_legacy_mode() {
        let mut r = Roam::default();
        let mask = r.offer(crate::feature::Features::default().offer_with_style(true));
        let a = PlayerState { roam: mask, ..Default::default() };
        let mut b = PlayerState::default();
        for peer in [0, mask, ENABLED | PLAYER, 0] {
            b.roam = peer;
            r.update(Some(&a), Some(&b), Some(Duration::ZERO));
            assert!(r.allows(PLAYER) && r.guard_story);
            if peer == 0 {
                assert_eq!(r.channels, PLAYER | CARS);
                assert!(!r.sharing_nearby() && !r.combat());
            }
        }
        b.scene = true;
        r.update(Some(&a), Some(&b), Some(Duration::ZERO));
        assert!(!r.allows(PLAYER));
        b.scene = false;
        r.update(Some(&a), Some(&b), Some(Duration::from_secs(4)));
        assert!(!r.allows(PLAYER));
    }

    #[test]
    fn loopback_role_swap_keeps_replica_reports_and_guard_recovery_bidirectional() {
        use coop_net::{Me, Role, Session, Status, Timing};
        let me = |role| Me { role: Some(role), name: role.name().into(), code: String::new(), version: "test".into() };
        let host = Session::host_with(0, me(Role::Jason), Timing::default()).unwrap();
        let guest = Session::join_with(([127,0,0,1], host.port()).into(), me(Role::Lucia), Timing::default()).unwrap();
        let wait = |ready: &dyn Fn() -> bool| {
            let start = std::time::Instant::now();
            while !ready() {
                assert!(start.elapsed() < Duration::from_secs(3));
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&|| host.view().status == Status::Connected && guest.view().status == Status::Connected);
        let live = PlayerState { roam: ENABLED | PLAYER | APPEARANCE, ..Default::default() };
        for (sender, receiver) in [(&host, &guest), (&guest, &host)] {
            let mut r = Roam::default();
            for signal in [REPLICA_FAULT, REPLICA_PRESENT, STORY, REPLICA_PRESENT, MONITOR, REPLICA_PRESENT] {
                let mut wire = live.clone();
                match signal {
                    STORY => Guard::Story.signal(&mut wire),
                    MONITOR => Guard::Unavailable.signal(&mut wire),
                    _ => wire.roam |= signal,
                }
                let seq = sender.send_state(&wire).unwrap();
                wait(&|| receiver.view().partner.is_some_and(|p| p.state_seq == Some(seq)));
                let p = receiver.view().partner.unwrap();
                r.update(Some(&live), p.state.as_ref(), p.state_age);
                r.check_guard(Some(Guard::Clear), p.state.as_ref());
                assert_eq!(r.paused(), matches!(signal, STORY | MONITOR));
                if !r.paused() {
                    assert_eq!(r.remote_replica, signal);
                    assert!(r.allows(PLAYER) && r.allows(APPEARANCE));
                }
                assert_eq!(receiver.view().status, Status::Connected);
            }
        }
    }

    #[test]
    fn peer_diagnostics_expire_and_cannot_enable_features() {
        let mut r = Roam::default();
        let mut p = PlayerState { roam: ENABLED | PLAYER | REPLICA_PRESENT, ..Default::default() };
        r.update(Some(&p), Some(&p), Some(Duration::ZERO));
        assert_eq!(r.remote_status(), "Spawned");
        assert_eq!(r.channels, ENABLED | PLAYER);
        p.roam = ENABLED | PLAYER | REPLICA_FAULT;
        r.update(Some(&p), Some(&p), Some(Duration::ZERO));
        assert_eq!(r.remote_status(), "Replica problem");
        assert_eq!(r.channels, ENABLED | PLAYER);
        r.update(Some(&p), Some(&p), Some(Duration::from_secs(4)));
        assert_eq!(r.remote_status(), "No report");
    }

    #[test]
    fn effects_require_a_fresh_nearby_session() {
        for phase in [Phase::Near, Phase::Edge] {
            let r = Roam { phase, ..Default::default() };
            assert!(r.effects_allowed(Some(HIT_WINDOW)));
            assert!(!r.effects_allowed(Some(HIT_WINDOW + Duration::from_millis(1))));
            assert!(!r.effects_allowed(None));
        }
        for phase in [Phase::Waiting, Phase::Separate, Phase::Stale, Phase::Mismatch, Phase::StoryHold, Phase::MonitorHold] {
            let r = Roam { phase, ..Default::default() };
            assert!(!r.effects_allowed(Some(Duration::ZERO)));
        }
    }

    #[test]
    fn stream_wait_blocks_interactions_without_overriding_the_guard() {
        let mut r = Roam { phase: Phase::Near, channels: ENABLED | PLAYER | STREET | COMBAT, ..Default::default() };
        r.wait_for_stream();
        assert!(r.suspend_replica() && !r.combat() && !r.allows(PLAYER));
        for phase in [Phase::StoryHold, Phase::MonitorHold, Phase::Stale] {
            r.phase = phase;
            r.wait_for_stream();
            assert_eq!(r.phase, phase);
        }
    }

    #[test]
    fn temporary_gaps_do_not_revoke_a_replica() {
        let mut r = Roam::default();
        let s = PlayerState { roam: ENABLED | PLAYER, ..Default::default() };
        r.update(Some(&s), Some(&s), Some(Duration::from_secs(4)));
        assert!(r.suspend_replica() && !r.allows(PLAYER));
        r.update(Some(&s), None, None);
        assert!(r.suspend_replica());
        r.update(Some(&s), Some(&s), Some(Duration::ZERO));
        assert!(!r.suspend_replica() && r.allows(PLAYER));
        r.check_guard(Some(Guard::Story), Some(&s));
        assert!(r.paused() && !r.suspend_replica());
    }

    #[test]
    fn saved_options_only_affect_user_channels() {
        let mut profile = Roam::with_disabled(u16::MAX);
        profile.reset();
        let offer = profile.offer(crate::feature::Features::default().offer_with_style(true));
        assert_eq!(offer, ENABLED | PLAYER | APPEARANCE);
        assert_eq!(disabled_options(0), 0);
        assert_eq!(disabled_options(STREET | DOORS | STORY), STREET | DOORS);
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
        let mut r = Roam::default();
        let a = PlayerState { roam: ENABLED, ..Default::default() };
        let mut b = PlayerState { pos: [3500.0, 0.0, 0.0], ..Default::default() };
        r.update(Some(&a), Some(&b), Some(Duration::ZERO));
        assert!(r.guard_story);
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
        let on = features.offer_with_style(true);
        assert_eq!(features.offer_with_style(false) & APPEARANCE, 0);
        features.appearance.restore("sync_appearance", "false");
        let off = features.offer_with_style(true);
        assert_eq!(off & APPEARANCE, 0);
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
        let mut r = Roam::default();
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
        assert_eq!(r.channels, 0);
    }
}
