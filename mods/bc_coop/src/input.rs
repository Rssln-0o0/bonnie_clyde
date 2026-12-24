//! Menu input suppression is frame-local. Never re-enable other mods' controls.
use larp_mod_api::{Args, Mod, natives as n};

pub const NATIVES: &[(&str, u64)] = &[
    ("DISABLE_CONTROL_ACTION", n::DISABLE_CONTROL_ACTION),
    (
        "DISABLE_ALL_CONTROL_ACTIONS",
        n::DISABLE_ALL_CONTROL_ACTIONS,
    ),
];

// Gameplay, vehicle, device and back actions for builds without group blocking.
const PLAY_CONTROLS: [u32; 53] = [
    0x0F39_B3D4,
    0x972F_8D1E,
    0xE834_2FF2,
    0x580C_4473,
    0xF130_1666,
    0xAC4B_D4F1,
    0xD9D0_E1C0,
    0x8FFC_75D6,
    0xCEFD_9220,
    0x07CE_1E61,
    0xF84F_A74F,
    0xB2F3_77E8,
    0xE30C_D707,
    0xDE79_4E3E,
    0xDB09_6B85,
    0x0605_2D11,
    0x7DCA_9C75,
    0xB73B_CA77,
    0xF19B_E385,
    0x9469_BE68,
    0xCEE1_2B50,
    0xD084_2EDF,
    0xF78D_7337,
    0x7F8D_09B8,
    0x9959_A6F0,
    0xF898_2F00,
    0xF63A_17F9,
    0x26A1_8F47,
    0x09A9_2B8B,
    0xF6BB_7378,
    0x424B_D2D2,
    0xFEFA_B9B4,
    0x63A0_D258,
    0x65D2_4C98,
    0x22E0_F7E7,
    0x9785_CE13,
    0x889A_626F,
    0x4D8F_B4C1,
    0xFDA8_3190,
    0x4CF871D0,
    0xD2EE3B1E,
    0x82196002,
    0x3ABBE990,
    0xD25EFDCD,
    0xDC264018,
    0xDD833287,
    0xD2C28BB4,
    0xBE354011,
    0xCB4E1798,
    0x47CD0F3B,
    0x5AC1805E,
    0x308588E6,
    0x156F7119,
];

pub(crate) fn block_gameplay(m: &Mod) {
    if m.native_exists(n::DISABLE_ALL_CONTROL_ACTIONS)
        && m.call(n::DISABLE_ALL_CONTROL_ACTIONS, &Args::new().int(0))
            .is_some()
    {
        return;
    }
    for &hash in &PLAY_CONTROLS {
        m.call(
            n::DISABLE_CONTROL_ACTION,
            &Args::new().int(0).uint(hash).bool(false),
        );
    }
}
