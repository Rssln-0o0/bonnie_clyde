//! Deterministic virtual wire. No sockets, sleeps or machine-specific timing.
use super::{partner, transit::Transit};
use coop_net::{PlayerState, Vehicle};
use std::time::{Duration, Instant};

#[derive(Default, Debug, PartialEq)]
struct ResultSet {
    frames: u32,
    old_jumps: u32,
    jumps: u32,
    old_p95: u32,
    p95: u32,
    buffered: u64,
    late: u32,
}
fn replay(fps: u32, rtt: u32, spread: u32, loss: u32, seed: u32) -> ResultSet {
    let start = Instant::now();
    let mut rand = seed;
    let mut next = || {
        rand = rand.wrapping_mul(1664525).wrapping_add(1013904223);
        rand
    };
    let mut packets = Vec::new();
    for seq in 1..=400u32 {
        if next() % 100 < loss || loss > 0 && (255..259).contains(&seq) {
            continue;
        }
        let sent = seq * 50;
        let flight = if spread == 0 { rtt / 2 } else { rtt * 3 / 5 };
        let jitter = next() % (spread * 2 + 1);
        let arrival = sent
            + (flight + jitter).saturating_sub(spread).max(1)
            + if spread > 0 && seq == 200 { 1000 } else { 0 };
        packets.push((arrival, seq));
        if spread > 0 && seq % 17 == 0 {
            packets.push((arrival + 7, seq));
        }
    }
    packets.sort_unstable();
    let mut wire = packets.into_iter().peekable();
    let mut t = Transit::default();
    let mut out = ResultSet::default();
    let mut recent = None;
    let mut prior: Option<(u32, f32, f32)> = None;
    let mut errors = Vec::new();
    let mut control = Vec::new();
    let state_for = |seq: u32| {
        let pos = [seq as f32 * 1.5, 0., 0.];
        let vel = [30., 0., 0.];
        PlayerState {
            pos,
            vel,
            vehicle: Some(Vehicle {
                model: 1,
                instance: 1,
                seat: -1,
                pos,
                vel,
                ..Default::default()
            }),
            ..Default::default()
        }
    };
    for tick in 0..20 * fps {
        let ms = tick * 1000 / fps;
        let mut arrivals = std::collections::VecDeque::new();
        while let Some(&(arrival, seq)) = wire.peek() {
            if arrival > ms {
                break;
            }
            wire.next();
            if recent.is_some_and(|(_, last)| seq <= last) {
                out.late += 1;
                continue;
            }
            recent = Some((arrival, seq));
            arrivals.push_back((
                seq,
                start + Duration::from_millis(u64::from(arrival)),
                state_for(seq),
            ));
        }
        let Some((arrival, seq)) = recent else {
            continue;
        };
        let age = Duration::from_millis(u64::from(ms - arrival));
        let state = state_for(seq);
        let pos = state.pos;
        let now = start + Duration::from_millis(u64::from(ms));
        t.ingest(arrivals, now);
        let r = rtt as f32;
        let x = t
            .render(&state, seq, age, now, Some(r))
            .vehicle
            .unwrap()
            .pos[0];
        let old = partner::predicted(
            &state,
            (age.as_secs_f32() + r / 2000. + partner::SAMPLE_DELAY_S).min(partner::PREDICT_MAX_S),
        )
        .vehicle
        .unwrap()
        .pos[0];
        assert!(x.is_finite() && (x - pos[0]).abs() < 15.);
        if let Some((last, y, baseline)) = prior {
            let motion = (ms - last) as f32 * 0.03;
            let correction = (x - y - motion).abs();
            let previous = (old - baseline - motion).abs();
            out.jumps += u32::from(correction > 2.);
            out.old_jumps += u32::from(previous > 2.);
            errors.push((correction * 1000.) as u32);
            control.push((previous * 1000.) as u32);
        }
        prior = Some((ms, x, old));
        out.frames += 1;
    }
    let percentile = |mut v: Vec<u32>| {
        v.sort_unstable();
        v[v.len() * 95 / 100]
    };
    out.p95 = percentile(errors);
    out.old_p95 = percentile(control);
    out.buffered = t.interpolated;
    out
}
#[test]
fn link_matrix() {
    for fps in [15, 30, 60] {
        for rtt in [20, 80, 160, 230, 320] {
            for (jitter, loss) in [(0, 0), (30, 1), (80, 5)] {
                let result = replay(fps, rtt, jitter, loss, 42);
                assert!(result.frames > fps * 18);
                if jitter == 0 {
                    assert_eq!(result.jumps, 0);
                    assert_eq!(result.buffered, 0);
                } else {
                    assert!(result.late > 0);
                }
                if rtt == 230 && jitter == 30 {
                    eprintln!("230ms {fps} fps {result:?}");
                    assert_eq!(result, replay(fps, rtt, jitter, loss, 42));
                    assert!(result.buffered > 0);
                    assert!(result.p95 <= result.old_p95);
                    assert!(result.jumps <= result.old_jumps);
                }
            }
        }
    }
}
