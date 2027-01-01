//! Session-only, monotonic changes for stationary, non-pickup objects.
use super::*;
use coop_net::Site;

const REACH: f32 = 16.0;
const LIMIT: usize = 512;

#[derive(Default)]
pub(super) struct Sites {
    // A baseline prevents importing old damage from either single-player save.
    previous: HashMap<Guid, Site>,
    changes: Vec<Site>,
    replay: Option<Instant>,
    cursor: usize,
    recent: VecDeque<(Site, u8)>,
    scan: Option<Instant>,
    retries: HashMap<Guid, Attempts>,
    applied: u64,
    failed: u64,
}

#[derive(Default)]
struct Attempts {
    tried: [u8; 2],
    pending: u8,
}

impl Attempts {
    fn observe(&mut self, known: u8, actual: u8, missing: u8) -> (u8, u8, u8) {
        let checked = self.pending & known;
        self.pending &= !known;
        let mut request = 0;
        let mut exhausted = 0;
        for (i, bit) in [Site::BROKEN, Site::EMPTY].into_iter().enumerate() {
            if missing & bit != 0 {
                if self.tried[i] < 3 {
                    request |= bit;
                    self.tried[i] += 1;
                } else if checked & bit != 0 {
                    exhausted |= bit;
                }
            }
        }
        self.pending |= request;
        (request, checked & actual, exhausted)
    }
}

fn same(a: &Site, b: &Site) -> bool {
    a.model == b.model && dist3(a.pos, b.pos) < 0.20
}

impl Sites {
    fn merge(&mut self, change: Site) -> bool {
        if !change.valid() {
            return false;
        }
        if let Some(old) = self.changes.iter_mut().find(|s| same(s, &change)) {
            let flags = old.flags;
            old.flags |= change.flags;
            return old.flags != flags;
        }
        if self.changes.len() >= LIMIT {
            return false;
        }
        self.changes.push(change);
        true
    }

    fn check(&mut self, m: &Mod, g: Guid, mut here: Site, mine: bool) {
        let args = Args::new().guid(g);
        let broken =
            nat!(m, HAS_OBJECT_BEEN_BROKEN, &Args::new().guid(g).bool(false)).map(|r| r.bool());
        let empty = if m.native_exists(n::_IS_ENTITY_FULLY_LOOTED) {
            nat!(m, _IS_ENTITY_FULLY_LOOTED, &args).map(|r| r.bool())
        } else {
            None
        };
        let known = u8::from(broken.is_some()) | (u8::from(empty.is_some()) << 1);
        here.flags = u8::from(broken == Some(true)) | (u8::from(empty == Some(true)) << 1);
        if let Some(old) = self
            .previous
            .get(&g)
            .copied()
            .filter(|old| same(old, &here))
        {
            let change = Site {
                flags: here.flags & !old.flags,
                ..here
            };
            if mine && change.flags != 0 && self.merge(change) {
                dlog!(Info, "sites", "local change {change:?}");
                self.recent.push_back((change, 3));
            }
        }
        // A failed read cannot establish an intact baseline.
        self.previous.insert(
            g,
            Site {
                flags: here.flags | (!known & 3),
                ..here
            },
        );
        let Some(want) = self.changes.iter().find(|s| same(s, &here)) else {
            return;
        };
        let retry = self.retries.entry(g).or_default();
        let (missing, ok, failed) = retry.observe(known, here.flags, want.flags & known & !here.flags);
        self.applied += u64::from(ok.count_ones());
        self.failed += u64::from(failed.count_ones());
        if missing == 0 { return; }
        if missing & Site::EMPTY != 0 && m.native_exists(n::_SET_ENTITY_FULLY_LOOTED) {
            nat!(m, _SET_ENTITY_FULLY_LOOTED, &Args::new().guid(g).bool(true));
        }
        // Break last: the handle may disappear.
        if missing & Site::BROKEN != 0 && m.native_exists(n::BREAK_ALL_OBJECT_FRAGMENT_BONES) {
            nat!(m, BREAK_ALL_OBJECT_FRAGMENT_BONES, &args);
        }
    }
}

impl Objects {
    pub(crate) fn outcomes(&self) -> (u64, u64) { (self.sites.applied, self.sites.failed) }

    pub(crate) fn site_report(&self) -> String {
        let n = |flag| self.sites.changes.iter().filter(|s| s.flags & flag != 0).count();
        format!("sites_broken={}\nsites_looted={}\nsite_flags_confirmed={}\nsite_flags_exhausted={}\n",
            n(Site::BROKEN), n(Site::EMPTY), self.sites.applied, self.sites.failed)
    }

    pub(crate) fn refresh_sites(&mut self) {
        self.sites.replay = None;
        self.sites.retries.clear();
    }

    pub(crate) fn site_count(&self) -> usize { self.sites.changes.len() }

    pub(super) fn site_event(&mut self, f: &Frame, change: Site) {
        if self.sites_on
            && self.props()
            && f.effects && !f.local_scene
            && f.partner
                .state_age
                .is_some_and(|age| age <= Duration::from_secs(2))
            && f.them
                .is_some_and(|s| !s.scene && dist3(s.pos, change.pos) <= REACH + 8.0)
            && self.sites.merge(change)
        {
            dlog!(Info, "sites", "received {change:?}");
        }
    }

    pub(super) fn site_step(&mut self, m: &Mod, f: &Frame) {
        let now = Instant::now();
        if !self.sites_on || !self.props() || f.local_scene || !f.effects {
            self.sites.previous.clear();
            self.sites.retries.clear();
            self.sites.recent.clear();
            return;
        }
        if !self.sites.changes.is_empty() && self.sites.replay.is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
            && let Some(me) = f.me_state
        {
            self.sites.replay = Some(now);
            for _ in 0..self.sites.changes.len() {
                self.sites.cursor = (self.sites.cursor + 1) % self.sites.changes.len();
                let change = self.sites.changes[self.sites.cursor];
                if dist3(me.pos, change.pos) <= REACH {
                    f.session.send_site(change);
                    break;
                }
            }
        }
        if f.hosting {
            return;
        } // host reuses the ordinary object scan
        if self
            .sites
            .scan
            .is_some_and(|at| now.duration_since(at) < SAMPLE_EVERY)
        {
            return;
        }
        self.sites.scan = Some(now);
        let Some(me) = f.me else { return };
        if !world::room_to_list()
            || world::velocity(m, me).is_some_and(|v| v.x.hypot(v.y) >= world::TOO_FAST_TO_LIST)
        {
            return;
        }
        let Some(at) = world::coords(m, me) else {
            return;
        };
        let list = match self.list(m, at) {
            Ok(list) => list,
            Err(why) => {
                self.break_props(m, why);
                return;
            }
        };
        self.site_scan(m, f, at, list);
    }

    pub(super) fn site_scan(
        &mut self,
        m: &Mod,
        f: &Frame,
        at: Vector3,
        list: impl IntoIterator<Item = Guid>,
    ) {
        let mut seen = HashSet::new();
        let mut objects = Vec::new();
        for g in list {
            if seen.contains(&g) || !self.is_object(m, g) {
                continue;
            }
            let Some(pos) = world::coords(m, g).map(arr) else {
                continue;
            };
            let mine = dist3(pos, arr(at)) <= REACH;
            if !mine && self.sites.changes.is_empty() {
                continue;
            }
            let Some(model) = world::model_of(m, g) else {
                continue;
            };
            let site = Site {
                model,
                pos: coop_net::round2(pos),
                flags: 0,
            };
            if !mine && !self.sites.changes.iter().any(|s| same(s, &site)) {
                continue;
            }
            if !matches!(nat!(m, DOES_PICKUP_OBJECT_EXIST, &Args::new().guid(g)), Some(r) if !r.bool())
            {
                continue;
            }
            seen.insert(g);
            objects.push((g, site, mine));
        }
        self.sites.previous.retain(|g, _| seen.contains(g));
        self.sites.retries.retain(|g, _| seen.contains(g));
        for &(g, site, mine) in &objects {
            if objects
                .iter()
                .any(|(other, s, _)| *other != g && same(s, &site))
            {
                continue;
            }
            if self.sites.previous.get(&g).is_some_and(|old| !same(old, &site)) {
                self.sites.retries.remove(&g);
            }
            if world::exists(m, g) && world::model_of(m, g) == Some(site.model) {
                self.sites.check(m, g, site, mine);
            }
        }
        for _ in 0..self.sites.recent.len().min(8) {
            let Some((change, tries)) = self.sites.recent.pop_front() else {
                break;
            };
            f.session.send_site(change);
            if tries > 1 {
                self.sites.recent.push_back((change, tries - 1));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_loot_has_its_own_retry_budget_and_readback() {
        let mut r = Attempts::default();
        for _ in 0..3 { assert_eq!(r.observe(3, 0, 1).0, 1); }
        assert_eq!(r.observe(3, 0, 3), (2, 0, 1));
        assert_eq!(r.observe(0, 0, 0), (0, 0, 0));
        assert_eq!(r.observe(3, 2, 1), (0, 2, 0));
        assert_eq!(r.observe(3, 2, 1), (0, 0, 0));
    }

    #[test]
    fn one_site_survives_replays_and_out_of_order_changes() {
        let mut book = Sites::default();
        let s = Site {
            model: 1,
            pos: [0.0; 3],
            flags: Site::EMPTY,
        };
        assert!(book.merge(s));
        assert!(!book.merge(s));
        assert!(book.merge(Site {
            flags: Site::BROKEN,
            ..s
        }));
        assert_eq!(book.changes[0].flags, 3);
        assert!(book.merge(Site {
            pos: [0.0, 0.5, 0.0],
            ..s
        }));
        assert!(!book.merge(Site { flags: 8, ..s }));
        assert_eq!(book.changes.len(), 2);
    }
}
