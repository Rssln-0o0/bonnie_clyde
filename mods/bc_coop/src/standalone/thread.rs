//! What the game keeps for each of its threads, and the lock all its
//! natives and its UI take.
//!
//! Each place is one of the game build this was read from; the code there is
//! looked at before it is used, so on another build there is nothing here.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::game_base;
use super::win::readable;

/// A number of the game's memory, when it can be read.
pub fn read<T: Copy>(at: usize) -> Option<T> {
    // SAFETY: checked readable; used for plain numbers only.
    (at > 0x1_0000 && readable(at, size_of::<T>()))
        .then(|| unsafe { std::ptr::read_unaligned(at as *const T) })
}

/// Whether the code at `at` starts with `want`.
pub fn starts_with(at: usize, want: &[u8]) -> bool {
    // SAFETY: checked readable.
    readable(at, want.len())
        && unsafe { std::slice::from_raw_parts(at as *const u8, want.len()) } == want
}

/// Where the lock's take reads the thread's TLS array: `mov rax, gs:[58h]`
/// in the game's file. A runner that maps the game itself changes that read
/// for a call to a helper, which returns the array plus its slot's offset.
const TLS_READ_AT: usize = 0x4B52;
/// `mov rax, gs:[58h]`.
const TLS_READ: [u8; 9] = [0x65, 0x48, 0x8b, 0x04, 0x25, 0x58, 0, 0, 0];
/// In the block: the allocator in use, set only on threads of the game that
/// run scripts.
const ALLOCATOR_AT: usize = 0x1470;
/// This thread's id for the lock (the upper half of the number here).
const LOCK_ID_AT: usize = 0x1450;

/// The offset of the game's slot in the TLS array.
fn slot() -> Option<usize> {
    static SLOT: AtomicUsize = AtomicUsize::new(usize::MAX);
    let known = SLOT.load(Ordering::Relaxed);
    if known != usize::MAX {
        return Some(known);
    }
    let at = game_base()? + TLS_READ_AT;
    let code: [u8; 9] = read(at)?;
    let found = if code == TLS_READ {
        0
    } else if code[0] == 0xe8 {
        let by = i32::from_le_bytes(code[1..5].try_into().ok()?);
        let helper: [u8; 17] = read((at + 5).wrapping_add_signed(by as isize))?;
        // That read, then lea rax, [rax + slot]; ret.
        if helper[..9] != TLS_READ || helper[9..12] != [0x48, 0x8d, 0x80] || helper[16] != 0xc3 {
            return None;
        }
        u32::from_le_bytes(helper[12..16].try_into().ok()?) as usize
    } else {
        return None;
    };
    SLOT.store(found, Ordering::Relaxed);
    Some(found)
}

/// The game's own block of this thread, if it has one.
pub fn block() -> Option<usize> {
    let array: usize;
    // SAFETY: the TEB's ThreadLocalStoragePointer, always there to read.
    unsafe {
        std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly, preserves_flags))
    };
    let block: usize = read(array.checked_add(slot()?)?)?;
    (block != 0 && readable(block, ALLOCATOR_AT + 0x10)).then_some(block)
}

type OneFn = extern "C" fn(usize);

/// The lock every native takes, which is the UI's too: when one faults
/// halfway, it stays held and no script runs again.
#[derive(Clone, Copy)]
pub struct GameLock {
    at: usize,
    release: OneFn,
}

const LOCK_AT: usize = 0x0AAD_44E0;
const TAKE_AT: usize = 0x0000_4B40;
const TAKE: [u8; 12] = [
    0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28,
];
const RELEASE_AT: usize = 0x04D9_DAB0;
const RELEASE: [u8; 8] = [0x48, 0x8B, 0x01, 0xFF, 0x49, 0x10, 0x75, 0x2A];

/// It, when this build is the one it was read from.
pub fn game_lock() -> Option<GameLock> {
    let base = game_base()?;
    let known = starts_with(base + TAKE_AT, &TAKE)
        && starts_with(base + RELEASE_AT, &RELEASE)
        && readable(base + LOCK_AT, 0x20);
    // SAFETY: the game's own take and release, their bytes just checked.
    known.then(|| unsafe {
        GameLock {
            at: base + LOCK_AT,
            release: std::mem::transmute::<usize, OneFn>(base + RELEASE_AT),
        }
    })
}

impl GameLock {
    /// How many times this thread holds it.
    pub fn held(&self) -> u32 {
        /// The count, after the lock's word (its upper half: who holds it).
        const COUNT_AT: usize = 0x10;
        let Some(me) = block()
            .and_then(|b| read::<u64>(b + LOCK_ID_AT))
            .map(|v| (v >> 32) as u32)
        else {
            return 0;
        };
        // SAFETY: checked readable when it was found.
        unsafe {
            let word = std::ptr::read_volatile(self.at as *const u64);
            if (word >> 32) as u32 == me && me != u32::MAX {
                std::ptr::read_volatile((self.at + COUNT_AT) as *const u32)
            } else {
                0
            }
        }
    }

    /// Gives it back once. Only while this thread holds it.
    pub fn release(&self) {
        (self.release)(self.at);
    }

    /// Gives back what was taken past `keep` times. Whether there was any.
    pub fn back_to(&self, keep: u32) -> bool {
        const AT_MOST: usize = 64;
        (0..AT_MOST)
            .take_while(|_| self.held() > keep)
            .map(|_| self.release())
            .count()
            > 0
    }
}
