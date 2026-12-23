//! Finds the code that sends the phone's UI script events (Test 33).
//!
//! The home screen's Select key runs a script-event op holding the channel
//! `CELLPHONE` (joaat 0xC44A10D7) and the hash `LaunchFocusedApp`
//! (0xE15DE0A1). Once the home screen is up, this scans the game's memory
//! for that pair, then puts a hardware read/write watch (the debug
//! registers) on up to four of the `LaunchFocusedApp` words in every
//! thread. Pressing Select on any tile trips a watch inside the code that
//! reads the op: the handler notes where (RIP and the game's return
//! addresses on the stack) and the reporter logs it. Everything is undone
//! after a few minutes.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::debug::dlog;
use crate::vicehook;

const CHANNEL: u32 = 0xC44A_10D7;
const EVENT: u32 = 0xE15D_E0A1;
/// How long the watches stay before every thread is cleared again.
const WATCH_MS: u64 = 180_000;
const HITS: usize = 48;
const STACK: usize = 12;

static STARTED: AtomicBool = AtomicBool::new(false);
static ARMED: AtomicBool = AtomicBool::new(false);
/// The watched words (0 for a free slot).
static WATCHED: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
static HIT_COUNT: AtomicUsize = AtomicUsize::new(0);
/// Per hit: thread, slot, rip, rcx, rdx, r8, r9, rax, then game return
/// addresses (RVAs) on the stack.
static HIT: [[AtomicU64; 8 + STACK]; HITS] = [const { [const { AtomicU64::new(0) }; 8 + STACK] }; HITS];
/// Test 36: an execute watch on the event sender itself (no search), which
/// notes only `CELLPHONE` events.
static EXEC: AtomicBool = AtomicBool::new(false);
/// Per hit in that mode: the event's 24 bytes and the thread's game TLS
/// field at +0x1478 (the sender branches on it; u64::MAX for no block).
static EVT: [[AtomicU64; 4]; HITS] = [const { [const { AtomicU64::new(0) }; 4] }; HITS];
/// The catcher (`catch_events`): the same execute watch on the sender, kept
/// while the phone is out, noting only each event's hash.
static CATCHING: AtomicBool = AtomicBool::new(false);
static HANDLER: AtomicBool = AtomicBool::new(false);
/// Caught hashes, a ring of `CAUGHT_LEN`; `CAUGHT_N` counts every one.
const CAUGHT_LEN: usize = 64;
static CAUGHT: [AtomicU32; CAUGHT_LEN] = [const { AtomicU32::new(0) }; CAUGHT_LEN];
static CAUGHT_N: AtomicUsize = AtomicUsize::new(0);
/// Hashes handed out by `take_caught` so far.
static TAKEN: AtomicUsize = AtomicUsize::new(0);
const EFLAGS_AT: usize = 0x44;
const RESUME_FLAG: u32 = 0x1_0000;

#[repr(C)]
struct ThreadEntry {
    size: u32,
    usage: u32,
    thread_id: u32,
    owner_process_id: u32,
    base_priority: i32,
    delta_priority: i32,
    flags: u32,
}

#[repr(C)]
struct MemoryInfo {
    base: usize,
    allocation_base: usize,
    allocation_protect: u32,
    partition_id: u16,
    region_size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}

#[repr(C, align(16))]
struct Context {
    bytes: [u8; 1232],
}

type Handle = *mut std::ffi::c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentProcess() -> Handle;
    fn OpenThread(access: u32, inherit: i32, id: u32) -> Handle;
    fn SuspendThread(thread: Handle) -> u32;
    fn ResumeThread(thread: Handle) -> u32;
    fn GetThreadContext(thread: Handle, context: *mut Context) -> i32;
    fn SetThreadContext(thread: Handle, context: *const Context) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, process: u32) -> Handle;
    fn Thread32First(snapshot: Handle, entry: *mut ThreadEntry) -> i32;
    fn Thread32Next(snapshot: Handle, entry: *mut ThreadEntry) -> i32;
    fn VirtualQuery(at: *const std::ffi::c_void, info: *mut MemoryInfo, len: usize) -> usize;
    fn ReadProcessMemory(process: Handle, at: *const std::ffi::c_void, to: *mut std::ffi::c_void, len: usize, read: *mut usize) -> i32;
    fn AddVectoredExceptionHandler(first: u32, handler: extern "system" fn(*const usize) -> i32) -> Handle;
}

const CONTEXT_DEBUG_REGISTERS: u32 = 0x0010_0010;
const FLAGS_AT: usize = 0x30;
const DR0_AT: usize = 0x48;
const DR6_AT: usize = 0x68;
const DR7_AT: usize = 0x70;

/// Starts the scan once (on its own thread); later calls do nothing.
pub fn start() {
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new().name("evtrace".into()).spawn(run);
}

/// Watches the event sender at `sender` (its first instruction) in every
/// thread for a few minutes, noting each `CELLPHONE` event sent: the
/// game's own (a tile press) and ours side by side.
pub fn start_sender_watch(sender: usize) {
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new().name("evtrace".into()).spawn(move || {
        WATCHED[0].store(sender, Ordering::Relaxed);
        EXEC.store(true, Ordering::Release);
        watch(1, "send CELLPHONE events: open a stock app, then press the Co-op tile");
    });
}

/// Catches every `CELLPHONE` event the game sends while `on` (the phone
/// is out): a press on a native screen's row sends its HashParameter
/// this way (the Co-op menu's rows send `COOP_HOST` and the like). The
/// watch goes on every thread on the first call with `on` and comes off
/// with `on` false; calls that change nothing do nothing.
pub fn catch_events(on: bool, sender: usize) {
    if STARTED.load(Ordering::Relaxed) || CATCHING.load(Ordering::Relaxed) == on {
        return;
    }
    CATCHING.store(on, Ordering::Relaxed);
    let _ = std::thread::Builder::new().name("evcatch".into()).spawn(move || {
        if on {
            WATCHED[0].store(sender, Ordering::Relaxed);
            EXEC.store(true, Ordering::Release);
            if !HANDLER.swap(true, Ordering::Relaxed) {
                // SAFETY: the handler acts only on single-step exceptions our
                // watches raised (DR6 says which) and changes only the debug
                // registers and RF.
                unsafe { AddVectoredExceptionHandler(1, on_step) };
            }
            ARMED.store(true, Ordering::Release);
            let threads = set_all(true);
            dlog!(Info, "evtrace", "phone events: catching CELLPHONE events in {threads} thread(s)");
        } else {
            ARMED.store(false, Ordering::Release);
            let threads = set_all(false);
            dlog!(Info, "evtrace", "phone events: no longer caught ({threads} thread(s) cleared, {} caught in all)", CAUGHT_N.load(Ordering::Relaxed));
        }
    });
}

/// The event hashes caught since the last call, oldest first.
pub fn take_caught() -> Vec<u32> {
    let n = CAUGHT_N.load(Ordering::Acquire);
    let from = TAKEN.swap(n, Ordering::Relaxed).max(n.saturating_sub(CAUGHT_LEN));
    // A slot still 0 was being written as we read: that event is lost.
    (from..n).map(|i| CAUGHT[i % CAUGHT_LEN].swap(0, Ordering::Acquire)).filter(|&h| h != 0).collect()
}

fn run() {
    let begun = std::time::Instant::now();
    dlog!(Info, "evtrace", "event watch: searching the game's own read-write memory for the Select event (keep the phone out on the home screen)");
    let found = scan();
    dlog!(Info, "evtrace", "event watch: {} LaunchFocusedApp word(s) beside CELLPHONE found in {} ms", found.len(), begun.elapsed().as_millis());
    for (i, (at, dump)) in found.iter().enumerate().take(12) {
        dlog!(Info, "evtrace", "event watch: candidate {i} at {at:#x}: {dump}");
    }
    if found.is_empty() {
        return;
    }
    for (slot, (at, _)) in WATCHED.iter().zip(found.iter()) {
        slot.store(*at, Ordering::Relaxed);
    }
    watch(found.len().min(4), "press Select on any phone tile");
}

fn watch(count: usize, what: &str) {
    // SAFETY: the handler acts only on single-step exceptions our watches
    // raised (DR6 says which) and changes only the debug registers.
    unsafe { AddVectoredExceptionHandler(1, on_step) };
    ARMED.store(true, Ordering::Release);
    let threads = set_all(true);
    dlog!(Info, "evtrace", "event watch: watching {count} place(s) in {threads} thread(s) for {} s; {what}", WATCH_MS / 1000);
    let until = std::time::Instant::now() + std::time::Duration::from_millis(WATCH_MS);
    let mut told = 0;
    while std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(250));
        told = report(told);
    }
    ARMED.store(false, Ordering::Release);
    let threads = set_all(false);
    report(told);
    dlog!(Info, "evtrace", "event watch over: cleared {threads} thread(s), {} hit(s) in all", HIT_COUNT.load(Ordering::Relaxed));
}

/// Every 4-aligned `EVENT` word with `CHANNEL` within 32 bytes of it, in
/// committed read-write memory, with 64 bytes around it.
fn scan() -> Vec<(usize, String)> {
    const COMMIT: u32 = 0x1000;
    const READ_WRITE: u32 = 0x04;
    const PRIVATE: u32 = 0x20000;
    const CHUNK: usize = 1 << 20;
    let begun = std::time::Instant::now();
    let mut next_note = 2000;
    let mut scanned = 0usize;
    let mut out = Vec::new();
    let mut buf = vec![0u8; CHUNK + 64];
    let mut at = 0x10000usize;
    // SAFETY: GetCurrentProcess is a pseudo-handle.
    let me = unsafe { GetCurrentProcess() };
    while at < 0x7FFF_FFFF_0000 && out.len() < 64 {
        let mut info = std::mem::MaybeUninit::<MemoryInfo>::zeroed();
        // SAFETY: VirtualQuery only fills `info`.
        if unsafe { VirtualQuery(at as *const _, info.as_mut_ptr(), std::mem::size_of::<MemoryInfo>()) } == 0 {
            break;
        }
        // SAFETY: filled by VirtualQuery.
        let info = unsafe { info.assume_init() };
        let end = info.base + info.region_size;
        if begun.elapsed().as_millis() > next_note {
            next_note += 5000;
            dlog!(Info, "evtrace", "event watch: searched {} MB so far, at {at:#x}, {} found", scanned >> 20, out.len());
        }
        if info.state == COMMIT && info.protect == READ_WRITE && info.kind == PRIVATE {
            scanned += info.region_size;
            let mut from = info.base;
            while from < end {
                let len = (end - from).min(CHUNK + 64);
                let mut got = 0;
                // SAFETY: ReadProcessMemory fails rather than faults on memory freed meanwhile.
                let ok = unsafe { ReadProcessMemory(me, from as *const _, buf.as_mut_ptr().cast(), len, &mut got) } != 0;
                if ok {
                    let b = &buf[..got];
                    let word = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
                    let mut o = 0;
                    while o + 4 <= got.min(CHUNK) {
                        if word(o) == EVENT {
                            let lo = o.saturating_sub(32);
                            let hi = (o + 36).min(got);
                            let near = (lo..hi.saturating_sub(3)).step_by(4).any(|p| word(p) == CHANNEL);
                            if near {
                                let dlo = o.saturating_sub(32);
                                let dhi = (o + 32).min(got);
                                let dump = b[dlo..dhi].chunks(8).map(|c| c.iter().rev().map(|x| format!("{x:02x}")).collect::<String>()).collect::<Vec<_>>().join(" ");
                                out.push((from + o, format!("from {:#x}: {dump}", from + dlo)));
                            }
                        }
                        o += 4;
                    }
                }
                from += CHUNK;
            }
        }
        at = end.max(at + 0x1000);
    }
    out
}

/// Sets (or clears) the watches in every thread but this one; how many
/// threads took it.
fn set_all(on: bool) -> usize {
    const SNAP_THREADS: u32 = 0x4;
    const ACCESS: u32 = 0x0002 | 0x0008 | 0x0010;
    // SAFETY: plain Win32 calls on handles we own and close.
    unsafe {
        let pid = GetCurrentProcessId();
        let me = GetCurrentThreadId();
        let snap = CreateToolhelp32Snapshot(SNAP_THREADS, 0);
        if snap.is_null() || snap as isize == -1 {
            return 0;
        }
        let mut done = 0;
        let mut e = ThreadEntry { size: std::mem::size_of::<ThreadEntry>() as u32, usage: 0, thread_id: 0, owner_process_id: 0, base_priority: 0, delta_priority: 0, flags: 0 };
        let mut more = Thread32First(snap, &mut e) != 0;
        while more {
            if e.owner_process_id == pid && e.thread_id != me {
                let t = OpenThread(ACCESS, 0, e.thread_id);
                if !t.is_null() {
                    if SuspendThread(t) != u32::MAX {
                        let mut c = Context { bytes: [0; 1232] };
                        std::ptr::write_unaligned(c.bytes.as_mut_ptr().add(FLAGS_AT) as *mut u32, CONTEXT_DEBUG_REGISTERS);
                        if GetThreadContext(t, &mut c) != 0 {
                            write_watches(&mut c.bytes, on);
                            if SetThreadContext(t, &c) != 0 {
                                done += 1;
                            }
                        }
                        ResumeThread(t);
                    }
                    CloseHandle(t);
                }
            }
            e.size = std::mem::size_of::<ThreadEntry>() as u32;
            more = Thread32Next(snap, &mut e) != 0;
        }
        CloseHandle(snap);
        done
    }
}

/// Fills DR0-DR3 and DR7 in a CONTEXT's bytes: 4-byte read/write watches
/// on the watched words, or none.
fn write_watches(c: &mut [u8; 1232], on: bool) {
    let mut dr7: u64 = 0;
    for (i, slot) in WATCHED.iter().enumerate() {
        let at = if on { slot.load(Ordering::Relaxed) } else { 0 };
        c[DR0_AT + i * 8..DR0_AT + i * 8 + 8].copy_from_slice(&(at as u64).to_le_bytes());
        if at != 0 {
            dr7 |= 1 << (2 * i);
            if !EXEC.load(Ordering::Relaxed) {
                // Read/write (0b11), 4 bytes (0b11); an execute watch is 0b00, 0b00.
                dr7 |= 0b11 << (16 + 4 * i);
                dr7 |= 0b11 << (18 + 4 * i);
            }
        }
    }
    c[DR6_AT..DR6_AT + 8].copy_from_slice(&0u64.to_le_bytes());
    c[DR7_AT..DR7_AT + 8].copy_from_slice(&dr7.to_le_bytes());
}

/// A watch tripped: notes where, clears DR6, and goes on. Anything else is
/// left to the other handlers.
extern "system" fn on_step(pointers: *const usize) -> i32 {
    const CONTINUE_SEARCH: i32 = 0;
    const CONTINUE_EXECUTION: i32 = -1;
    const SINGLE_STEP: u32 = 0x8000_0004;
    if pointers.is_null() {
        return CONTINUE_SEARCH;
    }
    // SAFETY: Windows hands the handler valid EXCEPTION_POINTERS.
    unsafe {
        let record = *pointers as *const u8;
        let context = *pointers.add(1) as *mut u8;
        if std::ptr::read_unaligned(record as *const u32) != SINGLE_STEP {
            return CONTINUE_SEARCH;
        }
        let dr6 = std::ptr::read_unaligned(context.add(DR6_AT) as *const u64);
        if dr6 & 0xF == 0 {
            return CONTINUE_SEARCH;
        }
        std::ptr::write_unaligned(context.add(DR6_AT) as *mut u64, 0);
        let exec = EXEC.load(Ordering::Relaxed);
        if exec {
            // An execute watch fires before the instruction: resume past it.
            let flags = std::ptr::read_unaligned(context.add(EFLAGS_AT) as *const u32);
            std::ptr::write_unaligned(context.add(EFLAGS_AT) as *mut u32, flags | RESUME_FLAG);
            let channel = std::ptr::read_unaligned(context.add(0x88) as *const u64) as u32;
            if channel != CHANNEL {
                return CONTINUE_EXECUTION;
            }
        }
        if !ARMED.load(Ordering::Acquire) {
            // Late: clear this thread's watches on the way out.
            std::ptr::write_unaligned(context.add(DR7_AT) as *mut u64, 0);
            return CONTINUE_EXECUTION;
        }
        if CATCHING.load(Ordering::Relaxed) {
            // The event's hash is its third word.
            let ev = std::ptr::read_unaligned(context.add(0xB8) as *const u64) as usize;
            if crate::glass::readable(ev, 24) {
                let hash = std::ptr::read_unaligned((ev + 8) as *const u32);
                let i = CAUGHT_N.fetch_add(1, Ordering::AcqRel);
                CAUGHT[i % CAUGHT_LEN].store(hash, Ordering::Release);
            }
            return CONTINUE_EXECUTION;
        }
        let n = HIT_COUNT.fetch_add(1, Ordering::Relaxed);
        if n < HITS {
            let reg = |at: usize| std::ptr::read_unaligned(context.add(at) as *const u64);
            let h = &HIT[n];
            if exec {
                let ev = reg(0xB8) as usize;
                let e = &EVT[n];
                if crate::glass::readable(ev, 24) {
                    for (k, slot) in e.iter().take(3).enumerate() {
                        slot.store(std::ptr::read_unaligned((ev + 8 * k) as *const u64), Ordering::Relaxed);
                    }
                }
                e[3].store(crate::uibind::game_tls_field(0x1478).unwrap_or(u64::MAX), Ordering::Relaxed);
            }
            let values = [GetCurrentThreadId() as u64, dr6 & 0xF, reg(0xF8), reg(0x80), reg(0x88), reg(0xB8), reg(0xC0), reg(0x78)];
            for (slot, v) in h.iter().zip(values) {
                slot.store(v, Ordering::Relaxed);
            }
            if let Some(base) = vicehook::game_base() {
                let rsp = reg(0x98) as usize;
                let mut k = 0;
                let mut at = rsp;
                while at < rsp + 0x800 && k < STACK && crate::glass::readable(at, 8) {
                    let v = std::ptr::read(at as *const usize);
                    if (base..base + 0x1400_0000).contains(&v) {
                        h[8 + k].store((v - base) as u64, Ordering::Relaxed);
                        k += 1;
                    }
                    at += 8;
                }
            }
        } else if n > 4 * HITS {
            // Something reads it all the time: stop watching on this thread.
            std::ptr::write_unaligned(context.add(DR7_AT) as *mut u64, 0);
        }
        CONTINUE_EXECUTION
    }
}

/// Logs the hits after the first `told`; returns how many are told now.
fn report(told: usize) -> usize {
    let n = HIT_COUNT.load(Ordering::Relaxed).min(HITS);
    let base = vicehook::game_base().unwrap_or(0) as u64;
    let name = |v: u64| if base != 0 && (base..base + 0x1400_0000).contains(&v) { format!("game+{:#x}", v - base) } else { format!("{v:#x}") };
    for (i, h) in HIT.iter().enumerate().take(n).skip(told) {
        let v: Vec<u64> = h.iter().map(|x| x.load(Ordering::Relaxed)).collect();
        if v[2] == 0 {
            // Not filled in yet: tell it next time.
            return i;
        }
        let stack: Vec<String> = v[8..].iter().take_while(|&&r| r != 0).map(|r| format!("{r:#x}")).collect();
        if EXEC.load(Ordering::Relaxed) {
            let e: Vec<u64> = EVT[i].iter().map(|x| x.load(Ordering::Relaxed)).collect();
            let words: Vec<String> = e[..3].iter().flat_map(|q| [*q as u32, (*q >> 32) as u32]).map(|w| format!("{w:#x}")).collect();
            dlog!(
                Info,
                "evtrace",
                "event sent {i}: thread {} dispatcher {:#x} event [{}] game TLS +0x1478 {:#x}; game frames: {}",
                v[0],
                v[3],
                words.join(" "),
                e[3],
                stack.join(" ")
            );
            continue;
        }
        dlog!(
            Info,
            "evtrace",
            "event watch hit {i}: thread {} watch {:#x} at {}; rcx {} rdx {} r8 {} r9 {} rax {}; game frames: {}",
            v[0],
            v[1],
            name(v[2]),
            name(v[3]),
            name(v[4]),
            name(v[5]),
            name(v[6]),
            name(v[7]),
            stack.join(" ")
        );
    }
    n
}
