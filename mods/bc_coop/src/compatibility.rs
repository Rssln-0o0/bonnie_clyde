//! Advisory compatibility diagnostics. Gameplay authority stays in roam and rules.
//! Saved reports contain only fixed labels, booleans and numeric capabilities.
use crate::{Coop, roam::*, settings::on_off};
use coop_net::{Compatibility, PROTOCOL, PartnerView, Role, View};
use larp_mod_api::menu::Ui;
use std::fmt::Write;

const BUILD: &str = concat!(env!("CARGO_PKG_VERSION"), "+", env!("COOP_BUILD_UNIX"));
const CHANNELS: u16 = REPLICA_PRESENT - 1;

pub(crate) fn local(c: &Coop) -> Compatibility {
    let (explosions, hazards) = c.features.objects.effect_settings();
    let offer = c.features.offer();
    Compatibility {
        world: c.settings.world_sync,
        air: c.settings.air_sync,
        objects: offer & PROPS != 0,
        doors: offer & DOORS != 0,
        explosions,
        hazards,
        ..c.profile
    }
}

pub(crate) fn compare_build(theirs: &str) -> &'static str {
    if theirs.is_empty() {
        "Unknown"
    } else if theirs == BUILD {
        "Same build"
    } else if theirs.split('+').next() == Some(env!("CARGO_PKG_VERSION")) {
        "Same version, build differs"
    } else {
        "Different version"
    }
}

fn runtime(info: Compatibility) -> String {
    if let Some(v) = info.vodka_build { return format!("VODKA native {v}"); }
    if let Some(v) = info.wingvin_abi { return format!("WingVIn ABI {v}"); }
    match info.runtime {
        None => "Larp".into(),
        Some((0, _)) => "ViceHook (unknown)".into(),
        Some((h, _)) => format!("ViceHook {}.{}.{}", h >> 16, (h >> 8) & 255, h & 255),
    }
}

fn game(info: Compatibility) -> String {
    if let Some(v) = info.vodka_build { return v.to_string(); }
    match info.runtime {
        Some((_, game)) if game != 0 => game.to_string(),
        _ => "Unknown".into(),
    }
}

fn support(info: Compatibility, bit: u16) -> bool {
    match bit {
        APPEARANCE => info.outfits || info.parts,
        PROPS => info.objects,
        DOORS => info.doors,
        _ => true,
    }
}

fn channels() -> impl Iterator<Item = (&'static str, u16)> {
    [("Partner", PLAYER), ("Appearance", APPEARANCE)]
        .into_iter()
        .chain(OPTIONS.iter().copied())
        .chain([("Fence credits", PAYMENTS)])
}

#[derive(Clone, Copy)]
pub(crate) struct Report {
    mine: Compatibility,
    peer: Option<Compatibility>,
    build: &'static str,
    roles: [Option<Role>; 2],
    hosting: bool,
    local_offer: u16,
    remote_offer: Option<u16>,
    agreed: u16,
    phase: Phase,
}

impl Report {
    pub(crate) fn read(c: &Coop, p: &PartnerView, hosting: bool) -> Self {
        let fresh = p.state_age.is_some_and(|age| age <= HIT_WINDOW);
        Self {
            mine: local(c),
            peer: p.compatibility,
            build: compare_build(&p.version),
            roles: [c.role, p.role],
            hosting,
            local_offer: c.roam.offer(c.features.offer()) & CHANNELS,
            remote_offer: p
                .state
                .as_ref()
                .filter(|_| fresh)
                .map(|s| s.roam & CHANNELS),
            agreed: c.roam.channels & CHANNELS,
            phase: c.roam.phase,
        }
    }

    // Preserve the most informative fresh sample for post-disconnect exports.
    // Live screens always use the current view, including missing information.
    pub(crate) fn should_save(&self, previous: Option<Self>) -> bool {
        previous.is_none_or(|old| {
            self.remote_offer.is_some() && (self.peer.is_some() || old.peer.is_none())
        })
    }

    fn runtime_check(&self) -> &'static str {
        let Some(peer) = self.peer else {
            return "No current report";
        };
        match (self.mine.vodka_build, peer.vodka_build) {
            (Some(a), Some(b)) => return if a == b { "VODKA builds match" } else { "Game builds differ" },
            (Some(_), None) | (None, Some(_)) => return "Different runtimes",
            _ => {}
        }
        if self.mine.wingvin_abi != peer.wingvin_abi { return "Different runtimes"; }
        if self.mine.wingvin_abi.is_some() { return "WingVIn ABI matches"; }
        match (self.mine.runtime, peer.runtime) {
            (None, None) => "Larp, build unknown",
            (Some((a, x)), Some((b, y))) => {
                if x != 0 && y != 0 && x != y {
                    "Game builds differ"
                } else if a != 0 && b != 0 && a != b {
                    "ViceHook versions differ"
                } else if [a, b, x, y].contains(&0) {
                    "Incomplete versions"
                } else {
                    "Versions match"
                }
            }
            _ => "Different runtimes",
        }
    }

    fn role_check(&self) -> &'static str {
        match self.roles {
            [Some(a), Some(b)] if a == b => "Same character",
            [Some(_), Some(_)] => "Different characters",
            _ => "Unknown",
        }
    }

    fn channel(&self, bit: u16) -> &'static str {
        let Some(remote) = self.remote_offer else {
            return "Awaiting fresh state";
        };
        if matches!(self.phase, Phase::MonitorHold | Phase::StoryHold) {
            return "Paused";
        }
        if matches!(self.phase, Phase::Waiting | Phase::Stale) {
            return "Waiting";
        }
        if remote & ENABLED == 0 {
            return if self.agreed & bit != 0 {
                "Basic sync"
            } else {
                "Legacy peer"
            };
        }
        let both = self.local_offer & remote;
        if bit == COMBAT && both & STREET == 0 {
            return "Needs street sync";
        }
        if bit == SITES && both & PROPS == 0 {
            return "Needs objects";
        }
        if matches!(bit, APPEARANCE | CARS | COMBAT | WEAPONS) && both & PLAYER == 0 {
            return "Needs partner sync";
        }
        if !support(self.mine, bit) {
            return "Unavailable here";
        }
        if remote & bit == 0 && self.peer.is_some_and(|p| !support(p, bit)) {
            return "Unavailable on peer";
        }
        match (self.local_offer & bit != 0, remote & bit != 0) {
            (false, false) => "Neither offered",
            (false, true) => "Off here",
            (true, false) => "Peer did not offer",
            (true, true) if self.agreed & bit == 0 => "Pending",
            (true, true)
                if self.phase == Phase::Separate
                    && matches!(bit, STREET | PROPS | DOORS | SITES | COMBAT | POLICE) =>
            {
                "Move closer"
            }
            (true, true) => "Negotiated",
        }
    }

    fn advice(&self) -> &'static str {
        if self.build == "Unknown" {
            return "Verify both mod builds";
        }
        if self.build != "Same build" {
            return "Use the same mod build";
        }
        if self.role_check() == "Same character" {
            return "Choose different roles";
        }
        if matches!(self.phase, Phase::StoryHold | Phase::MonitorHold) {
            return "Check mission guard";
        }
        let Some(other) = self.remote_offer else {
            return "Wait for fresh state";
        };
        if matches!(self.phase, Phase::Waiting | Phase::Stale) {
            return "Wait for sync";
        }
        if other & ENABLED == 0 {
            return "Update legacy peer";
        }
        match self.runtime_check() {
            "Game builds differ" => return "Compare game builds",
            "ViceHook versions differ" => return "Compare ViceHook versions",
            "Different runtimes" => return "Check runtime support",
            _ => {}
        }
        if self.local_offer != other {
            return "Review sync differences";
        }
        let Some(peer) = self.peer else {
            return "Partial report";
        };
        if self.mine.explosions != peer.explosions || self.mine.hazards != peer.hazards {
            return "Review effect settings";
        }
        if self.mine.outfits != peer.outfits
            || self.mine.plates != peer.plates
            || self.mine.parts != peer.parts
            || self.mine.objects != peer.objects
            || self.mine.doors != peer.doors
        {
            return "Compare available APIs";
        }
        if self.roles.contains(&None) {
            return "Check character roles";
        }
        if self.runtime_check() == "Versions match" {
            "Reported checks match"
        } else {
            "Runtime check incomplete"
        }
    }

    pub(crate) fn export(&self) -> String {
        let mut text = format!(
            "compatibility={}\nlocal_version={}\nhosting={}\nbuild_check={}\nruntime_check={}\nrole_check={}\nphase={:?}\nlocal_offer={}\npeer_offer={}\nnegotiated={}\n",
            self.advice(),
            env!("CARGO_PKG_VERSION"),
            self.hosting,
            self.build,
            self.runtime_check(),
            self.role_check(),
            self.phase,
            self.local_offer,
            self.remote_offer.map_or_else(|| "unknown".to_owned(), |v| v.to_string()),
            self.agreed
        );
        for (side, info) in [("local", Some(self.mine)), ("peer", self.peer)] {
            if let Some(i) = info {
                let _ = writeln!(
                    text,
                    "{side}_runtime={} outfits={} parts={} plates={} objects={} doors={} world={} air={} explosions={} hazards={}",
                    if i.vodka_build.is_some() { "VODKA".to_owned() } else { runtime(i) },
                    i.outfits,
                    i.parts,
                    i.plates,
                    i.objects,
                    i.doors,
                    i.world,
                    i.air,
                    i.explosions,
                    i.hazards
                );
            } else {
                let _ = writeln!(text, "{side}_runtime=unknown");
            }
        }
        for (label, bit) in channels() {
            let _ = writeln!(text, "{label}={}", self.channel(bit));
        }
        text
    }
}

fn capabilities(ui: &mut Ui, info: Compatibility) {
    ui.info("Runtime", runtime(info));
    ui.info("Game build", game(info));
    for (label, flag) in [
        ("Outfit API", info.outfits),
        ("Vehicle parts API", info.parts),
        ("Plate API", info.plates),
        ("Object scans", info.objects),
        ("Door scans", info.doors),
    ] {
        ui.info(label, if flag { "Available" } else { "Unavailable" });
    }
    ui.info("Explosions setting", on_off(info.explosions));
    ui.info("Hazards setting", on_off(info.hazards));
}

pub(crate) fn menu(ui: &mut Ui, c: &Coop, view: Option<&View>) {
    ui.submenu("Session compatibility", |ui| {
        let peer = view.and_then(|v| v.partner.as_ref().map(|p| (p, v.hosting)));
        let report = peer.map(|(p, host)| Report::read(c, p, host));
        ui.info("Check", report.map_or("Local checks only", |r| r.advice()));
        ui.info("Protocol", PROTOCOL.to_string());
        ui.info("Your build", BUILD);
        if let Some((p, _)) = peer {
            ui.info(
                "Partner build",
                if p.version.is_empty() {
                    "Unknown".to_string()
                } else {
                    p.version.chars().take(30).collect()
                },
            );
        }
        ui.submenu("Your setup", |ui| {
            capabilities(ui, local(c));
            ui.info(
                "Missing natives",
                c.missing_natives
                    .map_or_else(|| "Not checked".into(), |n| n.to_string()),
            );
            ui.info("Character", c.role.map_or("Unknown", Role::name));
        });
        if let Some(r) = report {
            ui.info("Mod", r.build);
            ui.info("Runtime", r.runtime_check());
            ui.info("Roles", r.role_check());
            ui.submenu("Partner setup", |ui| {
                ui.info("Character", r.roles[1].map_or("Unknown", Role::name));
                if let Some(info) = r.peer {
                    capabilities(ui, info);
                } else {
                    ui.info("Runtime details", "No current report");
                }
            });
            ui.submenu("Sync differences", |ui| {
                ui.info(
                    "Free Roam",
                    match r.phase {
                        Phase::Separate => "Outside shared street",
                        Phase::Stale => "Delayed state",
                        Phase::MonitorHold => "Monitor unavailable",
                        Phase::StoryHold => "Mission hold",
                        other => other.label(),
                    },
                );
                for (label, bit) in channels() {
                    ui.info(label, r.channel(bit));
                }
            });
            let guest = if r.hosting { r.peer } else { Some(r.mine) };
            if let Some(g) = guest {
                ui.info("Guest follows weather", on_off(g.world));
                ui.info(
                    "Guest rain and wind",
                    if g.world {
                        on_off(g.air)
                    } else {
                        "Needs weather sync"
                    },
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matched() -> Report {
        let mine = Compatibility {
            runtime: Some((0x0303, 42)),
            outfits: true,
            objects: true,
            doors: true,
            ..Default::default()
        };
        Report {
            mine,
            peer: Some(mine),
            build: compare_build(BUILD),
            roles: [Some(Role::Jason), Some(Role::Lucia)],
            hosting: true,
            local_offer: CHANNELS,
            remote_offer: Some(CHANNELS),
            agreed: CHANNELS,
            phase: Phase::Near,
        }
    }

    #[test]
    fn native_vodka_has_an_independent_runtime_identity() {
        let mut report=matched();
        report.mine=Compatibility{vodka_build:Some(1234),..Default::default()};
        report.peer=Some(report.mine);
        assert_eq!(runtime(report.mine),"VODKA native 1234");
        assert_eq!(report.runtime_check(),"VODKA builds match");
        report.peer=Some(Compatibility::default());
        assert_eq!(report.runtime_check(),"Different runtimes");
    }
    #[test]
    fn wingvin_is_not_reported_as_larp_or_vicehook() {
        let mut report = matched();
        report.mine = Compatibility { wingvin_abi: Some(1), ..Default::default() };
        assert_eq!(runtime(report.mine), "WingVIn ABI 1");
        assert_eq!(report.runtime_check(), "Different runtimes");
        report.peer = Some(report.mine);
        assert_eq!(report.runtime_check(), "WingVIn ABI matches");
    }

    #[test]
    fn report_separates_versions_runtime_roles_and_untrusted_text() {
        let mut r = matched();
        assert_eq!(r.advice(), "Reported checks match");
        r.roles[1] = r.roles[0];
        assert_eq!(r.advice(), "Choose different roles");
        r.peer.as_mut().unwrap().runtime = Some((0x0303, 43));
        assert_eq!(r.runtime_check(), "Game builds differ");
        r.peer.as_mut().unwrap().runtime = Some((0x0304, 42));
        assert_eq!(r.runtime_check(), "ViceHook versions differ");
        r.peer.as_mut().unwrap().runtime = None;
        assert_eq!(r.runtime_check(), "Different runtimes");
        r.peer = None;
        assert_eq!(r.runtime_check(), "No current report");
        assert_eq!(compare_build(""), "Unknown");
        assert_eq!(
            compare_build(env!("CARGO_PKG_VERSION")),
            "Same version, build differs"
        );
        r.build = compare_build("203.0.113.4:31415 private-token");
        let text = r.export();
        assert!(text.contains("Different version"));
        assert!(!text.contains("203.0.113.4") && !text.contains("private-token"));
    }

    #[test]
    fn actual_offer_beats_advisory_metadata_and_reports_dependencies() {
        let mut r = matched();
        r.peer.as_mut().unwrap().outfits = false;
        assert_eq!(r.channel(APPEARANCE), "Negotiated");
        r.remote_offer = Some(CHANNELS & !(APPEARANCE | PROPS | STREET));
        assert_eq!(r.channel(APPEARANCE), "Unavailable on peer");
        assert_eq!(r.channel(COMBAT), "Needs street sync");
        assert_eq!(r.channel(SITES), "Needs objects");
        r.peer = None;
        assert_eq!(r.channel(APPEARANCE), "Peer did not offer");
        r.local_offer &= !CARS;
        assert_eq!(r.channel(CARS), "Off here");
    }

    #[test]
    fn a_timeout_keeps_the_last_fresh_report_until_a_new_pairing() {
        let good = matched();
        let mut expired = good;
        expired.remote_offer = None;
        assert!(!expired.should_save(Some(good)));
        expired.peer = None;
        assert!(!expired.should_save(Some(good)));
        assert!(expired.should_save(None));
        assert!(good.should_save(Some(expired)));
    }

    #[test]
    fn a_hold_or_missing_sample_does_not_imply_incompatibility() {
        let mut r = matched();
        r.phase = Phase::Separate;
        assert_eq!(r.channel(STREET), "Move closer");
        assert_eq!(r.channel(PLAYER), "Negotiated");
        r.phase = Phase::StoryHold;
        assert_eq!(r.channel(PLAYER), "Paused");
        r.phase = Phase::Mismatch;
        r.remote_offer = Some(0);
        r.agreed = PLAYER;
        assert_eq!(r.channel(PLAYER), "Basic sync");
        assert_eq!(r.channel(CARS), "Legacy peer");
        r.remote_offer = None;
        assert_eq!(r.channel(CARS), "Awaiting fresh state");
    }
}
