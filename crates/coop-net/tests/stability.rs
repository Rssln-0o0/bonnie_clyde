//! Offline P8 transport gate. Uses actual sockets and the same session API as the game.
//! Runtime callbacks, visuals, physical routes and save state require separate live checks.
use coop_net::{Drive, Event, Me, PlayerState, Role, Session, Status, Timing};
use std::{
    thread,
    time::{Duration, Instant},
};

fn identity(role: Role) -> Me {
    Me {
        name: "Offline".into(),
        role: Some(role),
        version: "test".into(),
        code: "P8".into(),
    }
}

#[track_caller]
fn wait(a: &Session, b: &Session, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        a.poll();
        b.poll();
        if ok() {
            return;
        }
        assert!(
            Instant::now() < until,
            "transport step stalled, accepted {:?}, missed {:?}, invalid {:?}, errors {:?}, latest {:?}",
            [a.stats().states, b.stats().states],
            [a.stats().states_missed, b.stats().states_missed],
            [a.stats().bad, b.stats().bad],
            [a.send_errors(), b.send_errors()],
            [
                a.view().partner.and_then(|p| p.state_seq),
                b.view().partner.and_then(|p| p.state_seq)
            ]
        );
        thread::sleep(Duration::from_millis(4));
    }
}

#[test]
fn twenty_cycles_both_directions_and_mixed_drives() {
    use Drive::{Polled, Thread};
    let drives = [
        (Thread, Thread),
        (Polled, Thread),
        (Thread, Polled),
        (Polled, Polled),
    ];
    let seconds: u64 = std::env::var("BC_SOAK_SECONDS").map_or(0, |s| s.parse().expect("seconds"));
    assert!(seconds <= 86400);
    let mut port = 0;
    for round in 0..20 {
        let (hd, gd) = drives[round % 4];
        let roles = if round / 4 % 2 == 0 {
            [Role::Jason, Role::Lucia]
        } else {
            [Role::Lucia, Role::Jason]
        };
        let timing = Timing {
            ping_every: Duration::from_millis(100),
            ..Timing::default()
        };
        // Rebinding on successive rounds also checks that the previous worker released its socket.
        let mut host = Session::host_on(port, identity(roles[0]), timing, hd).unwrap();
        port = host.port();
        let mut guest = Session::join_on(
            ([127, 0, 0, 1], port).into(),
            identity(roles[1]),
            timing,
            gd,
        )
        .unwrap();
        wait(&host, &guest, || {
            host.view().status == Status::Connected && guest.view().status == Status::Connected
        });
        for side in [&host, &guest] {
            let (view, events, batch) = side.motion_frame();
            assert!(view.partner.unwrap().state.is_none() && batch.is_empty());
            assert!(events.iter().all(|e| matches!(e, Event::Joined { .. })));
        }
        if round == 0 && seconds > 0 {
            continuous_updates(&host, &guest, Duration::from_secs(seconds));
        }
        assert!(host.send_payout(500) && guest.send_hit(12, 1));
        let (mut hits, mut paid) = (0, 0);
        let start = Instant::now();
        let mut frames = 0;
        loop {
            let x = round as f32 * 100. + (frames % 50) as f32;
            let state = |pos| PlayerState {
                pos: [pos, 1., 2.],
                ..Default::default()
            };
            let h = host.send_state(&state(x)).unwrap();
            let g = guest.send_state(&state(-x)).unwrap();
            wait(&host, &guest, || {
                host.view().partner.is_some_and(|p| p.state_seq == Some(g))
                    && guest.view().partner.is_some_and(|p| p.state_seq == Some(h))
            });
            for (side, expected, is_host) in [(&host, -x, true), (&guest, x, false)] {
                let (view, events, batch) = side.motion_frame();
                assert_eq!(batch.len(), 1);
                assert_eq!(batch[0].2.pos[0], expected);
                assert_eq!(view.partner.unwrap().state.unwrap().pos[0], expected);
                for event in events {
                    match event {
                        Event::Hit { amount: 12, .. } if is_host => hits += 1,
                        Event::Payout { amount: 500 } if !is_host => paid += 1,
                        _ => panic!("unexpected or stale gameplay event"),
                    }
                }
                assert!(hits <= 1 && paid <= 1);
                assert_eq!(side.stats().queue_drops, 0);
            }
            frames += 1;
            if start.elapsed() >= Duration::from_millis(250) {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!((hits, paid), (1, 1));
        if round % 8 < 4 {
            guest.close();
            wait(&host, &guest, || host.view().status == Status::Waiting);
            assert!(host.motion_frame().2.is_empty());
        } else {
            host.close();
            wait(&host, &guest, || {
                matches!(guest.view().status, Status::Closed(_))
            });
        }
        host.close();
        guest.close();
        assert!(!host.stats().recovering && !guest.stats().recovering);
    }
}

// Keep sending at 20 Hz even if a datagram is lost. Waiting indefinitely for
// one exact sequence would stop both senders and manufacture a stalled link.
fn continuous_updates(host: &Session, guest: &Session, duration: Duration) {
    let start = Instant::now();
    let mut progress = [start; 2];
    let mut received = [0u64; 2];
    let mut last = [None; 2];
    let mut frames = 0u64;
    while start.elapsed() < duration {
        for (i, side) in [host, guest].into_iter().enumerate() {
            let x = (frames % 50) as f32 + 1.;
            side.send_state(&PlayerState {
                pos: [if i == 0 { x } else { -x }, 1., 2.],
                ..Default::default()
            })
            .unwrap();
        }
        frames += 1;
        thread::sleep(Duration::from_millis(50));
        for (i, side) in [host, guest].into_iter().enumerate() {
            let (view, events, batch) = side.motion_frame();
            assert_eq!(view.status, Status::Connected);
            assert!(events.is_empty());
            for (seq, _, state) in batch {
                assert!(last[i].is_none_or(|old| coop_net::newer(seq, old)));
                assert_eq!(state.pos[0].is_sign_negative(), i == 0);
                last[i] = Some(seq);
                progress[i] = Instant::now();
                received[i] += 1;
            }
            assert!(
                progress[i].elapsed() < Duration::from_secs(2),
                "no new state on side {i}"
            );
        }
    }
    eprintln!("Loopback frames per side {frames}, accepted {received:?}");
    for (i, side) in [host, guest].into_iter().enumerate() {
        assert!(received[i] * 100 >= frames * 99, "over 1% local loss");
        assert_eq!(side.send_errors(), 0);
        assert_eq!(side.stats().motion_evictions, 0);
        assert_eq!(side.stats().state_stalls, 0);
    }
}
