use super::registry::{self, Failure, Native, REQUIRED};
use super::{api, lock};
use crate::world;
use larp_mod_api::{Args, Mod, game, menu::Ui, natives as n};
use std::sync::{
    Mutex,
    atomic::{AtomicU16, Ordering},
};
// The offer is read on every shared tick. Only rescan on load and preflight.
static DISABLED: AtomicU16 = AtomicU16::new(0);
pub(crate) fn supported(mask: u16) -> u16 {
    mask & !DISABLED.load(Ordering::Relaxed)
}
#[derive(Default)]
struct Status {
    scanned: bool,
    missing: Vec<(Native, Failure)>,
    commands: bool,
    ready: bool,
}
static STATUS: std::sync::LazyLock<Mutex<Status>> = std::sync::LazyLock::new(Default::default);
pub fn command_support(on: bool) {
    lock(&STATUS).commands = on;
}
pub fn reset_ready() {
    lock(&STATUS).ready = false;
}
pub fn clear() {
    DISABLED.store(0, Ordering::Relaxed);
    *lock(&STATUS) = Status::default();
}
pub fn scan(m: &Mod) {
    let disabled = registry::optional_gaps(
        api::resolve,
        |id| m.native_exists(id),
        |v, failure| {
            m.log(&format!(
                "WingVIn optional {}: {failure:?} (expected {:#018x})",
                v.key, v.hash
            ));
        },
    );

    m.log(&format!(
        "WingVIn optional channels blocked by native checks: {disabled:#06x}"
    ));
    let mut missing = Vec::new();
    for &native in REQUIRED {
        if let Err(reason) = registry::check(native, api::resolve, |id| m.native_exists(id)) {
            let actual = match reason {
                Failure::WrongId(id) => format!(", got {id:#018x}"),
                _ => String::new(),
            };
            m.log(&format!(
                "WingVIn {}: {} ({}, expected {:#018x}{actual})",
                reason.label(),
                native.name,
                native.key,
                native.hash
            ));
            missing.push((native, reason));
        }
    }
    m.log(&format!(
        "WingVIn required natives verified: {}/{}",
        REQUIRED.len() - missing.len(),
        REQUIRED.len()
    ));
    // An aborted attempt must not rewrite an existing session's capabilities.
    if missing.is_empty() {
        DISABLED.store(disabled, Ordering::Relaxed);
    }
    let mut s = lock(&STATUS);
    s.scanned = true;
    s.missing = missing;
}
pub fn preflight(m: &Mod) -> Result<(), String> {
    reset_ready();
    scan(m);
    if let Some(&(native, reason)) = lock(&STATUS).missing.first() {
        return Err(format!(
            "WingVIn cannot start co-op. {}: {}",
            reason.label(),
            native.name
        ));
    }
    check_world(m)?;
    lock(&STATUS).ready = true;
    Ok(())
}
pub(super) fn check_world(m: &Mod) -> Result<(), String> {
    let wait = "Wait for a live player in a fully loaded free-roam world";
    let ped = game::player_ped(m).ok_or(wait)?;
    if !world::exists(m, ped)
        || larp_mod_api::script::entity::is_entity_a_ped(m, ped) != Some(true)
        || world::coords(m, ped).is_none()
        || world::watching_scene(m)
        || world::interior_loading(m, ped)
        || larp_mod_api::script::entity::is_entity_dead(m, ped) != Some(false)
    {
        return Err(wait.into());
    }
    let model = world::model_of(m, ped).filter(|&h| h != 0).ok_or(wait)?;
    if world::model_valid(m, model) != Some(true)
        || !m
            .call(n::HAS_MODEL_LOADED, &Args::new().u64(model))
            .is_some_and(|r| r.bool())
    {
        return Err("Player model is not ready".into());
    }
    if game::in_any_vehicle(m, ped).ok_or(wait)? {
        let car = world::vehicle_of(m, ped)
            .filter(|&v| {
                world::exists(m, v)
                    && larp_mod_api::script::entity::is_entity_a_vehicle(m, v) == Some(true)
            })
            .ok_or(wait)?;
        world::seat_of(m, ped, car).ok_or("Wait until your vehicle seat is confirmed")?;
    }
    Ok(())
}
// Verify the model immediately before the asynchronous CREATE call. The
// caller still resolves the new entity against the pre-spawn candidate set.
pub(crate) fn can_spawn(m: &Mod, model: u64) -> bool {
    model != 0
        && world::model_valid(m, model) == Some(true)
        && m.call(n::HAS_MODEL_LOADED, &Args::new().u64(model))
            .is_some_and(|r| r.bool())
}
pub(crate) fn seat_free(m: &Mod, vehicle: larp_mod_api::Guid, seat: i32) -> bool {
    if seat < -1
        || !world::exists(m, vehicle)
        || larp_mod_api::script::entity::is_entity_a_vehicle(m, vehicle) != Some(true)
    {
        return false;
    }
    let Some(count) = m
        .call(
            n::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS,
            &Args::new().guid(vehicle),
        )
        .map(|r| r.int())
        .filter(|count| (0..=15).contains(count))
    else {
        return false;
    };
    seat < count
        && m.call(
            n::GET_PED_IN_VEHICLE_SEAT,
            &Args::new().guid(vehicle).int(seat),
        )
        .is_some_and(|r| !r.guid().is_some())
}
pub(crate) fn can_delete(m: &Mod, entity: larp_mod_api::Guid, vehicle: bool) -> bool {
    use larp_mod_api::script::entity as kind;
    if !game::player_ped(m).is_some_and(|me| me != entity) || !world::exists(m, entity) {
        return false;
    }
    if vehicle {
        kind::is_entity_a_vehicle(m, entity) == Some(true) && world::vacant_except(m, entity, None)
    } else {
        kind::is_entity_a_ped(m, entity) == Some(true)
    }
}
pub fn diagnostics(ui: &mut Ui) {
    ui.submenu("WingVIn runtime", |ui| {
        let s = lock(&STATUS);
        ui.info("Native loader", "WingVIn ABI 1");
        ui.info(
            "Required natives",
            if !s.scanned {
                "Pending"
            } else if s.missing.is_empty() {
                "Resolved"
            } else {
                "Unavailable"
            },
        );
        for &(native, reason) in &s.missing {
            ui.info(reason.label(), native.name);
        }
        ui.info(
            "Last session check",
            if s.ready {
                "Passed"
            } else {
                "Pending / blocked"
            },
        );
        ui.info(
            "Console commands",
            if s.commands {
                "Queued on tick"
            } else {
                "Unavailable"
            },
        );
        for &(name, bit) in crate::roam::OPTIONS {
            if supported(bit) == 0 {
                ui.info(name, "Native unavailable");
            }
        }
        ui.info("Outfits / vehicle parts", "Unavailable");
        ui.info("Custom plates", "Unavailable");
        ui.info("Save transfer", "Unavailable");
        ui.info("Story guard", "Pause on detection");
        ui.info("Spawn / deletion", "Needs live validation");
    });
}
