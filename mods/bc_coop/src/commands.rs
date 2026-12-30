//! `mod coop ...`: the words typed in the console, and what is asked for
//! from the menu, parsed into an [`Action`] and run.

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};

use coop_net::{DEFAULT_PORT, Me, Role, Session, Status};
use larp_mod_api::{Mod, Vector3, game};

use crate::debug::{self, Level, dlog};
use crate::feature::Feature;
use crate::report::{dump, header, mark};
use crate::settings::{Rule, Set, on_off, parse_set};
use crate::{Coop, coop, end_session, link, selftest, start_session, version, world};

/// Something asked for from the menu or the console.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    InspectLook,
    Assisted { host: bool },
    Discover,
    Host { port: Option<u16>, code: Option<String> },
    Join { address: String, code: Option<String> },
    /// Host with hole punching towards the friend's address (no port
    /// forwarding needed when their router plays along).
    HostPunch { friend: String },
    /// Join from the configured port, so the host's punches reach this end.
    JoinPunch { address: String },
    Leave,
    Suppressor(Option<bool>),
    Role(Option<Role>),
    Name(String),
    Code(String),
    WorldSync(bool),
    SyncDisabled(u16),
    SyncDefaults,
    /// As a guest, follow the host's rain and wind (experimental).
    AirSync(bool),
    Rule(Rule, bool),
    Hud(bool),
    Interface(crate::settings::Interface),
    ResetMe,
    SelfTest,
    /// The two-player field test (see `fieldtest.rs`).
    FieldTest,
    FieldTestStop,
    /// Saves the model of the car you sit in for the field test (police: true for the police car).
    FieldTestLearn { police: bool },
    GoToPartner,
    /// Words for one of the features (see `feature.rs`).
    Feature(Vec<String>),
    /// A setting changed from the Settings menu or `mod coop set`.
    Set(Set),
    Status,
    LogInfo,
    LogLevel(Level),
    LogTail(usize),
    LogNew,
    Mark(String),
    SafeReport,
    Dump,
    /// A whole `mod coop` command typed into the menu (where there is no
    /// console, as under ViceHook): parsed and run by the menu.
    Typed(String),
}

/// The first words of the built-in commands; any other first word goes to
/// the features.
const BUILT_IN: &[&str] = &["suppressor", "fieldtest", "field-test", "pair", "discover", "punch", "set", "status", "host", "join", "leave", "role", "name", "code", "sync", "rule", "hud", "reset", "unstick", "selftest", "self-test", "test", "tp", "mark", "dump", "log"];

const USAGE: &str = "mod coop [status | pair host|join | discover | suppressor auto|on|off | set <setting> <value> | punch host <friend ip> | punch join <host ip> | bring | accept | decline | catchup | ping | say <n> | give health|ammo|weapon | wheel | switch | spectate on|off | host [port] [code] | join <address[:port]> [code] | leave | role jason|lucia|auto | name <name> | code <code>|none | sync on|off | sync air on|off | rule ff|wanted|revive|money on|off | hud on|off | reset | selftest | fieldtest [stop | learn car|police] | missions [status|now|list|tag <hex> mission|ambient|unknown [name]|name <hex> <name>] | companion [status|off|watch|drive|probe] | probe auto|stop|traffic|generators|clothes|native ... | objects [status|on|off|booms on|off|spawn on|off] | tp | mark [note] | dump | log [level <error|warn|info|debug|trace> | tail [lines] | new | send [last|current]]]";

pub(crate) fn parse_command(args: &str) -> Result<Action, String> {
    let words: Vec<&str> = args.split_whitespace().collect();
    let usage = || USAGE.to_owned();
    let port = |p: &str| p.parse::<u16>().map_err(|_| "the port is a number, 1 to 65535".to_owned());
    Ok(match words.as_slice() {
        [] | ["status"] => Action::Status,
        ["suppressor", "on"] => Action::Suppressor(Some(true)),
        ["suppressor", "off"] => Action::Suppressor(Some(false)),
        ["suppressor", "auto"] => Action::Suppressor(None),
        ["host"] => Action::Host { port: None, code: None },
        ["host", p] => Action::Host { port: Some(port(p)?), code: None },
        ["host", p, code] => Action::Host { port: Some(port(p)?), code: Some((*code).to_owned()) },
        ["join", address] => Action::Join { address: (*address).to_owned(), code: None },
        ["join", address, code] => Action::Join { address: (*address).to_owned(), code: Some((*code).to_owned()) },
        ["pair", "host"] => Action::Assisted { host: true },
        ["pair", "join"] => Action::Assisted { host: false },
        ["discover"] => Action::Discover,
        ["punch", "host", friend] => Action::HostPunch { friend: (*friend).to_owned() },
        ["punch", "join", address] => Action::JoinPunch { address: (*address).to_owned() },
        ["punch", ..] => return Err("punch host <your friend's IP> | punch join <the host's IP>: both of you at the same time, no port forwarding".into()),
        ["leave"] => Action::Leave,
        ["role", "auto"] => Action::Role(None),
        ["role", who] => Action::Role(Some(Role::parse(who).ok_or_else(|| "role jason, lucia or auto".to_owned())?)),
        ["name", rest @ ..] if !rest.is_empty() => Action::Name(rest.join(" ")),
        ["code", "none"] => Action::Code(String::new()),
        ["code", code] => Action::Code((*code).to_owned()),
        ["sync", "on"] => Action::WorldSync(true),
        ["sync", "off"] => Action::WorldSync(false),
        ["sync", "air", on @ ("on" | "off")] => Action::AirSync(*on == "on"),
        ["rule", which, on @ ("on" | "off")] => Action::Rule(Rule::parse(which).ok_or_else(|| "rule ff, wanted, revive or money".to_owned())?, *on == "on"),
        ["hud", on @ ("on" | "off")] => Action::Hud(*on == "on"),
        ["reset" | "unstick"] => Action::ResetMe,
        ["selftest" | "self-test" | "test"] => Action::SelfTest,
        ["fieldtest" | "field-test"] => Action::FieldTest,
        ["fieldtest" | "field-test", "stop"] => Action::FieldTestStop,
        ["fieldtest" | "field-test", "learn", "car"] => Action::FieldTestLearn { police: false },
        ["fieldtest" | "field-test", "learn", "police"] => Action::FieldTestLearn { police: true },
        ["fieldtest" | "field-test", ..] => return Err("fieldtest | fieldtest stop | fieldtest learn car|police".into()),
        ["tp"] => Action::GoToPartner,
        ["mark", rest @ ..] => Action::Mark(rest.join(" ")),
        ["dump"] => Action::Dump,
        ["log", "send", ..] => Action::Feature(words.iter().map(|w| (*w).to_owned()).collect()),
        ["log"] => Action::LogInfo,
        ["log", "level", l] => Action::LogLevel(Level::parse(l).ok_or_else(|| "log level error, warn, info, debug or trace".to_owned())?),
        ["log", "tail"] => Action::LogTail(20),
        ["log", "tail", n] => Action::LogTail(n.parse().map_err(|_| "log tail <number of lines>".to_owned())?),
        ["log", "new"] => Action::LogNew,
        ["set", name, value] => Action::Set(parse_set(name, value)?),
        ["set", ..] => return Err(parse_set("", "").unwrap_err()),
        [first, ..] if !BUILT_IN.contains(&first.to_ascii_lowercase().as_str()) => Action::Feature(words.iter().map(|w| (*w).to_owned()).collect()),
        _ => return Err(usage()),
    })
}

/// `host`, `host:port`, `1.2.3.4`, `1.2.3.4:port` or `[::1]:port`, with
/// `default_port` where none is given. Names are looked up.
fn bind_message(port: u16, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::AddrInUse => format!("UDP {port} busy. Change the port in Connect > Advanced."),
        std::io::ErrorKind::PermissionDenied => format!("UDP {port} denied. Try a different local port."),
        _ => format!("Cannot open UDP {port}: {e}"),
    }
}

fn parse_address(text: &str, default_port: u16) -> Result<SocketAddr, String> {
    let addr = resolve(text, default_port)?;
    let IpAddr::V4(ip) = addr.ip() else {return Err("Use the host's IPv4 address".into())};
    if addr.port()==0 || ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() {
        return Err("Enter one IPv4 address and a port from 1 to 65535".into())
    }
    Ok(addr)
}

fn resolve(text: &str, default_port: u16) -> Result<SocketAddr, String> {
    let text = text.trim();
    if let Ok(a) = text.parse::<SocketAddr>() {
        return Ok(a);
    }
    if let Ok(ip) = text.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, default_port));
    }
    let found = if text.contains(':') { text.to_socket_addrs() } else { (text, default_port).to_socket_addrs() };
    let mut found = found.map_err(|e| format!("can't find {text}: {e}"))?;
    // Prefer IPv4: the host listens on IPv4.
    let all: Vec<SocketAddr> = found.by_ref().collect();
    all.iter().find(|a| a.is_ipv4()).or(all.first()).copied().ok_or_else(|| format!("can't find {text}"))
}

pub(crate) fn status_line(c: &Coop) -> String {
    let me = format!("you: {} as {}", c.settings.name, c.role.map_or("(not Jason or Lucia yet)", Role::name));
    let Some(s) = &c.session else {
        return format!("not in a session; {me}. `mod coop host` or `mod coop join <address>`");
    };
    let v = s.view();
    let link = match &v.status {
        Status::Waiting => format!("hosting on UDP port {}, waiting for your partner", v.port),
        Status::Connecting => "joining...".to_owned(),
        Status::Connected => {
            let p = v.partner.as_ref();
            let name = p.map_or("?", |p| p.name.as_str());
            let role = p.and_then(|p| p.role).map_or("someone", Role::name);
            let rtt = s.stats().rtt_avg_ms.map_or(String::new(), |r| format!(", ping {r:.0} ms"));
            format!("{} with {name} ({role}){rtt}", if v.hosting { "hosting" } else { "joined" })
        }
        Status::Closed(why) => format!("ended: {why}"),
    };
    let st = s.stats();
    format!("{link}; {me}; route {}, service {}, mapping {}, recoveries {}/{}", st.route.unwrap_or("direct"), st.coordinator.unwrap_or("off"), st.mapping.unwrap_or("off"), st.recoveries, st.timeouts + st.peer_restarts)
}

pub(crate) fn run(m: &Mod, action: Action) -> Result<String, String> {
    let mut guard = coop();
    let c = guard.as_mut().ok_or("not loaded")?;
    #[cfg(wingvin)]
    if crate::runtime::wingvin() && matches!(&action, Action::Feature(words) if words.first().is_some_and(|word| word.eq_ignore_ascii_case("save"))) {
        return Err("Save transfer is unavailable on WingVIn".into());
    }
    #[cfg(wingvin)]
    if crate::runtime::wingvin() && matches!(&action, Action::Host { .. } | Action::Join { .. } | Action::HostPunch { .. }
        | Action::JoinPunch { .. } | Action::Assisted { .. }) {
        crate::wingvin::preflight(m)?;
    }
    match action {
        Action::Status => Ok(status_line(c)),
        Action::Assisted { .. } | Action::Discover => {
            let servers = coop_net::assist::stun_servers().map_err(|e| e.to_string())?;
            let pair = match action {
                Action::Assisted { host } => Some((host, coop_net::assist::Config::from_env().map_err(|e| e.to_string())?)),
                _ if servers.is_empty() => return Err("Set BC_STUN to IPv4:port first".into()),
                _ => None,
            };
            end_session(m, c, "a new session was started");
            crate::refresh_role(m, c, game::player_ped(m));
            let me = Me { name: c.settings.name.clone(), role: c.role, code: c.settings.code.clone(), version: version() };
            let (drive, timing) = link();
            let session = match pair {
                Some((host, config)) => Session::assisted(host, c.settings.port, me, timing, drive, config, &servers),
                None => Session::discover(c.settings.port, me, timing, drive, &servers),
            }.map_err(|e| format!("Cannot start network discovery: {e}"))?;
            let port = session.port();
            start_session(m, c, session);
            Ok(format!("Discovery active on UDP {port}. See Connect for status."))
        }
        Action::Suppressor(mode) => {
            if c.session.is_none() {
                return Err("Host or join before setting a weapon override".into());
            }
            let me = game::player_ped(m).ok_or("you are not in the world yet")?;
            let weapon = world::weapon(m, me);
            c.latch.set_suppressed(weapon, mode)?;
            Ok(format!("Suppressor sync {} for {weapon:08x}", mode.map_or("auto", on_off)))
        }
        Action::Typed(_) => Err("a typed command is run by the menu".into()),
        Action::Host { port, code } => {
            end_session(m, c, "a new session was started");
            if let Some(port) = port {
                c.settings.port = port;
            }
            if let Some(code) = code {
                c.settings.code = coop_net::clean_code(&code);
            }
            c.settings.save(m);
            // Console actions may start a session without opening the menu.
            crate::refresh_role(m, c, game::player_ped(m));
            let me = Me { name: c.settings.name.clone(), role: c.role, code: c.settings.code.clone(), version: version() };
            let (drive, timing) = link();
            let s = Session::host_on(c.settings.port, me, timing, drive).map_err(|e| {
                dlog!(Warn, "net", "can't listen on UDP port {}: {e} ({:?})", c.settings.port, e.kind());
                bind_message(c.settings.port, &e)
            })?;
            let port = s.port();
            dlog!(Info, "net", "hosting on UDP port {port} as {} ({:?}), session code {}", c.settings.name, c.role, if c.settings.code.is_empty() { "none" } else { "set" });
            start_session(m, c, s);
            Ok("Waiting for your friend. Open Address to share.".into())
        }
        Action::Join { address, code } => {
            let addr = parse_address(&address, DEFAULT_PORT).inspect_err(|e| dlog!(Warn, "net", "invalid join address: {}", crate::menu::connection_tip(e)))?;
            end_session(m, c, "a new session was started");
            if let Some(code) = code {
                c.settings.code = coop_net::clean_code(&code);
                c.settings.save(m);
            }
            // Console actions may start a session without opening the menu.
            crate::refresh_role(m, c, game::player_ped(m));
            let me = Me { name: c.settings.name.clone(), role: c.role, code: c.settings.code.clone(), version: version() };
            let (drive, timing) = link();
            let s = Session::join_on(addr, me, timing, drive).map_err(|e| {
                dlog!(Warn, "net", "can't open a UDP socket: {e} ({:?})", e.kind());
                format!("can't open a UDP socket: {e}")
            })?;
            dlog!(Info, "net", "joining as {} ({:?}) from local UDP port {}", c.settings.name, c.role, s.port());
            start_session(m, c, s);
            if let SocketAddr::V4(a) = addr { c.pending_host = Some((a, false)); }
            Ok("Joining your friend...".into())
        }
        Action::HostPunch { friend } => {
            let peer = parse_address(&friend, DEFAULT_PORT).inspect_err(|e| dlog!(Warn, "net", "invalid peer: {}", crate::menu::connection_tip(e)))?;
            end_session(m, c, "a new session was started");
            // Console actions may start a session without opening the menu.
            crate::refresh_role(m, c, game::player_ped(m));
            let me = Me { name: c.settings.name.clone(), role: c.role, code: c.settings.code.clone(), version: version() };
            let (drive, timing) = link();
            let s = Session::host_punch(c.settings.port, me, timing, drive, peer).map_err(|e| {
                dlog!(Warn, "net", "can't listen on UDP port {}: {e} ({:?})", c.settings.port, e.kind());
                bind_message(c.settings.port, &e)
            })?;
            dlog!(Info, "net", "hosting on UDP port {} with hole punching towards the friend (address kept out of the log)", s.port());
            start_session(m, c, s);
            Ok(format!("NAT punch active. Friend joins your public IPv4 on UDP {}.", c.settings.port))
        }
        Action::JoinPunch { address } => {
            let addr = parse_address(&address, DEFAULT_PORT).inspect_err(|e| dlog!(Warn, "net", "invalid host: {}", crate::menu::connection_tip(e)))?;
            end_session(m, c, "a new session was started");
            // Console actions may start a session without opening the menu.
            crate::refresh_role(m, c, game::player_ped(m));
            let me = Me { name: c.settings.name.clone(), role: c.role, code: c.settings.code.clone(), version: version() };
            let (drive, timing) = link();
            let s = Session::join_punch(addr, c.settings.port, me, timing, drive).map_err(|e| {
                dlog!(Warn, "net", "can't open a UDP socket: {e} ({:?})", e.kind());
                bind_message(c.settings.port, &e)
            })?;
            let local = s.port();
            dlog!(Info, "net", "joining with hole punching from local UDP port {}", s.port());
            start_session(m, c, s);
            if let SocketAddr::V4(a) = addr { c.pending_host = Some((a, true)); }
            if local != c.settings.port {
                Ok(format!("UDP {} busy. Using {local}. Host should punch your IP:{local}.", c.settings.port))
            } else {
                Ok(format!("NAT punch from UDP {local}. Waiting for host."))
            }
        }
        Action::Leave => {
            if c.session.is_none() {
                return Ok("not in a session".into());
            }
            end_session(m, c, "you left");
            Ok("left the session".into())
        }
        Action::Role(role) => {
            c.settings.role = role;
            c.settings.save(m);
            c.last_role_check = None;
            Ok(match role {
                Some(r) => format!("you play {} from now on", r.name()),
                None => "your role follows the character your story save plays".into(),
            })
        }
        Action::Name(name) => {
            c.settings.name = coop_net::clean_name(&name);
            c.settings.save(m);
            Ok(format!("your name is {} (used from the next session)", c.settings.name))
        }
        Action::Code(code) => {
            c.settings.code = coop_net::clean_code(&code);
            c.settings.save(m);
            Ok(if c.settings.code.is_empty() { "no session code".into() } else { "session code set (used from the next session)".to_owned() })
        }
        Action::SyncDisabled(mask) => {
            if c.session.is_some() { return Err("Disconnect before changing shared sync".into()); }
            c.roam.disabled = crate::roam::disabled_options(mask);
            c.settings.sync_disabled = c.roam.disabled;
            if !c.settings.save(m) { return Err("Applied locally. Save pending.".into()); }
            Ok("Synchronization preferences saved".into())
        }
        Action::SyncDefaults => {
            if c.session.is_some() { return Err("Disconnect before restoring sync defaults".into()); }
            c.roam.disabled = 0;
            c.settings.sync_disabled = 0;
            c.settings.world_sync = true;
            c.settings.air_sync = true;
            c.features.appearance.enabled = true;
            c.features.objects.enable_effects();
            c.features.crowd.reset_parts();
            let settings_saved = c.settings.save(m);
            let extras_saved = crate::feature::save_kept(m, &c.features, &mut c.kept, &mut c.extras_retry);
            if !settings_saved || !extras_saved { return Err("Defaults applied locally. Save pending.".into()); }
            Ok("Free Roam sync defaults restored. Money settings unchanged.".into())
        }
        Action::WorldSync(on) => {
            c.settings.world_sync = on;
            c.settings.save(m);
            if !on {
                c.world.release(m);
            }
            Ok(if on { "as a guest you follow the host's time and weather" } else { "you keep your own time and weather" }.into())
        }
        Action::AirSync(on) => {
            c.settings.air_sync = on;
            c.settings.save(m);
            if !on {
                c.world.release_air(m);
            }
            Ok(if on { "as a guest you follow the host's rain and wind too (experimental)" } else { "you keep your own rain and wind" }.into())
        }
        Action::Rule(rule, on) => {
            c.settings.set_rule(rule, on);
            c.settings.save(m);
            let guest = c.session.as_ref().is_some_and(|s| !s.view().hosting);
            dlog!(Info, "rules", "{} {} (as host){}", rule.name(), on_off(on), if guest { "; a guest now: the host's rules count" } else { "" });
            Ok(format!("{} {}{}", rule.name(), on_off(on), if guest { " when you host (the host's rules count now)" } else { "" }))
        }
        Action::Interface(prefs) => {
            c.settings.interface = prefs;
            prefs.apply(m);
            c.settings.save(m);
            Ok("Interface updated".into())
        }
        Action::Hud(on) => {
            c.settings.hud = on;
            c.settings.save(m);
            if !on {
                c.hud.clear(m);
            }
            Ok(format!("partner on the map and screen: {}", on_off(on)))
        }
        Action::ResetMe => {
            let me = game::player_ped(m).ok_or("you are not in the world yet")?;
            // A spectator camera left on would hold the view.
            c.features.spectate.reset(m, Some(me));
            Ok(c.team.reset_player(m, me))
        }
        Action::SelfTest => {
            if c.selftest.is_some() {
                return Err("the self-test is already running".into());
            }
            // Its results take the corner panel for a while.
            c.hud.clear(m);
            c.selftest = Some(selftest::SelfTest::default());
            dlog!(Info, "selftest", "asked for");
            Ok("self-test running: results top right in a few seconds".into())
        }
        Action::FieldTest => {
            let session = c.session.as_ref().ok_or("start a session first: the field test needs your partner")?;
            let view = session.view();
            if !view.hosting {
                return Err("the host starts the field test".into());
            }
            if view.status != Status::Connected || view.partner.as_ref().and_then(|p| p.state.as_ref()).is_none() {
                return Err("your partner isn't connected yet".into());
            }
            let me = game::player_ped(m).ok_or("you are not in the world yet")?;
            if world::vehicle_of(m, me).is_some() || c.team.downed() {
                return Err("get out of the car and up on your feet first".into());
            }
            c.hud.clear(m);
            c.field.start(m, session, me, c.settings.test_car, c.settings.test_police)
        }
        Action::FieldTestStop => {
            if !c.field.running() {
                return Err("the field test isn't running".into());
            }
            c.field.stop(m, c.session.as_ref(), "stopped by you");
            Ok("field test stopped".into())
        }
        Action::FieldTestLearn { police } => {
            let me = game::player_ped(m).ok_or("you are not in the world yet")?;
            let car = world::vehicle_of(m, me).ok_or(if police { "sit in a police car first" } else { "sit in a car first" })?;
            let model = world::model_of(m, car).filter(|m| *m != 0).ok_or("this car's model can't be read")?;
            if police {
                c.settings.test_police = model;
            } else {
                c.settings.test_car = model;
            }
            if !c.settings.save(m) { return Err("Field test model selected. Save pending.".into()); }
            dlog!(Info, "fieldtest", "saved {} model {model:016x}", if police { "police car" } else { "car" });
            Ok(format!("saved: the field test spawns this {} ({model:016x})", if police { "police car" } else { "car" }))
        }
        Action::GoToPartner => {
            let r = go_to_partner(m, c);
            match &r {
                Ok(t) => dlog!(Info, "tp", "{t}"),
                Err(t) => dlog!(Info, "tp", "not moved: {t}"),
            }
            r
        }
        Action::LogInfo => Ok(format!(
            "log: {}\nlevel {} (mod coop log level <error|warn|info|debug|trace>)\n{}",
            debug::path().map_or_else(|| "(no file)".into(), |p| p.display().to_string()),
            debug::level().name(),
            debug::summary()
        )),
        Action::LogLevel(level) => {
            debug::set_level(level);
            c.settings.log_level = level;
            c.settings.save(m);
            dlog!(Info, "log", "log level now {}", level.name());
            Ok(format!("log level {}", level.name()))
        }
        Action::LogTail(n) => {
            let lines = debug::recent(n.clamp(1, 200));
            Ok(if lines.is_empty() { "(nothing logged yet)".into() } else { lines.join("\n") })
        }
        Action::LogNew => {
            debug::close("a new log was asked for");
            let path = debug::open(m, c.settings.log_level);
            header(m, c);
            dlog!(Info, "log", "started on request; {}", status_line(c));
            Ok(format!("new log: {}", path.map_or_else(|| "(no file)".into(), |p| p.display().to_string())))
        }
        Action::InspectLook => {
            if c.session.is_some() {return Err("Leave the session before checking customization".into());}
            c.inspection.sample(m,c.profile)
        }
        Action::Mark(note) => Ok(mark(m, c, &note)),
        Action::Set(set) => {
            let text = c.settings.apply(set);
            c.settings.save(m);
            dlog!(Info, "settings", "{set:?}: {text}");
            Ok(text)
        }
        Action::Feature(words) => {
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            if let ["loot", args @ ..] = words.as_slice() {
                let me = game::player_ped(m).ok_or("Enter the game world first")?;
                if args == ["fence"] && !c.team.payments {
                    return Err("Both players must enable automatic fence credits before connecting".into());
                }
                return c.team.loot.command(args, me, world::money(m, me));
            }
            let result = c.features.all().into_iter().find_map(|f| f.command(&words)).unwrap_or_else(|| Err(USAGE.to_owned()));
            if result.is_ok() {
                crate::feature::save_kept(m, &c.features, &mut c.kept, &mut c.extras_retry);
            }
            result
        }
        Action::SafeReport => crate::report::safe_report(m, c),
        Action::Dump => {
            let d = dump(m, c);
            dlog!(Info, "dump", "asked for:\n{d}");
            Ok(d)
        }
    }
}

fn go_to_partner(m: &Mod, c: &Coop) -> Result<String, String> {
    let me = game::player_ped(m).ok_or("you are not in the world yet")?;
    let p = c.session.as_ref().and_then(|s| s.view().partner).ok_or("no partner in this session")?;
    let s = p.state.ok_or("nothing heard from your partner yet")?;
    if s.vehicle.is_some() {
        return Err(format!("{} is in a vehicle: wait until they are on foot", p.name));
    }
    let (dx, dy) = world::forward(s.heading);
    // Two metres behind them, a little above the ground so we land on it.
    let to = Vector3::new(s.pos[0] - dx * 2.0, s.pos[1] - dy * 2.0, s.pos[2] + 0.5);
    let from = world::coords(m, me);
    game::teleport(m, me, to).ok_or("the game did not move you")?;
    Ok(format!("you are with {} (moved from {} to {})", p.name, from.map_or("?".into(), debug::v), debug::v(to)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::KeyFor;
    use crate::{companion, follow};
    use larp_mod_api::vk;

    #[test]
    fn commands_parse() {
        assert_eq!(parse_command("suppressor on"), Ok(Action::Suppressor(Some(true))));
        assert_eq!(parse_command("suppressor off"), Ok(Action::Suppressor(Some(false))));
        assert_eq!(parse_command("suppressor auto"), Ok(Action::Suppressor(None)));
        assert!(parse_command("suppressor maybe").is_err());
        assert_eq!(parse_command(""), Ok(Action::Status));
        assert_eq!(parse_command("host"), Ok(Action::Host { port: None, code: None }));
        assert_eq!(parse_command("host 4000 abc"), Ok(Action::Host { port: Some(4000), code: Some("abc".into()) }));
        assert!(parse_command("host lots").is_err());
        assert_eq!(parse_command("join 1.2.3.4:5 x"), Ok(Action::Join { address: "1.2.3.4:5".into(), code: Some("x".into()) }));
        assert_eq!(parse_command("role LUCIA"), Ok(Action::Role(Some(Role::Lucia))));
        assert_eq!(parse_command("role auto"), Ok(Action::Role(None)));
        assert!(parse_command("role trevor").is_err());
        assert_eq!(parse_command("name Ana Bel"), Ok(Action::Name("Ana Bel".into())));
        assert_eq!(parse_command("code none"), Ok(Action::Code(String::new())));
        assert_eq!(parse_command("sync off"), Ok(Action::WorldSync(false)));
        assert_eq!(parse_command("sync air on"), Ok(Action::AirSync(true)));
        assert_eq!(parse_command("sync air off"), Ok(Action::AirSync(false)));
        assert!(parse_command("sync air maybe").is_err());
        assert_eq!(parse_command("tp"), Ok(Action::GoToPartner));
        assert_eq!(parse_command("rule ff on"), Ok(Action::Rule(Rule::FriendlyFire, true)));
        assert_eq!(parse_command("rule MONEY off"), Ok(Action::Rule(Rule::Money, false)));
        assert!(parse_command("rule speed on").is_err());
        assert!(parse_command("rule revive maybe").is_err());
        assert_eq!(parse_command("hud off"), Ok(Action::Hud(false)));
        assert_eq!(parse_command("reset"), Ok(Action::ResetMe));
        assert_eq!(parse_command("selftest"), Ok(Action::SelfTest));
        assert_eq!(parse_command("fieldtest"), Ok(Action::FieldTest));
        assert_eq!(parse_command("fieldtest stop"), Ok(Action::FieldTestStop));
        assert_eq!(parse_command("fieldtest learn police"), Ok(Action::FieldTestLearn { police: true }));
        assert!(parse_command("fieldtest nonsense").is_err());
        assert_eq!(parse_command("dance now"), Ok(Action::Feature(vec!["dance".into(), "now".into()])));
        assert!(parse_command("role").is_err(), "a built-in word stays built in");
        assert_eq!(parse_command("punch host 1.2.3.4"), Ok(Action::HostPunch { friend: "1.2.3.4".into() }));
        assert_eq!(parse_command("punch join 1.2.3.4"), Ok(Action::JoinPunch { address: "1.2.3.4".into() }));
        assert!(parse_command("punch").is_err());
        assert_eq!(parse_command("pair host"), Ok(Action::Assisted { host: true }));
        assert_eq!(parse_command("pair join"), Ok(Action::Assisted { host: false }));
        assert_eq!(parse_command("discover"), Ok(Action::Discover));
        assert_eq!(parse_command("set down_health 40"), Ok(Action::Set(Set::DownHealth(40))));
        assert_eq!(parse_command("set bleed_out 60"), Ok(Action::Set(Set::BleedOut(60))));
        assert_eq!(parse_command("set spectate off"), Ok(Action::Set(Set::Spectate(false))));
        assert_eq!(parse_command("set ping_key K"), Ok(Action::Set(Set::Key(KeyFor::Ping, vk::key('k')))));
        assert_eq!(parse_command("set companion_perschar LOG"), Ok(Action::Set(Set::CompanionPerschar(companion::Perschar::Log))));
        assert_eq!(parse_command("set follow_strict_vodka exit"), Ok(Action::Set(Set::FollowStrictVodka(follow::Vodka::Exit))));
        assert!(parse_command("set companion_perschar maybe").is_err());
        assert!(parse_command("set follow_strict_vodka kill").is_err());
        assert!(parse_command("set bleed_out 5").is_err());
        assert!(parse_command("set nothing 1").is_err());
        assert!(parse_command("set").is_err());
    }

    #[test]
    fn debug_commands_parse() {
        assert_eq!(parse_command("mark"), Ok(Action::Mark(String::new())));
        assert_eq!(parse_command("mark car went flying"), Ok(Action::Mark("car went flying".into())));
        assert_eq!(parse_command("dump"), Ok(Action::Dump));
        assert_eq!(parse_command("log"), Ok(Action::LogInfo));
        assert_eq!(parse_command("log level TRACE"), Ok(Action::LogLevel(Level::Trace)));
        assert!(parse_command("log level loud").is_err());
        assert_eq!(parse_command("log tail"), Ok(Action::LogTail(20)));
        assert_eq!(parse_command("log tail 50"), Ok(Action::LogTail(50)));
        assert_eq!(parse_command("log new"), Ok(Action::LogNew));
    }

    #[test]
    fn port_diagnostics_distinguish_busy_and_denied() {
        use std::io::ErrorKind;
        assert!(bind_message(32000, &ErrorKind::AddrInUse.into()).contains("32000 busy"));
        assert!(bind_message(31000, &ErrorKind::PermissionDenied.into()).contains("31000 denied"));
    }

    #[test]
    fn addresses_take_the_default_port_when_none_is_given() {
        assert_eq!(parse_address("10.0.0.2", 30140), Ok("10.0.0.2:30140".parse().unwrap()));
        assert_eq!(parse_address("10.0.0.2:4000", 30140), Ok("10.0.0.2:4000".parse().unwrap()));
        for addr in ["[::1]:4000","0.0.0.0","255.255.255.255","224.0.0.1","10.0.0.2:0"] {
            assert!(parse_address(addr,30140).is_err());
        }
        assert_eq!(parse_address("localhost", 30140).map(|a| a.port()), Ok(30140));
        assert!(parse_address("no such host.invalid", 30140).is_err());
    }
}
