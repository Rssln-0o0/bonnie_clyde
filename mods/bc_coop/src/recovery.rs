//! Local repairs never grant the peer permission to respawn or move an entity.
use larp_mod_api::{Mod, menu::Ui};
use std::time::Instant;
#[cfg(test)]
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Character,
    Vehicle,
    Appearance,
    World,
    All,
}

const ACTIONS: [(Action, &str); 5] = [
    (Action::Character, "Refresh partner on foot"),
    (Action::Vehicle, "Refresh partner vehicle"),
    (Action::Appearance, "Resync outfits and parts"),
    (Action::World, "Resync nearby world"),
    (Action::All, "Resync everything"),
];

#[derive(Default)]
pub(crate) struct Tools {
    pending: Option<Action>,
    last: Option<Instant>,
    peer: Option<Instant>,
    pub(crate) accepted: u32,
    pub(crate) skipped: u32,
    pub(crate) result: Option<String>,
}

fn remaining(last: Option<Instant>, now: Instant) -> u64 {
    last.map_or(0, |t| {
        5u64.saturating_sub(now.saturating_duration_since(t).as_secs())
    })
}

impl Tools {
    pub(crate) fn menu(&mut self, ui: &mut Ui) {
        let wait = remaining(self.last, Instant::now());
        for (action, name) in ACTIONS {
            if ui.button_with(
                name,
                if wait > 0 {
                    format!("{wait}s")
                } else {
                    String::new()
                },
            ) && wait == 0
            {
                self.pending = Some(action);
            }
        }
        ui.info("Character", "Both on foot within 120 m");
        ui.info("Vehicle", "Stopped, no passengers");
        if let Some(line) = &self.result {
            ui.info("Last", line.clone());
        }
    }

    pub(crate) fn take(&mut self) -> Option<Action> {
        self.pending.take()
    }

    pub(crate) fn allow_peer(&mut self, now: Instant) -> bool {
        if remaining(self.peer, now) > 0 {
            return false;
        }
        self.peer = Some(now);
        true
    }

    pub(crate) fn finish(&mut self, m: &Mod, action: Action, scheduled: [bool; 4]) -> usize {
        let done = scheduled.into_iter().filter(|v| *v).count();
        let total = if action == Action::All { 4 } else { 1 };
        let message = if done > 0 {
            self.last = Some(Instant::now());
            self.accepted += 1;
            let names = ["partner", "car", "style", "world"]
                .into_iter()
                .zip(scheduled)
                .filter_map(|(name, ok)| ok.then_some(name))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{done}/{total} queued: {names}")
        } else {
            self.skipped += 1;
            match action {
                Action::Character => "Meet on foot or wait 10s",
                Action::Vehicle => "Need a stopped solo copy",
                Action::Appearance => "Check outfit sync and range",
                Action::World => "Check range and world sync",
                Action::All => "Wait for live nearby sync",
            }
            .to_owned()
        };
        m.notify(&format!("Co-op: {message}"), 3500);
        self.result = Some(message);
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requests_are_single_use_and_limits_are_independent() {
        let now = Instant::now();
        let mut tools = Tools {
            pending: Some(Action::All),
            last: Some(now),
            ..Default::default()
        };
        assert_eq!(tools.take(), Some(Action::All));
        assert_eq!(tools.take(), None);
        assert!(tools.allow_peer(now));
        assert!(!tools.allow_peer(now + Duration::from_secs(4)));
        assert!(tools.allow_peer(now + Duration::from_secs(5)));
        assert_eq!(remaining(tools.last, now + Duration::from_secs(5)), 0);
    }
}
