//! One end of the link: a UDP socket and a thread that reads it.
//!
//! The game thread never waits on the network. It sends with
//! [`Session::send_state`] / [`Session::send_world`] (a UDP send does not
//! block), and once a frame takes a [`View`] of what has arrived and the
//! [`Event`]s since the last look. The reading thread answers the handshake,
//! keeps the link alive with pings, and notices when the other side goes.
//!
//! For finding bugs it also counts what goes over the link ([`NetStats`]),
//! measures the round trip and how far apart the two PCs' clocks are, and
//! keeps a line of text for everything notable it does ([`Session::trace`]).

use std::collections::VecDeque;
use std::hash::{BuildHasher, Hasher};
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::{
    Ask, Boom, Door, Ent, Gift, Hazard, MAX_DOORS, MAX_ENTS, MAX_HAZARDS, MAX_PROPS, Prop, MAX_PACKET, MAX_SCRIPTS, Msg, PROTOCOL, PlayerState, Role,
    LOG_CHUNK, MAX_LOG, MAX_LOG_NAME, MAX_MISSION_BLIPS, MissionBlip, Outcome, SAVE_CHUNK, SCRIPTS_PER_MSG, SaveOffer, Signal, Test, WorldState, b64_decode, b64_encode,
    clean_code, clean_mission_name, clean_mission_reason, clean_name, clean_note, clean_version, decode, encode, newer, wall_ms,
};

/// Who this end is.
#[derive(Clone, Debug, PartialEq)]
pub struct Me {
    pub name: String,
    pub role: Option<Role>,
    /// A host lets in only a guest with the same code. Empty: no code.
    pub code: String,
    /// This end's mod version and build ([`crate::clean_version`]); sent in
    /// the handshake so a mismatch names both.
    pub version: String,
}

/// How long things may take. The defaults suit the game; tests shorten them.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// Silence after which the other side counts as gone.
    pub peer_timeout: Duration,
    /// How long a guest keeps asking a host that does not answer.
    pub give_up: Duration,
    /// How often a joining guest says hello again.
    pub hello_every: Duration,
    /// How often each side pings while connected.
    pub ping_every: Duration,
    /// How long a guest must have been silent before a hello from another
    /// address takes its place.
    pub rejoin_after: Duration,
    /// How long a guest that lost a host it was connected to keeps asking
    /// it to take it back ([`Timing::give_up`] is only for the first try).
    pub reconnect_for: Duration,
    /// How often a host made with [`Session::host_punch`] sends a punch.
    pub punch_every: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            peer_timeout: Duration::from_secs(12),
            give_up: Duration::from_secs(30),
            hello_every: Duration::from_secs(1),
            ping_every: Duration::from_secs(1),
            rejoin_after: Duration::from_secs(3),
            reconnect_for: Duration::from_secs(120),
            punch_every: Duration::from_millis(500),
        }
    }
}

/// How long a punching host goes on punching after its guest joined, so the
/// guest's router has seen traffic both ways before the punches stop.
const PUNCH_AFTER_JOIN: Duration = Duration::from_secs(10);


/// This PC's address on its own network (what a friend on the same network
/// joins), from the route the system would use. Nothing is sent: connecting
/// a UDP socket only picks the route.
pub fn lan_address() -> Option<IpAddr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

/// Why a join got no answer, with what to try next, by the kind of address.
pub fn no_answer(host: SocketAddr) -> String {
    let ip = host.ip();
    let port = host.port();
    let what = if ip.is_loopback() {
        format!("nothing answers on this PC at UDP {port}: start hosting in the other game first (same port)")
    } else if match ip {
        std::net::IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        std::net::IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
    } {
        format!("the host must be hosting already, on UDP {port}, and allow the game through Windows Firewall")
    } else {
        format!("check LAN/VPN membership or forward UDP {port} for internet play. No port forwarding? Try NAT punch together.")
    };
    format!("no answer from {host}: {what}")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Hosting, nobody joined yet (or the guest left).
    Waiting,
    /// Joining: hello sent, no answer yet.
    Connecting,
    Connected,
    /// Over, and why. The session does nothing more.
    Closed(String),
}

/// Something that happened, reported once.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Combat { data: crate::combat::Combat, received: Instant },
    Joined { name: String, role: Option<Role> },
    Left { name: String, reason: String },
    /// The other player now plays someone else.
    RoleChanged { name: String, role: Option<Role> },
    /// The other player marked a moment (see [`Session::send_mark`]).
    Mark { name: String, id: u32, note: String },
    /// The other player hurt this one's stand-in (friendly fire).
    Hit { amount: i32, weapon: u32 },
    NpcHit { attacker: u16, amount: i32, snapshot: u32 },
    /// The other player helped this one up.
    Revived,
    /// The other player gives this one money.
    Payout { amount: i32 },
    /// The other player asks something of this one ([`Session::send_answer`]
    /// with this `id` replies).
    Asked { id: u32, ask: Ask },
    /// The other player answered this one's ask numbered `to`.
    Answered { to: u32, yes: bool },
    /// A ping on the map or a quick line from the other player.
    Signal(Signal),
    /// The other player gave this one something.
    Gift(Gift),
    /// A field test message from the other player.
    Test(Test),
    /// On the host: the guest hurt its copy of entity `ent` (see
    /// [`Session::send_impact`]).
    Impact {
        ent: u16,
        amount: i32,
        weapon: u32,
    },
    /// On the host: the guest asks for the newest save.
    SaveAsked,
    /// On the guest: the host sends a save; ask for its bytes with
    /// [`Session::send_save_want`].
    SaveOffered(SaveOffer),
    /// On the host: the guest wants save `id` from byte `at` on.
    SaveWanted {
        id: u32,
        at: u32,
    },
    /// On the host: the guest has save `id` whole (`ok`), or gave up on it.
    SaveDone {
        id: u32,
        ok: bool,
    },
    /// On the guest: the host's game started a mission (see
    /// [`Session::send_mission_start`]). `wall` is the host's clock.
    MissionStarted {
        script: u32,
        name: String,
        wall: u64,
    },
    /// On the guest: the host's mission ended, as best the host can tell.
    MissionEnded {
        script: u32,
        outcome: Outcome,
        reason: String,
    },
    /// The partner sent a log: `missing` parts never came (filled with a
    /// note in `bytes`).
    LogReceived {
        name: String,
        bytes: Vec<u8>,
        missing: u16,
    },
    /// On the guest: an explosion went off in the host's game.
    Boom(Boom),
    /// On the host: the guest walked into its copy of pickup `prop`.
    Collected { prop: u16 },
    Site(crate::Site),
    Style { id: u32, model: u64, vehicle: Option<u32>, bytes: Vec<u8> },
    Roster { round: u32, ids: Vec<u16> },
    Refresh,
    Snapshots { styles: bool, world: bool },
    /// On the host: the guest's game had an explosion the guest caused;
    /// make it for real (see [`Session::send_boom_ask`]).
    BoomAsked(Boom),
    /// On the host: the guest's game started a fire; start it for real
    /// (see [`Session::send_hazard_ask`]).
    HazardAsked(Hazard),
    /// The session ended without ever connecting, or was refused.
    Failed(String),
}

/// The other player, as last heard.
#[derive(Clone, Debug, PartialEq)]
pub struct PartnerView {
    pub name: String,
    pub role: Option<Role>,
    pub addr: SocketAddr,
    /// Their mod version, from the handshake ("" from an older build).
    pub version: String,
    pub state: Option<PlayerState>,
    /// The sequence number of `state`.
    pub state_seq: Option<u32>,
    /// How old `state` is.
    pub state_age: Option<Duration>,
    /// A gap ended since the last gameplay frame, even if the game was blocked.
    pub stream_resumed: bool,
    /// Only from a fresh, matched pong belonging to this partner.
    pub compatibility: Option<crate::Compatibility>,
    /// Only on a guest: the host's clock and weather.
    pub world: Option<WorldState>,
    /// Time since the last valid world packet, independent of player traffic.
    pub world_age: Option<Duration>,
    /// How long since anything was heard from them.
    pub heard_ago: Duration,
}

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub status: Status,
    pub hosting: bool,
    pub port: u16,
    pub partner: Option<PartnerView>,
}

/// Who reads the socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drive {
    /// A thread of the session's own, which answers even while the game is
    /// on a loading screen. Not for a plugin host that unloads DLLs without
    /// letting their threads finish (ViceHook's hot reload).
    Thread,
    /// The game: [`Session::poll`] once a frame reads what arrived and keeps
    /// the link up. No thread.
    Polled,
}

/// What has gone over the link since the session started.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetStats {
    pub mapped: Option<SocketAddr>,
    pub mapping: Option<&'static str>,
    pub route: Option<&'static str>,
    pub coordinator: Option<&'static str>,
    pub relay_allowed: bool,
    pub route_changes: u64,
    pub discarded_frames: u64,
    pub registration_errors: u64,
    pub discovery_errors: u64,
    pub jitter_ms: Option<f32>,
    pub last_pong: Option<Instant>,
    /// Percentage of missing sequence numbers in the last 32 accepted state intervals.
    pub recent_gap_pct: Option<f32>,
    pub state_stalls: u64,
    pub threaded: bool,
    /// Presentation samples only. Does not count UDP loss.
    pub motion_evictions: u64,
    pub oldest_motion_age: Option<Duration>,
    pub last_send_interval: Option<Duration>,
    pub frame_stalls: u64,
    pub longest_frame_gap: Option<Duration>,
    pub expired_effects: u64,
    pub rejected_combat: u64,
    pub repeated_combat: u64,
    pub poll_limits: u64,
    pub queue_peak: usize,
    pub queue_drops: u64,
    pub merged_requests: u64,
    pub last_state_gap: Option<Duration>,
    pub last_rejoin: Option<Duration>,
    pub refreshes: u64,
    pub peer_restarts: u64,
    pub timeouts: u64,
    pub recoveries: u64,
    pub recovering: bool,
    pub hello_attempts: u64,
    pub punch_sent: u64,
    pub punch_received: u64,
    pub closed_replies: u64,
    pub requested_port: Option<u16>,
    pub retry_limit_secs: u64,
    pub retry_started: Option<Instant>,
    /// Names the session in both players' logs (the host makes it up).
    pub session_id: Option<u64>,
    pub sent: u64,
    pub sent_bytes: u64,
    pub received: u64,
    pub received_bytes: u64,
    /// Datagrams that were not a message.
    pub bad: u64,
    /// Messages from an address that is not the partner's.
    pub foreign: u64,
    /// Hellos the host turned away.
    pub refused: u64,
    /// Guest-side outcomes, independent of host refusal and established link counters.
    pub join_refusals: u64,
    pub join_timeouts: u64,
    /// The partner's states taken.
    pub states: u64,
    /// States that arrived after a newer one (dropped).
    pub states_late: u64,
    /// States with impossible numbers (dropped).
    pub states_insane: u64,
    /// Gaps in the partner's sequence numbers: states lost on the way.
    pub states_missed: u64,
    pub pings: u64,
    pub pongs: u64,
    /// Round trip: the latest, a smoothed average, and the worst.
    pub rtt_last_ms: Option<f32>,
    pub rtt_avg_ms: Option<f32>,
    pub rtt_max_ms: f32,
    /// The partner's clock minus ours (ms), from the quickest recent round
    /// trip, and that round trip.
    pub clock_offset_ms: Option<i64>,
    pub clock_offset_rtt_ms: Option<f32>,
}

struct Partner {
    addr: SocketAddr,
    name: String,
    version: String,
    role: Option<Role>,
    last_heard: Instant,
    state: Option<(u32, PlayerState, Instant)>,
    world: Option<(WorldState, Instant)>,
}

const STALL: Duration = Duration::from_secs(2);
const PONG_FRESH: Duration = Duration::from_secs(5);

impl PartnerView {
    pub fn stalled(&self) -> bool {
        self.state_age.is_some_and(|age| age >= STALL)
    }
}

impl NetStats {
    pub fn live_rtt(&self) -> Option<f32> {
        self.rtt_avg_ms.filter(|_| self.last_pong.is_some_and(|t| t.elapsed() < PONG_FRESH))
    }

    /// Live diagnostics only. Never disconnect or change send rates on this estimate.
    pub fn quality(&self, peer: Option<&PartnerView>) -> &'static str {
        let Some(peer) = peer else {
            return if self.recovering { "Reconnecting" } else { "Waiting for peer" };
        };
        if peer.heard_ago >= Duration::from_secs(3) { return "No packets"; }
        if peer.stalled() { return "State stalled"; }
        if peer.state.as_ref().is_some_and(|s| s.scene) { return "Partner loading"; }
        if peer.state.is_none() { return "Awaiting state"; }
        if peer.stream_resumed { return "Resuming"; }
        if peer.state_age.is_some_and(|a| a >= Duration::from_millis(750)) { return "Delayed state"; }
        let Some(rtt) = self.live_rtt() else {
            return if self.last_pong.is_some() { "No recent pong" } else { "Measuring" };
        };
        let Some(gaps) = self.recent_gap_pct else { return "Measuring" };
        let jitter = self.jitter_ms.unwrap_or_default();
        if gaps >= 5.0 || jitter >= 50.0 { "Unstable" }
        else if rtt >= 150.0 { "High latency" }
        else if gaps >= 1.0 || jitter >= 20.0 || rtt >= 80.0 { "Fair" }
        else { "Good" }
    }
}

#[derive(Default)]
struct GapWindow {
    values: [u32; 32],
    cursor: usize,
    count: usize,
    missing: u64,
}

impl GapWindow {
    fn record(&mut self, missed: u32) -> Option<f32> {
        self.missing -= u64::from(self.values[self.cursor]);
        self.missing += u64::from(missed);
        self.values[self.cursor] = missed;
        self.cursor = (self.cursor + 1) % self.values.len();
        self.count = (self.count + 1).min(self.values.len());
        (self.count >= 10).then(|| 100.0 * self.missing as f32 / (self.count as u64 + self.missing) as f32)
    }
}

const MOTION_LIMIT: usize = 12;
type Motion = (u32, Instant, PlayerState);
struct Shared {
    motion: VecDeque<Motion>,
    last_state_send: Option<Instant>,
    local_info: Option<crate::Compatibility>,
    peer_info: Option<crate::Compatibility>,
    gaps: GapWindow,
    stream_resumed: bool,
    last_frame: Option<Instant>,
    resume_after: Option<u32>,
    drain_pending: bool,
    limited: bool,
    retry_since: Option<Instant>,
    me: Me,
    status: Status,
    partner: Option<Partner>,
    events: VecDeque<Event>,
    trace: VecDeque<String>,
    trace_dropped: u64,
    stats: NetStats,
    /// Pings on their way: id, when, our clock then.
    pings: VecDeque<(u32, Instant, u64)>,
    /// Recent (round trip, clock offset) samples.
    offsets: VecDeque<(f32, i64)>,
    /// The partner's recent mark ids: each is sent twice.
    marks_seen: VecDeque<u32>,
    /// The partner's recent one-off events (kind, id): each is sent three
    /// times.
    once_seen: VecDeque<(u8, u32)>,
    combat_seen: Option<(u32, u128)>,
    /// On a guest: the host's entity rounds not yet taken, oldest first.
    ents: VecDeque<(u32, Vec<Ent>)>,
    /// On a guest: the host's prop rounds not yet taken, oldest first.
    props: VecDeque<(u32, Vec<Prop>)>,
    /// On a guest: the host's hazard rounds not yet taken, oldest first.
    hazards: VecDeque<(u32, Vec<Hazard>)>,
    /// On a guest: the host's door rounds not yet taken, oldest first.
    doors: VecDeque<(u32, Vec<Door>)>,
    /// On a guest: the script round being put together (round, parts, the
    /// parts so far), and the last whole one.
    scripts_building: Option<ScriptRound>,
    scripts: Option<(u32, Vec<u32>)>,
    /// On a guest: the host's last mission blip list, by round.
    mission_blips: Option<(u32, Vec<MissionBlip>)>,
    /// On a guest: save bytes not yet taken: (save id, offset, bytes).
    save_chunks: VecDeque<(u32, u32, Vec<u8>)>,
    /// A log the partner is sending.
    log: Option<LogBuild>,
    /// The last log taken whole: its second pass is ignored.
    log_done: Option<u32>,
}

/// A log being put together from its parts.
struct LogBuild {
    id: u32,
    name: String,
    got: Vec<Option<Vec<u8>>>,
    last: Instant,
}

impl LogBuild {
    /// The bytes so far, a note where a part is missing, and how many are.
    fn finish(self) -> (String, Vec<u8>, u16) {
        let mut bytes = Vec::new();
        let mut missing = 0u16;
        for (i, p) in self.got.into_iter().enumerate() {
            match p {
                Some(p) => bytes.extend_from_slice(&p),
                None => {
                    missing += 1;
                    bytes.extend_from_slice(format!("\n[bc_coop: part {i} of this log never arrived]\n").as_bytes());
                }
            }
        }
        (self.name, bytes, missing)
    }
}

/// A part of a log from the partner. A part of a newer sending ends an
/// unfinished older one as it is.
fn take_log_part(s: &mut Shared, id: u32, part: u16, parts: u16, name: String, data: String) {
    let max_parts = MAX_LOG.div_ceil(LOG_CHUNK) as u16;
    let bytes = b64_decode(&data);
    let ok_name = !name.is_empty() && name.len() <= MAX_LOG_NAME && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let Some(bytes) = bytes.filter(|b| b.len() <= LOG_CHUNK && parts > 0 && parts <= max_parts && part < parts && ok_name) else {
        s.trace(format!("dropped a bad log part {part}/{parts} of log {id}"));
        return;
    };
    if s.log_done == Some(id) {
        return;
    }
    match &s.log {
        Some(b) if b.id == id && b.got.len() == usize::from(parts) => {}
        Some(b) if b.id == id => return,
        _ => {
            if let Some(old) = s.log.take() {
                let (name, bytes, missing) = old.finish();
                s.event(Event::LogReceived { name, bytes, missing });
            }
            s.log = Some(LogBuild { id, name, got: vec![None; usize::from(parts)], last: Instant::now() });
        }
    }
    let Some(b) = &mut s.log else { return };
    b.got[usize::from(part)] = Some(bytes);
    b.last = Instant::now();
    if b.got.iter().all(Option::is_some) {
        s.log_done = Some(id);
        let (name, bytes, missing) = s.log.take().map(LogBuild::finish).unwrap_or_default();
        s.event(Event::LogReceived { name, bytes, missing });
    }
}

/// A script round being put together: round, parts, the parts so far.
type ScriptRound = (u32, u16, Vec<Option<Vec<u32>>>);

/// Events kept for a game that stops looking: the oldest go first.
const MAX_EVENTS: usize = 64;
/// Trace lines kept for a game that stops looking.
const MAX_TRACE: usize = 2000;
/// Bad and foreign datagrams traced one by one before only being counted.
const TRACE_EACH: u64 = 10;
/// Pings remembered while waiting for their pongs.
const MAX_PINGS: usize = 16;
/// Round trips the clock offset is chosen from.
const OFFSET_SAMPLES: usize = 15;

impl Shared {
    fn new(me: Me) -> Shared {
        Shared {
            local_info: None,
            peer_info: None,
            gaps: GapWindow::default(),
            stream_resumed: false,
            last_frame: None,
            motion: VecDeque::new(),
            last_state_send: None,
            resume_after: None,
            drain_pending: false,
            limited: false,
            retry_since: None,
            me,
            status: Status::Waiting,
            partner: None,
            events: VecDeque::new(),
            trace: VecDeque::new(),
            trace_dropped: 0,
            stats: NetStats::default(),
            pings: VecDeque::new(),
            offsets: VecDeque::new(),
            marks_seen: VecDeque::new(),
            once_seen: VecDeque::new(),
            combat_seen: None,

            ents: VecDeque::new(),
            props: VecDeque::new(),
            hazards: VecDeque::new(),
            doors: VecDeque::new(),
            scripts_building: None,
            scripts: None,
            mission_blips: None,
            save_chunks: VecDeque::new(),
            log: None,
            log_done: None,
        }
    }

    fn interrupt(&mut self, timeout: bool) {
        if timeout { self.stats.timeouts += 1; } else { self.stats.peer_restarts += 1; }
        self.retry_since = Some(Instant::now());
        self.stats.recovering = true;
    }

    // Only the consumer can observe a game stall while a socket worker is healthy.
    // Preserve durable events; transient combat cannot be applied after a load.
    fn frame_boundary(&mut self, now: Instant) {
        let gap = self.last_frame.replace(now).map(|at| now.saturating_duration_since(at));
        if let Some(gap) = gap {
            self.stats.longest_frame_gap = Some(self.stats.longest_frame_gap.unwrap_or_default().max(gap));
            if gap >= STALL && self.partner.is_some() {
                self.stats.frame_stalls += 1;
                self.motion.clear();
                self.stats.oldest_motion_age = None;
                self.ents.clear();
                self.hazards.clear();
                self.drain_pending = !self.stats.threaded && self.limited;
                self.stream_resumed = true;
                self.resume_after = self.partner.as_ref().and_then(|p| p.state.as_ref().map(|x| x.0));
                self.pings.clear();
                self.offsets.clear();
                self.stats.last_pong = None;
                self.stats.rtt_avg_ms = None;
                self.stats.rtt_last_ms = None;
                self.stats.jitter_ms = None;
                self.stats.clock_offset_ms = None;
                self.stats.clock_offset_rtt_ms = None;
            }
        }
        // After a paused polling loop, several frames may drain the same old burst.
        // Require a later sequence *after* the first fully drained frame.
        if self.drain_pending {
            self.resume_after = self.partner.as_ref().and_then(|p| p.state.as_ref().map(|x| x.0));
            self.drain_pending = self.limited;
        }
        if self.stream_resumed || self.resume_after.is_some() || gap.is_some_and(|d| d>=Duration::from_millis(750)) {
            let before = self.events.len();
            self.events.retain(|e| !matches!(e, Event::Combat { .. } | Event::Hit { .. } | Event::NpcHit { .. }
                | Event::Impact { .. } | Event::Boom(_) | Event::BoomAsked(_) | Event::HazardAsked(_)));
            self.stats.expired_effects += (before - self.events.len()) as u64;
        }
    }

    fn event(&mut self, e: Event) {
        if matches!(&e, Event::Joined { .. }) && self.stats.recovering {
            self.stats.recoveries += 1;
            self.stats.last_rejoin = self.retry_since.take().map(|t| t.elapsed());
            self.stats.recovering = false;
        }
        if matches!(&e, Event::Failed(_)) {
            self.stats.recovering = false;
            self.retry_since = None;
        }
        if matches!(&e, Event::Left { .. }) {
            // No queued gameplay from the old connection belongs to a new peer.
            self.events.retain(|e| matches!(e, Event::Joined { .. } | Event::Left { .. } | Event::Failed(_)));
            self.ents.clear();
            self.props.clear();
            self.hazards.clear();
            self.doors.clear();
            self.save_chunks.clear();
            self.scripts_building = None;
            self.scripts = None;
            self.mission_blips = None;
            self.log = None;
            self.log_done = None;
            self.once_seen.clear();
            self.combat_seen = None;
            // Retire the old combat namespace even when the host stays open.
            self.stats.session_id = None;
            self.marks_seen.clear();
            self.pings.clear();
            self.offsets.clear();
            self.gaps = GapWindow::default();
            self.stream_resumed = false;
            self.resume_after = None;
            self.motion.clear();
            self.last_state_send = None;
            self.stats.last_send_interval = None;
            self.stats.oldest_motion_age = None;
            self.drain_pending = false;
            self.stats.recent_gap_pct = None;
            self.stats.last_pong = None;
            self.peer_info = None;
            self.stats.rtt_last_ms = None;
            self.stats.jitter_ms = None;
            self.stats.rtt_avg_ms = None;
            self.stats.clock_offset_ms = None;
            self.stats.clock_offset_rtt_ms = None;
        }
        // Combine equivalent requests without reordering discrete transactions.
        if let Event::Snapshots { styles, world } = &e
            && let Some(Event::Snapshots { styles: a, world: b }) =
                self.events.iter_mut().find(|v| matches!(v, Event::Snapshots { .. })) {
            *a |= *styles;
            *b |= *world;
            self.stats.merged_requests += 1;
            return;
        }
        if matches!(e, Event::Refresh) && self.events.iter().any(|v| matches!(v, Event::Refresh)) {
            self.stats.merged_requests += 1;
            return;
        }
        if self.events.len() >= MAX_EVENTS {
            fn priority(e: &Event) -> u8 {
                match e {
                    Event::Joined { .. } | Event::Left { .. } | Event::Failed(_) => 3,
                    Event::Revived | Event::Payout { .. } | Event::Gift(_) | Event::Collected { .. }
                    | Event::Combat { .. } | Event::Site(_) | Event::Hit { .. } | Event::NpcHit { .. } | Event::Impact { .. } => 2,
                    Event::Mark { .. } | Event::Signal(_) | Event::Test(_) | Event::Refresh
                    | Event::Snapshots { .. } | Event::LogReceived { .. } => 0,
                    _ => 1,
                }
            }
            self.stats.queue_drops += 1;
            if let Some((i, item)) = self.events.iter().enumerate().min_by_key(|(_, item)| priority(item)) {
                if priority(item) > priority(&e) { return; }
                self.events.remove(i);
            }
        }
        self.events.push_back(e);
        self.stats.queue_peak = self.stats.queue_peak.max(self.events.len());
    }

    fn trace(&mut self, line: String) {
        if self.trace.len() >= MAX_TRACE {
            self.trace.pop_front();
            self.trace_dropped += 1;
        }
        self.trace.push_back(line);
    }
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Send counters, shared by the game thread and the reading thread.
#[derive(Default)]
struct Sent {
    route: Option<Mutex<crate::assist::Route>>,
    packets: AtomicU64,
    bytes: AtomicU64,
    errors: AtomicU64,
}

pub struct Session {
    socket: UdpSocket,
    shared: Arc<Mutex<Shared>>,
    sent: Arc<Sent>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// With [`Drive::Polled`]: the reading end, run by [`Session::poll`].
    polled: Option<Mutex<Link>>,
    hosting: bool,
    port: u16,
    // Action ids are deduplicated independently of the movement stream.
    seq: AtomicU32,
    action_id: AtomicU32,
    combat_id: AtomicU32,
    /// The host's address, on a guest.
    target: Option<SocketAddr>,
}

/// "Any address" of the same family as `addr`, to bind a socket that can
/// reach it.
fn unspecified_for(addr: SocketAddr) -> IpAddr {
    if addr.is_ipv6() { IpAddr::V6(Ipv6Addr::UNSPECIFIED) } else { IpAddr::V4(Ipv4Addr::UNSPECIFIED) }
}

/// How a refusal names a build: "Bonnie & Clyde 0.1.0+123" for a bare version,
/// the string itself for anything else ("bc_coop_bot 0.1.0"), and "an older
/// build" for one that sent none.
fn build_name(version: &str) -> String {
    if version.is_empty() {
        "an older build".to_owned()
    } else if version.starts_with(|c: char| c.is_ascii_digit()) {
        format!("Bonnie & Clyde {version}")
    } else {
        version.to_owned()
    }
}

/// Why a host refuses a guest on another protocol, naming both builds.
fn version_refusal(host_version: &str, guest_version: &str, guest_protocol: u32) -> String {
    format!("the host runs {} (protocol {PROTOCOL}), you run {} (protocol {guest_protocol}): use the same version", build_name(host_version), build_name(guest_version))
}

/// A random number for the session id.
fn random_u64() -> u64 {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(wall_ms());
    h.finish()
}

impl Session {
    /// Listens on `port` (0: any free one) for a guest.
    pub fn host(port: u16, me: Me) -> std::io::Result<Session> {
        Session::host_with(port, me, Timing::default())
    }

    pub fn host_with(port: u16, me: Me, timing: Timing) -> std::io::Result<Session> {
        Session::host_on(port, me, timing, Drive::Thread)
    }

    pub fn host_on(port: u16, me: Me, timing: Timing, drive: Drive) -> std::io::Result<Session> {
        let socket = UdpSocket::bind(("0.0.0.0", port))?;
        Session::start(socket, me, None, None, timing, drive)
    }

    /// Hosts on `port` with no port forwarding: while waiting for a guest
    /// (and for a few seconds after one joins) it sends punches to `peer`,
    /// the guest's public address and port, so this end's router lets the
    /// guest's packets in. The guest joins with [`Session::join_punch`].
    pub fn host_punch(port: u16, me: Me, timing: Timing, drive: Drive, peer: SocketAddr) -> std::io::Result<Session> {
        let socket = UdpSocket::bind(("0.0.0.0", port))?;
        Session::start(socket, me, None, Some(peer), timing, drive)
    }

    /// Joins `host` from the known port `local_port` (the game passes
    /// its configured UDP port), so a host punching with
    /// [`Session::host_punch`] reaches it. If that port is taken (both
    /// games on one PC) any free port is used and the trace says so.
    pub fn join_punch(host: SocketAddr, local_port: u16, me: Me, timing: Timing, drive: Drive) -> std::io::Result<Session> {
        let ip = unspecified_for(host);
        let (socket, busy) = match UdpSocket::bind(SocketAddr::new(ip, local_port)) {
            Ok(s) => (s, None),
            Err(e) if e.kind() == ErrorKind::AddrInUse =>
                (UdpSocket::bind(SocketAddr::new(ip, 0))?, Some(e)),
            Err(e) => return Err(e),
        };
        let session = Session::start(socket, me, Some(host), Some(host), timing, drive)?;
        lock(&session.shared).stats.requested_port = (local_port != 0).then_some(local_port);
        let line = match busy {
            None => format!("bound port {local_port} for the host's punches"),
            Some(e) => format!("port {local_port} is busy ({e}): joining from port {} instead, so the host's punches will not reach this end", session.port),
        };
        lock(&session.shared).trace(line);
        Ok(session)
    }

    /// Joins the host at `host`.
    pub fn join(host: SocketAddr, me: Me) -> std::io::Result<Session> {
        Session::join_with(host, me, Timing::default())
    }

    pub fn join_with(host: SocketAddr, me: Me, timing: Timing) -> std::io::Result<Session> {
        Session::join_on(host, me, timing, Drive::Thread)
    }

    pub fn join_on(host: SocketAddr, me: Me, timing: Timing, drive: Drive) -> std::io::Result<Session> {
        let socket = UdpSocket::bind(SocketAddr::new(unspecified_for(host), 0))?;
        Session::start(socket, me, Some(host), None, timing, drive)
    }

    fn start(socket: UdpSocket, me: Me, target: Option<SocketAddr>, punch: Option<SocketAddr>, timing: Timing, drive: Drive) -> std::io::Result<Session> {
        Self::start_link(socket, me, target, punch, timing, drive, None, &[])
    }

    /// Explicit discovery on the actual listening socket, without a coordinator.
    pub fn discover(port: u16, me: Me, timing: Timing, drive: Drive, servers: &[SocketAddr]) -> std::io::Result<Session> {
        if servers.is_empty() { return Err(std::io::Error::other("Set BC_STUN to IPv4:port first")); }
        Self::start_link(UdpSocket::bind(("0.0.0.0", port))?, me, None, None, timing, drive, None, servers)
    }

    /// The coordinator is the stable logical address. Route validates each physical sender.
    pub fn assisted(host: bool, port: u16, me: Me, timing: Timing, drive: Drive, config: crate::assist::Config, servers: &[SocketAddr]) -> std::io::Result<Session> {
        let server = config.server;
        let route = crate::assist::Route::new(config, host)?;
        let socket = match UdpSocket::bind(("0.0.0.0", port)) {
            Err(e) if !host && e.kind() == ErrorKind::AddrInUse => UdpSocket::bind(("0.0.0.0", 0))?,
            result => result?,
        };
        let session = Self::start_link(socket, me, (!host).then_some(server), Some(server), timing, drive, Some(route), servers)?;
        lock(&session.shared).stats.requested_port = (port != 0).then_some(port);
        Ok(session)
    }

    fn start_link(socket: UdpSocket, me: Me, target: Option<SocketAddr>, punch: Option<SocketAddr>, timing: Timing, drive: Drive, route: Option<crate::assist::Route>, servers: &[SocketAddr]) -> std::io::Result<Session> {
        let discovery = crate::stun::Discovery::new(servers)?;
        let me = Me { name: clean_name(&me.name), role: me.role, code: clean_code(&me.code), version: clean_version(&me.version) };
        match drive {
            Drive::Thread => {
                socket.set_read_timeout(Some(Duration::from_millis(20)))?;
                socket.set_write_timeout(Some(Duration::from_millis(10)))?;
            }
            Drive::Polled => socket.set_nonblocking(true)?,
        }
        let local = socket.local_addr()?;
        let port = local.port();
        let hosting = target.is_none();
        let mut shared = Shared::new(me);
        shared.stats.threaded = matches!(drive, Drive::Thread);
        shared.status = if hosting {
            Status::Waiting
        } else {
            Status::Connecting
        };
        if hosting {
            let id = random_u64();
            shared.stats.session_id = Some(id);
            shared.trace(format!("hosting on {local}, session {id:016x}, protocol {PROTOCOL}, {drive:?}"));
        } else if let Some(t) = target {
            shared.trace(format!("joining {t} from {local}, protocol {PROTOCOL}, {drive:?}"));
        }
        let shared = Arc::new(Mutex::new(shared));
        let sent = Arc::new(Sent { route: route.map(Mutex::new), ..Sent::default() });
        let stop = Arc::new(AtomicBool::new(false));
        let link = Link { discovery, socket: socket.try_clone()?, shared: shared.clone(), sent: sent.clone(), stop: stop.clone(), target, punch, timing, st: LinkState::new() };
        let (thread, polled) = match drive {
            Drive::Thread => (Some(std::thread::Builder::new().name("bc_coop-link".into()).spawn(move || link.run())?), None),
            Drive::Polled => (None, Some(Mutex::new(link))),
        };
        Ok(Session { socket, shared, sent, stop, thread, polled, hosting, port, seq: AtomicU32::new(0), action_id: AtomicU32::new(0), combat_id: AtomicU32::new(0), target })
    }

    /// With [`Drive::Polled`]: reads everything that arrived and keeps the
    /// link up (hellos, pings, time-outs). Call it once a frame. Does
    /// nothing with [`Drive::Thread`].
    pub fn poll(&self) {
        if let Some(link) = &self.polled {
            link.lock().unwrap_or_else(PoisonError::into_inner).poll();
        }
    }

    /// The UDP port this end uses.
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn hosting(&self) -> bool {
        self.hosting
    }

    /// Sends this player's state, if connected. Gives the sequence number it
    /// went with.
    pub fn send_state(&self, state: &PlayerState) -> Option<u32> {
        let (to, role) = {
            let mut s = lock(&self.shared);
            let peer = match (&s.status, &s.partner) {
                (Status::Connected, Some(p)) => (p.addr, s.me.role),
                _ => return None,
            };
            let now = Instant::now();
            s.stats.last_send_interval = s.last_state_send.replace(now)
                .map(|last| now.saturating_duration_since(last));
            peer
        };
        let seq = self.seq.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        send(&self.socket, &self.sent, to, &Msg::State { seq, role, state: state.clone() });
        Some(seq)
    }

    /// Sends the host's clock and weather; a guest's are not sent.
    pub fn send_world(&self, world: &WorldState) {
        if !self.hosting {
            return;
        }
        let to = {
            let s = lock(&self.shared);
            match (&s.status, &s.partner) {
                (Status::Connected, Some(p)) => p.addr,
                _ => return,
            }
        };
        send(&self.socket, &self.sent, to, &Msg::World { world: *world });
    }

    /// Tells the other player about a marked moment, so it goes in their
    /// log too. False when there is nobody to tell.
    pub fn send_mark(&self, id: u32, note: &str) -> bool {
        let to = {
            let s = lock(&self.shared);
            match (&s.status, &s.partner) {
                (Status::Connected, Some(p)) => p.addr,
                _ => return false,
            }
        };
        let msg = Msg::Mark { id, note: clean_note(note) };
        // Twice: a mark is rare and worth not losing.
        send(&self.socket, &self.sent, to, &msg);
        send(&self.socket, &self.sent, to, &msg);
        true
    }

    /// Sends a one-off message three times (UDP may lose one); the other
    /// side takes it once. False when there is nobody to tell.
    fn send_once(&self, msg: &Msg) -> bool {
        let to = {
            let s = lock(&self.shared);
            match (&s.status, &s.partner) {
                (Status::Connected, Some(p)) => p.addr,
                _ => return false,
            }
        };
        for _ in 0..3 {
            send(&self.socket, &self.sent, to, msg);
        }
        true
    }

    pub fn send_combat(&self, data: crate::combat::Combat) -> bool {
        if !data.valid_from(self.hosting) { return false; }
        let Some(session) = lock(&self.shared).stats.session_id else { return false };
        let id = self.combat_id.fetch_add(1, Ordering::Relaxed);
        self.send_once(&Msg::Combat { id, session, data })
    }

    pub fn send_roster(&self, round: u32, mut ids: Vec<u16>) -> bool {
        ids.sort_unstable();
        self.hosting && valid_roster(&ids)
            && self.send_once(&Msg::Roster { id: self.next_id(), round, ids })
    }

    pub fn request_refresh(&self) -> bool {
        !self.hosting && self.send_once(&Msg::Refresh { id: self.next_id(), scope: 0 })
    }

    pub fn request_snapshots(&self, styles: bool, world: bool) -> bool {
        let scope = u8::from(styles) | (u8::from(world) << 1);
        scope != 0 && self.send_once(&Msg::Refresh { id: self.next_id(), scope })
    }

    pub fn send_style(&self, model: u64, vehicle: Option<u32>, bytes: &[u8]) -> bool {
        crate::valid_style(model, vehicle, bytes) && self.send_once(&Msg::Style {
            id: self.next_id(), model, vehicle, data: b64_encode(bytes),
        })
    }

    pub fn send_site(&self, change: crate::Site) -> bool {
        change.valid() && self.send_once(&Msg::Site { id: self.next_id(), change })
    }

    fn next_id(&self) -> u32 {
        self.action_id.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
    }

    /// Host-observed damage to the guest clone at a specific guest state.
    pub fn send_npc_hit(&self, attacker: u16, amount: i32, snapshot: u32) -> bool {
        self.hosting && (1..=crate::ent::MAX_ID).contains(&attacker)
            && (1..=crate::MAX_HIT).contains(&amount)
            && self.send_once(&Msg::NpcHit { id: self.next_id(), attacker, amount, snapshot })
    }

    /// Friendly fire from this player against the partner clone.
    pub fn send_hit(&self, amount: i32, weapon: u32) -> bool {
        let amount = amount.clamp(1, crate::MAX_HIT);
        self.send_once(&Msg::Hit { id: self.next_id(), amount, weapon })
    }

    /// This player helped the partner up.
    pub fn send_revive(&self) -> bool {
        self.send_once(&Msg::Revive { id: self.next_id() })
    }

    /// Gives the partner `amount` of money.
    pub fn send_payout(&self, amount: i32) -> bool {
        if !(1..=crate::MAX_PAYOUT).contains(&amount) {
            return false;
        }
        self.send_once(&Msg::Payout { id: self.next_id(), amount })
    }

    /// Asks the partner something they must agree to. Gives the id their
    /// [`Event::Answered`] will name, or `None` when there is nobody to ask.
    pub fn send_ask(&self, ask: Ask) -> Option<u32> {
        if !ask.is_sane() {
            return None;
        }
        let id = self.next_id();
        self.send_once(&Msg::Ask { id, ask }).then_some(id)
    }

    /// Answers the partner's ask numbered `to`.
    pub fn send_answer(&self, to: u32, yes: bool) -> bool {
        self.send_once(&Msg::Answer { id: self.next_id(), to, yes })
    }

    /// A ping on the map or a quick line.
    pub fn send_signal(&self, signal: Signal) -> bool {
        signal.is_sane() && self.send_once(&Msg::Signal { id: self.next_id(), signal })
    }

    /// Gives the partner something.
    pub fn send_give(&self, gift: Gift) -> bool {
        gift.is_sane() && self.send_once(&Msg::Give { id: self.next_id(), gift })
    }

    /// Sends a field test message.
    pub fn send_test(&self, test: Test) -> bool {
        test.is_sane() && self.send_once(&Msg::Test { id: self.next_id(), test })
    }

    /// The connected partner's address.
    fn partner_addr(&self) -> Option<SocketAddr> {
        let s = lock(&self.shared);
        match (&s.status, &s.partner) {
            (Status::Connected, Some(p)) => Some(p.addr),
            _ => None,
        }
    }

    /// On the host: one round of entities, split into as many packets as
    /// it takes. Gives the packets sent.
    pub fn send_ents(&self, round: u32, ents: &[Ent]) -> usize {
        let Some(to) = self.partner_addr().filter(|_| self.hosting) else {
            return 0;
        };
        let mut packets = 0;
        let mut batch: Vec<Ent> = Vec::new();
        // An impossible entity (a NaN anywhere) would make the whole packet
        // unreadable on the guest: it is left out here.
        for e in ents.iter().filter(|e| e.is_sane()).take(MAX_ENTS) {
            batch.push(e.clone());
            if encode(&Msg::Ents {
                round,
                ents: batch.clone(),
            })
            .len()
                > MAX_PACKET
            {
                let last = batch.pop().expect("just pushed");
                if !batch.is_empty() {
                    send(
                        &self.socket,
                        &self.sent,
                        to,
                        &Msg::Ents {
                            round,
                            ents: std::mem::take(&mut batch),
                        },
                    );
                    packets += 1;
                }
                batch.push(last);
            }
        }
        if !batch.is_empty() {
            send(
                &self.socket,
                &self.sent,
                to,
                &Msg::Ents { round, ents: batch },
            );
            packets += 1;
        }
        packets
    }

    /// On the guest: the host's entity rounds since the last call, oldest first.
    pub fn take_ents(&self) -> Vec<(u32, Vec<Ent>)> {
        lock(&self.shared).ents.drain(..).collect()
    }

    /// On the host: one round of props, split into as many packets as it
    /// takes. Gives the packets sent.
    pub fn send_props(&self, round: u32, props: &[Prop]) -> usize {
        let Some(to) = self.partner_addr().filter(|_| self.hosting) else {
            return 0;
        };
        let mut packets = 0;
        let mut batch: Vec<Prop> = Vec::new();
        for p in props.iter().filter(|p| p.is_sane()).take(MAX_PROPS) {
            batch.push(p.clone());
            if encode(&Msg::Props { round, props: batch.clone() }).len() > MAX_PACKET {
                let last = batch.pop().expect("just pushed");
                if !batch.is_empty() {
                    send(&self.socket, &self.sent, to, &Msg::Props { round, props: std::mem::take(&mut batch) });
                    packets += 1;
                }
                batch.push(last);
            }
        }
        // An empty round goes too: it says "nothing here now".
        if !batch.is_empty() || packets == 0 {
            send(&self.socket, &self.sent, to, &Msg::Props { round, props: batch });
            packets += 1;
        }
        packets
    }

    /// On the guest: the host's prop rounds since the last call, oldest first.
    pub fn take_props(&self) -> Vec<(u32, Vec<Prop>)> {
        lock(&self.shared).props.drain(..).collect()
    }

    /// On the host: one round of hazards (fires, flying projectiles), split
    /// into as many packets as it takes. Gives the packets sent.
    pub fn send_hazards(&self, round: u32, hazards: &[Hazard]) -> usize {
        let Some(to) = self.partner_addr().filter(|_| self.hosting) else {
            return 0;
        };
        let items: Vec<Hazard> = hazards.iter().filter(|h| h.is_sane()).take(MAX_HAZARDS).cloned().collect();
        self.send_round(to, items, |hazards| Msg::Hazards { round, hazards })
    }

    /// On the guest: the host's hazard rounds since the last call, oldest
    /// first.
    pub fn take_hazards(&self) -> Vec<(u32, Vec<Hazard>)> {
        lock(&self.shared).hazards.drain(..).collect()
    }

    /// On the host: one round of door states, split into as many packets as
    /// it takes. Gives the packets sent.
    pub fn send_doors(&self, round: u32, doors: &[Door]) -> usize {
        let Some(to) = self.partner_addr().filter(|_| self.hosting) else {
            return 0;
        };
        let items: Vec<Door> = doors.iter().filter(|d| d.is_sane()).take(MAX_DOORS).cloned().collect();
        self.send_round(to, items, |doors| Msg::Doors { round, doors })
    }

    /// Guest proposals refer to one locked entry from a recent host round.
    pub fn request_unlock(&self, round: u32, mut door: Door) {
        if let Some(to) = self.partner_addr().filter(|_| !self.hosting && door.is_sane()) {
            door.state = 0;
            door.open = 0.;
            send(&self.socket, &self.sent, to, &Msg::Doors { round, doors: vec![door] });
        }
    }

    /// Host receives proposals only. Guest receives authoritative rounds, oldest
    /// first.
    pub fn take_doors(&self) -> Vec<(u32, Vec<Door>)> {
        lock(&self.shared).doors.drain(..).collect()
    }

    /// Sends `items` as one round, in as many packets as fit [`MAX_PACKET`];
    /// an empty round goes too (it says "none now"). Gives the packets sent.
    fn send_round<T: Clone>(&self, to: SocketAddr, items: Vec<T>, wrap: impl Fn(Vec<T>) -> Msg) -> usize {
        let mut packets = 0;
        let mut batch: Vec<T> = Vec::new();
        for item in items {
            batch.push(item);
            if encode(&wrap(batch.clone())).len() > MAX_PACKET {
                let last = batch.pop().expect("just pushed");
                if !batch.is_empty() {
                    send(&self.socket, &self.sent, to, &wrap(std::mem::take(&mut batch)));
                    packets += 1;
                }
                batch.push(last);
            }
        }
        if !batch.is_empty() || packets == 0 {
            send(&self.socket, &self.sent, to, &wrap(batch));
            packets += 1;
        }
        packets
    }

    /// On the guest: an explosion this player caused went off here; the
    /// host makes it for real.
    pub fn send_boom_ask(&self, boom: &Boom) -> bool {
        !self.hosting && boom.is_sane() && self.send_once(&Msg::BoomAsk { id: self.next_id(), boom: boom.clone() })
    }

    /// On the guest: a fire this player's game started; the host starts it
    /// for real. Only fires: a flying projectile ends in a
    /// [`Session::send_boom_ask`] or a fire.
    pub fn send_hazard_ask(&self, hazard: &Hazard) -> bool {
        !self.hosting
            && hazard.is_sane()
            && hazard.kind == crate::hazard::FIRE
            && self.send_once(&Msg::HazardAsk { id: self.next_id(), hazard: hazard.clone() })
    }

    /// On the host: an explosion went off here.
    pub fn send_boom(&self, boom: &Boom) -> bool {
        self.hosting && boom.is_sane() && self.send_once(&Msg::Boom { id: self.next_id(), boom: boom.clone() })
    }

    /// On the guest: this player walked into the copy of the host's pickup
    /// `prop`.
    pub fn send_collect(&self, prop: u16) -> bool {
        !self.hosting && prop != 0 && self.send_once(&Msg::Collect { id: self.next_id(), prop })
    }

    /// On the guest: this player hurt the copy of the host's entity `ent`.
    pub fn send_impact(&self, ent: u16, amount: i32, weapon: u32) -> bool {
        let amount = amount.clamp(1, crate::MAX_HIT);
        ent != 0
            && self.send_once(&Msg::Impact {
                id: self.next_id(),
                ent,
                amount,
                weapon,
            })
    }

    /// On the host: the script hashes its game runs now, as round `round`.
    pub fn send_scripts(&self, round: u32, hashes: &[u32]) {
        let Some(to) = self.partner_addr().filter(|_| self.hosting) else {
            return;
        };
        let hashes = &hashes[..hashes.len().min(MAX_SCRIPTS)];
        let chunks: Vec<&[u32]> = if hashes.is_empty() {
            vec![&[]]
        } else {
            hashes.chunks(SCRIPTS_PER_MSG).collect()
        };
        let parts = chunks.len() as u16;
        for (i, chunk) in chunks.into_iter().enumerate() {
            send(
                &self.socket,
                &self.sent,
                to,
                &Msg::Scripts {
                    round,
                    part: i as u16,
                    parts,
                    hashes: chunk.to_vec(),
                },
            );
        }
    }

    /// On the guest: the host's last whole script round.
    pub fn host_scripts(&self) -> Option<(u32, Vec<u32>)> {
        lock(&self.shared).scripts.clone()
    }

    /// On the host: its game started mission `script` (`name` from its
    /// mission list, "" for none) at `wall` (Unix ms). False when there is
    /// nobody to tell.
    pub fn send_mission_start(&self, script: u32, name: &str, wall: u64) -> bool {
        self.hosting
            && script != 0
            && self.send_once(&Msg::MissionStart {
                id: self.next_id(),
                script,
                name: clean_mission_name(name),
                wall,
            })
    }

    /// On the host: mission `script` ended, with its guessed `outcome` and why.
    pub fn send_mission_end(&self, script: u32, outcome: Outcome, reason: &str) -> bool {
        self.hosting
            && script != 0
            && self.send_once(&Msg::MissionEnd {
                id: self.next_id(),
                script,
                outcome,
                reason: clean_mission_reason(reason),
            })
    }

    /// On the host: the mission entities with a blip now, as round `round`
    /// (at most [`MAX_MISSION_BLIPS`]; entity 0 is left out). Sent once:
    /// the next round replaces it.
    pub fn send_mission_blips(&self, round: u32, blips: &[MissionBlip]) -> bool {
        let Some(to) = self.partner_addr().filter(|_| self.hosting) else {
            return false;
        };
        let blips: Vec<MissionBlip> = blips.iter().filter(|b| b.ent != 0).take(MAX_MISSION_BLIPS).copied().collect();
        send(&self.socket, &self.sent, to, &Msg::MissionBlips { round, blips });
        true
    }

    /// On the guest: the host's newest mission blip list and its round.
    pub fn host_mission_blips(&self) -> Option<(u32, Vec<MissionBlip>)> {
        lock(&self.shared).mission_blips.clone()
    }

    /// On the guest: asks the host for its newest save.
    pub fn send_save_ask(&self) -> bool {
        !self.hosting && self.send_once(&Msg::SaveAsk { id: self.next_id() })
    }

    /// On the host: offers a save. False if it is not a sane offer or nobody is there.
    pub fn send_save_offer(&self, offer: &SaveOffer) -> bool {
        self.hosting
            && offer.is_sane()
            && self.send_once(&Msg::SaveOffer {
                offer: offer.clone(),
            })
    }

    /// On the guest: asks for save `id`'s bytes from `at` on.
    pub fn send_save_want(&self, id: u32, at: u32) {
        if let Some(to) = self.partner_addr().filter(|_| !self.hosting) {
            send(&self.socket, &self.sent, to, &Msg::SaveWant { id, at });
        }
    }

    /// On the host: up to [`SAVE_CHUNK`] bytes of save `id` from `at`.
    pub fn send_save_chunk(&self, id: u32, at: u32, bytes: &[u8]) -> bool {
        let Some(to) = self.partner_addr().filter(|_| self.hosting) else {
            return false;
        };
        if bytes.len() > SAVE_CHUNK {
            return false;
        }
        send(
            &self.socket,
            &self.sent,
            to,
            &Msg::SaveChunk {
                id,
                at,
                data: b64_encode(bytes),
            },
        );
        true
    }

    /// On the guest: save bytes since the last call: (save id, offset, bytes).
    pub fn take_save_chunks(&self) -> Vec<(u32, u32, Vec<u8>)> {
        lock(&self.shared).save_chunks.drain(..).collect()
    }

    /// Either side: part `part` of `parts` of a log to the partner (at
    /// most [`LOG_CHUNK`] bytes). Whether it went.
    pub fn send_log_part(&self, id: u32, part: u16, parts: u16, name: &str, bytes: &[u8]) -> bool {
        let Some(to) = self.partner_addr() else {
            return false;
        };
        if bytes.len() > LOG_CHUNK || name.len() > MAX_LOG_NAME {
            return false;
        }
        send(&self.socket, &self.sent, to, &Msg::LogPart { id, part, parts, name: name.to_owned(), data: b64_encode(bytes) });
        true
    }

    /// A log from the partner that stopped coming for `quiet`, as far as it
    /// came: its [`Event::LogReceived`] is queued.
    pub fn end_quiet_log(&self, quiet: Duration) {
        let mut s = lock(&self.shared);
        if s.log.as_ref().is_some_and(|b| b.last.elapsed() >= quiet) {
            let (name, bytes, missing) = s.log.take().map(LogBuild::finish).unwrap_or_default();
            s.event(Event::LogReceived { name, bytes, missing });
        }
    }

    /// On the guest: save `id` arrived whole and checked, or not.
    pub fn send_save_done(&self, id: u32, ok: bool) -> bool {
        !self.hosting && self.send_once(&Msg::SaveDone { id, ok })
    }

    /// From now on this player is `role`; the other side hears it with the
    /// next state.
    pub fn set_role(&self, role: Option<Role>) {
        lock(&self.shared).me.role = role;
    }

    pub fn me(&self) -> Me {
        lock(&self.shared).me.clone()
    }

    /// Publish a copy for the link thread. It must never call game APIs.
    pub fn set_compatibility(&self, info: crate::Compatibility) {
        lock(&self.shared).local_info = Some(info);
    }

    pub fn view(&self) -> View {
        self.view_locked(&lock(&self.shared))
    }

    /// Take one consistent frame even when the networking thread is active.
    pub fn view_and_events(&self) -> (View, Vec<Event>) {
        let (view, events, _) = self.motion_frame();
        (view, events)
    }

    /// Consume accepted samples and discrete events atomically. Only the latest
    /// state in View is authoritative. The ring is presentation input only.
    pub fn motion_frame(&self) -> (View, Vec<Event>, VecDeque<(u32, Instant, PlayerState)>) {
        let mut s = lock(&self.shared);
        let now = Instant::now();
        s.frame_boundary(now);
        if s.drain_pending || s.resume_after.is_some() { s.motion.clear(); }
        if let Some((_, at, _)) = s.motion.front() {
            s.stats.oldest_motion_age = Some(now.saturating_duration_since(*at));
        }
        let view = self.view_locked(&s);
        s.stream_resumed = false;
        let motion = std::mem::take(&mut s.motion);
        (view, s.events.drain(..).collect(), motion)
    }

    fn view_locked(&self, s: &Shared) -> View {
        View {
            status: s.status.clone(),
            hosting: self.hosting,
            port: self.port,
            partner: s.partner.as_ref().map(|p| PartnerView {
                name: p.name.clone(),
                role: p.role,
                addr: p.addr,
                version: p.version.clone(),
                state: p.state.as_ref().map(|(_, st, _)| st.clone()),
                state_seq: p.state.as_ref().map(|(seq, _, _)| *seq),
                stream_resumed: s.stream_resumed,
                compatibility: s.peer_info.filter(|_| s.stats.last_pong.is_some_and(|t| t.elapsed() < PONG_FRESH)),
                state_age: p.state.as_ref().map(|(seq, _, at)| {
                    if s.resume_after == Some(*seq) { at.elapsed().max(STALL) } else { at.elapsed() }
                }),
                world: p.world.map(|(world, _)| world),
                world_age: p.world.map(|(_, at)| at.elapsed()),
                heard_ago: p.last_heard.elapsed(),
            }),
        }
    }

    /// Simplified observations for bots and tooling. Game consumers must use
    /// view_and_events to retain the timing and geometry needed for validation.
    pub fn events(&self) -> Vec<Event> {
        lock(&self.shared).events.drain(..).map(|event| match event {
            Event::Combat { data, .. } => data.event(),
            other => other,
        }).collect()
    }

    /// What the link did since the last call, a line each; oldest first.
    pub fn trace(&self) -> Vec<String> {
        let mut s = lock(&self.shared);
        if s.trace.is_empty() && s.trace_dropped == 0 { return Vec::new(); }
        let mut lines: Vec<String> = Vec::with_capacity(s.trace.len() + 1);
        if s.trace_dropped > 0 {
            lines.push(format!("({} older trace lines were dropped: nobody read them in time)", s.trace_dropped));
            s.trace_dropped = 0;
        }
        lines.extend(s.trace.drain(..));
        lines
    }

    pub fn stats(&self) -> NetStats {
        let mut st = lock(&self.shared).stats.clone();
        st.sent = self.sent.packets.load(Ordering::Relaxed);
        st.sent_bytes = self.sent.bytes.load(Ordering::Relaxed);
        st
    }

    /// Sends that the operating system refused.
    pub fn send_errors(&self) -> u64 {
        self.sent.errors.load(Ordering::Relaxed)
    }

    /// Says goodbye (if connected) and stops.
    pub fn close(&mut self) {
        let to = {
            let mut s = lock(&self.shared);
            let to = match (&s.status, &s.partner) {
                (Status::Connected, Some(p)) => Some(p.addr),
                // The host may already count a guest whose welcome is still
                // on its way: tell it too.
                (Status::Connecting, _) => self.target,
                _ => None,
            };
            s.stats.recovering = false;
            s.retry_since = None;
            if !matches!(s.status, Status::Closed(_)) {
                s.status = Status::Closed("you ended the session".into());
            }
            to
        };
        if let Some(to) = to {
            // Twice: one lost datagram should not leave the other side
            // waiting out the time-out.
            send(&self.socket, &self.sent, to, &Msg::Bye);
            send(&self.socket, &self.sent, to, &Msg::Bye);
        }
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            // Wake the blocking receive locally. The socket timeout is a fallback.
            let _ = self.socket.send_to(&[], (std::net::Ipv4Addr::LOCALHOST, self.port));
            let _ = t.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

fn send(socket: &UdpSocket, sent: &Sent, to: SocketAddr, msg: &Msg) {
    let bytes = encode(msg);
    if !bytes.is_empty() && bytes.len() <= MAX_PACKET {
        // A lost or refused datagram is not an error worth stopping for: the
        // next state or ping replaces it. It is counted.
        let result = match &sent.route {
            Some(route) => lock(route).send(socket, &bytes),
            None => socket.send_to(&bytes, to),
        };
        match result {
            Ok(0) => (),
            Ok(n) => {
                sent.packets.fetch_add(1, Ordering::Relaxed);
                sent.bytes.fetch_add(n as u64, Ordering::Relaxed);
            }
            Err(_) => {
                sent.errors.fetch_add(1, Ordering::Relaxed);
            }
        }
    } else {
        sent.errors.fetch_add(1, Ordering::Relaxed);
    }
}

/// The name of a message, for the trace.
fn kind(msg: &Msg) -> &'static str {
    match msg {
        Msg::Hello { .. } => "hello",
        Msg::Welcome { .. } => "welcome",
        Msg::Reject { .. } => "reject",
        Msg::State { .. } => "state",
        Msg::World { .. } => "world",
        Msg::Ping { .. } => "ping",
        Msg::Pong { .. } => "pong",
        Msg::Mark { .. } => "mark",
        Msg::NpcHit { .. } => "npc hit",
        Msg::Combat { .. } => "combat",
        Msg::Hit { .. } => "hit",
        Msg::Revive { .. } => "revive",
        Msg::Payout { .. } => "payout",
        Msg::Ask { .. } => "ask",
        Msg::Answer { .. } => "answer",
        Msg::Signal { .. } => "signal",
        Msg::Give { .. } => "give",
        Msg::Test { .. } => "test",
        Msg::Ents { .. } => "ents",
        Msg::Impact { .. } => "impact",
        Msg::Scripts { .. } => "scripts",
        Msg::SaveAsk { .. } => "save ask",
        Msg::SaveOffer { .. } => "save offer",
        Msg::SaveWant { .. } => "save want",
        Msg::SaveChunk { .. } => "save chunk",
        Msg::SaveDone { .. } => "save done",
        Msg::MissionStart { .. } => "mission start",
        Msg::MissionEnd { .. } => "mission end",
        Msg::MissionBlips { .. } => "mission blips",
        Msg::LogPart { .. } => "log part",
        Msg::Props { .. } => "props",
        Msg::Boom { .. } => "boom",
        Msg::Collect { .. } => "collect",
        Msg::Roster { .. } => "roster",
        Msg::Refresh { .. } => "refresh",
        Msg::Site { .. } => "site",
        Msg::Style { .. } => "style",
        Msg::BoomAsk { .. } => "boom ask",
        Msg::Hazards { .. } => "hazards",
        Msg::HazardAsk { .. } => "hazard ask",
        Msg::Doors { .. } => "doors",
        Msg::Punch => "punch",
        Msg::Bye => "bye",
    }
}

/// The reading thread.
struct Link {
    discovery: crate::stun::Discovery,
    socket: UdpSocket,
    shared: Arc<Mutex<Shared>>,
    sent: Arc<Sent>,
    stop: Arc<AtomicBool>,
    /// The host's address, on a guest.
    target: Option<SocketAddr>,
    /// On a punching host: the guest's address, punched while waiting.
    punch: Option<SocketAddr>,
    timing: Timing,
    st: LinkState,
}

/// The reading end's own clocks and counters.
struct LinkState {
    since_connecting: Instant,
    last_hello: Option<Instant>,
    last_ping: Instant,
    hellos: u64,
    next_ping: u32,
    /// A guest that was connected and lost the host: it tries for
    /// [`Timing::reconnect_for`] instead of [`Timing::give_up`].
    reconnecting: bool,
    /// Whether punches are going out now (to trace starts and stops).
    punching: bool,
    last_punch: Option<Instant>,
    punches_sent: u64,
    /// When the host first saw its current guest connected.
    joined_at: Option<Instant>,
    /// Punches that arrived (ignored; the first is traced).
    punches_seen: u64,
}

impl LinkState {
    fn new() -> LinkState {
        LinkState {
            since_connecting: Instant::now(),
            last_hello: None,
            last_ping: Instant::now(),
            hellos: 0,
            next_ping: 0,
            reconnecting: false,
            punching: false,
            last_punch: None,
            punches_sent: 0,
            joined_at: None,
            punches_seen: 0,
        }
    }
}

/// What one read of the socket found.
enum Recv {
    Got,
    Idle,
    Over,
}

// Probe early while the other router mapping is fresh. Respect shorter
// custom intervals and return to the steady cadence after the initial burst.
fn retry_gap(sent: u64, normal: Duration) -> Duration {
    match sent {
        0..=2 => normal.min(Duration::from_millis(150)),
        3..=5 => normal.min(Duration::from_millis(350)),
        _ => normal,
    }
}

impl Link {
    fn send(&self, to: SocketAddr, msg: &Msg) {
        send(&self.socket, &self.sent, to, msg);
    }

    fn run(mut self) {
        let mut buf = [0u8; crate::assist::LIMIT + 1];
        if !self.keep_up() { return; }
        while !self.stop.load(Ordering::Relaxed) {
            if matches!(self.recv_one(&mut buf), Recv::Over) || !self.keep_up() {
                return;
            }
        }
        lock(&self.shared).trace("link thread stopped".into());
    }

    /// Everything that arrived, then the link's upkeep.
    fn poll(&mut self) {
        let mut buf = [0u8; crate::assist::LIMIT + 1];
        // A bound, so a flood cannot hold the frame.
        let start = Instant::now();
        let mut limited = true;
        for i in 0..512 {
            if i > 0 && i % 16 == 0 && start.elapsed() >= Duration::from_millis(2) {
                break;
            }
            match self.recv_one(&mut buf) {
                Recv::Got => {}
                Recv::Idle => { limited = false; break; }
                Recv::Over => return,
            }
        }
        {
            let mut s = lock(&self.shared);
            s.limited = limited;
            if limited { s.stats.poll_limits += 1; }
        }
        self.keep_up();
    }

    fn recv_one(&mut self, buf: &mut [u8]) -> Recv {
        match self.socket.recv_from(buf) {
            Ok((len, from)) => {
                if self.stop.load(Ordering::Acquire) { return Recv::Over; }
                let packet = &buf[..len];
                if self.discovery.receive(from, packet) { return Recv::Got; }
                let (from, data) = if let Some(route) = &self.sent.route {
                    // A process restart changes the signed identity, even though the
                    // logical address stays fixed. Invalidate old queues before the
                    // new process can send gameplay or skip the session code check.
                    let mut shared = lock(&self.shared);
                    if matches!(shared.status, Status::Closed(_)) { return Recv::Over; }
                    let mut route = lock(route);
                    let previous = route.identity;
                    let frame = route.receive(from, packet);
                    if previous.is_some() && previous != route.identity && let Some(old) = shared.partner.take() {
                        let guest = self.target.is_some();
                        let reason = if guest { "host restarted" } else { "reconnected" };
                        shared.event(Event::Left { name: old.name, reason: reason.into() });
                        shared.status = if guest { Status::Connecting } else { Status::Waiting };
                        shared.interrupt(false);
                        shared.stats.hello_attempts = 0;
                        shared.stats.punch_received = 0;
                        shared.stats.closed_replies = 0;
                        if guest { shared.stats.session_id = None; }
                        self.st = LinkState::new();
                        self.st.reconnecting = guest;
                        shared.trace("Peer process changed, requiring a fresh handshake".into());
                    }
                    let Some(frame) = frame else { return Recv::Got };
                    frame
                } else { (from, packet) };
                let decoded = decode(data);
                let mut s = lock(&self.shared);
                if matches!(s.status, Status::Closed(_)) {
                    return Recv::Over;
                }
                s.stats.received += 1;
                s.stats.received_bytes += len as u64;
                match decoded {
                    // Never reply to arbitrary probes or trust them as a handshake.
                    Some(Msg::Punch) => {
                        // A probe is never authorization to redirect a hello or its code.
                        if self.punch != Some(from) && self.target != Some(from) {
                            if self.punch.is_some() || self.target.is_some() { return Recv::Got; }
                        } else {
                            s.stats.punch_received += 1;
                            if self.target == Some(from) && s.status == Status::Connecting
                                && self.st.last_hello.is_some_and(|t| t.elapsed() >= Duration::from_millis(150)) {
                                self.st.last_hello = None;
                            }
                        }
                        self.st.punches_seen += 1;
                        if self.st.punches_seen == 1 {
                            s.trace(format!("punch from {from}: the other side's packets get through"));
                        }
                    }
                    Some(msg) => {
                        drop(s);
                        self.handle(msg, from);
                    }
                    None => {
                        s.stats.bad += 1;
                        let n = s.stats.bad;
                        if n <= TRACE_EACH {
                            let head = "[payload omitted]";
                            s.trace(format!("bad datagram #{n} from {from}: {len} bytes, starts {head:?}"));
                        }
                    }
                }
                Recv::Got
            }
            // Nothing arrived (in time).
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => Recv::Idle,
            // On Windows a UDP socket reports the other side's closed port
            // this way; there may be more behind it.
            // Windows reports a truncated UDP datagram as WSAEMSGSIZE.
            #[cfg(windows)]
            Err(e) if e.raw_os_error() == Some(10040) => {
                lock(&self.shared).stats.bad += 1;
                Recv::Got
            }
            Err(e) if matches!(e.kind(), ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused) => {
                let mut sh = lock(&self.shared);
                sh.stats.closed_replies += 1;
                let n = sh.stats.closed_replies;
                if n <= TRACE_EACH || n.is_multiple_of(100) {
                    sh.trace(format!("the other side's port answered 'closed' (ICMP port unreachable), {n} times so far"));
                }
                Recv::Got
            }
            Err(e) => {
                let mut s = lock(&self.shared);
                s.trace(format!("socket error, stopping: {e} ({:?})", e.kind()));
                s.status = Status::Closed(format!("network error: {e}"));
                s.event(Event::Failed(format!("network error: {e}")));
                Recv::Over
            }
        }
    }

    /// Hellos, pings and time-outs. False: the session is over.
    fn keep_up(&mut self) -> bool {
        let now = Instant::now();
        let ready = {
            let mut s = lock(&self.shared);
            if matches!(s.status, Status::Closed(_)) { return false; }
            self.discovery.tick(&self.socket, now, &mut s.stats);
            if let Some(route) = &self.sent.route {
                let mut r = lock(route);
                let old = (s.stats.route, s.stats.coordinator);
                r.tick(&self.socket, now, &mut s.stats);
                let new = (s.stats.route, s.stats.coordinator);
                if old != new { s.trace(format!("route {:?}, coordinator {:?}", new.0, new.1)); }
                r.ready()
            } else { true }
        };
        if ready && self.punch.is_some() { self.punch_upkeep(now); }
        let LinkState { since_connecting, last_hello, last_ping, hellos, next_ping, reconnecting, last_punch, punches_sent, .. } = &mut self.st;
        let mut s = lock(&self.shared);
        match s.status.clone() {
            Status::Closed(why) => {
                s.trace(format!("closed: {why}"));
                return false;
            }
            Status::Connecting => {
                let Some(host) = self.target else { return true };
                let limit = if *reconnecting { self.timing.reconnect_for } else { self.timing.give_up };
                s.stats.retry_started = Some(*since_connecting);
                s.stats.retry_limit_secs = limit.as_secs();
                if now.duration_since(*since_connecting) >= limit {
                    let why = if !ready {
                        match s.stats.coordinator {
                            Some("Waiting for peer") => "No host registered. Check pairing key and host mode.".into(),
                            _ => "Coordinator unavailable. Check address, key, clocks and UDP access.".into(),
                        }
                    } else if s.stats.route.is_some() {
                        if s.stats.relay_allowed { "Direct and relay handshake timed out. Check both routes.".into() }
                        else { "Direct path timed out. Enable relay on all three ends or try VPN.".into() }
                    } else if *reconnecting {
                        format!("lost the host at {host} and it did not take this end back in {:.0} s", limit.as_secs_f32())
                    } else if s.stats.punch_received > 0 {
                        "Probe arrived but no welcome. Check host and return route.".into()
                    } else if s.stats.closed_replies > 0 {
                        format!("UDP {} reported unreachable. Check host and port.", host.port())
                    } else if self.sent.errors.load(Ordering::Relaxed) > 0 {
                        "UDP send error. Check your adapter and route.".into()
                    } else if self.punch.is_some() {
                        "No NAT reply. Check both public IPs and ports, or try LAN/VPN.".into()
                    } else {
                        no_answer(host)
                    };
                    s.stats.join_timeouts += 1;
                    s.trace(format!("giving up after {hellos} hellos in {:.1} s", limit.as_secs_f32()));
                    s.status = Status::Closed(why.clone());
                    s.event(Event::Failed(why));
                    return false;
                }
                if ready && last_hello.is_none_or(|at| now.duration_since(at) >= retry_gap(*hellos, self.timing.hello_every)) {
                    *last_hello = Some(now);
                    *hellos += 1;
                    s.stats.hello_attempts = *hellos;
                    if *hellos == 1 || hellos.is_multiple_of(5) {
                        s.trace(format!("hello #{hellos} to {host}"));
                    }
                    let hello = Msg::Hello { protocol: PROTOCOL, name: s.me.name.clone(), role: s.me.role, code: s.me.code.clone(), version: s.me.version.clone() };
                    drop(s);
                    self.send(host, &hello);
                }
            }
            Status::Connected => {
                let Some(p) = &s.partner else { return true };
                let silent = now.duration_since(p.last_heard);
                if silent >= self.timing.peer_timeout {
                    let name = p.name.clone();
                    s.trace(format!("nothing from {name} for {:.1} s: connection lost", silent.as_secs_f32()));
                    s.partner = None;
                    s.interrupt(true);
                    s.event(Event::Left { name, reason: "connection lost".into() });
                    if self.target.is_some() {
                        // A guest tries the host again for a while; getting
                        // back in is an ordinary join.
                        s.status = Status::Connecting;
                        s.trace(format!("asking the host to take this end back, for up to {:.0} s", self.timing.reconnect_for.as_secs_f32()));
                        *since_connecting = now;
                        *last_hello = None;
                        *hellos = 0;
                        s.stats.hello_attempts = 0;
                        s.stats.closed_replies = 0;
                        s.stats.punch_received = 0;
                        *last_punch = None;
                        *punches_sent = 0;
                        *reconnecting = true;
                    } else {
                        s.status = Status::Waiting;
                    }
                } else if let Some(host) = self.target
                    && silent >= Duration::from_secs(6)
                    && last_hello.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(5))
                {
                    // A polled game can load for two minutes. Refresh the handshake
                    // without dropping a valid peer or restarting a loading session.
                    *last_hello = Some(now);
                    let hello = Msg::Hello { protocol: PROTOCOL, name: s.me.name.clone(), role: s.me.role, code: s.me.code.clone(), version: s.me.version.clone() };
                    s.stats.refreshes += 1;
                    s.trace("silent host: refreshing handshake".to_owned());
                    drop(s);
                    self.send(host, &hello);
                } else if now.duration_since(*last_ping) >= self.timing.ping_every {
                    *last_ping = now;
                    let to = p.addr;
                    *next_ping = next_ping.wrapping_add(1);
                    let (id, wall) = (*next_ping, wall_ms());
                    if s.pings.len() >= MAX_PINGS {
                        s.pings.pop_front();
                    }
                    s.pings.push_back((id, now, wall));
                    s.stats.pings += 1;
                    drop(s);
                    self.send(to, &Msg::Ping { id, wall });
                }
            }
            Status::Waiting => {}
        }
        true
    }

    /// NAT punch peers send probes while waiting for each other and
    /// for [`PUNCH_AFTER_JOIN`] after the guest joined; starts and stops
    /// are traced.
    fn punch_upkeep(&mut self, now: Instant) {
        let Some(peer) = self.punch else { return };
        let st = &mut self.st;
        let mut s = lock(&self.shared);
        match s.status {
            Status::Connected => {
                st.joined_at.get_or_insert(now);
            }
            _ => st.joined_at = None,
        }
        let want = match s.status {
            Status::Waiting | Status::Connecting => true,
            Status::Connected => st.joined_at.is_some_and(|at| now.duration_since(at) < PUNCH_AFTER_JOIN)
                || s.partner.as_ref().is_some_and(|p| now.duration_since(p.last_heard) >= Duration::from_secs(6)),
            _ => false,
        };
        if want != st.punching {
            st.punching = want;
            if want {
                s.trace(format!("punching towards {peer}, steady interval {} ms", self.timing.punch_every.as_millis()));
            } else {
                s.trace(format!("stopped punching towards {peer} after {} punches", st.punches_sent));
            }
        }
        if want && st.last_punch.is_none_or(|at| now.duration_since(at) >= retry_gap(st.punches_sent, self.timing.punch_every)) {
            st.last_punch = Some(now);
            st.punches_sent += 1;
            s.stats.punch_sent += 1;
            drop(s);
            send(&self.socket, &self.sent, peer, &Msg::Punch);
        }
    }

    fn handle(&self, msg: Msg, from: SocketAddr) {
        if self.target.is_some() {
            self.as_guest(msg, from);
        } else {
            self.as_host(msg, from);
        }
    }

    fn foreign(s: &mut Shared, msg: &Msg, from: SocketAddr) {
        s.stats.foreign += 1;
        let n = s.stats.foreign;
        if n <= TRACE_EACH {
            s.trace(format!("ignored a {} from {from}: not the partner's address (#{n})", kind(msg)));
        }
    }

    fn as_host(&self, msg: Msg, from: SocketAddr) {
        let mut s = lock(&self.shared);
        if let Msg::Hello { protocol, name, role, code, version } = msg {
            let version = clean_version(&version);
            let returning = s.partner.as_ref().is_some_and(|p| p.addr == from);
            if !returning {
                s.trace(format!("hello from {from}: {name:?} as {role:?}, protocol {protocol}, code {}", if code.is_empty() { "none" } else { "given" }));
            }
            let refuse = if protocol != PROTOCOL {
                Some(version_refusal(&s.me.version, &version, protocol))
            } else if clean_code(&code) != s.me.code {
                Some(if s.me.code.is_empty() {
                    "wrong session code (host has codes off)"
                } else if clean_code(&code).is_empty() {
                    "wrong session code (host requires a code)"
                } else {
                    "wrong session code"
                }.to_owned())
            } else if s.partner.as_ref().is_some_and(|p| p.addr != from && p.last_heard.elapsed() < self.timing.rejoin_after) {
                Some("this session already has two players".to_owned())
            } else {
                None
            };
            if let Some(reason) = refuse {
                s.stats.refused += 1;
                s.trace(format!("refused {from}: {reason}"));
                drop(s);
                self.send(from, &Msg::Reject { reason });
                return;
            }
            let name = clean_name(&name);
            // A guest at a new address while the old one has gone quiet: the
            // guest's game restarted before the old link timed out. (A game
            // on a loading screen still pings, so quiet means gone.)
            if let Some(old) = s.partner.take_if(|p| p.addr != from) {
                s.trace(format!("{} at {} was quiet for {:.1} s: {from} takes the place", old.name, old.addr, old.last_heard.elapsed().as_secs_f32()));
                s.interrupt(false);
                s.event(Event::Left { name: old.name, reason: "reconnected".into() });
            }
            let now = Instant::now();
            match &mut s.partner {
                // The guest did not hear our welcome: say it again. A repeated
                // hello can arrive after newer states, so it changes nothing
                // else: roles change only through the numbered states.
                Some(p) => p.last_heard = now,
                None => {
                    s.stats.session_id.get_or_insert_with(random_u64);
                    s.partner = Some(Partner { addr: from, name: name.clone(), version, role, last_heard: now, state: None, world: None });
                    s.status = Status::Connected;
                    s.stats.retry_started = None;
                    s.trace(format!("{name} joined from {from}; welcome sent"));
                    s.event(Event::Joined { name, role });
                }
            }
            let welcome = Msg::Welcome { name: s.me.name.clone(), role: s.me.role, session: s.stats.session_id.unwrap_or(0), version: s.me.version.clone() };
            drop(s);
            self.send(from, &welcome);
            return;
        }
        // Anything else counts only from the guest.
        if s.partner.as_ref().is_none_or(|p| p.addr != from) {
            Self::foreign(&mut s, &msg, from);
            return;
        }
        if let Some(p) = &mut s.partner {
            p.last_heard = Instant::now();
        }
        match msg {
            Msg::Combat { id, session, data } => take_combat(&mut s, id, session, data, false),
            Msg::State { seq, role, state } => take_state(&mut s, seq, role, state),
            Msg::Ping { id, .. } => {
                let compatibility = s.local_info;
                drop(s);
                self.send(from, &Msg::Pong { id, wall: wall_ms(), compatibility });
            }
            Msg::Pong { id, wall, compatibility } => take_pong(&mut s, id, wall, compatibility),
            Msg::Mark { id, note } => take_mark(&mut s, id, note),
            once @ (Msg::Style { .. } | Msg::Site { .. }
            | Msg::Hit { .. }
            | Msg::Revive { .. }
            | Msg::Payout { .. }
            | Msg::Ask { .. }
            | Msg::Answer { .. }
            | Msg::Signal { .. }
            | Msg::Give { .. }
            | Msg::Test { .. }) => take_once(&mut s, once),
            once @ (Msg::Impact { .. } | Msg::SaveAsk { .. } | Msg::SaveDone { .. }) => {
                take_once(&mut s, once)
            }
            once @ (Msg::Refresh { .. } | Msg::Collect { .. } | Msg::BoomAsk { .. } | Msg::HazardAsk { .. }) => take_once(&mut s, once),
            Msg::SaveWant { id, at } => s.event(Event::SaveWanted { id, at }),
            Msg::LogPart { id, part, parts, name, data } => take_log_part(&mut s, id, part, parts, name, data),
            Msg::Punch => {}
            Msg::Bye => {
                if let Some(p) = s.partner.take() {
                    s.trace(format!("{} said goodbye", p.name));
                    s.event(Event::Left { name: p.name, reason: "left the session".into() });
                }
                s.status = Status::Waiting;
            }
            Msg::Doors { round, doors } => {
                if matches!(doors.as_slice(), [d] if d.is_sane() && d.state == 0 && d.open == 0.) {
                    take_doors(&mut s, round, doors);
                }
            }
            // A guest has no say over the world, and hosts send the rest.
            other @ (Msg::World { .. }
            | Msg::NpcHit { .. }
            | Msg::Roster { .. }
            | Msg::Welcome { .. }
            | Msg::Reject { .. }
            | Msg::Hello { .. }
            | Msg::Ents { .. }
            | Msg::Props { .. }
            | Msg::Boom { .. }
            | Msg::Hazards { .. }
            | Msg::Scripts { .. }
            | Msg::SaveOffer { .. }
            | Msg::SaveChunk { .. }
            | Msg::MissionStart { .. }
            | Msg::MissionEnd { .. }
            | Msg::MissionBlips { .. }) => {
                s.trace(format!(
                    "ignored a {} from the guest: only a host sends those",
                    kind(&other)
                ));
            }
        }
    }

    fn as_guest(&self, msg: Msg, from: SocketAddr) {
        let mut s = lock(&self.shared);
        if Some(from) != self.target {
            Self::foreign(&mut s, &msg, from);
            return;
        }
        if matches!(s.status, Status::Closed(_)) {
            return;
        }
        let now = Instant::now();
        match msg {
            Msg::Welcome { name, role, session, version } => {
                if s.stats.session_id != Some(session) && s.partner.is_some() {
                    // Ignore delayed welcomes during a healthy session.
                    if s.partner.as_ref().is_some_and(|p| p.last_heard.elapsed() < Duration::from_secs(5)) { return; }
                    if let Some(old) = s.partner.take() {
                        s.interrupt(false);
                        s.event(Event::Left { name: old.name, reason: "host restarted".into() });
                    }
                }
                if let Some(p) = &mut s.partner {
                    p.last_heard = now;
                } else {
                    let name = clean_name(&name);
                    s.partner = Some(Partner { addr: from, name: name.clone(), version: clean_version(&version), role, last_heard: now, state: None, world: None });
                    s.status = Status::Connected;
                    s.stats.retry_started = None;
                    s.stats.session_id = Some(session);
                    s.trace(format!("welcomed by {name} ({role:?}) into session {session:016x}"));
                    s.event(Event::Joined { name, role });
                }
            },
            Msg::Reject { reason } => {
                if s.status != Status::Connecting { return; }
                s.partner = None;
                s.stats.join_refusals += 1;
                s.trace(format!("refused by the host: {reason}"));
                let why = format!("the host refused: {reason}");
                s.status = Status::Closed(why.clone());
                s.event(Event::Failed(why));
            }
            Msg::Bye => {
                if let Some(p) = s.partner.take() {
                    s.trace(format!("{} said goodbye", p.name));
                    s.event(Event::Left { name: p.name, reason: "ended the session".into() });
                }
                s.stats.recovering = false;
                s.retry_since = None;
                s.status = Status::Closed("the host ended the session".into());
            }
            // Before the welcome (or after losing the host) only the
            // handshake counts; the hellos go on meanwhile.
            ref other if s.partner.is_none() => {
                let k = kind(other);
                s.trace(format!("ignored a {k} from the host before its welcome"));
            }
            other => {
                if let Some(p) = &mut s.partner {
                    p.last_heard = now;
                }
                match other {
                    Msg::Combat { id, session, data } => take_combat(&mut s, id, session, data, true),
                    Msg::State { seq, role, state } => take_state(&mut s, seq, role, state),
                    Msg::World { world } => {
                        if world.is_sane() {
                            if let Some(p) = &mut s.partner {
                                p.world = Some((world, now));
                            }
                        } else {
                            s.trace(format!("dropped an impossible world from the host: {world:?}"));
                        }
                    }
                    Msg::Ping { id, .. } => {
                        let compatibility = s.local_info;
                        drop(s);
                        self.send(from, &Msg::Pong { id, wall: wall_ms(), compatibility });
                    }
                    Msg::Pong { id, wall, compatibility } => take_pong(&mut s, id, wall, compatibility),
                    Msg::Mark { id, note } => take_mark(&mut s, id, note),
                    once @ (Msg::Style { .. } | Msg::Site { .. }
                    | Msg::Roster { .. }
                    | Msg::NpcHit { .. }
                    | Msg::Hit { .. }
                    | Msg::Revive { .. }
                    | Msg::Payout { .. }
                    | Msg::Ask { .. }
                    | Msg::Answer { .. }
                    | Msg::Signal { .. }
                    | Msg::Give { .. }
                    | Msg::Test { .. }) => take_once(&mut s, once),
                    once @ (Msg::SaveOffer { .. } | Msg::MissionStart { .. } | Msg::MissionEnd { .. }) => take_once(&mut s, once),
                    Msg::MissionBlips { round, blips } => take_mission_blips(&mut s, round, blips),
                    Msg::Ents { round, ents } => take_ents(&mut s, round, ents),
                    Msg::Props { round, props } => take_props(&mut s, round, props),
                    once @ Msg::Boom { .. } => take_once(&mut s, once),
                    Msg::Hazards { round, hazards } => take_hazards(&mut s, round, hazards),
                    Msg::Doors { round, doors } => take_doors(&mut s, round, doors),
                    Msg::Scripts {
                        round,
                        part,
                        parts,
                        hashes,
                    } => take_scripts(&mut s, round, part, parts, hashes),
                    Msg::LogPart { id, part, parts, name, data } => take_log_part(&mut s, id, part, parts, name, data),
                    Msg::SaveChunk { id, at, data } => match b64_decode(&data) {
                        Some(bytes) if bytes.len() <= SAVE_CHUNK => {
                            if s.save_chunks.len() >= 512 {
                                s.save_chunks.pop_front();
                            }
                            s.save_chunks.push_back((id, at, bytes));
                        }
                        _ => s.trace(format!("dropped a bad save chunk of save {id} at {at}")),
                    },
                    once @ Msg::Refresh { scope: 1..=3, .. } => take_once(&mut s, once),
                    other @ (Msg::Impact { .. }
                    | Msg::Refresh { .. }
                    | Msg::Collect { .. }
                    | Msg::BoomAsk { .. }
                    | Msg::HazardAsk { .. }
                    | Msg::SaveAsk { .. }
                    | Msg::SaveWant { .. }
                    | Msg::SaveDone { .. }) => {
                        let k = kind(&other);
                        s.trace(format!(
                            "ignored a {k} from the host: only a guest sends those"
                        ));
                    }
                    Msg::Hello { .. } => s.trace("ignored a hello from the host".into()),
                    Msg::Welcome { .. } | Msg::Reject { .. } | Msg::Bye | Msg::Punch => {}
                }
            }
        }
    }
}

fn take_state(s: &mut Shared, seq: u32, role: Option<Role>, state: PlayerState) {
    if !state.is_sane() {
        s.stats.states_insane += 1;
        if s.stats.states_insane <= TRACE_EACH {
            s.trace(format!("dropped impossible state #{seq}: {state:?}"));
        }
        return;
    }
    let Some(p) = &mut s.partner else { return };
    let now = Instant::now();
    // Datagrams can arrive out of order: an older state is dropped.
    let mut missed = 0u64;
    if let Some((last, _, at)) = &p.state {
        if !newer(seq, *last) {
            s.stats.states_late += 1;
            return;
        }
        let gaps = seq.wrapping_sub(*last) - 1;
        missed = u64::from(gaps);
        let elapsed = now.saturating_duration_since(*at);
        if elapsed >= STALL {
            // A pause/loading screen can stop sampling without losing packets.
            // Keep lifetime counters, restart the live estimate and notify gameplay once.
            s.stats.state_stalls += 1;
            s.motion.clear();
            s.stats.last_state_gap = Some(elapsed);
            s.stream_resumed = true;
            s.gaps = GapWindow::default();
            s.stats.recent_gap_pct = None;
        } else {
            s.stats.recent_gap_pct = s.gaps.record(gaps);
        }
    }
    s.resume_after = None;
    if s.motion.len() == MOTION_LIMIT {
        s.motion.pop_front();
        s.stats.motion_evictions += 1;
    }
    s.motion.push_back((seq, now, state.clone()));
    p.state = Some((seq, state, now));
    let role_changed = (p.role != role).then(|| p.name.clone());
    p.role = role;
    s.stats.states += 1;
    s.stats.states_missed += missed;
    if let Some(name) = role_changed {
        s.trace(format!("{name} now plays {role:?}"));
        s.event(Event::RoleChanged { name, role });
    }
}

/// A round (or part of one) of the host's entities; impossible ones are dropped.
fn take_ents(s: &mut Shared, round: u32, mut ents: Vec<Ent>) {
    let before = ents.len();
    ents.retain(Ent::is_sane);
    ents.truncate(MAX_ENTS);
    if ents.len() != before {
        s.trace(format!(
            "dropped {} impossible entities of round {round}",
            before - ents.len()
        ));
    }
    // A packet that came twice (UDP may repeat one) adds nothing new.
    let seen: std::collections::HashSet<u16> = s.ents.iter().filter(|(r, _)| *r == round).flat_map(|(_, b)| b.iter().map(|e| e.id)).collect();
    ents.retain(|e| !seen.contains(&e.id));
    if ents.is_empty() {
        return;
    }
    if s.ents.len() >= 64 {
        s.ents.pop_front();
    }
    s.ents.push_back((round, ents));
}

/// A round (or part of one) of the host's props; impossible ones are dropped.
/// An empty round is kept: it says the host has none near now.
fn take_props(s: &mut Shared, round: u32, mut props: Vec<Prop>) {
    let before = props.len();
    props.retain(Prop::is_sane);
    props.truncate(MAX_PROPS);
    if props.len() != before {
        s.trace(format!("dropped {} impossible props of round {round}", before - props.len()));
    }
    // A packet that came twice adds nothing new.
    let seen: std::collections::HashSet<u16> = s.props.iter().filter(|(r, _)| *r == round).flat_map(|(_, b)| b.iter().map(|p| p.id)).collect();
    let had_round = s.props.iter().any(|(r, _)| *r == round);
    props.retain(|p| !seen.contains(&p.id));
    if props.is_empty() && had_round {
        return;
    }
    if s.props.len() >= 64 {
        s.props.pop_front();
    }
    s.props.push_back((round, props));
}

/// A round (or part of one) of the host's hazards; impossible ones are
/// dropped. An empty round is kept: it says the host has none near now.
fn take_hazards(s: &mut Shared, round: u32, mut hazards: Vec<Hazard>) {
    let before = hazards.len();
    hazards.retain(Hazard::is_sane);
    hazards.truncate(MAX_HAZARDS);
    if hazards.len() != before {
        s.trace(format!("dropped {} impossible hazards of round {round}", before - hazards.len()));
    }
    let seen: std::collections::HashSet<u16> = s.hazards.iter().filter(|(r, _)| *r == round).flat_map(|(_, b)| b.iter().map(|h| h.id)).collect();
    let had_round = s.hazards.iter().any(|(r, _)| *r == round);
    hazards.retain(|h| !seen.contains(&h.id));
    // A round is at most MAX_HAZARDS across all its packets.
    hazards.truncate(MAX_HAZARDS.saturating_sub(seen.len()));
    if hazards.is_empty() && had_round {
        return;
    }
    if s.hazards.len() >= 64 {
        s.hazards.pop_front();
    }
    s.hazards.push_back((round, hazards));
}

/// A round (or part of one) of the host's doors; impossible ones are
/// dropped. An empty round is kept: it says every door near is as the map
/// has it.
fn take_doors(s: &mut Shared, round: u32, mut doors: Vec<Door>) {
    let before = doors.len();
    doors.retain(Door::is_sane);
    doors.truncate(MAX_DOORS);
    if doors.len() != before {
        s.trace(format!("dropped {} impossible doors of round {round}", before - doors.len()));
    }
    let key = |d: &Door| (d.model, d.pos.map(f32::to_bits));
    let seen: std::collections::HashSet<_> = s.doors.iter().filter(|(r, _)| *r == round).flat_map(|(_, b)| b.iter().map(key)).collect();
    let had_round = s.doors.iter().any(|(r, _)| *r == round);
    doors.retain(|d| !seen.contains(&key(d)));
    // A round is at most MAX_DOORS across all its packets.
    doors.truncate(MAX_DOORS.saturating_sub(seen.len()));
    if doors.is_empty() && had_round {
        return;
    }
    if s.doors.len() >= 64 {
        s.doors.pop_front();
    }
    s.doors.push_back((round, doors));
}

/// A part of the host's script list. The round counts once every part has
/// come; a newer round drops an unfinished older one, and an older round is
/// ignored.
fn take_scripts(s: &mut Shared, round: u32, part: u16, parts: u16, hashes: Vec<u32>) {
    let max_parts = MAX_SCRIPTS.div_ceil(SCRIPTS_PER_MSG) as u16;
    if parts == 0 || parts > max_parts || part >= parts || hashes.len() > SCRIPTS_PER_MSG {
        s.trace(format!(
            "dropped an impossible script part {part}/{parts} of round {round}"
        ));
        return;
    }
    if s.scripts.as_ref().is_some_and(|(r, _)| !newer(round, *r)) {
        return;
    }
    match &s.scripts_building {
        Some((r, n, _)) if *r == round && *n == parts => {}
        Some((r, _, _)) if !newer(round, *r) => return,
        _ => s.scripts_building = Some((round, parts, vec![None; usize::from(parts)])),
    }
    let Some((_, _, got)) = &mut s.scripts_building else {
        return;
    };
    got[usize::from(part)] = Some(hashes);
    if got.iter().all(Option::is_some) {
        let list: Vec<u32> = got
            .iter_mut()
            .flat_map(|p| p.take().unwrap_or_default())
            .collect();
        s.scripts = Some((round, list));
        s.scripts_building = None;
    }
}

/// A mission blip round from the host: kept if it is newer than the last
/// and sane (at most [`MAX_MISSION_BLIPS`], no entity 0).
fn take_mission_blips(s: &mut Shared, round: u32, blips: Vec<MissionBlip>) {
    if blips.len() > MAX_MISSION_BLIPS || blips.iter().any(|b| b.ent == 0) {
        s.trace(format!("dropped an impossible mission blip round {round} ({} blips)", blips.len()));
        return;
    }
    if s.mission_blips.as_ref().is_some_and(|(r, _)| !newer(round, *r)) {
        return;
    }
    s.mission_blips = Some((round, blips));
}

fn take_pong(s: &mut Shared, id: u32, their_wall: u64, info: Option<crate::Compatibility>) {
    let Some(i) = s.pings.iter().position(|(pid, _, _)| *pid == id) else { return };
    let (_, sent_at, our_wall) = s.pings.remove(i).expect("a found index");
    // Older pings never answered are lost.
    s.pings.drain(..i);
    let now = Instant::now();
    let elapsed = now.saturating_duration_since(sent_at);
    let st = &mut s.stats;
    st.pongs += 1;
    // A queued reply from before a long load is not a live RTT sample.
    if elapsed >= PONG_FRESH { return; }
    s.peer_info = info;
    if st.last_pong.is_some_and(|t| now.saturating_duration_since(t) >= PONG_FRESH) {
        st.rtt_last_ms = None;
        st.rtt_avg_ms = None;
        st.jitter_ms = None;
        s.offsets.clear();
    }
    let rtt = elapsed.as_secs_f32() * 1000.0;
    st.last_pong = Some(now);
    if let Some(last) = st.rtt_last_ms {
        let delta = (rtt - last).abs();
        st.jitter_ms = Some(st.jitter_ms.map_or(delta, |j| j + (delta - j) / 8.0));
    }
    st.rtt_last_ms = Some(rtt);
    st.rtt_avg_ms = Some(st.rtt_avg_ms.map_or(rtt, |a| a * 0.8 + rtt * 0.2));
    st.rtt_max_ms = st.rtt_max_ms.max(rtt);
    // Their clock when they answered, against ours halfway through the trip.
    let offset = their_wall as i64 - (our_wall as i64 + (rtt / 2.0) as i64);
    if s.offsets.len() >= OFFSET_SAMPLES {
        s.offsets.pop_front();
    }
    s.offsets.push_back((rtt, offset));
    if let Some(&(r, o)) = s.offsets.iter().min_by(|a, b| a.0.total_cmp(&b.0)) {
        s.stats.clock_offset_ms = Some(o);
        s.stats.clock_offset_rtt_ms = Some(r);
    }
}

/// A one-off (hit, revive, payout, ask, answer, signal, gift): taken once, however many copies arrive.
fn valid_roster(ids: &[u16]) -> bool {
    ids.len() <= MAX_ENTS && ids.iter().all(|&i| (1..=crate::ent::MAX_ID).contains(&i))
        && ids.windows(2).all(|p| p[0] < p[1])
}

fn take_combat(s: &mut Shared, id: u32, session: u64, data: crate::combat::Combat, from_host: bool) {
    if s.stats.session_id != Some(session) || !data.valid_from(from_host) {
        s.stats.rejected_combat += 1;
        return;
    }
    // Per-connection sliding window, independent of chat, loot and state IDs.
    let (latest, seen) = s.combat_seen.get_or_insert((id, 0));
    if newer(id, *latest) {
        *seen = seen.checked_shl(id.wrapping_sub(*latest)).unwrap_or(0);
        *latest = id;
    }
    let bit = 1u128.checked_shl(latest.wrapping_sub(id)).unwrap_or(0);
    if bit == 0 || *seen & bit != 0 {
        s.stats.repeated_combat += 1;
        return;
    }
    *seen |= bit;
    s.event(Event::Combat { data, received: Instant::now() });
}

fn take_once(s: &mut Shared, msg: Msg) {
    let (kind, id, event) = match msg {
        Msg::Hit { id, amount, weapon } if (1..=crate::MAX_HIT).contains(&amount) => (0, id, Event::Hit { amount, weapon }),
        Msg::NpcHit { id, attacker, amount, snapshot }
            if (1..=crate::ent::MAX_ID).contains(&attacker) && (1..=crate::MAX_HIT).contains(&amount) =>
                (14, id, Event::NpcHit { attacker, amount, snapshot }),
        Msg::Revive { id } => (1, id, Event::Revived),
        Msg::Payout { id, amount } if (1..=crate::MAX_PAYOUT).contains(&amount) => (2, id, Event::Payout { amount }),
        Msg::Ask { id, ask } if ask.is_sane() => (3, id, Event::Asked { id, ask }),
        Msg::Answer { id, to, yes } => (4, id, Event::Answered { to, yes }),
        Msg::Signal { id, signal } if signal.is_sane() => (5, id, Event::Signal(signal)),
        Msg::Give { id, gift } if gift.is_sane() => (6, id, Event::Gift(gift)),
        Msg::Test { id, test } if test.is_sane() => (7, id, Event::Test(test)),
        Msg::Impact {
            id,
            ent,
            amount,
            weapon,
        } if ent != 0 && (1..=crate::MAX_HIT).contains(&amount) => (
            8,
            id,
            Event::Impact {
                ent,
                amount,
                weapon,
            },
        ),
        Msg::SaveAsk { id } => (9, id, Event::SaveAsked),
        Msg::SaveOffer { offer } if offer.is_sane() => (10, offer.id, Event::SaveOffered(offer)),
        Msg::SaveDone { id, ok } => (11, id, Event::SaveDone { id, ok }),
        Msg::MissionStart { id, script, name, wall } if script != 0 => {
            (12, id, Event::MissionStarted { script, name: clean_mission_name(&name), wall })
        }
        Msg::MissionEnd { id, script, outcome, reason } if script != 0 => {
            (13, id, Event::MissionEnded { script, outcome, reason: clean_mission_reason(&reason) })
        }
        // Kinds from 20 up: room below for other one-offs.
        Msg::Boom { id, boom } if boom.is_sane() => (20, id, Event::Boom(boom)),
        Msg::Roster { id, round, ids } if valid_roster(&ids) => (25, id, Event::Roster { round, ids }),
        Msg::Refresh { id, scope: 0 } => (26, id, Event::Refresh),
        Msg::Refresh { id, scope: scope @ 1..=3 } => (28, id, Event::Snapshots {
            styles: scope & 1 != 0, world: scope & 2 != 0,
        }),
        Msg::Style { id, model, vehicle, data } => {
            let Some(bytes) = b64_decode(&data).filter(|b| crate::valid_style(model, vehicle, b)) else { return };
            (27, id, Event::Style { id, model, vehicle, bytes })
        }
        Msg::Site { id, change } if change.valid() => (24, id, Event::Site(change)),
        Msg::Collect { id, prop } if prop != 0 => (21, id, Event::Collected { prop }),
        Msg::BoomAsk { id, boom } if boom.is_sane() => (22, id, Event::BoomAsked(boom)),
        Msg::HazardAsk { id, hazard } if hazard.is_sane() && hazard.kind == crate::hazard::FIRE => {
            (23, id, Event::HazardAsked(hazard))
        }
        other => {
            s.trace(format!("dropped an impossible {}: {other:?}", kind(&other)));
            return;
        }
    };
    if s.once_seen.contains(&(kind, id)) {
        return;
    }
    if s.once_seen.len() >= 64 {
        s.once_seen.pop_front();
    }
    s.once_seen.push_back((kind, id));
    s.trace(format!("{event:?} (#{id})"));
    s.event(event);
}

fn take_mark(s: &mut Shared, id: u32, note: String) {
    let Some(p) = &s.partner else { return };
    let name = p.name.clone();
    let note = clean_note(&note);
    // Marks are sent twice: the second copy is dropped.
    if s.marks_seen.contains(&id) {
        return;
    }
    if s.marks_seen.len() >= 32 {
        s.marks_seen.pop_front();
    }
    s.marks_seen.push_back(id);
    s.trace(format!("{name} marked #{id}: {note}"));
    s.event(Event::Mark { name, id, note });
}

#[cfg(test)]
mod tests {

    #[test]
    fn startup_retry_is_bounded_and_respects_short_custom_intervals() {
        let normal = Duration::from_secs(1);
        assert_eq!(retry_gap(1, normal), Duration::from_millis(150));
        assert_eq!(retry_gap(4, normal), Duration::from_millis(350));
        assert_eq!(retry_gap(6, normal), normal);
        assert_eq!(retry_gap(2, Duration::from_millis(50)), Duration::from_millis(50));
    }

    #[test]
    fn no_answer_says_what_to_try() {
        let here = no_answer("127.0.0.1:30140".parse().unwrap());
        assert!(here.contains("on this PC") && here.contains("30140"), "{here}");
        let lan = no_answer("192.168.1.20:30140".parse().unwrap());
        assert!(lan.contains("Firewall"), "{lan}");
        let net = no_answer("203.0.113.5:30140".parse().unwrap());
        assert!(net.contains("forward UDP 30140") && net.contains("No port forwarding"), "{net}");
    }

    use super::*;

    fn me() -> Me {
        Me {
            name: "T".into(),
            role: None,
            code: String::new(),
            version: String::new(),
        }
    }

    #[test]
    fn silent_guest_probes_early_and_accepts_a_restarted_host() {
        let socket = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let addr = socket.local_addr().unwrap();
        let guest = Session::join_on(addr, me(), Timing::default(), Drive::Polled).unwrap();
        let mut link = guest.polled.as_ref().unwrap().lock().unwrap();
        let welcome = |session| Msg::Welcome { name: "Host".into(), role: None, session, version: "test".into() };
        link.as_guest(welcome(1), addr);
        link.as_guest(welcome(2), addr);
        assert_eq!(guest.stats().session_id, Some(1), "ignore stray welcome on healthy link");
        lock(&guest.shared).partner.as_mut().unwrap().last_heard = Instant::now() - Duration::from_secs(7);
        assert!(link.keep_up());
        assert_eq!(guest.view().status, Status::Connected);
        let mut buf = [0; MAX_PACKET];
        let n = socket.recv(&mut buf).unwrap();
        assert!(matches!(decode(&buf[..n]), Some(Msg::Hello { .. })));
        link.as_guest(welcome(2), addr);
        assert_eq!(guest.stats().session_id, Some(2));
        assert_eq!((guest.stats().peer_restarts, guest.stats().recoveries), (1, 1));
        assert!(guest.stats().last_rejoin.is_some());
        assert!(guest.events().iter().any(|e| matches!(e, Event::Left { reason, .. } if reason == "host restarted")));
    }

    #[test]
    fn delayed_pong_cannot_revive_old_latency_after_a_load() {
        let mut s = Shared::new(me());
        let old = Instant::now() - PONG_FRESH;
        s.stats.last_pong = Some(old);
        s.stats.rtt_avg_ms = Some(800.0);
        s.stats.jitter_ms = Some(70.0);
        s.pings.push_back((1, old, 1000));
        let info = Some(crate::Compatibility::default());
        take_pong(&mut s, 99, 1001, info);
        assert!(s.peer_info.is_none());
        take_pong(&mut s, 1, 1001, info);
        assert!(s.peer_info.is_none());
        assert_eq!(s.stats.live_rtt(), None);
        assert!(s.offsets.is_empty());
        s.pings.push_back((2, Instant::now(), 2000));
        take_pong(&mut s, 2, 2001, info);
        assert_eq!(s.peer_info, info);
        assert!(s.stats.live_rtt().is_some());
        assert_eq!(s.stats.rtt_avg_ms, s.stats.rtt_last_ms);
        assert_eq!(s.stats.jitter_ms, None);
        let first = s.stats.rtt_last_ms.unwrap();
        s.pings.push_back((3, Instant::now(), 3000));
        take_pong(&mut s, 3, 3001, None);
        assert!(s.peer_info.is_none());
        let second = s.stats.rtt_last_ms.unwrap();
        assert_eq!(s.stats.rtt_avg_ms, Some(first * 0.8 + second * 0.2));
        assert_eq!(s.stats.jitter_ms, Some((second - first).abs()));
    }

    #[test]
    fn combat_session_direction_wrap_and_replay() {
        let mut s = Shared::new(me());
        s.stats.session_id = Some(8);
        let data =
            crate::combat::Combat { wall: 1, snapshot: 2, contact: crate::combat::Contact::Npc { attacker: 5, amount: 1 } };
        take_combat(&mut s, 0, 7, data.clone(), true);
        take_combat(&mut s, 0, 8, data.clone(), false);
        for id in [u32::MAX, 1, 0, 1, u32::MAX, 200, 0] {
            take_combat(&mut s, id, 8, data.clone(), true);
        }
        assert_eq!(s.stats.rejected_combat, 2);
        assert_eq!(s.stats.repeated_combat, 3);
        assert_eq!(s.events.len(), 4);
    }

    #[test]
    fn queue_protects_payments_and_combines_snapshots() {
        let mut s = Shared::new(me());
        s.event(Event::Snapshots { styles:true, world:false });
        s.event(Event::Snapshots { styles:false, world:true });
        assert_eq!(s.events.pop_front(),Some(Event::Snapshots {styles:true,world:true}));
        for _ in 0..MAX_EVENTS {s.event(Event::Payout {amount:10});}
        s.event(Event::Refresh);
        assert!(s.events.iter().all(|v|matches!(v,Event::Payout {..})));
        assert_eq!(s.stats.queue_drops,1);
    }

    #[test]
    fn resumed_stream_discards_transients_but_keeps_payments() {
        let mut s = Shared::new(me());
        s.stream_resumed = true;
        s.event(Event::Hit { amount: 5, weapon: 1 });
        s.event(Event::Payout { amount: 42 });
        s.frame_boundary(Instant::now());
        assert_eq!(s.events.pop_front(), Some(Event::Payout { amount: 42 }));
        assert_eq!(s.stats.expired_effects, 1);
    }

    #[test]
    fn scoped_requests_are_deduplicated_and_invalid_bits_are_ignored() {
        let mut s = Shared::new(me());
        for scope in [4, 255, 3, 3] { take_once(&mut s, Msg::Refresh { id: 5, scope }); }
        assert_eq!(s.events.len(), 1);
        assert_eq!(s.events.pop_front(), Some(Event::Snapshots { styles: true, world: true }));
    }

    #[test]
    fn recent_gaps_warm_up_and_age_out() {
        let mut window = GapWindow::default();
        assert_eq!(window.record(2), None);
        for _ in 0..8 { assert_eq!(window.record(0), None); }
        let pct = window.record(0).unwrap();
        assert!((pct - 100.0 / 6.0).abs() < 0.01);
        for _ in 0..22 { assert!(window.record(0).unwrap() > 0.0); }
        assert_eq!(window.record(0), Some(0.0));
    }

    #[test]
    fn bounded_motion_batch_is_atomic_and_never_survives_a_stall() {
        let addr = "127.0.0.1:30140".parse().unwrap();
        let guest = Session::join_on(addr, me(), Timing::default(), Drive::Polled).unwrap();
        let link = lock(guest.polled.as_ref().unwrap());
        link.as_guest(Msg::Welcome { name:"Host".into(), role:None, session:1, version:"test".into() }, addr);
        let state = |seq| Msg::State {seq, role:None, state:PlayerState::default()};
        for seq in 1..=20 { link.as_guest(state(seq),addr); }
        link.as_guest(state(19),addr);
        let (view,_,batch)=guest.motion_frame();
        assert_eq!(batch.len(),12);
        assert_eq!(guest.stats().motion_evictions,8);
        assert_eq!(batch.front().unwrap().0,9);
        assert_eq!(view.partner.unwrap().state_seq,Some(batch.back().unwrap().0));
        assert!(guest.motion_frame().2.is_empty());
        link.as_guest(state(21),addr);
        lock(&guest.shared).last_frame=Some(Instant::now()-Duration::from_secs(45));
        assert!(guest.motion_frame().2.is_empty());
        link.as_guest(state(22),addr);
        assert_eq!(guest.motion_frame().2.front().unwrap().0,22);
    }

    #[test]
    fn frame_gaps_require_a_post_drain_snapshot() {
        for millis in [3500,5000,45000,61800,120000,180000] {
            let addr = "127.0.0.1:30140".parse().unwrap();
            let guest = Session::join_on(addr, me(), Timing::default(), Drive::Polled).unwrap();
            let link = lock(guest.polled.as_ref().unwrap());
            link.as_guest(Msg::Welcome { name:"Host".into(), role:None, session:1, version:"test".into() }, addr);
            let state = |seq| Msg::State {seq, role:None, state:PlayerState::default()};
            link.as_guest(state(1), addr);
            {
                let mut s=lock(&guest.shared);
                s.last_frame=Some(Instant::now()-Duration::from_millis(millis));
                s.limited=true;
            }
            assert!(guest.view_and_events().0.partner.unwrap().stalled());
            link.as_guest(state(2),addr);
            lock(&guest.shared).limited=false;
            assert!(guest.view_and_events().0.partner.unwrap().stalled());
            link.as_guest(state(3),addr);
            assert!(!guest.view_and_events().0.partner.unwrap().stalled());
            assert_eq!(guest.stats().frame_stalls,1);
        }
    }

    #[test]
    fn only_new_valid_state_ends_a_stall_and_only_gameplay_consumes_it() {
        let addr = "127.0.0.1:30140".parse().unwrap();
        let guest = Session::join_on(addr, me(), Timing::default(), Drive::Polled).unwrap();
        let link = guest.polled.as_ref().unwrap().lock().unwrap();
        link.as_guest(Msg::Welcome { name: "Host".into(), role: None, session: 1, version: "test".into() }, addr);
        let state = |seq| Msg::State { seq, role: None, state: PlayerState::default() };
        link.as_guest(state(u32::MAX), addr);
        lock(&guest.shared).partner.as_mut().unwrap().state.as_mut().unwrap().2 = Instant::now() - STALL;
        link.as_guest(state(u32::MAX), addr);
        assert_eq!(guest.stats().quality(guest.view().partner.as_ref()), "State stalled");
        assert_eq!(guest.stats().state_stalls, 0);
        link.as_guest(state(0), addr);
        assert_eq!(guest.stats().states_missed, 0);
        assert_eq!(guest.stats().state_stalls, 1);
        assert!(guest.view().partner.unwrap().stream_resumed);
        assert!(guest.view_and_events().0.partner.unwrap().stream_resumed);
        assert!(!guest.view_and_events().0.partner.unwrap().stream_resumed);

        {
            let mut shared = lock(&guest.shared);
            shared.peer_info = Some(crate::Compatibility::default());
            shared.stats.last_pong = Some(Instant::now() - PONG_FRESH);
        }
        assert!(guest.view().partner.unwrap().compatibility.is_none());
        let mut stats = guest.stats();
        let mut peer = guest.view().partner.unwrap();
        peer.heard_ago = Duration::ZERO;
        peer.state_age = Some(Duration::ZERO);
        stats.last_pong = Some(Instant::now());
        stats.rtt_avg_ms = Some(190.0);
        stats.recent_gap_pct = Some(0.0);
        assert_eq!(stats.quality(Some(&peer)), "High latency");
        stats.rtt_avg_ms = Some(45.0);
        assert_eq!(stats.quality(Some(&peer)), "Good");
        stats.jitter_ms = Some(60.0);
        assert_eq!(stats.quality(Some(&peer)), "Unstable");
        peer.heard_ago = Duration::from_secs(4);
        assert_eq!(stats.quality(Some(&peer)), "No packets");
        stats.last_pong = Some(Instant::now() - Duration::from_secs(6));
        assert_eq!(stats.live_rtt(), None);
    }

    #[test]
    fn disconnect_discards_old_gameplay_and_clock_samples() {
        let mut s = Shared::new(me());
        s.event(Event::Payout { amount: 42 });
        s.once_seen.push_back((2, 9));
        s.stats.rtt_avg_ms = Some(45.0);
        s.peer_info = Some(crate::Compatibility::default());
        s.props.push_back((1, vec![]));
        s.event(Event::Left { name: "Guest".into(), reason: "connection lost".into() });
        assert!(s.props.is_empty() && s.once_seen.is_empty());
        assert!(s.peer_info.is_none());
        assert!(s.stats.rtt_avg_ms.is_none());
        assert_eq!(s.events.len(), 1);
        assert!(matches!(s.events.front(), Some(Event::Left { .. })));
    }

    fn logs(s: &mut Shared) -> Vec<(String, Vec<u8>, u16)> {
        let mut out = Vec::new();
        while let Some(e) = s.events.pop_front() {
            if let Event::LogReceived { name, bytes, missing } = e {
                out.push((name, bytes, missing));
            }
        }
        out
    }

    #[test]
    fn a_log_arrives_whole_in_any_order_and_a_newer_one_ends_a_broken_one() {
        let mut s = Shared::new(me());
        let part = |b: &[u8]| b64_encode(b);
        take_log_part(&mut s, 1, 1, 2, "a.log".into(), part(b"world"));
        assert!(logs(&mut s).is_empty());
        take_log_part(&mut s, 1, 0, 2, "a.log".into(), part(b"hello "));
        assert_eq!(logs(&mut s), vec![("a.log".into(), b"hello world".to_vec(), 0)]);
        // The second pass of the same log is ignored, even half of it.
        take_log_part(&mut s, 1, 0, 2, "a.log".into(), part(b"hello "));
        assert!(logs(&mut s).is_empty() && s.log.is_none());
        // Part 1 of 3 of log 2 is lost; log 3 starting ends it.
        take_log_part(&mut s, 2, 0, 3, "b.log".into(), part(b"x"));
        take_log_part(&mut s, 2, 2, 3, "b.log".into(), part(b"z"));
        take_log_part(&mut s, 3, 0, 1, "c.log".into(), part(b"c"));
        let got = logs(&mut s);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].0, "b.log");
        assert_eq!(got[0].2, 1);
        assert!(String::from_utf8_lossy(&got[0].1).contains("part 1 of this log never arrived"));
        assert_eq!(got[1], ("c.log".into(), b"c".to_vec(), 0));
        // Bad names, sizes and part numbers are dropped.
        for (name, p, n) in [("../x", 0, 1), ("a b", 0, 1), ("ok", 1, 1), ("ok", 0, 0), ("ok", 0, 400)] {
            take_log_part(&mut s, 9, p, n, name.into(), part(b"q"));
        }
        take_log_part(&mut s, 9, 0, 1, "ok".into(), part(&[0; LOG_CHUNK + 1]));
        assert!(logs(&mut s).is_empty());
        assert!(s.log.is_none());
    }

    #[test]
    fn a_script_round_counts_only_once_whole_in_any_order() {
        let mut s = Shared::new(me());
        take_scripts(&mut s, 5, 1, 2, vec![3, 4]);
        assert_eq!(s.scripts, None, "half a round");
        take_scripts(&mut s, 5, 0, 2, vec![1, 2]);
        assert_eq!(s.scripts, Some((5, vec![1, 2, 3, 4])), "in part order");
        // A newer round with a part lost never replaces the whole one.
        take_scripts(&mut s, 6, 0, 2, vec![9]);
        take_scripts(&mut s, 7, 1, 2, vec![8]);
        assert_eq!(s.scripts, Some((5, vec![1, 2, 3, 4])));
        // Late parts of an old round are ignored, and impossible parts dropped.
        take_scripts(&mut s, 7, 0, 2, vec![7]);
        assert_eq!(s.scripts, Some((7, vec![7, 8])));
        take_scripts(&mut s, 6, 1, 2, vec![10]);
        take_scripts(&mut s, 8, 2, 2, vec![1]);
        take_scripts(&mut s, 8, 0, 0, vec![]);
        assert_eq!(s.scripts, Some((7, vec![7, 8])));
        take_scripts(&mut s, 8, 0, 1, vec![]);
        assert_eq!(s.scripts, Some((8, vec![])));
    }

    #[test]
    fn mission_blip_rounds_keep_the_newest_sane_one() {
        let mut s = Shared::new(me());
        let b = |ent, sprite| MissionBlip { ent, sprite };
        take_mission_blips(&mut s, 4, vec![b(1, 9), b(2, 0)]);
        assert_eq!(s.mission_blips, Some((4, vec![b(1, 9), b(2, 0)])));
        // An older round arriving late, entity 0 and too many are dropped.
        take_mission_blips(&mut s, 3, vec![b(5, 5)]);
        take_mission_blips(&mut s, 5, vec![b(0, 1)]);
        take_mission_blips(&mut s, 6, vec![b(1, 1); MAX_MISSION_BLIPS + 1]);
        assert_eq!(s.mission_blips, Some((4, vec![b(1, 9), b(2, 0)])));
        take_mission_blips(&mut s, 7, vec![]);
        assert_eq!(s.mission_blips, Some((7, vec![])));
    }

    #[test]
    fn mission_starts_and_ends_are_taken_once_and_checked() {
        let mut s = Shared::new(me());
        for _ in 0..3 {
            take_once(&mut s, Msg::MissionStart { id: 1, script: 0xabcd, name: "Bank\n job".into(), wall: 5 });
        }
        take_once(&mut s, Msg::MissionStart { id: 2, script: 0, name: String::new(), wall: 5 });
        take_once(&mut s, Msg::MissionEnd { id: 3, script: 0xabcd, outcome: Outcome::Passed, reason: "cutscene".into() });
        let got: Vec<Event> = s.events.drain(..).collect();
        assert_eq!(
            got,
            vec![
                Event::MissionStarted { script: 0xabcd, name: "Bank job".into(), wall: 5 },
                Event::MissionEnded { script: 0xabcd, outcome: Outcome::Passed, reason: "cutscene".into() },
            ]
        );
    }

    #[test]
    fn a_version_refusal_names_both_builds() {
        let why = version_refusal("0.1.0+123", "", 3);
        assert_eq!(why, format!("the host runs Bonnie & Clyde 0.1.0+123 (protocol {PROTOCOL}), you run an older build (protocol 3): use the same version"));
        let why = version_refusal("0.2.0", "bc_coop_bot 0.1.0", 5);
        assert!(why.contains("you run bc_coop_bot 0.1.0 (protocol 5)"), "{why}");
    }

    #[test]
    fn the_longest_version_refusal_still_fits_a_packet() {
        let long = "9".repeat(crate::MAX_VERSION);
        let reason = version_refusal(&long, &long, u32::MAX);
        assert!(encode(&Msg::Reject { reason }).len() <= MAX_PACKET);
    }
}
