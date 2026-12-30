//! W0 only. No co-op state, workers, title writes or permanent host pointers.
#![deny(unsafe_op_in_unsafe_fn)]
use pengvin_mod::{
    ABI_VERSION, HostApi, LogLevel, ModCallbacks, Utf8,
    hooks::{Natives, NativesApi},
    overlay::Overlay,
};
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
type Log = unsafe extern "C" fn(usize, u8, Utf8);
static STATE: Mutex<Option<Probe>> = Mutex::new(None);
static NEXT: AtomicUsize = AtomicUsize::new(1);
const PLAYER_PED_ID: u64 = 0x6471f11ff69d8a77;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}
const PING: &[u8] = b"bc-w0";
struct Probe {
    id: usize,
    native: Natives,
    file: File,
    seq: u32,
    start: Instant,
    sockets: Option<(UdpSocket, UdpSocket, SocketAddr)>,
    udp: bool,
    seen: bool,
    ready: bool,
    player: bool,
    tries: u8,
    last: Option<Instant>,
    visible: bool,
    drawn: bool,
    keys: u32,
}
fn loopback() -> io::Result<(UdpSocket, UdpSocket, SocketAddr)> {
    let tx = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    let rx = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    tx.set_nonblocking(true)?;
    rx.set_nonblocking(true)?;
    let addr = rx.local_addr()?;
    rx.connect(tx.local_addr()?)?;
    tx.connect(addr)?;
    tx.send(PING)?;
    Ok((tx, rx, addr))
}
impl Probe {
    fn note(&mut self, what: &str) {
        self.seq += 1;
        let _ = writeln!(
            self.file,
            "{} {}ms pid={} tid={} {}",
            self.seq,
            self.start.elapsed().as_millis(),
            std::process::id(),
            unsafe { GetCurrentThreadId() },
            what
        );
    }
    fn tick(&mut self, ready: bool) {
        if !self.seen {
            self.seen = true;
            self.note("tick");
        }
        if !self.udp
            && let Some((_, rx, _)) = &self.sockets
        {
            let mut buf = [0; 16];
            match rx.recv(&mut buf) {
                Ok(n) if &buf[..n] == PING => {
                    self.udp = true;
                    self.note("udp=ok");
                }
                Err(e)
                    if e.kind() == io::ErrorKind::WouldBlock
                        && self.start.elapsed() < Duration::from_secs(30) =>
                {
                    ()
                }
                _ => {
                    self.note("udp=failed");
                    self.sockets = None;
                }
            }
        }
        if !ready
            || self.player
            || self.tries >= 5
            || self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        if !self.ready {
            self.ready = true;
            self.note("ready");
        }
        self.last = Some(Instant::now());
        self.tries += 1;
        let n = self.native;
        if !n.on_script_thread() {
            self.note("wrong-thread");
            return;
        }
        if n.resolve("PLAYER_PED_ID") != Some(PLAYER_PED_ID) || !n.exists(PLAYER_PED_ID) {
            self.note("native-unverified");
            return;
        }
        // Local native catalogue: no arguments, one 16-byte ped GUID.
        self.player = unsafe { n.call::<2>(PLAYER_PED_ID, &[]) }
            .is_some_and(|v| v != [0, 0] && v != [u64::MAX; 2]);
        self.note(if self.player {
            "player=ok"
        } else {
            "player=unavailable"
        });
    }
}
fn with_probe<R: Default>(user: usize, op: impl FnOnce(&mut Probe) -> R) -> R {
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(mut slot) = STATE.try_lock() else {
            return R::default();
        };
        slot.as_mut()
            .filter(|p| p.id == user)
            .map(op)
            .unwrap_or_default()
    }))
    .unwrap_or_default()
}
unsafe extern "C" fn tick(user: usize, _: u32, _: f64, ready: bool) {
    with_probe(user, |p| p.tick(ready));
}
unsafe extern "C" fn key(user: usize, vk: u8, down: bool, repeats: u16, _: u8) -> bool {
    if vk == 0x75 && down && repeats == 0 {
        with_probe(user, |p| {
            p.visible = !p.visible;
            p.keys += 1;
            p.note(if p.visible { "F6=shown" } else { "F6=hidden" });
        });
    }
    false // passive probe
}
// Read only fields used by the probe. Reject missing function slots before
// reading typed function pointers. The host owns both tables.
macro_rules! absent {
    ($field:expr) => {
        std::ptr::addr_of!($field).cast::<usize>().read() == 0
    };
}
unsafe extern "C" fn overlay(user: usize, s: *const Overlay) {
    if s.is_null() || !s.is_aligned() {
        return;
    }
    with_probe(user, |p| {
        if !p.visible {
            return;
        }
        // SAFETY: ABI v1 lends the surface only during this callback.
        unsafe {
            if ((*s).size as usize) < size_of::<Overlay>()
                || absent!((*s).rect)
                || absent!((*s).text)
            {
                return;
            }
            let ctx = (*s).ctx;
            let label = if p.player && p.udp {
                "B&C   W0   /   Player + UDP OK"
            } else {
                "B&C   W0   /   Checking"
            };
            ((*s).rect)(ctx, 32., 38., 350., 42., 0.055, 0.06, 0.09, 0.94, 10.);
            ((*s).text)(ctx, 48., 49., Utf8::new(label), 1., 1., 0.55, 0.75, 1., 0);
        }
        if !p.drawn {
            p.drawn = true;
            p.note("overlay");
        }
    })
}
unsafe extern "C" fn shutdown(user: usize) {
    let _ = catch_unwind(|| {
        let mut slot = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(mut p) = slot.take_if(|p| p.id == user) else {
            return;
        };
        p.note("shutdown");
        let released = p.sockets.take().is_some_and(|(tx, rx, addr)| {
            let Ok(sender) = tx.local_addr() else {
                return false;
            };
            drop((tx, rx));
            UdpSocket::bind(addr).is_ok() && UdpSocket::bind(sender).is_ok()
        });
        let ok = p.ready && p.player && p.drawn && p.keys >= 2 && p.visible && p.udp && released;
        p.note(&format!("end released={released} pass={ok}"));
        let _ = p.file.sync_data();
    });
}
/// # Safety
/// The loader provides readable ABI headers and valid fields up to each
/// declared size, and an exclusive callback table for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pengvin_mod_entry(h: *const HostApi, c: *mut ModCallbacks) -> bool {
    if h.is_null() || c.is_null() || !h.is_aligned() || !c.is_aligned() {
        return false;
    }
    catch_unwind(|| {
        // Inspect headers before touching services. Require the complete pinned
        // layout even though the SDK allows certain shorter legacy tables.
        let (native, log, ctx, dir, size) = unsafe {
            if (*h).abi_version != ABI_VERSION
                || ((*h).size as usize) < size_of::<HostApi>()
                || ((*c).size as usize) < size_of::<ModCallbacks>()
                || absent!((*h).log)
                || absent!((*h).natives.resolve)
                || absent!((*h).natives.exists)
                || absent!((*h).natives.invoke)
                || absent!((*h).natives.on_script_thread)
                || absent!((*h).natives.script_thread)
            {
                return false;
            }
            let Some(path) = (*h).data_dir.text(32768) else {
                return false;
            };
            let log: Log = (*h).log;
            let table: NativesApi = (*h).natives;
            (Natives::new(table), log, (*h).ctx, path, (*h).size)
        };
        let Ok(mut slot) = STATE.try_lock() else {
            return false;
        };
        if slot.is_some() {
            return false;
        }
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = Path::new(dir);
        if !root.is_absolute() {
            return false;
        }
        let path = root.join(format!("probe-{stamp}-{id}.log"));
        let Ok(file) = OpenOptions::new().create_new(true).write(true).open(path) else {
            unsafe {
                log(
                    ctx,
                    LogLevel::Error as u8,
                    Utf8::new("W0 data file creation failed"),
                )
            };
            return false;
        };
        let mut p = Probe {
            id,
            native,
            file,
            seq: 0,
            start: Instant::now(),
            sockets: None,
            udp: false,
            seen: false,
            ready: false,
            player: false,
            tries: 0,
            last: None,
            visible: true,
            drawn: false,
            keys: 0,
        };
        p.note(&format!("entry abi=1 host_bytes={size}"));
        if p.file.metadata().map_or(true, |meta| meta.len() == 0) {
            unsafe {
                log(
                    ctx,
                    LogLevel::Error as u8,
                    Utf8::new("W0 entry log write failed"),
                )
            };
            return false;
        }
        match loopback() {
            Ok(pair) => p.sockets = Some(pair),
            Err(e) => p.note(&format!("udp-error {:?}", e.kind())),
        }
        *slot = Some(p);
        unsafe {
            c.write(ModCallbacks {
                user: id,
                tick: Some(tick),
                overlay: Some(overlay),
                on_key: Some(key),
                shutdown: Some(shutdown),
                ..Default::default()
            });
        }
        true
    })
    .unwrap_or(false)
}
const _: pengvin_mod::EntryFn = pengvin_mod_entry;
