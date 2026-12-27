//! Private two-slot rendezvous. The service and both friends share a random key.
//! Signed frames authenticate the sender group, but provide no confidentiality.
use crate::{MAX_PACKET, NetStats};
use std::{
    io,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
const LEASE: Duration = Duration::from_secs(20);
const FALLBACK: Duration = Duration::from_secs(6);
pub const LIMIT: usize = MAX_PACKET + 62;
type Key = [u8; 32];
pub(crate) fn valid(a: SocketAddr) -> bool {
    matches!(a,SocketAddr::V4(v) if v.port()!=0&&!v.ip().is_unspecified()&&!v.ip().is_multicast()&&!v.ip().is_broadcast())
}
pub fn pair_key() -> io::Result<Key> {
    let key = std::env::var("BC_PAIR_KEY").unwrap_or_default();
    let key = blake3::Hash::from_hex(key)
        .map_err(|_| io::Error::other("Set BC_PAIR_KEY to a random 64-digit hex key"))?;
    Ok(*key.as_bytes())
}
pub fn stun_servers() -> io::Result<Vec<SocketAddr>> {
    let s = std::env::var("BC_STUN").unwrap_or_default();
    if s.trim().is_empty() {
        return Ok(Vec::new());
    }
    s.split(',')
        .map(|a| {
            a.trim()
                .parse()
                .map_err(|_| io::Error::other("BC_STUN needs IPv4:port entries"))
        })
        .collect()
}
pub struct Config {
    pub server: SocketAddr,
    pub key: Key,
    pub relay: bool,
}
impl Config {
    pub fn from_env() -> io::Result<Self> {
        let server = std::env::var("BC_COORDINATOR")
            .unwrap_or_default()
            .parse()
            .map_err(|_| io::Error::other("Set BC_COORDINATOR to IPv4:port"))?;
        Ok(Self {
            server,
            key: pair_key()?,
            relay: std::env::var("BC_RELAY").as_deref() == Ok("1"),
        })
    }
}
fn stamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}
fn number(p: &[u8]) -> u64 {
    u64::from_be_bytes(p[..8].try_into().unwrap())
}
fn seal(key: &Key, kind: u8, role: u8, parts: &[&[u8]]) -> Vec<u8> {
    let mut v = Vec::with_capacity(38 + parts.iter().map(|p| p.len()).sum::<usize>());
    v.extend_from_slice(b"BCP2");
    v.extend([kind, role]);
    for part in parts {
        v.extend_from_slice(part)
    }
    v.extend_from_slice(blake3::keyed_hash(key, &v).as_bytes());
    v
}
fn open<'a>(key: &Key, v: &'a [u8]) -> Option<(u8, u8, &'a [u8])> {
    if !(38..=LIMIT).contains(&v.len()) || &v[..4] != b"BCP2" || v[5] > 1 {
        return None;
    }
    let (head, tag) = v.split_at(v.len() - 32);
    if blake3::keyed_hash(key, head) != *tag {
        return None;
    }
    Some((head[4], head[5], &head[6..]))
}
#[derive(Clone, Copy)]
struct Slot {
    addr: SocketAddr,
    id: u64,
    time: u64,
    seen: Instant,
    relay: bool,
}
/// One instance per private pair. No arbitrary forwarding destinations.
pub struct Coordinator {
    key: Key,
    relay: bool,
    slots: [Option<Slot>; 2],
}
impl Coordinator {
    pub fn new(key: Key, relay: bool) -> Self {
        Self {
            key,
            relay,
            slots: [None; 2],
        }
    }
    pub fn process(&mut self, socket: &UdpSocket, from: SocketAddr, v: &[u8]) -> io::Result<()> {
        let Some((kind, role, p)) = open(&self.key, v) else {
            return Ok(());
        };
        let index = role as usize;
        let other = self.slots[1 - index].filter(|s| s.seen.elapsed() < LEASE);
        let slot = &mut self.slots[index];
        if kind == 0 && p.len() == 17 {
            let time = number(p);
            if stamp().abs_diff(time) > 30_000_000
                || slot.is_some_and(|s| time <= s.time)
                || other.is_some_and(|s| s.addr == from)
            {
                return Ok(());
            }
            let me = Slot {
                addr: from,
                id: number(&p[8..]),
                time,
                seen: Instant::now(),
                relay: self.relay && p[16] == 1,
            };
            *slot = Some(me);
            let mut reply = p[..16].to_vec();
            if let Some(peer) = other
                && let SocketAddr::V4(addr) = peer.addr
            {
                reply.extend(peer.id.to_be_bytes());
                reply.extend(addr.ip().octets());
                reply.extend(addr.port().to_be_bytes());
                reply.push((me.relay && peer.relay) as u8);
            }
            socket.send_to(&seal(&self.key, 1, role, &[&reply]), from)?;
        } else if kind == 2
            && p.len() > 24
            && let (Some(me), Some(peer)) = (*slot, other)
            && me.addr == from
            && me.seen.elapsed() < LEASE
            && me.relay
            && peer.relay
            && number(p) == me.id
            && number(&p[8..]) == peer.id
        {
            socket.send_to(v, peer.addr)?;
        }
        Ok(())
    }
}
#[derive(Default)]
struct Window {
    top: u64,
    mask: u128,
}
impl Window {
    fn accept(&mut self, n: u64) -> bool {
        if n == 0 {
            return false;
        }
        if n > self.top {
            self.mask = if n - self.top >= 128 {
                0
            } else {
                self.mask << (n - self.top)
            };
            self.top = n;
        }
        let back = self.top - n;
        if back >= 128 || self.mask & (1 << back) != 0 {
            return false;
        }
        self.mask |= 1 << back;
        true
    }
}
pub(crate) struct Route {
    config: Config,
    role: u8,
    id: u64,
    peer: Option<(u64, SocketAddr)>,
    pub(crate) identity: Option<u64>,
    relay: bool,
    allowed: bool,
    request: u64,
    next: Instant,
    last_reply: Option<Instant>,
    since: Instant,
    heard: Option<Instant>,
    last_switch: Instant,
    last_pong: Instant,
    pongs: u64,
    seq: u64,
    window: Window,
    changes: u64,
    rejected: u64,
    failures: u64,
}
impl Route {
    pub fn new(config: Config, host: bool) -> io::Result<Self> {
        if !valid(config.server) {
            return Err(io::Error::other("Invalid coordinator IPv4 address or port"));
        }
        let now = Instant::now();
        Ok(Self {
            config,
            role: (!host) as u8,
            id: getrandom::u64().map_err(io::Error::other)?,
            peer: None,
            identity: None,
            relay: false,
            allowed: false,
            request: 0,
            next: now,
            last_reply: None,
            since: now,
            heard: None,
            last_switch: now,
            last_pong: now,
            pongs: 0,
            seq: 0,
            window: Window::default(),
            changes: 0,
            rejected: 0,
            failures: 0,
        })
    }
    pub fn tick(&mut self, socket: &UdpSocket, now: Instant, st: &mut NetStats) {
        if now >= self.next {
            self.request = stamp();
            let packet = seal(
                &self.config.key,
                0,
                self.role,
                &[
                    &self.request.to_be_bytes(),
                    &self.id.to_be_bytes(),
                    &[self.config.relay as u8],
                ],
            );
            if socket.send_to(&packet, self.config.server).is_err() {
                self.failures += 1;
            }
            let healthy = self
                .heard
                .is_some_and(|t| now.saturating_duration_since(t) < FALLBACK);
            self.next = now + Duration::from_secs(if healthy { 5 } else { 1 });
        }
        // One-way probes can arrive even when the guest cannot send a hello.
        if st.pongs != self.pongs {
            self.last_pong = now;
            self.pongs = st.pongs;
        }
        if self.role == 1
            && self.allowed
            && now.saturating_duration_since(self.last_pong.max(self.since).max(self.last_switch))
                >= FALLBACK
        {
            self.relay = !self.relay;
            self.last_switch = now;
            self.changes += 1;
        }
        st.coordinator = Some(match self.last_reply {
            None => "No authenticated reply",
            Some(t) if now.saturating_duration_since(t) >= LEASE => "Registration stale",
            _ if self.peer.is_none() => "Waiting for peer",
            _ => "Registered",
        });
        st.route = Some(if self.peer.is_none() {
            "Discovering"
        } else if self.relay {
            "Relay"
        } else {
            "Direct UDP"
        });
        st.relay_allowed = self.allowed;
        st.route_changes = self.changes;
        st.discarded_frames = self.rejected;
        st.registration_errors = self.failures;
    }
    pub fn ready(&self) -> bool {
        self.peer.is_some()
    }
    pub fn send(&mut self, socket: &UdpSocket, data: &[u8]) -> io::Result<usize> {
        let Some((peer, addr)) = self.peer else {
            return Ok(0);
        };
        self.seq += 1;
        let packet = seal(
            &self.config.key,
            2,
            self.role,
            &[
                &self.id.to_be_bytes(),
                &peer.to_be_bytes(),
                &self.seq.to_be_bytes(),
                data,
            ],
        );
        socket.send_to(&packet, if self.relay { self.config.server } else { addr })
    }
    pub fn receive<'a>(
        &mut self,
        from: SocketAddr,
        data: &'a [u8],
    ) -> Option<(SocketAddr, &'a [u8])> {
        let Some((kind, role, p)) = open(&self.config.key, data) else {
            self.rejected += 1;
            return None;
        };
        let via = from == self.config.server;
        if via
            && kind == 1
            && role == self.role
            && matches!(p.len(), 16 | 31)
            && self.request != 0
            && number(p) == self.request
            && number(&p[8..]) == self.id
        {
            self.request = 0;
            self.last_reply = Some(Instant::now());
            if p.len() == 16 {
                if self.heard.is_none_or(|t| t.elapsed() >= LEASE) {
                    self.peer = None;
                    self.allowed = false;
                    self.relay = false;
                }
                return None;
            }
            let id = number(&p[16..]);
            let addr = SocketAddr::new(
                Ipv4Addr::new(p[24], p[25], p[26], p[27]).into(),
                u16::from_be_bytes([p[28], p[29]]),
            );
            if !valid(addr) || addr == self.config.server {
                return None;
            }
            if self.peer != Some((id, addr)) {
                if self.peer.is_some() {
                    self.changes += 1
                }
                if self.identity != Some(id) {
                    self.identity = Some(id);
                    self.window = Window::default();
                }
                self.peer = Some((id, addr));
                self.since = Instant::now();
                self.heard = None;
                self.relay = false;
            }
            self.allowed = self.config.relay && p[30] == 1;
            if !self.allowed {
                self.relay = false
            }
            return None;
        }
        if kind == 2
            && role != self.role
            && p.len() > 24
            && let Some((id, addr)) = self.peer
            && (if via { self.allowed } else { from == addr })
            && number(p) == id
            && number(&p[8..]) == self.id
            && self.window.accept(number(&p[16..]))
        {
            self.heard = Some(Instant::now());
            if self.role == 0 && self.relay != via {
                self.relay = via;
                self.changes += 1
            }
            return Some((self.config.server, &p[24..]));
        }
        self.rejected += 1;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authenticated_frames_reject_replays_tampering_and_old_sessions() {
        let server = "127.0.0.1:1001".parse().unwrap();
        let addr = "127.0.0.1:1002".parse().unwrap();
        let mut route = Route::new(
            Config {
                server,
                key: [1; 32],
                relay: false,
            },
            true,
        )
        .unwrap();
        route.peer = Some((42, addr));
        let id = route.id;
        let frame = |n: u64, peer: u64| {
            seal(
                &[1; 32],
                2,
                1,
                &[
                    &peer.to_be_bytes(),
                    &id.to_be_bytes(),
                    &n.to_be_bytes(),
                    b"test",
                ],
            )
        };
        let mut bad = frame(1, 42);
        bad[31] ^= 1;
        assert!(route.receive(addr, &bad).is_none());
        assert!(route.receive(server, &frame(1, 42)).is_none());
        assert!(route.receive(addr, &frame(1, 43)).is_none());
        for n in [2, 1, 131] {
            assert!(route.receive(addr, &frame(n, 42)).is_some());
            assert!(route.receive(addr, &frame(n, 42)).is_none());
        }
        assert!(route.receive(addr, &frame(3, 42)).is_none());
    }
    #[test]
    fn one_way_probes_cannot_prevent_relay_and_pongs_hold_route() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut r = Route::new(
            Config {
                server: socket.local_addr().unwrap(),
                key: [2; 32],
                relay: true,
            },
            false,
        )
        .unwrap();
        let mut stats = NetStats::default();
        r.peer = Some((1, "127.0.0.1:1001".parse().unwrap()));
        r.allowed = true;
        let now = Instant::now() + FALLBACK;
        r.heard = Some(now);
        r.tick(&socket, now, &mut stats);
        assert!(r.relay);
        stats.pongs += 1;
        r.tick(&socket, now + FALLBACK, &mut stats);
        assert!(r.relay);
        r.tick(&socket, now + FALLBACK * 2, &mut stats);
        assert!(!r.relay);
    }
}
