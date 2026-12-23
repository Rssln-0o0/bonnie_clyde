//! The guest takes over the story's own ped of their character, on the
//! host's game (step 4 of the plan, an experiment).
//!
//! When a mission has both leads, the host's game makes the other one as
//! an AI ped (Lucia for a Jason host). The mission waits for *that* ped:
//! "Lucia reached the door", "Lucia is in the car". A stand-in made by the
//! mod can't set those off. So on the host, this finds that ped and, once
//! the guest walks up to it, steers it from the guest's movement in place
//! of the stand-in, which is hidden meanwhile. The mission's own triggers
//! may then fire, since its own ped is the one moving.
//!
//! Modes (`mod coop companion off|watch|drive`, or the menu):
//! - **watch** (the default): finds the ped and logs what it can about it,
//!   steering nothing. Safe.
//! - **drive**: takes the ped over while the guest is within [`TAKE_M`] of
//!   it, on foot, with nobody in a cutscene, and lets go when any of that
//!   stops being true, or the ped goes. Each take-over and let-go marks the
//!   moment in both logs (with a dump), so a test can be read afterwards.
//! - **off**.
//!
//! What it does not do yet: cars (it lets go when the guest gets in one),
//! shots (the ped raises its weapon where they aim; the guest's own game
//! still decides what their shots hit), and anything on the guest's
//! screen beyond the copy of the host's street, which leaves this ped out
//! while it is taken over.
//!
//! Unknowns, each logged: whether the ped is found by its model near the
//! host (`GET_PED_NEARBY_PEDS`, tested), whether the mission's own tasks
//! fight the go-to orders (the log says how far the ped drifts from the
//! guest), and what the `PERSCHAR` natives say about it
//! (`mod coop companion probe`, IDA-only natives: may crash the game).
//!
//! The `PERSCHAR` lookup (`companion_perschar` in `settings.txt`, Settings
//! menu; off by default). With **log**, each ped found by its model is
//! asked, one IDA-only native at a time and only while the answers make
//! sense, what the persistent-character natives say about it:
//! ped -> index (`_GET_PERSCHAR_INDEX_FROM_PED_INDEX`), is the index valid
//! (`_IS_PERSISTENT_CHARACTER_VALID`), index -> ped
//! (`_GET_PERSCHAR_PED_INDEX`, compared with the found ped), its model
//! (`_GET_PERSCHAR_MODEL_NAME`) and whether it is dead
//! (`_IS_PERSISTENT_CHARACTER_DEAD`). Before each call the log says which
//! native comes next and is flushed, so a crash leaves its name as the last
//! line. A nonsense answer switches the lookup off for the game run. With
//! **use**, an index that gave the found ped back (kept in `companion.txt`)
//! is asked for the ped first, on this and later runs, before the search by
//! model; a ped it gives that isn't the right model is not taken.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use coop_net::{PlayerState, flags};
use larp_mod_api::menu::Ui;
use larp_mod_api::natives as n;
use larp_mod_api::store::Store;
use larp_mod_api::{Args, Guid, Mod, Result4, Vector3};

use crate::debug::{self, dlog};
use crate::feature::{Feature, Frame};
use crate::partner::{self, Order};
use crate::world;

/// How often the ped is looked for, while it isn't known.
const SEARCH_EVERY: Duration = Duration::from_secs(1);
/// The guest takes the ped over within this of it.
pub const TAKE_M: f32 = 4.0;
/// The ped is let go when, after a snap, it is still this far from the
/// guest (the mission holds it somewhere).
const LOSE_M: f32 = 12.0;
/// Snaps in a row, each within this of the last, before it is let go
/// (the mission keeps putting it back).
const SNAPS_TO_LOSE: u32 = 4;
const SNAP_WINDOW: Duration = Duration::from_secs(3);
/// After a let-go, no take-over for this long (no flapping at the edge).
const RETAKE_AFTER: Duration = Duration::from_secs(4);
/// How often the model to look for, and whether the found ped is still
/// there, are checked (each is several natives).
const CHECK_EVERY: Duration = Duration::from_millis(500);

const MODES: [&str; 3] = ["Off", "Watch (find it, steer nothing)", "Take over (drive)"];

const NATIVES: &[(&str, u64)] = &[
    (
        "_GET_PERSCHAR_INDEX_FROM_PED_INDEX",
        n::_GET_PERSCHAR_INDEX_FROM_PED_INDEX,
    ),
    ("_IS_PERSISTENT_CHARACTER_VALID", n::_IS_PERSISTENT_CHARACTER_VALID),
    ("_GET_PERSCHAR_PED_INDEX", n::_GET_PERSCHAR_PED_INDEX),
    ("_GET_PERSCHAR_MODEL_NAME", n::_GET_PERSCHAR_MODEL_NAME),
    ("_IS_PERSISTENT_CHARACTER_DEAD", n::_IS_PERSISTENT_CHARACTER_DEAD),
];

/// A ped found by its model is asked about at most this often.
const PERSCHAR_EVERY: Duration = Duration::from_secs(30);
/// The most rounds of `PERSCHAR` questions in one game run.
const PERSCHAR_ROUNDS: u32 = 20;
/// The kept index is asked for the ped at most this often (`use`).
const USE_EVERY: Duration = Duration::from_secs(10);
/// The file the index that gave the found ped back is kept in.
const PERSCHAR_STORE: &str = "companion";

/// `companion_perschar` in `settings.txt`: what the IDA-only `PERSCHAR`
/// natives are used for. Off by default: wrong arguments can crash the game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Perschar {
    #[default]
    Off,
    /// Ask them about each ped found by its model, and log the answers.
    Log,
    /// As `Log`, and look the ped up by its index (once one gave it back)
    /// before searching by model.
    Use,
}

impl Perschar {
    pub const ALL: [Perschar; 3] = [Perschar::Off, Perschar::Log, Perschar::Use];
    pub const LABELS: [&'static str; 3] = ["Off", "Log (IDA-only, save first)", "Use (IDA-only, save first)"];

    pub fn word(self) -> &'static str {
        match self {
            Perschar::Off => "off",
            Perschar::Log => "log",
            Perschar::Use => "use",
        }
    }

    pub fn parse(s: &str) -> Option<Perschar> {
        Perschar::ALL.into_iter().find(|p| p.word().eq_ignore_ascii_case(s.trim()))
    }
}

/// A native's bool answer, when it looks like one (the low 32 bits 0 or 1).
fn sane_bool(raw: u64) -> Option<bool> {
    match raw as u32 {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// A 16-byte answer (an `Entity` or `Ped` in the catalogue): `Ok(None)` for
/// all zero (no such thing), `Err` when the native could not be called.
fn judge_handle(name: &str, r: Option<Result4>) -> Result<Option<Guid>, String> {
    let r = r.ok_or_else(|| format!("{name} could not be called"))?;
    let g = r.guid();
    Ok(g.is_some().then_some(g))
}

/// A bool answer: `Err` when it could not be called or isn't 0 or 1.
fn judge_bool(name: &str, r: Option<Result4>) -> Result<bool, String> {
    let r = r.ok_or_else(|| format!("{name} could not be called"))?;
    sane_bool(r.0[0]).ok_or_else(|| format!("{name} gave {:#x}, not a bool", r.0[0]))
}

/// Whether `_GET_PERSCHAR_MODEL_NAME`'s raw answer is `model`: the whole
/// slot, or its low 32 bits (a joaat hash). Its return type is `Any`, so it
/// may also be a pointer to a name: it is never read as one.
fn model_matches(raw: u64, model: u64) -> bool {
    raw == model || (raw as u32 != 0 && raw as u32 == model as u32)
}

/// A persistent-character index as `companion.txt` keeps it.
fn handle_text(g: Guid) -> String {
    format!("{:016x}:{:016x}", g.high, g.low)
}

fn parse_handle(s: &str) -> Option<Guid> {
    let (high, low) = s.trim().split_once(':')?;
    let g = Guid { high: u64::from_str_radix(high, 16).ok()?, low: u64::from_str_radix(low, 16).ok()? };
    g.is_some().then_some(g)
}

/// The `PERSCHAR` questions: what has been asked and learned this run.
#[derive(Default)]
struct PerscharProbe {
    /// Why it is off for the game run, once it is.
    off: Option<String>,
    /// The ped last asked about, and when.
    ped: Option<Guid>,
    last: Option<Instant>,
    rounds: u32,
    /// The natives whose first answer has been logged (by bit).
    told: u8,
    /// Indexes that gave the found ped back, by model (also in the file).
    known: BTreeMap<u64, Guid>,
    loaded: bool,
    /// Rounds in which index -> ped gave the found ped back, or another.
    same: u32,
    other: u32,
    /// Peds found by their index (`use`), and lookups that gave none.
    used: u32,
    use_missed: u32,
    told_use: bool,
    /// When the kept index was last asked for the ped.
    use_last: Option<Instant>,
}

impl PerscharProbe {
    fn load(&mut self, m: &Mod) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let s = Store::open(m, PERSCHAR_STORE);
        for key in s.keys_with("perschar_") {
            let model = key.strip_prefix("perschar_").and_then(|h| u64::from_str_radix(h, 16).ok());
            if let (Some(model), Some(g)) = (model, s.get(&key).and_then(parse_handle)) {
                self.known.insert(model, g);
            }
        }
        if !self.known.is_empty() {
            dlog!(Info, "companion", "perschar: {} index(es) kept from earlier runs", self.known.len());
        }
    }

    fn remember(&mut self, m: &Mod, model: u64, g: Guid) {
        if self.known.insert(model, g) == Some(g) {
            return;
        }
        let mut s = Store::open(m, PERSCHAR_STORE);
        s.set(&format!("perschar_{model:016x}"), handle_text(g));
        match s.save() {
            Ok(()) => dlog!(Info, "companion", "perschar: kept index {} for model {model:016x} (used with companion_perschar=use)", handle_text(g)),
            Err(e) => dlog!(Warn, "companion", "perschar: could not keep the index: {e}"),
        }
    }

    /// Logs a native's first answer once.
    fn first(&mut self, bit: u8, name: &str, answer: &str) {
        if self.told & (1 << bit) == 0 {
            self.told |= 1 << bit;
            dlog!(Info, "companion", "perschar: {name} answers ({answer}; not yet confirmed in this build)");
        }
    }

    fn switch_off(&mut self, why: String) {
        dlog!(Warn, "companion", "perschar: {why}: not asking the PERSCHAR natives again this game run");
        self.off = Some(why);
    }

    fn status(&self) -> String {
        match &self.off {
            Some(why) => format!("perschar off ({why})"),
            None => format!(
                "perschar: {} rounds, index -> ped gave it back {} times, another {}; found by index {}, missed {}",
                self.rounds, self.same, self.other, self.used, self.use_missed
            ),
        }
    }
}

/// Says which IDA-only native comes next and flushes the log (a crash then
/// leaves its name as the last line), then calls it.
fn risky(m: &Mod, hash: u64, name: &'static str, args: &Args, on: &str) -> Option<Result4> {
    dlog!(Info, "companion", "perschar: about to call {name}({on}) (IDA-only: a crash here is the answer)");
    debug::flush();
    call(m, hash, name, args)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Off,
    Watch,
    Drive,
}

impl Mode {
    fn index(self) -> usize {
        match self {
            Mode::Off => 0,
            Mode::Watch => 1,
            Mode::Drive => 2,
        }
    }

    fn from_index(i: usize) -> Mode {
        match i {
            0 => Mode::Off,
            2 => Mode::Drive,
            _ => Mode::Watch,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Watch => "watch",
            Mode::Drive => "drive",
        }
    }
}

/// Why the guest may not take the ped over now, or `None` when they may.
/// Pure, so it is tested without the game.
pub fn hold_back(s: &PlayerState, local_scene: bool, distance: f32, taken: bool) -> Option<&'static str> {
    if s.scene || local_scene {
        Some("a cutscene or fade")
    } else if s.vehicle.is_some() {
        Some("they are in a vehicle")
    } else if s.dead || s.has(flags::DOWNED) {
        Some("they are down")
    } else if s.has(flags::SWIMMING) {
        Some("they are swimming")
    } else if !taken && distance > TAKE_M {
        Some("they are not beside it")
    } else {
        None
    }
}

/// The ped, as found.
#[derive(Clone, Copy, Debug)]
struct Found {
    ped: Guid,
    model: u64,
    since: Instant,
}

/// A take-over in progress.
#[derive(Debug)]
struct Taken {
    since: Instant,
    last_order: Option<(Instant, Order)>,
    prev_flags: u16,
    airborne_until: Option<Instant>,
    weapon: u32,
    /// The weapon in its hand when taken over, put back when let go.
    weapon_before: u32,
    /// Recent snaps (the mission putting it back makes many).
    snaps: Vec<Instant>,
    /// The furthest it has been from the guest since the last log.
    drift_max: f32,
    drift_logged: Option<Instant>,
}

#[derive(Default)]
pub struct Companion {
    mode: Mode,
    found: Option<Found>,
    last_search: Option<Instant>,
    taken: Option<Taken>,
    let_go_at: Option<Instant>,
    /// The model last looked for, and whether "same character" was told.
    looked_for: Option<u64>,
    told_same: bool,
    /// The model to look for, as last worked out, and when.
    target: Option<(Option<u64>, Instant)>,
    /// When the found ped was last checked.
    checked: Option<Instant>,
    probe_now: bool,
    /// Notes for lib to mark in both logs.
    pub marks: Vec<String>,
    finds: u32,
    takes: u32,
    orders: u64,
    snaps: u64,
    /// Why it was let go, and how often (for the session summary).
    let_go_why: BTreeMap<&'static str, u32>,
    /// The furthest the taken-over ped has been from the guest this session.
    drift_max: f32,
    perschar: PerscharProbe,
    /// `companion_perschar`, as last read from the settings.
    perschar_mode: Perschar,
}

impl Companion {
    /// The ped while it is taken over: lib hides the stand-in, and the
    /// host's street leaves it out of what the guest is sent.
    pub fn taken_ped(&self) -> Option<Guid> {
        self.taken.as_ref().and(self.found.map(|f| f.ped))
    }

    /// Gives the ped back to the mission. In a cutscene or fade its tasks
    /// are left alone (the scene drives it); otherwise they are cleared, so
    /// the mission tasks it afresh. Its weapon is put back; whether it
    /// ignored events before can't be read, so it is set to not ignoring.
    fn let_go(&mut self, m: &Mod, why: &'static str) {
        self.let_go_in(m, why, false);
    }

    fn let_go_in(&mut self, m: &Mod, why: &'static str, scene: bool) {
        let Some(t) = self.taken.take() else { return };
        *self.let_go_why.entry(why).or_default() += 1;
        self.drift_max = self.drift_max.max(t.drift_max);
        self.let_go_at = Some(Instant::now());
        if let Some(f) = self.found
            && world::exists(m, f.ped)
        {
            if !scene {
                world::stop(m, f.ped);
            }
            world::block_events(m, f.ped, false);
            if t.weapon_before != 0 && t.weapon_before != t.weapon {
                world::equip(m, f.ped, t.weapon_before, false);
            }
        }
        dlog!(
            Info,
            "companion",
            "let go of the story's ped after {:.1} s: {why}",
            t.since.elapsed().as_secs_f32()
        );
        self.marks.push(format!("companion: let go ({why})"));
    }

    fn forget(&mut self, m: &Mod, why: &'static str) {
        self.let_go(m, why);
        if let Some(f) = self.found.take() {
            dlog!(Info, "companion", "no longer following the story's ped {}: {why}", f.ped);
        }
    }

    /// The model the guest plays, when it differs from this player's;
    /// worked out once a [`CHECK_EVERY`].
    fn target(&mut self, m: &Mod, f: &Frame, me: Guid, s: &PlayerState, now: Instant) -> Option<u64> {
        if let Some((t, at)) = self.target
            && now.saturating_duration_since(at) < CHECK_EVERY
        {
            return t;
        }
        let t = self.work_out_target(m, f, me, s);
        self.target = Some((t, now));
        t
    }

    fn work_out_target(&mut self, m: &Mod, f: &Frame, me: Guid, s: &PlayerState) -> Option<u64> {
        let model = partner::model_for(m, s, f.partner.role);
        let mine = world::model_of(m, me);
        if mine == Some(model) {
            if !self.told_same {
                self.told_same = true;
                dlog!(Info, "companion", "you both play the same character ({model:016x}): there is no story ped of theirs to take over");
            }
            return None;
        }
        self.told_same = false;
        if self.looked_for != Some(model) {
            self.looked_for = Some(model);
            dlog!(Info, "companion", "looking for the story's own ped of model {model:016x} near you (mode {})", self.mode.word());
        }
        Some(model)
    }

    /// Looks for the ped near the host, once a [`SEARCH_EVERY`].
    fn search(&mut self, m: &Mod, f: &Frame, me: Guid, model: u64, now: Instant) {
        if self.last_search.is_some_and(|t| now.saturating_duration_since(t) < SEARCH_EVERY) {
            return;
        }
        self.last_search = Some(now);
        // The stand-in is the same model: until it exists (and so can be
        // left out) a search could take it for the story's ped.
        if f.stand_in.is_none() {
            return;
        }
        let Some(my_at) = world::coords(m, me) else { return };
        let not = [Some(me), f.stand_in];
        if let Some(ped) = self.by_index(m, model, &not) {
            let d = world::coords(m, ped).map_or(f32::NAN, |at| world::flat_distance(at, my_at));
            self.finds += 1;
            self.found = Some(Found { ped, model, since: now });
            dlog!(Info, "companion", "found the story's ped {ped} of model {model:016x} by its PERSCHAR index, {d:.1} m from you");
            return;
        }
        let Ok(near) = crate::crowd::peds_near(m, me) else { return };
        let best = near
            .into_iter()
            .filter(|g| g.is_some() && !not.contains(&Some(*g)))
            .filter(|&g| world::model_of(m, g) == Some(model) && !world::is_dead(m, g))
            .filter_map(|g| world::coords(m, g).map(|at| (g, world::flat_distance(at, my_at))))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((ped, d)) = best else { return };
        self.finds += 1;
        self.found = Some(Found { ped, model, since: now });
        let mission = crate::crowd::mission_entity(m, ped);
        dlog!(
            Info,
            "companion",
            "found the story's ped {ped} of model {model:016x}, {d:.1} m from you; mission entity {mission:?}; in a mission (by the list) {}{}",
            crate::missions::in_mission(),
            crate::missions::mission().map_or(String::new(), |h| format!(" ({h:#010x})"))
        );
        m.notify(
            &format!(
                "co-op: found the story's {} (AI). {}",
                if model == world::LUCIA { "Lucia" } else if model == world::JASON { "Jason" } else { "partner" },
                match self.mode {
                    Mode::Drive => "Your partner takes it over by walking up to it.",
                    _ => "Take-over is off (Co-op menu > Story companion).",
                }
            ),
            6000,
        );
    }

    /// With `companion_perschar=use`: the ped the kept index for `model`
    /// gives, when it is valid, exists, is alive, is that model and is not
    /// one of `not`. `None` otherwise (the search by model follows).
    fn by_index(&mut self, m: &Mod, model: u64, not: &[Option<Guid>]) -> Option<Guid> {
        if self.perschar_mode != Perschar::Use || self.perschar.off.is_some() {
            return None;
        }
        self.perschar.load(m);
        let g = *self.perschar.known.get(&model)?;
        let now = Instant::now();
        if self.perschar.use_last.is_some_and(|t| now.saturating_duration_since(t) < USE_EVERY) {
            return None;
        }
        self.perschar.use_last = Some(now);
        let on = handle_text(g);
        let valid = risky(m, n::_IS_PERSISTENT_CHARACTER_VALID, "_IS_PERSISTENT_CHARACTER_VALID", &Args::new().guid(g), &on);
        match judge_bool("_IS_PERSISTENT_CHARACTER_VALID", valid) {
            Err(why) => {
                self.perschar.switch_off(why);
                return None;
            }
            Ok(false) => {
                self.perschar.use_missed += 1;
                if !std::mem::replace(&mut self.perschar.told_use, true) {
                    dlog!(Info, "companion", "perschar use: the kept index {on} is not valid now: searching by model");
                }
                return None;
            }
            Ok(true) => {}
        }
        let r = risky(m, n::_GET_PERSCHAR_PED_INDEX, "_GET_PERSCHAR_PED_INDEX", &Args::new().guid(g), &on);
        let ped = match judge_handle("_GET_PERSCHAR_PED_INDEX", r) {
            Err(why) => {
                self.perschar.switch_off(why);
                return None;
            }
            Ok(p) => p,
        };
        let ok = ped.filter(|&p| {
            !not.contains(&Some(p)) && world::exists(m, p) && world::model_of(m, p) == Some(model) && !world::is_dead(m, p)
        });
        if ok.is_some() {
            self.perschar.used += 1;
        } else {
            self.perschar.use_missed += 1;
        }
        if !std::mem::replace(&mut self.perschar.told_use, true) {
            dlog!(
                Info,
                "companion",
                "perschar use: the kept index {on} gave ped {} ({})",
                ped.map_or("none".into(), |p| p.to_string()),
                if ok.is_some() { "taken" } else { "not the story's ped of that model: searching by model" }
            );
        }
        ok
    }

    /// With `companion_perschar=log|use`: asks the IDA-only `PERSCHAR`
    /// natives about the found ped, one at a time, each only after the one
    /// before gave a sane answer. At most once a [`PERSCHAR_EVERY`] (at once
    /// for a newly found ped), [`PERSCHAR_ROUNDS`] times a run.
    ///
    /// Argument shapes, from the catalogue (`natives.rs`, IDA only):
    /// - `Ped _GET_PERSCHAR_INDEX_FROM_PED_INDEX(Entity p0)`: the ped's
    ///   16-byte guid in; a 16-byte answer out. Guess: the index is the same
    ///   16-byte persistent-character handle `_CREATE_PERSISTENT_CHARACTER`
    ///   gives (two slots), so it is kept whole.
    /// - `bool _IS_PERSISTENT_CHARACTER_VALID(Entity p0)`,
    ///   `Ped _GET_PERSCHAR_PED_INDEX(Entity p0)` and
    ///   `bool _IS_PERSISTENT_CHARACTER_DEAD(Entity p0)`: that handle in.
    /// - `Any _GET_PERSCHAR_MODEL_NAME(int p0)`: an int in. Guess: the
    ///   handle's low 32 bits. The answer is logged raw and compared with
    ///   the model hash; it is never read as a string pointer.
    fn perschar_round(&mut self, m: &Mod, found: Found, now: Instant) {
        let p = &mut self.perschar;
        if self.perschar_mode == Perschar::Off || p.off.is_some() {
            return;
        }
        let fresh = p.ped != Some(found.ped);
        if !fresh && p.last.is_some_and(|t| now.saturating_duration_since(t) < PERSCHAR_EVERY) {
            return;
        }
        if p.rounds >= PERSCHAR_ROUNDS {
            return;
        }
        p.ped = Some(found.ped);
        p.last = Some(now);
        p.rounds += 1;
        p.load(m);
        let ped = found.ped;
        let on = ped.to_string();
        // 1. ped -> index.
        let r = risky(m, n::_GET_PERSCHAR_INDEX_FROM_PED_INDEX, "_GET_PERSCHAR_INDEX_FROM_PED_INDEX", &Args::new().guid(ped), &on);
        let index = match judge_handle("_GET_PERSCHAR_INDEX_FROM_PED_INDEX", r) {
            Err(why) => return p.switch_off(why),
            Ok(None) => {
                p.first(0, "_GET_PERSCHAR_INDEX_FROM_PED_INDEX", "none for this ped");
                dlog!(Info, "companion", "perschar: ped {ped} has no persistent-character index (not a PERSCHAR, or the guess at the shape is wrong)");
                return;
            }
            Ok(Some(g)) => g,
        };
        let on = handle_text(index);
        p.first(0, "_GET_PERSCHAR_INDEX_FROM_PED_INDEX", &format!("index {on}"));
        dlog!(Info, "companion", "perschar: ped {ped} -> index {on}");
        // 2. Is it valid?
        let r = risky(m, n::_IS_PERSISTENT_CHARACTER_VALID, "_IS_PERSISTENT_CHARACTER_VALID", &Args::new().guid(index), &on);
        match judge_bool("_IS_PERSISTENT_CHARACTER_VALID", r) {
            Err(why) => return p.switch_off(why),
            Ok(v) => {
                p.first(1, "_IS_PERSISTENT_CHARACTER_VALID", &v.to_string());
                dlog!(Info, "companion", "perschar: index {on} valid {v}");
                if !v {
                    return;
                }
            }
        }
        // 3. index -> ped: the found one?
        let r = risky(m, n::_GET_PERSCHAR_PED_INDEX, "_GET_PERSCHAR_PED_INDEX", &Args::new().guid(index), &on);
        match judge_handle("_GET_PERSCHAR_PED_INDEX", r) {
            Err(why) => return p.switch_off(why),
            Ok(back) => {
                let same = back == Some(ped);
                p.first(2, "_GET_PERSCHAR_PED_INDEX", &format!("ped {}", back.map_or("none".into(), |g| g.to_string())));
                if same {
                    p.same += 1;
                    dlog!(Info, "companion", "perschar: index {on} -> ped {ped}: the found ped (index -> ped works)");
                    p.remember(m, found.model, index);
                } else {
                    p.other += 1;
                    dlog!(Info, "companion", "perschar: index {on} -> ped {}, not the found ped {ped}", back.map_or("none".into(), |g| g.to_string()));
                }
            }
        }
        // 4. Its model (an int in: the guess is the index's low 32 bits).
        let id = index.low as u32 as i32;
        let r = risky(m, n::_GET_PERSCHAR_MODEL_NAME, "_GET_PERSCHAR_MODEL_NAME", &Args::new().int(id), &id.to_string());
        let Some(r) = r else {
            return p.switch_off("_GET_PERSCHAR_MODEL_NAME could not be called".into());
        };
        let matches = model_matches(r.0[0], found.model);
        p.first(3, "_GET_PERSCHAR_MODEL_NAME", &format!("{:#018x} {:#018x}", r.0[0], r.0[1]));
        dlog!(Info, "companion", "perschar: model name of {id}: {:#018x} {:#018x} ({} the found ped's model {:016x})", r.0[0], r.0[1], if matches { "matches" } else { "does not match" }, found.model);
        // 5. Dead?
        let r = risky(m, n::_IS_PERSISTENT_CHARACTER_DEAD, "_IS_PERSISTENT_CHARACTER_DEAD", &Args::new().guid(index), &on);
        match judge_bool("_IS_PERSISTENT_CHARACTER_DEAD", r) {
            Err(why) => p.switch_off(why),
            Ok(dead) => {
                p.first(4, "_IS_PERSISTENT_CHARACTER_DEAD", &dead.to_string());
                let ped_dead = world::is_dead(m, ped);
                dlog!(Info, "companion", "perschar: index {on} dead {dead} (the ped itself: dead {ped_dead}){}", if dead != ped_dead { ": they differ" } else { "" });
            }
        }
    }

    /// Calls the IDA-only `PERSCHAR` natives on the ped and logs what they
    /// give back. Asked for by hand only.
    fn probe(&mut self, m: &Mod) {
        let Some(f) = self.found else {
            dlog!(Info, "companion", "probe: no story ped found yet");
            m.notify("co-op: no story ped found to probe yet", 4000);
            return;
        };
        dlog!(Warn, "companion", "probe: calling IDA-only PERSCHAR natives on {} (a crash here is the answer)", f.ped);
        debug::flush();
        let r = call(m, n::_GET_PERSCHAR_INDEX_FROM_PED_INDEX, "_GET_PERSCHAR_INDEX_FROM_PED_INDEX", &Args::new().guid(f.ped));
        match r {
            Some(r) => {
                let g = r.guid();
                dlog!(Info, "companion", "probe: _GET_PERSCHAR_INDEX_FROM_PED_INDEX gave int {} / guid {g}", r.int());
                if g.is_some() {
                    debug::flush();
                    let valid = call(m, n::_IS_PERSISTENT_CHARACTER_VALID, "_IS_PERSISTENT_CHARACTER_VALID", &Args::new().guid(g));
                    dlog!(Info, "companion", "probe: _IS_PERSISTENT_CHARACTER_VALID on it: {:?}", valid.map(Result4::bool));
                }
            }
            None => dlog!(Info, "companion", "probe: _GET_PERSCHAR_INDEX_FROM_PED_INDEX did not run"),
        }
        m.notify("co-op: probed the story ped: see the log (companion)", 4000);
    }

    /// One frame of steering the taken-over ped after the guest.
    fn steer(&mut self, m: &Mod, ped: Guid, s: &PlayerState, now: Instant) -> Result<(), &'static str> {
        let (Some(at), Some(heading)) = (world::coords(m, ped), world::heading(m, ped)) else {
            return Err("its position could not be read");
        };
        let Some(t) = self.taken.as_mut() else { return Ok(()) };
        let gap = world::flat_distance(at, Vector3::new(s.pos[0], s.pos[1], s.pos[2]));
        t.drift_max = t.drift_max.max(gap);
        if t.drift_logged.is_none_or(|w| now.saturating_duration_since(w) >= Duration::from_secs(5)) {
            t.drift_logged = Some(now);
            dlog!(Debug, "companion", "drift: furthest {:.1} m from them in the last 5 s ({:.1} m now)", t.drift_max, gap);
            self.drift_max = self.drift_max.max(t.drift_max);
            t.drift_max = 0.0;
        }
        // The weapon in their hand, if the ped has it (none is given).
        let want = if s.weapon == 0 { world::UNARMED } else { s.weapon };
        if t.weapon != want {
            t.weapon = want;
            world::equip(m, ped, want, false);
        }
        let started = |flag: u16| s.has(flag) && t.prev_flags & flag == 0;
        let order = partner::foot_order(at, heading, s);
        let (climb, jump) = (started(flags::CLIMBING), started(flags::JUMPING));
        t.prev_flags = s.flags;
        if !matches!(order, Order::Snap { .. }) {
            if (climb && world::climb(m, ped)) || (jump && world::jump(m, ped)) {
                t.airborne_until = Some(now + partner::AIRBORNE);
                return Ok(());
            }
            if t.airborne_until.is_some_and(|u| now < u) {
                return Ok(());
            }
        }
        t.airborne_until = None;
        if !partner::worth_giving(t.last_order.map(|(w, o)| (now.saturating_duration_since(w), o)), order) {
            return Ok(());
        }
        self.orders += 1;
        match order {
            Order::Snap { at: to, heading } => {
                self.snaps += 1;
                t.snaps.retain(|w| now.saturating_duration_since(*w) <= SNAP_WINDOW);
                t.snaps.push(now);
                if t.snaps.len() as u32 >= SNAPS_TO_LOSE && gap > LOSE_M {
                    return Err("the mission keeps putting it back");
                }
                dlog!(Debug, "companion", "snap: it was {gap:.1} m from them; placed at {}", debug::v(to));
                world::stop(m, ped);
                world::place(m, ped, to, heading);
            }
            Order::Go { to, speed, heading } => {
                world::go_to(m, ped, to, speed, heading);
            }
            Order::Aim { to, at: aim, speed } => {
                let near = if to.z > at.z + 1.0 { 0.0 } else { 0.5 };
                world::go_aiming(m, ped, to, aim, speed, near);
            }
            Order::Turn(h) => world::set_heading(m, ped, h),
            Order::Hold => {}
        }
        t.last_order = Some((now, order));
        Ok(())
    }

    fn host_step(&mut self, m: &Mod, f: &Frame) {
        let now = Instant::now();
        if self.perschar_mode != f.settings.companion_perschar {
            self.perschar_mode = f.settings.companion_perschar;
            dlog!(Info, "companion", "companion_perschar {}", self.perschar_mode.word());
        }
        let (Some(me), Some(them)) = (f.me, f.them) else {
            self.let_go(m, "no state from them");
            return;
        };
        if f.partner.state_age.is_some_and(|a| a > Duration::from_secs(2)) {
            self.let_go(m, "their state is old");
            return;
        }
        let Some(model) = self.target(m, f, me, them, now) else {
            self.forget(m, "you play the same character");
            return;
        };
        // The ped found before: not the stand-in, the right model, and
        // (checked now and then, or every frame while taken) still there
        // and alive?
        if let Some(found) = self.found {
            let check = self.taken.is_some()
                || self.checked.is_none_or(|t| now.saturating_duration_since(t) >= CHECK_EVERY);
            if check {
                self.checked = Some(now);
            }
            let why = if Some(found.ped) == f.stand_in {
                Some("it is the mod's own stand-in")
            } else if found.model != model {
                Some("they play another character now")
            } else if !check {
                None
            } else if !world::exists(m, found.ped) {
                Some("it is gone")
            } else if world::is_dead(m, found.ped) {
                Some("it died")
            } else {
                None
            };
            if let Some(why) = why {
                self.forget(m, why);
            }
        }
        let Some(found) = self.found else {
            self.search(m, f, me, model, now);
            return;
        };
        if self.probe_now {
            self.probe_now = false;
            self.probe(m);
        }
        self.perschar_round(m, found, now);
        if self.mode != Mode::Drive {
            self.let_go(m, "take-over turned off");
            return;
        }
        // Where they are now, not when the state left.
        let age = f.partner.state_age.unwrap_or_default().as_secs_f32();
        let s = partner::predicted(them, (age + partner::SAMPLE_DELAY_S).min(partner::PREDICT_MAX_S));
        let Some(at) = world::coords(m, found.ped) else { return };
        let gap = world::flat_distance(at, Vector3::new(s.pos[0], s.pos[1], s.pos[2]));
        let taken = self.taken.is_some();
        if let Some(why) = hold_back(&s, f.local_scene, gap, taken) {
            self.let_go_in(m, why, s.scene || f.local_scene);
            return;
        }
        if !taken {
            if self.let_go_at.is_some_and(|t| now.saturating_duration_since(t) < RETAKE_AFTER) {
                return;
            }
            self.takes += 1;
            let weapon_before = world::weapon(m, found.ped);
            world::block_events(m, found.ped, true);
            world::stop(m, found.ped);
            self.taken = Some(Taken {
                since: now,
                last_order: None,
                prev_flags: s.flags,
                airborne_until: None,
                weapon: weapon_before,
                weapon_before,
                snaps: Vec::new(),
                drift_max: 0.0,
                drift_logged: None,
            });
            dlog!(
                Info,
                "companion",
                "{} took over the story's ped {} ({gap:.1} m from it; found {:.0} s ago; in a mission {})",
                f.partner.name,
                found.ped,
                found.since.elapsed().as_secs_f32(),
                crate::missions::in_mission()
            );
            self.marks.push(format!("companion: {} took over the story's ped", f.partner.name));
        }
        if let Err(why) = self.steer(m, found.ped, &s, now) {
            self.let_go(m, why);
        }
    }

    fn status(&self) -> String {
        format!(
            "mode {}; {}; {}; {}",
            self.mode.word(),
            match (self.found, &self.taken) {
                (Some(f), Some(t)) => format!("steering {} for {:.0} s", f.ped, t.since.elapsed().as_secs_f32()),
                (Some(f), None) => format!("found {} ({:.0} s ago)", f.ped, f.since.elapsed().as_secs_f32()),
                _ => "none found".into(),
            },
            self.telemetry(),
            if self.perschar_mode == Perschar::Off { "perschar off (setting)".into() } else { self.perschar.status() }
        )
    }

    /// The counts, for the status and the session summary.
    fn telemetry(&self) -> String {
        telemetry_line(self.finds, self.takes, self.orders, self.snaps, &self.let_go_why, self.drift_max)
    }
}

/// The companion's counts in one line: finds, take-overs, why it was let
/// go (most common first), the furthest the ped strayed from the guest.
fn telemetry_line(finds: u32, takes: u32, orders: u64, snaps: u64, why: &BTreeMap<&'static str, u32>, drift_max: f32) -> String {
    let mut reasons: Vec<(&str, u32)> = why.iter().map(|(w, n)| (*w, *n)).collect();
    reasons.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let let_goes: u32 = reasons.iter().map(|r| r.1).sum();
    let reasons = if reasons.is_empty() {
        String::new()
    } else {
        format!(" ({})", reasons.iter().map(|(w, n)| format!("{w} x{n}")).collect::<Vec<_>>().join(", "))
    };
    let drift = if takes > 0 { format!(", drifted up to {drift_max:.1} m") } else { String::new() };
    format!("{finds} found, {takes} take-overs, {let_goes} let-goes{reasons}, {orders} orders, {snaps} snaps{drift}")
}

fn call(m: &Mod, hash: u64, name: &'static str, args: &Args) -> Option<Result4> {
    let r = m.call(hash, args);
    debug::native(name, r.is_some());
    r
}

impl Feature for Companion {
    fn name(&self) -> &'static str {
        "companion"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        if !f.hosting || self.mode == Mode::Off {
            if self.found.is_some() {
                self.forget(m, if f.hosting { "turned off" } else { "not hosting" });
            }
            return None;
        }
        self.host_step(m, f);
        self.taken
            .as_ref()
            .map(|_| (format!("{} steers the story's ped of their character", f.partner.name), false))
    }

    fn menu(&mut self, ui: &mut Ui, connected: bool) {
        ui.submenu("Story companion (experimental)", |ui| {
            let mut i = self.mode.index();
            if ui.choice("On the host", &mut i, &MODES) {
                self.mode = Mode::from_index(i);
                dlog!(Info, "companion", "mode {}", self.mode.word());
            }
            ui.info("State", self.status());
            ui.info("PERSCHAR lookup (Settings)", self.perschar_mode.word());
            if connected && ui.button("Probe the story ped (IDA-only natives, may crash)") {
                self.probe_now = true;
            }
        });
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        let (first, rest) = words.split_first()?;
        if !first.eq_ignore_ascii_case("companion") {
            return None;
        }
        let rest: Vec<String> = rest.iter().map(|w| w.to_ascii_lowercase()).collect();
        Some(match rest.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
            [] | ["status"] => Ok(self.status()),
            [w @ ("off" | "watch" | "drive")] => {
                self.mode = match *w {
                    "off" => Mode::Off,
                    "drive" => Mode::Drive,
                    _ => Mode::Watch,
                };
                dlog!(Info, "companion", "mode {}", self.mode.word());
                Ok(format!("story companion: {}", self.mode.word()))
            }
            ["probe"] => {
                self.probe_now = true;
                Ok("probing the story ped at the next frame (IDA-only natives: save first)".into())
            }
            _ => Err("mod coop companion [status | off | watch | drive | probe]".into()),
        })
    }

    fn idle(&mut self, m: &Mod, _me: Option<Guid>) {
        if self.found.is_some() {
            self.forget(m, "not connected to them");
        }
    }

    fn reset(&mut self, m: &Mod, _me: Option<Guid>) {
        self.forget(m, "the session ended");
        self.looked_for = None;
        self.told_same = false;
        self.target = None;
        self.checked = None;
        self.marks.clear();
    }

    fn natives(&self) -> &'static [(&'static str, u64)] {
        NATIVES
    }

    fn experimental(&self) -> bool {
        true
    }

    fn kept(&self) -> Vec<(&'static str, String)> {
        vec![("companion", self.mode.word().to_owned())]
    }

    fn restore(&mut self, key: &str, value: &str) {
        if key == "companion" {
            self.mode = match value {
                "watch" => Mode::Watch,
                "drive" => Mode::Drive,
                _ => Mode::Off,
            };
        }
    }

    fn describe(&self) -> String {
        self.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coop_net::Vehicle;

    fn standing() -> PlayerState {
        PlayerState::default()
    }

    #[test]
    fn taking_over_needs_them_beside_it_on_foot_and_no_scene() {
        let s = standing();
        assert_eq!(hold_back(&s, false, 2.0, false), None);
        assert!(hold_back(&s, false, TAKE_M + 1.0, false).is_some());
        // Once taken, distance alone does not let go (snaps handle it).
        assert_eq!(hold_back(&s, false, 30.0, true), None);
        assert!(hold_back(&s, true, 1.0, true).is_some());
        let s = PlayerState { scene: true, ..standing() };
        assert!(hold_back(&s, false, 1.0, true).is_some());
        let s = PlayerState { vehicle: Some(Vehicle::default()), ..standing() };
        assert!(hold_back(&s, false, 1.0, true).is_some());
        let s = PlayerState { flags: flags::DOWNED, ..standing() };
        assert!(hold_back(&s, false, 1.0, true).is_some());
    }

    #[test]
    fn modes_round_trip_through_the_menu() {
        for m in [Mode::Off, Mode::Watch, Mode::Drive] {
            assert_eq!(Mode::from_index(m.index()), m);
        }
        assert_eq!(Mode::default(), Mode::Off, "off until switched on (experimental)");
    }

    #[test]
    fn perschar_answers_are_judged() {
        assert_eq!(sane_bool(0), Some(false));
        assert_eq!(sane_bool(1), Some(true));
        assert_eq!(sane_bool(0xdead_0000_0001), Some(true), "the high half is not looked at");
        assert_eq!(sane_bool(2), None);
        assert!(judge_bool("X", None).is_err());
        assert!(judge_bool("X", Some(Result4([7, 0, 0, 0]))).is_err());
        assert_eq!(judge_bool("X", Some(Result4([1, 0, 0, 0]))), Ok(true));
        assert!(judge_handle("X", None).is_err());
        assert_eq!(judge_handle("X", Some(Result4::default())), Ok(None));
        assert_eq!(judge_handle("X", Some(Result4([3, 4, 0, 0]))), Ok(Some(Guid { low: 3, high: 4 })));
        assert!(model_matches(world::LUCIA, world::LUCIA));
        assert!(model_matches(world::LUCIA as u32 as u64, world::LUCIA));
        assert!(!model_matches(0, world::LUCIA));
        assert!(!model_matches(world::JASON, world::LUCIA));
    }

    #[test]
    fn perschar_indexes_round_trip_through_the_file() {
        let g = Guid { low: 0x1234, high: 0xabcd };
        assert_eq!(parse_handle(&handle_text(g)), Some(g));
        assert_eq!(parse_handle("0:0"), None);
        assert_eq!(parse_handle("nope"), None);
        for p in Perschar::ALL {
            assert_eq!(Perschar::parse(p.word()), Some(p));
        }
        assert_eq!(Perschar::parse("USE"), Some(Perschar::Use));
        assert_eq!(Perschar::parse("crash"), None);
        assert_eq!(Perschar::default(), Perschar::Off);
    }

    #[test]
    fn telemetry_counts_let_go_reasons() {
        let mut why = BTreeMap::new();
        assert_eq!(telemetry_line(0, 0, 0, 0, &why, 0.0), "0 found, 0 take-overs, 0 let-goes, 0 orders, 0 snaps");
        why.insert("a cutscene or fade", 1);
        why.insert("they are in a vehicle", 3);
        assert_eq!(
            telemetry_line(2, 4, 90, 5, &why, 7.25),
            "2 found, 4 take-overs, 4 let-goes (they are in a vehicle x3, a cutscene or fade x1), 90 orders, 5 snaps, drifted up to 7.2 m"
        );
    }

    #[test]
    fn commands_set_the_mode() {
        let mut c = Companion::default();
        assert!(c.command(&["companion", "DRIVE"]).unwrap().is_ok());
        assert_eq!(c.mode, Mode::Drive);
        assert!(c.command(&["companion", "maybe"]).unwrap().is_err());
        assert!(c.command(&["follow"]).is_none());
    }
}
