//! Places where the guest's own blast or fire was just asked of the host.
//!
//! When the guest throws a grenade or a molotov next to a copy of one of the
//! host's people or cars, the guest's game hurts the copy, and the host also
//! makes the blast or fire for real ([`coop_net::Msg::BoomAsk`],
//! [`coop_net::Msg::HazardAsk`]). If the crowd also reported the copy's hurt
//! as an `Impact`, the host's real one would be hurt twice. So `objects`
//! notes each place it asks for here, and the crowd sends no `Impact` for a
//! copy hurt inside one while it lasts: the host's own blast or fire decides.
//!
//! Game-frame code only, but kept behind a mutex so a test thread or another
//! fiber can't tear it.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The most places kept: the oldest goes first.
const MAX: usize = 32;

struct Spot {
    pos: [f32; 3],
    radius: f32,
    until: Instant,
}

static SPOTS: Mutex<Vec<Spot>> = Mutex::new(Vec::new());

fn spots() -> std::sync::MutexGuard<'static, Vec<Spot>> {
    SPOTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The guest asked the host for a blast or fire at `pos`, reaching
/// `radius` metres, for `hold`.
pub fn note(pos: [f32; 3], radius: f32, hold: Duration) {
    note_at(Instant::now(), pos, radius, hold);
}

/// Whether `pos` is inside a place asked for, still held.
pub fn near(pos: [f32; 3]) -> bool {
    near_at(Instant::now(), pos)
}

/// Forgets every place (the session ended).
pub fn clear() {
    spots().clear();
}

fn note_at(now: Instant, pos: [f32; 3], radius: f32, hold: Duration) {
    if !pos.iter().all(|c| c.is_finite()) || !radius.is_finite() || radius <= 0.0 {
        return;
    }
    let mut s = spots();
    s.retain(|p| p.until > now);
    if s.len() >= MAX {
        s.remove(0);
    }
    s.push(Spot { pos, radius: radius.min(50.0), until: now + hold });
}

fn near_at(now: Instant, pos: [f32; 3]) -> bool {
    spots().iter().any(|p| {
        p.until > now && {
            let d = [pos[0] - p.pos[0], pos[1] - p.pos[1], pos[2] - p.pos[2]];
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= p.radius * p.radius
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test for the shared static, so parallel tests don't race on it.
    #[test]
    fn places_hold_for_their_time_and_reach_and_are_capped() {
        clear();
        let t = Instant::now();
        note_at(t, [0.0, 0.0, 0.0], 10.0, Duration::from_secs(3));
        assert!(near_at(t, [6.0, 6.0, 0.0]), "inside 10 m");
        assert!(!near_at(t, [8.0, 8.0, 0.0]), "outside 10 m");
        assert!(!near_at(t + Duration::from_secs(4), [0.0; 3]), "held 3 s only");
        note_at(t, [f32::NAN, 0.0, 0.0], 10.0, Duration::from_secs(3));
        note_at(t, [100.0, 0.0, 0.0], f32::INFINITY, Duration::from_secs(3));
        assert!(!near_at(t, [100.0, 0.0, 0.0]), "impossible places are not kept");
        for i in 0..(MAX + 5) {
            note_at(t, [1000.0 + i as f32 * 100.0, 0.0, 0.0], 1.0, Duration::from_secs(60));
        }
        assert!(!near_at(t, [1000.0, 0.0, 0.0]), "the oldest went");
        assert!(near_at(t, [1000.0 + (MAX + 4) as f32 * 100.0, 0.0, 0.0]), "the newest stays");
        clear();
        assert!(!near_at(t, [1000.0 + (MAX + 4) as f32 * 100.0, 0.0, 0.0]));
    }
}
