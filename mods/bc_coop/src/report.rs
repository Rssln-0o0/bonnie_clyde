//! What goes in the log about the mod's own state: the header, changes in
//! what each player does, frame timing, the link's numbers, marks and
//! dumps.

use std::time::{Duration, Instant};

use coop_net::{NetStats, PROTOCOL, PlayerState, Session};
use larp_mod_api::{Mod, Vector3, game};

use crate::debug::{self, Level, dlog};
use crate::settings::{describe_rules, key_name};
use crate::commands::status_line;
use crate::{Coop, SNAPSHOT_EVERY, STATS_EVERY, vicehook, world};

/// Only fixed labels and counters. Never copy log lines or settings into this report.
pub(crate) fn safe_report(c: &Coop) -> Result<String, String> {
    let path = debug::path().ok_or("Enable logging first")?.with_file_name("bc_coop_diagnostics.txt");
    let mut data = format!(
        "Bonnie & Clyde {}\nprotocol={}\nsync={}\nchannels={}\nwarnings={}\nrecoveries={}\nrefresh_requests={}\nsuppressed_hits={}\nsites={}\nbalance_changes={}\nledger_ready={}\npayment_pending={}\n",
        env!("CARGO_PKG_VERSION"), PROTOCOL, c.monitor.label(), c.roam.channels,
        c.monitor.warnings, c.monitor.recoveries, c.features.crowd.repairs, c.roam.suppressed,
        c.features.objects.site_count(), c.team.balance_changes, c.team.loot.ready,
        c.team.loot.mine.deposit > 0,
    );
    data.push_str(&format!("replica_on_peer={}\nmission_guard={:?}\nappearance_negotiated={}\n",
        c.roam.remote_status(), c.roam.local_guard, c.roam.allows(crate::roam::APPEARANCE)));
    data.push_str(&format!("manual_requests={}\nmanual_skipped={}\n",
        c.roam.recovery.accepted, c.roam.recovery.skipped));
    data.push_str(&format!("sync_budget={}\n", c.budget.summary()));
    if let Some(n) = c.missing_natives { data.push_str(&format!("missing_natives={n}\n")); }
    let counts = &c.partner.counts;
    data.push_str(&format!("replica_phase={}\nvehicle_phase={}\ncharacter_spawns={}\nvehicle_spawns={}\ncharacter_refreshes={}\nvanished={}\nvehicles_retained={}\n",
        c.partner.lifecycle(), c.partner.car_status(), counts.ped_spawns, counts.car_spawns,
        counts.repairs, counts.vanished, counts.retained));
    if let Some(session) = &c.session {
        let stats = session.stats();
        let view = session.view();
        data.push_str(&format!("link_quality={}\n", stats.quality(view.partner.as_ref())));
        if let Some(p) = &view.partner {
            data.push_str("compatibility_scope=current\n");
            data.push_str(&crate::compatibility::Report::read(c, p, view.hosting).export());
        } else if let Some(last) = &c.last_compatibility {
            data.push_str("compatibility_scope=last_sample\n");
            data.push_str(&last.export());
        }
        data.push_str(&network_summary(&stats, session.send_errors()));
    } else if let Some(previous) = &c.last_network {
        data.push_str(previous);
        if let Some(last) = &c.last_compatibility {
            data.push_str("compatibility_scope=last_sample\n");
            data.push_str(&last.export());
        }
    }
    std::fs::write(path, data).map_err(|_| "Could not write diagnostics")?;
    Ok("Saved bc_coop_diagnostics.txt in logs".into())
}

// Never include endpoint addresses, session IDs, player names or free-text errors.
pub(crate) fn network_summary(st: &NetStats, errors: u64) -> String {
    let ms = |d: Option<Duration>| d.map_or_else(|| "none".to_owned(), |t| t.as_millis().to_string());
    format!("state_stalls={}\nlast_state_gap_ms={}\nlast_rejoin_ms={}\nnetwork={}\nhello_attempts={}\nprobes_out={}\nprobes_in={}\nunreachable={}\ntimeouts={}\npeer_restarts={}\n",
        st.state_stalls, ms(st.last_state_gap), ms(st.last_rejoin),
        stats_line(st, errors), st.hello_attempts, st.punch_sent, st.punch_received, st.closed_replies, st.timeouts, st.peer_restarts)
}

#[test]
fn network_export_excludes_observed_address_and_session_id() {
    let st = NetStats { mapped: Some("203.0.113.3:49999".parse().unwrap()), session_id: Some(987654321),
        route: Some("Relay"), hello_attempts: 4, ..NetStats::default() };
    let data = network_summary(&st, 0);
    assert!(data.contains("Relay") && data.contains("hello_attempts=4"));
    assert!(!data.contains("203.0.113.3") && !data.contains("49999") && !data.contains("987654321"));
}

/// What a player is doing, to log when it changes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Seen {
    model: u64,
    vehicle: Option<(u64, i8)>,
    scene: bool,
    dead: bool,
}

impl Seen {
    pub(crate) fn of(s: &PlayerState) -> Seen {
        Seen { model: s.model, vehicle: s.vehicle.as_ref().map(|v| (v.model, v.seat)), scene: s.scene, dead: s.dead }
    }
}

/// Logs what changed between `was` and `now` for `who`.
pub(crate) fn note_changes(who: &str, was: &mut Option<Seen>, now: Option<Seen>) {
    match (*was, now) {
        (None, Some(n)) => dlog!(Info, "state", "{who}: model {:016x}, vehicle {:?}, cutscene {}, dead {}", n.model, n.vehicle, n.scene, n.dead),
        (Some(_), None) => dlog!(Info, "state", "{who}: no longer in the world"),
        (Some(o), Some(n)) => {
            if o.model != n.model {
                dlog!(Info, "state", "{who}: model {:016x} -> {:016x}", o.model, n.model);
            }
            if o.vehicle != n.vehicle {
                match (o.vehicle, n.vehicle) {
                    (None, Some((model, seat))) => dlog!(Info, "state", "{who}: got into vehicle {model:016x}, seat {seat}"),
                    (Some(_), None) => dlog!(Info, "state", "{who}: on foot"),
                    (_, Some((model, seat))) => dlog!(Info, "state", "{who}: now vehicle {model:016x}, seat {seat}"),
                    _ => {}
                }
            }
            if o.scene != n.scene {
                dlog!(Info, "state", "{who}: {}", if n.scene { "cutscene or fade started" } else { "cutscene or fade over" });
            }
            if o.dead != n.dead {
                dlog!(Info, "state", "{who}: {}", if n.dead { "died" } else { "alive again" });
            }
        }
        (None, None) => {}
    }
    *was = now;
}

/// Frame timing: how often the game ticks the mod, and how long the mod's
/// own work takes.
#[derive(Default)]
pub(crate) struct Perf {
    last_tick: Option<Instant>,
    ticks: u32,
    gap_sum_ms: f64,
    gap_max_ms: f32,
    work_sum_ms: f64,
    work_max_ms: f32,
    last_slow: Option<Instant>,
}

impl Perf {
    pub(crate) fn tick(&mut self) {
        if let Some(t) = self.last_tick {
            let gap = t.elapsed().as_secs_f32() * 1000.0;
            if gap > 1000.0 {
                dlog!(Info, "perf", "no tick for {:.1} s (a loading screen, the pause menu or a freeze)", gap / 1000.0);
            } else if gap > 250.0 {
                dlog!(Debug, "perf", "hitch: {gap:.0} ms between ticks");
            }
            self.ticks += 1;
            self.gap_sum_ms += f64::from(gap);
            self.gap_max_ms = self.gap_max_ms.max(gap);
        }
        self.last_tick = Some(Instant::now());
    }

    pub(crate) fn work(&mut self, ms: f32) {
        self.work_sum_ms += f64::from(ms);
        self.work_max_ms = self.work_max_ms.max(ms);
        if ms > 10.0 && self.last_slow.is_none_or(|t| t.elapsed() > STATS_EVERY) {
            self.last_slow = Some(Instant::now());
            dlog!(Debug, "perf", "slow tick: the mod's own work took {ms:.1} ms");
        }
    }

    /// The numbers since the last report, and starts again.
    fn report(&mut self) -> String {
        let n = f64::from(self.ticks.max(1));
        let line = format!(
            "{} ticks, {:.1} ms apart on average (worst {:.0} ms); mod work {:.2} ms average, worst {:.1} ms",
            self.ticks,
            self.gap_sum_ms / n,
            self.gap_max_ms,
            self.work_sum_ms / n,
            self.work_max_ms
        );
        *self = Perf { last_tick: self.last_tick, last_slow: self.last_slow, ..Perf::default() };
        line
    }
}

/// The first lines of a log: what runs, where, with what settings.
pub(crate) fn header(m: &Mod, c: &Coop) {
    let build = env!("COOP_BUILD_UNIX").parse::<u64>().unwrap_or(0) * 1000;
    dlog!(Info, "mod", "Bonnie & Clyde {} (protocol {PROTOCOL}), built {}", env!("CARGO_PKG_VERSION"), debug::utc(build));
    dlog!(Info, "mod", "this PC's clock {}, {} {}, process {}", debug::utc(debug::unix_ms()), std::env::consts::OS, std::env::consts::ARCH, std::process::id());
    match vicehook::describe() {
        Some(host) => dlog!(Info, "mod", "running as a ViceHook plugin: {host}; the link is read each frame"),
        None => dlog!(Info, "mod", "running as a larp mod (larp-mod-api {})", larp_mod_api::VERSION),
    }
    dlog!(Info, "mod", "data folder {}", m.data_dir().display());
    dlog!(Info, "mod", "settings: {}", c.settings.describe());
    dlog!(Info, "mod", "log level {}; {} opens the menu, {} marks a moment in both players' logs", debug::level().name(), key_name(c.settings.menu_key), key_name(c.settings.mark_key));
}

pub(crate) fn drain_trace(s: &Session) {
    for line in s.trace() {
        dlog!(Info, "link", "{line}");
    }
}

pub(crate) fn stats_line(st: &NetStats, send_errors: u64) -> String {
    let ms = |v: Option<f32>| v.map_or("?".into(), |v| format!("{v:.1}"));
    format!(
        "recent state gaps {}, route {} ({} changes), coordinator {}, mapping {}, control errors {}/{}, dropped frames {}, RTT variation {} ms, refreshes {}, recovered {}/{}; rtt {} ms (avg {}, worst {:.1}); sent {} ({} B, {send_errors} refused by Windows); received {} ({} B); their states {} (missed {}, late {}, impossible {}); bad {}, foreign {}, refused hellos {}; pings {}/pongs {}",
        st.recent_gap_pct.map_or_else(|| "measuring".to_string(), |p| format!("{p:.1}%")),
        st.route.unwrap_or("direct"), st.route_changes, st.coordinator.unwrap_or("off"), st.mapping.unwrap_or("off"),
        st.registration_errors, st.discovery_errors, st.discarded_frames, ms(st.jitter_ms), st.refreshes, st.recoveries, st.timeouts + st.peer_restarts,
        ms(st.rtt_last_ms),
        ms(st.rtt_avg_ms),
        st.rtt_max_ms,
        st.sent,
        st.sent_bytes,
        st.received,
        st.received_bytes,
        st.states,
        st.states_missed,
        st.states_late,
        st.states_insane,
        st.bad,
        st.foreign,
        st.refused,
        st.pings,
        st.pongs
    )
}

/// Marks this moment in both logs, with everything the mod knows.
pub(crate) fn mark(m: &Mod, c: &mut Coop, note: &str) -> String {
    c.marks += 1;
    let id = c.marks;
    let note = coop_net::clean_note(note);
    let sent = c.session.as_ref().is_some_and(|s| s.send_mark(id, &note));
    dlog!(Info, "mark", "MARK #{id} by {} (here): {}", c.settings.name, if note.is_empty() { "(no note)" } else { &note });
    let d = dump(m, c);
    dlog!(Info, "dump", "at mark #{id} by {}:\n{d}", c.settings.name);
    debug::flush();
    m.notify(&format!("co-op: marked #{id}{}", if sent { " in both logs" } else { "" }), 4000);
    format!("marked #{id}{}: note what you saw and when", if sent { " in both players' logs" } else { " in your log" })
}

pub(crate) fn describe_me(s: &PlayerState) -> String {
    let speed = (s.vel[0] * s.vel[0] + s.vel[1] * s.vel[1]).sqrt();
    let mut out = format!("at {} heading {:.0} speed {speed:.1} m/s model {:016x}", debug::a3(s.pos), s.heading, s.model);
    out.push_str(&format!(" health {}/{} flags {:#06x} weapon {:08x}", s.health, s.max_health, s.flags, s.weapon));
    if let Some(a) = s.aim {
        out.push_str(&format!(" aim {}", debug::a3(a)));
    }
    if s.suppressed {
        out.push_str(" suppressed");
    }
    if s.has(coop_net::flags::RELOADING) {
        out.push_str(" reloading");
    }
    if s.quiet_shots > 0 {
        out.push_str(&format!(" quiet shots {}", s.quiet_shots));
    }
    if s.shots > 0 {
        out.push_str(&format!(" shots {}", s.shots));
    }
    if s.wanted > 0 {
        out.push_str(&format!(" wanted {}", s.wanted));
    }
    if let Some(w) = s.waypoint {
        out.push_str(&format!(" waypoint {}", debug::a3(w)));
    }
    if let Some(v) = &s.vehicle {
        out.push_str(&format!(" in {:016x} seat {} at {} rot {}", v.model, v.seat, debug::a3(v.pos), debug::a3(v.rot)));
        if v.seat == -1 {
            out.push_str(&format!(" doors {:06b} engine {} body {:?} siren {}", v.doors, v.engine, v.body, v.siren));
        }
    }
    if s.scene {
        out.push_str(" [cutscene]");
    }
    if s.dead {
        out.push_str(" [dead]");
    }
    out
}

/// Everything the mod knows now, several lines.
pub(crate) fn dump(m: &Mod, c: &Coop) -> String {
    let mut out = Vec::new();
    out.push(format!("status: {}", status_line(c)));
    out.push(format!("sync: {}, replica error {:?} m, warnings {}, recoveries {}",
        c.monitor.label(), c.monitor.error, c.monitor.warnings, c.monitor.recoveries));
    out.push(format!("settings: {}", c.settings.describe()));
    out.push(format!("role {:?}; local cutscene {}", c.role, c.local_scene));
    let me = game::player_ped(m);
    out.push(format!("me: ped {}; {}", me.map_or("none".into(), |g| g.to_string()), c.me_state.as_ref().map_or("no sample".into(), describe_me)));
    if let Some(s) = &c.session {
        let v = s.view();
        out.push(format!("link: {:?}, hosting {}, port {}, session {:?}", v.status, v.hosting, v.port, s.stats().session_id.map(|i| format!("{i:016x}"))));
        out.push(format!("net: {}", stats_line(&s.stats(), s.send_errors())));
        if let Some(p) = &v.partner {
            out.push(crate::compatibility::Report::read(c, p, v.hosting).export());
            out.push(format!(
                "partner: {} ({:?}) at {}, heard {:.2} s ago, state #{:?} {:.2} s old",
                p.name,
                p.role,
                p.addr,
                p.heard_ago.as_secs_f32(),
                p.state_seq,
                p.state_age.map_or(-1.0, |a| a.as_secs_f32())
            ));
            out.push(format!("partner state: {}", p.state.as_ref().map_or("none".into(), describe_me)));
            out.push(format!("host world: {:?}", p.world));
            out.push(format!("stand-in: {}", c.partner.describe(m, p.state.as_ref())));
        }
    }
    out.push(format!("stand-in totals: {:?}", c.partner.counts));
    for f in c.features.all_ref() {
        out.push(format!("{}: {}", f.name(), f.describe()));
    }
    let field = c.field.describe();
    if !field.is_empty() {
        out.push(field);
    }
    out.push(format!("team: down {}, rules in play {:?}; totals {:?}", c.team.downed(), c.rules_seen.map(describe_rules), c.team.counts));
    out.push(format!("this game's clock {:?}, weather {:?}", world::clock(m), world::weather(m)));
    out.push(format!("log: {}", debug::summary().replace('\n', "; ")));
    out.join("\n")
}

/// Once a second, both players and the stand-in; every few seconds the
/// link's and the frame's numbers.
pub(crate) fn snapshot(m: &Mod, c: &mut Coop, partner: Option<&coop_net::PartnerView>) {
    if !debug::enabled(Level::Debug) {
        return;
    }
    if c.last_snapshot.is_none_or(|t| t.elapsed() >= SNAPSHOT_EVERY) {
        c.last_snapshot = Some(Instant::now());
        let me = c.me_state.as_ref().map_or("no player".into(), describe_me);
        match partner {
            None => dlog!(Debug, "snap", "me {me}"),
            Some(p) => {
                let them = p.state.as_ref().map_or("no state yet".into(), describe_me);
                let gap = match (&c.me_state, &p.state) {
                    (Some(a), Some(b)) => format!("{:.1} m apart", world::flat_distance(v3(a.pos), v3(b.pos))),
                    _ => "?".into(),
                };
                dlog!(
                    Debug,
                    "snap",
                    "me {me} | {} #{:?} {:.0} ms old: {them} | {gap} | stand-in {}",
                    p.name,
                    p.state_seq,
                    p.state_age.map_or(-1.0, |a| a.as_secs_f32() * 1000.0),
                    c.partner.describe(m, p.state.as_ref())
                );
            }
        }
    }
    if c.last_stats.is_none_or(|t| t.elapsed() >= STATS_EVERY) {
        let secs = c.last_stats.map_or(STATS_EVERY.as_secs_f32(), |t| t.elapsed().as_secs_f32()).max(0.001);
        c.last_stats = Some(Instant::now());
        dlog!(Debug, "perf", "{} | session {}", c.perf.report(), c.budget.summary());
        if let Some(s) = &c.session {
            let st = s.stats();
            let b = &c.stats_before;
            dlog!(
                Debug,
                "netstat",
                "{:.1} states/s in, {:.1} packets/s out, {:.0} B/s out, {:.0} B/s in; {}",
                (st.states - b.states.min(st.states)) as f32 / secs,
                (st.sent - b.sent.min(st.sent)) as f32 / secs,
                (st.sent_bytes - b.sent_bytes.min(st.sent_bytes)) as f32 / secs,
                (st.received_bytes - b.received_bytes.min(st.received_bytes)) as f32 / secs,
                stats_line(&st, s.send_errors())
            );
            c.stats_before = st;
        }
    }
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_noticed() {
        let mut was = None;
        let walking = Seen { model: 1, vehicle: None, scene: false, dead: false };
        note_changes("me", &mut was, Some(walking));
        assert_eq!(was, Some(walking));
        let driving = Seen { vehicle: Some((7, -1)), ..walking };
        note_changes("me", &mut was, Some(driving));
        assert_eq!(was, Some(driving));
        note_changes("me", &mut was, None);
        assert_eq!(was, None);
    }
}
