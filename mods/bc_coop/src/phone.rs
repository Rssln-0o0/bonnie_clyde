//! The co-op menu as an app on the game's own phone.
//!
//! VISE (the VI Script Extender, https://github.com/letilav0/VISE) puts
//! mods' tiles on the phone's home grid. Its core, `vise_core.dll`, hands
//! native plugins the same game-UI table its Luau scripts use
//! (`vise_core_get_gameui_api`, `vise/game_ui.hpp`); FruitBowl's apps are
//! made the same way. Here that table gives the phone one more tile,
//! "Co-op", with an icon drawn in code, and says when it is opened.
//!
//! The phone has no screen of its own for a mod's app, so when the tile is
//! opened the co-op menu is drawn over the phone's screen (VISE's
//! `phone_screen_rect`, as its `phone_app.luau` does), and the phone is
//! marked as ours (`phone_overlay_set`) until Backspace leaves the menu or
//! the phone is put away. The game's input is held for a moment after, so
//! the Backspace that left the menu does not also put the phone away.
//!
//! While the app is up, the phone behind it and the player are kept still:
//! each tick the game's own control actions for the phone, its menus and
//! play are switched off (`DISABLE_CONTROL_ACTION`, as VISE's menus do),
//! for the keyboard and every pad the game reads. The menu reads the keys
//! and the pad from ViceHook, under the game's controls, so it still works.
//!
//! Without VISE, or on a game build VISE has not checked, nothing here runs
//! and the menu key opens the menu as before. Only under ViceHook: larp
//! draws the menu itself and cannot place it on the phone.

use std::ffi::{CStr, c_char, c_void};

use larp_mod_api::natives as n;
use larp_mod_api::{Args, Mod, pad};
use larp_mod_api::menu::Menu;

/// Test 22, on a timer from the app's opening (ms): a dry announce
/// (Weather's field as it is: Test 21 found these safe), then the key of
/// the picture the screen file already loaded (`gta6coop_screen`), then
/// our latest picture's. Pictures go in as they change only after that.
const PROBE_STEPS: [u64; 3] = [500, 2500, 6000];
/// name64("gta6coop_screen"), the screen file's own picture.
const SCREEN_FILE_KEY: u64 = 0xd563_0d25_1068_3c12;

use crate::debug::dlog;
use crate::vicehook;

type Module = *mut c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Module;
    fn GetProcAddress(module: Module, name: *const c_char) -> *mut c_void;
}

/// The game's picture-only phone app (`app_texture_display_only`), as the
/// scripts' app table numbers it.
const PICTURE_APP_ID: u32 = 302_610_546;


/// The two names the menu's pictures take turns under: the screen loads a
/// picture when the key in Weather's field changes, so each new picture
/// goes under the name not on screen.
const TURN_NAMES: [&CStr; 2] = [c"gta6coop_screen_a", c"gta6coop_screen_b"];

/// Ticks between pictures of the menu at most (about 1/15 s).
const PICTURE_EVERY: u64 = 2;

/// The tile test: opening the Co-op tile draws nothing, so what the game
/// itself shows under it can be seen (and its UI objects are logged).
const TILE_TEST: bool = true;
/// Test 33's watch for the event sender (a 2-minute memory search, then
/// hardware watches): found it, so off.
const EVENT_WATCH: bool = false;
/// Test 36: an execute watch on the event sender, to compare a tile
/// press's event with ours.
const SENDER_WATCH: bool = false;
/// `app_texture_display_only`'s app id in the phone script.
const PICTURE_APP: u32 = 302_610_546;
/// The app our tile asks the phone to open (Test 37 opened Weather this
/// way; Test 38 asks for the picture app).
const OPEN_APP: u32 = PICTURE_APP;

/// `vise_status_t`.
const VISE_OK: i32 = 0;
const VISE_ERR_UNAVAILABLE: i32 = 7;

fn status_name(s: i32) -> &'static str {
    match s {
        0 => "ok",
        1 => "invalid argument",
        2 => "ABI mismatch",
        3 => "not supported on this game build",
        4 => "already registered",
        5 => "out of memory",
        6 => "not found",
        7 => "unavailable now",
        8 => "internal error",
        _ => "unknown status",
    }
}

/// The entries of `vise_gameui_api_v1` this module calls, by their place
/// in the table (counted from `status`, the first function). The table
/// only grows at its end; `size` says how much of it a VISE has.
mod slot {
    pub const STATUS: usize = 0;
    pub const PHONE_APP_ADD: usize = 15;
    pub const PHONE_APP_REMOVE: usize = 16;
    pub const PHONE_IS_OPEN: usize = 39;
    pub const PHONE_SCREEN_RECT: usize = 40;
    pub const PHONE_APP_POLL: usize = 45;
    pub const PICTURE_RGBA: usize = 71;
    pub const PHONE_SCREEN_STATE: usize = 76;
    pub const PHONE_APP_ADD_CLONE: usize = 47;
    pub const PHONE_OVERLAY_SET: usize = 77;
    /// `text_set(hash, text)`: VISE serves our words under a label hash.
    pub const TEXT_SET: usize = 74;
    /// Entries in the table this module knows (`phone_overlay_set` is the last).
    pub const COUNT: usize = 78;
}

/// `vise_gameui_api_v1`: its header, then its functions as addresses.
#[repr(C)]
struct Table {
    size: u32,
    version: u32,
    available: u32,
    reserved: u32,
    ctx: *mut c_void,
    entries: [usize; slot::COUNT],
}

/// Bytes before the first function (`size`, `version`, `available`,
/// `reserved`, `ctx`).
const HEADER: usize = 24;

impl Table {
    /// The entry at `slot`, when this VISE's table reaches it.
    fn entry(&self, slot: usize) -> Option<usize> {
        let end = HEADER + (slot + 1) * 8;
        (self.size as usize >= end && slot < slot::COUNT && self.entries[slot] != 0).then(|| self.entries[slot])
    }
}

type StatusFn = extern "C" fn(*mut c_void, *mut *const c_char) -> i32;
type AppAddFn = extern "C" fn(*mut c_void, *const c_char, *const c_char, u64, *mut u32) -> i32;
type AppRemoveFn = extern "C" fn(*mut c_void, u32) -> i32;
type IsOpenFn = extern "C" fn(*mut c_void, *mut i32) -> i32;
type ScreenRectFn = extern "C" fn(*mut c_void, *mut f32, *mut f32, *mut f32, *mut f32) -> i32;
type AppPollFn = extern "C" fn(*mut c_void, u32, *mut u32) -> i32;
type PictureRgbaFn = extern "C" fn(*mut c_void, *const c_char, u32, u32, *const u8, usize, *mut u64) -> i32;
type OverlaySetFn = extern "C" fn(*mut c_void, u32, i32, *const c_char) -> i32;
type AppCloneFn = extern "C" fn(*mut c_void, *const c_char, *const c_char, u64, u32, *mut u32) -> i32;
type ScreenStateFn = extern "C" fn(*mut c_void, *mut PhoneState) -> i32;
type TextSetFn = extern "C" fn(*mut c_void, u32, *const c_char) -> i32;

/// `vise_gameui_phone_state_v1` (VISE's `core/include/vise/game_ui.hpp`).
#[repr(C)]
#[derive(Clone, Copy)]
struct PhoneState {
    size: u32,
    home_active: u32,
    home_fill_active: u32,
    native_overlay_busy: u32,
    /// The focused VISE app, stock tile, overlay token, or 0.
    focused_app_id: u32,
    /// `vise_gameui_phone_focus_kind_t`: 0 none, 1 a VISE app, 2 an
    /// overlay, 3 a stock app.
    focused_app_kind: u32,
    focused_tile_id: u32,
    focused_slot: i32,
    home_fill_generation: u64,
    home_clear_generation: u64,
    home_change_generation: u64,
    overlay_token: u32,
    reserved: u32,
    overlay_label: [u8; 64],
}


/// What of the phone's focus is compared from tick to tick: its kind, the
/// app, the tile and the slot.
type Focus = (u32, u32, u32, i32);

impl PhoneState {
    fn focus(&self) -> Focus {
        (self.focused_app_kind, self.focused_app_id, self.focused_tile_id, self.focused_slot)
    }

}

/// The calls this module makes, taken from the table once.
struct Vise {
    ctx: *mut c_void,
    status: Option<StatusFn>,
    app_add: AppAddFn,
    app_remove: AppRemoveFn,
    is_open: IsOpenFn,
    screen_rect: ScreenRectFn,
    app_poll: AppPollFn,
    picture_rgba: PictureRgbaFn,
    overlay_set: Option<OverlaySetFn>,
    /// `phone_app_add_clone`, when this VISE has it: a tile that opens a
    /// stock app.
    app_clone: Option<AppCloneFn>,
    screen_state: Option<ScreenStateFn>,
    /// `text_set`, when this VISE has it: the Co-op menu's words.
    text_set: Option<TextSetFn>,
    /// The table's size, for the log.
    size: u32,
}

// SAFETY: a pointer and functions of `vise_core.dll`, which stays loaded
// for the game's life; they are called only from our script fiber.
unsafe impl Send for Vise {}

impl Vise {
    /// VISE's game-UI table, when `vise_core.dll` is loaded and has
    /// published it for this game build. Err: why not, for the log.
    fn connect() -> Result<Vise, String> {
        let name: Vec<u16> = "vise_core.dll".encode_utf16().chain(Some(0)).collect();
        // SAFETY: a NUL-terminated name; a null result is handled.
        let module = unsafe { GetModuleHandleW(name.as_ptr()) };
        if module.is_null() {
            return Err("VISE is not installed (no vise_core.dll in the game)".into());
        }
        // SAFETY: a loaded module and a NUL-terminated export name.
        let get = unsafe { GetProcAddress(module, c"vise_core_get_gameui_api".as_ptr()) };
        if get.is_null() {
            return Err("this VISE is too old: it has no vise_core_get_gameui_api".into());
        }
        // SAFETY: the export's signature, from VISE's `core_runtime.h`.
        let get: extern "C" fn(*mut c_void, u32) -> i32 = unsafe { std::mem::transmute(get) };
        let mut t = Table { size: 0, version: 0, available: 0, reserved: 0, ctx: std::ptr::null_mut(), entries: [0; slot::COUNT] };
        if get((&raw mut t).cast(), std::mem::size_of::<Table>() as u32) != 1 {
            return Err("VISE has not published its game UI yet".into());
        }
        if t.available == 0 || t.ctx.is_null() {
            return Err(format!("VISE's game UI is off on this game build (table version {})", t.version));
        }
        let need = |s: usize, what: &str| t.entry(s).ok_or_else(|| format!("this VISE has no {what} (table of {} bytes)", t.size));
        // SAFETY: each address is the table's entry for that function,
        // with the signature `game_ui.hpp` gives it.
        unsafe {
            Ok(Vise {
                ctx: t.ctx,
                status: t.entry(slot::STATUS).map(|a| std::mem::transmute::<usize, StatusFn>(a)),
                app_add: std::mem::transmute::<usize, AppAddFn>(need(slot::PHONE_APP_ADD, "phone_app_add")?),
                app_remove: std::mem::transmute::<usize, AppRemoveFn>(need(slot::PHONE_APP_REMOVE, "phone_app_remove")?),
                is_open: std::mem::transmute::<usize, IsOpenFn>(need(slot::PHONE_IS_OPEN, "phone_is_open")?),
                screen_rect: std::mem::transmute::<usize, ScreenRectFn>(need(slot::PHONE_SCREEN_RECT, "phone_screen_rect")?),
                app_poll: std::mem::transmute::<usize, AppPollFn>(need(slot::PHONE_APP_POLL, "phone_app_poll")?),
                picture_rgba: std::mem::transmute::<usize, PictureRgbaFn>(need(slot::PICTURE_RGBA, "picture_rgba")?),
                overlay_set: t.entry(slot::PHONE_OVERLAY_SET).map(|a| std::mem::transmute::<usize, OverlaySetFn>(a)),
                app_clone: t.entry(slot::PHONE_APP_ADD_CLONE).map(|a| std::mem::transmute::<usize, AppCloneFn>(a)),
                screen_state: t.entry(slot::PHONE_SCREEN_STATE).map(|a| std::mem::transmute::<usize, ScreenStateFn>(a)),
                text_set: t.entry(slot::TEXT_SET).map(|a| std::mem::transmute::<usize, TextSetFn>(a)),
                size: t.size,
            })
        }
    }

    /// VISE's own words on which game UI surfaces work, for the log.
    fn describe(&self) -> String {
        let Some(f) = self.status else { return "(no status)".into() };
        let mut text: *const c_char = std::ptr::null();
        f(self.ctx, &mut text);
        if text.is_null() {
            return "(no status)".into();
        }
        // SAFETY: VISE's text, valid for the life of the table.
        unsafe { CStr::from_ptr(text) }.to_string_lossy().replace('\n', "; ")
    }

    fn is_open(&self) -> bool {
        let mut open = 0;
        (self.is_open)(self.ctx, &mut open) == VISE_OK && open != 0
    }

    /// The phone's screen, as fractions of the window.
    fn screen(&self) -> Option<[f32; 4]> {
        let (mut x, mut y, mut w, mut h) = (0.0, 0.0, 0.0, 0.0);
        let ok = (self.screen_rect)(self.ctx, &mut x, &mut y, &mut w, &mut h) == VISE_OK;
        (ok && w > 0.0 && h > 0.0).then_some([x, y, w, h])
    }

    /// Whether the tile was opened since the last call.
    fn opened(&self, tile: u32) -> bool {
        let mut any = false;
        // Each call takes one open; there are a few at most.
        for _ in 0..8 {
            let mut id = 0;
            if (self.app_poll)(self.ctx, tile, &mut id) != VISE_OK || id == 0 {
                break;
            }
            any = true;
        }
        any
    }


    /// The phone's home and focus, as VISE sees them.
    fn state(&self) -> Option<PhoneState> {
        let f = self.screen_state?;
        // SAFETY: plain integers and bytes; all zero is a valid value.
        let mut st: PhoneState = unsafe { std::mem::zeroed() };
        st.size = std::mem::size_of::<PhoneState>() as u32;
        (f(self.ctx, &mut st) == VISE_OK).then_some(st)
    }

    /// Serves `words` under the label `hash` (VISE's `text_set`).
    fn set_text(&self, hash: u32, words: &str) -> Result<(), String> {
        let f = self.text_set.ok_or("this VISE has no text_set")?;
        let c = std::ffi::CString::new(words).map_err(|_| "the words hold a NUL".to_string())?;
        match f(self.ctx, hash, c.as_ptr()) {
            VISE_OK => Ok(()),
            code => Err(format!("text_set said {code}")),
        }
    }

    fn overlay(&self, on: bool) {
        if let Some(f) = self.overlay_set {
            f(self.ctx, OVERLAY_TOKEN, i32::from(on), if on { TILE_LABEL.as_ptr() } else { std::ptr::null() });
        }
    }
}

/// Our claim on the phone's screen, for `phone_overlay_set` ("CoOp").
const OVERLAY_TOKEN: u32 = 0x436F_4F70;
/// The tile's name with VISE, and the label under it.
const TILE_NAME: &CStr = c"gta6coop";
const TILE_LABEL: &CStr = c"Co-op";
const ICON_NAME: &CStr = c"gta6coop_phone_icon";
/// The picture the phone's picture-only app shows. Its screen file (made by
/// `tools/rpf/phone_picture_app.py`) names it as its `TiledTextureId`; VISE
/// files a picture under the name64 hash of its name, as the game looks
/// that up.
const SCREEN_NAME: &CStr = c"gta6coop_screen";
/// The screen picture's size, 9:16 like the phone's glass.
const SCREEN_W: u32 = 576;
const SCREEN_H: u32 = 1024;
/// The icon's side, in pixels.
const ICON_SIZE: u32 = 256;
/// The icon, `ICON_SIZE` square, RGBA: `assets/phone_icon.png` as raw
/// pixels (made from it once; the PNG is the one to edit).
static ICON: &[u8] = include_bytes!("../assets/phone_icon.rgba");
/// VISE's phone screen on a 16:9 window, in thousandths (x, y, w, h).
pub const VISE_DEFAULT: [u16; 4] = [775, 445, 175, 485];
/// The window's shape the phone's place is given for.
const SIXTEEN_NINE: f32 = 16.0 / 9.0;
/// Ticks between tries to reach VISE or to add the tile (about 5 s).
const RETRY_TICKS: u64 = 150;
/// Ticks the game's input stays held after the app is left (about 1/3 s).
const HOLD_TICKS: u32 = 10;

/// The Co-op menu's labels, as its screen file names them
/// (`tools/rpf/phone_picture_app.py`): the game hashes a label's name when
/// it loads the screen and asks for its words when it builds it, and VISE
/// serves ours under that hash.
pub const MENU_LABELS: [&str; 5] = ["GTA6COOP_STATUS", "GTA6COOP_HOST", "GTA6COOP_JOIN", "GTA6COOP_PLAYERS", "GTA6COOP_INVITE"];

/// The menu's words for the session's short status (`status_short`), in
/// `MENU_LABELS`' order.
pub fn menu_words(status: &str) -> [String; 5] {
    let hosting = status.starts_with("hosting");
    let together = status == "hosting, connected" || status == "joined";
    let line = if status == "not in one" { "Not in a session".to_string() } else { status.to_string() };
    let mut first = line.chars();
    let line: String = first.next().map(|c| c.to_uppercase().chain(first).collect()).unwrap_or_default();
    [
        clean(&line),
        if hosting { "Hosting now".into() } else { "Host a session".into() },
        "Join a session".into(),
        if together { "You and your friend".into() } else { "Just you so far".into() },
        "Invite a friend".into(),
    ]
}

/// Words VISE takes: 1 to 255 bytes, no control characters.
fn clean(words: &str) -> String {
    let mut out: String = words.chars().filter(|c| !c.is_control()).collect();
    while out.len() > 255 {
        out.pop();
    }
    if out.is_empty() { "-".into() } else { out }
}

/// Words the probe puts in the status line instead of the session's, to
/// see whether an open screen takes new words.
pub static PROBE_STATUS: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The game's name hash of a control action (`INPUT_...`): Jenkins'
/// one-at-a-time hash of the name in lower case.
pub const fn joaat(name: &str) -> u32 {
    let b = name.as_bytes();
    let mut h: u32 = 0;
    let mut i = 0;
    while i < b.len() {
        h = h.wrapping_add(b[i].to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// The phone's own controls, switched off while the app is up. Logged the
/// first time each is seen pressed then, to learn which the phone uses.
const PHONE_CONTROLS: [&str; 12] = [
    "INPUT_PHONE",
    "INPUT_CELLPHONE_UP",
    "INPUT_CELLPHONE_DOWN",
    "INPUT_CELLPHONE_LEFT",
    "INPUT_CELLPHONE_RIGHT",
    "INPUT_CELLPHONE_SELECT",
    "INPUT_CELLPHONE_CANCEL",
    "INPUT_CELLPHONE_OPTION",
    "INPUT_CELLPHONE_EXTRA_OPTION",
    "INPUT_CELLPHONE_SCROLL_FORWARD",
    "INPUT_CELLPHONE_SCROLL_BACKWARD",
    "INPUT_CELLPHONE_CAMERA_FOCUS_LOCK",
];

/// The game's menu controls the menu reads a pad through, for pads that
/// ViceHook does not see (it reads XInput and SDL pads; the game reads
/// more): each button from three families (GAME_MENU_*, SCRIPT_PAD_*,
/// FRONTEND_*), as VISE's menus read them on this build. Only the back
/// controls the phone itself answers ([`PHONE_BACK`]) are switched off;
/// back is then read through the script family.
const MENU_CONTROLS: [(&str, u32, [&str; 3]); 6] = [
    ("up", pad::UP, ["INPUT_GAME_MENU_UP", "INPUT_SCRIPT_PAD_UP", "INPUT_FRONTEND_UP"]),
    ("down", pad::DOWN, ["INPUT_GAME_MENU_DOWN", "INPUT_SCRIPT_PAD_DOWN", "INPUT_FRONTEND_DOWN"]),
    ("left", pad::LEFT, ["INPUT_GAME_MENU_LEFT", "INPUT_SCRIPT_PAD_LEFT", "INPUT_FRONTEND_LEFT"]),
    ("right", pad::RIGHT, ["INPUT_GAME_MENU_RIGHT", "INPUT_SCRIPT_PAD_RIGHT", "INPUT_FRONTEND_RIGHT"]),
    ("accept", pad::A, ["INPUT_GAME_MENU_ACCEPT", "INPUT_SCRIPT_RDOWN", "INPUT_FRONTEND_ACCEPT"]),
    ("back", pad::B, ["INPUT_GAME_MENU_CANCEL", "INPUT_SCRIPT_RRIGHT", "INPUT_FRONTEND_CANCEL"]),
];

/// The phone's own back: B on a pad puts the phone away through these
/// (seen in the log: `INPUT_GAME_MENU_CANCEL`, then the phone closed), so
/// they are switched off while the app is up, and the app reads back
/// through `INPUT_SCRIPT_RRIGHT`.
const PHONE_BACK: [u32; 2] = [joaat("INPUT_GAME_MENU_CANCEL"), joaat("INPUT_FRONTEND_CANCEL")];

const fn menu_hashes() -> [[u32; 3]; 6] {
    let mut out = [[0; 3]; 6];
    let mut i = 0;
    while i < 6 {
        let mut j = 0;
        while j < 3 {
            out[i][j] = joaat(MENU_CONTROLS[i].2[j]);
            j += 1;
        }
        i += 1;
    }
    out
}
const MENU_HASHES: [[u32; 3]; 6] = menu_hashes();

/// Play's controls, as VISE's menus switch them off on this build (its
/// `ui_kit_game.luau`): moving, the camera's buttons, fighting, cars.
const PLAY_CONTROLS: [u32; 39] = [
    0x0F39_B3D4, 0x972F_8D1E, 0xE834_2FF2, 0x580C_4473, 0xF130_1666, 0xAC4B_D4F1, 0xD9D0_E1C0, 0x8FFC_75D6,
    0xCEFD_9220, 0x07CE_1E61, 0xF84F_A74F, 0xB2F3_77E8, 0xE30C_D707, 0xDE79_4E3E, 0xDB09_6B85, 0x0605_2D11,
    0x7DCA_9C75, 0xB73B_CA77, 0xF19B_E385, 0x9469_BE68, 0xCEE1_2B50, 0xD084_2EDF, 0xF78D_7337, 0x7F8D_09B8,
    0x9959_A6F0, 0xF898_2F00, 0xF63A_17F9, 0x26A1_8F47, 0x09A9_2B8B, 0xF6BB_7378, 0x424B_D2D2, 0xFEFA_B9B4,
    0x63A0_D258, 0x65D2_4C98, 0x22E0_F7E7, 0x9785_CE13, 0x889A_626F, 0x4D8F_B4C1, 0xFDA8_3190,
];

const fn phone_hashes() -> [u32; PHONE_CONTROLS.len()] {
    let mut out = [0; PHONE_CONTROLS.len()];
    let mut i = 0;
    while i < out.len() {
        out[i] = joaat(PHONE_CONTROLS[i]);
        i += 1;
    }
    out
}
const PHONE_HASHES: [u32; PHONE_CONTROLS.len()] = phone_hashes();

/// Group zero is the gameplay input group used by the phone controls.
/// These actions expire every frame. Never globally enable controls on close.
pub(crate) fn block_gameplay(m: &Mod) {
    if m.native_exists(n::DISABLE_ALL_CONTROL_ACTIONS)
        && m.call(n::DISABLE_ALL_CONTROL_ACTIONS, &Args::new().int(0)).is_some()
    {
        return;
    }
    for &hash in PLAY_CONTROLS.iter().chain(&PHONE_BACK).chain(&PHONE_HASHES) {
        m.call(n::DISABLE_CONTROL_ACTION, &Args::new().int(0).uint(hash).bool(false));
    }
}

/// The natives the app checks at load.
pub const NATIVES: &[(&str, u64)] = &[("DISABLE_CONTROL_ACTION", n::DISABLE_CONTROL_ACTION), ("IS_CONTROL_PRESSED", n::IS_CONTROL_PRESSED)];

/// A row of the Co-op app's native menu (`tools/rpf/phone_picture_app.py`
/// names the CELLPHONE event each row sends when it is selected).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoopChoice {
    Host,
    Join,
    Players,
    Invite,
}

impl CoopChoice {
    /// The row whose select event is `hash`, if it is one of ours.
    pub fn of_event(hash: u32) -> Option<CoopChoice> {
        match hash {
            h if h == joaat("COOP_HOST") => Some(CoopChoice::Host),
            h if h == joaat("COOP_JOIN") => Some(CoopChoice::Join),
            h if h == joaat("COOP_PLAYER_1") => Some(CoopChoice::Players),
            h if h == joaat("COOP_INVITE") => Some(CoopChoice::Invite),
            _ => None,
        }
    }
}

/// The phone event that opens the picture app, the Co-op app's host.
const COOP_OPEN_EVENT: u32 = PICTURE_APP_ID;
/// The phone's EXIT event, and the home screen's focus event after it.
const EXIT_EVENT: u32 = joaat("exit");
const HOME_EVENT: u32 = 0xde4c_1007;
/// How long the screen stays closed while it is rebuilt for new words.
const REFRESH_GAP_MS: u128 = 700;

/// Whether the Co-op screen is up after the phone event `hash`.
pub fn coop_up_after(up: bool, hash: u32) -> bool {
    match hash {
        COOP_OPEN_EVENT => true,
        EXIT_EVENT | HOME_EVENT => false,
        _ => up,
    }
}

/// The co-op app on the phone, across ticks.
#[derive(Default)]
pub struct Phone {
    /// The Co-op screen is up (its open event seen, no exit since).
    coop_up: bool,
    /// The screen is being rebuilt for new words: EXIT sent at this time;
    /// it is opened again after `REFRESH_GAP_MS`.
    refresh: Option<std::time::Instant>,
    /// Rows selected in the Co-op app's native menu, for the mod to act on.
    choices: Vec<CoopChoice>,
    /// The menu's words as last served to VISE (`MENU_LABELS`' order).
    served: Vec<String>,
    vise: Option<Vise>,
    next_try: u64,
    /// Why there is no app, as logged last (to log each reason once).
    said: String,
    icon: u64,
    /// VISE's key of the screen picture, once uploaded.
    screen: u64,
    /// The menu is drawn into the picture app (opened from the Weather
    /// tile): the phone's focus when it was opened.
    in_picture: Option<Focus>,
    /// The menu waits for the press that opened the app to end.
    picture_wait: bool,
    /// Ticks of the next picture, and pictures sent this time.
    picture_next: u64,
    pictures: u32,
    /// The phone's focus as last logged.
    logged_focus: Option<(Focus, u32)>,
    /// Accept was down last tick (to see it go down).
    accept_down: bool,
    /// The name the next picture goes under, and the key on screen.
    turn: usize,
    shown_key: u64,
    rewrites: u32,
    /// The Co-op app is up in the phone's picture app: when its tile was
    /// opened, and whether the phone has left the home screen for it yet.
    in_app: Option<(std::time::Instant, bool)>,
    /// Test 22: steps done, and when the app opened.
    probe: usize,
    probe_from: Option<std::time::Instant>,
    /// Weather's object was registered last tick.
    weather_was: bool,
    tile: Option<u32>,
    /// The menu is up on the phone now.
    showing: bool,
    hold: u32,
    /// The phone's controls seen pressed while the app was up (one bit each).
    seen: u64,
    /// The game's menu controls seen pressed (one bit each), for the log.
    seen_menu: u32,
    /// ViceHook's pad buttons logged already.
    seen_pad: u16,
    /// Research on drawing on the phone's own screen (`glass.rs`).
    glass: crate::glass::Glass,
    uibind: crate::uibind::UiBind,
    /// The test tile that opens the game's picture-only app, while it is up.
    picture_app: Option<u32>,
    /// The unattended phone probe (`phoneprobe.rs`), when asked for.
    auto: crate::phoneprobe::PhoneProbe,
}

impl Phone {
    /// Once a tick, after the menu's: adds the tile (while `wanted`), opens
    /// the menu on the phone when the tile is opened, and closes it with
    /// the phone. `status` is shown in the app's status bar.
    /// `custom`: the phone's screen as set by hand (thousandths), if it is.
    /// The unattended phone probe, read at load.
    pub fn set_auto(&mut self, p: crate::phoneprobe::PhoneProbe) {
        self.auto = p;
    }

    pub(crate) fn probing(&self) -> bool {
        self.auto.active()
    }

    pub(crate) fn needs_tick(&self, wanted: bool) -> bool {
        wanted || self.auto.active() || self.glass.armed() || self.picture_app.is_some()
            || self.showing || self.tile.is_some() || self.in_picture.is_some() || self.hold > 0
    }

    /// The Co-op menu rows selected since the last call. The unattended
    /// probe's presses are kept to itself (they would host for real).
    pub fn take_choices(&mut self) -> Vec<CoopChoice> {
        std::mem::take(&mut self.choices)
    }

    /// `free`: this player stands in the world, free roaming (for the
    /// unattended phone probe).
    /// Serves the Co-op menu's words when they change. The phone reads a
    /// label's words when it builds a screen, so the menu shows them the
    /// next time it opens.
    fn serve_words(&mut self, status: &str) -> bool {
        let Some(v) = self.vise.as_ref() else { return false };
        let probe = PROBE_STATUS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let mut words = menu_words(status);
        if let Some(p) = probe {
            words[0] = clean(&p);
        }
        if self.served.len() == words.len() && self.served.iter().zip(&words).all(|(a, b)| a == b) {
            return false;
        }
        let mut said = Vec::new();
        for (i, (label, w)) in MENU_LABELS.iter().zip(&words).enumerate() {
            if self.served.get(i) == Some(w) {
                continue;
            }
            match v.set_text(joaat(label), w) {
                Ok(()) => said.push(format!("{label}={w:?}")),
                Err(e) => said.push(format!("{label}: {e}")),
            }
        }
        dlog!(Info, "phone", "Co-op menu words: {}", said.join(", "));
        let first = self.served.is_empty();
        self.served = words.to_vec();
        !first
    }

    /// An open screen keeps the words it was built with, so when they
    /// change it is closed and opened again (Test 79): EXIT, then the
    /// picture app's open event once EXIT has gone out.
    fn refresh_tick(&mut self, changed: bool) {
        if changed && self.coop_up && self.refresh.is_none() {
            match crate::uibind::send_phone_event(EXIT_EVENT) {
                Ok(()) => {
                    dlog!(Info, "phone", "Co-op menu: new words, rebuilding the open screen");
                    self.refresh = Some(std::time::Instant::now());
                }
                Err(e) => dlog!(Warn, "phone", "Co-op menu: can't close the screen to rebuild it: {e}"),
            }
            return;
        }
        let Some(at) = self.refresh else { return };
        if at.elapsed().as_millis() < REFRESH_GAP_MS || crate::uibind::phone_events().1 {
            return;
        }
        self.refresh = None;
        if let Err(e) = crate::uibind::send_phone_event(COOP_OPEN_EVENT) {
            dlog!(Warn, "phone", "Co-op menu: can't open the screen again: {e}");
        }
    }

    pub fn tick(&mut self, m: &Mod, menu: &mut Menu, wanted: bool, custom: Option<[u16; 4]>, status: &str, free: bool) {
        if !vicehook::active() {
            return;
        }
        let now = m.tick_count();
        if self.glass.armed() {
            self.glass.tick(m, self.vise.as_ref().map(Vise::is_open));
        }
        // A disabled app must still release an existing overlay and tile.
        if !wanted && !self.auto.active() && self.picture_app.is_none() {
            vicehook::set_game_pad(0);
            if self.in_picture.take().is_some() {
                vicehook::menu_into_picture(false);
                menu.set_open(m, false);
            }
            if self.showing {
                menu.set_open(m, false);
                self.leave(m);
            }
            if self.hold > 0 {
                self.hold = 0;
                m.capture_input(menu.is_open());
            }
            self.remove_tile();
            return;
        }
        if !self.prepare_ui(now, Vise::connect) {
            return;
        }
        let changed = self.serve_words(status);
        // The phone's own events (a row's select among them) while it is out.
        let out = self.vise.as_ref().is_some_and(Vise::is_open);
        if let Some(sender) = crate::uibind::phone_event_sender() {
            crate::evtrace::catch_events(out, sender);
        }
        let mut chosen = Vec::new();
        let caught = crate::evtrace::take_caught();
        self.coop_up = out && caught.iter().fold(self.coop_up, |up, &h| coop_up_after(up, h));
        if !out {
            self.refresh = None;
        }
        self.refresh_tick(changed);
        for hash in caught {
            match CoopChoice::of_event(hash) {
                Some(c) => {
                    dlog!(Info, "phone", "Co-op menu: {c:?} was selected (CELLPHONE {hash:#x})");
                    chosen.push(c);
                }
                None => dlog!(Info, "phone", "phone event CELLPHONE {hash:#x}"),
            }
        }
        if self.auto.active() {
            let open = out;
            let want = self.auto.step(free, open, self.uibind.settings_up(), &chosen);
            if let Some(key) = want.key {
                crate::phoneprobe::press_key(key);
            }
            for control in want.hold {
                crate::phoneprobe::hold(m, control);
            }
            if let Some(open) = want.coop {
                crate::uibind::coop_screen(open);
            }
            if want.coop_announce {
                crate::uibind::coop_announce();
            }
            if let Some(app) = want.open_app {
                match crate::uibind::send_phone_event(app) {
                    Ok(()) => dlog!(Info, "phoneprobe", "asked the phone to open app {app}"),
                    Err(e) => dlog!(Warn, "phoneprobe", "the phone event can't be sent: {e}"),
                }
            }
        } else {
            self.choices.extend(chosen);
        }
        if let (Some(v), Some(tile)) = (self.vise.as_ref(), self.picture_app) {
            let mut opened = 0;
            if (v.app_poll)(v.ctx, tile, &mut opened) == VISE_OK && opened != 0 {
                dlog!(Info, "phone", "picture app test: its tile was opened ({opened})");
            }
        }
        if !wanted {
            if self.showing {
                menu.set_open(m, false);
                self.leave(m);
            }
            self.remove_tile();
            return;
        }
        if self.tile.is_none() && now >= self.next_try {
            self.next_try = now + RETRY_TICKS;
            if let Err(why) = self.add_tile() {
                self.say(why);
            }
        }
        if self.vise.as_ref().is_some_and(Vise::is_open) {
            *lock_in_hand() = Some(std::time::Instant::now());
        }
        if self.picture_tick(m, menu, status) || self.app_tick(m, menu, status) {
            return;
        }
        let Some(v) = self.vise.as_ref() else { return };

        if self.showing {
            if !menu.is_open() {
                dlog!(Info, "phone", "left the Co-op app");
                self.leave(m);
            } else if !v.is_open() {
                dlog!(Info, "phone", "the phone was put away: the Co-op app is closed");
                menu.set_open(m, false);
                self.leave(m);
            } else if let Some(rect) = screen(v, custom) {
                vicehook::menu_in_phone(Some((rect, window_aspect().unwrap_or(SIXTEEN_NINE), status)));
                *lock_shown() = Some(rect);
            }
        }
        // Opens are taken every tick, so one made while the menu is up on
        // the left is not kept for later.
        let opened = self.tile.is_some_and(|tile| self.vise.as_ref().is_some_and(|v| v.opened(tile)));
        if opened && !self.showing && !menu.is_open() {
            if TILE_TEST {
                // What does VISE's own tile open, under our drawing? Nothing
                // of ours goes on the phone; what the game puts up is logged.
                let focus = self.vise.as_ref().and_then(Vise::state).map(|st| st.focus());
                dlog!(Info, "phone", "tile test: the Co-op tile was opened (focus {focus:?}); the overlay stays off, and every UI object the game registers or lets go in the next 20 s is logged");
                // The menu is opened into the picture (off the screen): the
                // picture app shows it, sent again whenever it changes.
                // Until the first goes in, the mod's own file of that name
                // (gta6coop_screen) is what shows.
                vicehook::menu_into_picture(true);
                menu.set_open(m, true);
                self.in_app = Some((std::time::Instant::now(), false));
                self.picture_wait = true;
                self.pictures = 0;
                self.picture_next = 0;
                // Test 34: ask the phone script to open the picture app,
                // as a CELLPHONE event named by its id.
                match crate::uibind::send_phone_event(OPEN_APP) {
                    Ok(()) => dlog!(Info, "phone", "tile test: asked the phone to open app {OPEN_APP} (CELLPHONE event); sent so far: {:?}", crate::uibind::phone_events()),
                    Err(e) => dlog!(Warn, "phone", "tile test: the phone event can't be sent: {e}"),
                }
            } else {
                self.show(m, menu, custom, status);
            }
        }
        if menu.is_open() {
            self.read_game_pad(m);
        } else {
            vicehook::set_game_pad(0);
        }
        if self.showing || self.hold > 0 {
            self.keep_still(m);
        }
        if self.hold > 0 {
            self.hold -= 1;
            if !menu.is_open() {
                m.capture_input(self.hold > 0);
            }
        }
    }

    /// Starts the phone screen test (`glass.rs`).
    /// Adds or removes a test tile that opens the game's own picture-only
    /// phone app (`app_texture_display_only`, app id 302610546 in the
    /// scripts' app table): does a clone tile reach an app that isn't on
    /// the home screen?
    pub fn toggle_picture_app_test(&mut self) -> Result<String, String> {
        let Some(v) = self.vise.as_ref() else { return Err("VISE's game UI isn't reachable".into()) };
        if let Some(tile) = self.picture_app.take() {
            let s = (v.app_remove)(v.ctx, tile);
            dlog!(Info, "phone", "picture app test: tile {tile} removed ({s})");
            return Ok("Picture app test stopped: the test tile is gone.".into());
        }
        let Some(clone) = v.app_clone else {
            return Err(format!("this VISE can't add a tile for a stock app (no phone_app_add_clone; its table is {} bytes)", v.size));
        };
        let mut tile = 0;
        let s = clone(v.ctx, c"gta6coop_picture_app".as_ptr(), c"Co-op picture".as_ptr(), self.icon, PICTURE_APP_ID, &mut tile);
        dlog!(Info, "phone", "picture app test: phone_app_add_clone for app {PICTURE_APP_ID} gave {s}, tile {tile}");
        if !(s == VISE_OK || s == VISE_ERR_UNAVAILABLE) || tile == 0 {
            return Err(format!("VISE didn't add the test tile (status {s}): the picture app may need to be on the home screen first"));
        }
        self.picture_app = Some(tile);
        Ok("Picture app test: a \"Co-op picture\" tile is on the phone's home screen. Open it and see what the phone shows. Press the button again to remove it.".into())
    }

    /// The menu drawn into the phone's own picture app (the Weather tile,
    /// with the phone mod): opens it when Weather is opened, sends the
    /// picture when the menu changes, and closes it with the app. True
    /// while it is up (the rest of the tick is the overlay's).
    fn picture_tick(&mut self, m: &Mod, menu: &mut Menu, status: &str) -> bool {
        let Some(v) = self.vise.as_ref() else { return false };
        let Some(st) = v.state() else { return false };
        let open = v.is_open();
        let focus = st.focus();
        {
            static TOLD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let (sent, waiting) = crate::uibind::phone_events();
            if TOLD.swap(sent, std::sync::atomic::Ordering::Relaxed) != sent {
                dlog!(Info, "phone", "tile test: phone event sent on the script thread ({sent} in all, one waiting: {waiting}); focus now {focus:?}");
            }
        }
        if EVENT_WATCH && open && st.home_active != 0 {
            // Test 33: watch for the code that sends the home screen's
            // Select event (once).
            crate::evtrace::start();
        }
        if SENDER_WATCH && open && st.home_active != 0 {
            // Test 36: note every CELLPHONE event sent, the game's and ours.
            if let Some(sender) = crate::uibind::phone_event_sender() {
                crate::evtrace::start_sender_watch(sender);
            }
        }
        if self.logged_focus != Some((focus, st.native_overlay_busy)) {
            self.logged_focus = Some((focus, st.native_overlay_busy));
            dlog!(Info, "phone", "phone focus: kind {} app {} tile {} slot {} (overlay {}, home {}, phone {})", focus.0, focus.1, focus.2, focus.3, st.native_overlay_busy, st.home_active, if open { "out" } else { "away" });
        }
        let accept = accept_pressed(m);
        self.accept_down = accept;
        // The Weather tile's own screen object comes and goes with it.
        let weather = self.uibind.weather_open();
        let weather_came = weather && !self.weather_was;
        self.weather_was = weather;

        if self.in_picture.is_some() {
            let why = if !open {
                Some("the phone was put away")
            } else if !weather {
                Some("the app was closed")
            } else if !menu.is_open() {
                Some("the menu was left")
            } else {
                None
            };
            if let Some(why) = why {
                dlog!(Info, "phone", "the Co-op app is off the phone's screen: {why} ({} pictures sent)", self.pictures);
                self.in_picture = None;
                vicehook::menu_into_picture(false);
                if menu.is_open() {
                    menu.set_open(m, false);
                }
                vicehook::set_game_pad(0);
                // Back at the menu's first page is the phone's too: it
                // closes the app in the same press, so nothing is held.
                return false;
            }
            // The press that opened the app isn't the menu's.
            if self.picture_wait && !accept {
                self.picture_wait = false;
            }
            if self.picture_wait {
                vicehook::set_game_pad(0);
            } else {
                self.read_game_pad(m);
            }
            // Play stays still; on a page below the first, the game's
            // back is the menu's alone (it would close the app).
            for &hash in PLAY_CONTROLS.iter() {
                m.call(n::DISABLE_CONTROL_ACTION, &Args::new().int(0).uint(hash).bool(false));
            }
            if vicehook::menu_nested() {
                for &hash in PHONE_BACK.iter().chain(&[joaat("INPUT_CELLPHONE_CANCEL")]) {
                    m.call(n::DISABLE_CONTROL_ACTION, &Args::new().int(0).uint(hash).bool(false));
                }
            }
            if m.tick_count() >= self.picture_next {
                self.picture_next = m.tick_count() + PICTURE_EVERY;
                self.send_picture(status);
            }
            self.probe_step();
            // Weather's script may write its own icon back: ours goes back
            // in, and a picture sent before the field was known goes in.
            if self.shown_key != 0
                && !self.uibind.announce_waiting()
                && self.uibind.icon().is_some_and(|k| k != self.shown_key)
            {
                let was = self.uibind.icon().unwrap_or(0);
                if self.probe >= PROBE_STEPS.len() && self.uibind.announce_icon(self.shown_key, false).is_ok() && self.rewrites < 5 {
                    self.rewrites += 1;
                    dlog!(Info, "phone", "Weather's picture field held 0x{was:016x}; ours (0x{:016x}) is put back", self.shown_key);
                }
            }
            return true;
        }

        // With the phone script patched, Weather is Weather again: the
        // Co-op tile opens the picture app (see `TILE_TEST`).
        if !TILE_TEST && open && weather_came && !self.showing && !menu.is_open() {
            dlog!(Info, "phone", "the Weather tile was opened (its screen object came): the Co-op app is drawn into the phone's picture app ({})", self.uibind.icon_state());
            self.in_picture = Some(focus);
            self.shown_key = 0;
            self.rewrites = 0;
            self.picture_wait = true;
            self.pictures = 0;
            self.probe = 0;
            self.probe_from = Some(std::time::Instant::now());
            self.picture_next = 0;
            vicehook::menu_into_picture(true);
            menu.set_open(m, true);
            return true;
        }
        false
    }

    /// Draws the menu and sends it as the screen picture, when it changed.
    /// Test 22's next step, when its time has come.
    fn probe_step(&mut self) {
        let Some(from) = self.probe_from else { return };
        if self.probe >= PROBE_STEPS.len() || (from.elapsed().as_millis() as u64) < PROBE_STEPS[self.probe] || self.uibind.announce_waiting() {
            return;
        }
        let (key, dry, what) = match self.probe {
            0 => (0, true, "Weather's field as it is (dry)".to_string()),
            1 => (SCREEN_FILE_KEY, false, format!("the screen file's picture gta6coop_screen ({SCREEN_FILE_KEY:#018x})")),
            _ => (self.shown_key, false, format!("our latest picture ({:#018x})", self.shown_key)),
        };
        let r = self.uibind.announce_icon(key, dry);
        dlog!(Info, "phone", "Test 22 step {}: announcing {what}: {:?} (so far: {})", self.probe + 1, r, self.uibind.announced());
        self.probe += 1;
    }

    /// The menu as the picture the patched phone's picture app names
    /// (`gta6coop_screen`), sent once per open: the tile test's content.
    fn upload_screen(&mut self, status: &str) {
        let Some(v) = self.vise.as_ref() else { return };
        // `None`: the menu isn't up, or nothing changed since the last one.
        let Some(px) = vicehook::menu_picture(SCREEN_W as usize, SCREEN_H as usize, status) else { return };
        let mut key = 0;
        let s = (v.picture_rgba)(v.ctx, c"gta6coop_screen".as_ptr(), SCREEN_W, SCREEN_H, px.as_ptr(), px.len(), &mut key);
        self.pictures += 1;
        if s != VISE_OK || self.pictures <= 3 || self.pictures.is_multiple_of(50) {
            dlog!(Info, "phone", "Co-op app: menu picture {} sent as gta6coop_screen: {} key 0x{key:016x}", self.pictures, status_name(s));
        }
    }

    /// While the Co-op app is up in the picture app: the menu's picture is
    /// sent again when it changes, the pad drives the menu, and the app is
    /// over when the phone goes back to a tile, is put away, or the menu
    /// is left. True while it is up.
    fn app_tick(&mut self, m: &Mod, menu: &mut Menu, status: &str) -> bool {
        let Some((since, seen)) = self.in_app else { return false };
        let Some(v) = self.vise.as_ref() else { return false };
        let open = v.is_open();
        // The picture app has no tile: the focus slot is -1 while it is up.
        let away = v.state().is_some_and(|st| st.focus().3 == -1);
        let seen = seen || (open && away);
        self.in_app = Some((since, seen));
        let why = if !open {
            Some("the phone was put away")
        } else if seen && !away {
            Some("the phone went back to its home screen")
        } else if !seen && since.elapsed().as_millis() > 3000 {
            Some("the picture app didn't open within 3 s")
        } else if !menu.is_open() {
            Some("the menu was left")
        } else {
            None
        };
        if let Some(why) = why {
            dlog!(Info, "phone", "the Co-op app is closed: {why} ({} pictures sent)", self.pictures);
            self.in_app = None;
            vicehook::menu_into_picture(false);
            if menu.is_open() {
                menu.set_open(m, false);
            }
            vicehook::set_game_pad(0);
            return false;
        }
        // The press that opened the app isn't the menu's.
        if self.picture_wait && !accept_pressed(m) {
            self.picture_wait = false;
        }
        if self.picture_wait {
            vicehook::set_game_pad(0);
        } else {
            self.read_game_pad(m);
        }
        for &hash in PLAY_CONTROLS.iter() {
            m.call(n::DISABLE_CONTROL_ACTION, &Args::new().int(0).uint(hash).bool(false));
        }
        if m.tick_count() >= self.picture_next {
            self.picture_next = m.tick_count() + PICTURE_EVERY;
            self.upload_screen(status);
        }
        true
    }

    fn send_picture(&mut self, status: &str) {
        let Some(v) = self.vise.as_ref() else { return };
        let Some(px) = vicehook::menu_picture(SCREEN_W as usize, SCREEN_H as usize, status) else { return };
        let mut key = 0;
        let name = TURN_NAMES[self.turn];
        let s = (v.picture_rgba)(v.ctx, name.as_ptr(), SCREEN_W, SCREEN_H, px.as_ptr(), px.len(), &mut key);
        self.pictures += 1;
        let shown = if s == VISE_OK {
            self.shown_key = key;
            if self.pictures == 1 {
                dlog!(Info, "phone", "Weather's picture field holds {:#018x} before ours goes in", self.uibind.icon().unwrap_or(0));
            }
            if self.probe < PROBE_STEPS.len() {
                "kept back until Test 22's steps are done".to_string()
            } else {
                match self.uibind.announce_icon(key, false) {
                    Ok(()) => format!("queued for the script thread (so far: {})", self.uibind.announced()),
                    Err(why) => why,
                }
            }
        } else {
            "not sent".to_string()
        };
        if s == VISE_OK {
            self.turn ^= 1;
        }
        if s != VISE_OK || self.pictures <= 3 || self.pictures.is_multiple_of(50) {
            dlog!(Info, "phone", "menu picture {} sent as {}: {} key 0x{key:016x}; {shown}", self.pictures, name.to_string_lossy(), status_name(s));
        }
    }

    pub fn start_glass_test(&mut self, m: &Mod) -> Result<String, String> {
        self.glass.start(m)
    }

    /// Switches off the phone's controls and play's for this frame, so
    /// that only the app answers the keys and the pad.
    fn keep_still(&mut self, m: &Mod) {
        for (i, &hash) in PHONE_HASHES.iter().enumerate() {
            // Before it is switched off: whether the phone would have seen it.
            if self.seen & (1 << i) == 0 && m.call(n::IS_CONTROL_PRESSED, &Args::new().int(0).uint(hash)).is_some_and(|r| r.bool()) {
                self.seen |= 1 << i;
                dlog!(Info, "phone", "held from the phone while the Co-op app is up: {} (0x{hash:08X})", PHONE_CONTROLS[i]);
            }
            m.call(n::DISABLE_CONTROL_ACTION, &Args::new().int(0).uint(hash).bool(false));
        }
        for &hash in PLAY_CONTROLS.iter().chain(&PHONE_BACK) {
            m.call(n::DISABLE_CONTROL_ACTION, &Args::new().int(0).uint(hash).bool(false));
        }
    }

    /// The pad as the game's menu controls see it, for the menu's next tick:
    /// any pad the game reads works, not only those ViceHook sees.
    fn read_game_pad(&mut self, m: &Mod) {
        let mut buttons = 0;
        for (i, (action, bit, names)) in MENU_CONTROLS.iter().enumerate() {
            for (j, &hash) in MENU_HASHES[i].iter().enumerate() {
                if m.call(n::IS_CONTROL_PRESSED, &Args::new().int(0).uint(hash)).is_some_and(|r| r.bool()) {
                    buttons |= bit;
                    let b = 1 << (i * 3 + j);
                    if self.seen_menu & b == 0 {
                        self.seen_menu |= b;
                        dlog!(Info, "phone", "controller: the game's {} ({action}) fired; the menu takes it", names[j]);
                    }
                }
            }
        }
        vicehook::set_game_pad(buttons);
        if let Some((true, raw)) = vicehook::vicehook_pad()
            && raw & !self.seen_pad != 0
        {
            self.seen_pad |= raw;
            dlog!(Info, "phone", "controller: ViceHook's pad read gives buttons 0x{raw:04X}");
        }
    }

    /// Logs `why` there is no app, once for each reason.
    // ViceHook watchers run on game scripts outside the plugin tick. Only
    // install them once the phone UI they serve is actually available.
    fn prepare_ui(&mut self, now: u64, connect: impl FnOnce() -> Result<Vise, String>) -> bool {
        if self.vise.is_none() {
            if now < self.next_try {
                return false;
            }
            self.next_try = now + RETRY_TICKS;
            match connect() {
                Ok(v) => {
                    dlog!(Info, "phone", "VISE's game UI found: {}", v.describe());
                    self.vise = Some(v);
                }
                Err(why) => {
                    self.say(why);
                    return false;
                }
            }
        }
        self.uibind.tick();
        true
    }

    fn say(&mut self, why: String) {
        if why != self.said {
            dlog!(Info, "phone", "no Co-op app on the phone: {why}; the menu key still opens the menu");
            self.said = why;
        }
    }

    fn add_tile(&mut self) -> Result<(), String> {
        let Some(v) = self.vise.as_ref() else { return Ok(()) };
        if self.icon == 0 {
            let mut key = 0;
            let s = (v.picture_rgba)(v.ctx, ICON_NAME.as_ptr(), ICON_SIZE, ICON_SIZE, ICON.as_ptr(), ICON.len(), &mut key);
            if s != VISE_OK || key == 0 {
                return Err(format!("the icon was not taken ({})", status_name(s)));
            }
            self.icon = key;
        }
        if self.screen == 0 {
            let pixels = screen_test_picture();
            let mut key = 0;
            let s = (v.picture_rgba)(v.ctx, SCREEN_NAME.as_ptr(), SCREEN_W, SCREEN_H, pixels.as_ptr(), pixels.len(), &mut key);
            dlog!(Info, "phone", "screen picture '{}' {SCREEN_W}x{SCREEN_H}: {} key 0x{key:016x}", SCREEN_NAME.to_string_lossy(), status_name(s));
            if s == VISE_OK && key != 0 {
                self.screen = key;
                crate::uibind::set_our_picture(key);
            }
        }
        let mut id = 0;
        let s = (v.app_add)(v.ctx, TILE_NAME.as_ptr(), TILE_LABEL.as_ptr(), self.icon, &mut id);
        // Unavailable with an id: the phone is put away, and the tile is
        // added the next time it opens.
        if (s == VISE_OK || s == VISE_ERR_UNAVAILABLE) && id != 0 {
            dlog!(Info, "phone", "the Co-op app is on the phone (tile {id}{})", if s == VISE_OK { "" } else { ", from the next time it opens" });
            self.tile = Some(id);
            self.said.clear();
            Ok(())
        } else {
            Err(format!("the tile was not added ({})", status_name(s)))
        }
    }

    fn remove_tile(&mut self) {
        if let (Some(v), Some(id)) = (self.vise.as_ref(), self.tile.take()) {
            let s = (v.app_remove)(v.ctx, id);
            dlog!(Info, "phone", "the Co-op app is off the phone ({})", status_name(s));
        }
    }

    fn show(&mut self, m: &Mod, menu: &mut Menu, custom: Option<[u16; 4]>, status: &str) {
        let Some(v) = self.vise.as_ref() else { return };
        let Some(rect) = screen(v, custom) else {
            dlog!(Warn, "phone", "the Co-op app was opened, but VISE gave no phone screen to draw on");
            return;
        };
        let how = match (custom, window_aspect()) {
            (Some(_), _) => "set by hand".to_string(),
            (None, Some(a)) => format!("VISE's {:?} for a window {a:.3} wide to 1 high", v.screen()),
            (None, None) => "VISE's (the window's shape is unknown)".to_string(),
        };
        dlog!(Info, "phone", "the Co-op app was opened: the menu is on the phone's screen at {rect:?} ({how})");
        let pad_now = match vicehook::vicehook_pad() {
            None => "ViceHook has no pad read (getPadState)".to_string(),
            Some((false, _)) => "ViceHook sees no pad: the game's menu controls stand in".to_string(),
            Some((true, raw)) => format!("ViceHook sees a pad (buttons 0x{raw:04X})"),
        };
        dlog!(Info, "phone", "controller: {pad_now}");
        *lock_shown() = Some(rect);
        vicehook::menu_in_phone(Some((rect, window_aspect().unwrap_or(SIXTEEN_NINE), status)));
        v.overlay(true);
        menu.set_open(m, true);
        self.showing = true;
    }

    /// The menu is no longer on the phone: back to the left side, the
    /// phone's screen given back, the game's input held a moment.
    fn leave(&mut self, m: &Mod) {
        if !self.showing {
            return;
        }
        self.showing = false;
        vicehook::menu_in_phone(None);
        if let Some(v) = self.vise.as_ref() {
            v.overlay(false);
        }
        self.hold = HOLD_TICKS;
        m.capture_input(true);
    }

    /// The mod is unloading: the tile off the phone.
    pub fn unload(&mut self, m: &Mod) {
        if self.in_picture.take().is_some() {
            vicehook::menu_into_picture(false);
        }
        self.glass.unload(m);
        if let (Some(v), Some(tile)) = (self.vise.as_ref(), self.picture_app.take()) {
            (v.app_remove)(v.ctx, tile);
        }
        vicehook::menu_in_phone(None);
        if let Some(v) = self.vise.as_ref() {
            v.overlay(false);
        }
        self.remove_tile();
    }
}

#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> *mut c_void;
    fn GetClientRect(window: *mut c_void, out: *mut Rect) -> i32;
}

/// The game window's width over its height (its class, `sgaWindowClass`,
/// as ViceHook's log names it), when it can be found.
pub fn window_aspect() -> Option<f32> {
    let class: Vec<u16> = "sgaWindowClass".encode_utf16().chain(Some(0)).collect();
    // SAFETY: a NUL-terminated class name and no title; null is handled.
    let window = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    if window.is_null() {
        return None;
    }
    let mut r = Rect::default();
    // SAFETY: a window handle and a RECT to fill.
    if unsafe { GetClientRect(window, &mut r) } == 0 {
        return None;
    }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    (w > 0 && h > 0).then(|| w as f32 / h as f32)
}

/// The phone's screen to draw on: the one set by hand, else VISE's made
/// right for this window's shape.
fn screen(v: &Vise, custom: Option<[u16; 4]>) -> Option<[f32; 4]> {
    if let Some(c) = custom {
        return Some(to_fractions(c));
    }
    let r = v.screen()?;
    Some(window_aspect().map_or(r, |a| for_aspect(r, a)))
}

/// VISE's phone screen is given for a 16:9 window. On a wider one the game
/// keeps its phone in the 16:9 middle, so the place is squeezed into that.
fn for_aspect(rect: [f32; 4], aspect: f32) -> [f32; 4] {
    if aspect <= SIXTEEN_NINE * 1.01 {
        return rect;
    }
    let k = SIXTEEN_NINE / aspect;
    let [x, y, w, h] = rect;
    [(1.0 - k) / 2.0 + x * k, y, w * k, h]
}

/// A test picture for the picture-only app: dark blue, a cyan band at the
/// top and a magenta one at the bottom (to see which way up it is), and the
/// app's icon in the middle.
fn screen_test_picture() -> Vec<u8> {
    let (w, h) = (SCREEN_W as usize, SCREEN_H as usize);
    let mut px = vec![0u8; w * h * 4];
    let band = h / 10;
    for y in 0..h {
        let c: [u8; 4] = if y < band {
            [0, 220, 255, 255]
        } else if y >= h - band {
            [255, 0, 200, 255]
        } else {
            [16, 24, 64, 255]
        };
        for x in 0..w {
            px[(y * w + x) * 4..][..4].copy_from_slice(&c);
        }
    }
    let side = ICON_SIZE as usize;
    let (left, top) = ((w - side) / 2, (h - side) / 2);
    for y in 0..side {
        for x in 0..side {
            let src = &ICON[(y * side + x) * 4..][..4];
            if src[3] > 0 {
                px[((top + y) * w + left + x) * 4..][..4].copy_from_slice(src);
            }
        }
    }
    px
}

/// The phone's select, or the game's accept, is held.
fn accept_pressed(m: &Mod) -> bool {
    const SELECT: u32 = joaat("INPUT_CELLPHONE_SELECT");
    std::iter::once(SELECT).chain(MENU_HASHES[4]).any(|hash| m.call(n::IS_CONTROL_PRESSED, &Args::new().int(0).uint(hash)).is_some_and(|r| r.bool()))
}

/// The app's icon: its side in pixels, and its RGBA bytes.
pub fn icon_pixels() -> (u32, &'static [u8]) {
    (ICON_SIZE, ICON)
}

/// Where the app was drawn last, for the Settings page that moves it.
static SHOWN: std::sync::Mutex<Option<[f32; 4]>> = std::sync::Mutex::new(None);

fn lock_shown() -> std::sync::MutexGuard<'static, Option<[f32; 4]>> {
    SHOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

static IN_HAND: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

fn lock_in_hand() -> std::sync::MutexGuard<'static, Option<std::time::Instant>> {
    IN_HAND.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether the phone was out (open in this player's hand) within `within`.
/// Copying the player (`CLONE_PED`) while it is crashed the game.
pub fn in_hand_within(within: std::time::Duration) -> bool {
    lock_in_hand().is_some_and(|t| t.elapsed() < within)
}

/// Where the app was drawn last, in thousandths.
pub fn shown_rect() -> Option<[u16; 4]> {
    lock_shown().map(|r| clamp_rect(r.map(|f| (f * 1000.0).round() as i32)))
}

/// Thousandths to fractions of the window.
fn to_fractions(r: [u16; 4]) -> [f32; 4] {
    r.map(|t| f32::from(t) / 1000.0)
}

/// A rectangle in thousandths, kept on the window and not too small.
pub fn clamp_rect(r: [i32; 4]) -> [u16; 4] {
    let w = r[2].clamp(20, 1000);
    let h = r[3].clamp(20, 1000);
    let x = r[0].clamp(0, 1000 - w);
    let y = r[1].clamp(0, 1000 - h);
    [x, y, w, h].map(|v| u16::try_from(v).unwrap_or(0))
}

/// `x,y,w,h` as fractions of the window (`0.705,0.445,0.130,0.485`).
pub fn parse_rect(text: &str) -> Option<[u16; 4]> {
    let parts: Vec<f32> = text.split(',').map(|p| p.trim().parse::<f32>()).collect::<Result<_, _>>().ok()?;
    let [x, y, w, h] = parts[..] else { return None };
    if [x, y, w, h].iter().any(|v| !(0.0..=1.0).contains(v)) {
        return None;
    }
    Some(clamp_rect([x, y, w, h].map(|f| (f * 1000.0).round() as i32)))
}

/// The other way from `parse_rect`.
pub fn rect_text(r: [u16; 4]) -> String {
    let [x, y, w, h] = to_fractions(r);
    format!("{x:.3},{y:.3},{w:.3},{h:.3}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_phone_sleeps_except_for_explicit_use_and_cleanup() {
        let mut phone = Phone::default();
        assert!(!phone.needs_tick(false));
        assert!(phone.needs_tick(true));
        phone.showing = true;
        assert!(phone.needs_tick(false));
        phone.showing = false;
        phone.hold = 1;
        assert!(phone.needs_tick(false));
    }

    #[test]
    fn missing_vise_skips_ui_hooks_and_throttles_retries() {
        let mut phone = Phone::default();
        assert!(!phone.prepare_ui(0, || Err("missing".into())));
        assert!(!phone.prepare_ui(RETRY_TICKS - 1, || panic!("early retry")));
        assert!(!phone.prepare_ui(RETRY_TICKS, || Err("still missing".into())));
        assert_eq!(phone.next_try, RETRY_TICKS * 2);
        assert!(!phone.uibind.watch_attempted());
        assert!(!phone.glass.armed());
    }

    #[test]
    fn the_coop_screen_is_up_from_its_open_to_an_exit() {
        assert!(coop_up_after(false, PICTURE_APP_ID));
        assert!(coop_up_after(true, joaat("COOP_HOST")));
        assert!(!coop_up_after(true, joaat("EXIT")));
        assert!(!coop_up_after(true, 0xde4c_1007));
        assert!(!coop_up_after(false, 2_768_156_407));
    }

    #[test]
    fn menu_words_follow_the_session() {
        let w = menu_words("not in one");
        assert_eq!(w[0], "Not in a session");
        assert_eq!(w[1], "Host a session");
        let w = menu_words("hosting, connected");
        assert_eq!(w[0], "Hosting, connected");
        assert_eq!(w[1], "Hosting now");
        assert_eq!(w[3], "You and your friend");
        assert_eq!(menu_words("joined")[3], "You and your friend");
        assert_eq!(clean("a\nb"), "ab");
        assert_eq!(clean(""), "-");
    }

    fn pixel(p: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [p[i], p[i + 1], p[i + 2], p[i + 3]]
    }

    #[test]
    fn the_icon_is_the_picture_with_clear_corners() {
        let (p, n) = (ICON, ICON_SIZE);
        assert_eq!(p.len(), (n * n * 4) as usize);
        assert_eq!(pixel(p, n, 0, 0)[3], 0, "clear in the corner");
        assert_eq!(pixel(p, n, n - 1, n - 1)[3], 0, "clear in the far corner");
        let mid = pixel(p, n, n / 2, n / 8);
        assert_eq!(mid[3], 255, "solid inside");
        assert!(mid[0] < 80 && mid[1] < 80, "the dark fill near the top: {mid:?}");
    }

    #[test]
    fn an_ultrawide_window_squeezes_the_phone_into_the_middle() {
        let vise = to_fractions(VISE_DEFAULT);
        assert_eq!(for_aspect(vise, SIXTEEN_NINE), vise, "16:9 as VISE gives it");
        assert_eq!(for_aspect(vise, 4.0 / 3.0), vise, "narrower is left alone");
        let [x, y, w, h] = for_aspect(vise, 3440.0 / 1440.0);
        assert!((x - 0.705).abs() < 0.002 && (w - 0.130).abs() < 0.002, "{x} {w}");
        assert_eq!((y, h), (vise[1], vise[3]));
    }

    #[test]
    fn a_hand_set_screen_reads_writes_and_stays_on_the_window() {
        assert_eq!(parse_rect("0.705,0.445,0.130,0.485"), Some([705, 445, 130, 485]));
        assert_eq!(parse_rect(" 0.7 , 0.4, 0.1 ,0.5"), Some([700, 400, 100, 500]));
        assert_eq!(rect_text([705, 445, 130, 485]), "0.705,0.445,0.130,0.485");
        assert_eq!(parse_rect("0.7,0.4,0.1"), None);
        assert_eq!(parse_rect("1.5,0.4,0.1,0.5"), None);
        assert_eq!(parse_rect("a,b,c,d"), None);
        assert_eq!(clamp_rect([990, -5, 200, 5]), [800, 0, 200, 20]);
    }

    #[test]
    fn control_names_hash_as_the_game_does() {
        // As VISE's ui_kit_game.luau has them for this build.
        assert_eq!(joaat("INPUT_PHONE"), 0x4CF8_71D0);
        assert_eq!(joaat("INPUT_JUMP"), 0xD9D0_E1C0);
        assert_eq!(joaat("INPUT_FRONTEND_ACCEPT"), 0xC7B5_340A);
        assert_eq!(joaat("INPUT_GAME_MENU_UP"), 0x911C_B09E);
        assert_eq!(joaat("INPUT_SCRIPT_PAD_DOWN"), 0xB1DA_5574);
        assert!(PHONE_CONTROLS.len() <= 64, "one bit each in `seen`");
        // VISE's ui_kit_game.luau READ table for this build, in the same order.
        assert_eq!(
            MENU_HASHES,
            [
                [0x911C_B09E, 0x0DC1_5ADD, 0x6319_DB71],
                [0x4403_F97F, 0xB1DA_5574, 0x05CA_7C52],
                [0xAD7F_CC5B, 0x1AF8_1D9E, 0xA65E_BAB4],
                [0x65F9_EC5B, 0x82A9_B758, 0xDEB3_4313],
                [0x43DB_F61F, 0x3793_3367, 0xC7B5_340A],
                [0x3085_88E6, 0x22A3_B800, 0x156F_7119],
            ]
        );
    }

    #[test]
    fn the_table_slots_match_game_ui_hpp() {
        // Byte offsets of the entries in VISE's `vise_gameui_api_v1`.
        assert_eq!(HEADER + slot::PHONE_APP_ADD * 8, 144);
        assert_eq!(HEADER + slot::PHONE_APP_REMOVE * 8, 152);
        assert_eq!(HEADER + slot::PHONE_IS_OPEN * 8, 336);
        assert_eq!(HEADER + slot::PHONE_SCREEN_RECT * 8, 344);
        assert_eq!(HEADER + slot::PHONE_APP_POLL * 8, 384);
        assert_eq!(HEADER + slot::PICTURE_RGBA * 8, 592);
        assert_eq!(HEADER + slot::PHONE_SCREEN_STATE * 8, 632);
        assert_eq!(std::mem::size_of::<PhoneState>(), 128);
        assert_eq!(std::mem::offset_of!(PhoneState, home_fill_generation), 32);
        let p = screen_test_picture();
        assert_eq!(p.len(), (SCREEN_W * SCREEN_H * 4) as usize);
        assert_eq!(&p[..4], &[0, 220, 255, 255]);
        assert_eq!(&p[p.len() - 4..], &[255, 0, 200, 255]);
        assert_eq!(HEADER + slot::PHONE_OVERLAY_SET * 8, 640);
        assert_eq!(HEADER + slot::PHONE_APP_ADD_CLONE * 8, 400);
        assert_eq!(std::mem::size_of::<Table>(), 648, "the whole table as VISE's header has it");
        assert_eq!(std::mem::offset_of!(Table, entries), HEADER);
    }

    #[test]
    fn an_entry_past_a_short_table_is_none() {
        let mut t = Table { size: 0, version: 1, available: 1, reserved: 0, ctx: std::ptr::null_mut(), entries: [1; slot::COUNT] };
        t.size = (HEADER + (slot::PICTURE_RGBA + 1) * 8) as u32;
        assert!(t.entry(slot::PICTURE_RGBA).is_some());
        assert!(t.entry(slot::PHONE_OVERLAY_SET).is_none(), "an older VISE's table ends before it");
        t.entries[slot::PHONE_APP_ADD] = 0;
        assert!(t.entry(slot::PHONE_APP_ADD).is_none(), "a null entry");
    }
}
