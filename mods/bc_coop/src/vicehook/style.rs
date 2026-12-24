//! Optional exports. Only the wardrobe fiber may run the yielding equip/remove calls.
use super::{Guid, Module, lock, vh};
use std::ffi::c_char;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub(super) struct Worn {
    item: u32,
    category: u32,
    key: [u8; 12],
    has_key: u32,
}

pub(super) struct StyleApi {
    pub register: Option<extern "C" fn(Module, extern "C" fn())>,
    pub worn: Option<extern "C" fn(Guid, *mut Worn, i32) -> i32>,
    pub equip: Option<extern "C" fn(Guid, *const u8) -> i32>,
    pub remove: Option<extern "C" fn(Guid, u32) -> i32>,
    pub parts: Option<extern "C" fn(Guid, *mut u32, i32) -> i32>,
    pub fits: Option<extern "C" fn(Guid, u32) -> i32>,
    pub add: Option<extern "C" fn(Guid, u32) -> i32>,
    pub uninstall: Option<extern "C" fn(Guid, u32) -> i32>,
    pub plate: Option<extern "C" fn(Guid, *mut c_char, i32) -> i32>,
    pub set_plate: Option<extern "C" fn(Guid, *const c_char) -> i32>,
}

pub(crate) fn plate(car: Guid) -> Option<String> {
    let mut buf = [0u8; 9];
    if (vh()?.style.plate?)(car, buf.as_mut_ptr().cast(), 9) == 0 {
        return None;
    }
    let text = std::str::from_utf8(&buf[..buf.iter().position(|b| *b == 0)?]).ok()?;
    coop_net::valid_plate(text).then(|| text.to_owned())
}

pub(crate) fn set_plate(car: Guid, text: &str) -> bool {
    let Some(write) = vh().and_then(|v| v.style.set_plate) else {
        return false;
    };
    if !coop_net::valid_plate(text) {
        return false;
    }
    let mut buf = [0u8; 9];
    buf[..text.len()].copy_from_slice(text.as_bytes());
    write(car, buf.as_ptr().cast()) != 0
}

pub(crate) fn parts(car: Guid) -> Option<Vec<u32>> {
    let mut buf = [0; 192];
    let n = (vh()?.style.parts?)(car, buf.as_mut_ptr(), 192);
    let mut ids = buf.get(..usize::try_from(n).ok()?)?.to_vec();
    ids.retain(|id| *id != 0);
    ids.sort_unstable();
    ids.dedup();
    Some(ids)
}

pub(crate) fn install(car: Guid, id: u32) -> bool {
    let Some(api) = vh().map(|v| &v.style) else {
        return false;
    };
    api.fits.is_some_and(|f| f(car, id) == 1) && api.add.is_some_and(|f| f(car, id) != 0)
}

pub(crate) fn uninstall(car: Guid, id: u32) -> bool {
    vh().and_then(|v| v.style.uninstall)
        .is_some_and(|f| f(car, id) != 0)
}

pub(crate) fn worn(ped: Guid) -> Option<Vec<[u8; 12]>> {
    let mut buf = [Worn::default(); 64];
    let n = (vh()?.style.worn?)(ped, buf.as_mut_ptr(), 64);
    let mut keys: Vec<_> = buf
        .get(..usize::try_from(n).ok()?)?
        .iter()
        .filter(|w| {
            w.has_key == 1 && w.item != 0 && w.key[..4] == w.item.to_le_bytes() && w.key[11] == 255
        })
        .map(|w| w.key)
        .collect();
    keys.sort_unstable();
    keys.dedup();
    Some(keys)
}

// A single pending operation, replaced/cancelled by the main fiber. Never
// retain a borrow of mod state or a mutex guard over an SDK yield.
struct Job {
    ped: Guid,
    key: [u8; 12],
    remove: bool,
    at: Instant,
}
static NEXT: Mutex<Option<Job>> = Mutex::new(None);
static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
use std::sync::atomic::Ordering::Relaxed;

pub(crate) fn dressing() -> bool {
    BUSY.load(Relaxed) || lock(&NEXT).is_some()
}

pub(crate) fn queue(ped: Guid, key: [u8; 12], remove: bool) -> bool {
    if BUSY.load(Relaxed)
        || !vh().is_some_and(|v| v.style.register.is_some() && v.style.equip.is_some())
    {
        return false;
    }
    // An idle install never starts a second script. Registration is supported
    // on any thread. ViceHook unregisters both fibers together on unload.
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    let Some(register) = vh().and_then(|v| v.style.register) else {
        return false;
    };
    REGISTERED.call_once(|| register(super::MODULE.load(Relaxed) as Module, wardrobe));
    let mut pending = lock(&NEXT);
    if pending.is_some() {
        return false;
    }
    *pending = Some(Job {
        ped,
        key,
        remove,
        at: Instant::now(),
    });
    true
}
pub(crate) fn cancel() {
    *lock(&NEXT) = None;
}

pub(super) extern "C" fn wardrobe() {
    let Some(v) = vh() else { return };
    loop {
        let job = lock(&NEXT).take();
        let delay = if let Some(j) = job {
            if j.at.elapsed() < Duration::from_millis(400) {
                BUSY.store(true, Relaxed);
                if j.remove {
                    if let Some(f) = v.style.remove {
                        f(
                            j.ped,
                            u32::from_le_bytes([j.key[0], j.key[1], j.key[2], j.key[3]]),
                        );
                    }
                } else if let Some(f) = v.style.equip {
                    f(j.ped, j.key.as_ptr());
                }
                BUSY.store(false, Relaxed);
            }
            0
        } else {
            100
        };
        (v.script_wait)(delay);
    }
}
