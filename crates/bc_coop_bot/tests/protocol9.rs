//! Protocol 9 end to end: two real `coop_net::Session`s on 127.0.0.1 (or a
//! real one and a raw UDP socket playing the other side, to send what the
//! real API never would). Each new message goes through the session code
//! as the game and the bot use it: `send_round` splitting, the guest's
//! queues and their dedupe, `take_once`, and who may send what.
//!
//! Lives in bc_coop_bot because coop-net is not to be changed here; it uses
//! coop-net only, as `crates/coop-net/tests/link.rs` does.

use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use coop_net::{
    Boom, Door, Ent, Event, Hazard, MAX_DOORS, MAX_HAZARDS, MAX_PACKET, Me, Msg, PROTOCOL, Role, Session, Status, Timing, WorldState, decode, door, encode, ent, hazard,
};

fn me(name: &str, role: Role) -> Me {
    Me { name: name.into(), role: Some(role), code: String::new(), version: "test".into() }
}

fn quick() -> Timing {
    Timing {
        peer_timeout: Duration::from_millis(1500),
        give_up: Duration::from_millis(1500),
        hello_every: Duration::from_millis(50),
        ping_every: Duration::from_millis(100),
        rejoin_after: Duration::from_millis(250),
        reconnect_for: Duration::from_secs(5),
        punch_every: Duration::from_millis(50),
    }
}

fn at(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

/// Waits up to 3 s for `ok`.
fn until(mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end {
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// A host and a guest, connected, with the joining events taken.
fn connected() -> (Session, Session) {
    let host = Session::host_with(0, me("Hana", Role::Jason), quick()).unwrap();
    let guest = Session::join_with(at(host.port()), me("Gus", Role::Lucia), quick()).unwrap();
    assert!(until(|| host.view().status == Status::Connected && guest.view().status == Status::Connected));
    host.events();
    guest.events();
    (host, guest)
}

/// Every event both ends get in the next `wait`, after `ok` holds (or 3 s).
fn gather(host: &Session, guest: &Session, mut ok: impl FnMut(&[Event], &[Event]) -> bool) -> (Vec<Event>, Vec<Event>) {
    let (mut h, mut g) = (Vec::new(), Vec::new());
    until(|| {
        h.extend(host.events());
        g.extend(guest.events());
        ok(&h, &g)
    });
    // Each one-off goes three times: wait for the copies, which must add nothing.
    std::thread::sleep(Duration::from_millis(250));
    h.extend(host.events());
    g.extend(guest.events());
    (h, g)
}

/// The guest's hazard rounds until `ok` holds of all taken so far.
fn take_hazards_until(guest: &Session, mut ok: impl FnMut(&[(u32, Vec<Hazard>)]) -> bool) -> Vec<(u32, Vec<Hazard>)> {
    let mut got = Vec::new();
    until(|| {
        got.extend(guest.take_hazards());
        ok(&got)
    });
    got
}

fn take_doors_until(guest: &Session, mut ok: impl FnMut(&[(u32, Vec<Door>)]) -> bool) -> Vec<(u32, Vec<Door>)> {
    let mut got = Vec::new();
    until(|| {
        got.extend(guest.take_doors());
        ok(&got)
    });
    got
}

/// A flying projectile with every field long: the most bytes a hazard takes.
fn long_hazard(id: u16) -> Hazard {
    Hazard { id, kind: hazard::PROJECTILE, pos: [-12_345.68, 23_456.79, -123.46], vel: [-999.99, 999.99, -999.99], scale: 1.0, weapon: u32::MAX }
}

fn fire(id: u16, pos: [f32; 3]) -> Hazard {
    Hazard { id, kind: hazard::FIRE, pos, scale: 2.0, ..Hazard::default() }
}

fn long_door(i: u16) -> Door {
    Door { model: u64::MAX - u64::from(i), pos: [-12_345.68, 23_456.79, f32::from(i)], state: door::LOCKED | door::OPEN, open: -0.75 }
}

// ------------------------------------------------------------ guest to host

#[test]
fn roster_and_refresh_are_directional_and_deduplicated() {
    let (host, guest) = connected();
    assert!(!host.request_refresh());
    assert!(!guest.send_roster(1, vec![2]));
    assert!(!host.send_roster(2, vec![0]));
    assert!(host.send_roster(3, vec![2, 1]));
    assert!(guest.request_refresh());
    let (h, g) = gather(&host, &guest, |h, g| !h.is_empty() && !g.is_empty());
    assert_eq!(h, vec![Event::Refresh]);
    assert_eq!(g, vec![Event::Roster { round: 3, ids: vec![1, 2] }]);
    assert!(host.send_roster(4, vec![]));
    let (_, g) = gather(&host, &guest, |_, g| !g.is_empty());
    assert_eq!(g, vec![Event::Roster { round: 4, ids: vec![] }]);
}

#[test]
fn a_guests_explosion_ask_reaches_the_host_once() {
    let (host, guest) = connected();
    let boom = Boom { pos: [100.0, 210.0, 10.0], kind: 0, scale: 1.0 };
    assert!(guest.send_boom_ask(&boom));
    assert!(!host.send_boom_ask(&boom), "a host makes its own explosions: it never asks");
    assert!(!guest.send_boom_ask(&Boom { scale: f32::NAN, ..boom.clone() }), "an impossible one is not sent");
    assert!(!guest.send_boom_ask(&Boom { kind: coop_net::MAX_BOOM_KIND + 1, ..boom.clone() }));
    let (at_host, at_guest) = gather(&host, &guest, |h, _| !h.is_empty());
    assert_eq!(at_host, vec![Event::BoomAsked(boom.clone())], "three copies sent, one taken");
    assert!(at_guest.is_empty(), "the guest hears nothing back: {at_guest:?}");

    // Two asks are two events (each has its own id), in order.
    let second = Boom { pos: [90.0, 200.0, 10.0], kind: 2, scale: 0.5 };
    assert!(guest.send_boom_ask(&boom));
    assert!(guest.send_boom_ask(&second));
    let (at_host, _) = gather(&host, &guest, |h, _| h.len() >= 2);
    assert_eq!(at_host, vec![Event::BoomAsked(boom), Event::BoomAsked(second)]);
}

#[test]
fn a_guests_fire_ask_reaches_the_host_once_and_only_fires_go() {
    let (host, guest) = connected();
    let f = fire(7, [100.0, 210.0, 10.0]);
    assert!(guest.send_hazard_ask(&f));
    assert!(!host.send_hazard_ask(&f), "only a guest asks");
    assert!(!guest.send_hazard_ask(&long_hazard(8)), "a projectile is not asked for: it ends in a boom ask or a fire");
    assert!(!guest.send_hazard_ask(&Hazard { id: 0, ..f.clone() }), "id 0 is impossible");
    assert!(!guest.send_hazard_ask(&Hazard { scale: 51.0, ..f.clone() }), "too big");
    assert!(!guest.send_hazard_ask(&Hazard { pos: [f32::INFINITY, 0.0, 0.0], ..f.clone() }));
    let (at_host, at_guest) = gather(&host, &guest, |h, _| !h.is_empty());
    assert_eq!(at_host, vec![Event::HazardAsked(f)]);
    assert!(at_guest.is_empty());
}

#[test]
fn asks_with_nobody_there_are_not_sent() {
    let host = Session::host_with(0, me("Hana", Role::Jason), quick()).unwrap();
    // A guest whose host never answers (a port nobody listens on): not connected.
    let nobody = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let guest = Session::join_with(at(nobody), me("Gus", Role::Lucia), quick()).unwrap();
    assert!(!guest.send_boom_ask(&Boom { pos: [0.0; 3], kind: 0, scale: 1.0 }));
    assert!(!guest.send_hazard_ask(&fire(1, [0.0; 3])));
    assert_eq!(host.send_hazards(1, &[fire(1, [0.0; 3])]), 0, "no guest yet: nothing sent");
    assert_eq!(host.send_doors(1, &[long_door(1)]), 0);
}

// ------------------------------------------------------------ host to guest

#[test]
fn a_full_round_of_hazards_is_split_and_arrives_whole() {
    let (host, guest) = connected();
    let hazards: Vec<Hazard> = (1..=MAX_HAZARDS as u16).map(long_hazard).collect();
    let one = encode(&Msg::Hazards { round: u32::MAX, hazards: hazards.clone() }).len();
    assert!(one > MAX_PACKET, "the test needs a round too big for one packet ({one} bytes)");
    let packets = host.send_hazards(9, &hazards);
    assert!(packets >= one.div_ceil(MAX_PACKET), "{packets} packets for {one} bytes");
    let got = take_hazards_until(&guest, |g| g.iter().map(|(_, b)| b.len()).sum::<usize>() >= hazards.len());
    assert!(got.iter().all(|(r, _)| *r == 9), "{got:?}");
    let mut all: Vec<Hazard> = got.into_iter().flat_map(|(_, b)| b).collect();
    all.sort_by_key(|h| h.id);
    assert_eq!(all, hazards);
    // Nothing more comes: no packet was sent twice, none lost.
    std::thread::sleep(Duration::from_millis(150));
    assert!(guest.take_hazards().is_empty());
}

#[test]
fn a_round_of_hazards_keeps_the_sane_ones_and_at_most_the_most() {
    let (host, guest) = connected();
    let mut hazards: Vec<Hazard> = (1..=40u16).map(|i| fire(i, [f32::from(i), 0.0, 0.0])).collect();
    // Impossible ones go before the count: a bad one does not cost a good one its place.
    hazards.insert(0, Hazard { id: 0, ..fire(1, [0.0; 3]) });
    hazards.insert(1, Hazard { kind: 9, ..fire(99, [0.0; 3]) });
    hazards.insert(2, Hazard { scale: f32::NAN, ..fire(98, [0.0; 3]) });
    assert!(host.send_hazards(3, &hazards) >= 1);
    let got = take_hazards_until(&guest, |g| g.iter().map(|(_, b)| b.len()).sum::<usize>() >= MAX_HAZARDS);
    std::thread::sleep(Duration::from_millis(100));
    let mut all: Vec<Hazard> = got.into_iter().chain(guest.take_hazards()).flat_map(|(_, b)| b).collect();
    all.sort_by_key(|h| h.id);
    let want: Vec<Hazard> = (1..=MAX_HAZARDS as u16).map(|i| fire(i, [f32::from(i), 0.0, 0.0])).collect();
    assert_eq!(all, want);
}

#[test]
fn an_empty_round_of_hazards_or_doors_still_goes() {
    let (host, guest) = connected();
    assert_eq!(host.send_hazards(4, &[]), 1);
    assert_eq!(host.send_doors(5, &[]), 1);
    // A round of only impossible ones is an empty round, sent as such.
    assert_eq!(host.send_hazards(6, &[Hazard::default()]), 1);
    let h = take_hazards_until(&guest, |g| g.len() >= 2);
    assert_eq!(h, vec![(4, vec![]), (6, vec![])]);
    let d = take_doors_until(&guest, |g| !g.is_empty());
    assert_eq!(d, vec![(5, vec![])]);
}

#[test]
fn a_full_round_of_doors_is_split_and_arrives_whole() {
    let (host, guest) = connected();
    let doors: Vec<Door> = (1..=MAX_DOORS as u16).map(long_door).collect();
    let one = encode(&Msg::Doors { round: u32::MAX, doors: doors.clone() }).len();
    assert!(one > MAX_PACKET, "the test needs a round too big for one packet ({one} bytes)");
    let more: Vec<Door> = doors.iter().cloned().chain((100..110).map(long_door)).chain([Door { model: 0, ..long_door(1) }, Door { open: 2.0, ..long_door(2) }]).collect();
    let packets = host.send_doors(11, &more);
    assert!(packets >= 2, "{packets}");
    let got = take_doors_until(&guest, |g| g.iter().map(|(_, b)| b.len()).sum::<usize>() >= doors.len());
    std::thread::sleep(Duration::from_millis(100));
    let mut all: Vec<Door> = got.into_iter().chain(guest.take_doors()).flat_map(|(_, b)| b).collect();
    all.sort_by_key(|d| std::cmp::Reverse(d.model));
    assert_eq!(all, doors, "the first {MAX_DOORS} sane doors, each once");
}

#[test]
fn only_a_host_sends_hazards_and_doors() {
    let (host, guest) = connected();
    assert_eq!(guest.send_hazards(1, &[fire(1, [0.0; 3])]), 0, "a guest's send_hazards sends nothing");
    assert_eq!(guest.send_doors(1, &[long_door(1)]), 0);
    std::thread::sleep(Duration::from_millis(150));
    assert!(host.take_hazards().is_empty() && host.take_doors().is_empty());
    assert!(host.events().is_empty());
}

#[test]
fn rain_and_wind_reach_the_guest_and_impossible_weather_does_not() {
    let (host, guest) = connected();
    let wet = WorldState { hour: 7, rain: Some(0.8), wind: Some(12.5), wind_dir: Some(270.0), ..WorldState::default() };
    host.send_world(&wet);
    assert!(until(|| guest.view().partner.and_then(|p| p.world) == Some(wet)));
    let dry = WorldState { rain: Some(0.0), wind: Some(0.0), wind_dir: None, ..wet };
    host.send_world(&dry);
    assert!(until(|| guest.view().partner.and_then(|p| p.world) == Some(dry)));
    for bad in [WorldState { rain: Some(1.5), ..wet }, WorldState { wind: Some(-1.0), ..wet }, WorldState { wind: Some(101.0), ..wet }, WorldState { wind_dir: Some(4000.0), ..wet }] {
        host.send_world(&bad);
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(guest.view().partner.and_then(|p| p.world), Some(dry), "impossible weather is dropped");
    assert!(guest.trace().iter().any(|l| l.contains("impossible world")));
    // A NaN goes on the wire as JSON null, which reads back as None: the
    // world arrives with that reading "unknown", not refused.
    host.send_world(&WorldState { wind: Some(f32::NAN), ..wet });
    assert!(until(|| guest.view().partner.and_then(|p| p.world) == Some(WorldState { wind: None, ..wet })));
}

#[test]
fn the_new_entity_fields_reach_the_guest() {
    let (host, guest) = connected();
    let shooter = Ent {
        id: 1,
        kind: ent::PED,
        model: 0xc938_b3b0_2e22_482c,
        pos: [10.0, 20.0, 30.0],
        health: 200,
        flags: ent::COMBAT | ent::SHOOTING,
        weapon: 0x1b06_d571,
        aim: Some([12.5, 25.25, 31.0]),
        target: ent::TARGET_GUEST,
        ..Ent::default()
    };
    let car = Ent {
        id: 2,
        kind: ent::VEHICLE,
        model: 0xabcd,
        health: 900,
        flags: ent::ENGINE | ent::LIGHTS | ent::HIGH_BEAMS | ent::INDICATOR_LEFT | ent::INDICATOR_RIGHT | ent::HORN,
        doors: 0b10_0001,
        tyres: 0b1000_0001,
        windows: 0b11,
        ..Ent::default()
    };
    let phoning = Ent { id: 3, kind: ent::PED, model: 0x1234, health: 200, task: ent::task::PHONE, target: 1, ..Ent::default() };
    let at_host = Ent { id: 4, kind: ent::PED, model: 0x1234, target: ent::TARGET_HOST, task: ent::task::MAX, ..Ent::default() };
    let sent = vec![shooter, car, phoning, at_host];
    assert!(host.send_ents(21, &sent) >= 1);
    let mut got = Vec::new();
    assert!(until(|| {
        got.extend(guest.take_ents().into_iter().flat_map(|(_, b)| b));
        got.len() >= sent.len()
    }));
    got.sort_by_key(|e| e.id);
    assert_eq!(got, sent);
}

#[test]
fn impossible_new_entity_fields_are_dropped_on_the_way() {
    let (host, guest) = connected();
    let good = Ent { id: 1, kind: ent::PED, model: 1, ..Ent::default() };
    let bad = [
        Ent { id: 2, target: 2, ..good.clone() },
        Ent { id: 3, task: ent::task::MAX + 1, ..good.clone() },
        Ent { id: 4, doors: 1 << 6, ..good.clone() },
        Ent { id: 5, aim: Some([100_000.0, 0.0, 0.0]), ..good.clone() },
        Ent { id: ent::MAX_ID + 1, ..good.clone() },
        Ent { id: 6, car: Some(ent::TARGET_GUEST), ..good.clone() },
    ];
    assert!(bad.iter().all(|e| !e.is_sane()), "each breaks one rule");
    let sent: Vec<Ent> = std::iter::once(good.clone()).chain(bad).collect();
    host.send_ents(1, &sent);
    let mut got = Vec::new();
    assert!(until(|| {
        got.extend(guest.take_ents().into_iter().flat_map(|(_, b)| b));
        !got.is_empty()
    }));
    std::thread::sleep(Duration::from_millis(100));
    got.extend(guest.take_ents().into_iter().flat_map(|(_, b)| b));
    assert_eq!(got, vec![good]);
}

/// `send_ents` sends what it is given, sane or not (`send_hazards` and
/// `send_doors` keep only sane ones). A NaN anywhere in an entity, the new
/// `aim` included, goes on the wire as JSON null, which does not read back
/// as a number: the guest drops the whole packet, and with it every sane
/// entity that shared it. Pins today's behaviour.
#[test]
fn a_nan_aim_is_left_out_and_its_packet_still_arrives() {
    let good = Ent { id: 1, kind: ent::PED, model: 1, ..Ent::default() };
    let nan = Ent { id: 2, aim: Some([f32::NAN, 0.0, 0.0]), ..good.clone() };
    assert!(!nan.is_sane());
    let msg = Msg::Ents { round: 1, ents: vec![good.clone(), nan.clone()] };
    assert!(String::from_utf8_lossy(&encode(&msg)).contains("null"));
    assert_eq!(decode(&encode(&msg)), None, "the packet does not read back");
    let (host, guest) = connected();
    assert_eq!(host.send_ents(1, &[good.clone(), nan]), 1, "sent without the NaN one");
    let mut got = Vec::new();
    assert!(until(|| {
        got.extend(guest.take_ents());
        !got.is_empty()
    }));
    assert_eq!(got, vec![(1, vec![good])], "round 1 arrives with its sane entity");
}

// ------------------------------------------------------------ a raw peer

/// A guest session whose host is a bare UDP socket: the test writes the
/// host's packets by hand, to send what a real host never would (repeats,
/// impossible items, guest-only messages).
struct RawHost {
    raw: UdpSocket,
    guest: Session,
    to: SocketAddr,
}

impl RawHost {
    fn new() -> RawHost {
        let raw = UdpSocket::bind("127.0.0.1:0").unwrap();
        raw.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let guest = Session::join_with(at(raw.local_addr().unwrap().port()), me("Gus", Role::Lucia), quick()).unwrap();
        let mut buf = [0u8; MAX_PACKET + 1];
        let to = loop {
            let (n, from) = raw.recv_from(&mut buf).expect("the guest's hello");
            if let Some(Msg::Hello { protocol, .. }) = decode(&buf[..n]) {
                assert_eq!(protocol, PROTOCOL);
                break from;
            }
        };
        let welcome = Msg::Welcome { name: "Hana".into(), role: Some(Role::Jason), session: 0x5eed, version: "test".into() };
        raw.send_to(&encode(&welcome), to).unwrap();
        assert!(until(|| guest.view().status == Status::Connected));
        guest.events();
        RawHost { raw, guest, to }
    }

    fn send(&self, msg: &Msg) {
        let bytes = encode(msg);
        assert!(bytes.len() <= MAX_PACKET, "{} bytes", bytes.len());
        self.raw.send_to(&bytes, self.to).unwrap();
    }

    /// Lets the packets land.
    fn settle(&self) {
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[test]
fn a_repeated_hazard_packet_adds_nothing() {
    let h = RawHost::new();
    let part = Msg::Hazards { round: 5, hazards: vec![fire(1, [1.0, 0.0, 0.0]), fire(2, [2.0, 0.0, 0.0])] };
    h.send(&part);
    h.send(&part);
    // The round's second part, with one already seen: only the new one counts.
    h.send(&Msg::Hazards { round: 5, hazards: vec![fire(2, [2.0, 0.0, 0.0]), fire(3, [3.0, 0.0, 0.0])] });
    h.settle();
    assert_eq!(h.guest.take_hazards(), vec![(5, vec![fire(1, [1.0, 0.0, 0.0]), fire(2, [2.0, 0.0, 0.0])]), (5, vec![fire(3, [3.0, 0.0, 0.0])])]);
    // The same ids in another round are another round.
    h.send(&part);
    h.send(&Msg::Hazards { round: 6, hazards: vec![fire(1, [1.0, 0.0, 0.0])] });
    h.settle();
    let got = h.guest.take_hazards();
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[1], (6, vec![fire(1, [1.0, 0.0, 0.0])]));
}

#[test]
fn a_repeated_empty_hazard_round_is_kept_once() {
    let h = RawHost::new();
    h.send(&Msg::Hazards { round: 8, hazards: vec![] });
    h.send(&Msg::Hazards { round: 8, hazards: vec![] });
    h.settle();
    assert_eq!(h.guest.take_hazards(), vec![(8, vec![])]);
}

#[test]
fn impossible_hazards_from_a_bad_host_are_dropped() {
    let h = RawHost::new();
    let bad = vec![Hazard { id: 0, ..fire(1, [0.0; 3]) }, Hazard { kind: 2, ..fire(2, [0.0; 3]) }, Hazard { vel: [2000.0, 0.0, 0.0], ..fire(3, [0.0; 3]) }, Hazard { scale: -1.0, ..fire(4, [0.0; 3]) }, fire(5, [0.0; 3])];
    h.send(&Msg::Hazards { round: 1, hazards: bad });
    h.settle();
    assert_eq!(h.guest.take_hazards(), vec![(1, vec![fire(5, [0.0; 3])])]);
    assert!(h.guest.trace().iter().any(|l| l.contains("dropped 4 impossible hazards of round 1")));
}

/// The guest cuts each *packet* to MAX_HAZARDS, but no packet can hold that
/// many (the shortest hazard is about 50 bytes), so the cut never acts; and
/// a round is not counted across its packets. A bad host can put more than
/// MAX_HAZARDS in one round by splitting it (bounded only by the queue's 64
/// batches). This test pins today's behaviour: if coop-net starts cutting a
/// round across its parts, flip the last assertion.
#[test]
fn a_round_split_by_a_bad_host_is_cut_to_the_most() {
    let short = |id: u16| Hazard { id, kind: hazard::FIRE, pos: [0.0; 3], scale: 0.0, ..Hazard::default() };
    let most: Vec<Hazard> = (1..=MAX_HAZARDS as u16).map(short).collect();
    assert!(encode(&Msg::Hazards { round: 0, hazards: most }).len() > MAX_PACKET, "MAX_HAZARDS of the shortest hazards do not fit one packet");
    let h = RawHost::new();
    for part in 0..3u16 {
        h.send(&Msg::Hazards { round: 2, hazards: (1..=16).map(|i| short(part * 16 + i)).collect() });
    }
    h.settle();
    let n: usize = h.guest.take_hazards().iter().filter(|(r, _)| *r == 2).map(|(_, b)| b.len()).sum();
    assert_eq!(n, MAX_HAZARDS, "a round keeps at most {MAX_HAZARDS} across its packets, not {n}");
}

#[test]
fn a_repeated_door_packet_adds_nothing_and_doors_are_told_apart_by_model_and_place() {
    let h = RawHost::new();
    let a = Door { model: 0xd00d, pos: [1.0, 2.0, 3.0], state: door::OPEN, open: 1.0 };
    // Same model elsewhere: another door.
    let b = Door { pos: [1.0, 2.0, 4.0], ..a.clone() };
    // Same door, said otherwise in the same round: the first word counts.
    let a_shut = Door { state: door::LOCKED, open: 0.0, ..a.clone() };
    h.send(&Msg::Doors { round: 3, doors: vec![a.clone()] });
    h.send(&Msg::Doors { round: 3, doors: vec![a.clone()] });
    h.send(&Msg::Doors { round: 3, doors: vec![a_shut, b.clone()] });
    h.send(&Msg::Doors { round: 3, doors: vec![Door { model: 0, ..a.clone() }, Door { state: 4, ..a.clone() }, Door { open: 1.5, ..a.clone() }] });
    h.settle();
    assert_eq!(h.guest.take_doors(), vec![(3, vec![a]), (3, vec![b])]);
    assert!(h.guest.trace().iter().any(|l| l.contains("dropped 3 impossible doors of round 3")));
}

#[test]
fn a_guest_ignores_asks_from_its_host() {
    let h = RawHost::new();
    h.send(&Msg::BoomAsk { id: 1, boom: Boom { pos: [0.0; 3], kind: 0, scale: 1.0 } });
    h.send(&Msg::HazardAsk { id: 2, hazard: fire(1, [0.0; 3]) });
    h.settle();
    assert!(h.guest.events().is_empty());
    let trace = h.guest.trace();
    assert!(trace.iter().any(|l| l.contains("ignored a boom ask from the host")), "{trace:?}");
    assert!(trace.iter().any(|l| l.contains("ignored a hazard ask from the host")), "{trace:?}");
}

/// What the guest's queue makes of a round's parts that come after the
/// round's first part was taken: it can no longer tell them from a new
/// round, so a repeat comes out again, and a part whose hazards were all
/// impossible comes out as an empty batch. Consumers must merge a round's
/// batches by id, and must not read an empty batch as "none now" when the
/// same round already gave hazards.
#[test]
fn parts_after_a_take_are_new_batches() {
    let h = RawHost::new();
    let part = Msg::Hazards { round: 10, hazards: vec![fire(1, [1.0, 0.0, 0.0])] };
    h.send(&part);
    h.settle();
    assert_eq!(h.guest.take_hazards(), vec![(10, vec![fire(1, [1.0, 0.0, 0.0])])]);
    // A late copy of the same packet: given again.
    h.send(&part);
    // A second part of round 10 with only an impossible hazard: an empty batch.
    h.send(&Msg::Hazards { round: 10, hazards: vec![Hazard { id: 0, ..fire(2, [0.0; 3]) }] });
    h.settle();
    assert_eq!(h.guest.take_hazards(), vec![(10, vec![fire(1, [1.0, 0.0, 0.0])])], "the late copy comes again; the impossible-only part, seen with round 10 queued, adds nothing");
    h.send(&Msg::Hazards { round: 10, hazards: vec![Hazard { id: 0, ..fire(2, [0.0; 3]) }] });
    h.settle();
    assert_eq!(h.guest.take_hazards(), vec![(10, vec![])], "with nothing of round 10 queued, an impossible-only part reads as an empty round");
}

/// A raw guest, to send the host what a real guest's API never would.
fn raw_guest(host: &Session) -> UdpSocket {
    let raw = UdpSocket::bind("127.0.0.1:0").unwrap();
    let hello = encode(&Msg::Hello { protocol: PROTOCOL, name: "Gus".into(), role: Some(Role::Lucia), code: String::new(), version: "test".into() });
    raw.send_to(&hello, at(host.port())).unwrap();
    assert!(until(|| host.view().status == Status::Connected));
    host.events();
    raw
}

#[test]
fn a_host_takes_each_ask_once_drops_impossible_ones_and_ignores_rounds_from_its_guest() {
    let host = Session::host_with(0, me("Hana", Role::Jason), quick()).unwrap();
    let raw = raw_guest(&host);
    let to = at(host.port());
    let boom = Boom { pos: [5.0, 6.0, 7.0], kind: 0, scale: 1.0 };
    let send = |m: &Msg| {
        raw.send_to(&encode(m), to).unwrap();
    };
    for _ in 0..5 {
        send(&Msg::BoomAsk { id: 40, boom: boom.clone() });
    }
    send(&Msg::BoomAsk { id: 41, boom: Boom { kind: -2, ..boom.clone() } });
    send(&Msg::HazardAsk { id: 42, hazard: long_hazard(1) });
    send(&Msg::HazardAsk { id: 43, hazard: Hazard { id: 0, ..fire(1, [0.0; 3]) } });
    send(&Msg::HazardAsk { id: 44, hazard: fire(9, [1.0, 1.0, 1.0]) });
    send(&Msg::HazardAsk { id: 44, hazard: fire(9, [1.0, 1.0, 1.0]) });
    // A boom ask and a hazard ask with the same id are different kinds: both count.
    send(&Msg::HazardAsk { id: 40, hazard: fire(10, [2.0, 2.0, 2.0]) });
    send(&Msg::Hazards { round: 1, hazards: vec![fire(1, [0.0; 3])] });
    send(&Msg::Doors { round: 1, doors: vec![long_door(1)] });
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(host.events(), vec![Event::BoomAsked(boom), Event::HazardAsked(fire(9, [1.0, 1.0, 1.0])), Event::HazardAsked(fire(10, [2.0, 2.0, 2.0]))]);
    assert!(host.take_hazards().is_empty() && host.take_doors().is_empty(), "a host takes no rounds from its guest");
    let trace = host.trace();
    assert!(trace.iter().filter(|l| l.contains("dropped an impossible")).count() >= 3, "{trace:?}");
}
