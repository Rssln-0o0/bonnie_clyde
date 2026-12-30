//! Our own detours: a function's first five bytes become a jump to ours,
//! and what they held runs from a copy when ours calls the original.
//!
//! Only the few instructions the game's native handlers and SDL's exports
//! start with are understood; anything else is refused, never guessed. A
//! function another program has hooked already (it starts with a jump) is
//! hooked in front of that, so both run.

use std::ffi::{CStr, c_char, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::win::*;

/// Bytes of a jump to a place within 2 GB.
const JUMP: usize = 5;
/// Bytes read of a function to see how it starts.
const LOOK: usize = 32;
/// Room for one hook's code: the way to ours, and the original's start.
const SLOT: usize = 128;
/// Where in it the original's start is.
const ORIGINAL_AT: usize = 32;
const AREA: usize = 0x1_0000;
const RWX: u32 = 0x40;

/// How the start of a function is moved elsewhere.
#[derive(Debug, PartialEq, Eq)]
pub enum Start {
    /// The first so many bytes are copied; the function goes on after them.
    Copy(usize),
    /// It is only a jump, to this many bytes from its start.
    Jump(i64),
    /// It is only a jump, to the address kept at this many bytes from its
    /// start (which may change).
    JumpThrough(i64),
}

/// The length of the instruction at the start of `c`, when it is one that
/// works the same from anywhere.
fn movable(c: &[u8]) -> Option<usize> {
    match *c {
        // push r64
        [0x50..=0x57, ..] => Some(1),
        [0x41, 0x50..=0x57, ..] => Some(2),
        // sub rsp, imm8 / imm32
        [0x48, 0x83, 0xec, ..] => Some(4),
        [0x48, 0x81, 0xec, ..] => Some(7),
        // vmovaps [rsp + disp8 / disp32], xmm
        [0xc5, 0xf8, 0x29, m, 0x24, ..] if m & 0xc7 == 0x44 => Some(6),
        [0xc5, 0xf8, 0x29, m, 0x24, ..] if m & 0xc7 == 0x84 => Some(9),
        // cmp dword [rcx + 10h], 0
        [0x83, 0x79, 0x10, 0x00, ..] => Some(4),
        _ => None,
    }
}

/// What the start of a function is, or `None` when it isn't understood.
/// `code`: at least its first [`LOOK`] bytes.
pub fn steal(code: &[u8]) -> Option<Start> {
    let rel = |at: usize| {
        Some(i64::from(i32::from_le_bytes(
            code.get(at..at + 4)?.try_into().ok()?,
        )))
    };
    match *code {
        [0xe9, ..] => return Some(Start::Jump(5 + rel(1)?)),
        [0xff, 0x25, ..] => return Some(Start::JumpThrough(6 + rel(2)?)),
        [0x48, 0xff, 0x25, ..] => return Some(Start::JumpThrough(7 + rel(3)?)),
        _ => {}
    }
    let mut n = 0;
    while n < JUMP {
        n += movable(code.get(n..)?)?;
    }
    Some(Start::Copy(n))
}

/// `jmp [rip]` and the address: 14 bytes, no register touched.
fn far_jump(to: usize) -> Vec<u8> {
    let mut c = vec![0xff, 0x25, 0, 0, 0, 0];
    c.extend(to.to_le_bytes());
    c
}

/// The code that runs the original function at `target`.
fn original(target: usize, code: &[u8]) -> Option<Vec<u8>> {
    let at = |by: i64| (target as i64 + by) as usize;
    Some(match steal(code)? {
        Start::Copy(n) => [&code[..n], &far_jump(target + n)].concat(),
        Start::Jump(by) => far_jump(at(by)),
        // mov rax, where; jmp [rax]: read at each call, as the function does.
        Start::JumpThrough(by) => {
            [&[0x48, 0xb8][..], &at(by).to_le_bytes(), &[0xff, 0x20]].concat()
        }
    })
}

/// Memory for hooks' code: where each area's next slot goes, and its end.
static AREAS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

/// A free slot within reach of a jump from `target`.
fn slot_near(target: usize) -> Option<usize> {
    const REACH: usize = 0x7ff0_0000;
    const COMMIT_RESERVE: u32 = 0x3000;
    let mut areas = super::lock(&AREAS);
    if let Some(a) = areas
        .iter_mut()
        .find(|a| a.0 + SLOT <= a.1 && a.0.abs_diff(target) < REACH)
    {
        a.0 += SLOT;
        return Some(a.0 - SLOT);
    }
    let home = target & !(AREA - 1);
    let got = (1..REACH / AREA)
        .flat_map(|k| [home.checked_sub(k * AREA), home.checked_add(k * AREA)])
        .flatten()
        .find_map(|at| {
            // SAFETY: asks for fresh memory; a place in use only gives null.
            let p = unsafe { VirtualAlloc(at as *mut c_void, AREA, COMMIT_RESERVE, RWX) } as usize;
            (p != 0).then_some(p)
        })?;
    areas.push((got + SLOT, got + AREA));
    Some(got)
}

/// Hooks the function at `target`: its calls go to `to`. With `with`, that
/// is handed over as the second argument (only for a function of one).
/// `ready` is given the way to the original before the hook goes live.
///
/// # Safety
///
/// `target` must be a function in loaded code, and `to` one that takes its
/// arguments and stays loaded.
pub unsafe fn hook(
    target: usize,
    to: usize,
    with: Option<usize>,
    ready: impl FnOnce(usize),
) -> Result<(), String> {
    if !readable(target, LOOK) {
        return Err(format!("{target:#x} can't be read"));
    }
    // SAFETY: checked readable.
    let code = unsafe { std::ptr::read_unaligned(target as *const [u8; LOOK]) };
    let hex = || {
        code[..12]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let runs = original(target, &code)
        .ok_or_else(|| format!("its first bytes aren't understood ({})", hex()))?;
    let slot = slot_near(target).ok_or("no memory near it")?;
    let mut way = Vec::with_capacity(ORIGINAL_AT);
    if let Some(v) = with {
        way.extend([0x48, 0xba]); // mov rdx, v
        way.extend(v.to_le_bytes());
    }
    way.extend(far_jump(to));
    debug_assert!(way.len() <= ORIGINAL_AT && runs.len() <= SLOT - ORIGINAL_AT);
    // SAFETY: a slot of ours, that nothing runs yet.
    unsafe {
        std::ptr::copy_nonoverlapping(way.as_ptr(), slot as *mut u8, way.len());
        std::ptr::copy_nonoverlapping(runs.as_ptr(), (slot + ORIGINAL_AT) as *mut u8, runs.len());
        FlushInstructionCache(GetCurrentProcess(), slot as *const c_void, SLOT);
    }
    let by = i32::try_from(slot as i64 - (target + JUMP) as i64)
        .map_err(|_| "the memory is too far from it")?;
    let mut jump = [0xe9, 0, 0, 0, 0];
    jump[1..].copy_from_slice(&by.to_le_bytes());
    ready(slot + ORIGINAL_AT);
    write_code(target, &jump)
}

/// Writes `new` over the code at `at` with every other thread paused, none
/// of them in the middle of those bytes.
fn write_code(at: usize, new: &[u8; JUMP]) -> Result<(), String> {
    const TRIES: usize = 50;
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = super::lock(&ONE_AT_A_TIME);
    for _ in 0..TRIES {
        let threads = other_threads();
        let mut context = Context::for_control();
        // From here until they are let go, nothing may take memory or a
        // lock: a paused thread may hold it.
        for &t in &threads {
            // SAFETY: a thread handle opened for this.
            unsafe { SuspendThread(t) };
        }
        let busy = threads.iter().any(|&t| {
            // SAFETY: a paused thread's context, into a struct of its size.
            let got = unsafe { GetThreadContext(t, &mut context) } != 0;
            got && (at + 1..at + JUMP).contains(&context.rip())
        });
        let mut ok = false;
        let mut old = 0;
        if !busy {
            // SAFETY: code of a loaded module, made writable for the write
            // and put back as it was.
            unsafe {
                if VirtualProtect(at as *mut c_void, JUMP, RWX, &mut old) != 0 {
                    std::ptr::copy_nonoverlapping(new.as_ptr(), at as *mut u8, JUMP);
                    VirtualProtect(at as *mut c_void, JUMP, old, &mut old);
                    FlushInstructionCache(GetCurrentProcess(), at as *const c_void, JUMP);
                    ok = true;
                }
            }
        }
        for &t in &threads {
            // SAFETY: paused above.
            unsafe {
                ResumeThread(t);
                CloseHandle(t);
            }
        }
        if ok {
            return Ok(());
        }
        if !busy {
            return Err("its code can't be made writable".into());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Err("a thread was always in the middle of it".into())
}

/// Handles to every other thread of this process.
fn other_threads() -> Vec<Handle> {
    const THREADS: u32 = 4;
    /// Suspend, resume and read the context.
    const ACCESS: u32 = 0x2 | 0x8;
    let mut out = Vec::with_capacity(512);
    let mut e = ThreadEntry {
        size: size_of::<ThreadEntry>() as u32,
        ..ThreadEntry::default()
    };
    // SAFETY: a snapshot walked with an entry of the size given, and closed.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(THREADS, 0);
        if snapshot.is_null() || snapshot as isize == -1 {
            return out;
        }
        let (process, me) = (GetCurrentProcessId(), GetCurrentThreadId());
        let mut more = Thread32First(snapshot, &mut e);
        while more != 0 {
            if e.process == process && e.thread != me {
                let h = OpenThread(ACCESS, 0, e.thread);
                if !h.is_null() {
                    out.push(h);
                }
            }
            more = Thread32Next(snapshot, &mut e);
        }
        CloseHandle(snapshot);
    }
    out
}

/// A number of a loaded module, when it can be read.
fn number<T: Copy>(at: usize) -> Option<T> {
    // SAFETY: checked readable; used for plain integers only.
    readable(at, size_of::<T>()).then(|| unsafe { std::ptr::read_unaligned(at as *const T) })
}

fn name_is(at: usize, name: &str) -> bool {
    // SAFETY: names in a loaded module's import table end with a NUL.
    readable(at, 1)
        && unsafe { CStr::from_ptr(at as *const c_char) }
            .to_bytes()
            .eq_ignore_ascii_case(name.as_bytes())
}

/// Where the module at `base` keeps the address of `function`, which it
/// imports by name from `dll`.
fn import_slot(base: usize, dll: &str, function: &str) -> Option<usize> {
    let word = |at: usize| number::<u32>(at).map(|v| v as usize).filter(|&v| v != 0);
    let pe = base + word(base + 0x3c)?;
    let mut entry = base + word(pe + 24 + 112 + 8)?;
    loop {
        let name = word(entry + 12)?;
        if name_is(base + name, dll) {
            let (names, slots) = (base + word(entry)?, base + word(entry + 16)?);
            let found = (0..)
                .map_while(|i| {
                    number::<u64>(names + i * 8)
                        .filter(|&v| v != 0)
                        .map(|v| (i, v))
                })
                .find(|&(_, v)| v >> 63 == 0 && name_is(base + v as usize + 2, function));
            if let Some((i, _)) = found {
                return Some(slots + i * 8);
            }
        }
        entry += 20;
    }
}

/// Has the calls the module at `base` makes to `function` of `dll` go to
/// `to`. `ready` is given the function called before. False when the module
/// doesn't import it by name.
///
/// # Safety
///
/// `base` must be a loaded module, and `to` a function of the same kind that
/// stays loaded.
pub unsafe fn replace_import(
    base: usize,
    dll: &str,
    function: &str,
    to: usize,
    ready: impl FnOnce(usize),
) -> bool {
    const RW: u32 = 0x04;
    let Some(slot) = import_slot(base, dll, function) else {
        return false;
    };
    let mut old = 0;
    // SAFETY: this import's own slot, aligned, made writable for the write
    // and put back as it was.
    unsafe {
        if VirtualProtect(slot as *mut c_void, 8, RW, &mut old) == 0 {
            return false;
        }
        let cell = AtomicUsize::from_ptr(slot as *mut usize);
        ready(cell.load(Ordering::Acquire));
        cell.store(to, Ordering::Release);
        VirtualProtect(slot as *mut c_void, 8, old, &mut old);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn padded(code: &[u8]) -> Vec<u8> {
        let mut c = code.to_vec();
        c.resize(LOOK, 0xcc);
        c
    }

    #[test]
    fn starts_are_measured_in_whole_instructions() {
        let start = |c: &[u8]| steal(&padded(c));
        // PLAYER_PED_ID: push rsi; push rdi; push rbx; sub rsp, 30h.
        assert_eq!(
            start(&[
                0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x30, 0x83, 0x79, 0x10, 0x00
            ]),
            Some(Start::Copy(7))
        );
        assert_eq!(
            start(&[0x56, 0x48, 0x83, 0xec, 0x20, 0x83]),
            Some(Start::Copy(5))
        );
        assert_eq!(start(&[0x41, 0x57, 0x41, 0x56, 0x56]), Some(Start::Copy(5)));
        // A conditional jump would go astray from anywhere else.
        assert_eq!(start(&[0x56, 0x78, 0x10, 0x90, 0x90]), None);
        assert_eq!(start(&[0xe9, 0x10, 0, 0, 0]), Some(Start::Jump(0x15)));
        assert_eq!(
            start(&[0x48, 0xff, 0x25, 0x59, 0xed, 0x22, 0x00]),
            Some(Start::JumpThrough(7 + 0x22_ed59))
        );
        assert_eq!(steal(&[0x56]), None);
    }

    /// `f(rcx) = rcx + 1` behind a handler's usual start.
    const ADDS_ONE: [u8; 17] = [
        0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x48, 0x8d, 0x41, 0x01, 0x48, 0x83, 0xc4, 0x28, 0x5f,
        0x5e, 0xc3,
    ];

    fn code(bytes: &[u8]) -> usize {
        // SAFETY: fresh memory for the test's code, never given back.
        unsafe {
            let p = VirtualAlloc(std::ptr::null_mut(), 0x1000, 0x3000, RWX) as *mut u8;
            assert!(!p.is_null());
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            p as usize
        }
    }

    static FIRST: AtomicUsize = AtomicUsize::new(0);
    static SECOND: AtomicUsize = AtomicUsize::new(0);

    fn run(f: usize, v: u64) -> u64 {
        // SAFETY: the test's code: one argument, one result.
        unsafe { std::mem::transmute::<usize, extern "C" fn(u64) -> u64>(f)(v) }
    }

    extern "C" fn times(v: u64, with: u64) -> u64 {
        run(FIRST.load(Ordering::SeqCst), v) * with
    }

    extern "C" fn plus_five(v: u64) -> u64 {
        run(SECOND.load(Ordering::SeqCst), v) + 5
    }

    #[test]
    fn a_hooked_function_runs_ours_and_the_original_even_twice_over() {
        let f = code(&ADDS_ONE);
        assert_eq!(run(f, 1), 2);
        // SAFETY: functions of the same kind.
        unsafe {
            hook(f, times as *const () as usize, Some(10), |o| {
                FIRST.store(o, Ordering::SeqCst)
            })
        }
        .unwrap();
        assert_eq!(run(f, 1), 20);
        // Another program's hook on top, or ours on top of another's.
        // SAFETY: as above.
        unsafe {
            hook(f, plus_five as *const () as usize, None, |o| {
                SECOND.store(o, Ordering::SeqCst)
            })
        }
        .unwrap();
        assert_eq!(run(f, 1), 25);
        assert_eq!(
            run(FIRST.load(Ordering::SeqCst), 1),
            2,
            "the original, past the hook"
        );
    }

    #[test]
    fn code_not_understood_is_left_alone() {
        let f = code(&[0x78, 0x02, 0x90, 0x90, 0xc3, 0xc3]);
        // SAFETY: never gets as far as hooking.
        let e = unsafe {
            hook(f, plus_five as *const () as usize, None, |_| {
                panic!("not reached")
            })
        }
        .unwrap_err();
        assert!(e.contains("7802"), "{e}");
    }

    #[test]
    fn an_import_is_replaced_and_gives_what_was_there() {
        extern "system" fn mine() -> i32 {
            77
        }
        static BEFORE: AtomicUsize = AtomicUsize::new(0);
        // SAFETY: null for the program itself.
        let exe = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        // SAFETY: a function of the same kind (nothing else here asks it).
        assert!(unsafe {
            replace_import(
                exe,
                "KERNEL32.dll",
                "IsThreadAFiber",
                mine as *const () as usize,
                |b| BEFORE.store(b, Ordering::SeqCst),
            )
        });
        // SAFETY: no arguments.
        assert_eq!(unsafe { IsThreadAFiber() }, 77);
        let real = BEFORE.load(Ordering::SeqCst);
        // SAFETY: puts the real one back.
        assert!(unsafe {
            replace_import(exe, "kernel32.dll", "IsThreadAFiber", real, |now| {
                assert_eq!(now, mine as *const () as usize)
            })
        });
        // SAFETY: no arguments.
        assert_eq!(unsafe { IsThreadAFiber() }, 0);
        // SAFETY: nothing of that name to replace.
        assert!(!unsafe { replace_import(exe, "kernel32.dll", "NoSuchThing", 1, |_| ()) });
    }
}
