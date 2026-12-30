//! Windows test host for the actual W0 DLL. No title or launcher required.
use pengvin_mod::{EntryFn, HostApi, ModCallbacks, Utf8, hooks::NativesApi, overlay::Overlay};
use std::{
    fs,
    mem::MaybeUninit,
    os::windows::ffi::OsStrExt,
    ptr,
    sync::atomic::{AtomicUsize, Ordering},
};
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(file: *const u16) -> usize;
    fn GetProcAddress(handle: usize, name: *const u8) -> usize;
    fn FreeLibrary(handle: usize) -> i32;
}
static CALLS: AtomicUsize = AtomicUsize::new(0);
static DRAWS: AtomicUsize = AtomicUsize::new(0);
const HASH: u64 = 0x6471f11ff69d8a77;
extern "C" fn exists(h: u64) -> bool {
    h == HASH
}
extern "C" fn script() -> bool {
    true
}
extern "C" fn thread() -> usize {
    1
}
unsafe extern "C" fn resolve(name: Utf8) -> u64 {
    if unsafe { name.text(64) } == Some("PLAYER_PED_ID") {
        HASH
    } else {
        0
    }
}
unsafe extern "C" fn invoke(
    h: u64,
    _: *const u64,
    n: usize,
    result: *mut u64,
    count: usize,
) -> bool {
    if h != HASH || n != 0 || count != 2 {
        return false;
    }
    CALLS.fetch_add(1, Ordering::Relaxed);
    unsafe {
        result.write(1);
        result.add(1).write(2);
    }
    true
}
unsafe extern "C" fn log(_: usize, _: u8, _: Utf8) {}
unsafe extern "C" fn rect(
    _: usize,
    _: f32,
    _: f32,
    _: f32,
    _: f32,
    _: f32,
    _: f32,
    _: f32,
    _: f32,
    _: f32,
) {
}
unsafe extern "C" fn text(
    _: usize,
    _: f32,
    _: f32,
    _: Utf8,
    _: f32,
    _: f32,
    _: f32,
    _: f32,
    _: f32,
    _: i32,
) {
    DRAWS.fetch_add(1, Ordering::Relaxed);
}
fn main() {
    let mut args = std::env::args_os().skip(1);
    let dll: Vec<u16> = fs::canonicalize(args.next().unwrap())
        .unwrap()
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let root = std::path::PathBuf::from(args.next().unwrap());
    fs::create_dir(&root).unwrap();
    for i in 1..=10 {
        let dir = root.join(i.to_string());
        fs::create_dir(&dir).unwrap();
        // Zeroed backing storage is never treated as an initialized SDK table.
        // W0 only reads the individual header, service and surface slots below.
        unsafe {
            let lib = LoadLibraryW(dll.as_ptr());
            assert_ne!(lib, 0);
            let addr = GetProcAddress(lib, pengvin_mod::ENTRY_SYMBOL.as_ptr());
            assert_ne!(addr, 0);
            assert_eq!(GetProcAddress(lib, c"larp_mod_main".as_ptr().cast()), 0);
            let entry: EntryFn = std::mem::transmute(addr);
            let mut backing = MaybeUninit::<HostApi>::zeroed();
            let h = backing.as_mut_ptr();
            let mut c = ModCallbacks::default();
            assert!(!entry(ptr::null(), &mut c));
            (*h).abi_version = 1;
            (*h).size = 8;
            assert!(!entry(h, &mut c));
            (*h).size = size_of::<HostApi>() as u32;
            (*h).data_dir = Utf8::new(dir.to_str().unwrap());
            (*h).log = log;
            assert!(!entry(h, &mut c));
            (*h).natives = NativesApi {
                resolve,
                exists,
                invoke,
                on_script_thread: script,
                script_thread: thread,
            };
            (*h).abi_version = 2;
            assert!(!entry(h, &mut c));
            (*h).abi_version = 1;
            c.size = 4;
            assert!(!entry(h, &mut c));
            c = ModCallbacks::default();
            assert!(entry(h, &mut c));
            assert!(!entry(h, &mut ModCallbacks::default()));
            let u = c.user;
            let tick = c.tick.unwrap();
            let key = c.on_key.unwrap();
            let overlay = c.overlay.unwrap();
            let stop = c.shutdown.unwrap();
            std::thread::spawn(move || {
                tick(u, 1, 0.016, false);
                assert_eq!(CALLS.load(Ordering::Relaxed), i - 1);
                for frame in 2..12 {
                    tick(u, frame, 0.016, true);
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            })
            .join()
            .unwrap();
            std::thread::spawn(move || {
                let mut buf = MaybeUninit::<Overlay>::zeroed();
                let s = buf.as_mut_ptr();
                overlay(u, s);
                (*s).size = size_of::<Overlay>() as u32;
                overlay(u, s);
                (*s).rect = rect;
                (*s).text = text;
                overlay(u, s);
                assert!(!key(u, 0x75, true, 0, 0));
                assert!(!key(u, 0x75, true, 1, 0));
                overlay(u, s);
                key(u, 0x75, false, 0, 0);
                key(u, 0x75, true, 0, 0);
                overlay(u, s);
            })
            .join()
            .unwrap();
            stop(u);
            tick(u, 100, 0.016, true);
            stop(u);
            assert_eq!(CALLS.load(Ordering::Relaxed), i);
            assert_eq!(DRAWS.load(Ordering::Relaxed), 2 * i);
            assert_ne!(FreeLibrary(lib), 0);
        }
        let files: Vec<_> = fs::read_dir(dir).unwrap().collect();
        assert_eq!(files.len(), 1);
        let log = fs::read_to_string(files[0].as_ref().unwrap().path()).unwrap();
        assert!(
            log.trim_end().ends_with("end released=true pass=true"),
            "{log}"
        );
        println!("W0 simulated host cycle {i}/10 OK");
    }
}
