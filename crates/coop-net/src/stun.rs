//! Optional IPv4 Binding probes on the game socket. Results are diagnostic only.
use crate::NetStats;
use std::{
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    time::{Duration, Instant},
};
const COOKIE: u32 = 0x2112a442;
struct Probe {
    server: SocketAddr,
    request: [u8; 20],
    result: Option<SocketAddr>,
    attempt: u32,
    next: Instant,
}
#[derive(Default)]
pub(crate) struct Discovery(Vec<Probe>);

impl Discovery {
    pub fn new(servers: &[SocketAddr]) -> std::io::Result<Self> {
        let mut probes = Vec::new();
        for &server in servers {
            if !crate::assist::valid(server)
                || probes.len() == 2
                || probes.iter().any(|p: &Probe| p.server == server)
            {
                return Err(std::io::Error::other(
                    "Use one or two distinct IPv4 STUN addresses with ports",
                ));
            }
            let mut request = [0; 20];
            request[1] = 1;
            request[4..8].copy_from_slice(&COOKIE.to_be_bytes());
            getrandom::fill(&mut request[8..]).map_err(std::io::Error::other)?;
            probes.push(Probe {
                server,
                request,
                result: None,
                attempt: 0,
                next: Instant::now(),
            });
        }
        Ok(Self(probes))
    }
    pub fn tick(&mut self, socket: &UdpSocket, now: Instant, stats: &mut NetStats) {
        if self.0.is_empty() {
            return;
        }
        for p in &mut self.0 {
            if now < p.next {
                continue;
            }
            if p.attempt == 4 || p.result.is_some() {
                if getrandom::fill(&mut p.request[8..]).is_err() {
                    continue;
                }
                p.attempt = 0;
                p.result = None;
            }
            if socket.send_to(&p.request, p.server).is_err() {
                stats.discovery_errors += 1;
            }
            p.attempt += 1;
            p.next = now
                + if p.attempt == 4 {
                    Duration::from_secs(45)
                } else {
                    Duration::from_millis(500 << (p.attempt - 1))
                };
        }
        stats.mapped = self.0.iter().find_map(|p| p.result);
        let mut results = self.0.iter().filter_map(|p| p.result);
        stats.mapping = Some(match (results.next(), results.next()) {
            (Some(a), Some(b)) if a == b => "Same at both servers",
            (Some(_), Some(_)) => "Varies by destination",
            (Some(_), None) => "One observation",
            _ if self.0.iter().all(|p| {
                p.attempt == 4 && p.next.saturating_duration_since(now) < Duration::from_secs(43)
            }) =>
            {
                "No STUN reply"
            }
            _ => "Probing",
        });
    }
    pub fn receive(&mut self, from: SocketAddr, data: &[u8]) -> bool {
        let Some(p) = self.0.iter_mut().find(|p| p.server == from) else {
            return false;
        };
        if data.get(4..8) != Some(&COOKIE.to_be_bytes()) {
            return false;
        }
        if p.attempt > 0
            && p.result.is_none()
            && let Some(a) = binding(data, &p.request)
        {
            p.result = Some(a);
            p.next = Instant::now() + Duration::from_secs(45);
        }
        true
    }
}
fn binding(data: &[u8], request: &[u8; 20]) -> Option<SocketAddr> {
    if data.len() < 20
        || data[..2] != [1, 1]
        || data[4..20] != request[4..]
        || u16::from_be_bytes([data[2], data[3]]) as usize != data.len() - 20
    {
        return None;
    }
    let mut attrs = &data[20..];
    let mut result = None;
    while !attrs.is_empty() {
        let [a, b, c, d, ..] = *attrs else {
            return None;
        };
        let size = u16::from_be_bytes([c, d]) as usize;
        let value = attrs.get(4..4 + size)?;
        attrs = attrs.get(4 + size.next_multiple_of(4)..)?;
        if [a, b] == [0, 32] {
            let [_, 1, h, l, w, x, y, z] = *value else {
                return None;
            };
            let port = u16::from_be_bytes([h, l]) ^ 0x2112;
            let ip = Ipv4Addr::from(u32::from_be_bytes([w, x, y, z]) ^ COOKIE);
            let addr = SocketAddr::new(ip.into(), port);
            if !crate::assist::valid(addr) || result.is_some() {
                return None;
            }
            result = Some(addr);
        }
    }
    result
}
