//! Calling the game's code so that a fault in it (a read of address 0, say)
//! comes back as an error instead of ending the game. That takes Windows'
//! structured exceptions, which Rust has no words for: a small function in
//! assembly with a handler on it.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// A caught fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub code: u32,
    /// The instruction; 0 when not known.
    pub at: usize,
    /// For an access violation: 0 reading, 1 writing, 8 running, and where.
    pub access: Option<(u64, u64)>,
}

/// `EXCEPTION_RECORD`.
#[repr(C)]
struct Record {
    code: u32,
    flags: u32,
    next: *mut Record,
    address: usize,
    count: u32,
    info: [u64; 15],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn RtlUnwindEx(
        frame: *mut c_void,
        target: *const c_void,
        record: *mut Record,
        value: usize,
        context: *mut c_void,
        history: *mut c_void,
    );
}

unsafe extern "C" {
    fn coop_guarded_call(f: usize, a: usize, b: usize) -> u32;
    fn coop_guarded_out();
}

// coop_guarded_call(f, a, b): calls f(a, b) and gives 0. When it faults, the
// handler unwinds to coop_guarded_out with the code in eax.
std::arch::global_asm!(
    ".text",
    ".globl coop_guarded_call",
    ".globl coop_guarded_out",
    ".p2align 4",
    ".seh_proc coop_guarded_call",
    "coop_guarded_call:",
    "sub rsp, 40",
    ".seh_stackalloc 40",
    ".seh_endprologue",
    "mov rax, rcx",
    "mov rcx, rdx",
    "mov rdx, r8",
    "call rax",
    "xor eax, eax",
    "coop_guarded_out:",
    "add rsp, 40",
    "ret",
    ".seh_handler {handler}, @except",
    ".seh_endproc",
    handler = sym on_exception,
);

/// The last fault, for [`call`] to read on the thread that had it.
static OWNER: AtomicU32 = AtomicU32::new(0);
static AT: AtomicU64 = AtomicU64::new(0);
static KIND: AtomicU64 = AtomicU64::new(u64::MAX);
static DATA: AtomicU64 = AtomicU64::new(0);

/// `DISPATCHER_CONTEXT`'s two fields used here, by their place in it.
const CONTEXT_AT: usize = 40;
const HISTORY_AT: usize = 64;

unsafe extern "C" fn on_exception(
    record: *mut Record,
    frame: *mut c_void,
    _context: *mut c_void,
    dispatcher: *const u8,
) -> i32 {
    const CONTINUE_SEARCH: i32 = 1;
    /// `EXCEPTION_UNWINDING | EXIT_UNWIND | TARGET_UNWIND`.
    const UNWINDING: u32 = 0x2 | 0x4 | 0x20;
    const ACCESS_VIOLATION: u32 = 0xC000_0005;
    const STACK_OVERFLOW: u32 = 0xC000_00FD;
    // SAFETY: Windows calls a handler with a valid record and dispatcher.
    unsafe {
        let r = &*record;
        // Only errors: debug prints and thread names pass by. A stack
        // overflow can't be carried on from.
        if r.flags & UNWINDING != 0 || r.code >> 28 != 0xC || r.code == STACK_OVERFLOW {
            return CONTINUE_SEARCH;
        }
        AT.store(r.address as u64, Ordering::Relaxed);
        let access = r.code == ACCESS_VIOLATION && r.count >= 2;
        KIND.store(if access { r.info[0] } else { u64::MAX }, Ordering::Relaxed);
        DATA.store(if access { r.info[1] } else { 0 }, Ordering::Relaxed);
        OWNER.store(super::win::thread_id(), Ordering::Release);
        let field = |at: usize| std::ptr::read_unaligned(dispatcher.add(at).cast::<*mut c_void>());
        RtlUnwindEx(
            frame,
            coop_guarded_out as *const c_void,
            record,
            r.code as usize,
            field(CONTEXT_AT),
            field(HISTORY_AT),
        );
    }
    CONTINUE_SEARCH
}

/// Calls `f(a, b)`, a function of the C calling convention.
///
/// # Safety
///
/// `f` must be such a function and take those arguments. After a fault,
/// whatever it was in the middle of is left as it was: locks it took stay
/// held.
pub unsafe fn call(f: usize, a: usize, b: usize) -> Result<(), Fault> {
    // SAFETY: by this function's own contract.
    let code = unsafe { coop_guarded_call(f, a, b) };
    if code == 0 {
        return Ok(());
    }
    if OWNER.load(Ordering::Acquire) != super::win::thread_id() {
        // Another thread faulted since: only the code is known.
        return Err(Fault {
            code,
            at: 0,
            access: None,
        });
    }
    let kind = KIND.load(Ordering::Relaxed);
    let access = (kind != u64::MAX).then(|| (kind, DATA.load(Ordering::Relaxed)));
    Err(Fault {
        code,
        at: AT.load(Ordering::Relaxed) as usize,
        access,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn adds(a: *mut u64, b: u64) {
        // SAFETY: the test's own number.
        unsafe { *a += b };
    }

    extern "C" fn reads(at: *const u64, _: u64) {
        // SAFETY: none: the read is meant to fault.
        std::hint::black_box(unsafe { std::ptr::read_volatile(at) });
    }

    #[test]
    fn a_fault_comes_back_and_the_thread_goes_on() {
        let mut n = 40u64;
        for _ in 0..3 {
            // SAFETY: plain functions with these arguments.
            unsafe {
                assert_eq!(
                    call(adds as *const () as usize, &raw mut n as usize, 2),
                    Ok(())
                );
                let f = call(reads as *const () as usize, 0x10, 0).unwrap_err();
                assert_eq!(f.code, 0xC000_0005);
                assert!(f.access.is_none_or(|a| a == (0, 0x10) || a == (0, 0x18)));
            }
        }
        assert_eq!(n, 46);
    }

    #[test]
    fn guards_nest() {
        extern "C" fn outer(n: *mut u64, _: u64) {
            // SAFETY: a plain function with these arguments.
            assert!(unsafe { call(reads as *const () as usize, 0x18, 0) }.is_err());
            // SAFETY: the test's own number.
            unsafe { *n = 7 };
        }
        let mut n = 0u64;
        // SAFETY: as above.
        assert_eq!(
            unsafe { call(outer as *const () as usize, &raw mut n as usize, 0) },
            Ok(())
        );
        assert_eq!(n, 7);
    }
}
