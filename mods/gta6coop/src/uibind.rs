//! Research: the game's own UI data objects (docs/phone-in-phone.md, Test 13).
//!
//! A phone app's screen links its elements to fields of a named object a
//! script registers (`_REGISTER_OBJECT`), and the script tells the screen
//! of a change by passing the field's address to
//! `_EVENTS_UI_NOTIFY_FIELD_CHANGED`. The picture app's object is
//! `UiTextureDisplayOnly` (registered by `gamemodes`): `_textureDisplayTxd`
//! (i64) at +0x28 and `_textureDisplayTxn` (i32) at +0x30.
//!
//! Test 13 found `UiTextureDisplayOnly` is never registered in play, but
//! Weather's `UiWeatherApp` is, the moment the Weather tile opens (and is
//! let go when it closes). It has picture fields of the kind the screen's
//! `TiledTextureId` takes, the same name64 key VISE files our pictures
//! under: `_currentIconTiledTextureId` (i64) at +0x30. So the picture
//! app's image is bound to that field, and the mod writes our picture's
//! key there and announces it as the game's script does.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::debug::dlog;
use crate::glass::readable;
use crate::vicehook;

const REGISTER_OBJECT: u64 = 0xa6f1_6282_0ac1_73a1;
const REGISTER_TYPE: u64 = 0x5af1_636d_a00f_3260;
const NOTIFY: u64 = 0x635b_9dbe_c306_df1d;
const NOTIFY_BY_HASH: u64 = 0x329e_e9ee_5730_da8c;
const UNREGISTER_OBJECT: u64 = 0x74ec_2c52_5d39_9f5c;
/// Natives scripts call every frame, tried in order: the first ViceHook
/// lets the mod watch runs its watcher on the script thread while scripts
/// run, where they announce fields. (Test 18 asked with an old hash for
/// `GET_GAME_TIMER` and was refused.)
/// The lock's take reads the game's TLS array here (`mov rax, gs:[0x58]`
/// in the file, a call to larp's helper in memory).
const TLS_READ_AT: usize = 0x4B52;
/// The game TLS block's current-allocator pointer.
const ALLOCATOR_AT: usize = 0x1470;

const EVERY_FRAME: [(u64, &str); 3] = [
    (larp_mod_api::natives::GET_GAME_TIMER, "GET_GAME_TIMER"),
    (larp_mod_api::natives::PLAYER_PED_ID, "PLAYER_PED_ID"),
    (larp_mod_api::natives::GET_ID_OF_THIS_THREAD, "GET_ID_OF_THIS_THREAD"),
];

/// A picture waiting to be put in a field and announced from the script
/// thread: the field's address (0 = none) and the key.
static PENDING_AT: AtomicUsize = AtomicUsize::new(0);
static PENDING_KEY: AtomicU64 = AtomicU64::new(0);
/// The pending announce leaves the field as it is (Test 21: is it the
/// announce that freezes, or the screen taking our picture?).
static PENDING_DRY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// When the last announce was queued (ms), for the watchdog's report.
static QUEUED_AT: AtomicU64 = AtomicU64::new(0);
/// The handler's pieces, checked on the mod's tick: lock, take, changed,
/// release (0 = not checked yet).
static PIECES: [AtomicUsize; 4] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];
/// Announcements made on the script thread.
static ANNOUNCED: AtomicU64 = AtomicU64::new(0);

/// Runs on the script thread after a script's `GET_GAME_TIMER`. Test 17
/// took the UI lock on ViceHook's tick and the game froze (the lock is per
/// thread and another thread held it then); scripts take it here safely.
extern "C" fn on_timer(_id: u64, _args: *const u64, _argc: i32, _ret: *const u64) {
    if SCRIPT_THREAD.load(Ordering::Relaxed) == 0 {
        SCRIPT_THREAD.store(game_thread_id().unwrap_or(u64::MAX), Ordering::Relaxed);
        UI_OWNER.store(ui_owner().unwrap_or(u64::MAX), Ordering::Relaxed);
    }
    // Test 24: back on the script thread (Test 22 hung here in the change
    // itself; Test 23 showed other threads lack the game's allocator). The
    // watchdog reads this thread's stack if an announce doesn't come back.
    announce_from_here();
    send_from_here();
    make_from_here();
    swap_from_here();
    register_as_settings_from_here();
    announce_ours_from_here();
    coop_from_here();
    app_known_from_here();
    // Test 56: the script a registration made from here belongs to.
    let script = game_tls_field(QUEUE_FIELD)
        .and_then(|t| word(t as usize + 8))
        .and_then(|t| word(t as usize + 0x348))
        .map_or(u64::MAX, |id| id & 0xffff_ffff);
    TIMER_SCRIPT.store(script, Ordering::Relaxed);
}

/// Test 51: the live Settings object's handle slot + 1 (0 = nothing asked):
/// row 0 of Ringtone takes row 1's `_uniqueId` (row +0x10), announced, to
/// see whether a row's text follows it.
static SWAP_SLOT: AtomicUsize = AtomicUsize::new(0);
static SWAP_NOTE: Mutex<String> = Mutex::new(String::new());
/// Test 52: our own VISE picture's key (0 = none yet): when set, row 0
/// takes it instead of row 1's id, so a native tile shows our picture.
static OUR_PICTURE: AtomicU64 = AtomicU64::new(0);

/// Test 52: the key of a picture VISE serves (name64 of its name).
pub fn set_our_picture(key: u64) {
    OUR_PICTURE.store(key, Ordering::Release);
}

/// Test 51: rows 0 and 1 of Ringtone, through Settings +0x88 (wrapper) →
/// +0x8 (list, items from +0x28) → item +0x8 (row).
fn ringtone_rows(settings: u64) -> Option<(usize, usize)> {
    let wrapper = word(settings as usize + 0x88)?;
    let list = word(wrapper as usize + 8)?;
    let row = |k: usize| word(list as usize + 0x28 + k * 8).and_then(|item| word(item as usize + 8)).map(|r| r as usize);
    Some((row(0)?, row(1)?))
}

fn swap_from_here() {
    let slot = SWAP_SLOT.load(Ordering::Acquire);
    if slot == 0 || game_allocator().is_none() {
        return;
    }
    let p: [usize; 4] = std::array::from_fn(|i| PIECES[i].load(Ordering::Acquire));
    if p.contains(&0) || !readable(p[0], 0x20) {
        return;
    }
    // SAFETY: checked readable.
    if unsafe { std::ptr::read_volatile(p[0] as *const u64) } != LOCK_FREE {
        return;
    }
    if SWAP_SLOT.compare_exchange(slot, 0, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return;
    }
    let note = (|| {
        let table = handle_table().ok_or("no handle table")?;
        let settings = handle_object(table, slot - 1).ok_or("the handle is empty")?;
        let (r0, r1) = ringtone_rows(settings).ok_or("no rows")?;
        if !readable(r0, 0x20) || !readable(r1, 0x20) {
            return Err("rows unreadable");
        }
        // SAFETY: both rows checked readable; the write is a plain u64 field
        // (no reference, so no barrier), on the script thread, announced
        // under the UI lock like a script's own change.
        unsafe {
            let was = std::ptr::read_unaligned((r0 + 0x10) as *const u64);
            let ours = OUR_PICTURE.load(Ordering::Acquire);
            let new = if ours != 0 { ours } else { std::ptr::read_unaligned((r1 + 0x10) as *const u64) };
            std::ptr::write_unaligned((r0 + 0x10) as *mut u64, new);
            let take = std::mem::transmute::<usize, PieceFn>(p[1]);
            let changed = std::mem::transmute::<usize, PieceFn>(p[2]);
            let release = std::mem::transmute::<usize, PieceFn>(p[3]);
            take(p[0]);
            changed(r0 + 0x10);
            release(p[0]);
            let whose = if ours != 0 { "our picture's".to_string() } else { format!("row 1 {r1:#x}'s") };
            Ok(format!("row 0 {r0:#x} +0x10: {was:#018x} → {new:#018x} ({whose}), announced"))
        }
    })();
    *SWAP_NOTE.lock().unwrap_or_else(PoisonError::into_inner) = match note {
        Ok(n) => n,
        Err(e) => format!("not done: {e}"),
    };
}

/// Test 46: `0x5369240(class, 0)`, the runtime's "new object of this
/// class" (size class+0x70 plus 8, from the thread's heap; word 0 = class).
const NEW_OBJECT_RVA: usize = 0x0536_9240;
const NEW_OBJECT_START: [u8; 12] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x48];
/// Test 46: `0x59d4340(type hash, &object)`, what `_REGISTER_OBJECT` calls:
/// a UI binding holding the object by a GC handle (which keeps it alive).
const REGISTER_RVA: usize = 0x059D_4340;
/// Test 58: `0x51a42f0(element class, count)`, the runtime's "new list"
/// (list type image+0xabc4750, items from +0x28).
const NEW_LIST_RVA: usize = 0x051A_42F0;
const NEW_LIST_START: [u8; 9] = [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x48];
type NewListFn = unsafe extern "win64" fn(usize, u32) -> usize;
const REGISTER_START: [u8; 11] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x70];
/// Test 46: the hash ours is registered under: joaat("UiCoopApp"), which no
/// screen reads, so the real Settings binding is left alone. Type hashes
/// are joaat of the class name as written (`UiSettingsApp` → 0x5068e3d9,
/// `UiWeatherApp` → 0x09d92f7e), so a screen bound to `UiCoopApp` would
/// look ours up by this.
pub const COOP_APP: u32 = joaat_kept("UiCoopApp");

type NewObjectFn = unsafe extern "win64" fn(usize, usize) -> usize;
type RegisterFn = unsafe extern "win64" fn(u32, *const usize);

/// Test 46: the class to make one of (0 = nothing asked), and the result:
/// the handle slot ours sits in (`usize::MAX` = not yet / failed).
static MAKE_CLASS: AtomicU64 = AtomicU64::new(0);
static MADE_SLOT: AtomicUsize = AtomicUsize::new(usize::MAX);
static MADE_NOTE: Mutex<String> = Mutex::new(String::new());
/// Test 54: when our object was first seen made (ms, 0 = not yet).
static MADE_SEEN_AT: AtomicU64 = AtomicU64::new(0);
/// Test 54: our object's handle slot + 1, for the script thread to
/// announce its +0x88 once the Co-op screen is open (0 = nothing asked).
static ANNOUNCE_OURS: AtomicUsize = AtomicUsize::new(0);
static ANNOUNCE_NOTE: Mutex<String> = Mutex::new(String::new());
static ANNOUNCED_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Test 54: announces our object's wallpaper field, as a script does when
/// it sets one, so a screen already bound to it reads it again.
/// Test 55: our object's handle slot + 1 (0 = nothing asked): registered
/// again, under `UiSettingsApp`'s own name, once Settings is closed, so the
/// Co-op screen (Wallpaper's, bound to `UiSettingsApp._wallpapers`) reads it.
static REGISTER_AS_SETTINGS: AtomicUsize = AtomicUsize::new(0);
static REGISTER_NOTE: Mutex<String> = Mutex::new(String::new());

fn register_as_settings_from_here() {
    let slot = REGISTER_AS_SETTINGS.swap(0, Ordering::AcqRel);
    if slot == 0 {
        return;
    }
    let Some(base) = crate::vicehook::game_base() else { return };
    let note = match handle_table().and_then(|t| handle_object(t, slot - 1)) {
        Some(ours) => {
            let at = ours as usize;
            // SAFETY: the game's own registration (checked by its start
            // bytes when ours was made), on the script thread, for an
            // object of UiSettingsApp's class.
            unsafe {
                let register = std::mem::transmute::<usize, RegisterFn>(base + REGISTER_RVA);
                register(SETTINGS_APP, &at);
            }
            let wrapper = word(at + WALLPAPERS_AT).unwrap_or(0) as usize;
            let list = word(wrapper + 8).unwrap_or(0) as usize;
            format!(
                "registered ours {ours:#x} as UiSettingsApp ({SETTINGS_APP:#x}); +0x88 = wrapper {wrapper:#x}: {}; list {list:#x}: {}",
                dump(wrapper as u64, 0x20),
                dump(list as u64, 0x40)
            )
        }
        None => "not done: our handle is empty".into(),
    };
    *REGISTER_NOTE.lock().unwrap_or_else(PoisonError::into_inner) = note;
}

fn announce_ours_from_here() {
    let slot = ANNOUNCE_OURS.load(Ordering::Acquire);
    if slot == 0 || game_allocator().is_none() {
        return;
    }
    let p: [usize; 4] = std::array::from_fn(|i| PIECES[i].load(Ordering::Acquire));
    if p.contains(&0) || !readable(p[0], 0x20) {
        return;
    }
    // SAFETY: checked readable.
    if unsafe { std::ptr::read_volatile(p[0] as *const u64) } != LOCK_FREE {
        return;
    }
    if ANNOUNCE_OURS.compare_exchange(slot, 0, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return;
    }
    let note = match handle_table().and_then(|t| handle_object(t, slot - 1)) {
        Some(ours) => {
            let at = ours as usize + WALLPAPERS_AT;
            // SAFETY: the pieces are the game's own take/changed/release,
            // called on the script thread with the lock free, as Test 51.
            unsafe {
                let take = std::mem::transmute::<usize, PieceFn>(p[1]);
                let changed = std::mem::transmute::<usize, PieceFn>(p[2]);
                let release = std::mem::transmute::<usize, PieceFn>(p[3]);
                take(p[0]);
                changed(at);
                // Test 59: what Settings announces as it builds a list: the
                // wrapper and list words, and each row's id (+0x10) and
                // flags (+0x1a), as Test 48 caught them.
                let mut n = 1;
                if let Some(w) = word(at).map(|w| w as usize)
                    && readable(w, 0x20)
                    && let Some(l) = word(w + 8).map(|l| l as usize)
                    && readable(l, 0x28)
                {
                    for a in [w + 8, w + 0x10, l + 8] {
                        changed(a);
                        n += 1;
                    }
                    let count = (word(l + 8).unwrap_or(0) & 0xffff) as usize;
                    for k in 0..count.min(64) {
                        if let Some(row) = word(l + 0x28 + k * 8).and_then(|item| word(item as usize + 8)).map(|r| r as usize)
                            && readable(row, 0x20)
                        {
                            changed(row + 0x10);
                            changed(row + 0x1a);
                            n += 2;
                        }
                    }
                }
                release(p[0]);
                ANNOUNCED_COUNT.store(n, Ordering::Relaxed);
            }
            format!("announced ours {ours:#x} +0x88 (= {:x?}) and {} more fields (Test 59)", word(at), ANNOUNCED_COUNT.load(Ordering::Relaxed) - 1)
        }
        None => "not done: our handle is empty".into(),
    };
    *ANNOUNCE_NOTE.lock().unwrap_or_else(PoisonError::into_inner) = note;
}

/// Test 56: the UI's binding map (`_REGISTER_OBJECT`'s): +0 the number of
/// 16-slot groups (u32), +8 the groups. A group is 0x190 bytes: 16 control
/// bytes (top bit set = empty), then 16 entries of 0x18: key u32 at +0x10,
/// value at +0x18 (the binding + 8). The binding holds the object's GC
/// handle at +0x4c8 and its owning script's id at +0x4cc.
const BINDING_MAP: usize = 0x9e2_4948;

/// Test 56: what the map holds for `key`: (binding, owner script, object).
fn binding_of(key: u32) -> Option<(u64, u32, Option<u64>)> {
    let base = crate::vicehook::game_base()?;
    let groups = word(base + BINDING_MAP)? as u32 as usize;
    let at = word(base + BINDING_MAP + 8)? as usize;
    if groups == 0 || groups > 0x1000 || !readable(at, groups * 0x190) {
        return None;
    }
    for g in 0..groups {
        let group = at + g * 0x190;
        for slot in 0..16 {
            // SAFETY: the whole table was checked readable.
            let control = unsafe { std::ptr::read_volatile((group + slot) as *const u8) };
            if control & 0x80 != 0 {
                continue;
            }
            let entry = group + 0x10 + slot * 0x18;
            // SAFETY: as above.
            if unsafe { std::ptr::read_volatile(entry as *const u32) } != key {
                continue;
            }
            let binding = word(entry + 8)?.wrapping_sub(8);
            if !readable(binding as usize, 0x4d8) {
                return Some((binding, 0, None));
            }
            let handle = word(binding as usize + 0x4c8)?;
            let owner = (word(binding as usize + 0x4c8)? >> 32) as u32;
            let index = ((handle as u32) >> 4) & 0x00ff_ffff;
            let object = handle_table().and_then(|t| handle_object(t, index as usize));
            return Some((binding, owner, object));
        }
    }
    None
}

/// Test 56: the id of the script running now (TLS+0x1478 → [+8] → +0x348),
/// as a registration made from here would record it.
static TIMER_SCRIPT: AtomicU64 = AtomicU64::new(0);

/// Test 53: what was shared, for the log.
static SHARED_NOTE: Mutex<String> = Mutex::new(String::new());
/// Test 53: the live Settings object's handle slot + 1 (0 = none): ours
/// takes its +0x88 (the wallpaper list's wrapper) before it is registered.
static MAKE_SHARE_FROM: AtomicUsize = AtomicUsize::new(0);
/// The field of `UiSettingsApp` the Wallpaper screen's grid reads
/// (`_wallpapers`): Test 49's chain, Test 51's picture.
const WALLPAPERS_AT: usize = 0x88;

/// Test 46: asks the script thread to make an object of `class` and
/// register it under `COOP_APP`. Checks this build's code first.
fn make_object(class: u64) -> Result<(), String> {
    let base = vicehook::game_base().ok_or("no game base")?;
    bytes_at(base + NEW_OBJECT_RVA, &NEW_OBJECT_START).map_err(|e| format!("new object: {e}"))?;
    bytes_at(base + REGISTER_RVA, &REGISTER_START).map_err(|e| format!("register: {e}"))?;
    MAKE_CLASS.store(class, Ordering::Release);
    Ok(())
}

fn make_from_here() {
    let class = MAKE_CLASS.load(Ordering::Acquire);
    if class == 0 || game_allocator().is_none() || MAKE_CLASS.compare_exchange(class, 0, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return;
    }
    let Some(base) = vicehook::game_base() else { return };
    // SAFETY: both functions' first bytes were checked; this is a game
    // script thread with its heap (TLS+0x1470), as the game's own callers
    // are. The new object is only on our stack until it is registered, and
    // nothing allocates in between, so the collector can't lose it.
    let (object, slot) = unsafe {
        let new = std::mem::transmute::<usize, NewObjectFn>(base + NEW_OBJECT_RVA);
        // Test 58: a wallpaper list of our own, filled from Settings' (which
        // Settings empties when it closes, Test 57). The list and its
        // wrapper are made first and ours last, so nothing allocates after
        // ours; each is checked still in place after the next allocation.
        let share = MAKE_SHARE_FROM.load(Ordering::Acquire);
        let mut own: Option<(usize, usize, usize)> = None; // (list, wrapper, count)
        let mut own_note = String::from("no own list");
        if share != 0
            && bytes_at(base + NEW_LIST_RVA, &NEW_LIST_START).is_ok()
            && let Some(t) = handle_table()
            && let Some(settings) = handle_object(t, share - 1)
            && let Some(wrapper) = word(settings as usize + WALLPAPERS_AT)
            && let Some(list) = word(wrapper as usize + 8)
            && let Some(list_type) = word(list as usize)
            && let Some(element) = word(list as usize + 0x20)
            && let Some(wrapper_class) = word(wrapper as usize)
        {
            let count = (word(list as usize + 8).unwrap_or(0) & 0xffff_ffff) as u32;
            let new_list = std::mem::transmute::<usize, NewListFn>(base + NEW_LIST_RVA);
            let l = new_list(element as usize, count);
            let w = if l != 0 { new(wrapper_class as usize, 0) } else { 0 };
            own_note = format!("list {l:#x} ({count} of {element:#x}), wrapper {w:#x}");
            if l != 0 && w != 0 && word(l) == Some(list_type) {
                own = Some((l, w, count as usize));
            }
        }
        let object = new(class as usize, 0);
        if let Some((l, w, _)) = own
            && (word(l).is_none_or(|c| c & 0xffff_ffff_0000_0000 == 0) || word(w).is_none_or(|c| c & 0xffff_ffff_0000_0000 == 0))
        {
            own = None;
            own_note.push_str("; moved by the allocations, not used");
        }
        if object == 0 {
            *MADE_NOTE.lock().unwrap_or_else(PoisonError::into_inner) = "new object gave 0".into();
            return;
        }
        // Test 53: share Settings' wallpaper list. Ours is new (young), so
        // a reference to an older object in it needs no card mark: the
        // collector reads young objects whole.
        let share = MAKE_SHARE_FROM.swap(0, Ordering::AcqRel);
        let mut shared = None;
        let mut copied = 0;
        if share != 0
            && let Some(t) = handle_table()
            && let Some(settings) = handle_object(t, share - 1)
            && let Some(wrapper) = word(settings as usize + WALLPAPERS_AT)
            && readable(object + WALLPAPERS_AT, 8)
        {
            std::ptr::write_unaligned((object + WALLPAPERS_AT) as *mut u64, wrapper);
            shared = Some(wrapper);
            // Test 57: every field of Settings, not only the list: the size
            // is the class's +0x70 (u16) + 8, as `0x5369240` allocates.
            // Ours is young, so its references need no card marks.
            let class = word(object).unwrap_or(0) as usize;
            let size = if readable(class + 0x70, 2) { std::ptr::read_unaligned((class + 0x70) as *const u16) as usize + 8 } else { 0 };
            if size > 8 && size <= 0x1000 && readable(settings as usize, size) && readable(object, size) {
                std::ptr::copy_nonoverlapping((settings as usize + 8) as *const u8, (object + 8) as *mut u8, size - 8);
                copied = size;
            }
            // Test 58: our own list, holding Settings' items, in our own
            // wrapper (Settings' wrapper copied, its list swapped for ours).
            if let Some((l, w, count)) = own
                && let Some(list) = word(wrapper as usize + 8)
                && readable(list as usize + 0x28, count * 8)
                && readable(l + 0x28, count * 8)
                && readable(w, 0x20)
            {
                std::ptr::copy_nonoverlapping((list as usize + 0x28) as *const u8, (l + 0x28) as *mut u8, count * 8);
                std::ptr::copy_nonoverlapping((wrapper as usize + 8) as *const u8, (w + 8) as *mut u8, 0x18);
                std::ptr::write_unaligned((w + 8) as *mut u64, l as u64);
                std::ptr::write_unaligned((object + WALLPAPERS_AT) as *mut u64, w as u64);
                own_note.push_str(&format!("; ours +0x88 = our wrapper: {} list: {}", dump(w as u64, 0x20), dump(l as u64, 0x40)));
            }
        }
        SHARED_NOTE.lock().unwrap_or_else(PoisonError::into_inner).clone_from(&format!("ours +{WALLPAPERS_AT:#x} = {shared:x?} (Settings' wallpaper list); Test 57: copied {copied:#x} bytes of Settings; Test 58: {own_note}"));
        let register = std::mem::transmute::<usize, RegisterFn>(base + REGISTER_RVA);
        let at = object;
        register(COOP_APP, &at);
        // The handle was made just now and nothing has run the collector
        // since: its entry still holds the object's address.
        let slot = handle_table().and_then(|(b, s, used)| {
            (0..used.min(1 << 20)).rev().find(|&i| word(b + i * s).is_some_and(|e| e & 0x00ff_ffff_ffff_ffff == object as u64 && e >> 56 != 0))
        });
        (object, slot)
    };
    MADE_SLOT.store(slot.unwrap_or(usize::MAX - 1), Ordering::Release);
    *MADE_NOTE.lock().unwrap_or_else(PoisonError::into_inner) = format!("made {object:#x} (class {class:#x}), handle slot {slot:x?}: {}", dump(object as u64, 0x40));
}

/// The phone's UI script events (Test 33 caught the home screen's Select
/// sending one): `0x141b96760(dispatcher, channel, &event)`, the dispatcher
/// the global at `DISPATCHER_RVA`. An event is 24 bytes; the phone script
/// reads its hash at +8, and takes any hash but `LaunchFocusedApp` as "open
/// the app with this id".
const SEND_EVENT_RVA: usize = 0x01B9_6760;
const SEND_EVENT_START: [u8; 19] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0x78, 0x01, 0x00, 0x00];
/// `mov rdi, [rip + 0x5203345]` in the Select op's code, which loads the
/// dispatcher from `DISPATCHER_RVA`.
const DISPATCHER_LOAD_RVA: usize = 0x022F_8EF4;
const DISPATCHER_LOAD: [u8; 7] = [0x48, 0x8B, 0x3D, 0x45, 0x33, 0x20, 0x05];
const DISPATCHER_RVA: usize = 0x074F_C240;
/// joaat("CELLPHONE").
pub const CELLPHONE: u32 = 0xC44A_10D7;
/// A tile press's event's first word (from `0x142a52a70`, the Accept input).
const ACCEPT_KIND: u32 = 0xB841_988C;
/// The game TLS field the sender branches on: set, it hands the event to
/// listeners at once; 0 (every tile press), it queues it.
const QUEUE_FIELD: usize = 0x1478;

static EVENT_HASH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static EVENT_SENDER: AtomicUsize = AtomicUsize::new(0);
static EVENT_DISPATCHER: AtomicUsize = AtomicUsize::new(0);
static EVENTS_SENT: AtomicU64 = AtomicU64::new(0);

type SendEventFn = unsafe extern "win64" fn(usize, u32, *const [u32; 6]);

/// Queues a `CELLPHONE` script event carrying `hash`, to be sent on the
/// next game script thread that has the game's allocator. Checks this
/// build's code first.
/// The event sender's address in this build, once its bytes check out.
pub fn phone_event_sender() -> Option<usize> {
    let base = vicehook::game_base()?;
    bytes_at(base + SEND_EVENT_RVA, &SEND_EVENT_START).ok()?;
    Some(base + SEND_EVENT_RVA)
}

pub fn send_phone_event(hash: u32) -> Result<(), String> {
    let base = vicehook::game_base().ok_or("no game base")?;
    bytes_at(base + SEND_EVENT_RVA, &SEND_EVENT_START).map_err(|e| format!("the event sender: {e}"))?;
    bytes_at(base + DISPATCHER_LOAD_RVA, &DISPATCHER_LOAD).map_err(|e| format!("the dispatcher's load: {e}"))?;
    let dispatcher = read_bytes::<8>(base + DISPATCHER_RVA).map(usize::from_le_bytes).ok_or("the dispatcher's global isn't readable")?;
    if dispatcher == 0 || !readable(dispatcher, 0x48) {
        return Err(format!("the dispatcher {dispatcher:#x} isn't readable"));
    }
    EVENT_SENDER.store(base + SEND_EVENT_RVA, Ordering::Release);
    EVENT_DISPATCHER.store(dispatcher, Ordering::Release);
    EVENT_HASH.store(hash, Ordering::Release);
    Ok(())
}

/// How many phone events were sent, and whether one still waits.
pub fn phone_events() -> (u64, bool) {
    (EVENTS_SENT.load(Ordering::Relaxed), EVENT_HASH.load(Ordering::Relaxed) != 0)
}

fn send_from_here() {
    let hash = EVENT_HASH.load(Ordering::Acquire);
    if hash == 0 || game_allocator().is_none() {
        return;
    }
    if EVENT_HASH.compare_exchange(hash, 0, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return;
    }
    let sender = EVENT_SENDER.load(Ordering::Acquire);
    let dispatcher = EVENT_DISPATCHER.load(Ordering::Acquire);
    if sender == 0 || dispatcher == 0 {
        return;
    }
    // Test 36: a tile press's event is [0xb841988c, 0, hash, 0, 0, 0] (the
    // first word the Accept input's kind), and it is sent from threads whose
    // game TLS +0x1478 is 0: the sender then queues it. Ours went out with
    // +0x1478 set (the script thread), down the sender's other path, and the
    // phone never acted on it. So: the same first word, and +0x1478 cleared
    // for the call.
    let event: [u32; 6] = [ACCEPT_KIND, 0, hash, 0, 0, 0];
    let Some(block) = game_tls_block() else { return };
    let field = block + QUEUE_FIELD;
    if !readable(field, 8) {
        return;
    }
    // SAFETY: the sender's bytes and the dispatcher were checked on the
    // tick; it is the game's own (any thread with the game's TLS sends with
    // it, Test 33), and this is a game script thread with its allocator.
    // The TLS field is this thread's own, put back right after.
    unsafe {
        let old = std::ptr::read_volatile(field as *const u64);
        std::ptr::write_volatile(field as *mut u64, 0);
        let send = std::mem::transmute::<usize, SendEventFn>(sender);
        send(dispatcher, CELLPHONE, &event);
        std::ptr::write_volatile(field as *mut u64, old);
    }
    EVENTS_SENT.fetch_add(1, Ordering::Relaxed);
}

static ANNOUNCER_TID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static ANNOUNCER_GAME_ID: AtomicU64 = AtomicU64::new(0);
/// The announcing fiber's stack pointer as the change is called: scripts
/// run as fibers (Test 25), so a parked one is read from memory below it.
static ANNOUNCE_RSP: AtomicUsize = AtomicUsize::new(0);

/// The return addresses below `rsp` (the frames the change called, outer
/// first), as game RVAs or module+offset.
fn frames_below(rsp: usize) -> String {
    let Some(base) = vicehook::game_base() else { return "no game base".into() };
    let region = |a: usize| match crate::glass::region_of(a) {
        Some((b, n, st, pr)) => format!("[{b:#x}+{n:#x} state {st:#x} protect {pr:#x}]"),
        None => "[unknown]".into(),
    };
    let mut out = vec![format!("region at rsp {} below {}", region(rsp), region(rsp - 8))];
    // The callers above rsp, nearest first: whose stack this is.
    let mut above = Vec::new();
    let mut at = rsp;
    while at < rsp + 0x4000 && above.len() < 30 {
        if !readable(at, 8) {
            break;
        }
        // SAFETY: checked readable.
        let v = unsafe { std::ptr::read(at as *const usize) };
        if (base..base + 0x1400_0000).contains(&v) {
            above.push(format!("game+{:#x}@+{:#x}", v - base, at - rsp));
        } else if let Some(m) = crate::glass::module_of(v) {
            above.push(format!("{m}@+{:#x}", at - rsp));
        }
        at += 8;
    }
    out.push(format!("callers above: {}", above.join(" ")));
    out.push("frames below:".into());
    let mut at = rsp;
    while at >= rsp.saturating_sub(0x6000) && out.len() < 63 {
        at -= 8;
        if !readable(at, 8) {
            break;
        }
        // SAFETY: checked readable.
        let v = unsafe { std::ptr::read(at as *const usize) };
        if (base..base + 0x1400_0000).contains(&v) {
            out.push(format!("game+{:#x}@-{:#x}", v - base, rsp - at));
        } else if let Some(m) = crate::glass::module_of(v) {
            out.push(format!("{m}@-{:#x}", rsp - at));
        }
    }
    out.join(" ")
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn OpenThread(access: u32, inherit: i32, id: u32) -> *mut std::ffi::c_void;
    fn SuspendThread(thread: *mut std::ffi::c_void) -> u32;
    fn ResumeThread(thread: *mut std::ffi::c_void) -> u32;
    fn GetThreadContext(thread: *mut std::ffi::c_void, context: *mut Context) -> i32;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    fn AddVectoredExceptionHandler(first: u32, handler: extern "system" fn(*const usize) -> i32) -> *mut std::ffi::c_void;
}

/// x64 `CONTEXT`: 1232 bytes, 16-aligned; only the control registers are
/// asked for and read.
#[repr(C, align(16))]
struct Context {
    bytes: [u8; 1232],
}

/// Where a stuck thread is: its RIP and the return addresses on its stack
/// that point into the game (as RVAs) or into another module.
fn where_is(tid: u32) -> String {
    const SUSPEND_GET_CONTEXT: u32 = 0x0002 | 0x0008;
    const CONTEXT_CONTROL: u32 = 0x0010_0001;
    let Some(base) = vicehook::game_base() else { return "no game base".into() };
    // SAFETY: Win32 calls on a thread of this process; the thread is
    // resumed before the handle is closed, and only its stack is read.
    unsafe {
        let h = OpenThread(SUSPEND_GET_CONTEXT, 0, tid);
        if h.is_null() {
            return format!("thread {tid} can't be opened");
        }
        let mut ctx = Context { bytes: [0; 1232] };
        ctx.bytes[0x30..0x34].copy_from_slice(&CONTEXT_CONTROL.to_le_bytes());
        let mut out;
        if SuspendThread(h) != u32::MAX {
            if GetThreadContext(h, &mut ctx) != 0 {
                let rsp = u64::from_le_bytes(ctx.bytes[0x98..0xa0].try_into().unwrap_or_default()) as usize;
                let rip = u64::from_le_bytes(ctx.bytes[0xf8..0x100].try_into().unwrap_or_default()) as usize;
                let name = |a: usize| {
                    if (base..base + 0x1400_0000).contains(&a) {
                        Some(format!("game+{:#x}", a - base))
                    } else {
                        crate::glass::module_of(a)
                    }
                };
                out = format!("rip {}", name(rip).unwrap_or(format!("{rip:#x}")));
                let mut found = 0;
                for i in 0..4096 {
                    let at = rsp + i * 8;
                    if !readable(at, 8) {
                        break;
                    }
                    let v = std::ptr::read(at as *const usize);
                    if let Some(n) = name(v) {
                        out.push_str(&format!(" <- {n}"));
                        found += 1;
                        if found >= 40 {
                            break;
                        }
                    }
                }
            } else {
                out = "its context can't be read".into();
            }
            ResumeThread(h);
        } else {
            out = "it can't be paused".into();
        }
        CloseHandle(h);
        out
    }
}

/// The game's id of the script thread and of the UI's own thread.
static SCRIPT_THREAD: AtomicU64 = AtomicU64::new(0);
static UI_OWNER: AtomicU64 = AtomicU64::new(0);
/// The UI manager pointer's global (`0x140787a40` returns it) and the
/// game's thread id in a thread's TLS block (`0x144de8620` reads it).
const UI_MANAGER_RVA: usize = 0x09E2_4DA8;
const THREAD_ID_AT: usize = 0x410;

/// Where the lock's take reads the game's TLS array (`gs:[0x58]` in the
/// file): larp swaps that read for a call to its own helper, which returns
/// `gs:[0x58] + 0x70` (slot 14), so the game's block isn't in slot 0 (read
/// from the Test 26 snapshot). The slot's offset, from that helper's bytes.
fn game_tls_slot() -> Option<usize> {
    static SLOT: AtomicUsize = AtomicUsize::new(usize::MAX);
    let known = SLOT.load(Ordering::Relaxed);
    if known != usize::MAX {
        return Some(known);
    }
    let read = vicehook::game_base()? + TLS_READ_AT;
    let code = read_bytes::<9>(read)?;
    let slot = if code == [0x65, 0x48, 0x8b, 0x04, 0x25, 0x58, 0, 0, 0] {
        0
    } else if code[0] == 0xe8 {
        let rel = i32::from_le_bytes(code[1..5].try_into().ok()?);
        let helper = (read as isize + 5 + rel as isize) as usize;
        let h = read_bytes::<17>(helper)?;
        // mov rax, gs:[0x58]; lea rax, [rax + disp32]; ret
        if h[..12] != [0x65, 0x48, 0x8b, 0x04, 0x25, 0x58, 0, 0, 0, 0x48, 0x8d, 0x80] || h[16] != 0xc3 {
            return None;
        }
        u32::from_le_bytes(h[12..16].try_into().ok()?) as usize
    } else {
        return None;
    };
    SLOT.store(slot, Ordering::Relaxed);
    Some(slot)
}

fn read_bytes<const N: usize>(at: usize) -> Option<[u8; N]> {
    // SAFETY: checked readable.
    readable(at, N).then(|| unsafe { std::ptr::read_unaligned(at as *const [u8; N]) })
}

fn game_tls_block() -> Option<usize> {
    let slot = game_tls_slot()?;
    let tls: usize;
    // SAFETY: reads the TEB's ThreadLocalStoragePointer, always present.
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) tls, options(nostack, readonly, preserves_flags)) };
    if tls == 0 || !readable(tls + slot, 8) {
        return None;
    }
    // SAFETY: checked readable.
    let block = unsafe { std::ptr::read((tls + slot) as *const usize) };
    (block != 0 && readable(block, ALLOCATOR_AT + 8)).then_some(block)
}

/// A u64 of this thread's game TLS block at `offset`, if it has one.
pub(crate) fn game_tls_field(offset: usize) -> Option<u64> {
    let block = game_tls_block()?;
    readable(block + offset, 8).then(|| {
        // SAFETY: checked readable.
        unsafe { std::ptr::read((block + offset) as *const u64) }
    })
}

/// The game's current allocator on this thread: the change looks the
/// field up through it and faults without one (Tests 23 and 26).
fn game_allocator() -> Option<usize> {
    let block = game_tls_block()?;
    // SAFETY: checked readable with the block.
    let a = unsafe { std::ptr::read((block + ALLOCATOR_AT) as *const usize) };
    (a != 0).then_some(a)
}

fn game_thread_id() -> Option<u64> {
    let block = game_tls_block()?;
    // SAFETY: checked readable with the block.
    Some(unsafe { std::ptr::read((block + THREAD_ID_AT) as *const u64) })
}

fn ui_owner() -> Option<u64> {
    let g = vicehook::game_base()? + UI_MANAGER_RVA;
    if !readable(g, 8) {
        return None;
    }
    // SAFETY: checked readable.
    let mgr = unsafe { std::ptr::read(g as *const usize) };
    if mgr == 0 || !readable(mgr + 8, 8) {
        return None;
    }
    // SAFETY: checked readable.
    Some(unsafe { std::ptr::read((mgr + 8) as *const u64) })
}

/// One announce from the mod's own thread, if the UI lock is free now.
/// Off the UI's thread the game copies the value and queues the change for
/// the UI to take on its own thread.
/// Runs on the script thread (Test 23 crashed on the mod's own: the game's
/// copy of the value finds the field's allocation with the thread's game
/// allocator, which only game threads have).
fn announce_from_here() {
    let at = PENDING_AT.load(Ordering::Acquire);
    if at == 0 {
        return;
    }
    let p: [usize; 4] = std::array::from_fn(|i| PIECES[i].load(Ordering::Acquire));
    // The lock reads this thread's slot in the game's TLS block: without
    // one, it would crash.
    if p.contains(&0) || !readable(at, 8) || !readable(p[0], 0x20) {
        return;
    }
    // Test 26's snapshot: without the game's allocator the change faults,
    // ViceHook drops the watcher, and the UI lock stays held for good.
    if game_allocator().is_none() {
        NO_ALLOCATOR.fetch_add(1, Ordering::Relaxed);
        return;
    }
    // SAFETY: checked readable.
    let word = unsafe { std::ptr::read_volatile(p[0] as *const u64) };
    LAST_WORD.store(word, Ordering::Relaxed);
    LAST_ME.store(game_thread_id().unwrap_or(u64::MAX), Ordering::Relaxed);
    if word != LOCK_FREE {
        BUSY.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if PENDING_AT.compare_exchange(at, 0, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return;
    }
    // SAFETY: `at` is Weather's live picture field (checked readable), the
    // pieces are this build's (checked against the game file on the tick):
    // the handler's own body.
    unsafe {
        if !PENDING_DRY.load(Ordering::Acquire) {
            std::ptr::write_unaligned(at as *mut u64, PENDING_KEY.load(Ordering::Acquire));
        }
        let take = std::mem::transmute::<usize, PieceFn>(p[1]);
        let changed = std::mem::transmute::<usize, PieceFn>(p[2]);
        let release = std::mem::transmute::<usize, PieceFn>(p[3]);
        // Test 24 noted the thread on every GET_GAME_TIMER, and other
        // threads call it too: only the one announcing is noted now.
        ANNOUNCER_TID.store(GetCurrentThreadId(), Ordering::Relaxed);
        ANNOUNCER_GAME_ID.store(game_thread_id().unwrap_or(u64::MAX), Ordering::Relaxed);
        UI_OWNER.store(ui_owner().unwrap_or(u64::MAX), Ordering::Relaxed);
        step(1);
        take(p[0]);
        let rsp: usize;
        std::arch::asm!("mov {}, rsp", out(reg) rsp, options(nomem, nostack, preserves_flags));
        ANNOUNCE_RSP.store(rsp, Ordering::Relaxed);
        step(2);
        changed(at);
        step(3);
        release(p[0]);
        step(0);
    }
    ANNOUNCED.fetch_add(1, Ordering::Relaxed);
    if PENDING_DRY.load(Ordering::Acquire) {
        DRY_DONE.fetch_add(1, Ordering::Relaxed);
    }
}

/// Dry announces made.
static DRY_DONE: AtomicU64 = AtomicU64::new(0);

/// The UI lock's word when no thread holds it.
const LOCK_FREE: u64 = 0xffff_ffff_0000_0000;
/// Announces skipped because another thread held the lock.
/// Until when (`now_ms`) every UI object the game registers or lets go is
/// logged: which screen a tile opens shows in what comes and goes.
static TRACE_UNTIL: AtomicU64 = AtomicU64::new(0);

/// Logs every UI object registered or let go for the next `ms`.
#[allow(dead_code)] // research tool: logs UI objects the game registers
pub fn trace_objects_for(ms: u64) {
    TRACE_UNTIL.store(now_ms() + ms, Ordering::Relaxed);
}

static NO_ALLOCATOR: AtomicU64 = AtomicU64::new(0);
static BUSY: AtomicU64 = AtomicU64::new(0);
static LAST_WORD: AtomicU64 = AtomicU64::new(0);
static LAST_ME: AtomicU64 = AtomicU64::new(0);
/// Where the announce is: 0 not in it, 1 taking the lock, 2 announcing,
/// 3 letting the lock go; and when it got there (ms since start).
static STEP: AtomicU64 = AtomicU64::new(0);
static STEP_AT: AtomicU64 = AtomicU64::new(0);
static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn now_ms() -> u64 {
    STARTED.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

fn step(n: u64) {
    STEP_AT.store(now_ms(), Ordering::Relaxed);
    STEP.store(n, Ordering::Release);
}

/// Logs where an announce is stuck if one doesn't come back in 2 s (the
/// game freezes then, but this thread still writes the log).
/// What a fault inside our announce looked like (Test 28): code, rip,
/// faulting address, then rax rcx rdx rbx rsi rdi r8 r9.
static FAULT: [AtomicU64; 11] = [const { AtomicU64::new(0) }; 11];
/// Game return addresses (RVAs) on the stack at the fault, nearest first.
static FAULT_STACK: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
static FAULT_FREED: AtomicU64 = AtomicU64::new(0);

/// Sees a fault before ViceHook's guard does. Only on the announcing
/// thread mid-announce: notes it, gives the UI lock back (the code that
/// took it won't run again, and a held lock froze the game in Tests
/// 22-27), and lets the fault go on to ViceHook as before.
extern "system" fn on_fault(pointers: *const usize) -> i32 {
    const CONTINUE_SEARCH: i32 = 0;
    // SAFETY: plain Win32 call.
    let me = unsafe { GetCurrentThreadId() };
    if STEP.load(Ordering::Acquire) == 0 || ANNOUNCER_TID.load(Ordering::Relaxed) != me || pointers.is_null() {
        return CONTINUE_SEARCH;
    }
    // SAFETY: Windows hands the handler valid EXCEPTION_POINTERS.
    unsafe {
        let record = *pointers as *const u8;
        let context = *pointers.add(1) as *const u8;
        let code = std::ptr::read_unaligned(record as *const u32) as u64;
        let params = std::ptr::read_unaligned(record.add(0x18) as *const u32);
        let addr = if params >= 2 { std::ptr::read_unaligned(record.add(0x28) as *const u64) } else { 0 };
        let reg = |at: usize| std::ptr::read_unaligned(context.add(at) as *const u64);
        let values = [code, reg(0xF8), addr, reg(0x78), reg(0x80), reg(0x88), reg(0x90), reg(0xA8), reg(0xB0), reg(0xB8), reg(0xC0)];
        for (slot, v) in FAULT.iter().zip(values) {
            slot.store(v, Ordering::Relaxed);
        }
        if let Some(base) = vicehook::game_base() {
            let rsp = reg(0x98) as usize;
            let mut n = 0;
            let mut at = rsp;
            while at < rsp + 0x1000 && n < FAULT_STACK.len() && readable(at, 8) {
                let v = std::ptr::read(at as *const usize);
                if (base..base + 0x1400_0000).contains(&v) {
                    FAULT_STACK[n].store((v - base) as u64, Ordering::Relaxed);
                    n += 1;
                }
                at += 8;
            }
        }
        let lock = PIECES[0].load(Ordering::Acquire);
        let release = PIECES[3].load(Ordering::Acquire);
        if lock != 0 && release != 0 {
            let release = std::mem::transmute::<usize, PieceFn>(release);
            for _ in 0..4 {
                if std::ptr::read_volatile(lock as *const u64) >> 32 != me as u64 {
                    break;
                }
                release(lock);
                FAULT_FREED.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    step(0);
    CONTINUE_SEARCH
}

fn fault_report() -> Option<String> {
    let v: Vec<u64> = FAULT.iter().map(|f| f.load(Ordering::Relaxed)).collect();
    if v[0] == 0 {
        return None;
    }
    let base = vicehook::game_base().unwrap_or(0) as u64;
    let rip = if base != 0 && (base..base + 0x1400_0000).contains(&v[1]) { format!("game+{:#x}", v[1] - base) } else { format!("{:#x}", v[1]) };
    let stack: Vec<String> = FAULT_STACK.iter().map(|f| f.load(Ordering::Relaxed)).take_while(|&r| r != 0).map(|r| format!("{r:#x}")).collect();
    Some(format!(
        "fault {:#x} at {rip} reading/writing {:#x}; rax {:#x} rcx {:#x} rdx {:#x} rbx {:#x} rsi {:#x} rdi {:#x} r8 {:#x} r9 {:#x}; game frames on the stack: {}; UI lock given back {} time(s)",
        v[0], v[2], v[3], v[4], v[5], v[6], v[7], v[8], v[9], v[10],
        stack.join(" "),
        FAULT_FREED.load(Ordering::Relaxed)
    ))
}

fn start_watchdog() {
    static ON: std::sync::Once = std::sync::Once::new();
    ON.call_once(|| {
        // SAFETY: the handler acts only on the announcing thread mid-announce.
        unsafe { AddVectoredExceptionHandler(1, on_fault) };
        let _ = std::thread::Builder::new().name("uibind-announcer".into()).spawn(|| {
            let mut last = u64::MAX;
            let mut next_report = now_ms() + 1000;
            let mut dumps = 0;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(50));
                if now_ms() < next_report {
                    continue;
                }
                next_report = now_ms() + 1000;
                if let Some(f) = fault_report() {
                    static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                    if !TOLD.swap(true, Ordering::Relaxed) {
                        dlog!(Warn, "uibind", "the announce faulted: {f}");
                    }
                }
                let stuck_for = now_ms().saturating_sub(STEP_AT.load(Ordering::Relaxed));
                let step_now = STEP.load(Ordering::Acquire);
                if step_now != 0 && stuck_for > 2000 && dumps < 3 {
                    dumps += 1;
                    let tid = ANNOUNCER_TID.load(Ordering::Relaxed);
                    dlog!(
                        Warn,
                        "uibind",
                        "announce stuck {stuck_for} ms in step {step_now}; thread {tid} (game id {:#x}, UI's thread {:#x}): {}; the fiber's frames below rsp {:#x} (outer first): {}",
                        ANNOUNCER_GAME_ID.load(Ordering::Relaxed),
                        UI_OWNER.load(Ordering::Relaxed),
                        where_is(tid),
                        ANNOUNCE_RSP.load(Ordering::Relaxed),
                        frames_below(ANNOUNCE_RSP.load(Ordering::Relaxed))
                    );
                }
                let since = now_ms().saturating_sub(QUEUED_AT.load(Ordering::Relaxed));
                let state = (STEP.load(Ordering::Acquire), ANNOUNCED.load(Ordering::Relaxed), BUSY.load(Ordering::Relaxed), PENDING_AT.load(Ordering::Relaxed) != 0);
                let key = state.0 * 1_000_000 + state.1 * 1000 + state.2.min(999);
                if since > 15_000 || (key == last && state.0 == 0 && !state.3) {
                    continue;
                }
                last = key;
                let what = ["not in an announce", "taking the UI lock", "announcing the field", "letting the lock go"][state.0 as usize];
                dlog!(
                    Info,
                    "uibind",
                    "watchdog {since} ms after queueing: {what}; {} announced ({} dry), {} busy-lock waits, one waiting: {} (lock word {:#018x}, this thread {:#x}, script thread {:#x}, UI's thread {:#x})",
                    state.1,
                    DRY_DONE.load(Ordering::Relaxed),
                    state.2,
                    state.3,
                    LAST_WORD.load(Ordering::Relaxed),
                    LAST_ME.load(Ordering::Relaxed),
                    SCRIPT_THREAD.load(Ordering::Relaxed),
                    UI_OWNER.load(Ordering::Relaxed)
                );
            }
        });
    });
}
/// `_currentIconTiledTextureId`'s offset in the script's own field
/// addresses (`ldflda 30`).
const ICON_FIELD: u64 = 0x30;

/// joaat("UiTextureDisplayOnly"), as the script pushes it.
pub const TEXTURE_DISPLAY: u32 = 3_173_891_860;
/// joaat("UiWeatherApp").
pub const WEATHER_APP: u32 = 165_228_414;
/// `UiSettingsApp` (case-sensitive joaat): Test 40 reads its live lists.
pub const SETTINGS_APP: u32 = 1_349_051_353;
/// Test 42: watch the field-changed natives while Settings is up.
const NOTIFY_WATCH: bool = true;
/// How many announcements Test 42 logs.
const NOTIFY_LOGS: u32 = 250;
/// How many times the Settings object is read again while it is up.
const SETTINGS_READS: u32 = 30;

const QUEUE: usize = 1024;

#[derive(Clone, Copy)]
struct Seen {
    native: u64,
    args: [u64; 2],
}

static CALLS: Mutex<VecDeque<Seen>> = Mutex::new(VecDeque::new());

fn calls() -> MutexGuard<'static, VecDeque<Seen>> {
    CALLS.lock().unwrap_or_else(PoisonError::into_inner)
}

extern "C" fn on_call(id: u64, args: *const u64, argc: i32, _ret: *const u64) {
    let mut a = [0u64; 2];
    if !args.is_null() {
        for (i, cell) in a.iter_mut().enumerate().take(argc.clamp(0, 2) as usize) {
            // SAFETY: ViceHook gives `argc` readable cells at `args`.
            *cell = unsafe { *args.add(i) };
        }
    }
    // Test 45: the object is only where the call says while the call lasts
    // (the collector moves it later), so its type pointer and first words
    // are read now, on the script's own thread.
    if id == REGISTER_OBJECT && a[0] as u32 == SETTINGS_APP && a[1] > 0x10000 && readable(a[1] as usize, 0x40) {
        let mut head = [0u64; 8];
        for (i, w) in head.iter_mut().enumerate() {
            // SAFETY: checked readable above.
            *w = unsafe { std::ptr::read_unaligned((a[1] as usize + i * 8) as *const u64) };
        }
        *SETTINGS_HEAD.lock().unwrap_or_else(PoisonError::into_inner) = Some((a[1], head));
        SCRIPT_HEAP.store(game_tls_field(ALLOCATOR_AT).unwrap_or(0), Ordering::Relaxed);
    }
    // Test 48: an announced field in the young space is only there while
    // the call lasts (new rows are made there and moved later), so the
    // 0x200 bytes around it are copied now.
    if id == NOTIFY || id == NOTIFY_BY_HASH {
        let at = if id == NOTIFY { a[0] } else { a[1] } as usize;
        capture_young(at);
    }
    let mut q = calls();
    if q.len() < QUEUE {
        q.push_back(Seen { native: id, args: a });
    }
}

/// Test 48: young-space fields copied at their announcement: the field's
/// address and 0x100 bytes before and after it.
static YOUNG_COPIES: Mutex<Vec<(usize, Vec<u8>)>> = Mutex::new(Vec::new());
/// Test 48: how many are kept a run (one per 0x200 window).
const YOUNG_COPIES_MAX: usize = 16;
static YOUNG_COPIED: AtomicUsize = AtomicUsize::new(0);

fn capture_young(at: usize) {
    if SETTINGS_HEAD.lock().unwrap_or_else(PoisonError::into_inner).is_none() {
        return;
    }
    let Some(young) = vicehook::game_base().and_then(|b| word(b + YOUNG_AT)) else { return };
    let young = young as usize;
    if at < young + 0x100 || at >= young + 0x20_0000 - 0x100 {
        return;
    }
    let mut copies = YOUNG_COPIES.lock().unwrap_or_else(PoisonError::into_inner);
    if YOUNG_COPIED.load(Ordering::Relaxed) >= YOUNG_COPIES_MAX || copies.iter().any(|(c, _)| at.abs_diff(*c) < 0x200) {
        return;
    }
    YOUNG_COPIED.fetch_add(1, Ordering::Relaxed);
    let mut buf = vec![0u8; 0x200];
    let got = copy_memory(at - 0x100, &mut buf);
    buf.truncate(got);
    // Test 49: a row's announced field sits at +0x10; its class at +0.
    if got >= 0x100 && ROW_CLASS.load(Ordering::Relaxed) == 0 {
        let class = u64::from_le_bytes(buf[0xf0..0xf8].try_into().unwrap_or([0; 8]));
        if (0x18_0000_0000..0x19_0000_0000).contains(&class) {
            ROW_CLASS.store(class, Ordering::Relaxed);
            ROW_CLASS_AT.store(now_ms(), Ordering::Relaxed);
        }
    }
    copies.push((at, buf));
}

/// Test 49: the class word 0x10 before the first announced young field
/// that has one (a Ringtone row's class).
static ROW_CLASS: AtomicU64 = AtomicU64::new(0);
static ROW_CLASS_AT: AtomicU64 = AtomicU64::new(0);

/// Test 49: from `root`, follows heap pointers (0x2_0000_0000 up to
/// 0x3_0000_0000) up to 5 levels and 2000 objects, reading 0x200 bytes of
/// each without faulting, and returns the paths (field offsets) to objects
/// whose word 0 is `class`, up to 6.
fn paths_to_class(root: u64, class: u64) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from([(root, String::new(), 0u32)]);
    let mut out = Vec::new();
    let mut buf = [0u8; 0x200];
    while let Some((at, path, depth)) = queue.pop_front() {
        if seen.len() >= 2000 || out.len() >= 6 {
            break;
        }
        if !seen.insert(at) {
            continue;
        }
        let got = copy_memory(at as usize, &mut buf);
        if got < 8 {
            continue;
        }
        let words: Vec<u64> = buf[..got].as_chunks::<8>().0.iter().map(|w| u64::from_le_bytes(*w)).collect();
        if words[0] == class && at != root {
            out.push(format!("{path} → {at:#x}"));
            continue;
        }
        if depth >= 5 {
            continue;
        }
        for (i, &w) in words.iter().enumerate().skip(1) {
            if (0x2_0000_0000..0x3_0000_0000).contains(&w) && w % 8 == 0 {
                queue.push_back((w, format!("{path}+{:#x}", i * 8), depth + 1));
            }
        }
    }
    out
}

/// Test 48: a copy as lines of four words, offsets from the field.
fn copy_text(at: usize, bytes: &[u8]) -> String {
    bytes
        .as_chunks::<8>()
        .0
        .chunks(4)
        .enumerate()
        .map(|(i, ws)| {
            let off = i as isize * 0x20 - 0x100;
            let words: Vec<String> = ws.iter().map(|w| format!("{:016x}", u64::from_le_bytes(*w))).collect();
            format!("{}{:#05x} (@{:#x}): {}", if off < 0 { "-" } else { "+" }, off.unsigned_abs(), (at as isize + off) as usize, words.join(" "))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Test 45: the Settings object as `_REGISTER_OBJECT` saw it: its address
/// then and its first 0x40 bytes (word 0 is its type).
static SETTINGS_HEAD: Mutex<Option<(u64, [u64; 8])>> = Mutex::new(None);
/// Test 45: the script thread's heap (its TLS+0x1470) at that call.
static SCRIPT_HEAP: AtomicU64 = AtomicU64::new(0);

/// Test 45: the game's collector (larp-image RVAs, from the
/// `_REGISTER_OBJECT` handler at 0x44ccee0 and the handle maker 0x131db20).
/// The young space starts at the word at `YOUNG_AT` and is 2 MB; handles
/// live in a table at heap+`HANDLES`, the heap being TLS+0x1470.
const YOUNG_AT: usize = 0xabc_e178;
const HANDLES: usize = 0x1608;

/// Reads a u64 if readable.
fn word(at: usize) -> Option<u64> {
    // SAFETY: checked readable first.
    (at > 0x10000 && readable(at, 8)).then(|| unsafe { std::ptr::read_unaligned(at as *const u64) })
}

/// Test 45: the handle table: (base, stride, entries in use so far).
fn handle_table() -> Option<(usize, usize, usize)> {
    let heap = match SCRIPT_HEAP.load(Ordering::Relaxed) {
        0 => game_tls_field(ALLOCATOR_AT)?,
        h => h,
    } as usize;
    let t = heap.checked_add(HANDLES)?;
    let base = word(t + 8)? as usize;
    let stride = (word(t + 0x10)? >> 32) as u32 as usize;
    let used = word(t + 0x38)? as u32 as usize;
    ((8..=0x40).contains(&stride) && used > 0).then_some((base, stride, used))
}

/// Test 45: the object behind handle slot `index`, if the slot holds one.
fn handle_object(table: (usize, usize, usize), index: usize) -> Option<u64> {
    let e = word(table.0 + index * table.1)?;
    let o = e & 0x00ff_ffff_ffff_ffff;
    (e >> 56 != 0 && o > 0x10000).then_some(o)
}

/// Jenkins' one-at-a-time hash of `name` as written (UI type and field
/// names hash with case kept, unlike control names).
const fn joaat_kept(name: &str) -> u32 {
    let b = name.as_bytes();
    let mut h: u32 = 0;
    let mut i = 0;
    while i < b.len() {
        h = h.wrapping_add(b[i] as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// Test 47: field names the Settings screens bind, as joaat and as text.
const FIELD_NAMES: [&str; 8] = ["_ringtones", "_uniqueId", "_enabled", "_text", "_rawText", "_toggled", "_notificationVisible", "UiSettingsApp"];

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut std::ffi::c_void;
    fn ReadProcessMemory(process: *mut std::ffi::c_void, at: *const std::ffi::c_void, to: *mut std::ffi::c_void, len: usize, read: *mut usize) -> i32;
}

/// Copies memory at `at` into `to` without faulting if it went away (the
/// game frees and moves memory while a search runs): the bytes copied.
fn copy_memory(at: usize, to: &mut [u8]) -> usize {
    let mut got = 0usize;
    // SAFETY: ReadProcessMemory on our own process checks the source and
    // fails instead of faulting; `to` is a valid buffer of its length.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const _, to.as_mut_ptr().cast(), to.len(), &mut got) };
    if ok == 0 { 0 } else { got }
}

/// Test 47: off. The names aren't in the runtime's memory as joaat or text
/// (2026-12-22: 342 regions, 0x26607000 bytes, no hits).
const NAME_SEARCH: bool = false;

/// Test 47: the search's result, once its thread is done.
static NAMES_FOUND: Mutex<Option<String>> = Mutex::new(None);

/// Test 47: searches the runtime's metadata memory (committed regions from
/// 0x18_0000_0000 to 0x18_4000_0000, at most 1 GB, copied 1 MB at a time on
/// a thread of its own so the game never waits) for each name's case-kept
/// joaat (u32, 4-aligned) and its ASCII text, logging up to 6 hits a needle
/// with the 0x60 bytes around each. (The first try read in place on the
/// game's thread and the game crashed, 2026-12-22.)
fn find_field_names() -> String {
    const CHUNK: usize = 1 << 20;
    const OVERLAP: usize = 64;
    let needles: Vec<(String, Vec<u8>)> = FIELD_NAMES
        .iter()
        .flat_map(|n| [(format!("joaat {n}"), joaat_kept(n).to_le_bytes().to_vec()), (format!("text {n}"), n.as_bytes().to_vec())])
        .collect();
    let mut hits: Vec<Vec<usize>> = vec![Vec::new(); needles.len()];
    let mut buf = vec![0u8; CHUNK + OVERLAP];
    let mut at = 0x18_0000_0000usize;
    let mut read = 0usize;
    let mut regions = 0u32;
    while at < 0x18_4000_0000 && read < 1 << 30 {
        let Some((b, s, state, protect)) = crate::glass::region_of(at) else { break };
        let end = b + s.max(0x1000);
        if state == 0x1000 && protect & 0xEE != 0 && protect & 0x100 == 0 {
            regions += 1;
            let mut from = b;
            while from < end && read < 1 << 30 {
                let len = (end - from).min(CHUNK + OVERLAP);
                let got = copy_memory(from, &mut buf[..len]);
                read += got;
                let mem = &buf[..got];
                for (k, (name, n)) in needles.iter().enumerate() {
                    let aligned = name.starts_with("joaat");
                    let mut i = 0;
                    while hits[k].len() < 6 && i + n.len() <= mem.len() {
                        let Some(p) = mem[i..].windows(n.len()).position(|w| w == n.as_slice()) else { break };
                        let p = i + p;
                        // A hit in the overlap is found again by the next chunk.
                        if p < CHUNK && (!aligned || (from + p) % 4 == 0) {
                            hits[k].push(from + p);
                        }
                        i = p + 1;
                    }
                }
                from += CHUNK;
            }
        }
        at = end;
    }
    let mut out = vec![format!("{regions} regions, {read:#x} bytes read")];
    let mut around = [0u8; 0x60];
    for (k, (name, _)) in needles.iter().enumerate() {
        out.push(format!("{name}: {} hits", hits[k].len()));
        for &h in &hits[k] {
            let from = (h & !0xf).saturating_sub(0x20);
            let got = copy_memory(from, &mut around);
            let words: Vec<String> = around[..got].as_chunks::<8>().0.iter().map(|c| format!("{:016x}", u64::from_le_bytes(*c))).collect();
            out.push(format!("  {h:#x} (from {from:#x}): {}", words.join(" ")));
        }
    }
    out.join("\n")
}

/// Test 45: the handle slots whose object has type word `ty`, up to 8.
fn handles_of_type(table: (usize, usize, usize), ty: u64) -> Vec<(usize, u64)> {
    let (base, stride, used) = table;
    let used = used.min(1 << 20);
    let mut out = Vec::new();
    if !readable(base, used * stride) {
        return out;
    }
    // One VirtualQuery a region, not one an entry.
    let mut ok: Option<(usize, usize)> = None;
    for i in 0..used {
        // SAFETY: the whole table was checked readable.
        let e = unsafe { std::ptr::read_unaligned((base + i * stride) as *const u64) };
        let o = (e & 0x00ff_ffff_ffff_ffff) as usize;
        if e >> 56 == 0 || o < 0x10000 {
            continue;
        }
        let inside = ok.is_some_and(|(b, s)| o >= b && o + 8 <= b + s);
        if !inside {
            if !readable(o, 8) {
                continue;
            }
            ok = crate::glass::region_of(o).map(|(b, s, _, _)| (b, s));
        }
        // SAFETY: inside a region found readable.
        if unsafe { std::ptr::read_unaligned(o as *const u64) } == ty {
            out.push((i, o as u64));
            if out.len() >= 8 {
                break;
            }
        }
    }
    out
}

/// Reads an i32 at `at` if that memory can be read.
fn read_i32(at: u64) -> Option<u32> {
    let at = usize::try_from(at).ok()?;
    // SAFETY: checked readable first.
    (at > 0x10000 && readable(at, 4)).then(|| unsafe { std::ptr::read_unaligned(at as *const u32) })
}

/// `len` bytes at `at`, then (to `depth` levels) 0x60 bytes behind each
/// distinct pointer-looking word in them, each line tagged with its path.
fn deep_dump(at: u64, len: usize, depth: u32) -> String {
    fn walk(at: u64, len: usize, depth: u32, path: &str, seen: &mut HashSet<u64>, out: &mut Vec<String>) {
        if !seen.insert(at) || out.len() > 60 {
            return;
        }
        out.push(format!("{path} @{at:#x}: {}", dump(at, len)));
        if depth == 0 {
            return;
        }
        let Ok(p) = usize::try_from(at) else { return };
        if p < 0x10000 || !readable(p, len) {
            return;
        }
        for i in 0..len / 8 {
            // SAFETY: checked readable above.
            let w = unsafe { std::ptr::read_unaligned((p + i * 8) as *const u64) };
            // Heap and image addresses of this process (canonical, 8-aligned).
            if w > 0x1_0000_0000 && w < 0x7fff_ffff_ffff && w % 8 == 0 && usize::try_from(w).is_ok_and(|q| readable(q, 0x60)) {
                walk(w, 0x60, depth - 1, &format!("{path}+{:#x}", i * 8), seen, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(at, len, depth, "", &mut HashSet::new(), &mut out);
    out.join("\n")
}

/// The row size when `at` starts two rows sharing their second word, a
/// heap pointer (Test 42: 0x20-byte Ringtone rows; Test 43's run: 0x28).
fn row_stride(at: u64) -> Option<usize> {
    let p = usize::try_from(at).ok()?;
    if p < 0x10000 || p % 8 != 0 || !readable(p, 0x80) {
        return None;
    }
    // SAFETY: checked readable.
    let w = |i: usize| unsafe { std::ptr::read_unaligned((p + i * 8) as *const u64) };
    let shared = w(1);
    if !(0x1_0000_0000..0x7ff0_0000_0000).contains(&shared) || w(0) >> 16 != 1 {
        return None;
    }
    [0x18, 0x20, 0x28, 0x30, 0x38, 0x40].into_iter().find(|&s| w(s / 8 + 1) == shared && w(s / 8) >> 16 == 1)
}

/// 0x400 bytes before and after `at`, a row a line, with every distinct
/// image pointer named by module.
fn rows_around(at: u64, stride: usize) -> String {
    let start = at.saturating_sub(0x400 / stride as u64 * stride as u64);
    let mut out = Vec::new();
    let mut named = HashSet::new();
    for line in 0..(0x800 / stride) as u64 {
        let a = start + line * stride as u64;
        let text = dump(a, stride);
        out.push(format!("{:+#06x} @{a:#x}: {text}", a as i64 - at as i64));
        if let Ok(p) = usize::try_from(a)
            && readable(p, stride)
        {
            for i in 0..stride / 8 {
                // SAFETY: checked readable.
                let w = unsafe { std::ptr::read_unaligned((p + i * 8) as *const u64) };
                if w > 0x7ff0_0000_0000 && w < 0x7fff_ffff_ffff && named.insert(w) {
                    out.push(format!("      {w:#x} is {:?}", crate::glass::module_of(w as usize)));
                }
            }
        }
    }
    // The shared pointer, read deeper.
    if let Ok(p) = usize::try_from(at)
        && readable(p, 0x10)
    {
        // SAFETY: checked readable.
        let shared = unsafe { std::ptr::read_unaligned((p + 8) as *const u64) };
        out.push(format!("shared pointer:\n{}", deep_dump(shared, 0x100, 1)));
        // Its fifth word was an image pointer in every script object seen
        // (the type info); name the module that holds it.
        if let Ok(q) = usize::try_from(shared)
            && readable(q, 0x28)
        {
            // SAFETY: checked readable.
            let ty = unsafe { std::ptr::read_unaligned((q + 0x20) as *const u64) };
            out.push(format!("its type info {ty:#x} is in {:?}", crate::glass::module_of(ty as usize)));
        }
    }
    out.join("\n")
}

fn dump(at: u64, len: usize) -> String {
    let Ok(p) = usize::try_from(at) else { return "?".into() };
    if p < 0x10000 || !readable(p, len) {
        return "unreadable".into();
    }
    // SAFETY: checked readable.
    let bytes = unsafe { std::slice::from_raw_parts(p as *const u8, len) };
    bytes.chunks(8).map(|c| c.iter().rev().map(|b| format!("{b:02x}")).collect::<String>()).collect::<Vec<_>>().join(" ")
}

/// `_EVENTS_UI_NOTIFY_FIELD_CHANGED`'s handler in this build. Under VODKA
/// its first five bytes are another mod's hook (a `jmp`, Test 16), so the
/// mod does what the handler does itself, from its three pieces:
///
/// ```text
/// lea  rdi, [rip+..]      ; the UI lock (RVA 0xAAD44E0)
/// call 0x140004b40        ; take it
/// call 0x141517f10        ; the field changed (rcx = field address)
/// jmp  0x144d9dab0        ; let the lock go
/// ```
///
/// Each piece's first bytes, and the handler's own past the hook, are
/// checked against the game file before anything is called.
const NOTIFY_RVA: usize = 0x044C_C9A0;
/// The handler from +6 (past any 5-byte hook): `cmp dword [rcx+10h],0;
/// mov rsi,rcx; js ..; lea rdi,[rip+6607b2ah]`.
const NOTIFY_PAST_HOOK: [u8; 16] =
    [0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x78, 0x28, 0x48, 0x8D, 0x3D, 0x2A, 0x7B, 0x60, 0x06];
/// `movabs rcx, 0x635b9dbec306df1d` at +0x3a (its error path).
const NOTIFY_HASH_LOAD: [u8; 10] = [0x48, 0xB9, 0x1D, 0xDF, 0x06, 0xC3, 0xBE, 0x9D, 0x5B, 0x63];
const UI_LOCK_RVA: usize = 0x0AAD_44E0;
const LOCK_RVA: usize = 0x0000_4B40;
const LOCK_START: [u8; 12] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28];
const CHANGED_RVA: usize = 0x0151_7F10;
const CHANGED_START: [u8; 10] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x89, 0xCE];
const UNLOCK_RVA: usize = 0x04D9_DAB0;
const UNLOCK_START: [u8; 8] = [0x48, 0x8B, 0x01, 0xFF, 0x49, 0x10, 0x75, 0x2A];

type PieceFn = unsafe extern "C" fn(usize);

/// The handler's pieces: (lock, take it, field changed, let it go).
struct Notify {
    lock: usize,
    take: PieceFn,
    changed: PieceFn,
    release: PieceFn,
}

fn bytes_at(at: usize, want: &[u8]) -> Result<(), String> {
    if !readable(at, want.len()) {
        return Err(format!("{at:#x} can't be read"));
    }
    // SAFETY: checked readable.
    let code = unsafe { std::slice::from_raw_parts(at as *const u8, want.len()) };
    if code == want {
        Ok(())
    } else {
        let hex: String = code.iter().map(|b| format!("{b:02x}")).collect();
        Err(format!("{at:#x} isn't this build's (bytes {hex})"))
    }
}

fn notify_pieces() -> Result<Notify, String> {
    let base = vicehook::game_base().ok_or("no game base from ViceHook")?;
    bytes_at(base + NOTIFY_RVA + 6, &NOTIFY_PAST_HOOK).map_err(|e| format!("the handler: {e}"))?;
    bytes_at(base + NOTIFY_RVA + 0x3a, &NOTIFY_HASH_LOAD).map_err(|e| format!("the handler: {e}"))?;
    bytes_at(base + LOCK_RVA, &LOCK_START).map_err(|e| format!("the lock: {e}"))?;
    bytes_at(base + CHANGED_RVA, &CHANGED_START).map_err(|e| format!("the change: {e}"))?;
    bytes_at(base + UNLOCK_RVA, &UNLOCK_START).map_err(|e| format!("the unlock: {e}"))?;
    if !readable(base + UI_LOCK_RVA, 0x20) {
        return Err("the UI lock can't be read".into());
    }
    // SAFETY: each is a plain function of this build taking one argument in
    // rcx (checked above), as the handler calls them.
    unsafe {
        Ok(Notify {
            lock: base + UI_LOCK_RVA,
            take: std::mem::transmute::<usize, PieceFn>(base + LOCK_RVA),
            changed: std::mem::transmute::<usize, PieceFn>(base + CHANGED_RVA),
            release: std::mem::transmute::<usize, PieceFn>(base + UNLOCK_RVA),
        })
    }
}

#[derive(Default)]
pub struct UiBind {
    watching: Option<bool>,
    types_logged: HashSet<(u64, u64)>,
    /// The picture app's object, once registered.
    pub texture_display: Option<u64>,
    /// Weather's object while it is registered.
    weather: Option<u64>,
    /// How far the script's field addresses sit from the object pointer
    /// `_REGISTER_OBJECT` was given (0 or 8), once the script's own
    /// announcements tell.
    shift: Option<u64>,
    /// Offsets of Weather's announcements seen since it was registered.
    offsets: Vec<u64>,
    notes: u32,
    /// Test 40: the Settings app's object and type while registered, the
    /// reads made so far, and the last read (to log only changes).
    settings: Option<(u64, u64)>,
    settings_reads: u32,
    settings_last: String,
    settings_next: u64,
    /// Test 41: type records seen, and how many named a wanted type.
    types_seen: u32,
    types_logged_full: u32,
    /// Test 42: announcements logged, and how often each address came.
    notify_logs: u32,
    notify_seen: std::collections::HashMap<u64, u32>,
    /// Test 43: the row list and the places are logged once.
    rows_dumped: u32,
    places_logged: bool,
    /// Test 44: image pointers already named, and blocks dumped.
    images_named: HashSet<u64>,
    around_dumped: u32,
    /// Test 45: the handle slot holding the live Settings object, once the
    /// table was searched (once per registration).
    live: Option<usize>,
    live_searched: bool,
    /// Test 46: our own object was asked for, and how often it was read.
    made_asked: bool,
    made_reads: u32,
    /// Test 47: the field names were searched for.
    names_searched: bool,
    /// Test 48: young copies logged.
    young_logged: u32,
    /// Test 49: the paths to the rows were logged.
    row_paths_logged: bool,
    /// Test 51: the swap was asked for.
    swap_asked: bool,
    /// Test 55: ours was registered under UiSettingsApp's name.
    registered_as_settings: bool,
    /// Test 61: the class search was started.
    classes_asked: bool,
    /// Test 62: what was last said of APP_KNOWN.
    app_known_said: usize,
    /// Test 56: binding map logs so far, and when the last was.
    map_logs: u32,
    map_logged_at: u64,
}

impl UiBind {
    pub fn tick(&mut self) {
        if self.watching.is_none() {
            let w: Vec<&str> = [
                (REGISTER_OBJECT, "register object"),
                (REGISTER_TYPE, "register type"),
                // The notify natives aren't watched: ViceHook's watch would
                // patch the handler the mod calls (Test 15 found its first
                // bytes changed). Tests 13 and 14 showed Weather's fields
                // sit 8 bytes past the registered pointer.
                (UNREGISTER_OBJECT, "unregister object"),
            ]
                .into_iter()
                // Test 42: the announcements too, to see where the fields
                // the Settings screen shows live. The mod's own announce
                // (Weather's picture path) is off while `TILE_TEST` is on.
                .chain(if NOTIFY_WATCH { vec![(NOTIFY, "field changed"), (NOTIFY_BY_HASH, "field changed by hash")] } else { vec![] })
                .collect::<Vec<_>>()
                .iter()
                .filter(|(id, _)| vicehook::watch_native(*id, on_call))
                .map(|(_, n)| *n)
                .collect();
            // All of them: only a call on a thread with the game's
            // allocator may announce, and which threads call what varies.
            let timer: Vec<&str> = EVERY_FRAME.iter().filter(|(id, _)| vicehook::watch_native(*id, on_timer)).map(|(_, n)| *n).collect();
            let timer = if timer.is_empty() { "none would be watched".to_string() } else { timer.join(", ") };
            dlog!(Info, "uibind", "watching the UI data natives: {}; announcing after: {timer}", w.join(", "));
            self.watching = Some(!w.is_empty());
        }
        let seen: Vec<Seen> = calls().drain(..).collect();
        for s in seen {
            self.take(s);
        }
        self.read_settings();
        // Test 54: 9.5 s after ours was made the Co-op screen is open
        // (the probe opens it ~8.4 s after); announce our field then.
        let seen = MADE_SEEN_AT.load(Ordering::Acquire);
        let slot = MADE_SLOT.load(Ordering::Acquire);
        // Test 55: Settings is closed 6.5 s after ours (the probe's second
        // EXIT), and the Co-op screen opens 8.5 s after: register between.
        if seen != 0 && slot != usize::MAX && !self.registered_as_settings && now_ms() >= seen + 7300 {
            self.registered_as_settings = true;
            REGISTER_AS_SETTINGS.store(slot + 1, Ordering::Release);
            dlog!(Info, "uibind", "Test 55: asked the script thread to register ours as UiSettingsApp");
        }
        let note = std::mem::take(&mut *REGISTER_NOTE.lock().unwrap_or_else(PoisonError::into_inner));
        if !note.is_empty() {
            dlog!(Info, "uibind", "Test 55: {note}");
        }
        if seen != 0 && slot != usize::MAX && now_ms() >= seen + 9500 && MADE_SEEN_AT.swap(0, Ordering::AcqRel) != 0 {
            ANNOUNCE_OURS.store(slot + 1, Ordering::Release);
            dlog!(Info, "uibind", "Test 54: asked the script thread to announce our +0x88");
        }
        // Test 56: once a second while ours exists, what the binding map
        // holds for UiSettingsApp and UiCoopApp.
        if slot != usize::MAX && now_ms() >= self.map_logged_at + 1000 && self.map_logs < 25 {
            self.map_logged_at = now_ms();
            self.map_logs += 1;
            let ours = handle_table().and_then(|t| handle_object(t, slot));
            dlog!(
                Info,
                "uibind",
                "Test 56: map UiSettingsApp {:x?} UiCoopApp {:x?}; ours {ours:x?}; timer script {:#x}",
                binding_of(SETTINGS_APP),
                binding_of(COOP_APP),
                TIMER_SCRIPT.load(Ordering::Relaxed)
            );
        }
        let note = std::mem::take(&mut *ANNOUNCE_NOTE.lock().unwrap_or_else(PoisonError::into_inner));
        if !note.is_empty() {
            dlog!(Info, "uibind", "Test 54: {note}");
        }
        // Test 61: the class search (started once VISE's picture is in)
        // and the Co-op screen's outcome.
        if OUR_PICTURE.load(Ordering::Acquire) != 0 && !self.classes_asked {
            self.classes_asked = true;
            start_class_search();
        }
        let known = APP_KNOWN.load(Ordering::Relaxed);
        if known != 0 && known != self.app_known_said {
            self.app_known_said = known;
            dlog!(Info, "uibind", "Test 62: the UI {} the app class now", if known == 2 { "knows" } else { "doesn't know" });
        }
        if let Some(text) = CLASS_SEARCH.lock().unwrap_or_else(PoisonError::into_inner).take() {
            dlog!(Info, "uibind", "Test 61: classes: {text}");
        }
        let note = std::mem::take(&mut *COOP_NOTE.lock().unwrap_or_else(PoisonError::into_inner));
        if !note.is_empty() {
            dlog!(Info, "uibind", "Test 61: {note}");
        }
        // Test 51: the swap's outcome, once.
        let swap = std::mem::take(&mut *SWAP_NOTE.lock().unwrap_or_else(PoisonError::into_inner));
        if !swap.is_empty() {
            dlog!(Info, "uibind", "Test 51: {swap}");
        }
        // Test 48: the young-space copies made at announcements.
        let copies: Vec<(usize, Vec<u8>)> = std::mem::take(&mut *YOUNG_COPIES.lock().unwrap_or_else(PoisonError::into_inner));
        for (at, bytes) in copies {
            self.young_logged += 1;
            dlog!(Info, "uibind", "Test 48: young field {at:#x} as announced ({}):\n{}", self.young_logged, copy_text(at, &bytes));
        }
        // Test 47: the search runs on its own thread and may take a while.
        if let Some(text) = NAMES_FOUND.lock().unwrap_or_else(PoisonError::into_inner).take() {
            dlog!(Info, "uibind", "Test 47: field names in the runtime's memory {text}");
        }
    }

    /// Test 40: while `UiSettingsApp` is registered, reads it (and what its
    /// pointers lead to) every second, logging each time it changed.
    fn read_settings(&mut self) {
        let Some((object, ty)) = self.settings else { return };
        let now = now_ms();
        if self.settings_reads >= SETTINGS_READS || now < self.settings_next {
            return;
        }
        self.settings_next = now + 1000;
        // Test 45: the object moves after registering; find it again
        // through the collector's handle table (its type word stays).
        if !self.live_searched {
            self.live_searched = true;
            let head = *SETTINGS_HEAD.lock().unwrap_or_else(PoisonError::into_inner);
            let young = vicehook::game_base().and_then(|b| word(b + YOUNG_AT));
            let table = handle_table();
            let in_young = young.map(|y| object >= y && object < y + 0x20_0000);
            dlog!(
                Info,
                "uibind",
                "Test 45: registered at {object:#x}; young space {young:x?} (holds it: {in_young:?}); handle table {table:x?}; heap {:x?}; at the call it read {head:x?}; now it reads {}",
                (SCRIPT_HEAP.load(Ordering::Relaxed), game_tls_field(ALLOCATOR_AT)),
                dump(object, 0x40)
            );
            if let (Some(t), Some((_, h))) = (table, head) {
                let found = handles_of_type(t, h[0]);
                dlog!(Info, "uibind", "Test 45: handles whose object has type {:#x}: {found:x?}", h[0]);
                self.live = found.first().map(|&(i, _)| i);
                for &(i, o) in found.iter().take(2) {
                    dlog!(Info, "uibind", "Test 45: handle slot {i:#x}, object {o:#x}:\n{}", deep_dump(o, 0x100, 2));
                }
            }
        }
        // Test 47: where the field names live, once per run.
        if NAME_SEARCH && !self.names_searched && self.live.is_some() {
            self.names_searched = true;
            let _ = std::thread::Builder::new().name("uibind-names".into()).spawn(|| {
                let t = now_ms();
                let text = find_field_names();
                *NAMES_FOUND.lock().unwrap_or_else(PoisonError::into_inner) = Some(format!("({} ms):\n{text}", now_ms() - t));
            });
        }
        // Test 49: once a row's class is known, the path from Settings to it.
        let row_class = ROW_CLASS.load(Ordering::Relaxed);
        if row_class != 0 && !self.row_paths_logged && now_ms() >= ROW_CLASS_AT.load(Ordering::Relaxed) + 3000 && let (Some(i), Some(t)) = (self.live, handle_table()) && let Some(o) = handle_object(t, i) {
            self.row_paths_logged = true;
            let t0 = now_ms();
            let paths = paths_to_class(o, row_class);
            dlog!(Info, "uibind", "Test 49: from Settings {o:#x} to rows of class {row_class:#x} ({} ms): {paths:?}", now_ms() - t0);
            // Test 50: the chain Settings +0x88 → wrapper +0x8 → list
            // (items from +0x28) → item +0x8 → row, and the classes'
            // metadata tables (+0x28 of a class), to see where row text is.
            let wrapper = word(o as usize + 0x88);
            let list = wrapper.and_then(|w| word(w as usize + 8));
            let items: Vec<u64> = list.map(|l| (0..3).filter_map(|k| word(l as usize + 0x28 + k * 8)).collect()).unwrap_or_default();
            let mut text = vec![format!("wrapper {wrapper:x?}: {}", wrapper.map(|w| dump(w, 0x40)).unwrap_or_default())];
            text.push(format!("list {list:x?}: {}", list.map(|l| dump(l, 0x80)).unwrap_or_default()));
            for (k, &it) in items.iter().enumerate() {
                text.push(format!("item {k} {it:#x}: {}", dump(it, 0x60)));
                if let Some(row) = word(it as usize + 8) {
                    text.push(format!("  row {row:#x}:\n{}", deep_dump(row, 0x40, 1)));
                }
            }
            for (name, class) in [("row", Some(row_class)), ("item", items.first().and_then(|&i| word(i as usize))), ("wrapper", wrapper.and_then(|w| word(w as usize)))] {
                if let Some(c) = class {
                    text.push(format!("{name} class {c:#x}: {}", dump(c, 0x80)));
                    if let Some(t) = word(c as usize + 0x28) {
                        text.push(format!("  its +0x28 table {t:#x}: {}", dump(t, 0x100)));
                    }
                }
            }
            dlog!(Info, "uibind", "Test 50: the Ringtone chain:\n{}", text.join("\n"));
        }
        // Test 51: 6 s after the rows came, swap row 0's id (the probe takes
        // pictures before and after).
        if row_class != 0 && !self.swap_asked && now_ms() >= ROW_CLASS_AT.load(Ordering::Relaxed) + 6000 && let Some(i) = self.live {
            self.swap_asked = true;
            if PIECES[0].load(Ordering::Acquire) == 0 {
                match notify_pieces() {
                    Ok(n) => {
                        PIECES[1].store(n.take as usize, Ordering::Release);
                        PIECES[2].store(n.changed as usize, Ordering::Release);
                        PIECES[3].store(n.release as usize, Ordering::Release);
                        PIECES[0].store(n.lock, Ordering::Release);
                    }
                    Err(e) => dlog!(Warn, "uibind", "Test 51: no announce pieces: {e}"),
                }
            }
            SWAP_SLOT.store(i + 1, Ordering::Release);
            dlog!(Info, "uibind", "Test 51: asked the script thread to swap row 0's id");
        }
        // Test 46: make one of the same class ourselves, once, and follow it.
        // Test 53: only once the Wallpaper rows exist (3 s after the swap),
        // so ours can share Settings' wallpaper list (+0x88).
        if !self.made_asked && let Some(i) = self.live && row_class != 0 && now_ms() >= ROW_CLASS_AT.load(Ordering::Relaxed) + 9000 {
            self.made_asked = true;
            MAKE_SHARE_FROM.store(i + 1, Ordering::Release);
            let head = *SETTINGS_HEAD.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((_, h)) = head {
                dlog!(Info, "uibind", "Test 46: asking the script thread for a new object of class {:#x}: {:?}", h[0], make_object(h[0]));
            }
        }
        let slot = MADE_SLOT.load(Ordering::Acquire);
        if slot != usize::MAX && self.made_reads < 6 {
            self.made_reads += 1;
            if self.made_reads == 1 {
                dlog!(Info, "uibind", "Test 46: {}", MADE_NOTE.lock().unwrap_or_else(PoisonError::into_inner));
                dlog!(Info, "uibind", "Test 53: {} — registered as UiCoopApp ({COOP_APP:#x})", SHARED_NOTE.lock().unwrap_or_else(PoisonError::into_inner));
            }
            let ours = handle_table().and_then(|t| handle_object(t, slot));
            dlog!(
                Info,
                "uibind",
                "Test 46: ours, read {}: slot {slot:#x} → {ours:x?}: {}",
                self.made_reads,
                ours.map(|o| dump(o, 0x40)).unwrap_or_default()
            );
            dlog!(Info, "uibind", "Test 54: ours +0x88 = {:x?}", ours.and_then(|o| word(o as usize + WALLPAPERS_AT)));
            if self.made_reads == 1 {
                MADE_SEEN_AT.store(now_ms(), Ordering::Release);
            }
        }
        let object = match (self.live, handle_table()) {
            (Some(i), Some(t)) => handle_object(t, i).unwrap_or(object),
            _ => object,
        };
        let text = deep_dump(object, 0x400, 2);
        if text != self.settings_last {
            self.settings_reads += 1;
            dlog!(Info, "uibind", "Test 40: UiSettingsApp {object:#x} (type {ty:#x}), read {}:\n{text}", self.settings_reads);
            self.settings_last = text;
        }
    }

    fn take(&mut self, s: Seen) {
        if now_ms() < TRACE_UNTIL.load(Ordering::Relaxed) {
            match s.native {
                REGISTER_OBJECT => dlog!(
                    Info,
                    "uibind",
                    "tile test: object registered: type {:?} object {:#x}: {}",
                    read_i32(s.args[0]).map(|t| format!("{t:#x}")),
                    s.args[1],
                    dump(s.args[1], 0x40)
                ),
                UNREGISTER_OBJECT => dlog!(Info, "uibind", "tile test: object let go: {:#x}", s.args[0]),
                _ => {}
            }
        }
        match s.native {
            REGISTER_OBJECT => {
                // The type comes as its hash (not a pointer), as Weather's
                // check below reads it.
                if s.args[0] as u32 == SETTINGS_APP {
                    dlog!(Info, "uibind", "Test 40: UiSettingsApp registered: object {:#x}", s.args[1]);
                    self.settings = Some((s.args[1], s.args[0]));
                    self.live = None;
                    self.live_searched = false;
                    self.settings_reads = 0;
                    self.settings_last.clear();
                    self.settings_next = 0;
                }
                // arg 0 is the type's hash; arg 1 is the object.
                if s.args[0] as u32 == WEATHER_APP {
                    dlog!(Info, "uibind", "UiWeatherApp registered at {:#x}", s.args[1]);
                    self.weather = Some(s.args[1]);
                    self.offsets.clear();
                    self.shift = Some(8);
                }
                let ty = read_i32(s.args[0]);
                let key = (u64::from(ty.unwrap_or(0)), s.args[0] & 0xffff_ffff);
                let ours = ty == Some(TEXTURE_DISPLAY);
                if ours {
                    self.texture_display = Some(s.args[1]);
                }
                if ours || ty == Some(WEATHER_APP) || (self.types_logged.len() < 120 && self.types_logged.insert(key)) {
                    let name = match ty {
                        Some(TEXTURE_DISPLAY) => " = UiTextureDisplayOnly",
                        Some(WEATHER_APP) => " = UiWeatherApp",
                        _ => "",
                    };
                    dlog!(Info, "uibind", "register object: type arg {:#x} (reads {:?}{name}) object {:#x}: {}", s.args[0], ty.map(|t| format!("{t:#x}")), s.args[1], dump(s.args[1], 0x40));
                }
            }
            REGISTER_TYPE => {
                // Test 41: the type records of Settings and Weather (whose
                // field offsets are known), found by their hashes inside.
                self.types_seen += 1;
                let text = deep_dump(s.args[0], 0x18, 3);
                let wanted = ["5068e3d9", "09d92c7e"].iter().any(|h| text.contains(h));
                if wanted && self.types_logged_full < 6 {
                    self.types_logged_full += 1;
                    dlog!(Info, "uibind", "Test 41: type record {} at {:#x} names Settings or Weather:\n{text}", self.types_seen, s.args[0]);
                }
                if self.types_seen == 1 || self.types_seen.is_multiple_of(25) {
                    dlog!(Info, "uibind", "Test 41: type record {} at {:#x}:\n{}", self.types_seen, s.args[0], deep_dump(s.args[0], 0x18, 2));
                }
                if now_ms() > 30_000 {
                    dlog!(Info, "uibind", "Test 62: a type registered late ({}): {:#x}:\n{}", self.types_seen, s.args[0], deep_dump(s.args[0], 0x18, 2));
                }
                if self.notes < 40 {
                    self.notes += 1;
                    dlog!(Debug, "uibind", "register type: {:#x} (reads {:?})", s.args[0], read_i32(s.args[0]).map(|t| format!("{t:#x}")));
                }
            }
            UNREGISTER_OBJECT => {
                if self.settings.is_some_and(|(o, _)| o == s.args[0]) {
                    dlog!(Info, "uibind", "Test 40: UiSettingsApp let go");
                    self.settings = None;
                }
                if self.weather == Some(s.args[0]) {
                    dlog!(Info, "uibind", "UiWeatherApp let go (announcements at {})", self.offsets_text());
                    self.weather = None;
                    PENDING_AT.store(0, Ordering::Release);
                }
            }
            NOTIFY | NOTIFY_BY_HASH if NOTIFY_WATCH && self.settings.is_some() && self.notify_logs < NOTIFY_LOGS => {
                let (hash, at) = if s.native == NOTIFY { (None, s.args[0]) } else { (Some(s.args[0] as u32), s.args[1]) };
                // Each address twice at most: Test 42's first run was used up
                // by one object announced every frame.
                let n = self.notify_seen.entry(at).or_insert(0);
                *n += 1;
                if *n > 2 {
                    return;
                }
                self.notify_logs += 1;
                let object = self.settings.map_or(0, |(o, _)| o);
                // Test 43: once each, the list the rows sit in. Test 42 saw
                // the Ringtone rows as 0x20-byte records whose second word,
                // a pointer, is the same in every row.
                if self.rows_dumped < 3
                    && let Some(stride) = row_stride(at)
                {
                    self.rows_dumped += 1;
                    dlog!(Info, "uibind", "Test 43: rows of {stride:#x} around {at:#x}:\n{}", rows_around(at, stride));
                }
                // Test 44: name the module of every image pointer the
                // announced fields hold, without needing the rows to move.
                if let Ok(p) = usize::try_from(at)
                    && p % 4 == 0
                    && readable(p, 0x60)
                {
                    for i in 0..12 {
                        // SAFETY: checked readable.
                        let w = unsafe { std::ptr::read_unaligned((p + i * 8) as *const u64) };
                        if w > 0x7ff0_0000_0000 && w < 0x7fff_ffff_ffff && self.images_named.len() < 40 && self.images_named.insert(w) {
                            dlog!(Info, "uibind", "Test 44: {w:#x} (in a field at {at:#x}) is {:?}", crate::glass::module_of(w as usize));
                        }
                    }
                }
                if self.around_dumped < 2 && at >> 24 != object >> 24 {
                    self.around_dumped += 1;
                    dlog!(Info, "uibind", "Test 44: around {at:#x}:\n{}", rows_around(at & !7, 0x20));
                }
                if !self.places_logged {
                    self.places_logged = true;
                    dlog!(Info, "uibind", "Test 43: the registered object {object:#x} is in region {:x?}", crate::glass::region_of(object as usize));
                }
                let place = if at >= object && at < object + 0x1000 { format!("Settings object +{:#x}", at - object) } else { "elsewhere".into() };
                dlog!(
                    Info,
                    "uibind",
                    "Test 42: field changed{} at {at:#x} ({place}):\n{}",
                    hash.map(|h| format!(" (hash {h:#x})")).unwrap_or_default(),
                    deep_dump(at, 0x40, 2)
                );
            }
            NOTIFY_BY_HASH => {
                if let Some(o) = self.weather
                    && s.args[1] >= o
                    && s.args[1] < o + 0x100
                    && self.notes < 80
                {
                    self.notes += 1;
                    dlog!(Info, "uibind", "UiWeatherApp field announced by hash {:#x} at +{:#x}", s.args[0] as u32, s.args[1] - o);
                }
            }
            NOTIFY => {
                if let Some(o) = self.weather
                    && s.args[0] >= o
                    && s.args[0] < o + 0x100
                {
                    let off = s.args[0] - o;
                    if self.notes < 60 {
                        self.notes += 1;
                        let val = usize::try_from(s.args[0]).ok().filter(|&a| readable(a, 8)).map(|a| unsafe {
                            // SAFETY: checked readable.
                            std::ptr::read_unaligned(a as *const u64)
                        });
                        dlog!(Info, "uibind", "Weather's script announced +{off:#x} (holds {:#018x})", val.unwrap_or(0));
                    }
                    if !self.offsets.contains(&off) {
                        self.offsets.push(off);
                        self.decide_shift();
                    }
                }
                if let Some(o) = self.texture_display
                    && s.args[0] >= o
                    && s.args[0] < o + 0x80
                {
                    dlog!(Info, "uibind", "a script changed UiTextureDisplayOnly +{:#x}: {}", s.args[0] - o, dump(o, 0x40));
                }
            }
            _ => {}
        }
    }

    fn offsets_text(&self) -> String {
        let mut o = self.offsets.clone();
        o.sort_unstable();
        o.iter().map(|v| format!("+{v:#x}")).collect::<Vec<_>>().join(" ")
    }

    /// Weather's fields start at +0x28 (an i32 at +0x28 and one at +0x2c);
    /// with the object pointer 8 bytes before the fields' base they are
    /// announced from +0x30 and +0x34.
    fn decide_shift(&mut self) {
        if self.shift.is_some() {
            return;
        }
        let has = |v: u64| self.offsets.contains(&v);
        let shift = if has(0x28) || has(0x2c) {
            Some(0)
        } else if has(0x34) {
            Some(8)
        } else {
            None
        };
        if let Some(sh) = shift {
            dlog!(Info, "uibind", "Weather's fields are announced at {} so they sit +{sh} from the object", self.offsets_text());
            self.shift = Some(sh);
        }
    }

    /// Weather's object is registered (the Weather tile is open).
    pub fn weather_open(&self) -> bool {
        self.weather.is_some()
    }

    /// The address of Weather's current-icon picture field, once known.
    fn icon_field(&self) -> Option<usize> {
        let at = usize::try_from(self.weather? + self.shift? + ICON_FIELD).ok()?;
        readable(at, 8).then_some(at)
    }

    /// What Weather's current-icon field holds.
    pub fn icon(&self) -> Option<u64> {
        // SAFETY: checked readable.
        self.icon_field().map(|at| unsafe { std::ptr::read_unaligned(at as *const u64) })
    }

    /// The Settings app's UI object is registered now.
    pub fn settings_up(&self) -> bool {
        self.settings.is_some()
    }

    /// Announces Weather's current-icon field to the screen through the
    /// game's own handler of `_EVENTS_UI_NOTIFY_FIELD_CHANGED`.
    ///
    /// Test 13 called the native through ViceHook's invoker and the game
    /// froze and crashed. Test 14 showed the screen takes a field's value
    /// only from an announcement (the value is copied when announced: our
    /// picture showed a frame, then Weather's queued icon replaced it). The
    /// handler (RVA 0x44CC9A0) takes its own lock and queues the change when
    /// called off the UI's thread, so here it is called directly, with a
    /// call context like the script VM's, from the mod's script fiber.
    pub fn announce_icon(&mut self, key: u64, dry: bool) -> Result<(), String> {
        let at = self.icon_field().ok_or("the field's place isn't known")?;
        if PIECES[0].load(Ordering::Acquire) == 0 {
            let n = notify_pieces()?;
            PIECES[1].store(n.take as usize, Ordering::Release);
            PIECES[2].store(n.changed as usize, Ordering::Release);
            PIECES[3].store(n.release as usize, Ordering::Release);
            PIECES[0].store(n.lock, Ordering::Release);
        }
        start_watchdog();
        PENDING_KEY.store(key, Ordering::Release);
        PENDING_DRY.store(dry, Ordering::Release);
        QUEUED_AT.store(now_ms(), Ordering::Relaxed);
        PENDING_AT.store(at, Ordering::Release);
        Ok(())
    }

    /// Announcements made so far on the script thread.
    pub fn announced(&self) -> String {
        format!(
            "{} announced, {} chances passed over on threads without the game's allocator, {} waits for a busy lock (last lock word {:#018x}, thread {:#x})",
            ANNOUNCED.load(Ordering::Relaxed),
            NO_ALLOCATOR.load(Ordering::Relaxed),
            BUSY.load(Ordering::Relaxed),
            LAST_WORD.load(Ordering::Relaxed),
            LAST_ME.load(Ordering::Relaxed)
        )
    }

    /// Whether a picture is still waiting for the script thread.
    pub fn announce_waiting(&self) -> bool {
        PENDING_AT.load(Ordering::Acquire) != 0
    }

    /// Why the field can't be written yet, for the log.
    pub fn icon_state(&self) -> String {
        match (self.weather, self.shift) {
            (None, _) => "Weather's object isn't registered".into(),
            (Some(_), None) => format!("the field's place isn't known yet (announcements at {})", self.offsets_text()),
            (Some(o), Some(sh)) => format!("object {o:#x}, fields +{sh}"),
        }
    }

}

// ---------------------------------------------------------------------------
// Test 61: the Co-op screen's own list, built with no other app open.
//
// The Co-op app's screen is Settings' Wallpaper screen (the vicerpf pack),
// bound to `UiSettingsApp._wallpapers`. While the Co-op app is open the mod
// registers an object of its own under `UiSettingsApp`, holding a list it
// built itself: rows [class, index<<32 | ROW_TAG, picture id, flags], items
// [class, row, ROW_TAG], a list of items, and a wrapper [class, list,
// count | version<<32, 0] (Tests 49-60). The classes are found by the 64-bit
// name hash each class object holds at +0x10.

/// The 64-bit name hashes (class object +0x10) of the classes the list is
/// made of, as Test 50 read them: the app, the list wrapper, the item, the
/// row.
const CLASS_HASHES: [u64; 4] = [0x05ab_496e_7cfa_5db1, 0x55df_1ebc_096f_a077, 0xf01b_b5a6_24d7_087a, 0x6422_23b8_f79d_8930];
const CLASS_NAMES: [&str; 4] = ["app", "wrapper", "item", "row"];
/// Every class object points at the runtime's common type at +0x20.
const COMMON_TYPE: usize = 0xabc_3cb0;
/// The word every wallpaper item and row carried (Tests 48-50).
const ROW_TAG: u64 = 0x3c92_fe07;
/// Rows' flags word: byte +0x1a = 1 (enabled), as every row read.
const ROW_FLAGS: u64 = 0x1_0000;
/// Register and unregister run under the UI's lock (`UI_LOCK_RVA`, taken
/// by `LOCK_RVA` and let go by `UNLOCK_RVA`) as the natives do; unregister
/// itself is `0x1a1b1c0(&object)`, which drops the binding holding it.
const UNREGISTER_RVA: usize = 0x01a1_b1c0;
const UNREGISTER_START: [u8; 10] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53];
type LockFn = unsafe extern "win64" fn(usize);
type UnregisterFn = unsafe extern "win64" fn(*const usize);

/// The class objects, once found (0 = not yet).
static CLASSES: [AtomicU64; 4] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
/// Every class object found with each name hash: the same name can be on
/// more than one (Test 61), and only one is the UI's.
static CLASS_CANDIDATES: Mutex<[Vec<u64>; 4]> = Mutex::new([Vec::new(), Vec::new(), Vec::new(), Vec::new()]);
/// The UI type manager registration asks about a class (`0x59d44a0`
/// returns the word here; its vtable +0x18 takes the class id, +0x18 of
/// the class object, and answers 0 for a class the UI doesn't know).
const UI_TYPES: usize = 0x9e2_4db0;
type KnowsFn = unsafe extern "win64" fn(usize, u32) -> usize;
/// What `_REGISTER_TYPE` does under the UI lock (Test 62): `0x20f41d0(x)`
/// registers with the UI type manager the class of `x`, a runtime type
/// object or (through `0x133bd70`) any object, so ours stands in for the
/// `typeof(UiSettingsApp)` Settings passes when it starts.
const REGISTER_CLASS_RVA: usize = 0x020f_41d0;
const REGISTER_CLASS_START: [u8; 10] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xCF, 0xE8];
type RegisterClassFn = unsafe extern "win64" fn(usize) -> u8;
static CLASS_SEARCH: Mutex<Option<String>> = Mutex::new(None);
static CLASS_SEARCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// What the script thread is asked: 1 build and register, 2 let go.
static COOP_ASK: AtomicUsize = AtomicUsize::new(0);
/// Our object's handle slot + 1 while it is registered (0 = none).
static COOP_SLOT: AtomicUsize = AtomicUsize::new(0);
static COOP_NOTE: Mutex<String> = Mutex::new(String::new());
/// Rows in the Co-op list.
const COOP_ROWS: usize = 4;

/// Asks for the Co-op screen's object: built and registered (`open`), or
/// unregistered so the name is Settings' again.
pub fn coop_screen(open: bool) {
    if open {
        fill_pieces();
    }
    COOP_ASK.store(if open { 1 } else { 2 }, Ordering::Release);
    dlog!(Info, "uibind", "Test 61: Co-op screen {}", if open { "asked for" } else { "let go" });
}

/// Asks for our list to be announced, field by field, as Settings does as
/// it builds one (Test 59): for a screen already showing ours.
pub fn coop_announce() {
    COOP_ASK.store(3, Ordering::Release);
}

/// The UI lock's take, field-changed and release, for announcing.
fn fill_pieces() {
    if PIECES[0].load(Ordering::Acquire) != 0 {
        return;
    }
    match notify_pieces() {
        Ok(n) => {
            PIECES[1].store(n.take as usize, Ordering::Release);
            PIECES[2].store(n.changed as usize, Ordering::Release);
            PIECES[3].store(n.release as usize, Ordering::Release);
            PIECES[0].store(n.lock, Ordering::Release);
        }
        Err(e) => dlog!(Warn, "uibind", "no announce pieces: {e}"),
    }
}

/// Searches the runtime's class objects for `CLASS_HASHES`, on a thread of
/// its own (a long search on the game's thread is fatal, Test 47).
fn find_classes(base: usize) -> String {
    const CHUNK: usize = 1 << 20;
    let mut buf = vec![0u8; CHUNK];
    let mut at = 0x18_0000_0000usize;
    let mut read = 0usize;
    let common = (base + COMMON_TYPE) as u64;
    while at < 0x18_1000_0000 {
        let Some((b, s, state, protect)) = crate::glass::region_of(at) else { break };
        let end = b + s.max(0x1000);
        if state == 0x1000 && protect & 0xEE != 0 && protect & 0x100 == 0 {
            let mut from = b;
            while from < end {
                let got = copy_memory(from, &mut buf[..(end - from).min(CHUNK)]);
                read += got;
                let words = buf[..got].as_chunks::<8>().0;
                for (i, w) in words.iter().enumerate() {
                    let v = u64::from_le_bytes(*w);
                    let Some(k) = CLASS_HASHES.iter().position(|&h| h == v) else { continue };
                    // A class object: [0, flags, name hash, id, parent],
                    // the parent being the common type or another class
                    // (UiSettingsApp's is a class: Test 61).
                    let parent = if i + 2 < words.len() { u64::from_le_bytes(words[i + 2]) } else { 0 };
                    if i >= 2 && u64::from_le_bytes(words[i - 2]) == 0 && (parent == common || (0x18_0000_0000..0x19_0000_0000).contains(&parent)) {
                        let class = (from + (i - 2) * 8) as u64;
                        let mut all = CLASS_CANDIDATES.lock().unwrap_or_else(PoisonError::into_inner);
                        if all[k].len() < 8 && !all[k].contains(&class) {
                            all[k].push(class);
                        }
                        let _ = CLASSES[k].compare_exchange(0, class, Ordering::AcqRel, Ordering::Acquire);
                    }
                }
                from += CHUNK;
            }
        }
        at = end;
    }
    let all = CLASS_CANDIDATES.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let found: Vec<String> = (0..4).map(|k| format!("{} {:x?}", CLASS_NAMES[k], all[k])).collect();
    format!("{} ({read:#x} bytes read)", found.join(", "))
}

/// Test 62: whether the UI's type manager knows the app class (1 no, 2
/// yes, 0 not asked yet), checked about once a second on the script thread.
static APP_KNOWN: AtomicUsize = AtomicUsize::new(0);
static APP_KNOWN_AT: AtomicU64 = AtomicU64::new(0);

fn app_known_from_here() {
    let class = CLASSES[0].load(Ordering::Acquire) as usize;
    if class == 0 || now_ms() < APP_KNOWN_AT.load(Ordering::Relaxed) + 1000 {
        return;
    }
    APP_KNOWN_AT.store(now_ms(), Ordering::Relaxed);
    let Some(base) = vicehook::game_base() else { return };
    let types = word(base + UI_TYPES).unwrap_or(0) as usize;
    let knows = word(types).and_then(|v| word(v as usize + 0x18)).unwrap_or(0) as usize;
    let id = word(class + 0x18).unwrap_or(0) as u32;
    if types == 0 || knows == 0 {
        return;
    }
    // SAFETY: the type manager's own lookup, as registration calls it.
    let known = unsafe { std::mem::transmute::<usize, KnowsFn>(knows)(types, id) } != 0;
    APP_KNOWN.store(if known { 2 } else { 1 }, Ordering::Relaxed);
}

/// Starts the class search if it hasn't found everything and isn't running.
fn start_class_search() {
    if CLASSES.iter().all(|c| c.load(Ordering::Acquire) != 0) || CLASS_SEARCHING.swap(true, Ordering::AcqRel) {
        return;
    }
    let Some(base) = vicehook::game_base() else {
        CLASS_SEARCHING.store(false, Ordering::Release);
        return;
    };
    std::thread::spawn(move || {
        let t = now_ms();
        let text = find_classes(base);
        *CLASS_SEARCH.lock().unwrap_or_else(PoisonError::into_inner) = Some(format!("{text} in {} ms", now_ms() - t));
        CLASS_SEARCHING.store(false, Ordering::Release);
    });
}

/// The game's functions the Co-op screen uses, each checked by its first
/// bytes: (new object, new list, register, unregister, lock, unlock).
fn coop_functions(base: usize) -> Result<[usize; 6], String> {
    bytes_at(base + NEW_OBJECT_RVA, &NEW_OBJECT_START).map_err(|e| format!("new object: {e}"))?;
    bytes_at(base + NEW_LIST_RVA, &NEW_LIST_START).map_err(|e| format!("new list: {e}"))?;
    bytes_at(base + REGISTER_RVA, &REGISTER_START).map_err(|e| format!("register: {e}"))?;
    bytes_at(base + UNREGISTER_RVA, &UNREGISTER_START).map_err(|e| format!("unregister: {e}"))?;
    bytes_at(base + LOCK_RVA, &LOCK_START).map_err(|e| format!("lock: {e}"))?;
    bytes_at(base + UNLOCK_RVA, &UNLOCK_START).map_err(|e| format!("unlock: {e}"))?;
    Ok([NEW_OBJECT_RVA, NEW_LIST_RVA, REGISTER_RVA, UNREGISTER_RVA, LOCK_RVA, UNLOCK_RVA].map(|r| base + r))
}

/// The picture ids of the Co-op list's rows: ours for each, for now.
fn coop_row_ids() -> [u64; COOP_ROWS] {
    [OUR_PICTURE.load(Ordering::Acquire); COOP_ROWS]
}

/// On the script thread: builds the Co-op list and registers it, or lets it
/// go, as asked.
fn coop_from_here() {
    let ask = COOP_ASK.load(Ordering::Acquire);
    if ask == 0 || game_allocator().is_none() {
        return;
    }
    let Some(base) = vicehook::game_base() else { return };
    // Never wait on the UI's lock here (Test 17 froze doing that): try
    // again on a later call if anyone holds it.
    if word(base + UI_LOCK_RVA) != Some(LOCK_FREE) {
        return;
    }
    let note = match ask {
        1 => {
            // Settings' own binding goes ~1 s after it closes; until then
            // a registration under its name is ignored (Test 56).
            if binding_of(SETTINGS_APP).is_some() {
                return;
            }
            COOP_ASK.store(0, Ordering::Release);
            build_coop(base).unwrap_or_else(|e| format!("not built: {e}"))
        }
        3 => {
            COOP_ASK.store(0, Ordering::Release);
            announce_coop().unwrap_or_else(|e| format!("not announced: {e}"))
        }
        _ => {
            COOP_ASK.store(0, Ordering::Release);
            release_coop(base).unwrap_or_else(|e| format!("not let go: {e}"))
        }
    };
    *COOP_NOTE.lock().unwrap_or_else(PoisonError::into_inner) = note;
}

fn build_coop(base: usize) -> Result<String, String> {
    if COOP_SLOT.load(Ordering::Acquire) != 0 {
        return Err("ours is registered already".into());
    }
    // Of each name's class objects, the one the UI's type manager knows
    // (the check registration makes), else the first found.
    let all = CLASS_CANDIDATES.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let types = word(base + UI_TYPES).unwrap_or(0) as usize;
    let knows = word(types).and_then(|v| word(v as usize + 0x18)).unwrap_or(0) as usize;
    let mut picked = Vec::new();
    let mut app_known = false;
    let c: [usize; 4] = std::array::from_fn(|k| {
        let ok = |class: u64| {
            let id = word(class as usize + 0x18).unwrap_or(0) as u32;
            // SAFETY: the type manager's own lookup, as registration calls
            // it, on the script thread.
            types != 0 && knows != 0 && unsafe { std::mem::transmute::<usize, KnowsFn>(knows)(types, id) } != 0
        };
        let known: Vec<u64> = all[k].iter().copied().filter(|&c| ok(c)).collect();
        picked.push(format!("{} {known:x?} of {:x?}", CLASS_NAMES[k], all[k]));
        app_known |= k == 0 && !known.is_empty();
        known.first().or(all[k].first()).copied().unwrap_or(0) as usize
    });
    if c.contains(&0) {
        return Err(format!("classes not all found: {c:x?}"));
    }
    bytes_at(base + REGISTER_CLASS_RVA, &REGISTER_CLASS_START).map_err(|e| format!("register class: {e}"))?;
    let [new_object, new_list, register, _, lock, unlock] = coop_functions(base)?;
    let ids = coop_row_ids();
    if ids[0] == 0 {
        return Err("no picture of ours yet".into());
    }
    // SAFETY: every function was checked by its first bytes; this is a
    // game script thread with its heap, as the game's own callers are. All
    // the objects are new (young): references between them need no card
    // marks. Each is checked still in place once the last is made, since an
    // allocation may move the earlier ones.
    unsafe {
        let new = std::mem::transmute::<usize, NewObjectFn>(new_object);
        let new_list = std::mem::transmute::<usize, NewListFn>(new_list);
        let mut made: Vec<(usize, u64)> = Vec::new();
        let mut rows = [0usize; COOP_ROWS];
        let mut items = [0usize; COOP_ROWS];
        for k in 0..COOP_ROWS {
            rows[k] = new(c[3], 0);
            items[k] = new(c[2], 0);
            made.push((rows[k], c[3] as u64));
            made.push((items[k], c[2] as u64));
        }
        let list = new_list(c[2], COOP_ROWS as u32);
        let wrapper = new(c[1], 0);
        let object = new(c[0], 0);
        made.push((wrapper, c[1] as u64));
        made.push((object, c[0] as u64));
        if list == 0 || made.iter().any(|&(at, class)| at == 0 || word(at) != Some(class)) {
            return Err(format!("something moved or wasn't made ({} objects, list {list:#x})", made.len()));
        }
        let put = |at: usize, v: u64| std::ptr::write_unaligned(at as *mut u64, v);
        for k in 0..COOP_ROWS {
            put(rows[k] + 8, (k as u64) << 32 | ROW_TAG);
            put(rows[k] + 0x10, ids[k]);
            put(rows[k] + 0x18, ROW_FLAGS);
            put(items[k] + 8, rows[k] as u64);
            put(items[k] + 0x10, ROW_TAG);
            put(list + 0x28 + k * 8, items[k] as u64);
        }
        put(wrapper + 8, list as u64);
        put(wrapper + 0x10, (COOP_ROWS as u64) << 32 | COOP_ROWS as u64);
        put(object + WALLPAPERS_AT, wrapper as u64);
        let lock = std::mem::transmute::<usize, LockFn>(lock);
        let unlock = std::mem::transmute::<usize, LockFn>(unlock);
        let register = std::mem::transmute::<usize, RegisterFn>(register);
        let at = object;
        lock(base + UI_LOCK_RVA);
        // The UI learns UiSettingsApp's class when Settings first starts;
        // until then a registration of it is refused, so ours teaches it.
        // Test 64: every class of ours the UI reflects into, not only the
        // app's: the wrapper's wasn't known either, and the grid is read
        // through it.
        let teach = std::mem::transmute::<usize, RegisterClassFn>(base + REGISTER_CLASS_RVA);
        let taught: Vec<u8> = [object, wrapper, items[0], rows[0]].iter().map(|&o| teach(o)).collect();
        let _ = app_known;
        register(SETTINGS_APP, &at);
        unlock(base + UI_LOCK_RVA);
        picked.push(format!("class taught: {taught:?}"));
        let slot = handle_table().and_then(|(b, s, used)| {
            (0..used.min(1 << 20)).rev().find(|&i| word(b + i * s).is_some_and(|e| e & 0x00ff_ffff_ffff_ffff == object as u64 && e >> 56 != 0))
        });
        if let Some(i) = slot {
            COOP_SLOT.store(i + 1, Ordering::Release);
        }
        Ok(format!(
            "built {COOP_ROWS} rows, list {list:#x}, wrapper {wrapper:#x}, ours {object:#x} (handle slot {slot:x?}); registered as UiSettingsApp: {:x?}; classes the UI knows: {}",
            binding_of(SETTINGS_APP),
            picked.join("; ")
        ))
    }
}

fn announce_coop() -> Result<String, String> {
    let slot = COOP_SLOT.load(Ordering::Acquire);
    if slot == 0 {
        return Err("ours isn't registered".into());
    }
    let p: [usize; 4] = std::array::from_fn(|i| PIECES[i].load(Ordering::Acquire));
    if p.contains(&0) {
        return Err("no announce pieces".into());
    }
    let ours = handle_table().and_then(|t| handle_object(t, slot - 1)).ok_or("our handle is empty")? as usize;
    let mut fields = vec![ours + WALLPAPERS_AT];
    if let Some(w) = word(ours + WALLPAPERS_AT).map(|w| w as usize)
        && let Some(l) = word(w + 8).map(|l| l as usize)
    {
        fields.extend([w + 8, w + 0x10, l + 8]);
        for k in 0..COOP_ROWS {
            if let Some(row) = word(l + 0x28 + k * 8).and_then(|i| word(i as usize + 8)) {
                fields.extend([row as usize + 0x10, row as usize + 0x1a]);
            }
        }
    }
    // SAFETY: the game's take/changed/release on the script thread with the
    // lock free (checked by the caller), as Tests 51 and 59 did.
    unsafe {
        let take = std::mem::transmute::<usize, PieceFn>(p[1]);
        let changed = std::mem::transmute::<usize, PieceFn>(p[2]);
        let release = std::mem::transmute::<usize, PieceFn>(p[3]);
        take(p[0]);
        for &f in &fields {
            changed(f);
        }
        release(p[0]);
    }
    Ok(format!("announced {} fields of ours {ours:#x}", fields.len()))
}

fn release_coop(base: usize) -> Result<String, String> {
    let slot = COOP_SLOT.swap(0, Ordering::AcqRel);
    if slot == 0 {
        return Err("ours isn't registered".into());
    }
    let [_, _, _, unregister, lock, unlock] = coop_functions(base)?;
    let ours = handle_table().and_then(|t| handle_object(t, slot - 1)).ok_or("our handle is empty")?;
    // SAFETY: as the unregister native does: the UI lock, then the game's
    // own unregister of the object, on the script thread.
    unsafe {
        let lock = std::mem::transmute::<usize, LockFn>(lock);
        let unlock = std::mem::transmute::<usize, LockFn>(unlock);
        let unregister = std::mem::transmute::<usize, UnregisterFn>(unregister);
        let at = ours as usize;
        lock(base + UI_LOCK_RVA);
        unregister(&at);
        unlock(base + UI_LOCK_RVA);
    }
    Ok(format!("let ours {ours:#x} go; UiSettingsApp now {:x?}", binding_of(SETTINGS_APP)))
}

#[cfg(test)]
mod joaat_tests {
    use super::*;

    #[test]
    fn ui_names_hash_with_case_kept() {
        assert_eq!(joaat_kept("UiSettingsApp"), SETTINGS_APP);
        assert_eq!(joaat_kept("UiWeatherApp"), 0x09d9_2f7e);
        assert_eq!(joaat_kept("_uniqueId"), 3_653_670_931);
        assert_eq!(COOP_APP, 0xbe0d_311e);
    }
}
