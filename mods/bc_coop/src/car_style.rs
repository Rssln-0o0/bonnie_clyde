//! Car customization. Capability discovery is per script thread and independent
//! of outfit support. No game pointers or catalogue contents go over the wire.
use crate::vicehook as vh;
use larp_mod_api::{Args, Guid, Mod};
use std::time::{Duration, Instant};
#[cfg(all(windows, target_arch = "x86_64"))]
mod engine;
pub(crate) const ADD: u64 = 0xf8d9720ab9633c40;
pub(crate) const REMOVE: u64 = 0xbaf45734dd937c4e;
thread_local! {
 static PARTS:std::cell::Cell<Option<usize>>=const{std::cell::Cell::new(None)};
 static PLATES:std::cell::Cell<Option<usize>>=const{std::cell::Cell::new(None)};
}
pub fn initialize(m: &Mod, base: Option<usize>) {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        PARTS.set(base.filter(|b| {
            m.native_exists(ADD)
                && m.native_exists(REMOVE)
                && crate::game_image::verified(*b, engine::PART)
        }));
        PLATES.set(base.filter(|b| crate::game_image::verified(*b, engine::PLATE)));
    }
    m.log(&format!(
        "B&C vehicle providers: parts {}, plates {}",
        provider(false),
        provider(true)
    ));
}
pub fn available() -> bool {
    PARTS.get().is_some() || vh::parts_available()
}
pub fn plates() -> bool {
    PLATES.get().is_some() || (vh::active() && vh::compatibility().plates)
}
pub fn provider(plate: bool) -> &'static str {
    if (if plate { PLATES.get() } else { PARTS.get() }).is_some() {
        "Built-in 1.0.2.1"
    } else if if plate { plates() } else { available() } {
        "ViceHook"
    } else {
        "Unavailable"
    }
}
pub fn parts(car: Guid) -> Option<Vec<u32>> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some(base) = PARTS.get() {
        return engine::parts(base, car);
    }
    vh::parts(car)
}
pub fn plate(car: Guid) -> Option<String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some(base) = PLATES.get() {
        return engine::plate(base, car);
    }
    vh::plate(car)
}
fn plate_bytes(text: &str) -> Option<[u8; 8]> {
    if !coop_net::valid_plate(text) {
        return None;
    }
    let mut b = [b' '; 8];
    b[..text.len()].copy_from_slice(text.as_bytes());
    Some(b)
}
fn set(car: Guid, text: &str) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some(base) = PLATES.get() {
        return engine::set(base, car, text);
    }
    vh::set_plate(car, text)
}

#[derive(Debug, Default)]
pub struct PlateWindow {
    start: Option<Instant>,
    next: Option<Instant>,
    done: bool,
}
impl PlateWindow {
    pub fn spawn(now: Instant) -> Self {
        Self {
            start: Some(now),
            ..Self::default()
        }
    }
    pub fn active(&self) -> bool {
        self.start.is_some() && !self.done
    }
    pub fn run(&mut self, now: Instant, car: Guid, text: &str) {
        self.try_set(now, text, |s| set(car, s));
    }
    fn try_set(&mut self, now: Instant, text: &str, write: impl FnOnce(&str) -> bool) {
        let Some(start) = self.start else { return };
        if self.done || self.next.is_some_and(|t| now < t) {
            return;
        }
        if now.saturating_duration_since(start) >= Duration::from_millis(950) {
            self.done = true;
            return;
        }
        if plate_bytes(text).is_none() {
            return;
        }
        self.next = Some(now + Duration::from_millis(50));
        self.done = write(text)
    }
}

#[derive(Default)]
pub struct Garage {
    #[cfg(all(windows, target_arch = "x86_64"))]
    kit: engine::Kit,
    pub pending: Option<Edit>,
    pub skipped: usize,
    pub instance: Option<(Guid, u64, u32)>,
}
#[derive(Clone, Copy)]
pub struct Edit {
    pub id: u32,
    pub remove: bool,
    at: Instant,
}
#[derive(Debug, PartialEq)]
pub enum Check {
    Waiting,
    Applied,
    Failed,
}
impl Edit {
    pub fn new(id: u32, remove: bool, at: Instant) -> Self {
        Self { id, remove, at }
    }
    pub fn check(self, actual: &[u32], now: Instant) -> Check {
        if actual.contains(&self.id) != self.remove {
            Check::Applied
        } else if now.saturating_duration_since(self.at) >= Duration::from_millis(1500) {
            Check::Failed
        } else {
            Check::Waiting
        }
    }
}
impl Garage {
    pub fn prepare(&mut self, car: Guid, budget: usize) -> Option<bool> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if let Some(base) = PARTS.get() {
            return self.kit.prepare(base, car, budget);
        }
        Some(vh::parts_available())
    }
    pub fn allows(&self, id: u32) -> bool {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if PARTS.get().is_some() {
            return self.kit.allows(id);
        }
        vh::parts_available()
    }
    pub fn change(&mut self, m: &Mod, car: Guid, edit: Edit) -> bool {
        if self.pending.is_some()
            || edit.id == 0
            || self.prepare(car, 96) != Some(true)
            || !self.allows(edit.id)
        {
            return false;
        }
        let submitted = if PARTS.get().is_some() {
            m.call(
                if edit.remove { REMOVE } else { ADD },
                &Args::new().guid(car).uint(edit.id),
            )
            .is_some()
        } else if edit.remove {
            vh::uninstall(car, edit.id)
        } else {
            vh::install(car, edit.id)
        };
        if submitted {
            self.pending = Some(edit)
        }
        submitted
    }
}
pub fn inspect(car: Guid) -> String {
    let Some(ids) = parts(car) else {
        return "Unavailable or streaming".into();
    };
    if PARTS.get().is_none() {
        return format!("{} installed parts", ids.len());
    }
    let mut garage = Garage::default();
    if garage.prepare(car, 8192) != Some(true) {
        return format!("{} parts, kit unavailable", ids.len());
    }
    let known = ids.iter().filter(|id| garage.allows(**id)).count();
    format!("{known}/{} directly fit", ids.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plate_retries_until_accepted_or_window_closes() {
        let now = Instant::now();
        let mut w = PlateWindow::spawn(now);
        assert_eq!(plate_bytes("ABC"), Some(*b"ABC     "));
        for bad in ["", "   ", "00*", "abcdefgh", "123456789"] {
            w.try_set(now, bad, |_| panic!())
        }
        w.try_set(now, "ABC", |_| false);
        assert!(w.active());
        w.try_set(now + Duration::from_millis(20), "ABC", |_| panic!());
        w.try_set(now + Duration::from_millis(50), "ABC", |_| true);
        assert!(!w.active());
        w.try_set(now + Duration::from_millis(100), "ABC", |_| panic!());
        let mut w = PlateWindow::spawn(now);
        w.try_set(now + Duration::from_millis(950), "ABC", |_| panic!());
        assert!(!w.active());
        PlateWindow::default().try_set(now, "ABC", |_| panic!());
    }
    #[test]
    fn readback_required_for_both_directions() {
        let now = Instant::now();
        for remove in [false, true] {
            let e = Edit::new(7, remove, now);
            let (before, after) = if remove { (7, 8) } else { (8, 7) };
            assert_eq!(e.check(&[before], now), Check::Waiting);
            assert_eq!(e.check(&[after], now), Check::Applied);
            assert_eq!(
                e.check(&[before], now + Duration::from_secs(2)),
                Check::Failed
            );
        }
    }
}
