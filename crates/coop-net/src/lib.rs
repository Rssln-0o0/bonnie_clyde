//! The two-player link for bc_coop.
//!
//! One game hosts (it listens on a UDP port), the other joins it by address.
//! There is no separate server: two players need none. What goes over the
//! link is small JSON messages ([`Msg`]): a handshake, each player's state
//! about 20 times a second, the host's clock, weather and rules once a
//! second, and a few one-off events (a hit, a revive, a payout).
//!
//! The shape follows SixM's (`crates/larp-net`, GPL-3.0-or-later): each game
//! simulates its own player and draws a stand-in for the other one from the
//! states it receives. It is much smaller: two players, no zones, no shared
//! objects, no resources.

pub mod assist;
mod stun;
mod session;
pub mod combat;

use serde::{Deserialize, Serialize};

pub use session::{Drive, Event, Me, NetStats, PartnerView, Session, Status, Timing, View, lan_address, no_answer};
/// Longest version string kept, in characters.
pub const MAX_VERSION: usize = 48;
/// The most health, armour or ammo one gift may carry.
pub const MAX_GIFT: i32 = 10_000;
/// The longest text in a [`Test`] message, in bytes.
pub const MAX_TEST_TEXT: usize = 120;

/// Bumped for incompatible wire changes. Host and guest must match.
/// Optional pong diagnostics can be absent and are ignored by older readers.
/// 5: the host-authoritative world (entities, scripts, the save).
/// 6: logs sent to the partner (`LogPart`)
/// 10: appearance snapshots and active vehicle identity.
/// 11: session-scoped combat reports and historical target references.
pub const PROTOCOL: u32 = 11;
/// The UDP port a host listens on unless told otherwise.
pub const DEFAULT_PORT: u16 = 30140;
/// The largest packet sent or read. Well under a typical path MTU.
pub const MAX_PACKET: usize = 1200;
/// Longest display name kept, in characters.
pub const MAX_NAME: usize = 24;
/// Longest session code kept, in characters.
pub const MAX_CODE: usize = 32;
/// Longest bug-marker note kept, in characters.
pub const MAX_NOTE: usize = 200;

/// Which protagonist a player is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Jason,
    Lucia,
}

impl Role {
    pub fn other(self) -> Role {
        match self {
            Role::Jason => Role::Lucia,
            Role::Lucia => Role::Jason,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Role::Jason => "Jason",
            Role::Lucia => "Lucia",
        }
    }

    /// `jason` or `lucia`, any case.
    pub fn parse(text: &str) -> Option<Role> {
        match text.trim().to_ascii_lowercase().as_str() {
            "jason" => Some(Role::Jason),
            "lucia" => Some(Role::Lucia),
            _ => None,
        }
    }
}

/// What a player's body is doing, a bit each ([`PlayerState::flags`]).
pub mod flags {
    pub const WALKING: u16 = 1;
    pub const RUNNING: u16 = 1 << 1;
    pub const SPRINTING: u16 = 1 << 2;
    pub const JUMPING: u16 = 1 << 3;
    pub const CLIMBING: u16 = 1 << 4;
    pub const FALLING: u16 = 1 << 5;
    pub const SWIMMING: u16 = 1 << 6;
    pub const RAGDOLL: u16 = 1 << 7;
    /// The aim button is held.
    pub const AIMING: u16 = 1 << 8;
    /// Shots left since the last state ([`super::PlayerState::shots`]).
    pub const SHOOTING: u16 = 1 << 9;
    pub const RELOADING: u16 = 1 << 10;
    /// Down and waiting for the other player to help them up.
    pub const DOWNED: u16 = 1 << 11;
    /// Watching the partner through a spectator camera (down or dead).
    pub const SPECTATING: u16 = 1 << 12;
    /// In a fist fight or swinging a melee weapon.
    pub const MELEE: u16 = 1 << 13;
    /// Swimming under the water (with [`SWIMMING`]).
    pub const DIVING: u16 = 1 << 14;
}

/// What the story has a player doing ([`PlayerState::activity`]).
pub mod activity {
    /// Free roam.
    pub const FREE: u8 = 0;
    /// In a story mission.
    pub const MISSION: u8 = 1;
    /// Watching a cutscene.
    pub const CUTSCENE: u8 = 2;
    /// The pause menu or map is open.
    pub const PAUSED: u8 = 3;
    /// A loading screen or fade.
    pub const LOADING: u8 = 4;
    /// The highest value; anything above is read as [`FREE`].
    pub const MAX: u8 = 4;

    pub fn name(a: u8) -> &'static str {
        match a {
            MISSION => "in a mission",
            CUTSCENE => "in a cutscene",
            PAUSED => "paused",
            LOADING => "loading",
            _ => "free roaming",
        }
    }
}

/// Quick lines a player can send ([`Signal::Line`]), by index.
pub const LINES: &[&str] = &["Wait for me", "Follow me", "Need help!", "Go, go, go", "On my way", "Got it", "Look here", "Get in"];

/// Something one player asks the other, who must agree ([`Msg::Ask`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case")]
pub enum Ask {
    /// "Come to me": the receiver is moved to `pos` if they say yes.
    BringYou { pos: [f32; 3] },
    /// The sender, riding in the receiver's car, asks to drive it.
    TakeWheel,
}

/// A ping on the map or a quick line ([`Msg::Signal`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case")]
pub enum Signal {
    /// "Look here": a point in the world.
    Spot { pos: [f32; 3] },
    /// One of [`LINES`].
    Line { line: u8 },
}

/// Something one player gives the other ([`Msg::Give`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case")]
pub enum Gift {
    Health { amount: i32 },
    Armour { amount: i32 },
    Ammo { weapon: u32, amount: i32 },
    Weapon { weapon: u32, ammo: i32 },
}

/// The two-player field test ([`Msg::Test`]). The host runs it: it says
/// when each step starts, both games do their part of it, and each sends
/// the other what it saw, so both show the whole report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case")]
pub enum Test {
    /// The host starts the test, which has `steps` steps.
    Start { steps: u16 },
    /// Both games do step `n` now.
    Step { n: u16 },
    /// One check of step `n` on the sender's side: `outcome` 0 passed,
    /// 1 failed, 2 skipped.
    Result { n: u16, check: String, outcome: u8, note: String },
    /// The test is over: stopped, or done (`why`).
    Stop { why: String },
}

impl Test {
    pub fn is_sane(&self) -> bool {
        let ok = |t: &str| t.len() <= MAX_TEST_TEXT;
        match self {
            Test::Start { steps } => (1..=200).contains(steps),
            Test::Step { n } => *n < 200,
            Test::Result { n, check, outcome, note } => *n < 200 && *outcome <= 2 && ok(check) && ok(note),
            Test::Stop { why } => ok(why),
        }
    }
}

impl Ask {
    pub fn is_sane(&self) -> bool {
        match self {
            Ask::BringYou { pos } => pos.iter().all(|c| c.is_finite() && c.abs() < 100_000.0),
            Ask::TakeWheel => true,
        }
    }
}

impl Signal {
    pub fn is_sane(&self) -> bool {
        match self {
            Signal::Spot { pos } => pos.iter().all(|c| c.is_finite() && c.abs() < 100_000.0),
            Signal::Line { line } => usize::from(*line) < LINES.len(),
        }
    }
}

impl Gift {
    pub fn is_sane(&self) -> bool {
        let ok = |a: i32| (1..=MAX_GIFT).contains(&a);
        match *self {
            Gift::Health { amount } | Gift::Armour { amount } | Gift::Ammo { amount, .. } => ok(amount),
            Gift::Weapon { ammo, .. } => (0..=MAX_GIFT).contains(&ammo),
        }
    }
}

/// How the host's game seems to have ended a mission ([`Msg::MissionEnd`]).
/// The game has no native that says so: the host guesses from what came
/// right after (see the mod's `mission_sync.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Passed,
    Failed,
    Unknown,
}

impl Outcome {
    pub fn word(self) -> &'static str {
        match self {
            Outcome::Passed => "passed",
            Outcome::Failed => "failed",
            Outcome::Unknown => "ended",
        }
    }
}

/// The longest mission name sent, in characters.
pub const MAX_MISSION_NAME: usize = 48;
/// The longest reason a mission ended, in characters.
pub const MAX_MISSION_REASON: usize = 80;
/// The most entity blips one [`Msg::MissionBlips`] carries (about 27 bytes
/// each: 32 fit in a packet with room to spare).
pub const MAX_MISSION_BLIPS: usize = 32;

/// A mission entity of the host's that has a blip on the host's map
/// ([`Msg::MissionBlips`]): the guest puts one on its copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionBlip {
    /// The [`Ent::id`] of the entity.
    #[serde(rename = "i")]
    pub ent: u16,
    /// The host's blip sprite (0 when the host's blip could not be read:
    /// the guest picks its own).
    #[serde(rename = "s", default)]
    pub sprite: u32,
}

/// A mission name fit to send: printable, at most [`MAX_MISSION_NAME`] characters.
pub fn clean_mission_name(raw: &str) -> String {
    raw.trim().chars().filter(|c| !c.is_control()).take(MAX_MISSION_NAME).collect()
}

/// A mission's end reason fit to send.
pub fn clean_mission_reason(raw: &str) -> String {
    raw.trim().chars().filter(|c| !c.is_control()).take(MAX_MISSION_REASON).collect()
}

/// The car (or boat, or aircraft) a player is in.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Vehicle {
    /// Sender-local identity. Never a game handle.
    #[serde(default, rename = "i")]
    pub instance: u32,
    /// Door approach only. No authority over the vehicle until seated.
    #[serde(default, rename = "in", skip_serializing_if = "std::ops::Not::not")]
    pub entering: bool,
    #[serde(default, rename = "p", skip_serializing_if = "Option::is_none")]
    pub plate: Option<String>,
    /// 64-bit model hash.
    pub model: u64,
    /// -1 is the driver's seat.
    pub seat: i8,
    pub pos: [f32; 3],
    /// Pitch, roll, yaw in degrees.
    pub rot: [f32; 3],
    /// Metres a second, world axes.
    pub vel: [f32; 3],
    /// Open doors, a bit each (door 0 the driver's).
    #[serde(default)]
    pub doors: u8,
    #[serde(default)]
    pub engine: bool,
    /// Body health, 0 to 1, as the game reads it; `None` unread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<f32>,
    #[serde(default)]
    pub siren: bool,
}

/// Per-carrier totals and one outstanding fence receipt. Echoing the other
/// session token prevents a previous partner's receipt crossing a reconnect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loot {
    pub token: u64,
    pub peer: u64,
    pub bags: u16,
    pub value: i32,
    pub batch: u32,
    pub deposit: i32,
    pub paid: bool,
    pub seen: u32,
    pub ack: u32,
}

impl Loot {
    pub fn valid(&self) -> bool {
        self.token != 0 && self.bags <= 100 && (0..=MAX_PAYOUT).contains(&self.value)
            && (self.bags == 0) == (self.value == 0)
            && (0..=MAX_PAYOUT).contains(&self.deposit)
            && (self.deposit == 0 || self.batch != 0)
            && (!self.paid || self.deposit > 0)
    }
}

/// One player's state, as sampled by their own game.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct PlayerState {
    pub pos: [f32; 3],
    /// Metres a second, world axes.
    pub vel: [f32; 3],
    /// Degrees, 0 to 360 (0 north, counter-clockwise).
    pub heading: f32,
    /// The player's 64-bit model hash.
    pub model: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vehicle: Option<Vehicle>,
    /// Keep an existing stationary driver replica for a short stop.
    #[serde(default, rename = "park", skip_serializing_if = "Option::is_none")]
    pub parked: Option<u32>,
    /// Watching a cutscene (or the screen is faded out): not to be drawn.
    #[serde(default)]
    pub scene: bool,
    #[serde(default)]
    pub dead: bool,
    /// [`flags`] bits.
    #[serde(default)]
    pub flags: u16,
    /// The weapon in hand (a 32-bit hash; 0 unknown).
    #[serde(default)]
    pub weapon: u32,
    /// The point aimed at, while aiming or shooting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aim: Option<[f32; 3]>,
    /// Suppressor reported for the held weapon. Absent on stock protocol 8.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub suppressed: bool,
    /// Keep quiet events out of the loud replay path even for stock receivers.
    #[serde(default, skip_serializing_if = "is_zero8")]
    pub quiet_shots: u8,
    /// Audible shots fired since the previous state.
    #[serde(default)]
    pub shots: u8,
    /// Health and its most; 0 unread.
    #[serde(default)]
    pub health: i32,
    #[serde(default)]
    pub max_health: i32,
    /// Police stars.
    #[serde(default)]
    pub wanted: u8,
    /// Where their map's waypoint is, if they set one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waypoint: Option<[f32; 3]>,
    /// What the story has them doing: an [`activity`] value.
    #[serde(default)]
    pub activity: u8,
    /// Optional free-roam agreement. Absent on the original protocol 8.
    #[serde(default, skip_serializing_if = "is_zero16")]
    pub roam: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loot: Option<Loot>,
    /// Armour, 0 unread.
    #[serde(default)]
    pub armour: i32,
}

impl PlayerState {
    pub fn has(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }

    /// Every number is finite and within the map's plausible range.
    pub fn is_sane(&self) -> bool {
        let ok = |v: &[f32; 3], limit: f32| v.iter().all(|c| c.is_finite() && c.abs() < limit);
        ok(&self.pos, 100_000.0)
            && ok(&self.vel, 1_000.0)
            && self.heading.is_finite()
            && self.parked.is_none_or(|id| id != 0 && self.vehicle.is_none())
            && self.vehicle.as_ref().is_none_or(|v| {
                (!v.entering || ((-1..=14).contains(&v.seat) && !v.engine && !v.siren
                    && v.body.is_none() && v.doors == 0 && v.instance != 0))
                    && v.plate.as_deref().is_none_or(valid_plate) && (-1..=31).contains(&v.seat)
                    && ok(&v.pos, 100_000.0) && ok(&v.vel, 1_000.0) && ok(&v.rot, 100_000.0) && v.body.is_none_or(|b| b.is_finite() && (-0.5..=1.5).contains(&b))
            })
            && self.aim.as_ref().is_none_or(|a| ok(a, 100_000.0))
            && self.waypoint.as_ref().is_none_or(|w| ok(w, 100_000.0))
            && (-100_000..=100_000).contains(&self.health)
            && (0..=100_000).contains(&self.max_health)
            && self.wanted <= 10
            && self.loot.is_none_or(|l| l.valid())
    }
}

/// How the two players play together. The host chooses; a guest plays by
/// the host's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    /// Your shots and hits hurt the other player.
    pub friendly_fire: bool,
    /// Police stars are shared: if one of you is wanted, both are; one of
    /// you losing them loses them for both.
    pub shared_wanted: bool,
    /// A player about to die goes down instead, and the other can help
    /// them up.
    pub revive: bool,
    /// Money either of you makes is split between you.
    pub share_money: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Rules { friendly_fire: false, shared_wanted: true, revive: true, share_money: false }
    }
}

/// The host's time of day, weather and rules.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldState {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    /// The weather blend the host's game reports: from-key, to-key and how far
    /// between them (0 to 1). `None` when it could not be read.
    #[serde(default)]
    pub weather: Option<(u32, u32, f32)>,
    #[serde(default)]
    pub rules: Rules,
    /// The host's calendar date: day of month (1-31), month (0-11 as the
    /// game counts), year. `None` when it could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<(u8, u8, u16)>,
    /// Names the host's newest save (it changes whenever the host's game
    /// saves); `None` when the host has none to share. A guest following the
    /// host's save asks for it ([`Msg::SaveAsk`]) when this changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save: Option<u64>,
    /// The host's ambient population is wanted on the guest: the guest
    /// turns its own off near the host and shows the host's ([`Ent`]).
    #[serde(default)]
    pub crowd: bool,
    /// How hard it rains, 0 (dry) to 1. `None` when it could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rain: Option<f32>,
    /// Wind speed in metres a second. `None` when it could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<f32>,
    /// Where the wind blows to, in degrees (0 north, counter-clockwise, as
    /// headings). `None` when it could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind_dir: Option<f32>,
}

impl Default for WorldState {
    fn default() -> Self {
        WorldState {
            hour: 12,
            minute: 0,
            second: 0,
            weather: None,
            rules: Rules::default(),
            date: None,
            save: None,
            crowd: false,
            rain: None,
            wind: None,
            wind_dir: None,
        }
    }
}

impl WorldState {
    pub fn is_sane(&self) -> bool {
        self.hour < 24
            && self.minute < 60
            && self.second < 60
            && self
                .weather
                .is_none_or(|(_, _, f)| f.is_finite() && (0.0..=1.0).contains(&f))
            && self
                .date
                .is_none_or(|(d, mo, _)| (1..=31).contains(&d) && mo < 12)
            && self.rain.is_none_or(|r| r.is_finite() && (0.0..=1.0).contains(&r))
            && self.wind.is_none_or(|w| w.is_finite() && (0.0..=100.0).contains(&w))
            && self.wind_dir.is_none_or(|d| d.is_finite() && d.abs() <= 3600.0)
    }
}

/// What an [`Ent`] is.
pub mod ent {
    pub const PED: u8 = 0;
    pub const VEHICLE: u8 = 1;

    /// [`super::Ent::flags`] bits.
    pub const DEAD: u16 = 1;
    /// A ped of the story's (a mission entity), not of the street.
    pub const MISSION: u16 = 1 << 1;
    pub const RAGDOLL: u16 = 1 << 2;
    /// A ped in combat, or shooting.
    pub const COMBAT: u16 = 1 << 3;
    pub const SHOOTING: u16 = 1 << 4;
    /// A vehicle's engine runs.
    pub const ENGINE: u16 = 1 << 5;
    pub const SIREN: u16 = 1 << 6;
    /// A ped is the police (a cop's model or a police car's crew).
    pub const POLICE: u16 = 1 << 7;
    /// A vehicle with its doors locked.
    pub const LOCKED: u16 = 1 << 8;
    /// A vehicle's lights are on, and on full beam.
    pub const LIGHTS: u16 = 1 << 9;
    pub const HIGH_BEAMS: u16 = 1 << 10;
    /// A vehicle's indicators: left, right (both: hazard lights).
    pub const INDICATOR_LEFT: u16 = 1 << 11;
    pub const INDICATOR_RIGHT: u16 = 1 << 12;
    /// A vehicle's horn sounds.
    pub const HORN: u16 = 1 << 13;

    /// The highest number the host gives an entity: the numbers above are
    /// [`super::Ent::target`]'s players.
    pub const MAX_ID: u16 = 65_533;
    /// [`super::Ent::target`]: the host's own player.
    pub const TARGET_HOST: u16 = 65_535;
    /// [`super::Ent::target`]: the guest (on the host, the guest's stand-in).
    pub const TARGET_GUEST: u16 = 65_534;

    /// [`super::Ent::task`]: what a ped is busy with, so the guest's copy
    /// can be set doing the same. Not bones or animations: a coarse kind.
    pub mod task {
        /// Nothing worth copying (walking, standing, driving).
        pub const NONE: u8 = 0;
        /// A scenario: leaning, smoking, drinking, using a bench.
        pub const SCENARIO: u8 = 1;
        pub const SITTING: u8 = 2;
        /// On a mobile phone.
        pub const PHONE: u8 = 3;
        pub const COWER: u8 = 4;
        pub const COVER: u8 = 5;
        pub const FLEE: u8 = 6;
        pub const HANDS_UP: u8 = 7;
        /// The highest task value taken.
        pub const MAX: u8 = 7;
    }
}

/// One of the host's peds or vehicles, as the host's game has it now. The
/// guest draws a copy of each ([`Msg::Ents`]) and keeps it where the host
/// says. Short field names: dozens go in each packet.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Ent {
    /// The host's number for it, kept while it lives (never 0).
    #[serde(rename = "i")]
    pub id: u16,
    /// An [`ent`] kind.
    #[serde(rename = "k")]
    pub kind: u8,
    /// 64-bit model hash.
    #[serde(rename = "m")]
    pub model: u64,
    #[serde(rename = "p")]
    pub pos: [f32; 3],
    /// Pitch, roll, yaw in degrees (a ped's heading is the yaw).
    #[serde(rename = "r")]
    pub rot: [f32; 3],
    /// Metres a second, world axes.
    #[serde(rename = "v")]
    pub vel: [f32; 3],
    /// A ped's health (0 unread); a vehicle's body, 0 to 1000.
    #[serde(rename = "h", default)]
    pub health: i32,
    /// [`ent`] flag bits.
    #[serde(rename = "f", default)]
    pub flags: u16,
    /// For a ped in a vehicle: the vehicle's id.
    #[serde(rename = "c", default, skip_serializing_if = "Option::is_none")]
    pub car: Option<u16>,
    /// And its seat (-1 the driver's).
    #[serde(rename = "s", default)]
    pub seat: i8,
    /// A ped's weapon in hand (0 none or unknown).
    #[serde(rename = "w", default, skip_serializing_if = "is_zero")]
    pub weapon: u32,
    /// The point a ped aims or shoots at, while it does.
    #[serde(rename = "a", default, skip_serializing_if = "Option::is_none")]
    pub aim: Option<[f32; 3]>,
    /// Who a ped aims or shoots at: another entity's id,
    /// [`ent::TARGET_HOST`], [`ent::TARGET_GUEST`], or 0 (none, or only the
    /// point in `aim` is known).
    #[serde(rename = "t", default, skip_serializing_if = "is_zero16")]
    pub target: u16,
    /// A vehicle's open doors, one bit each: front left, front right, rear
    /// left, rear right, bonnet, boot (bit 0 to 5).
    #[serde(rename = "d", default, skip_serializing_if = "is_zero8")]
    pub doors: u8,
    /// A vehicle's burst tyres, one bit per wheel (the game's wheel index).
    #[serde(rename = "y", default, skip_serializing_if = "is_zero8")]
    pub tyres: u8,
    /// A vehicle's smashed windows, one bit per window (the game's index).
    #[serde(rename = "n", default, skip_serializing_if = "is_zero8")]
    pub windows: u8,
    /// What a ped is busy with: an [`ent::task`] value.
    #[serde(rename = "q", default, skip_serializing_if = "is_zero8")]
    pub task: u8,
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

fn is_zero16(v: &u16) -> bool {
    *v == 0
}

fn is_zero8(v: &u8) -> bool {
    *v == 0
}

/// Two decimals are plenty for a place or a speed, and shorter on the wire.
pub fn round2(v: [f32; 3]) -> [f32; 3] {
    v.map(|c| (c * 100.0).round() / 100.0)
}

impl Ent {
    pub fn has(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }

    pub fn is_sane(&self) -> bool {
        let ok = |v: &[f32; 3], limit: f32| v.iter().all(|c| c.is_finite() && c.abs() < limit);
        self.id != 0
            && self.id <= ent::MAX_ID
            && self.kind <= ent::VEHICLE
            && self.model != 0
            && ok(&self.pos, 100_000.0)
            && ok(&self.rot, 100_000.0)
            && ok(&self.vel, 1_000.0)
            && (-100_000..=100_000).contains(&self.health)
            && self.car.is_none_or(|c| c != 0 && c != self.id && c <= ent::MAX_ID)
            && (-1..16).contains(&self.seat)
            && self.aim.as_ref().is_none_or(|a| ok(a, 100_000.0))
            && self.target != self.id
            && self.doors < 1 << 6
            && self.task <= ent::task::MAX
    }
}

/// What a [`Prop`] is, and its flags.
pub mod prop {
    /// A loose object: a box, a barrier, a bin.
    pub const PROP: u8 = 0;
    /// Something a player picks up (a weapon, ammo, health, money).
    pub const PICKUP: u8 = 1;

    /// [`super::Prop::flags`] bits: it is broken (smashed, knocked down).
    pub const BROKEN: u8 = 1;
    /// It was here and is not now (a pickup someone took): the guest hides
    /// its own.
    pub const GONE: u8 = 1 << 1;
    pub const HOST_LOCK: u8 = 1 << 2;
}

/// One of the host's objects or pickups near the players. The guest draws a
/// copy of each ([`Msg::Props`]) where the host has it; a pickup the guest
/// walks into is reported ([`Msg::Collect`]) and the host decides. Kept
/// apart from [`Ent`] (and its own message) so the crowd's rules stay as
/// they are: objects are few, mostly still, and sent less often.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Prop {
    /// The host's number for it, kept while it lasts (never 0).
    #[serde(rename = "i")]
    pub id: u16,
    /// A [`prop`] kind.
    #[serde(rename = "k")]
    pub kind: u8,
    /// 64-bit model hash.
    #[serde(rename = "m")]
    pub model: u64,
    #[serde(rename = "p")]
    pub pos: [f32; 3],
    /// Pitch, roll, yaw in degrees.
    #[serde(rename = "r")]
    pub rot: [f32; 3],
    /// [`prop`] flag bits.
    #[serde(rename = "f", default)]
    pub flags: u8,
    /// Where the host first saw it, when it has moved since: the guest's
    /// own one is likely still there.
    #[serde(rename = "o", default, skip_serializing_if = "Option::is_none")]
    pub from: Option<[f32; 3]>,
}

impl Prop {
    pub fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    pub fn is_sane(&self) -> bool {
        let ok = |v: &[f32; 3], limit: f32| v.iter().all(|c| c.is_finite() && c.abs() < limit);
        self.id != 0
            && self.kind <= prop::PICKUP
            && self.model != 0
            && ok(&self.pos, 100_000.0)
            && ok(&self.rot, 100_000.0)
            && self.from.as_ref().is_none_or(|o| ok(o, 100_000.0))
    }
}

/// The most props one [`Msg::Props`] round may carry in all.
pub const MAX_PROPS: usize = 64;

/// An explosion on the host's game ([`Msg::Boom`]), made again on the
/// guest's with the same type and size. Only seen and felt there: the host's
/// game decides who it hurts.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Boom {
    pub pos: [f32; 3],
    /// The game's explosion type (0 a grenade, as GTA numbers them); -1
    /// unknown.
    pub kind: i32,
    /// How big, 1 the game's own size.
    pub scale: f32,
}

/// The highest explosion type taken; anything above is someone's bug.
pub const MAX_BOOM_KIND: i32 = 255;

impl Boom {
    pub fn is_sane(&self) -> bool {
        self.pos.iter().all(|c| c.is_finite() && c.abs() < 100_000.0)
            && (-1..=MAX_BOOM_KIND).contains(&self.kind)
            && self.scale.is_finite()
            && (0.0..=10.0).contains(&self.scale)
    }
}

/// What a [`Hazard`] is.
pub mod hazard {
    /// A fire burning on the ground or on something.
    pub const FIRE: u8 = 0;
    /// Something thrown or fired that is still flying: a grenade, a rocket,
    /// a molotov.
    pub const PROJECTILE: u8 = 1;
}

/// A fire or a flying projectile in the host's game near the players
/// ([`Msg::Hazards`]), or one the guest's game made that the host should
/// make for real ([`Msg::HazardAsk`]). Short field names: several go in
/// each packet.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Hazard {
    /// The host's number for it, kept while it lasts (never 0). In a
    /// [`Msg::HazardAsk`] the guest's own number.
    #[serde(rename = "i")]
    pub id: u16,
    /// A [`hazard`] kind.
    #[serde(rename = "k")]
    pub kind: u8,
    #[serde(rename = "p")]
    pub pos: [f32; 3],
    /// Metres a second (a projectile's flight; 0 for a fire).
    #[serde(rename = "v", default)]
    pub vel: [f32; 3],
    /// How big: a fire's spread as the game counts it, 1 a projectile.
    #[serde(rename = "s", default)]
    pub scale: f32,
    /// A projectile's weapon hash (0 unknown); 0 for a fire.
    #[serde(rename = "w", default, skip_serializing_if = "is_zero")]
    pub weapon: u32,
}

/// The most hazards one [`Msg::Hazards`] round may carry in all.
pub const MAX_HAZARDS: usize = 32;

impl Hazard {
    pub fn is_sane(&self) -> bool {
        let ok = |v: &[f32; 3], limit: f32| v.iter().all(|c| c.is_finite() && c.abs() < limit);
        self.id != 0
            && self.kind <= hazard::PROJECTILE
            && ok(&self.pos, 100_000.0)
            && ok(&self.vel, 1_000.0)
            && self.scale.is_finite()
            && (0.0..=50.0).contains(&self.scale)
    }
}

/// [`Door::state`] bits.
pub mod door {
    /// Locked shut.
    pub const LOCKED: u8 = 1;
    /// Open (its `open` ratio says how far).
    pub const OPEN: u8 = 1 << 1;
}

/// A door or gate of the map near the players, as the host's game has it
/// ([`Msg::Doors`]). Both games have the same doors, so it is named by its
/// model and where it stands; the guest finds its own and sets it the same.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Door {
    /// 64-bit model hash.
    #[serde(rename = "m")]
    pub model: u64,
    /// Where it stands (its hinge, or the place the game names it by).
    #[serde(rename = "p")]
    pub pos: [f32; 3],
    /// [`door`] bits.
    #[serde(rename = "s", default)]
    pub state: u8,
    /// How far open, -1 to 1 (the game's open ratio; 0 shut).
    #[serde(rename = "o", default)]
    pub open: f32,
}

/// The most doors one [`Msg::Doors`] round may carry in all.
pub const MAX_DOORS: usize = 32;

impl Door {
    pub fn is_sane(&self) -> bool {
        self.model != 0
            && self.pos.iter().all(|c| c.is_finite() && c.abs() < 100_000.0)
            && self.state <= (door::LOCKED | door::OPEN)
            && self.open.is_finite()
            && (-1.0..=1.0).contains(&self.open)
    }
}

/// The most entities one [`Msg::Ents`] round may carry in all.
pub const MAX_ENTS: usize = 128;
/// The most script hashes one [`Msg::Scripts`] message carries.
pub const SCRIPTS_PER_MSG: usize = 80;
/// The most script hashes a round may add up to.
pub const MAX_SCRIPTS: usize = 2048;

/// A save the host offers ([`Msg::SaveOffer`]): one save container, its
/// files sent one after the other as a single run of bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SaveOffer {
    /// Names this transfer.
    pub id: u32,
    /// The container's folder, as the host's game named it
    /// (`SARC0015~f3ad35e1a05a7da0`).
    pub name: String,
    /// The container's version (its `v230` folder: 230).
    pub version: u32,
    /// Each file of the version folder and its size, in the order sent.
    pub files: Vec<(String, u32)>,
    /// [`crc32`] of all the bytes.
    pub crc: u32,
    /// [`WorldState::save`] for this save.
    pub stamp: u64,
}

/// The most bytes one save may have in all.
pub const MAX_SAVE: u32 = 16 * 1024 * 1024;
/// Bytes of a save in one [`Msg::SaveChunk`] (base64 makes them 1024).
pub const SAVE_CHUNK: usize = 768;
/// Bytes of a log in one [`Msg::LogPart`], and the most sent at once.
pub const LOG_CHUNK: usize = 768;
pub const MAX_LOG: usize = 256 * 1024;
/// The longest log name sent.
pub const MAX_LOG_NAME: usize = 64;
/// The longest save container or file name kept.
pub const MAX_SAVE_NAME: usize = 64;

impl SaveOffer {
    /// Names only of letters, digits, `~`, `_`, `-` and `.` (no path), at
    /// most 16 files, and sizes that add up to at most [`MAX_SAVE`].
    pub fn is_sane(&self) -> bool {
        let name_ok = |n: &str| {
            !n.is_empty()
                && n.len() <= MAX_SAVE_NAME
                && n != "."
                && n != ".."
                && n.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '~' | '_' | '-' | '.'))
        };
        let total: u64 = self.files.iter().map(|(_, s)| u64::from(*s)).sum();
        name_ok(&self.name)
            && !self.files.is_empty()
            && self.files.len() <= 16
            && self.files.iter().all(|(n, _)| name_ok(n))
            && total <= u64::from(MAX_SAVE)
            // It must go in one packet.
            && encode(&Msg::SaveOffer { offer: self.clone() }).len() <= MAX_PACKET
    }

    pub fn total(&self) -> u32 {
        self.files.iter().map(|(_, s)| *s).sum()
    }
}

/// CRC-32 (IEEE), to check a save arrived whole.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc = (crc >> 8) ^ CRC_TABLE[((crc ^ u32::from(b)) & 0xff) as usize];
    }
    !crc
}

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xedb8_8320
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64, with padding.
pub fn b64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `None` for anything that is not standard padded base64.
pub fn b64_decode(text: &str) -> Option<Vec<u8>> {
    let t = text.as_bytes();
    if !t.len().is_multiple_of(4) {
        return None;
    }
    let val = |c: u8| B64.iter().position(|&x| x == c).map(|p| p as u32);
    let mut out = Vec::with_capacity(t.len() / 4 * 3);
    for (i, q) in t.chunks(4).enumerate() {
        let last = i + 1 == t.len() / 4;
        let pad = q.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for &c in &q[..4 - pad] {
            n = n << 6 | val(c)?;
        }
        n <<= 6 * pad as u32;
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    Some(out)
}

/// A nearby object transition. Local handles never cross the link.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Site {
    pub model: u64,
    pub pos: [f32; 3],
    pub flags: u8,
}

impl Site {
    pub const BROKEN: u8 = 1;
    pub const EMPTY: u8 = 2;

    pub fn valid(&self) -> bool {
        self.model != 0 && (1..=3).contains(&self.flags)
            && self.pos.iter().all(|v| v.is_finite() && v.abs() <= 100_000.0)
    }
}

pub fn valid_plate(s: &str) -> bool {
    (1..=8).contains(&s.len()) && !s.trim().is_empty()
        && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b' ')
}

/// Body-specific 12-byte clothing keys or little-endian catalogue part IDs.
/// Both lists fit in one datagram, including base64 and the JSON envelope.
pub fn valid_style(model: u64, vehicle: Option<u32>, bytes: &[u8]) -> bool {
    if model == 0 || vehicle == Some(0) || bytes.is_empty() || bytes.len() > 768 {
        return false;
    }
    let width = if vehicle.is_some() { 4 } else { 12 };
    bytes.len().is_multiple_of(width) && bytes.chunks_exact(width).enumerate().all(|(i, key)| {
        key[..4] != [0; 4] && (width == 4 || key[11] == 0xff)
            && !bytes[..i * width].chunks_exact(width).any(|prior| prior[..4] == key[..4])
    })
}

/// Advisory data only. No addresses, paths, names, free text or session secrets.
/// None for runtime means Larp. ViceHook reports its packed version and game build.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compatibility {
    /// Optional protocol 11 diagnostic. Absent on older peers and other loaders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wingvin_abi: Option<u32>,
    /// Native VODKA host, absent on legacy protocol 11 clients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vodka_build: Option<u32>,
    pub runtime: Option<(u32, u32)>,
    pub outfits: bool,
    pub parts: bool,
    pub plates: bool,
    pub objects: bool,
    pub doors: bool,
    pub world: bool,
    pub air: bool,
    pub explosions: bool,
    pub hazards: bool,
}

/// Everything sent over the link.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    Combat { id: u32, session: u64, data: combat::Combat },
    /// Guest to host, repeated until answered.
    Hello {
        protocol: u32,
        name: String,
        role: Option<Role>,
        code: String,
        /// The sender's mod version and build, to name both when they differ.
        #[serde(default)]
        version: String,
    },
    /// Host to guest: you are in. `session` names this session in both
    /// players' logs.
    Welcome {
        name: String,
        role: Option<Role>,
        session: u64,
        #[serde(default)]
        version: String,
    },
    /// Host to guest: you are not, and why.
    Reject { reason: String },
    /// Either way, about 20 a second. Carries the sender's role so a change
    /// reaches the other side without a separate message.
    State { seq: u32, role: Option<Role>, state: PlayerState },
    /// Host to guest, once a second.
    World { world: WorldState },
    /// Either way, once a second, so a game on a loading screen is not
    /// taken for gone. `wall` is the sender's clock (Unix ms).
    Ping { id: u32, wall: u64 },
    /// The answer to a ping, with the answerer's clock: the round trip and
    /// how far apart the two PCs' clocks are, for lining up the two logs.
    Pong {
        id: u32,
        wall: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compatibility: Option<Compatibility>,
    },
    /// A player marked a moment (a bug seen): it goes in both logs.
    Mark { id: u32, note: String },
    /// With friendly fire: the sender's player hurt the receiver's stand-in
    /// by `amount` health, with `weapon`. Applied where the victim plays.
    Hit { id: u32, amount: i32, weapon: u32 },
    /// Host-observed damage to the guest replica. Echo the guest snapshot
    /// so packets from before a respawn or long stall can be discarded.
    NpcHit { id: u32, attacker: u16, amount: i32, snapshot: u32 },
    /// The sender helped the receiver, who is down, back up.
    Revive { id: u32 },
    /// The sender made money and gives the receiver `amount` of it.
    Payout { id: u32, amount: i32 },
    /// The sender asks the receiver something they must agree to; the
    /// answer is an [`Msg::Answer`] naming `id`.
    Ask { id: u32, ask: Ask },
    /// The answer to the [`Msg::Ask`] numbered `to`.
    Answer { id: u32, to: u32, yes: bool },
    /// A ping on the map or a quick line.
    Signal { id: u32, signal: Signal },
    /// The sender gives the receiver something.
    Give { id: u32, gift: Gift },
    /// The field test (see [`Test`]).
    Test { id: u32, test: Test },
    /// Host to guest, about 10 rounds a second: some of the host's peds and
    /// vehicles near either player. One round (`round`) may take several
    /// messages; an entity missing from rounds for a while is gone.
    Ents { round: u32, ents: Vec<Ent> },
    /// Guest to host: this player hurt the copy of the host's entity `ent`
    /// by `amount` with `weapon`. The host applies it to the real one.
    Impact {
        id: u32,
        ent: u16,
        amount: i32,
        weapon: u32,
    },
    /// Host to guest every few seconds: the script hashes the host's game
    /// runs, in `parts` parts; the round counts only once all have come.
    Scripts {
        round: u32,
        part: u16,
        parts: u16,
        hashes: Vec<u32>,
    },
    /// Guest to host: send me your newest save ([`Msg::SaveOffer`] answers).
    SaveAsk { id: u32 },
    /// Host to guest: a save on its way.
    SaveOffer { offer: SaveOffer },
    /// Guest to host: send save `id` from byte `at` on (repeated until the
    /// bytes come).
    SaveWant { id: u32, at: u32 },
    /// Host to guest: bytes of save `id` from `at`, base64.
    SaveChunk { id: u32, at: u32, data: String },
    /// Guest to host: save `id` arrived whole and checked (`ok`), or not.
    SaveDone { id: u32, ok: bool },
    /// Host to guest: the host's game started mission script `script`,
    /// named `name` in the host's mission list ("" when it has no name),
    /// at `wall` on the host's clock (Unix ms). Sent again when a guest
    /// joins in the middle of one.
    MissionStart {
        id: u32,
        script: u32,
        #[serde(default)]
        name: String,
        wall: u64,
    },
    /// Host to guest: mission script `script` ended, as best the host can
    /// tell (`outcome`), and why it thinks so.
    MissionEnd {
        id: u32,
        script: u32,
        outcome: Outcome,
        #[serde(default)]
        reason: String,
    },
    /// Host to guest about once a second while a mission runs: the mission
    /// entities among the host's [`Msg::Ents`] that have a blip on the
    /// host's map. The whole list each time: an entity left out has none.
    MissionBlips { round: u32, blips: Vec<MissionBlip> },
    /// Either way: part `part` of `parts` of a log file `name` this player
    /// chose to send (`id` new for each sending), base64.
    LogPart { id: u32, part: u16, parts: u16, name: String, data: String },
    /// Host to guest, a few rounds a second: the host's objects and pickups
    /// near either player. One round may take several messages; a prop
    /// missing from rounds for a while is gone.
    Props { round: u32, props: Vec<Prop> },
    /// Host to guest: an explosion went off in the host's game.
    Boom { id: u32, boom: Boom },
    /// Guest to host: this player walked into the copy of pickup `prop`.
    /// The host decides whether it is collected.
    Collect { id: u32, prop: u16 },
    Site { id: u32, change: Site },
    Style { id: u32, model: u64, vehicle: Option<u32>, data: String },
    Roster { id: u32, round: u32, ids: Vec<u16> },
    Refresh {
        id: u32,
        /// Zero keeps the original guest-only roster request. Snapshot hints
        /// can ask either side to republish appearance (1) or world data (2).
        #[serde(default, skip_serializing_if = "is_zero8")]
        scope: u8,
    },
    /// Guest to host: an explosion went off in the guest's game that the
    /// guest caused (its grenade, its shot at a car's tank). The host makes
    /// it for real, so its game decides who it hurts, and does not send it
    /// back as a [`Msg::Boom`].
    BoomAsk { id: u32, boom: Boom },
    /// Host to guest, a few rounds a second: the fires and flying
    /// projectiles near either player. One round may take several messages;
    /// a hazard missing from rounds for a while is gone.
    Hazards { round: u32, hazards: Vec<Hazard> },
    /// Guest to host: a fire the guest's game started (its molotov, a
    /// burning car of its own): the host starts it for real.
    HazardAsk { id: u32, hazard: Hazard },
    /// Host to guest, about once a second and on a change: the state of the
    /// doors and gates near either player that are not as the map has them
    /// (locked, open or explicitly unlocked). Omission releases control.
    /// Guest to host only, one zero-state entry proposes an unlock for that round.
    Doors { round: u32, doors: Vec<Door> },
    /// Hole punching: sent to the other side's address before the link is
    /// up, so each router lets the other's packets in. Ignored on arrival.
    Punch,
    /// Leaving on purpose.
    Bye,
}

pub fn encode(msg: &Msg) -> Vec<u8> {
    serde_json::to_vec(msg).unwrap_or_default()
}

/// `None` for anything that is not one well-formed message.
pub fn decode(bytes: &[u8]) -> Option<Msg> {
    if bytes.len() > MAX_PACKET {
        return None;
    }
    serde_json::from_slice(bytes).ok()
}

/// A display name fit to show: printable, trimmed, at most [`MAX_NAME`]
/// characters, `Player` if nothing is left.
pub fn clean_name(raw: &str) -> String {
    let name: String = raw.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    let name = name.trim();
    if name.is_empty() { "Player".to_owned() } else { name.to_owned() }
}

/// A session code as compared: trimmed, at most [`MAX_CODE`] characters.
pub fn clean_code(raw: &str) -> String {
    raw.trim().chars().filter(|c| !c.is_control()).take(MAX_CODE).collect()
}

/// This PC's clock, in milliseconds since 1970 (UTC).
pub fn wall_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// A version string fit to send and show.
pub fn clean_version(raw: &str) -> String {
    raw.trim().chars().filter(|c| !c.is_control()).take(MAX_VERSION).collect()
}

/// A bug-marker note fit to send: printable, at most [`MAX_NOTE`] characters.
pub fn clean_note(raw: &str) -> String {
    raw.trim().chars().filter(|c| !c.is_control()).take(MAX_NOTE).collect()
}

/// The most one payout may be: more is someone's bug.
pub const MAX_PAYOUT: i32 = 10_000_000;
/// The most health one hit may take.
pub const MAX_HIT: i32 = 10_000;

/// Whether sequence number `a` comes after `b`, allowing for wrap-around.
pub fn newer(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatibility_is_optional_in_both_directions() {
        #[derive(Deserialize)]
        #[serde(tag = "t", rename_all = "snake_case")]
        enum Old { Pong { id: u32, wall: u64 } }
        let old = br#"{"t":"pong","id":3,"wall":4}"#;
        assert_eq!(decode(old), Some(Msg::Pong { id: 3, wall: 4, compatibility: None }));
        let info = Compatibility { runtime: Some((u32::MAX, u32::MAX)), ..Default::default() };
        let msg = Msg::Pong { id: 3, wall: 4, compatibility: Some(info) };
        let bytes = encode(&msg);
        assert!(bytes.len() < MAX_PACKET);
        assert_eq!(decode(&bytes), Some(msg));
        assert!(matches!(serde_json::from_slice::<Old>(&bytes), Ok(Old::Pong { id: 3, wall: 4 })));
    }

    #[test]
    fn wingvin_diagnostics_are_optional_on_protocol_11() {
        let mut info = Compatibility::default();
        let bytes = serde_json::to_vec(&info).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("wingvin_abi"));
        assert_eq!(serde_json::from_slice::<Compatibility>(&bytes).unwrap(), info);
        info.wingvin_abi = Some(1);
        let msg = Msg::Pong { id: 4, wall: 5, compatibility: Some(info) };
        assert_eq!(decode(&encode(&msg)), Some(msg));
    }

    #[test]
    fn messages_survive_the_wire() {
        let state = PlayerState {
            pos: [1.0, 2.0, 3.0],
            vel: [0.5, 0.0, 0.0],
            heading: 90.0,
            model: 0xfbf1_dae4_1545_b75d,
            parked: None,
            vehicle: Some(Vehicle { instance: u32::MAX, plate: Some("ABC  123".into()), model: 0x3d45_e1e6_9ec0_9232, seat: -1, doors: 0b101, engine: true, body: Some(0.75), siren: true, ..Default::default() }),
            scene: false,
            dead: false,
            flags: flags::RUNNING | flags::AIMING,
            weapon: 0x362c_337e,
            aim: Some([10.0, 20.0, 3.0]),
            shots: 2,
            suppressed: true,
            quiet_shots: 1,
            health: 150,
            max_health: 200,
            wanted: 3,
            waypoint: Some([-1000.5, 2000.25, 30.0]),
            activity: activity::MISSION,
            roam: 7,
            loot: Some(Loot { token: 1, bags: 2, value: 3000, ..Default::default() }),
            armour: 50,
        };
        for msg in [
            Msg::Hello {
                protocol: PROTOCOL,
                name: "A".into(),
                role: Some(Role::Jason),
                code: "x".into(),
                version: "0.2.0+1765000000".into(),
            },
            Msg::Welcome {
                name: "B".into(),
                role: None,
                session: u64::MAX,
                version: "0.2.0".into(),
            },
            Msg::Reject {
                reason: "no".into(),
            },
            Msg::State {
                seq: 7,
                role: Some(Role::Lucia),
                state,
            },
            Msg::World {
                world: WorldState {
                    hour: 23,
                    minute: 59,
                    second: 1,
                    weather: Some((1, 2, 0.5)),
                    rules: Rules {
                        friendly_fire: true,
                        ..Rules::default()
                    },
                    date: Some((31, 11, 2026)),
                    save: Some(u64::MAX),
                    crowd: true,
                    rain: Some(0.75),
                    wind: Some(12.5),
                    wind_dir: Some(-270.25),
                },
            },
            Msg::Ping {
                id: 3,
                wall: 1_765_000_000_000,
            },
            Msg::Pong {
                compatibility: None,
                id: 3,
                wall: 1_765_000_000_123,
            },
            Msg::Mark {
                id: 1,
                note: "x".repeat(MAX_NOTE),
            },
            Msg::Hit {
                id: 4,
                amount: 25,
                weapon: 0x362c_337e,
            },
            Msg::Revive { id: 5 },
            Msg::Payout {
                id: 6,
                amount: 1500,
            },
            Msg::Ask {
                id: 7,
                ask: Ask::BringYou {
                    pos: [1.0, 2.0, 3.0],
                },
            },
            Msg::Ask {
                id: 8,
                ask: Ask::TakeWheel,
            },
            Msg::Answer {
                id: 9,
                to: 7,
                yes: true,
            },
            Msg::Signal {
                id: 10,
                signal: Signal::Spot {
                    pos: [-1000.0, 2000.0, 30.5],
                },
            },
            Msg::Signal {
                id: 11,
                signal: Signal::Line { line: 2 },
            },
            Msg::Give {
                id: 12,
                gift: Gift::Health { amount: 50 },
            },
            Msg::Give {
                id: 13,
                gift: Gift::Weapon {
                    weapon: 0x362c_337e,
                    ammo: 60,
                },
            },
            Msg::Test {
                id: 14,
                test: Test::Start { steps: 16 },
            },
            Msg::Test {
                id: 15,
                test: Test::Result {
                    n: 3,
                    check: "stand-in moved".into(),
                    outcome: 1,
                    note: "2.1 m of 10".into(),
                },
            },
            Msg::Ents {
                round: 9,
                ents: vec![
                    busy_ent(1),
                    Ent {
                        id: 2,
                        kind: ent::VEHICLE,
                        model: 5,
                        ..Ent::default()
                    },
                ],
            },
            Msg::Impact {
                id: 16,
                ent: 7,
                amount: 40,
                weapon: 0x362c_337e,
            },
            Msg::Scripts {
                round: 3,
                part: 25,
                parts: 26,
                hashes: vec![u32::MAX; SCRIPTS_PER_MSG],
            },
            Msg::SaveAsk { id: 17 },
            Msg::SaveOffer {
                offer: test_offer(),
            },
            Msg::SaveWant {
                id: 18,
                at: 1_000_000,
            },
            Msg::SaveChunk {
                id: 18,
                at: 768,
                data: b64_encode(&[0xff; SAVE_CHUNK]),
            },
            Msg::SaveDone { id: 18, ok: true },
            Msg::MissionStart { id: 19, script: u32::MAX, name: "\u{e9}".repeat(MAX_MISSION_NAME), wall: u64::MAX },
            Msg::MissionEnd { id: 20, script: u32::MAX, outcome: Outcome::Failed, reason: "\u{e9}".repeat(MAX_MISSION_REASON) },
            Msg::MissionEnd { id: 21, script: 1, outcome: Outcome::Passed, reason: String::new() },
            Msg::MissionBlips { round: u32::MAX, blips: vec![MissionBlip { ent: u16::MAX, sprite: u32::MAX }; MAX_MISSION_BLIPS] },
            Msg::LogPart { id: 4, part: 341, parts: 342, name: "coop-20261217-142648.log".into(), data: b64_encode(&[b'x'; LOG_CHUNK]) },
            Msg::Props { round: 3, props: vec![busy_prop(1), Prop { id: 2, kind: prop::PROP, model: 9, ..Prop::default() }] },
            Msg::Boom { id: 19, boom: Boom { pos: [-1000.5, 2000.25, 30.0], kind: 7, scale: 1.5 } },
            Msg::Collect { id: 20, prop: 65_535 },
            Msg::BoomAsk { id: 21, boom: Boom { pos: [1.0, 2.0, 3.0], kind: 2, scale: 1.0 } },
            Msg::Hazards { round: 4, hazards: vec![Hazard { id: 1, kind: hazard::FIRE, pos: [1.0, 2.0, 3.0], scale: 3.0, ..Hazard::default() }, Hazard { id: 2, kind: hazard::PROJECTILE, pos: [4.0, 5.0, 6.0], vel: [10.0, 0.0, 2.5], scale: 1.0, weapon: u32::MAX }] },
            Msg::HazardAsk { id: 22, hazard: Hazard { id: 9, kind: hazard::FIRE, pos: [1.0, 2.0, 3.0], scale: 1.0, ..Hazard::default() } },
            Msg::Doors { round: 5, doors: vec![Door { model: u64::MAX, pos: [-1.5, 2.5, 3.0], state: door::LOCKED | door::OPEN, open: -0.75 }] },
            Msg::Punch,
            Msg::Bye,
        ] {
            let bytes = encode(&msg);
            assert!(bytes.len() <= MAX_PACKET, "{msg:?} is too big");
            assert_eq!(decode(&bytes), Some(msg));
        }
    }

    /// An entity with every field long, for size checks.
    fn busy_ent(id: u16) -> Ent {
        Ent {
            id,
            kind: ent::PED,
            model: u64::MAX - 1,
            pos: round2([-12_345.68, 23_456.79, -123.456]),
            rot: round2([-179.99, 179.99, 359.99]),
            vel: round2([-99.99, 99.99, -9.99]),
            health: 10_000,
            flags: u16::MAX,
            car: Some(ent::MAX_ID),
            seat: 15,
            weapon: u32::MAX,
            aim: Some(round2([-12_345.68, 23_456.79, -123.456])),
            target: ent::TARGET_GUEST,
            doors: 0b11_1111,
            tyres: u8::MAX,
            windows: u8::MAX,
            task: ent::task::MAX,
        }
    }

    /// A prop with every field long, for size checks.
    fn busy_prop(id: u16) -> Prop {
        Prop {
            id,
            kind: prop::PICKUP,
            model: u64::MAX - 1,
            pos: round2([-12_345.68, 23_456.79, -123.456]),
            rot: round2([-179.99, 179.99, 359.99]),
            flags: u8::MAX,
            from: Some(round2([-12_345.68, 23_456.79, -123.456])),
        }
    }

    #[test]
    fn eight_busy_props_fit_in_one_packet() {
        let msg = Msg::Props { round: u32::MAX, props: (1..=8).map(busy_prop).collect() };
        let len = encode(&msg).len();
        assert!(len <= MAX_PACKET, "{len} bytes");
        assert!(busy_prop(1).is_sane());
    }

    #[test]
    fn insane_props_and_booms_are_caught() {
        assert!(!Prop { id: 0, ..busy_prop(1) }.is_sane());
        assert!(!Prop { kind: 2, ..busy_prop(1) }.is_sane());
        assert!(!Prop { model: 0, ..busy_prop(1) }.is_sane());
        assert!(!Prop { pos: [0.0, f32::NAN, 0.0], ..busy_prop(1) }.is_sane());
        assert!(!Prop { from: Some([0.0, 0.0, f32::INFINITY]), ..busy_prop(1) }.is_sane());
        let boom = Boom { pos: [1.0, 2.0, 3.0], kind: 2, scale: 1.0 };
        assert!(boom.is_sane());
        assert!(Boom { kind: -1, ..boom.clone() }.is_sane(), "unknown type");
        assert!(!Boom { kind: MAX_BOOM_KIND + 1, ..boom.clone() }.is_sane());
        assert!(!Boom { scale: f32::INFINITY, ..boom.clone() }.is_sane());
        assert!(!Boom { scale: 11.0, ..boom.clone() }.is_sane());
        assert!(!Boom { pos: [1e9, 0.0, 0.0], ..boom }.is_sane());
    }

    #[test]
    fn a_prop_without_flags_still_reads() {
        let old = br#"{"t":"props","round":1,"props":[{"i":4,"k":1,"m":77,"p":[1,2,3],"r":[0,0,90]}]}"#;
        let Some(Msg::Props { props, .. }) = decode(old) else { panic!() };
        assert_eq!((props[0].flags, props[0].from), (0, None));
        assert!(props[0].is_sane() && props[0].kind == prop::PICKUP);
    }

    #[test]
    fn melee_and_diving_are_their_own_bits() {
        let all = [
            flags::WALKING,
            flags::RUNNING,
            flags::SPRINTING,
            flags::JUMPING,
            flags::CLIMBING,
            flags::FALLING,
            flags::SWIMMING,
            flags::RAGDOLL,
            flags::AIMING,
            flags::SHOOTING,
            flags::RELOADING,
            flags::DOWNED,
            flags::SPECTATING,
            flags::MELEE,
            flags::DIVING,
        ];
        let mut seen = 0u16;
        for f in all {
            assert_eq!(f.count_ones(), 1);
            assert_eq!(seen & f, 0, "{f:#x} used twice");
            seen |= f;
        }
        let s = PlayerState { flags: flags::SWIMMING | flags::DIVING | flags::MELEE, ..Default::default() };
        let Some(Msg::State { state, .. }) = decode(&encode(&Msg::State { seq: 1, role: None, state: s.clone() })) else { panic!() };
        assert!(state.has(flags::DIVING) && state.has(flags::MELEE) && state == s);
    }

    fn test_offer() -> SaveOffer {
        SaveOffer {
            id: 18,
            name: "SARC0015~f3ad35e1a05a7da0".into(),
            version: 230,
            files: vec![
                ("0".into(), 369_568),
                ("1".into(), 296),
                ("manifest".into(), 62),
            ],
            crc: 0xdead_beef,
            stamp: u64::MAX,
        }
    }

    /// Worst case, every field long (an armed ped aiming, every vehicle bit
    /// set): four still fit. A street round is mostly far shorter ents, and
    /// `send_ents` splits by size anyway.
    #[test]
    fn four_busy_entities_fit_in_one_packet() {
        let msg = Msg::Ents {
            round: u32::MAX,
            ents: (1..=4).map(busy_ent).collect(),
        };
        let len = encode(&msg).len();
        assert!(len <= MAX_PACKET, "{len} bytes");
        assert!(busy_ent(1).is_sane());
    }

    #[test]
    fn insane_entities_and_offers_are_caught() {
        assert!(
            !Ent {
                id: 0,
                ..busy_ent(1)
            }
            .is_sane()
        );
        assert!(
            !Ent {
                pos: [f32::NAN, 0.0, 0.0],
                ..busy_ent(1)
            }
            .is_sane()
        );
        assert!(
            !Ent {
                kind: 9,
                ..busy_ent(1)
            }
            .is_sane()
        );
        assert!(
            !Ent {
                car: Some(1),
                ..busy_ent(1)
            }
            .is_sane(),
            "a ped in itself"
        );
        assert!(test_offer().is_sane());
        assert!(
            !SaveOffer {
                name: "..".into(),
                ..test_offer()
            }
            .is_sane()
        );
        assert!(
            !SaveOffer {
                name: "a/b".into(),
                ..test_offer()
            }
            .is_sane()
        );
        assert!(
            !SaveOffer {
                files: vec![("..\\x".into(), 1)],
                ..test_offer()
            }
            .is_sane()
        );
        assert!(
            !SaveOffer {
                files: vec![("0".into(), MAX_SAVE), ("1".into(), 1)],
                ..test_offer()
            }
            .is_sane()
        );
        assert!(
            !SaveOffer {
                files: vec![],
                ..test_offer()
            }
            .is_sane()
        );
        assert_eq!(test_offer().total(), 369_568 + 296 + 62);
        let worst = SaveOffer {
            name: "x".repeat(MAX_SAVE_NAME),
            files: (0..16).map(|i| (format!("{i:0>64}"), 1_000_000)).collect(),
            ..test_offer()
        };
        assert!(!worst.is_sane(), "too big for one packet");
    }

    #[test]
    fn base64_round_trips_and_refuses_junk() {
        for len in 0..10 {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            assert_eq!(b64_decode(&b64_encode(&bytes)).as_deref(), Some(&bytes[..]));
        }
        assert_eq!(b64_encode(b"Man"), "TWFu");
        assert_eq!(b64_encode(b"Ma"), "TWE=");
        assert_eq!(b64_encode(b"M"), "TQ==");
        assert_eq!(b64_decode("TQ=="), Some(b"M".to_vec()));
        assert_eq!(b64_decode("TQ="), None);
        assert_eq!(b64_decode("T!=="), None);
        assert_eq!(b64_decode("TQ==TWFu"), None, "padding only at the end");
        assert_eq!(b64_encode(&[0xff; SAVE_CHUNK]).len(), 1024);
    }

    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn a_world_date_must_be_a_date() {
        assert!(
            WorldState {
                date: Some((31, 11, 2026)),
                ..WorldState::default()
            }
            .is_sane()
        );
        assert!(
            !WorldState {
                date: Some((0, 1, 2026)),
                ..WorldState::default()
            }
            .is_sane()
        );
        assert!(
            !WorldState {
                date: Some((1, 12, 2026)),
                ..WorldState::default()
            }
            .is_sane()
        );
    }

    #[test]
    fn a_full_64_bit_model_hash_is_kept_exactly() {
        let state = PlayerState { model: u64::MAX - 1, ..Default::default() };
        let back = decode(&encode(&Msg::State { seq: 1, role: None, state })).unwrap();
        let Msg::State { state, .. } = back else { panic!() };
        assert_eq!(state.model, u64::MAX - 1);
    }

    #[test]
    fn junk_is_not_a_message() {
        assert_eq!(decode(b""), None);
        assert_eq!(decode(b"{\"t\":\"nope\"}"), None);
        assert_eq!(decode(&[0xff; 40]), None);
        assert_eq!(decode(&vec![b' '; MAX_PACKET + 1]), None);
    }

    #[test]
    fn roles_parse_and_pair() {
        assert_eq!(Role::parse(" LUCIA "), Some(Role::Lucia));
        assert_eq!(Role::parse("michael"), None);
        assert_eq!(Role::Jason.other(), Role::Lucia);
    }

    #[test]
    fn names_and_codes_are_cleaned() {
        assert_eq!(clean_name("  \u{7}  "), "Player");
        assert_eq!(clean_name("Ana\nBel"), "AnaBel");
        assert_eq!(clean_name(&"x".repeat(100)).len(), MAX_NAME);
        assert_eq!(clean_code(" abc "), "abc");
    }

    #[test]
    fn sequence_numbers_wrap() {
        assert!(newer(2, 1));
        assert!(!newer(1, 2));
        assert!(!newer(5, 5));
        assert!(newer(0, u32::MAX));
    }

    #[test]
    fn approach_carries_a_seat_but_never_driver_controls() {
        let mut state = PlayerState {
            vehicle: Some(Vehicle { model: 5, instance: 1, seat: -1, entering: true, ..Default::default() }),
            ..Default::default()
        };
        assert!(state.is_sane());
        let msg = Msg::State { seq: 9, role: Some(Role::Jason), state: state.clone() };
        assert_eq!(decode(&encode(&msg)), Some(msg));
        state.vehicle.as_mut().unwrap().engine = true;
        assert!(!state.is_sane());
        state.vehicle.as_mut().unwrap().engine = false;
        state.vehicle.as_mut().unwrap().seat = 15;
        assert!(!state.is_sane());
    }

    #[test]
    fn insane_states_are_caught() {
        for text in ["", "   ", "ABCD12345", "A\\B", "A\0B", "É"] {
            assert!(!valid_plate(text));
        }
        assert!(valid_plate("ABC  123"));
        assert!(PlayerState::default().is_sane());
        assert!(
            !PlayerState {
                pos: [f32::NAN, 0.0, 0.0],
                ..Default::default()
            }
            .is_sane()
        );
        assert!(
            !PlayerState {
                pos: [1e9, 0.0, 0.0],
                ..Default::default()
            }
            .is_sane()
        );
        assert!(
            !PlayerState {
                aim: Some([f32::INFINITY, 0.0, 0.0]),
                ..Default::default()
            }
            .is_sane()
        );
        assert!(
            !PlayerState {
                waypoint: Some([0.0, 1e9, 0.0]),
                ..Default::default()
            }
            .is_sane()
        );
        assert!(
            !PlayerState {
                wanted: 200,
                ..Default::default()
            }
            .is_sane()
        );
        assert!(
            !PlayerState {
                vehicle: Some(Vehicle {
                    body: Some(f32::NAN),
                    ..Default::default()
                }),
                ..Default::default()
            }
            .is_sane()
        );
        let w = |hour, weather| WorldState {
            hour,
            minute: 0,
            second: 0,
            weather,
            rules: Rules::default(),
            ..WorldState::default()
        };
        assert!(w(1, None).is_sane());
        assert!(!w(24, None).is_sane());
        assert!(!w(1, Some((1, 1, 2.0))).is_sane());
    }

    #[test]
    fn states_and_worlds_without_the_new_fields_still_read() {
        let old = br#"{"t":"state","seq":1,"role":"jason","state":{"pos":[1,2,3],"vel":[0,0,0],"heading":0,"model":5}}"#;
        let Some(Msg::State { state, .. }) = decode(old) else { panic!() };
        assert_eq!((state.suppressed, state.quiet_shots), (false, 0));
        assert_eq!(state.roam, 0);
        assert_eq!((state.flags, state.aim, state.waypoint, state.activity), (0, None, None, activity::FREE));
        let old_hello = br#"{"t":"hello","protocol":3,"name":"A","role":null,"code":""}"#;
        let Some(Msg::Hello { version, .. }) = decode(old_hello) else { panic!() };
        assert_eq!(version, "");
        let old_world = br#"{"t":"world","world":{"hour":1,"minute":2,"second":3}}"#;
        let Some(Msg::World { world }) = decode(old_world) else { panic!() };
        assert_eq!(world.rules, Rules::default());
    }
}
