use super::{DIRECTORY, draw, lock};
use larp_mod_api::{Api, CommandFn, RawPad, ScriptStartFn, TickFn, VERSION};
use pengvin_mod::{Host, LogLevel, input::*};
use std::{
    cell::Cell,
    ffi::{CStr, c_char, c_void},
    sync::{LazyLock, Mutex},
    time::Instant,
};

// A native call is possible only inside this thread's borrowed script scope.
thread_local! {static CURRENT:Cell<Option<(Host,u32,Instant)>>=const{Cell::new(None)};}
pub(super) struct Scope;
impl Scope {
    pub fn enter(h: Host, frame: u32, start: Instant) -> Self {
        CURRENT.set(Some((h, frame, start)));
        Self
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.set(None);
    }
}
fn host() -> Option<Host> {
    CURRENT.get().map(|v| v.0)
}
pub(super) fn string(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // All callers provide NUL-terminated text owned by our shared menu.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}
extern "C" fn log(_: *const c_char, text: *const c_char) {
    if let Some(h) = host() {
        h.log(LogLevel::Info, &string(text));
    }
}
extern "C" fn reply(text: *const c_char) {
    log(std::ptr::null(), text)
}
extern "C" fn notify(text: *const c_char, ms: u32) {
    if let Some(h) = host() {
        h.toast(&string(text), ms.clamp(250, 15000));
    }
}
extern "C" fn data_dir() -> *const c_char {
    lock(&DIRECTORY)
        .as_ref()
        .map_or(std::ptr::null(), |p| p.as_ptr())
}
extern "C" fn seconds() -> f64 {
    CURRENT.get().map_or(0., |v| v.2.elapsed().as_secs_f64())
}
extern "C" fn tick_count() -> u64 {
    CURRENT.get().map_or(0, |v| u64::from(v.1))
}
pub(super) fn resolve(name: &str) -> Option<u64> {
    host()?.natives().resolve(name)
}
extern "C" fn native_exists(hash: u64) -> bool {
    host().is_some_and(|h| h.natives().exists(hash))
}
extern "C" fn invoke(hash: u64, args: *const u64, count: u32, out: *mut u64) -> bool {
    let _timing = crate::pacing::probe(false);
    if count > 32 || out.is_null() || (count != 0 && args.is_null()) {
        return false;
    }
    let Some(h) = host() else { return false };
    let n = h.natives();
    if !n.on_script_thread() || !n.exists(hash) {
        return false;
    }
    // The shared API owns count packed argument slots and four result slots.
    // No borrowed pointers survive this synchronous invocation.
    unsafe {
        let args = if count == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(args, count as usize)
        };
        n.invoke(hash, args, std::slice::from_raw_parts_mut(out, 4))
    }
}

#[derive(Default)]
struct InputState {
    current: [u64; 4],
    pending: [u64; 4],
    chars: Vec<u32>,
    typing: bool,
    requested: bool,
    owned: bool,
    focused: bool,
    pad: RawPad,
    pressed: u32,
}
static KEYS: LazyLock<Mutex<InputState>> = LazyLock::new(Default::default);
impl InputState {
    fn edge(&mut self, key: u8, down: bool, repeats: u16, mods: u8) -> bool {
        if !self.focused || mods & MOD_ALT != 0 {
            return false;
        }
        if down && repeats == 0 {
            self.pending[key as usize / 64] |= 1u64 << (key % 64);
            if self.typing
                && self.chars.len() < 512
                && let Some(c) = crate::runtime::char_of(key.into(), mods & MOD_SHIFT != 0)
            {
                // The title may mask Ctrl by the time the tick processes paste.
                self.chars.push(if mods & MOD_CTRL != 0 && key == 0x56 {
                    0x16
                } else {
                    c as u32
                });
            }
        }
        self.owned
    }
    fn blur(&mut self) {
        self.focused = false;
        self.current = [0; 4];
        self.pending = [0; 4];
        self.pad = RawPad::default();
        self.pressed = 0;
        self.chars.clear();
    }
    fn advance(&mut self, pad: RawPad) {
        // Ignore buttons already held when focus returns.
        if !self.focused {
            self.pad = pad;
        }
        self.current = std::mem::take(&mut self.pending);
        self.pressed = pad.buttons & !self.pad.buttons;
        self.pad = pad;
        self.focused = true;
    }
}
pub fn edge(key: u8, down: bool, repeats: u16, mods: u8) -> bool {
    lock(&KEYS).edge(key, down, repeats, mods)
}
pub fn begin_frame(h: Host, focused: bool) {
    if !focused {
        release(h);
        lock(&KEYS).blur();
        return;
    }
    // SDK and shared pad masks use the same first 14 bits.
    let pad = h
        .input()
        .pad_state(0)
        .map(|p| RawPad {
            connected: 1,
            buttons: p.buttons & 0x3fff,
            left_trigger: p.left_trigger,
            right_trigger: p.right_trigger,
            left_x: p.left_x,
            left_y: p.left_y,
            right_x: p.right_x,
            right_y: p.right_y,
        })
        .unwrap_or_default();
    lock(&KEYS).advance(pad);
}
pub fn sync_focus(h: Host, focused: bool) -> bool {
    let (request, owned) = {
        let s = lock(&KEYS);
        (s.requested && focused, s.owned)
    };
    let api = h.input();
    if request {
        if !owned && !api.focus(true) {
            return false;
        }
        lock(&KEYS).owned = true;
        api.block_title(BLOCK_KEYBOARD | BLOCK_MOUSE | BLOCK_ALL_PAD);
    } else if owned {
        api.focus(false);
        lock(&KEYS).owned = false;
    }
    true
}
pub fn release(h: Host) {
    let owned = std::mem::take(&mut *lock(&KEYS)).owned;
    if owned {
        h.input().focus(false);
    }
}
pub fn clear() {
    *lock(&KEYS) = InputState::default();
}
pub fn release_current() {
    if let Some(h) = host() {
        release(h);
    }
}
extern "C" fn capture_input(v: bool) {
    lock(&KEYS).requested = v;
}
extern "C" fn key_pressed(v: u32) -> bool {
    v < 256 && lock(&KEYS).current[v as usize / 64] & (1u64 << (v % 64)) != 0
}
extern "C" fn key_down(v: u32) -> bool {
    v < 256 && lock(&KEYS).focused && host().is_some_and(|h| h.input().is_key_down(v as u8))
}
extern "C" fn get_pad(out: *mut RawPad) -> bool {
    if out.is_null() {
        return false;
    }
    let p = lock(&KEYS).pad;
    unsafe {
        out.write(p);
    }
    p.connected != 0
}
extern "C" fn pad_pressed(b: u32) -> bool {
    lock(&KEYS).pressed & b != 0
}
extern "C" fn want_text(v: bool) {
    let mut s = lock(&KEYS);
    s.chars.clear();
    s.typing = v;
}
extern "C" fn typed(out: *mut u32, max: u32) -> u32 {
    if out.is_null() {
        return 0;
    }
    let mut s = lock(&KEYS);
    let n = s.chars.len().min(max as usize);
    unsafe {
        std::ptr::copy_nonoverlapping(s.chars.as_ptr(), out, n);
    }
    s.chars.drain(..n);
    n as u32
}
// Registration is owned directly by NativeMod. No Larp closures are installed.
extern "C" fn unused_tick(_: TickFn, _: *mut c_void) {}
extern "C" fn unused_command(_: *const c_char, _: CommandFn, _: *mut c_void) {}
extern "C" fn unavailable(_: ScriptStartFn, _: *mut c_void) {}
extern "C" fn bare_content(_: bool) {}
pub const API: Api = Api {
    size: size_of::<Api>() as u32,
    version: VERSION,
    log,
    on_tick: unused_tick,
    invoke,
    key_pressed,
    key_down,
    native_exists,
    tick_count,
    on_command: unused_command,
    reply,
    show_panel: draw::show,
    hide_panel: draw::hide,
    notify,
    capture_input,
    pad: get_pad,
    pad_pressed,
    data_dir,
    on_unload: unused_tick,
    seconds,
    on_script_start: unavailable,
    bare_content,
    want_text,
    typed,
};
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edge_and_pad_expire_after_a_frame() {
        let mut i = InputState {
            focused: true,
            typing: true,
            ..Default::default()
        };
        i.edge(65, true, 0, MOD_SHIFT);
        i.edge(65, true, 1, 0);
        let p = RawPad {
            buttons: PAD_A,
            ..Default::default()
        };
        i.advance(p);
        assert_eq!(i.current[1], 2);
        assert_eq!(i.chars, [65]);
        assert_eq!(i.pressed, PAD_A);
        i.advance(p);
        assert_eq!(i.current, [0; 4]);
        assert_eq!(i.pressed, 0);
        assert_eq!(PAD_DPAD_LEFT, larp_mod_api::pad::LEFT);
    }
    #[test]
    fn blur_discards_input_without_forgetting_the_menu() {
        let mut state = InputState {
            requested: true,
            typing: true,
            focused: true,
            ..Default::default()
        };
        state.edge(65, true, 0, 0);
        let pad = RawPad {
            buttons: PAD_A,
            ..Default::default()
        };
        state.advance(pad);
        state.blur();
        assert!(state.requested && state.typing && state.chars.is_empty());
        assert_eq!(state.current, [0; 4]);
        assert_eq!(state.pressed, 0);
        state.advance(pad);
        assert_eq!(state.pressed, 0);
        state.advance(RawPad::default());
        state.advance(pad);
        assert_eq!(state.pressed, PAD_A);
    }
    #[test]
    fn no_native_off_tick() {
        assert!(!invoke(1, std::ptr::null(), 0, [0; 4].as_mut_ptr()));
    }
}
