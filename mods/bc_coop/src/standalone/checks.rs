//! Looks at the game's own state before a native is asked something that
//! would freeze or end the game.

use super::{game_base, win};

/// `GET_DOOR_FROM_ENTITY`'s body in the game build this was read from: it
/// names the four functions below by their distance, so the same bytes at the
/// same place mean the same build.
const DOOR_OF_AT: usize = 0x3ce_29f0;
const DOOR_OF: [u8; 122] = [
    0x56, 0x48, 0x83, 0xec, 0x50, 0x48, 0x8b, 0x01, 0x48, 0x8b, 0x49, 0x08, 0x48, 0x89, 0x44, 0x24,
    0x20, 0x48, 0x89, 0x4c, 0x24, 0x28, 0x48, 0x85, 0xc0, 0x74, 0x54, 0x48, 0x8d, 0x4c, 0x24, 0x20,
    0xe8, 0xbb, 0x91, 0x65, 0xfd, 0x48, 0x85, 0xc0, 0x74, 0x45, 0x48, 0x8d, 0x74, 0x24, 0x20, 0x48,
    0x89, 0xc1, 0x48, 0x89, 0xf2, 0xe8, 0x46, 0x82, 0x5e, 0x01, 0xc5, 0xf8, 0x28, 0x06, 0x48, 0x8d,
    0x74, 0x24, 0x38, 0x48, 0x8d, 0x4c, 0x24, 0x40, 0x48, 0x89, 0xf2, 0xc5, 0xf8, 0x29, 0x01, 0xe8,
    0x2c, 0x2c, 0x65, 0x01, 0x48, 0x8b, 0x36, 0x48, 0x89, 0xf1, 0xe8, 0xc1, 0xc3, 0x67, 0xfd, 0xf6,
    0x40, 0x22, 0x02, 0x75, 0x0c, 0x48, 0x89, 0xf1, 0xe8, 0xd3, 0x7b, 0xae, 0xfd, 0xeb, 0x02, 0x31,
    0xf6, 0x48, 0x89, 0xf0, 0x48, 0x83, 0xc4, 0x50, 0x5e, 0xc3,
];

/// Whether `GET_DOOR_FROM_ENTITY` can be asked about `entity`: it reads what
/// it knows of the entity's place in the map without looking whether there is
/// any, and faults with the lock every native takes held, which freezes the
/// game (docs/game-map-notes.md). This walks the same steps, each of which
/// takes only its own short lock, and looks. `None`: another game build.
pub fn door_can_be_asked(entity: larp_mod_api::Guid) -> Option<bool> {
    #[repr(C, align(16))]
    struct Id([u64; 2]);
    static SAME: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let base = game_base()?;
    let at = base + DOOR_OF_AT;
    // SAFETY: checked readable first.
    let same = || {
        win::readable(at, DOOR_OF.len())
            && unsafe { std::ptr::read_unaligned(at as *const [u8; 122]) } == DOOR_OF
    };
    if !*SAME.get_or_init(same) {
        return None;
    }
    // SAFETY: the build is the one these were read from; they are called as
    // the native calls them, on the thread natives are called from.
    unsafe {
        let entity_of: extern "C" fn(*const Id) -> usize = std::mem::transmute(base + 0x133_bbd0);
        let map_id: extern "C" fn(usize, *mut Id) -> usize = std::mem::transmute(base + 0x52c_ac70);
        let short_id: extern "C" fn(*const Id, *mut u64) -> usize =
            std::mem::transmute(base + 0x533_5670);
        let known: extern "C" fn(u64) -> usize = std::mem::transmute(base + 0x135_ee10);
        let guid = Id([entity.low, entity.high]);
        if entity.low == 0 {
            return Some(false);
        }
        let door = entity_of(&guid);
        if door == 0 {
            return Some(false);
        }
        let mut id = Id([0; 2]);
        map_id(door, &mut id);
        let mut short = 0u64;
        short_id(&id, &mut short);
        Some(short != 0 && known(short) != 0)
    }
}

/// Where the game takes a script's hold on an entity from its pool (the pool's
/// address, how a slot is taken and what an empty pool looks like), in the
/// game build this was read from.
const HOLD_AT: usize = 0xd3_bb32;
const HOLD: [u8; 61] = [
    0x48, 0x8b, 0x0d, 0x67, 0xc9, 0xbb, 0x08, 0x49, 0xb8, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff,
    0xff, 0x48, 0x8b, 0x41, 0x20, 0x3d, 0xfe, 0xff, 0xff, 0x00, 0x0f, 0x84, 0x9d, 0x00, 0x00, 0x00,
    0x4c, 0x8b, 0x59, 0x28, 0x41, 0x89, 0xc1, 0x49, 0x89, 0xc2, 0x89, 0xc2, 0x4d, 0x21, 0xc2, 0x47,
    0x8b, 0x1c, 0x8b, 0x41, 0x81, 0xe3, 0xff, 0xff, 0xff, 0x00, 0x4d, 0x09, 0xd3,
];
const HOLDS_AT: usize = 0x98f_84a0;
const NO_SLOT: u32 = 0xff_fffe;

/// How many holds on entities are free, counted up to `most`. Listing what is
/// near a point takes one for each thing found, and the game ends itself when
/// none is left (docs/game-map-notes.md). `None`: another game build.
pub fn free_holds(most: usize) -> Option<usize> {
    static SAME: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let base = game_base()?;
    let at = base + HOLD_AT;
    // SAFETY: checked readable first.
    let same = || {
        win::readable(at, HOLD.len())
            && unsafe { std::ptr::read_unaligned(at as *const [u8; HOLD.len()]) } == HOLD
    };
    if !*SAME.get_or_init(same) {
        return None;
    }
    // SAFETY: the build is the one this was read from. The free slots are a
    // chain of numbers in one array that lives as long as the game; another
    // thread taking one meanwhile only makes the count a little wrong.
    unsafe {
        let pool = std::ptr::read_volatile((base + HOLDS_AT) as *const usize);
        if pool == 0 {
            return None;
        }
        let next = std::ptr::read_volatile((pool + 0x28) as *const usize) as *const u32;
        let mut slot = std::ptr::read_volatile((pool + 0x20) as *const u32) & 0xff_ffff;
        let mut free = 0;
        while free < most && slot < NO_SLOT {
            free += 1;
            slot = std::ptr::read_volatile(next.add(slot as usize)) & 0xff_ffff;
        }
        Some(free)
    }
}
