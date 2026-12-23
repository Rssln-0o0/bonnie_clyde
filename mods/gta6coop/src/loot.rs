//! Cash is observed on the carrier. A bag declaration alone never pays out.
use coop_net::{Loot, MAX_PAYOUT};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub struct Book {
    pub mine: Loot,
    other: Option<Loot>,
    incoming: Option<(u32, i32)>,
    remote_balance: Option<(larp_mod_api::Guid, i64)>,
    pub already_received: bool,
    pub blocked: bool,
    pub ready: bool,
    pub baseline: Option<(larp_mod_api::Guid, i64)>,
}

impl Book {
    pub fn snapshot(&mut self) -> Loot {
        if self.mine.token == 0 {
            self.mine.token = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64
                | 1;
        }
        let mut outgoing = self.mine;
        // Keep advertising the unpaid batch until the peer has recorded its amount.
        outgoing.paid &= self.other.is_some_and(|p| p.seen == outgoing.batch);
        outgoing
    }

    pub fn update(&mut self, other: Option<Loot>) {
        self.ready = false;
        let Some(peer) = other.filter(Loot::valid) else {
            return;
        };
        if self.mine.token == 0 {
            return;
        }
        // Only one side may have timed out. Restart the ledger handshake
        // without carrying any previous deposit or acknowledgement forward.
        if self.mine.peer != 0 && peer.token != self.mine.peer && peer.peer == 0 {
            *self = Self::default();
            return;
        }
        if self.mine.peer == 0 && (peer.peer == 0 || peer.peer == self.mine.token) {
            self.mine.peer = peer.token;
        }
        if self.mine.peer != peer.token || peer.peer != self.mine.token {
            return;
        }
        self.ready = true;
        self.other = Some(peer);
        if self.mine.paid && peer.ack == self.mine.batch {
            self.mine.deposit = 0;
            self.mine.paid = false;
        }
        if peer.deposit == 0 {
            self.incoming = None;
        }
        if peer.deposit > 0 && !peer.paid && peer.batch > self.mine.seen {
            self.remote_balance = None;
            self.already_received = false;
            self.incoming = Some((peer.batch, peer.deposit));
            self.mine.seen = peer.batch;
        }
    }

    pub fn line(&self) -> Option<String> {
        let peer = self.other?;
        let bags = self.mine.bags + peer.bags;
        let value = self.mine.value + peer.value;
        let pending = self.mine.deposit + peer.deposit;
        if bags == 0 && pending == 0 {
            return None;
        }
        Some(format!(
            "{bags} bags ${value} | fenced ${pending}{}",
            if self.ready { "" } else { " (paused)" }
        ))
    }

    pub fn command(
        &mut self,
        args: &[&str],
        me: larp_mod_api::Guid,
        balance: Option<i64>,
    ) -> Result<String, String> {
        if !self.ready || self.blocked {
            return Err("Loot needs a live Free Roam partner and working money access".into());
        }
        match args {
            [] | ["status"] => return Ok(self.line().unwrap_or_else(|| "No recorded loot".into())),
            ["bags", count, total] => {
                let bags = count.parse::<u16>().map_err(|_| "Invalid bag count")?;
                let value = total.parse::<i32>().map_err(|_| "Invalid total")?;
                let next = Loot { bags, value, ..self.mine };
                if !next.valid() { return Err(format!("Use 1-100 bags and $1-${MAX_PAYOUT}, or 0 0 to clear")); }
                self.mine = next;
            }
            ["fence"] if self.mine.value > 0 && self.mine.deposit == 0 => {
                let cash = balance.ok_or("Cannot read money. Deposit tracking was not started")?;
                self.mine.batch = self.mine.batch.checked_add(1).ok_or("Too many deposits")?;
                self.mine.deposit = self.mine.value;
                self.mine.bags = 0;
                self.mine.value = 0;
                self.baseline = Some((me, cash));
            }
            ["cancel"] if self.mine.deposit > 0 && !self.mine.paid => {
                self.mine.deposit = 0;
                self.baseline = None;
                return Ok("Stopped watching for this deposit. No cash was changed".into());
            }
            _ => return Err("loot bags <your count> <your total> | loot fence (one pending per player) | loot cancel | loot status".into()),
        }
        Ok(self.line().unwrap_or_else(|| "No recorded loot".into()))
    }

    pub fn rebase(&mut self, me: larp_mod_api::Guid, balance: Option<i64>) {
        self.remote_balance = balance.map(|cash| (me, cash));
        if self.mine.deposit > 0 && !self.mine.paid {
            self.baseline = balance.map(|cash| (me, cash));
        }
    }

    pub fn observe(&mut self, me: larp_mod_api::Guid, now: i64) -> bool {
        if self.mine.deposit == 0 || self.mine.paid || self.blocked {
            return false;
        }
        let Some((ped, before)) = self.baseline.replace((me, now)) else {
            return false;
        };
        if ped != me || now - before != i64::from(self.mine.deposit) {
            return false;
        }
        self.mine.paid = true;
        self.baseline = None;
        true
    }

    pub fn watching_peer(&self) -> bool {
        self.incoming.is_some()
    }

    // If the game credited both players itself, acknowledge the receipt
    // without adding a second copy. Never reuse the local seller's gain.
    pub fn observe_peer(&mut self, me: larp_mod_api::Guid, now: i64, local: bool) -> bool {
        let Some((_, amount)) = self.incoming else {
            return false;
        };
        let Some((ped, before)) = self.remote_balance.replace((me, now)) else {
            return false;
        };
        if local || self.already_received || ped != me || now - before != i64::from(amount) {
            return false;
        }
        self.already_received = true;
        true
    }

    pub fn due(&self) -> Option<(u32, i32)> {
        let p = self.other?;
        let receipt = (p.batch, p.deposit);
        (self.ready
            && !self.blocked
            && p.paid
            && self.incoming == Some(receipt)
            && p.batch > self.mine.ack)
            .then_some(receipt)
    }

    pub fn finish(&mut self, batch: u32, verified: bool) {
        // Never retry an uncertain write. It may have succeeded despite a failed read.
        self.incoming = None;
        if verified {
            self.mine.ack = batch;
        } else {
            self.blocked = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn payment_waits_for_the_other_player_to_see_the_batch() {
        let mut a = Book::default();
        let mut b = Book::default();
        a.mine.token = 11;
        b.mine.token = 22;
        a.update(Some(b.snapshot()));
        b.update(Some(a.snapshot()));
        a.update(Some(b.snapshot()));
        let ped = larp_mod_api::Guid::NONE;
        a.command(&["bags", "2", "3000"], ped, None).unwrap();
        a.command(&["fence"], ped, Some(100)).unwrap();
        // A separate incoming mod payment must not settle this deposit.
        a.rebase(ped, Some(3100));
        assert!(!a.observe(ped, 3100));
        assert!(a.observe(ped, 6100));
        assert!(!a.snapshot().paid);
        b.update(Some(a.snapshot()));
        assert_eq!(b.due(), None);
        a.update(Some(b.snapshot()));
        b.update(Some(a.snapshot()));
        assert_eq!(b.due(), Some((1, 3000)));
        b.finish(1, true);
        a.update(Some(b.snapshot()));
        assert_eq!(a.mine.deposit, 0);
        assert!(!a.mine.paid);
        b.update(Some(Loot {
            token: 70,
            peer: 22,
            ..a.snapshot()
        }));
        assert!(!b.ready);
    }

    #[test]
    fn one_sided_reconnect_drops_old_receipts_and_renegotiates() {
        let mut b = Book::default();
        b.mine.token = 11;
        b.update(Some(Loot { token: 22, peer: 11, batch: 1, deposit: 3000, ..Default::default() }));
        assert!(b.watching_peer());
        b.update(Some(Loot { token: 33, ..Default::default() }));
        assert!(!b.ready && !b.watching_peer());
        let token = b.snapshot().token;
        b.update(Some(Loot { token: 33, peer: token, ..Default::default() }));
        assert!(b.ready && b.due().is_none());
    }

    #[test]
    fn native_payment_on_both_games_is_not_an_extra_credit() {
        let mut b = Book::default();
        b.mine.token = 1;
        let other = Loot {
            token: 2,
            peer: 1,
            batch: 1,
            deposit: 3000,
            ..Default::default()
        };
        let me = larp_mod_api::Guid::NONE;
        b.update(Some(other));
        assert!(!b.observe_peer(me, 200, false));
        assert!(!b.observe_peer(me, 3200, true));
        assert!(b.observe_peer(me, 6200, false));
        b.update(Some(Loot {
            paid: true,
            ..other
        }));
        assert!(b.already_received && b.due() == Some((1, 3000)));
    }

    #[test]
    fn one_verified_credit_per_deposit() {
        let mut guest = Book::default();
        guest.mine.token = 10;
        let mut host = Loot {
            token: 20,
            peer: 10,
            batch: 1,
            deposit: 3000,
            ..Default::default()
        };
        guest.update(Some(host));
        assert_eq!(guest.due(), None);
        host.paid = true;
        guest.update(Some(Loot {
            deposit: 4000,
            ..host
        }));
        assert_eq!(guest.due(), None);
        guest.update(Some(host));
        assert_eq!(guest.due(), Some((1, 3000)));
        guest.finish(1, true);
        guest.update(Some(host));
        assert_eq!(guest.due(), None);
        guest.update(Some(Loot {
            batch: 2,
            paid: false,
            ..host
        }));
        guest.update(Some(Loot { batch: 2, ..host }));
        guest.finish(2, false);
        assert!(guest.blocked && guest.due().is_none());
    }

    #[test]
    fn bags_are_absolute_and_only_the_expected_gain_settles() {
        let mut b = Book::default();
        b.mine.token = 10;
        b.update(Some(Loot {
            token: 20,
            peer: 10,
            bags: 1,
            value: 500,
            ..Default::default()
        }));
        let ped = larp_mod_api::Guid::NONE;
        for _ in 0..2 {
            b.command(&["bags", "2", "3000"], ped, None).unwrap();
        }
        assert!(b.line().unwrap().contains("3 bags $3500"));
        b.command(&["fence"], ped, Some(100)).unwrap();
        assert!(!b.observe(ped, 150));
        assert!(b.observe(ped, 3150));
        assert!(!b.observe(ped, 6150));
    }
}
