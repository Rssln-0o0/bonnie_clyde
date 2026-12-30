//! Pings on the map ("look here", from where this player aims or looks) and
//! quick lines ("Wait for me", ...) to the partner.
//!
//! A ping is a blip on the map with a label, and while it lasts a marker
//! over the spot on screen (ViceHook only, as the name over the partner's
//! head). Each side keeps one ping of its own and one of the partner's; a
//! new one replaces the old.

use std::time::{Duration, Instant};

use coop_net::{Event, LINES, Signal};
use larp_mod_api::menu::Ui;
use larp_mod_api::{Guid, Mod, Vector3};

use crate::debug::dlog;
use crate::feature::{Feature, Frame};
use crate::hud::distance_text;
use crate::{vicehook, world};

/// How long a ping stays on the map and the screen.
const PING_LASTS: Duration = Duration::from_secs(20);
/// At most one ping sent this often.
const PING_EVERY: Duration = Duration::from_secs(1);
/// How far ahead the spot is taken when not aiming (m).
const LOOK_REACH: f32 = 30.0;
/// How long a quick line from the partner stays in the corner panel.
const LINE_LASTS: Duration = Duration::from_secs(6);
/// The marker over a ping: the partner's in their blue, this player's in white.
const THEIR_COLOUR: u32 = 0x7EC8_FFFF;
const MY_COLOUR: u32 = 0xF0F0_F0FF;

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

/// One ping on the map.
struct Ping {
    pos: [f32; 3],
    blip: Option<i32>,
    /// Who it is from, as shown over the spot.
    who: String,
    until: Instant,
}

#[derive(Default)]
pub struct Signals {
    /// Queued from the menu or a command, sent in the next `step`.
    ping_asked: bool,
    line_asked: Option<usize>,
    last_ping: Option<Instant>,
    mine: Option<Ping>,
    theirs: Option<Ping>,
    /// The partner's latest quick line, while it shows.
    heard: Option<(String, Instant)>,
    /// The quick line picked in the menu.
    menu_line: usize,
    pings_sent: u32,
    pings_heard: u32,
    lines_sent: u32,
    lines_heard: u32,
}

/// The quick line `words` names: its number (1 up) or the start of its text,
/// case and punctuation aside. An exact match wins over a start.
pub fn find_line(words: &str) -> Option<usize> {
    let words = words.trim();
    if words.is_empty() {
        return None;
    }
    if let Ok(n) = words.parse::<usize>() {
        return (1..=LINES.len()).contains(&n).then(|| n - 1);
    }
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric() || *c == ' ').collect::<String>().to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let want = plain(words);
    if want.is_empty() {
        return None;
    }
    LINES.iter().position(|l| plain(l) == want).or_else(|| LINES.iter().position(|l| plain(l).starts_with(&want)))
}

/// The spot `reach` metres from `from` toward `toward`, or `None` when the
/// two are the same point.
pub fn toward(from: [f32; 3], toward: [f32; 3], reach: f32) -> Option<[f32; 3]> {
    let d = [toward[0] - from[0], toward[1] - from[1], toward[2] - from[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    (len > 0.01 && len.is_finite()).then(|| [from[0] + d[0] / len * reach, from[1] + d[1] / len * reach, from[2] + d[2] / len * reach])
}

/// Straight-line metres between two points.
fn gap(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

impl Signals {
    /// The point this player aims at, or looks at along the camera, or else
    /// ahead of where they face.
    fn spot(m: &Mod, f: &Frame) -> Option<[f32; 3]> {
        let me = f.me_state?;
        let aim = world::aim_point(m).map(|a| [a.x, a.y, a.z]);
        if world::free_aiming(m)
            && let Some(a) = aim
        {
            return Some(a);
        }
        if let Some(p) = aim.and_then(|a| toward(me.pos, a, LOOK_REACH)) {
            return Some(p);
        }
        let (fx, fy) = world::forward(me.heading);
        Some([me.pos[0] + fx * LOOK_REACH, me.pos[1] + fy * LOOK_REACH, me.pos[2]])
    }

    /// Puts a ping on the map, replacing `slot`'s old one.
    fn place(m: &Mod, slot: &mut Option<Ping>, pos: [f32; 3], who: &str, blip_text: &str) {
        Self::drop(m, slot);
        let blip = world::add_blip(m, v3(pos), who != "you");
        match blip {
            Some(b) => {
                world::label_blip(m, b, blip_text);
                dlog!(Info, "signals", "ping blip {b} at {:.0}, {:.0}, {:.0} ({blip_text})", pos[0], pos[1], pos[2]);
            }
            None => dlog!(Debug, "signals", "the game gave no blip for the ping"),
        }
        *slot = Some(Ping { pos, blip, who: who.to_owned(), until: Instant::now() + PING_LASTS });
    }

    fn drop(m: &Mod, slot: &mut Option<Ping>) {
        if let Some(b) = slot.take().and_then(|p| p.blip) {
            world::remove_blip(m, b);
        }
    }

    /// Ends pings that are over and draws the marker over the rest.
    fn draw(m: &Mod, slot: &mut Option<Ping>, me: Option<[f32; 3]>, colour: u32) {
        if slot.as_ref().is_some_and(|p| Instant::now() >= p.until) {
            Self::drop(m, slot);
            return;
        }
        let Some(p) = slot.as_ref() else { return };
        if !crate::runtime::custom_hud() {
            return;
        }
        let at = Vector3::new(p.pos[0], p.pos[1], p.pos[2] + 1.0);
        let Some((x, y)) = world::screen_point(m, at) else { return };
        let text = match me {
            Some(me) => format!("v {}  {}", p.who, distance_text(gap(me, p.pos))),
            None => format!("v {}", p.who),
        };
        vicehook::label(&text, x, y, 1.0, colour);
    }

    fn send_ping(&mut self, m: &Mod, f: &Frame) {
        if self.last_ping.is_some_and(|t| t.elapsed() < PING_EVERY) {
            return;
        }
        let Some(pos) = Self::spot(m, f) else {
            dlog!(Debug, "signals", "no spot to ping (not in the world yet)");
            return;
        };
        self.last_ping = Some(Instant::now());
        let sent = f.session.send_signal(Signal::Spot { pos });
        dlog!(Info, "signals", "pinged {:.0}, {:.0}, {:.0}{}", pos[0], pos[1], pos[2], if sent { "" } else { " (not sent)" });
        if sent {
            self.pings_sent += 1;
        }
        Self::place(m, &mut self.mine, pos, "you", "You: look here");
        m.notify(&format!("co-op: pinged a spot for {}", f.partner.name), 2500);
    }

    fn send_line(&mut self, m: &Mod, f: &Frame, line: usize) {
        let Some(text) = LINES.get(line) else { return };
        let Ok(index) = u8::try_from(line) else { return };
        if f.session.send_signal(Signal::Line { line: index }) {
            self.lines_sent += 1;
            dlog!(Info, "signals", "said \"{text}\"");
            m.notify(&format!("co-op: you said \"{text}\""), 2500);
        } else {
            dlog!(Info, "signals", "could not send \"{text}\"");
        }
    }
}

impl Feature for Signals {
    fn name(&self) -> &'static str {
        "signals"
    }

    fn step(&mut self, m: &Mod, f: &Frame) -> Option<(String, bool)> {
        if !f.input_owned && m.key_pressed(f.settings.ping_key) {
            self.ping_asked = true;
        }
        if std::mem::take(&mut self.ping_asked) {
            self.send_ping(m, f);
        }
        if let Some(line) = self.line_asked.take() {
            self.send_line(m, f, line);
        }
        let me = f.me_state.map(|s| s.pos);
        Self::draw(m, &mut self.theirs, me, THEIR_COLOUR);
        Self::draw(m, &mut self.mine, me, MY_COLOUR);
        match &self.heard {
            Some((text, until)) if Instant::now() < *until => Some((text.clone(), false)),
            Some(_) => {
                self.heard = None;
                None
            }
            None => None,
        }
    }

    fn on_event(&mut self, m: &Mod, f: &Frame, e: &Event) {
        let Event::Signal(signal) = e else { return };
        let name = &f.partner.name;
        match signal {
            Signal::Spot { pos } => {
                self.pings_heard += 1;
                let away = f.me_state.map(|s| format!(" {} away", distance_text(gap(s.pos, *pos)))).unwrap_or_default();
                dlog!(Info, "signals", "{name} pinged {:.0}, {:.0}, {:.0}{away}", pos[0], pos[1], pos[2]);
                Self::place(m, &mut self.theirs, *pos, name, &format!("{name}: look here"));
                m.notify(&format!("co-op: {name} pinged a spot{away}"), 4000);
            }
            Signal::Line { line } => {
                let Some(text) = LINES.get(usize::from(*line)) else { return };
                self.lines_heard += 1;
                dlog!(Info, "signals", "{name} said \"{text}\"");
                let said = format!("{name}: {text}");
                m.notify(&format!("co-op: {said}"), 4000);
                self.heard = Some((said, Instant::now() + LINE_LASTS));
            }
        }
    }

    fn menu(&mut self, ui: &mut Ui, connected: bool) {
        if !connected {
            return;
        }
        let mut asked = None;
        let mut ping = false;
        ui.submenu("Signals", |ui| {
            if ui.button("Ping where I look") {
                ping = true;
            }
            ui.choice("Quick line", &mut self.menu_line, LINES);
            if ui.button("Say it") {
                asked = Some(self.menu_line);
            }
        });
        self.ping_asked |= ping;
        if asked.is_some() {
            self.line_asked = asked;
        }
    }

    fn command(&mut self, words: &[&str]) -> Option<Result<String, String>> {
        match words {
            [w, rest @ ..] if w.eq_ignore_ascii_case("say") => Some(match find_line(&rest.join(" ")) {
                Some(i) => {
                    self.line_asked = Some(i);
                    Ok(format!("saying \"{}\"", LINES[i]))
                }
                None => {
                    let list: Vec<String> = LINES.iter().enumerate().map(|(i, l)| format!("{} {l}", i + 1)).collect();
                    Err(format!("say <number or start of a line>: {}", list.join(", ")))
                }
            }),
            [w] if w.eq_ignore_ascii_case("ping") => {
                self.ping_asked = true;
                Some(Ok("pinging where you look".into()))
            }
            _ => None,
        }
    }

    fn idle(&mut self, m: &Mod, me: Option<Guid>) {
        self.reset(m, me);
    }

    fn reset(&mut self, m: &Mod, _me: Option<Guid>) {
        Self::drop(m, &mut self.mine);
        Self::drop(m, &mut self.theirs);
        self.heard = None;
        self.ping_asked = false;
        self.line_asked = None;
    }

    fn describe(&self) -> String {
        format!("pings sent {} heard {}, lines sent {} heard {}", self.pings_sent, self.pings_heard, self.lines_sent, self.lines_heard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_by_number_and_text() {
        assert_eq!(find_line("1"), Some(0));
        assert_eq!(find_line(&LINES.len().to_string()), Some(LINES.len() - 1));
        assert_eq!(find_line("0"), None);
        assert_eq!(find_line("99"), None);
        assert_eq!(find_line("wait"), Some(0));
        assert_eq!(find_line("NEED help"), Some(2));
        assert_eq!(find_line("need help!"), Some(2));
        // "Go, go, go" comes before "Got it", and an exact match wins.
        assert_eq!(find_line("go"), Some(3));
        assert_eq!(find_line("got"), Some(5));
        assert_eq!(find_line("go go go"), Some(3));
        assert_eq!(find_line("dance"), None);
        assert_eq!(find_line("  "), None);
        assert_eq!(find_line("!!"), None);
    }

    #[test]
    fn spot_along_a_direction() {
        let p = toward([0.0, 0.0, 0.0], [0.0, 60.0, 0.0], 30.0).unwrap();
        assert!((p[1] - 30.0).abs() < 1e-4 && p[0].abs() < 1e-4);
        let p = toward([1.0, 1.0, 1.0], [4.0, 5.0, 1.0], 10.0).unwrap();
        assert!((p[0] - 7.0).abs() < 1e-4 && (p[1] - 9.0).abs() < 1e-4);
        assert_eq!(toward([1.0, 2.0, 3.0], [1.0, 2.0, 3.0], 30.0), None);
    }
}
