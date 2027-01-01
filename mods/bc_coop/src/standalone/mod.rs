//! Running the mod in the game without any other mod (VODKA and other
//! runners that load a mod's DLL and nothing more).
//!
//! The mod itself is written against larp's mod table ([`Api`]). Where the
//! runner hands one over (`larp_mod_main`), that is used and nothing here
//! runs. VODKA hands over none, so here the table is made: the game's
//! natives, found in its memory ([`image`]) and called on its script thread
//! once a frame ([`run`]), keys and controllers ([`input`]), and panels,
//! names and notices in windows above the game's ([`overlay`]).
//!
//! Until 0.4.2 this came from ViceHook (MIT,
//! https://github.com/ACDevkit/vicehook), which worked much of it out; see
//! ATTRIBUTION.md. No file of it is needed, and it may run beside us.

mod checks;
mod detour;
pub(super) mod gamepad;
mod guard;
mod image;
mod input;
mod overlay;
mod panels;
mod run;
mod thread;
mod win;

use std::ffi::{CStr, CString, c_char, c_void};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use larp_mod_api::{Api, CommandFn, RawPad, RawRow, ScriptStartFn, TickFn, VERSION};

pub use checks::{door_can_be_asked, free_holds};
pub use input::set_game_pad;
pub use run::may_start;

use overlay::{Card, Look};
use panels::{OwnedPanel, OwnedRow, OwnedSpan, panel_ops, panel_size};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static MODULE: AtomicUsize = AtomicUsize::new(0);
static LOADED_AT: OnceLock<Instant> = OnceLock::new();
static TICKS_RUN: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).unwrap_or_default()
}

/// Whether the mod runs on this host, not on a runner's own mod table.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

fn go_active() {
    bring_settings();
    ACTIVE.store(true, Ordering::Release);
}

/// Where the game's image is loaded (its RVAs are offsets from here).
pub fn build_number() -> Option<u32> {
    run::image().map(|i| i.build)
}

pub fn game_base() -> Option<usize> {
    run::image().map(|i| i.base)
}

/// "game build 1794606036, 6820 natives", for the log.
pub fn describe() -> Option<String> {
    let i = run::image().filter(|_| active())?;
    Some(format!(
        "game build {}, {} natives",
        i.build,
        run::natives_found()
    ))
}

// ---- Loading ----------------------------------------------------------------

// No standalone startup or pinning in a package scanner or SDK host.
fn allowed_process(name: &str) -> bool {
    ["vodka.exe", "vodka-znver5.exe"]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
}
fn is_vodka() -> bool {
    win::module_path(std::ptr::null_mut())
        .and_then(|p| p.file_name()?.to_str().map(allowed_process))
        .unwrap_or(false)
}
#[test]
fn explicit_runtime_only() {
    assert!(allowed_process("Vodka.EXE") && allowed_process("vodka-znver5.exe"));
    for app in [
        "WingVIn.exe",
        "larp.exe",
        "vodka-launcher.exe",
        "python.exe",
        "other.exe",
    ] {
        assert!(!allowed_process(app));
    }
}

pub(super) extern "system" fn attach(
    module: win::Module,
    reason: u32,
    _reserved: *mut c_void,
) -> i32 {
    const PROCESS_ATTACH: u32 = 1;
    if reason == PROCESS_ATTACH && is_vodka() {
        let _ = LOADED_AT.set(Instant::now());
        MODULE.store(module as usize, Ordering::Relaxed);
        if !pin(module) {
            return 1;
        }
        run::start();
    }
    1
}

/// Keeps this DLL loaded for good: the game's code jumps into it.
fn pin(module: win::Module) -> bool {
    const PIN: u32 = 1;
    const FROM_ADDRESS: u32 = 4;
    let mut out = std::ptr::null_mut();
    // SAFETY: an address in this module, and a handle to fill.
    unsafe {
        win::GetModuleHandleExW(PIN | FROM_ADDRESS, module as *const u16, &mut out) != 0
            && out == module
    }
}

fn our_module() -> win::Module {
    MODULE.load(Ordering::Relaxed) as win::Module
}

// ---- Files ------------------------------------------------------------------

/// `bc_coop` beside our DLL (`VODKA\mods\bc_coop`).
pub fn data_folder() -> PathBuf {
    let dir = home().unwrap_or_else(std::env::temp_dir).join("bc_coop");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// The folder our DLL is in. ViceHook runs its plugins from copies in the
/// temporary folder, which it empties: for one of those, ViceHook's own.
fn home() -> Option<PathBuf> {
    let ours = our_module();
    if ours.is_null() {
        return None;
    }
    let ours = win::module_path(ours)?;
    let vicehook = win::module("ViceHook.dll");
    let from = if ours.starts_with(std::env::temp_dir()) && !vicehook.is_null() {
        win::module_path(vicehook)?
    } else {
        ours
    };
    from.parent().map(PathBuf::from)
}

/// Takes over the settings of an older version, which kept them one folder
/// up (as a plugin beside VISE's), when there are none here yet.
fn bring_settings() {
    const NAME: &str = "settings.txt";
    let Some(home) = home() else { return };
    let to = data_folder().join(NAME);
    let Some(from) = home.parent().map(|p| p.join("bc_coop").join(NAME)) else {
        return;
    };
    if !to.exists() && from.is_file() {
        // Never overwrite a user's file or leave a partial preference migration.
        let copy = || -> std::io::Result<()> {
            let bytes = std::fs::read(&from)?;
            let mut dest = std::fs::File::create_new(&to)?;
            if let Err(err) = dest.write_all(&bytes) {
                drop(dest);
                let _ = std::fs::remove_file(&to);
                return Err(err);
            }
            Ok(())
        };
        match copy() {
            Ok(_) => say(&format!(
                "your settings were taken over from {}",
                from.display()
            )),
            Err(e) => say(&format!(
                "your settings in {} couldn't be copied: {e}",
                from.display()
            )),
        }
    }
}

static LOG: Mutex<Option<std::fs::File>> = Mutex::new(None);

fn open_log() {
    *lock(&LOG) = std::fs::File::create(data_folder().join("host.log")).ok();
}

/// A line in `host.log`, if it is open.
fn say(text: &str) {
    if let Some(f) = lock(&LOG).as_mut() {
        let _ = writeln!(f, "[{:9.3}] {text}", seconds());
    }
}

// ---- The tick ---------------------------------------------------------------

/// One frame of the mod: starts it the first time, then runs its ticks.
fn round() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    input::begin_tick();
    if !STARTED.swap(true, Ordering::Relaxed)
        && std::panic::catch_unwind(|| crate::larp_mod_main(&API)).is_err()
    {
        say("the mod failed to start (see its log)");
    }
    let ticks: Vec<(TickFn, usize)> = lock(&TICKS).clone();
    for (f, user) in ticks {
        f(user as *mut c_void);
    }
    overlay::show(cards());
    TICKS_RUN.fetch_add(1, Ordering::Relaxed);
}

// ---- The table --------------------------------------------------------------

static TICKS: Mutex<Vec<(TickFn, usize)>> = Mutex::new(Vec::new());

fn text_of(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: by the ABI, a NUL-ended string.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

extern "C" fn log(module: *const c_char, text: *const c_char) {
    say(&format!("[{}] {}", text_of(module), text_of(text)));
}

extern "C" fn on_tick(tick: TickFn, user: *mut c_void) {
    lock(&TICKS).push((tick, user as usize));
}

extern "C" fn native_exists(hash: u64) -> bool {
    run::exists(hash)
}

extern "C" fn invoke(hash: u64, args: *const u64, count: u32, result: *mut u64) -> bool {
    let _timing = crate::pacing::probe(false);
    if count as usize > run::MAX_ARGS || (args.is_null() && count > 0) {
        return false;
    }
    // SAFETY: `count` slots, by the ABI.
    let args = if count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(args, count as usize) }
    };
    let Some(got) = run::invoke(hash, args) else {
        return false;
    };
    if !result.is_null() {
        // SAFETY: four result slots, by the ABI.
        unsafe { std::ptr::copy_nonoverlapping(got.as_ptr(), result, got.len()) };
    }
    true
}

extern "C" fn key_pressed(vk: u32) -> bool {
    input::key_pressed(vk)
}

extern "C" fn key_down(vk: u32) -> bool {
    input::key_down(vk)
}

extern "C" fn tick_count() -> u64 {
    TICKS_RUN.load(Ordering::Relaxed)
}

extern "C" fn on_command(name: *const c_char, _: CommandFn, _: *mut c_void) {
    say(&format!(
        "`mod {}` is not available here (there is no console): use the co-op menu (F1 unless settings.txt says otherwise)",
        text_of(name)
    ));
}

extern "C" fn reply(text: *const c_char) {
    say(&text_of(text));
}

extern "C" fn notify(text: *const c_char, ms: u32) {
    const DEFAULT_MS: u32 = 5000;
    overlay::notice(&text_of(text), if ms == 0 { DEFAULT_MS } else { ms });
}

extern "C" fn capture_input(on: bool) {
    input::capture(on);
}

extern "C" fn get_pad(out: *mut RawPad) -> bool {
    let p = input::pad_now();
    if !out.is_null() {
        // SAFETY: the caller's RawPad.
        unsafe { *out = p };
    }
    p.connected != 0
}

extern "C" fn pad_pressed(buttons: u32) -> bool {
    input::pad_pressed(buttons)
}

extern "C" fn data_dir() -> *const c_char {
    static DATA_DIR: OnceLock<CString> = OnceLock::new();
    DATA_DIR
        .get_or_init(|| cstring(&data_folder().to_string_lossy()))
        .as_ptr()
}

/// Never called: this DLL stays until the game ends, and then Windows
/// takes everything down at once.
extern "C" fn on_unload(_: TickFn, _: *mut c_void) {}

extern "C" fn seconds() -> f64 {
    LOADED_AT.get().map_or(0.0, |t| t.elapsed().as_secs_f64())
}

extern "C" fn on_script_start(_: ScriptStartFn, _: *mut c_void) {}

extern "C" fn bare_content(_: bool) {}

extern "C" fn want_text(on: bool) {
    input::want_text(on);
}

extern "C" fn typed(out: *mut u32, max: u32) -> u32 {
    let text = input::typed(max as usize);
    // SAFETY: room for `max`, by the ABI, and no more than that taken.
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), out, text.len()) };
    text.len() as u32
}

// ---- Panels -----------------------------------------------------------------

/// The menu, and the panel in the corner.
static PANELS: Mutex<[Option<OwnedPanel>; 2]> = Mutex::new([None, None]);

extern "C" fn show_panel(surface: u32, columns: u16, rows: *const RawRow, row_count: u32) -> bool {
    if surface > 1
        || row_count > 128
        || (rows.is_null() && row_count > 0)
        || !(1..=120).contains(&columns)
    {
        return false;
    }
    // SAFETY: `row_count` rows, each with `span_count` spans, by the ABI.
    let rows = if row_count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(rows, row_count as usize) }
    };
    if rows
        .iter()
        .any(|r| r.span_count > 64 || (r.span_count > 0 && r.spans.is_null()))
    {
        return false;
    }
    let owned = rows
        .iter()
        .map(|r| {
            // SAFETY: as above.
            let spans = if r.span_count == 0 || r.spans.is_null() {
                &[][..]
            } else {
                unsafe { std::slice::from_raw_parts(r.spans, r.span_count as usize) }
            };
            let own = |s: &larp_mod_api::RawSpan| {
                let text = text_of(s.text);
                OwnedSpan {
                    chars: text.chars().count(),
                    text,
                    column: s.column,
                    tone: s.tone,
                    rgb: s.rgb,
                }
            };
            OwnedRow {
                spans: spans.iter().map(own).collect(),
                band: r.band,
                rgb: r.rgb,
                value: r.value,
            }
        })
        .collect();
    lock(&PANELS)[surface as usize] = Some(OwnedPanel {
        columns,
        rows: owned,
    });
    true
}

extern "C" fn hide_panel(surface: u32) {
    if let Some(p) = lock(&PANELS).get_mut(surface as usize) {
        *p = None;
    }
}

/// Text placed on the screen for this frame only (a name over a head).
struct Label {
    text: String,
    at: [f32; 2],
    scale: f32,
    rgba: u32,
}

static LABELS: Mutex<Vec<Label>> = Mutex::new(Vec::new());

/// Draws `text` centred at (`x`, `y`) on screen (0 to 1) this frame, `scale`
/// times the panel text size, in `rgba`. False on a runner's own table (it
/// has no way to draw text at a point).
pub fn label(text: &str, x: f32, y: f32, scale: f32, rgba: u32) -> bool {
    /// More names than this at once can't be read anyway.
    const AT_MOST: usize = 32;
    if !active() {
        return false;
    }
    let mut labels = lock(&LABELS);
    let room = labels.len() < AT_MOST;
    if room {
        labels.push(Label {
            text: text.to_string(),
            at: [x, y],
            scale,
            rgba,
        });
    }
    room
}

use crate::settings::Interface;
static UI: Mutex<Interface> = Mutex::new(Interface::DEFAULT);
static HEALTH: Mutex<Option<Card>> = Mutex::new(None);
static RIDE_HINT: Mutex<Option<Card>> = Mutex::new(None);

pub(crate) fn ride_hint(hint: crate::hud::Hint) {
    let z = hint.scale;
    let (w,h) = (hint.width, 0.034 * z);
    let rect = |x: f32, color| panels::Op::Poly(vec![0.,0.,x,0.,x,h,0.,h], color);
    *lock(&RIDE_HINT) = Some(Card {
        key: 4,
        at: [0.5 - w * 0.5, 0.82 - 0.006 * z],
        look: Look::Drawing {
            size: [w,h],
            ops: vec![rect(w, hint.bg), rect(0.002 * z, hint.accent),
                panels::Op::Text(hint.text, w * 0.5, 0.006 * z, panels::TEXT_H * z, hint.accent, 1)],
        },
    });
}
pub fn set_interface(settings: Interface) {
    *lock(&UI) = settings;
}
pub fn partner_tag(
    text: &str,
    metrics: &str,
    [x, y]: [f32; 2],
    scale: f32,
    health: Option<f32>,
    urgent: bool,
) {
    if ![x, y, scale].iter().all(|v| v.is_finite()) {
        return;
    }
    let z = scale * lock(&UI).tag_percent.clamp(75, 125) as f32 / 100.;
    if !label(
        &format!("{text}   {metrics}"),
        x,
        y,
        z,
        if urgent { 0xff7e78ff } else { 0xffffffff },
    ) {
        return;
    }
    if let Some(hp) = health.filter(|v| v.is_finite()) {
        let (w, h) = (0.068 * z, 0.005 * z);
        let bar = |f: f32, c| panels::Op::Poly(vec![0., 0., w * f, 0., w * f, h, 0., h], c);
        *lock(&HEALTH) = Some(Card {
            key: 3,
            at: [x - w / 2., y + 0.023 * z],
            look: Look::Drawing {
                size: [w, h],
                ops: vec![bar(1., 0x111111ee), bar(hp.clamp(0., 1.), 0x5fe6b1ff)],
            },
        });
    }
}
fn styled(p: &OwnedPanel, prefs: Interface) -> Look {
    let (w, h) = panel_size(p);
    let z = (prefs.menu_percent.clamp(75, 125) as f32 / 100.)
        .min(0.84 / h)
        .min(0.94 / w);
    let mut ops = panel_ops(p);
    let palette = match (prefs.basic_overlay, prefs.theme) {
        (true, _) => [0x101012ff, 0x292930ff, 0x40424eff],
        (_, 1) => [0x082433fa, 0x0a4454ff, 0x0d5e68ff],
        (_, 2) => [0x000000ff, 0x1b1b1bff, 0x353842ff],
        _ => [0x161321f7, 0x771d52ff, 0xa52057ff],
    };
    for op in &mut ops {
        match op {
            panels::Op::Poly(points, c) => {
                for v in points {
                    *v *= z;
                }
                *c = match *c {
                    0x0E12_17D8 => palette[0],
                    0x2B5C_9AF0 => palette[1],
                    0x3E78_B8C0 => palette[2],
                    other => other,
                };
            }
            panels::Op::Text(_, x, y, size, ..) => {
                *x *= z;
                *y *= z;
                *size *= z;
            }
        }
    }
    Look::Drawing {
        size: [w * z, h * z],
        ops,
    }
}
/// What to show over the game after this tick.
fn cards() -> Vec<Card> {
    const MENU: u32 = 1;
    const CORNER: u32 = 2;
    const FIRST_LABEL: u32 = 100;
    /// The menu's top left; the corner panel's right edge and top.
    const MENU_AT: [f32; 2] = [0.015, 0.12];
    const CORNER_AT: [f32; 2] = [0.985, 0.03];
    let mut out: Vec<Card> = lock(&LABELS)
        .drain(..)
        .enumerate()
        .map(|(i, l)| Card {
            key: FIRST_LABEL + i as u32,
            at: l.at,
            look: Look::Text {
                text: l.text,
                size: panels::TEXT_H * l.scale,
                colour: l.rgba,
                boxed: false,
            },
        })
        .collect();
    let panels = lock(&PANELS);
    if let Some(hint) = lock(&RIDE_HINT).take() { out.push(hint); }
    if let Some(bar) = lock(&HEALTH).take() {
        out.push(bar);
    }
    let prefs = *lock(&UI);
    let plain = |p: &OwnedPanel| styled(p, prefs);
    if let Some(p) = &panels[0] {
        out.push(Card {
            key: MENU,
            at: MENU_AT,
            look: plain(p),
        });
    }
    if let Some(p) = &panels[1] {
        let look = plain(p);
        if let Look::Drawing { size, .. } = &look {
            out.push(Card {
                key: CORNER,
                at: [CORNER_AT[0] - size[0], CORNER_AT[1]],
                look,
            });
        }
    }
    out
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
    fn without_the_game_nothing_is_called_or_drawn() {
        assert!(!active());
        assert!(!invoke(1, std::ptr::null(), 0, std::ptr::null_mut()));
        assert!(!label("name", 0.5, 0.5, 1.0, 0xFFFF_FFFF));
        assert!(describe().is_none());
        assert!(game_base().is_none());
    }

    #[test]
    fn panel_scale_and_theme_are_bounded() {
        let p = OwnedPanel {
            columns: 46,
            rows: (0..70)
                .map(|_| OwnedRow {
                    spans: vec![],
                    rgb: [0; 3],
                    band: 2,
                    value: 0,
                })
                .collect(),
        };
        let sunset = styled(&p, Interface::DEFAULT);
        let lagoon = styled(
            &p,
            Interface {
                theme: 1,
                menu_percent: 125,
                ..Interface::DEFAULT
            },
        );
        assert_ne!(sunset, lagoon);
        let Look::Drawing { size, .. } = lagoon else {
            panic!()
        };
        assert!(size[1] <= 0.841 && size[0] <= 0.95);
    }
    #[test]
    fn panels_become_cards_where_they_belong() {
        let panel = |columns: u16| OwnedPanel {
            columns,
            rows: vec![],
        };
        *lock(&PANELS) = [Some(panel(46)), Some(panel(20))];
        let both = cards();
        assert_eq!(both.iter().map(|c| c.key).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(both[0].at, [0.015, 0.12]);
        assert!((both[1].at[0] + 20.0 * 0.0064 - 0.985).abs() < 1e-5);
        *lock(&PANELS) = [None, None];
        assert!(cards().is_empty());
    }
}
