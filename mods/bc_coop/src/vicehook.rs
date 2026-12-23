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
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use larp_mod_api::{Api, CommandFn, Guid, RawPad, RawRow, ScriptStartFn, TickFn, VERSION, Vector3, pad};

type Module = *mut c_void;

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
    /// `nativeWatch` (ViceHook 0.10.0 and later).
    watch: Option<extern "C" fn(u64, NativeWatcher) -> i32>,
    base: Option<extern "C" fn() -> usize>,
    /// Fonts, shapes and pictures (VISE's ViceHook and other newer ones),
    /// for drawing the menu as a phone app.
    shapes: Option<Shapes>,
}

/// ViceHook's `NativeWatcher`: the native's id, the script's argument
/// cells and how many, and the result cells (null for none). Called on the
/// game thread that made the call, right after it: it must return at once,
/// call no natives and write nothing through its pointers.
pub type NativeWatcher = extern "C" fn(id: u64, args: *const u64, argc: i32, ret: *const u64);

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
    #[repr(C, align(16))]
    struct Id([u64; 2]);
    static SAME: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let base = game_base()?;
    let at = base + DOOR_OF_AT;
    // SAFETY: checked readable first.
    let same = || crate::glass::readable(at, DOOR_OF.len()) && unsafe { std::ptr::read_unaligned(at as *const [u8; 122]) } == DOOR_OF;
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
    static SAME: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let base = game_base()?;
    let at = base + HOLD_AT;
    // SAFETY: checked readable first.
    let same = || crate::glass::readable(at, HOLD.len()) && unsafe { std::ptr::read_unaligned(at as *const [u8; HOLD.len()]) } == HOLD;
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

/// Has `watcher` told of each call a game script makes to native `id`
/// (`nativeWatch`). False without ViceHook 0.10.0+, or when ViceHook
/// refuses it. Call from the script fiber; a reload forgets the watchers.
pub fn watch_native(id: u64, watcher: NativeWatcher) -> bool {
    vh().and_then(|v| v.watch).is_some_and(|f| f(id, watcher) != 0)
}

/// The overlay extensions in ViceHook's `main.h`.
struct Shapes {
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
/// A pad was used last, not the keyboard: the phone app shows its buttons.
static USING_PAD: AtomicBool = AtomicBool::new(false);
/// Buttons (`larp_mod_api::pad`) the game's own menu controls say are held,
/// read by the phone app for pads ViceHook does not see; added to the
/// pad's at the next tick.
static GAME_PAD: AtomicU32 = AtomicU32::new(0);
/// What ViceHook's own pad read gave last: XInput's buttons, and whether
/// a pad was there (bit 31).
static VH_PAD: AtomicU32 = AtomicU32::new(0);

/// The buttons the game's menu controls hold now, for the next tick.
pub fn set_game_pad(buttons: u32) {
    GAME_PAD.store(buttons, Ordering::Relaxed);
}

/// ViceHook's pad as read last: `None` without `getPadState`, else whether
/// a pad is there and its XInput buttons.
pub fn vicehook_pad() -> Option<(bool, u16)> {
    vh()?.pad?;
    let v = VH_PAD.load(Ordering::Relaxed);
    Some((v & 1 << 31 != 0, (v & 0xFFFF) as u16))
}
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

/// "ViceHook 0.3.3 on game 1794606036", for the log.
pub fn describe() -> Option<String> {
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
        PROCESS_ATTACH => attach(module),
        // With `reserved` set the process is ending: ViceHook may be gone
        // already, and Windows tears everything down anyway.
        PROCESS_DETACH if reserved.is_null() => detach(module),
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
    Some(Vh {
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
        // SAFETY: as above (0.10.0 and later).
        watch: get(module, c"nativeWatch").map(|p| unsafe { std::mem::transmute::<*mut c_void, extern "C" fn(u64, NativeWatcher) -> i32>(p) }),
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
    pad_before: 0,
    pad_pressed: 0,
});

/// The character a key types on a US layout, or a control character for
/// Enter, Backspace, Escape and Tab. Enough for addresses, codes and names.
pub fn char_of(vk: u32, shift: bool) -> Option<char> {
    const SHIFTED_DIGITS: &[u8; 10] = b")!@#$%^&*(";
    let c = match vk {
        0x08 => '\u{8}',
        0x09 => '\t',
        0x0D => '\r',
        0x1B => '\u{1b}',
        0x20 => ' ',
        0x30..=0x39 if shift => SHIFTED_DIGITS[(vk - 0x30) as usize] as char,
        0x30..=0x39 => char::from(b'0' + (vk - 0x30) as u8),
        0x41..=0x5A if shift => char::from(b'A' + (vk - 0x41) as u8),
        0x41..=0x5A => char::from(b'a' + (vk - 0x41) as u8),
        0x60..=0x69 => char::from(b'0' + (vk - 0x60) as u8),
        0x6E => '.',
        0x6D => '-',
        0xBA => if shift { ':' } else { ';' },
        0xBB => if shift { '+' } else { '=' },
        0xBC => if shift { '<' } else { ',' },
        0xBD => if shift { '_' } else { '-' },
        0xBE => if shift { '>' } else { '.' },
        0xBF => if shift { '?' } else { '/' },
        0xDB => if shift { '{' } else { '[' },
        0xDD => if shift { '}' } else { ']' },
        _ => return None,
    };
    Some(c)
}

extern "C" fn on_key(key: u32, _repeats: u16, _scan: u8, _extended: i32, _alt: i32, was_down: i32, up_now: i32) {
    let mut i = lock(&INPUT);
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
            i.text.push_back(c as u32);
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
    i.pressed = std::mem::replace(&mut i.went_down, [false; 256]);
    VH_PAD.store(u32::from(p.buttons) | if connected { 1 << 31 } else { 0 }, Ordering::Relaxed);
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
    let game = GAME_PAD.load(Ordering::Relaxed);
    let connected = connected || game != 0;
    let buttons = map.iter().filter(|(xi, _)| x & xi != 0).fold(game, |b, (_, l)| b | l);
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
    i.pad_pressed = buttons & !i.pad_before;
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
}

static PANELS: Mutex<[Option<OwnedPanel>; 2]> = Mutex::new([None, None]);

extern "C" fn show_panel(surface: u32, columns: u16, rows: *const RawRow, row_count: u32) -> bool {
    if surface > 1 || (rows.is_null() && row_count > 0) || columns == 0 {
        return false;
    }
    // SAFETY: `row_count` rows, each with `span_count` spans, by the ABI.
    let rows = if row_count == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(rows, row_count as usize) } };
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
    lock(&PANELS)[surface as usize] = Some(OwnedPanel { columns, rows: owned });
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
    if !active() {
        return false;
    }
    let Ok(text) = CString::new(text) else { return false };
    lock(&LABELS).push((text, x, y, scale, rgba));
    true
}

/// Where the menu surface is drawn instead of the left side: the phone's
/// screen (x, y, w, h as fractions of the window) and the words for its
/// status bar. See `phone.rs`.
static IN_PHONE: Mutex<Option<InPhone>> = Mutex::new(None);

/// Where and how the menu is drawn as a phone app.
struct InPhone {
    /// The phone's screen: x, y, w, h as fractions of the window.
    rect: [f32; 4],
    /// The window's width over its height (for round corners and a square icon).
    aspect: f32,
    status: CString,
}

/// Draws the menu surface on the phone's screen (`Some`: the screen, the
/// window's width over its height, the status bar's words), or back on the
/// left side (`None`).
pub fn menu_in_phone(at: Option<([f32; 4], f32, &str)>) {
    *lock(&IN_PHONE) = at.map(|(rect, aspect, status)| InPhone { rect, aspect, status: cstring(status) });
}

/// The menu surface is drawn into the phone's picture (`menu_picture`)
/// instead of on the screen. See `phone.rs`.
static INTO_PICTURE: AtomicBool = AtomicBool::new(false);

/// What the last picture of the menu drew, to make a new one only when
/// something changed.
static LAST_PICTURE: Mutex<Vec<Op>> = Mutex::new(Vec::new());

/// Draws the menu surface into the phone's picture (true), which keeps it
/// off the screen, or back on the screen (false).
pub fn menu_into_picture(on: bool) {
    INTO_PICTURE.store(on, Ordering::Relaxed);
    lock(&LAST_PICTURE).clear();
}

/// The menu as the phone app, drawn into a `w` by `h` RGBA picture, with
/// `status` in its status bar; `None` when the menu isn't up or nothing
/// changed since the last picture.
pub fn menu_picture(w: usize, h: usize, status: &str) -> Option<Vec<u8>> {
    let ops = {
        let panels = lock(&PANELS);
        let p = panels[0].as_ref()?;
        phone_app_layout(p, [0.0, 0.0, 1.0, 1.0], w as f32 / h as f32, status, USING_PAD.load(Ordering::Relaxed))
    };
    let mut last = lock(&LAST_PICTURE);
    if *last == ops {
        return None;
    }
    let px = draw_picture(&ops, w, h);
    *last = ops;
    Some(px)
}


/// Whether the menu is on a page below its first (its title has a " > ").
pub fn menu_nested() -> bool {
    lock(&PANELS)[0].as_ref().is_some_and(|p| {
        p.rows.iter().find(|r| r.band == 1).and_then(|r| r.spans.first()).is_some_and(|s| s.text.to_string_lossy().contains(" > "))
    })
}

/// Draws the app's operations into a `w` by `h` picture: the window they
/// were laid out for is the picture.
fn draw_picture(ops: &[Op], w: usize, h: usize) -> Vec<u8> {
    use crate::raster;
    let mut c = raster::Canvas::new(w, h, 0x0000_00FF);
    let (fw, fh) = (w as f32, h as f32);
    let xy = |pts: &[f32]| pts.as_chunks::<2>().0.iter().flat_map(|&[x, y]| [x * fw, y * fh]).collect::<Vec<f32>>();
    for op in ops {
        match op {
            Op::Poly(pts, colour) => c.fill_poly(&xy(pts), *colour),
            Op::Line([x1, y1, x2, y2], width, colour) => c.line([x1 * fw, y1 * fh, x2 * fw, y2 * fh], width * fh, *colour),
            Op::Text(text, x, y, size, colour, align, font) => {
                let f = if *font == 2 { raster::bold() } else { raster::regular() };
                if let Some(f) = f {
                    c.text(f, text, x * fw, y * fh, size * fh, *colour, *align);
                }
            }
            Op::Icon([x, y, iw, ih]) => {
                let (size, rgba) = crate::phone::icon_pixels();
                c.image(rgba, size as usize, size as usize, [x * fw, y * fh, iw * fw, ih * fh]);
            }
        }
    }
    c.px
}

/// The app's icon for the header, as ViceHook's texture (0: not made yet,
/// -1: could not be).
static ICON_TEXTURE: Mutex<i32> = Mutex::new(0);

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

/// The menu surface as an app on the phone: the phone's screen covered, a
/// status bar along its top, and the panel under it, made smaller to fit.
fn draw_in_phone(vh: &Vh, p: &OwnedPanel, rect: [f32; 4], status: &CStr) {
    let [x, y, w, h] = rect;
    (vh.draw_rect)(x, y, w, h, 0x080A_0EFF);
    let bar = h * 0.055;
    (vh.draw_rect)(x, y, w, bar, 0x1C3F_6CFF);
    let text = TEXT_H * 0.8;
    let pad = w * 0.04;
    (vh.draw_text)(c"Co-op".as_ptr(), x + pad, y + (bar - text) / 2.0, text, 0xFFFF_FFFF, 0);
    (vh.draw_text)(status.as_ptr(), x + w - pad, y + (bar - text) / 2.0, text, 0xC8DC_F0FF, 2);
    let room = (w - 2.0 * pad, h - bar - 2.0 * pad);
    let scale = fit_scale(panel_size(p), room);
    draw_panel(vh, p, x + pad, y + bar + pad, scale);
}

// ---- The menu as a phone app ------------------------------------------------

/// Colours of the app, after its icon (0xRRGGBBAA).
mod app_colour {
    pub const GLASS: u32 = 0x0E15_20FF;
    pub const RULE: u32 = 0xFFFF_FF1C;
    pub const PICK: u32 = 0x1B48_50FF;
    pub const TEXT: u32 = 0xF4F2_FFFF;
    pub const DIM: u32 = 0x8C88_AAFF;
    pub const VALUE: u32 = 0x5AED_C5FF;
    pub const FIELD: u32 = 0x172B_3AFF;
    pub const TOAST: u32 = 0x2037_47F0;
}

/// One thing to draw. Lengths are fractions of the window.
#[derive(Debug, Clone, PartialEq)]
enum Op {
    Poly(Vec<f32>, u32),
    /// x1, y1, x2, y2, width (of the window's height), colour.
    Line([f32; 4], f32, u32),
    /// Text, x, y (top), size, colour, align (0 left, 1 centre, 2 right), font.
    Text(String, f32, f32, f32, u32, i32, i32),
    /// The app's icon: x, y, w, h.
    Icon([f32; 4]),
}

/// A rectangle with round corners of `r` (a fraction of the window's
/// height) as a polygon, on a window `aspect` wide to 1 high.
fn round_rect(x: f32, y: f32, w: f32, h: f32, r: f32, aspect: f32) -> Vec<f32> {
    let ry = r.min(h / 2.0);
    let rx = (r / aspect).min(w / 2.0);
    let mut pts = Vec::with_capacity(56);
    // Corners clockwise from the top right, 7 points each.
    for (cx, cy, from) in [(x + w - rx, y + ry, -90.0f32), (x + w - rx, y + h - ry, 0.0), (x + rx, y + h - ry, 90.0), (x + rx, y + ry, 180.0)] {
        for i in 0..7 {
            let t = (from + 15.0 * i as f32).to_radians();
            pts.push(cx + rx * t.cos());
            pts.push(cy + ry * t.sin());
        }
    }
    pts
}

/// `text` cut to `chars` characters, with an ellipsis when cut.
fn fit_text(text: &str, chars: usize) -> String {
    if text.chars().count() <= chars {
        return text.to_string();
    }
    let keep = chars.saturating_sub(1);
    format!("{}…", text.chars().take(keep).collect::<String>().trim_end())
}

/// What the app draws for the menu panel `p` on the phone's screen `rect`
/// of a window `aspect` wide to 1 high. The panel's rows come as the menu
/// makes them: a title, items (a label at column 1, a value at the right
/// edge), notes (one span at column 0: "more" lines, the status, the typed
/// text), rules, and the key hints last.
fn phone_app_layout(p: &OwnedPanel, rect: [f32; 4], aspect: f32, status: &str, using_pad: bool) -> Vec<Op> {
    use app_colour::*;
    let [x, y, w, h] = rect;
    let aspect = if aspect.is_finite() && aspect > 0.1 { aspect } else { 16.0 / 9.0 };
    // A length of `v` phone heights, across and down.
    let across = |v: f32| v * h / aspect;
    let down = |v: f32| v * h;
    let mut ops = Vec::new();
    let text_of = |s: &OwnedSpan| s.text.to_string_lossy().into_owned();
    // Average width of a character `size` high, across.
    let chars_in = |room: f32, size: f32| ((room / (size * 0.52 / aspect)).floor() as usize).max(4);

    let rows = &p.rows;
    let title = rows.iter().find(|r| r.band == 1).and_then(|r| r.spans.first()).map(text_of).unwrap_or_default();
    let hint = rows.last().filter(|r| r.band == 0 && r.spans.len() == 1 && r.spans[0].column == 0).map(|r| text_of(&r.spans[0]));
    let typing = hint.as_deref().is_some_and(|t| t.contains("Esc"));
    let body_end = if hint.is_some() { rows.len() - 1 } else { rows.len() };
    // The rows between the title and the hints, without the rule before the hints.
    let mut body: Vec<&OwnedRow> = rows[..body_end].iter().filter(|r| r.band != 1).collect();
    while body.last().is_some_and(|r| r.band == 3) {
        body.pop();
    }
    // A note after the last rule is the menu's status line: a toast.
    let is_note = |r: &OwnedRow| r.band == 0 && r.spans.len() == 1 && r.spans[0].column == 0;
    let toast = match body.as_slice() {
        [.., rule, last] if rule.band == 3 && is_note(last) && !typing => {
            let t = text_of(&last.spans[0]).trim().to_string();
            body.truncate(body.len() - 2);
            Some(t)
        }
        _ => None,
    };

    // The glass.
    let r = 0.045;
    ops.push(Op::Poly(round_rect(x, y, w, h, down(r), aspect), GLASS));
    let pad = across(0.05);
    // Status bar.
    let bar = down(0.05);
    ops.push(Op::Text(fit_text(status, chars_in(w - 2.0 * pad, down(0.019))), x + pad, y + down(0.017), down(0.019), DIM, 0, 3));
    // Header: the icon, the app's name, the page.
    let head_top = y + bar;
    let icon = down(0.072);
    ops.push(Op::Icon([x + pad, head_top + down(0.012), across(0.072), icon]));
    let name_x = x + pad + across(0.072) + across(0.03);
    ops.push(Op::Text("Co-op".into(), name_x, head_top + down(0.008), down(0.040), TEXT, 0, 2));
    let page = title.rsplit(" > ").next().unwrap_or("").trim();
    let page = if title.contains(" > ") { page } else { "Home" };
    ops.push(Op::Text(fit_text(page, chars_in(x + w - pad - name_x, down(0.024))), name_x, head_top + down(0.054), down(0.024), DIM, 0, 3));
    let head_end = head_top + down(0.10);
    ops.push(Op::Line([x + pad, head_end, x + w - pad, head_end], 0.0012, RULE));

    // Footer and toast.
    let foot = down(0.055);
    let foot_top = y + h - foot;
    ops.push(Op::Line([x + pad, foot_top, x + w - pad, foot_top], 0.0012, RULE));
    // Typing is the keyboard's alone; the rest goes by what was used last.
    let keys = match (typing, using_pad) {
        (true, _) => "Enter OK    Esc Cancel    Bksp Delete",
        (false, true) => "A Select    B Back    D-pad Change",
        (false, false) => "Enter Select    Bksp Back    Left/Right Change",
    };
    ops.push(Op::Text(fit_text(keys, chars_in(w - 2.0 * pad, down(0.019))), x + w / 2.0, foot_top + down(0.018), down(0.019), DIM, 1, 3));
    let mut list_bottom = foot_top - down(0.01);
    if let Some(t) = &toast {
        let th = down(0.05);
        let ty = list_bottom - th;
        ops.push(Op::Poly(round_rect(x + pad, ty, w - 2.0 * pad, th, down(0.02), aspect), TOAST));
        ops.push(Op::Text(fit_text(t, chars_in(w - 4.0 * pad, down(0.021))), x + w / 2.0, ty + down(0.014), down(0.021), TEXT, 1, 0));
        list_bottom = ty - down(0.01);
    }

    // The list, made smaller if it would not fit.
    let tall = |r: &OwnedRow| match r.band {
        3 => 0.018,
        4 => 0.08,
        5 => 0.04,
        _ if is_note(r) && typing => 0.075,
        _ if is_note(r) => 0.038,
        _ => 0.064,
    };
    let list_top = head_end + down(0.012);
    let need: f32 = body.iter().map(|r| down(tall(r))).sum();
    let room = (list_bottom - list_top).max(0.0);
    let k = if need > room && need > 0.0 { (room / need).max(0.5) } else { 1.0 };
    let mut at = list_top;
    let mut last_item = false;
    for row in body {
        let rh = down(tall(row)) * k;
        if at + rh > list_bottom + 0.0005 {
            break;
        }
        let selected = row.band == 2;
        match row.band {
            3 => {
                ops.push(Op::Line([x + pad, at + rh / 2.0, x + w - pad, at + rh / 2.0], 0.0015, RULE));
                last_item = false;
            }
            5 => {
                let fill = f32::from(row.value) / 65535.0;
                ops.push(Op::Poly(round_rect(x + pad, at + rh * 0.35, w - 2.0 * pad, rh * 0.3, rh * 0.15, aspect), FIELD));
                if fill > 0.0 {
                    ops.push(Op::Poly(round_rect(x + pad, at + rh * 0.35, (w - 2.0 * pad) * fill, rh * 0.3, rh * 0.15, aspect), rgba(row.rgb, 0xFF)));
                }
            }
            _ if is_note(row) && typing => {
                ops.push(Op::Poly(round_rect(x + pad, at + rh * 0.12, w - 2.0 * pad, rh * 0.76, down(0.02), aspect), FIELD));
                let size = down(0.028) * k;
                let t = text_of(&row.spans[0]).trim().to_string();
                ops.push(Op::Text(fit_text(&t, chars_in(w - 4.0 * pad, size)), x + 2.0 * pad, at + (rh - size) / 2.0, size, TEXT, 0, 0));
            }
            _ if is_note(row) => {
                let size = down(0.019) * k;
                let t = text_of(&row.spans[0]).trim().to_string();
                // The menu's "^ 3 more" and "v 3 more".
                let t = match t.split_once(' ') {
                    Some(("^", n)) => format!("{} above", n.trim()),
                    Some(("v", n)) => format!("{} below", n.trim()),
                    _ => t,
                };
                ops.push(Op::Text(fit_text(&t, chars_in(w - 2.0 * pad, size)), x + w / 2.0, at + (rh - size) / 2.0, size, DIM, 1, 3));
                last_item = false;
            }
            _ => {
                if last_item && !selected {
                    ops.push(Op::Line([x + pad, at, x + w - pad, at], 0.0010, RULE));
                }
                if selected {
                    ops.push(Op::Poly(round_rect(x + across(0.025), at + rh * 0.08, w - 2.0 * across(0.025), rh * 0.84, down(0.022), aspect), PICK));
                }
                let size = if row.band == 4 { down(0.036) } else { down(0.026) } * k;
                let ty = at + (rh - size) / 2.0;
                let mut label = String::new();
                let mut value = None;
                for s in &row.spans {
                    let right = s.column > 1 && usize::from(s.column) + s.chars + 1 >= usize::from(p.columns);
                    if right {
                        value = Some((text_of(s), s.tone, s.rgb));
                    } else {
                        label.push_str(text_of(s).trim());
                    }
                }
                let room = w - 2.0 * pad;
                let value_chars = value.as_ref().map_or(0, |(v, _, _)| v.chars().count().min(14));
                let label_chars = chars_in(room, size).saturating_sub(value_chars + 2).max(6);
                let label_colour = if selected { TEXT } else if row.spans.first().is_some_and(|s| s.tone == 2) { DIM } else { TEXT };
                ops.push(Op::Text(fit_text(&label, label_chars), x + pad, ty, size, label_colour, 0, 0));
                if let Some((v, tone, rgb)) = value {
                    let colour = if selected { TEXT } else if tone == 3 || tone == 0 { VALUE } else { tone_colour(tone, rgb) };
                    ops.push(Op::Text(fit_text(&v, 14), x + w - pad, ty, size, colour, 2, 0));
                }
                last_item = !selected;
            }
        }
        at += rh;
    }
    ops
}

/// Draws the menu as an app on the phone's screen, with ViceHook's
/// fonts, shapes and pictures.
fn draw_phone_app(s: &Shapes, p: &OwnedPanel, at: &InPhone) {
    let status = at.status.to_string_lossy();
    for op in phone_app_layout(p, at.rect, at.aspect, &status, USING_PAD.load(Ordering::Relaxed)) {
        match op {
            Op::Poly(pts, colour) => (s.poly)(pts.as_ptr(), (pts.len() / 2) as i32, colour),
            Op::Line([x1, y1, x2, y2], width, colour) => (s.line)(x1, y1, x2, y2, width, colour),
            Op::Text(text, x, y, size, colour, align, font) => {
                let text = cstring(&text);
                (s.text_font)(text.as_ptr(), x, y, size, colour, align, font);
            }
            Op::Icon([x, y, w, h]) => {
                let texture = icon_texture(s);
                if texture > 0 {
                    (s.image)(texture, x, y, w, h, 1.0);
                }
            }
        }
    }
}

/// The app's icon as a ViceHook texture, made once.
fn icon_texture(s: &Shapes) -> i32 {
    let mut t = lock(&ICON_TEXTURE);
    if *t == 0 {
        *t = -1;
        if let Some(make) = s.texture_from_pixels {
            let (size, rgba) = crate::phone::icon_pixels();
            let pixels = premultiplied_bgra(rgba);
            let id = make(pixels.as_ptr(), size as i32, size as i32);
            if id > 0 {
                *t = id;
            }
        }
    }
    *t
}

/// RGBA bytes to premultiplied 0xAARRGGBB words.
fn premultiplied_bgra(rgba: &[u8]) -> Vec<u32> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .map(|c| {
            let a = u32::from(c[3]);
            let pm = |v: u8| (u32::from(v) * a + 127) / 255;
            a << 24 | pm(c[0]) << 16 | pm(c[1]) << 8 | pm(c[2])
        })
        .collect()
}

struct Tag {
    text: CString,
    x: f32,
    y: f32,
    scale: f32,
    health: Option<f32>,
    urgent: bool,
}

static PARTNER_TAG: Mutex<Option<Tag>> = Mutex::new(None);

pub fn partner_tag(text: &str, x: f32, y: f32, scale: f32, health: Option<f32>, urgent: bool) {
    if let Ok(text) = CString::new(text) {
        *lock(&PARTNER_TAG) = Some(Tag { text, x, y, scale, health, urgent });
    }
}

fn draw_panels(vh: &Vh) {
    if let Some(Tag { text, x, y, scale, health, urgent }) = lock(&PARTNER_TAG).take() {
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
    let phone = lock(&IN_PHONE);
    let panels = lock(&PANELS);
    for (surface, panel) in panels.iter().enumerate() {
        let Some(p) = panel else { continue };
        match (surface, phone.as_ref()) {
            (0, _) if INTO_PICTURE.load(Ordering::Relaxed) => {}
            (0, Some(at)) => match vh.shapes.as_ref() {
                Some(s) => draw_phone_app(s, p, at),
                None => draw_in_phone(vh, p, at.rect, &at.status),
            },
            (0, None) => draw_panel(vh, p, 0.028, 0.10, fit_scale(panel_size(p), (0.40, 0.83))),
            _ => draw_panel(vh, p, 0.985 - panel_size(p).0, 0.03, 1.0),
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
        let m = larp_mod_api::Mod::new(&API, "bc_coop").unwrap();
        let settings = crate::settings::Settings::load(&m);
        let mut menu = larp_mod_api::menu::Menu::new("Test").key(settings.menu_key);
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
        assert!(!c.natives_checked && c.me_state.is_none() && c.last_send.is_none());
        assert!(c.last_role_check.is_none() && c.last_snapshot.is_none());
        assert!(!c.phone.needs_tick(c.settings.phone_app));

        // Menu-key events must wake the same idle path and release capture.
        *crate::coop() = Some(c);
        for open in [true, false] {
            lock(&INPUT).pressed[key] = true;
            crate::tick(&m, &mut menu, &mut typing);
            lock(&INPUT).pressed[key] = false;
            assert_eq!(menu.is_open(), open);
            assert_eq!(CAPTURE.load(Ordering::Relaxed), open);
            crate::tick(&m, &mut menu, &mut typing);
        }
        NATIVE_CALLS.with(|n| n.set(0));
        crate::tick(&m, &mut menu, &mut typing);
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

    /// A Settings page as the menu sends it: 46 columns.
    fn settings_page() -> OwnedPanel {
        let span = |column: u16, text: &str, tone: u8| OwnedSpan { text: cstring(text), chars: text.chars().count(), column, tone, rgb: [0; 3] };
        let row = |band: u8, spans: Vec<OwnedSpan>| OwnedRow { spans, band, rgb: [0; 3], value: 0 };
        let item = |label: &str, value: &str, selected: bool| {
            let mut spans = vec![span(1, label, if selected { 1 } else { 0 })];
            if !value.is_empty() {
                spans.push(span(46 - value.chars().count() as u16 - 1, value, 3));
            }
            row(if selected { 2 } else { 0 }, spans)
        };
        OwnedPanel {
            columns: 46,
            rows: vec![
                row(1, vec![span(0, "Bonnie & Clyde > Settings", 1)]),
                item("Your name", "Player", false),
                item("Host on UDP port", "30140", true),
                item("Go down at health (0: at 1)", "0", false),
                item("Bleed out after (s)", "45", false),
                item("Watch partner while down", "On", false),
                item("Offer to jump to host after cutscenes", "On", false),
                item("Co-op app on the phone (VISE)", "On", false),
                item("Phone app screen position", ">", false),
                row(0, vec![span(0, "  v 4 more", 2)]),
                row(3, vec![]),
                row(0, vec![span(0, " the Co-op app is drawn at 0.670,0.445,0.130,0.485", 4)]),
                row(3, vec![]),
                row(0, vec![span(0, " Enter ok  Bksp back  </> change", 2)]),
            ],
        }
    }

    #[test]
    fn the_phone_app_stays_on_the_glass_and_reads_like_one() {
        let rect = [0.670, 0.445, 0.130, 0.485];
        let ops = phone_app_layout(&settings_page(), rect, 3440.0 / 1440.0, "Not in a session", false);
        let inside = |x: f32, y: f32| x >= rect[0] - 1e-4 && x <= rect[0] + rect[2] + 1e-4 && y >= rect[1] - 1e-4 && y <= rect[1] + rect[3] + 1e-4;
        for op in &ops {
            match op {
                Op::Poly(p, _) => assert!(p.chunks(2).all(|c| inside(c[0], c[1])), "{op:?}"),
                Op::Line([x1, y1, x2, y2], ..) => assert!(inside(*x1, *y1) && inside(*x2, *y2), "{op:?}"),
                Op::Text(_, x, y, size, ..) => assert!(inside(*x, *y) && inside(*x, y + size), "{op:?}"),
                Op::Icon([x, y, w, h]) => assert!(inside(*x, *y) && inside(x + w, y + h)),
            }
        }
        let texts: Vec<&str> = ops.iter().filter_map(|o| if let Op::Text(t, ..) = o { Some(t.as_str()) } else { None }).collect();
        assert!(texts.contains(&"Settings"), "the page is named: {texts:?}");
        assert!(texts.contains(&"Co-op"));
        assert!(texts.iter().any(|t| t.starts_with("Enter Select")), "phone hints, not the menu's: {texts:?}");
        assert!(!texts.iter().any(|t| t.contains("</>")));
        assert!(texts.iter().any(|t| t.starts_with("the Co-op app is drawn")), "the status as a toast");
        assert_eq!(ops.iter().filter(|o| matches!(o, Op::Poly(_, c) if *c == app_colour::PICK)).count(), 1, "one highlighted row");
        assert!(ops.iter().any(|o| matches!(o, Op::Icon(_))));
        // The icon is square on the screen.
        let Some(Op::Icon([_, _, w, h])) = ops.iter().find(|o| matches!(o, Op::Icon(_))) else { unreachable!() };
        assert!((w * 3440.0 - h * 1440.0).abs() < 0.5);
        // BC_COOP_DUMP=path writes the drawing for tools/preview_phone_app.py.
        if let Ok(path) = std::env::var("BC_COOP_DUMP") {
            let lines: Vec<String> = ops.iter().map(|o| format!("{o:?}")).collect();
            std::fs::write(path, lines.join("\n")).unwrap();
        }
    }

    #[test]
    fn the_phone_picture_is_the_app_drawn_on_its_glass() {
        let ops = phone_app_layout(&settings_page(), [0.0, 0.0, 1.0, 1.0], 576.0 / 1024.0, "Not in a session", false);
        let px = draw_picture(&ops, 576, 1024);
        assert_eq!(px.len(), 576 * 1024 * 4);
        let at = |x: usize, y: usize| [px[(y * 576 + x) * 4], px[(y * 576 + x) * 4 + 1], px[(y * 576 + x) * 4 + 2]];
        // Round corners leave the corner black; the glass is the app's colour.
        assert_eq!(at(0, 0), [0, 0, 0]);
        let glass = app_colour::GLASS.to_be_bytes();
        assert_eq!(at(288, 1000), [glass[0], glass[1], glass[2]]);
        // The highlighted row is drawn somewhere down the left edge.
        let pick = app_colour::PICK.to_be_bytes();
        assert!((0..1024).any(|y| at(30, y) == [pick[0], pick[1], pick[2]]));
        // BC_COOP_PICTURE=path writes the picture as raw RGBA, 576x1024.
        if let Ok(path) = std::env::var("BC_COOP_PICTURE") {
            std::fs::write(path, &px).unwrap();
        }
    }

    #[test]
    fn with_a_pad_the_app_shows_its_buttons() {
        let ops = phone_app_layout(&settings_page(), [0.670, 0.445, 0.130, 0.485], 16.0 / 9.0, "", true);
        assert!(ops.iter().any(|o| matches!(o, Op::Text(t, ..) if t.starts_with("A Select"))));
    }

    #[test]
    fn long_words_are_cut_with_an_ellipsis() {
        assert_eq!(fit_text("Offer to jump to host after cutscenes", 12), "Offer to ju…");
        assert_eq!(fit_text("On", 12), "On");
    }

    #[test]
    fn colours_premultiply_into_bgra_words() {
        assert_eq!(premultiplied_bgra(&[255, 128, 0, 255, 255, 255, 255, 0, 200, 100, 50, 128]), vec![0xFFFF_8000, 0, 0x8064_3219]);
    }

    #[test]
    fn the_menu_shrinks_to_fit_the_phone() {
        // The 46-column menu, 0.294 wide, in a phone screen 0.175 wide.
        let s = fit_scale((0.294, 0.5), (0.161, 0.42));
        assert!((s - 0.161 / 0.294).abs() < 1e-6, "width decides: {s}");
        assert!((fit_scale((0.2, 0.9), (0.4, 0.45)) - 0.5).abs() < 1e-6, "height decides");
        assert_eq!(fit_scale((0.1, 0.1), (0.5, 0.5)), 1.0, "never larger than usual");
        assert_eq!(fit_scale((0.1, 0.1), (0.0, 0.5)), 1.0, "no room given: as usual");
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
