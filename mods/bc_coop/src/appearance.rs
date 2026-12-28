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
    wardrobe: Progress,
    garage: Progress,
    installed: Vec<[u8; 12]>,
    added_parts: Vec<u32>,
    clothing_requests: usize,
    part_changes: usize,
    part_failures: usize,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            enabled: true, clothes: Channel::default(), car: Channel::default(),
            scan: None, wardrobe: Progress::default(), garage: Progress::default(),
            installed: Vec::new(), added_parts: Vec::new(), clothing_requests: 0,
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
    pub(crate) fn recheck(&mut self) {
        vh::cancel();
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
        vh::cancel();
        *self = Self {
            enabled: self.enabled,
            ..Default::default()
        };
    }
    fn publish(&mut self, m: &Mod, f: &Frame, now: Instant) {
        let (Some(me), Some(s)) = (f.me, f.me_state) else {
            return;
        };
        if self.scan.is_some_and(|t| now < t) || s.dead || s.scene {
            return;
        }
        self.scan = Some(now + Duration::from_secs(2));
        if protagonist(s.model)
            && world::model_of(m, me) == Some(s.model)
            && let Some(keys) = vh::worn(me)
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
        if f.cars
            && let Some(v) = s.vehicle.as_ref().filter(|v| !v.entering && v.seat == -1)
            && let Some(car) = world::vehicle_of(m, me)
            && Some(car) == f.sampled_car
            && world::ped_in_seat(m, car, -1) == Some(me)
            && world::model_of(m, car) == Some(v.model)
            && let Some(ids) = vh::parts(car)
        {
            self.car.publish(
                f.session,
                Snapshot {
                    model: v.model,
                    instance: Some(v.instance),
                    bytes: ids.into_iter().flat_map(u32::to_le_bytes).collect(),
                },
                now,
            );
        }
    }

    fn dress(&mut self, m: &Mod, ped: Guid, model: u64, now: Instant) {
        let Some(bytes) = self.clothes.matching(model, None) else {
            return;
        };
        if self.wardrobe.target != Some(ped) {
            vh::cancel();
            self.installed.clear();
        }
        if !self.wardrobe.ready(ped, now)
            || vh::dressing()
            || world::model_of(m, ped) != Some(model)
        {
            return;
        }
        let Some(actual) = vh::worn(ped) else { return };
        let desired = bytes.as_chunks::<12>().0;
        if let Some(key) = desired
            .iter()
            .find(|k| !actual.contains(k) && self.wardrobe.allowed(item(k)))
        {
            if vh::queue(ped, *key, false) {
                self.clothing_requests += 1;
                self.wardrobe.attempts.push(item(key));
                if self.installed.len() < 128 && !self.installed.contains(key) {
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
            if vh::queue(ped, *key, true) {
                self.clothing_requests += 1;
                self.wardrobe.attempts.push(item(key));
            }
            return;
        }
        self.wardrobe.audit(now);
    }

    fn customize(&mut self, m: &Mod, car: Guid, v: &coop_net::Vehicle, now: Instant) {
        let Some(bytes) = self.car.matching(v.model, Some(v.instance)) else {
            return;
        };
        if self.garage.target != Some(car) {
            self.added_parts.clear();
        }
        if !self.garage.ready(car, now) || world::model_of(m, car) != Some(v.model) {
            return;
        }
        let Some(actual) = vh::parts(car) else { return };
        self.added_parts.retain(|id| actual.contains(id));
        if let Some(part) = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes)
            .find(|id| !actual.contains(id) && self.garage.allowed(*id))
        {
            self.garage.attempts.push(part);
            if vh::install(car, part) {
                self.part_changes += 1;
                self.added_parts.push(part);
            } else {
                self.part_failures += 1;
            }
        } else if let Some(id) = obsolete_part(&self.added_parts, bytes, &actual, &self.garage) {
            self.garage.attempts.push(id);
            if vh::uninstall(car, id) {
                self.part_changes += 1;
            } else {
                self.part_failures += 1;
            }
        } else {
            self.garage.audit(now);
        }
    }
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
        if ui.toggle("Sync outfits & vehicle parts", &mut self.enabled) {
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
        if !self.enabled || !f.styles {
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
                if f.cars && self.car.receive(*id, snap) {
                    self.garage.attempts.clear();
                    self.garage.next = None;
                }
            } else if protagonist(*model) && self.clothes.receive(*id, snap) {
                vh::cancel();
                self.wardrobe.next = None;
                self.wardrobe.attempts.clear();
            }
        }
    }
    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        if !self.enabled || !vh::active() {
            return None;
        }
        if f.retaining_styles {
            vh::cancel();
            return None;
        }
        if !f.styles {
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
            vh::cancel();
            return None;
        };
        if let Some(ped) = f
            .stand_in
            .filter(|p| Some(*p) != f.me && Some(*p) != f.companion && protagonist(s.model))
        {
            self.dress(m, ped, s.model, now);
        } else {
            vh::cancel();
        }
        if f.cars
            && let (Some(car), Some(v)) = (f.their_car, s.vehicle.as_ref())
            && !v.entering && v.seat == -1
            && f.copy_instance == Some(v.instance)
        {
            self.customize(m, car, v, now);
        }
        None
    }
    fn describe(&self) -> String {
        format!(
            "enabled={} outfit_received={} vehicle_received={} clothing_requests={} part_changes={} part_failures={}",
            self.enabled,
            self.clothes.received.is_some(),
            self.car.received.is_some(),
            self.clothing_requests,
            self.part_changes,
            self.part_failures
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
