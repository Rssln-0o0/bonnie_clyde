//! Build identification shared by the wardrobe and vehicle providers. No writes.
use windows_sys::Win32::System::{
    Diagnostics::Debug::ReadProcessMemory, Memory::*, Threading::GetCurrentProcess,
};

const BUILD: u32 = 1794606036;
const SIZE: u32 = 0xb06d000;
pub fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}
pub fn header(data: &[u8]) -> bool {
    if data.get(..2) != Some(b"MZ") {
        return false;
    }
    let Some(pe) = word(data, 60).map(|v| v as usize) else {
        return false;
    };
    data.get(pe..pe + 6) == Some(b"PE\0\0\x64\x86")
        && word(data, pe + 8) == Some(BUILD)
        && word(data, pe + 80) == Some(SIZE)
}
pub fn matches(data: &[u8], pattern: &str) -> bool {
    pattern.split_ascii_whitespace().enumerate().all(|(i, s)| {
        data.get(i)
            .is_some_and(|v| s == "?" || u8::from_str_radix(s, 16) == Ok(*v))
    })
}
pub fn read<const N: usize>(ptr: usize) -> Option<[u8; N]> {
    if !(0x10000..0x8000_0000_0000 - N).contains(&ptr) {
        return None;
    }
    let mut buf = [0; N];
    read_into(ptr, &mut buf)?;
    Some(buf)
}
pub fn read_into(ptr: usize, buf: &mut [u8]) -> Option<()> {
    if buf.is_empty()
        || buf.len() > 65536
        || !(0x10000..0x8000_0000_0000 - buf.len()).contains(&ptr)
    {
        return None;
    }
    let mut n = 0;
    // SAFETY: the destination is a local, exclusively borrowed buffer. Invalid source pages fail the copy.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            ptr as _,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut n,
        )
    };
    (ok != 0 && n == buf.len()).then_some(())
}
pub fn ptr(at: usize) -> Option<usize> {
    let v = usize::from_le_bytes(read(at)?);
    (0x10000..0x8000_0000_0000).contains(&v).then_some(v)
}
pub fn query(at: usize) -> Option<MEMORY_BASIC_INFORMATION> {
    // SAFETY: VirtualQuery writes one fully sized local result.
    unsafe {
        let mut m: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        let size = size_of_val(&m);
        (VirtualQuery(at as _, &mut m, size) == size).then_some(m)
    }
}
pub fn verified(base: usize, checks: &[(usize, &str)]) -> bool {
    checks.iter().all(|&(offset, pat)| {
        let at = base + offset;
        query(at).is_some_and(|q| {
            q.State == MEM_COMMIT
                && q.Protect & PAGE_GUARD == 0
                && q.Protect & (PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY)
                    != 0
                && read::<96>(at).is_some_and(|v| matches(&v, pat))
        })
    })
}

pub fn find() -> Option<usize> {
    // WingVIn may map the game separately from its own executable. Reject file
    // buffers, non-executable images and ambiguous matches. Only run at startup.
    let mut next = 0x10000;
    let mut found = None;
    while let Some(q) = query(next) {
        let at = q.BaseAddress as usize;
        let end = at.checked_add(q.RegionSize)?;
        if end <= next {
            break;
        }
        next = end;
        if q.State != MEM_COMMIT
            || q.RegionSize < 4096
            || q.Protect & (PAGE_NOACCESS | PAGE_GUARD) != 0
            || (at != q.AllocationBase as usize && at % 65536 != 0)
        {
            continue;
        }
        if read::<2>(at) == Some(*b"MZ")
            && read::<4096>(at).is_some_and(|h| header(&h))
            && query(at + 0x1000).is_some_and(|q| {
                q.Protect & (PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY)
                    != 0
            })
        {
            if found.is_some() {
                return None;
            }
            found = Some(at);
        }
    }
    found
}
