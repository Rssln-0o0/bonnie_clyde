//! The Windows calls the host uses, and small helpers over them.

use std::ffi::{CStr, c_char, c_void};
use std::path::PathBuf;

pub type Module = *mut c_void;
pub type Handle = *mut c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetModuleHandleW(name: *const u16) -> Module;
    pub fn GetModuleHandleExW(flags: u32, at: *const u16, out: *mut Module) -> i32;
    pub fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Module;
    fn GetProcAddress(module: Module, name: *const c_char) -> *mut c_void;
    fn GetModuleFileNameW(module: Module, out: *mut u16, size: u32) -> u32;
    fn K32EnumProcessModules(process: Handle, out: *mut Module, size: u32, need: *mut u32) -> i32;
    pub fn GetCurrentProcess() -> Handle;
    pub fn GetCurrentProcessId() -> u32;
    pub fn GetCurrentThreadId() -> u32;
    fn GetTickCount64() -> u64;
    pub fn CreateMutexW(security: *const c_void, owned: i32, name: *const u16) -> Handle;
    pub fn GetLastError() -> u32;
    pub fn VirtualAlloc(at: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
    fn ReadProcessMemory(
        process: Handle,
        at: *const c_void,
        into: *mut c_void,
        size: usize,
        done: *mut usize,
    ) -> i32;
    pub fn VirtualProtect(at: *mut c_void, size: usize, protect: u32, old: *mut u32) -> i32;
    pub fn FlushInstructionCache(process: Handle, at: *const c_void, size: usize) -> i32;
    pub fn CreateToolhelp32Snapshot(flags: u32, process: u32) -> Handle;
    pub fn Thread32First(snapshot: Handle, out: *mut ThreadEntry) -> i32;
    pub fn Thread32Next(snapshot: Handle, out: *mut ThreadEntry) -> i32;
    pub fn OpenThread(access: u32, inherit: i32, id: u32) -> Handle;
    pub fn SuspendThread(thread: Handle) -> u32;
    pub fn ResumeThread(thread: Handle) -> u32;
    pub fn GetThreadContext(thread: Handle, context: *mut Context) -> i32;
    pub fn CloseHandle(h: Handle) -> i32;
    pub fn IsThreadAFiber() -> i32;
    pub fn ConvertThreadToFiberEx(parameter: *mut c_void, flags: u32) -> *mut c_void;
    pub fn ConvertFiberToThread() -> i32;
    pub fn CreateFiberEx(
        commit: usize,
        reserve: usize,
        flags: u32,
        start: extern "system" fn(*mut c_void),
        parameter: *mut c_void,
    ) -> *mut c_void;
    pub fn SwitchToFiber(fiber: *mut c_void);
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn GetForegroundWindow() -> Handle;
    pub fn GetWindowThreadProcessId(window: Handle, process: *mut u32) -> u32;
    pub fn GetAsyncKeyState(key: i32) -> i16;
}

/// Whether `len` bytes at `at` are there to read. Windows reads a byte of
/// each page for us, which can fail but not fault. (`VirtualQuery` would say
/// it too, but takes longer the larger the block of memory is: 5 ms in one of
/// 1 GB, against 1.5 us.)
pub fn readable(at: usize, len: usize) -> bool {
    const PAGE: usize = 0x1000;
    /// `GetCurrentProcess()`.
    const THIS_PROCESS: isize = -1;
    let Some(last) = at.checked_add(len.max(1) - 1) else {
        return false;
    };
    let mut pages = std::iter::successors(Some(at), |p| (p | (PAGE - 1)).checked_add(1))
        .take_while(|&p| p <= last);
    pages.all(|p| {
        let mut byte = 0u8;
        // SAFETY: any address may be asked for; it writes one byte, to `byte`.
        unsafe {
            ReadProcessMemory(
                THIS_PROCESS as Handle,
                p as *const c_void,
                (&raw mut byte).cast(),
                1,
                std::ptr::null_mut(),
            ) != 0
        }
    })
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ThreadEntry {
    pub size: u32,
    pub usage: u32,
    pub thread: u32,
    pub process: u32,
    pub base_priority: i32,
    pub delta_priority: i32,
    pub flags: u32,
}

/// `CONTEXT` for x64; only the flags and the instruction pointer are used.
#[repr(C, align(16))]
pub struct Context([u8; 1232]);

impl Context {
    const FLAGS_AT: usize = 0x30;
    const RIP_AT: usize = 0xf8;
    const CONTROL: u32 = 0x0010_0001;

    pub fn for_control() -> Self {
        let mut c = Context([0; 1232]);
        c.0[Self::FLAGS_AT..][..4].copy_from_slice(&Self::CONTROL.to_le_bytes());
        c
    }

    pub fn rip(&self) -> usize {
        let mut b = [0; 8];
        b.copy_from_slice(&self.0[Self::RIP_AT..][..8]);
        usize::from_le_bytes(b)
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The loaded module of this file name, or null.
pub fn module(name: &str) -> Module {
    // SAFETY: a NUL-ended wide string.
    unsafe { GetModuleHandleW(wide(name).as_ptr()) }
}

/// Where `module` exports `name`.
pub fn export(module: Module, name: &CStr) -> Option<usize> {
    if module.is_null() {
        return None;
    }
    // SAFETY: a loaded module and a NUL-ended name.
    let p = unsafe { GetProcAddress(module, name.as_ptr()) };
    (!p.is_null()).then_some(p as usize)
}

/// The file of `module` (null: the program itself).
pub fn module_path(module: Module) -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    // SAFETY: a buffer of the size given.
    let n = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (n > 0 && n < buf.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

/// Every module in this process.
pub fn modules() -> Vec<Module> {
    let mut all = vec![std::ptr::null_mut(); 1024];
    let each = size_of::<Module>();
    let mut need = 0;
    // SAFETY: a buffer of the size given.
    if unsafe {
        K32EnumProcessModules(
            GetCurrentProcess(),
            all.as_mut_ptr(),
            (all.len() * each) as u32,
            &mut need,
        )
    } == 0
    {
        return Vec::new();
    }
    all.truncate(need as usize / each);
    all
}

/// Milliseconds since Windows started.
pub fn now_ms() -> u64 {
    // SAFETY: no arguments.
    unsafe { GetTickCount64() }
}

pub fn thread_id() -> u32 {
    // SAFETY: no arguments.
    unsafe { GetCurrentThreadId() }
}

/// Whether the window in front belongs to this process.
pub fn in_front() -> bool {
    let mut process = 0;
    // SAFETY: a window handle (null gives 0) and a number to fill.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut process);
        process == GetCurrentProcessId()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_memory_that_is_there_is_readable() {
        const PAGE: usize = 0x1000;
        const RESERVE: u32 = 0x2000;
        const COMMIT: u32 = 0x1000;
        const RW: u32 = 0x04;
        let n = 7u64;
        assert!(readable(&raw const n as usize, 8));
        for bad in [0, 0x10, 0x0300_1234_5678_9000, usize::MAX] {
            assert!(!readable(bad, 8), "{bad:#x}");
        }
        // Two pages set aside, only the first of them there.
        // SAFETY: memory of the test's own.
        let at = unsafe {
            let at = VirtualAlloc(std::ptr::null_mut(), 2 * PAGE, RESERVE, RW);
            assert!(!VirtualAlloc(at, PAGE, COMMIT, RW).is_null());
            at as usize
        };
        assert!(readable(at, PAGE));
        assert!(!readable(at, PAGE + 1), "into the page that isn't there");
        assert!(!readable(at + PAGE - 4, 8), "across the two");
        assert!(!readable(at + PAGE, 1));
    }
}
