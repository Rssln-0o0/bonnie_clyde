//! Two ends of the link on this machine, talking over loopback UDP.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use coop_net::{Drive, Event, Me, Msg, PROTOCOL, PlayerState, Role, Rules, Session, Status, Timing, WorldState, decode, encode};

fn me(name: &str, role: Role, code: &str) -> Me {
    Me { name: name.into(), role: Some(role), code: code.into(), version: "test".into() }
}

fn quick() -> Timing {
    Timing {
        peer_timeout: Duration::from_millis(600),
        give_up: Duration::from_millis(800),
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

/// A guest that joins and then never sends again, as a crashed game.
fn crashed_guest(port: u16) -> std::net::UdpSocket {
    let raw = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    raw.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    let hello = encode(&Msg::Hello { protocol: PROTOCOL, name: "Gus".into(), role: Some(Role::Lucia), code: String::new(), version: "test".into() });
    raw.send_to(&hello, at(port)).unwrap();
    raw
}

fn pair(code_host: &str, code_guest: &str) -> (Session, Session) {
    let host = Session::host_with(0, me("Hana", Role::Jason, code_host), quick()).unwrap();
    let guest = Session::join_with(at(host.port()), me("Gus", Role::Lucia, code_guest), quick()).unwrap();
    (host, guest)
}

#[test]
fn a_guest_joins_and_both_sides_know_each_other() {
    let (host, guest) = pair("abc", "abc");
    assert!(until(|| host.view().status == Status::Connected && guest.view().status == Status::Connected));
    let (view, events) = host.view_and_events();
    let h = view.partner.unwrap();
    let g = guest.view().partner.unwrap();
    assert_eq!((h.name.as_str(), h.role), ("Gus", Some(Role::Lucia)));
    assert_eq!((g.name.as_str(), g.role), ("Hana", Some(Role::Jason)));
    let joined = Event::Joined { name: "Gus".into(), role: Some(Role::Lucia) };
    assert!(events.contains(&joined));
    assert!(!host.events().contains(&joined));
    assert!(guest.events().contains(&Event::Joined { name: "Hana".into(), role: Some(Role::Jason) }));
    assert!(!guest.stats().recovering);
    assert_eq!(guest.stats().recoveries, 0);
}

#[test]
fn states_go_both_ways_and_the_world_only_from_the_host() {
    let (host, guest) = pair("", "");
    assert!(until(|| host.view().status == Status::Connected && guest.view().status == Status::Connected));
    let walking = PlayerState { pos: [10.0, 20.0, 30.0], heading: 45.0, model: 0x6b13_b6b4_3f95_9856, ..Default::default() };
    guest.send_state(&walking);
    assert!(until(|| host.view().partner.and_then(|p| p.state) == Some(walking.clone())));
    let driving = PlayerState { pos: [1.0, 2.0, 3.0], model: 0xfbf1_dae4_1545_b75d, ..Default::default() };
    host.send_state(&driving);
    assert!(until(
        || guest.view().partner.and_then(|p| p.state) == Some(driving.clone())
    ));

    let rules = Rules {
        friendly_fire: true,
        share_money: true,
        ..Rules::default()
    };
    let noon = WorldState {
        hour: 12,
        minute: 0,
        second: 0,
        weather: Some((1, 2, 0.25)),
        rules,
        ..WorldState::default()
    };
    assert!(guest.view().partner.unwrap().world_age.is_none());
    host.send_world(&noon);
    assert!(until(
        || guest.view().partner.and_then(|p| p.world) == Some(noon)
    ));
    let first_age = guest.view().partner.unwrap().world_age.unwrap();
    guest.send_world(&WorldState {
        hour: 3,
        minute: 0,
        second: 0,
        weather: None,
        rules: Rules::default(),
        ..WorldState::default()
    });
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(host.view().partner.unwrap().world, None);
    assert!(host.view().partner.unwrap().world_age.is_none());
    assert!(guest.view().partner.unwrap().world_age.unwrap() >= first_age);
}

#[test]
fn sites_flow_both_ways_and_reject_invalid_changes() {
    let (host, guest) = pair("", "");
    assert!(until(|| host.view().status == Status::Connected && guest.view().status == Status::Connected));
    let broken = coop_net::Site { model: 123, pos: [1.0; 3], flags: coop_net::Site::BROKEN };
    let empty = coop_net::Site { flags: coop_net::Site::EMPTY, ..broken };
    assert!(!host.send_site(coop_net::Site { model: 0, ..broken }));
    assert!(!guest.send_site(coop_net::Site { flags: 4, ..empty }));
    assert!(guest.send_site(broken));
    assert!(host.send_site(empty));
    assert!(until(|| host.events().contains(&Event::Site(broken))));
    assert!(until(|| guest.events().contains(&Event::Site(empty))));
}

#[test]
fn npc_hits_are_host_only_and_arrive_once() {
    let (host, guest) = pair("", "");
    assert!(until(|| host.view().status == Status::Connected && guest.view().status == Status::Connected));
    assert!(!guest.send_npc_hit(4, 10, 23));
    assert!(!host.send_npc_hit(0, 10, 23));
    assert!(!host.send_npc_hit(4, -1, 23));
    assert!(host.send_npc_hit(4, 10, 23));
    let mut hits = Vec::new();
    assert!(until(|| {
        hits.extend(guest.events().into_iter().filter(|e| matches!(e, Event::NpcHit { .. })));
        !hits.is_empty()
    }));
    std::thread::sleep(Duration::from_millis(100));
    hits.extend(guest.events().into_iter().filter(|e| matches!(e, Event::NpcHit { .. })));
    assert_eq!(hits, vec![Event::NpcHit { attacker: 4, amount: 10, snapshot: 23 }]);
}

#[test]
fn hits_revives_and_payouts_arrive_once_each() {
    let (host, guest) = pair("", "");
    assert!(until(|| host.view().status == Status::Connected && guest.view().status == Status::Connected));
    host.events();
    guest.events();
    assert!(guest.send_hit(30, 0x362c_337e));
    assert!(guest.send_revive());
    assert!(host.send_payout(500));
    // Out of range: not sent.
    assert!(!host.send_payout(0));
    assert!(!host.send_payout(coop_net::MAX_PAYOUT + 1));
    let mut at_host = Vec::new();
    assert!(until(|| {
        at_host.extend(host.events());
        at_host.len() >= 2
    }));
    let mut at_guest = Vec::new();
    assert!(until(|| {
        at_guest.extend(guest.events());
        !at_guest.is_empty()
    }));
    // The extra copies arrive too, and are dropped.
    std::thread::sleep(Duration::from_millis(200));
    at_host.extend(host.events());
    at_guest.extend(guest.events());
    assert_eq!(at_host, vec![Event::Hit { amount: 30, weapon: 0x362c_337e }, Event::Revived]);
    assert_eq!(at_guest, vec![Event::Payout { amount: 500 }]);
}

#[test]
fn an_impossible_payout_from_a_bad_peer_is_dropped() {
    let host = Session::host_with(0, me("Hana", Role::Jason, ""), quick()).unwrap();
    let raw = crashed_guest(host.port());
    assert!(until(|| host.view().status == Status::Connected));
    host.events();
    raw.send_to(&encode(&Msg::NpcHit { id: 3, attacker: 4, amount: 10, snapshot: 23 }), at(host.port())).unwrap();
    raw.send_to(&encode(&Msg::Payout { id: 1, amount: -50 }), at(host.port())).unwrap();
    raw.send_to(&encode(&Msg::Hit { id: 2, amount: 1_000_000, weapon: 0 }), at(host.port())).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(host.events(), vec![]);
}

#[test]
fn code_mismatch_identifies_which_side_has_codes_off() {
    for (ours, theirs, reason) in [
        ("", "private-value", "host has codes off"),
        ("private-value", "", "host requires a code"),
    ] {
        let (host, guest) = pair(ours, theirs);
        assert!(until(|| matches!(guest.view().status, Status::Closed(_))));
        let Status::Closed(why) = guest.view().status else { unreachable!() };
        assert!(why.contains(reason), "{why}");
        assert!(!why.contains("private-value"));
        assert_eq!(host.view().status, Status::Waiting);
    }
}

#[test]
fn a_wrong_code_is_refused() {
    let (host, guest) = pair("right", "wrong");
    assert!(until(|| matches!(guest.view().status, Status::Closed(_))));
    let Status::Closed(why) = guest.view().status else { unreachable!() };
    assert!(why.contains("wrong session code"), "{why}");
    assert!(guest.events().iter().any(|e| matches!(e, Event::Failed(_))));
    assert_eq!(host.view().status, Status::Waiting);
}

#[test]
fn a_third_player_is_refused() {
    let (host, guest) = pair("", "");
    assert!(until(|| guest.view().status == Status::Connected));
    let third = Session::join_with(at(host.port()), me("Tia", Role::Lucia, ""), quick()).unwrap();
    assert!(until(|| matches!(third.view().status, Status::Closed(_))));
    let Status::Closed(why) = third.view().status else { unreachable!() };
    assert!(why.contains("two players"), "{why}");
    assert_eq!(host.view().partner.unwrap().name, "Gus");
}

#[test]
fn leaving_is_heard_at_once() {
    let (host, mut guest) = pair("", "");
    assert!(until(|| host.view().status == Status::Connected));
    host.events();
    guest.close();
    assert!(until(|| host.view().status == Status::Waiting));
    assert!(host.events().contains(&Event::Left { name: "Gus".into(), reason: "left the session".into() }));
}

#[test]
fn a_guest_leaving_before_its_welcome_arrives_is_still_heard() {
    let host = Session::host_with(0, me("Hana", Role::Jason, ""), quick()).unwrap();
    let mut guest = Session::join_with(at(host.port()), me("Gus", Role::Lucia, ""), quick()).unwrap();
    // Leave the moment the host has the hello, without waiting for the welcome.
    assert!(until(|| host.view().status == Status::Connected));
    guest.close();
    assert!(until(|| host.view().status == Status::Waiting));
    // Well inside the 600 ms time-out: it was the goodbye, not silence.
    assert!(host.events().iter().any(|e| matches!(e, Event::Left { reason, .. } if reason == "left the session")));
}

#[test]
fn the_host_ending_closes_the_guest() {
    let (mut host, guest) = pair("", "");
    assert!(until(|| guest.view().status == Status::Connected));
    host.close();
    assert!(until(|| matches!(guest.view().status, Status::Closed(_))));
}

#[test]
fn a_silent_guest_times_out_and_the_seat_frees_up() {
    let host = Session::host_with(0, me("Hana", Role::Jason, ""), quick()).unwrap();
    // This guest joins and then says nothing more, not even to answer pings,
    // as if its game froze.
    let _frozen = crashed_guest(host.port());
    assert!(until(|| host.view().status == Status::Connected));
    assert!(until(|| host.view().status == Status::Waiting));
    assert!(host.events().iter().any(|e| matches!(e, Event::Left { reason, .. } if reason == "connection lost")));
    assert!(host.trace().iter().any(|l| l.contains("connection lost")));
}

#[test]
fn a_guest_with_no_host_gives_up() {
    // Keep a silent socket bound so a concurrent test cannot answer this guest.
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let guest = Session::join_with(at(port), me("Gus", Role::Lucia, ""), quick()).unwrap();
    assert_eq!(guest.view().status, Status::Connecting);
    assert!(until(|| matches!(guest.view().status, Status::Closed(_))));
    assert!(guest.events().iter().any(|e| matches!(e, Event::Failed(why) if why.contains("no answer"))));
}

#[test]
fn a_guest_whose_game_restarted_can_come_back_from_a_new_port() {
    let host = Session::host_with(0, me("Hana", Role::Jason, ""), quick()).unwrap();
    // The first game goes quiet after joining, as a crashed one does.
    let old = crashed_guest(host.port());
    assert!(until(|| host.view().status == Status::Connected));
    let old_port = host.view().partner.unwrap().addr.port();
    std::thread::sleep(Duration::from_millis(350));
    let again = Session::join_with(at(host.port()), me("Gus", Role::Lucia, ""), quick()).unwrap();
    assert!(until(|| again.view().status == Status::Connected));
    assert_ne!(host.view().partner.unwrap().addr.port(), old_port);
    assert!(host.events().iter().any(|e| matches!(e, Event::Left { reason, .. } if reason == "reconnected")));
    assert_eq!(host.stats().peer_restarts + host.stats().timeouts, 1);
    assert_eq!(host.stats().recoveries, 1);
    drop(old);
}

#[test]
fn a_live_guest_cannot_be_pushed_out_by_another_address() {
    let (host, guest) = pair("", "");
    assert!(until(|| host.view().status == Status::Connected));
    let intruder = Session::join_with(at(host.port()), me("Gus", Role::Lucia, ""), quick()).unwrap();
    assert!(until(|| matches!(intruder.view().status, Status::Closed(_))));
    assert_eq!(host.view().partner.unwrap().addr.port(), guest.port());
}

#[test]
fn a_role_change_reaches_the_other_side() {
    let (host, guest) = pair("", "");
    // A guest sends states only once it has the host's welcome.
    assert!(until(|| host.view().status == Status::Connected && guest.view().status == Status::Connected));
    host.events();
    guest.set_role(Some(Role::Jason));
    guest.send_state(&PlayerState::default());
    assert!(until(|| host.view().partner.unwrap().role == Some(Role::Jason)));
    assert!(host.events().contains(&Event::RoleChanged { name: "Gus".into(), role: Some(Role::Jason) }));
}

#[test]
fn both_sides_name_the_same_session_and_measure_the_round_trip() {
    let (host, guest) = pair("", "");
    assert!(until(|| guest.view().status == Status::Connected));
    let id = host.stats().session_id;
    assert!(id.is_some());
    assert_eq!(guest.stats().session_id, id);
    // Pings every 100 ms: both sides soon have a round trip and an offset.
    assert!(until(|| host.stats().rtt_last_ms.is_some() && guest.stats().rtt_last_ms.is_some()));
    for st in [host.stats(), guest.stats()] {
        assert!(st.rtt_last_ms.unwrap() < 500.0, "{st:?}");
        // One machine, one clock: the offset is about nothing.
        assert!(st.clock_offset_ms.unwrap().abs() < 50, "{st:?}");
        assert!(st.sent > 0 && st.received > 0 && st.sent_bytes > 0);
    }
    assert!(host.trace().iter().any(|l| l.contains("joined from")));
    assert!(guest.trace().iter().any(|l| l.contains("welcomed by Hana")));
}

#[test]
fn a_mark_reaches_the_other_side_once() {
    let (host, guest) = pair("", "");
    assert!(until(|| host.view().status == Status::Connected && guest.view().status == Status::Connected));
    host.events();
    assert!(guest.send_mark(7, "  the stand-in is floating\n "));
    let mut marks = Vec::new();
    assert!(until(|| {
        marks.extend(host.events().into_iter().filter(|e| matches!(e, Event::Mark { .. })));
        !marks.is_empty()
    }));
    // The second copy, sent for safety, must not count again.
    std::thread::sleep(Duration::from_millis(200));
    marks.extend(host.events().into_iter().filter(|e| matches!(e, Event::Mark { .. })));
    assert_eq!(marks, vec![Event::Mark { name: "Gus".into(), id: 7, note: "the stand-in is floating".into() }]);
}

#[test]
fn a_mark_with_nobody_there_is_not_sent() {
    let host = Session::host_with(0, me("Hana", Role::Jason, ""), quick()).unwrap();
    assert!(!host.send_mark(1, "alone"));
}

#[test]
fn lost_late_and_impossible_states_are_counted() {
    let host = Session::host_with(0, me("Hana", Role::Jason, ""), quick()).unwrap();
    // A hand-made guest, to send states out of order.
    let raw = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    raw.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    let to = at(host.port());
    let send = |m: &Msg| {
        raw.send_to(&encode(m), to).unwrap();
    };
    send(&Msg::Hello { protocol: PROTOCOL, name: "Raw".into(), role: None, code: String::new(), version: "test".into() });
    let mut buf = [0u8; 2048];
    let (n, _) = raw.recv_from(&mut buf).unwrap();
    assert!(matches!(decode(&buf[..n]), Some(Msg::Welcome { .. })));
    // Windows can deliver the first datagrams of a new flow twice (seen on
    // loopback on the dev PC), so the counts below allow for repeats.
    let state = |seq| Msg::State { seq, role: None, state: PlayerState::default() };
    send(&state(1));
    send(&state(5)); // 2, 3 and 4 lost
    send(&state(3)); // late
    send(&Msg::State { seq: 6, role: None, state: PlayerState { pos: [1e9, 0.0, 0.0], ..Default::default() } });
    raw.send_to(b"not json", to).unwrap();
    assert!(until(|| {
        let st = host.stats();
        st.states == 2 && st.states_missed == 3 && st.states_late >= 1 && st.states_insane >= 1 && st.bad >= 1
    }), "{:?}", host.stats());
    assert_eq!(host.view().partner.unwrap().state_seq, Some(5));
    let trace = host.trace();
    assert!(trace.iter().any(|l| l.contains("bad datagram")), "{trace:?}");
    assert!(trace.iter().any(|l| l.contains("impossible state")), "{trace:?}");
}

#[test]
fn refusals_say_why_in_the_trace() {
    let (host, guest) = pair("right", "wrong");
    assert!(until(|| matches!(guest.view().status, Status::Closed(_))));
    assert!(host.stats().refused >= 1);
    assert!(host.trace().iter().any(|l| l.contains("refused") && l.contains("wrong session code")));
    assert!(guest.trace().iter().any(|l| l.contains("refused by the host")));
}

/// Polls both ends (as two games' frames would) until `ok`, up to 3 s.
fn until_polled(ends: &[&Session], mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end {
        ends.iter().for_each(|s| s.poll());
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

#[test]
fn polled_ends_need_no_threads() {
    let host = Session::host_on(0, me("Hana", Role::Jason, "c"), quick(), Drive::Polled).unwrap();
    let mut guest = Session::join_on(at(host.port()), me("Gus", Role::Lucia, "c"), quick(), Drive::Polled).unwrap();
    // Unpolled, nothing happens.
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(host.view().status, Status::Waiting);
    assert!(until_polled(&[&host, &guest], || host.view().status == Status::Connected && guest.view().status == Status::Connected));
    let walking = PlayerState { pos: [1.0, 2.0, 3.0], ..Default::default() };
    guest.send_state(&walking);
    assert!(until_polled(&[&host, &guest], || host.view().partner.and_then(|p| p.state) == Some(walking.clone())));
    assert!(until_polled(&[&host, &guest], || host.stats().rtt_last_ms.is_some() && guest.stats().clock_offset_ms.is_some()));
    assert!(guest.send_mark(1, "polled"));
    let mut got = false;
    assert!(until_polled(&[&host, &guest], || {
        got |= host.events().iter().any(|e| matches!(e, Event::Mark { id: 1, .. }));
        got
    }));
    guest.close();
    assert!(until_polled(&[&host], || host.view().status == Status::Waiting));
}

#[test]
fn a_polled_host_still_times_out_a_silent_guest() {
    let host = Session::host_on(0, me("Hana", Role::Jason, ""), quick(), Drive::Polled).unwrap();
    let _frozen = crashed_guest(host.port());
    assert!(until_polled(&[&host], || host.view().status == Status::Connected));
    assert!(until_polled(&[&host], || host.view().status == Status::Waiting));
}

#[test]
fn a_punching_host_punches_the_guest_address_while_waiting() {
    let raw = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    raw.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    let peer = raw.local_addr().unwrap();
    let host = Session::host_punch(0, me("Hana", Role::Jason, ""), quick(), Drive::Thread, peer).unwrap();
    let mut buf = [0u8; 2048];
    let (n, from) = raw.recv_from(&mut buf).unwrap();
    assert_eq!(decode(&buf[..n]), Some(Msg::Punch));
    assert_eq!(from.port(), host.port());
    // A punch arriving is taken quietly, whoever sends it.
    raw.send_to(&encode(&Msg::Punch), at(host.port())).unwrap();
    assert!(until(|| host.stats().received >= 1));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(host.stats().foreign, 0);
    let trace = host.trace();
    assert!(trace.iter().any(|l| l.contains("punching towards")), "{trace:?}");
    assert!(trace.iter().any(|l| l.contains("punch from")), "{trace:?}");
    assert_eq!(host.view().status, Status::Waiting);
}

#[test]
fn a_punched_host_and_a_guest_on_a_fixed_port_connect() {
    let reserved = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let port = reserved.local_addr().unwrap().port();
    let host = Session::host_punch(0, me("Hana", Role::Jason, ""), quick(), Drive::Thread, at(port)).unwrap();
    // Let a few punches go out first, as they would before the guest starts.
    std::thread::sleep(Duration::from_millis(120));
    drop(reserved);
    let guest = Session::join_punch(at(host.port()), port, me("Gus", Role::Lucia, ""), quick(), Drive::Thread).unwrap();
    assert_eq!(guest.port(), port);
    assert_eq!(guest.stats().requested_port, Some(port));
    assert!(until(|| host.view().status == Status::Connected && guest.view().status == Status::Connected));
    assert_eq!(host.view().partner.unwrap().addr.port(), port);
    // The host keeps punching for a while after the join: the guest takes
    // those quietly too.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(guest.stats().foreign, 0);
    let trace = guest.trace();
    assert!(trace.iter().any(|l| l.contains(&format!("bound port {port}"))), "{trace:?}");
    assert!(!trace.iter().any(|l| l.contains("ignored a punch")), "{trace:?}");
}

#[test]
fn a_guest_whose_port_is_busy_joins_from_another() {
    let host = Session::host_with(0, me("Hana", Role::Jason, ""), quick()).unwrap();
    let taken = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let guest = Session::join_punch(at(host.port()), port, me("Gus", Role::Lucia, ""), quick(), Drive::Thread).unwrap();
    assert_ne!(guest.port(), port);
    assert_eq!(guest.stats().requested_port, Some(port));
    assert!(until(|| guest.view().status == Status::Connected));
    let trace = guest.trace();
    assert!(trace.iter().any(|l| l.contains("is busy")), "{trace:?}");
    drop(taken);
}

#[test]
fn a_guest_that_lost_its_host_keeps_asking_and_gets_back_in() {
    let host = Session::host_on(0, me("Hana", Role::Jason, ""), quick(), Drive::Polled).unwrap();
    let guest = Session::join_with(at(host.port()), me("Gus", Role::Lucia, ""), quick()).unwrap();
    assert!(until_polled(&[&host], || host.view().status == Status::Connected && guest.view().status == Status::Connected));
    guest.events();
    // The host's game stops answering (a long hitch): the guest loses it.
    assert!(until(|| guest.view().status == Status::Connecting));
    assert!(guest.events().contains(&Event::Left { name: "Hana".into(), reason: "connection lost".into() }));
    // Past the first-try limit (give_up, 800 ms): a guest that was in keeps
    // trying for reconnect_for.
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(guest.view().status, Status::Connecting);
    assert!(guest.stats().recovering);
    assert_eq!(guest.stats().timeouts, 1);
    // The host is back: the guest is let in again, as an ordinary join.
    assert!(until_polled(&[&host], || guest.view().status == Status::Connected));
    assert!(guest.events().contains(&Event::Joined { name: "Hana".into(), role: Some(Role::Jason) }));
    assert!(!guest.stats().recovering);
    assert_eq!(guest.stats().recoveries, 1);
    assert!(guest.stats().last_rejoin.is_some());
}

#[test]
fn a_guest_that_lost_its_host_gives_up_after_reconnect_for() {
    let host = Session::host_on(0, me("Hana", Role::Jason, ""), quick(), Drive::Polled).unwrap();
    let timing = Timing { reconnect_for: Duration::from_millis(300), ..quick() };
    let guest = Session::join_with(at(host.port()), me("Gus", Role::Lucia, ""), timing).unwrap();
    assert!(until_polled(&[&host], || guest.view().status == Status::Connected));
    assert!(until(|| matches!(guest.view().status, Status::Closed(_))));
    assert!(guest.events().iter().any(|e| matches!(e, Event::Failed(why) if why.contains("did not take this end back"))));
    assert!(!guest.stats().recovering);
}

#[test]
fn a_host_takes_its_guest_back_from_a_new_port_after_losing_it() {
    let host = Session::host_with(0, me("Hana", Role::Jason, ""), quick()).unwrap();
    let old = crashed_guest(host.port());
    assert!(until(|| host.view().status == Status::Connected));
    let old_port = host.view().partner.unwrap().addr.port();
    assert!(until(|| host.view().status == Status::Waiting));
    // The game restarted: same player, new port.
    let again = Session::join_with(at(host.port()), me("Gus", Role::Lucia, ""), quick()).unwrap();
    assert!(until(|| again.view().status == Status::Connected && host.view().status == Status::Connected));
    assert_ne!(host.view().partner.unwrap().addr.port(), old_port);
    let joins = host.events().iter().filter(|e| matches!(e, Event::Joined { .. })).count();
    assert_eq!(joins, 2);
    drop(old);
}

#[test]
fn an_older_build_is_told_both_versions() {
    let host = Session::host_with(0, Me { version: "0.1.0+123".into(), ..me("Hana", Role::Jason, "") }, quick()).unwrap();
    let raw = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    raw.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    raw.send_to(br#"{"t":"hello","protocol":3,"name":"Old","role":null,"code":""}"#, at(host.port())).unwrap();
    let mut buf = [0u8; 2048];
    let (n, _) = raw.recv_from(&mut buf).unwrap();
    let Some(Msg::Reject { reason }) = decode(&buf[..n]) else { panic!("no reject") };
    assert_eq!(reason, format!("the host runs Bonnie & Clyde 0.1.0+123 (protocol {PROTOCOL}), you run an older build (protocol 3): use the same version"));
}

#[test]
fn v11_rejects_v10_before_gameplay() {
    assert_eq!(PROTOCOL, 11);
    let host = Session::host_with(0, me("Host", Role::Jason, ""), quick()).unwrap();
    let raw = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    raw.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    raw.send_to(
        &encode(&Msg::Hello {
            protocol: 10,
            name: "Old".into(),
            role: None,
            code: String::new(),
            version: "0.3.0".into(),
        }),
        at(host.port()),
    )
    .unwrap();
    let mut buf = [0; 2048];
    let (n, _) = raw.recv_from(&mut buf).unwrap();
    assert!(
        matches!(decode(&buf[..n]),Some(Msg::Reject{reason}) if reason.contains("protocol 10") && reason.contains("protocol 11"))
    );
    assert!(host.view().partner.is_none());
}

#[test]
fn reconnect_retires_previous_combat_namespace() {
    let (host, guest) = connected();
    let first = guest.stats().session_id.unwrap();
    drop(guest);
    assert!(until(|| host.view().status == Status::Waiting));
    let second = Session::join_with(at(host.port()), me("Guest", Role::Lucia, ""), quick()).unwrap();
    assert!(until(|| second.view().status == Status::Connected));
    assert_ne!(second.stats().session_id.unwrap(), first);
    assert_eq!(host.stats().session_id, second.stats().session_id);
}

#[test]
fn combat_envelope_survives_udp_and_three_sends_deliver_once() {
    use coop_net::combat::{Combat, Contact, Trace};
    let (host, guest) = connected();
    let fire = Combat {
        wall: coop_net::wall_ms(),
        snapshot: 10,
        contact: Contact::Player {
            amount: 5,
            weapon: 1,
            trace: Trace::Ray { origin: [0.; 3], aim: [0., 1., 0.], quiet: true },
        },
    };
    let npc = Combat { wall: coop_net::wall_ms(), snapshot: 9, contact: Contact::Npc { attacker: 1, amount: 3 } };
    assert!(!guest.send_combat(npc.clone()));
    assert!(host.send_combat(npc.clone()));
    assert!(guest.send_combat(fire.clone()));
    assert!(until(|| host.stats().repeated_combat == 2 && guest.stats().repeated_combat == 2));
    for (receiver, expected) in [(&host, fire), (&guest, npc)] {
        let events = receiver.view_and_events().1;
        assert!(matches!(events.as_slice(),[Event::Combat{data,..}] if *data==expected));
    }
}

fn connected() -> (Session, Session) {
    let (host, guest) = pair("", "");
    assert!(until(
        || host.view().status == Status::Connected && guest.view().status == Status::Connected
    ));
    host.events();
    guest.events();
    (host, guest)
}

#[test]
fn guest_unlock_is_a_proposal_and_only_host_sends_the_result() {
    let (host, guest) = connected();
    let locked = coop_net::Door { model: 7, pos: [1., 2., 3.], state: coop_net::door::LOCKED, open: 0. };
    assert_eq!(guest.send_doors(1, std::slice::from_ref(&locked)), 0);
    assert_eq!(host.send_doors(4, std::slice::from_ref(&locked)), 1);
    assert!(until(|| guest.take_doors().iter().any(|(r, d)| *r == 4 && d == std::slice::from_ref(&locked))));
    guest.request_unlock(4, locked.clone());
    let open = coop_net::Door { state: 0, ..locked };
    assert!(until(|| host.take_doors().iter().any(|(r,d)| *r == 4 && d == std::slice::from_ref(&open))));
    assert_eq!(host.send_doors(5, std::slice::from_ref(&open)), 1);
    assert!(until(|| guest.take_doors().iter().any(|(r,d)| *r == 5 && d == std::slice::from_ref(&open))));
}

#[test]
fn worker_collects_motion_and_measures_rtt_without_game_frames() {
    let (mut host, guest) = connected();
    assert!(host.stats().threaded && guest.stats().threaded);
    let mut sent = Vec::new();
    for i in 1..=3 {
        let state = PlayerState { pos: [i as f32, 0., 0.], ..Default::default() };
        let seq = guest.send_state(&state).unwrap();
        assert!(until(|| host.view().partner.and_then(|p| p.state_seq) == Some(seq)));
        sent.push(seq);
    }
    assert!(until(|| host.stats().last_pong.is_some()));
    let (view, _, batch) = host.motion_frame();
    assert_eq!(batch.iter().map(|x| x.0).collect::<Vec<_>>(), sent);
    assert_eq!(view.partner.unwrap().state_seq, sent.last().copied());
    assert!(guest.stats().last_send_interval.is_some());
    assert!(host.stats().oldest_motion_age.is_some());
    assert!(host.motion_frame().2.is_empty());
    host.close();
    assert!(!host.stats().recovering);
}

#[test]
fn compatibility_follows_each_peer_and_updates_without_rejoining() {
    let (host, guest) = connected();
    let a = coop_net::Compatibility { runtime: Some((0x0304, 123)), world: true, ..Default::default() };
    let b = coop_net::Compatibility { air: true, ..Default::default() };
    host.set_compatibility(a);
    guest.set_compatibility(b);
    assert!(until(|| guest.view().partner.unwrap().compatibility == Some(a)
        && host.view().partner.unwrap().compatibility == Some(b)));
    guest.set_compatibility(a);
    assert!(until(|| host.view().partner.unwrap().compatibility == Some(a)));
    assert_eq!(host.stats().recoveries, 0);
}

#[test]
fn snapshot_requests_work_both_ways_without_changing_roster_authority() {
    let (host, guest) = connected();
    assert!(!host.request_refresh());
    assert!(!guest.request_snapshots(false, false));
    assert!(host.request_snapshots(true, false));
    assert!(guest.request_snapshots(false, true));
    assert!(until(|| host.events().contains(&Event::Snapshots { styles: false, world: true })));
    assert!(until(|| guest.events().contains(&Event::Snapshots { styles: true, world: false })));
}

#[test]
fn actions_do_not_create_missing_state_numbers() {
    let (host, guest) = connected();
    let state = PlayerState::default();
    let first = guest.send_state(&state).unwrap();
    assert!(until(|| host.view().partner.unwrap().state_seq == Some(first)));
    assert!(guest.request_refresh());
    assert!(guest.send_hit(1, 0));
    let second = guest.send_state(&state).unwrap();
    assert_eq!(second, first.wrapping_add(1));
    assert!(until(|| host.view().partner.unwrap().state_seq == Some(second)));
    assert_eq!(host.stats().states_missed, 0);
}

#[test]
fn intentional_leave_does_not_start_recovery() {
    let (host, mut guest) = connected();
    guest.close();
    assert!(until(|| host.view().status == Status::Waiting));
    assert!(!host.stats().recovering);
    assert_eq!(host.stats().recoveries, 0);
    assert_eq!(host.stats().timeouts, 0);
}

#[test]
fn a_round_of_many_entities_arrives_whole_and_only_from_the_host() {
    use coop_net::{Ent, ent};
    let (host, guest) = connected();
    let ents: Vec<Ent> = (1..=60u16)
        .map(|id| Ent {
            id,
            kind: if id % 3 == 0 { ent::VEHICLE } else { ent::PED },
            model: 0x1234_5678_9abc_def0,
            pos: [f32::from(id) * 1.5, -2000.25, 30.0],
            ..Ent::default()
        })
        .collect();
    let packets = host.send_ents(7, &ents);
    assert!(packets > 1, "60 entities take several packets");
    let mut got: Vec<Ent> = Vec::new();
    assert!(until(|| {
        for (round, batch) in guest.take_ents() {
            assert_eq!(round, 7);
            got.extend(batch);
        }
        got.len() >= ents.len()
    }));
    got.sort_by_key(|e| e.id);
    assert_eq!(got, ents);
    // A guest's entities are not taken by the host, and a guest cannot send any.
    assert_eq!(guest.send_ents(1, &ents), 0);
}

#[test]
fn impacts_and_save_messages_go_to_the_right_side_once() {
    use coop_net::SaveOffer;
    let (host, guest) = connected();
    assert!(guest.send_impact(9, 25, 1));
    assert!(guest.send_save_ask());
    assert!(!host.send_save_ask(), "only a guest asks");
    let offer = SaveOffer {
        id: 4,
        name: "SARC0015~f3ad35e1a05a7da0".into(),
        version: 2254,
        files: vec![("0".into(), 1000), ("blobs".into(), 4)],
        crc: 1,
        stamp: 2,
    };
    assert!(host.send_save_offer(&offer));
    let mut at_host = Vec::new();
    let mut at_guest = Vec::new();
    assert!(until(|| {
        at_host.extend(host.events());
        at_guest.extend(guest.events());
        at_host.len() >= 2 && !at_guest.is_empty()
    }));
    std::thread::sleep(Duration::from_millis(200));
    at_host.extend(host.events());
    at_guest.extend(guest.events());
    assert_eq!(
        at_host,
        vec![
            Event::Impact {
                ent: 9,
                amount: 25,
                weapon: 1
            },
            Event::SaveAsked
        ]
    );
    assert_eq!(at_guest, vec![Event::SaveOffered(offer)]);

    // The bytes: wanted by the guest, sent by the host, taken in order.
    guest.send_save_want(4, 0);
    assert!(until(|| host
        .events()
        .contains(&Event::SaveWanted { id: 4, at: 0 })));
    let bytes: Vec<u8> = (0..1000u32).map(|i| (i * 7) as u8).collect();
    for (i, part) in bytes.chunks(coop_net::SAVE_CHUNK).enumerate() {
        assert!(host.send_save_chunk(4, (i * coop_net::SAVE_CHUNK) as u32, part));
    }
    let mut got = vec![0u8; 1000];
    let mut have = 0;
    assert!(until(|| {
        for (id, at, part) in guest.take_save_chunks() {
            assert_eq!(id, 4);
            got[at as usize..at as usize + part.len()].copy_from_slice(&part);
            have += part.len();
        }
        have >= 1000
    }));
    assert_eq!(got, bytes);
    assert!(guest.send_save_done(4, true));
    assert!(until(|| host
        .events()
        .contains(&Event::SaveDone { id: 4, ok: true })));
}

#[test]
fn the_host_script_list_arrives_whole_across_parts() {
    let (host, guest) = connected();
    let hashes: Vec<u32> = (0..250).map(|i| 0x1000_0000 + i).collect();
    host.send_scripts(3, &hashes);
    assert!(until(|| guest
        .host_scripts()
        .is_some_and(|(r, h)| r == 3 && h == hashes)));
    host.send_scripts(4, &[]);
    assert!(until(|| guest
        .host_scripts()
        .is_some_and(|(r, h)| r == 4 && h.is_empty())));
}

#[test]
fn mission_starts_ends_and_blips_go_from_the_host_to_the_guest() {
    use coop_net::{MissionBlip, Outcome};
    let (host, guest) = connected();
    assert!(!guest.send_mission_start(1, "x", 0), "only a host starts missions");
    assert!(!guest.send_mission_blips(1, &[]));
    assert!(host.send_mission_start(0x1234_5678, "The Bank", 1_765_000_000_000));
    assert!(host.send_mission_end(0x1234_5678, Outcome::Failed, "the host was wasted"));
    let blips = [MissionBlip { ent: 3, sprite: 1 }, MissionBlip { ent: 0, sprite: 1 }, MissionBlip { ent: 9, sprite: 0 }];
    assert!(host.send_mission_blips(2, &blips));
    let mut at_guest = Vec::new();
    assert!(until(|| {
        at_guest.extend(guest.events());
        at_guest.len() >= 2 && guest.host_mission_blips().is_some()
    }));
    std::thread::sleep(Duration::from_millis(200));
    at_guest.extend(guest.events());
    assert_eq!(
        at_guest,
        vec![
            Event::MissionStarted { script: 0x1234_5678, name: "The Bank".into(), wall: 1_765_000_000_000 },
            Event::MissionEnded { script: 0x1234_5678, outcome: Outcome::Failed, reason: "the host was wasted".into() },
        ]
    );
    assert_eq!(guest.host_mission_blips(), Some((2, vec![blips[0], blips[2]])), "entity 0 is left out");
    assert!(host.send_mission_blips(3, &[]));
    assert!(until(|| guest.host_mission_blips() == Some((3, vec![]))));
    assert!(host.events().is_empty(), "the host hears nothing back");
}

#[test]
fn props_booms_and_collections_go_to_the_right_side_once() {
    use coop_net::{Boom, Prop, prop};
    let (host, guest) = connected();
    let props: Vec<Prop> = (1..=40u16)
        .map(|id| Prop {
            id,
            kind: if id % 4 == 0 { prop::PICKUP } else { prop::PROP },
            model: 0x1234_5678_9abc_def0,
            pos: [f32::from(id) * 1.5, -2000.25, 30.0],
            rot: [0.0, 0.0, 90.0],
            flags: 0,
            from: (id % 5 == 0).then_some([1.0, 2.0, 3.0]),
        })
        .collect();
    let packets = host.send_props(5, &props);
    assert!(packets > 1, "40 props take several packets");
    let mut got: Vec<Prop> = Vec::new();
    assert!(until(|| {
        for (round, batch) in guest.take_props() {
            assert_eq!(round, 5);
            got.extend(batch);
        }
        got.len() >= props.len()
    }));
    got.sort_by_key(|p| p.id);
    assert_eq!(got, props);
    assert_eq!(guest.send_props(1, &props), 0, "only a host sends props");
    // An empty round still arrives: nothing near the host now.
    assert_eq!(host.send_props(6, &[]), 1);
    assert!(until(|| guest.take_props().iter().any(|(r, b)| *r == 6 && b.is_empty())));

    let boom = Boom { pos: [10.0, 20.0, 5.0], kind: 2, scale: 1.0 };
    assert!(host.send_boom(&boom));
    assert!(!guest.send_boom(&boom), "only a host's explosions go");
    assert!(!host.send_boom(&Boom { scale: f32::NAN, ..boom.clone() }));
    assert!(guest.send_collect(4));
    assert!(!host.send_collect(4), "only a guest collects");
    assert!(!guest.send_collect(0));
    let mut at_host = Vec::new();
    let mut at_guest = Vec::new();
    assert!(until(|| {
        at_host.extend(host.events());
        at_guest.extend(guest.events());
        !at_host.is_empty() && !at_guest.is_empty()
    }));
    // Each is sent three times and taken once.
    std::thread::sleep(Duration::from_millis(200));
    at_host.extend(host.events());
    at_guest.extend(guest.events());
    assert_eq!(at_host, vec![Event::Collected { prop: 4 }]);
    assert_eq!(at_guest, vec![Event::Boom(boom)]);
}

#[test]
fn appearance_round_trips_once_both_ways_at_the_packet_limit() {
    let (host, guest) = pair("", "");
    assert!(until(|| host.view().status == Status::Connected && guest.view().status == Status::Connected));
    let mut keys = Vec::new();
    for i in 1..=64u8 {
        let mut key = [i; 12];
        key[11] = 255;
        keys.extend(key);
    }
    let parts: Vec<_> = (1..=192u32).flat_map(u32::to_le_bytes).collect();
    for (vehicle, bytes) in [(None, &keys), (Some(u32::MAX), &parts)] {
        let msg = Msg::Style { id: u32::MAX, model: u64::MAX, vehicle, data: coop_net::b64_encode(bytes) };
        assert!(encode(&msg).len() <= coop_net::MAX_PACKET);
        assert_eq!(decode(&encode(&msg)), Some(msg));
    }
    assert!(guest.send_style(99, None, &keys));
    assert!(host.send_style(42, Some(3), &parts));
    let mut got = Vec::new();
    assert!(until(|| {
        got.extend(host.events());
        got.extend(guest.events());
        got.iter().filter(|e| matches!(e, Event::Style { .. })).count() >= 2
    }));
    std::thread::sleep(Duration::from_millis(100));
    got.extend(host.events());
    got.extend(guest.events());
    assert_eq!(got.iter().filter(|e| matches!(e, Event::Style { .. })).count(), 2);
    assert!(got.iter().any(|e| matches!(e, Event::Style { model: 99, vehicle: None, bytes, .. } if bytes == &keys)));
    assert!(got.iter().any(|e| matches!(e, Event::Style { model: 42, vehicle: Some(3), bytes, .. } if bytes == &parts)));
    assert!(!guest.send_style(99, None, &[1; 12]));
    assert!(!host.send_style(42, Some(0), &parts));
    assert!(!host.send_style(42, Some(3), &[1; 772]));
    assert!(!host.send_style(42, Some(3), &[1; 8]));
    assert!(!host.send_style(42, Some(3), &[0; 4]));
    assert!(!host.send_style(42, Some(3), &[1; 3]));
}

#[test]
fn polled_punch_recovers_after_lost_hellos_on_a_custom_port() {
    let reserved = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let port = reserved.local_addr().unwrap().port();
    let guest = Session::join_punch(at(port), 0, me("Gus", Role::Lucia, "same"), quick(), Drive::Polled).unwrap();
    assert!(until_polled(&[&guest], || guest.stats().hello_attempts >= 3));
    drop(reserved);
    let host = Session::host_punch(port, me("Hana", Role::Jason, "same"), quick(), Drive::Polled, at(guest.port())).unwrap();
    assert!(until_polled(&[&host, &guest], || {
        guest.view().status == Status::Connected && host.view().status == Status::Connected
            && guest.stats().punch_received > 0 && host.stats().punch_received > 0
    }), "guest {:?} host {:?}", guest.trace(), host.trace());
    assert_eq!(host.view().partner.unwrap().addr.port(), guest.port());
    assert_eq!(guest.events().iter().filter(|e| matches!(e, Event::Joined { .. })).count(), 1);
}

#[test]
fn a_probe_does_not_authorize_a_peer_or_replace_the_configured_host() {
    let raw = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let stranger = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let guest = Session::join_punch(raw.local_addr().unwrap(), 0, me("G", Role::Lucia, "secret"), quick(), Drive::Polled).unwrap();
    let send = |sock: &std::net::UdpSocket, msg: Msg| sock.send_to(&encode(&msg), at(guest.port())).unwrap();
    send(&stranger, Msg::Punch);
    assert!(until_polled(&[&guest], || guest.stats().received > 0));
    assert_eq!(guest.stats().punch_received, 0);
    send(&raw, Msg::Punch);
    assert!(until_polled(&[&guest], || guest.stats().punch_received == 1));
    assert_eq!(guest.view().status, Status::Connecting);
    send(&raw, Msg::Welcome { name:"Host".into(), role:None, session:19, version:String::new() });
    assert!(until_polled(&[&guest], || guest.view().status == Status::Connected));
    send(&raw, Msg::Reject { reason: "old response".into() });
    assert!(until_polled(&[&guest], || guest.stats().received >= 4));
    assert_eq!(guest.view().status, Status::Connected);
}

#[test]
fn probes_without_a_welcome_have_a_distinct_timeout() {
    let raw = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let guest = Session::join_punch(raw.local_addr().unwrap(), 0, me("G", Role::Lucia, ""), quick(), Drive::Polled).unwrap();
    raw.send_to(&encode(&Msg::Punch), at(guest.port())).unwrap();
    assert!(until_polled(&[&guest], || matches!(guest.view().status, Status::Closed(_))));
    assert!(guest.events().iter().any(|e|matches!(e, Event::Failed(why) if why.contains("no welcome"))));
}

#[test]
fn oversized_datagram_does_not_close_the_host() {
    let host = Session::host_on(0, me("Host", Role::Jason, ""), quick(), Drive::Polled).unwrap();
    let raw = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    raw.send_to(&[0; 2048], at(host.port())).unwrap();
    assert!(until_polled(&[&host], || host.stats().bad > 0));
    let guest = Session::join_on(at(host.port()), me("Guest", Role::Lucia, ""), quick(), Drive::Polled).unwrap();
    assert!(until_polled(&[&host,&guest], || guest.view().status == Status::Connected));
}
