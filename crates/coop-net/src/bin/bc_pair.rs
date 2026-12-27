//! Self-hosted UDP rendezvous for a single private pair.
use coop_net::assist::{Coordinator, LIMIT, pair_key};
use std::{io, net::UdpSocket};
fn main() -> io::Result<()> {
    let arg = std::env::args().nth(1).unwrap_or_default();
    if arg == "key" {
        let mut key = [0; 32];
        getrandom::fill(&mut key).map_err(io::Error::other)?;
        println!("{}", blake3::Hash::from_bytes(key).to_hex());
        return Ok(());
    }
    let addr = arg
        .parse::<std::net::SocketAddrV4>()
        .map_err(|_| io::Error::other("Usage: bc_pair key | bc_pair <bind IPv4:port>"))?;
    let relay = std::env::var("BC_RELAY").as_deref() == Ok("1");
    let mut server = Coordinator::new(pair_key()?, relay);
    let socket = UdpSocket::bind(addr)?;
    eprintln!(
        "Listening on {}, relay enabled = {relay}",
        socket.local_addr()?
    );
    let mut buf = [0; LIMIT + 1];
    loop {
        match socket.recv_from(&mut buf) {
            Ok((len, from)) => {
                let _ = server.process(&socket, from, &buf[..len]);
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionRefused
                        | io::ErrorKind::Interrupted
                ) || e.raw_os_error() == Some(10040) =>
            {
                continue;
            }
            Err(e) => return Err(e),
        }
    }
}
