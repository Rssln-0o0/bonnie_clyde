//! What is kept between games, in `settings.txt` in the mod's data folder:
//! the settings, the keys by name, the host's rules, and `mod coop set`.

use coop_net::{DEFAULT_PORT, Role, Rules};
use larp_mod_api::store::Store;
use larp_mod_api::{Mod, vk};

use crate::debug::{Level, dlog};
use crate::{companion, follow, phone, team, vicehook};

/// A key by name (`F1`..`F12`, `Home`, `End`, `Insert`, `Delete`,
/// `PageUp`, `PageDown`, `Pause`, or a letter or digit), and back.
pub(crate) fn key_by_name(name: &str) -> Option<u32> {
    let n = name.trim().to_ascii_lowercase();
    let named = [
        ("home", vk::HOME),
        ("end", vk::END),
        ("insert", vk::INSERT),
        ("delete", vk::DELETE),
        ("pageup", vk::PAGE_UP),
        ("pagedown", vk::PAGE_DOWN),
        ("pause", 0x13),
    ];
    if let Some((_, k)) = named.iter().find(|(w, _)| *w == n) {
        return Some(*k);
    }
    if let Some(f) = n.strip_prefix('f').and_then(|d| d.parse::<u32>().ok()).filter(|f| (1..=12).contains(f)) {
        return Some(vk::F1 + f - 1);
    }
    let mut chars = n.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(vk::key(c)),
        _ => None,
    }
}

pub(crate) fn key_name(key: u32) -> String {
    match key {
        k if (vk::F1..=vk::F12).contains(&k) => format!("F{}", k - vk::F1 + 1),
        vk::HOME => "Home".into(),
        vk::END => "End".into(),
        vk::INSERT => "Insert".into(),
        vk::DELETE => "Delete".into(),
        vk::PAGE_UP => "PageUp".into(),
        vk::PAGE_DOWN => "PageDown".into(),
        0x13 => "Pause".into(),
        k => char::from_u32(k).filter(char::is_ascii_alphanumeric).map_or(format!("key {k:#x}"), String::from),
    }
}

/// The menu and mark keys when `settings.txt` names none. VODKA keeps F5
/// to F10 for itself (F7 its first-person view, F8 the vehicle camera)
/// and Kerosene takes F2-F4, F11 and F12 there, so under ViceHook they are
/// F1 and Home; under larp F7 and F8.
fn default_keys() -> (u32, u32) {
    if vicehook::active() { (vk::F1, vk::HOME) } else { (vk::F7, vk::F8) }
}

/// Following the host's rain and wind is experimental: off until switched on.
const AIR_SYNC_DEFAULT: bool = false;
// Checked when built: switching it on by default needs it tested first.
const _: () = assert!(!AIR_SYNC_DEFAULT);

/// What is kept between games, in `settings.txt` in the mod's data folder.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Settings {
    pub(crate) name: String,
    /// `None`: from the character this game plays.
    pub(crate) role: Option<Role>,
    pub(crate) code: String,
    pub(crate) port: u16,
    pub(crate) last_join: Option<String>,
    pub(crate) world_sync: bool,
    /// As a guest, also follow the host's rain and wind (experimental, off
    /// by default; see `sync.rs`).
    pub(crate) air_sync: bool,
    pub(crate) log_level: Level,
    pub(crate) menu_key: u32,
    pub(crate) mark_key: u32,
    /// The rules this player hosts with (a guest plays by the host's).
    pub(crate) friendly_fire: bool,
    pub(crate) shared_wanted: bool,
    pub(crate) revive: bool,
    pub(crate) share_money: bool,
    /// Revive your partner, get into their car.
    pub(crate) interact_key: u32,
    /// Partner on the map, over their head and in the corner panel.
    pub(crate) hud: bool,
    /// The health to go down at (0: at 1 health, or when a hit would kill), and
    /// how long a downed player lasts (s).
    pub(crate) down_health: i32,
    pub(crate) bleed_out_secs: u32,
    /// Pings the spot this player looks at for the partner.
    pub(crate) ping_key: u32,
    /// Watch the partner through a camera while down or dead.
    pub(crate) spectate: bool,
    /// After a cutscene or mission start, offer to jump to the host.
    pub(crate) catch_up: bool,
    /// The car and police car models the field test spawns (0: none saved).
    pub(crate) test_car: u64,
    pub(crate) test_police: u64,
    /// The co-op menu as an app on the game's phone (needs VISE).
    pub(crate) phone_app: bool,
    /// Where the phone's screen is, in thousandths of the window (x, y, w,
    /// h), when set by hand; None: VISE's, made right for the screen's shape.
    pub(crate) phone_screen: Option<[u16; 4]>,
    /// The IDA-only PERSCHAR lookup of the story's companion (companion.rs).
    pub(crate) companion_perschar: companion::Perschar,
    /// On VODKA, ending the guest's own mission scripts (follow.rs).
    pub(crate) follow_strict_vodka: follow::Vodka,
}

/// A setting that can be changed in the game (Settings menu, `mod coop set`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Set {
    Port(u16),
    DownHealth(i32),
    BleedOut(u32),
    Spectate(bool),
    CatchUp(bool),
    PhoneApp(bool),
    PhoneScreen(Option<[u16; 4]>),
    Key(KeyFor, u32),
    CompanionPerschar(companion::Perschar),
    FollowStrictVodka(follow::Vodka),
}

/// Which key a [`Set::Key`] changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyFor {
    Menu,
    Mark,
    Interact,
    Ping,
}

impl KeyFor {
    pub(crate) const ALL: [KeyFor; 4] = [KeyFor::Menu, KeyFor::Mark, KeyFor::Interact, KeyFor::Ping];

    fn name(self) -> &'static str {
        match self {
            KeyFor::Menu => "menu_key",
            KeyFor::Mark => "mark_key",
            KeyFor::Interact => "interact_key",
            KeyFor::Ping => "ping_key",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            KeyFor::Menu => "Menu key (after a restart)",
            KeyFor::Mark => "Mark-a-bug key",
            KeyFor::Interact => "Interact key (revive, ride, accept)",
            KeyFor::Ping => "Ping key (look here)",
        }
    }
}

/// Keys offered in the Settings menu; `mod coop set` takes any key name.
pub(crate) const MENU_KEYS: &[&str] = &["F1", "F2", "F3", "F4", "F9", "Home", "End", "Insert", "Delete", "PageUp", "PageDown", "B", "E", "G", "H", "J", "K", "L", "N", "U", "Y", "Z"];

/// `mod coop set <setting> <value>`.
pub(crate) fn parse_set(name: &str, value: &str) -> Result<Set, String> {
    let on = |v: &str| match v.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" => Ok(true),
        "off" | "false" | "no" => Ok(false),
        _ => Err(format!("{name} on or off")),
    };
    let key = |v: &str| key_by_name(v).ok_or_else(|| format!("{v:?} is not a key: F1-F12, Home, End, Insert, Delete, PageUp, PageDown, Pause, a letter or a digit"));
    Ok(match name.to_ascii_lowercase().as_str() {
        "port" => Set::Port(value.parse::<u16>().ok().filter(|p| *p != 0).ok_or("the port is a number, 1 to 65535")?),
        "down_health" => Set::DownHealth(value.parse::<i32>().ok().filter(|h| (0..=10_000).contains(h)).ok_or("down_health is 0 (at 1 health) to 10000")?),
        "bleed_out" => Set::BleedOut(value.parse::<u32>().ok().filter(|s| (10..=600).contains(s)).ok_or("bleed_out is 10 to 600 seconds")?),
        "spectate" => Set::Spectate(on(value)?),
        "catch_up" => Set::CatchUp(on(value)?),
        "phone_app" => Set::PhoneApp(on(value)?),
        "phone_screen" if value.eq_ignore_ascii_case("auto") => Set::PhoneScreen(None),
        "phone_screen" => Set::PhoneScreen(Some(phone::parse_rect(value).ok_or("phone_screen is auto, or x,y,w,h as fractions of the window (0.705,0.445,0.130,0.485)")?)),
        "companion_perschar" => Set::CompanionPerschar(companion::Perschar::parse(value).ok_or("companion_perschar is off, log or use")?),
        "follow_strict_vodka" => Set::FollowStrictVodka(follow::Vodka::parse(value).ok_or("follow_strict_vodka is off, log, exit or terminate")?),
        n => match KeyFor::ALL.iter().find(|k| k.name() == n) {
            Some(k) => Set::Key(*k, key(value)?),
            None => return Err("set port|down_health|bleed_out|spectate|catch_up|phone_app|phone_screen|companion_perschar|follow_strict_vodka|menu_key|mark_key|interact_key|ping_key <value>".into()),
        },
    })
}

impl Settings {
    pub(crate) fn key(&self, k: KeyFor) -> u32 {
        match k {
            KeyFor::Menu => self.menu_key,
            KeyFor::Mark => self.mark_key,
            KeyFor::Interact => self.interact_key,
            KeyFor::Ping => self.ping_key,
        }
    }

    /// Applies `set`; gives what changed, for the player.
    pub(crate) fn apply(&mut self, set: Set) -> String {
        match set {
            Set::Port(p) => {
                self.port = p;
                format!("you host on UDP port {p} from the next session")
            }
            Set::DownHealth(h) => {
                self.down_health = h;
                if h == 0 { "you go down at 1 health, or when a hit would kill you".into() } else { format!("you go down at {h} health, or when a hit would kill you") }
            }
            Set::BleedOut(s) => {
                self.bleed_out_secs = s;
                format!("a downed player lasts {s} s")
            }
            Set::Spectate(on) => {
                self.spectate = on;
                format!("watching your partner while down: {}", on_off(on))
            }
            Set::CatchUp(on) => {
                self.catch_up = on;
                format!("offer to jump to the host after cutscenes: {}", on_off(on))
            }
            Set::PhoneApp(on) => {
                self.phone_app = on;
                format!("VISE phone app: {} for this launch (restart to release hooks)", on_off(on))
            }
            Set::PhoneScreen(r) => {
                self.phone_screen = r;
                match r {
                    Some(r) => format!("the Co-op app is drawn at {}", phone::rect_text(r)),
                    None => "the Co-op app is drawn where VISE says the phone's screen is".into(),
                }
            }
            Set::CompanionPerschar(p) => {
                self.companion_perschar = p;
                match p {
                    companion::Perschar::Off => "the story companion's PERSCHAR lookup: off".into(),
                    _ => format!("the story companion's PERSCHAR lookup: {} (IDA-only natives that may crash the game: save first)", p.word()),
                }
            }
            Set::FollowStrictVodka(v) => {
                self.follow_strict_vodka = v;
                format!("as the guest, your own mission scripts the host isn't running: {}{}", v.describe(), if v == follow::Vodka::Terminate { " (save first)" } else { "" })
            }
            Set::Key(k, code) => {
                match k {
                    KeyFor::Menu => self.menu_key = code,
                    KeyFor::Mark => self.mark_key = code,
                    KeyFor::Interact => self.interact_key = code,
                    KeyFor::Ping => self.ping_key = code,
                }
                format!("{} is now {}{}", k.name(), key_name(code), if k == KeyFor::Menu { " (after the game restarts)" } else { "" })
            }
        }
    }
}

/// One of the host's rules, by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rule {
    FriendlyFire,
    Wanted,
    Revive,
    Money,
}

impl Rule {
    pub(crate) fn parse(word: &str) -> Option<Rule> {
        match word.to_ascii_lowercase().as_str() {
            "ff" | "friendlyfire" | "friendly-fire" => Some(Rule::FriendlyFire),
            "wanted" | "police" => Some(Rule::Wanted),
            "revive" | "down" => Some(Rule::Revive),
            "money" | "cash" => Some(Rule::Money),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Rule::FriendlyFire => "friendly fire",
            Rule::Wanted => "shared wanted level",
            Rule::Revive => "revive instead of dying",
            Rule::Money => "shared money",
        }
    }
}

pub(crate) fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

pub(crate) fn describe_rules(r: Rules) -> String {
    format!("friendly fire {}, shared wanted {}, revive {}, shared money {}", on_off(r.friendly_fire), on_off(r.shared_wanted), on_off(r.revive), on_off(r.share_money))
}

fn role_word(role: Option<Role>) -> &'static str {
    match role {
        None => "auto",
        Some(Role::Jason) => "jason",
        Some(Role::Lucia) => "lucia",
    }
}

impl Settings {
    pub(crate) fn load(m: &Mod) -> Settings {
        let s = Store::open(m, "settings");
        Settings {
            name: s.get("name").map(coop_net::clean_name).unwrap_or_else(|| "Player".into()),
            role: s.get("role").and_then(Role::parse),
            code: s.get("code").map(coop_net::clean_code).unwrap_or_default(),
            port: s.get_parsed("port").filter(|p| *p != 0).unwrap_or(DEFAULT_PORT),
            last_join: s.get("last_join").map(str::to_owned).filter(|a| !a.is_empty()),
            world_sync: s.get_parsed("world_sync").unwrap_or(true),
            air_sync: s.get_parsed("air_sync").unwrap_or(AIR_SYNC_DEFAULT),
            log_level: s.get("log_level").and_then(Level::parse).unwrap_or(Level::Debug),
            menu_key: s.get("menu_key").and_then(key_by_name).unwrap_or(default_keys().0),
            mark_key: s.get("mark_key").and_then(key_by_name).unwrap_or(default_keys().1),
            friendly_fire: s.get_parsed("friendly_fire").unwrap_or(Rules::default().friendly_fire),
            shared_wanted: s.get_parsed("shared_wanted").unwrap_or(Rules::default().shared_wanted),
            revive: s.get_parsed("revive").unwrap_or(Rules::default().revive),
            share_money: s.get_parsed("share_money").unwrap_or(Rules::default().share_money),
            interact_key: s.get("interact_key").and_then(key_by_name).unwrap_or(vk::key('h')),
            hud: s.get_parsed("hud").unwrap_or(true),
            down_health: s.get_parsed::<i32>("down_health").unwrap_or(0).clamp(0, 10_000),
            bleed_out_secs: s.get_parsed::<u32>("bleed_out").unwrap_or(team::BLEED_OUT.as_secs() as u32).clamp(10, 600),
            ping_key: s.get("ping_key").and_then(key_by_name).unwrap_or(vk::key('j')),
            spectate: s.get_parsed("spectate").unwrap_or(true),
            catch_up: s.get_parsed("catch_up").unwrap_or(true),
            test_car: s.get("test_car").and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok()).unwrap_or(0),
            test_police: s.get("test_police").and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok()).unwrap_or(0),
            // 0.1.0 saved "true" by default. Watchers last until reload,
            // so require a deliberate opt-in on each launch.
            phone_app: false,
            phone_screen: s.get("phone_screen").and_then(phone::parse_rect),
            companion_perschar: s.get("companion_perschar").and_then(companion::Perschar::parse).unwrap_or_default(),
            follow_strict_vodka: s.get("follow_strict_vodka").and_then(follow::Vodka::parse).unwrap_or_default(),
        }
    }

    pub(crate) fn rules(&self) -> Rules {
        Rules { friendly_fire: self.friendly_fire, shared_wanted: self.shared_wanted, revive: self.revive, share_money: self.share_money }
    }

    pub(crate) fn set_rule(&mut self, rule: Rule, on: bool) {
        match rule {
            Rule::FriendlyFire => self.friendly_fire = on,
            Rule::Wanted => self.shared_wanted = on,
            Rule::Revive => self.revive = on,
            Rule::Money => self.share_money = on,
        }
    }

    pub(crate) fn save(&self, m: &Mod) {
        let mut s = Store::open(m, "settings");
        s.set("name", &self.name);
        s.set("role", role_word(self.role));
        s.set("code", &self.code);
        s.set("port", self.port);
        s.set("last_join", self.last_join.clone().unwrap_or_default());
        s.set("world_sync", self.world_sync);
        s.set("air_sync", self.air_sync);
        s.set("log_level", self.log_level.name());
        s.set("menu_key", key_name(self.menu_key));
        s.set("mark_key", key_name(self.mark_key));
        s.set("friendly_fire", self.friendly_fire);
        s.set("shared_wanted", self.shared_wanted);
        s.set("revive", self.revive);
        s.set("share_money", self.share_money);
        s.set("interact_key", key_name(self.interact_key));
        s.set("hud", self.hud);
        s.set("down_health", self.down_health);
        s.set("bleed_out", self.bleed_out_secs);
        s.set("ping_key", key_name(self.ping_key));
        s.set("spectate", self.spectate);
        s.set("catch_up", self.catch_up);
        s.set("test_car", format!("{:016x}", self.test_car));
        s.set("test_police", format!("{:016x}", self.test_police));
        s.remove("phone_app");
        match self.phone_screen {
            Some(r) => s.set("phone_screen", phone::rect_text(r)),
            None => s.remove("phone_screen"),
        }
        s.set("companion_perschar", self.companion_perschar.word());
        s.set("follow_strict_vodka", self.follow_strict_vodka.word());
        if let Err(e) = s.save() {
            dlog!(Warn, "mod", "settings not saved: {e}");
        }
    }

    /// For the log. The session code itself is left out.
    pub(crate) fn describe(&self) -> String {
        format!(
            "name {:?}, role {}, session code {}, port {}, last join {:?}, follow host world {}, host rain and wind {}, log level {}, menu key {}, mark key {}, interact key {}, ping key {}, hud {}, down at {} health, bleed out {} s, spectate {}, catch up {}, phone app {}, phone screen {}, companion_perschar {}, follow_strict_vodka {}; rules when hosting: {}",
            self.name,
            role_word(self.role),
            if self.code.is_empty() { "none" } else { "set" },
            self.port,
            self.last_join,
            self.world_sync,
            on_off(self.air_sync),
            self.log_level.name(),
            key_name(self.menu_key),
            key_name(self.mark_key),
            key_name(self.interact_key),
            key_name(self.ping_key),
            on_off(self.hud),
            if self.down_health > 0 { self.down_health.to_string() } else { "1 (auto)".into() },
            self.bleed_out_secs,
            on_off(self.spectate),
            on_off(self.catch_up),
            on_off(self.phone_app),
            self.phone_screen.map_or_else(|| "auto".into(), phone::rect_text),
            self.companion_perschar.word(),
            self.follow_strict_vodka.word(),
            describe_rules(self.rules())
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_by_name() {
        for (name, key) in [("F1", vk::F1), ("f12", vk::F12), ("Home", vk::HOME), ("pagedown", vk::PAGE_DOWN), ("k", vk::key('k')), ("7", 0x37)] {
            assert_eq!(key_by_name(name), Some(key), "{name}");
            assert_eq!(key_by_name(&key_name(key)), Some(key), "{name} round trip");
        }
        assert_eq!(key_by_name("F13"), None);
        assert_eq!(key_by_name("ctrl"), None);
        assert_eq!(default_keys(), (vk::F7, vk::F8));
    }
}
