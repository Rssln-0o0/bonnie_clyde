//! Low-frequency appearance snapshots. Only the driver's active vehicle is
//! authoritative. Garage ownership and the local wardrobe are never written.
use crate::{
    feature::{Feature, Frame},
    vicehook as vh, world,
};
use coop_net::{Event, Session};
use larp_mod_api::{Guid, Mod, menu::Ui};
use std::time::{Duration, Instant};

pub struct Appearance {
    pub(crate) enabled: bool,
    clothes: Channel,
    car: Channel,
    scan: Option<Instant>,
    driver_instance: Option<(u64,u32)>,
    negotiated: (bool,bool),
    wardrobe: Progress,
    jobs: crate::wardrobe::Queue,
    garage: Progress,
    vehicle: crate::car_style::Garage,
    installed: Vec<[u8; 12]>,
    added_parts: Vec<u32>,
    clothing_requests: usize,
    captured: u64,
    published: u64,
    received: u64,
    matched: u64,
    deferred: u64,
    part_changes: usize,
    part_failures: usize,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            enabled: true, clothes: Channel::default(), car: Channel::default(),
            scan: None, driver_instance: None, negotiated: (false,false), wardrobe: Progress::default(), jobs: Default::default(), garage: Progress::default(), vehicle: Default::default(),
            installed: Vec::new(), added_parts: Vec::new(), clothing_requests: 0,
            captured: 0, published: 0, received: 0, matched: 0, deferred: 0,
            part_changes: 0, part_failures: 0,
        }
    }
}

#[derive(Default)]
struct Channel {
    sent: Option<(Snapshot, Instant)>,
    received: Option<(u32, Snapshot)>,
}
#[derive(PartialEq, Eq)]
struct Snapshot {
    model: u64,
    instance: Option<u32>,
    bytes: Vec<u8>,
}

impl Channel {
    fn publish(&mut self, session: &Session, next: Snapshot, now: Instant) {
        if self.sent.as_ref().is_some_and(|(old, t)| {
            *old == next && now.duration_since(*t) < Duration::from_secs(15)
        }) {
            return;
        }
        if session.send_style(next.model, next.instance, &next.bytes) {
            self.sent = Some((next, now));
        }
    }
    fn receive(&mut self, id: u32, next: Snapshot) -> bool {
        if let Some((seq, current)) = &mut self.received {
            if !coop_net::newer(id, *seq) {
                return false;
            }
            if next == *current {
                *seq = id;
                return false;
            }
        }
        self.received = Some((id, next));
        true
    }
    fn matching(&self, model: u64, instance: Option<u32>) -> Option<&[u8]> {
        let (_, s) = self.received.as_ref()?;
        (s.model == model && s.instance == instance).then_some(&s.bytes)
    }
}

// One edit at a time. Re-read after each change, skip a failed item
// after two tries. A periodic audit repairs changes caused by streaming.
#[derive(Default)]
struct Progress {
    target: Option<Guid>,
    next: Option<Instant>,
    attempts: Vec<u32>,
}
impl Progress {
    fn ready(&mut self, target: Guid, now: Instant) -> bool {
        if self.target != Some(target) {
            *self = Self {
                target: Some(target),
                ..Self::default()
            };
        }
        if self.next.is_some_and(|t| t > now) {
            return false;
        }
        self.next = Some(now + Duration::from_millis(125));
        true
    }
    fn allowed(&self, id: u32) -> bool {
        self.attempts.iter().filter(|a| **a == id).count() < 2
    }
    fn audit(&mut self, now: Instant) {
        self.next = Some(now + Duration::from_secs(15));
        self.attempts.clear();
    }
}

fn item(k: &[u8; 12]) -> u32 {
    u32::from_le_bytes([k[0], k[1], k[2], k[3]])
}
fn protagonist(model: u64) -> bool {
    matches!(model, world::JASON | world::LUCIA)
}

impl Appearance {
    /// Keep matching snapshots but reconcile streamed targets immediately.
    // Run before consuming incoming events so a transition never erases a
    // snapshot accepted on this frame, or reuses a stale one after reconnect.
    pub(crate) fn deferrals(&self) -> u64 { self.deferred }

    pub(crate) fn parts_report(&self) -> String {
        format!("parts_enabled={}\nparts_captured={}\nparts_sent={}\nparts_received={}\nparts_matched_checks={}\nparts_deferred_checks={}\nparts_verified={}\nparts_failed={}\n",
            self.negotiated.1, self.captured, self.published, self.received, self.matched, self.deferred,
            self.part_changes, self.part_failures)
    }

    pub(crate) fn negotiate(&mut self, channels: crate::customization::Channels) {
        let next=(channels.clothes,channels.parts);
        if self.negotiated==next { return; }
        if self.negotiated.0!=next.0 {
            self.jobs.cancel();
            self.clothes=Channel::default();
            self.wardrobe=Progress::default();
            self.installed.clear();
        }
        if self.negotiated.1!=next.1 {
            self.car=Channel::default();
            self.garage=Progress::default();
            self.vehicle=Default::default();
            self.added_parts.clear();
        }
        self.negotiated=next;
        self.scan=None;
    }
    pub(crate) fn recheck(&mut self) {
        self.jobs.cancel();
        self.wardrobe.next = None;
        self.garage.next = None;
        self.wardrobe.attempts.clear();
        self.garage.attempts.clear();
        self.republish();
    }

    pub(crate) fn republish(&mut self) {
        self.scan = None;
        self.car.sent = None;
        self.clothes.sent = None;
    }

    fn clear(&mut self) {
        self.jobs.cancel();
        *self = Self {
            enabled: self.enabled,
            ..Default::default()
        };
    }
    fn publish(&mut self, m: &Mod, f: &Frame, now: Instant) {
        let (Some(me), Some(s)) = (f.me, f.me_state) else {
            return;
        };
        if s.dead || s.scene { return; }
        let driver = s.vehicle.as_ref()
            .filter(|v| f.styles.parts && f.cars && v.seat == -1 && !v.entering && v.instance != 0)
            .map(|v| (v.model, v.instance));
        if driver != self.driver_instance {
            self.driver_instance = driver;
            self.car.sent = None;
            if driver.is_some() { self.scan = None; }
        }
        if self.scan.is_some_and(|t| now < t) { return; }
        self.scan = Some(now + Duration::from_secs(2));
        if f.styles.clothes && protagonist(s.model)
            && world::model_of(m, me) == Some(s.model)
            && let Some(keys) = crate::wardrobe::worn(me)
        {
            self.clothes.publish(
                f.session,
                Snapshot {
                    model: s.model,
                    instance: None,
                    bytes: keys.into_flattened(),
                },
                now,
            );
        }
        if driver.is_some()
            && let Some(v) = s.vehicle.as_ref()
            && let Some(car) = world::vehicle_of(m, me)
            && Some(car) == f.sampled_car
            && world::ped_in_seat(m, car, -1) == Some(me)
            && world::model_of(m, car) == Some(v.model)
            && let Some(ids) = crate::car_style::parts(car)
        {
            self.captured += 1;
            self.car.publish(
                f.session,
                Snapshot {
                    model: v.model,
                    instance: Some(v.instance),
                    bytes: ids.into_iter().flat_map(u32::to_le_bytes).collect(),
                },
                now,
            );
            if self.car.sent.as_ref().is_some_and(|(_, t)| *t == now) { self.published += 1; }
        }
    }

    fn dress(&mut self, m: &Mod, ped: Guid, model: u64, now: Instant) {
        let Some(bytes) = self.clothes.matching(model, None) else {
            self.jobs.cancel();
            return;
        };
        if self.wardrobe.target != Some(ped) {
            self.jobs.cancel();
            self.installed.clear();
        }
        if !self.jobs.pending() && !self.wardrobe.ready(ped, now) { return; }
        if world::model_of(m, ped) != Some(model) {
            self.jobs.cancel();
            return;
        }
        if self.jobs.busy(m, ped, now) {
            if let Some(key) = self.jobs.confirmed.take()
                && !self.installed.contains(&key) && self.installed.len() < 128 {
                self.installed.push(key);
            }
            return;
        }
        let Some(actual) = crate::wardrobe::worn(ped) else { return };
        let desired = bytes.as_chunks::<12>().0;
        if let Some(key) = desired
            .iter()
            .find(|k| !actual.contains(k) && self.wardrobe.allowed(item(k)))
        {
            if self.jobs.submit(m, ped, *key, false, now) {
                self.clothing_requests += 1;
                self.wardrobe.attempts.push(item(key));
                if vh::style_available() && self.installed.len() < 128 && !self.installed.contains(key) {
                    self.installed.push(*key);
                }
            }
            return;
        }
        // Do not strip an old item if the replacement could not load.
        if desired.iter().any(|key| !actual.contains(key)) {
            self.wardrobe.audit(now);
            return;
        }
        // Only remove pieces previously added here. Never strip the
        // stand-in's default body when the game omits an asset key.
        self.installed.retain(|key| actual.contains(key));
        if let Some(key) = self
            .installed
            .iter()
            .find(|k| !desired.iter().any(|d| item(d) == item(k)) && self.wardrobe.allowed(item(k)))
        {
            if self.jobs.submit(m, ped, *key, true, now) {
                self.clothing_requests += 1;
                self.wardrobe.attempts.push(item(key));
            }
            return;
        }
        self.wardrobe.audit(now);
    }

    fn bind_vehicle(&mut self, car: Guid, model: u64, instance: u32) {
        if self.vehicle.instance != Some((car, model, instance)) {
            self.added_parts.clear();
            self.vehicle = Default::default();
            self.vehicle.instance = Some((car, model, instance));
            self.garage = Progress::default();
        }
    }

    fn customize(&mut self, m: &Mod, car: Guid, ped: Guid, v: &coop_net::Vehicle, now: Instant) {
        use crate::car_style::{Check, Edit};
        self.bind_vehicle(car, v.model, v.instance);
        let Some(bytes) = self.car.matching(v.model, Some(v.instance)) else {
            return;
        };
        if !self.garage.ready(car, now) { return; }
        self.matched += 1;
        if !stopped(v.vel)
            || world::model_of(m, car) != Some(v.model)
            || !world::velocity(m,car).is_some_and(|s| stopped([s.x,s.y,s.z]))
            || !world::vacant_except(m, car, Some(ped))
            || world::ped_in_seat(m, car, -1) != Some(ped)
            || !world::upright(m, car)
        {
            self.deferred += 1;
            return;
        }
        let Some(actual) = crate::car_style::parts(car) else { return };
        if let Some(edit) = self.vehicle.pending {
            match edit.check(&actual, now) {
                Check::Waiting => return,
                Check::Failed => self.part_failures += 1,
                Check::Applied => {
                    self.part_changes += 1;
                    if !edit.remove && !self.added_parts.contains(&edit.id) {
                        self.added_parts.push(edit.id);
                    }
                }
            }
            self.vehicle.pending = None;
        }
        self.added_parts.retain(|id| actual.contains(id));
        // Select only local kit items. Skip unsupported layers together so one
        // failed colour does not consume every frame of a garage update.
        let mut next = None;
        let mut prepared = false;
        for chunk in bytes.as_chunks::<4>().0 {
            let id = u32::from_le_bytes(*chunk);
            if actual.contains(&id) || !self.garage.allowed(id) { continue; }
            if !prepared {
                match self.vehicle.prepare(car, 96) {
                    None => {
                        self.garage.next = Some(now + Duration::from_secs(2));
                        return;
                    }
                    Some(false) => return,
                    Some(true) => prepared = true,
                }
            }
            if !self.vehicle.allows(id) {
                self.vehicle.skipped += 1;
                self.garage.attempts.extend([id, id]);
                continue;
            }
            next = Some(Edit::new(id, false, now));
            break;
        }
        if let Some(edit) = next.or_else(|| obsolete_part(&self.added_parts, bytes, &actual, &self.garage)
            .map(|id| Edit::new(id, true, now))) {
            self.garage.attempts.push(edit.id);
            if !self.vehicle.change(m,car,edit) {
                self.part_failures += 1;
            }
        } else {
            self.garage.audit(now);
        }
    }
}

// The latch intentionally remembers the last handle for parking. After a
// passenger exits, its cached handle alone must not suppress parts forever.
fn local_car(target: Guid, last: Option<Guid>, seated_or_unknown: bool) -> bool {
    seated_or_unknown && last == Some(target)
}

fn stopped(v: [f32; 3]) -> bool {
    v[0].hypot(v[1]).hypot(v[2]) <= 0.5
}

// Never remove factory parts or discard an upgrade while its replacement
// is still loading. The caller records only successful additions to this copy.
fn obsolete_part(added: &[u32], bytes: &[u8], actual: &[u32], progress: &Progress) -> Option<u32> {
    let desired = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes);
    if !desired.clone().all(|id| actual.contains(&id)) {
        return None;
    }
    added
        .iter()
        .copied()
        .find(|id| progress.allowed(*id) && !desired.clone().any(|d| d == *id))
}

impl Feature for Appearance {
    fn name(&self) -> &'static str {
        "appearance"
    }
    fn experimental(&self) -> bool {
        true
    }
    fn menu(&mut self, ui: &mut Ui, _: bool) {
        if !crate::wardrobe::available() && !crate::car_style::available() {
            ui.info("Outfits & vehicle parts", "Unavailable here");
        } else if ui.toggle(if !crate::car_style::available() { "Sync outfits" } else if crate::wardrobe::available() { "Sync outfits & vehicle parts" } else { "Sync vehicle parts" }, &mut self.enabled) {
            self.clear();
        }
    }
    fn kept(&self) -> Vec<(&'static str, String)> {
        vec![("sync_appearance", self.enabled.to_string())]
    }
    fn restore(&mut self, key: &str, value: &str) {
        if key == "sync_appearance" {
            self.enabled = value == "true";
        }
    }
    fn reset(&mut self, _: &Mod, _: Option<Guid>) {
        self.clear();
    }
    fn on_event(&mut self, _: &Mod, f: &Frame, e: &Event) {
        if !self.enabled || !f.styles.snapshots() {
            return;
        }
        if let Event::Style {
            id,
            model,
            vehicle,
            bytes,
        } = e
        {
            let snap = Snapshot {
                model: *model,
                instance: *vehicle,
                bytes: bytes.clone(),
            };
            if vehicle.is_some() {
                self.received += 1;
                if f.styles.parts && f.cars && self.car.receive(*id, snap) {
                    self.garage.attempts.clear();
                    self.garage.next = None;
                }
            } else if f.styles.clothes && protagonist(*model) && self.clothes.receive(*id, snap) {
                self.jobs.cancel();
                self.wardrobe.next = None;
                self.wardrobe.attempts.clear();
            }
        }
    }
    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        if !self.enabled {
            return None;
        }
        if f.retaining_styles {
            self.jobs.cancel();
            return None;
        }
        if !f.styles.snapshots() {
            if self.clothes.received.is_some() || self.scan.is_some() || self.car.received.is_some()
            {
                self.clear();
            }
            return None;
        }
        let now = Instant::now();
        if !f.local_scene {
            self.publish(m, f, now);
        }
        let Some(s) = f.them.filter(|s| {
            !s.dead
                && !s.scene
                && !f.local_scene
                && f.me.is_some()
                && f.partner
                    .state_age
                    .is_some_and(|age| age < Duration::from_secs(1))
        }) else {
            self.jobs.cancel();
            return None;
        };
        if f.styles.clothes && let Some(ped) = f
            .stand_in
            .filter(|p| Some(*p) != f.me && Some(*p) != f.companion && protagonist(s.model))
        {
            self.dress(m, ped, s.model, now);
        } else {
            self.jobs.cancel();
        }
        if f.styles.parts && f.cars
            && let (Some(car), Some(v)) = (f.their_car, s.vehicle.as_ref())
            && !v.entering && v.seat == -1
            && f.copy_instance == Some(v.instance)
        {
            if let Some(ped) = f.stand_in
                && v.instance != 0 && !local_car(car, f.sampled_car,
                    f.me_state.is_none_or(|state| state.vehicle.is_some()))
                && Some(car) != f.parked_car && Some(ped) != f.me && Some(ped) != f.companion
            {
                self.customize(m, car, ped, v, now);
            }
        }
        None
    }
    fn describe(&self) -> String {
        format!(
            "enabled={} outfit_received={} vehicle_received={} clothing_requests={} builtin_verified={} builtin_failed={} part_changes={} part_failures={} kit_skipped={} part_pending={}",
            self.enabled,
            self.clothes.received.is_some(),
            self.car.received.is_some(),
            self.clothing_requests,
            self.jobs.verified, self.jobs.failures,
            self.part_changes,
            self.part_failures, self.vehicle.skipped, self.vehicle.pending.is_some()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn passenger_exit_releases_the_latched_car_for_readback() {
        let car = Guid { high: 1, low: 4 };
        assert!(local_car(car, Some(car), true));
        assert!(!local_car(car, Some(car), false));
        let mut a = Appearance::default();
        a.captured = 3;
        assert!(a.parts_report().contains("parts_captured=3"));
    }

    #[test]
    fn do_not_strip_factory_parts_or_failed_replacements() {
        let p = Progress::default();
        let wanted = 9u32.to_le_bytes();
        assert_eq!(obsolete_part(&[8], &wanted, &[7, 8], &p), None);
        assert_eq!(obsolete_part(&[], &wanted, &[7, 8, 9], &p), None);
        assert_eq!(obsolete_part(&[8], &wanted, &[7, 8, 9], &p), Some(8));
    }
    #[test]
    fn late_snapshots_cannot_cross_cars_or_rewind_a_refresh() {
        let mut c = Channel::default();
        let snap = |id| Snapshot {
            model: 12,
            instance: Some(id),
            bytes: vec![1, 2, 3, 4],
        };
        assert!(c.receive(u32::MAX, snap(1)));
        assert!(!c.receive(2, snap(1)));
        assert!(!c.receive(1, snap(2)));
        assert!(c.matching(12, Some(2)).is_none());
        assert!(c.matching(13, Some(1)).is_none());
        assert!(c.matching(12, None).is_none());
        assert!(c.receive(3, snap(2)));
        assert!(c.matching(12, Some(2)).is_some());
    }
    #[test]
    fn edits_back_off_and_respawns_reconcile_immediately() {
        let mut p = Progress::default();
        let now = Instant::now();
        let ped = Guid { low: 1, high: 2 };
        assert!(p.ready(ped, now));
        assert!(!p.ready(ped, now));
        p.attempts.extend([42, 42]);
        assert!(!p.allowed(42));
        assert!(p.allowed(43));
        p.audit(now);
        assert!(!p.ready(ped, now + Duration::from_secs(14)));
        assert!(p.ready(Guid { low: 2, high: 2 }, now));
        assert!(p.allowed(42));
    }
    #[test]
    fn reunion_keeps_received_style_but_clears_audit_delay() {
        let mut a = Appearance::default();
        let now = Instant::now();
        a.clothes.receive(7, Snapshot { model: world::JASON, instance: None, bytes: vec![1; 12] });
        a.wardrobe.audit(now);
        a.garage.audit(now);
        a.recheck();
        assert!(a.clothes.matching(world::JASON, None).is_some());
        assert!(a.wardrobe.next.is_none() && a.garage.next.is_none());
    }

    #[test]
    fn losing_parts_does_not_erase_clothing_and_vice_versa() {
        use crate::customization::Channels;
        let mut a=Appearance::default();
        let mut caps=Channels { clothes:true,parts:true,plates:false };
        a.negotiate(caps);
        a.clothes.receive(1,Snapshot{model:world::JASON,instance:None,bytes:vec![1;12]});
        a.car.receive(1,Snapshot{model:7,instance:Some(5),bytes:vec![2;4]});
        caps.parts=false;
        a.negotiate(caps);
        assert!(a.clothes.received.is_some() && a.car.received.is_none());
        caps.parts=true;
        a.negotiate(caps);
        a.car.receive(2,Snapshot{model:7,instance:Some(5),bytes:vec![2;4]});
        caps.clothes=false;
        a.negotiate(caps);
        assert!(a.clothes.received.is_none() && a.car.received.is_some());
    }
    #[test]
    fn changing_instance_drops_pending_changes_and_ownership() {
        let mut a = Appearance::default();
        let car = Guid { low: 4, high: 1 };
        a.bind_vehicle(car, 23, 1);
        a.added_parts.push(15);
        a.vehicle.pending = Some(crate::car_style::Edit::new(5, false, Instant::now()));
        a.bind_vehicle(car, 23, 1);
        assert!(a.vehicle.pending.is_some());
        a.bind_vehicle(car, 23, 2);
        assert!(a.vehicle.pending.is_none() && a.added_parts.is_empty());
        assert!(stopped([0.,0.,0.5]));
        assert!(!stopped([0.,0.4,0.4]));
        assert!(!stopped([0.,f32::NAN,0.]));
    }
    #[test]
    fn reset_preserves_preference_only() {
        let mut a = Appearance::default();
        assert!(a.enabled);
        a.restore("sync_appearance", "false");
        a.clear();
        assert!(!a.enabled);
        a.restore("sync_appearance", "true");
        a.installed.push([1; 12]);
        a.clothes.receive(
            3,
            Snapshot {
                model: world::JASON,
                instance: None,
                bytes: vec![1; 12],
            },
        );
        a.clear();
        assert!(a.enabled && a.installed.is_empty() && a.clothes.received.is_none());
    }
}
