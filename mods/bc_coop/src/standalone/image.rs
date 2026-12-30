//! The game in memory: which loaded module it is, and where each native's
//! handler sits in it. Nothing here is a fixed address.
//!
//! How the image is recognised and how natives name themselves was worked
//! out by ViceHook (MIT, see ATTRIBUTION.md); this is our own version of it.

use std::collections::HashMap;

use super::win;

/// A smaller module is one of the DLLs the game ships, not the game.
const GAME_AT_LEAST: usize = 64 << 20;
/// The runner maps the game under one of these names (then a hash).
const NAMES: [&str; 3] = ["larp-image-", "victory-image-", "darner-image-"];

/// The game's image.
#[derive(Clone, Copy, Debug)]
pub struct Image {
    pub base: usize,
    pub size: usize,
    /// The linker's timestamp, which names the build.
    pub build: u32,
}

#[derive(Clone, Copy, Debug)]
struct Section {
    at: u32,
    size: u32,
}

/// What is read from a PE header.
#[derive(Debug)]
struct Header {
    size: usize,
    build: u32,
    text: Option<Section>,
    /// The table of functions (exception directory).
    functions: Section,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Reads a 64-bit PE header from the image's first bytes.
fn header(b: &[u8]) -> Option<Header> {
    if b.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(b, 0x3c)? as usize;
    if b.get(pe..pe + 4)? != b"PE\0\0" || u16_at(b, pe + 24)? != 0x20b {
        return None;
    }
    let sections = usize::from(u16_at(b, pe + 6)?);
    let first = pe + 24 + usize::from(u16_at(b, pe + 20)?);
    let text = (0..sections)
        .map(|i| first + i * 40)
        .find(|&s| b.get(s..s + 6) == Some(b".text\0"));
    Some(Header {
        size: u32_at(b, pe + 24 + 56)? as usize,
        build: u32_at(b, pe + 8)?,
        text: text.and_then(|s| {
            Some(Section {
                at: u32_at(b, s + 12)?,
                size: u32_at(b, s + 8)?,
            })
        }),
        functions: Section {
            at: u32_at(b, pe + 24 + 112 + 24)?,
            size: u32_at(b, pe + 24 + 112 + 28)?,
        },
    })
}

fn header_of(base: usize) -> Option<Header> {
    const FIRST_PAGE: usize = 0x1000;
    if !win::readable(base, FIRST_PAGE) {
        return None;
    }
    // SAFETY: checked readable; a loaded module's header page stays mapped.
    header(unsafe { std::slice::from_raw_parts(base as *const u8, FIRST_PAGE) })
}

/// The game's image, once the runner has mapped it.
pub fn find() -> Option<Image> {
    win::modules()
        .into_iter()
        .filter(|&m| {
            let name = win::module_path(m)
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
            name.is_some_and(|n| NAMES.iter().any(|p| n.starts_with(p)))
        })
        .filter_map(|m| {
            header_of(m as usize).map(|h| Image {
                base: m as usize,
                size: h.size,
                build: h.build,
            })
        })
        .filter(|i| i.size >= GAME_AT_LEAST)
        .max_by_key(|i| i.size)
}

/// Whether all of `len` bytes at `at` can be read now.
fn all_readable(at: usize, len: usize) -> bool {
    const PAGE: usize = 0x1000;
    (at..at + len)
        .step_by(PAGE)
        .chain(Some(at + len - 1))
        .all(|p| win::readable(p, 1))
}

/// The handlers of the mapped game, by native id; none while it is still
/// being mapped.
pub fn natives(image: &Image) -> HashMap<u64, usize> {
    let part = |s: Section| {
        let (at, len) = (s.at as usize, s.size as usize);
        if len == 0 || at + len > image.size || !all_readable(image.base + at, len) {
            return None;
        }
        // SAFETY: a section of the mapped image, inside its size and
        // readable. The game's code is written only by hooks, five bytes at
        // a function's start.
        Some(unsafe { std::slice::from_raw_parts((image.base + at) as *const u8, len) })
    };
    let found = header_of(image.base).and_then(|h| {
        let text = h.text?;
        Some(scan(part(text)?, text.at, part(h.functions)?))
    });
    found
        .unwrap_or_default()
        .into_iter()
        .map(|(id, at)| (id, image.base + at as usize))
        .collect()
}

/// Finds native handlers: each starts by looking at its argument count
/// (`cmp dword [rcx+10h], 0`) and, for a negative one, jumps to code that
/// loads the native's own 64-bit id. `text` starts at `text_at` in the
/// image; `functions` is its table of functions. An id found twice is left
/// out. Gives each handler's place in the image.
pub fn scan(text: &[u8], text_at: u32, functions: &[u8]) -> HashMap<u64, u32> {
    const COUNT_CHECK: [u8; 4] = [0x83, 0x79, 0x10, 0x00];
    /// How far into a handler the check is looked for.
    const WITHIN: usize = 0x50;
    let mut found: HashMap<u64, Option<u32>> = HashMap::new();
    for f in functions.as_chunks::<12>().0 {
        let word = |i: usize| u32::from_le_bytes([f[i], f[i + 1], f[i + 2], f[i + 3]]);
        let (begin, end) = (word(0), word(4));
        if begin < text_at || end <= begin {
            continue;
        }
        let (at, len) = ((begin - text_at) as usize, (end - begin) as usize);
        let Some(code) = text.get(at..at + len.min(WITHIN)) else {
            continue;
        };
        let Some(check) = code.windows(4).position(|w| w == COUNT_CHECK) else {
            continue;
        };
        let Some(cold) = negative_jump(text, at + check + 4, at + len) else {
            continue;
        };
        if let Some(id) = loaded_id(text, cold) {
            found
                .entry(id)
                .and_modify(|v| *v = None)
                .or_insert(Some(begin));
        }
    }
    found
        .into_iter()
        .filter_map(|(id, at)| Some((id, at?)))
        .collect()
}

/// Where the first `js` in the bytes just after `from` goes.
fn negative_jump(text: &[u8], from: usize, end: usize) -> Option<usize> {
    const WITHIN: usize = 16;
    for k in from..(from + WITHIN).min(end) {
        let next = |len: usize, by: i64| usize::try_from((k + len) as i64 + by).ok();
        match *text.get(k)? {
            0x78 => return next(2, i64::from(*text.get(k + 1)? as i8)),
            0x0f if *text.get(k + 1)? == 0x88 => {
                return next(
                    6,
                    i64::from(i32::from_le_bytes(text.get(k + 2..k + 6)?.try_into().ok()?)),
                );
            }
            _ => {}
        }
    }
    None
}

/// The first `mov r64, imm64` within 14 bytes of `at`.
fn loaded_id(text: &[u8], at: usize) -> Option<u64> {
    let code = text.get(at..at + 24)?;
    let k = (0..14)
        .find(|&k| matches!(code[k], 0x48 | 0x49) && (0xb8..=0xbf).contains(&code[k + 1]))?;
    Some(u64::from_le_bytes(code[k + 2..k + 10].try_into().ok()?))
}

/// Modules of anti-cheats: with one in the process the mod does nothing. It
/// is for offline story mode only.
const ANTI_CHEATS: [&str; 5] = [
    "BEClient_x64.dll",
    "BEClient.dll",
    "EasyAntiCheat_EOS.dll",
    "EasyAntiCheat_x64.dll",
    "EasyAntiCheat.dll",
];

pub fn anti_cheat() -> Option<&'static str> {
    ANTI_CHEATS.into_iter().find(|n| !win::module(n).is_null())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The game's image laid out as in memory, from the copy the runner
    /// caches: set `BC_COOP_IMAGE` to its path. `None` without one.
    pub fn cached_image() -> Option<Vec<u8>> {
        let file =
            std::fs::read(std::env::var_os("BC_COOP_IMAGE")?).expect("BC_COOP_IMAGE is readable");
        let h = header(&file).expect("BC_COOP_IMAGE is a PE image");
        let pe = u32_at(&file, 0x3c).unwrap() as usize;
        let first = pe + 24 + usize::from(u16_at(&file, pe + 20).unwrap());
        let mut image = vec![0u8; h.size];
        for i in 0..usize::from(u16_at(&file, pe + 6).unwrap()) {
            let s = |o: usize| u32_at(&file, first + i * 40 + o).unwrap() as usize;
            let (at, len, raw) = (s(12), s(16).min(h.size - s(12)), s(20));
            image[at..at + len].copy_from_slice(&file[raw..raw + len]);
        }
        image[..0x1000].copy_from_slice(&file[..0x1000]);
        Some(image)
    }

    /// A made-up handler: pushes, the check, a `js`, and the id it loads.
    fn handler(id: u64) -> Vec<u8> {
        let mut c = vec![
            0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xce, 0x78,
            0x03, 0x90, 0x90, 0xc3,
        ];
        c.extend([0x48, 0xb9]);
        c.extend(id.to_le_bytes());
        c.resize(0x40, 0xcc);
        c
    }

    fn table(rows: &[[u32; 3]]) -> Vec<u8> {
        rows.iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    #[test]
    fn handlers_are_found_by_the_id_they_load() {
        let mut text = vec![0xcc; 0x40];
        for id in [0x1111_2222_3333_4444u64, 0x5555, 0x5555] {
            text.extend(handler(id));
        }
        let functions = table(&[
            [0x1000, 0x1040, 0],
            [0x1040, 0x1080, 0],
            [0x1080, 0x10c0, 0],
            [0x10c0, 0x1100, 0],
        ]);
        let found = scan(&text, 0x1000, &functions);
        assert_eq!(
            found,
            HashMap::from([(0x1111_2222_3333_4444, 0x1040)]),
            "an id found twice is left out"
        );
    }

    #[test]
    fn broken_tables_find_nothing() {
        let functions = table(&[
            [5, 1, 0],
            [0x1000, 0xffff_ffff, 0],
            [0xffff_fff0, 0xffff_ffff, 0],
        ]);
        assert!(scan(&[], 0x1000, &functions).is_empty());
        let _ = scan(&handler(1), 0x1000, &functions);
        assert!(header(b"MZ").is_none());
        assert!(header(&[0; 0x1000]).is_none());
    }

    /// Against the real game (see [`cached_image`]).
    #[test]
    #[ignore = "requires a local game fixture supplied via BC_COOP_IMAGE"]
    fn the_games_own_natives_are_found() {
        let Some(image) = cached_image() else { return };
        let h = header(&image).unwrap();
        let text = h.text.unwrap();
        let part = |s: Section| &image[s.at as usize..(s.at + s.size) as usize];
        let found = scan(part(text), text.at, part(h.functions));
        println!("build {}: {} natives", h.build, found.len());
        assert!(found.len() > 6000);
        assert!(found.contains_key(&crate::wardrobe::EQUIP));
        for id in [crate::car_style::ADD, crate::car_style::REMOVE] {
            assert!(found.contains_key(&id));
        }
        for id in super::super::run::NEEDED {
            assert!(found.contains_key(&id), "{id:016x}");
        }
        let missing: Vec<_> = crate::world::NATIVES
            .iter()
            .copied()
            .filter(|(_, id)| !found.contains_key(id))
            .collect();
        assert!(missing.is_empty(), "not in this build: {missing:x?}");
        // Every one of them can be hooked.
        let refused = found
            .values()
            .filter(|&&at| {
                super::super::detour::steal(&image[at as usize..at as usize + 32]).is_none()
            })
            .count();
        assert_eq!(refused, 0);
    }
}
