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
pub(crate) fn safe_report(m: &Mod, c: &Coop) -> Result<String, String> {
    let data = if c.session.is_some() { snapshot_report(c) }
        else { c.last_safe_report.clone().ok_or("No session to report")? };
    let dir = m.data_dir().join("logs");
    if !dir.is_absolute() { return Err("Local logs folder unavailable".into()); }
    std::fs::create_dir_all(&dir).map_err(|_| "Cannot open local logs folder")?;
    save_report(&dir, &data)
}

fn save_report(dir: &std::path::Path, data: &str) -> Result<String, String> {
    use std::io::Write;
    for index in 0..1000 {
        let file = if index == 0 { "bc_coop_diagnostics.txt".to_owned() }
            else { format!("bc_coop_diagnostics_{index:03}.txt") };
        let mut output = match std::fs::File::create_new(dir.join(&file)) {
            Ok(f) => f,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("Could not create report in logs".into()),
        };
        if output.write_all(data.as_bytes()).and_then(|()| output.flush()).is_err() {
            drop(output);
            let _ = std::fs::remove_file(dir.join(&file));
            return Err("Could not finish report. Check free disk space.".into());
        }
        return Ok(format!("Saved {file} in logs"));
    }
    Err("Move older reports out of logs first".into())
}

pub(crate) fn snapshot_report(c: &Coop) -> String {
    let mut data = format!(
        "Bonnie & Clyde {}\nprotocol={}\nsync={}\nchannels={}\nwarnings={}\nsync_recoveries={}\nrefresh_requests={}\nsuppressed_hits={}\nsites={}\nbalance_changes={}\nledger_ready={}\npayment_pending={}\n",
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
    data.push_str(&format!("missing_natives={}\n",
        c.missing_natives.map_or_else(|| "unknown".to_owned(), |n| n.to_string())));
    data.push_str(&c.features.appearance.parts_report());
    data.push_str(&format!("slow_drive_samples={}\n", c.transit.slow_windows));
    c.paired.append(&mut data);
    data.push_str(&c.pacing.report());
    data.push_str(&c.features.logshare.timing());
    data.push_str(&c.features.doors.diagnostics());
    data.push_str(&c.features.crowd.encounters());
    data.push_str(&c.features.objects.site_report());
    data.push_str(&format!("wanted_changes={}\nwanted_raise_requests={}\nscripted_alarm=unobserved\n",
        c.team.counts.wanted_changes, c.team.counts.reports));
    let counts = &c.partner.counts;
    data.push_str(&format!("foot_samples={}\nfoot_active_ms={}\nfoot_raw_over_6m={}\nfoot_render_over_6m={}\nfoot_forward_m={:.1}\nfoot_catchups={}\nfoot_snaps={}\nfoot_repeats_5s={}\n",
        counts.foot_samples, counts.foot_active.as_millis(), counts.foot_raw_over,
        counts.foot_render_over, counts.foot_progress_m, counts.foot_catchups, counts.foot_corrections, counts.foot_repeats));
    if !counts.foot_active.is_zero() {
        data.push_str(&format!("foot_snaps_per_min={:.2}\nfoot_repeats_per_min={:.2}\n",
            counts.foot_corrections as f64 * 60.0 / counts.foot_active.as_secs_f64(),
            counts.foot_repeats as f64 * 60.0 / counts.foot_active.as_secs_f64()));
    }
    data.push_str(&format!("replica_phase={}\nvehicle_phase={}\ncharacter_spawns={}\nvehicle_spawns={}\ncharacter_refreshes={}\nvanished={}\nvehicles_retained={}\n",
        c.partner.lifecycle(), c.partner.car_status(), counts.ped_spawns, counts.car_spawns,
        counts.repairs, counts.vanished, counts.retained));
    if let Some(session) = &c.session {
        let stats = session.stats();
        let view = session.view();
        data.push_str(&format!("displaced_hit_samples={}\nexpired_hit_samples={}\n", c.roam.displaced_hits, c.roam.expired_hits));
        let r = &c.rewind;
        data.push_str(&format!("rewind_accepted={}\nrewind_expired={}\nrewind_missed={}\nnative_fallback={}\nclock_fallback={}\nrays={}\nquiet_rays={}\nswings={}\nhead={}\ntorso={}\nlimb={}\nblast_exposures={}\nvisual_only={}\nwire_rejected={}\nwire_repeats={}\n",
            r.accepted, r.stale, r.missed, r.fallback, r.clock_fallback, r.rays, r.quiet_rays, r.swings,
            r.head, r.torso, r.limb, r.blasts, r.visual_only, stats.rejected_combat, stats.repeated_combat));
        data.push_str(&format!("crowd_blast_exposed={}\ncrowd_blast_late={}\n", r.crowd_exposed, r.crowd_entered));
        let policy = &c.transit.policy;
        let mut times: Vec<_> = policy.times.iter().copied().collect();
        times.sort_unstable();
        let percentile = |pct: usize| times.get((times.len()*pct).div_ceil(100).saturating_sub(1))
            .map_or_else(|| "unknown".to_owned(), |n| n.to_string());
        let role = if view.hosting { "host" } else { "guest" };
        let runtime = crate::runtime::name();
        let duration = match c.session_started.map(|start| start.elapsed().as_secs()) {
            None => "unknown",
            Some(0..=59) => "under_1m",
            Some(60..=599) => "1_to_10m",
            Some(600..=3599) => "10_to_60m",
            Some(3600..=7199) => "1_to_2h",
            Some(_) => "2h_plus",
        };
        data.push_str(&format!("duration_bucket={duration}\nconnection={}\n",
            status_category(&view.status, &stats)));
        data.push_str("observed=rtt_samples,traffic,stalls,counters\nestimated=profile,link_quality,jitter_ms,gap_pct\n");
        data.push_str(&format!("registration_errors={}\ndiscovery_errors={}\ndiscarded_frames={}\n",
            stats.registration_errors, stats.discovery_errors, stats.discarded_frames));
        data.push_str(&format!("schema=3\nrole={role}\nruntime={runtime}\nprofile={}\nreduced_scans={}\npolicy_changes={}\nrtt_samples={}\nrtt_p50_ms={}\nrtt_p95_ms={}\nbuffer_ms={}\ninterpolated_frames={}\nextrapolated_frames={}\nlarge_car_corrections={}\nlate_damage_matches={}\n",
            policy.label(), policy.busy(), policy.changes, times.len(), percentile(50), percentile(95),
            c.transit.delay_ms(), c.transit.interpolated, c.transit.underruns, c.transit.large_corrections, c.roam.late_matches));
        let ms = |d: Option<Duration>| d.map_or_else(|| "unknown".to_owned(), |t| t.as_millis().to_string());
        data.push_str(&format!("last_batch_oldest_ms={}\nmotion_evictions={}\nsend_interval_ms={}\n",
            ms(stats.oldest_motion_age), stats.motion_evictions, ms(stats.last_send_interval)));
        data.push_str(&format!("link_quality={}\n", stats.quality(view.partner.as_ref())));
        if let Some(p) = &view.partner {
            data.push_str("compatibility_scope=current\n");
            data.push_str(&crate::compatibility::Report::read(c, p, view.hosting).export());
        } else if let Some(last) = &c.last_compatibility {
            data.push_str("compatibility_scope=last_sample\n");
            data.push_str(&last.export());
        } else {
            data.push_str("compatibility_scope=unknown\nbuild_check=unknown\npeer_runtime=unknown\n");
        }
        data.push_str(&network_summary(&stats, session.send_errors()));
    }
    data
}

// A closed reason can be supplied by a peer. Never forward its text.
fn status_category(status: &coop_net::Status, stats: &NetStats) -> &'static str {
    use coop_net::Status;
    match status {
        Status::Closed(_) if stats.join_refusals > 0 => "refused",
        Status::Closed(_) if stats.join_timeouts > 0 => "join_timeout",
        Status::Closed(_) => "closed",
        Status::Connected => "connected",
        Status::Waiting | Status::Connecting if stats.recovering => "recovering",
        Status::Waiting => "waiting",
        Status::Connecting => "connecting",
    }
}

// Never include endpoint addresses, session IDs, player names or free-text errors.
pub(crate) fn network_summary(st: &NetStats, errors: u64) -> String {
    let ms = |d: Option<Duration>| d.map_or_else(|| "unknown".to_owned(), |t| t.as_millis().to_string());
    let route = match st.route {
        Some("Relay") => "Relay",
        Some("Discovering") => "Discovering",
        Some("Direct UDP") => "Direct UDP",
        None if st.states > 0 || st.last_pong.is_some() => "Direct UDP",
        _ => "unknown",
    };
    let number = |v: Option<f32>| v.filter(|x| x.is_finite()).map_or_else(|| "unknown".to_owned(), |x| format!("{x:.1}"));
    let mut text = format!("route={route}\nworker={}\nframe_stalls={}\nlongest_frame_ms={}\nstate_stalls={}\nlast_state_gap_ms={}\nlast_rejoin_ms={}\nexpired_effects={}\npoll_limits={}\nqueue_peak={}\nqueue_drops={}\nmerged_refreshes={}\n",
        st.threaded, st.frame_stalls, ms(st.longest_frame_gap), st.state_stalls, ms(st.last_state_gap), ms(st.last_rejoin),
        st.expired_effects, st.poll_limits, st.queue_peak, st.queue_drops, st.merged_requests);
    text.push_str(&format!("join_refusals={}\njoin_timeouts={}\n", st.join_refusals, st.join_timeouts));
    text.push_str(&format!("hello_attempts={}\nprobes_out={}\nprobes_in={}\nunreachable={}\ntimeouts={}\npeer_restarts={}\nsend_errors={errors}\nnetwork_recoveries={}\nrefusals={}\ninvalid_packets={}\nroute_changes={}\n",
        st.hello_attempts, st.punch_sent, st.punch_received, st.closed_replies, st.timeouts, st.peer_restarts,
        st.recoveries, st.refused, st.bad, st.route_changes));
    text.push_str(&format!("rtt_average_ms={}\njitter_ms={}\ngap_pct={}\nsent_bytes={}\nreceived_bytes={}\nstates={}\nmissed={}\nlate={}\n",
        number(st.rtt_avg_ms), number(st.jitter_ms), number(st.recent_gap_pct), st.sent_bytes, st.received_bytes,
        st.states, st.states_missed, st.states_late));
    text
}

#[test]
fn report_does_not_copy_free_text_or_overwrite() {
    let secret = "private-canary";
    let stats = NetStats { route: Some(secret), coordinator: Some(secret), mapping: Some(secret),
        timeouts: 2, refused: 1, ..Default::default() };
    let text = network_summary(&stats, 1);
    assert!(!text.contains(secret));
    assert!(text.contains("jitter_ms=unknown"));
    assert!(network_summary(&NetStats::default(), 0).contains("route=unknown"));
    assert!(crate::budget::Budget::default().summary().contains("avg_ms=unknown"));
    let dir = std::env::temp_dir().join(format!("bc-report-test-{}",std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    save_report(&dir,"original").unwrap();
    save_report(&dir,&text).unwrap();
    let first = dir.join("bc_coop_diagnostics.txt");
    let second = dir.join("bc_coop_diagnostics_001.txt");
    assert_eq!(std::fs::read_to_string(&first).unwrap(),"original");
    assert_eq!(std::fs::read_to_string(&second).unwrap(),text);
    std::fs::remove_file(first).unwrap();
    std::fs::remove_file(second).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn failed_exports_and_closed_reasons_never_echo_inputs() {
    let secret = "private-canary";
    let reason = coop_net::Status::Closed(format!("{secret} 203.0.113.7:41322 C:\\Users\\{secret}"));
    for (refused, timeout, expected) in [(1,0,"refused"), (0,1,"join_timeout"), (0,0,"closed")] {
        let st = NetStats { join_refusals: refused, join_timeouts: timeout,
            route: Some(secret), mapping: Some(secret), coordinator: Some(secret),
            jitter_ms: Some(f32::NAN), requested_port: Some(41322), ..Default::default() };
        assert_eq!(status_category(&reason, &st), expected);
        let text = network_summary(&st, 0);
        assert!(text.contains("jitter_ms=unknown"));
    assert!(network_summary(&NetStats::default(), 0).contains("route=unknown"));
    assert!(crate::budget::Budget::default().summary().contains("avg_ms=unknown"));
        assert!(!text.contains(secret) && !text.contains("41322"));
    }
    let fail = std::env::current_exe().unwrap().join(secret);
    assert_eq!(save_report(&fail,secret).unwrap_err(),"Could not create report in logs");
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
    completed: u32,
    work_sum_ms: f64,
    work_max_ms: f32,
    last_slow: Option<Instant>,
}

impl Perf {
    pub(crate) fn tick(&mut self, start: Instant) {
        if let Some(t) = self.last_tick {
            let gap = start.saturating_duration_since(t).as_secs_f32() * 1000.0;
            if gap > 1000.0 {
                dlog!(Info, "perf", "no tick for {:.1} s (a loading screen, the pause menu or a freeze)", gap / 1000.0);
            } else if gap > 250.0 {
                dlog!(Debug, "perf", "hitch: {gap:.0} ms between ticks");
            }
            self.ticks += 1;
            self.gap_sum_ms += f64::from(gap);
            self.gap_max_ms = self.gap_max_ms.max(gap);
        }
        self.last_tick = Some(start);
    }

    pub(crate) fn work(&mut self, ms: f32) {
        self.completed += 1;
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
            "{} callback intervals, {:.1} ms apart on average (worst {:.0} ms); mod work {:.2} ms average, worst {:.1} ms",
            self.ticks,
            self.gap_sum_ms / n,
            self.gap_max_ms,
            self.work_sum_ms / f64::from(self.completed.max(1)),
            self.work_max_ms
        );
        *self = Perf { last_tick: self.last_tick, last_slow: self.last_slow, ..Perf::default() };
        line
    }
}

#[test]
fn completed_callbacks_and_intervals_use_separate_denominators() {
    let mut p = Perf::default();
    let now = Instant::now();
    p.tick(now);
    p.work(2.);
    p.tick(now + Duration::from_millis(33));
    p.work(4.);
    let s = p.report();
    assert!(s.contains("33.0 ms apart") && s.contains("3.00 ms average"));
    p.tick(now + Duration::from_millis(66));
    assert_eq!((p.ticks, p.completed), (1, 0));
}

/// The first lines of a log: what runs, where, with what settings.
pub(crate) fn header(m: &Mod, c: &Coop) {
    let build = env!("COOP_BUILD_UNIX").parse::<u64>().unwrap_or(0) * 1000;
    dlog!(Info, "mod", "Bonnie & Clyde {} (protocol {PROTOCOL}), built {}", env!("CARGO_PKG_VERSION"), debug::utc(build));
    dlog!(Info, "mod", "this PC's clock {}, {} {}, process {}", debug::utc(debug::unix_ms()), std::env::consts::OS, std::env::consts::ARCH, std::process::id());
    match vicehook::describe() {
        Some(host) if crate::runtime::wingvin() => dlog!(Info, "mod", "native plugin {host}, threaded transport"),
        Some(host) if crate::runtime::vodka() => dlog!(Info, "mod", "VODKA standalone {host}, threaded transport"),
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
    if sent { c.paired.note(crate::paired::Phase::MarkSent); }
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
