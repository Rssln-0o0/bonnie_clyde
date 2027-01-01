//! Map and waypoint tracking, a projected ViceHook teammate tag, and a
//! panel fallback on runners without screen-space drawing.

use std::time::{Duration, Instant};

use coop_net::{PlayerState, flags};
use larp_mod_api::panel::{Panel, Surface};
use larp_mod_api::{Guid, Mod, Tone, Vector3};

use crate::debug::dlog;
use crate::{vicehook, world};

/// How often the blips move and the panel is redrawn.
const BLIP_EVERY: Duration = Duration::from_millis(100);
const PANEL_EVERY: Duration = Duration::from_millis(250);
/// The name over their head shows up to this far away (m).
const NAME_UP_TO_M: f32 = 120.0;
/// A waypoint moved further than this is a new waypoint (m).
const WAYPOINT_MOVED_M: f32 = 2.0;

#[derive(Clone)]
pub(crate) struct Hint {
    pub text: String,
    pub scale: f32,
    pub width: f32,
    pub bg: u32,
    pub accent: u32,
}

impl Hint {
    fn new(text: &str, prefs: crate::settings::Interface) -> Self {
        let scale = prefs.menu_percent.clamp(75, 125) as f32 / 100.;
        let (bg, accent) = match (prefs.basic_overlay, prefs.theme) {
            (true, _) => (0x000000ff, 0xffffffff),
            (_, 1) => (0x082433fa, 0x73efdfff),
            (_, 2) => (0x000000ff, 0xffe353ff),
            _ => (0x161321f5, 0xffa190ff),
        };
        let width = (text.chars().count() as f32 * 0.007 + 0.035).clamp(0.16, 0.48) * scale;
        Self { text: text.into(), scale, width, bg, accent }
    }
}

#[test]
fn ride_hint_respects_display_preferences() {
    let mut p = crate::settings::Interface::DEFAULT;
    let text = "[F8] Ride as passenger";
    let first = Hint::new(text, p);
    p.menu_percent = 160;
    p.theme = 1;
    let second = Hint::new(text, p);
    assert_eq!(second.scale, 1.25);
    assert_eq!(second.text, text);
    assert!(second.width > first.width);
    assert_ne!(first.accent, second.accent);
    p.basic_overlay = true;
    assert_eq!(Hint::new(text, p).accent, 0xffffffff);
}

/// What the HUD shows this frame.
pub struct Info<'a> {
    pub ping_ms: Option<f32>,
    pub loot: Option<String>,
    pub fresh: bool,
    pub name: &'a str,
    pub them: Option<&'a PlayerState>,
    pub me: Option<&'a PlayerState>,
    /// Their stand-in, where it is (it is where they appear on screen).
    pub stand_in: Option<Guid>,
    /// A line from the team rules (what to press, the bleed-out time), and
    /// whether it is urgent.
    pub ride_style: Option<crate::settings::Interface>,
    pub prompt: Option<(String, bool)>,
}

#[derive(Default)]
pub struct Hud {
    blip: Option<i32>,
    blip_named: bool,
    waypoint: Option<(i32, [f32; 3])>,
    last_blip: Option<Instant>,
    last_panel: Option<Instant>,
    panel_shown: bool,
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

/// The compass point from `from` toward `to`: N, NE, E and so on.
pub fn compass(from: [f32; 3], to: [f32; 3]) -> &'static str {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let bearing = dx.atan2(dy).to_degrees().rem_euclid(360.0);
    const POINTS: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    POINTS[((bearing + 22.5) / 45.0) as usize % 8]
}

/// Health as a share of the most there can be (0 to 1).
pub fn health_share(s: &PlayerState) -> Option<f32> {
    (s.max_health > 0).then(|| (s.health as f32 / s.max_health as f32).clamp(0.0, 1.0))
}

/// Metres, or kilometres past one.
pub fn distance_text(m: f32) -> String {
    if m < 1000.0 { format!("{m:.0} m") } else { format!("{:.1} km", m / 1000.0) }
}

fn ping_text(ms: Option<f32>) -> String {
    match ms.filter(|v| v.is_finite() && *v >= 0.0) {
        Some(v) if v > 999.0 => "999+ ms".into(),
        Some(v) => format!("{v:.0} ms"),
        None => "-- ms".into(),
    }
}

fn tag_scale(gap: f32) -> Option<f32> {
    (0.0..=NAME_UP_TO_M).contains(&gap).then(|| 1.0 - 0.25 * (gap / NAME_UP_TO_M))
}

impl Hud {
    /// One frame. `on` false (or no partner) clears everything.
    pub fn step(&mut self, m: &Mod, on: bool, info: Option<Info>) {
        let Some(info) = info.filter(|_| on) else {
            self.clear(m);
            return;
        };
        let Some(them) = info.them else {
            self.clear(m);
            return;
        };
        let where_they_are = info.stand_in.and_then(|g| world::coords(m, g)).unwrap_or_else(|| v3(them.vehicle.as_ref().map_or(them.pos, |v| v.pos)));
        if self.last_blip.is_none_or(|t| t.elapsed() >= BLIP_EVERY) {
            self.last_blip = Some(Instant::now());
            self.blips(m, info.name, them, where_they_are);
        }
        if crate::runtime::custom_hud() {
            self.name_tag(m, &info, them, where_they_are);
            if info.me.is_some_and(|p| !p.scene) {
                if let Some((text, urgent)) = &info.prompt {
                    if let Some(style) = info.ride_style {
                        vicehook::ride_hint(Hint::new(text, style));
                    } else {
                        vicehook::label(text, 0.5, 0.82, 0.96, if *urgent { 0xFF83_80FF } else { 0xFFFF_FFFF });
                    }
                }
                let mut line = info.loot.clone().unwrap_or_default();
                if info.fresh && them.wanted > 0 {
                    if !line.is_empty() { line.push_str("   /   "); }
                    line.push_str(&format!("{}  {}", info.name, "*".repeat(usize::from(them.wanted))));
                }
                if !line.is_empty() { vicehook::label(&line, 0.5, 0.865, 0.85, 0xFFE7_A5FF); }
            }
            return;
        }
        if self.last_panel.is_none_or(|t| t.elapsed() >= PANEL_EVERY) {
            self.last_panel = Some(Instant::now());
            self.panel(m, &info, them, where_they_are);
        }
    }

    /// Removes the blips and the panel.
    pub fn clear(&mut self, m: &Mod) {
        if let Some(b) = self.blip.take() {
            world::remove_blip(m, b);
            dlog!(Debug, "hud", "partner blip removed");
        }
        if let Some((b, _)) = self.waypoint.take() {
            world::remove_blip(m, b);
        }
        self.blip_named = false;
        if self.panel_shown {
            self.panel_shown = false;
            m.hide_panel(Surface::Hud);
        }
    }

    fn blips(&mut self, m: &Mod, name: &str, them: &PlayerState, at: Vector3) {
        if let Some(b) = self.blip
            && !world::blip_exists(m, b)
        {
            dlog!(Debug, "hud", "the game removed the partner blip: adding it again");
            self.blip = None;
            self.blip_named = false;
        }
        match self.blip {
            Some(b) => world::move_blip(m, b, at),
            None => {
                self.blip = world::add_blip(m, at, true);
                match self.blip {
                    Some(b) => dlog!(Info, "hud", "partner blip {b} added"),
                    None => dlog!(Debug, "hud", "the game gave no blip for the partner"),
                }
            }
        }
        if let Some(b) = self.blip.filter(|_| !self.blip_named) {
            world::label_blip(m, b, name);
            self.blip_named = true;
        }
        // Their waypoint, as a blip of its own.
        match (them.waypoint, self.waypoint) {
            (Some(w), Some((b, was))) if world::flat_distance(v3(w), v3(was)) <= WAYPOINT_MOVED_M && world::blip_exists(m, b) => {}
            (Some(w), old) => {
                if let Some((b, _)) = old {
                    world::remove_blip(m, b);
                }
                self.waypoint = world::add_blip(m, v3(w), false).map(|b| {
                    world::label_blip(m, b, &format!("{name}'s waypoint"));
                    (b, w)
                });
                dlog!(Info, "hud", "{name} set a waypoint at {:.0}, {:.0}{}", w[0], w[1], if self.waypoint.is_some() { "" } else { " (no blip from the game)" });
                m.notify(&format!("co-op: {name} set a waypoint (on your map)"), 4000);
            }
            (None, Some((b, _))) => {
                world::remove_blip(m, b);
                self.waypoint = None;
                dlog!(Info, "hud", "{name} cleared their waypoint");
            }
            (None, None) => {}
        }
    }

    fn name_tag(&self, m: &Mod, info: &Info, them: &PlayerState, at: Vector3) {
        let (Some(me), Some(ped)) = (info.me, info.stand_in) else { return };
        if !info.fresh || me.scene || them.scene || them.has(flags::SPECTATING) { return; }
        let gap = v3(me.pos).distance(at);
        let Some(scale) = tag_scale(gap) else { return };
        if !world::in_sight(m, ped) { return; }
        let head = Vector3::new(at.x, at.y, at.z + 1.15);
        let Some((x, y)) = world::screen_point(m, head) else { return };
        if !(0.10..=0.90).contains(&x) || !(0.07..=0.98).contains(&y) { return; }
        let status = if them.dead { " OUT" } else if them.has(flags::DOWNED) { " DOWN" } else { "" };
        let text = if status.is_empty() { info.name.to_owned() } else { format!("{} · {}", status.trim(), info.name) };
        let metrics = format!("{} / {}", distance_text(gap), ping_text(info.ping_ms));
        let hp = if status.is_empty() { health_share(them) } else { Some(0.0) };
        vicehook::partner_tag(&text, &metrics, [x, y], scale, hp, !status.is_empty());
    }

    fn panel(&mut self, m: &Mod, info: &Info, them: &PlayerState, at: Vector3) {
        let mut p = Panel::new(30);
        let place = match info.me {
            Some(me) => format!("{} {}", distance_text(world::flat_distance(v3(me.pos), at)), compass(me.pos, [at.x, at.y, at.z])),
            None => "?".into(),
        };
        p.pair(info.name, place, Tone::Value);
        p.pair("Ping", ping_text(info.ping_ms), Tone::Dim);
        if let Some(line) = &info.loot {
            p.pair("Loot", line.clone(), Tone::Good);
        }
        if them.dead {
            p.text(" wasted", Tone::RED);
        } else if them.has(flags::DOWNED) {
            p.text(" DOWN: needs reviving", Tone::RED);
        } else if let Some(share) = health_share(them) {
            let colour = if share > 0.6 { (110, 200, 120) } else if share > 0.3 { (230, 180, 70) } else { (236, 96, 96) };
            p.meter("Health", share, colour);
        }
        if them.wanted > 0 {
            p.pair("Wanted", "*".repeat(usize::from(them.wanted)), Tone::Warn);
        }
        if let Some(v) = &them.vehicle {
            p.text(if v.entering { " boarding" } else if v.seat == -1 { " driving" } else { " riding" }, Tone::Dim);
        }
        if let Some((text, urgent)) = &info.prompt {
            p.rule();
            p.text(format!(" {text}"), if *urgent { Tone::RED } else { Tone::Good });
        }
        self.panel_shown = m.show_panel(Surface::Hud, &p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_invalid_latency_never_looks_like_zero() {
        for ms in [None, Some(-1.0), Some(f32::NAN), Some(f32::INFINITY)] {
            assert_eq!(ping_text(ms), "-- ms");
        }
        assert_eq!(ping_text(Some(41.9)), "42 ms");
        assert_eq!(ping_text(Some(1002.0)), "999+ ms");
    }

    #[test]
    fn tag_only_within_visible_range() {
        assert_eq!(tag_scale(0.0), Some(1.0));
        assert_eq!(tag_scale(120.0), Some(0.75));
        assert_eq!(tag_scale(121.0), None);
        assert_eq!(tag_scale(f32::NAN), None);
    }

    #[test]
    fn compass_points() {
        let o = [0.0, 0.0, 0.0];
        assert_eq!(compass(o, [0.0, 10.0, 0.0]), "N");
        assert_eq!(compass(o, [10.0, 0.0, 0.0]), "E");
        assert_eq!(compass(o, [0.0, -10.0, 0.0]), "S");
        assert_eq!(compass(o, [-10.0, 0.0, 0.0]), "W");
        assert_eq!(compass(o, [10.0, 10.0, 0.0]), "NE");
        assert_eq!(compass(o, [-10.0, 9.0, 0.0]), "NW");
    }

    #[test]
    fn health_and_distance_read_well() {
        let s = PlayerState { health: 150, max_health: 200, ..Default::default() };
        assert_eq!(health_share(&s), Some(0.75));
        assert_eq!(health_share(&PlayerState::default()), None);
        assert_eq!(distance_text(12.4), "12 m");
        assert_eq!(distance_text(2500.0), "2.5 km");
    }
}
