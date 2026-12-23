//! Research: drawing on the phone's own screen (docs/phone-in-phone.md).
//!
//! The phone's screen is a 512x512 render target the phone script makes
//! (`N_1c97bb4b57671734(9, 9, 0x1C, ..)`) and binds to the phone prop
//! (`N_8322b5196d98c143(entity, 0, target)`). Scripts draw into an
//! entity's target by asking for its render id (`N_0966bc4a9f574fc6`, then
//! `N_05db53ce80f94ee6`), passing it to `SET_TEXT_RENDER_ID`, drawing, and
//! passing the default id (0) back.
//!
//! The first test found that `DRAW_RECT_RT(slot, ..)` draws video slot
//! `slot` (0..7: TV channels, plain colour when empty) as a rect into the
//! current render id; with the default one that is the whole screen.
//!
//! Here ViceHook's `nativeWatch` tells of the scripts' own calls to those
//! natives, so the phone hands us its prop and target; nothing is guessed.
//! The test then paints each id the game gave, in turn, with an empty
//! video slot (plain colour) through `SET_TEXT_RENDER_ID`, and the player
//! says which one lit up the phone.

use std::collections::{HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};

use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod};

use crate::debug::dlog;
use crate::vicehook;

const CREATE_TARGET: u64 = 0x1c97_bb4b_5767_1734;
const BIND_TARGET: u64 = 0x8322_b519_6d98_c143;
const RELEASE_TARGET: u64 = 0xb349_b422_3936_5cdf;
const ENTITY_TARGET_SLOT: u64 = 0x0966_bc4a_9f57_4fc6;
const ENTITY_RENDER_ID: u64 = 0x05db_53ce_80f9_4ee6;
/// `N_92c93f43e72ca7d7`: the default render id (0 in play).
pub const DEFAULT_RENDER_ID: u64 = 0x92c9_3f43_e72c_a7d7;

/// The natives watched, and what to call them in the log.
const WATCHED: [(u64, &str); 6] = [
    (CREATE_TARGET, "create target"),
    (BIND_TARGET, "bind target"),
    (RELEASE_TARGET, "release target"),
    (ENTITY_TARGET_SLOT, "entity target slot"),
    (ENTITY_RENDER_ID, "entity render id"),
    (n::SET_TEXT_RENDER_ID, "SET_TEXT_RENDER_ID"),
];

/// The natives the test calls, to check against the game at load.
pub const NATIVES: &[(&str, u64)] = &[
    ("DRAW_RECT_RT", n::DRAW_RECT_RT),
    ("SET_TEXT_RENDER_ID", n::SET_TEXT_RENDER_ID),
    ("default render id (92c93f43e72ca7d7)", DEFAULT_RENDER_ID),
    ("entity target slot (0966bc4a9f574fc6)", ENTITY_TARGET_SLOT),
    ("entity render id (05db53ce80f94ee6)", ENTITY_RENDER_ID),
    ("DOES_ENTITY_EXIST", n::DOES_ENTITY_EXIST),
    ("create target (1c97bb4b57671734)", CREATE_TARGET),
    ("bind target (8322b5196d98c143)", BIND_TARGET),
    ("release target (b349b42239365cdf)", RELEASE_TARGET),
];

/// An empty video slot: `DRAW_RECT_RT` paints it as plain colour.
const PLAIN_SLOT: i32 = 3;
/// Ids tried at most in one test.
const MOST_IDS: usize = 8;
/// Calls kept between ticks; more are dropped.
const QUEUE: usize = 512;
/// Different calls logged at most.
const MOST_LOGGED: usize = 200;

/// One call a script made to a watched native.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Seen {
    native: u64,
    args: [u64; 4],
    ret: Option<u64>,
}

static CALLS: Mutex<VecDeque<Seen>> = Mutex::new(VecDeque::new());

fn calls() -> MutexGuard<'static, VecDeque<Seen>> {
    CALLS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// ViceHook's watcher: copies the call and returns.
extern "C" fn on_call(id: u64, args: *const u64, argc: i32, ret: *const u64) {
    let mut a = [0u64; 4];
    if !args.is_null() {
        for (i, cell) in a.iter_mut().enumerate().take(argc.clamp(0, 4) as usize) {
            // SAFETY: ViceHook gives `argc` readable cells at `args`.
            *cell = unsafe { *args.add(i) };
        }
    }
    // SAFETY: a result cell when not null.
    let ret = (!ret.is_null()).then(|| unsafe { *ret });
    let mut q = calls();
    if q.len() < QUEUE {
        q.push_back(Seen { native: id, args: a, ret });
    }
}

/// The ids the game gave so far, newest kinds first.
#[derive(Default)]
pub struct Glass {
    watching: Option<bool>,
    logged: HashSet<Seen>,
    /// The entity and target of the newest bind.
    bound: Option<(Guid, i32)>,
    /// Non-default ids scripts passed to `SET_TEXT_RENDER_ID`.
    script_ids: Vec<i32>,
    /// The swap test, while it runs.
    test: Option<Swap>,
}

impl Glass {
    /// Render-target hooks are only needed after an explicit glass test request.
    fn arm(&mut self) {
        if self.watching.is_none() {
            let ok: Vec<&str> = WATCHED.iter().filter(|(id, _)| vicehook::watch_native(*id, on_call)).map(|(_, name)| *name).collect();
            dlog!(Info, "glass", "watching the scripts' render-target calls: {} of {} ({})", ok.len(), WATCHED.len(), ok.join(", "));
            self.watching = Some(!ok.is_empty());
        }
    }

    pub fn armed(&self) -> bool {
        self.watching == Some(true)
    }

    pub fn tick(&mut self, m: &Mod, phone_open: Option<bool>) {
        let seen: Vec<Seen> = calls().drain(..).collect();
        for s in seen {
            self.take(s, phone_open);
        }
        self.paint(m);
    }

    fn take(&mut self, s: Seen, phone_open: Option<bool>) {
        let int = |v: u64| v as u32 as i32;
        match s.native {
            BIND_TARGET => self.bound = Some((Guid { low: s.args[0], high: s.args[1] }, int(s.args[3]))),
            id if id == n::SET_TEXT_RENDER_ID => {
                let rid = int(s.args[0]);
                if rid != 0 && !self.script_ids.contains(&rid) && self.script_ids.len() < MOST_IDS {
                    self.script_ids.push(rid);
                }
            }
            _ => {}
        }
        if self.logged.len() < MOST_LOGGED && self.logged.insert(s) {
            let name = WATCHED.iter().find(|(id, _)| *id == s.native).map_or("?", |(_, n)| n);
            let [a, b, c, d] = s.args;
            dlog!(
                Info,
                "glass",
                "script call: {name} args {a:#x} {b:#x} {c:#x} {d:#x} -> {} (phone open: {phone_open:?})",
                s.ret.map_or("-".to_string(), |r| format!("{r:#x} ({})", int(r)))
            );
        }
    }

    /// Starts the swap test: our own target on the phone in place of its
    /// own, painted, then the phone's put back. Err: why it can't.
    pub fn start(&mut self, m: &Mod) -> Result<String, String> {
        self.arm();
        if self.test.is_some() {
            // A press can arrive twice; the first one's test goes on.
            return Ok("the phone screen test is running: watch the phone".into());
        }
        if self.watching != Some(true) {
            return Err("this ViceHook can't watch natives (needs nativeWatch, ViceHook 0.10.0+), so the test can't find the phone".into());
        }
        let Some((prop, theirs)) = self.bound else {
            return Err("No phone screen seen yet: put the phone away, take it out again, then start the test.".into());
        };
        if !exists(m, prop) {
            return Err("the phone that was seen is gone: put the phone away, take it out again, then start the test".into());
        }
        dump_table(None);
        if let Some(rid) = entity_render_id(m, prop) {
            dlog!(Info, "glass", "test: the phone prop's render id is {rid}");
        }
        // As the phone script makes its own: 512x512, RGBA8, flag 1.
        let make = || m.call(CREATE_TARGET, &Args::new().int(512).int(512).int(0x1C).int(1)).map_or(-1, |r| r.int());
        let mut ours = make();
        if ours == theirs {
            // The phone script frees its target and goes on binding the id, so
            // the game can hand the same id out again. That one stays the
            // phone's; a second is ours alone, which the phone never draws.
            let second = make();
            dlog!(Info, "glass", "test: the game gave us {ours}, the phone's own id (the phone script had freed it); asked again and got {second}");
            if second >= 0 {
                ours = second;
            }
        }
        if ours < 0 {
            dlog!(Warn, "glass", "test: the game made no target ({ours})");
            return Err(format!("the game made no render target for the test ({ours})"));
        }
        if ours == theirs {
            // The phone script frees its target and goes on binding the id, so
            // the game can hand the same id out again: ours IS the phone's now.
            dlog!(Warn, "glass", "test: still the phone's own id {ours}; it stays the phone's and is never freed by us");
        }
        let bound = bind(m, prop, ours);
        dump_table(Some(ours));
        dlog!(Info, "glass", "test: made target {ours}, bound it to the phone {prop:?} in place of {theirs} (bind gave {bound:?})");
        self.test = Some(Swap { start: m.tick_count(), prop, theirs, ours, said: 0, mapped: false });
        Ok(format!(
            "Phone screen test: leave the app now and keep the phone out. For {:.0} s the phone shows our own screen (id {ours}), painted magenta. Then the phone's own comes back. Note what the phone's screen does.",
            TEST_TICKS as f32 / 30.0
        ))
    }

    fn paint(&mut self, m: &Mod) {
        let Some(t) = self.test.as_mut() else { return };
        let elapsed = m.tick_count().saturating_sub(t.start);
        let gone = !exists(m, t.prop);
        if elapsed >= TEST_TICKS || gone {
            let t = *t;
            self.test = None;
            let back = if gone { None } else { bind(m, t.prop, t.theirs) };
            release_ours(m, t);
            dlog!(Info, "glass", "test: done{}; the phone's own target {} bound back ({back:?}), ours {} {}", if gone { " early: the phone was put away" } else { "" }, t.theirs, t.ours, if t.ours == t.theirs { "kept (it is the phone's)" } else { "released" });
            m.notify("Phone screen test done: did the phone's screen go black, magenta, or stay as it was?", 6000);
            return;
        }
        // A word half way, so a note in the log lines up with what was seen.
        let half = elapsed >= TEST_TICKS / 2;
        if t.said == 0 || (half && t.said == 1) {
            t.said += 1;
            dlog!(Info, "glass", "test: {} s in, painting target {}", elapsed / 30, t.ours);
        }
        let default = m.call(DEFAULT_RENDER_ID, &Args::new()).map_or(0, |r| r.int());
        m.call(n::SET_TEXT_RENDER_ID, &Args::new().int(t.ours));
        let args = Args::new().int(PLAIN_SLOT).float(0.5).float(0.5).float(0.8).float(0.8).float(0.0).int(255).int(0).int(255).int(255);
        m.call(n::DRAW_RECT_RT, &args);
        m.call(n::SET_TEXT_RENDER_ID, &Args::new().int(default));
        // And straight into the texture's memory, through VODKA's Map.
        let first = !t.mapped;
        t.mapped = true;
        paint_memory(t.ours, first);
    }

    /// The mod is unloading: the phone gets its own target back.
    pub fn unload(&mut self, m: &Mod) {
        if let Some(t) = self.test.take() {
            if exists(m, t.prop) {
                bind(m, t.prop, t.theirs);
            }
            release_ours(m, t);
        }
    }
}

/// The swap test under way.
#[derive(Clone, Copy, Debug)]
struct Swap {
    start: u64,
    /// The phone prop, its own target, and ours.
    prop: Guid,
    theirs: i32,
    ours: i32,
    /// Log lines written so far.
    said: u8,
    /// Whether the texture's memory was mapped (and logged) once.
    mapped: bool,
}

/// Ticks the test runs (about 8 s).
pub const TEST_TICKS: u64 = 240;

/// The game's table of runtime textures, keyed by the ids `create target`
/// returns (build 1.0.2.1): a block count, then blocks of 16 control bytes
/// (0x80 = empty) and 16 entries of 0x88 bytes, the id first.
const TABLE_BLOCKS_RVA: usize = 0x766_1208;
const TABLE_RVA: usize = 0x766_1210;
const BLOCK: usize = 0x890;
const ENTRY: usize = 0x88;
/// More blocks than this is not the table (a wrong build).
const MOST_BLOCKS: usize = 64;

/// Logs every live entry of the texture table, to learn its layout and
/// whether VISE's pictures are in it.
fn dump_table(deep: Option<i32>) {
    let Some(base) = vicehook::game_base() else {
        dlog!(Info, "glass", "table: no game base from ViceHook");
        return;
    };
    // SAFETY: two globals of the game's image at fixed RVAs of this build;
    // the count is checked before any block is read.
    let (blocks, table) = unsafe { (((base + TABLE_BLOCKS_RVA) as *const u32).read() as usize, ((base + TABLE_RVA) as *const usize).read()) };
    dlog!(Info, "glass", "table: base {base:#x}, {blocks} blocks at {table:#x}");
    if blocks == 0 || blocks > MOST_BLOCKS || table < 0x10000 {
        dlog!(Warn, "glass", "table: that doesn't look like the table; not read");
        return;
    }
    for b in 0..blocks {
        let block = table + b * BLOCK;
        for i in 0..16 {
            // SAFETY: inside the table's `blocks` blocks, checked above.
            let ctrl = unsafe { ((block + i) as *const u8).read() };
            if ctrl & 0x80 != 0 {
                continue;
            }
            let e = block + 16 + i * ENTRY;
            // SAFETY: as above.
            let words: Vec<u32> = (0..ENTRY / 4).map(|w| unsafe { ((e + w * 4) as *const u32).read() }).collect();
            let hex: Vec<String> = words.iter().map(|w| format!("{w:08x}")).collect();
            dlog!(Info, "glass", "table: id {} at {e:#x}: {}", words[0] as i32, hex.join(" "));
            if deep == Some(words[0] as i32) {
                for at in OBJECT_FIELDS {
                    // SAFETY: inside the entry, checked above.
                    let object = unsafe { ((e + at) as *const usize).read() };
                    dump_object(&format!("id {} +{at:#x}", words[0] as i32), object, base, 1);
                }
            }
        }
    }
}

/// The table entry of render id `id`, if it is in the table.
fn entry_of(id: i32) -> Option<usize> {
    let base = vicehook::game_base()?;
    // SAFETY: as in `dump_table`.
    let (blocks, table) = unsafe { (((base + TABLE_BLOCKS_RVA) as *const u32).read() as usize, ((base + TABLE_RVA) as *const usize).read()) };
    if blocks == 0 || blocks > MOST_BLOCKS || table < 0x10000 {
        return None;
    }
    for b in 0..blocks {
        let block = table + b * BLOCK;
        for i in 0..16 {
            // SAFETY: inside the table's blocks.
            if unsafe { ((block + i) as *const u8).read() } & 0x80 != 0 {
                continue;
            }
            let e = block + 16 + i * ENTRY;
            // SAFETY: as above.
            if unsafe { (e as *const i32).read() } == id {
                return Some(e);
            }
        }
    }
    None
}

/// VODKA's texture (its `ID3D12Resource`) behind render id `id`: the game's
/// texture object at entry +0x48 holds it at +0x20. Checked to be VODKA's,
/// a 2D texture, before anything is called on it.
fn vodka_texture(id: i32) -> Option<usize> {
    let e = entry_of(id)?;
    // SAFETY: inside the entry.
    let object = unsafe { ((e + OBJECT_FIELDS[0]) as *const usize).read() };
    if !readable(object, 0x28) {
        return None;
    }
    // SAFETY: checked readable.
    let texture = unsafe { ((object + 0x20) as *const usize).read() };
    if !readable(texture, 0x38) {
        return None;
    }
    // SAFETY: checked readable.
    let (table, dimension) = unsafe { ((texture as *const usize).read(), ((texture + 0x10) as *const u32).read()) };
    let vodka = module_of(table).is_some_and(|m| m.to_ascii_lowercase().starts_with("vodka.exe")) && readable(table, 10 * 8);
    (vodka && dimension == TEXTURE_2D).then_some(texture)
}

const TEXTURE_2D: u32 = 3;
/// `ID3D12Resource::Map` and `Unmap`.
const MAP: usize = 8;
const UNMAP: usize = 9;
type MapFn = unsafe extern "system" fn(usize, u32, *const [usize; 2], *mut *mut u8) -> i32;
type UnmapFn = unsafe extern "system" fn(usize, u32, *const [usize; 2]) -> i32;
/// Bytes painted at most: 128 rows of a 512-wide RGBA8 texture.
const TOP_BYTES: usize = 0x4_0000;
/// Magenta, RGBA8 as it lies in memory.
const MAGENTA: u32 = 0xFFFF_00FF;

/// Maps the texture behind `id`, logs what is in it the first time, fills
/// its top rows with magenta (never past the
/// writable memory), and unmaps it.
fn paint_memory(id: i32, first: bool) {
    let Some(texture) = vodka_texture(id) else {
        if first {
            dlog!(Info, "glass", "memory: no VODKA texture behind id {id}");
        }
        return;
    };
    // SAFETY: checked readable in `vodka_texture`: the description and the method table.
    let (width, height, table) = unsafe { (((texture + 0x20) as *const u64).read() as usize, ((texture + 0x28) as *const u32).read() as usize, (texture as *const usize).read()) };
    // SAFETY: as above; entries 8 and 9 of an ID3D12Resource are Map and Unmap.
    let (map, unmap) = unsafe { (std::mem::transmute::<usize, MapFn>(((table + MAP * 8) as *const usize).read()), std::mem::transmute::<usize, UnmapFn>(((table + UNMAP * 8) as *const usize).read())) };
    let mut data = std::ptr::null_mut();
    // SAFETY: VODKA's Map with D3D12's arguments; a null read range reads all.
    let hr = unsafe { map(texture, 0, std::ptr::null(), &mut data) };
    let at = data as usize;
    let room = writable_room(at);
    // The top rows only: enough to see, and never past the texture if its
    // size is read wrongly.
    let want = (width * height * 4).min(TOP_BYTES);
    if first {
        let sample: Vec<String> = if readable(at, 64) { (0..8).map(|i| format!("{:016x}", unsafe { ((at + i * 8) as *const u64).read() })).collect() } else { Vec::new() };
        // How much of the first 64 KiB isn't zero: real pixels or not.
        let seen = room.min(0x10000) / 8;
        // SAFETY: inside the writable (so readable) room.
        let busy = (0..seen).filter(|i| unsafe { ((at + i * 8) as *const u64).read() } != 0).count();
        dlog!(Info, "glass", "memory: id {id} texture {texture:#x} {width}x{height}, Map gave {hr:#x} at {at:#x}, {room:#x} bytes writable, {want:#x} wanted; {busy} of {seen} words set; starts {}", sample.join(" "));
    }
    if hr >= 0 && at != 0 && room > 0 {
        let words = want.min(room) / 4;
        // SAFETY: `words` u32s fit the writable room checked above.
        unsafe { std::slice::from_raw_parts_mut(data as *mut u32, words).fill(MAGENTA) };
        let written = [0, words * 4];
        // SAFETY: Unmap of the subresource mapped above.
        unsafe { unmap(texture, 0, &written) };
    }
}

/// Bytes writable from `at` to the end of its memory region.
fn writable_room(at: usize) -> usize {
    const COMMIT: u32 = 0x1000;
    const WRITE: u32 = 0x04 | 0x08 | 0x40 | 0x80;
    const GUARD: u32 = 0x100;
    if at < 0x10000 {
        return 0;
    }
    let mut info = std::mem::MaybeUninit::<MemoryInfo>::zeroed();
    // SAFETY: VirtualQuery only fills `info`.
    if unsafe { VirtualQuery(at as *const _, info.as_mut_ptr(), std::mem::size_of::<MemoryInfo>()) } == 0 {
        return 0;
    }
    // SAFETY: filled by VirtualQuery.
    let info = unsafe { info.assume_init() };
    if info.state != COMMIT || info.protect & WRITE == 0 || info.protect & GUARD != 0 {
        return 0;
    }
    info.base + info.region_size - at
}

/// The entry's two texture-object pointers.
const OBJECT_FIELDS: [usize; 2] = [0x48, 0x58];
/// The game image's size (build 1.0.2.1), to tell code addresses.
const IMAGE_SIZE: usize = 0xb06_d000;
/// Words logged of an object, and of each object it points to.
const OBJECT_WORDS: usize = 32;
const INNER_WORDS: usize = 8;
/// Pointers followed one level down, per object.
const MOST_INNER: usize = 8;

/// Logs `OBJECT_WORDS` qwords at `at`, each a code RVA (`r:`), a readable
/// pointer (`p:`) or a plain value; at `depth` 1 it follows the first
/// pointers one level. Nothing is read that Windows doesn't call readable.
fn dump_object(name: &str, at: usize, base: usize, depth: u8) {
    let words = if depth == 1 { OBJECT_WORDS } else { INNER_WORDS };
    if !readable(at, words * 8) {
        dlog!(Info, "glass", "object {name} at {at:#x}: not readable");
        return;
    }
    let mut inner = Vec::new();
    let text: Vec<String> = (0..words)
        .map(|i| {
            // SAFETY: the range was checked readable above.
            let q = unsafe { ((at + i * 8) as *const usize).read() };
            if (base..base + IMAGE_SIZE).contains(&q) {
                format!("{:#x}:r{:#x}", i * 8, q - base)
            } else if let Some(module) = module_of(q) {
                format!("{:#x}:m{module}", i * 8)
            } else if q > 0x10000 && readable(q, INNER_WORDS * 8) {
                if inner.len() < MOST_INNER {
                    inner.push((i * 8, q));
                }
                format!("{:#x}:p{q:#x}", i * 8)
            } else {
                format!("{:#x}:{q:#x}", i * 8)
            }
        })
        .collect();
    dlog!(Info, "glass", "object {name} at {at:#x}: {}", text.join(" "));
    if depth == 1 {
        for (off, q) in inner {
            dump_object(&format!("{name}+{off:#x}"), q, base, 2);
        }
    }
}

#[repr(C)]
struct MemoryInfo {
    base: usize,
    allocation_base: usize,
    allocation_protect: u32,
    partition: u16,
    region_size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleExW(flags: u32, address: *const u16, module: *mut *mut std::ffi::c_void) -> i32;
    fn GetModuleFileNameW(module: *mut std::ffi::c_void, name: *mut u16, size: u32) -> u32;
    fn VirtualQuery(address: *const std::ffi::c_void, info: *mut MemoryInfo, len: usize) -> usize;
}

/// `name+offset` when `at` is inside a loaded module other than the game.
pub(crate) fn module_of(at: usize) -> Option<String> {
    const FROM_ADDRESS: u32 = 0x4;
    const UNCHANGED_REFCOUNT: u32 = 0x2;
    if at < 0x10000 {
        return None;
    }
    let mut module = std::ptr::null_mut();
    // SAFETY: with FROM_ADDRESS the "name" is only an address to look up.
    if unsafe { GetModuleHandleExW(FROM_ADDRESS | UNCHANGED_REFCOUNT, at as *const u16, &mut module) } == 0 || module.is_null() {
        return None;
    }
    let mut name = [0u16; 260];
    // SAFETY: the buffer's length is passed.
    let n = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
    let path = String::from_utf16_lossy(&name[..n.min(name.len())]);
    let file = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string();
    Some(format!("{file}+{:#x}", at - module as usize))
}

/// The memory region `at` is in: (base, size, state, protect), for logs.
pub(crate) fn region_of(at: usize) -> Option<(usize, usize, u32, u32)> {
    let mut info = std::mem::MaybeUninit::<MemoryInfo>::zeroed();
    // SAFETY: VirtualQuery only fills `info`; any address may be asked about.
    if unsafe { VirtualQuery(at as *const _, info.as_mut_ptr(), std::mem::size_of::<MemoryInfo>()) } == 0 {
        return None;
    }
    // SAFETY: filled by VirtualQuery.
    let i = unsafe { info.assume_init() };
    Some((i.base, i.region_size, i.state, i.protect))
}

/// Whether `len` bytes at `at` are committed, readable and in one region.
pub(crate) fn readable(at: usize, len: usize) -> bool {
    const COMMIT: u32 = 0x1000;
    const READ: u32 = 0x02 | 0x04 | 0x08 | 0x20 | 0x40 | 0x80;
    const GUARD: u32 = 0x100;
    let mut info = std::mem::MaybeUninit::<MemoryInfo>::zeroed();
    // SAFETY: VirtualQuery only fills `info`; any address may be asked about.
    let got = unsafe { VirtualQuery(at as *const _, info.as_mut_ptr(), std::mem::size_of::<MemoryInfo>()) };
    if got == 0 {
        return false;
    }
    // SAFETY: filled by VirtualQuery.
    let info = unsafe { info.assume_init() };
    info.state == COMMIT && info.protect & READ != 0 && info.protect & GUARD == 0 && at + len <= info.base + info.region_size
}

/// Frees our target, unless the game gave us the phone's own id.
fn release_ours(m: &Mod, t: Swap) {
    if t.ours != t.theirs {
        m.call(RELEASE_TARGET, &Args::new().int(t.ours));
    }
}

fn exists(m: &Mod, e: Guid) -> bool {
    m.call(n::DOES_ENTITY_EXIST, &Args::new().guid(e)).is_some_and(|r| r.bool())
}

/// Binds `target` to `prop` as the phone script does (`(prop, 0, target)`).
fn bind(m: &Mod, prop: Guid, target: i32) -> Option<i32> {
    m.call(BIND_TARGET, &Args::new().guid(prop).int(0).int(target)).map(|r| r.int())
}

/// An entity's render id, as the scripts ask for it: its target slot
/// (`N_0966…(entity, 0)`), then the id for that slot (`N_05db…`).
fn entity_render_id(m: &Mod, e: Guid) -> Option<i32> {
    if !exists(m, e) {
        dlog!(Info, "glass", "the bound prop {e:?} is gone");
        return None;
    }
    let slot = m.call(ENTITY_TARGET_SLOT, &Args::new().guid(e).int(0))?.int();
    let rid = m.call(ENTITY_RENDER_ID, &Args::new().guid(e).int(slot))?.int();
    dlog!(Info, "glass", "the bound prop {e:?}: target slot {slot}, render id {rid}");
    Some(rid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(native: u64, args: [u64; 4]) -> Seen {
        Seen { native, args, ret: None }
    }

    #[test]
    fn a_bind_is_kept_and_script_ids_are_listed_once() {
        let mut g = Glass::default();
        g.take(seen(BIND_TARGET, [0x11, 0x22, 0, 5]), Some(true));
        assert_eq!(g.bound, Some((Guid { low: 0x11, high: 0x22 }, 5)));
        for id in [0, 7, 7, 9] {
            g.take(seen(n::SET_TEXT_RENDER_ID, [id, 0, 0, 0]), None);
        }
        assert_eq!(g.script_ids, vec![7, 9], "the default id and repeats are left out");
    }

    #[test]
    fn the_watcher_copies_what_it_is_given() {
        calls().clear();
        let args = [1u64, 2, 3, 4, 5];
        on_call(BIND_TARGET, args.as_ptr(), 5, std::ptr::null());
        on_call(CREATE_TARGET, std::ptr::null(), 0, &7u64);
        let q: Vec<Seen> = calls().drain(..).collect();
        assert_eq!(q, vec![seen(BIND_TARGET, [1, 2, 3, 4]), Seen { native: CREATE_TARGET, args: [0; 4], ret: Some(7) }]);
    }
}
