//! What the bot, as the guest, hears of the host's world: how much there was
//! at most, and whether it moved. Logged every [`SAY_EVERY`], and judged at
//! the end of an unattended run ([`Heard::report`]; `tools/test.ps1` prints
//! the `HEARD` lines).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

use coop_net::{Door, Ent, Hazard, Prop, door, ent};

pub const SAY_EVERY: Duration = Duration::from_secs(20);
/// A street entity this far (m) from where it was first heard has moved.
const MOVED_M: f32 = 2.0;

/// Rounds of a street: milliseconds from the first, and the entities.
pub type Rounds = VecDeque<(u64, Vec<Ent>)>;
/// The recording, in the log folder: one round a line, as JSON.
const STREET_FILE: &str = "street.jsonl";
/// The last this much of the street is kept.
const KEEP: Duration = Duration::from_secs(60);

/// The street [`Heard::save`] kept in `dir`, from its first round.
pub fn load(dir: &Path) -> Option<Rounds> {
    let text = std::fs::read_to_string(dir.join(STREET_FILE)).ok()?;
    let rounds: Rounds = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    (!rounds.is_empty()).then_some(rounds)
}

#[derive(Default)]
pub struct Heard {
    /// Rounds heard of each kind.
    rounds: [u64; 4],
    /// The most of each at once.
    peds: usize,
    cars: usize,
    props: usize,
    fires: usize,
    /// Packets of one round add up: the round being heard.
    round: u32,
    /// The last [`KEEP`] of whole rounds, and when each came.
    street: VecDeque<(Instant, Vec<Ent>)>,
    now: HashMap<u16, u8>,
    first: HashMap<u16, [f32; 3]>,
    moved: HashSet<u16>,
    /// Each door once, as first heard: model, place in decimetres, state, ratio.
    doors: HashMap<(u64, [i32; 3]), Door>,
    pub rain: Option<f32>,
    pub wind: Option<f32>,
}

impl Heard {
    pub fn ents(&mut self, rounds: Vec<(u32, Vec<Ent>)>, at: Instant) {
        for (round, ents) in rounds {
            if round != self.round {
                self.round = round;
                self.rounds[0] += 1;
                self.now.clear();
                self.street.push_back((at, Vec::new()));
                while self.street.front().is_some_and(|(t, _)| at.duration_since(*t) > KEEP) {
                    self.street.pop_front();
                }
            }
            if let Some((_, all)) = self.street.back_mut() {
                all.extend(ents.iter().cloned());
            }
            for e in ents {
                self.now.insert(e.id, e.kind);
                let from = *self.first.entry(e.id).or_insert(e.pos);
                if from.iter().zip(e.pos).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt() > MOVED_M {
                    self.moved.insert(e.id);
                }
            }
            let cars = self.now.values().filter(|k| **k == ent::VEHICLE).count();
            self.cars = self.cars.max(cars);
            self.peds = self.peds.max(self.now.len() - cars);
        }
    }

    /// Keeps the street heard for [`load`]; how many rounds. An empty one
    /// does not replace what is there.
    pub fn save(&self, dir: &Path) -> std::io::Result<usize> {
        let Some((first, _)) = self.street.front() else { return Ok(0) };
        let mut text = String::new();
        for (at, ents) in &self.street {
            text += &serde_json::to_string(&(at.duration_since(*first).as_millis() as u64, ents))?;
            text.push('\n');
        }
        std::fs::write(dir.join(STREET_FILE), text)?;
        Ok(self.street.len())
    }

    pub fn props(&mut self, rounds: Vec<(u32, Vec<Prop>)>) {
        for (_, p) in rounds {
            self.rounds[1] += 1;
            self.props = self.props.max(p.len());
        }
    }

    pub fn hazards(&mut self, rounds: Vec<(u32, Vec<Hazard>)>) {
        for (_, h) in rounds {
            self.rounds[2] += 1;
            self.fires = self.fires.max(h.len());
        }
    }

    /// The doors not heard before, as log lines.
    pub fn doors(&mut self, rounds: Vec<(u32, Vec<Door>)>) -> Vec<String> {
        let mut new = Vec::new();
        for (_, doors) in rounds {
            self.rounds[3] += 1;
            for d in doors {
                let key = (d.model, d.pos.map(|c| (c * 10.0).round() as i32));
                if self.doors.contains_key(&key) {
                    continue;
                }
                new.push(format!(
                    "a door: model {:016x} at ({:.2}, {:.2}, {:.2}), {}, open {:.2}",
                    d.model,
                    d.pos[0],
                    d.pos[1],
                    d.pos[2],
                    if d.state & door::LOCKED != 0 { "locked" } else { "unlocked" },
                    d.open
                ));
                self.doors.insert(key, d);
            }
        }
        new
    }

    pub fn line(&self) -> String {
        format!(
            "at most {} people, {} cars ({} of {} moved), {} objects, {} fires; {} doors in all; rounds {:?}; rain {:?}, wind {:?}",
            self.peds,
            self.cars,
            self.moved.len(),
            self.first.len(),
            self.props,
            self.fires,
            self.doors.len(),
            self.rounds,
            self.rain,
            self.wind
        )
    }

    /// `(PASS, WARN or FAIL, what)` for each part of the host's world. The
    /// tour asks for a fire, so one has to be heard; doors depend on where
    /// the player stands.
    pub fn report(&self) -> Vec<(&'static str, String)> {
        let street = if self.peds + self.cars == 0 {
            "FAIL"
        } else if self.moved.is_empty() {
            "WARN"
        } else {
            "PASS"
        };
        let some = |n: usize, none: &'static str| if n > 0 { "PASS" } else { none };
        vec![
            (street, format!("host's street: at most {} people and {} cars at once, {} of {} moved", self.peds, self.cars, self.moved.len(), self.first.len())),
            (some(self.props, "WARN"), format!("host's objects: at most {} at once", self.props)),
            (some(self.fires, "FAIL"), format!("host's fires: at most {} at once", self.fires)),
            (some(self.doors.len(), "WARN"), format!("host's doors: {} locked or open near the players", self.doors.len())),
            (if self.rain.is_some() && self.wind.is_some() { "PASS" } else { "FAIL" }, format!("host's rain and wind: {:?} and {:?}", self.rain, self.wind)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(id: u16, kind: u8, x: f32) -> Ent {
        Ent { id, kind, model: 1, pos: [x, 0.0, 0.0], ..Ent::default() }
    }

    #[test]
    fn a_rounds_packets_add_up_and_movement_is_seen() {
        let mut h = Heard::default();
        let t0 = Instant::now();
        h.ents(vec![(1, vec![e(1, ent::PED, 0.0)]), (1, vec![e(2, ent::VEHICLE, 5.0)])], t0);
        assert_eq!((h.peds, h.cars, h.moved.len()), (1, 1, 0));
        assert_eq!(h.report()[0].0, "WARN", "there, but frozen");
        h.ents(vec![(2, vec![e(1, ent::PED, 3.0)])], t0 + Duration::from_millis(100));
        assert_eq!((h.peds, h.cars, h.moved.len()), (1, 1, 1));
        assert_eq!(h.report()[0].0, "PASS");
    }

    #[test]
    fn a_street_is_kept_and_read_back_whole() {
        let dir = std::env::temp_dir().join(format!("bc_coop_bot-street-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(load(&dir), None);
        let mut h = Heard::default();
        assert_eq!(h.save(&dir).unwrap(), 0);
        let t0 = Instant::now();
        h.ents(vec![(1, vec![e(9, ent::PED, 9.0)])], t0);
        // Older than [`KEEP`] by the next: dropped.
        let t1 = t0 + KEEP + Duration::from_secs(1);
        h.ents(vec![(2, vec![e(1, ent::PED, 0.0)]), (2, vec![e(2, ent::VEHICLE, 5.0)])], t1);
        h.ents(vec![(3, vec![e(1, ent::PED, 1.0)])], t1 + Duration::from_millis(100));
        assert_eq!(h.save(&dir).unwrap(), 2);
        let back = load(&dir).unwrap();
        assert_eq!(back, [(0, vec![e(1, ent::PED, 0.0), e(2, ent::VEHICLE, 5.0)]), (100, vec![e(1, ent::PED, 1.0)])]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_heard_fails() {
        let r = Heard::default().report();
        assert_eq!(r.iter().map(|(v, _)| *v).collect::<Vec<_>>(), ["FAIL", "WARN", "FAIL", "WARN", "FAIL"]);
    }

    #[test]
    fn a_door_is_told_once() {
        let mut h = Heard::default();
        let d = Door { model: 7, pos: [1.0, 2.0, 3.0], state: door::LOCKED, open: 0.0 };
        assert_eq!(h.doors(vec![(1, vec![d.clone()]), (2, vec![d])]).len(), 1);
    }
}
