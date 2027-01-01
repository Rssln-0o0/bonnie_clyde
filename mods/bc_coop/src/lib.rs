//! bc_coop: story co-op for Larp. One player hosts, the other joins; each
//! plays their own story save, one as Jason and one as Lucia, and sees the
//! other in their world. The guest follows the host's time and weather.
//!
//! Console (F9): `mod coop host`, `mod coop join <address>`, `mod coop
//! leave`, `mod coop role jason|lucia|auto`, `mod coop tp`, `mod coop`
//! for the status. F7 opens the same as a menu.
//!
//! Under ViceHook (VODKA and other larp forks; the file is then
//! `bc_coop.asi`) there is no console: the menu (F1 there; F7 under larp) does all of it, with
//! fields to type the address, name and code into. See `vicehook.rs`.
//!
//! For testing: every game session writes a detailed log (`mod coop log`),
//! F8 (or `mod coop mark <note>`) marks a moment in both players' logs, and
//! `mod coop dump` writes everything the mod knows into it.

mod adapters;
mod appearance;
mod wardrobe;
mod car_style;
#[cfg(all(windows, target_arch="x86_64"))]
mod game_image;
mod asked;
mod autotest;
mod commands;
mod companion;
mod crowd;
mod debug;
mod doors;
mod feature;
mod fieldtest;
mod follow;
mod hud;
mod input;
mod partner;
mod logshare;
mod menu;
mod mission_sync;
mod missions;
mod moves;
mod objects;
mod probe;
mod budget;
mod pacing;
mod paired;
mod transit;
#[cfg(test)]
mod simulation;
mod compatibility;
mod customization;
mod connect;
mod report;
mod recovery;
mod roam;
mod rewind;
mod monitor;
mod loot;
mod savesync;
mod script_names;
mod selftest;
mod settings;
mod share;
mod signals;
mod spectate;
mod story;
mod summary;
mod sync;
mod team;
mod together;
mod runtime;
#[cfg(any(not(wingvin), unified))]
mod vicehook;
#[cfg(wingvin)]
mod wingvin;
// Existing optional helpers use this namespace. No ViceHook code is linked.
#[cfg(all(wingvin, not(unified)))]
use wingvin as vicehook;
#[cfg(unified)]
mod standalone;
#[cfg(unified)]
mod raster;
mod weather_names;
mod wheel;
mod world;

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use coop_net::{Drive, Event, NetStats, PlayerState, Role, Rules, Session, Status, Timing, View, flags};
use larp_mod_api::menu::Menu;
use larp_mod_api::{Mod, Tone, game};

use debug::dlog;
#[allow(unused_imports)]
use feature::Feature;
use partner::Partner;
use sync::WorldSync;

use commands::{Action, parse_command, run};
use menu::{Edit, Field, Typing, build_menu, done_is_private, edit, show_typing};
use report::{Perf, Seen, describe_me, drain_trace, dump, header, mark, note_changes, snapshot, stats_line};
use settings::{Settings, describe_rules, key_name};

#[cfg(any(not(wingvin), unified))]
larp_mod_api::larp_mod!("bc_coop", main);

/// How often this player's state goes out (about 20 a second).
const SEND_EVERY: Duration = Duration::from_millis(50);

// Preserve the fractional frame at 30/60 Hz. Missed slots never produce a burst.
fn sample_due(previous: &mut Option<Instant>, now: Instant) -> bool {
    if let Some(last) = *previous {
        let gap = now.saturating_duration_since(last);
        if gap < SEND_EVERY { return false; }
        *previous = Some(if gap >= SEND_EVERY * 2 { now } else { last + SEND_EVERY });
    } else {
        *previous = Some(now);
    }
    true
}

#[test]
fn sample_clock_survives_thirty_fps_and_a_pause() {
    let start = Instant::now();
    let mut t = None;
    let count = (0..30).filter(|i| sample_due(&mut t, start + Duration::from_nanos(i * 1_000_000_000u64 / 30))).count();
    assert_eq!(count, 20);
    let resumed = start + Duration::from_secs(180);
    assert!(sample_due(&mut t, resumed));
    assert!(!sample_due(&mut t, resumed + Duration::from_millis(1)));
}
/// How often the role is worked out again from the player's model.
const ROLE_EVERY: Duration = Duration::from_secs(1);
/// How often both players' positions go in the log (at debug).
const SNAPSHOT_EVERY: Duration = Duration::from_secs(1);
/// How often the link's and the frame's numbers go in the log (at debug).
const STATS_EVERY: Duration = Duration::from_secs(5);
/// How often the clock offset goes in the log (always), for merging logs.
const OFFSET_EVERY: Duration = Duration::from_secs(10);
/// Silence from the partner worth a line, well before the link gives up.
const QUIET_AFTER: Duration = Duration::from_secs(2);

/// Who reads the link, and how long the partner may be silent.
///
/// Under ViceHook the game reads it once a frame: a thread of ours would
/// outlive the plugin on hot reload (Insert), and Windows would hang
/// waiting for it in DllMain. The game stops our frames on loading
/// screens (a story load can take over a minute), so the partner is given
/// two minutes before the link gives up.
fn link() -> (Drive, Timing) {
    // Standalone VODKA pins its module before starting B&C. Only the
    // hot-reloadable ASI path must avoid joining a thread under DllMain.
    if vicehook::active() {
        (Drive::Polled, Timing { peer_timeout: Duration::from_secs(120), give_up: Duration::from_secs(35), ..Timing::default() })
    } else {
        (Drive::Thread, Timing::default())
    }
}

/// How long the partner's stand-in waits, frozen, after the link drops,
/// for them to come back (the guest's link keeps trying this long too).
const HOLD_FOR: Duration = Duration::from_secs(120);

/// The rules in play: the host's own, or what the host sent.
fn rules_now(c: &Coop, view: &View) -> Rules {
    if view.hosting || c.session.is_none() {
        c.settings.rules()
    } else {
        view.partner.as_ref().and_then(|p| p.world.as_ref()).map(|w| w.rules).unwrap_or_default()
    }
}

struct Coop {
    inspection: customization::Inspection,
    #[cfg(unified)]
    pad_fallback: standalone::gamepad::GamePad,
    roam: roam::Roam,
    monitor: monitor::Monitor,
    settings: Settings,
    session: Option<Session>,
    adapters: Option<Vec<(String, std::net::Ipv4Addr)>>,
    connection_error: Option<String>,
    last_disconnect: Option<String>,
    pending_host: Option<(std::net::SocketAddrV4, bool)>,
    pasted: Option<String>,
    last_safe_report: Option<String>,
    session_started: Option<Instant>,
    partner: Partner,
    world: WorldSync,
    latch: sync::Latch,
    team: team::Team,
    hud: hud::Hud,
    /// The rules last seen in play, to log when they change.
    rules_seen: Option<Rules>,
    selftest: Option<selftest::SelfTest>,
    /// Getting together, spectating, story, signals, gifts, driver swap.
    features: feature::Features,
    /// The experimental switches as last kept (`extras.txt`).
    kept: Vec<(&'static str, String)>,
    extras_retry: settings::SaveRetry,
    last_send: Option<Instant>,
    last_role_check: Option<Instant>,
    /// The role this game plays now (chosen, or from its model).
    role: Option<Role>,
    /// The same-role warning has been shown for this pairing.
    warned_same_role: bool,
    /// The last command typed into the menu, offered again next time.
    last_command: String,
    // What the log needs.
    missing_natives: Option<usize>,
    customization_thread: Option<std::thread::ThreadId>,
    profile: coop_net::Compatibility,
    last_compatibility: Option<compatibility::Report>,
    marks: u32,
    perf: Perf,
    pacing: pacing::Pacing,
    paired: paired::Paired,
    budget: budget::Budget,
    transit: transit::Transit,
    rewind: rewind::Ledger,
    last_snapshot: Option<Instant>,
    last_stats: Option<Instant>,
    last_offset: Option<Instant>,
    stats_before: NetStats,
    /// This player's latest sample.
    me_state: Option<PlayerState>,
    me_seen: Option<Seen>,
    last_replay: Option<u32>,
    them_seen: Option<Seen>,
    had_player: Option<bool>,
    local_scene: bool,
    /// The partner has been quiet since then.
    quiet_since: Option<Instant>,
    /// The partner's name, as last heard (for the summary).
    partner_name: String,
    /// The log's error and warning counts when the session started.
    counts_at_start: [u64; 5],
    /// When the link dropped with the stand-in kept waiting (see `HOLD_FOR`).
    held_since: Option<Instant>,
    held_name: Option<String>,
    field: fieldtest::FieldTest,
    /// The field test pressed the interact key: counts next frame.
    press_interact: bool,
    /// Last look for a police car to save for the field test.
    police_look: Option<Instant>,
    /// The unattended test (`tools/test.ps1 -Auto`), its events this frame,
    /// and what it asked for.
    auto: autotest::AutoTest,
    auto_events: Vec<Event>,
    auto_wants: Vec<autotest::Want>,
}

static COOP: Mutex<Option<Coop>> = Mutex::new(None);

fn coop() -> MutexGuard<'static, Option<Coop>> {
    COOP.lock().unwrap_or_else(PoisonError::into_inner)
}

// Loader lifecycle tests share the same process-wide mod instance.
#[cfg(test)]
static TEST_LIFECYCLE: Mutex<()> = Mutex::new(());

fn new_coop(settings: Settings) -> Coop {
    let roam = roam::Roam::with_disabled(settings.sync_disabled);
    let mut features = feature::Features::default();
    features.objects.enable_effects();
    Coop {
        roam,
        monitor: monitor::Monitor::default(),
        settings,
        session: None,
        adapters: None,
        connection_error: None,
        last_disconnect: None,
        pending_host: None,
        pasted: None,
        last_safe_report: None,
        session_started: None,
        partner: Partner::default(),
        world: WorldSync::default(),
        latch: sync::Latch::default(),
        team: team::Team::default(),
        hud: hud::Hud::default(),
        rules_seen: None,
        selftest: None,
        features,
        kept: Vec::new(),
        extras_retry: settings::SaveRetry::default(),
        last_send: None,
        last_role_check: None,
        role: None,
        warned_same_role: false,
        last_command: String::new(),
        missing_natives: None,
        inspection: Default::default(),
        customization_thread: None,
        profile: vicehook::compatibility(),
        last_compatibility: None,
        marks: 0,
        perf: Perf::default(),
        pacing: pacing::Pacing::default(),
        paired: paired::Paired::default(),
        #[cfg(unified)]
        pad_fallback: Default::default(),
        budget: budget::Budget::default(),
        transit: transit::Transit::default(),
        rewind: rewind::Ledger::default(),
        last_snapshot: None,
        last_stats: None,
        last_offset: None,
        stats_before: NetStats::default(),
        me_state: None,
        me_seen: None,
        last_replay: None,
        them_seen: None,
        had_player: None,
        local_scene: false,
        quiet_since: None,
        partner_name: String::new(),
        counts_at_start: [0; 5],
        held_since: None,
        held_name: None,
        field: fieldtest::FieldTest::default(),
        press_interact: false,
        police_look: None,
        auto: autotest::AutoTest::default(),
        auto_events: Vec::new(),
        auto_wants: Vec::new(),
    }
}

/// Shared by the text panels and the custom ViceHook footer.
fn menu_build_label() -> &'static str {
    static LABEL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    LABEL.get_or_init(|| format!("v{} | Protocol {}", env!("CARGO_PKG_VERSION"), coop_net::PROTOCOL))
}

#[test]
fn version_and_protocol_fit_one_panel_row() {
    let label = menu_build_label();
    assert_eq!(label, format!("v{} | Protocol {}", env!("CARGO_PKG_VERSION"), coop_net::PROTOCOL));
    assert!(label.len() <= 44);
}

fn initialize(m: &Mod) -> Menu {
    let startup = Instant::now();
    let settings = Settings::load(m);
    settings.interface.apply(m);
    let open = Instant::now();
    let path = debug::open(m, settings.log_level);
    let log_time = open.elapsed();
    #[cfg(any(not(wingvin), unified))]
    if !runtime::wingvin() { debug::install_panic_hook(); }
    let mut c = new_coop(settings);
    c.kept = feature::load_kept(m, &mut c.features);
    header(m, &c);
    if !crate::runtime::wingvin() { c.auto = autotest::AutoTest::load(m); }
    dlog!(Info, "mod", "effective experimental preferences: {:?}", c.kept);
    let menu_key = c.settings.menu_key;
    c.pacing.log_open.record(log_time);
    c.pacing.init.record(startup.elapsed());
    *coop() = Some(c);
    m.log(&format!(
        "Bonnie & Clyde loaded: {} for the menu{}. Log: {}",
        key_name(menu_key),
        if runtime::custom_hud() { "" } else { ", or `mod coop` in the console" },
        path.map_or_else(|| "(none: see above)".into(), |p| p.display().to_string())
    ));

    Menu::new("Bonnie & Clyde").footer(menu_build_label()).key(menu_key).width(46)
}

#[cfg(any(not(wingvin), unified))]
fn main(m: Mod) {
    #[cfg(unified)]
    if !vicehook::active() && !standalone::may_start() { return; }
    let Some(lease) = runtime::Lease::claim() else {
        m.log("B&C initialization refused. Another loader may already be active.");
        return;
    };
    let mut menu = initialize(&m);
    let t = m.clone();
    let mut typing = None;
    m.on_tick(move || tick(&t, &mut menu, &mut typing));

    let c = m.clone();
    m.on_command("coop", move |args| {
        let reply = match parse_command(args) {
            Ok(action) => run(&c, action),
            Err(usage) => Err(usage),
        };
        match &reply {
            Ok(_) => dlog!(Info, "command", "console command accepted"),
            Err(_) => dlog!(Info, "command", "console command refused"),
        }
        match reply {
            Ok(text) => text.lines().for_each(|l| c.reply(l)),
            Err(text) => c.reply(&format!("coop: {text}")),
        }
    });

    let u = m.clone();
    let mut lease = Some(lease);
    m.on_unload(move || {
        let _release_on_return = lease.take();
        dlog!(Info, "mod", "unloading (the game is closing, or a new build was copied in)");
        if let Some(mut c) = coop().take() {
            end_session(&u, &mut c, "the mod unloaded");
        }
        debug::close("the mod unloaded");
        debug::remove_panic_hook();
    });
}

/// This build: the package version and when it was built, sent in the
/// handshake so two different builds are named when they meet.
fn version() -> String {
    format!("{}+{}", env!("CARGO_PKG_VERSION"), env!("COOP_BUILD_UNIX"))
}

fn start_session(m: &Mod, c: &mut Coop, s: Session) {
    let setup = Instant::now();
    c.features.follow.begin_roam(m);
    dlog!(Info, "roam", "Free Roam active, offering {:#06x}, appearance preference {}, supported {}",
        c.roam.offer(c.features.offer()), c.features.appearance.enabled, wardrobe::available() || car_style::available());
    c.last_send = None;
    c.last_role_check = None;
    c.latch.interrupt();
    c.perf = Perf::default();
    c.budget = budget::Budget::default();
    c.transit = transit::Transit::default();
    c.rewind = rewind::Ledger::default();
    c.connection_error = None;
    c.adapters = None;
    c.last_compatibility = None;
    c.profile = compatibility::local(c);
    s.set_compatibility(c.profile);
    c.session = Some(s);
    c.monitor = monitor::Monitor::default();
    c.counts_at_start = debug::counts();
    c.session_started = Some(Instant::now());
    c.stats_before = NetStats::default();
    c.last_stats = Some(Instant::now());
    c.last_offset = None;
    c.them_seen = None;
    c.quiet_since = None;
    c.pacing.setup.record(setup.elapsed());
    c.pacing.warmup();
}

fn end_session(m: &Mod, c: &mut Coop, why: &str) {
    let ending = c.session.is_some().then(Instant::now);
    c.latch = sync::Latch::default();
    asked::clear();
    if c.session.is_some() {
        c.team.interrupt_ride(&mut c.paired);
        if c.paired.on() { c.paired.sample(paired::values(c)); }
        c.last_safe_report = Some(report::snapshot_report(c));
        c.paired.enable(false);
        c.rewind.clear();
    }
    if let Some(mut s) = c.session.take() {
        drain_trace(&s);
        c.last_disconnect = Some(why.to_owned());
        dlog!(Info, "net", "session over ({why}) after {:.0} s; totals: {}", c.session_started.map_or(0.0, |t| t.elapsed().as_secs_f32()), stats_line(&s.stats(), s.send_errors()));
        dlog!(Info, "partner", "stand-in totals: {:?}", c.partner.counts);
        dlog!(Info, "team", "team totals: {:?}", c.team.counts);
        let counts = debug::counts();
        let input = summary::Input {
            secs: c.session_started.map_or(0.0, |t| t.elapsed().as_secs_f32()),
            me: &c.settings.name,
            partner: &c.partner_name,
            hosting: s.hosting(),
            net: &s.stats(),
            send_errors: s.send_errors(),
            team: &c.team.counts,
            stand_in: &c.partner.counts,
            features: c.features.all_ref().iter().map(|f| (f.name(), f.describe())).collect(),
            marks: c.marks,
            warnings: counts[1].saturating_sub(c.counts_at_start[1]),
            errors: counts[0].saturating_sub(c.counts_at_start[0]),
        };
        for line in summary::report(&input) {
            dlog!(Info, "summary", "{line}");
        }
        s.close();
        drain_trace(&s);
    }
    c.pending_host = None;
    c.session_started = None;
    if c.held_since.is_some() { m.hide_panel(larp_mod_api::panel::Surface::Hud); }
    c.roam.reset();
    c.features.set_roam(None);
    c.held_since = None;
    c.held_name = None;
    let me = game::player_ped(m);
    c.partner.remove(m, me);
    c.team.reset(m, me);
    c.me_state = None;
    c.me_seen = None;
    c.last_send = None;
    c.perf = Perf::default();
    for f in c.features.all() {
        f.reset(m, me);
    }
    c.hud.clear(m);
    c.world.release(m);
    if let Some(start) = ending {
        let duration = start.elapsed();
        c.pacing.cleanup.record(duration);
        if let Some(data) = &mut c.last_safe_report {
            data.push_str(&format!("final_cleanup_us={}\n", duration.as_micros()));
        }
        dlog!(Debug, "perf", "session teardown {} us including network shutdown", duration.as_micros());
    }
    c.warned_same_role = false;
    c.rules_seen = None;
}

fn tick(m: &Mod, menu: &mut Menu, typing: &mut Option<Typing>) {
    let entered = Instant::now();
    let mut actions = Vec::new();
    let active;
    {
        let mut guard = coop();
        let Some(c) = guard.as_mut() else { return };
        active = c.session.is_some() || c.auto.active() || c.selftest.is_some();
        if active { c.pacing.begin(); }
        // Larp registration may run before script access exists.
        let script = std::thread::current().id();
        if c.customization_thread != Some(script) {
            let providers = Instant::now();
            #[cfg(all(windows, target_arch="x86_64"))]
            let base = if vicehook::active() { None } else { game_image::find() };
            #[cfg(not(all(windows, target_arch="x86_64")))]
            let base = None;
            wardrobe::initialize(m, base);
            car_style::initialize(m, base);
            c.profile.parts = car_style::available();
            c.profile.plates = car_style::plates();
            c.customization_thread = Some(script);
            c.profile.outfits = wardrobe::available();
            c.pacing.providers.record(providers.elapsed());
            if let Some(session) = &c.session { session.set_compatibility(c.profile); }
        }
        if c.settings.retry.due() { c.settings.save(m); }
        if c.extras_retry.due() {
            feature::save_kept(m, &c.features, &mut c.kept, &mut c.extras_retry);
        }
        #[cfg(unified)]
        c.pad_fallback.tick(m, menu.is_open());
        let input_owned = menu.is_open() || typing.is_some() || m.key_pressed(c.settings.menu_key)
            || (m.pad_down(larp_mod_api::pad::RIGHT_SHOULDER) && m.pad_pressed(larp_mod_api::pad::LEFT));
        let mark_pressed = !input_owned && m.key_pressed(c.settings.mark_key);
        if !active {
            // Only jobs explicitly requested or left over from disconnect can
            // call game natives in the background. Never scan story scripts here.
            offline_jobs(m, &mut c.features);
            if !input_owned && !mark_pressed {
                c.pacing.disconnected(entered, false);
                return;
            }
            if input_owned && c.last_role_check.is_none_or(|t| t.elapsed() >= ROLE_EVERY) {
                refresh_role(m, c, game::player_ped(m));
            }
        }
        if active {
            c.perf.tick(entered);
            if let Some(s) = &c.session {
                let poll = Instant::now();
                s.poll();
                c.pacing.poll.record(poll.elapsed());
            }
            if c.paired.on() { c.paired.tick(entered); }
            frame(m, c, input_owned, entered);
            if c.paired.on() { c.paired.sample(paired::values(c)); }
            auto_frame(m, c);
        }
        for want in std::mem::take(&mut c.auto_wants) {
            match want {
                autotest::Want::Host => actions.push(Action::Host { port: None, code: None }),
                autotest::Want::Join(address) => actions.push(Action::Join { address, code: None }),
                autotest::Want::Leave => actions.push(Action::Leave),
                autotest::Want::Press => c.press_interact = true,
                autotest::Want::Command(words) => {
                    let w: Vec<&str> = words.iter().map(String::as_str).collect();
                    // A feature's own command, or one of the mod's (`sync air on`).
                    let r = c.features.all().into_iter().find_map(|f| f.command(&w)).unwrap_or_else(|| {
                        commands::parse_command(&words.join(" ")).map(|a| {
                            actions.push(a);
                            "queued".into()
                        })
                    });
                    dlog!(Info, "autotest", "ran `{}`: {r:?}", words.join(" "));
                }
            }
        }
        if mark_pressed {
            actions.push(Action::Mark(String::new()));
        }
        match typing {
            Some(t) => {
                let keys = m.typed();
                let paste = matches!(t.field, Field::Address | Field::PunchHost | Field::PunchFriend)
                    && (keys.contains(&'\u{16}') || (m.key_pressed(0x56)
                        && [0x11, 0xA2, 0xA3].into_iter().any(|key| m.key_down(key))));
                let edit_result = if paste {
                    match connect::read() {
                        Ok(addr) => t.text = addr,
                        Err(why) => m.notify(why, 3000),
                    }
                    Edit::Going
                } else { edit(t, &keys) };
                let done = match edit_result {
                    Edit::Going => {
                        show_typing(m, t);
                        None
                    }
                    Edit::Done => Some(t.field.action(&t.text)),
                    Edit::Cancelled => Some(None),
                };
                if let Some(action) = done {
                    if action.is_none() {
                        dlog!(Info, "menu", "{:?} field cancelled (or left empty)", t.field);
                    } else {
                        dlog!(Info, "menu", "typed into {:?}: {}", t.field, if done_is_private(t.field) { "(hidden)".into() } else { format!("{:?}", t.text) });
                    }
                    if t.field == Field::Command && !t.text.trim().is_empty() {
                        c.last_command = t.text.trim().to_owned();
                    }
                    actions.extend(action);
                    *typing = None;
                    m.want_text(false);
                }
            }
            None => {
                let mut begin = None;
                menu.tick(m, |ui| build_menu(ui, c, &mut actions, &mut begin));
                if let Some(field) = begin {
                    let text = match field {
                        Field::Address => c.pasted.take().unwrap_or_default(),
                        Field::Name => c.settings.name.clone(),
                        Field::Code => c.settings.code.clone(),
                        Field::Bags | Field::PunchFriend | Field::PunchHost => String::new(),
                        Field::Command => c.last_command.clone(),
                    };
                    dlog!(Info, "menu", "typing into {field:?}");
                    m.want_text(true);
                    let t = Typing { field, text };
                    show_typing(m, &t);
                    *typing = Some(t);
                }
            }
        }
        if input_owned || menu.is_open() || c.auto.active() {
            feature::save_kept(m, &c.features, &mut c.kept, &mut c.extras_retry);
        }
        // Navigation reads raw keys and controller state first. Consume the
        // closing press as well, then let the game resume on its next tick.
        if input_owned || menu.is_open() || typing.is_some() {
            input::block_gameplay(m);
        }
        if actions.is_empty() {
            finish_tick(c, entered, active);
            return;
        }
    }
    let dispatch = Instant::now();
    // run() locks Coop itself. Dispatch only after releasing the tick guard.
    for action in actions {
        // Typed commands, addresses and session codes can contain private data.
        // A typed command's whole answer also goes to a notice: the menu's
        // status line shows only its first line.
        let connection = matches!(action, Action::Assisted { .. } | Action::Discover | Action::Host { .. } | Action::Join { .. } | Action::HostPunch { .. } | Action::JoinPunch { .. });
        let typed = matches!(action, Action::Typed(_));
        let result = match action {
            Action::Typed(words) => parse_command(&words).and_then(|a| run(m, a)),
            a => run(m, a),
        };
        if connection && let Err(reason) = &result && let Some(c) = coop().as_mut() {
            c.connection_error = Some(reason.clone());
        }
        let (text, tone) = match result {
            Ok(t) => (t, Tone::Good),
            Err(t) if connection => (menu::connection_tip(&t).to_owned(), Tone::Warn),
            Err(t) => (t, Tone::Warn),
        };
        if typed {
            dlog!(Info, "command", "menu command processed");
            let mut shown: String = text.lines().map(str::trim).collect::<Vec<_>>().join(" | ");
            if shown.chars().count() > 400 {
                shown = shown.chars().take(400).collect::<String>() + "...";
            }
            m.notify(&shown, 10_000);
        }
        if !typed && !connection { dlog!(Info, "menu", "-> {}", text.lines().next().unwrap_or("")); }
        menu.status(m, text.lines().next().unwrap_or("").to_owned(), tone);
    }
    if let Some(c) = coop().as_mut() {
        c.pacing.actions.record(dispatch.elapsed());
        finish_tick(c, entered, active);
    }
}

fn finish_tick(c: &mut Coop, start: Instant, active: bool) {
    if !active {
        c.pacing.disconnected(start, true);
        return;
    }
    let end = Instant::now();
    let ms = end.duration_since(start).as_secs_f32() * 1000.0;
    c.pacing.finish(start, end);
    c.perf.work(ms);
    if c.session.is_some() { c.budget.observe(ms); }
}

/// The unattended test's frame: what this game sees, for `autotest.rs`.
fn auto_frame(m: &Mod, c: &mut Coop) {
    if !c.auto.active() {
        c.auto_events.clear();
        return;
    }
    let view = c.session.as_ref().map(Session::view);
    let partner = view.as_ref().and_then(|v| v.partner.as_ref());
    let stand_in = c.partner.ped();
    let their_car = c.partner.car();
    let look = autotest::Look {
        me: c.me_state.as_ref(),
        protagonist: c.me_state.as_ref().and_then(|s| sync::role_of_model(s.model)).is_some(),
        connected: view.as_ref().is_some_and(|v| v.status == Status::Connected) && partner.is_some(),
        them: partner.and_then(|p| p.state.as_ref()),
        them_age: partner.and_then(|p| p.state_age),
        stand_in,
        stand_in_pos: stand_in.and_then(|g| world::coords(m, g)),
        their_car,
        their_car_pos: their_car.and_then(|g| world::coords(m, g)),
        counts: &c.partner.counts,
        booms_made: c.features.objects.booms_made(),
        fires_made: c.features.objects.fires_made(),
        world: c.auto.is_guest().then(|| {
            let (rain, wind) = sync::air_now(m);
            let mut w = autotest::World { rain, wind, blips: c.features.mission_sync.shown(), ..Default::default() };
            c.features.crowd.world_seen(m, &mut w);
            c.features.objects.world_seen(&mut w);
            c.features.doors.world_seen(&mut w);
            w
        }),
    };
    let events = std::mem::take(&mut c.auto_events);
    let wants = c.auto.step(m, &look, &events);
    c.auto_wants.extend(wants);
}

/// Every native this mod uses, looked up once in this game build. Takes
/// the mod's state from the caller: it runs inside a frame, which already
/// holds the lock (taking it again here would hang the game).
fn check_natives(m: &Mod, c: &Coop) -> usize {
    let mut all: Vec<(&str, u64)> = world::NATIVES.to_vec();
    #[cfg(unified)]
    if runtime::vodka() { all.extend_from_slice(standalone::gamepad::NATIVES); }
    all.extend_from_slice(input::NATIVES);
    all.extend_from_slice(sync::NATIVES);
    all.extend_from_slice(moves::NATIVES);
    for f in c.features.all_ref() {
        all.extend_from_slice(f.natives());
    }
    all.sort_unstable();
    all.dedup();
    let missing: Vec<&str> = all.iter().filter(|(_, hash)| !m.native_exists(*hash)).map(|(name, _)| *name).collect();
    // ViceHook makes peds and cars itself (`spawnPed` / `spawnVehicle`).
    let missing: Vec<&str> = missing.into_iter().filter(|n| !(vicehook::active() && matches!(*n, "CREATE_PED" | "CREATE_VEHICLE"))).collect();
    if missing.is_empty() {
        dlog!(Info, "native", "all {} natives the mod uses are in this game build", all.len());
    } else {
        dlog!(Warn, "native", "{} of {} natives are missing in this game build: {}", missing.len(), all.len(), missing.join(", "));
    }
    missing.len()
}

/// With no police car saved for the field test: the first car this player
/// drives with its siren on (only police cars have one) is saved as it.
/// Looked at once a second, and never once one is saved.
fn learn_police_car(m: &Mod, c: &mut Coop, me: larp_mod_api::Guid) {
    if c.settings.test_police != 0 || c.police_look.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
        return;
    }
    c.police_look = Some(Instant::now());
    let Some(car) = world::vehicle_of(m, me) else { return };
    if world::seat_of(m, me, car) != Some(-1) || !world::siren_on(m, car) {
        return;
    }
    let Some(model) = world::model_of(m, car).filter(|v| *v != 0) else { return };
    c.settings.test_police = model;
    if !c.settings.save(m) { return; }
    dlog!(Info, "fieldtest", "you drive with a siren on: saved {model:016x} as the field test's police car");
    m.notify("co-op: saved this police car for the field test", 4000);
}

fn offline_jobs(m: &Mod, features: &mut feature::Features) {
    let cleanup = features.crowd.cleanup_pending();
    let probe = features.probe.pending();
    if cleanup || probe {
        let me = game::player_ped(m);
        if cleanup { features.crowd.idle(m, me); }
        if probe { features.probe.idle(m, me); }
    }
    if !crate::runtime::wingvin() && features.savesync.offline_due() {
        features.savesync.idle(m, None);
    }
}

fn refresh_role(m: &Mod, c: &mut Coop, me: Option<larp_mod_api::Guid>) {
    c.last_role_check = Some(Instant::now());
    let role = c.settings.role.or_else(|| me.and_then(|p| world::model_of(m, p)).and_then(sync::role_of_model));
    if role != c.role {
        dlog!(Info, "state", "playing {:?} now ({})", role, if c.settings.role.is_some() { "chosen" } else { "from the player's model" });
        c.role = role;
        if let Some(s) = &c.session {
            s.set_role(role);
        }
    }
}

fn frame(m: &Mod, c: &mut Coop, input_owned: bool, start: Instant) {
    let network = c.session.as_ref().map(Session::motion_frame);
    let viewed_at = Instant::now();
    // Keep role checks, idle cleanup, link events and reconnect timers live.
    // Do not accumulate or replay gameplay from an empty lobby.
    let waiting = c.selftest.is_none() && !c.auto.active() && network.as_ref().is_some_and(|(v, _, _)|
        v.partner.is_none() && matches!(v.status, Status::Waiting | Status::Connecting));
    if c.missing_natives.is_none() {
        let audit = Instant::now();
        c.missing_natives = Some(check_natives(m, c));
        c.pacing.audit.record(audit.elapsed());
    }
    let me = game::player_ped(m);
    if let Some(player) = me && c.partner.protect_player(player) {
        c.features.appearance.recheck();
        c.monitor.paused();
    }
    if c.had_player != Some(me.is_some()) {
        c.had_player = Some(me.is_some());
        dlog!(Info, "state", "{}", if me.is_some() { "this game has a player in the world" } else { "no player in the world (loading?)" });
    }
    let local_scene = !waiting && (world::watching_scene(m)
        || (c.roam.guard_story && me.is_some_and(|ped| c.partner.interior_loading(m, ped))));
    c.local_scene = local_scene;

    if c.last_role_check.is_none_or(|t| t.elapsed() >= ROLE_EVERY) {
        refresh_role(m, c, me);
    }

    c.team.configure(c.settings.down_health, Duration::from_secs(u64::from(c.settings.bleed_out_secs)));
    if let Some(t) = &mut c.selftest
        && !t.step(m, me, c.settings.down_health)
    {
        c.selftest = None;
    }

    if waiting {
        c.latch.interrupt();
        c.last_send = None;
        c.me_state = None;
    } else if let Some(p) = me {
        if local_scene || c.team.downed() {
            c.latch.interrupt();
        } else {
            let observed = network.as_ref().and_then(|(v,_,_)| v.partner.as_ref()).and_then(|p| p.state_seq);
            c.latch.frame(m, p, observed);
        }
        learn_police_car(m, c, p);
    } else {
        c.latch.interrupt();
    }
    let mut sent_now = false;
    if !waiting && sample_due(&mut c.last_send, start) {
        c.me_state = me.and_then(|p| sync::sample(m, p, &mut c.latch));
        if let Some(s) = c.me_state.as_mut() {
            s.scene |= local_scene;
            // A native seat shuffle cannot grant network ownership. Do not
            // publish an invented passenger seat or another driver's controls.
            if s.vehicle.as_ref().is_some_and(|v| v.seat == -1)
                && c.partner.unauthorized_driver(c.latch.sampled_car(), c.features.wheel.approved_driver())
            {
                s.vehicle = None;
            }
            let report = if c.partner.suspended() || c.partner.pending() || local_scene {
                0
            } else { c.monitor.replica_status(c.partner.ped().is_some()) };
            s.roam = c.roam.offer(c.features.offer()) | report;
            s.loot = Some(c.team.loot.snapshot());
            let peer = network.as_ref().and_then(|(v,_,_)| v.partner.as_ref()?.compatibility);
            customization::Channels::common(c.profile, peer, c.roam.channels).filter_vehicle(s);
        }
        if let Some(s) = c.me_state.as_mut()
            && c.team.downed()
        {
            s.flags |= flags::DOWNED;
        }
        note_changes("me", &mut c.me_seen, c.me_state.as_ref().map(Seen::of));
        sent_now = true;
    }

    let (Some(session), Some((view, events, motion))) = (&c.session, network) else {
        c.hud.clear(m);
        for f in c.features.all() {
            f.idle(m, me);
        }
        // The companion let go in its idle: the stand-in may show again.
        c.partner.stand_aside = false;
        snapshot(m, c, None);
        return;
    };
    drain_trace(session);
    let rules = rules_now(c, &view);
    let partner_name = view.partner.as_ref().map_or("your partner", |p| p.name.as_str());
    if let Some(p) = &view.partner && c.partner_name != p.name {
        c.partner_name.clone_from(&p.name);
    }
    // Events for the features, handed over once the frame is known.
    let mut team_events = Vec::new();
    let mut npc_hits = Vec::new();
    let mut contacts = Vec::new();
    let mut for_features = Vec::new();
    let mut requested = (false, false);
    for event in events {
        match event {
            Event::Joined { name, role } => {
                c.paired.note(paired::Phase::Joined);
                c.pacing.warmup();
                if let Some((addr, punch)) = c.pending_host.take()
                    && !view.hosting && view.status == Status::Connected && c.settings.remember
                {
                    c.settings.recent.remember(addr, punch);
                    c.settings.save(m);
                }
                c.last_compatibility = None;
                c.transit.clear();
                c.transit.policy = transit::Policy::default();
                c.rewind.clear();
                c.last_replay = None;
                c.last_send = None;
                c.quiet_since = None;
                c.rules_seen = None;
                c.latch.interrupt();
                m.hide_panel(larp_mod_api::panel::Surface::Hud);
                let text = format!("co-op: {name} is here{}", role.map_or(String::new(), |r| format!(" as {}", r.name())));
                dlog!(Info, "net", "{name} joined as {role:?}");
                m.notify(&text, 6000);
                m.log(&text);
                c.warned_same_role = false;
                c.last_offset = None;
                if c.held_since.take().is_some() {
                    if c.held_name.take().as_deref() == Some(name.as_str()) {
                        dlog!(Info, "net", "{name} came back: their stand-in carries on");
                    } else {
                        c.partner.remove(m, me);
                        c.monitor.disconnected(false);
                        dlog!(Info, "net", "different player joined: replacing held stand-in");
                    }
                }
                // Even a Welcome and State drained in the same poll must pass
                // the two-distinct-snapshot gate after a peer replacement.
                c.partner.prepare(false, true, None, None);
                if let Some(peer) = &view.partner && peer.version != version() {
                    let check = compatibility::compare_build(&peer.version);
                    dlog!(Warn, "net", "partner build comparison: {check}, local {}", version());
                    m.notify(if peer.version.is_empty() {
                        "Partner build unknown. Check Diagnostics > Session compatibility."
                    } else {
                        "Different mod builds. Check Diagnostics > Session compatibility."
                    }, 10_000);
                }
            }
            Event::Left { name, reason } => {
                c.paired.note(paired::Phase::Left);
                c.last_disconnect = Some(reason.clone());
                requested = (false, false);
                for_features.clear();
                npc_hits.clear();
                contacts.clear();
                c.rewind.clear();
                team_events.clear();
                c.monitor.disconnected(matches!(reason.as_str(), "connection lost" | "reconnected" | "host restarted"));
                c.last_replay = None;
                c.quiet_since = None;
                c.latch.interrupt();
                c.team.interrupt_ride(&mut c.paired);
                c.team.peer_left();
                c.roam.reset();
                c.features.set_roam(None);
                let text = format!("co-op: {name} {reason}");
                dlog!(Info, "net", "{name} left: {reason}");
                m.notify(&text, 6000);
                m.log(&text);
                if reason == "connection lost" {
                    // They may come back: keep their stand-in waiting.
                    c.partner.prepare(false, true, None, None);
                    c.partner.hold(m);
                    c.held_since = Some(Instant::now());
                    c.held_name = Some(name.clone());
                    dlog!(Info, "net", "keeping {name}'s stand-in waiting for {} s", HOLD_FOR.as_secs());
                } else {
                    c.partner.remove(m, me);
                    c.held_since = None;
                }
                c.hud.clear(m);
                c.world.release(m);
                c.them_seen = None;
                for f in c.features.all() {
                    f.reset(m, me);
                }
            }
            Event::Snapshots { styles, world } => {
                requested.0 |= styles;
                requested.1 |= world;
            }
            Event::Combat { data, received } => contacts.push((data, received)),
            // Protocol 11 gameplay never accepts an unscoped legacy damage packet.
            Event::Hit { .. } | Event::NpcHit { .. } | Event::Impact { .. }
            | Event::Boom(_) | Event::BoomAsked(_) => c.rewind.stale += 1,
            e @ (Event::Revived | Event::Payout { .. }) => team_events.push(e),
            Event::RoleChanged { name, role } => {
                dlog!(Info, "net", "{name} now plays {role:?}");
                m.notify(&format!("co-op: {name} now plays {}", role.map_or("someone else", Role::name)), 5000);
                c.warned_same_role = false;
            }
            Event::Mark { name, id, note } => {
                c.paired.note(paired::Phase::MarkReceived);
                c.auto.on_mark(&note, &c.partner.counts, c.partner.ped());
                dlog!(Info, "mark", "MARK #{id} by {name} (received): {}", if note.is_empty() { "(no note)" } else { &note });
                m.notify(&format!("co-op: {name} marked a moment (#{id})"), 4000);
                let d = dump(m, c);
                dlog!(Info, "dump", "at mark #{id} by {name}:\n{d}");
                debug::flush();
            }
            e @ (Event::Test(_) | Event::Style { .. }) => for_features.push(e),
            e @ (Event::Asked { .. }
            | Event::Answered { .. }
            | Event::Signal(_)
            | Event::Gift(_)
            | Event::SaveAsked
            | Event::SaveOffered(_)
            | Event::SaveWanted { .. }
            | Event::SaveDone { .. }
            | Event::MissionStarted { .. }
            | Event::MissionEnded { .. }
            | Event::LogReceived { .. }
            | Event::Roster { .. }
            | Event::Refresh
            | Event::Site(_)
            | Event::Collected { .. }
            | Event::HazardAsked(_)) => {
                match &e {
                    Event::LogReceived { name, bytes, missing } => dlog!(Debug, "net", "for the features: a log {name} ({} bytes, {missing} parts missing)", bytes.len()),
                    _ => dlog!(Debug, "net", "for the features: {e:?}"),
                }
                for_features.push(e);
            }
            Event::Failed(why) => {
                c.connection_error = Some(why.clone());
                dlog!(Warn, "net", "session failed: {why}");
                m.notify(menu::connection_tip(&why), 8000);
                m.log(&format!("co-op: {why}"));
            }
        }
    }
    let Some(session) = &c.session else { return };

    if let Status::Closed(why) = &view.status {
        let why = why.clone();
        c.connection_error = Some(why.clone());
        end_session(m, c, &why);
        return;
    }
    if view.status != Status::Connected {
        c.rewind.clear();
        c.roam.reset();
        c.features.set_roam(None);
        c.field.abandon(m);
        if let Some(since) = c.held_since
            && since.elapsed() >= HOLD_FOR
        {
            dlog!(Info, "net", "the partner did not come back in {} s: removing their stand-in", HOLD_FOR.as_secs());
            c.partner.remove(m, me);
            c.held_since = None;
            c.held_name = None;
            m.hide_panel(larp_mod_api::panel::Surface::Hud);
            c.monitor.disconnected(false);
        }
        c.hud.clear(m);
        if c.partner.held()
            && let Some(since) = c.held_since
        {
            let left = HOLD_FOR.saturating_sub(since.elapsed()).as_secs();
            let text = format!("Waiting for {}   /   {left} s", c.partner_name);
            if runtime::custom_hud() {
                vicehook::label(&text, 0.5, 0.83, 0.95, 0xFFCB_73FF);
            } else {
                let mut p = larp_mod_api::panel::Panel::new(36);
                p.text(text, Tone::Warn);
                m.show_panel(larp_mod_api::panel::Surface::Hud, &p);
            }
        }
        for f in c.features.all() {
            f.idle(m, me);
        }
        // The companion let go in its idle: the stand-in may show again.
        c.partner.stand_aside = false;
        snapshot(m, c, None);
        return;
    }
    if c.rules_seen != Some(rules) {
        dlog!(Info, "rules", "in play ({}): {}", if view.hosting { "yours, as host" } else { "the host's" }, describe_rules(rules));
        if c.rules_seen.is_some() {
            m.notify(&format!("co-op rules: {}", describe_rules(rules)), 5000);
        }
        c.rules_seen = Some(rules);
    }

    let partner = view.partner.as_ref();
    if let Some(p) = partner { c.paired.stream(p.state_age, p.stalled(), p.stream_resumed); }
    let was_paused = c.roam.paused();
    {
        let before = (c.roam.phase, c.roam.channels);
        let was_guarded = c.roam.guard_story;
        let previous_report = c.roam.remote_status();
        c.roam.update(c.me_state.as_ref(), partner.and_then(|p| p.state.as_ref()), partner.and_then(|p| p.state_age));
        if previous_report != c.roam.remote_status() {
            dlog!(Info, "sync", "our replica on partner PC: {}", c.roam.remote_status());
        }
        if was_guarded != c.roam.guard_story {
            dlog!(Info, "roam", "session story guard active: {}", c.roam.guard_story);
            if !c.roam.guard_story {
                c.features.follow.release_roam_guard();
            }
        }
        let scan = if c.roam.guard_story { c.features.follow.free_roam_step(m, local_scene) } else { None };
        c.roam.check_guard(scan, partner.and_then(|p| p.state.as_ref()));
        if !c.roam.paused() && let Some(p) = partner {
            let distance = c.me_state.as_ref().zip(p.state.as_ref()).map(|(a, b)| {
                (a.pos[0] - b.pos[0]).hypot(a.pos[1] - b.pos[1])
            });
            let loading = local_scene || me.is_none() || p.state.as_ref().is_some_and(|s| s.scene);
            let seq = p.state_seq.filter(|_| p.state_age.is_some_and(|age| age <= roam::HIT_WINDOW));
            if p.stream_resumed {
                c.rewind.clear();
                // A polled game may have slept through the whole interruption.
                c.partner.prepare(false, true, None, None);
                c.roam.invalidate_hits();
            }
            if c.partner.prepare(loading, p.stalled() || c.roam.suspend_replica(), seq, distance) {
                c.roam.wait_for_stream();
            }
            if c.partner.take_reunion() {
                if view.hosting { c.world.refresh_host(); }
                c.features.appearance.recheck();
                c.roam.resync = true;
                c.last_replay = p.state_seq;
            }
        }
        // Only the guest applies replicas. Preserve the host's stream so
        // crossing the boundary does not wait for a fresh world broadcast.
        let local = if view.hosting || c.roam.sharing_nearby() { c.roam.channels } else { 0 };
        c.features.set_roam(Some(local));
        if before != (c.roam.phase, c.roam.channels) {
            dlog!(Info, "roam", "{} (local {:?}, peer {:?}, channels {:#06x}, replica {}, appearance {})",
                c.roam.phase.label(), c.me_state.as_ref().map(|s| s.roam),
                partner.and_then(|p| p.state.as_ref()).map(|s| s.roam), c.roam.channels,
                c.roam.allows(roam::PLAYER), c.roam.allows(roam::APPEARANCE));
            if c.roam.paused() {
                let alert = match c.roam.local_guard {
                    roam::Guard::Unavailable => "Mission monitor failed here. Sync paused. Restart your game.",
                    _ if c.roam.phase == roam::Phase::MonitorHold =>
                        "Partner's mission monitor failed. Sync paused until they restart.",
                    _ => "Story missions are unsupported. Still connected. Return to Free Roam to resume sync.",
                };
                m.notify(alert, 10000);
            } else if was_paused {
                m.notify("Mission guard cleared. Free Roam can resume.", 5000);
                c.roam.resync = true;
            } else {
                m.notify(c.roam.phase.label(), 4000);
            }
        }
    }

    // Publish changes only. No extra packet, polling timer or game API call.
    if sent_now {
        let info = compatibility::local(c);
        if info != c.profile {
            c.profile = info;
            session.set_compatibility(info);
        }
        if let Some(p) = partner {
            let current = compatibility::Report::read(c, p, view.hosting);
            if current.should_save(c.last_compatibility) {
                c.last_compatibility = Some(current);
            }
        }
    }

    // A frame collected before processing the interruption may contain
    // transient shots. Keep position and handshake traffic moving.
    if c.roam.suspend_replica() || c.roam.paused() {
        c.latch.interrupt();
        if let Some(state) = &mut c.me_state {
            state.shots = 0;
            state.quiet_shots = 0;
            state.flags &= !flags::SHOOTING;
        }
    }

    if !view.hosting && let (Some(player), Some(state)) = (me, c.me_state.as_ref()) {
        c.roam.track_owner(player, state);
    }
    let live = !local_scene && !c.team.downed() && !c.roam.suspend_replica() && !c.roam.paused()
        && me.is_some() && c.me_state.as_ref().is_some_and(|s| !s.scene && !s.dead && !s.has(flags::DOWNED | flags::SPECTATING))
        && partner.is_some_and(|p| p.state_age.is_some_and(|age| age <= roam::HIT_WINDOW)
            && p.state.as_ref().is_some_and(|s| !s.scene && !s.dead && !s.has(flags::DOWNED | flags::SPECTATING)));
    if !live {
        c.rewind.clear();
        c.latch.forget_contact();
        contacts.clear();
    } else if let Some(p) = partner {
        c.rewind.observe(p, viewed_at);
    }

    // Keep snapshots and the transport alive. Never echo a peer's hold.
    if sent_now
        && let Some(state) = &c.me_state
    {
        let mut held;
        let state = if c.roam.local_guard == roam::Guard::Clear {
            state
        } else {
            held = state.clone();
            c.roam.local_guard.signal(&mut held);
            &held
        };
        if let Some(seq) = session.send_state(state) {
            if live && let Some(player) = me {
                c.rewind.sample(m, player, state, seq);
            }
            if !view.hosting && !local_scene && !state.dead && !state.has(flags::DOWNED | flags::SPECTATING) {
                c.roam.note_sent(seq, state.pos);
            }
            dlog!(Trace, "send", "state #{seq}: {}", describe_me(state));
        }
    }

    let request = c.roam.recovery.take();
    if c.roam.paused() {
        if request.is_some() { m.notify("Resync skipped while the mission guard is active.", 3500); }
        // Do not replay queued fire snapshots after a mission hold.
        let _ = session.take_hazards();
        c.transit.clear();
        if !was_paused {
            c.world.release(m);
            c.partner.remove(m, me);
            c.team.pause_sync(m, me);
            c.monitor.paused();
            c.field.abandon(m);
            for f in c.features.all() {
                if f.free_roam() {
                    f.reset(m, me);
                }
            }
            c.hud.clear(m);
        }
        c.press_interact = false;
        c.auto_events.clear();
        c.last_replay = partner.and_then(|p| p.state_seq);
        c.latch.interrupt();
        snapshot(m, c, partner);
        return;
    }

    if !contacts.is_empty() {
        let timing = session.stats();
        for (data, received) in contacts {
            use coop_net::combat::Contact;
            match &data.contact {
                Contact::Player { .. } if !c.roam.allows(roam::WEAPONS) || !c.roam.allows(roam::PLAYER) => continue,
                Contact::Npc { .. } if !c.roam.combat() => continue,
                Contact::Entity { .. } if !c.roam.sharing_nearby() || !c.roam.allows(roam::STREET) => continue,
                Contact::Blast { .. } if !c.roam.sharing_nearby() => continue,
                _ => {}
            }
            if let Some(event) = c.rewind.validate(data, received, &timing, &c.features.crowd) {
                match event {
                    Event::NpcHit { attacker, amount, snapshot } => npc_hits.push((attacker, amount, snapshot)),
                    e @ Event::Hit { .. } => team_events.push(e),
                    other => for_features.push(other),
                }
            }
        }
    }
    if c.auto.active() { c.auto_events.clone_from(&for_features); }

    // Evaluate the guard before applying any events received on this frame.
    for event in team_events {
        match event {
            Event::Hit { amount, weapon } => {
                if partner.is_some_and(|p| p.state_age.is_some_and(|age| age <= roam::HIT_WINDOW))
                    && c.roam.allows(roam::WEAPONS) && c.roam.allows(roam::PLAYER) {
                    c.team.on_hit(m, me, rules, amount, weapon, partner_name);
                }
            }
            Event::Revived => {
                c.roam.invalidate_hits();
                c.team.on_revived(m, me, partner_name);
            }
            Event::Payout { amount } => c.team.on_payout(m, me, rules, amount, partner_name),
            _ => unreachable!(),
        }
    }

    // Quiet spells from the partner, long before the link gives up.
    if let Some(p) = partner {
        match c.quiet_since {
            None if p.heard_ago > QUIET_AFTER => {
                c.quiet_since = Some(Instant::now() - p.heard_ago);
                dlog!(Info, "net", "nothing from {} for {:.1} s", p.name, p.heard_ago.as_secs_f32());
            }
            Some(since) if p.heard_ago < Duration::from_millis(500) => {
                dlog!(Info, "net", "{} heard again after {:.1} s of silence", p.name, since.elapsed().as_secs_f32());
                c.quiet_since = None;
            }
            _ => {}
        }
        let seen = p.state.as_ref().map(Seen::of);
        if seen != c.them_seen {
            note_changes(&format!("partner {}", p.name), &mut c.them_seen, seen);
        }
    }

    let partner_role = partner.and_then(|p| p.role);
    if !c.warned_same_role
        && let (Some(mine), Some(theirs)) = (c.role, partner_role)
        && mine == theirs
    {
        c.warned_same_role = true;
        dlog!(Warn, "state", "both players play {}", mine.name());
        m.notify(&format!("co-op: you both play {}. One of you should load a {} save.", mine.name(), mine.other().name()), 10_000);
    }

    if view.hosting {
        // The save and crowd the guest should follow: see savesync.rs and crowd/.
        let extras = sync::HostExtras {
            save: None,
            crowd: c.features.crowd.sharing(),
        };
        c.features.mission_sync.saw_save(extras.save);
        c.world.host_tick_with(m, session, rules, extras);
    } else if c.settings.world_sync {
        c.world.guest_tick(m, partner.and_then(|p| p.world.as_ref()), partner.and_then(|p| p.world_age),
            local_scene, c.settings.air_sync);
    }

    let stats = session.stats();
    c.partner.approved_driver = c.features.wheel.approved_driver();
    let ping_ms = partner.and(stats.live_rtt());
    c.transit.policy.update(&stats, partner.and_then(|p| p.state_age));
    c.budget.network_pressure(c.transit.policy.busy());
    let mut visual = None;
    if let Some(p) = partner {
        if p.stream_resumed { c.transit.clear(); }
        c.partner.stand_aside = c.features.companion.taken_ped().is_some();
        // Movement can reuse the last network sample. Gunfire is a one-shot event.
        let mut state = p.state.clone();
        let style_channels = customization::Channels::common(c.profile, p.compatibility, c.roam.channels);
        if let Some(s) = &mut state {
            if p.state_age.is_none_or(|d| d > roam::HIT_WINDOW) {
                s.shots = 0;
                s.quiet_shots = 0;
            }
            if !c.roam.allows(roam::WEAPONS) {
                s.weapon = world::UNARMED;
                s.shots = 0;
                s.quiet_shots = 0;
                s.flags &= !(flags::SHOOTING | flags::RELOADING | flags::AIMING);
                s.aim = None;
            }
            style_channels.filter_vehicle(s);
            sync::consume_shots(s, p.state_seq, &mut c.last_replay);
        }
        let combat = c.roam.combat() && p.state_age.is_some_and(|age| age <= roam::HIT_WINDOW);
        if !combat || local_scene || c.team.downed() || me.is_none() {
            c.roam.invalidate_hits();
        }
        c.features.crowd.nearby = c.roam.sharing_nearby();
        c.features.objects.sites_on = c.roam.sharing_nearby() && c.roam.channels & roam::SITES != 0;
        if c.roam.sharing_nearby() && std::mem::take(&mut c.roam.resync) {
            c.features.crowd.recover(session, view.hosting);
            c.features.objects.refresh_sites();
        }
        let crowd = (view.hosting && combat).then_some(&c.features.crowd);
        let show = c.roam.allows(roam::PLAYER)
            && (c.roam.allows(roam::CARS) || state.as_ref().is_none_or(|s| s.vehicle.is_none()));
        let suspend = c.roam.suspend_replica() || me.is_none() || local_scene;
        let nearby = c.me_state.as_ref().zip(state.as_ref()).is_some_and(|(a, b)| {
            let [x, y, z] = a.pos;
            (x - b.pos[0]).hypot(y - b.pos[1]).hypot(z - b.pos[2]) <= 120.0
        });
        if suspend || !show { c.transit.clear(); }
        if suspend {
            c.partner.suspend(m, me, local_scene, state.as_ref().is_some_and(|s| s.scene));
        } else if show {
            if let (Some(s), Some(seq), Some(age)) = (&state, p.state_seq, p.state_age) {
                c.transit.ingest(motion, viewed_at);
                visual = Some(c.transit.render(s, seq, age, viewed_at, ping_ms));
            }
            if let Some(rendered)=visual.as_mut() { style_channels.filter_vehicle(rendered); }
            let replica = Instant::now();
            let previous_copy = c.partner.copy_instance();
            c.partner.step(m, me, visual.as_ref().or(state.as_ref()), p, p.role, local_scene, rules, crowd);
            if c.paired.on() && previous_copy != c.partner.copy_instance() {
                c.paired.note(paired::Phase::VehicleChanged);
            }
            c.pacing.replica.record(replica.elapsed());
        } else if c.partner.ped().is_some() || c.partner.car().is_some() || c.partner.pending() {
            // Explicit settings or incompatible capabilities, not a temporary gap.
            c.partner.remove(m, me);
        }
        let ped = c.partner.ped().filter(|g| Some(*g) != me);
        let sampled = c.monitor.sample(m, p, ped, local_scene || me.is_none() || c.partner.stand_aside
            || c.partner.pending() || (suspend && p.state_age.is_some_and(|age| age <= roam::HIT_WINDOW)),
            !show && !suspend, nearby);
        // Sample after stepping. Never replace a replica using an old visibility verdict.
        use recovery::Action as Repair;
        let wants = |kind| request == Some(kind) || request == Some(Repair::All);
        let live = !suspend && !c.partner.suspended() && !c.partner.stand_aside
            && p.state_age.is_some_and(|age| age <= roam::HIT_WINDOW)
            && !c.team.downed() && [c.me_state.as_ref(), state.as_ref()].into_iter().all(|s|
                s.is_some_and(|s| !s.dead && !s.scene && !s.has(flags::DOWNED | flags::SPECTATING)
                    && s.vehicle.as_ref().is_none_or(|v| !v.entering)));
        let ready = live && show && nearby && !c.partner.pending() && !c.partner.boarding();
        let mut character = false;
        let vehicle = ready && wants(Repair::Vehicle) && c.roam.allows(roam::CARS)
            && me.zip(state.as_ref().and_then(|s| s.vehicle.as_ref()))
                .is_some_and(|(player, v)| c.partner.refresh_vehicle(m, player, v));
        let styles = ready && wants(Repair::Appearance) && c.roam.allows(roam::APPEARANCE);
        let world_ready = live && c.roam.sharing_nearby()
            && c.roam.channels & (roam::STREET | roam::PROPS | roam::DOORS | roam::SITES) != 0;
        let area = world_ready && wants(Repair::World);
        let send_styles = styles || (vehicle && c.roam.allows(roam::APPEARANCE));
        if send_styles { c.features.appearance.recheck(); }
        if send_styles || area { session.request_snapshots(send_styles, area); }

        // A peer may ask for current snapshots only. Never relay the request
        // back, move entities, reset ledgers or change negotiated settings.
        let reply = live && (requested.0 || requested.1) && c.roam.recovery.allow_peer(Instant::now());
        if reply && requested.0 && c.roam.allows(roam::APPEARANCE) {
            c.features.appearance.republish();
        }
        if area || (reply && requested.1 && world_ready) {
            if view.hosting {
                c.world.refresh_host();
                c.features.crowd.recover(session, true);
                c.features.objects.refresh_host();
                c.features.doors.refresh_host();
            }
            if c.roam.allows(roam::SITES) { c.features.objects.refresh_sites(); }
        }
        let manual = wants(Repair::Character) && ready;
        let safe = show && nearby && !suspend && !c.partner.stand_aside && !c.partner.suspended()
            && !c.partner.pending() && !c.partner.boarding()
            && !c.team.downed() && c.me_state.as_ref().is_some_and(|s| !s.dead && s.vehicle.is_none()
                && !s.has(flags::DOWNED | flags::SPECTATING | flags::CLIMBING | flags::JUMPING))
            && p.state_age.is_some_and(|age| age <= roam::HIT_WINDOW)
            && state.as_ref().is_some_and(|s| !s.dead && !s.scene && s.vehicle.is_none()
                && !s.has(flags::DOWNED | flags::SPECTATING | flags::CLIMBING | flags::JUMPING));
        if safe && (manual || (sampled && c.monitor.repair_candidate()))
            && me.is_some_and(|g| world::vehicle_of(m, g).is_none())
            && ped.is_none_or(|g| world::vehicle_of(m, g).is_none())
            && (if manual { c.monitor.manual_due() } else { c.monitor.repair_due() })
        {
            dlog!(Info, "sync", "refreshing on-foot replica, status {}, ped {:?}, age {:?}",
                c.monitor.label(), ped, p.state_age);
            c.partner.refresh_ped(m, me);
            c.features.appearance.recheck();
            c.monitor.paused();
            character = manual;
        }
        if let Some(action) = request {
            let done = c.roam.recovery.finish(m, action, [character, vehicle, styles, area]);
            dlog!(Info, "sync", "manual recovery {action:?}: {done} scheduled");
        }
        if let Some((attacker, amount)) = c.partner.npc_hit.take()
            && let Some(snapshot) = p.state_seq && view.hosting && combat
        {
            let sent = session.send_combat(coop_net::combat::Combat {
                wall: coop_net::wall_ms(),
                snapshot,
                contact: coop_net::combat::Contact::Npc { attacker, amount },
            });
            dlog!(Info, "roam", "NPC {attacker} hit guest for {amount} at #{snapshot}, sent={sent}");
        }
        if !view.hosting && combat && !local_scene && !c.team.downed() && let Some(player) = me {
            let hp = world::health(m, player);
            let observed = Instant::now();
            c.roam.observe_loss(hp, observed);
            let horizon = (ping_ms.unwrap_or(0.) + 2. * stats.jitter_ms.unwrap_or(0.) + 50.).clamp(50., 400.);
            let window = Duration::from_millis(horizon as u64);
            for (attacker, amount, snapshot) in npc_hits {
                if !c.roam.accepts(snapshot) {
                    c.roam.expired_hits += 1;
                    continue;
                }
                if !world::is_dead(m, player) {
                    if !c.roam.first_hit((attacker, amount, snapshot)) {
                        c.roam.suppressed += 1;
                        continue;
                    }
                    c.roam.observe_hit(snapshot);
                    if c.features.crowd.hit_here(m, player, attacker)
                        && c.roam.match_loss(snapshot, amount, observed, window) {
                        c.roam.suppressed += 1;
                        continue;
                    }
                    world::apply_damage(m, player, amount, 0);
                    c.roam.health = world::health(m, player);
                    dlog!(Info, "roam", "applied NPC {attacker} hit for {amount} at #{snapshot}");
                }
            }
        }
        for (amount, weapon) in c.partner.hits.drain(..) {
            if !c.roam.allows(roam::WEAPONS) || !show
                || p.state_age.is_none_or(|age| age > roam::HIT_WINDOW) { continue; }
            let Some(target) = p.state_seq.filter(|_| live) else { continue };
            let (wall, snapshot, trace) = c.latch.contact(c.me_state.as_ref(), weapon, target, true);
            let sent = session.send_combat(coop_net::combat::Combat {
                wall, snapshot,
                contact: coop_net::combat::Contact::Player { amount, weapon, trace },
            });
            dlog!(Debug, "team", "hit on {} for {amount} sent ({sent})", p.name);
        }
    }

    // Shared trouble, and what to show.
    let key = key_name(c.settings.interact_key);
    // A suspended replica is retained for recovery, not available for rides,
    // revives, seat swaps, or other interactions using the previous sample.
    let available = !c.partner.suspended() && !c.roam.suspend_replica() && !local_scene && me.is_some();
    let them = partner.filter(|_| available).and_then(|p| p.state.as_ref());
    if c.paired.on() && !local_scene && let Some((a, b)) = c.me_state.as_ref().zip(them)
        && [a, b].iter().all(|s| !s.vehicle.as_ref().is_some_and(|v| v.entering))
    {
        c.paired.seats([a,b].map(|s| s.vehicle.as_ref().map(|v| v.seat)));
    }
    let stand_in = c.partner.ped().filter(|_| available && !c.partner.pending());
    let their_car = c.partner.car().filter(|_| available);
    let ctx = team::Ctx {
        pursuit: if !c.roam.sharing_nearby() || !c.roam.allows(roam::POLICE) {
            team::Pursuit::Paused
        } else if view.hosting {
            team::Pursuit::Host
        } else if c.roam.combat() {
            team::Pursuit::Mirror
        } else {
            team::Pursuit::Guest
        },
        me,
        them,
        name: partner_name,
        stand_in,
        their_car,
        local_driver_car: c.latch.sampled_car().filter(|_| c.me_state.as_ref()
            .and_then(|p| p.vehicle.as_ref()).is_some_and(|v| !v.entering && v.seat == -1)),
        ride_sample: partner.filter(|p| available && !input_owned && !c.partner.pending()
            && p.state_age.is_some_and(|age| age <= roam::HIT_WINDOW))
            .and_then(|p| c.partner.protected_ride().zip(p.state_seq)),
        rules,
        interact: (std::mem::take(&mut c.press_interact) || m.key_pressed(c.settings.interact_key)) && !input_owned,
        key: &key,
    };
    let live_loot = available && c.roam.channels & roam::ENABLED != 0
        && partner.and_then(|p| p.state_age).is_some_and(|age| age <= Duration::from_secs(2));
    c.team.loot.update(them.filter(|_| live_loot).and_then(|p| p.loot));
    c.team.payments = live_loot && c.roam.channels & roam::PAYMENTS != 0;
    let mut prompt = c.team.step(m, session, &ctx, &mut c.paired);
    let mut ride_hint = c.team.ride_hint;
    if prompt.is_none() && !local_scene && !input_owned
        && partner.is_some_and(|p| p.state_age.is_some_and(|age| age >= Duration::from_millis(750))
            && p.state.as_ref().and_then(|s| s.vehicle.as_ref()).is_some_and(|v| v.seat == -1))
        && c.partner.car().is_some_and(|car| Some(car) == c.latch.sampled_car())
        && c.me_state.as_ref().and_then(|s| s.vehicle.as_ref()).is_some_and(|v| v.seat >= 0)
    {
        prompt = Some(("Driver updates delayed".into(), false));
    }
    let companion = c.features.companion.taken_ped();
    if let Some(p) = partner {
        let fast = |s: &PlayerState| s.vel[0].hypot(s.vel[1]) >= world::TOO_FAST_TO_LIST;
        let fighting = |s: &PlayerState| s.shots > 0 || s.has(flags::SHOOTING | flags::AIMING);
        let fresh = them.filter(|_| p.state_age.is_some_and(|age| age <= roam::HIT_WINDOW));
        c.budget.begin(start, c.roam.sharing_nearby(),
            c.me_state.as_ref().is_some_and(fast) || fresh.is_some_and(fast),
            c.me_state.as_ref().is_some_and(fighting) || fresh.is_some_and(fighting));
        let styles = customization::Channels::common(c.profile, p.compatibility, c.roam.channels);
        if !c.partner.suspended() { c.features.appearance.negotiate(styles); }
        let f = feature::Frame {
            budget: &c.budget,
            visual: visual.as_ref(),
            latch: &c.latch,
            me,
            me_state: c.me_state.as_ref(),
            session,
            partner: p,
            them,
            hosting: view.hosting,
            effects: available && c.roam.effects_allowed(p.state_age),
            local_scene,
            stand_in,
            their_car,
            copy_instance: c.partner.copy_instance().filter(|_| available),
            parked_car: if c.roam.allows(roam::CARS) { c.latch.parked_car(c.me_state.as_ref()) } else { None },
            retaining_styles: c.partner.suspended(),
            styles,
            cars: c.roam.allows(roam::CARS),
            sampled_car: c.latch.sampled_car(),
            companion,
            downed: c.team.downed(),
            rules,
            // The team's revive or ride prompt, when shown, has the key.
            input_owned,
            interact: ctx.interact && (prompt.is_none() || c.team.passive_notice()),
            settings: &c.settings,
        };
        let mut timings = [None; 3];
        for feature in c.features.all() {
            if !feature.free_roam() {
                continue;
            }
            let job = match feature.name() {
                "crowd" => Some(budget::Job::Crowd),
                "objects" => Some(budget::Job::Objects),
                "doors" => Some(budget::Job::Doors),
                _ => None,
            };
            let timed = job.map(|j| (j, Instant::now()));
            for e in for_features.iter().filter(|e| !matches!(e, Event::Test(_))) {
                feature.on_event(m, &f, e);
            }
            // The most urgent line shows: the team's first, then each feature's.
            if let Some(line) = feature.step(m, &f)
                && prompt.as_ref().is_none_or(|p| line.1 && !p.1)
            {
                ride_hint = false;
                prompt = Some(line);
            }
            if let Some((j, t)) = timed { timings[j as usize] = Some((j, t.elapsed())); }
        }
        for (job, elapsed) in timings.into_iter().flatten() { c.budget.record(job, elapsed); }
    }
    // The field test: its messages, the events its steps wait for, its frame.
    for e in &for_features {
        c.field.on_event(m, session, e);
    }
    let field_reqs = {
        let look = fieldtest::Look {
            me,
            them,
            them_age: partner.and_then(|p| p.state_age),
            stand_in,
            their_car,
            downed: c.team.downed(),
            spectating: c.features.spectate.watching(),
            spectate_on: c.settings.spectate,
            revive_on: rules.revive,
        };
        c.field.step(m, session, &look)
    };
    for req in field_reqs {
        match req {
            fieldtest::Request::Press => c.press_interact = true,
            fieldtest::Request::ResetPlayer => {
                if let Some(p) = me {
                    c.features.spectate.reset(m, Some(p));
                    c.team.interrupt_ride(&mut c.paired);
                    let text = c.team.reset_player(m, p);
                    dlog!(Info, "fieldtest", "reset: {text}");
                }
            }
            fieldtest::Request::Command(words) => {
                let w: Vec<&str> = words.iter().map(String::as_str).collect();
                let r = c.features.all().into_iter().find_map(|f| f.command(&w)).unwrap_or_else(|| Err("no feature knows it".into()));
                dlog!(Info, "fieldtest", "ran `{}`: {r:?}", words.join(" "));
            }
        }
    }
    // The self-test's and the field test's panels have the corner while they show.
    if c.selftest.is_none() && !c.field.showing() {
        if ride_hint && (input_owned || local_scene || !c.settings.interface.notifications) { prompt = None; }
        let info = partner.map(|_| hud::Info { ride_style: ride_hint.then_some(c.settings.interface), ping_ms, fresh: !local_scene && partner.and_then(|p| p.state_age).is_some_and(|d| d <= Duration::from_secs(1)), loot: c.team.loot.line(), name: partner_name, them, me: c.me_state.as_ref(), stand_in, prompt });
        c.hud.step(m, c.settings.hud, info);
    }

    // The clock offset, always: tools/merge_logs.py lines the logs up by it.
    if let Some(offset) = stats.clock_offset_ms
        && c.last_offset.is_none_or(|t| t.elapsed() >= OFFSET_EVERY)
    {
        c.last_offset = Some(Instant::now());
        dlog!(
            Info,
            "clock",
            "clock-offset offset_ms={offset} rtt_ms={:.1} session={:016x} (partner's clock minus this PC's)",
            stats.clock_offset_rtt_ms.unwrap_or(0.0),
            stats.session_id.unwrap_or(0)
        );
    }
    for note in std::mem::take(&mut c.features.companion.marks) {
        mark(m, c, &note);
    }
    snapshot(m, c, partner);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_vicehook_the_link_has_its_own_thread() {
        assert_eq!(link().0, Drive::Thread);
    }
}
