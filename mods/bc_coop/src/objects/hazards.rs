//! Fires and flying projectiles (enabled in Free Roam, experimental: `objects
//! fires on`).
//!
//! **The host** lists, every 250 ms, the fires round each player
//! (`GET_NUMBER_OF_FIRES_IN_RANGE` to know there are some, then
//! `GET_CLOSEST_FIRE_POS` asked from the player and from points round them,
//! since it only gives the nearest) and one flying projectile round each
//! (`IS_PROJECTILE_IN_AREA`, narrowed down like an explosion). Each keeps a
//! number while it lasts ([`Tracker`]), and the list goes out as a round
//! ([`coop_net::Session::send_hazards`]; an empty one says there are none).
//!
//! **The guest** starts a copy of each host fire (`START_SCRIPT_FIRE`) and
//! puts it out (`STOP_FIRE_IN_RANGE` round its place, further for a bigger
//! one: [`stop_m`]; no remover for one fire is named in this build) when it
//! has been missing from the rounds for 2 s while the host talks, when the
//! host has sent no round at all for [`HOST_GONE`] (its switch went off), or
//! when the session ends ([`FireCopies`]). The host sends one empty round
//! when its switch goes off. Copies do no harm the host does not decide: the
//! host's own fire is what burns the guest's stand-in. Projectiles are only
//! logged: there is no safe native to draw one, and the explosion at the end
//! arrives as a `Boom` anyway.
//!
//! Fires the guest's own game starts near its player (not where a copy is or
//! was lately: [`COPY_EMBERS`]) are asked of the host once each
//! ([`coop_net::Session::send_hazard_ask`]), and noted for the crowd
//! ([`crate::asked`]) so the hurt the guest's fire does to copies of the
//! host's people is not reported too. The host starts them for real where
//! none burns already, puts its own out after [`MADE_FOR`] (a script fire may
//! never burn out by itself), and keeps at most [`MADE_CAP`] (the oldest is
//! put out first). The host's fire comes back to the guest in its rounds:
//! one within [`ECHO_M`] of a place the guest asked about is followed but not
//! copied, and never put out here (the guest's own fire burns there).
//!
//! None of these natives is confirmed in this build. Argument shapes are the
//! catalogue's (`vendor/larp-mod-api/src/catalog.rs`); what they mean is
//! GTA V's, except `START_SCRIPT_FIRE` (`v f q f i`, read as RDR2's tail:
//! place, size, a name as the game's own string object or null, strength,
//! flags: a guess). First answers are
//! logged; nonsense switches the part off for the game run.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use coop_net::{Hazard, MAX_HAZARDS, hazard, round2};
use larp_mod_api::menu::Ui;
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Mod, Vector3};

use super::{BoomBook, arr, call, dist3, locate, v3};
use crate::debug::dlog;
use crate::feature::Frame;

macro_rules! nat {
    ($m:expr, $name:ident, $args:expr) => {
        call($m, n::$name, stringify!($name), $args)
    };
}

/// How often fires and projectiles are listed.
const EVERY: Duration = Duration::from_millis(250);
/// How far round a player fires are listed (m).
pub(super) const FIRE_RADIUS: f32 = 60.0;
/// The points round a player `GET_CLOSEST_FIRE_POS` is asked from, besides
/// the player: eight ways at each of these distances (m).
const FIRE_RINGS: [f32; 2] = [20.0, 42.0];
/// Fires this close are one (the game spreads one into many small ones).
const FIRE_SAME_M: f32 = 3.0;
/// A fire's own little patch, counted for its size (m).
const FIRE_PATCH_M: f32 = 4.0;
/// The biggest size sent.
const FIRE_MAX_SCALE: f32 = 25.0;
/// How far round a player projectiles are looked for (m), across and up.
const PROJ_RADIUS: f32 = 60.0;
const PROJ_HEIGHT: f32 = 30.0;
/// Narrowed down to this (m).
const PROJ_FINE: f32 = 3.0;
/// A projectile this far from where one was a round ago is the same (m).
const PROJ_SAME_M: f32 = 35.0;
/// Unseen this long, a fire or a projectile is forgotten (detection
/// flickers: a fire missed in one listing is still burning).
const FIRE_FORGET: Duration = Duration::from_millis(1500);
const PROJ_FORGET: Duration = Duration::from_millis(600);
/// A copy missing from the host's rounds this long is put out.
const COPY_STALE: Duration = Duration::from_secs(2);
/// The host has said nothing for this long: its copies wait (the link, not
/// the fires).
const HOST_QUIET: Duration = Duration::from_secs(1);
/// The host has sent no round for this long: its copies are put out all the
/// same (it switched its fires off, say, with the link still fine).
const HOST_GONE: Duration = Duration::from_secs(10);
/// The guest's own fire this near a copy (or one put out lately) is the
/// copy's spread, not its own (m). At least: a big copy reaches as far as
/// it is put out ([`stop_m`]).
const COPY_NEAR_M: f32 = 8.0;
/// A copy put out is still "near" for this long (its embers: what survived
/// the put-out burns on until the game's fire dies by itself).
const COPY_EMBERS: Duration = Duration::from_secs(20);
/// A copy heard this far from where it was started is started again (m).
const COPY_MOVED_M: f32 = 5.0;
/// The guest asks once per place this long.
const ASK_AGAIN: Duration = Duration::from_secs(30);
/// A host fire heard this near a place the guest asked about (while
/// [`ASK_AGAIN`] holds it) is the guest's own fire come back: not copied,
/// and never put out here (m).
const ECHO_M: f32 = 6.0;
/// The host starts nothing where one of its own burns this near (m).
const BURNING_M: f32 = 4.0;
/// The host puts out a fire it started for the guest after this.
const MADE_FOR: Duration = Duration::from_secs(30);
/// The most fires the host keeps burning for the guest: the oldest is put
/// out to make room for a new one.
const MADE_CAP: usize = 16;
/// Put out this far round its place (m), for the smallest fire; more for a
/// bigger one ([`stop_m`]), up to [`STOP_MAX_M`].
const STOP_M: f32 = 3.0;
/// Metres more put out per unit of a fire's size.
const STOP_PER_SIZE: f32 = 0.4;
const STOP_MAX_M: f32 = 12.0;
/// The place a guest's fire was asked for is noted for the crowd
/// ([`crate::asked`]) this far round it (m) for the smallest fire, more for a
/// bigger one, up to the cap...
const ASKED_FIRE_M: f32 = 6.0;
const ASKED_FIRE_PER_SIZE: f32 = 0.5;
const ASKED_FIRE_MAX_M: f32 = 18.0;
/// ...for as long as the host keeps it burning, and a little more.
const ASKED_FIRE_HOLD: Duration = Duration::from_secs(MADE_FOR.as_secs() + 2);
/// A host projectile heard is logged again only after this.
const PROJ_HEARD_FOR: Duration = Duration::from_secs(5);
/// A started fire is looked for this long after.
const CHECK_AFTER: Duration = Duration::from_secs(1);
/// Started fires never found before `START_SCRIPT_FIRE` is taken for
/// making none.
const NEVER_STARTED: u32 = 5;
/// Nonsense counts before the lister is switched off.
const NONSENSE: u32 = 5;
/// Listings in a row with fires counted but none found.
const NONE_FOUND: u32 = 20;
/// A projectile at every look for this long is nonsense.
const PROJ_ALWAYS: Duration = Duration::from_secs(20);
/// The size a guest's ask is started at when it gave none.
const START_SIZE: f32 = 2.0;
/// `START_SCRIPT_FIRE`'s strength (a guess).
const START_STRENGTH: f32 = 1.0;

/// Bits of [`Hazards::firsts`]: the first answer of each, logged once.
const COUNT: u32 = 0;
const CLOSEST: u32 = 1;
const START: u32 = 2;
const STOP: u32 = 3;
const PROJ: u32 = 4;

// ---- Pure: numbers that last.

/// One fire or projectile followed.
#[derive(Clone, Debug)]
struct Seen {
    id: u16,
    kind: u8,
    pos: [f32; 3],
    vel: [f32; 3],
    scale: f32,
    seen: Instant,
}

fn same_m(kind: u8) -> f32 {
    if kind == hazard::PROJECTILE { PROJ_SAME_M } else { FIRE_SAME_M }
}

fn forget_after(kind: u8) -> Duration {
    if kind == hazard::PROJECTILE { PROJ_FORGET } else { FIRE_FORGET }
}

/// Gives each fire or projectile a number that lasts while it does: one
/// found where one of its kind was (nearest first) keeps that one's number;
/// numbers are never 0 and not given again while in use.
#[derive(Default)]
struct Tracker {
    last: u16,
    list: Vec<Seen>,
}

impl Tracker {
    fn next_id(&mut self) -> u16 {
        for _ in 0..=u16::MAX {
            self.last = self.last.wrapping_add(1);
            if self.last != 0 && !self.list.iter().any(|s| s.id == self.last) {
                return self.last;
            }
        }
        0
    }

    /// One listing: `(kind, place, size)` each. The numbers of the new ones.
    fn update(&mut self, found: &[(u8, [f32; 3], f32)], now: Instant) -> Vec<u16> {
        // Pairs nearest first, each side once.
        let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
        for (fi, (kind, pos, _)) in found.iter().enumerate() {
            for (si, s) in self.list.iter().enumerate() {
                let d = dist3(s.pos, *pos);
                if s.kind == *kind && d <= same_m(*kind) {
                    pairs.push((d, fi, si));
                }
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut found_of: Vec<Option<usize>> = vec![None; self.list.len()];
        let mut matched = vec![false; found.len()];
        for (_, fi, si) in pairs {
            if !matched[fi] && found_of[si].is_none() {
                matched[fi] = true;
                found_of[si] = Some(fi);
            }
        }
        for (si, fi) in found_of.into_iter().enumerate() {
            let Some(fi) = fi else { continue };
            let (_, pos, scale) = found[fi];
            let s = &mut self.list[si];
            let dt = now.saturating_duration_since(s.seen).as_secs_f32();
            if s.kind == hazard::PROJECTILE && dt > 0.0 {
                let old = s.pos;
                s.vel = round2([0, 1, 2].map(|i| ((pos[i] - old[i]) / dt).clamp(-999.0, 999.0)));
            }
            s.pos = pos;
            s.scale = scale;
            s.seen = now;
        }
        let mut new = Vec::new();
        for (fi, (kind, pos, scale)) in found.iter().enumerate() {
            if matched[fi] {
                continue;
            }
            let id = self.next_id();
            if id == 0 {
                break;
            }
            self.list.push(Seen { id, kind: *kind, pos: *pos, vel: [0.0; 3], scale: *scale, seen: now });
            new.push(id);
        }
        self.list.retain(|s| now.saturating_duration_since(s.seen) <= forget_after(s.kind));
        new
    }

    /// What goes in a round: projectiles first (they are brief), at most
    /// [`MAX_HAZARDS`].
    fn hazards(&self) -> Vec<Hazard> {
        let mut out: Vec<Hazard> = self.list.iter().map(|s| Hazard { id: s.id, kind: s.kind, pos: s.pos, vel: s.vel, scale: s.scale, weapon: 0 }).collect();
        out.sort_by_key(|h| (std::cmp::Reverse(h.kind), h.id));
        out.truncate(MAX_HAZARDS);
        out
    }

    fn get(&self, id: u16) -> Option<&Seen> {
        self.list.iter().find(|s| s.id == id)
    }

    fn clear(&mut self) {
        self.list.clear();
    }
}

/// Merges listings from several points: one within [`FIRE_SAME_M`] of one
/// already kept is the same.
fn merge(into: &mut Vec<[f32; 3]>, pos: [f32; 3]) -> bool {
    if into.iter().any(|p| dist3(*p, pos) <= FIRE_SAME_M) {
        return false;
    }
    into.push(pos);
    true
}

/// The points round `at` the nearest fire is asked from.
fn probe_points(at: [f32; 3]) -> Vec<[f32; 3]> {
    let mut out = vec![at];
    for r in FIRE_RINGS {
        for i in 0..8u8 {
            let a = f32::from(i) * std::f32::consts::FRAC_PI_4;
            out.push([at[0] + r * a.cos(), at[1] + r * a.sin(), at[2]]);
        }
    }
    out
}

/// The size `START_SCRIPT_FIRE` is given for a fire of `scale`.
fn started_size(scale: f32) -> f32 {
    if scale > 0.0 { scale.min(FIRE_MAX_SCALE) } else { START_SIZE }
}

/// How far round a fire of `scale` started here is put out (m): a big one
/// spreads further than [`STOP_M`], and what is left of it would burn on.
fn stop_m(scale: f32) -> f32 {
    (STOP_M + started_size(scale) * STOP_PER_SIZE).min(STOP_MAX_M)
}

/// How far round the guest's own fire of `scale`, asked of the host, the
/// crowd sends no `Impact` ([`crate::asked`]).
fn asked_fire_reach(scale: f32) -> f32 {
    (ASKED_FIRE_M + (scale - 1.0).max(0.0) * ASKED_FIRE_PER_SIZE).min(ASKED_FIRE_MAX_M)
}

/// What became of a host fire heard.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Heard {
    /// Not copied yet: start it.
    New,
    /// Not copied yet, but where the guest asked for one of its own: the
    /// guest's fire burns there already. Followed, not started.
    Echo,
    /// Copied already.
    Same,
    /// Its number now names a fire somewhere else: put out the old one
    /// (`out`, when one was started there), and start it (`start`, unless
    /// it is an echo now).
    Moved { out: Option<([f32; 3], f32)>, start: bool },
}

#[derive(Clone, Debug)]
struct FireCopy {
    pos: [f32; 3],
    scale: f32,
    heard: Instant,
    /// Started here; false for an echo of the guest's own fire, which is
    /// never put out here.
    started: bool,
}

/// A copy taken out of the list.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Gone {
    id: u16,
    pos: [f32; 3],
    scale: f32,
    /// Put it out: it was started here.
    started: bool,
}

/// The guest's copies of the host's fires, by the host's number.
#[derive(Default)]
struct FireCopies {
    by: HashMap<u16, FireCopy>,
    /// Places of copies put out lately, how far they reach, and when.
    embers: Vec<([f32; 3], f32, Instant)>,
}

/// How far round a copy of `scale` (or its embers) a fire is its spread.
fn near_m(scale: f32) -> f32 {
    COPY_NEAR_M.max(stop_m(scale))
}

impl FireCopies {
    /// `echo`: `h` burns where the guest asked for a fire of its own lately.
    fn hear(&mut self, h: &Hazard, now: Instant, echo: bool) -> Heard {
        match self.by.get_mut(&h.id) {
            Some(c) if dist3(c.pos, h.pos) <= COPY_MOVED_M => {
                c.heard = now;
                c.scale = c.scale.max(h.scale);
                Heard::Same
            }
            Some(c) => {
                let old = c.clone();
                *c = FireCopy { pos: h.pos, scale: h.scale, heard: now, started: !echo };
                self.embers.push((old.pos, near_m(old.scale), now));
                Heard::Moved { out: old.started.then_some((old.pos, old.scale)), start: !echo }
            }
            None => {
                self.by.insert(h.id, FireCopy { pos: h.pos, scale: h.scale, heard: now, started: !echo });
                if echo { Heard::Echo } else { Heard::New }
            }
        }
    }

    /// The copies missing from the rounds too long, taken out. None while
    /// the host is quiet (the link, not the fires), unless it has been
    /// quiet past [`HOST_GONE`]: then all of them. `last_round`: when the
    /// host's last round came.
    fn stale(&mut self, now: Instant, last_round: Option<Instant>) -> Vec<Gone> {
        self.embers.retain(|(_, _, at)| now.saturating_duration_since(*at) <= COPY_EMBERS);
        let quiet = last_round.map_or(Duration::MAX, |t| now.saturating_duration_since(t));
        if quiet > HOST_QUIET && quiet <= HOST_GONE {
            return Vec::new();
        }
        let all = quiet > HOST_GONE;
        let mut out: Vec<Gone> = self
            .by
            .iter()
            .filter(|(_, c)| all || now.saturating_duration_since(c.heard) > COPY_STALE)
            .map(|(id, c)| Gone { id: *id, pos: c.pos, scale: c.scale, started: c.started })
            .collect();
        out.sort_unstable_by_key(|g| g.id);
        for g in &out {
            self.by.remove(&g.id);
            self.embers.push((g.pos, near_m(g.scale), now));
        }
        out
    }

    /// Whether a fire at `pos` is a copy's (or its spread, or its embers),
    /// or the host's echo of the guest's own.
    fn near_copy(&self, pos: [f32; 3], now: Instant) -> bool {
        self.by.values().any(|c| dist3(c.pos, pos) <= near_m(c.scale))
            || self.embers.iter().any(|(p, m, at)| now.saturating_duration_since(*at) <= COPY_EMBERS && dist3(*p, pos) <= *m)
    }

    /// All of them, taken out.
    fn drain(&mut self) -> Vec<Gone> {
        self.embers.clear();
        let mut out: Vec<Gone> = self.by.drain().map(|(id, c)| Gone { id, pos: c.pos, scale: c.scale, started: c.started }).collect();
        out.sort_unstable_by_key(|g| g.id);
        out
    }

    fn len(&self) -> usize {
        self.by.len()
    }
}

/// The fires the host started for the guest: each put out after
/// [`MADE_FOR`], and at most [`MADE_CAP`] at once.
#[derive(Default)]
struct Made {
    /// Place, size, when started; oldest first.
    list: Vec<([f32; 3], f32, Instant)>,
}

impl Made {
    /// Room for one more: the oldest taken out when full, to put out.
    fn make_room(&mut self) -> Option<([f32; 3], f32)> {
        (self.list.len() >= MADE_CAP).then(|| {
            let (p, s, _) = self.list.remove(0);
            (p, s)
        })
    }

    /// One started. Call [`Made::make_room`] first.
    fn push(&mut self, pos: [f32; 3], scale: f32, now: Instant) {
        self.list.push((pos, scale, now));
    }

    /// The ones burnt their time, taken out: to put out.
    fn due(&mut self, now: Instant) -> Vec<([f32; 3], f32)> {
        let (old, keep): (Vec<_>, Vec<_>) = self.list.drain(..).partition(|(_, _, at)| now.saturating_duration_since(*at) >= MADE_FOR);
        self.list = keep;
        old.into_iter().map(|(p, s, _)| (p, s)).collect()
    }

    /// All of them, taken out.
    fn drain(&mut self) -> Vec<([f32; 3], f32)> {
        self.list.drain(..).map(|(p, s, _)| (p, s)).collect()
    }
}

/// Fires this mod started, each looked for once [`CHECK_AFTER`] later: a
/// native that never makes one is switched off.
#[derive(Default)]
struct Checks {
    pending: Vec<([f32; 3], Instant)>,
    found: u32,
    missing: u32,
}

impl Checks {
    fn started(&mut self, pos: [f32; 3], now: Instant) {
        if self.pending.len() < 64 {
            self.pending.push((pos, now));
        }
    }

    /// The places due a look.
    fn due(&mut self, now: Instant) -> Vec<[f32; 3]> {
        let (due, wait): (Vec<_>, Vec<_>) = self.pending.drain(..).partition(|(_, at)| now.saturating_duration_since(*at) >= CHECK_AFTER);
        self.pending = wait;
        due.into_iter().map(|(p, _)| p).collect()
    }

    /// One looked for: whether the starter makes nothing, by now.
    fn result(&mut self, burning: bool) -> bool {
        if burning {
            self.found += 1;
        } else {
            self.missing += 1;
        }
        self.found == 0 && self.missing >= NEVER_STARTED
    }
}

#[derive(Default)]
struct Counts {
    listings: u64,
    rounds: u64,
    fires_sent: u64,
    projectiles_seen: u64,
    copies_started: u64,
    copies_out: u64,
    /// Host fires that were the guest's own come back, not copied.
    echoes: u64,
    projectiles_heard: u64,
    asked: u64,
    made: u64,
    refused: u64,
    made_out: u64,
    /// Fires started here that the game counted a moment later.
    burning: u64,
}

#[derive(Default)]
pub struct Hazards {
    /// This player's switch (kept as `objects_hazards`); enabled by the Free Roam profile.
    pub on: bool,
    fires_broken: Option<String>,
    starter_broken: Option<String>,
    proj_broken: Option<String>,
    firsts: u32,
    counts: Counts,
    last: Option<Instant>,
    nonsense: u32,
    none_found: u32,
    checks: Checks,
    // The host.
    tracker: Tracker,
    round: u32,
    proj_since: Option<Instant>,
    /// Fires started for the guest, to put out after [`MADE_FOR`].
    made: Made,
    /// A round was sent since the switch was last on: one empty round goes
    /// when it is switched off, so the guest puts its copies out.
    rounds_out: bool,
    // The guest.
    copies: FireCopies,
    last_round: Option<Instant>,
    own: Tracker,
    asked_at: BoomBook,
    /// Host projectiles heard, by number, when.
    heard_proj: HashMap<u16, Instant>,
}

impl Hazards {
    fn first(&mut self, bit: u32, name: &str, what: impl FnOnce() -> String) {
        if self.firsts & (1 << bit) == 0 {
            self.firsts |= 1 << bit;
            dlog!(Info, "objects", "{name} first answer: {} (not yet confirmed in this build)", what());
        }
    }

    fn fires(&self) -> bool {
        self.on && self.fires_broken.is_none()
    }

    fn starter(&self) -> bool {
        self.on && self.starter_broken.is_none()
    }

    fn projectiles(&self) -> bool {
        self.on && self.proj_broken.is_none()
    }

    fn break_fires(&mut self, why: String) {
        dlog!(Warn, "objects", "fires are not listed for the rest of this game run: {why}");
        self.fires_broken = Some(why);
        self.tracker.list.retain(|s| s.kind != hazard::FIRE);
        self.own.clear();
    }

    fn break_starter(&mut self, m: &Mod, why: String) {
        dlog!(Warn, "objects", "fires are not started for the rest of this game run: {why}");
        self.starter_broken = Some(why);
        self.forget_guest(m, "fires are not started");
    }

    fn break_projectiles(&mut self, why: String) {
        dlog!(Warn, "objects", "projectiles are not listed for the rest of this game run: {why}");
        self.proj_broken = Some(why);
        self.tracker.list.retain(|s| s.kind != hazard::PROJECTILE);
    }

    // ---- Natives.

    /// How many fires burn within `r` of `at`; None (and counted as
    /// nonsense) for an impossible answer.
    fn count(&mut self, m: &Mod, at: [f32; 3], r: f32) -> Option<i32> {
        let n = nat!(m, GET_NUMBER_OF_FIRES_IN_RANGE, &Args::new().vector(v3(at)).float(r)).map(|r| r.int());
        self.first(COUNT, "GET_NUMBER_OF_FIRES_IN_RANGE", || format!("{n:?} within {r} m"));
        let Some(n) = n else {
            self.break_fires("GET_NUMBER_OF_FIRES_IN_RANGE could not be called".into());
            return None;
        };
        if !(0..=10_000).contains(&n) {
            self.nonsense += 1;
            dlog!(Debug, "objects", "GET_NUMBER_OF_FIRES_IN_RANGE gave {n}");
            if self.nonsense >= NONSENSE {
                self.break_fires(format!("GET_NUMBER_OF_FIRES_IN_RANGE gave impossible counts {NONSENSE} times"));
            }
            return None;
        }
        Some(n)
    }

    /// The nearest fire to `at`.
    fn closest(&mut self, m: &Mod, at: [f32; 3]) -> Option<[f32; 3]> {
        // Room for a padded vector and more, in case it writes 24 bytes.
        let mut out = [Vector3::default(); 2];
        let r = nat!(m, GET_CLOSEST_FIRE_POS, &Args::new().ptr(out.as_mut_ptr()).vector(v3(at))).map(|r| r.bool());
        let p = arr(out[0]);
        self.first(CLOSEST, "GET_CLOSEST_FIRE_POS", || format!("{r:?} at {}", crate::debug::a3(p)));
        let real = p.iter().all(|c| c.is_finite() && c.abs() < 100_000.0) && p != [0.0; 3];
        (r == Some(true) && real).then_some(round2(p))
    }

    /// The fires round each of `anchors`, merged.
    fn list_fires(&mut self, m: &Mod, anchors: &[[f32; 3]]) -> Vec<[f32; 3]> {
        let mut out: Vec<[f32; 3]> = Vec::new();
        let mut counted = 0;
        for a in anchors {
            let Some(n) = self.count(m, *a, FIRE_RADIUS) else { return Vec::new() };
            if n == 0 {
                continue;
            }
            counted += n;
            let mut here = 0;
            for q in probe_points(*a) {
                if let Some(p) = self.closest(m, q)
                    && dist3(p, *a) <= FIRE_RADIUS
                    && merge(&mut out, p)
                {
                    here += 1;
                }
                if here >= n || out.len() >= MAX_HAZARDS {
                    break;
                }
            }
        }
        if counted > 0 && out.is_empty() {
            self.none_found += 1;
            if self.none_found >= NONE_FOUND {
                self.break_fires(format!("GET_CLOSEST_FIRE_POS found none of the fires counted {NONE_FOUND} listings in a row"));
                return Vec::new();
            }
        } else if !out.is_empty() {
            self.none_found = 0;
        }
        self.counts.listings += 1;
        out
    }

    /// A fire's size: the fires in its patch.
    fn size(&mut self, m: &Mod, at: [f32; 3]) -> f32 {
        self.count(m, at, FIRE_PATCH_M).map_or(1.0, |n| (n.max(1) as f32).min(FIRE_MAX_SCALE))
    }

    /// Whether a projectile flies in the box `centre` ± `half` across.
    fn proj_in(&mut self, m: &Mod, centre: [f32; 3], half: f32) -> Option<bool> {
        let lo = Vector3::new(centre[0] - half, centre[1] - half, centre[2] - PROJ_HEIGHT);
        let hi = Vector3::new(centre[0] + half, centre[1] + half, centre[2] + PROJ_HEIGHT);
        let r = nat!(m, IS_PROJECTILE_IN_AREA, &Args::new().vector(lo).vector(hi).bool(false)).map(|r| r.bool());
        self.first(PROJ, "IS_PROJECTILE_IN_AREA", || format!("{r:?} ({PROJ_RADIUS} m round a player)"));
        r
    }

    /// One projectile round each of `anchors`, found to a few metres.
    fn list_projectiles(&mut self, m: &Mod, anchors: &[[f32; 3]], now: Instant) -> Vec<[f32; 3]> {
        let mut out: Vec<[f32; 3]> = Vec::new();
        for a in anchors {
            match self.proj_in(m, *a, PROJ_RADIUS) {
                None => {
                    self.break_projectiles("IS_PROJECTILE_IN_AREA could not be called".into());
                    return Vec::new();
                }
                Some(false) => continue,
                Some(true) => {}
            }
            let at = locate(|c, r| self.proj_in(m, c, r) == Some(true), *a, PROJ_RADIUS, PROJ_FINE);
            if !out.iter().any(|p| dist3(*p, at) <= PROJ_FINE * 2.0) {
                out.push(round2(at));
            }
        }
        if out.is_empty() {
            self.proj_since = None;
        } else if now.saturating_duration_since(*self.proj_since.get_or_insert(now)) > PROJ_ALWAYS {
            self.break_projectiles(format!("IS_PROJECTILE_IN_AREA said yes at every look for {} s", PROJ_ALWAYS.as_secs()));
            return Vec::new();
        }
        out
    }

    /// Starts a fire at `pos` (`START_SCRIPT_FIRE`, shape guessed).
    fn start(&mut self, m: &Mod, pos: [f32; 3], scale: f32, now: Instant) -> bool {
        if !self.starter() {
            return false;
        }
        let size = started_size(scale);
        // The third argument is one of the game's own string objects (it reads
        // flags at +0x14 and the text at +0x28), never a C string: a plain ""
        // had it hash stray memory, and the game froze (2026-12-22). Null is
        // the case the handler checks for: no name, hash 0.
        let r = nat!(m, START_SCRIPT_FIRE, &Args::new().vector(v3(pos)).float(size).u64(0).float(START_STRENGTH).int(0));
        self.first(START, "START_SCRIPT_FIRE", || format!("{:x?} (size {size})", r.map(|r| r.0[0])));
        if r.is_none() {
            self.break_starter(m, "START_SCRIPT_FIRE could not be called".into());
            return false;
        }
        self.checks.started(pos, now);
        true
    }

    /// Puts out the fires round `pos`, as far as one of `scale` reaches
    /// ([`stop_m`]).
    fn put_out(&mut self, m: &Mod, pos: [f32; 3], scale: f32) {
        let r = nat!(m, STOP_FIRE_IN_RANGE, &Args::new().vector(v3(pos)).float(stop_m(scale)));
        self.first(STOP, "STOP_FIRE_IN_RANGE", || if r.is_some() { "called".into() } else { "could not be called".into() });
    }

    /// Looks for the fires started a moment ago.
    fn check_started(&mut self, m: &Mod, now: Instant) {
        for pos in self.checks.due(now) {
            let Some(n) = self.count(m, pos, FIRE_PATCH_M) else { continue };
            dlog!(Debug, "objects", "a fire started at {}: {n} burning there a moment later", crate::debug::a3(pos));
            self.counts.burning += u64::from(n > 0);
            if self.checks.result(n > 0) {
                self.break_starter(m, format!("START_SCRIPT_FIRE made no fire {NEVER_STARTED} times"));
                return;
            }
        }
    }

    // ---- The host.

    pub(super) fn due(&self, now: Instant) -> bool {
        self.on && self.last.is_none_or(|t| now.saturating_duration_since(t) >= EVERY)
    }

    pub fn host_step(&mut self, m: &Mod, f: &Frame, anchors: &[Vector3], now: Instant, scan: bool) {
        // Fires started for the guest burn out by the clock.
        for (pos, scale) in self.made.due(now) {
            self.put_out(m, pos, scale);
            self.counts.made_out += 1;
            dlog!(Debug, "objects", "the fire started for the guest at {} is put out ({} s)", crate::debug::a3(pos), MADE_FOR.as_secs());
        }
        if !self.on {
            // Switched off: one empty round says so, and the guest puts its
            // copies out at once (it would after HOST_GONE anyway).
            if std::mem::take(&mut self.rounds_out) {
                self.tracker.clear();
                self.round = self.round.wrapping_add(1);
                f.session.send_hazards(self.round, &[]);
                dlog!(Info, "objects", "fires and projectiles switched off here: an empty round sent to the guest");
            }
            return;
        }
        if !scan { return; }
        self.last = Some(now);
        if self.starter() {
            self.check_started(m, now);
        }
        let anchors: Vec<[f32; 3]> = anchors.iter().map(|a| arr(*a)).collect();
        let mut found: Vec<(u8, [f32; 3], f32)> = Vec::new();
        if self.fires() {
            for p in self.list_fires(m, &anchors) {
                let s = self.size(m, p);
                found.push((hazard::FIRE, p, s));
            }
        }
        if self.projectiles() {
            found.extend(self.list_projectiles(m, &anchors, now).into_iter().map(|p| (hazard::PROJECTILE, p, 1.0)));
        }
        for id in self.tracker.update(&found, now) {
            if let Some(s) = self.tracker.get(id) {
                let what = if s.kind == hazard::FIRE { "a fire" } else { "a projectile" };
                dlog!(Debug, "objects", "{what} at {} (size {}): number {id}", crate::debug::a3(s.pos), s.scale);
                if s.kind == hazard::PROJECTILE {
                    self.counts.projectiles_seen += 1;
                }
            }
        }
        let list = self.tracker.hazards();
        self.round = self.round.wrapping_add(1);
        f.session.send_hazards(self.round, &list);
        self.rounds_out = true;
        self.counts.rounds += 1;
        self.counts.fires_sent += list.iter().filter(|h| h.kind == hazard::FIRE).count() as u64;
    }

    /// The guest's game started a fire: started here for real, where none
    /// burns already.
    pub fn asked(&mut self, m: &Mod, h: &Hazard) {
        if h.kind != hazard::FIRE {
            return;
        }
        if !self.starter() {
            self.counts.refused += 1;
            dlog!(Info, "objects", "the guest asked for a fire at {}, but fires are off here", crate::debug::a3(h.pos));
            return;
        }
        if self.count(m, h.pos, BURNING_M).is_some_and(|n| n > 0) {
            self.counts.refused += 1;
            dlog!(Info, "objects", "the guest's fire at {}: one burns here already", crate::debug::a3(h.pos));
            return;
        }
        let now = Instant::now();
        if let Some((pos, scale)) = self.made.make_room() {
            self.put_out(m, pos, scale);
            self.counts.made_out += 1;
            dlog!(Info, "objects", "{MADE_CAP} fires burn for the guest already: the oldest, at {}, is put out to make room", crate::debug::a3(pos));
        }
        if self.start(m, h.pos, h.scale, now) {
            self.counts.made += 1;
            self.made.push(h.pos, h.scale, now);
            dlog!(Info, "objects", "the guest's fire (their {}) at {}: started here for real", h.id, crate::debug::a3(h.pos));
        }
    }

    pub fn forget_host(&mut self) {
        self.tracker.clear();
        self.proj_since = None;
        self.rounds_out = false;
    }

    // ---- The guest.

    pub fn guest_step(&mut self, m: &Mod, f: &Frame, me: Option<Vector3>, now: Instant) {
        let rounds = f.session.take_hazards();
        if !self.on {
            self.forget_guest(m, "switched off");
            return;
        }
        if !rounds.is_empty() {
            self.last_round = Some(now);
        }
        for (_, list) in rounds {
            for h in list {
                // Host probes around both players. Ignore unrelated locations.
                if !super::near_source(f.me_state.map(|s| s.pos), h.pos, FIRE_RADIUS)
                    && !super::near_source(f.them.map(|s| s.pos), h.pos, FIRE_RADIUS) {
                    continue;
                }
                if h.kind == hazard::PROJECTILE {
                    if self.heard_proj.insert(h.id, now).is_none() {
                        self.counts.projectiles_heard += 1;
                        dlog!(Debug, "objects", "the host's projectile {} at {} flying {}: not drawn here (its explosion comes as a Boom)", h.id, crate::debug::a3(h.pos), crate::debug::a3(h.vel));
                    }
                    continue;
                }
                if !self.starter() {
                    continue;
                }
                // The guest's own fire, asked of the host, comes back in its
                // rounds: it burns here already.
                let echo = self.asked_at.near(h.pos, ECHO_M, now);
                match self.copies.hear(&h, now, echo) {
                    Heard::Same => {}
                    Heard::Echo => {
                        self.counts.echoes += 1;
                        dlog!(Debug, "objects", "the host's fire {} at {} is this player's own, asked for: not copied", h.id, crate::debug::a3(h.pos));
                    }
                    Heard::New => {
                        if self.start(m, h.pos, h.scale, now) {
                            self.counts.copies_started += 1;
                            dlog!(Debug, "objects", "the host's fire {} at {} (size {}): copied here", h.id, crate::debug::a3(h.pos), h.scale);
                        }
                    }
                    Heard::Moved { out, start } => {
                        if let Some((pos, scale)) = out {
                            self.put_out(m, pos, scale);
                        }
                        if start && self.start(m, h.pos, h.scale, now) {
                            self.counts.copies_started += 1;
                        }
                    }
                }
            }
        }
        self.heard_proj.retain(|_, at| now.saturating_duration_since(*at) < PROJ_HEARD_FOR);
        let quiet = self.last_round.is_some_and(|t| now.saturating_duration_since(t) > HOST_GONE);
        let gone = self.copies.stale(now, self.last_round);
        if quiet && !gone.is_empty() {
            dlog!(Info, "objects", "no fires from the host for {} s: its {} copies are put out here", HOST_GONE.as_secs(), gone.len());
        }
        for g in gone {
            if g.started {
                self.put_out(m, g.pos, g.scale);
                self.counts.copies_out += 1;
                dlog!(Debug, "objects", "the host's fire {} at {} went out there: put out here", g.id, crate::debug::a3(g.pos));
            } else {
                dlog!(Debug, "objects", "the host's fire {} at {} (this player's own) went out there: left burning here", g.id, crate::debug::a3(g.pos));
            }
        }
        // This player's own fires.
        let Some(me) = me else { return };
        if self.last.is_some_and(|t| now.saturating_duration_since(t) < EVERY) {
            return;
        }
        self.last = Some(now);
        if self.starter() {
            self.check_started(m, now);
        }
        if !self.fires() {
            return;
        }
        let listed = self.list_fires(m, &[arr(me)]);
        let mine: Vec<(u8, [f32; 3], f32)> = listed.into_iter().filter(|p| !self.copies.near_copy(*p, now)).map(|p| (hazard::FIRE, p, 0.0)).collect();
        for id in self.own.update(&mine, now) {
            let Some(pos) = self.own.get(id).map(|s| s.pos) else { continue };
            if self.asked_at.near(pos, COPY_NEAR_M, now) {
                continue;
            }
            let scale = self.size(m, pos);
            self.asked_at.note(pos, now, ASK_AGAIN);
            // Noted before sending, sent or not: the guest's game burns
            // copies of the host's people here, and the host decides.
            crate::asked::note(pos, asked_fire_reach(scale), ASKED_FIRE_HOLD);
            let sent = f.session.send_hazard_ask(&Hazard { id, kind: hazard::FIRE, pos, vel: [0.0; 3], scale, weapon: 0 });
            self.counts.asked += u64::from(sent);
            dlog!(Info, "objects", "this player's own fire at {} (size {scale}){}", crate::debug::a3(pos), if sent { ": asked the host to start it" } else { " [not sent]" });
        }
    }

    /// Puts out every copy (the session ended, hosting now, or switched
    /// off).
    pub fn forget_guest(&mut self, m: &Mod, why: &str) {
        let all = self.copies.drain();
        if !all.is_empty() {
            let started: Vec<Gone> = all.into_iter().filter(|g| g.started).collect();
            for g in &started {
                self.put_out(m, g.pos, g.scale);
            }
            self.counts.copies_out += started.len() as u64;
            dlog!(Info, "objects", "put out {} copies of the host's fires: {why}", started.len());
        }
        self.own.clear();
        self.heard_proj.clear();
        self.last_round = None;
    }

    pub fn reset(&mut self, m: &Mod) {
        self.forget_guest(m, "the session ended");
        self.forget_host();
        for (pos, scale) in self.made.drain() {
            self.put_out(m, pos, scale);
        }
        self.rounds_out = false;
        self.asked_at = BoomBook::default();
        self.checks.pending.clear();
        self.last = None;
    }

    pub fn menu(&mut self, ui: &mut Ui) {
        if ui.toggle("Share fires and projectiles (experimental)", &mut self.on) {
            dlog!(Info, "objects", "fires and projectiles switched {} from the menu", if self.on { "on" } else { "off" });
        }
    }

    /// On the guest: copies of the host's fires now, and how many fires
    /// started here were counted burning a moment later.
    pub fn copied(&self) -> (usize, u64) {
        (self.copies.len(), self.counts.burning)
    }

    /// The guest's fires started here, this game run.
    pub fn made(&self) -> u64 {
        self.counts.made
    }

    pub fn describe(&self) -> String {
        let c = &self.counts;
        let state = match (&self.fires_broken, &self.starter_broken, &self.proj_broken) {
            _ if !self.on => "off".to_owned(),
            (None, None, None) => "on".to_owned(),
            (a, b, p) => format!("on, but off for this game run: {}", [a, b, p].into_iter().flatten().cloned().collect::<Vec<_>>().join("; ")),
        };
        format!(
            "fires and projectiles {state}: host {} listings, {} rounds, {} fires sent, {} projectiles seen, guest's fires started {} (refused {}, put out {}); guest {} copies now, started {}, put out {}, own come back {}, projectiles heard {}, own fires asked {}",
            c.listings,
            c.rounds,
            c.fires_sent,
            c.projectiles_seen,
            c.made,
            c.refused,
            c.made_out,
            self.copies.len(),
            c.copies_started,
            c.copies_out,
            c.echoes,
            c.projectiles_heard,
            c.asked,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn later(t: Instant, ms: u64) -> Instant {
        t + Duration::from_millis(ms)
    }

    #[test]
    fn a_fire_keeps_its_number_while_it_burns() {
        let mut t = Tracker::default();
        let now = Instant::now();
        let new = t.update(&[(hazard::FIRE, [0.0, 0.0, 0.0], 1.0), (hazard::FIRE, [20.0, 0.0, 0.0], 2.0)], now);
        assert_eq!(new.len(), 2);
        assert!(!new.contains(&0));
        let (a, b) = (new[0], new[1]);
        // A little off (the listing is good to a few metres), and b missed once.
        assert!(t.update(&[(hazard::FIRE, [1.0, 1.0, 0.0], 3.0)], later(now, 250)).is_empty());
        assert_eq!(t.get(a).map(|s| s.scale), Some(3.0));
        assert!(t.get(b).is_some(), "missed once: still burning");
        assert!(t.update(&[(hazard::FIRE, [1.0, 1.0, 0.0], 3.0), (hazard::FIRE, [20.5, 0.0, 0.0], 2.0)], later(now, 500)).is_empty(), "b found again");
        assert_eq!(t.hazards().iter().map(|h| h.id).collect::<Vec<_>>(), vec![a, b]);
        // b goes out.
        let at = later(now, 500) + FIRE_FORGET + Duration::from_millis(1);
        assert!(t.update(&[(hazard::FIRE, [0.5, 0.0, 0.0], 3.0)], at).is_empty());
        assert!(t.get(b).is_none());
        // A new fire there gets a new number, not b's at once.
        let c = t.update(&[(hazard::FIRE, [0.5, 0.0, 0.0], 3.0), (hazard::FIRE, [20.0, 0.0, 0.0], 1.0)], at);
        assert_eq!(c.len(), 1);
        assert_ne!(c[0], a);
        assert_ne!(c[0], b);
    }

    #[test]
    fn two_fires_close_by_keep_their_own_numbers() {
        let mut t = Tracker::default();
        let now = Instant::now();
        let ids = t.update(&[(hazard::FIRE, [0.0, 0.0, 0.0], 1.0), (hazard::FIRE, [2.5, 0.0, 0.0], 1.0)], now);
        // Both found again, listed the other way round: nearest pairs win.
        assert!(t.update(&[(hazard::FIRE, [2.6, 0.0, 0.0], 1.0), (hazard::FIRE, [0.1, 0.0, 0.0], 1.0)], later(now, 250)).is_empty());
        assert_eq!(t.get(ids[0]).map(|s| s.pos), Some([0.1, 0.0, 0.0]));
        assert_eq!(t.get(ids[1]).map(|s| s.pos), Some([2.6, 0.0, 0.0]));
    }

    #[test]
    fn a_projectile_is_followed_and_its_speed_worked_out() {
        let mut t = Tracker::default();
        let now = Instant::now();
        let id = t.update(&[(hazard::PROJECTILE, [0.0, 0.0, 10.0], 1.0)], now)[0];
        assert!(t.update(&[(hazard::PROJECTILE, [10.0, 0.0, 9.0], 1.0)], later(now, 500)).is_empty(), "the same one, further on");
        assert_eq!(t.get(id).map(|s| s.vel), Some([20.0, 0.0, -2.0]));
        // A fire where it was is not it.
        assert_eq!(t.update(&[(hazard::FIRE, [10.0, 0.0, 9.0], 1.0), (hazard::PROJECTILE, [20.0, 0.0, 8.0], 1.0)], later(now, 1000)).len(), 1);
        let h = t.hazards();
        assert_eq!(h[0].kind, hazard::PROJECTILE, "projectiles first");
        assert!(h.iter().all(Hazard::is_sane), "{h:?}");
        // Gone quickly.
        t.update(&[], later(now, 1000) + PROJ_FORGET + Duration::from_millis(1));
        assert!(t.get(id).is_none());
    }

    #[test]
    fn numbers_skip_zero_and_those_in_use() {
        let mut t = Tracker { last: u16::MAX - 1, list: Vec::new() };
        let now = Instant::now();
        let a = t.update(&[(hazard::FIRE, [0.0; 3], 1.0)], now)[0];
        assert_eq!(a, u16::MAX);
        t.last = a - 1;
        let ids = t.update(&[(hazard::FIRE, [0.0; 3], 1.0), (hazard::FIRE, [100.0, 0.0, 0.0], 1.0), (hazard::FIRE, [200.0, 0.0, 0.0], 1.0)], now);
        assert_eq!(ids.len(), 2);
        assert!(!ids.contains(&0) && !ids.contains(&a), "{ids:?} vs {a}");
    }

    #[test]
    fn a_round_is_capped() {
        let mut t = Tracker::default();
        let found: Vec<(u8, [f32; 3], f32)> = (0..MAX_HAZARDS + 10).map(|i| (hazard::FIRE, [i as f32 * 10.0, 0.0, 0.0], 1.0)).collect();
        t.update(&found, Instant::now());
        assert_eq!(t.hazards().len(), MAX_HAZARDS);
    }

    #[test]
    fn listings_from_several_points_merge() {
        let mut out = Vec::new();
        assert!(merge(&mut out, [0.0, 0.0, 0.0]));
        assert!(!merge(&mut out, [2.0, 1.0, 0.0]), "the same fire, asked from elsewhere");
        assert!(merge(&mut out, [10.0, 0.0, 0.0]));
        assert_eq!(out.len(), 2);
        let pts = probe_points([5.0, 5.0, 1.0]);
        assert_eq!(pts.len(), 1 + 8 * FIRE_RINGS.len());
        assert!(pts.iter().all(|p| dist3(*p, [5.0, 5.0, 1.0]) <= FIRE_RADIUS));
    }

    fn fire(id: u16, pos: [f32; 3]) -> Hazard {
        Hazard { id, kind: hazard::FIRE, pos, scale: 1.0, ..Hazard::default() }
    }

    fn ids(g: &[Gone]) -> Vec<u16> {
        g.iter().map(|g| g.id).collect()
    }

    #[test]
    fn a_copy_is_put_out_when_the_host_stops_sending_it() {
        let mut c = FireCopies::default();
        let now = Instant::now();
        assert_eq!(c.hear(&fire(1, [0.0; 3]), now, false), Heard::New);
        assert_eq!(c.hear(&fire(2, [50.0, 0.0, 0.0]), now, false), Heard::New);
        assert_eq!(c.hear(&fire(1, [1.0, 0.0, 0.0]), later(now, 250), false), Heard::Same);
        assert!(c.stale(later(now, 1500), Some(later(now, 1400))).is_empty(), "not yet");
        // Fire 1 keeps coming; fire 2 stops.
        let at = now + COPY_STALE + Duration::from_millis(10);
        assert_eq!(c.hear(&fire(1, [1.0, 0.0, 0.0]), at, false), Heard::Same);
        let gone = c.stale(at, Some(at));
        assert_eq!(gone, vec![Gone { id: 2, pos: [50.0, 0.0, 0.0], scale: 1.0, started: true }]);
        assert_eq!(c.len(), 1);
        // While the host is quiet (a few seconds) nothing goes out.
        let quiet = at + Duration::from_secs(5);
        assert!(c.stale(quiet, Some(at)).is_empty());
        assert_eq!(c.len(), 1);
        // Talking again, without fire 1.
        assert_eq!(ids(&c.stale(quiet, Some(quiet))), vec![1]);
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn copies_go_out_when_the_host_sends_no_rounds_for_long() {
        let mut c = FireCopies::default();
        let now = Instant::now();
        c.hear(&fire(1, [0.0; 3]), now, false);
        c.hear(&fire(2, [40.0, 0.0, 0.0]), now, true);
        assert!(c.stale(now + HOST_GONE, Some(now)).is_empty(), "quiet, not gone yet");
        let gone = c.stale(now + HOST_GONE + Duration::from_millis(1), Some(now));
        assert_eq!(ids(&gone), vec![1, 2]);
        assert_eq!(gone.iter().map(|g| g.started).collect::<Vec<_>>(), vec![true, false], "the echo is not put out");
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn a_number_that_moved_is_copied_again() {
        let mut c = FireCopies::default();
        let now = Instant::now();
        c.hear(&fire(3, [0.0; 3]), now, false);
        assert_eq!(c.hear(&fire(3, [30.0, 0.0, 0.0]), now, false), Heard::Moved { out: Some(([0.0; 3], 1.0)), start: true });
        // Moved onto the guest's own fire: the old copy goes, nothing starts.
        assert_eq!(c.hear(&fire(3, [60.0, 0.0, 0.0]), now, true), Heard::Moved { out: Some(([30.0, 0.0, 0.0], 1.0)), start: false });
        // And off it again: nothing to put out where the echo was.
        assert_eq!(c.hear(&fire(3, [90.0, 0.0, 0.0]), now, false), Heard::Moved { out: None, start: true });
        assert_eq!(c.drain(), vec![Gone { id: 3, pos: [90.0, 0.0, 0.0], scale: 1.0, started: true }]);
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn the_guests_own_fire_come_back_is_not_copied_nor_put_out() {
        let mut c = FireCopies::default();
        let now = Instant::now();
        assert_eq!(c.hear(&fire(7, [0.0; 3]), now, true), Heard::Echo);
        assert_eq!(c.hear(&fire(7, [0.5, 0.0, 0.0]), later(now, 250), false), Heard::Same, "followed");
        assert!(c.near_copy([3.0, 0.0, 0.0], now), "not asked again");
        let out = later(now, 250) + COPY_STALE + Duration::from_millis(10);
        assert_eq!(c.stale(out, Some(out)), vec![Gone { id: 7, pos: [0.0; 3], scale: 1.0, started: false }]);
        assert_eq!(c.drain(), Vec::new());
        // The guest's side of the echo: a place asked about, held.
        let mut asked = BoomBook::default();
        asked.note([10.0, 0.0, 0.0], now, ASK_AGAIN);
        assert!(asked.near([14.0, 0.0, 0.0], ECHO_M, later(now, 500)), "the host's copy of it, a few metres off");
        assert!(!asked.near([30.0, 0.0, 0.0], ECHO_M, later(now, 500)), "another fire of the host's");
    }

    #[test]
    fn the_guests_own_fires_leave_out_the_copies_and_their_embers() {
        let mut c = FireCopies::default();
        let now = Instant::now();
        c.hear(&fire(1, [0.0; 3]), now, false);
        assert!(c.near_copy([5.0, 0.0, 0.0], now), "the copy's spread");
        assert!(!c.near_copy([20.0, 0.0, 0.0], now), "a fire of this player's own");
        let out = now + COPY_STALE + Duration::from_millis(10);
        assert_eq!(c.stale(out, Some(out)).len(), 1);
        assert!(c.near_copy([1.0, 0.0, 0.0], out + Duration::from_secs(2)), "embers");
        assert!(c.near_copy([1.0, 0.0, 0.0], out + Duration::from_secs(15)), "embers burn on a while");
        let cold = out + COPY_EMBERS + Duration::from_millis(10);
        c.stale(cold, Some(cold));
        assert!(!c.near_copy([1.0, 0.0, 0.0], cold), "out long ago: a new fire");
    }

    #[test]
    fn a_big_copy_is_put_out_and_kept_clear_further() {
        assert!((stop_m(1.0) - (STOP_M + STOP_PER_SIZE)).abs() < 1e-4);
        assert!((stop_m(0.0) - (STOP_M + START_SIZE * STOP_PER_SIZE)).abs() < 1e-4, "no size: the start size");
        assert!(stop_m(10.0) > stop_m(1.0));
        assert_eq!(stop_m(FIRE_MAX_SCALE), STOP_MAX_M, "capped");
        assert_eq!(stop_m(1000.0), STOP_MAX_M);
        let mut c = FireCopies::default();
        let now = Instant::now();
        c.hear(&Hazard { scale: FIRE_MAX_SCALE, ..fire(1, [0.0; 3]) }, now, false);
        assert!(c.near_copy([STOP_MAX_M - 0.5, 0.0, 0.0], now), "its spread reaches as far as it is put out");
        let out = now + COPY_STALE + Duration::from_millis(10);
        let gone = c.stale(out, Some(out));
        assert_eq!(gone[0].scale, FIRE_MAX_SCALE);
        assert!(c.near_copy([STOP_MAX_M - 0.5, 0.0, 0.0], out + Duration::from_secs(10)), "a survivor beyond 3 m is not asked back");
    }

    #[test]
    fn asked_fires_are_noted_round_their_size() {
        assert_eq!(asked_fire_reach(1.0), ASKED_FIRE_M);
        assert_eq!(asked_fire_reach(0.0), ASKED_FIRE_M);
        assert!(asked_fire_reach(5.0) > ASKED_FIRE_M);
        assert_eq!(asked_fire_reach(FIRE_MAX_SCALE), ASKED_FIRE_MAX_M);
        assert!(ASKED_FIRE_HOLD > MADE_FOR, "held while the host's fire burns");
    }

    #[test]
    fn the_host_keeps_few_fires_for_the_guest() {
        let mut made = Made::default();
        let now = Instant::now();
        for i in 0..MADE_CAP {
            assert_eq!(made.make_room(), None, "{i}");
            made.push([i as f32 * 10.0, 0.0, 0.0], 2.0, later(now, i as u64));
        }
        assert_eq!(made.make_room(), Some(([0.0; 3], 2.0)), "full: the oldest goes");
        made.push([999.0, 0.0, 0.0], 3.0, later(now, 100));
        assert_eq!(made.list.len(), MADE_CAP);
        assert!(made.due(later(now, 1000)).is_empty());
        let due = made.due(later(now, 1) + MADE_FOR);
        assert_eq!(due, vec![([10.0, 0.0, 0.0], 2.0)], "the one started first after the dropped one");
        assert_eq!(made.drain().len(), MADE_CAP - 1);
        assert!(made.list.is_empty());
    }

    #[test]
    fn the_guest_asks_once_per_place() {
        let mut asked = BoomBook::default();
        let now = Instant::now();
        assert!(!asked.near([0.0; 3], COPY_NEAR_M, now));
        asked.note([0.0; 3], now, ASK_AGAIN);
        assert!(asked.near([4.0, 0.0, 0.0], COPY_NEAR_M, now + Duration::from_secs(20)), "the same fire seen again");
        assert!(!asked.near([4.0, 0.0, 0.0], COPY_NEAR_M, now + ASK_AGAIN + Duration::from_millis(1)));
    }

    #[test]
    fn a_starter_that_never_makes_a_fire_is_switched_off() {
        let mut k = Checks::default();
        let now = Instant::now();
        k.started([0.0; 3], now);
        assert!(k.due(later(now, 500)).is_empty());
        assert_eq!(k.due(now + CHECK_AFTER).len(), 1);
        assert!(k.pending.is_empty());
        for i in 1..NEVER_STARTED {
            assert!(!k.result(false), "{i}");
        }
        assert!(k.result(false));
        let mut ok = Checks::default();
        assert!(!ok.result(true));
        for _ in 0..NEVER_STARTED * 2 {
            assert!(!ok.result(false), "it made one once: kept");
        }
    }

    #[test]
    fn off_by_default() {
        let h = Hazards::default();
        assert!(!h.on && !h.fires() && !h.starter() && !h.projectiles());
        assert!(h.describe().starts_with("fires and projectiles off"));
    }
}
