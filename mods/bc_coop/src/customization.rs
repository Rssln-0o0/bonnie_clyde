//! Only exchange data both runtimes understand. No remote identifiers are
//! interpreted as local game handles. Plate text travels with vehicle state.
use crate::roam::{APPEARANCE, CARS, PLAYER};
use coop_net::{Compatibility, PlayerState};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Channels {
    pub clothes: bool,
    pub parts: bool,
    pub plates: bool,
}

impl Channels {
    pub fn common(local: Compatibility, remote: Option<Compatibility>, channels: u16) -> Self {
        let Some(peer) = remote.filter(|_| channels & PLAYER != 0) else {
            return Self::default();
        };
        let style = channels & APPEARANCE != 0;
        let cars = channels & CARS != 0;
        Self {
            clothes: style && local.outfits && peer.outfits,
            parts: style && cars && local.parts && peer.parts,
            plates: cars && local.plates && peer.plates,
        }
    }
    pub fn filter_vehicle(self, state: &mut PlayerState) {
        if let Some(v) = &mut state.vehicle
            && (!self.plates
                || v.entering
                || v.seat != -1
                || v.plate
                    .as_deref()
                    .is_some_and(|s| !coop_net::valid_plate(s)))
        {
            v.plate = None;
        }
    }
    pub fn snapshots(self) -> bool {
        self.clothes || self.parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coop_net::Vehicle;
    #[test]
    fn all_provider_combinations_are_symmetric_and_independent() {
        let caps = |bits: u8| Compatibility {
            outfits: bits & 1 != 0,
            parts: bits & 2 != 0,
            plates: bits & 4 != 0,
            ..Default::default()
        };
        let all = PLAYER | CARS | APPEARANCE;
        for a in 0..8 {
            for b in 0..8 {
                let common = Channels::common(caps(a), Some(caps(b)), all);
                assert_eq!(common, Channels::common(caps(b), Some(caps(a)), all));
                assert_eq!(common.clothes, a & b & 1 != 0);
                assert_eq!(common.parts, a & b & 2 != 0);
                assert_eq!(common.plates, a & b & 4 != 0);
            }
        }
        assert_eq!(Channels::common(caps(7), None, all), Channels::default());
        assert_eq!(
            Channels::common(caps(7), Some(caps(7)), all & !PLAYER),
            Channels::default()
        );
        assert_eq!(
            Channels::common(caps(7), Some(caps(7)), all & !CARS),
            Channels {
                clothes: true,
                ..Default::default()
            }
        );
    }
    #[test]
    fn only_driver_can_publish_valid_plates() {
        for (seat, entering, plate, allowed, expected) in [
            (-1, false, "TEST", true, true),
            (-1, true, "TEST", true, false),
            (0, false, "TEST", true, false),
            (-1, false, "TEST", false, false),
            (-1, false, "TOO-LONG!!", true, false),
        ] {
            let mut state = PlayerState {
                vehicle: Some(Vehicle {
                    seat,
                    entering,
                    plate: Some(plate.into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            Channels {
                plates: allowed,
                ..Default::default()
            }
            .filter_vehicle(&mut state);
            assert_eq!(state.vehicle.unwrap().plate.is_some(), expected);
        }
    }
}

// A temporary local collection tests actual title support without sending a
// handle across machines. See the WingVIn 0.1.21 Villain Wear collection
// implementation, coll_dress.rs and probe_logic/compose.rs. No equip calls.
use larp_mod_api::{Args, Mod, game, menu::Ui};
const REQUEST: u64 = 0xf3c87e2f9f2ff6b1;
const COPY: u64 = 0xb50c7619ae6b8700;
const RELEASE: u64 = 0x8d7fc24751107432;
const PLATE_TYPE: u64 = 0x326d86ce4371b078;

fn copy_check(mut invoke: impl FnMut(u64, Option<u32>) -> Option<u32>) -> &'static str {
    let Some(id) = invoke(REQUEST, None).filter(|id| id & 0xffff != 0xffff) else {
        return "Request refused";
    };
    let copied = invoke(COPY, Some(id));
    if invoke(RELEASE, Some(id)).is_none() {
        return "Release failed";
    }
    match copied {
        Some(0) => "Copy refused",
        Some(_) => "Copied locally",
        None => "Copy unavailable",
    }
}

#[derive(Default)]
pub(crate) struct Inspection {
    outfit: Option<String>,
    vehicle: Option<String>,
    plate: Option<&'static str>,
    release_failed: bool,
}
impl Inspection {
    pub fn menu(
        &self,
        ui: &mut Ui,
        local: Compatibility,
        peer: Option<Compatibility>,
        channels: u16,
        connected: bool,
    ) -> bool {
        let common = Channels::common(local, peer, channels);
        let mut clicked = false;
        ui.submenu("Customization", |ui| {
            ui.info("Current runtime", crate::runtime::name());
            ui.info("Outfit provider", crate::wardrobe::provider());
            ui.info("Parts provider", crate::car_style::provider(false));
            ui.info("Plate provider", crate::car_style::provider(true));
            for (label, available, agreed) in [
                ("Outfits", local.outfits, common.clothes),
                ("Vehicle parts", local.parts, common.parts),
                ("Plate text", local.plates, common.plates),
            ] {
                ui.info(
                    label,
                    if !available {
                        "No local provider"
                    } else if agreed {
                        "Shared"
                    } else if connected {
                        "Not shared"
                    } else {
                        "Supported"
                    },
                );
            }
            if !connected && !self.release_failed {
                clicked = ui.button("Check local look and car");
                ui.info("Local check", "No equip or save");
            }
            ui.info(
                "Last outfit check",
                self.outfit.as_deref().unwrap_or("No sample"),
            );
            ui.info(
                "Last vehicle check",
                self.vehicle.as_deref().unwrap_or("No sample"),
            );
            ui.info("Last plate check", self.plate.unwrap_or("No sample"));
        });
        clicked
    }
    pub fn sample(&mut self, m: &Mod, caps: Compatibility) -> Result<String, String> {
        use crate::{car_style, world};
        if self.release_failed {
            return Err("Collection release failed. Restart before checking again.".into());
        }
        let me = game::player_ped(m)
            .filter(|p| world::exists(m, *p) && !world::interior_loading(m, *p))
            .ok_or("Wait for free roam")?;
        if world::watching_scene(m)
            || !matches!(world::model_of(m, me), Some(world::JASON | world::LUCIA))
        {
            return Err("Wait for Jason or Lucia in free roam".into());
        }
        let outfit = if caps.outfits {
            crate::wardrobe::inspect(me)
        } else if [REQUEST, COPY, RELEASE]
            .into_iter()
            .all(|id| m.native_exists(id))
        {
            let status = copy_check(|op, id| {
                let args = if op == COPY {
                    Args::new().guid(me)
                } else {
                    Args::new()
                };
                let args = if let Some(id) = id {
                    args.uint(id)
                } else {
                    args
                };
                m.call(op, &args).map(|r| r.int() as u32)
            });
            self.release_failed = status == "Release failed";
            status.to_owned()
        } else {
            "No collection API".into()
        };
        let (car, plate) = match world::vehicle_of(m, me)
            .filter(|v| world::exists(m, *v) && world::ped_in_seat(m, *v, -1) == Some(me))
        {
            None => ("Sit in driver seat".to_owned(), "No vehicle"),
            Some(v) => {
                let parts = if caps.parts {
                    car_style::inspect(v)
                } else {
                    "No parts reader".into()
                };
                let plate = if caps.plates && car_style::plate(v).is_some() {
                    "Text readable"
                } else if m.native_exists(PLATE_TYPE)
                    && m.call(PLATE_TYPE, &Args::new().guid(v)).is_some()
                {
                    "Type query only"
                } else {
                    "Unavailable"
                };
                (parts, plate)
            }
        };
        self.outfit = Some(outfit);
        self.vehicle = Some(car);
        self.plate = Some(plate);
        if self.release_failed {
            return Err("Collection release failed. Restart before checking again.".into());
        }
        Ok("Local customization check finished".into())
    }
}
#[test]
fn temporary_collection_cleanup_on_all_outcomes() {
    for result in [Some(0), Some(1), None] {
        let mut calls = vec![];
        let status = copy_check(|op, id| {
            calls.push((op, id));
            if op == COPY { result } else { Some(42) }
        });
        assert_eq!(
            calls,
            [(REQUEST, None), (COPY, Some(42)), (RELEASE, Some(42))]
        );
        assert_eq!(status == "Copied locally", result == Some(1));
    }
    assert_eq!(
        copy_check(|op, _| {
            assert_eq!(op, REQUEST);
            Some(0xffff)
        }),
        "Request refused"
    );
    assert_eq!(
        copy_check(|op, _| (op != RELEASE).then_some(1)),
        "Release failed"
    );
}
