//! Real loopback sockets. A filtering proxy gives each client a separate UDP
//! mapping that only forwards replies from the coordinator.
use coop_net::{
    Drive, Me, Session, Status, Timing,
    assist::{Config, Coordinator},
};
use std::{
    net::{SocketAddr, UdpSocket},
    time::{Duration, Instant},
};
fn socket() -> UdpSocket {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    s.set_nonblocking(true).unwrap();
    s
}
fn me(name: &str) -> Me {
    Me {
        name: name.into(),
        role: None,
        version: "test".into(),
        code: "same".into(),
    }
}
fn drain(s: &UdpSocket, mut f: impl FnMut(SocketAddr, &[u8])) {
    let mut buf = [0; 1500];
    for _ in 0..100 {
        match s.recv_from(&mut buf) {
            Ok((n, from)) => f(from, &buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(e) => panic!("{e}"),
        }
    }
}
struct Filter {
    inside: UdpSocket,
    outside: UdpSocket,
    client: Option<SocketAddr>,
}
impl Filter {
    fn new() -> Self {
        Self {
            inside: socket(),
            outside: socket(),
            client: None,
        }
    }
    fn pump(&mut self, server: SocketAddr) {
        drain(&self.inside, |from, p| {
            self.client = Some(from);
            self.outside.send_to(p, server).unwrap();
        });
        drain(&self.outside, |from, p| {
            if from == server {
                self.inside.send_to(p, self.client.unwrap()).unwrap();
            }
        });
    }
}
fn run(filtered: bool, enabled: bool) {
    let sock = socket();
    let addr = sock.local_addr().unwrap();
    let mut server = Coordinator::new([7; 32], enabled);
    let mut filters = [Filter::new(), Filter::new()];
    let start = |host: bool, i: usize| {
        let config = Config {
            server: if filtered {
                filters[i].inside.local_addr().unwrap()
            } else {
                addr
            },
            key: [7; 32],
            relay: true,
        };
        let timing = Timing {
            give_up: Duration::from_secs(10),
            ping_every: Duration::from_millis(100),
            ..Timing::default()
        };
        Session::assisted(
            host,
            0,
            me(if host { "Host" } else { "Guest" }),
            timing,
            if host { Drive::Polled } else { Drive::Thread },
            config,
            &[],
        )
        .unwrap()
    };
    let host = start(true, 0);
    let guest = start(false, 1);
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut forwarded = 0;
    loop {
        host.poll();
        if filtered {
            for f in &mut filters {
                f.pump(addr)
            }
        }
        drain(&sock, |from, p| {
            if p.get(4) == Some(&2) {
                forwarded += 1
            }
            server.process(&sock, from, p).unwrap()
        });
        if host.stats().pongs > 0 && guest.stats().pongs > 0 {
            break;
        }
        if matches!(guest.view().status, Status::Closed(_)) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "{:?} {:?}",
            guest.stats(),
            host.stats()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    if filtered && !enabled {
        assert_eq!(forwarded, 0);
        assert!(matches!(guest.view().status,Status::Closed(why) if why.contains("Enable relay")));
        assert_eq!(host.view().status, Status::Waiting);
    } else {
        for s in [&host, &guest] {
            assert_eq!(s.view().status, Status::Connected);
            assert_eq!(
                s.stats().route,
                Some(if filtered { "Relay" } else { "Direct UDP" })
            );
            assert!(s.stats().pongs > 0);
        }
        assert_eq!(forwarded > 0, filtered);
    }
}
#[test]
fn assisted_prefers_direct() {
    run(false, true)
}
#[test]
fn restricted_pair_falls_back_to_relay() {
    run(true, true)
}
#[test]
fn no_relay_without_operator_consent() {
    run(true, false)
}
#[test]
fn stun_uses_live_port_and_rejects_wrong_transactions() {
    let a = socket();
    let b = socket();
    let host = Session::discover(
        0,
        me("Host"),
        Timing::default(),
        Drive::Polled,
        &[a.local_addr().unwrap(), b.local_addr().unwrap()],
    )
    .unwrap();
    host.poll();
    for (i, s) in [&a, &b].into_iter().enumerate() {
        let mut sent = false;
        drain(s, |from, request| {
            assert_eq!(from.port(), host.port());
            assert_eq!(request.len(), 20);
            let mut reply = request.to_vec();
            reply[0] = 1;
            reply[3] = 12;
            reply.extend([0, 32, 0, 8, 0, 1]);
            reply.extend(((4200 + i as u16) ^ 0x2112).to_be_bytes());
            reply.extend((0xcb007101u32 ^ 0x2112a442).to_be_bytes());
            reply[9] ^= 1;
            s.send_to(&reply, from).unwrap();
            host.poll();
            assert_eq!(host.stats().mapped.is_some(), i == 1);
            reply[9] ^= 1;
            s.send_to(&reply, from).unwrap();
            sent = true;
        });
        assert!(sent);
        host.poll();
    }
    assert_eq!(
        host.stats().mapped,
        Some("203.0.113.1:4200".parse().unwrap())
    );
    assert_eq!(host.stats().mapping, Some("Varies by destination"));
    assert_eq!(host.stats().bad, 0);
}

#[test]
fn restarted_guest_must_pass_code_again() {
    let socket = socket();
    let addr = socket.local_addr().unwrap();
    let mut server = Coordinator::new([9; 32], false);
    let start = |host: bool, me: Me| {
        Session::assisted(
            host,
            0,
            me,
            Timing::default(),
            Drive::Polled,
            Config {
                server: addr,
                key: [9; 32],
                relay: false,
            },
            &[],
        )
        .unwrap()
    };
    let host = start(true, me("H"));
    let original = start(false, me("G"));
    let mut pump = |guest: &Session| {
        let until = Instant::now() + Duration::from_secs(9);
        loop {
            host.poll();
            guest.poll();
            drain(&socket, |from, p| server.process(&socket, from, p).unwrap());
            if guest.view().status != Status::Connecting {
                break;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    pump(&original);
    assert_eq!(original.view().status, Status::Connected);
    // Simulate a process that vanished without sending Bye.
    let mut replacement = me("New");
    replacement.code = "other".into();
    let guest = start(false, replacement);
    pump(&guest);
    assert!(
        matches!(guest.view().status,Status::Closed(why) if why.contains("wrong session code"))
    );
    assert_eq!(host.stats().peer_restarts, 1);
    assert_eq!(host.view().status, Status::Waiting);
    assert!(host.view().partner.is_none());
}
#[test]
fn unpaired_guest_times_out_without_sending_game_hellos() {
    let server = socket();
    let mut service = Coordinator::new([8; 32], false);
    let guest = Session::assisted(
        false,
        0,
        me("G"),
        Timing {
            give_up: Duration::from_millis(300),
            ..Timing::default()
        },
        Drive::Polled,
        Config {
            server: server.local_addr().unwrap(),
            key: [1; 32],
            relay: true,
        },
        &[],
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        guest.poll();
        drain(&server, |from, p| {
            service.process(&server, from, p).unwrap()
        });
        if let Status::Closed(why) = guest.view().status {
            assert!(why.contains("Coordinator unavailable"));
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(guest.stats().hello_attempts, 0);
}

#[test]
fn mapping_change_mid_session_recovers_over_relay_without_rejoining() {
    let sock = socket();
    let addr = sock.local_addr().unwrap();
    let mapped = socket();
    let mut server = Coordinator::new([6; 32], true);
    let start = |host| {
        Session::assisted(
            host,
            0,
            me(if host { "H" } else { "G" }),
            Timing {
                peer_timeout: Duration::from_secs(25),
                ping_every: Duration::from_millis(150),
                ..Timing::default()
            },
            Drive::Polled,
            Config {
                server: addr,
                key: [6; 32],
                relay: true,
            },
            &[],
        )
        .unwrap()
    };
    let host = start(true);
    let guest = start(false);
    let mut changed = None;
    let end = Instant::now() + Duration::from_secs(24);
    loop {
        host.poll();
        guest.poll();
        drain(&sock, |from, p| {
            // The coordinator now sees a new guest port. This mapping accepts only its replies.
            let source = if changed.is_some() && from.port() == guest.port() {
                mapped.local_addr().unwrap()
            } else {
                from
            };
            server.process(&sock, source, p).unwrap();
        });
        drain(&mapped, |from, p| {
            if from == addr {
                sock.send_to(p, ("127.0.0.1", guest.port())).unwrap();
            }
        });
        let h = host.stats();
        let g = guest.stats();
        if changed.is_none() && g.pongs > 0 && h.pongs > 0 {
            assert_eq!(g.route, Some("Direct UDP"));
            changed = Some(g.session_id);
        }
        if let Some(id) = changed
            && g.route == Some("Relay")
            && h.route == Some("Relay")
            && g.rtt_last_ms.is_some()
            && guest.view().partner.unwrap().heard_ago < Duration::from_millis(400)
        {
            assert_eq!(g.session_id, id);
            assert_eq!(g.timeouts + h.timeouts, 0);
            assert!(h.route_changes >= 2);
            break;
        }
        assert!(Instant::now() < end, "{h:?} {g:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
