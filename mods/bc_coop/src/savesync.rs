//! The guest follows the host's save: the host's newest story save is sent
//! over the link, written into the guest's save folder (after a backup of
//! the guest's own saves) and the guest's game is told to load it, so both
//! play from the host's progress.
//!
//! Where the saves are, for both emulators (VODKA, Larp):
//! `<data>/7952987A/saves/<a>/<b>/<Container>/v<N>/<files>`. Story slots are
//! the `SARC*` containers (`SARC0015` is the autosave); `Player~` and
//! `SettingsProfileSettings~` are profile data and never sent. A container
//! normally has one version folder, the highest being the current one. Its
//! files: `0` (the data), `1` (a header: unix time u32 LE at 0x10, the save's
//! name in UTF-16 from 0x24), `manifest`, and on VODKA `blobs` (u32 LE: how
//! many numbered files there are).
//!
//! The guest's backup is made the way VODKA's launcher makes its own
//! (`<data>/7952987A/saves-backup-v1-<unix ns>/backup.json` and a copy of
//! `saves/` beside it), so the launcher can put it back. Backups are never
//! deleted.
//!
//! The file work is in plain functions over a base `&Path`, tested on
//! temporary folders below; the feature only drives them.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use coop_net::{Event, MAX_SAVE, MAX_SAVE_NAME, SAVE_CHUNK, SaveOffer};
use larp_mod_api::menu::Ui;
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Result4};

use crate::debug::dlog;
use crate::feature::{Feature, Frame};

/// Calls native `NAME` and counts the call, and any failure, in the log.
macro_rules! nat {
    ($m:expr, $name:ident, $args:expr) => {
        call($m, n::$name, stringify!($name), $args)
    };
}

fn call(m: &Mod, hash: u64, name: &'static str, args: &Args) -> Option<Result4> {
    let r = m.call(hash, args);
    crate::debug::native(name, r.is_some());
    r
}

const NATIVES: &[(&str, u64)] = &[("_REQUEST_STORY_RESUME", n::_REQUEST_STORY_RESUME)];

/// The game's title folder.
pub const TITLE: &str = "7952987A";
/// `_REQUEST_STORY_RESUME`'s mode: joaat("STORY000_RESUME").
const STORY_RESUME: u32 = 0x1DE0_5EB0;

/// The host looks at its saves again at most this often.
const RESCAN_EVERY: Duration = Duration::from_secs(5);
/// The guest asks again for missing bytes this often.
const WANT_EVERY: Duration = Duration::from_millis(300);
/// The host sends at most this many bytes past the guest's last want.
const WINDOW: u32 = 64 * 1024;
/// And at most this many chunks a frame.
const CHUNKS_PER_FRAME: usize = 48;
/// A transfer without progress this long is given up.
const GIVE_UP_AFTER: Duration = Duration::from_secs(60);
/// An ask the host never answers is given up after this.
const ASK_FOR: Duration = Duration::from_secs(15);
/// The host drops a save nobody asked bytes of for this long.
const SERVE_FOR: Duration = Duration::from_secs(120);
/// How long the "save ready" prompt shows on the HUD.
const PROMPT_FOR: Duration = Duration::from_secs(120);
/// How long after asking the game to load the save the player is told
/// how to check it.
const LOAD_TAKES: Duration = Duration::from_secs(25);

// ---------------------------------------------------------------------------
// Names and paths.

/// A container or file name that is safe to put in a path: letters, digits,
/// `~`, `_`, `-`, `.`; not `.` or `..`; no separators.
pub fn name_ok(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= MAX_SAVE_NAME
        && n != "."
        && n != ".."
        && !n.ends_with(['.', ' '])
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '~' | '_' | '-' | '.'))
        && !reserved(n)
}

/// A name Windows keeps for a device (`CON`, `nul.txt`, `COM1`...).
fn reserved(n: &str) -> bool {
    let stem = n.split('.').next().unwrap_or(n).to_ascii_uppercase();
    match stem.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" => true,
        s => {
            (s.starts_with("COM") || s.starts_with("LPT"))
                && s.len() == 4
                && matches!(s.as_bytes()[3], b'1'..=b'9')
        }
    }
}

/// A story save slot's container (`SARC0015~...`).
fn is_story(name: &str) -> bool {
    name.starts_with("SARC")
}

/// The slot part of a container name: `SARC0015` of `SARC0015~f3ad...`.
fn slot_of(name: &str) -> &str {
    name.split('~').next().unwrap_or(name)
}

pub fn saves_dir(data: &Path) -> PathBuf {
    data.join(TITLE).join("saves")
}

/// `v230` -> 230.
fn version_of(dir_name: &str) -> Option<u32> {
    dir_name
        .strip_prefix('v')
        .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|d| d.parse().ok())
}

fn subdirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .collect();
    out.sort();
    out
}

/// The version folders of a container, highest first.
fn versions(container: &Path) -> Vec<(u32, PathBuf)> {
    let mut v: Vec<(u32, PathBuf)> = subdirs(container)
        .into_iter()
        .filter_map(|(n, p)| Some((version_of(&n)?, p)))
        .collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    v
}

/// The regular files of a folder, by name.
fn files_in(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .collect();
    out.sort();
    out
}

fn mtime_ns(p: &Path) -> u128 {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

fn now_ns() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

// ---------------------------------------------------------------------------
// Finding saves.

/// A save container as found on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Container {
    pub name: String,
    /// The container's folder.
    pub dir: PathBuf,
    /// Its current version, and that version's folder.
    pub version: u32,
    pub vdir: PathBuf,
    /// When it was saved (unix seconds): the header's time, else the data
    /// file's modification time.
    pub time: u64,
    /// The data file's modification time (ns), for the stamp.
    pub mtime: u128,
    /// The save's name from its header ("(Autosave) Recalibration").
    pub title: Option<String>,
}

/// The unix time and the save's name in a `1` header.
fn read_header(bytes: &[u8]) -> (Option<u64>, Option<String>) {
    let time = bytes
        .get(0x10..0x14)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .filter(|&t| t != 0)
        .map(u64::from);
    let units: Vec<u16> = bytes
        .get(0x24..)
        .unwrap_or(&[])
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take(128)
        .take_while(|&u| u != 0)
        .collect();
    let name = String::from_utf16(&units)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty() && s.chars().all(|c| !c.is_control()));
    (time, name)
}

/// Every container (any kind) under `saves/<a>/<b>/`.
fn all_containers(saves: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for (_, a) in subdirs(saves) {
        for (_, b) in subdirs(&a) {
            out.extend(subdirs(&b));
        }
    }
    out
}

/// A container's current state, when it has a version folder.
fn container(name: String, dir: PathBuf) -> Option<Container> {
    let (version, vdir) = versions(&dir).into_iter().next()?;
    let data = vdir.join("0");
    let mtime = if data.is_file() {
        mtime_ns(&data)
    } else {
        mtime_ns(&vdir)
    };
    let (htime, title) = fs::read(vdir.join("1"))
        .map(|b| read_header(&b))
        .unwrap_or((None, None));
    let time = htime.unwrap_or((mtime / 1_000_000_000) as u64);
    Some(Container {
        name,
        dir,
        version,
        vdir,
        time,
        mtime,
        title,
    })
}

/// The story save containers under a `saves` folder.
pub fn story_containers(saves: &Path) -> Vec<Container> {
    all_containers(saves)
        .into_iter()
        .filter(|(n, _)| is_story(n) && name_ok(n))
        .filter_map(|(n, d)| container(n, d))
        .collect()
}

/// The newest story save: by its header's time, then its data file's time.
pub fn newest(saves: &Path) -> Option<Container> {
    story_containers(saves)
        .into_iter()
        .max_by(|a, b| (a.time, a.mtime, a.version).cmp(&(b.time, b.mtime, b.version)))
}

/// FNV-1a, 64 bit: the same on every machine and build.
fn fnv(parts: &[&[u8]]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for p in parts {
        for &b in *p {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// What [`coop_net::WorldState::save`] says for this container: it changes
/// whenever the game saves again.
pub fn stamp_of(c: &Container) -> u64 {
    fnv(&[
        c.name.as_bytes(),
        &c.version.to_le_bytes(),
        &c.mtime.to_le_bytes(),
    ])
}

/// The offer of a container's current version and its bytes, the files in
/// name order. Files whose names are not safe are left out (and logged).
pub fn read_offer(c: &Container, id: u32) -> io::Result<(SaveOffer, Vec<u8>)> {
    let mut files = Vec::new();
    let mut bytes = Vec::new();
    for (name, path) in files_in(&c.vdir) {
        if !name_ok(&name) {
            dlog!(
                Warn,
                "save",
                "left out file {name:?} of {}: not a safe name",
                c.name
            );
            continue;
        }
        if files.len() >= 16 {
            return Err(io::Error::other(format!(
                "{} has more than 16 files",
                c.name
            )));
        }
        let b = fs::read(&path)?;
        if bytes.len() + b.len() > MAX_SAVE as usize {
            return Err(io::Error::other(format!(
                "{} is bigger than {MAX_SAVE} bytes",
                c.name
            )));
        }
        files.push((name, b.len() as u32));
        bytes.extend_from_slice(&b);
    }
    if files.is_empty() {
        return Err(io::Error::other(format!(
            "{} v{} has no files",
            c.name, c.version
        )));
    }
    let stamp = stamp_of(c);
    let offer = SaveOffer {
        id,
        name: c.name.clone(),
        version: c.version,
        files,
        crc: coop_net::crc32(&bytes),
        stamp,
    };
    Ok((offer, bytes))
}

/// Cuts the bytes of an offer into its files.
pub fn split(offer: &SaveOffer, bytes: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let mut at = 0usize;
    let mut out = Vec::new();
    for (name, size) in &offer.files {
        let end = at.checked_add(*size as usize)?;
        out.push((name.clone(), bytes.get(at..end)?.to_vec()));
        at = end;
    }
    (at == bytes.len()).then_some(out)
}

// ---------------------------------------------------------------------------
// Where the data folder is.

/// A data folder (holding `7952987A/saves`) made of a path given as the data
/// folder, the title folder or the saves folder itself.
pub fn data_of(p: &Path) -> Option<PathBuf> {
    if saves_dir(p).is_dir() {
        return Some(p.to_path_buf());
    }
    if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(TITLE)) && p.join("saves").is_dir() {
        return p.parent().map(Path::to_path_buf);
    }
    if p.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("saves"))
        && p.is_dir()
    {
        let title = p.parent()?;
        if title
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(TITLE))
        {
            return title.parent().map(Path::to_path_buf);
        }
    }
    None
}

/// The first candidate that holds saves, with why it was tried.
pub fn pick_data(candidates: &[(PathBuf, String)]) -> Option<(PathBuf, String)> {
    candidates
        .iter()
        .find_map(|(p, why)| data_of(p).map(|d| (d, why.clone())))
}

/// Where the data folder may be, in order: the `save dir` command,
/// `LARP_DATA_DIR`, a `data` folder beside the game's exe, its parent or
/// its grandparent, `%LOCALAPPDATA%\larp\data`.
pub fn candidates(over: Option<&Path>) -> Vec<(PathBuf, String)> {
    let mut c = Vec::new();
    if let Some(p) = over {
        c.push((p.to_path_buf(), "set with `mod coop save dir`".to_owned()));
    }
    if let Some(p) = std::env::var_os("LARP_DATA_DIR").filter(|p| !p.is_empty()) {
        c.push((PathBuf::from(p), "LARP_DATA_DIR".to_owned()));
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent();
        for what in [
            "beside the game's exe",
            "beside the exe's folder",
            "two folders above the exe",
        ] {
            let Some(d) = dir else { break };
            c.push((d.join("data"), format!("{what} ({})", exe.display())));
            dir = d.parent();
        }
    }
    if let Some(p) = std::env::var_os("LOCALAPPDATA").filter(|p| !p.is_empty()) {
        c.push((
            PathBuf::from(p).join("larp").join("data"),
            "%LOCALAPPDATA%\\larp\\data".to_owned(),
        ));
    }
    c
}

// ---------------------------------------------------------------------------
// Backups and writing.

fn copy_tree(from: &Path, to: &Path) -> io::Result<u64> {
    fs::create_dir_all(to)?;
    let mut n = 0;
    for e in fs::read_dir(from)? {
        let e = e?;
        let t = e.file_type()?;
        let dest = to.join(e.file_name());
        if t.is_dir() {
            n += copy_tree(&e.path(), &dest)?;
        } else if t.is_file() {
            fs::copy(e.path(), &dest)?;
            n += 1;
        }
    }
    Ok(n)
}

fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Copies `saves/` to `saves-backup-v1-<unix ns>/saves/` with a
/// `backup.json`, as VODKA's launcher does. The backup's folder.
pub fn backup(data: &Path, reason: &str) -> io::Result<PathBuf> {
    let saves = saves_dir(data);
    let title = data.join(TITLE);
    let mut ns = now_ns();
    let mut dir = title.join(format!("saves-backup-v1-{ns}"));
    while dir.exists() {
        ns += 1;
        dir = title.join(format!("saves-backup-v1-{ns}"));
    }
    let files = copy_tree(&saves, &dir.join("saves"))?;
    let slots = story_containers(&dir.join("saves")).len();
    let id = format!("saves-backup-v1-{ns}");
    let json = format!(
        "{{\"id\":{},\"reason\":{},\"slots\":{slots}}}",
        json_str(&id),
        json_str(reason)
    );
    let mut f = fs::File::create(dir.join("backup.json"))?;
    f.write_all(json.as_bytes())?;
    f.sync_all()?;
    dlog!(
        Info,
        "save",
        "backed up {files} files ({slots} story slots) to {}",
        dir.display()
    );
    Ok(dir)
}

/// The start of the reason of every backup this mod makes.
pub const OUR_REASON: &str = "Before bc_coop";
/// How many of this mod's own backups are kept.
const KEEP_BACKUPS: usize = 5;
/// In one of this mod's backups: the containers the install changed, one
/// path (from `saves`, `/` between folders) per line.
const CHANGED: &str = "bc_coop-changed.txt";
/// In one of this mod's backups: what an undo moved out of the way.
const UNDONE: &str = "bc_coop-undone";

/// The backups in a title folder: (unix ns, folder), oldest first, and
/// whether this mod made each.
fn backups(title: &Path) -> Vec<(u128, PathBuf, bool)> {
    let mut out: Vec<(u128, PathBuf, bool)> = subdirs(title)
        .into_iter()
        .filter_map(|(n, p)| {
            let ns = n.strip_prefix("saves-backup-v1-")?.parse().ok()?;
            let json = fs::read_to_string(p.join("backup.json")).unwrap_or_default();
            let ours = json.contains(&format!("\"reason\":\"{OUR_REASON}"));
            Some((ns, p, ours))
        })
        .collect();
    out.sort_by_key(|b| b.0);
    out
}

/// Takes away this mod's own backups but the newest [`KEEP_BACKUPS`]; never
/// one it did not make. The folders taken away.
pub fn prune(data: &Path) -> Vec<PathBuf> {
    let ours: Vec<PathBuf> = backups(&data.join(TITLE))
        .into_iter()
        .filter(|b| b.2)
        .map(|b| b.1)
        .collect();
    let mut gone = Vec::new();
    for p in &ours[..ours.len().saturating_sub(KEEP_BACKUPS)] {
        match fs::remove_dir_all(p) {
            Ok(()) => gone.push(p.clone()),
            Err(e) => dlog!(
                Warn,
                "save",
                "could not take away the old backup {}: {e}",
                p.display()
            ),
        }
    }
    gone
}

/// What [`install`] or [`undo`] did.
#[derive(Debug)]
pub struct Installed {
    /// The backup holding the saves as they were before.
    pub backup: PathBuf,
    pub container: PathBuf,
    pub version: u32,
    /// Older version folders taken away (or, on undo, moved into the backup).
    pub removed: Vec<String>,
    /// A `blobs` file was made, as the guest's game keeps them.
    pub blobs_added: bool,
}

/// Whether this game's saves carry a `blobs` file.
fn uses_blobs(saves: &Path) -> bool {
    all_containers(saves)
        .into_iter()
        .filter_map(|(_, d)| versions(&d).into_iter().next())
        .any(|(_, v)| v.join("blobs").is_file())
}

/// The profile folders (`saves/<a>/<b>`).
fn profiles(saves: &Path) -> Vec<PathBuf> {
    subdirs(saves)
        .into_iter()
        .flat_map(|(_, a)| subdirs(&a))
        .map(|(_, b)| b)
        .collect()
}

/// The profile in use: the one whose story saves were written last, else
/// the first one.
fn active_profile(saves: &Path) -> Option<PathBuf> {
    let all = profiles(saves);
    let newest_in = |p: &Path| {
        subdirs(p)
            .into_iter()
            .filter(|(n, _)| is_story(n) && name_ok(n))
            .filter_map(|(n, d)| container(n, d))
            .map(|c| c.mtime)
            .max()
    };
    all.iter()
        .filter_map(|p| Some((newest_in(p)?, p)))
        .max_by_key(|x| x.0)
        .map(|x| x.1.clone())
        .or_else(|| all.first().cloned())
}

/// Writes `files` as version `version` of the container at `dir`: into a
/// temporary folder first, then renamed into place.
fn write_version(dir: &Path, version: u32, files: &[(String, Vec<u8>)]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".bc_coop-tmp-{version}"));
    if tmp.exists() {
        fs::remove_dir_all(&tmp)?;
    }
    let write = || -> io::Result<()> {
        fs::create_dir(&tmp)?;
        for (f, b) in files {
            let mut out = fs::File::create(tmp.join(f))?;
            out.write_all(b)?;
            out.flush()?;
            out.sync_all()?;
        }
        fs::rename(&tmp, dir.join(format!("v{version}")))
    };
    let r = write();
    if r.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    r
}

/// The container's folders other than version `keep`: taken away, or moved
/// into `aside` when given. Their names.
fn clear_old(dir: &Path, keep: u32, aside: Option<&Path>) -> Vec<String> {
    let mut done = Vec::new();
    for (n, p) in subdirs(dir) {
        if !(version_of(&n).is_some_and(|v| v != keep) || n.starts_with(".bc_coop-tmp-")) {
            continue;
        }
        let r = match aside {
            Some(to) => fs::create_dir_all(to).and_then(|()| fs::rename(&p, to.join(&n))),
            None => fs::remove_dir_all(&p),
        };
        match r {
            Ok(()) => done.push(n),
            Err(e) => dlog!(
                Warn,
                "save",
                "could not {} {}: {e}",
                if aside.is_some() {
                    "move aside"
                } else {
                    "take away"
                },
                p.display()
            ),
        }
    }
    done
}

/// A container's path from `saves`, `/` between folders.
fn rel_of(saves: &Path, dir: &Path) -> Option<String> {
    let parts: Vec<String> = dir
        .strip_prefix(saves)
        .ok()?
        .components()
        .map(|c| c.as_os_str().to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    (parts.len() == 3 && parts.iter().all(|p| name_ok(p))).then(|| parts.join("/"))
}

/// The other way: a path from `saves`, checked part by part.
fn from_rel(saves: &Path, rel: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = rel.trim().split('/').collect();
    (parts.len() == 3 && parts.iter().all(|p| name_ok(p)) && is_story(parts[2]))
        .then(|| parts.iter().fold(saves.to_path_buf(), |p, s| p.join(s)))
}

/// Writes a received save into the guest's saves: backs them up first
/// (nothing is written if that fails), then writes the container into the
/// profile in use, under the same slot, as version `max(host, guest) + 1`,
/// and only then takes the older version folders away (the backup has them).
pub fn install(
    data: &Path,
    name: &str,
    host_version: u32,
    files: &[(String, Vec<u8>)],
    reason: &str,
) -> Result<Installed, String> {
    if !name_ok(name) || !is_story(name) {
        return Err(format!("refused a save named {name:?}"));
    }
    if files.is_empty() || files.len() > 16 {
        return Err(format!("refused a save of {} files", files.len()));
    }
    for (i, (f, _)) in files.iter().enumerate() {
        if !name_ok(f) || f.starts_with(".bc_coop") {
            return Err(format!("refused a file named {f:?}"));
        }
        if files[..i].iter().any(|(g, _)| g.eq_ignore_ascii_case(f)) {
            return Err(format!("refused a save with {f:?} twice"));
        }
    }
    let saves = saves_dir(data);
    if !saves.is_dir() {
        return Err(format!("no save folder at {}", saves.display()));
    }

    // The slot to write, in the profile in use: the container of that name,
    // or of that slot under another hash, or a new one under the host's name.
    let profile = active_profile(&saves).ok_or_else(|| {
        format!(
            "no save profile under {} yet: start a story game once",
            saves.display()
        )
    })?;
    let story: Vec<(String, PathBuf)> = subdirs(&profile)
        .into_iter()
        .filter(|(n, _)| is_story(n) && name_ok(n))
        .collect();
    let dir = if let Some((_, d)) = story.iter().find(|(n, _)| n == name) {
        d.clone()
    } else if let Some((n, d)) = story.iter().find(|(n, _)| slot_of(n) == slot_of(name)) {
        dlog!(
            Info,
            "save",
            "the host's {name} goes into this game's {n} (same slot, another hash)"
        );
        d.clone()
    } else {
        dlog!(
            Info,
            "save",
            "this game has no {} slot: making {name} in {}",
            slot_of(name),
            profile.display()
        );
        profile.join(name)
    };
    let rel = rel_of(&saves, &dir).ok_or_else(|| {
        format!(
            "refused to write {} outside {}",
            dir.display(),
            saves.display()
        )
    })?;

    let mut all = files.to_vec();
    let blobs = !files.iter().any(|(f, _)| f == "blobs") && uses_blobs(&saves);
    if blobs {
        let count = files
            .iter()
            .filter(|(f, _)| f.bytes().all(|b| b.is_ascii_digit()))
            .count() as u32;
        all.push(("blobs".to_owned(), count.to_le_bytes().to_vec()));
    }

    let backup =
        backup(data, reason).map_err(|e| format!("the backup failed, nothing written: {e}"))?;
    fs::write(backup.join(CHANGED), format!("{rel}\n"))
        .map_err(|e| format!("could not note the change in the backup, nothing written: {e}"))?;

    let mine = versions(&dir).first().map_or(0, |v| v.0);
    let version = host_version
        .max(mine)
        .checked_add(1)
        .ok_or("version number overflow")?;
    write_version(&dir, version, &all).map_err(|e| {
        format!(
            "writing the save failed (your saves are in {}): {e}",
            backup.display()
        )
    })?;
    let removed = clear_old(&dir, version, None);
    dlog!(
        Info,
        "save",
        "took away {removed:?} of {} (they are in the backup {})",
        dir.display(),
        backup.display()
    );
    for gone in prune(data) {
        dlog!(
            Info,
            "save",
            "took away an old bc_coop backup: {}",
            gone.display()
        );
    }
    Ok(Installed {
        backup,
        container: dir,
        version,
        removed,
        blobs_added: blobs,
    })
}

/// Puts back what the last install changed, from the newest backup this
/// mod made: each changed container gets the backed-up version again as a
/// new highest version, and what was there is moved into the backup
/// (`bc_coop-undone`), so nothing is lost. A container the install made
/// new is moved there whole. The backup itself stays.
pub fn undo(data: &Path) -> Result<Vec<Installed>, String> {
    let saves = saves_dir(data);
    let backup = backups(&data.join(TITLE))
        .into_iter()
        .rev()
        .find(|b| b.2 && b.1.join(CHANGED).is_file())
        .map(|b| b.1)
        .ok_or("no backup made by bc_coop to put back")?;
    let list = fs::read_to_string(backup.join(CHANGED))
        .map_err(|e| format!("could not read {}: {e}", backup.join(CHANGED).display()))?;
    let mut done = Vec::new();
    for rel in list.lines().filter(|l| !l.trim().is_empty()) {
        let live = from_rel(&saves, rel)
            .ok_or_else(|| format!("refused the path {rel:?} in {}", backup.display()))?;
        let kept = from_rel(&backup.join("saves"), rel)
            .ok_or_else(|| format!("refused the path {rel:?}"))?;
        let name = rel.rsplit('/').next().unwrap_or(rel);
        let aside = backup.join(UNDONE).join(format!("{name}-{}", now_ns()));
        match versions(&kept).into_iter().next() {
            Some((old, vdir)) => {
                let files: Vec<(String, Vec<u8>)> = files_in(&vdir)
                    .into_iter()
                    .filter(|(n, _)| name_ok(n))
                    .map(|(n, p)| fs::read(&p).map(|b| (n, b)))
                    .collect::<io::Result<_>>()
                    .map_err(|e| format!("could not read the backup {}: {e}", vdir.display()))?;
                let version = versions(&live)
                    .first()
                    .map_or(0, |v| v.0)
                    .max(old)
                    .checked_add(1)
                    .ok_or("version number overflow")?;
                write_version(&live, version, &files)
                    .map_err(|e| format!("could not put {name} back: {e}"))?;
                let removed = clear_old(&live, version, Some(&aside));
                dlog!(
                    Info,
                    "save",
                    "put {name} v{old} back from {} as v{version}; moved {removed:?} into {}",
                    backup.display(),
                    aside.display()
                );
                done.push(Installed {
                    backup: backup.clone(),
                    container: live,
                    version,
                    removed,
                    blobs_added: false,
                });
            }
            None if live.is_dir() => {
                fs::create_dir_all(&aside)
                    .and_then(|()| fs::rename(&live, aside.join(name)))
                    .map_err(|e| format!("could not move {} aside: {e}", live.display()))?;
                dlog!(
                    Info,
                    "save",
                    "{name} was new: moved it into {}",
                    aside.display()
                );
                done.push(Installed {
                    backup: backup.clone(),
                    container: live,
                    version: 0,
                    removed: vec![name.to_owned()],
                    blobs_added: false,
                });
            }
            None => dlog!(Info, "save", "{name}: nothing to put back"),
        }
    }
    Ok(done)
}

// ---------------------------------------------------------------------------
// Transfer bookkeeping.

/// Which bytes of a save have come: sorted, merged, half-open ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ranges(Vec<(u32, u32)>);

impl Ranges {
    pub fn add(&mut self, start: u32, end: u32) {
        if start >= end {
            return;
        }
        let (mut s, mut e) = (start, end);
        let mut kept = Vec::with_capacity(self.0.len() + 1);
        for &(a, b) in &self.0 {
            if b < s || a > e {
                kept.push((a, b));
            } else {
                s = s.min(a);
                e = e.max(b);
            }
        }
        kept.push((s, e));
        kept.sort_unstable();
        self.0 = kept;
    }

    /// Bytes had.
    pub fn len(&self) -> u64 {
        self.0.iter().map(|&(a, b)| u64::from(b - a)).sum()
    }

    /// The first byte below `total` not had yet.
    pub fn first_missing(&self, total: u32) -> Option<u32> {
        let at = match self.0.first() {
            Some(&(0, e)) => e,
            _ => 0,
        };
        (at < total).then_some(at)
    }
}

/// The host's side of one transfer.
struct Serve {
    offer: SaveOffer,
    bytes: Vec<u8>,
    /// The next byte to send, and how far it may go.
    next: u32,
    limit: u32,
    last_want: Option<u32>,
    heard: Instant,
    chunks: u64,
}

impl Serve {
    fn new(offer: SaveOffer, bytes: Vec<u8>) -> Self {
        Serve {
            offer,
            bytes,
            next: 0,
            limit: 0,
            last_want: None,
            heard: Instant::now(),
            chunks: 0,
        }
    }

    fn total(&self) -> u32 {
        self.bytes.len() as u32
    }

    /// The guest wants bytes from `at` on. The same `at` again (or an
    /// earlier one) means bytes were lost: send from there again. A later
    /// one is progress: go on from where sending was.
    fn want(&mut self, at: u32) {
        let at = at.min(self.total());
        if at >= self.next || self.last_want.is_none_or(|w| at <= w) {
            self.next = at;
        }
        self.last_want = Some(at);
        self.limit = at.saturating_add(WINDOW).min(self.total());
        self.heard = Instant::now();
    }

    /// The chunks to send now: (offset, end).
    fn due(&mut self, max: usize) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        while out.len() < max && self.next < self.limit {
            let end = (self.next as usize + SAVE_CHUNK).min(self.bytes.len()) as u32;
            out.push((self.next, end));
            self.next = end;
        }
        self.chunks += out.len() as u64;
        out
    }
}

/// The guest's side of one transfer.
struct Receive {
    offer: SaveOffer,
    buf: Vec<u8>,
    got: Ranges,
    progress: Instant,
    /// When a want was last sent, and from where.
    wanted: Option<(Instant, u32)>,
    started: Instant,
}

impl Receive {
    fn new(offer: SaveOffer) -> Self {
        let total = offer.total() as usize;
        Receive {
            offer,
            buf: vec![0; total],
            got: Ranges::default(),
            progress: Instant::now(),
            wanted: None,
            started: Instant::now(),
        }
    }

    /// Takes a chunk; true when it brought new bytes.
    fn take(&mut self, at: u32, bytes: &[u8]) -> bool {
        let Some(end) = (at as usize).checked_add(bytes.len()) else {
            return false;
        };
        if end > self.buf.len() || bytes.is_empty() {
            return false;
        }
        let before = self.got.len();
        self.buf[at as usize..end].copy_from_slice(bytes);
        self.got.add(at, end as u32);
        let more = self.got.len() > before;
        if more {
            self.progress = Instant::now();
        }
        more
    }

    fn missing(&self) -> Option<u32> {
        self.got.first_missing(self.offer.total())
    }

    fn percent(&self) -> u64 {
        let total = u64::from(self.offer.total()).max(1);
        self.got.len() * 100 / total
    }

    /// Whether to send a want now: every 300 ms, or as soon as half a
    /// window has come since the last one.
    fn want_due(&self, now: Instant) -> Option<u32> {
        let at = self.missing()?;
        match self.wanted {
            None => Some(at),
            Some((t, last))
                if now.duration_since(t) >= WANT_EVERY || at >= last.saturating_add(WINDOW / 2) =>
            {
                Some(at)
            }
            _ => None,
        }
    }
}

/// A save received whole and checked, not yet loaded.
struct Got {
    offer: SaveOffer,
    files: Vec<(String, Vec<u8>)>,
    from: String,
    since: Instant,
}

#[derive(Default)]
enum Guest {
    #[default]
    Idle,
    Asking {
        since: Instant,
    },
    Receiving(Receive),
    Ready(Got),
    /// The guest's own save was put back (`save undo`), not yet loaded.
    Restored {
        since: Instant,
    },
    /// The game was told to load the save.
    Loading {
        at: Instant,
        from: String,
    },
}

// ---------------------------------------------------------------------------
// The feature.

#[derive(Default)]
pub struct SaveSync {
    /// Ask for the host's save on its own whenever it changes.
    follow: bool,
    /// The data folder given with `mod coop save dir`.
    dir_over: Option<PathBuf>,
    /// The data folder found, and why (`Some(None)`: looked, none found).
    data: Option<Option<(PathBuf, String)>>,

    // Host.
    stamp_at: Option<Instant>,
    stamp: Option<u64>,
    serving: Option<Serve>,
    next_id: u32,

    // Guest.
    state: Guest,
    /// The host's stamp last asked for.
    followed: Option<u64>,
    ask_now: bool,
    load_now: bool,
    /// The first load ask, told what it means: a second within
    /// [`CONFIRM_FOR`] loads.
    load_armed: Option<Instant>,
    undo_now: bool,
    last_error: Option<String>,

    // For the summary.
    sent: u32,
    received: u32,
    loaded: u32,
}

impl SaveSync {
    /// The data folder, found once (again after `save dir`).
    fn data_dir(&mut self) -> Option<PathBuf> {
        if self.data.is_none() {
            let cands = candidates(self.dir_over.as_deref());
            for (p, why) in &cands {
                dlog!(
                    Debug,
                    "save",
                    "data folder candidate {} ({why}): {}",
                    p.display(),
                    if data_of(p).is_some() {
                        "has saves"
                    } else {
                        "no saves"
                    }
                );
            }
            let found = pick_data(&cands);
            match &found {
                Some((p, why)) => dlog!(
                    Info,
                    "save",
                    "saves are in {} (found {why}; {})",
                    saves_dir(p).display(),
                    if crate::vicehook::active() {
                        "ViceHook"
                    } else {
                        "Larp"
                    }
                ),
                None => dlog!(
                    Warn,
                    "save",
                    "no save folder found among {} places: set one with `mod coop save dir <path>`",
                    cands.len()
                ),
            }
            self.data = Some(found);
        }
        self.data.clone().flatten().map(|(p, _)| p)
    }

    fn new_id(&mut self) -> u32 {
        if self.next_id == 0 {
            self.next_id = (now_ns() as u32) | 1;
        }
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.next_id
    }

    /// On the host, each second: names the newest save for the world
    /// message ([`coop_net::WorldState::save`]). Looks at the disk at most
    /// every 5 s.
    pub fn stamp(&mut self, _m: &Mod) -> Option<u64> {
        if self.stamp_at.is_some_and(|t| t.elapsed() < RESCAN_EVERY) {
            return self.stamp;
        }
        self.stamp_at = Some(Instant::now());
        let s = self
            .data_dir()
            .and_then(|d| newest(&saves_dir(&d)))
            .map(|c| stamp_of(&c));
        if s != self.stamp {
            dlog!(
                Info,
                "save",
                "this game's newest save changed: stamp {s:x?}"
            );
            self.stamp = s;
        }
        s
    }

    /// The host was asked for its save: offer the newest.
    fn offer(&mut self, f: &Frame) {
        let Some(data) = self.data_dir() else {
            dlog!(
                Warn,
                "save",
                "{} asked for this game's save, but there is no save folder",
                f.partner.name
            );
            return;
        };
        let Some(c) = newest(&saves_dir(&data)) else {
            dlog!(
                Warn,
                "save",
                "{} asked for this game's save, but there is no story save yet",
                f.partner.name
            );
            return;
        };
        let id = self.new_id();
        match read_offer(&c, id) {
            Ok((offer, bytes)) => {
                let sent = f.session.send_save_offer(&offer);
                dlog!(
                    Info,
                    "save",
                    "offering {} v{} ({:?}, {} bytes in {} files, crc {:08x}) as save {id}: {}",
                    offer.name,
                    offer.version,
                    c.title.as_deref().unwrap_or("?"),
                    bytes.len(),
                    offer.files.len(),
                    offer.crc,
                    if sent { "sent" } else { "could not be sent" }
                );
                if sent {
                    self.serving = Some(Serve::new(offer, bytes));
                }
            }
            Err(e) => dlog!(Warn, "save", "could not read {}: {e}", c.dir.display()),
        }
    }

    fn ask(&mut self, f: &Frame) {
        if f.hosting {
            return;
        }
        if f.session.send_save_ask() {
            dlog!(Info, "save", "asked {} for their save", f.partner.name);
            self.followed = f
                .partner
                .world
                .as_ref()
                .and_then(|w| w.save)
                .or(self.followed);
            self.state = Guest::Asking {
                since: Instant::now(),
            };
        } else {
            dlog!(
                Warn,
                "save",
                "could not ask {} for their save",
                f.partner.name
            );
        }
    }

    /// The guest's transfer: chunks in, wants out, the check at the end.
    fn receive(&mut self, m: &Mod, f: &Frame) {
        let chunks = f.session.take_save_chunks();
        let Guest::Receiving(r) = &mut self.state else {
            return;
        };
        let mut stray = 0;
        for (id, at, bytes) in chunks {
            if id != r.offer.id || !r.take(at, &bytes) {
                stray += 1;
            }
        }
        if stray > 0 {
            dlog!(
                Debug,
                "save",
                "{stray} chunks were old, doubled or out of range"
            );
        }
        let now = Instant::now();
        if let Some(at) = r.want_due(now) {
            f.session.send_save_want(r.offer.id, at);
            r.wanted = Some((now, at));
        }
        if r.missing().is_some() {
            if r.progress.elapsed() >= GIVE_UP_AFTER {
                let (id, pct) = (r.offer.id, r.percent());
                dlog!(
                    Warn,
                    "save",
                    "gave up on save {id} at {pct}%: nothing new for 60 s"
                );
                f.session.send_save_done(id, false);
                m.notify(
                    &format!("co-op: {}'s save stopped coming ({pct}%)", f.partner.name),
                    6000,
                );
                self.last_error = Some(format!("the transfer stopped at {pct}%"));
                self.state = Guest::Idle;
            }
            return;
        }
        let crc = coop_net::crc32(&r.buf);
        let (id, took) = (r.offer.id, r.started.elapsed());
        let files = (crc == r.offer.crc)
            .then(|| split(&r.offer, &r.buf))
            .flatten();
        f.session.send_save_done(id, files.is_some());
        let Some(files) = files else {
            dlog!(
                Warn,
                "save",
                "save {id} came whole but does not check out (crc {crc:08x}, {:08x} offered)",
                r.offer.crc
            );
            m.notify(
                "co-op: the host's save arrived damaged: try `mod coop save get` again",
                6000,
            );
            self.last_error = Some("the save arrived damaged".into());
            self.state = Guest::Idle;
            return;
        };
        let offer = r.offer.clone();
        dlog!(
            Info,
            "save",
            "save {id} ({} v{}, {} bytes) arrived whole in {:.1} s",
            offer.name,
            offer.version,
            offer.total(),
            took.as_secs_f32()
        );
        self.received += 1;
        self.last_error = None;
        m.notify(&format!("co-op: {}'s save arrived", f.partner.name), 4000);
        self.load_armed = None;
        self.state = Guest::Ready(Got {
            offer,
            files,
            from: f.partner.name.clone(),
            since: Instant::now(),
        });
    }

    /// Writes the received save (or, after an undo, the guest's own one is
    /// already back) and has the game load it. Only on the player's ask.
    fn load(&mut self, m: &Mod, f: &Frame) {
        let data = self.data_dir();
        if !matches!(self.state, Guest::Ready(_) | Guest::Restored { .. }) {
            m.notify(
                "co-op: no host save received yet (`mod coop save get`)",
                5000,
            );
            return;
        }
        if f.local_scene {
            m.notify("co-op: load the save after the cutscene", 5000);
            return;
        }
        if f.me_state.is_some_and(|s| s.vehicle.is_some()) {
            m.notify("co-op: get out of the vehicle to load the save", 5000);
            return;
        }
        // The host's save plays the host's character: after it this player
        // is the same one as the host. Said once, and loaded on a second ask.
        if matches!(self.state, Guest::Ready(_)) && self.load_armed.take().is_none_or(|t| t.elapsed() > CONFIRM_FOR) {
            let who = f.partner.role.map_or("the host's character".to_owned(), |r| r.name().to_owned());
            let text = same_character_warning(&f.partner.name, &who);
            dlog!(Info, "save", "load asked: told first: {text}");
            m.notify(&format!("co-op: {text}"), 12_000);
            self.load_armed = Some(Instant::now());
            return;
        }
        let from = match &self.state {
            Guest::Ready(got) => {
                let Some(data) = data else {
                    m.notify(
                        "co-op: no save folder found: set it with `mod coop save dir <path>`",
                        8000,
                    );
                    return;
                };
                let reason = format!("{OUR_REASON} loaded {}'s save", got.from);
                match install(
                    &data,
                    &got.offer.name,
                    got.offer.version,
                    &got.files,
                    &reason,
                ) {
                    Ok(done) => dlog!(
                        Info,
                        "save",
                        "wrote {}'s save into {} as v{} (old versions taken away: {:?}; blobs made: {}); the saves as they were are in {} (`mod coop save undo` puts them back)",
                        got.from,
                        done.container.display(),
                        done.version,
                        done.removed,
                        done.blobs_added,
                        done.backup.display()
                    ),
                    Err(e) => {
                        dlog!(Warn, "save", "could not write {}'s save: {e}", got.from);
                        m.notify(
                            &format!("co-op: could not write the host's save: {e}"),
                            8000,
                        );
                        self.last_error = Some(e);
                        return;
                    }
                }
                format!("{}'s", got.from)
            }
            _ => "your own".to_owned(),
        };
        let what = format!("{from} save");
        m.notify(
            &format!("co-op: loading {what}: unsaved progress is lost"),
            8000,
        );
        dlog!(
            Info,
            "save",
            "loading {what}; whether the emulator notices a save written while the game runs is not known"
        );
        let r = nat!(m, _REQUEST_STORY_RESUME, &Args::new().uint(STORY_RESUME));
        dlog!(
            Info,
            "save",
            "_REQUEST_STORY_RESUME({STORY_RESUME:#x}) {}",
            if r.is_some() {
                "called"
            } else {
                "could not be called"
            }
        );
        if r.is_some() {
            self.loaded += 1;
        } else {
            m.notify(
                "co-op: the save is written: load it with Load Game in the pause menu",
                10000,
            );
        }
        self.state = Guest::Loading {
            at: Instant::now(),
            from,
        };
    }

    /// Puts the guest's own save back from the newest bc_coop backup.
    fn undo(&mut self, m: &Mod) {
        let Some(data) = self.data_dir() else {
            m.notify(
                "co-op: no save folder found: set it with `mod coop save dir <path>`",
                8000,
            );
            return;
        };
        match undo(&data) {
            Ok(done) if done.is_empty() => m.notify("co-op: nothing to put back", 5000),
            Ok(done) => {
                for d in &done {
                    dlog!(
                        Info,
                        "save",
                        "undo: {} is v{} again from {} (moved aside: {:?})",
                        d.container.display(),
                        d.version,
                        d.backup.display(),
                        d.removed
                    );
                }
                m.notify("co-op: your own save is back: load it from the co-op menu or `mod coop save load`", 8000);
                self.state = Guest::Restored {
                    since: Instant::now(),
                };
            }
            Err(e) => {
                dlog!(Warn, "save", "undo failed: {e}");
                m.notify(&format!("co-op: could not put your save back: {e}"), 8000);
                self.last_error = Some(e);
            }
        }
    }
    /// After the load had time: how to check it.
    pub(crate) fn offline_due(&self) -> bool {
        self.undo_now || matches!(&self.state, Guest::Loading { at, .. } if at.elapsed() >= LOAD_TAKES)
    }

    fn after_load(&mut self, m: &Mod) {
        if let Guest::Loading { at, from } = &self.state
            && at.elapsed() >= LOAD_TAKES
        {
            dlog!(
                Info,
                "save",
                "load of {from} save asked for {} s ago",
                at.elapsed().as_secs()
            );
            m.notify(&format!("co-op: if this is not {from} progress, quit to the main menu and Load Game, or restart the game"), 12000);
            self.state = Guest::Idle;
        }
    }

    fn status(&self) -> String {
        let place = match &self.data {
            None => "save folder not looked for yet".to_owned(),
            Some(None) => "no save folder found".to_owned(),
            Some(Some((p, why))) => format!("saves in {} ({why})", saves_dir(p).display()),
        };
        let state = match &self.state {
            Guest::Idle => "idle".to_owned(),
            Guest::Asking { .. } => "asking the host".to_owned(),
            Guest::Receiving(r) => format!("receiving {} ({}%)", r.offer.name, r.percent()),
            Guest::Ready(g) => format!(
                "{}'s save {} v{} ready to load",
                g.from, g.offer.name, g.offer.version
            ),
            Guest::Restored { .. } => "your own save put back, ready to load".to_owned(),
            Guest::Loading { from, .. } => format!("loading {from} save"),
        };
        let serving = self.serving.as_ref().map_or(String::new(), |s| {
            format!("; sending {} to the guest", s.offer.name)
        });
        let err = self
            .last_error
            .as_ref()
            .map_or(String::new(), |e| format!("; last problem: {e}"));
        format!(
            "follow {}; {state}{serving}; {place}{err}",
            if self.follow { "on" } else { "off" }
        )
    }
}

impl Feature for SaveSync {
    fn name(&self) -> &'static str {
        "savesync"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        let name = f.partner.name.as_str();
        if f.hosting {
            if let Some(s) = &mut self.serving {
                if s.heard.elapsed() >= SERVE_FOR {
                    dlog!(
                        Info,
                        "save",
                        "dropped save {}: no word from the guest for 2 min",
                        s.offer.id
                    );
                    self.serving = None;
                } else {
                    for (at, end) in s.due(CHUNKS_PER_FRAME) {
                        f.session.send_save_chunk(
                            s.offer.id,
                            at,
                            &s.bytes[at as usize..end as usize],
                        );
                    }
                }
            }
            return None;
        }

        if std::mem::take(&mut self.undo_now) {
            self.undo(m);
        }

        // Guest.
        if self.ask_now {
            self.ask_now = false;
            self.ask(f);
        }
        let host_stamp = f.partner.world.as_ref().and_then(|w| w.save);
        if self.follow
            && matches!(self.state, Guest::Idle | Guest::Ready(_))
            && let Some(s) = host_stamp
            && self.followed != Some(s)
        {
            dlog!(
                Info,
                "save",
                "{name}'s save changed (stamp {s:x}): following it"
            );
            self.ask(f);
        }
        if let Guest::Asking { since } = self.state
            && since.elapsed() >= ASK_FOR
        {
            dlog!(Warn, "save", "{name} did not offer a save in 15 s");
            m.notify(&format!("co-op: {name} has no save to send"), 5000);
            self.last_error = Some("the host offered no save".into());
            self.state = Guest::Idle;
        }
        if matches!(self.state, Guest::Receiving(_)) {
            self.receive(m, f);
        } else {
            // Leftovers of an earlier transfer.
            let _ = f.session.take_save_chunks();
        }
        // Loading throws unsaved progress away: only ever on the player's
        // own ask (menu or command), never from the interact key.
        if std::mem::take(&mut self.load_now) {
            self.load(m, f);
        }
        self.after_load(m);

        match &self.state {
            Guest::Asking { .. } => Some((format!("Asking {name} for their save..."), false)),
            Guest::Receiving(r) => Some((format!("Receiving {name}'s save: {}%", r.percent()), false)),
            Guest::Ready(g) if g.since.elapsed() < PROMPT_FOR => Some(("Host's save ready: load it from the co-op menu (Host's save) or `mod coop save load`".to_owned(), false)),
            Guest::Restored { since } if since.elapsed() < PROMPT_FOR => Some(("Your own save is back: load it from the co-op menu (Host's save) or `mod coop save load`".to_owned(), false)),
            Guest::Loading { from, .. } => Some((format!("Loading {from} save..."), false)),
            _ => None,
        }
    }

    fn idle(&mut self, m: &Mod, _me: Option<Guid>) {
        if std::mem::take(&mut self.undo_now) {
            self.undo(m);
        }
        self.after_load(m);
    }

    fn on_event(&mut self, m: &Mod, f: &Frame, e: &Event) {
        match e {
            Event::SaveAsked if f.hosting => self.offer(f),
            Event::SaveWanted { id, at } if f.hosting => match &mut self.serving {
                Some(s) if s.offer.id == *id => s.want(*at),
                _ => dlog!(Debug, "save", "want of save {id} at {at}: not being sent"),
            },
            Event::SaveDone { id, ok } if f.hosting => {
                if self.serving.as_ref().is_some_and(|s| s.offer.id == *id) {
                    let s = self.serving.take();
                    let chunks = s.map_or(0, |s| s.chunks);
                    dlog!(
                        Info,
                        "save",
                        "{} {} save {id} ({chunks} chunks sent)",
                        f.partner.name,
                        if *ok { "has" } else { "gave up on" }
                    );
                    if *ok {
                        self.sent += 1;
                        m.notify(&format!("co-op: {} has your save", f.partner.name), 4000);
                    }
                }
            }
            Event::SaveOffered(offer) if !f.hosting => {
                let wanted = matches!(self.state, Guest::Asking { .. } | Guest::Receiving(_));
                if !wanted {
                    dlog!(
                        Debug,
                        "save",
                        "ignored offer {} of {}: not asked for",
                        offer.id,
                        offer.name
                    );
                } else if !offer.is_sane()
                    || !name_ok(&offer.name)
                    || !is_story(&offer.name)
                    || offer.files.iter().any(|(n, _)| !name_ok(n))
                {
                    dlog!(Warn, "save", "refused offer {}: {offer:?}", offer.id);
                    f.session.send_save_done(offer.id, false);
                    self.state = Guest::Idle;
                } else {
                    dlog!(
                        Info,
                        "save",
                        "{} offers {} v{} ({} bytes, {} files) as save {}",
                        f.partner.name,
                        offer.name,
                        offer.version,
                        offer.total(),
                        offer.files.len(),
                        offer.id
                    );
                    self.followed = Some(offer.stamp);
                    self.state = Guest::Receiving(Receive::new(offer.clone()));
                }
            }
            _ => {}
        }
    }

    fn menu(&mut self, ui: &mut Ui, connected: bool) {
        ui.submenu("Host's save", |ui| {
            if ui.toggle(
                "Follow the host's save (overwrites your slot)",
                &mut self.follow,
            ) {
                dlog!(Info, "save", "follow the host's save: {}", self.follow);
            }
            if connected && ui.button("Get the host's save now") {
                self.ask_now = true;
            }
            let armed = self.load_armed.is_some_and(|t| t.elapsed() <= CONFIRM_FOR);
            if connected
                && matches!(self.state, Guest::Ready(_) | Guest::Restored { .. })
                && ui.button(if armed {
                    "Yes, load it (you'll play the host's character)"
                } else {
                    "Load it now (unsaved progress is lost)"
                })
            {
                self.load_now = true;
            }
            if ui.button("Undo: put my own save back") {
                self.undo_now = true;
            }
            ui.info("State", self.status());
        });
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        let [first, rest @ ..] = words else {
            return None;
        };
        if !first.eq_ignore_ascii_case("save") {
            return None;
        }
        let lower: Vec<String> = rest.iter().map(|w| w.to_ascii_lowercase()).collect();
        let lower: Vec<&str> = lower.iter().map(String::as_str).collect();
        Some(match lower.as_slice() {
            ["follow", "on"] => {
                self.follow = true;
                dlog!(Info, "save", "follow the host's save: on");
                Ok("following the host's save: each new one is fetched; load it with `mod coop save load` (your saves are backed up first)".into())
            }
            ["follow", "off"] => {
                self.follow = false;
                dlog!(Info, "save", "follow the host's save: off");
                Ok("not following the host's save".into())
            }
            ["get"] => {
                self.ask_now = true;
                Ok("asking the host for their save (as a guest, while connected)".into())
            }
            ["load"] => {
                self.load_now = true;
                let armed = self.load_armed.is_some_and(|t| t.elapsed() <= CONFIRM_FOR);
                Ok(if matches!(self.state, Guest::Ready(_)) && !armed {
                    format!("you'd play the host's character after loading: ask again within {} s to load (unsaved progress is lost)", CONFIRM_FOR.as_secs())
                } else {
                    "loading the save (while connected, out of cutscenes and vehicles; unsaved progress is lost)".into()
                })
            }
            ["undo"] => {
                self.undo_now = true;
                Ok("putting your own save back from the newest bc_coop backup".into())
            }
            ["status"] | [] => Ok(self.status()),
            ["dir", ..] if rest.len() > 1 => {
                let p = PathBuf::from(rest[1..].join(" "));
                let ok = data_of(&p).is_some();
                self.dir_over = Some(p.clone());
                self.data = None;
                if ok {
                    Ok(format!("save folder set: {}", p.display()))
                } else {
                    Err(format!(
                        "set, but {} has no {TITLE}\\saves: other places are tried after it",
                        p.display()
                    ))
                }
            }
            _ => Err("save follow on|off | get | load | undo | status | dir <path>".into()),
        })
    }

    fn reset(&mut self, _m: &Mod, _me: Option<Guid>) {
        self.serving = None;
        self.ask_now = false;
        self.load_now = false;
        self.load_armed = None;
        self.undo_now = false;
        if matches!(self.state, Guest::Asking { .. } | Guest::Receiving(_)) {
            self.state = Guest::Idle;
        }
    }

    fn natives(&self) -> &'static [(&'static str, u64)] {
        NATIVES
    }

    fn experimental(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        format!(
            "{}; saves sent {}, received {}, loaded {}",
            self.status(),
            self.sent,
            self.received,
            self.loaded
        )
    }
}

/// A second load ask within this long loads.
const CONFIRM_FOR: Duration = Duration::from_secs(15);

/// What loading the host's save does to who this player plays.
pub fn same_character_warning(host: &str, who: &str) -> String {
    format!(
        "after loading {host}'s save you play {who}, the same character as {host} (the game can't switch you back yet). Load again within {} s to go ahead",
        CONFIRM_FOR.as_secs()
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_same_character_warning_names_both() {
        let w = same_character_warning("Hana", "Lucia");
        assert!(w.contains("Hana's save") && w.contains("you play Lucia") && w.contains("within 15 s"));
    }

    use super::*;

    /// A fresh temporary folder, taken away when dropped.
    struct Tmp(PathBuf);

    impl Tmp {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "bc_coop-savesync-{tag}-{}-{}",
                std::process::id(),
                now_ns()
            ));
            fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn header(time: u32, name: &str) -> Vec<u8> {
        let mut h = vec![0u8; 296];
        h[0x10..0x14].copy_from_slice(&time.to_le_bytes());
        for (i, u) in name.encode_utf16().enumerate() {
            h[0x24 + 2 * i..0x26 + 2 * i].copy_from_slice(&u.to_le_bytes());
        }
        h
    }

    fn slots(data: &Path) -> PathBuf {
        saves_dir(data)
            .join("0009000000000001")
            .join("00000000-0000-0000-0000-00007952987a")
    }

    /// Writes a container version with files `0`, `1`, `manifest` (and `blobs`).
    fn put(data: &Path, name: &str, v: u32, time: u32, blobs: bool) -> PathBuf {
        let vdir = slots(data).join(name).join(format!("v{v}"));
        fs::create_dir_all(&vdir).unwrap();
        fs::write(vdir.join("0"), format!("data of {name} v{v}")).unwrap();
        fs::write(vdir.join("1"), header(time, &format!("(Autosave) {name}"))).unwrap();
        fs::write(vdir.join("manifest"), b"manifest").unwrap();
        if blobs {
            fs::write(vdir.join("blobs"), 2u32.to_le_bytes()).unwrap();
        }
        vdir
    }

    #[test]
    fn header_time_and_name_are_read() {
        let (t, n) = read_header(&header(1_797_512_490, "(Autosave) Top Billing"));
        assert_eq!(t, Some(1_797_512_490));
        assert_eq!(n.as_deref(), Some("(Autosave) Top Billing"));
        assert_eq!(read_header(&[0; 8]), (None, None));
    }

    #[test]
    fn the_newest_story_container_is_found() {
        let t = Tmp::new("newest");
        put(&t.0, "SARC0000~aa", 8, 100, true);
        put(&t.0, "SARC0001~bb", 9, 300, true);
        put(&t.0, "SARC0015~cc", 2254, 200, true);
        // Profile data is never a story save, however new.
        put(&t.0, "Player~dd", 42, 999, true);
        // An older version folder beside the current one is not the current one.
        fs::create_dir_all(slots(&t.0).join("SARC0015~cc").join("v12")).unwrap();
        let all = story_containers(&saves_dir(&t.0));
        assert_eq!(all.len(), 3);
        let c = newest(&saves_dir(&t.0)).unwrap();
        assert_eq!(c.name, "SARC0001~bb");
        assert_eq!(c.version, 9);
        assert_eq!(c.title.as_deref(), Some("(Autosave) SARC0001~bb"));
        let s15 = all.iter().find(|c| c.name == "SARC0015~cc").unwrap();
        assert_eq!(s15.version, 2254);
        assert!(newest(&t.0.join("nowhere")).is_none());
    }

    #[test]
    fn an_offer_names_every_file_with_its_crc() {
        let t = Tmp::new("offer");
        put(&t.0, "SARC0015~cc", 7, 100, true);
        let c = newest(&saves_dir(&t.0)).unwrap();
        let (offer, bytes) = read_offer(&c, 5).unwrap();
        assert!(offer.is_sane());
        let names: Vec<&str> = offer.files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["0", "1", "blobs", "manifest"]);
        assert_eq!(offer.total() as usize, bytes.len());
        assert_eq!(offer.crc, coop_net::crc32(&bytes));
        assert_eq!((offer.id, offer.version, offer.stamp), (5, 7, stamp_of(&c)));
        let files = split(&offer, &bytes).unwrap();
        assert_eq!(
            files[0],
            ("0".to_owned(), b"data of SARC0015~cc v7".to_vec())
        );
        assert_eq!(files[2].1, 2u32.to_le_bytes());
        assert!(split(&offer, &bytes[1..]).is_none());
    }

    #[test]
    fn the_stamp_changes_with_a_new_save() {
        let t = Tmp::new("stamp");
        put(&t.0, "SARC0015~cc", 7, 100, false);
        let a = stamp_of(&newest(&saves_dir(&t.0)).unwrap());
        assert_eq!(a, stamp_of(&newest(&saves_dir(&t.0)).unwrap()));
        fs::remove_dir_all(slots(&t.0).join("SARC0015~cc").join("v7")).unwrap();
        put(&t.0, "SARC0015~cc", 8, 100, false);
        assert_ne!(a, stamp_of(&newest(&saves_dir(&t.0)).unwrap()));
    }

    #[test]
    fn ranges_merge_and_find_the_first_gap() {
        let mut r = Ranges::default();
        assert_eq!(r.first_missing(10), Some(0));
        r.add(4, 6);
        assert_eq!(r.first_missing(10), Some(0));
        r.add(0, 2);
        r.add(0, 2);
        assert_eq!(r.first_missing(10), Some(2));
        assert_eq!(r.len(), 4);
        r.add(2, 4);
        assert_eq!(r, Ranges(vec![(0, 6)]));
        r.add(8, 10);
        r.add(5, 9);
        assert_eq!(r, Ranges(vec![(0, 10)]));
        assert_eq!(r.first_missing(10), None);
        r.add(3, 3);
        assert_eq!(r.len(), 10);
    }

    fn offer_of(bytes: &[u8]) -> SaveOffer {
        SaveOffer {
            id: 9,
            name: "SARC0015~cc".into(),
            version: 3,
            files: vec![("0".into(), bytes.len() as u32)],
            crc: coop_net::crc32(bytes),
            stamp: 1,
        }
    }

    #[test]
    fn chunks_out_of_order_and_doubled_make_the_save() {
        let bytes: Vec<u8> = (0..5000u32).map(|i| (i * 7) as u8).collect();
        let mut s = Serve::new(offer_of(&bytes), bytes.clone());
        assert!(s.due(48).is_empty(), "nothing is sent before a want");
        let mut r = Receive::new(offer_of(&bytes));
        let at = r.want_due(Instant::now()).unwrap();
        s.want(at);
        let mut chunks = s.due(48);
        assert_eq!(chunks.len(), 5000usize.div_ceil(SAVE_CHUNK));
        chunks.reverse();
        // One lost on the way, one doubled.
        let lost = chunks.remove(2);
        chunks.push(chunks[0]);
        for (a, e) in chunks {
            r.take(a, &bytes[a as usize..e as usize]);
        }
        assert_eq!(r.missing(), Some(lost.0));
        assert!(!r.take(4990, &[0; 20]), "past the end");
        // The want moves up to the gap (progress), then comes again: resent.
        s.want(lost.0);
        assert!(s.due(48).is_empty());
        s.want(lost.0);
        let again = s.due(48);
        assert_eq!(again[0], lost);
        for (a, e) in again {
            r.take(a, &bytes[a as usize..e as usize]);
        }
        assert_eq!(r.missing(), None);
        assert_eq!(r.percent(), 100);
        assert_eq!(r.buf, bytes);
        assert_eq!(coop_net::crc32(&r.buf), r.offer.crc);
    }

    #[test]
    fn the_host_keeps_a_window_and_goes_on_with_progress() {
        let bytes = vec![1u8; 300_000];
        let mut s = Serve::new(offer_of(&bytes), bytes);
        s.want(0);
        let first: Vec<_> = (0..10).flat_map(|_| s.due(48)).collect();
        assert_eq!(
            first.last().unwrap().1,
            WINDOW.div_ceil(SAVE_CHUNK as u32) * SAVE_CHUNK as u32
        );
        // Progress: the guest has 40 KB; sending goes on, not back.
        let next = s.next;
        s.want(40_000);
        assert_eq!(s.next, next);
        assert!(s.limit == 40_000 + WINDOW);
        // The same want again: lost bytes, send from there.
        s.want(40_000);
        assert_eq!(s.next, 40_000);
    }

    #[test]
    fn install_backs_up_bumps_the_version_and_takes_old_ones_away() {
        let t = Tmp::new("install");
        put(&t.0, "SARC0015~cc", 10, 100, true);
        put(&t.0, "SARC0001~bb", 4, 100, true);
        fs::create_dir_all(slots(&t.0).join("SARC0015~cc").join("v9")).unwrap();
        let files = vec![
            ("0".to_owned(), b"host data".to_vec()),
            ("1".to_owned(), header(500, "(Autosave) Host")),
            ("manifest".to_owned(), b"m".to_vec()),
        ];
        let done = install(
            &t.0,
            "SARC0015~cc",
            30,
            &files,
            "Before bc_coop loaded \"Ann\"'s save",
        )
        .unwrap();
        assert_eq!(done.version, 31);
        assert!(done.blobs_added);
        let dir = slots(&t.0).join("SARC0015~cc");
        let left: Vec<String> = subdirs(&dir).into_iter().map(|(n, _)| n).collect();
        assert_eq!(left, ["v31"]);
        assert_eq!(fs::read(dir.join("v31").join("0")).unwrap(), b"host data");
        assert_eq!(
            fs::read(dir.join("v31").join("blobs")).unwrap(),
            2u32.to_le_bytes()
        );
        // The other slot is untouched.
        assert!(
            slots(&t.0)
                .join("SARC0001~bb")
                .join("v4")
                .join("0")
                .is_file()
        );

        // The backup: VODKA's format, with the old versions in it.
        let name = done
            .backup
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert!(name.starts_with("saves-backup-v1-"));
        assert_eq!(done.backup.parent().unwrap(), t.0.join(TITLE));
        let json = fs::read_to_string(done.backup.join("backup.json")).unwrap();
        assert_eq!(
            json,
            format!(
                "{{\"id\":\"{name}\",\"reason\":\"Before bc_coop loaded \\\"Ann\\\"'s save\",\"slots\":2}}"
            )
        );
        let old = done
            .backup
            .join("saves")
            .join("0009000000000001")
            .join("00000000-0000-0000-0000-00007952987a")
            .join("SARC0015~cc");
        assert_eq!(
            fs::read(old.join("v10").join("0")).unwrap(),
            b"data of SARC0015~cc v10"
        );
        assert!(old.join("v9").is_dir());

        // The guest's own version is higher than the host's: it goes above that.
        let again = install(&t.0, "SARC0015~cc", 5, &files, "again").unwrap();
        assert_eq!(again.version, 32);
        assert_ne!(again.backup, done.backup, "backups are never overwritten");
        assert!(done.backup.join("backup.json").is_file());
    }

    #[test]
    fn install_finds_the_slot_and_keeps_a_sent_blobs() {
        let t = Tmp::new("slot");
        // Larp-style saves (no blobs), and a slot under another hash.
        put(&t.0, "SARC0015~guest", 3, 100, false);
        let files = vec![
            ("0".to_owned(), b"d".to_vec()),
            ("blobs".to_owned(), 1u32.to_le_bytes().to_vec()),
        ];
        let done = install(&t.0, "SARC0015~host", 3, &files, "r").unwrap();
        assert!(!done.blobs_added);
        assert_eq!(done.container, slots(&t.0).join("SARC0015~guest"));
        assert_eq!(
            fs::read(done.container.join("v4").join("blobs")).unwrap(),
            1u32.to_le_bytes()
        );

        // A new slot goes beside the others; no blobs made where the game keeps none.
        let t = Tmp::new("slot2");
        put(&t.0, "SARC0015~guest", 3, 100, false);
        let done = install(
            &t.0,
            "SARC0002~new",
            1,
            &[("0".to_owned(), b"x".to_vec())],
            "r",
        )
        .unwrap();
        assert_eq!(done.container, slots(&t.0).join("SARC0002~new"));
        assert!(!done.container.join("v2").join("blobs").exists());
    }

    #[test]
    fn install_refuses_bad_names_and_writes_nothing() {
        let t = Tmp::new("bad");
        put(&t.0, "SARC0015~cc", 1, 100, false);
        let ok = vec![("0".to_owned(), b"x".to_vec())];
        for name in [
            "..",
            "a/b",
            "a\\b",
            "SARC/../x",
            "Player~dd",
            "",
            "SARC0015~cc/..",
        ] {
            assert!(install(&t.0, name, 1, &ok, "r").is_err(), "{name:?}");
        }
        for file in ["../x", "..", "a/b", "c:\\x", ".bc_coop-tmp-1"] {
            assert!(
                install(
                    &t.0,
                    "SARC0015~cc",
                    1,
                    &[(file.to_owned(), b"x".to_vec())],
                    "r"
                )
                .is_err(),
                "{file:?}"
            );
        }
        assert!(
            install(
                &t.0,
                "SARC0015~cc",
                1,
                &[("0".to_owned(), vec![]), ("0".to_owned(), vec![])],
                "r"
            )
            .is_err()
        );
        assert!(install(&t.0, "SARC0015~cc", 1, &[], "r").is_err());
        // Nothing written, nothing backed up.
        let title: Vec<String> = subdirs(&t.0.join(TITLE))
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(title, ["saves"]);
        assert!(slots(&t.0).join("SARC0015~cc").join("v1").is_dir());
        // No saves folder at all.
        let empty = Tmp::new("empty");
        assert!(install(&empty.0, "SARC0015~cc", 1, &ok, "r").is_err());
    }

    #[test]
    fn the_data_folder_is_found_in_order() {
        let t = Tmp::new("data");
        let a = t.0.join("a");
        let b = t.0.join("b").join("data");
        fs::create_dir_all(saves_dir(&b)).unwrap();
        let picked = pick_data(&[(a, "first".into()), (b.clone(), "second".into())]).unwrap();
        assert_eq!(picked, (b.clone(), "second".to_owned()));
        // The title or saves folder given in place of the data folder.
        assert_eq!(data_of(&b.join(TITLE)), Some(b.clone()));
        assert_eq!(data_of(&saves_dir(&b)), Some(b.clone()));
        assert_eq!(data_of(&t.0), None);
    }

    #[test]
    fn names_windows_keeps_or_that_end_badly_are_refused() {
        for bad in [
            "CON",
            "con",
            "Nul.txt",
            "aux",
            "PRN.x.y",
            "COM1",
            "com9.dat",
            "LPT3",
            "lpt1.",
            "a.",
            "SARC0015~cc.",
            "a b",
            "x ",
            "..",
        ] {
            assert!(!name_ok(bad), "{bad:?}");
        }
        for good in [
            "0",
            "1",
            "blobs",
            "manifest",
            "SARC0015~f3ad35e1a05a7da0",
            "COM10",
            "COM0",
            "CONSOLE",
            "LPT",
            "nul_x",
            "v2254",
            ".hidden",
        ] {
            assert!(name_ok(good), "{good:?}");
        }
    }

    /// Sets when a container's data file was written.
    fn touch(vdir: &Path, secs: u64) {
        let f = fs::File::options()
            .write(true)
            .open(vdir.join("0"))
            .unwrap();
        f.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }

    #[test]
    fn install_writes_into_the_profile_in_use() {
        let t = Tmp::new("profiles");
        // An old profile with the very slot, and the one in use without it.
        let old = saves_dir(&t.0).join("0009000000000001").join("aaaa");
        let used = saves_dir(&t.0).join("0009000000000002").join("bbbb");
        for (profile, name, secs) in [
            (&old, "SARC0015~cc", 1_000_000),
            (&used, "SARC0001~bb", 2_000_000),
        ] {
            let vdir = profile.join(name).join("v3");
            fs::create_dir_all(&vdir).unwrap();
            fs::write(vdir.join("0"), b"d").unwrap();
            touch(&vdir, secs);
        }
        assert_eq!(active_profile(&saves_dir(&t.0)), Some(used.clone()));
        let done = install(
            &t.0,
            "SARC0015~cc",
            7,
            &[("0".to_owned(), b"host".to_vec())],
            "r",
        )
        .unwrap();
        assert_eq!(done.container, used.join("SARC0015~cc"));
        assert!(
            old.join("SARC0015~cc").join("v3").is_dir(),
            "the other profile is untouched"
        );
    }

    #[test]
    fn undo_puts_the_old_save_back_and_keeps_everything() {
        let t = Tmp::new("undo");
        put(&t.0, "SARC0015~cc", 10, 100, false);
        let host = vec![("0".to_owned(), b"host data".to_vec())];
        let reason = format!("{OUR_REASON} loaded Ann's save");
        let done = install(&t.0, "SARC0015~cc", 30, &host, &reason).unwrap();
        assert_eq!(done.version, 31);
        // A slot the install made new.
        let made = install(&t.0, "SARC0003~new", 1, &host, &reason).unwrap();
        assert_eq!(
            fs::read_to_string(made.backup.join(CHANGED))
                .unwrap()
                .trim(),
            "0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0003~new"
        );

        let back = undo(&t.0).unwrap();
        assert_eq!(back.len(), 1);
        assert!(
            !made.container.exists(),
            "the new slot is moved out of the way"
        );
        let aside = subdirs(&made.backup.join(UNDONE));
        assert_eq!(aside.len(), 1);
        assert!(
            aside[0]
                .1
                .join("SARC0003~new")
                .join("v2")
                .join("0")
                .is_file()
        );

        // Once more: the slot written over gets its own save back as v32.
        let back = undo(&t.0);
        // The newest bc_coop backup is still the second one: nothing left to put back there.
        assert!(back.is_ok());
        fs::remove_dir_all(&made.backup).unwrap();
        let back = undo(&t.0).unwrap();
        assert_eq!(back[0].version, 32);
        let dir = slots(&t.0).join("SARC0015~cc");
        assert_eq!(
            fs::read(dir.join("v32").join("0")).unwrap(),
            b"data of SARC0015~cc v10"
        );
        assert_eq!(subdirs(&dir).len(), 1);
        let moved = subdirs(&done.backup.join(UNDONE));
        assert_eq!(
            fs::read(moved[0].1.join("v31").join("0")).unwrap(),
            b"host data",
            "the host's save is kept in the backup"
        );
        assert!(done.backup.join("saves").is_dir() && done.backup.join("backup.json").is_file());
    }

    #[test]
    fn undo_without_a_backup_of_ours_says_so() {
        let t = Tmp::new("undo-none");
        put(&t.0, "SARC0015~cc", 10, 100, false);
        backup(&t.0, "Before update to v0.7.7").unwrap();
        assert!(undo(&t.0).is_err());
        assert!(slots(&t.0).join("SARC0015~cc").join("v10").is_dir());
    }

    #[test]
    fn only_our_own_old_backups_are_pruned() {
        let t = Tmp::new("prune");
        let title = t.0.join(TITLE);
        let mk = |ns: u128, reason: &str| {
            let d = title.join(format!("saves-backup-v1-{ns}"));
            fs::create_dir_all(d.join("saves")).unwrap();
            fs::write(
                d.join("backup.json"),
                format!(
                    "{{\"id\":\"saves-backup-v1-{ns}\",\"reason\":{},\"slots\":0}}",
                    json_str(reason)
                ),
            )
            .unwrap();
            d
        };
        let vodka = mk(1, "Before update to v0.7.7");
        let other = title.join("saves-backup-1797072288372646100");
        fs::create_dir_all(&other).unwrap();
        let ours: Vec<PathBuf> = (10..17)
            .map(|ns| mk(ns, "Before bc_coop loaded Ann's save"))
            .collect();
        let gone = prune(&t.0);
        assert_eq!(gone, ours[..2].to_vec());
        assert!(ours[2..].iter().all(|d| d.is_dir()));
        assert!(vodka.is_dir() && other.is_dir());
        assert!(prune(&t.0).is_empty());
    }
    #[test]
    fn commands_are_parsed() {
        let mut s = SaveSync::default();
        assert!(s.command(&["switch"]).is_none());
        assert!(s.command(&["save", "follow", "on"]).unwrap().is_ok());
        assert!(s.follow);
        assert!(s.command(&["SAVE", "Follow", "OFF"]).unwrap().is_ok());
        assert!(!s.follow);
        assert!(s.command(&["save", "get"]).unwrap().is_ok() && s.ask_now);
        assert!(s.command(&["save", "load"]).unwrap().is_ok() && s.load_now);
        assert!(s.command(&["save", "bogus"]).unwrap().is_err());
        let t = Tmp::new("cmd");
        fs::create_dir_all(saves_dir(&t.0)).unwrap();
        let p = t.0.display().to_string();
        assert!(s.command(&["save", "dir", &p]).unwrap().is_ok());
        assert_eq!(s.dir_over.as_deref(), Some(t.0.as_path()));
    }
}
