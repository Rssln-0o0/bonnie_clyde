//! Running as a ViceHook plugin (`bc_coop.asi`), for VODKA and the other
//! larp forks whose native mods go through ViceHook rather than larp's own
//! mod table.
//!
//! The mod itself is written against larp's mod table ([`Api`]). Here that
//! table is made out of ViceHook's exports (its SDK's `main.h`): natives by
//! the same 64-bit ids, keys from its keyboard handler, the pad from
//! `getPadState`, panels drawn with `drawRect` / `drawText`, notices with
//! `showNotification`, and a data folder beside `ViceHook.dll`
//! (`mods\bc_coop`, as Kerosene keeps `mods\Kerosene`). The mod's ticks run
//! in a ViceHook script fiber, one round per game frame.
//!
//! Loaded as `bc_coop.dll` by larp, none of this runs: the file name
//! decides.
//!
//! ViceHook (MIT, https://github.com/ACDevkit/vicehook) is not linked: its
//! functions are looked up in the loaded `ViceHook.dll`.

use std::collections::{HashMap, VecDeque};
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use larp_mod_api::{Api, CommandFn, Guid, RawPad, RawRow, ScriptStartFn, TickFn, VERSION, Vector3, pad};

mod overlay;
pub(crate) use overlay::game_foreground;

use crate::settings::Interface;
static INTERFACE: Mutex<Interface> = Mutex::new(Interface::DEFAULT);

pub(crate) fn set_interface(prefs: Interface) {
    #[cfg(unified)]
    {
        if crate::runtime::wingvin() { return crate::wingvin::set_interface(prefs); }
        if crate::runtime::vodka() { return crate::standalone::set_interface(prefs); }
    }
    *lock(&INTERFACE) = prefs;
}

pub(crate) fn supports_themes() -> bool {
    #[cfg(unified)]
    {
        if crate::runtime::wingvin() || crate::runtime::vodka() { return true; }
    }
    vh().is_some_and(|v| v.shapes.is_some())
}

type Module = *mut c_void;
type Measure = extern "C" fn(*const c_char, f32, i32) -> f32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Module;
    fn GetProcAddress(module: Module, name: *const c_char) -> *mut c_void;
    fn GetModuleFileNameW(module: Module, out: *mut u16, size: u32) -> u32;
}

/// ViceHook's `Vector3`: x, y, z and an unused fourth lane, 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VhVector3 {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
}

/// ViceHook's `VhPad`: XInput's layout.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VhPad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumb_lx: i16,
    thumb_ly: i16,
    thumb_rx: i16,
    thumb_ry: i16,
}

type KeyboardHandler = extern "C" fn(key: u32, repeats: u16, scan: u8, extended: i32, alt: i32, was_down: i32, up_now: i32);

/// ViceHook's exports.
struct Vh {
    style: StyleApi,
    script_register: extern "C" fn(Module, extern "C" fn()),
    script_unregister: extern "C" fn(Module),
    script_wait: extern "C" fn(u32),
    native_init: extern "C" fn(u64),
    native_push64: extern "C" fn(u64),
    native_call: extern "C" fn() -> *mut u64,
    native_exists: extern "C" fn(u64) -> i32,
    keyboard_register: extern "C" fn(KeyboardHandler),
    keyboard_unregister: extern "C" fn(KeyboardHandler),
    block_input: extern "C" fn(u32),
    draw_rect: extern "C" fn(f32, f32, f32, f32, u32),
    draw_text: extern "C" fn(*const c_char, f32, f32, f32, u32, i32),
    notify: extern "C" fn(*const c_char),
    log_line: extern "C" fn(*const c_char),
    spawn_ped: extern "C" fn(u64, VhVector3, f32, *mut Guid) -> i32,
    hook_version: extern "C" fn() -> u32,
    game_version: extern "C" fn() -> u32,
    /// Newer than ViceHook 0.3.2.
    pad: Option<extern "C" fn(*mut VhPad) -> i32>,
    base: Option<extern "C" fn() -> usize>,
    shapes: Option<Shapes>,
}

#[repr(C)]
struct MemoryInfo {
    base: usize,
    allocation_base: usize,
    allocation_protect: u32,
    partition: u16,
    region_size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualQuery(address: *const std::ffi::c_void, info: *mut MemoryInfo, len: usize) -> usize;
}

/// Whether `len` bytes at `at` are committed, readable and in one region.
fn readable(at: usize, len: usize) -> bool {
    const COMMIT: u32 = 0x1000;
    const READ: u32 = 0x02 | 0x04 | 0x08 | 0x20 | 0x40 | 0x80;
    const GUARD: u32 = 0x100;
    let mut info = std::mem::MaybeUninit::<MemoryInfo>::zeroed();
    // SAFETY: VirtualQuery only fills `info`; any address may be asked about.
    let got = unsafe { VirtualQuery(at as *const _, info.as_mut_ptr(), std::mem::size_of::<MemoryInfo>()) };
    if got == 0 {
        return false;
    }
    // SAFETY: filled by VirtualQuery.
    let info = unsafe { info.assume_init() };
    info.state == COMMIT && info.protect & READ != 0 && info.protect & GUARD == 0 && at + len <= info.base + info.region_size
}

/// Where the game's image is loaded (its RVAs are offsets from here).
pub fn game_base() -> Option<usize> {
    vh().and_then(|v| v.base).map(|f| f()).filter(|&b| b != 0)
}

/// `GET_DOOR_FROM_ENTITY`'s body in the game build this was read from: it
/// names the four functions below by their distance, so the same bytes at the
/// same place mean the same build.
const DOOR_OF_AT: usize = 0x3ce_29f0;
const DOOR_OF: [u8; 122] = [
    0x56, 0x48, 0x83, 0xec, 0x50, 0x48, 0x8b, 0x01, 0x48, 0x8b, 0x49, 0x08, 0x48, 0x89, 0x44, 0x24,
    0x20, 0x48, 0x89, 0x4c, 0x24, 0x28, 0x48, 0x85, 0xc0, 0x74, 0x54, 0x48, 0x8d, 0x4c, 0x24, 0x20,
    0xe8, 0xbb, 0x91, 0x65, 0xfd, 0x48, 0x85, 0xc0, 0x74, 0x45, 0x48, 0x8d, 0x74, 0x24, 0x20, 0x48,
    0x89, 0xc1, 0x48, 0x89, 0xf2, 0xe8, 0x46, 0x82, 0x5e, 0x01, 0xc5, 0xf8, 0x28, 0x06, 0x48, 0x8d,
    0x74, 0x24, 0x38, 0x48, 0x8d, 0x4c, 0x24, 0x40, 0x48, 0x89, 0xf2, 0xc5, 0xf8, 0x29, 0x01, 0xe8,
    0x2c, 0x2c, 0x65, 0x01, 0x48, 0x8b, 0x36, 0x48, 0x89, 0xf1, 0xe8, 0xc1, 0xc3, 0x67, 0xfd, 0xf6,
    0x40, 0x22, 0x02, 0x75, 0x0c, 0x48, 0x89, 0xf1, 0xe8, 0xd3, 0x7b, 0xae, 0xfd, 0xeb, 0x02, 0x31,
    0xf6, 0x48, 0x89, 0xf0, 0x48, 0x83, 0xc4, 0x50, 0x5e, 0xc3,
];

/// Whether `GET_DOOR_FROM_ENTITY` can be asked about `entity`: it reads what
/// it knows of the entity's place in the map without looking whether there is
/// any, and faults with the lock every native takes held, which freezes the
/// game (docs/game-map-notes.md). This walks the same steps, each of which
/// takes only its own short lock, and looks. `None`: another game build.
pub fn door_can_be_asked(entity: larp_mod_api::Guid) -> Option<bool> {
    #[cfg(unified)]
    {
        if crate::runtime::vodka() { return crate::standalone::door_can_be_asked(entity); }
    }
    #[repr(C, align(16))]
    struct Id([u64; 2]);
    static SAME: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let base = game_base()?;
    let at = base + DOOR_OF_AT;
    // SAFETY: checked readable first.
    let same = || readable(at, DOOR_OF.len()) && unsafe { std::ptr::read_unaligned(at as *const [u8; 122]) } == DOOR_OF;
    if !*SAME.get_or_init(same) {
        return None;
    }
    // SAFETY: the build is the one these were read from; they are called as
    // the native calls them, on the thread natives are called from.
    unsafe {
        let entity_of: extern "C" fn(*const Id) -> usize = std::mem::transmute(base + 0x133_bbd0);
        let map_id: extern "C" fn(usize, *mut Id) -> usize = std::mem::transmute(base + 0x52c_ac70);
        let short_id: extern "C" fn(*const Id, *mut u64) -> usize = std::mem::transmute(base + 0x533_5670);
        let known: extern "C" fn(u64) -> usize = std::mem::transmute(base + 0x135_ee10);
        let guid = Id([entity.low, entity.high]);
        if entity.low == 0 {
            return Some(false);
        }
        let door = entity_of(&guid);
        if door == 0 {
            return Some(false);
        }
        let mut id = Id([0; 2]);
        map_id(door, &mut id);
        let mut short = 0u64;
        short_id(&id, &mut short);
        Some(short != 0 && known(short) != 0)
    }
}

/// Where the game takes a script's hold on an entity from its pool (the pool's
/// address, how a slot is taken and what an empty pool looks like), in the
/// game build this was read from.
const HOLD_AT: usize = 0xd3_bb32;
const HOLD: [u8; 61] = [
    0x48, 0x8b, 0x0d, 0x67, 0xc9, 0xbb, 0x08, 0x49, 0xb8, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff,
    0xff, 0x48, 0x8b, 0x41, 0x20, 0x3d, 0xfe, 0xff, 0xff, 0x00, 0x0f, 0x84, 0x9d, 0x00, 0x00, 0x00,
    0x4c, 0x8b, 0x59, 0x28, 0x41, 0x89, 0xc1, 0x49, 0x89, 0xc2, 0x89, 0xc2, 0x4d, 0x21, 0xc2, 0x47,
    0x8b, 0x1c, 0x8b, 0x41, 0x81, 0xe3, 0xff, 0xff, 0xff, 0x00, 0x4d, 0x09, 0xd3,
];
const HOLDS_AT: usize = 0x98f_84a0;
const NO_SLOT: u32 = 0xff_fffe;

/// How many holds on entities are free, counted up to `most`. Listing what is
/// near a point takes one for each thing found, and the game ends itself when
/// none is left (docs/game-map-notes.md). `None`: another game build.
pub fn free_holds(most: usize) -> Option<usize> {
    #[cfg(unified)]
    {
        if crate::runtime::vodka() { return crate::standalone::free_holds(most); }
    }
    static SAME: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let base = game_base()?;
    let at = base + HOLD_AT;
    // SAFETY: checked readable first.
    let same = || readable(at, HOLD.len()) && unsafe { std::ptr::read_unaligned(at as *const [u8; HOLD.len()]) } == HOLD;
    if !*SAME.get_or_init(same) {
        return None;
    }
    // SAFETY: the build is the one this was read from. The free slots are a
    // chain of numbers in one array that lives as long as the game; another
    // thread taking one meanwhile only makes the count a little wrong.
    unsafe {
        let pool = std::ptr::read_volatile((base + HOLDS_AT) as *const usize);
        if pool == 0 {
            return None;
        }
        let next = std::ptr::read_volatile((pool + 0x28) as *const usize) as *const u32;
        let mut slot = std::ptr::read_volatile((pool + 0x20) as *const u32) & 0xff_ffff;
        let mut free = 0;
        while free < most && slot < NO_SLOT {
            free += 1;
            slot = std::ptr::read_volatile(next.add(slot as usize)) & 0xff_ffff;
        }
        Some(free)
    }
}

/// The overlay extensions in ViceHook's `main.h`.
struct Shapes {
    measure: Option<Measure>,
    text_font: extern "C" fn(*const c_char, f32, f32, f32, u32, i32, i32),
    poly: extern "C" fn(*const f32, i32, u32),
    line: extern "C" fn(f32, f32, f32, f32, f32, u32),
    /// Premultiplied BGRA (0xAARRGGBB), row-major.
    texture_from_pixels: Option<extern "C" fn(*const u32, i32, i32) -> i32>,
    image: extern "C" fn(i32, f32, f32, f32, f32, f32),
}

// SAFETY: plain function pointers into ViceHook.dll, which outlives us.
unsafe impl Send for Vh {}
unsafe impl Sync for Vh {}

static VH: OnceLock<Vh> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
static MODULE: AtomicU64 = AtomicU64::new(0);
/// Natives may be called (inside our script fiber's round).
static IN_FIBER: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
static TICKS_RUN: AtomicU64 = AtomicU64::new(0);
static CAPTURE: AtomicBool = AtomicBool::new(false);
/// A pad was used last, not the keyboard: show the corresponding key hints.
static USING_PAD: AtomicBool = AtomicBool::new(false);
static LOADED_AT: OnceLock<Instant> = OnceLock::new();

const VH_BLOCK_KEYBOARD: u32 = 1;
const VH_BLOCK_PAD_NAV: u32 = 2;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).unwrap_or_default()
}

/// Whether the mod runs under ViceHook.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

fn vh() -> Option<&'static Vh> {
    if active() { VH.get() } else { None }
}

/// Read optional exports once on the game side, never from the UDP thread.
pub(crate) fn compatibility() -> coop_net::Compatibility {
    #[cfg(unified)]
    {
        if crate::runtime::wingvin() { return crate::wingvin::compatibility(); }
        if crate::runtime::vodka() { return coop_net::Compatibility {
            vodka_build: crate::standalone::build_number(), ..Default::default()
        }; }
    }
    let Some(v) = vh() else { return coop_net::Compatibility::default() };
    let s = &v.style;
    coop_net::Compatibility {
        runtime: Some(((v.hook_version)(), (v.game_version)())),
        outfits: style_available(),
        parts: parts_available(),
        plates: s.plate.is_some() && s.set_plate.is_some(),
        ..Default::default()
    }
}

/// "ViceHook 0.3.3 on game 1794606036", for the log.
pub fn describe() -> Option<String> {
    #[cfg(unified)]
    {
        if crate::runtime::wingvin() { return crate::wingvin::describe(); }
        if crate::runtime::vodka() { return crate::standalone::describe(); }
    }
    let v = vh()?;
    let h = (v.hook_version)();
    Some(format!("ViceHook {}.{}.{} on game build {}", h >> 16, (h >> 8) & 0xff, h & 0xff, (v.game_version)()))
}

// ---- Loading --------------------------------------------------------------

/// The Windows loader's call. Under ViceHook (the file is an `.asi` and
/// ViceHook.dll is loaded) this registers the mod's script.
#[unsafe(no_mangle)]
pub extern "system" fn DllMain(module: Module, reason: u32, reserved: *mut c_void) -> i32 {
    const PROCESS_DETACH: u32 = 0;
    const PROCESS_ATTACH: u32 = 1;
    match reason {
        PROCESS_ATTACH => {
            #[cfg(unified)]
            if module_path(module).is_some_and(|p| p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))) {
                return crate::standalone::attach(module, reason, reserved);
            }
            attach(module)
        },
        // With `reserved` set the process is ending: ViceHook may be gone
        // already, and Windows tears everything down anyway.
        PROCESS_DETACH if reserved.is_null() && active() => detach(module),
        _ => {}
    }
    1
}

fn module_path(module: Module) -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    // SAFETY: a buffer of the size given.
    let n = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (n > 0 && n < buf.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

fn attach(module: Module) {
    let is_asi = module_path(module).and_then(|p| p.extension().map(|e| e.eq_ignore_ascii_case("asi"))).unwrap_or(false);
    if !is_asi {
        return;
    }
    // SAFETY: a NUL-ended wide string.
    let vh_module = unsafe { GetModuleHandleW(wide("ViceHook.dll").as_ptr()) };
    if vh_module.is_null() {
        return;
    }
    let Some(vh) = resolve(vh_module) else { return };
    let _ = LOADED_AT.set(Instant::now());
    (vh.keyboard_register)(on_key);
    (vh.script_register)(module, script_main);
    MODULE.store(module as u64, Ordering::Relaxed);
    let _ = VH.set(vh);
    ACTIVE.store(true, Ordering::Relaxed);
}

// Each field's type is the export's signature, so the target type is that.
#[allow(clippy::missing_transmute_annotations)]
fn resolve(module: Module) -> Option<Vh> {
    fn get(module: Module, name: &CStr) -> Option<*mut c_void> {
        // SAFETY: a loaded module and a NUL-ended name.
        let p = unsafe { GetProcAddress(module, name.as_ptr()) };
        (!p.is_null()).then_some(p)
    }
    macro_rules! f {
        ($name:literal) => {
            // SAFETY: the export of that name has this signature in
            // ViceHook's SDK (`sdk/inc/main.h`).
            unsafe { std::mem::transmute::<*mut c_void, _>(get(module, $name)?) }
        };
    }
    macro_rules! optional {
        ($name:literal) => {
            // SAFETY: exact C signatures from the installed ViceHook SDK.
            get(module, $name).map(|p| unsafe { std::mem::transmute::<*mut c_void, _>(p) })
        };
    }
    Some(Vh {
        style: StyleApi {
            register: optional!(c"scriptRegisterAdditionalThread"),
            worn: optional!(c"pedWornKeys"),
            equip: optional!(c"pedWornEquip"),
            remove: optional!(c"pedWornRemove"),
            parts: optional!(c"getVehicleParts"),
            fits: optional!(c"vehicleModFits"),
            add: optional!(c"addVehiclePart"),
            uninstall: optional!(c"removeVehiclePart"),
            plate: optional!(c"vehiclePlateGet"),
            set_plate: optional!(c"vehiclePlateSet"),
        },
        script_register: f!(c"scriptRegister"),
        script_unregister: f!(c"scriptUnregister"),
        script_wait: f!(c"scriptWait"),
        native_init: f!(c"nativeInit"),
        native_push64: f!(c"nativePush64"),
        native_call: f!(c"nativeCall"),
        native_exists: f!(c"nativeExists"),
        keyboard_register: f!(c"keyboardHandlerRegister"),
        keyboard_unregister: f!(c"keyboardHandlerUnregister"),
        block_input: f!(c"blockGameInput"),
        draw_rect: f!(c"drawRect"),
        draw_text: f!(c"drawText"),
        notify: f!(c"showNotification"),
        log_line: f!(c"logLine"),
        spawn_ped: f!(c"spawnPed"),
        hook_version: f!(c"getHookVersion"),
        game_version: f!(c"getGameVersion"),
        // SAFETY: as above.
        pad: get(module, c"getPadState").map(|p| unsafe { std::mem::transmute::<*mut c_void, extern "C" fn(*mut VhPad) -> i32>(p) }),
        // SAFETY: as above: `uintptr_t getGameBase(void)`.
        base: get(module, c"getGameBase").map(|p| unsafe { std::mem::transmute::<*mut c_void, extern "C" fn() -> usize>(p) }),
        shapes: shapes(module),
    })
}

#[allow(clippy::missing_transmute_annotations)]
fn shapes(module: Module) -> Option<Shapes> {
    let get = |name: &CStr| {
        // SAFETY: a loaded module and a NUL-ended name.
        let p = unsafe { GetProcAddress(module, name.as_ptr()) };
        (!p.is_null()).then_some(p)
    };
    // SAFETY: each export has the signature ViceHook's `main.h` gives it.
    unsafe {
        Some(Shapes {
            measure: get(c"getTextWidthFont").map(|p| std::mem::transmute(p)),
            text_font: std::mem::transmute(get(c"drawTextFont")?),
            poly: std::mem::transmute(get(c"drawPoly")?),
            line: std::mem::transmute(get(c"drawLine")?),
            texture_from_pixels: get(c"createTextureFromPixels").map(|p| std::mem::transmute(p)),
            image: std::mem::transmute(get(c"drawImage")?),
        })
    }
}

/// Hot reload (Insert) or the plugin being dropped: the mod's unload
/// callbacks run here. Natives cannot be called now, so the stand-in stays
/// in the world until the game removes it; the mod has no threads to stop.
fn detach(module: Module) {
    let Some(vh) = vh() else { return };
    IN_FIBER.store(false, Ordering::Relaxed);
    let unloads: Vec<(TickFn, usize)> = std::mem::take(&mut *lock(&UNLOADS));
    for (f, user) in unloads {
        f(user as *mut c_void);
    }
    (vh.keyboard_unregister)(on_key);
    (vh.script_unregister)(module);
    ACTIVE.store(false, Ordering::Relaxed);
}

/// The script fiber: starts the mod, then runs its ticks once a frame.
extern "C" fn script_main() {
    let Some(vh) = vh() else { return };
    if !STARTED.swap(true, Ordering::Relaxed) {
        IN_FIBER.store(true, Ordering::Relaxed);
        if std::panic::catch_unwind(|| crate::larp_mod_main(&API)).is_err() {
            (vh.log_line)(c"[bc_coop] the mod failed to start (see its log)".as_ptr());
        }
    }
    let mut ticks = Vec::new();
    let mut pad_retry = None;
    loop {
        IN_FIBER.store(true, Ordering::Relaxed);
        begin_tick(&mut pad_retry);
        // Reuse capacity, releasing the registry lock before callbacks.
        ticks.clone_from(&*lock(&TICKS));
        for &(f, user) in &ticks {
            f(user as *mut c_void);
        }
        draw_panels(vh);
        if CAPTURE.load(Ordering::Relaxed) {
            (vh.block_input)(VH_BLOCK_KEYBOARD | VH_BLOCK_PAD_NAV);
        }
        TICKS_RUN.fetch_add(1, Ordering::Relaxed);
        IN_FIBER.store(false, Ordering::Relaxed);
        (vh.script_wait)(0);
    }
}

// ---- Spawning -------------------------------------------------------------

fn spawn(f: extern "C" fn(u64, VhVector3, f32, *mut Guid) -> i32, model: u64, at: Vector3, heading_degrees: f32) -> Option<Guid> {
    let mut out = Guid::default();
    let pos = VhVector3 { x: at.x, y: at.y, z: at.z, w: 0.0 };
    // The game's headings are radians. ViceHook waits for the entity (a
    // few frames, inside our fiber).
    let ok = f(model, pos, heading_degrees.rem_euclid(360.0).to_radians(), &mut out) != 0;
    (ok && out.is_some()).then_some(out)
}

/// A ped of `model`, made and waited for by ViceHook (the game's own async
/// create, with the task type it needs). Only from a tick.
pub fn spawn_ped(model: u64, at: Vector3, heading_degrees: f32) -> Option<Guid> {
    spawn(vh()?.spawn_ped, model, at, heading_degrees)
}

// ---- Input ----------------------------------------------------------------

struct Input {
    down: [bool; 256],
    /// Went down since the last tick began.
    went_down: [bool; 256],
    /// What `went_down` held when this tick began: what the mod sees.
    pressed: [bool; 256],
    shift: bool,
    want_text: bool,
    text: VecDeque<u32>,
    pad: RawPad,
    unfocused: bool,
    pad_before: u32,
    pad_pressed: u32,
}

static INPUT: Mutex<Input> = Mutex::new(Input {
    down: [false; 256],
    went_down: [false; 256],
    pressed: [false; 256],
    shift: false,
    want_text: false,
    text: VecDeque::new(),
    pad: RawPad { connected: 0, buttons: 0, left_trigger: 0.0, right_trigger: 0.0, left_x: 0.0, left_y: 0.0, right_x: 0.0, right_y: 0.0 },
    unfocused: false,
    pad_before: 0,
    pad_pressed: 0,
});

use crate::runtime::char_of;

extern "C" fn on_key(key: u32, _repeats: u16, _scan: u8, _extended: i32, _alt: i32, was_down: i32, up_now: i32) {
    let mut i = lock(&INPUT);
    if _alt != 0 && key == 9 && CAPTURE.load(Ordering::Relaxed) {
        i.unfocused = true;
        return;
    }
    let k = (key & 0xff) as usize;
    let down = up_now == 0;
    if matches!(key, 0x10 | 0xA0 | 0xA1) {
        i.shift = down;
    }
    i.down[k] = down;
    if down {
        if was_down == 0 {
            i.went_down[k] = true;
        }
        // Held keys repeat in text, as anywhere.
        if i.want_text
            && let Some(c) = char_of(key, i.shift)
            && i.text.len() < 256
        {
            // Remember the chord even if Ctrl is released before the next tick.
            let paste = key == 0x56 && (i.down[0x11] || i.down[0xA2] || i.down[0xA3]);
            if !paste || was_down == 0 {
                i.text.push_back(if paste { 0x16 } else { c as u32 });
            }
        }
    }
}

// A disconnected controller can be expensive to query. Never throttle
// connected pads, and never call the host while holding the input mutex.
fn poll_pad(retry: &mut Option<Instant>, now: Instant, read: impl FnOnce(&mut VhPad) -> bool) -> (VhPad, bool) {
    let mut p = VhPad::default();
    if retry.is_some_and(|at| now < at) {
        return (p, false);
    }
    if read(&mut p) {
        *retry = None;
        (p, true)
    } else {
        *retry = Some(now + std::time::Duration::from_millis(500));
        (VhPad::default(), false)
    }
}

fn begin_tick(retry: &mut Option<Instant>) {
    let (p, connected) = poll_pad(retry, Instant::now(), |p| vh().and_then(|v| v.pad).is_some_and(|f| f(p) != 0));
    let mut i = lock(&INPUT);
    // Keep drawing the open menu, but discard focus-switch input even if
    // the game suspended script ticks until the first frame back.
    let focused = !CAPTURE.load(Ordering::Relaxed) || game_foreground().is_some();
    let discard = !focused || i.unfocused;
    i.unfocused = !focused;
    if discard {
        i.down.fill(false);
        i.went_down.fill(false);
        i.text.clear();
        i.shift = false;
    }
    i.pressed = std::mem::replace(&mut i.went_down, [false; 256]);
    let x = u32::from(p.buttons);
    // XInput's bits to larp's (`larp_mod_api::pad`).
    let map = [
        (0x0010, pad::MENU),
        (0x0020, pad::VIEW),
        (0x1000, pad::A),
        (0x2000, pad::B),
        (0x4000, pad::X),
        (0x8000, pad::Y),
        (0x0001, pad::UP),
        (0x0002, pad::DOWN),
        (0x0004, pad::LEFT),
        (0x0008, pad::RIGHT),
        (0x0100, pad::LEFT_SHOULDER),
        (0x0200, pad::RIGHT_SHOULDER),
        (0x0040, pad::LEFT_STICK),
        (0x0080, pad::RIGHT_STICK),
    ];
    let buttons = map.iter().filter(|(xi, _)| x & xi != 0).fold(0, |b, (_, l)| b | l);
    let axis = |v: i16| (f32::from(v) / 32767.0).clamp(-1.0, 1.0);
    i.pad = RawPad {
        connected: u32::from(connected),
        buttons,
        left_trigger: f32::from(p.left_trigger) / 255.0,
        right_trigger: f32::from(p.right_trigger) / 255.0,
        left_x: axis(p.thumb_lx),
        left_y: axis(p.thumb_ly),
        right_x: axis(p.thumb_rx),
        right_y: axis(p.thumb_ry),
    };
    if discard {
        i.pad.buttons = 0;
        i.pad.left_trigger = 0.0;
        i.pad.right_trigger = 0.0;
        i.pad.left_x = 0.0;
        i.pad.left_y = 0.0;
        i.pad.right_x = 0.0;
        i.pad.right_y = 0.0;
    }
    i.pad_pressed = i.pad.buttons & !i.pad_before;
    i.pad_before = buttons;
    if i.pad_pressed != 0 || i.pad.left_x.abs() > 0.6 || i.pad.left_y.abs() > 0.6 {
        USING_PAD.store(true, Ordering::Relaxed);
    } else if i.pressed.iter().any(|&k| k) {
        USING_PAD.store(false, Ordering::Relaxed);
    }
}

// ---- The table ------------------------------------------------------------

static TICKS: Mutex<Vec<(TickFn, usize)>> = Mutex::new(Vec::new());
static UNLOADS: Mutex<Vec<(TickFn, usize)>> = Mutex::new(Vec::new());
static EXISTS: Mutex<Option<HashMap<u64, bool>>> = Mutex::new(None);

fn text_of(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: by the ABI, a NUL-ended string.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

extern "C" fn log(module: *const c_char, text: *const c_char) {
    if let Some(v) = vh() {
        (v.log_line)(cstring(&format!("[{}] {}", text_of(module), text_of(text))).as_ptr());
    }
}

extern "C" fn on_tick(tick: TickFn, user: *mut c_void) {
    lock(&TICKS).push((tick, user as usize));
}

extern "C" fn native_exists(hash: u64) -> bool {
    let Some(v) = vh() else { return false };
    *lock(&EXISTS).get_or_insert_with(HashMap::new).entry(hash).or_insert_with(|| (v.native_exists)(hash) != 0)
}

#[cfg(test)]
thread_local! {
    static NATIVE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

extern "C" fn invoke(hash: u64, args: *const u64, count: u32, result: *mut u64) -> bool {
    let _timing = crate::pacing::probe(false);
    #[cfg(test)]
    NATIVE_CALLS.with(|n| n.set(n.get() + 1));
    let Some(v) = vh() else { return false };
    if !IN_FIBER.load(Ordering::Relaxed) || count > 32 || !native_exists(hash) {
        return false;
    }
    (v.native_init)(hash);
    for i in 0..count as usize {
        // SAFETY: `count` slots, by the ABI.
        (v.native_push64)(unsafe { *args.add(i) });
    }
    let r = (v.native_call)();
    if !result.is_null() {
        for i in 0..4 {
            // SAFETY: four result slots, by the ABI; ViceHook gives up to 16.
            unsafe { *result.add(i) = if r.is_null() { 0 } else { *r.add(i) } };
        }
    }
    true
}

extern "C" fn key_pressed(vk: u32) -> bool {
    lock(&INPUT).pressed[(vk & 0xff) as usize]
}

extern "C" fn key_down(vk: u32) -> bool {
    lock(&INPUT).down[(vk & 0xff) as usize]
}

extern "C" fn tick_count() -> u64 {
    TICKS_RUN.load(Ordering::Relaxed)
}

extern "C" fn on_command(name: *const c_char, _: CommandFn, _: *mut c_void) {
    if let Some(v) = vh() {
        let line = format!("[bc_coop] `mod {}` is not available under ViceHook (it has no command line): use the co-op menu (F1 unless settings.txt says otherwise)", text_of(name));
        (v.log_line)(cstring(&line).as_ptr());
    }
}

extern "C" fn reply(text: *const c_char) {
    log(c"bc_coop".as_ptr(), text);
}

extern "C" fn notify(text: *const c_char, _ms: u32) {
    if let Some(v) = vh() {
        (v.notify)(cstring(&text_of(text)).as_ptr());
    }
}

extern "C" fn capture_input(on: bool) {
    CAPTURE.store(on, Ordering::Relaxed);
}

extern "C" fn get_pad(out: *mut RawPad) -> bool {
    let p = lock(&INPUT).pad;
    if !out.is_null() {
        // SAFETY: the caller's RawPad.
        unsafe { *out = p };
    }
    p.connected != 0
}

extern "C" fn pad_pressed(buttons: u32) -> bool {
    lock(&INPUT).pad_pressed & buttons != 0
}

static DATA_DIR: OnceLock<CString> = OnceLock::new();

/// `mods\bc_coop` beside ViceHook.dll. (Plugins run from copies in
/// %TEMP%\ViceHook, so our own file's folder is not the place.)
pub fn data_folder() -> PathBuf {
    #[cfg(unified)]
    {
        if crate::runtime::wingvin() { return crate::wingvin::data_folder(); }
        if crate::runtime::vodka() { return crate::standalone::data_folder(); }
    }
    // SAFETY: a NUL-ended wide string.
    let vh_module = unsafe { GetModuleHandleW(wide("ViceHook.dll").as_ptr()) };
    let base = if vh_module.is_null() { None } else { module_path(vh_module) };
    let dir = base.and_then(|p| p.parent().map(|d| d.join("bc_coop"))).unwrap_or_else(|| std::env::temp_dir().join("bc_coop"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

extern "C" fn data_dir() -> *const c_char {
    DATA_DIR.get_or_init(|| cstring(&data_folder().to_string_lossy())).as_ptr()
}

extern "C" fn on_unload(f: TickFn, user: *mut c_void) {
    lock(&UNLOADS).push((f, user as usize));
}

extern "C" fn seconds() -> f64 {
    LOADED_AT.get().map_or(0.0, |t| t.elapsed().as_secs_f64())
}

extern "C" fn on_script_start(_: ScriptStartFn, _: *mut c_void) {}

extern "C" fn bare_content(_: bool) {}

extern "C" fn want_text(on: bool) {
    let mut i = lock(&INPUT);
    i.want_text = on;
    if !on {
        i.text.clear();
    }
}

extern "C" fn typed(out: *mut u32, max: u32) -> u32 {
    let mut i = lock(&INPUT);
    let n = (max as usize).min(i.text.len());
    for k in 0..n {
        let c = i.text.pop_front().unwrap_or(0);
        // SAFETY: room for `max`, by the ABI.
        unsafe { *out.add(k) = c };
    }
    n as u32
}

// ---- Panels ---------------------------------------------------------------

struct OwnedSpan {
    text: CString,
    chars: usize,
    column: u16,
    tone: u8,
    rgb: [u8; 3],
}

struct OwnedRow {
    spans: Vec<OwnedSpan>,
    band: u8,
    rgb: [u8; 3],
    value: u16,
}

struct OwnedPanel {
    columns: u16,
    rows: Vec<OwnedRow>,
    layout: Option<overlay::Layout>,
}

static PANELS: Mutex<[Option<OwnedPanel>; 2]> = Mutex::new([None, None]);

extern "C" fn show_panel(surface: u32, columns: u16, rows: *const RawRow, row_count: u32) -> bool {
    if surface > 1 || (rows.is_null() && row_count > 0) || columns == 0 {
        return false;
    }
    // SAFETY: `row_count` rows, each with `span_count` spans, by the ABI.
    let rows = if row_count == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(rows, row_count as usize) } };
    let mut panels = lock(&PANELS);
    // Raw rows are borrowed only during this callback. Reuse our owned
    // copy and its measured geometry until the visible panel changes.
    if surface == 0 && panels[0].as_ref().is_some_and(|p| p.columns == columns
        && p.rows.len() == rows.len() && p.rows.iter().zip(rows).all(|(old, r)| {
            if old.band != r.band || old.rgb != r.rgb || old.value != r.value
                || old.spans.len() != r.span_count as usize { return false; }
            if r.span_count == 0 { return true; }
            if r.spans.is_null() { return false; }
            // SAFETY: the same ABI guarantee as the copy below.
            let spans = unsafe { std::slice::from_raw_parts(r.spans, r.span_count as usize) };
            old.spans.iter().zip(spans).all(|(a, b)| a.column == b.column && a.tone == b.tone
                && a.rgb == b.rgb && !b.text.is_null()
                // SAFETY: a non-null span text is NUL-terminated.
                && a.text.as_c_str() == unsafe { CStr::from_ptr(b.text) })
        }))
    {
        return true;
    }
    let owned = rows
        .iter()
        .map(|r| {
            let spans = if r.span_count == 0 || r.spans.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(r.spans, r.span_count as usize) } };
            OwnedRow {
                spans: spans
                    .iter()
                    .map(|s| {
                        let t = text_of(s.text);
                        OwnedSpan { chars: t.chars().count(), text: cstring(&t), column: s.column, tone: s.tone, rgb: s.rgb }
                    })
                    .collect(),
                band: r.band,
                rgb: r.rgb,
                value: r.value,
            }
        })
        .collect();
    panels[surface as usize] = Some(OwnedPanel { columns, rows: owned, layout: None });
    true
}

extern "C" fn hide_panel(surface: u32) {
    if let Some(p) = lock(&PANELS).get_mut(surface as usize) {
        *p = None;
    }
}

fn rgba(rgb: [u8; 3], a: u8) -> u32 {
    u32::from(rgb[0]) << 24 | u32::from(rgb[1]) << 16 | u32::from(rgb[2]) << 8 | u32::from(a)
}

fn tone_colour(tone: u8, rgb: [u8; 3]) -> u32 {
    match tone {
        1 => 0xFFFF_FFFF,
        2 => 0x9AA0_A6FF,
        3 => 0x8CC8_FFFF,
        4 => 0x7EE0_8AFF,
        5 => 0xF2C1_4EFF,
        6 => 0xF39C_4BFF,
        7 => rgba(rgb, 0xFF),
        _ => 0xE6E6_E6FF,
    }
}

/// Width of one grid column, height of a row and of its text, as fractions
/// of the window.
const COLUMN_W: f32 = 0.0064;
const ROW_H: f32 = 0.027;
const RULE_H: f32 = 0.010;
const TEXT_H: f32 = 0.019;

fn row_height(band: u8) -> f32 {
    match band {
        3 => RULE_H,
        4 => ROW_H * 1.8,
        _ => ROW_H,
    }
}

/// Text, x, y, scale and colour of one label.
type Label = (CString, f32, f32, f32, u32);

/// Text placed on the screen for this frame only (a name over a head).
static LABELS: Mutex<Vec<Label>> = Mutex::new(Vec::new());

/// Draws `text` centred at (`x`, `y`) on screen (0 to 1) this frame, `scale`
/// times the panel text size, in `rgba`. False outside ViceHook (larp has
/// no way to draw text at a point).
pub fn label(text: &str, x: f32, y: f32, scale: f32, rgba: u32) -> bool {
    #[cfg(unified)]
    {
        if crate::runtime::wingvin() { return crate::wingvin::label(text, x, y, scale, rgba); }
        if crate::runtime::vodka() { return crate::standalone::label(text, x, y, scale, rgba); }
    }
    if !active() {
        return false;
    }
    let Ok(text) = CString::new(text) else { return false };
    lock(&LABELS).push((text, x, y, scale, rgba));
    true
}

/// The panel's size at scale 1, as fractions of the window.
fn panel_size(p: &OwnedPanel) -> (f32, f32) {
    let width = f32::from(p.columns) * COLUMN_W;
    let height: f32 = p.rows.iter().map(|r| row_height(r.band)).sum::<f32>() + 0.008;
    (width, height)
}

/// The scale that fits a panel of `size` into `room` (both width, height),
/// never above 1.
fn fit_scale(size: (f32, f32), room: (f32, f32)) -> f32 {
    if size.0 <= 0.0 || size.1 <= 0.0 || room.0 <= 0.0 || room.1 <= 0.0 {
        return 1.0;
    }
    (room.0 / size.0).min(room.1 / size.1).min(1.0)
}

/// One panel with its top left at (`x0`, `y0`), `scale` times its usual size.
fn draw_panel(vh: &Vh, p: &OwnedPanel, x0: f32, y0: f32, scale: f32) {
    let column = COLUMN_W * scale;
    let (width, height) = panel_size(p);
    let width = width * scale;
    let menu = p.rows.first().is_some_and(|r| r.band == 1);
    if menu {
        (vh.draw_rect)(x0 + 0.002, y0 + 0.004, width, height * scale, 0x0000_0048);
    }
    (vh.draw_rect)(x0, y0, width, height * scale, 0x0E15_20EF);
    if menu {
        (vh.draw_rect)(x0, y0, width, 0.003 * scale, 0x5AED_C5FF);
    }
    let mut y = y0 + 0.004 * scale;
    for r in &p.rows {
        let h = row_height(r.band) * scale;
        match r.band {
            1 => (vh.draw_rect)(x0, y, width, h, 0x172B_3AFF),
            2 => {
                (vh.draw_rect)(x0, y, width, h, 0x1B48_50FF);
                (vh.draw_rect)(x0, y, 0.003 * scale, h, 0x5AED_C5FF);
            }
            3 => (vh.draw_rect)(x0 + column, y + h / 2.0, width - 2.0 * column, 0.0015, 0xFFFF_FF40),
            5 => {
                let fill = f32::from(r.value) / 65535.0;
                (vh.draw_rect)(x0 + column, y + h * 0.35, (width - 2.0 * column) * fill, h * 0.3, rgba(r.rgb, 0xE0));
            }
            _ => {}
        }
        let size = if r.band == 4 { TEXT_H * 1.8 } else { TEXT_H } * scale;
        // A long address or version must leave room for its label.
        let pair = menu && r.spans.len() == 2 && r.spans[0].column == 1 && r.band != 1;
        let columns = usize::from(p.columns);
        let value_room = if pair { r.spans[1].chars.clamp(5, (columns * 2 / 3).max(5)) } else { 0 };
        for (i, s) in r.spans.iter().enumerate() {
            let right = if pair { i == 1 } else { s.column > 1 && usize::from(s.column) + s.chars + 1 >= columns };
            if menu && right && (s.text.to_bytes() == b"ON" || s.text.to_bytes() == b"off") {
                let on = s.text.to_bytes() == b"ON";
                let edge = x0 + width - 5.0 * column;
                let track = if on { 0x5AED_C5FF } else { 0x5C6D_7CFF };
                (vh.draw_rect)(edge, y + h * 0.29, 3.5 * column, h * 0.42, track);
                (vh.draw_rect)(edge + column * if on { 2.08 } else { 0.22 }, y + h * 0.35, 1.2 * column, h * 0.30, 0x0B16_1EFF);
                continue;
            }
            let (x, align) = if right { (x0 + width - column, 2) } else { (x0 + f32::from(s.column) * column, 0) };
            let room = if !pair { columns } else if right { value_room } else { columns.saturating_sub(value_room + 3) };
            let short = (menu && s.chars > room).then(|| cstring(&fit_text(&s.text.to_string_lossy(), room)));
            let text = short.as_ref().unwrap_or(&s.text);
            (vh.draw_text)(text.as_ptr(), x, y + (h - size) / 2.0, size, tone_colour(s.tone, s.rgb), align);
        }
        y += h;
    }
}

fn fit_text(text: &str, chars: usize) -> String {
    if text.chars().count() <= chars { return text.to_owned(); }
    let mut out: String = text.chars().take(chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

struct Tag {
    text: String,
    metrics: String,
    x: f32,
    y: f32,
    scale: f32,
    health: Option<f32>,
    urgent: bool,
}

static PARTNER_TAG: Mutex<Option<Tag>> = Mutex::new(None);
static RIDE_HINT: Mutex<Option<crate::hud::Hint>> = Mutex::new(None);

pub(crate) fn ride_hint(h: crate::hud::Hint) {
    #[cfg(unified)]
    {
        if crate::runtime::wingvin() { return crate::wingvin::ride_hint(h); }
        if crate::runtime::vodka() { return crate::standalone::ride_hint(h); }
    }
    *lock(&RIDE_HINT) = Some(h);
}

pub fn partner_tag(text: &str, metrics: &str, [x, y]: [f32; 2], scale: f32, health: Option<f32>, urgent: bool) {
    #[cfg(unified)]
    {
        if crate::runtime::wingvin() { return crate::wingvin::partner_tag(text, metrics, [x, y], scale, health, urgent); }
        if crate::runtime::vodka() { return crate::standalone::partner_tag(text, metrics, [x, y], scale, health, urgent); }
    }
    *lock(&PARTNER_TAG) = Some(Tag { text: text.into(), metrics: metrics.into(), x, y, scale, health, urgent });
}

fn draw_panels(vh: &Vh) {
    let prefs = *lock(&INTERFACE);
    let shapes = vh.shapes.as_ref().filter(|_| !prefs.basic_overlay);
    if let Some(h) = lock(&RIDE_HINT).take() {
        let left = 0.5 - h.width * 0.5;
        let top = 0.82 - 0.006 * h.scale;
        (vh.draw_rect)(left, top, h.width, 0.034 * h.scale, h.bg);
        (vh.draw_rect)(left, top, 0.002 * h.scale, 0.034 * h.scale, h.accent);
        (vh.draw_text)(cstring(&h.text).as_ptr(), 0.5, 0.82, TEXT_H * h.scale, h.accent, 1);
    }
    let mut tag = lock(&PARTNER_TAG).take();
    if let Some(t) = &mut tag {
        t.scale *= prefs.tag_percent as f32 / 100.;
    }
    if let (Some(s), Some(t)) = (shapes, &tag) {
        overlay::paint_tag(s, t);
    } else if let Some(Tag { text, metrics, x, y, scale, health, urgent }) = tag {
        let text = cstring(&format!("{}   {metrics}", fit_text(&text, 16)));
        let top = y - 0.044 * scale;
        let size = TEXT_H * scale;
        (vh.draw_text)(text.as_ptr(), x + 0.0008, top + 0.0016, size, 0x0509_10EF, 1);
        (vh.draw_text)(text.as_ptr(), x, top, size, if urgent { 0xFF86_80FF } else { 0xF5FA_FFFF }, 1);
        if let Some(hp) = health {
            let w = 0.062 * scale;
            let left = x - w * 0.5;
            let bar = top + 0.023 * scale;
            let color = if hp <= 0.25 { 0xFF69_65FF } else if hp <= 0.5 { 0xFFCA_62FF } else { 0x50E2_ADFF };
            (vh.draw_rect)(left - 0.001, bar - 0.0015, w + 0.002, 0.007, 0x050B_12EB);
            (vh.draw_rect)(left, bar, w, 0.004, 0x3141_4DFF);
            if hp > 0.0 { (vh.draw_rect)(left, bar, w * hp, 0.004, color); }
        }
    }
    for (text, x, y, scale, colour) in lock(&LABELS).drain(..) {
        (vh.draw_text)(text.as_ptr(), x, y, TEXT_H * scale, colour, 1);
    }
    let mut panels = lock(&PANELS);
    for (surface, panel) in panels.iter_mut().enumerate() {
        let Some(p) = panel else { continue };
        if surface == 0 && let Some(shapes) = shapes {
            overlay::paint(shapes, &p.rows, &mut p.layout, USING_PAD.load(Ordering::Relaxed));
        } else if surface == 0 {
            let factor = prefs.menu_percent as f32 / 100.;
            let size = panel_size(p);
            let scale = fit_scale(size, (0.40, 0.83)) * factor;
            let scaled = (size.0 * scale, size.1 * scale);
            draw_panel(vh, p, 0.028, 0.10, scale * fit_scale(scaled, (0.50, 0.83)));
        } else {
            draw_panel(vh, p, 0.985 - panel_size(p).0, 0.03, 1.0);
        }
    }
}

static API: Api = Api {
    size: std::mem::size_of::<Api>() as u32,
    version: VERSION,
    log,
    on_tick,
    invoke,
    key_pressed,
    key_down,
    native_exists,
    tick_count,
    on_command,
    reply,
    show_panel,
    hide_panel,
    notify,
    capture_input,
    pad: get_pad,
    pad_pressed,
    data_dir,
    on_unload,
    seconds,
    on_script_start,
    bare_content,
    want_text,
    typed,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_preferences_round_trip_and_reject_invalid_settings() {
        let m = larp_mod_api::Mod::new(&API, "bc_coop").unwrap();
        let mut store = larp_mod_api::store::Store::open(&m, "phase9_test_preferences");
        assert_eq!(Interface::load(&store), Interface::DEFAULT);
        let prefs = Interface { menu_percent: 125, tag_percent: 75, notifications: false, theme: 2, basic_overlay: true };
        prefs.write(&mut store);
        assert_eq!(Interface::load(&store), prefs);
        for (key, value) in [("menu_scale", "999"), ("partner_tag_scale", "78"), ("menu_theme", "unknown"), ("notifications", "invalid"), ("basic_overlay", "invalid")] {
            store.set(key, value);
        }
        assert_eq!(Interface::load(&store), Interface::DEFAULT);
    }

    #[test]
    fn disconnected_pad_backs_off_and_connected_pad_stays_responsive() {
        let now = Instant::now();
        let mut retry = None;
        assert!(!poll_pad(&mut retry, now, |_| false).1);
        assert!(!poll_pad(&mut retry, now, |_| panic!("polled too early")).1);
        let later = now + std::time::Duration::from_millis(500);
        assert!(poll_pad(&mut retry, later, |_| true).1);
        assert!(poll_pad(&mut retry, later, |_| true).1);
        assert!(!poll_pad(&mut retry, later, |_| false).1);
    }

    #[test]
    fn closed_menu_without_a_session_never_samples_the_game() {
        let _guard = crate::TEST_LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
        let m = larp_mod_api::Mod::new(&API, "bc_coop").unwrap();
        let settings = crate::settings::Settings::load(&m);
        let mut menu = larp_mod_api::menu::Menu::new("Bonnie & Clyde").key(settings.menu_key).width(46);
        let mut typing = None;
        let key = (settings.menu_key & 0xff) as usize;
        let mut state = crate::new_coop(settings);
        state.kept = crate::feature::kept_now(&state.features);
        *crate::coop() = Some(state);
        NATIVE_CALLS.with(|n| n.set(0));
        for _ in 0..1000 {
            crate::tick(&m, &mut menu, &mut typing);
        }
        let c = crate::coop().take().unwrap();
        assert_eq!(NATIVE_CALLS.with(|n| n.get()), 0);
        assert!(c.missing_natives.is_none() && c.me_state.is_none() && c.last_send.is_none());
        assert!(c.last_role_check.is_none() && c.last_snapshot.is_none());

        // Menu-key events must wake the same idle path and release capture.
        *crate::coop() = Some(c);
        for open in [true, false] {
            lock(&INPUT).pressed[key] = true;
            crate::tick(&m, &mut menu, &mut typing);
            lock(&INPUT).pressed[key] = false;
            assert_eq!(menu.is_open(), open);
            assert_eq!(CAPTURE.load(Ordering::Relaxed), open);
            if open {
                // Keep the same measured layout while idle in the menu.
                {
                    let mut panels = lock(&PANELS);
                    let panel = panels[0].as_mut().unwrap();
                    panel.layout = Some(overlay::exercise_menu(&panel.rows, true));
                }
                crate::tick(&m, &mut menu, &mut typing);
                assert!(lock(&PANELS)[0].as_ref().unwrap().layout.is_some());
                lock(&INPUT).pressed[13] = true;
                crate::tick(&m, &mut menu, &mut typing);
                lock(&INPUT).pressed[13] = false;
                crate::tick(&m, &mut menu, &mut typing);
                let panels = lock(&PANELS);
                let panel = panels[0].as_ref().unwrap();
                assert!(panel.layout.is_none());
                overlay::exercise_menu(&panel.rows, false);
            } else {
                assert!(lock(&PANELS)[0].is_none());
            }
            crate::tick(&m, &mut menu, &mut typing);
        }
        NATIVE_CALLS.with(|n| n.set(0));
        crate::tick(&m, &mut menu, &mut typing);
        assert_eq!(NATIVE_CALLS.with(|n| n.get()), 0);
        crate::coop().take();
    }

    #[test]
    fn first_polled_session_records_setup_work_and_teardown_then_goes_quiet() {
        let _guard = crate::TEST_LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
        use coop_net::{Drive, Me, Session, Timing};
        let m = larp_mod_api::Mod::new(&API, "bc_coop").unwrap();
        let settings = crate::settings::Settings::load(&m);
        let mut menu = larp_mod_api::menu::Menu::new("Bonnie & Clyde").key(settings.menu_key).width(46);
        let mut typing = None;
        let mut c = crate::new_coop(settings);
        let me = Me { name: "test".into(), role: None, code: "test".into(), version: crate::version() };
        let host = Session::host_on(0, me, Timing::default(), Drive::Polled).unwrap();
        crate::start_session(&m, &mut c, host);
        *crate::coop() = Some(c);
        for _ in 0..12 { crate::tick(&m, &mut menu, &mut typing); }
        {
            let mut guard = crate::coop();
            let c = guard.as_mut().unwrap();
            let report = crate::report::snapshot_report(c);
            for expected in ["native_audit_count=1", "session_setup_count=1", "net_poll_count=12",
                "session_warmup_count=8", "active_callback_count=12", "outside_callback_count=11"] {
                assert!(report.lines().any(|s| s == expected), "missing {expected}");
            }
            crate::end_session(&m, c, "test");
            assert!(c.last_safe_report.as_ref().unwrap().contains("final_cleanup_us="));
        }
        NATIVE_CALLS.with(|n| n.set(0));
        for _ in 0..300 { crate::tick(&m, &mut menu, &mut typing); }
        assert_eq!(NATIVE_CALLS.with(|n| n.get()), 0);
        crate::coop().take();
    }

    #[test]
    fn keys_type_what_a_us_keyboard_types() {
        let typed: String = [0x31, 0x30, 0xBE, 0x30, 0xBE, 0x30, 0xBE, 0x32].iter().filter_map(|&k| char_of(k, false)).collect();
        assert_eq!(typed, "10.0.0.2");
        assert_eq!(char_of(0xBA, true), Some(':'));
        assert_eq!(char_of(0x41, false), Some('a'));
        assert_eq!(char_of(0x41, true), Some('A'));
        assert_eq!(char_of(0x6E, false), Some('.'));
        assert_eq!(char_of(0x0D, false), Some('\r'));
        assert_eq!(char_of(0x70, false), None);
    }

    #[test]
    fn colours_are_rgba() {
        assert_eq!(rgba([0x12, 0x34, 0x56], 0x78), 0x1234_5678);
        assert_eq!(tone_colour(7, [1, 2, 3]), 0x0102_03FF);
    }

    #[test]
    fn not_under_vicehook_nothing_is_called() {
        assert!(!active());
        assert!(!invoke(1, std::ptr::null(), 0, std::ptr::null_mut()));
        assert!(spawn_ped(1, Vector3::new(0.0, 0.0, 0.0), 0.0).is_none());
    }
}

mod style;
pub(crate) fn parts_available() -> bool {
    vh().is_some_and(|api| {
        let s=&api.style;
        s.parts.is_some() && s.fits.is_some() && s.add.is_some() && s.uninstall.is_some()
    })
}
pub(crate) fn style_available() -> bool {
    vh().is_some_and(|api| {
        let s = &api.style;
        s.register.is_some() && s.worn.is_some() && s.equip.is_some() && s.remove.is_some()
    })
}

pub(crate) use style::{plate, set_plate, parts, install, uninstall, worn, queue, cancel, dressing};
use style::StyleApi;
