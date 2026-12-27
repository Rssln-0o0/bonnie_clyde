//! The co-op menu (F7 under larp, F1 under ViceHook):
//! its items, and the fields typed into from it.

use coop_net::{DEFAULT_PORT, Role, Status};
use larp_mod_api::Tone;
use larp_mod_api::panel::{Panel, Surface};
use larp_mod_api::Mod;

use crate::commands::Action;
use crate::debug::{self, Level};
use crate::settings::{KeyFor, MENU_KEYS, Rule, Set, key_by_name, key_name, on_off};
use crate::{Coop, companion, follow, rules_now};

/// A field typed into from the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Address,
    Name,
    Code,
    /// Hosting without port forwarding: the friend's address.
    PunchFriend,
    /// Joining without port forwarding: the host's address.
    PunchHost,
    Bags,
    /// Any `mod coop` command, without the `mod coop` (no console under ViceHook).
    Command,
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Field::Address => "Enter the address your friend sent you",
            Field::Name => "Your name",
            Field::Code => "Session code (empty: none)",
            Field::PunchFriend => "No port forwarding: your friend's public IP",
            Field::PunchHost => "No port forwarding: the host's public IP",
            Field::Bags => "Bag count and total value (example 2 3000)",
            Field::Command => "Command (as after `mod coop`)",
        }
    }

    fn max(self) -> usize {
        match self {
            Field::Address => 80,
            Field::Name => 24,
            Field::Code => 32,
            Field::PunchFriend | Field::PunchHost => 80,
            Field::Bags => 16,
            Field::Command => 120,
        }
    }

    /// What Enter does with the text.
    pub(crate) fn action(self, text: &str) -> Option<Action> {
        let text = text.trim();
        match self {
            Field::Address if text.is_empty() => None,
            Field::Address => Some(Action::Join { address: text.to_owned(), code: None }),
            Field::Name if text.is_empty() => None,
            Field::Name => Some(Action::Name(text.to_owned())),
            Field::Code => Some(Action::Code(text.to_owned())),
            Field::PunchFriend | Field::PunchHost if text.is_empty() => None,
            Field::PunchFriend => Some(Action::HostPunch { friend: text.to_owned() }),
            Field::PunchHost => Some(Action::JoinPunch { address: text.to_owned() }),
            Field::Bags if text.is_empty() => None,
            Field::Bags => {
                let mut args = vec!["loot".to_string(), "bags".to_string()];
                args.extend(text.split_whitespace().map(str::to_owned));
                Some(Action::Feature(args))
            }
            Field::Command if text.is_empty() => None,
            Field::Command => Some(Action::Typed(text.to_owned())),
        }
    }
}

/// Text being typed into a field.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Typing {
    pub(crate) field: Field,
    pub(crate) text: String,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Edit {
    Going,
    Done,
    Cancelled,
}

/// Applies typed characters: Enter is done, Escape cancels, Backspace
/// takes one back.
pub(crate) fn edit(t: &mut Typing, keys: &[char]) -> Edit {
    for &k in keys {
        match k {
            '\r' => return Edit::Done,
            '\u{1b}' => return Edit::Cancelled,
            '\u{8}' => {
                t.text.pop();
            }
            c if !c.is_control() && t.text.chars().count() < t.field.max() => t.text.push(c),
            _ => {}
        }
    }
    Edit::Going
}

pub(crate) fn show_typing(m: &Mod, t: &Typing) {
    let mut p = Panel::new(46);
    p.title(format!("Bonnie & Clyde > {}", t.field.label()));
    if t.field == Field::Code {
        p.text(format!(" {}_", "*".repeat(t.text.chars().count())), Tone::Value);
    } else {
        p.text(format!(" {}_", t.text), Tone::Value);
    }
    p.rule();
    p.text(" Enter ok  Esc cancel  Bksp delete", Tone::Dim);
    m.show_panel(Surface::Menu, &p);
}

/// The code and the address stay out of the log (logs get shared).
pub(crate) fn done_is_private(f: Field) -> bool {
    matches!(f, Field::Bags | Field::Command | Field::Code | Field::Address | Field::PunchFriend | Field::PunchHost)
}

fn connection_tip(reason: &str) -> &'static str {
    if reason.contains("host has codes off") { "Clear your session code" }
    else if reason.contains("host requires a code") { "Enter the host's code" }
    else if reason.contains("wrong session code") { "Same code or both Off" }
    else if reason.contains("protocol") { "Use the same mod build" }
    else if reason.contains("two players") { "Ask the host to free a spot" }
    else if reason.contains("busy") || reason.contains("denied") { "Change port in Advanced" }
    else if reason.contains("BC_") || reason.contains("Coordinator") || reason.contains("coordinator") { "Check private server setup" }
    else if reason.contains("IPv4") || reason.contains("can't find") { "Retype the full address" }
    else if reason.contains("ended the session") { "Ask your friend to host again" }
    else { "Check address and network" }
}

fn retry(address: String, punch: bool) -> Action {
    if punch { Action::JoinPunch { address } } else { Action::Join { address, code: None } }
}

pub(crate) fn build_menu(ui: &mut larp_mod_api::menu::Ui, c: &mut Coop, actions: &mut Vec<Action>, begin: &mut Option<Field>) {
    let view = c.session.as_ref().map(|s| s.view());
    let connected = view.as_ref().is_some_and(|v| v.partner.is_some());
    ui.info("Session", status_short(c));
    ui.info("Profile", format!("{}  /  {}", c.settings.name, c.role.map_or("Auto", Role::name)));
    if let Some(p) = view.as_ref().and_then(|v| v.partner.as_ref()) {
        ui.info("Partner", format!("{}  /  {}", p.name, p.role.map_or("Auto", Role::name)));
    }
    ui.separator();
    ui.submenu("Connect", |ui| {
        ui.info("Session", status_short(c));
        if c.session.is_none() {
            if ui.button("Host a session") {
                actions.push(Action::Host { port: None, code: None });
            }
            if ui.button("Join a friend") { *begin = Some(Field::Address); }
            if let Some(last) = &c.settings.last_join
                && !c.settings.last_punch && ui.button("Retry last address")
            {
                actions.push(retry(last.clone(), false));
            }
            if let Some(reason) = &c.connection_error {
                ui.info("Try this", connection_tip(reason));
                ui.submenu("Last connection error", |ui| {
                    let mut line = String::new();
                    for word in reason.split_whitespace().take(48) {
                        if line.len()+word.len()>38 && !line.is_empty() {
                            ui.info(&line, "");
                            line.clear();
                        }
                        if !line.is_empty() { line.push(' '); }
                        line.push_str(word);
                    }
                    if !line.is_empty() { ui.info(&line, ""); }
                });
            }
            ui.separator();
            ui.toggle("Free Roam", &mut c.roam.enabled);
            if ui.button_with("Session code", if c.settings.code.is_empty() { "Off" } else { "Set" }) {
                *begin = Some(Field::Code);
            }
            ui.info("Both players", "Match these settings");
        } else if let (Some(session), Some(v)) = (&c.session, &view) {
            let st = session.stats();
            if v.hosting && st.route.is_none() && st.punch_sent == 0 {
                ui.submenu("Address to share", |ui| {
                    ui.info("Send one row privately", "Include the full number");
                    if ui.button("Refresh addresses") { c.adapters = None; }
                    let rows = c.adapters.get_or_insert_with(crate::adapters::addresses);
                    if rows.is_empty() { ui.info("No address found", "Check Wi-Fi or VPN"); }
                    for (name, ip) in rows.iter() { ui.info(name, format!("{ip}:{}", v.port)); }
                    if let Some(addr) = st.mapped { ui.info("Internet (STUN)", addr.to_string()); }
                });
                if !connected { ui.info("Your friend selects", "Join a friend"); }
            }
            if !connected && st.route.is_none() && st.punch_sent > 0 {
                ui.info("NAT punch", "Both use Advanced");
            }
            if !connected && st.route.is_some() {
                ui.info("Pairing", st.coordinator.unwrap_or("Starting"));
            }
            if v.status == Status::Connecting && let Some(t) = st.retry_started {
                ui.info("Time remaining", format!("{} seconds", st.retry_limit_secs.saturating_sub(t.elapsed().as_secs())));
            }
            ui.info("Mode", if c.roam.enabled { "Free Roam" } else { "Classic" });
            if ui.button(if v.status == Status::Connecting { "Cancel" } else { "Disconnect" }) { actions.push(Action::Leave); }
        }
        ui.submenu("How to play together", |ui| {
            ui.info("Same house", "Use the same network");
            ui.info("Different houses", "Try Radmin VPN together");
            ui.info("Both players", "Match Free Roam and code");
            ui.info("One player", "Host a session");
            ui.info("Host", "Open Address to share");
            ui.info("Use the row for", "Wi-Fi, Ethernet or Radmin");
            ui.info("Friend", "Join a friend");
            ui.info("Enter the full address", "Then press Enter");
        });
        // Keep the page mounted when an advanced action starts or ends a session.
        ui.submenu("Advanced", |ui| {
            if let (Some(session), Some(v)) = (&c.session, &view) {
                let st = session.stats();
                ui.info("Session", status_short(c));
                ui.info("Local UDP", v.port.to_string());
                if let Some(route) = st.route {
                    ui.info("Route", route);
                    ui.info("Coordinator", st.coordinator.unwrap_or("Starting"));
                    ui.info("Relay available", if st.relay_allowed { "Yes" } else { "No" });
                    ui.info("Route changes", st.route_changes.to_string());
                    ui.info("Discarded frames", st.discarded_frames.to_string());
                }
                if let Some(mapping) = st.mapping {
                    ui.info("STUN mapping", mapping);
                    if let Some(addr) = st.mapped { ui.info("Observed IPv4", addr.to_string()); }
                }
                if let Some(j) = st.jitter_ms { ui.info("RTT variation", format!("{j:.1} ms")); }
                if st.timeouts + st.peer_restarts > 0 {
                    ui.info("Recovery", if st.recovering { "Waiting for peer" } else { "Connected" });
                    ui.info("Recovered / interruptions", format!("{} / {}", st.recoveries, st.timeouts + st.peer_restarts));
                }
                if st.refreshes > 0 { ui.info("Handshake refreshes", st.refreshes.to_string()); }
                if let Some(requested) = st.requested_port.filter(|p| *p != v.port) {
                    ui.info(&format!("UDP {requested} busy"), format!("Using {}",v.port));
                }
                if v.status == Status::Connecting && st.retry_started.is_some() {
                    let elapsed = st.retry_started.map_or(0, |t| t.elapsed().as_secs());
                    ui.info("Handshake", format!("Try {}  /  {}s left",st.hello_attempts,st.retry_limit_secs.saturating_sub(elapsed)));
                    if st.closed_replies > 0 { ui.info("Port unreachable", "Check host and port"); }
                }
                if st.punch_sent > 0 {
                    ui.info("NAT probes", format!("{} out / {} in",st.punch_sent,st.punch_received));
                }
                if session.send_errors()>0 { ui.info("UDP send errors",session.send_errors().to_string()); }
                if st.refused>0 { ui.info("Rejected joins",st.refused.to_string()); }
                ui.info("Story guard", if !c.roam.enabled { "Off" } else if c.roam.paused() { "Sync paused" } else if crate::vicehook::active() { "Pause on detection" } else { "Block known starts" });
                if ui.button("Disconnect") { actions.push(Action::Leave); }
                return;
            }
            let mut local = i32::from(c.settings.port);
            if ui.number("Local UDP port", &mut local, 1024, 65535, 1) {
                actions.push(Action::Set(Set::Port(u16::try_from(local).unwrap_or(DEFAULT_PORT))));
            }
            ui.separator();
            ui.info("NAT punch", "Both enter public addresses");
            if ui.button("Host with NAT punch") { *begin = Some(Field::PunchFriend); }
            if ui.button("Join with NAT punch") { *begin = Some(Field::PunchHost); }
            if c.settings.last_punch && let Some(last) = &c.settings.last_join && ui.button("Retry NAT punch") {
                actions.push(retry(last.clone(), true));
            }
            ui.separator();
            ui.info("Private pairing", "Requires a coordinator");
            if ui.button("Host via coordinator") { actions.push(Action::Assisted { host: true }); }
            if ui.button("Join via coordinator") { actions.push(Action::Assisted { host: false }); }
            ui.info("Address discovery", "Requires BC_STUN");
            if ui.button("Host with STUN") { actions.push(Action::Discover); }
        });
    });
    ui.submenu("Customization", |ui| {
        if ui.button_with("Your name", c.settings.name.clone()) {
            *begin = Some(Field::Name);
        }
        let mut index = match c.settings.role {
            None => 0,
            Some(Role::Jason) => 1,
            Some(Role::Lucia) => 2,
        };
        if ui.choice("Character", &mut index, &["Auto", "Jason", "Lucia"]) {
            actions.push(Action::Role([None, Some(Role::Jason), Some(Role::Lucia)][index.min(2)]));
        }
        ui.info("Auto", "Uses your current protagonist");
        ui.separator();
        let mut hud = c.settings.hud;
        if ui.toggle("Partner HUD and map", &mut hud) {
            actions.push(Action::Hud(hud));
        }
        ui.info("Overhead tag", if crate::vicehook::active() { "Visible up to 120 m" } else { "Panel fallback" });
    });
    ui.submenu("Session rules", |ui| {
        let mut follow = c.settings.world_sync;
        if ui.toggle("Follow the host's time and weather", &mut follow) {
            actions.push(Action::WorldSync(follow));
        }
        if let Some(v) = view.as_ref().filter(|v| !v.hosting) {
            let r = rules_now(c, v);
            ui.info("Rules", "Controlled by host");
            ui.info("Revive", on_off(r.revive));
            ui.info("Shared wanted level", on_off(r.shared_wanted));
            ui.info("Friendly fire", on_off(r.friendly_fire));
            ui.info("Split ordinary earnings", on_off(r.share_money));
        } else {
            for (rule, label, on) in [
                (Rule::Revive, "Revive instead of dying", c.settings.revive),
                (Rule::Wanted, "Shared wanted level", c.settings.shared_wanted),
                (Rule::FriendlyFire, "Friendly fire", c.settings.friendly_fire),
                (Rule::Money, "Split ordinary earnings", c.settings.share_money),
            ] {
                let mut on = on;
                if ui.toggle(label, &mut on) {
                    actions.push(Action::Rule(rule, on));
                }
            }
        }
        ui.info("Revive / ride key", key_name(c.settings.interact_key));
        if let Some(s) = c.me_state.as_ref().filter(|s| s.max_health > 0) {
            let at = c.team.threshold(s.max_health);
            ui.info("Your health", format!("{} of {} (down at {at})", s.health, s.max_health));
        }
    });
    ui.submenu("Partner actions", |ui| {
        if !connected { ui.info("Partner", "Waiting for connection"); }
        if connected && c.roam.enabled {
            ui.submenu("Loot and fencing", |ui| {
                let own = c.team.loot.mine;
                ui.info("My bags", format!("{} worth ${}", own.bags, own.value));
                ui.info("Combined", c.team.loot.line().unwrap_or_else(|| "No recorded loot".into()));
                ui.info("Automatic credits", on_off(c.team.payments));
                if !c.team.loot.ready {
                    ui.info("Ledger", "Waiting for partner");
                    return;
                }
                if ui.button("Set my bag count and value") { *begin = Some(Field::Bags); }
                if c.team.payments && own.value > 0 && own.deposit == 0 && ui.button("Watch my fence payment") {
                    actions.push(Action::Feature(vec!["loot".into(), "fence".into()]));
                }
                if own.deposit > 0 && !own.paid && ui.button("Cancel payment watch") {
                    actions.push(Action::Feature(vec!["loot".into(), "cancel".into()]));
                }
            });
        }
        if connected && ui.button("Go to partner") { actions.push(Action::GoToPartner); }
        for f in c.features.all() {
            if !f.experimental() {
                f.menu(ui, connected);
            }
        }
    });
    ui.submenu("Diagnostics", |ui| {
        ui.submenu("Recovery and feedback", |ui| {
            if connected && c.roam.enabled {
                if c.roam.allows(crate::roam::PLAYER) && ui.button("Refresh partner on foot") {
                    c.roam.refresh_partner = true;
                }
                if c.roam.sharing_nearby() && ui.button("Resync nearby world") {
                    c.roam.resync = true;
                }
                ui.info("World refresh requests", c.features.crowd.repairs.to_string());
                ui.info("Suppressed hits", c.roam.suppressed.to_string());
                ui.info("Site records", c.features.objects.site_count().to_string());
                ui.info("Balance changes", c.team.balance_changes.to_string());
            }
            if let Some(line) = &c.team.last_ledger { ui.info("Last interrupted loot", line.clone()); }
            if ui.button("Export anonymous report") { actions.push(Action::SafeReport); }
        });
        ui.info("Session", status_short(c));
        if let Some(reason) = &c.last_disconnect {
            ui.info("Last disconnect", reason.clone());
        }
        if let Some(session) = &c.session {
            let stats = session.stats();
            let secs = c.session_started.map_or(0, |t| t.elapsed().as_secs());
            ui.info("Duration", format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60));
            ui.info("Sync", c.monitor.label());
            ui.info("Recoveries", c.monitor.recoveries.to_string());
            ui.info("Warnings", c.monitor.warnings.to_string());
            ui.info("Position error", c.monitor.error.map_or_else(|| "Unavailable".to_string(), |e| format!("{e:.1} m")));
            ui.separator();
            ui.submenu("Network", |ui| {
                if let Some(p) = view.as_ref().and_then(|v| v.partner.as_ref()) {
                    ui.info("Partner version", p.version.clone());
                    ui.info("Latest state", p.state_age.map_or_else(|| "Waiting".to_string(), |a| format!("{} ms", a.as_millis())));
                    ui.info("Last packet", format!("{} ms ago", p.heard_ago.as_millis()));
                    ui.info("Round trip", stats.rtt_avg_ms.map_or_else(|| "Measuring".to_string(), |v| format!("{v:.0} ms avg")));
                }
                ui.info("Route", stats.route.unwrap_or("Direct UDP"));
                ui.info("State gaps", crate::summary::lost_percent(&stats).map_or_else(|| "Waiting".into(), |p| format!("{p:.1}%")));
                if let Some(j) = stats.jitter_ms { ui.info("RTT variation", format!("{j:.1} ms")); }
                ui.info("Timeouts / restarts", format!("{} / {}",stats.timeouts,stats.peer_restarts));
                ui.info("Recovered links", stats.recoveries.to_string());
                ui.info("Discovery send errors", (stats.registration_errors + stats.discovery_errors).to_string());
                ui.info("States received", stats.states.to_string());
                ui.info("Late / invalid", format!("{} / {}", stats.states_late, stats.states_insane));
                ui.info("Send errors", session.send_errors().to_string());
                ui.info("Packets sent / received", format!("{} / {}", stats.sent, stats.received));
                if let Some(id) = stats.session_id { ui.info("Session ID", format!("{id:016x}")); }
            });
            ui.submenu("World sync", |ui| {
                if c.roam.enabled {
                    ui.info("Free Roam", c.roam.phase.label());
                    ui.info("Story guard", if !c.roam.guard_story { "Inactive" }
                        else if c.roam.paused() { "Sync paused" } else if crate::vicehook::active() { "Pause on detection" }
                        else { "Block known starts" });
                    let channels = if c.roam.sharing_nearby() { c.roam.channels } else { 0 };
                    ui.info("Objects and pickups", on_off(channels & crate::roam::PROPS != 0));
                    ui.info("Doors and gates", on_off(channels & crate::roam::DOORS != 0));
                    ui.info("Combat", on_off(c.roam.combat()));
                    ui.info("Robbery sites", on_off(channels & crate::roam::PROPS != 0 && channels & crate::roam::SITES != 0));
                    ui.info("Loot link", on_off(c.team.loot.ready));
                } else { ui.info("Mode", "Classic"); }
            });
        }
        if ui.button_with("Mark a bug moment", key_name(c.settings.mark_key)) {
            actions.push(Action::Mark(String::new()));
        }
        if ui.button("Save session snapshot") { actions.push(Action::Dump); }
    });
    ui.submenu("Advanced", |ui| {
        ui.submenu("Synchronization", |ui| {
            for &(label, bit) in crate::roam::OPTIONS {
                if c.session.is_none() {
                    let mut on = c.roam.disabled & bit == 0;
                    if ui.toggle(label, &mut on) { c.roam.disabled ^= bit; }
                } else {
                    ui.info(label, on_off(c.roam.channels & bit != 0));
                }
            }
            if c.session.is_none() {
                ui.toggle("Automatic fence credits", &mut c.roam.payments);
            } else {
                ui.info("Automatic fence credits", on_off(c.team.payments));
            }
        });
        if c.session.is_some() && let Some(state) = &c.me_state {
            ui.submenu("Weapon sync", |ui| {
                let weapon = state.weapon;
                ui.info("Held weapon", format!("{weapon:08x}"));
                ui.info("Suppressor override", c.latch.override_for(weapon).map_or("Auto", on_off));
                ui.info("Your shot replay", if c.latch.suppressed(weapon) { "Quiet" } else { "Audible" });
                if let Some(remote) = c.session.as_ref().and_then(|s| s.view().partner).and_then(|p| p.state) {
                    ui.info("Partner weapon", format!("{:08x}", remote.weapon));
                    ui.info("Partner shot replay", if remote.suppressed { "Quiet" } else { "Audible" });
                    ui.info("Partner reloading", on_off(remote.has(coop_net::flags::RELOADING)));
                }
                if ui.button("Auto (weapon type only)") {
                    actions.push(Action::Suppressor(None));
                }
                if ui.button("Suppressor on") {
                    actions.push(Action::Suppressor(Some(true)));
                }
                if ui.button("Suppressor off") {
                    actions.push(Action::Suppressor(Some(false)));
                }
            });
        }
        if ui.button("Type a command...") {
            *begin = Some(Field::Command);
        }
        let features = &mut c.features;
        let mut air = c.settings.air_sync;
        ui.submenu("Experimental features", |ui| {
            ui.info("Note", "May stutter or crash");
            if ui.toggle("Follow the host's rain and wind", &mut air) {
                actions.push(Action::AirSync(air));
            }
            for f in features.all() {
                if f.experimental() {
                    f.menu(ui, connected);
                }
            }
        });
        let settings = &c.settings;
        ui.submenu("Settings and controls", |ui| {
            let mut port = i32::from(settings.port);
            if ui.number("Local UDP port", &mut port, 1024, 65535, 1) {
                actions.push(Action::Set(Set::Port(u16::try_from(port).unwrap_or(DEFAULT_PORT))));
            }
            let mut down = settings.down_health;
            if ui.number("Go down at health (0: at 1)", &mut down, 0, 500, 10) {
                actions.push(Action::Set(Set::DownHealth(down)));
            }
            let mut bleed = i32::try_from(settings.bleed_out_secs).unwrap_or(45);
            if ui.number("Bleed out after (s)", &mut bleed, 10, 600, 5) {
                actions.push(Action::Set(Set::BleedOut(u32::try_from(bleed).unwrap_or(45))));
            }
            let mut spectate = settings.spectate;
            if ui.toggle("Watch partner while down", &mut spectate) {
                actions.push(Action::Set(Set::Spectate(spectate)));
            }
            let mut catch_up = settings.catch_up;
            if ui.toggle("Offer to jump to host after cutscenes", &mut catch_up) {
                actions.push(Action::Set(Set::CatchUp(catch_up)));
            }
            ui.submenu("Experimental probes (save first)", |ui| {
                let mut i = companion::Perschar::ALL.iter().position(|p| *p == settings.companion_perschar).unwrap_or(0);
                if ui.choice("Companion PERSCHAR lookup (host)", &mut i, &companion::Perschar::LABELS) {
                    actions.push(Action::Set(Set::CompanionPerschar(companion::Perschar::ALL[i.min(2)])));
                }
                let mut i = follow::Vodka::ALL.iter().position(|v| *v == settings.follow_strict_vodka).unwrap_or(0);
                if ui.choice("End own missions (guest, VODKA)", &mut i, &follow::Vodka::LABELS) {
                    actions.push(Action::Set(Set::FollowStrictVodka(follow::Vodka::ALL[i.min(3)])));
                }
            });
            for k in KeyFor::ALL {
                let now = key_name(settings.key(k));
                let mut options: Vec<&str> = MENU_KEYS.to_vec();
                if !options.contains(&now.as_str()) {
                    options.insert(0, &now);
                }
                let mut index = options.iter().position(|o| *o == now).unwrap_or(0);
                if ui.choice(k.label(), &mut index, &options)
                    && let Some(code) = options.get(index).and_then(|o| key_by_name(o))
                {
                    actions.push(Action::Set(Set::Key(k, code)));
                }
            }
        });
        ui.separator();
        if ui.button("Reset my player (unfreeze, heal)") {
            actions.push(Action::ResetMe);
        }
        ui.submenu("Testing and logs", |ui| {
            if ui.button("Run the native self-test") {
                actions.push(Action::SelfTest);
            }
            ui.submenu("Field test (with your partner)", |ui| {
                ui.info("What", "2 min, automatic: teleports, spawns cars");
                if c.field.running() {
                    if ui.button("Stop the field test") {
                        actions.push(Action::FieldTestStop);
                    }
                } else if ui.button("Run the field test (host)") {
                    actions.push(Action::FieldTest);
                }
                let saved = |m: u64| if m == 0 { "none: the nearest car".to_owned() } else { format!("{m:016x}") };
                ui.info("Test car", saved(c.settings.test_car));
                ui.info("Police car", if c.settings.test_police == 0 { "none: step skipped".to_owned() } else { format!("{:016x}", c.settings.test_police) });
                if ui.button("Save the car I'm in as the test car") {
                    actions.push(Action::FieldTestLearn { police: false });
                }
                if ui.button("Save the car I'm in as the police car") {
                    actions.push(Action::FieldTestLearn { police: true });
                }
            });
            if ui.button("Write a state dump to the log") {
                actions.push(Action::Dump);
            }
            let mut level = c.settings.log_level as usize;
            if ui.choice("Log detail", &mut level, &["Errors", "Warnings", "Info", "Debug", "Trace"]) {
                actions.push(Action::LogLevel(Level::ALL[level.min(4)]));
            }
            let counts = debug::counts();
            ui.info("Log", format!("{} errors, {} warnings", counts[0], counts[1]));
        });
    });
}

pub(crate) fn status_short(c: &Coop) -> String {
    match c.session.as_ref().map(|s| s.view()) {
        None => "Offline".into(),
        Some(v) => match v.status {
            Status::Waiting if c.held_since.is_some() => "Waiting for partner".into(),
            Status::Waiting => "Waiting for friend".into(),
            Status::Connecting if c.held_since.is_some() => "Reconnecting".into(),
            Status::Connecting => "Joining...".into(),
            Status::Connected => if v.hosting { "Connected  /  Host" } else { "Connected  /  Guest" }.into(),
            Status::Closed(why) => why,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_guidance_matches_common_failures() {
        assert_eq!(connection_tip("wrong session code (host has codes off)"), "Clear your session code");
        assert_eq!(connection_tip("wrong session code (host requires a code)"), "Enter the host's code");
        assert_eq!(connection_tip("the host refused: wrong session code"), "Same code or both Off");
        assert_eq!(connection_tip("the host runs v (protocol 8)"), "Use the same mod build");
        assert_eq!(connection_tip("UDP 30140 busy"), "Change port in Advanced");
        assert_eq!(connection_tip("No reply"), "Check address and network");
    }

    #[test]
    fn secrets_and_arbitrary_commands_are_private() {
        assert!(done_is_private(Field::Code));
        assert!(done_is_private(Field::Command));
    }

    #[test]
    fn retry_preserves_connection_method() {
        assert!(matches!(retry("a".into(), true),Action::JoinPunch { .. }));
        assert!(matches!(retry("a".into(), false),Action::Join { .. }));
    }

    #[test]
    fn typing_into_a_field() {
        let mut t = Typing { field: Field::Address, text: "10.0.0.".into() };
        assert_eq!(edit(&mut t, &['3', '\u{8}', '2']), Edit::Going);
        assert_eq!(t.text, "10.0.0.2");
        assert_eq!(edit(&mut t, &[':', '3', '\r', 'x']), Edit::Done);
        assert_eq!(t.field.action(&t.text), Some(Action::Join { address: "10.0.0.2:3".into(), code: None }));
        let mut t = Typing { field: Field::Name, text: String::new() };
        assert_eq!(edit(&mut t, &['a'; 40]), Edit::Going);
        assert_eq!(t.text.len(), Field::Name.max());
        assert_eq!(edit(&mut t, &['\u{1b}']), Edit::Cancelled);
        assert_eq!(Field::Address.action("  "), None);
        assert_eq!(Field::Bags.action(" "), None);
        assert_eq!(Field::Bags.action("2  3000"), Some(Action::Feature(vec!["loot".into(), "bags".into(), "2".into(), "3000".into()])));
        assert_eq!(Field::Command.action(" "), None);
        assert_eq!(Field::Command.action(" probe clothes "), Some(Action::Typed("probe clothes".into())));
        assert_eq!(Field::Code.action(""), Some(Action::Code(String::new())));
    }
}
