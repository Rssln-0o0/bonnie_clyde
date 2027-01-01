//! The host's explosions, loose objects and pickups on the guest.
//!
//! **Explosions** (on by default). The host asks every 100 ms whether an
//! explosion is going off near either player (`IS_EXPLOSION_IN_SPHERE`
//! with type -1, any). The game has no native that lists explosions, so
//! when one is, the host narrows the sphere down to a few metres
//! ([`locate`]), tries the explosion types one by one to name it, and sends
//! it once ([`coop_net::Session::send_combat`]). The guest sets off the same
//! one where it was (`ADD_EXPLOSION`) with no damage: the host's game
//! decides who it hurt, and the crowd's copies report what they lose to the
//! host already (a second, real blast on the guest would count twice).
//! Limits: one explosion at a time per place (a second within 8 m and 2 s
//! is taken for the same), and explosions far from both players are not seen.
//!
//! **The guest's own explosions** go the other way, under the same switch.
//! The guest looks round its own player the same way, leaves out the ones it
//! just set off for the host ([`BoomBook::note`] when it plays one: same
//! place within 8 m, within 3 s), and asks the host for each of the rest
//! ([`coop_net::Session::send_combat`]). The host checks historical exposure
//! before playback. A reduced replay requests zero damage for the entire blast.
//! Playback uses `ADD_OWNED_EXPLOSION` owned by the guest's stand-in (so the game
//! counts it as theirs), `ADD_EXPLOSION` when there is no stand-in. It books
//! it first, so its own watcher does not send it back as a `Boom`, and it
//! makes nothing where one of its own is already going off (the guest's
//! copy of a car the host blew up, say). The guest notes each place it asks
//! about for the crowd ([`crate::asked`], [`asked_boom_reach`] round it for
//! 3 s), so the hurt its own blast did to copies of the host's people and
//! cars is not reported as well: the host's real blast decides.
//!
//! **Fires and projectiles** (enabled by Free Roam, experimental: `hazards.rs`).
//!
//! **Objects and pickups** (negotiated in Free Roam). The two games
//! have the same map, so the same boxes, bins and pickups stand in both.
//! What differs is what was moved, broken or taken. The host lists the
//! objects near each player (`_GET_ENTITIES_NEAR_POINT` into an item set;
//! nobody has tried those natives in this build, and the argument shapes
//! are a guess: that is why it is off) and sends only the pickups and the
//! objects that moved or broke since it first saw them ([`worth_sending`]).
//! The guest finds its own matching object (same model, where the host's
//! was first seen: `the closest listed object`), moves it to where the
//! host's is now, hides it when the host's broke or was taken, and shows it
//! again when it leaves the host's street or the session ends. Nothing of
//! the guest's own is deleted. With `objects spawn on` a copy is made
//! (`CREATE_OBJECT`) where no own one is found: more untried natives.
//!
//! A pickup the guest takes in its own game (its own one vanishes with the
//! player beside it), or walks into as a copy, is reported
//! ([`coop_net::Session::send_collect`]); the host decides, and hides its
//! real one so it cannot be taken twice. The guest only gets what its own
//! game gives it: a copy gives nothing.
//!
//! Every native here is untested: its first answer is logged once, and a
//! native that cannot be called or answers nonsense switches its part off
//! for the game run.

mod hazards;

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use coop_net::{Boom, Event, MAX_PROPS, Prop, prop, round2};
use larp_mod_api::menu::Ui;
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Result4, Vector3};

use crate::crowd::Bubble;
use crate::debug::dlog;
use crate::feature::{Feature, Frame};
use crate::world;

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

#[path = "sites.rs"]
mod sites;

const NATIVES: &[(&str, u64)] = &[
    ("IS_EXPLOSION_IN_SPHERE", n::IS_EXPLOSION_IN_SPHERE),
    ("ADD_EXPLOSION", n::ADD_EXPLOSION),
    ("ADD_OWNED_EXPLOSION", n::ADD_OWNED_EXPLOSION),
    ("GET_NUMBER_OF_FIRES_IN_RANGE", n::GET_NUMBER_OF_FIRES_IN_RANGE),
    ("GET_CLOSEST_FIRE_POS", n::GET_CLOSEST_FIRE_POS),
    ("START_SCRIPT_FIRE", n::START_SCRIPT_FIRE),
    ("STOP_FIRE_IN_RANGE", n::STOP_FIRE_IN_RANGE),
    ("IS_PROJECTILE_IN_AREA", n::IS_PROJECTILE_IN_AREA),
    ("CREATE_ITEMSET", n::CREATE_ITEMSET),
    ("DESTROY_ITEMSET", n::DESTROY_ITEMSET),
    ("GET_ITEMSET_SIZE", n::GET_ITEMSET_SIZE),
    ("GET_INDEXED_ITEM_IN_ITEMSET", n::GET_INDEXED_ITEM_IN_ITEMSET),
    ("_GET_OBJECT_FROM_INDEXED_ITEM", n::_GET_OBJECT_FROM_INDEXED_ITEM),
    ("_GET_ENTITIES_NEAR_POINT", n::_GET_ENTITIES_NEAR_POINT),
    ("IS_ENTITY_AN_OBJECT", n::IS_ENTITY_AN_OBJECT),
    ("DOES_PICKUP_OBJECT_EXIST", n::DOES_PICKUP_OBJECT_EXIST),
    ("HAS_OBJECT_BEEN_BROKEN", n::HAS_OBJECT_BEEN_BROKEN),
    ("BLOCK_PICKUP_FROM_PLAYER_COLLECTION", n::BLOCK_PICKUP_FROM_PLAYER_COLLECTION),
    ("CREATE_OBJECT", n::CREATE_OBJECT),
    ("DELETE_OBJECT", n::DELETE_OBJECT),
];

/// The natives not yet confirmed in this build, by their bit in
/// [`Firsts`]: the first answer of each is logged.
const IN_SPHERE: u32 = 0;
const ADD: u32 = 1;
const ITEMSET: u32 = 2;
const NEAR_POINT: u32 = 3;
const AN_OBJECT: u32 = 4;
const PICKUP_OBJECT: u32 = 5;
const BROKEN: u32 = 6;
const CLOSEST: u32 = 7;
const CREATE: u32 = 8;
const BLOCK: u32 = 9;
const ITEM: u32 = 10;
const OWNED: u32 = 11;

/// The first answer of each untested native, logged once.
#[derive(Default)]
struct Firsts(u32);

impl Firsts {
    fn log(&mut self, bit: u32, name: &str, what: impl FnOnce() -> String) {
        if self.0 & (1 << bit) == 0 {
            self.0 |= 1 << bit;
            dlog!(Info, "objects", "{name} first answer: {} (not yet confirmed in this build)", what());
        }
    }
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

fn arr(v: Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    v3(a).distance(v3(b))
}

// ---- Explosions.

/// How often the host looks for explosions.
const BOOM_EVERY: Duration = Duration::from_millis(100);
/// How far from each player it looks (m).
const BOOM_RADIUS: f32 = 120.0;
/// How small the sphere is narrowed down to (m).
const BOOM_FINE: f32 = 4.0;
/// A second explosion this close and this soon is taken for the same one
/// (it is still going off).
const BOOM_SAME_M: f32 = 8.0;
const BOOM_SAME_FOR: Duration = Duration::from_secs(2);
/// The explosion types tried to name one (GTA's numbering runs to about 80).
const BOOM_KINDS: i32 = 83;
/// "An explosion" every look for this long is the native talking nonsense.
const BOOM_ALWAYS: Duration = Duration::from_secs(15);
/// The guest shows the host's explosions this near it (m).
const BOOM_SHOW: f32 = 400.0;
/// The type shown for one the host could not name (GTA's grenade).
const BOOM_FALLBACK: i32 = 0;
/// The damage the guest's copy does, times the host's: none, see the top.
const BOOM_HURT: f32 = 0.0;
/// The damage of one the host makes for the guest: the game's own.
const BOOM_REAL: f32 = 1.0;
/// One set off for the other player (a host's played on the guest, a
/// guest's made on the host) is booked this long: the watcher sees it go off
/// a frame or more later, and must not send it back.
const BOOM_PLAYED_FOR: Duration = Duration::from_secs(3);
/// How far round the guest's own explosion, asked of the host, the crowd
/// sends no `Impact` for copies hurt ([`crate::asked`]), and for how long:
/// the guest's blast has hurt them already, the host's real one decides.
const ASKED_BOOM_M: f32 = 10.0;
const ASKED_BIG_BOOM_M: f32 = 16.0;
const ASKED_BOOM_HOLD: Duration = Duration::from_secs(3);
/// Explosion types (GTA V's numbering, a guess for this build) that reach
/// further: tank shell, car, plane, petrol pump, boat, ship, truck, train,
/// blimp, tanker, plane rocket, gas tank.
const BIG_BOOMS: &[i32] = &[5, 7, 8, 9, 15, 16, 17, 26, 29, 31, 32, 34];

/// How far an explosion of `kind` (-1: not named) is noted round.
pub(crate) fn asked_boom_reach(kind: i32) -> f32 {
    if BIG_BOOMS.contains(&kind) { ASKED_BIG_BOOM_M } else { ASKED_BOOM_M }
}

/// Places where something (an explosion, a fire) was sent, played or asked
/// for, each until a time: one seen again there before then is the same.
#[derive(Default)]
struct BoomBook {
    recent: VecDeque<([f32; 3], Instant)>,
}

/// The most places a book keeps.
const BOOK_CAP: usize = 32;

impl BoomBook {
    /// Forgets the ones past their time.
    fn tidy(&mut self, now: Instant) {
        self.recent.retain(|(_, until)| now < *until);
    }

    /// A recent one, to check first: if it is still going off there, this
    /// is the same one.
    fn latest(&self) -> Option<[f32; 3]> {
        self.recent.back().map(|(p, _)| *p)
    }

    /// Whether one is booked within `m` metres of `pos`.
    fn near(&mut self, pos: [f32; 3], m: f32, now: Instant) -> bool {
        self.tidy(now);
        self.recent.iter().any(|(p, _)| dist3(*p, pos) <= m)
    }

    /// Books `pos` for `hold`, new or not.
    fn note(&mut self, pos: [f32; 3], now: Instant, hold: Duration) {
        self.tidy(now);
        if self.recent.len() >= BOOK_CAP {
            self.recent.pop_front();
        }
        self.recent.push_back((pos, now + hold));
    }

    /// Whether an explosion at `pos` is a new one; remembered if so.
    fn is_new(&mut self, pos: [f32; 3], now: Instant) -> bool {
        if self.near(pos, BOOM_SAME_M, now) {
            return false;
        }
        self.note(pos, now, BOOM_SAME_FOR);
        true
    }
}

/// What the host does with an explosion the guest asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoomAnswer {
    /// Makes it for real, owned by the stand-in.
    Owned,
    /// Makes it for real, owned by nobody.
    Plain,
    /// One of the host's own is already going off there.
    Already,
}

/// Decides, and books it when made so the host's watcher does not send it
/// back as a `Boom`.
fn answer_ask(book: &mut BoomBook, pos: [f32; 3], now: Instant, owner: bool) -> BoomAnswer {
    if book.near(pos, BOOM_SAME_M, now) {
        return BoomAnswer::Already;
    }
    book.note(pos, now, BOOM_PLAYED_FOR);
    if owner { BoomAnswer::Owned } else { BoomAnswer::Plain }
}

/// Narrows a sphere where `probe` (centre, radius) says yes down to `fine`
/// metres: each step tries four spheres three quarters the size round the
/// quarters of the last one, and keeps the first that says yes. The best
/// guess so far when none does (the explosion ended, or sits at an edge).
fn locate(mut probe: impl FnMut([f32; 3], f32) -> bool, centre: [f32; 3], radius: f32, fine: f32) -> [f32; 3] {
    let (mut c, mut r) = (centre, radius);
    while r > fine {
        let h = r / 2.0;
        let next = r * 0.75;
        let found = [(h, h), (-h, h), (-h, -h), (h, -h)].into_iter().map(|(dx, dy)| [c[0] + dx, c[1] + dy, c[2]]).find(|q| probe(*q, next));
        match found {
            Some(q) => {
                c = q;
                r = next;
            }
            None => break,
        }
    }
    c
}

/// The first explosion type `probe` says yes to, or -1.
fn name_kind(mut probe: impl FnMut(i32) -> bool) -> i32 {
    (0..BOOM_KINDS).find(|k| probe(*k)).unwrap_or(-1)
}

/// The type the guest sets off for one the host sent.
fn shown_kind(kind: i32) -> i32 {
    if kind < 0 { BOOM_FALLBACK } else { kind }
}

// ---- Objects: the host.

/// How often the host lists and sends its objects.
const SAMPLE_EVERY: Duration = Duration::from_millis(300);
/// How far round each player objects are listed (m).
const SCAN_RADIUS: f32 = 40.0;
/// The most objects followed, and the most an item set may list.
const TRACK_CAP: usize = 192;
const MAX_LISTED: i32 = 1024;
/// An object not listed for this long is forgotten.
const FORGET_AFTER: Duration = Duration::from_secs(3);
/// Moved further than this from where it was first seen, it is sent (m).
const MOVED_M: f32 = 0.5;
/// A pickup gone is sent as gone for this long.
const GONE_FOR: Duration = Duration::from_secs(10);
/// Listings in a row with items but no object before the lister is taken
/// for talking nonsense.
const NO_OBJECTS: u32 = 30;

/// The host's numbers for its objects: never 0, kept while the object is,
/// and a freed one not given again until the others have been gone round.
#[derive(Default)]
struct Ids {
    last: u16,
    by: HashMap<Guid, u16>,
    used: HashSet<u16>,
}

impl Ids {
    fn id_of(&mut self, g: Guid) -> Option<u16> {
        if let Some(id) = self.by.get(&g) {
            return Some(*id);
        }
        for _ in 0..=u16::MAX {
            self.last = self.last.wrapping_add(1);
            if self.last != 0 && self.used.insert(self.last) {
                self.by.insert(g, self.last);
                return Some(self.last);
            }
        }
        None
    }

    fn release(&mut self, g: Guid) {
        if let Some(id) = self.by.remove(&g) {
            self.used.remove(&id);
        }
    }
}

/// One of the host's objects, followed.
#[derive(Clone, Debug)]
struct Tracked {
    id: u16,
    model: u64,
    pickup: bool,
    /// Where it was first seen.
    origin: [f32; 3],
    pos: [f32; 3],
    rot: [f32; 3],
    broken: bool,
    seen: Instant,
    /// Since when it is gone (a pickup taken).
    gone: Option<Instant>,
}

/// Whether the guest needs to hear of it: pickups always (to take them
/// together), objects only once moved or broken (the guest's own stands
/// where the host's first did).
fn worth_sending(t: &Tracked) -> bool {
    t.pickup || t.broken || t.gone.is_some() || dist3(t.origin, t.pos) > MOVED_M
}

/// The order to send in, within the cap: pickups first, then the nearest
/// to either player. `(id, distance, pickup)`.
fn choose(mut cands: Vec<(u16, f32, bool)>, cap: usize) -> Vec<u16> {
    cands.sort_by(|a, b| b.2.cmp(&a.2).then(a.1.total_cmp(&b.1)).then(a.0.cmp(&b.0)));
    cands.into_iter().take(cap).map(|(id, _, _)| id).collect()
}

/// What the host says to the guest's "I took pickup `id`".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Take,
    Unknown,
    NotAPickup,
    AlreadyGone,
}

fn verdict(found: Option<&Tracked>) -> Verdict {
    match found {
        None => Verdict::Unknown,
        Some(t) if !t.pickup => Verdict::NotAPickup,
        Some(t) if t.gone.is_some() => Verdict::AlreadyGone,
        Some(_) => Verdict::Take,
    }
}

// Allow for movement between the guest's pickup and its next position.
fn near_pickup(at: [f32; 3], guest: Option<[f32; 3]>, age: Option<Duration>) -> bool {
    age.is_some_and(|a| a <= Duration::from_secs(2))
        && guest.is_some_and(|p| dist3(at, p) <= TOOK_NEAR + 8.0)
}

// ---- Objects: the guest.

/// A prop not heard of for this long is gone from the host's rounds.
const STALE: Duration = Duration::from_secs(2);
/// The host has said nothing at all for this long: its props wait.
const HOST_QUIET: Duration = Duration::from_secs(1);
/// How far from where the host's was first seen the guest's own may be (m).
const MATCH_RADIUS: f32 = 2.0;
/// Looked for again this long after none was found.
const LOOK_AGAIN: Duration = Duration::from_secs(5);
/// How often an object is found again whose id lapsed.
const RENEW_EVERY: Duration = Duration::from_millis(250);
/// Looks (and spawns) per frame.
const LOOKS_PER_FRAME: usize = 2;
/// Moved when this far from the host's place (m) or turned this much.
const PLACE_M: f32 = 0.3;
const PLACE_DEG: f32 = 8.0;
/// A copy of a pickup is walked into within this (m).
const REACH: f32 = 1.3;
/// The guest's own pickup that vanished with the player this near was taken
/// by them (m).
const TOOK_NEAR: f32 = 4.0;
/// A copy queued with `CREATE_OBJECT` turns up within this, or is given up.
const FIND_FOR: Duration = Duration::from_secs(3);
/// Wrong-model answers from `the closest listed object` with no right one
/// before it is taken for talking nonsense.
const WRONG_MODELS: u32 = 20;
/// What a create native needs in its hidden last slot (see world.rs).
const ID_BOX: u64 = 0x8000_0004;

/// What the guest has for one of the host's props.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Slot {
    /// Not looked for yet, or again from then.
    Look(Instant),
    /// The guest's own matching object.
    Own(Guid),
    /// A copy this mod made.
    Copy(Guid),
    /// A copy asked for, to be found.
    Asked { at: Vector3, since: Instant },
    /// Taken: by this player, or reported.
    Taken { copy: Option<Guid>, sent: Instant, attempts: u8 },
}

impl Slot {
    // A hidden copy still belongs to this ID until its release. Never
    // adopt it as a second pickup of the same model nearby.
    fn reserved(self) -> Option<Guid> {
        match self {
            Self::Own(g) | Self::Copy(g) => Some(g),
            Self::Taken { copy, .. } => copy,
            _ => None,
        }
    }
}

struct Mirror {
    round: u32,
    prop: Prop,
    heard: Instant,
    slot: Slot,
    /// Where it was last put, and its rotation.
    placed: Option<([f32; 3], [f32; 3])>,
    /// When it was last found again after its id lapsed.
    renewed: Option<Instant>,
    hidden: bool,
}

/// The guest's object for `c` under the id it has now, where it was put or
/// where the host has (or first had) it.
fn again(m: &Mod, c: &Mirror) -> Option<Guid> {
    let places = [c.placed.map(|p| p.0), Some(c.prop.pos), c.prop.from];
    places.into_iter().flatten().map(|at| world::closest_object(m, v3(at), MATCH_RADIUS, c.prop.model)).find(|g| g.is_some())
}

/// Whether a placed object needs moving to the host's place.
fn needs_place(placed: Option<([f32; 3], [f32; 3])>, p: &Prop) -> bool {
    let Some((pos, rot)) = placed else { return true };
    let turn = |a: f32, b: f32| {
        let d = (a - b).rem_euclid(360.0);
        d.min(360.0 - d)
    };
    dist3(pos, p.pos) > PLACE_M || (0..3).any(|i| turn(rot[i], p.rot[i]) > PLACE_DEG)
}

/// Whether the guest's copy should be hidden: the host's broke or went.
fn should_hide(p: &Prop) -> bool {
    p.has(prop::BROKEN) || p.has(prop::GONE)
}

/// The copies not heard of for too long.
fn stale_ids(heard: impl Iterator<Item = (u16, Instant)>, now: Instant) -> Vec<u16> {
    let mut out: Vec<u16> = heard.filter(|(_, at)| now.saturating_duration_since(*at) > STALE).map(|(id, _)| id).collect();
    out.sort_unstable();
    out
}

/// What became of a pickup the guest follows this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Took {
    /// Nothing.
    No,
    /// This player took it: tell the host.
    Yes,
}

/// Whether this player took a pickup: its own one vanished while they
/// stood by it, or they walked into the copy.
fn took(slot: Slot, exists: bool, dist: f32, on_foot: bool) -> Took {
    match slot {
        Slot::Own(_) if !exists && dist <= TOOK_NEAR => Took::Yes,
        Slot::Copy(_) if exists && on_foot && dist <= REACH => Took::Yes,
        _ => Took::No,
    }
}

#[derive(Default)]
struct Counts {
    booms_sent: u64,
    booms_shown: u64,
    /// The guest's own, asked of the host; made by the host; refused there.
    booms_asked: u64,
    booms_made: u64,
    booms_refused: u64,
    scans: u64,
    /// Left out: the game had no room.
    no_room: u64,
    rounds: u64,
    sent: u64,
    collects_taken: u64,
    collects_refused: u64,
    adopted: u64,
    spawned: u64,
    not_found: u64,
    moved: u64,
    hidden: u64,
    collects_sent: u64,
}

#[derive(Default)]
pub struct Objects {
    reservations: HashMap<Guid, (u64, bool)>,
    reservation_at: Option<Instant>,
    pub(crate) sites_on: bool,
    sites: sites::Sites,
    pub(crate) roam: Option<bool>,
    /// Free Roam enables effects before applying saved preferences.
    booms_on: bool,
    props_on: bool,
    spawn_on: bool,
    /// The host's explosions made for the guest are owned by the stand-in
    /// (`ADD_OWNED_EXPLOSION`); off: owned by nobody (`ADD_EXPLOSION`).
    /// On by default, under the explosions switch.
    plain_booms: bool,
    owned_broken: bool,
    /// Fires and projectiles (hazards.rs).
    hazards: hazards::Hazards,
    /// Switched off for the game run, and why.
    booms_broken: Option<String>,
    props_broken: Option<String>,
    firsts: Firsts,
    counts: Counts,
    // The host.
    ids: Ids,
    tracked: HashMap<Guid, Tracked>,
    /// Pickups hidden on the host, kept until session cleanup.
    taken: HashMap<Guid, u64>,
    last_scan: Option<Instant>,
    last_boom: Option<Instant>,
    next_scan: usize,
    effects_active: bool,
    round: u32,
    book: BoomBook,
    boom_since: Option<Instant>,
    empty_listings: u32,
    // The guest.
    bubble: Bubble,
    mirrors: HashMap<u16, Mirror>,
    last_round: Option<Instant>,
    wrong_models: u32,
    right_models: u32,
}

fn pickup_owner(host: f32, guest: f32, previous_guest: Option<bool>) -> Option<bool> {
    match previous_guest {
        Some(true) if guest <= 4.0 => Some(true),
        Some(false) if host <= 4.0 => Some(false),
        _ if host.min(guest) <= 3.0 => Some(guest < host),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scan { Explosion, Hazards, Props }

// At most one expensive listing per objects step. Rotate across ready jobs
// so that low frame rates cannot starve a slower scan.
fn choose_scan(cursor: &mut usize, due: [bool; 3]) -> Option<Scan> {
    let jobs = [Scan::Explosion, Scan::Hazards, Scan::Props];
    for offset in 0..jobs.len() {
        let i = (*cursor + offset) % jobs.len();
        if due[i] {
            *cursor = (i + 1) % jobs.len();
            return Some(jobs[i]);
        }
    }
    None
}

// Allow for movement during the packet's trip and the coarse explosion probe.
fn near_source(source: Option<[f32; 3]>, pos: [f32; 3], radius: f32) -> bool {
    source.is_some_and(|at| dist3(at, pos) <= radius + 20.0)
}

impl Objects {
    fn scan_due(&mut self, f: &Frame, now: Instant) -> Option<Scan> {
        use crate::budget::Job;
        // Bound pickup reservation refresh even during sustained combat.
        let interval = if self.reservations.is_empty() {
            f.budget.interval(Job::Objects, SAMPLE_EVERY)
        } else { SAMPLE_EVERY };
        let due = [
            f.effects && self.booms() && self.last_boom.is_none_or(|t| now.saturating_duration_since(t) >= BOOM_EVERY),
            f.effects && self.hazards.due(now),
            f.hosting && self.props() && self.last_scan.is_none_or(|t| now.saturating_duration_since(t) >= interval),
        ];
        // Advance the inner rotation only when this feature wins a slot.
        if !due.contains(&true) || !f.budget.claim(Job::Objects) { return None; }
        choose_scan(&mut self.next_scan, due)
    }

    pub(crate) fn effect_settings(&self) -> (bool, bool) {
        (self.booms_on, self.hazards.on)
    }

    pub(crate) fn refresh_host(&mut self) {
        // Keep pickup ownership, collected IDs and the site ledger intact.
        self.last_scan = None;
    }

    pub(crate) fn enable_effects(&mut self) {
        self.booms_on = true;
        self.hazards.on = true;
    }

    fn reserve(&mut self, m: &Mod, next: HashMap<Guid, (u64, bool)>) {
        for (&g, &(model, guest)) in &self.reservations {
            if guest && next.get(&g) != Some(&(model, true)) && !self.taken.contains_key(&g)
                && world::exists(m, g) && world::model_of(m, g) == Some(model) {
                nat!(m, BLOCK_PICKUP_FROM_PLAYER_COLLECTION, &Args::new().guid(g).bool(false));
            }
        }
        for (&g, &(model, guest)) in &next {
            if guest && self.reservations.get(&g) != Some(&(model, true))
                && world::exists(m, g) && world::model_of(m, g) == Some(model) {
                nat!(m, BLOCK_PICKUP_FROM_PLAYER_COLLECTION, &Args::new().guid(g).bool(true));
            }
        }
        self.reservations = next;
        self.reservation_at = Some(Instant::now());
    }

    fn booms(&self) -> bool {
        self.booms_on && self.booms_broken.is_none()
    }

    pub(crate) fn available(&self) -> bool {
        self.props_broken.is_none()
    }

    fn props(&self) -> bool {
        self.roam.unwrap_or(self.props_on) && self.available()
    }

    fn break_booms(&mut self, why: String) {
        dlog!(Warn, "objects", "explosions are not shared for the rest of this game run: {why}");
        self.booms_broken = Some(why);
    }

    fn break_props(&mut self, m: &Mod, why: String) {
        dlog!(Warn, "objects", "objects are not shared for the rest of this game run: {why}");
        self.props_broken = Some(why);
        self.release_all(m, "switched off");
        self.forget_host();
    }

    // ---- The host.

    fn host_step(&mut self, m: &Mod, f: &Frame) {
        let now = Instant::now();
        let Some(me) = f.me else { return };
        let job = self.scan_due(f, now);
        let anchors = if job.is_some() {
            [Some(me), f.stand_in].into_iter().flatten()
                .filter(|g| job != Some(Scan::Props) || world::velocity(m, *g).is_none_or(|v| v.x.hypot(v.y) < world::TOO_FAST_TO_LIST))
                .filter_map(|g| world::coords(m, g)).collect::<Vec<_>>()
        } else { Vec::new() };
        if job == Some(Scan::Explosion) {
            self.last_boom = Some(now);
            self.watch_booms(m, f, &anchors, now);
        }
        if job == Some(Scan::Props) {
            self.last_scan = Some(now);
            if world::room_to_list() {
                self.scan(m, f, &anchors, now);
            } else {
                self.counts.no_room += 1;
            }
            if self.counts.scans.is_multiple_of(30) {
                dlog!(Debug, "objects", "free holds on entities: {:?}; listings left out {}", crate::vicehook::free_holds(100_000), self.counts.no_room);
            }
        }
        if f.effects {
            self.hazards.host_step(m, f, &anchors, now, job == Some(Scan::Hazards));
        }
    }

    fn in_sphere(&self, m: &Mod, kind: i32, at: [f32; 3], radius: f32) -> Option<bool> {
        nat!(m, IS_EXPLOSION_IN_SPHERE, &Args::new().int(kind).vector(v3(at)).float(radius)).map(|r| r.bool())
    }

    fn watch_booms(&mut self, m: &Mod, f: &Frame, anchors: &[Vector3], now: Instant) {
        self.book.tidy(now);
        let mut any = false;
        for a in anchors {
            let centre = arr(*a);
            let Some(yes) = self.in_sphere(m, -1, centre, BOOM_RADIUS) else {
                self.firsts.log(IN_SPHERE, "IS_EXPLOSION_IN_SPHERE", || "could not be called".into());
                self.break_booms("IS_EXPLOSION_IN_SPHERE could not be called".into());
                return;
            };
            self.firsts.log(IN_SPHERE, "IS_EXPLOSION_IN_SPHERE", || format!("{yes} (any type, {BOOM_RADIUS} m round this player)"));
            if !yes {
                continue;
            }
            any = true;
            // Still the last one, going off where it was?
            if let Some(last) = self.book.latest()
                && dist3(last, centre) <= BOOM_RADIUS + BOOM_SAME_M
                && self.in_sphere(m, -1, last, BOOM_SAME_M) == Some(true)
            {
                continue;
            }
            let mut calls = 0u32;
            let at = locate(
                |c, r| {
                    calls += 1;
                    self.in_sphere(m, -1, c, r) == Some(true)
                },
                centre,
                BOOM_RADIUS,
                BOOM_FINE,
            );
            if !self.book.is_new(at, now) {
                continue;
            }
            let kind = name_kind(|k| self.in_sphere(m, k, at, BOOM_FINE * 2.0) == Some(true));
            let boom = Boom { pos: round2(at), kind, scale: 1.0 };
            let Some(snapshot) = f.partner.state_seq else { continue };
            let report = coop_net::combat::Combat {
                snapshot, wall: coop_net::wall_ms(),
                contact: coop_net::combat::Contact::Blast { boom: boom.clone(), request: !f.hosting },
            };
            if f.hosting {
                let sent = f.session.send_combat(report);
                self.counts.booms_sent += u64::from(sent);
                dlog!(Info, "objects", "an explosion (type {kind}) at {} found in {calls} looks{}", crate::debug::a3(boom.pos), if sent { ": sent to the guest" } else { " [not sent]" });
            } else {
                // Noted before sending, sent or not: the guest's blast hurt
                // copies of the host's people and cars here already.
                crate::asked::note(boom.pos, asked_boom_reach(kind), ASKED_BOOM_HOLD);
                let sent = f.session.send_combat(report);
                self.counts.booms_asked += u64::from(sent);
                dlog!(Info, "objects", "this player's own explosion (type {kind}) at {} found in {calls} looks{}", crate::debug::a3(boom.pos), if sent { ": asked the host to make it" } else { " [not sent]" });
            }
        }
        // An explosion every look for a long while is not believable.
        if any {
            let since = *self.boom_since.get_or_insert(now);
            if now.saturating_duration_since(since) > BOOM_ALWAYS {
                self.break_booms(format!("IS_EXPLOSION_IN_SPHERE said yes at every look for {} s", BOOM_ALWAYS.as_secs()));
            }
        } else {
            self.boom_since = None;
        }
    }

    /// The objects round `at`, from an item set.
    fn list(&mut self, m: &Mod, at: Vector3) -> Result<Vec<Guid>, String> {
        let set = nat!(m, CREATE_ITEMSET, &Args::new().bool(true)).map(|r| r.int());
        self.firsts.log(ITEMSET, "CREATE_ITEMSET", || format!("{set:?}"));
        let set = match set {
            None => return Err("CREATE_ITEMSET could not be called".into()),
            Some(s) if s == 0 || s == -1 => return Err(format!("CREATE_ITEMSET gave {s}")),
            Some(s) => s,
        };
        let count = nat!(m, _GET_ENTITIES_NEAR_POINT, &Args::new().vector(at).float(SCAN_RADIUS).int(set).int(world::LIST_OBJECTS)).map(|r| r.int());
        let size = nat!(m, GET_ITEMSET_SIZE, &Args::new().int(set)).map(|r| r.int());
        self.firsts.log(NEAR_POINT, "_GET_ENTITIES_NEAR_POINT / GET_ITEMSET_SIZE", || format!("{count:?} / {size:?}"));
        let mut out = Vec::new();
        if let Some(size) = size.filter(|s| (0..=MAX_LISTED).contains(s)) {
            for i in 0..size {
                let item = world::listed_object(m, set, i);
                self.firsts.log(ITEM, "GET_INDEXED_ITEM_IN_ITEMSET / _GET_OBJECT_FROM_INDEXED_ITEM", || format!("{item:?}"));
                if let Some(g) = item {
                    out.push(g);
                }
            }
        }
        nat!(m, DESTROY_ITEMSET, &Args::new().int(set));
        match size {
            None => Err("GET_ITEMSET_SIZE could not be called".into()),
            Some(s) if !(0..=MAX_LISTED).contains(&s) => Err(format!("GET_ITEMSET_SIZE gave {s}")),
            _ => Ok(out),
        }
    }

    fn is_object(&mut self, m: &Mod, g: Guid) -> bool {
        let r = nat!(m, IS_ENTITY_AN_OBJECT, &Args::new().guid(g)).map(|r| r.bool());
        self.firsts.log(AN_OBJECT, "IS_ENTITY_AN_OBJECT", || format!("{r:?}"));
        r == Some(true)
    }

    fn scan(&mut self, m: &Mod, f: &Frame, anchors: &[Vector3], now: Instant) {
        self.counts.scans += 1;
        let skip: Vec<Guid> = [f.me, f.stand_in, f.their_car].into_iter().flatten().collect();
        let mut listed: HashSet<Guid> = HashSet::new();
        let mut items = 0usize;
        for a in anchors {
            match self.list(m, *a) {
                Ok(list) => {
                    items += list.len();
                    listed.extend(list.into_iter().filter(|g| !skip.contains(g)));
                }
                Err(why) => {
                    self.break_props(m, why);
                    return;
                }
            }
        }
        if self.sites_on && f.effects && !f.local_scene && let Some(at) = f.me.and_then(|g| world::coords(m, g)) {
            self.site_scan(m, f, at, listed.iter().copied());
        }
        let mut objects = 0usize;
        for g in listed.iter().copied() {
            if let Some(t) = self.tracked.get_mut(&g) {
                t.seen = now;
                objects += 1;
                continue;
            }
            if self.tracked.len() >= TRACK_CAP || self.taken.contains_key(&g) || !self.is_object(m, g) {
                continue;
            }
            objects += 1;
            let (Some(model), Some(pos)) = (world::model_of(m, g), world::coords(m, g)) else { continue };
            if model == 0 {
                continue;
            }
            let pickup = nat!(m, DOES_PICKUP_OBJECT_EXIST, &Args::new().guid(g)).map(|r| r.bool());
            self.firsts.log(PICKUP_OBJECT, "DOES_PICKUP_OBJECT_EXIST", || format!("{pickup:?} for object {model:016x}"));
            let Some(id) = self.ids.id_of(g) else { continue };
            let pos = round2(arr(pos));
            self.tracked.insert(g, Tracked { id, model, pickup: pickup == Some(true), origin: pos, pos, rot: [0.0; 3], broken: false, seen: now, gone: None });
        }
        // Items listed, none an object, many times over: the lister lists
        // something else (or nonsense).
        if items > 0 && objects == 0 {
            self.empty_listings += 1;
            if self.empty_listings >= NO_OBJECTS {
                self.break_props(m, format!("{NO_OBJECTS} listings in a row had items but no object"));
                return;
            }
        } else if objects > 0 {
            self.empty_listings = 0;
        }

        // Where each is now; the gone and the forgotten.
        let mut forget = Vec::new();
        for (&g, t) in &mut self.tracked {
            if let Some(since) = t.gone {
                if now.saturating_duration_since(since) > GONE_FOR {
                    forget.push(g);
                }
                continue;
            }
            let near = anchors.iter().any(|a| world::flat_distance(*a, v3(t.pos)) < SCAN_RADIUS * 0.8);
            let exists = world::exists(m, g);
            if t.pickup && (!exists || (near && !listed.contains(&g) && now.saturating_duration_since(t.seen) > SAMPLE_EVERY * 3)) {
                // A pickup taken (or gone): said so for a while.
                t.gone = Some(now);
                dlog!(Debug, "objects", "pickup {} ({:016x}) is gone here", t.id, t.model);
                continue;
            }
            if !exists || now.saturating_duration_since(t.seen) > FORGET_AFTER {
                forget.push(g);
                continue;
            }
            if let Some(p) = world::coords(m, g) {
                t.pos = round2(arr(p));
            }
            if let Some(r) = world::rotation(m, g) {
                t.rot = round2(arr(r));
            }
            if !t.broken {
                let b = nat!(m, HAS_OBJECT_BEEN_BROKEN, &Args::new().guid(g).bool(false)).map(|r| r.bool());
                self.firsts.log(BROKEN, "HAS_OBJECT_BEEN_BROKEN", || format!("{b:?}"));
                t.broken = b == Some(true);
            }
        }
        for g in forget {
            self.tracked.remove(&g);
            self.ids.release(g);
        }

        // The round.
        let dist = |p: [f32; 3]| anchors.iter().map(|a| world::flat_distance(*a, v3(p))).fold(f32::INFINITY, f32::min);
        let cands: Vec<(u16, f32, bool)> = self.tracked.values().filter(|t| worth_sending(t)).map(|t| (t.id, dist(t.pos), t.pickup)).collect();
        let chosen: HashSet<u16> = choose(cands, MAX_PROPS).into_iter().collect();
        let mut next = HashMap::new();
        let mut locked = HashSet::new();
        if self.sites_on && !f.local_scene && f.partner.state_age.is_some_and(|t| t <= crate::roam::HIT_WINDOW)
            && let (Some(a), Some(b)) = (f.me_state, f.them)
        {
            for (&g, t) in &self.tracked {
                if !chosen.contains(&t.id) || !t.pickup || t.gone.is_some() || self.taken.contains_key(&g) { continue; }
                let old = self.reservations.get(&g).filter(|(model, _)| *model == t.model).map(|p| p.1);
                if let Some(guest) = pickup_owner(dist3(a.pos,t.pos), dist3(b.pos,t.pos), old) {
                    next.insert(g, (t.model, guest));
                    if !guest { locked.insert(t.id); }
                }
            }
        }
        self.reserve(m, next);
        let props: Vec<Prop> = self
            .tracked
            .values()
            .filter(|t| chosen.contains(&t.id))
            .map(|t| {
                let mut flags = if locked.contains(&t.id) { prop::HOST_LOCK } else { 0 };
                if t.broken {
                    flags |= prop::BROKEN;
                }
                if t.gone.is_some() {
                    flags |= prop::GONE;
                }
                let from = (dist3(t.origin, t.pos) > MOVED_M).then_some(t.origin);
                Prop { id: t.id, kind: if t.pickup { prop::PICKUP } else { prop::PROP }, model: t.model, pos: t.pos, rot: t.rot, flags, from }
            })
            .collect();
        self.round = self.round.wrapping_add(1);
        f.session.send_props(self.round, &props);
        self.counts.rounds += 1;
        self.counts.sent += props.len() as u64;
    }

    /// The guest says it took pickup `id`.
    fn collected(&mut self, m: &Mod, f: &Frame, id: u16) {
        let g = self.tracked.iter().find(|(_, t)| t.id == id).map(|(g, _)| *g);
        let v = verdict(g.and_then(|g| self.tracked.get(&g)));
        let Some(g) = g.filter(|_| v == Verdict::Take) else {
            self.counts.collects_refused += 1;
            dlog!(Info, "objects", "the guest took pickup {id}: refused ({v:?})");
            return;
        };
        let t = &self.tracked[&g];
        if self.reservations.get(&g) == Some(&(t.model, false))
            || !near_pickup(t.pos, f.them.map(|s| s.pos), f.partner.state_age)
            || !world::exists(m, g) || world::model_of(m, g) != Some(t.model)
        {
            self.counts.collects_refused += 1;
            dlog!(Debug, "objects", "pickup {id}: guest too far, stale state or object changed");
            return;
        }
        self.counts.collects_taken += 1;
        // Never deleted (deleting what the game owns is what crashed guests
        // in 0.2.0): hidden, and kept from this player.
        world::set_visible(m, g, false);
        world::set_collision(m, g, false);
        let r = nat!(m, BLOCK_PICKUP_FROM_PLAYER_COLLECTION, &Args::new().guid(g).bool(true));
        self.firsts.log(BLOCK, "BLOCK_PICKUP_FROM_PLAYER_COLLECTION", || if r.is_some() { "called".into() } else { "could not be called".into() });
        self.taken.insert(g, t.model);
        if let Some(t) = self.tracked.get_mut(&g) {
            t.gone = Some(Instant::now());
            dlog!(Info, "objects", "the guest took pickup {id} ({:016x}): hidden here", t.model);
        }
    }

    /// Replay a validated guest blast using the receiver-approved damage scale.
    fn boom_asked(&mut self, m: &Mod, f: &Frame, b: &Boom) {
        if !self.booms() {
            self.counts.booms_refused += 1;
            dlog!(Info, "objects", "the guest asked for an explosion at {}, but explosions are off here", crate::debug::a3(b.pos));
            return;
        }
        let owner = f.stand_in.filter(|_| !self.plain_booms && !self.owned_broken);
        let kind = shown_kind(b.kind);
        let pos = v3(b.pos);
        let answer = answer_ask(&mut self.book, b.pos, Instant::now(), owner.is_some());
        let made = match (answer, owner) {
            (BoomAnswer::Already, _) => {
                self.counts.booms_refused += 1;
                dlog!(Info, "objects", "the guest's explosion (type {}) at {}: one of this game's is already going off there", b.kind, crate::debug::a3(b.pos));
                return;
            }
            (BoomAnswer::Owned, Some(ped)) => {
                // The guest's stand-in, then the place (catalogue: v v i f i i f).
                let r = nat!(m, ADD_OWNED_EXPLOSION, &Args::new().guid(ped).vector(pos).int(kind).float(b.scale * BOOM_REAL).bool(true).bool(false).float(1.0));
                self.firsts.log(OWNED, "ADD_OWNED_EXPLOSION", || if r.is_some() { format!("called (owner {ped})") } else { "could not be called".into() });
                if r.is_none() {
                    dlog!(Warn, "objects", "ADD_OWNED_EXPLOSION could not be called: the guest's explosions are made owned by nobody from now on");
                    self.owned_broken = true;
                }
                r.map(|_| "owned by the guest's stand-in")
            }
            _ => None,
        };
        let made = made.or_else(|| {
            let r = nat!(m, ADD_EXPLOSION, &Args::new().vector(pos).int(kind).float(b.scale * BOOM_REAL).bool(true).bool(false).float(1.0));
            r.map(|_| "owned by nobody")
        });
        match made {
            Some(how) => {
                self.counts.booms_made += 1;
                dlog!(Info, "objects", "the guest's explosion (type {}, made as {kind}) at {}: scale {}, {how}", b.kind, crate::debug::a3(b.pos), b.scale);
            }
            None => self.break_booms("ADD_EXPLOSION could not be called".into()),
        }
    }

    /// Explosions and fires made here for the guest, this game run.
    pub fn booms_made(&self) -> u64 {
        self.counts.booms_made
    }

    /// What the guest did with the host's things, for `autotest.rs`.
    pub fn world_seen(&self, w: &mut crate::autotest::World) {
        w.booms_shown = self.counts.booms_shown;
        w.props_matched = self.counts.adopted;
        w.props_not_found = self.counts.not_found;
        (w.fires, w.fires_burning) = self.hazards.copied();
    }

    pub fn fires_made(&self) -> u64 {
        self.hazards.made()
    }

    fn forget_host(&mut self) {
        for g in std::mem::take(&mut self.tracked).into_keys() {
            self.ids.release(g);
        }
        self.empty_listings = 0;
    }

    // ---- The guest.

    fn on_boom(&mut self, m: &Mod, f: &Frame, b: &Boom) {
        if !self.booms() || f.hosting {
            return;
        }
        let near = f.me_state.is_some_and(|s| dist3(s.pos, b.pos) <= BOOM_SHOW);
        if !near {
            dlog!(Debug, "objects", "the host's explosion at {} is too far to show", crate::debug::a3(b.pos));
            return;
        }
        let kind = shown_kind(b.kind);
        let r = nat!(m, ADD_EXPLOSION, &Args::new().vector(v3(b.pos)).int(kind).float(b.scale * BOOM_HURT).bool(true).bool(false).float(1.0));
        self.firsts.log(ADD, "ADD_EXPLOSION", || if r.is_some() { "called".into() } else { "could not be called".into() });
        if r.is_none() {
            self.break_booms("ADD_EXPLOSION could not be called".into());
            return;
        }
        self.counts.booms_shown += 1;
        // Booked, so this player's watcher does not ask the host for it back.
        self.book.note(b.pos, Instant::now(), BOOM_PLAYED_FOR);
        dlog!(Info, "objects", "the host's explosion (type {}, shown as {kind}) at {}", b.kind, crate::debug::a3(b.pos));
    }

    fn guest_step(&mut self, m: &Mod, f: &Frame) {
        let now = Instant::now();
        if f.effects {
            let job = self.scan_due(f, now);
            let mine = job.and_then(|_| f.me.and_then(|g| world::coords(m, g)));
            if job == Some(Scan::Explosion) && let Some(at) = mine {
                self.last_boom = Some(now);
                self.watch_booms(m, f, &[at], now);
            }
            // Receiving and expiring copies must run even on non-scan frames.
            self.hazards.guest_step(m, f, mine.filter(|_| job == Some(Scan::Hazards)), now);
        } else {
            let _ = f.session.take_hazards();
        }
        let rounds = f.session.take_props();
        let dist = match (f.me_state, f.them) {
            (Some(a), Some(b)) => Some(world::flat_distance(v3(a.pos), v3(b.pos))),
            _ => None,
        };
        let active = self.props();
        if let Some(inside) = self.bubble.update(dist.filter(|_| active)) {
            dlog!(Info, "objects", "{} the host's objects ({} m from the host)", if inside { "entering" } else { "leaving" }, dist.map_or("?".into(), |d| format!("{d:.0}")));
        }
        if f.me.is_none() || !self.props() || !self.bubble.inside {
            if !self.mirrors.is_empty() {
                self.release_all(m, "out of the host's street");
            }
            return;
        }
        if !rounds.is_empty() {
            self.last_round = Some(now);
        }
        for (round, props) in rounds {
            for p in props {
                match self.mirrors.get_mut(&p.id) {
                    Some(c) if !coop_net::newer(round, c.round) => continue,
                    Some(c) if c.prop.model == p.model => {
                        c.round = round;
                        c.prop = p;
                        c.heard = now;
                    }
                    Some(_) => {
                        self.release(m, p.id, "now of another model");
                        self.mirrors.insert(p.id, Mirror { round, prop: p, heard: now, slot: Slot::Look(now), placed: None, renewed: None, hidden: false });
                    }
                    None => {
                        self.mirrors.insert(p.id, Mirror { round, prop: p, heard: now, slot: Slot::Look(now), placed: None, renewed: None, hidden: false });
                    }
                }
            }
        }
        let host_quiet = self.last_round.is_none_or(|t| now.saturating_duration_since(t) > HOST_QUIET) && f.partner.state_age.is_none_or(|a| a > HOST_QUIET);
        if !host_quiet {
            for id in stale_ids(self.mirrors.iter().map(|(id, c)| (*id, c.heard)), now) {
                self.release(m, id, "not heard of");
            }
        }
        let me_at = f.me_state.map(|s| s.pos);
        let on_foot = f.me_state.is_some_and(|s| s.vehicle.is_none());
        let mut looks = 0;
        let mut ids: Vec<u16> = self.mirrors.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let Some(c) = self.mirrors.get(&id) else { continue };
            match c.slot {
                Slot::Taken { copy, sent, attempts } if !c.prop.has(prop::GONE) => {
                    // GONE acknowledges the claim. Re-send a lost request only
                    // while nearby. The host rejects a second take of the same ID.
                    let near = me_at.is_some_and(|p| dist3(p, c.prop.pos) <= TOOK_NEAR);
                    if near && attempts < 3 && now.saturating_duration_since(sent) >= Duration::from_millis(450) {
                        self.counts.collects_sent += u64::from(f.session.send_collect(id));
                        if let Some(c) = self.mirrors.get_mut(&id) {
                            c.slot = Slot::Taken { copy, sent: now, attempts: attempts + 1 };
                        }
                    } else if !near && now.saturating_duration_since(sent) > STALE {
                        // The host still advertises it. Allow another approach.
                        if let Some(c) = self.mirrors.get_mut(&id) {
                            c.slot = copy.map_or(Slot::Look(now), Slot::Copy);
                        }
                    }
                }
                Slot::Look(when) if now >= when && looks < LOOKS_PER_FRAME => {
                    looks += 1;
                    self.look(m, id, now);
                }
                Slot::Asked { at, since } => self.find_asked(m, id, at, since, now),
                Slot::Own(g) | Slot::Copy(g) => {
                    let (mut g, mut exists) = (g, world::exists(m, g));
                    if !exists {
                        // An object's id lapses once nothing lists it: the
                        // same object is there under a new one.
                        if c.renewed.is_some_and(|t| now.saturating_duration_since(t) < RENEW_EVERY) {
                            continue;
                        }
                        let again = again(m, c);
                        if let (Some(new), Some(c)) = (again, self.mirrors.get_mut(&id)) {
                            c.slot = if matches!(c.slot, Slot::Own(_)) { Slot::Own(new) } else { Slot::Copy(new) };
                            c.renewed = Some(now);
                            (g, exists) = (new, true);
                        }
                    }
                    let Some(c) = self.mirrors.get(&id) else { continue };
                    let d = me_at.map_or(f32::INFINITY, |p| dist3(p, c.prop.pos));
                    if c.prop.kind == prop::PICKUP && !c.prop.has(prop::GONE | prop::HOST_LOCK) && took(c.slot, exists, d, on_foot) == Took::Yes {
                        let sent = f.session.send_collect(id);
                        self.counts.collects_sent += u64::from(sent);
                        dlog!(Info, "objects", "this player took the host's pickup {id} ({:016x}){}", c.prop.model, if sent { ": told the host" } else { " [not sent]" });
                        if let Some(c) = self.mirrors.get_mut(&id) {
                            if let Slot::Copy(g) = c.slot {
                                world::set_visible(m, g, false);
                                world::set_collision(m, g, false);
                                c.hidden = true;
                            }
                            let copy = if let Slot::Copy(g) = c.slot { Some(g) } else { None };
                            c.slot = Slot::Taken { copy, sent: now, attempts: 1 };
                        }
                        continue;
                    }
                    if !exists {
                        if let Some(c) = self.mirrors.get_mut(&id) {
                            c.slot = Slot::Look(now + LOOK_AGAIN);
                            c.placed = None;
                            c.hidden = false;
                        }
                        continue;
                    }
                    self.keep(m, id, g);
                }
                _ => {}
            }
        }
    }

    /// Looks for the guest's own object matching the host's `id`, or makes
    /// a copy.
    fn look(&mut self, m: &Mod, id: u16, now: Instant) {
        let Some(c) = self.mirrors.get(&id) else { return };
        let p = c.prop.clone();
        let used: Vec<Guid> = self
            .mirrors
            .values()
            .filter_map(|c| c.slot.reserved())
            .collect();
        let mut found = None;
        for at in [p.from, Some(p.pos)].into_iter().flatten() {
            let g = Some(world::closest_object(m, v3(at), MATCH_RADIUS, p.model));
            self.firsts.log(CLOSEST, "the closest listed object", || format!("{g:?} for {:016x}", p.model));
            let Some(g) = g.filter(|g| g.is_some() && !used.contains(g)) else { continue };
            if world::model_of(m, g) == Some(p.model) {
                self.right_models += 1;
                found = Some(g);
                break;
            }
            self.wrong_models += 1;
        }
        if found.is_none() && self.right_models == 0 && self.wrong_models >= WRONG_MODELS {
            self.break_props(m, format!("the closest listed object gave {WRONG_MODELS} objects of another model and none of the one asked"));
            return;
        }
        if let Some(g) = found {
            self.counts.adopted += 1;
            dlog!(Debug, "objects", "the host's {} {id} ({:016x}) is this game's own {g}", if p.kind == prop::PICKUP { "pickup" } else { "object" }, p.model);
            if let Some(c) = self.mirrors.get_mut(&id) {
                c.slot = Slot::Own(g);
            }
            return;
        }
        if self.spawn_on && !should_hide(&p) {
            self.spawn(m, id, &p, now);
            return;
        }
        self.counts.not_found += 1;
        if let Some(c) = self.mirrors.get_mut(&id) {
            c.slot = Slot::Look(now + LOOK_AGAIN);
        }
    }

    /// Asks for a copy of the host's `id` (`objects spawn on`).
    fn spawn(&mut self, m: &Mod, id: u16, p: &Prop, now: Instant) {
        if !world::load_model(m, p.model) {
            if let Some(c) = self.mirrors.get_mut(&id) {
                c.slot = Slot::Look(now + Duration::from_millis(500));
            }
            return;
        }
        let at = v3(p.pos);
        let args = Args::new().u64(p.model).vector(at).bool(false).bool(false).bool(true).bool(false).int(0).u64(0).int(0).u64(ID_BOX);
        let r = nat!(m, CREATE_OBJECT, &args);
        self.firsts.log(CREATE, "CREATE_OBJECT", || format!("{:x?}", r.map(|r| r.0)));
        if r.is_none() {
            self.break_props(m, "CREATE_OBJECT could not be called".into());
            return;
        }
        if let Some(c) = self.mirrors.get_mut(&id) {
            c.slot = Slot::Asked { at, since: now };
        }
    }

    fn find_asked(&mut self, m: &Mod, id: u16, at: Vector3, since: Instant, now: Instant) {
        let Some(model) = self.mirrors.get(&id).map(|c| c.prop.model) else { return };
        let used: Vec<Guid> = self.mirrors.values().filter_map(|c| c.slot.reserved()).collect();
        let g = Some(world::closest_object(m, at, MATCH_RADIUS, model)).filter(|g| g.is_some() && !used.contains(g));
        let Some(c) = self.mirrors.get_mut(&id) else { return };
        match g {
            Some(g) => {
                self.counts.spawned += 1;
                world::freeze(m, g, true);
                c.slot = Slot::Copy(g);
                dlog!(Debug, "objects", "copy of the host's {id} ({model:016x}) made: {g}");
            }
            None if now.saturating_duration_since(since) > FIND_FOR => {
                self.counts.not_found += 1;
                dlog!(Debug, "objects", "the copy of {id} ({model:016x}) did not turn up within {} s", FIND_FOR.as_secs());
                c.slot = Slot::Look(now + LOOK_AGAIN);
            }
            None => {}
        }
    }

    /// Keeps one where the host has it: moved, hidden or shown.
    fn keep(&mut self, m: &Mod, id: u16, g: Guid) {
        let Some(c) = self.mirrors.get_mut(&id) else { return };
        // Preserve the real matching fragment when the engine already broke it.
        let fractured = self.sites_on && c.prop.kind == prop::PROP && c.prop.has(prop::BROKEN)
            && nat!(m, HAS_OBJECT_BEEN_BROKEN, &Args::new().guid(g).bool(false)).is_some_and(|r| r.bool());
        let hide = (should_hide(&c.prop) && !fractured) || (c.prop.kind == prop::PICKUP && c.prop.has(prop::HOST_LOCK));
        if hide != c.hidden {
            world::set_visible(m, g, !hide);
            world::set_collision(m, g, !hide);
            if c.prop.kind == prop::PICKUP {
                // Hidden is not enough for a pickup: it could still be taken.
                nat!(m, BLOCK_PICKUP_FROM_PLAYER_COLLECTION, &Args::new().guid(g).bool(hide));
            }
            c.hidden = hide;
            if hide {
                self.counts.hidden += 1;
                dlog!(Debug, "objects", "the host's {id} {}: hidden here", if c.prop.has(prop::GONE) { "is gone" } else { "broke" });
            }
        }
        // Pickups stay where the game put them; objects are held where the
        // host has them.
        if !hide && !fractured && c.prop.kind == prop::PROP && needs_place(c.placed, &c.prop) {
            // Held where the host has it: the host's game moves it.
            world::freeze(m, g, true);
            world::place(m, g, v3(c.prop.pos), c.prop.rot[2]);
            world::set_rotation(m, g, v3(c.prop.rot));
            c.placed = Some((c.prop.pos, c.prop.rot));
            self.counts.moved += 1;
        }
    }

    /// Gives one back to the game: the guest's own shown and let go where it
    /// is, a copy deleted.
    fn release(&mut self, m: &Mod, id: u16, why: &str) {
        let Some(c) = self.mirrors.remove(&id) else { return };
        let slot = match c.slot {
            Slot::Taken { copy: Some(g), .. } if world::exists(m, g) && world::model_of(m, g) == Some(c.prop.model) => Slot::Copy(g),
            Slot::Own(g) if !world::exists(m, g) => again(m, &c).map_or(c.slot, Slot::Own),
            Slot::Copy(g) if !world::exists(m, g) => again(m, &c).map_or(c.slot, Slot::Copy),
            slot => slot,
        };
        match slot {
            Slot::Own(g) if world::exists(m, g) => {
                if c.hidden {
                    world::set_visible(m, g, true);
                    world::set_collision(m, g, true);
                    if c.prop.kind == prop::PICKUP {
                        nat!(m, BLOCK_PICKUP_FROM_PLAYER_COLLECTION, &Args::new().guid(g).bool(false));
                    }
                }
                if c.placed.is_some() {
                    world::freeze(m, g, false);
                }
            }
            Slot::Copy(g) if world::exists(m, g) => {
                let mut var = g;
                nat!(m, DELETE_OBJECT, &Args::new().ptr(&raw mut var));
            }
            _ => {}
        }
        dlog!(Trace, "objects", "let go of the host's {id}: {why}");
    }

    fn release_all(&mut self, m: &Mod, why: &str) {
        if self.mirrors.is_empty() {
            return;
        }
        let n = self.mirrors.len();
        let ids: Vec<u16> = self.mirrors.keys().copied().collect();
        for id in ids {
            self.release(m, id, why);
        }
        dlog!(Info, "objects", "let go of {n} of the host's objects: {why}");
    }
}

impl Feature for Objects {
    fn name(&self) -> &'static str {
        "objects"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        if !self.reservations.is_empty() && (!f.hosting || !self.sites_on || !self.props() || f.local_scene
            || f.partner.state_age.is_none_or(|t| t > crate::roam::HIT_WINDOW)
            || self.reservation_at.is_none_or(|t| t.elapsed() > Duration::from_secs(1))) {
            self.reserve(m, HashMap::new());
        }
        if self.effects_active && !f.effects {
            self.hazards.reset(m);
            self.boom_since = None;
        }
        self.effects_active = f.effects;
        self.site_step(m, f);
        if f.hosting {
            self.release_all(m, "hosting now");
            self.hazards.forget_guest(m, "hosting now");
            self.host_step(m, f);
        } else {
            if !self.tracked.is_empty() {
                self.forget_host();
            }
            self.hazards.forget_host();
            self.guest_step(m, f);
        }
        None
    }

    fn idle(&mut self, m: &Mod, _me: Option<Guid>) {
        if !self.reservations.is_empty() { self.reserve(m, HashMap::new()); }
        self.release_all(m, "not connected");
        self.hazards.forget_guest(m, "not connected");
        if !self.tracked.is_empty() {
            self.forget_host();
        }
    }

    fn on_event(&mut self, m: &Mod, f: &Frame, e: &Event) {
        match e {
            Event::Site(change) => self.site_event(f, *change),
            Event::Boom(b) if f.effects && (near_source(f.me_state.map(|s| s.pos), b.pos, BOOM_RADIUS)
                || near_source(f.them.map(|s| s.pos), b.pos, BOOM_RADIUS)) => self.on_boom(m, f, b),
            Event::BoomAsked(b) if f.hosting && f.effects
                && near_source(f.them.map(|s| s.pos), b.pos, BOOM_RADIUS) => self.boom_asked(m, f, b),
            Event::HazardAsked(h) if f.hosting && f.effects
                && near_source(f.them.map(|s| s.pos), h.pos, hazards::FIRE_RADIUS) => self.hazards.asked(m, h),
            Event::Collected { prop } if f.hosting && self.props() => self.collected(m, f, *prop),
            Event::Collected { prop } if f.hosting => dlog!(Info, "objects", "the guest took pickup {prop}, but objects are off here"),
            _ => {}
        }
    }

    fn menu(&mut self, ui: &mut Ui, _connected: bool) {
        if ui.toggle("Share explosions (the host's)", &mut self.booms_on) {
            dlog!(Info, "objects", "explosions switched {} from the menu", if self.booms_on { "on" } else { "off" });
        }
        self.hazards.menu(ui);
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        let [first, rest @ ..] = words else { return None };
        if !first.eq_ignore_ascii_case("objects") {
            return None;
        }
        const HOW: &str = "use: objects [status] | objects on|off | objects booms on|off | objects owner on|off | objects fires on|off | objects spawn on|off";
        let rest: Vec<String> = rest.iter().map(|w| w.to_ascii_lowercase()).collect();
        let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
        Some(match rest.as_slice() {
            [] | ["status"] => Ok(self.describe()),
            ["on"] => {
                self.props_on = true;
                Ok("objects on (experimental): the host sends its moved and broken objects and its pickups; the guest moves, hides and takes its own to match".into())
            }
            ["off"] => {
                self.props_on = false;
                Ok("objects off: each game keeps its own".into())
            }
            ["booms" | "explosions", "on"] => {
                self.booms_on = true;
                Ok("explosions on: the host's are shown on the guest's game (without damage)".into())
            }
            ["booms" | "explosions", "off"] => {
                self.booms_on = false;
                Ok("explosions off".into())
            }
            ["owner", "on"] => {
                self.plain_booms = false;
                Ok("the guest's explosions are made on the host owned by their stand-in (ADD_OWNED_EXPLOSION)".into())
            }
            ["owner", "off"] => {
                self.plain_booms = true;
                Ok("the guest's explosions are made on the host owned by nobody (ADD_EXPLOSION)".into())
            }
            ["fires" | "hazards", "on"] => {
                self.hazards.on = true;
                Ok("fires and projectiles on (experimental): the host's fires are copied on the guest, the guest's own fires are started on the host, projectiles are logged".into())
            }
            ["fires" | "hazards", "off"] => {
                self.hazards.on = false;
                Ok("fires and projectiles off".into())
            }
            ["spawn", "on"] => {
                self.spawn_on = true;
                Ok("copies on: where the guest has no object of its own to match, one is made (CREATE_OBJECT, untried: save first)".into())
            }
            ["spawn", "off"] => {
                self.spawn_on = false;
                Ok("copies off: only the guest's own objects are matched".into())
            }
            _ => Err(HOW.into()),
        })
    }

    fn reset(&mut self, m: &Mod, _me: Option<Guid>) {
        self.reserve(m, HashMap::new());
        self.sites = sites::Sites::default();
        self.sites_on = false;
        for (g, model) in self.taken.drain() {
            if world::exists(m, g) && world::model_of(m, g) == Some(model) {
                world::set_visible(m, g, true);
                world::set_collision(m, g, true);
                nat!(m, BLOCK_PICKUP_FROM_PLAYER_COLLECTION, &Args::new().guid(g).bool(false));
            }
        }
        self.release_all(m, "the session ended");
        self.forget_host();
        self.bubble = Bubble::default();
        self.last_round = None;
        self.effects_active = false;
        self.book = BoomBook::default();
        self.boom_since = None;
        self.hazards.reset(m);
    }

    fn natives(&self) -> &'static [(&'static str, u64)] {
        NATIVES
    }

    fn experimental(&self) -> bool {
        true
    }

    fn kept(&self) -> Vec<(&'static str, String)> {
        vec![
            ("objects_booms", self.booms_on.to_string()),
            ("objects_props", self.props_on.to_string()),
            ("objects_spawn", self.spawn_on.to_string()),
            ("objects_hazards", self.hazards.on.to_string()),
        ]
    }

    fn restore(&mut self, key: &str, value: &str) {
        let on = value == "true";
        match key {
            "objects_booms" => self.booms_on = on,
            "objects_props" => self.props_on = on,
            "objects_spawn" => self.spawn_on = on,
            "objects_hazards" => self.hazards.on = on,
            _ => {}
        }
    }

    fn describe(&self) -> String {
        let c = &self.counts;
        let state = |on: bool, broken: &Option<String>| match (on, broken) {
            (_, Some(why)) => format!("off for this game run ({why})"),
            (true, None) => "on".to_owned(),
            (false, None) => "off".to_owned(),
        };
        format!(
            "explosions {}: sent {}, shown {}, guest's asked {}, made here {} ({}), refused {}; {}; objects {} (copies {}): host followed {} in {} scans, sent {} in {} rounds, pickups taken by the guest {} (refused {}); guest following {}, own matched {}, copies made {}, none found {}, moved {}, hidden {}, pickups taken {}",
            state(self.booms_on, &self.booms_broken),
            c.booms_sent,
            c.booms_shown,
            c.booms_asked,
            c.booms_made,
            if self.plain_booms || self.owned_broken { "owned by nobody" } else { "owned by the stand-in" },
            c.booms_refused,
            self.hazards.describe(),
            state(self.props(), &self.props_broken),
            if self.spawn_on { "on" } else { "off" },
            self.tracked.len(),
            c.scans,
            c.sent,
            c.rounds,
            c.collects_taken,
            c.collects_refused,
            self.mirrors.len(),
            c.adopted,
            c.spawned,
            c.not_found,
            c.moved,
            c.hidden,
            c.collects_sent,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(n: u64) -> Guid {
        Guid { low: n, high: 7 }
    }

    #[test]
    fn an_asked_explosion_is_noted_round_its_reach() {
        assert_eq!(asked_boom_reach(0), ASKED_BOOM_M, "a grenade");
        assert_eq!(asked_boom_reach(-1), ASKED_BOOM_M, "not named");
        assert_eq!(asked_boom_reach(7), ASKED_BIG_BOOM_M, "a car");
        const { assert!(ASKED_BIG_BOOM_M > ASKED_BOOM_M) };
        assert!(ASKED_BOOM_HOLD >= BOOM_PLAYED_FOR);
    }

    #[test]
    fn ids_are_kept_never_zero_and_not_reused_at_once() {
        let mut ids = Ids::default();
        let a = ids.id_of(g(1)).unwrap();
        assert_ne!(a, 0);
        assert_eq!(ids.id_of(g(1)), Some(a), "the same object keeps its number");
        let b = ids.id_of(g(2)).unwrap();
        assert_ne!(a, b);
        ids.release(g(1));
        assert_ne!(ids.id_of(g(3)), Some(a), "a freed number waits its turn");
        ids.last = u16::MAX - 1;
        let wrap = [ids.id_of(g(4)).unwrap(), ids.id_of(g(5)).unwrap()];
        assert!(!wrap.contains(&0) && !wrap.contains(&b), "{wrap:?}");
    }

    #[test]
    fn explosions_still_going_off_are_not_sent_again() {
        let mut book = BoomBook::default();
        let t = Instant::now();
        assert!(book.is_new([0.0, 0.0, 0.0], t));
        assert!(!book.is_new([5.0, 0.0, 0.0], t + Duration::from_millis(500)), "the same one");
        assert!(book.is_new([20.0, 0.0, 0.0], t + Duration::from_millis(500)), "another place");
        assert_eq!(book.latest(), Some([20.0, 0.0, 0.0]));
        assert!(book.is_new([1.0, 0.0, 0.0], t + BOOM_SAME_FOR + Duration::from_millis(1)), "later: a new one");
    }

    #[test]
    fn the_hosts_explosions_played_here_are_not_asked_back() {
        // The guest plays the host's explosion, then its watcher finds it
        // a little off (the narrowing is good to a few metres).
        let mut book = BoomBook::default();
        let t = Instant::now();
        book.note([100.0, 50.0, 10.0], t, BOOM_PLAYED_FOR);
        assert!(!book.is_new([103.0, 48.0, 10.5], t + Duration::from_millis(150)), "the replay");
        assert!(!book.is_new([101.0, 50.0, 10.0], t + Duration::from_millis(2500)), "still the replay, past the usual 2 s");
        assert!(book.is_new([130.0, 50.0, 10.0], t + Duration::from_millis(200)), "another one beside it is the guest's own");
        assert!(book.is_new([100.0, 50.0, 10.0], t + BOOM_PLAYED_FOR + Duration::from_millis(1)), "later: the guest's own");
    }

    #[test]
    fn the_guests_explosions_made_here_are_not_sent_back() {
        let mut book = BoomBook::default();
        let t = Instant::now();
        assert_eq!(answer_ask(&mut book, [0.0, 0.0, 0.0], t, true), BoomAnswer::Owned);
        // The host's watcher finds it going off a moment later.
        assert!(!book.is_new([3.0, 2.0, 0.0], t + Duration::from_millis(120)), "not sent back as a Boom");
        assert!(!book.is_new([0.0, 0.0, 0.0], t + Duration::from_millis(2900)));
        assert_eq!(answer_ask(&mut book, [40.0, 0.0, 0.0], t, false), BoomAnswer::Plain, "no stand-in");
        // One of the host's own went off there first: not made twice.
        let mut own = BoomBook::default();
        assert!(own.is_new([10.0, 10.0, 0.0], t));
        assert_eq!(answer_ask(&mut own, [12.0, 9.0, 0.0], t + Duration::from_millis(300), true), BoomAnswer::Already);
    }

    #[test]
    fn a_full_book_forgets_its_oldest() {
        let mut book = BoomBook::default();
        let t = Instant::now();
        for i in 0..BOOK_CAP + 4 {
            book.note([i as f32 * 100.0, 0.0, 0.0], t, BOOM_PLAYED_FOR);
        }
        assert_eq!(book.recent.len(), BOOK_CAP);
        assert!(!book.near([0.0, 0.0, 0.0], 1.0, t), "the oldest went");
        assert!(book.near([(BOOK_CAP + 3) as f32 * 100.0, 0.0, 0.0], 1.0, t));
    }

    #[test]
    fn an_explosion_is_found_to_within_a_few_metres() {
        for target in [[37.0, -81.0, 2.0], [-110.0, 5.0, 0.0], [0.0, 0.0, 0.0], [60.0, 60.0, -3.0]] {
            let mut calls = 0;
            let at = locate(
                |c, r| {
                    calls += 1;
                    dist3(c, target) <= r
                },
                [0.0, 0.0, 0.0],
                BOOM_RADIUS,
                BOOM_FINE,
            );
            assert!(dist3(at, target) <= BOOM_FINE * 1.5, "{target:?}: found {at:?}");
            assert!(calls <= 4 * 15, "{calls} looks");
        }
    }

    #[test]
    fn a_vanished_explosion_gives_the_best_guess() {
        let at = locate(|_, _| false, [1.0, 2.0, 3.0], BOOM_RADIUS, BOOM_FINE);
        assert_eq!(at, [1.0, 2.0, 3.0]);
    }

    #[test]
    fn explosion_types_are_named_or_unknown() {
        assert_eq!(name_kind(|k| k == 7), 7);
        assert_eq!(name_kind(|_| false), -1);
        assert_eq!(shown_kind(-1), BOOM_FALLBACK);
        assert_eq!(shown_kind(9), 9);
    }

    fn tracked(id: u16, pickup: bool) -> Tracked {
        Tracked { id, model: 5, pickup, origin: [0.0; 3], pos: [0.0; 3], rot: [0.0; 3], broken: false, seen: Instant::now(), gone: None }
    }

    #[test]
    fn only_what_differs_between_the_games_is_sent() {
        let still = tracked(1, false);
        assert!(!worth_sending(&still), "an object where it always was");
        assert!(worth_sending(&Tracked { pos: [1.0, 0.0, 0.0], ..still.clone() }), "moved");
        assert!(!worth_sending(&Tracked { pos: [0.2, 0.0, 0.0], ..still.clone() }), "jiggled");
        assert!(worth_sending(&Tracked { broken: true, ..still.clone() }));
        assert!(worth_sending(&tracked(2, true)), "pickups always");
    }

    #[test]
    fn pickups_go_first_then_the_nearest() {
        let cands = vec![(1, 5.0, false), (2, 30.0, true), (3, 1.0, false), (4, 10.0, true)];
        assert_eq!(choose(cands.clone(), 10), vec![4, 2, 3, 1]);
        assert_eq!(choose(cands, 3), vec![4, 2, 3]);
    }

    #[test]
    fn reservation_is_sticky_and_expires() {
        assert_eq!(pickup_owner(1., 1., None), Some(false));
        assert_eq!(pickup_owner(2., 1., None), Some(true));
        assert_eq!(pickup_owner(1., 3.5, Some(true)), Some(true));
        assert_eq!(pickup_owner(1., 5., Some(true)), Some(false));
        assert_eq!(pickup_owner(5., 5., Some(true)), None);
    }

    #[test]
    fn the_host_decides_what_the_guest_took() {
        assert_eq!(verdict(None), Verdict::Unknown);
        assert_eq!(verdict(Some(&tracked(1, false))), Verdict::NotAPickup);
        assert_eq!(verdict(Some(&Tracked { gone: Some(Instant::now()), ..tracked(1, true) })), Verdict::AlreadyGone);
        assert_eq!(verdict(Some(&tracked(1, true))), Verdict::Take);
    }

    fn a_prop() -> Prop {
        Prop { id: 1, kind: prop::PROP, model: 5, pos: [10.0, 0.0, 0.0], rot: [0.0, 0.0, 90.0], flags: 0, from: None }
    }

    #[test]
    fn copies_are_moved_only_when_the_host_moved_them() {
        let p = a_prop();
        assert!(needs_place(None, &p), "never placed");
        assert!(!needs_place(Some((p.pos, p.rot)), &p));
        assert!(!needs_place(Some(([10.1, 0.0, 0.0], [0.0, 0.0, 92.0])), &p), "near enough");
        assert!(needs_place(Some(([11.0, 0.0, 0.0], p.rot)), &p));
        assert!(needs_place(Some((p.pos, [0.0, 0.0, 120.0])), &p));
        assert!(!needs_place(Some((p.pos, [0.0, 0.0, -270.0])), &p), "the same turn");
        assert!(!should_hide(&p));
        assert!(should_hide(&Prop { flags: prop::BROKEN, ..p.clone() }));
        assert!(should_hide(&Prop { flags: prop::GONE, ..p }));
    }

    #[test]
    fn pickup_claim_requires_a_recent_nearby_guest() {
        let pending = Slot::Taken { copy: Some(g(1)), sent: Instant::now(), attempts: 2 };
        assert_eq!(pending.reserved(), Some(g(1)));
        let at = [1.0, 2.0, 1.0];
        assert!(near_pickup(at, Some([2.0, 3.0, 1.0]), Some(Duration::from_millis(200))));
        assert!(!near_pickup(at, Some([2.0, 3.0, 50.0]), Some(Duration::ZERO)));
        assert!(!near_pickup(at, Some(at), Some(Duration::from_secs(9))));
        assert!(!near_pickup(at, None, None));
    }

    #[test]
    fn props_unheard_for_two_seconds_are_let_go() {
        let now = Instant::now();
        let old = now.checked_sub(STALE + Duration::from_millis(10)).unwrap_or(now);
        if old == now {
            return;
        }
        assert_eq!(stale_ids([(3, old), (1, now), (2, old)].into_iter(), now), vec![2, 3]);
    }

    #[test]
    fn a_pickup_is_taken_by_vanishing_beside_the_player_or_walking_into_a_copy() {
        let own = Slot::Own(g(1));
        let copy = Slot::Copy(g(2));
        assert_eq!(took(own, false, 2.0, true), Took::Yes, "it went with the player beside it");
        assert_eq!(took(own, false, 30.0, true), Took::No, "it went with the player far off");
        assert_eq!(took(own, true, 0.5, true), Took::No, "the game decides for its own");
        assert_eq!(took(copy, true, 1.0, true), Took::Yes);
        assert_eq!(took(copy, true, 1.0, false), Took::No, "not from a car");
        assert_eq!(took(copy, true, 3.0, true), Took::No);
        assert_eq!(took(Slot::Taken { copy: None, sent: Instant::now(), attempts: 1 }, false, 0.0, true), Took::No, "once");
    }

    #[test]
    fn scan_budget_rotates_and_skips_unavailable_jobs() {
        let mut next = 0;
        for _ in 0..2 {
            for job in [Scan::Explosion, Scan::Hazards, Scan::Props] {
                assert_eq!(choose_scan(&mut next, [true; 3]), Some(job));
            }
        }
        assert_eq!(choose_scan(&mut next, [false; 3]), None);
        assert_eq!(choose_scan(&mut next, [false, true, false]), Some(Scan::Hazards));
    }

    #[test]
    fn effects_require_a_plausible_source() {
        assert!(!near_source(None, [0.0; 3], BOOM_RADIUS));
        assert!(near_source(Some([0.0; 3]), [130.0, 0.0, 0.0], BOOM_RADIUS));
        assert!(!near_source(Some([0.0; 3]), [130.0, 0.0, 0.0], hazards::FIRE_RADIUS));
        assert!(!near_source(Some([0.0; 3]), [f32::NAN; 3], BOOM_RADIUS));
    }

    #[test]
    fn free_roam_effects_respect_saved_opt_outs() {
        let mut o = Objects::default();
        o.enable_effects();
        assert!(o.booms() && o.hazards.on && !o.spawn_on);
        o.restore("objects_booms", "false");
        o.restore("objects_hazards", "false");
        assert!(!o.booms() && !o.hazards.on);
        o.booms_broken = Some("unavailable".into());
        o.enable_effects();
        assert!(!o.booms());
    }

    #[test]
    fn commands() {
        let mut o = Objects::default();
        assert!(!o.booms_on && !o.props_on && !o.spawn_on, "all off by default");
        assert!(o.command(&["crowd"]).is_none());
        assert!(o.command(&["objects"]).unwrap().unwrap().starts_with("explosions off"));
        let mut k = Objects::default();
        k.restore("objects_booms", "true");
        k.restore("objects_props", "true");
        assert!(k.booms_on && k.props_on && !k.spawn_on);
        assert_eq!(k.kept().len(), 4);
        k.restore("objects_hazards", "true");
        assert!(k.hazards.on);
        assert!(o.command(&["OBJECTS", "On"]).unwrap().is_ok());
        assert!(o.props_on);
        assert!(o.command(&["objects", "booms", "off"]).unwrap().is_ok());
        assert!(!o.booms_on);
        assert!(o.command(&["objects", "spawn", "on"]).unwrap().is_ok());
        assert!(o.spawn_on);
        assert!(o.command(&["objects", "dance"]).unwrap().is_err());
        assert!(!o.hazards.on, "fires off by default");
        assert!(o.command(&["objects", "fires", "on"]).unwrap().is_ok());
        assert!(o.hazards.on);
        assert!(!o.plain_booms, "owned by the stand-in by default");
        assert!(o.command(&["objects", "owner", "off"]).unwrap().is_ok());
        assert!(o.plain_booms);
        assert!(o.command(&["objects", "status"]).unwrap().unwrap().contains("objects on (copies on)"));
        o.booms_broken = Some("test".into());
        assert!(o.describe().contains("off for this game run (test)"));
    }
}
