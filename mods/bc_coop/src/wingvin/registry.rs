//! WingVIn 0.1.21 (602a0a24) native_catalog.rs names, keyed by shared IDs.
//! Only a subset of natives also have short names in script_hook.rs.
use larp_mod_api::natives as n;

#[derive(Clone, Copy, Debug)]
pub(super) struct Native {
    pub name: &'static str,
    pub key: &'static str,
    pub hash: u64,
}
macro_rules! required {
    ($($name:ident => $key:literal),+ $(,)?) => {
        &[$(Native { name: stringify!($name), key: $key, hash: n::$name }),+]
    };
}
pub(super) const REQUIRED: &[Native] = required!(
    PLAYER_PED_ID => "PLAYER::PLAYER_PED_ID",
    DOES_ENTITY_EXIST => "ENTITY::DOES_ENTITY_EXIST",
    IS_ENTITY_A_PED => "ENTITY::IS_ENTITY_A_PED",
    IS_ENTITY_A_VEHICLE => "ENTITY::IS_ENTITY_A_VEHICLE",
    GET_ENTITY_COORDS => "ENTITY::GET_ENTITY_COORDS",
    GET_ENTITY_MODEL => "ENTITY::GET_ENTITY_MODEL",
    GET_ENTITY_HEADING => "ENTITY::GET_ENTITY_HEADING",
    GET_ENTITY_VELOCITY => "ENTITY::GET_ENTITY_VELOCITY",
    GET_ENTITY_HEALTH => "ENTITY::GET_ENTITY_HEALTH",
    IS_ENTITY_DEAD => "ENTITY::IS_ENTITY_DEAD",
    IS_PED_DEAD_OR_DYING => "PED::IS_PED_DEAD_OR_DYING",
    IS_GAMEPLAY_CAM_RENDERING => "CAMERA::IS_GAMEPLAY_CAM_RENDERING",
    IS_CINEMATIC_CAM_RENDERING => "CAMERA::IS_CINEMATIC_CAM_RENDERING",
    IS_SCREEN_FADED_IN => "CAMERA::IS_SCREEN_FADED_IN",
    IS_MODEL_VALID => "STREAMING::IS_MODEL_VALID",
    REQUEST_MODEL => "STREAMING::REQUEST_MODEL",
    HAS_MODEL_LOADED => "STREAMING::HAS_MODEL_LOADED",
    CREATE_PED => "PED::_CREATE_PED_OUTFIT_VARIANT",
    CREATE_VEHICLE => "VEHICLE::_CREATE_VEHICLE_FROM_SETUP_ASYNC",
    DELETE_PED => "PED::DELETE_PED",
    DELETE_VEHICLE => "VEHICLE::DELETE_VEHICLE",
    CREATE_ITEMSET => "ITEMSETS::CREATE_ITEMSET",
    DESTROY_ITEMSET => "ITEMSETS::DESTROY_ITEMSET",
    GET_ITEMSET_SIZE => "ITEMSETS::GET_ITEMSET_SIZE",
    GET_INDEXED_ITEM_IN_ITEMSET => "ITEMSETS::GET_INDEXED_ITEM_IN_ITEMSET",
    _GET_ENTITIES_NEAR_POINT => "ENTITY::_GET_ENTITIES_NEAR_POINT",
    _GET_PED_FROM_INDEXED_ITEM => "MISC::_GET_PED_FROM_INDEXED_ITEM",
    _GET_VEHICLE_FROM_INDEXED_ITEM => "MISC::_GET_VEHICLE_FROM_INDEXED_ITEM",
    IS_PED_IN_ANY_VEHICLE => "PED::IS_PED_IN_ANY_VEHICLE",
    GET_VEHICLE_PED_IS_USING => "PED::GET_VEHICLE_PED_IS_USING",
    GET_PED_IN_VEHICLE_SEAT => "VEHICLE::GET_PED_IN_VEHICLE_SEAT",
    GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS => "VEHICLE::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS",
    SET_PED_INTO_VEHICLE => "PED::SET_PED_INTO_VEHICLE",
    TASK_ENTER_VEHICLE => "TASK::TASK_ENTER_VEHICLE",
    TASK_LEAVE_VEHICLE => "TASK::TASK_LEAVE_VEHICLE",
    SET_ENTITY_COORDS_NO_OFFSET => "ENTITY::SET_ENTITY_COORDS_NO_OFFSET",
    SET_ENTITY_VELOCITY => "ENTITY::SET_ENTITY_VELOCITY",
);

// Optional channels have independent prerequisites. Never disable a session
// because e.g. a door query is absent. Roam::offer closes dependent channels.
use crate::roam::{DOORS, POLICE, PROPS, STREET, WEAPONS};
pub(super) const OPTIONAL: &[(u16, &[Native])] = &[
    (
        STREET,
        required!(
            GET_PED_NEARBY_PEDS => "PED::GET_PED_NEARBY_PEDS",
            GET_PED_NEARBY_VEHICLES => "PED::GET_PED_NEARBY_VEHICLES",
        ),
    ),
    (
        WEAPONS,
        required!(
            IS_PED_SHOOTING => "PED::IS_PED_SHOOTING",
            SET_CURRENT_PED_WEAPON => "WEAPON::SET_CURRENT_PED_WEAPON",
        ),
    ),
    (
        POLICE,
        required!(
            GET_PLAYER_WANTED_LEVEL => "PLAYER::GET_PLAYER_WANTED_LEVEL",
            CLEAR_PLAYER_WANTED_LEVEL => "PLAYER::CLEAR_PLAYER_WANTED_LEVEL",
        ),
    ),
    (
        POLICE,
        &[Native {
            name: "SET_PLAYER_WANTED_LEVEL",
            key: "PLAYER::SET_PLAYER_WANTED_LEVEL",
            hash: crate::world::SET_PLAYER_WANTED_LEVEL,
        }],
    ),
    (
        PROPS | DOORS,
        required!(
            _GET_OBJECT_FROM_INDEXED_ITEM => "MISC::_GET_OBJECT_FROM_INDEXED_ITEM",
            IS_ENTITY_AN_OBJECT => "ENTITY::IS_ENTITY_AN_OBJECT",
        ),
    ),
    (
        PROPS,
        required!(
            DOES_PICKUP_OBJECT_EXIST => "OBJECT::DOES_PICKUP_OBJECT_EXIST",
            HAS_OBJECT_BEEN_BROKEN => "OBJECT::HAS_OBJECT_BEEN_BROKEN",
            BLOCK_PICKUP_FROM_PLAYER_COLLECTION => "OBJECT::BLOCK_PICKUP_FROM_PLAYER_COLLECTION",
        ),
    ),
    (
        DOORS,
        required!(IS_DOOR_CLOSED => "OBJECT::IS_DOOR_CLOSED",),
    ),
];

pub(super) fn optional_gaps(
    resolve: impl Fn(&str) -> Option<u64>,
    exists: impl Fn(u64) -> bool,
    mut log: impl FnMut(Native, Failure),
) -> u16 {
    let mut disabled = 0;
    for &(channels, natives) in OPTIONAL {
        for &native in natives {
            if let Err(reason) = check(native, &resolve, &exists) {
                disabled |= channels;
                log(native, reason);
            }
        }
    }
    disabled
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    MissingName,
    WrongId(u64),
    NoHandler,
}
impl Failure {
    pub fn label(self) -> &'static str {
        match self {
            Self::MissingName => "Name missing",
            Self::WrongId(_) => "ID mismatch",
            Self::NoHandler => "No handler",
        }
    }
}

pub(super) fn check(
    native: Native,
    resolve: impl Fn(&str) -> Option<u64>,
    exists: impl Fn(u64) -> bool,
) -> Result<(), Failure> {
    // A conflicting catalog entry must never be masked by a short alias.
    let found = resolve(native.key).or_else(|| resolve(native.name));
    if let Some(id) = found {
        if id != native.hash {
            return Err(Failure::WrongId(id));
        }
    }
    if !exists(native.hash) {
        return Err(Failure::NoHandler);
    }
    found.map(|_| ()).ok_or(Failure::MissingName)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_only_host_resolves_every_requirement() {
        assert_eq!(REQUIRED.len(), 37);
        for (i, &native) in REQUIRED.iter().enumerate() {
            assert!(native.key.contains("::"));
            assert_ne!(native.hash, 0);
            assert!(
                REQUIRED[..i]
                    .iter()
                    .all(|v| v.key != native.key && v.hash != native.hash)
            );
            assert_eq!(
                check(
                    native,
                    |key| (key == native.key).then_some(native.hash),
                    |id| id == native.hash
                ),
                Ok(())
            );
        }
        for (hash, key) in [
            (n::DOES_ENTITY_EXIST, "ENTITY::DOES_ENTITY_EXIST"),
            (n::CREATE_PED, "PED::_CREATE_PED_OUTFIT_VARIANT"),
            (
                n::CREATE_VEHICLE,
                "VEHICLE::_CREATE_VEHICLE_FROM_SETUP_ASYNC",
            ),
        ] {
            assert!(REQUIRED.iter().any(|v| v.hash == hash && v.key == key));
        }
    }

    #[test]
    fn verified_short_alias_works_only_when_catalog_name_absent() {
        for &v in REQUIRED {
            assert_eq!(
                check(v, |k| (k == v.name).then_some(v.hash), |_| true),
                Ok(())
            );
            let wrong = v.hash ^ 1;
            assert_eq!(
                check(
                    v,
                    |k| Some(if k == v.key { wrong } else { v.hash }),
                    |_| true
                ),
                Err(Failure::WrongId(wrong))
            );
            assert_eq!(
                check(v, |k| (k == v.name).then_some(wrong), |_| true),
                Err(Failure::WrongId(wrong))
            );
        }
    }

    #[test]
    fn missing_capability_fails_closed() {
        for &v in REQUIRED {
            assert_eq!(check(v, |_| None, |_| true), Err(Failure::MissingName));
            assert_eq!(check(v, |_| None, |_| false), Err(Failure::NoHandler));
            assert_eq!(
                check(v, |_| Some(v.hash), |_| false),
                Err(Failure::NoHandler)
            );
        }
    }
}
