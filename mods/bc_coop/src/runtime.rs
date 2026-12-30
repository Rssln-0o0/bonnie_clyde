//! One active B&C instance per process across the supported loaders.
#[cfg(windows)]
mod windows {
    use std::sync::atomic::{AtomicIsize, Ordering};
    static HANDLE: AtomicIsize = AtomicIsize::new(0);
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(
            sa: *const std::ffi::c_void,
            owner: i32,
            name: *const u16,
        ) -> *mut std::ffi::c_void;
        fn GetLastError() -> u32;
        fn CloseHandle(h: *mut std::ffi::c_void) -> i32;
    }
    pub fn acquire() -> bool {
        let name: Vec<_> = format!("Local\\BC_Coop_{}\0", std::process::id())
            .encode_utf16()
            .collect();
        // Existence alone is the lease. No thread owns the mutex.
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr()) as isize;
            if h == 0 {
                return false;
            }
            if GetLastError() == 183
                || HANDLE
                    .compare_exchange(0, h, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
            {
                CloseHandle(h as *mut _);
                return false;
            }
        }
        true
    }
    pub fn release() {
        let h = HANDLE.swap(0, Ordering::AcqRel);
        if h != 0 {
            unsafe {
                CloseHandle(h as *mut _);
            }
        }
    }
    #[test]
    fn duplicate_load_and_reacquire() {
        assert!(acquire());
        assert!(!acquire());
        release();
        assert!(acquire());
        release();
    }
}
#[cfg(windows)]
pub use windows::{acquire, release};
#[cfg(not(windows))]
pub fn acquire() -> bool {
    true
}
#[cfg(not(windows))]
pub fn release() {}
pub struct Lease(());
impl Lease {
    pub fn claim() -> Option<Self> {
        acquire().then(|| Self(()))
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        release();
    }
}
pub fn wingvin() -> bool {
    #[cfg(unified)]
    return crate::wingvin::selected();
    #[cfg(not(unified))]
    cfg!(wingvin)
}
pub fn vodka() -> bool {
    #[cfg(unified)]
    return crate::standalone::active();
    #[cfg(not(unified))]
    false
}
pub fn name() -> &'static str {
    if wingvin() {
        "WingVIn"
    } else if vodka() {
        "VODKA"
    } else if crate::vicehook::active() {
        "ViceHook"
    } else {
        "Larp"
    }
}
pub fn custom_hud() -> bool {
    wingvin() || vodka() || crate::vicehook::active()
}
pub fn script_filter() -> bool {
    !custom_hud()
}
/// The character a key types on a US layout, or a control character for
/// Enter, Backspace, Escape and Tab. Enough for addresses, codes and names.
pub fn char_of(vk: u32, shift: bool) -> Option<char> {
    const SHIFTED_DIGITS: &[u8; 10] = b")!@#$%^&*(";
    let c = match vk {
        0x08 => '\u{8}',
        0x09 => '\t',
        0x0D => '\r',
        0x1B => '\u{1b}',
        0x20 => ' ',
        0x30..=0x39 if shift => SHIFTED_DIGITS[(vk - 0x30) as usize] as char,
        0x30..=0x39 => char::from(b'0' + (vk - 0x30) as u8),
        0x41..=0x5A if shift => char::from(b'A' + (vk - 0x41) as u8),
        0x41..=0x5A => char::from(b'a' + (vk - 0x41) as u8),
        0x60..=0x69 => char::from(b'0' + (vk - 0x60) as u8),
        0x6E => '.',
        0x6D => '-',
        0xBA => {
            if shift {
                ':'
            } else {
                ';'
            }
        }
        0xBB => {
            if shift {
                '+'
            } else {
                '='
            }
        }
        0xBC => {
            if shift {
                '<'
            } else {
                ','
            }
        }
        0xBD => {
            if shift {
                '_'
            } else {
                '-'
            }
        }
        0xBE => {
            if shift {
                '>'
            } else {
                '.'
            }
        }
        0xBF => {
            if shift {
                '?'
            } else {
                '/'
            }
        }
        0xDB => {
            if shift {
                '{'
            } else {
                '['
            }
        }
        0xDD => {
            if shift {
                '}'
            } else {
                ']'
            }
        }
        _ => return None,
    };
    Some(c)
}
