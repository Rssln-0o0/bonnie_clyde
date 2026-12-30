//! Protocol 11. A combat report describes an observed game event, never a request
//! to fire an additional bullet. Target references use the receiver's sequence.
use crate::{Boom, Event, MAX_HIT, ent};
use serde::{Deserialize, Serialize};
pub type Point = [f32; 3];
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "attack", rename_all = "snake_case")]
pub enum Trace {
    Ray {
        origin: Point,
        aim: Point,
        quiet: bool,
    },
    Swing {
        origin: Point,
        heading: f32,
    },
    // Vehicle contact, unknown weapon, missing camera or an unsupported native.
    Native,
}
impl Trace {
    pub fn valid(self) -> bool {
        let point = |p: Point| p.iter().all(|v| v.is_finite() && v.abs() <= 100_000.);
        match self {
            Self::Ray { origin, aim, .. } => {
                point(origin) && point(aim) && (0..3).any(|i| (origin[i] - aim[i]).abs() > 0.001)
            }
            Self::Swing { origin, heading } => {
                point(origin) && heading.is_finite() && heading.abs() <= 360.
            }
            Self::Native => true,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Contact {
    Player {
        amount: i32,
        weapon: u32,
        trace: Trace,
    },
    Entity {
        ent: u16,
        model: u64,
        amount: i32,
        weapon: u32,
        trace: Trace,
    },
    Npc {
        attacker: u16,
        amount: i32,
    },
    Blast {
        boom: Boom,
        request: bool,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Combat {
    pub snapshot: u32,
    pub wall: u64,
    pub contact: Contact,
}
impl Combat {
    pub fn valid_from(&self, host: bool) -> bool {
        let damage = |n: i32| (1..=MAX_HIT).contains(&n);
        let id = |n: u16| (1..=ent::MAX_ID).contains(&n);
        self.wall != 0
            && match &self.contact {
                Contact::Player { amount, trace, .. } => damage(*amount) && trace.valid(),
                Contact::Entity {
                    ent,
                    model,
                    amount,
                    trace,
                    ..
                } => !host && id(*ent) && *model != 0 && damage(*amount) && trace.valid(),
                Contact::Npc { attacker, amount } => host && id(*attacker) && damage(*amount),
                Contact::Blast { boom, request } => {
                    *request != host && boom.is_sane() && boom.scale <= 1.
                }
            }
    }
    pub fn event(self) -> Event {
        match self.contact {
            Contact::Player { amount, weapon, .. } => Event::Hit { amount, weapon },
            Contact::Entity {
                ent,
                amount,
                weapon,
                ..
            } => Event::Impact {
                ent,
                amount,
                weapon,
            },
            Contact::Npc { attacker, amount } => Event::NpcHit {
                attacker,
                amount,
                snapshot: self.snapshot,
            },
            Contact::Blast {
                boom,
                request: true,
            } => Event::BoomAsked(boom),
            Contact::Blast {
                boom,
                request: false,
            } => Event::Boom(boom),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packet_and_authority() {
        let mut c = Combat {
            snapshot: u32::MAX,
            wall: u64::MAX,
            contact: Contact::Entity {
                ent: 1,
                model: u64::MAX,
                amount: 100,
                weapon: u32::MAX,
                trace: Trace::Ray {
                    origin: [-2.5; 3],
                    aim: [100.; 3],
                    quiet: true,
                },
            },
        };
        assert!(c.valid_from(false) && !c.valid_from(true));
        let msg = crate::Msg::Combat {
            id: u32::MAX,
            session: u64::MAX,
            data: c.clone(),
        };
        let bytes = crate::encode(&msg);
        assert!(bytes.len() <= crate::MAX_PACKET);
        assert_eq!(crate::decode(&bytes), Some(msg));
        c.contact = Contact::Npc {
            attacker: 1,
            amount: 2,
        };
        assert!(!c.valid_from(false) && c.valid_from(true));
        c.contact = Contact::Blast {
            boom: Boom {
                pos: [0.; 3],
                scale: 1.,
                kind: 0,
            },
            request: true,
        };
        assert!(!c.valid_from(true) && c.valid_from(false));
        assert!(
            !Trace::Swing {
                origin: [f32::NAN; 3],
                heading: 0.
            }
            .valid()
        );
        assert!(
            !Trace::Ray {
                origin: [0.; 3],
                aim: [0.; 3],
                quiet: false
            }
            .valid()
        );
    }
}
