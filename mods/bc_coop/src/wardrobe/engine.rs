//! Selected wardrobe operations adapted from ViceHook peddress.cpp and patterns.cpp
//! (8de01f3, Ethan Aldrich, MIT, see ATTRIBUTION.md). Game build 1.0.2.1 only.
//! Called synchronously from the loader script callback. Never keep entity pointers
//! across frames. Read game-owned records through checked copies.
use super::Key;
use crate::game_image::*;
use larp_mod_api::Guid;
const ENTITY_REF: usize = 0x526e340;
const METAPED: usize = 0xfe83b0;
const METAPED_REMOVE_ITEM: usize = 0x19e50c0;
const ITEM_KEY: usize = 0x1a67930;
const ASSET_RESIDENT: usize = 0x19e4dd0;
const ASSET_REQUEST: usize = 0x7a0e80;
const CHECKS: &[(usize, &str)] = &[
    (
        ENTITY_REF,
        "56 48 83 EC 20 E8 ? ? ? ? 48 85 C0 74 1E 48 89 C6 48 8B 00 BA 59 16 82 94 48 89 F1 FF 50 08 84 C0 74 09 48 89 F0",
    ),
    (
        METAPED,
        "89 C8 25 00 00 3E 00 3D 00 00 06 00 75 34 81 E1 FF FF 01 00 0F AF 0D ? ? ? ? 48 8B 05 ? ? ? ? 83 C1 07 0F B7 04 48 48 3D FF FF 00 00 74 11 48 8B 0D ? ? ? ? 48 0F AF 41 78 48 03 41 70 C3 31 C0 C3 CC CC CC CC CC CC CC CC CC CC CC 56",
    ),
    (
        METAPED_REMOVE_ITEM,
        "56 57 55 53 48 83 EC 28 44 89 C3 89 D6 89 CD E8 ? ? ? ? 48 85 C0 74 23 89 E9 48 89 C7",
    ),
    (
        ITEM_KEY,
        "56 57 55 53 48 83 EC 28 44 89 C0 44 89 C5 89 11 44 89 49 04 66 C7 41 09 00 03 48 89 CE C6 41 0B FF",
    ),
    (
        ASSET_RESIDENT,
        "56 57 48 83 EC 28 48 89 CE 48 8D 7C 24 20 48 89 F9 48 89 F2 E8 ? ? ? ? 8A 56 0A",
    ),
    (
        ASSET_REQUEST,
        "56 57 48 83 EC 78 4C 89 C8 4C 8B 8C 24 B8 00 00 00 48 89 CF 48 8B 8C 24 B0 00 00 00 48 89 D6 48 8D 54 24 50 C4 C1 7C 10 01",
    ),
];
#[derive(Clone, Copy)]
pub(super) struct Engine(usize);
#[repr(C, align(16))]
struct Aligned([u8; 16]);
impl Aligned {
    fn new(k: Key) -> Self {
        let mut a = Self([0; 16]);
        a.0[..12].copy_from_slice(&k);
        a
    }
}
struct Look {
    ped: usize,
    ecs: u32,
    meta: usize,
}
impl Engine {
    pub(super) fn checked(base: usize) -> Option<Self> {
        verified(base, CHECKS).then_some(Self(base))
    }
    fn look(self, ped: Guid) -> Option<Look> {
        if !ped.is_some() {
            return None;
        }
        // SAFETY: the build and entry signatures were verified at startup. These
        // functions borrow the GUID only for this call and run on the game thread.
        let (resolve, component): (
            unsafe extern "C" fn(*const Guid) -> usize,
            unsafe extern "C" fn(u32) -> usize,
        ) = unsafe {
            (
                std::mem::transmute(self.0 + ENTITY_REF),
                std::mem::transmute(self.0 + METAPED),
            )
        };
        let ped = unsafe { resolve(&ped) };
        if !(0x10000..0x8000_0000_0000).contains(&ped) {
            return None;
        }
        let ecs = u32::from_le_bytes(read(ped + 0x9c)?);
        if ecs == 0 {
            return None;
        }
        let meta = unsafe { component(ecs) };
        (0x10000..0x8000_0000_0000)
            .contains(&meta)
            .then_some(Look { ped, ecs, meta })
    }
    fn build(self, ped: usize, item: u32, pack: u32) -> Option<Key> {
        let model = ptr(ped + 0x20)?;
        let body = u32::from_le_bytes(read(model + 0x264)?);
        let mut key = Aligned([0; 16]);
        // SAFETY: verified key builder ABI, aligned output, scalar inputs.
        unsafe {
            let build: unsafe extern "C" fn(*mut u8, u32, u32, u32) =
                std::mem::transmute(self.0 + ITEM_KEY);
            build(
                key.0.as_mut_ptr(),
                item,
                u32::from(body != 0 && body != 0xf6a70676),
                pack,
            );
        }
        key.0[10] = 15;
        let k: Key = key.0[..12].try_into().ok()?;
        (super::item(&k) == item && k[11] == 255).then_some(k)
    }
    pub(super) fn accepts(self, ped: Guid, k: Key) -> bool {
        let Some(l) = self.look(ped) else {
            return false;
        };
        let pack = word(&k, 4).unwrap();
        self.build(l.ped, super::item(&k), pack) == Some(k)
    }
    pub(super) fn worn(self, ped: Guid) -> Option<Vec<Key>> {
        let l = self.look(ped)?;
        self.read_look(l)
    }
    fn read_look(self, l: Look) -> Option<Vec<Key>> {
        let n = u32::from_le_bytes(read(l.meta + 0x160)?) as usize;
        if n > 512 {
            return None;
        }
        let mut keys = Vec::with_capacity(n.min(64));
        for i in 0..n {
            let block = ptr(l.meta + 0x168 + (i / 3) * 8)?;
            let entry = block + (i % 3) * 0x28;
            let def = ptr(entry)?;
            let id = u32::from_le_bytes(read(def + 0x50)?);
            if id == 0 {
                continue;
            }
            let raw = usize::from_le_bytes(read(entry + 8)?);
            let record = if raw >= 0x10000 {
                Some(read::<44>(raw)?)
            } else {
                None
            };
            let key = record.as_ref().and_then(|v| record_key(v, id)).or_else(|| {
                self.build(
                    l.ped,
                    id,
                    record.as_ref().and_then(|v| word(v, 4)).unwrap_or(0),
                )
            });
            if let Some(k) = key {
                keys.push(k)
            }
        }
        if n > 0 && keys.is_empty() {
            return None;
        }
        keys.sort_unstable();
        keys.dedup();
        if keys.len() > 64 {
            return None;
        }
        Some(keys)
    }
    pub(super) fn resident(self, key: Key) -> bool {
        // SAFETY: verified streaming ABI, zero-padded aligned input.
        unsafe {
            let check: unsafe extern "C" fn(*const u8) -> u8 =
                std::mem::transmute(self.0 + ASSET_RESIDENT);
            check(Aligned::new(key).0.as_ptr()) != 0
        }
    }
    pub(super) fn request(self, key: Key) -> bool {
        let k = Aligned::new(key);
        let mut out = Aligned([0; 16]);
        let pos = Aligned([0; 16]);
        #[repr(C, align(16))]
        struct Delegate([u8; 32]);
        let empty = [Delegate([0; 32]), Delegate([0; 32])];
        // SAFETY: verified streaming ABI. The engine copies the two empty
        // delegates. No pointer into B&C is retained as a callback.
        unsafe {
            let request: unsafe extern "C" fn(
                *mut u8,
                *const u8,
                u32,
                *const f32,
                *const Delegate,
                *const Delegate,
            ) -> *mut u8 = std::mem::transmute(self.0 + ASSET_REQUEST);
            request(
                out.0.as_mut_ptr(),
                k.0.as_ptr(),
                0,
                pos.0.as_ptr().cast(),
                &empty[0],
                &empty[1],
            );
        }
        out.0[..12] == key
    }
    pub(super) fn remove(self, ped: Guid, id: u32) -> bool {
        let Some(l) = self.look(ped) else {
            return false;
        };
        // SAFETY: verified removal ABI. The caller checked ownership and identity.
        unsafe {
            let remove: unsafe extern "C" fn(u32, u32, u32) =
                std::mem::transmute(self.0 + METAPED_REMOVE_ITEM);
            remove(l.ecs, id, 0);
        }
        true
    }
}
fn record_key(record: &[u8; 44], id: u32) -> Option<Key> {
    (0..=32).step_by(4).find_map(|i| {
        let key: Key = record[i..i + 12].try_into().ok()?;
        (super::item(&key) == id && key[11] == 255).then_some(key)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multiple_blocks_use_real_record_layout_and_fail_closed() {
        let mut meta = [0usize; 50];
        let mut blocks = [[0usize; 15]; 2];
        let mut defs = [[0u32; 22]; 4];
        let mut records = [[0u8; 44]; 4];
        meta[0x160 / 8] = 4;
        for i in 0..4 {
            let item = (4 - i) as u8;
            defs[i][20] = item as u32;
            records[i][0] = item;
            records[i][11] = 255;
            blocks[i / 3][(i % 3) * 5] = defs[i].as_ptr() as usize;
            blocks[i / 3][(i % 3) * 5 + 1] = records[i].as_ptr() as usize;
            meta[0x168 / 8 + i / 3] = blocks[i / 3].as_ptr() as usize;
        }
        let look = |m: &[usize]| Look {
            ped: 0,
            ecs: 1,
            meta: m.as_ptr() as usize,
        };
        // No engine calls. Each fake record supplies its key directly.
        let keys = Engine(0).read_look(look(&meta)).unwrap();
        assert_eq!(keys.iter().map(|k| k[0]).collect::<Vec<_>>(), [1, 2, 3, 4]);
        meta[0x168 / 8 + 1] = 0;
        assert!(Engine(0).read_look(look(&meta)).is_none());
        meta[0x160 / 8] = 513;
        assert!(Engine(0).read_look(look(&meta)).is_none());
        std::hint::black_box((defs, records, blocks));
    }
    #[test]
    fn record_bounds_and_key_shape() {
        let mut r = [0u8; 44];
        r[32] = 41;
        assert_eq!(record_key(&r, 41), None);
        r[43] = 255;
        assert_eq!(record_key(&r, 42), None);
        assert_eq!(record_key(&r, 41).unwrap(), r[32..]);
        assert!(matches(&[42, 4, 0], "2A ? 00"));
        assert!(!matches(&[42, 4, 0], "2A ? 01"));
        assert!(!matches(&[42, 4], "2A ? ?"));
        assert!(read::<12>(0).is_none());
        assert!(read::<12>(usize::MAX).is_none());
        assert!(!header(&[0; 4096]));
    }
    #[test]
    #[ignore = "requires BC_COOP_IMAGE, read-only offline fixture"]
    fn supported_image() {
        let mut file = std::fs::read(std::env::var_os("BC_COOP_IMAGE").unwrap()).unwrap();
        assert!(header(&file));
        let pe = word(&file, 60).unwrap() as usize;
        let text = pe + 264;
        assert_eq!(&file[text..text + 5], b".text");
        for &(offset, pattern) in CHECKS {
            let at = offset - word(&file, text + 12).unwrap() as usize
                + word(&file, text + 20).unwrap() as usize;
            assert!(matches(&file[at..], pattern));
            file[at] ^= 1;
            assert!(!matches(&file[at..], pattern));
        }
        file[pe + 8] ^= 1;
        assert!(!header(&file));
    }
}
