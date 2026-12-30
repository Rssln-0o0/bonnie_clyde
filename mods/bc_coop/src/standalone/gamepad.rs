//! The co-op menu's controller, as the game reads it. The host sees the
//! controllers Windows calls XInput ones; the game knows more kinds. Those
//! drive the menu through the game's own menu controls.

use larp_mod_api::natives as n;
use larp_mod_api::{Args, Mod, pad};

use crate::debug::dlog;
use crate::standalone as host;
const fn joaat(name: &str) -> u32 {
    let b = name.as_bytes();
    let mut h: u32 = 0;
    let mut i = 0;
    while i < b.len() {
        h = h.wrapping_add(b[i].to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

pub const NATIVES: &[(&str, u64)] = &[("IS_CONTROL_PRESSED", n::IS_CONTROL_PRESSED)];

/// Each button of the menu, and the game's controls it is read through:
/// one of each of the game's three families of them.
const CONTROLS: [(u32, [&str; 3]); 6] = [
    (
        pad::UP,
        [
            "INPUT_GAME_MENU_UP",
            "INPUT_SCRIPT_PAD_UP",
            "INPUT_FRONTEND_UP",
        ],
    ),
    (
        pad::DOWN,
        [
            "INPUT_GAME_MENU_DOWN",
            "INPUT_SCRIPT_PAD_DOWN",
            "INPUT_FRONTEND_DOWN",
        ],
    ),
    (
        pad::LEFT,
        [
            "INPUT_GAME_MENU_LEFT",
            "INPUT_SCRIPT_PAD_LEFT",
            "INPUT_FRONTEND_LEFT",
        ],
    ),
    (
        pad::RIGHT,
        [
            "INPUT_GAME_MENU_RIGHT",
            "INPUT_SCRIPT_PAD_RIGHT",
            "INPUT_FRONTEND_RIGHT",
        ],
    ),
    (
        pad::A,
        [
            "INPUT_GAME_MENU_ACCEPT",
            "INPUT_SCRIPT_RDOWN",
            "INPUT_FRONTEND_ACCEPT",
        ],
    ),
    (
        pad::B,
        [
            "INPUT_GAME_MENU_CANCEL",
            "INPUT_SCRIPT_RRIGHT",
            "INPUT_FRONTEND_CANCEL",
        ],
    ),
];

/// Which controls were seen held, to log each once.
#[derive(Default)]
pub struct GamePad {
    seen: Vec<&'static str>,
}

impl GamePad {
    /// Once a tick: what those controls hold now is the menu's next tick's.
    pub fn tick(&mut self, m: &Mod, menu_open: bool) {
        if !host::active() {
            return;
        }
        let mut buttons = 0;
        for (button, names) in CONTROLS.iter().filter(|_| menu_open) {
            for name in names {
                if !m
                    .call(n::IS_CONTROL_PRESSED, &Args::new().int(0).uint(joaat(name)))
                    .is_some_and(|r| r.bool())
                {
                    continue;
                }
                buttons |= button;
                if !self.seen.contains(name) {
                    self.seen.push(name);
                    dlog!(
                        Info,
                        "menu",
                        "controller: the game's {name} is held; the menu takes it"
                    );
                }
            }
        }
        host::set_game_pad(buttons);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_controls_hash_as_the_game_has_them() {
        // As this build's own table of controls has them.
        assert_eq!(
            CONTROLS[0].1.map(joaat),
            [0x911C_B09E, 0x0DC1_5ADD, 0x6319_DB71]
        );
        assert_eq!(
            CONTROLS[4].1.map(joaat),
            [0x43DB_F61F, 0x3793_3367, 0xC7B5_340A]
        );
        assert_eq!(
            CONTROLS[5].1.map(joaat),
            [0x3085_88E6, 0x22A3_B800, 0x156F_7119]
        );
    }
}
