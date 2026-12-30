//! Protocol 11 wearable items only. No inventory, player or save writes.
use crate::vicehook as vh;
use larp_mod_api::{Guid, Mod};
use std::time::{Duration, Instant};
#[cfg(all(windows, target_arch = "x86_64"))]
mod engine;
#[cfg(all(windows, target_arch = "x86_64"))]
use engine::Engine;
#[cfg(all(windows, target_arch = "x86_64"))]
thread_local! {static GAME:std::cell::Cell<Option<Engine>>=const{std::cell::Cell::new(None)};}
type Key = [u8; 12];
pub(crate) const EQUIP: u64 = 0x33e80177b03da5b6;
fn item(k: &Key) -> u32 {
    u32::from_le_bytes(k[..4].try_into().unwrap())
}
pub fn initialize(m: &Mod, base: Option<usize>) {
    #[cfg(all(windows, target_arch = "x86_64"))]
    GAME.set(if !vh::active() && m.native_exists(EQUIP) {
        base.and_then(Engine::checked)
    } else {
        None
    });
    m.log(&format!("B&C outfit provider: {}", provider()));
}
pub fn available() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if GAME.get().is_some() {
        return true;
    }
    vh::style_available()
}
pub fn provider() -> &'static str {
    if vh::style_available() {
        "ViceHook"
    } else if available() {
        "Built-in 1.0.2.1"
    } else {
        "Unavailable"
    }
}
pub fn worn(ped: Guid) -> Option<Vec<Key>> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some(game) = GAME.get() {
        return game.worn(ped);
    }
    vh::worn(ped)
}
/// Explicit solo diagnostics. Rebuild against the actual body without
/// requesting assets, equipping anything, or exporting identifiers.
pub fn inspect(ped: Guid) -> String {
    let Some(keys) = worn(ped) else {
        return "Read refused".into();
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some(game) = GAME.get() {
        let verified = keys.iter().filter(|k| game.accepts(ped, **k)).count();
        return format!("{verified}/{} keys rebuilt", keys.len());
    }
    format!("{} item keys", keys.len())
}
trait Backend {
    fn accepts(&self, ped: Guid, k: Key) -> bool;
    fn resident(&self, k: Key) -> bool;
    fn request(&self, k: Key) -> bool;
    fn change(&self, ped: Guid, k: Key, remove: bool) -> bool;
    fn snapshot(&self, ped: Guid) -> Option<Vec<Key>>;
}
#[cfg(all(windows, target_arch = "x86_64"))]
impl Backend for (Engine, &Mod) {
    fn accepts(&self, p: Guid, k: Key) -> bool {
        self.0.accepts(p, k)
    }
    fn resident(&self, k: Key) -> bool {
        self.0.resident(k)
    }
    fn request(&self, k: Key) -> bool {
        self.0.request(k)
    }
    fn snapshot(&self, p: Guid) -> Option<Vec<Key>> {
        self.0.worn(p)
    }
    fn change(&self, p: Guid, k: Key, remove: bool) -> bool {
        if remove {
            return self.0.remove(p, item(&k));
        }
        let lo = u64::from_le_bytes(k[..8].try_into().unwrap());
        let hi = u32::from_le_bytes(k[8..].try_into().unwrap());
        self.1
            .call(
                EQUIP,
                &larp_mod_api::Args::new().guid(p).u64(lo).uint(hi).uint(1),
            )
            .is_some()
    }
}
#[derive(Clone, Copy)]
struct Job {
    ped: Guid,
    key: Key,
    remove: bool,
    verify: bool,
    deadline: Instant,
    next: Instant,
}
#[derive(Default)]
pub struct Queue {
    job: Option<Job>,
    pub confirmed: Option<Key>,
    pub failures: u32,
    pub verified: u32,
}
impl Queue {
    pub fn cancel(&mut self) {
        self.job = None;
        self.confirmed = None;
        vh::cancel()
    }
    pub fn submit(&mut self, m: &Mod, ped: Guid, k: Key, remove: bool, now: Instant) -> bool {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if let Some(game) = GAME.get() {
            return self.begin(&(game, m), ped, k, remove, now);
        }
        vh::queue(ped, k, remove)
    }
    pub fn pending(&self) -> bool {
        self.job.is_some()
    }
    pub fn busy(&mut self, m: &Mod, ped: Guid, now: Instant) -> bool {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if let Some(game) = GAME.get() {
            return self.advance(&(game, m), ped, now);
        }
        vh::dressing()
    }
    fn begin(&mut self, b: &impl Backend, ped: Guid, key: Key, remove: bool, now: Instant) -> bool {
        if self.job.is_some() || !ped.is_some() || item(&key) == 0 || key[11] != 255 {
            return false;
        }
        // Count a refused item against this snapshot's retry budget too.
        if !remove && (!b.accepts(ped, key) || (!b.resident(key) && !b.request(key))) {
            self.failures += 1;
            return true;
        }
        self.job = Some(Job {
            ped,
            key,
            remove,
            verify: false,
            deadline: now + Duration::from_secs(6),
            next: now,
        });
        true
    }
    fn advance(&mut self, b: &impl Backend, ped: Guid, now: Instant) -> bool {
        let Some(mut j) = self.job.take() else {
            return false;
        };
        if j.ped != ped || now >= j.deadline {
            self.failures += 1;
            return true;
        }
        if now >= j.next {
            j.next = now + Duration::from_millis(50);
            if j.verify {
                if let Some(worn) = b.snapshot(ped) {
                    let done = if j.remove {
                        !worn.iter().any(|k| item(k) == item(&j.key))
                    } else {
                        worn.contains(&j.key)
                    };
                    if done {
                        if !j.remove {
                            self.confirmed = Some(j.key);
                        }
                        self.verified += 1;
                        return true;
                    }
                }
            } else if j.remove || b.resident(j.key) {
                // Re-read after streaming. Never remove a replacement with the same item ID.
                let Some(worn) = b.snapshot(ped) else {
                    self.failures += 1;
                    return true;
                };
                if worn.contains(&j.key) != j.remove {
                    return true;
                }
                if !b.change(ped, j.key, j.remove) {
                    self.failures += 1;
                    return true;
                }
                j.verify = true;
                j.deadline = now + Duration::from_secs(1);
            }
        }
        self.job = Some(j);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    #[derive(Default)]
    struct Mock {
        reject: Cell<bool>,
        loaded: Cell<bool>,
        requested: Cell<u32>,
        edits: Cell<u32>,
        seen: RefCell<Vec<Key>>,
    }
    impl Backend for Mock {
        fn accepts(&self, _: Guid, _: Key) -> bool {
            !self.reject.get()
        }
        fn resident(&self, _: Key) -> bool {
            self.loaded.get()
        }
        fn request(&self, _: Key) -> bool {
            self.requested.set(self.requested.get() + 1);
            true
        }
        fn change(&self, _: Guid, _: Key, _: bool) -> bool {
            self.edits.set(self.edits.get() + 1);
            true
        }
        fn snapshot(&self, _: Guid) -> Option<Vec<Key>> {
            Some(self.seen.borrow().clone())
        }
    }
    const P: Guid = Guid { low: 11, high: 21 };
    const KEY: Key = [42, 0, 0, 0, 4, 1, 2, 3, 0, 0, 15, 255];
    #[test]
    fn stream_once_then_confirm_exact_key() {
        let b = Mock::default();
        let t = Instant::now();
        let mut q = Queue::default();
        assert!(q.begin(&b, P, KEY, false, t));
        assert!(!q.begin(&b, P, KEY, false, t));
        for _ in 0..8 {
            assert!(q.advance(&b, P, t))
        }
        assert_eq!((b.requested.get(), b.edits.get()), (1, 0));
        b.loaded.set(true);
        q.advance(&b, P, t + Duration::from_millis(50));
        assert_eq!(b.edits.get(), 1);
        assert!(q.confirmed.is_none());
        let mut variant = KEY;
        variant[4] += 1;
        b.seen.replace(vec![variant]);
        q.advance(&b, P, t + Duration::from_millis(110));
        assert!(q.pending());
        b.seen.replace(vec![KEY]);
        q.advance(&b, P, t + Duration::from_millis(190));
        assert_eq!(q.confirmed, Some(KEY));
        assert!(!q.pending());
        assert_eq!((q.verified, b.edits.get()), (1, 1));
    }
    #[test]
    fn invalid_keys_cancellation_and_expiry_do_not_write() {
        let b = Mock::default();
        let t = Instant::now();
        let mut q = Queue::default();
        assert!(!q.begin(&b, P, [0; 12], false, t));
        assert!(!q.begin(&b, Guid::NONE, KEY, false, t));
        b.reject.set(true);
        q.begin(&b, P, KEY, false, t);
        assert!(!q.pending());
        assert_eq!(b.requested.get(), 0);
        b.reject.set(false);
        q.begin(&b, P, KEY, false, t);
        q.cancel();
        assert!(!q.advance(&b, P, t));
        q.begin(&b, P, KEY, false, t);
        q.advance(&b, Guid::NONE, t);
        q.begin(&b, P, KEY, false, t);
        b.loaded.set(true);
        q.advance(&b, P, t + Duration::from_secs(6));
        assert_eq!((q.failures, b.edits.get()), (3, 0));
    }
    #[test]
    fn removal_rechecks_exact_key_and_waits_for_disappearance() {
        let b = Mock::default();
        let t = Instant::now();
        let mut q = Queue::default();
        let mut variant = KEY;
        variant[4] += 1;
        b.seen.replace(vec![variant]);
        q.begin(&b, P, KEY, true, t);
        q.advance(&b, P, t);
        assert_eq!(b.edits.get(), 0);
        b.seen.replace(vec![KEY]);
        q.begin(&b, P, KEY, true, t);
        q.advance(&b, P, t);
        assert_eq!(b.edits.get(), 1);
        b.seen.replace(vec![]);
        q.advance(&b, P, t + Duration::from_millis(60));
        assert_eq!(q.verified, 1);
        assert_eq!(q.confirmed, None);
        assert_eq!(b.requested.get(), 0);
    }
    #[test]
    fn equip_timeout_is_bounded() {
        let b = Mock::default();
        let t = Instant::now();
        let mut q = Queue::default();
        b.loaded.set(true);
        q.begin(&b, P, KEY, false, t);
        q.advance(&b, P, t);
        q.advance(&b, P, t + Duration::from_secs(1));
        assert_eq!((q.failures, q.verified, b.edits.get()), (1, 0, 1));
        assert!(!q.pending());
    }
}
