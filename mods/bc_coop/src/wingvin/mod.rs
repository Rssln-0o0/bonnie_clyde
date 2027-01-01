#![cfg_attr(unified, allow(dead_code))]
//! Native WingVIn runtime. SDK owns the callback lifetime. No ASI or ViceHook imports.
mod api;
mod draw;
mod gate;
mod registry;
#[cfg(test)]
mod tests;
use crate::{Menu, Typing, coop, debug, runtime};
pub(crate) use draw::{label, partner_tag, ride_hint, set_interface};
pub(crate) use gate::{can_delete, can_spawn, seat_free};
pub(crate) use gate::{diagnostics, preflight, supported};
use larp_mod_api::{Guid, Mod, Vector3};
use pengvin_mod::{Host, HostApi, LogLevel, ModCallbacks, NativeMod, overlay::Overlay};
use std::{
    ffi::{CString, c_void},
    path::PathBuf,
    sync::{Mutex, MutexGuard},
    time::Instant,
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
static DIRECTORY: Mutex<Option<CString>> = Mutex::new(None);
static COMMANDS: Mutex<Vec<String>> = Mutex::new(Vec::new());
struct Game {
    m: Mod,
    menu: Menu,
    typing: Option<Typing>,
}
#[cfg(unified)]
static SELECTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(unified)]
pub(super) fn selected() -> bool {
    SELECTED.load(std::sync::atomic::Ordering::Acquire)
}
struct Adapter {
    host: Host,
    start: Instant,
    game: Mutex<Option<Game>>,
    _lease: runtime::Lease,
}
impl NativeMod for Adapter {
    const HAS_OVERLAY: bool = true;
    const HAS_KEY_LISTENER: bool = true;
    fn init(host: Host) -> Result<Self, String> {
        let lease =
            runtime::Lease::claim().ok_or("B&C already active or instance lock unavailable")?;
        let dir = host.data_dir();
        if !PathBuf::from(dir).is_absolute() || !PathBuf::from(dir).is_dir() {
            return Err("B&C needs its own host data directory".into());
        }
        let path = CString::new(dir).map_err(|_| "Invalid mod directory")?;
        #[cfg(unified)]
        SELECTED.store(true, std::sync::atomic::Ordering::Release);
        *lock(&DIRECTORY) = Some(path);
        Ok(Self {
            host,
            start: Instant::now(),
            game: Mutex::new(None),
            _lease: lease,
        })
    }
    fn register(&self, host: Host) -> Result<(), String> {
        // Console commands are dispatched outside the script tick. Queue only.
        let ok = host.register_command(
            "coop",
            "Queue a B&C command for the next ready script tick",
            r#"[{"name":"command","type":"string"}]"#,
            |args| {
                let command = args.join(" ");
                if command.len() > 512 || command.trim().is_empty() {
                    return Err("Expected a co-op command".into());
                }
                let mut q = lock(&COMMANDS);
                if q.len() >= 8 {
                    return Err("B&C command queue full".into());
                }
                q.push(command);
                Ok("Queued. See in-game notifications for the result.".into())
            },
        );
        gate::command_support(ok);
        host.log(
            LogLevel::Info,
            "Bonnie & Clyde registered. Waiting for a ready script tick.",
        );
        Ok(())
    }
    fn tick(&self, frame: u32, _dt: f64, ready: bool) {
        let mut state = match self.game.try_lock() {
            Ok(state) => state,
            Err(std::sync::TryLockError::WouldBlock) => return,
            Err(std::sync::TryLockError::Poisoned(_)) => {
                // The SDK catches unwinding panics. Never retain title input after one.
                api::release(self.host);
                draw::clear();
                return;
            }
        };
        let _scope = api::Scope::enter(self.host, frame, self.start);
        if !ready || !self.host.natives().on_script_thread() {
            lock(&COMMANDS).clear();
            if let Some(game) = state.as_mut() {
                game.release();
            }
            gate::reset_ready();
            draw::clear();
            return;
        }
        let g = state.get_or_insert_with(|| {
            let m = Mod::new(&api::API, "bc_coop").expect("built-in bridge layout");
            let menu = crate::initialize(&m);
            gate::scan(&m);
            Game {
                m,
                menu,
                typing: None,
            }
        });
        let focused = self.host.input().window_focused();
        api::begin_frame(self.host, focused);
        draw::begin_frame();
        for command in std::mem::take(&mut *lock(&COMMANDS)) {
            let result = crate::parse_command(&command).and_then(|a| crate::run(&g.m, a));
            match result {
                Ok(s) | Err(s) => g.m.notify(&s, 4000),
            }
        }
        crate::tick(&g.m, &mut g.menu, &mut g.typing);
        if !api::sync_focus(self.host, focused) {
            g.release();
            draw::clear();
        }
        draw::publish();
    }
    fn overlay(&self, s: &Overlay) {
        draw::render(s);
    }
    fn on_key(&self, key: u8, down: bool, repeats: u16, mods: u8) -> bool {
        api::edge(key, down, repeats, mods)
    }
    fn shutdown(&self) {
        self.host.log(
            LogLevel::Info,
            "WingVIn shutdown, releasing input and transport",
        );
        // Shutdown may run outside the script thread. Never call game natives here.
        let _game = lock(&self.game).take();
        api::release(self.host);
        if let Some(mut c) = coop().take()
            && let Some(mut s) = c.session.take()
        {
            s.close();
        }
        debug::close("WingVIn shutdown");
    }
}
impl Game {
    fn release(&mut self) {
        self.typing = None;
        self.m.want_text(false);
        self.menu.set_open(&self.m, false);
        api::release_current();
        api::clear();
    }
}
impl Drop for Adapter {
    fn drop(&mut self) {
        lock(&COMMANDS).clear();
        draw::clear();
        api::clear();
        gate::clear();
        *lock(&DIRECTORY) = None;
        #[cfg(unified)]
        SELECTED.store(false, std::sync::atomic::Ordering::Release);
    }
}
/// # Safety
/// WingVIn supplies valid ABI v1 tables, pinned through shutdown. The SDK
/// checks callback size, catches panics and destroys the instance on rollback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pengvin_mod_entry(h: *const HostApi, c: *mut ModCallbacks) -> bool {
    #[cfg(unified)]
    if crate::standalone::active() || crate::vicehook::active() {
        return false;
    }
    if h.is_null() || c.is_null() || !h.is_aligned() || !c.is_aligned() {
        return false;
    }
    unsafe {
        if (*h).abi_version != pengvin_mod::ABI_VERSION
            || ((*h).size as usize) < size_of::<HostApi>()
            || ((*c).size as usize) < size_of::<ModCallbacks>()
        {
            return false;
        }
        macro_rules! need {($($field:expr),+)=>{$(if std::ptr::addr_of!($field).cast::<usize>().read()==0{return false;})+}}
        need!(
            (*h).log,
            (*h).toast,
            (*h).natives.invoke,
            (*h).natives.exists,
            (*h).natives.resolve,
            (*h).natives.on_script_thread,
            (*h).input.focus,
            (*h).input.block_title,
            (*h).input.is_key_down,
            (*h).input.pad_state,
            (*h).input.window_focused
        );
        pengvin_mod::run_entry::<Adapter>(h, c)
    }
}
const _: pengvin_mod::EntryFn = pengvin_mod_entry;

pub fn data_folder() -> PathBuf {
    lock(&DIRECTORY)
        .as_ref()
        .map(|s| PathBuf::from(s.to_string_lossy().as_ref()))
        .unwrap_or_default()
}
pub fn describe() -> Option<String> {
    Some("WingVIn / PengVIn ABI 1".into())
}
pub fn compatibility() -> coop_net::Compatibility {
    coop_net::Compatibility {
        wingvin_abi: Some(pengvin_mod::ABI_VERSION),
        ..Default::default()
    }
}
pub fn game_foreground() -> Option<*mut c_void> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> *mut c_void;
        fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
    }
    let mut pid = 0;
    unsafe {
        let w = GetForegroundWindow();
        (!w.is_null() && GetWindowThreadProcessId(w, &mut pid) != 0 && pid == std::process::id())
            .then_some(w)
    }
}

// Explicit unsupported ViceHook extensions. The shared world uses ordinary
// script natives for queued spawns. Never fabricate a successful handle.
pub fn active() -> bool {
    false
}
pub fn supports_themes() -> bool {
    true
}
pub fn parts_available() -> bool {
    false
}
pub fn style_available() -> bool {
    false
}
pub fn free_holds(_: usize) -> Option<usize> {
    None
}
pub fn door_can_be_asked(_: Guid) -> Option<bool> {
    None
}
pub fn spawn_ped(_: u64, _: Vector3, _: f32) -> Option<Guid> {
    None
}
pub fn plate(_: Guid) -> Option<String> {
    None
}
pub fn set_plate(_: Guid, _: &str) -> bool {
    false
}
pub fn parts(_: Guid) -> Option<Vec<u32>> {
    None
}
pub fn install(_: Guid, _: u32) -> bool {
    false
}
pub fn uninstall(_: Guid, _: u32) -> bool {
    false
}
pub fn worn(_: Guid) -> Option<Vec<[u8; 12]>> {
    None
}
pub fn dressing() -> bool {
    false
}
pub fn queue(_: Guid, _: [u8; 12], _: bool) -> bool {
    false
}
pub fn cancel() {}
