//! While this player is down or dead and the partner is up: a camera that
//! follows the partner, until revived, respawned, or the session ends.
//!
//! The camera is a script camera behind and above the partner's stand-in,
//! looking at it. It is attached to the stand-in when the game takes that;
//! otherwise (or with no stand-in, only the partner's reported place) it is
//! moved there every frame.
//!
//! None of the camera natives are in `TESTED.md` yet, so every step logs
//! what it got, and any sign of trouble turns spectating off for the rest
//! of the game: a script camera left rendering would lock the player's view.

use std::time::{Duration, Instant};

use coop_net::{PlayerState, flags};
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Result4, Vector3};

use crate::debug::dlog;
use crate::feature::{Feature, Frame};
use crate::world;

/// How long after going down before the camera switches over, so the player
/// sees what happened.
const DELAY: Duration = Duration::from_millis(1500);
/// Where the camera sits from the partner (m): behind, and up.
const BACK: f32 = 4.0;
const UP: f32 = 2.0;
/// The point looked at, above the partner's feet (m).
const LOOK_UP: f32 = 0.6;
const FOV: f32 = 50.0;
/// How long after attaching the camera's place is checked.
const ATTACH_CHECK: Duration = Duration::from_millis(500);
/// An attached camera further than this from the partner did not take (m).
const ATTACH_SLACK: f32 = 12.0;
/// How far a moved camera goes toward its spot each frame (0 to 1).
const FOLLOW: f32 = 0.25;
/// The game's scripted camera, by name hash.
const CAMERA_NAME: &str = "DEFAULT_SCRIPTED_CAMERA";

/// Natives the camera cannot work without.
const NEEDED: &[(&str, u64)] = &[
    ("CREATE_CAMERA", n::CREATE_CAMERA),
    ("SET_CAM_ACTIVE", n::SET_CAM_ACTIVE),
    ("RENDER_SCRIPT_CAMS", n::RENDER_SCRIPT_CAMS),
    ("DESTROY_CAM", n::DESTROY_CAM),
    ("SET_CAM_COORD", n::SET_CAM_COORD),
    ("POINT_CAM_AT_COORD", n::POINT_CAM_AT_COORD),
];

/// Every native this module calls.
const NATIVES: &[(&str, u64)] = &[
    ("ATTACH_CAM_TO_ENTITY", n::ATTACH_CAM_TO_ENTITY),
    ("CREATE_CAMERA", n::CREATE_CAMERA),
    ("CREATE_CAMERA_WITH_PARAMS", n::CREATE_CAMERA_WITH_PARAMS),
    ("DESTROY_CAM", n::DESTROY_CAM),
    ("DETACH_CAM", n::DETACH_CAM),
    ("DOES_CAM_EXIST", n::DOES_CAM_EXIST),
    ("GET_CAM_COORD", n::GET_CAM_COORD),
    ("IS_CAM_RENDERING", n::IS_CAM_RENDERING),
    ("POINT_CAM_AT_COORD", n::POINT_CAM_AT_COORD),
    ("POINT_CAM_AT_ENTITY", n::POINT_CAM_AT_ENTITY),
    ("RENDER_SCRIPT_CAMS", n::RENDER_SCRIPT_CAMS),
    ("SET_CAM_ACTIVE", n::SET_CAM_ACTIVE),
    ("SET_CAM_COORD", n::SET_CAM_COORD),
    ("SET_CAM_FOV", n::SET_CAM_FOV),
];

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

/// What the "should the camera be on now" decision looks at.
#[derive(Clone, Copy, Debug, Default)]
pub struct Wants {
    /// The saved setting.
    pub setting: bool,
    /// `spectate on|off` this game, over the setting.
    pub chosen: Option<bool>,
    /// Turned off after a failure.
    pub broken: bool,
    /// This player is down or dead.
    pub me_out: bool,
    /// How long this player has been down or dead.
    pub out_for: Duration,
    /// The partner is heard from, alive and not down.
    pub partner_up: bool,
}

/// Whether the camera should follow the partner now.
pub fn should_spectate(w: &Wants) -> bool {
    w.chosen.unwrap_or(w.setting) && !w.broken && w.me_out && w.out_for >= DELAY && w.partner_up
}

/// The partner is alive and not down, by their latest state.
pub fn partner_up(them: Option<&PlayerState>) -> bool {
    them.is_some_and(|s| !s.dead && s.flags & flags::DOWNED == 0)
}

/// The spot `back` metres behind and `up` above `pos`, for a heading in
/// degrees (0 north, counter-clockwise: forward is (-sin, cos)).
pub fn behind(pos: [f32; 3], heading_degrees: f32, back: f32, up: f32) -> [f32; 3] {
    let h = heading_degrees.to_radians();
    let (fx, fy) = (-h.sin(), h.cos());
    [pos[0] - fx * back, pos[1] - fy * back, pos[2] + up]
}

/// `from` moved part of the way to `to`.
fn toward(from: [f32; 3], to: [f32; 3], t: f32) -> [f32; 3] {
    [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t, from[2] + (to[2] - from[2]) * t]
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

fn arr(v: Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// The script camera while it shows.
struct Cam {
    handle: i32,
    since: Instant,
    /// The stand-in it is attached to, while attached.
    attached: Option<Guid>,
    /// When the attachment is to be checked.
    check_at: Option<Instant>,
    /// Attaching did not take: always move it.
    manual: bool,
    /// The stand-in it is pointed at (in the moved mode).
    pointed: Option<Guid>,
    /// Where it was put last (moved mode).
    at: Option<[f32; 3]>,
    rendering_checked: bool,
}

#[derive(Default)]
pub struct Spectate {
    cam: Option<Cam>,
    /// `spectate on|off`, for this game only.
    chosen: Option<bool>,
    /// Why spectating is off for the rest of the game, after a failure.
    broken: Option<String>,
    /// Since when this player has been down or dead.
    out_since: Option<Instant>,
    /// Natives checked against the game.
    checked: bool,
    /// A per-frame call failed once already (logged once).
    follow_failed: bool,
    started: u32,
    total: Duration,
    failures: u32,
}

impl Spectate {
    /// The spectator camera is on now.
    pub fn watching(&self) -> bool {
        self.cam.is_some()
    }

    /// Turns spectating off for the rest of the game, and the camera with it.
    fn fail(&mut self, m: &Mod, why: String) {
        dlog!(Warn, "spectate", "spectating is off for this game: {why}");
        self.failures += 1;
        self.broken = Some(why);
        self.stop(m, "failed");
    }

    /// Checks once that the camera natives are in this game.
    fn check(&mut self, m: &Mod) {
        if self.checked {
            return;
        }
        self.checked = true;
        let missing: Vec<&str> = NEEDED.iter().filter(|(_, h)| !m.native_exists(*h)).map(|(name, _)| *name).collect();
        if !missing.is_empty() {
            let why = format!("natives missing in this game build: {}", missing.join(", "));
            dlog!(Warn, "spectate", "spectating is off for this game: {why}");
            self.broken = Some(why);
        }
    }

    /// Makes the camera and switches the view to it.
    fn start(&mut self, m: &Mod, f: &Frame) {
        let target = self.target(m, f);
        let Some((pos, heading)) = target else {
            dlog!(Debug, "spectate", "no place for the partner yet: not starting");
            return;
        };
        let spot = behind(pos, heading, BACK, UP);
        let name = larp_mod_api::decor::name_hash(CAMERA_NAME);
        let made = nat!(m, CREATE_CAMERA, &Args::new().hash(name).bool(false)).map(|r| r.int());
        dlog!(Info, "spectate", "CREATE_CAMERA({CAMERA_NAME} {name:#x}, false) gave {made:?}");
        let made = match made {
            Some(h) if h > 0 => Some(h),
            _ if m.native_exists(n::CREATE_CAMERA_WITH_PARAMS) => {
                let args = Args::new().hash(name).vector(v3(spot)).vector(Vector3::new(0.0, 0.0, 0.0)).float(FOV).int(0).int(2);
                let h = nat!(m, CREATE_CAMERA_WITH_PARAMS, &args).map(|r| r.int());
                dlog!(Info, "spectate", "CREATE_CAMERA_WITH_PARAMS gave {h:?}");
                h.filter(|h| *h > 0)
            }
            _ => None,
        };
        let Some(handle) = made else {
            self.fail(m, "the game made no camera".into());
            return;
        };
        if m.native_exists(n::DOES_CAM_EXIST) {
            let exists = nat!(m, DOES_CAM_EXIST, &Args::new().int(handle)).map(|r| r.bool());
            dlog!(Info, "spectate", "DOES_CAM_EXIST({handle}) gave {exists:?}");
            if exists == Some(false) {
                self.cam = Some(Cam::new(handle));
                self.fail(m, format!("camera {handle} does not exist after making it"));
                return;
            }
        }
        let mut cam = Cam::new(handle);
        if m.native_exists(n::SET_CAM_FOV) {
            nat!(m, SET_CAM_FOV, &Args::new().int(handle).float(FOV));
        }
        nat!(m, SET_CAM_COORD, &Args::new().int(handle).vector(v3(spot)).bool(false));
        cam.at = Some(spot);
        if let Some(ped) = f.stand_in {
            cam.attach(m, ped);
        }
        self.cam = Some(cam);
        if !self.follow(m, f) {
            return;
        }
        let active = nat!(m, SET_CAM_ACTIVE, &Args::new().int(handle).bool(true));
        let render = nat!(m, RENDER_SCRIPT_CAMS, &Args::new().bool(true).bool(false).int(0).bool(true).bool(false).int(0));
        dlog!(Info, "spectate", "camera {handle} on: SET_CAM_ACTIVE {}, RENDER_SCRIPT_CAMS {}", active.is_some(), render.is_some());
        if active.is_none() || render.is_none() {
            self.fail(m, "the game did not take the camera".into());
            return;
        }
        self.started += 1;
        dlog!(Info, "spectate", "watching {} ({})", f.partner.name, if f.stand_in.is_some() { "their stand-in" } else { "where they last were" });
    }

    /// The partner's place and heading (degrees): their stand-in's, or their
    /// latest state's.
    fn target(&self, m: &Mod, f: &Frame) -> Option<([f32; 3], f32)> {
        if let Some(ped) = f.stand_in
            && let Some(at) = world::coords(m, ped)
        {
            let heading = world::heading(m, ped).or_else(|| f.them.map(|s| s.heading)).unwrap_or(0.0);
            return Some((arr(at), heading));
        }
        f.them.map(|s| (s.pos, s.heading))
    }

    /// Keeps the camera on the partner. False when it failed (and is gone).
    fn follow(&mut self, m: &Mod, f: &Frame) -> bool {
        let target = self.target(m, f);
        let Some(cam) = self.cam.as_mut() else {
            return false;
        };
        // The stand-in came, went or changed: attach to the new one.
        if !cam.manual && cam.attached != f.stand_in {
            if cam.attached.is_some() {
                nat!(m, DETACH_CAM, &Args::new().int(cam.handle));
                cam.attached = None;
            }
            if let Some(ped) = f.stand_in {
                cam.attach(m, ped);
            }
        }
        // Did the attachment take?
        if let (Some(at), Some(ped)) = (cam.check_at, cam.attached)
            && Instant::now() >= at
        {
            cam.check_at = None;
            let got = nat!(m, GET_CAM_COORD, &Args::new().int(cam.handle)).map(|r| r.vector());
            let partner = world::coords(m, ped);
            let off = got.zip(partner).map(|(a, b)| a.distance(b));
            dlog!(Info, "spectate", "attached camera at {got:?}, partner at {partner:?}: {off:?} m apart");
            if off.is_none_or(|d| !d.is_finite() || d > ATTACH_SLACK) {
                dlog!(Info, "spectate", "attaching did not take: moving the camera each frame instead");
                nat!(m, DETACH_CAM, &Args::new().int(cam.handle));
                cam.attached = None;
                cam.manual = true;
            }
        }
        if !cam.rendering_checked && cam.since.elapsed() >= Duration::from_secs(1) {
            cam.rendering_checked = true;
            let rendering = nat!(m, IS_CAM_RENDERING, &Args::new().int(cam.handle)).map(|r| r.bool());
            dlog!(Info, "spectate", "IS_CAM_RENDERING({}) after 1 s: {rendering:?}", cam.handle);
        }
        if cam.attached.is_some() {
            return true;
        }
        // Moved by hand: behind the partner, looking at them.
        let Some((pos, heading)) = target else {
            return true;
        };
        let want = behind(pos, heading, BACK, UP);
        let spot = cam.at.map_or(want, |at| toward(at, want, FOLLOW));
        cam.at = Some(spot);
        let placed = nat!(m, SET_CAM_COORD, &Args::new().int(cam.handle).vector(v3(spot)).bool(false));
        let pointed = match f.stand_in {
            Some(ped) if cam.pointed == Some(ped) => Some(Result4::default()),
            Some(ped) if m.native_exists(n::POINT_CAM_AT_ENTITY) => {
                let r = nat!(m, POINT_CAM_AT_ENTITY, &Args::new().int(cam.handle).guid(ped).vector(Vector3::new(0.0, 0.0, LOOK_UP)).bool(true));
                if r.is_some() {
                    cam.pointed = Some(ped);
                }
                r
            }
            _ => {
                cam.pointed = None;
                nat!(m, POINT_CAM_AT_COORD, &Args::new().int(cam.handle).vector(v3([pos[0], pos[1], pos[2] + LOOK_UP])))
            }
        };
        if placed.is_none() || pointed.is_none() {
            if !self.follow_failed {
                self.follow_failed = true;
                dlog!(Warn, "spectate", "moving the camera failed (SET_CAM_COORD {}, pointing {})", placed.is_some(), pointed.is_some());
            }
            self.fail(m, "the camera could not be moved".into());
            return false;
        }
        true
    }

    /// Switches the view back and destroys the camera, if there is one.
    fn stop(&mut self, m: &Mod, why: &str) {
        let Some(cam) = self.cam.take() else {
            return;
        };
        let shown = cam.since.elapsed();
        self.total += shown;
        let render = nat!(m, RENDER_SCRIPT_CAMS, &Args::new().bool(false).bool(false).int(0).bool(true).bool(false).int(0));
        let active = nat!(m, SET_CAM_ACTIVE, &Args::new().int(cam.handle).bool(false));
        if cam.attached.is_some() {
            nat!(m, DETACH_CAM, &Args::new().int(cam.handle));
        }
        let destroyed = nat!(m, DESTROY_CAM, &Args::new().int(cam.handle).bool(false));
        dlog!(
            Info,
            "spectate",
            "camera {} off ({why}) after {:.1} s: RENDER_SCRIPT_CAMS {}, SET_CAM_ACTIVE {}, DESTROY_CAM {}",
            cam.handle,
            shown.as_secs_f32(),
            render.is_some(),
            active.is_some(),
            destroyed.is_some()
        );
        if render.is_none() {
            dlog!(Error, "spectate", "RENDER_SCRIPT_CAMS(false) failed: the view may still be on the script camera");
            self.failures += 1;
            self.broken.get_or_insert_with(|| "switching the view back failed".into());
        }
    }
}

impl Cam {
    fn new(handle: i32) -> Self {
        Cam { handle, since: Instant::now(), attached: None, check_at: None, manual: false, pointed: None, at: None, rendering_checked: false }
    }

    /// Attaches the camera behind and above `ped`, looking at it; falls back
    /// to moving it each frame when the game refuses.
    fn attach(&mut self, m: &Mod, ped: Guid) {
        if !m.native_exists(n::ATTACH_CAM_TO_ENTITY) || !m.native_exists(n::POINT_CAM_AT_ENTITY) {
            self.manual = true;
            return;
        }
        let attached =
            nat!(m, ATTACH_CAM_TO_ENTITY, &Args::new().int(self.handle).guid(ped).vector(Vector3::new(0.0, -BACK, UP)).bool(true)).is_some();
        let pointed =
            nat!(m, POINT_CAM_AT_ENTITY, &Args::new().int(self.handle).guid(ped).vector(Vector3::new(0.0, 0.0, LOOK_UP)).bool(true)).is_some();
        dlog!(Info, "spectate", "ATTACH_CAM_TO_ENTITY {attached}, POINT_CAM_AT_ENTITY {pointed}");
        if attached && pointed {
            self.attached = Some(ped);
            self.pointed = Some(ped);
            self.check_at = Some(Instant::now() + ATTACH_CHECK);
        } else {
            if attached {
                nat!(m, DETACH_CAM, &Args::new().int(self.handle));
            }
            self.manual = true;
        }
    }
}

impl Feature for Spectate {
    fn name(&self) -> &'static str {
        "spectate"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        self.check(m);
        let me_out = f.downed || f.me.is_some_and(|p| world::is_dead(m, p));
        if me_out {
            self.out_since.get_or_insert_with(Instant::now);
        } else {
            self.out_since = None;
        }
        let wants = Wants {
            setting: f.settings.spectate,
            chosen: self.chosen,
            broken: self.broken.is_some(),
            me_out: me_out && f.me.is_some(),
            out_for: self.out_since.map_or(Duration::ZERO, |t| t.elapsed()),
            partner_up: partner_up(f.them),
        };
        if !should_spectate(&wants) {
            if self.cam.is_some() {
                let why = if !me_out {
                    "up again"
                } else if !wants.partner_up {
                    "partner down or gone"
                } else {
                    "turned off"
                };
                self.stop(m, why);
            }
            return None;
        }
        if self.cam.is_none() {
            self.start(m, f);
        } else {
            self.follow(m, f);
        }
        self.cam.as_ref().map(|_| (format!("Watching {}", f.partner.name), false))
    }

    fn idle(&mut self, m: &Mod, _me: Option<Guid>) {
        self.out_since = None;
        self.stop(m, "not connected");
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        match words {
            [w, rest @ ..] if w.eq_ignore_ascii_case("spectate") => Some(match rest {
                [on] if on.eq_ignore_ascii_case("on") => {
                    self.chosen = Some(true);
                    Ok(match &self.broken {
                        Some(why) => format!("spectating on for this game, but it is out of order: {why}"),
                        None => "spectating on for this game".into(),
                    })
                }
                [off] if off.eq_ignore_ascii_case("off") => {
                    self.chosen = Some(false);
                    Ok("spectating off for this game".into())
                }
                [] => Ok(self.describe()),
                _ => Err("spectate on|off".into()),
            }),
            _ => None,
        }
    }

    fn reset(&mut self, m: &Mod, _me: Option<Guid>) {
        self.out_since = None;
        self.stop(m, "session reset");
    }

    fn natives(&self) -> &'static [(&'static str, u64)] {
        NATIVES
    }

    fn describe(&self) -> String {
        let mode = match self.chosen {
            Some(true) => "on (chosen this game)",
            Some(false) => "off (chosen this game)",
            None => "as the setting",
        };
        let mut out = format!(
            "{mode}; started {} times, {:.0} s watched, {} failures{}",
            self.started,
            (self.total + self.cam.as_ref().map_or(Duration::ZERO, |c| c.since.elapsed())).as_secs_f32(),
            self.failures,
            if self.cam.is_some() { ", watching now" } else { "" }
        );
        if let Some(why) = &self.broken {
            out.push_str(&format!("; out of order: {why}"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wants() -> Wants {
        Wants { setting: true, chosen: None, broken: false, me_out: true, out_for: DELAY, partner_up: true }
    }

    #[test]
    fn spectates_when_down_long_enough_and_partner_up() {
        assert!(should_spectate(&wants()));
    }

    #[test]
    fn waits_for_the_delay() {
        assert!(!should_spectate(&Wants { out_for: DELAY - Duration::from_millis(1), ..wants() }));
    }

    #[test]
    fn not_while_up_or_partner_out() {
        assert!(!should_spectate(&Wants { me_out: false, ..wants() }));
        assert!(!should_spectate(&Wants { partner_up: false, ..wants() }));
    }

    #[test]
    fn setting_choice_and_failure() {
        assert!(!should_spectate(&Wants { setting: false, ..wants() }));
        assert!(should_spectate(&Wants { setting: false, chosen: Some(true), ..wants() }));
        assert!(!should_spectate(&Wants { chosen: Some(false), ..wants() }));
        assert!(!should_spectate(&Wants { broken: true, chosen: Some(true), ..wants() }));
    }

    #[test]
    fn partner_up_reads_dead_and_downed() {
        let up = PlayerState::default();
        assert!(partner_up(Some(&up)));
        assert!(!partner_up(None));
        assert!(!partner_up(Some(&PlayerState { dead: true, ..PlayerState::default() })));
        assert!(!partner_up(Some(&PlayerState { flags: flags::DOWNED, ..PlayerState::default() })));
    }

    #[test]
    fn behind_is_opposite_the_heading() {
        // Facing north (+y): behind is south.
        let b = behind([0.0, 0.0, 0.0], 0.0, 4.0, 2.0);
        assert!((b[0]).abs() < 1e-4 && (b[1] + 4.0).abs() < 1e-4 && (b[2] - 2.0).abs() < 1e-4);
        // Facing west (90, counter-clockwise: -x): behind is east.
        let b = behind([10.0, 0.0, 5.0], 90.0, 4.0, 2.0);
        assert!((b[0] - 14.0).abs() < 1e-4 && b[1].abs() < 1e-4 && (b[2] - 7.0).abs() < 1e-4);
    }

    #[test]
    fn toward_moves_part_way() {
        assert_eq!(toward([0.0, 0.0, 0.0], [4.0, 8.0, -4.0], 0.25), [1.0, 2.0, -1.0]);
    }
}
