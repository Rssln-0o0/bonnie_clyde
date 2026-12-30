//! Keys and controllers, read by a thread of our own while the game is in
//! front, and kept from the game while the menu is up.
//!
//! The program that runs the game asks Windows for keys
//! (`GetAsyncKeyState`) and controllers (`XInputGetState`), and SDL for
//! other controllers. Those answers go through here.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use larp_mod_api::{RawPad, pad};

use super::{detour, lock, run, say, win};

/// `XINPUT_GAMEPAD`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Gamepad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    left_x: i16,
    left_y: i16,
    right_x: i16,
    right_y: i16,
}

/// `XINPUT_STATE`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PadState {
    packet: u32,
    pad: Gamepad,
}

type XInputGetState = extern "system" fn(u32, *mut PadState) -> u32;

/// XInput's buttons and larp's (`larp_mod_api::pad`).
const BUTTONS: [(u16, u32); 14] = [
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
/// XInput's buttons a menu is worked with: up, down, left, right, A, B.
const MENU_BUTTONS: u16 = 0x000F | 0x1000 | 0x2000;

struct Input {
    down: [bool; 256],
    /// Went down since the last tick began.
    went_down: [bool; 256],
    /// What `went_down` held when this tick began: what the mod sees.
    pressed: [bool; 256],
    /// The key held last, and when it types again (ms).
    repeat: Option<(usize, u64)>,
    want_text: bool,
    text: VecDeque<u32>,
    /// The controller as read last, if any.
    now: Option<Gamepad>,
    pad: RawPad,
    pad_before: u32,
    pad_pressed: u32,
}

const NO_PAD: RawPad = RawPad {
    connected: 0,
    buttons: 0,
    left_trigger: 0.0,
    right_trigger: 0.0,
    left_x: 0.0,
    left_y: 0.0,
    right_x: 0.0,
    right_y: 0.0,
};

impl Input {
    const fn new() -> Self {
        Input {
            down: [false; 256],
            went_down: [false; 256],
            pressed: [false; 256],
            repeat: None,
            want_text: false,
            text: VecDeque::new(),
            now: None,
            pad: NO_PAD,
            pad_before: 0,
            pad_pressed: 0,
        }
    }

    /// The keys held `now` (ms).
    fn keys(&mut self, held: &[bool; 256], now: u64) {
        const SHIFT: usize = 0x10;
        const FIRST_REPEAT_MS: u64 = 500;
        const REPEAT_MS: u64 = 33;
        const TEXT_KEPT: usize = 256;
        let mut typed = Vec::new();
        for (k, &is_down) in held.iter().enumerate() {
            if is_down && !self.down[k] {
                self.went_down[k] = true;
                self.repeat = Some((k, now + FIRST_REPEAT_MS));
                typed.push(k);
            }
        }
        match self.repeat {
            Some((k, _)) if !held[k] => self.repeat = None,
            Some((k, at)) if now >= at => {
                self.repeat = Some((k, now + REPEAT_MS));
                typed.push(k);
            }
            _ => {}
        }
        self.down = *held;
        if self.want_text {
            let room = TEXT_KEPT.saturating_sub(self.text.len());
            self.text.extend(
                typed
                    .into_iter()
                    .filter_map(|k| char_of(k as u32, held[SHIFT]))
                    .map(u32::from)
                    .take(room),
            );
        }
    }

    /// What the mod sees this tick. `game`: buttons (larp's) the game's own
    /// menu controls say are held.
    fn blur(&mut self) {
        let typing = self.want_text;
        *self = Self::new();
        self.want_text = typing;
    }

    fn begin(&mut self, game: u32) {
        self.pressed = std::mem::replace(&mut self.went_down, [false; 256]);
        let p = self.now.unwrap_or_default();
        let buttons = BUTTONS
            .iter()
            .filter(|(x, _)| p.buttons & x != 0)
            .fold(game, |b, (_, l)| b | l);
        let axis = |v: i16| (f32::from(v) / 32767.0).clamp(-1.0, 1.0);
        self.pad = RawPad {
            connected: u32::from(self.now.is_some() || game != 0),
            buttons,
            left_trigger: f32::from(p.left_trigger) / 255.0,
            right_trigger: f32::from(p.right_trigger) / 255.0,
            left_x: axis(p.left_x),
            left_y: axis(p.left_y),
            right_x: axis(p.right_x),
            right_y: axis(p.right_y),
        };
        self.pad_pressed = buttons & !self.pad_before;
        self.pad_before = buttons;
    }
}

static INPUT: Mutex<Input> = Mutex::new(Input::new());
/// Buttons the game's menu controls hold, for controllers not seen here.
static GAME_PAD: AtomicU32 = AtomicU32::new(0);
static CAPTURE: AtomicBool = AtomicBool::new(false);
static LAST_TICK: AtomicU64 = AtomicU64::new(0);

/// The character a key types on a US layout, or a control character for
/// Enter, Backspace, Escape and Tab. Enough for addresses, codes and names.
fn char_of(vk: u32, shift: bool) -> Option<char> {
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
        0xBA => {
            if shift {
                ':'
            } else {
                ';'
            }
        }
        0xBB => {
            if shift {
                '+'
            } else {
                '='
            }
        }
        0xBC => {
            if shift {
                '<'
            } else {
                ','
            }
        }
        0xBD => {
            if shift {
                '_'
            } else {
                '-'
            }
        }
        0xBE => {
            if shift {
                '>'
            } else {
                '.'
            }
        }
        0xBF => {
            if shift {
                '?'
            } else {
                '/'
            }
        }
        0xDB => {
            if shift {
                '{'
            } else {
                '['
            }
        }
        0xDD => {
            if shift {
                '}'
            } else {
                ']'
            }
        }
        _ => return None,
    };
    Some(c)
}

// ---- What the mod asks ------------------------------------------------------

/// Starts a tick: what was pressed since the last one is what it sees.
pub fn begin_tick() {
    let mut i = lock(&INPUT);
    i.begin(GAME_PAD.load(Ordering::Relaxed));
    LAST_TICK.store(win::now_ms(), Ordering::Relaxed);
}

pub fn key_pressed(vk: u32) -> bool {
    lock(&INPUT).pressed[(vk & 0xff) as usize]
}

pub fn key_down(vk: u32) -> bool {
    lock(&INPUT).down[(vk & 0xff) as usize]
}

pub fn pad_now() -> RawPad {
    lock(&INPUT).pad
}

pub fn pad_pressed(buttons: u32) -> bool {
    lock(&INPUT).pad_pressed & buttons != 0
}

/// The buttons the game's menu controls hold now, for the next tick.
pub fn set_game_pad(buttons: u32) {
    GAME_PAD.store(buttons, Ordering::Relaxed);
}

/// Keeps keys and the menu buttons from the game while `on`.
pub fn capture(on: bool) {
    CAPTURE.store(on, Ordering::Relaxed);
}

pub fn want_text(on: bool) {
    let mut i = lock(&INPUT);
    i.want_text = on;
    if !on {
        i.text.clear();
    }
}

/// Takes up to `max` of the characters typed since.
pub fn typed(max: usize) -> Vec<u32> {
    let mut i = lock(&INPUT);
    let n = max.min(i.text.len());
    i.text.drain(..n).collect()
}

/// Whether the game gets no keys now. It lapses when the ticks stop (a
/// loading screen): nothing could turn it off then.
fn kept_from_game() -> bool {
    const LAPSES_MS: u64 = 500;
    CAPTURE.load(Ordering::Relaxed)
        && !run::stopped()
        && win::now_ms().saturating_sub(LAST_TICK.load(Ordering::Relaxed)) < LAPSES_MS
}

// ---- Between Windows and the game -------------------------------------------

static KEY_STATE: AtomicUsize = AtomicUsize::new(0);
static PAD_STATE: AtomicUsize = AtomicUsize::new(0);

extern "system" fn game_key_state(key: i32) -> i16 {
    /// Below it are the mouse's buttons.
    const FIRST_KEY: i32 = 0x08;
    if key >= FIRST_KEY && kept_from_game() {
        return 0;
    }
    // SAFETY: the function this one stands in for.
    unsafe {
        std::mem::transmute::<usize, extern "system" fn(i32) -> i16>(
            KEY_STATE.load(Ordering::Acquire),
        )(key)
    }
}

extern "system" fn game_pad_state(user: u32, out: *mut PadState) -> u32 {
    // SAFETY: the function this one stands in for.
    let got = unsafe {
        std::mem::transmute::<usize, XInputGetState>(PAD_STATE.load(Ordering::Acquire))(user, out)
    };
    if got == 0 && !out.is_null() && kept_from_game() {
        // SAFETY: the caller's state, just filled.
        unsafe { (*out).pad.buttons &= !MENU_BUTTONS };
    }
    got
}

/// What SDL last told the game of its controller: XInput's buttons, the six
/// axes (left x and y, right x and y, the triggers), and when.
static SDL_BUTTONS: AtomicU32 = AtomicU32::new(0);
static SDL_AXES: [AtomicI32; 6] = [const { AtomicI32::new(0) }; 6];
static SDL_AT: AtomicU64 = AtomicU64::new(0);
static SDL_BUTTON: AtomicUsize = AtomicUsize::new(0);
static SDL_AXIS: AtomicUsize = AtomicUsize::new(0);

/// XInput's button for one of SDL3's (`SDL_GamepadButton`), or 0.
fn sdl_button(button: i32) -> u16 {
    const MAP: [u16; 15] = [
        0x1000, 0x2000, 0x4000, 0x8000, 0x0020, 0, 0x0010, 0x0040, 0x0080, 0x0100, 0x0200, 0x0001,
        0x0002, 0x0004, 0x0008,
    ];
    usize::try_from(button)
        .ok()
        .and_then(|b| MAP.get(b))
        .copied()
        .unwrap_or(0)
}

extern "C" fn game_sdl_button(gamepad: *mut c_void, button: i32) -> u8 {
    // SAFETY: SDL_GetGamepadButton, called as it was.
    let held = unsafe {
        std::mem::transmute::<usize, extern "C" fn(*mut c_void, i32) -> u8>(
            SDL_BUTTON.load(Ordering::Acquire),
        )(gamepad, button)
    };
    let bit = sdl_button(button);
    if held != 0 {
        SDL_BUTTONS.fetch_or(bit.into(), Ordering::Relaxed);
    } else {
        SDL_BUTTONS.fetch_and(!u32::from(bit), Ordering::Relaxed);
    }
    SDL_AT.store(win::now_ms(), Ordering::Relaxed);
    if bit & MENU_BUTTONS != 0 && kept_from_game() {
        0
    } else {
        held
    }
}

extern "C" fn game_sdl_axis(gamepad: *mut c_void, axis: i32) -> i16 {
    // SAFETY: SDL_GetGamepadAxis, called as it was.
    let v = unsafe {
        std::mem::transmute::<usize, extern "C" fn(*mut c_void, i32) -> i16>(
            SDL_AXIS.load(Ordering::Acquire),
        )(gamepad, axis)
    };
    if let Some(a) = usize::try_from(axis).ok().and_then(|a| SDL_AXES.get(a)) {
        a.store(v.into(), Ordering::Relaxed);
        SDL_AT.store(win::now_ms(), Ordering::Relaxed);
    }
    v
}

/// SDL's controller, while the game reads one.
fn sdl_pad(now: u64) -> Option<Gamepad> {
    const FRESH_MS: u64 = 1000;
    if now.saturating_sub(SDL_AT.load(Ordering::Relaxed)) > FRESH_MS {
        return None;
    }
    let axis = |i: usize| SDL_AXES[i].load(Ordering::Relaxed);
    // SDL's sticks count down as up, and its triggers go to 32767.
    let up = |i: usize| (-axis(i)).clamp(-32768, 32767) as i16;
    let trigger = |i: usize| (axis(i).max(0) / 128).min(255) as u8;
    Some(Gamepad {
        buttons: SDL_BUTTONS.load(Ordering::Relaxed) as u16,
        left_trigger: trigger(4),
        right_trigger: trigger(5),
        left_x: axis(0) as i16,
        left_y: up(1),
        right_x: axis(2) as i16,
        right_y: up(3),
    })
}

/// Two readings, of the same controller or two, as one.
fn merged(a: Option<Gamepad>, b: Option<Gamepad>) -> Option<Gamepad> {
    let (Some(p), Some(q)) = (a, b) else {
        return a.or(b);
    };
    let further = |x: i16, y: i16| {
        if x.unsigned_abs() >= y.unsigned_abs() {
            x
        } else {
            y
        }
    };
    Some(Gamepad {
        buttons: p.buttons | q.buttons,
        left_trigger: p.left_trigger.max(q.left_trigger),
        right_trigger: p.right_trigger.max(q.right_trigger),
        left_x: further(p.left_x, q.left_x),
        left_y: further(p.left_y, q.left_y),
        right_x: further(p.right_x, q.right_x),
        right_y: further(p.right_y, q.right_y),
    })
}

/// XInput's four places. Asking about an empty one is slow, so each is asked
/// again only now and then, never two at once.
struct XInput {
    ask: Option<XInputGetState>,
    again: [u64; 4],
}

impl XInput {
    const EMPTY_FOR_MS: u64 = 2000;

    fn new() -> Self {
        const SYSTEM32: u32 = 0x800;
        let name = "xinput1_4.dll";
        let mut dll = win::module(name);
        if dll.is_null() {
            // SAFETY: Windows' own DLL, from its own folder only.
            dll = unsafe {
                win::LoadLibraryExW(win::wide(name).as_ptr(), std::ptr::null_mut(), SYSTEM32)
            };
        }
        // SAFETY: the export's signature.
        let ask = win::export(dll, c"XInputGetState")
            .map(|f| unsafe { std::mem::transmute::<usize, XInputGetState>(f) });
        let now = win::now_ms();
        XInput {
            ask,
            again: std::array::from_fn(|i| now + i as u64 * Self::EMPTY_FOR_MS / 4),
        }
    }

    fn read(&mut self, now: u64) -> Option<Gamepad> {
        let ask = self.ask?;
        let mut got = None;
        for (user, again) in self.again.iter_mut().enumerate() {
            if now < *again {
                continue;
            }
            let mut s = PadState::default();
            if ask(user as u32, &mut s) == 0 {
                got = merged(got, Some(s.pad));
            } else {
                *again = now + Self::EMPTY_FOR_MS;
            }
        }
        got
    }
}

// ---- Reading ----------------------------------------------------------------

/// Puts this between Windows and the game, and starts reading.
pub fn start() {
    // SAFETY: null for the program itself, always loaded.
    let program = unsafe { win::GetModuleHandleW(std::ptr::null()) } as usize;
    // SAFETY: functions of the same kinds; the DLL was pinned at load.
    let (keys, pads) = unsafe {
        (
            detour::replace_import(
                program,
                "user32.dll",
                "GetAsyncKeyState",
                game_key_state as *const () as usize,
                |f| KEY_STATE.store(f, Ordering::Release),
            ),
            detour::replace_import(
                program,
                "xinput1_4.dll",
                "XInputGetState",
                game_pad_state as *const () as usize,
                |f| PAD_STATE.store(f, Ordering::Release),
            ),
        )
    };
    say(&format!(
        "kept from the game while the menu is up: keys {}, controllers {}",
        yes(keys),
        yes(pads)
    ));
    if let Err(e) = std::thread::Builder::new()
        .name("bc-coop-input".into())
        .spawn(read_on)
    {
        say(&format!("no keys or controllers: {e}"));
    }
}

fn yes(on: bool) -> &'static str {
    if on { "yes" } else { "no" }
}

/// Hooks SDL's two questions about controllers, once it is loaded. True when
/// there is nothing more to do.
fn hook_sdl() -> bool {
    let dll = win::module("SDL3.dll");
    let (Some(button), Some(axis)) = (
        win::export(dll, c"SDL_GetGamepadButton"),
        win::export(dll, c"SDL_GetGamepadAxis"),
    ) else {
        return false;
    };
    // SAFETY: SDL's exports and functions of the same kinds.
    let done = unsafe {
        detour::hook(button, game_sdl_button as *const () as usize, None, |f| {
            SDL_BUTTON.store(f, Ordering::Release)
        })
        .and_then(|()| {
            detour::hook(axis, game_sdl_axis as *const () as usize, None, |f| {
                SDL_AXIS.store(f, Ordering::Release)
            })
        })
    };
    match done {
        Ok(()) => say("SDL's controllers are read too"),
        Err(why) => say(&format!("SDL's controllers can't be read: {why}")),
    }
    true
}

fn read_on() {
    const EVERY: Duration = Duration::from_millis(8);
    const SLOW_MS: u64 = 5000;
    let mut front_before = false;
    let mut xinput = XInput::new();
    let (mut sdl_done, mut slow_at) = (false, 0);
    while !run::stopped() {
        std::thread::sleep(if front_before {
            EVERY
        } else {
            Duration::from_millis(50)
        });
        let now = win::now_ms();
        if now >= slow_at {
            slow_at = now + SLOW_MS;
            sdl_done = sdl_done || hook_sdl();
            run::check_again();
        }
        let front = win::in_front();
        let mut held = [false; 256];
        let mut pad = None;
        if front {
            for (k, h) in held.iter_mut().enumerate().skip(0x08) {
                // SAFETY: any key number may be asked about.
                *h = unsafe { win::GetAsyncKeyState(k as i32) } < 0;
            }
            pad = merged(xinput.read(now), sdl_pad(now));
        }
        let mut i = lock(&INPUT);
        if front {
            if !front_before {
                i.down = held;
                i.pad_before = u32::MAX;
            }
            i.keys(&held, now);
            i.now = pad;
        } else if front_before {
            GAME_PAD.store(0, Ordering::Relaxed);
            i.blur();
        }
        front_before = front;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_type_what_a_us_keyboard_types() {
        let typed: String = [0x31, 0x30, 0xBE, 0x30, 0xBE, 0x30, 0xBE, 0x32]
            .iter()
            .filter_map(|&k| char_of(k, false))
            .collect();
        assert_eq!(typed, "10.0.0.2");
        assert_eq!(char_of(0xBA, true), Some(':'));
        assert_eq!(char_of(0x41, false), Some('a'));
        assert_eq!(char_of(0x41, true), Some('A'));
        assert_eq!(char_of(0x6E, false), Some('.'));
        assert_eq!(char_of(0x0D, false), Some('\r'));
        assert_eq!(char_of(0x70, false), None);
    }

    fn held(keys: &[usize]) -> [bool; 256] {
        std::array::from_fn(|k| keys.contains(&k))
    }

    #[test]
    fn background_input_is_dropped_without_losing_text_mode() {
        let mut i = Input::new();
        i.want_text = true;
        i.keys(&held(&[65]), 1);
        i.blur();
        i.begin(0);
        assert!(i.want_text && i.text.is_empty() && !i.pressed[65] && !i.down[65]);
    }
    #[test]
    fn a_press_between_ticks_is_seen_by_the_next_one_only() {
        let mut i = Input::new();
        i.keys(&held(&[0x70]), 0);
        i.keys(&held(&[]), 8);
        i.begin(0);
        assert!(i.pressed[0x70] && !i.down[0x70]);
        i.begin(0);
        assert!(!i.pressed[0x70]);
    }

    #[test]
    fn a_held_key_types_again_after_a_while() {
        let mut i = Input::new();
        i.want_text = true;
        for ms in (0..=600).step_by(8) {
            i.keys(&held(&[0x10, 0x41]), ms);
        }
        i.keys(&held(&[]), 608);
        let text: String = i.text.iter().filter_map(|&c| char::from_u32(c)).collect();
        assert!(
            (3..=5).contains(&text.len()) && text.chars().all(|c| c == 'A'),
            "{text}"
        );
        i.begin(0);
        assert!(i.pressed[0x41], "but it was pressed once");
        i.keys(&held(&[]), 2000);
        assert_eq!(i.text.len(), text.len());
    }

    #[test]
    fn the_controller_becomes_larps_and_the_games_own_buttons_join_it() {
        let mut i = Input::new();
        i.now = Some(Gamepad {
            buttons: 0x1000 | 0x0001,
            left_trigger: 255,
            left_y: 32767,
            ..Gamepad::default()
        });
        i.begin(pad::B);
        assert_eq!(i.pad.buttons, pad::A | pad::UP | pad::B);
        assert_eq!(
            (i.pad.connected, i.pad.left_trigger, i.pad.left_y),
            (1, 1.0, 1.0)
        );
        assert_eq!(i.pad_pressed, i.pad.buttons);
        i.begin(0);
        assert_eq!(i.pad_pressed, 0, "held, not pressed again");
    }

    #[test]
    fn two_readings_make_one_controller() {
        let a = Gamepad {
            buttons: 1,
            left_x: 100,
            ..Gamepad::default()
        };
        let b = Gamepad {
            buttons: 2,
            left_x: -200,
            right_trigger: 9,
            ..Gamepad::default()
        };
        assert_eq!(
            merged(Some(a), Some(b)),
            Some(Gamepad {
                buttons: 3,
                left_x: -200,
                right_trigger: 9,
                ..Gamepad::default()
            })
        );
        assert_eq!(merged(None, Some(b)), Some(b));
        assert_eq!(merged(None, None), None);
    }

    #[test]
    fn sdls_buttons_are_named_by_place() {
        assert_eq!(
            [sdl_button(0), sdl_button(1), sdl_button(11), sdl_button(14)],
            [0x1000, 0x2000, 0x0001, 0x0008]
        );
        assert_eq!([sdl_button(5), sdl_button(-1), sdl_button(40)], [0, 0, 0]);
    }

    #[test]
    fn nothing_is_kept_from_the_game_without_ticks() {
        capture(true);
        assert!(!kept_from_game());
        capture(false);
    }
}
