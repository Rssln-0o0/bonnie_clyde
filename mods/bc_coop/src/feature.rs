//! The co-op features that sit beside the stand-in and the team rules, each
//! in its own module, all driven the same way from `lib.rs`:
//!
//! - [`Feature::step`] every frame while connected, with a [`Frame`] of
//!   what the mod knows; it may give back a line for the HUD.
//! - [`Feature::on_event`] for each link event (asks, answers, signals,
//!   gifts, joins and leaves) as it arrives.
//! - [`Feature::menu`] draws its part of the F1 menu; [`Feature::command`]
//!   takes its `mod coop ...` words. Both only *queue* what to do: the
//!   work happens in the next `step`, where the session and the player are
//!   at hand.
//! - [`Feature::idle`] every frame while not connected, and
//!   [`Feature::reset`] when the session ends or the partner leaves: undo
//!   anything left in the world (cameras, blips, frozen players).
//!
//! A feature calls natives itself (`m.call`), and lists them in
//! [`Feature::natives`] so they are checked against the game at load.

use coop_net::{Event, PartnerView, PlayerState, Rules, Session};
use larp_mod_api::menu::Ui;
use larp_mod_api::store::Store;
use larp_mod_api::{Guid, Mod};

use crate::Settings;
use crate::debug::dlog;

/// What a feature sees each frame while connected.
pub struct Frame<'a> {
    pub(crate) budget: &'a crate::budget::Budget,
    pub(crate) visual: Option<&'a PlayerState>,
    pub(crate) latch: &'a crate::sync::Latch,
    /// This player's ped, once in the world.
    pub me: Option<Guid>,
    /// This player's latest sample (up to 50 ms old).
    pub me_state: Option<&'a PlayerState>,
    pub session: &'a Session,
    pub partner: &'a PartnerView,
    /// The partner's latest state, once heard.
    pub them: Option<&'a PlayerState>,
    pub hosting: bool,
    /// This player is watching a cutscene or the screen is faded.
    pub local_scene: bool,
    /// Nearby, fresh states with neither player in a scene.
    pub effects: bool,
    /// The partner's stand-in, and the copy of their car, when there are.
    pub stand_in: Option<Guid>,
    pub their_car: Option<Guid>,
    pub copy_instance: Option<u32>,
    pub parked_car: Option<Guid>,
    pub sampled_car: Option<Guid>,
    pub styles: crate::customization::Channels,
    pub retaining_styles: bool,
    pub cars: bool,
    /// The story's own ped of the partner's character while the partner steers
    /// it, see companion.rs.
    pub companion: Option<Guid>,
    /// This player is down (see `team.rs`).
    pub downed: bool,
    /// The rules in play (the host's).
    #[allow(dead_code)]
    pub rules: Rules,
    /// The interact key went down this frame (also revive and ride: take it
    /// only for a prompt you are showing).
    pub interact: bool,
    pub input_owned: bool,
    pub settings: &'a Settings,
}

pub trait Feature {
    /// A short name, for the log and dumps.
    fn name(&self) -> &'static str;

    // The story guard polls Follow separately. Classic gameplay and save
    // exchange must stay out of the session menu and gameplay event loop.
    fn free_roam(&self) -> bool {
        !matches!(self.name(), "story" | "mission" | "savesync" | "follow" | "companion")
    }

    /// Each frame while connected. A line for the HUD, and whether it is
    /// urgent (drawn in red), when there is something to say.
    fn step(&mut self, _m: &Mod, _f: &Frame) -> Option<(String, bool)> {
        None
    }

    /// Each frame while not connected.
    fn idle(&mut self, _m: &Mod, _me: Option<Guid>) {}

    /// A link event, as it arrives (connected).
    fn on_event(&mut self, _m: &Mod, _f: &Frame, _e: &Event) {}

    /// Its part of the F1 menu. `connected`: with a partner now.
    fn menu(&mut self, _ui: &mut Ui, _connected: bool) {}

    /// `mod coop <words>`: `Some` when the words are this feature's.
    fn command(&mut self, _words: &[&str]) -> Option<Result<String, String>> {
        None
    }

    /// The session ended or the partner left: undo anything in the world.
    fn reset(&mut self, _m: &Mod, _me: Option<Guid>) {}

    /// Natives it calls, checked against the game at load.
    fn natives(&self) -> &'static [(&'static str, u64)] {
        &[]
    }

    /// What it has done, for dumps and the end-of-session summary.
    fn describe(&self) -> String {
        String::new()
    }

    /// Not part of the core co-op: its menu goes under Experimental, where
    /// its switches start off.
    fn experimental(&self) -> bool {
        false
    }

    /// Its switches kept between games (in `extras.txt`): key and value.
    fn kept(&self) -> Vec<(&'static str, String)> {
        Vec::new()
    }

    /// A kept switch read back at load.
    fn restore(&mut self, _key: &str, _value: &str) {}
}

/// Reads the features' kept switches back (see [`Feature::kept`]), and
/// gives them as they are then.
pub fn load_kept(m: &Mod, features: &mut Features) -> Vec<(&'static str, String)> {
    let s = Store::open(m, "extras");
    for f in features.all() {
        for (key, _) in f.kept() {
            if let Some(v) = s.get(key) {
                f.restore(key, v);
            }
        }
    }
    kept_now(features)
}

/// Every feature's kept switches as they are now.
pub fn kept_now(features: &Features) -> Vec<(&'static str, String)> {
    features.all_ref().iter().flat_map(|f| f.kept()).collect()
}

/// Writes the kept switches when they changed since `last`.
pub fn save_kept(m: &Mod, features: &Features, last: &mut Vec<(&'static str, String)>, retry: &mut crate::settings::SaveRetry) -> bool {
    if retry.waiting() { return false; }
    let now = kept_now(features);
    if now == *last {
        *retry = Default::default();
        return true;
    }
    let mut s = Store::open(m, "extras");
    for (key, value) in &now {
        s.set(key, value);
    }
    if let Err(e) = s.save() {
        dlog!(Warn, "mod", "experimental switches not saved: {e}");
        retry.failed(m);
        return false;
    }
    dlog!(Info, "mod", "experimental switches kept: {now:?}");
    *last = now;
    *retry = Default::default();
    true
}

/// Every feature, in the order they step and show in the menu.
#[derive(Default)]
pub struct Features {
    pub appearance: crate::appearance::Appearance,
    pub together: crate::together::Together,
    pub spectate: crate::spectate::Spectate,
    pub story: crate::story::Story,
    pub signals: crate::signals::Signals,
    pub share: crate::share::Share,
    pub wheel: crate::wheel::Wheel,
    pub crowd: crate::crowd::Crowd,
    pub savesync: crate::savesync::SaveSync,
    pub follow: crate::follow::Follow,
    pub companion: crate::companion::Companion,
    pub logshare: crate::logshare::LogShare,
    pub mission_sync: crate::mission_sync::MissionSync,
    pub objects: crate::objects::Objects,
    pub doors: crate::doors::Doors,
    pub probe: crate::probe::Probe,
}

impl Features {
    pub fn offer(&self) -> u16 {
        let mask = self.offer_with_style(crate::wardrobe::available() || crate::car_style::available());
        #[cfg(wingvin)]
        let mask = if crate::runtime::wingvin() { crate::wingvin::supported(mask) } else { mask };
        mask
    }

    pub(crate) fn offer_with_style(&self, supported: bool) -> u16 {
        use crate::roam::{ENABLED, PROPS, DOORS};
        ENABLED | crate::roam::COMBAT | crate::roam::SITES | crate::roam::STREET
            | crate::roam::PLAYER | crate::roam::CARS | crate::roam::WEAPONS | crate::roam::POLICE
            | (u16::from(supported && self.appearance.enabled) * crate::roam::APPEARANCE)
            | (u16::from(self.objects.available()) * PROPS) | (u16::from(self.doors.available()) * DOORS)
    }

    /// None restores the player's own menu choices without rewriting them.
    pub fn set_roam(&mut self, agreement: Option<u16>) {
        use crate::roam::{ENABLED, PROPS, DOORS};
        self.crowd.nearby = false;
        self.crowd.roam = agreement.map(|v| v & (ENABLED | crate::roam::STREET) == (ENABLED | crate::roam::STREET));
        self.objects.roam = agreement.map(|v| v & PROPS != 0);
        self.doors.roam = agreement.map(|v| v & DOORS != 0);
    }

    pub fn all(&mut self) -> [&mut dyn Feature; 16] {
        [
            &mut self.together,
            &mut self.spectate,
            &mut self.story,
            &mut self.signals,
            &mut self.share,
            &mut self.wheel,
            &mut self.crowd,
            &mut self.savesync,
            &mut self.follow,
            &mut self.companion,
            &mut self.logshare,
            &mut self.mission_sync,
            &mut self.objects,
            &mut self.doors,
            &mut self.appearance,
            &mut self.probe,
        ]
    }

    pub fn all_ref(&self) -> [&dyn Feature; 16] {
        [
            &self.together,
            &self.spectate,
            &self.story,
            &self.signals,
            &self.share,
            &self.wheel,
            &self.crowd,
            &self.savesync,
            &self.follow,
            &self.companion,
            &self.logshare,
            &self.mission_sync,
            &self.objects,
            &self.doors,
            &self.appearance,
            &self.probe,
        ]
    }
}
