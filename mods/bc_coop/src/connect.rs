//! Only numeric IPv4 endpoints are copied or stored. No session codes.
use coop_net::DEFAULT_PORT;
use std::net::{Ipv4Addr, SocketAddrV4};

pub(crate) fn endpoint(text: &str) -> Option<SocketAddrV4> {
    let text = text.trim();
    let addr = text.parse::<SocketAddrV4>().ok().or_else(|| {
        text.parse::<Ipv4Addr>()
            .ok()
            .map(|ip| SocketAddrV4::new(ip, DEFAULT_PORT))
    })?;
    let ip = addr.ip();
    (addr.port() != 0 && !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast())
        .then_some(addr)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct History(pub Vec<(SocketAddrV4, bool)>);

impl History {
    pub fn remember(&mut self, addr: SocketAddrV4, punch: bool) {
        self.0.retain(|item| *item != (addr, punch));
        self.0.insert(0, (addr, punch));
        self.0.truncate(5);
    }
    pub fn decode(raw: &str) -> Self {
        let mut history = Self::default();
        for row in raw.split(',').take(5).collect::<Vec<_>>().into_iter().rev() {
            let Some((mode, text)) = row.split_once('/') else {
                continue;
            };
            if matches!(mode, "d" | "p")
                && let Some(addr) = endpoint(text)
            {
                history.remember(addr, mode == "p");
            }
        }
        history
    }
    pub fn encode(&self) -> String {
        self.0
            .iter()
            .map(|(a, p)| format!("{}/{a}", if *p { "p" } else { "d" }))
            .collect::<Vec<_>>()
            .join(",")
    }
}

#[cfg(windows)]
mod clipboard {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    const UNICODE: u32 = 13;
    const BUSY: &str = "Clipboard busy. Try again.";
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(owner: Handle) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn GetClipboardData(format: u32) -> Handle;
        fn SetClipboardData(format: u32, data: Handle) -> Handle;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, size: usize) -> Handle;
        fn GlobalFree(h: Handle) -> Handle;
        fn GlobalLock(h: Handle) -> Handle;
        fn GlobalUnlock(h: Handle) -> i32;
        fn GlobalSize(h: Handle) -> usize;
    }
    struct Open;
    impl Drop for Open {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }
    fn open() -> Result<Open, &'static str> {
        let owner = crate::vicehook::game_foreground().ok_or("Focus the game first")?;
        // SAFETY: use the foreground window only when owned by our process.
        if unsafe { OpenClipboard(owner) } == 0 {
            Err(BUSY)
        } else {
            Ok(Open)
        }
    }
    pub fn read() -> Result<String, &'static str> {
        let _guard = open()?;
        let bad = "Copy one IPv4 address, optionally with port";
        // SAFETY: only lock Unicode text while the clipboard is open. Bound
        // reads by the actual allocation and copy before unlocking.
        unsafe {
            if IsClipboardFormatAvailable(UNICODE) == 0 {
                return Err(bad);
            }
            let h = GetClipboardData(UNICODE);
            if h.is_null() {
                return Err(bad);
            }
            let len = (GlobalSize(h) / 2).min(82);
            if len == 0 {
                return Err(bad);
            }
            let ptr = GlobalLock(h).cast::<u16>();
            if ptr.is_null() {
                return Err(BUSY);
            }
            let data = std::slice::from_raw_parts(ptr, len);
            let text = data
                .iter()
                .position(|c| *c == 0)
                .and_then(|i| String::from_utf16(&data[..i]).ok());
            GlobalUnlock(h);
            text.and_then(|t| super::endpoint(&t))
                .map(|a| a.to_string())
                .ok_or(bad)
        }
    }
    pub fn copy(addr: std::net::SocketAddrV4) -> Result<(), &'static str> {
        let text: Vec<u16> = addr.to_string().encode_utf16().chain([0]).collect();
        let _guard = open()?;
        // SAFETY: GMEM_MOVEABLE ownership transfers to Windows on success.
        unsafe {
            let h = GlobalAlloc(2, text.len() * 2);
            if h.is_null() {
                return Err(BUSY);
            }
            let ptr = GlobalLock(h).cast::<u16>();
            if ptr.is_null() {
                GlobalFree(h);
                return Err(BUSY);
            }
            std::ptr::copy_nonoverlapping(text.as_ptr(), ptr, text.len());
            GlobalUnlock(h);
            if EmptyClipboard() == 0 || SetClipboardData(UNICODE, h).is_null() {
                GlobalFree(h);
                return Err("Could not copy address");
            }
        }
        Ok(())
    }
}
#[cfg(not(windows))]
mod clipboard {
    pub fn read() -> Result<String, &'static str> {
        Err("Clipboard requires Windows")
    }
    pub fn copy(_: std::net::SocketAddrV4) -> Result<(), &'static str> {
        Err("Clipboard requires Windows")
    }
}
pub(crate) use clipboard::{copy, read};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses_only() {
        assert_eq!(endpoint(" 10.1.2.3\r\n").unwrap().port(), DEFAULT_PORT);
        for s in [
            "",
            "10.1.2.3:0",
            "224.1.1.1",
            "example.com",
            "10.1.2.3:8 secret",
            "1.2.3.4\n5.6.7.8",
            "::1",
        ] {
            assert!(endpoint(s).is_none());
        }
    }
    #[test]
    fn history_is_bounded_and_keeps_modes() {
        let mut h = History::default();
        for n in 1..=7 {
            h.remember(endpoint(&format!("10.0.0.{n}")).unwrap(), false);
        }
        let addr = endpoint("10.0.0.6").unwrap();
        h.remember(addr, false);
        h.remember(addr, true);
        assert_eq!(h.0.len(), 5);
        assert_eq!(h.0[0], (addr, true));
        assert_eq!(h.0[1], (addr, false));
        assert_eq!(History::decode(&h.encode()), h);
        assert!(History::decode("bad,d/private,p/1.2.3.4:0").0.is_empty());
    }
}
