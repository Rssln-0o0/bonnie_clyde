//! What the mod draws over the game: small windows of our own above the
//! game's, that take no clicks and never the focus. Drawn in software by a
//! thread of its own (nothing of the game's renderer is touched), each only
//! when what it shows changes.
//!
//! Seen in windowed and borderless mode; an exclusive full screen hides it.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::panels::{Op, draw_ops, premultiplied_bgra, round_rect};
use super::win::{self, Handle, Module};
use super::{lock, say};
use crate::raster::{self, Canvas};

/// What one window shows. Lengths are fractions of the game's window.
#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    Drawing {
        size: [f32; 2],
        ops: Vec<Op>,
    },
    /// A line of text, on a dark box or with a shadow.
    Text {
        text: String,
        size: f32,
        colour: u32,
        boxed: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    /// The same thing keeps its key from frame to frame.
    pub key: u32,
    /// A drawing's top left, a text's top middle.
    pub at: [f32; 2],
    pub look: Look,
}

/// The cards of the last tick, and when it was (ms).
static CARDS: Mutex<(u64, Vec<Card>)> = Mutex::new((0, Vec::new()));
/// Notices, and until when (ms) each is up.
static NOTICES: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());

/// Shows `cards`, and nothing that was there before.
pub fn show(cards: Vec<Card>) {
    *lock(&CARDS) = (win::now_ms(), cards);
}

/// Shows a line at the top of the screen for `ms`.
pub fn notice(text: &str, ms: u32) {
    const KEPT: usize = 4;
    let mut n = lock(&NOTICES);
    if n.len() >= KEPT {
        n.remove(0);
    }
    n.push((text.to_string(), win::now_ms() + u64::from(ms)));
}

/// Everything to show at `now`.
fn wanted(now: u64) -> Vec<Card> {
    /// Cards of a tick this long ago are old: the ticks stopped (a loading
    /// screen).
    const FRESH_MS: u64 = 1000;
    const NOTICE_KEY: u32 = 1_000;
    let mut all = {
        let (at, cards) = &*lock(&CARDS);
        if now.saturating_sub(*at) < FRESH_MS {
            cards.clone()
        } else {
            Vec::new()
        }
    };
    let mut notices = lock(&NOTICES);
    notices.retain(|(_, until)| *until > now);
    all.extend(notices.iter().enumerate().map(|(i, (text, _))| Card {
        key: NOTICE_KEY + i as u32,
        at: [0.5, 0.035 + 0.04 * i as f32],
        look: Look::Text {
            text: text.clone(),
            size: 0.020,
            colour: 0xFFFF_FFFF,
            boxed: true,
        },
    }));
    all
}

/// `look` drawn for a game window `w` by `h` pixels.
fn draw(look: &Look, w: f32, h: f32) -> Canvas {
    let whole = |v: f32| (v.ceil() as usize).max(1);
    match look {
        Look::Drawing { size, ops } => {
            let mut c = Canvas::clear(whole(size[0] * w), whole(size[1] * h));
            draw_ops(&mut c, ops, w, h);
            c
        }
        Look::Text {
            text,
            size,
            colour,
            boxed,
        } => {
            let size = size * h;
            let Some(font) = raster::regular() else {
                return Canvas::clear(1, 1);
            };
            let wide = font.width(text) * size / f32::from(font.em);
            let pad = size * if *boxed { 0.6 } else { 0.25 };
            let (cw, ch) = (whole(wide + 2.0 * pad), whole(size + 2.0 * pad));
            let mut c = Canvas::clear(cw, ch);
            if *boxed {
                c.fill_poly(
                    &round_rect(0.0, 0.0, cw as f32, ch as f32, size * 0.4, 1.0),
                    0x0E12_17E0,
                );
            } else {
                let off = (size * 0.07).max(1.0);
                c.text(font, text, pad + off, pad + off, size, 0x0000_00C0, 0);
            }
            c.text(font, text, pad, pad, size, *colour, 0);
            c
        }
    }
}

// ---- Windows ----------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// `WNDCLASSW`.
#[repr(C)]
struct Class {
    style: u32,
    procedure: unsafe extern "system" fn(Handle, u32, usize, isize) -> isize,
    class_extra: i32,
    window_extra: i32,
    instance: Module,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu: *const u16,
    name: *const u16,
}

/// `BITMAPINFO` without colours.
#[repr(C)]
struct BitmapInfo {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bits: u16,
    compression: u32,
    rest: [u32; 6],
}

/// `MSG`.
#[repr(C)]
struct Message {
    window: Handle,
    message: u32,
    w: usize,
    l: isize,
    time: u32,
    at: Point,
    private: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(class: *const Class) -> u16;
    fn DefWindowProcW(window: Handle, message: u32, w: usize, l: isize) -> isize;
    #[allow(clippy::too_many_arguments)]
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Handle,
        menu: Handle,
        instance: Module,
        parameter: *mut c_void,
    ) -> Handle;
    fn SetWindowPos(
        window: Handle,
        after: Handle,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        flags: u32,
    ) -> i32;
    fn ShowWindow(window: Handle, how: i32) -> i32;
    fn PeekMessageW(out: *mut Message, window: Handle, first: u32, last: u32, remove: u32) -> i32;
    fn DispatchMessageW(message: *const Message) -> isize;
    fn GetClientRect(window: Handle, out: *mut [i32; 4]) -> i32;
    fn ClientToScreen(window: Handle, at: *mut Point) -> i32;
    fn SetThreadDpiAwarenessContext(context: isize) -> isize;
    #[allow(clippy::too_many_arguments)]
    fn UpdateLayeredWindow(
        window: Handle,
        screen: Handle,
        at: *const Point,
        size: *const Point,
        from: Handle,
        from_at: *const Point,
        key: u32,
        blend: *const [u8; 4],
        flags: u32,
    ) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(dc: Handle) -> Handle;
    fn DeleteDC(dc: Handle) -> i32;
    fn CreateDIBSection(
        dc: Handle,
        info: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut u32,
        section: Handle,
        offset: u32,
    ) -> Handle;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
    fn DeleteObject(object: Handle) -> i32;
}

/// The game's window, while it is in front: its place and size on screen.
fn game_window() -> Option<(Point, [f32; 2])> {
    if !win::in_front() {
        return None;
    }
    let (mut at, mut r) = (Point::default(), Rect::default());
    // SAFETY: a window handle, and structs to fill.
    let ok = unsafe {
        let w = win::GetForegroundWindow();
        GetClientRect(w, std::ptr::addr_of_mut!(r).cast()) != 0 && ClientToScreen(w, &mut at) != 0
    };
    (ok && r.right > 0 && r.bottom > 0).then_some((at, [r.right as f32, r.bottom as f32]))
}

/// One window of ours.
struct Shown {
    key: u32,
    window: Handle,
    /// What is in it, for a game window of which size, and its own width.
    drawn: Option<(Look, [f32; 2], i32)>,
    at: Point,
    visible: bool,
}

/// A window of ours, hidden until it has a picture: layered, no clicks, no
/// taskbar button, above others, never focused.
fn make_window(class: &[u16], owner: Handle) -> Handle {
    const EX: u32 = 0x0008_0000 | 0x20 | 0x80 | 0x08 | 0x0800_0000;
    const POPUP: u32 = 0x8000_0000;
    let none = std::ptr::null_mut();
    // SAFETY: a class registered on this thread, and a window of ours or null.
    unsafe {
        CreateWindowExW(
            EX,
            class.as_ptr(),
            class.as_ptr(),
            POPUP,
            0,
            0,
            1,
            1,
            owner,
            none,
            super::our_module(),
            none,
        )
    }
}

impl Shown {
    /// `owner` is a window of ours that is never shown: the first window
    /// without an owner counts as a program's main one (for Windows' task
    /// list, recorders, our own test script), and that must stay the game's.
    fn new(key: u32, class: &[u16], owner: Handle) -> Option<Shown> {
        let window = make_window(class, owner);
        (!window.is_null()).then_some(Shown {
            key,
            window,
            drawn: None,
            at: Point::default(),
            visible: false,
        })
    }

    fn hide(&mut self) {
        const HIDE: i32 = 0;
        if self.visible {
            // SAFETY: our own window.
            unsafe { ShowWindow(self.window, HIDE) };
            self.visible = false;
        }
    }

    fn update(&mut self, card: &Card, (game_at, game): (Point, [f32; 2])) {
        /// No activating, no resizing.
        const MOVE: u32 = 0x10 | 0x01;
        const SHOW: u32 = 0x40;
        const TOPMOST: isize = -1;
        let mut fresh = None;
        if !matches!(&self.drawn, Some((look, for_size, _)) if *look == card.look && *for_size == game)
        {
            let c = draw(&card.look, game[0], game[1]);
            self.drawn = Some((card.look.clone(), game, c.w as i32));
            fresh = Some(c);
        }
        let width = self.drawn.as_ref().map_or(0, |d| d.2);
        let left = match card.look {
            Look::Drawing { .. } => 0,
            Look::Text { .. } => width / 2,
        };
        let at = Point {
            x: game_at.x + (card.at[0] * game[0]) as i32 - left,
            y: game_at.y + (card.at[1] * game[1]) as i32,
        };
        if let Some(c) = fresh
            && !put(self.window, &c, at)
        {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Ordering::Relaxed) {
                say(&format!("a window took no picture ({}x{})", c.w, c.h));
            }
        }
        if at != self.at || !self.visible {
            // SAFETY: our own window.
            unsafe {
                SetWindowPos(
                    self.window,
                    TOPMOST as Handle,
                    at.x,
                    at.y,
                    0,
                    0,
                    MOVE | SHOW,
                )
            };
            (self.at, self.visible) = (at, true);
        }
    }
}

/// Puts a picture in one of our windows.
fn put(window: Handle, c: &Canvas, at: Point) -> bool {
    const ALPHA: u32 = 2;
    /// Over, no flags, whole, by the picture's own alpha.
    const BLEND: [u8; 4] = [0, 0, 255, 1];
    let px = premultiplied_bgra(&c.px);
    let info = BitmapInfo {
        size: 40,
        width: c.w as i32,
        height: -(c.h as i32),
        planes: 1,
        bits: 32,
        compression: 0,
        rest: [0; 6],
    };
    let (size, zero) = (
        Point {
            x: c.w as i32,
            y: c.h as i32,
        },
        Point::default(),
    );
    let none = std::ptr::null_mut();
    let mut shown = false;
    // SAFETY: a bitmap of `w` by `h` words made, filled, shown and freed.
    unsafe {
        let dc = CreateCompatibleDC(none);
        let mut bits: *mut u32 = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, 0, &mut bits, none, 0);
        if !bitmap.is_null() && !bits.is_null() {
            std::ptr::copy_nonoverlapping(px.as_ptr(), bits, px.len());
            let before = SelectObject(dc, bitmap);
            shown = UpdateLayeredWindow(window, none, &at, &size, dc, &zero, 0, &BLEND, ALPHA) != 0;
            SelectObject(dc, before);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
    }
    shown
}

/// Starts drawing, on a thread of its own.
pub fn start() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Err(e) = std::thread::Builder::new()
        .name("bc-coop-overlay".into())
        .spawn(draw_on)
    {
        say(&format!("nothing can be drawn: {e}"));
    }
}

fn draw_on() {
    const EVERY: Duration = Duration::from_millis(12);
    const IDLE: Duration = Duration::from_millis(50);
    const REMOVE: u32 = 1;
    /// Real pixels, whatever the screen's scale.
    const PER_MONITOR_V2: isize = -4;
    let name = win::wide("BonnieClydeOverlay");
    let none = std::ptr::null_mut();
    let class = Class {
        style: 0,
        procedure: DefWindowProcW,
        class_extra: 0,
        window_extra: 0,
        instance: super::our_module(),
        icon: none,
        cursor: none,
        background: none,
        menu: std::ptr::null(),
        name: name.as_ptr(),
    };
    // SAFETY: a class that lives through the call; Windows copies it.
    unsafe {
        SetThreadDpiAwarenessContext(PER_MONITOR_V2);
        RegisterClassW(&class);
    }
    let owner = make_window(&name, none);
    let mut shown: Vec<Shown> = Vec::new();
    loop {
        // SAFETY: this thread's own messages.
        unsafe {
            let mut m = std::mem::zeroed::<Message>();
            while PeekMessageW(&mut m, none, 0, 0, REMOVE) != 0 {
                DispatchMessageW(&m);
            }
        }
        let cards = wanted(win::now_ms());
        let game = if cards.is_empty() {
            None
        } else {
            game_window()
        };
        for s in &mut shown {
            if game.is_none() || !cards.iter().any(|c| c.key == s.key) {
                s.hide();
            }
        }
        if let Some(game) = game {
            for card in &cards {
                let i = shown.iter().position(|s| s.key == card.key).or_else(|| {
                    shown.push(Shown::new(card.key, &name, owner)?);
                    Some(shown.len() - 1)
                });
                if let Some(i) = i {
                    shown[i].update(card, game);
                }
            }
        }
        std::thread::sleep(if game.is_some() { EVERY } else { IDLE });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(c: &Canvas, x: usize, y: usize) -> u8 {
        c.px[(y * c.w + x) * 4 + 3]
    }

    #[test]
    fn a_name_is_drawn_on_nothing() {
        let look = Look::Text {
            text: "Player  12 m".into(),
            size: 0.019,
            colour: 0x7EC8_FFFF,
            boxed: false,
        };
        let c = draw(&look, 1920.0, 1080.0);
        assert_eq!(alpha(&c, 0, 0), 0, "see-through round it");
        assert!(
            c.px.chunks(4)
                .any(|p| p[3] == 255 && p[..3] == [0x7E, 0xC8, 0xFF])
        );
        assert!(c.w < 300 && c.h < 60, "{}x{}", c.w, c.h);
    }

    #[test]
    fn a_notice_has_a_box_with_round_corners() {
        let look = Look::Text {
            text: "co-op".into(),
            size: 0.02,
            colour: 0xFFFF_FFFF,
            boxed: true,
        };
        let c = draw(&look, 1920.0, 1080.0);
        assert!(alpha(&c, 0, 0) < 0x40);
        assert_eq!(alpha(&c, c.w / 2, 1), 0xE0);
    }

    #[test]
    fn old_cards_go_and_notices_run_out() {
        show(vec![Card {
            key: 1,
            at: [0.0; 2],
            look: Look::Drawing {
                size: [0.1; 2],
                ops: vec![],
            },
        }]);
        notice("hello", 500);
        let now = win::now_ms();
        assert_eq!(wanted(now).len(), 2);
        assert!(wanted(now + 5000).is_empty());
        show(vec![]);
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetWindow(window: Handle, which: u32) -> Handle;
    }

    /// The windows themselves: a layered window takes the picture.
    #[test]
    fn a_window_takes_a_picture() {
        let name = win::wide("Static");
        let owner = make_window(&name, std::ptr::null_mut());
        let mut s = Shown::new(1, &name, owner).expect("a window");
        const OWNER: u32 = 4;
        // SAFETY: a window of ours.
        assert_eq!(
            unsafe { GetWindow(s.window, OWNER) },
            owner,
            "not taken for the game's main window"
        );
        assert!(put(s.window, &Canvas::clear(8, 8), Point::default()));
        s.hide();
        assert!(!s.visible);
    }
}
