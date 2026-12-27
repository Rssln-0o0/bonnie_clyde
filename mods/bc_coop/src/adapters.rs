//! Enumerate only on opening the address list or explicitly refreshing it.
use std::net::Ipv4Addr;

pub fn addresses() -> Vec<(String, Ipv4Addr)> {
    let mut out = Vec::new();
    #[cfg(windows)]
    enumerate(&mut out);
    if out.is_empty()
        && let Some(std::net::IpAddr::V4(ip)) = coop_net::lan_address()
    {
        out.push(("Default route".into(), ip));
    }
    prioritize(&mut out);
    out
}

fn prioritize(rows: &mut Vec<(String, Ipv4Addr)>) {
    rows.sort_by_key(|(name, ip)| (!name.to_ascii_lowercase().contains("radmin"), *ip));
    let mut seen = std::collections::HashSet::new();
    rows.retain(|(_, ip)| seen.insert(*ip));
}

#[cfg(test)]
#[test]
fn radmin_first_even_if_an_address_is_duplicated() {
    let vpn = Ipv4Addr::new(26, 1, 2, 3);
    let mut rows = vec![
        ("Wi-Fi".into(), Ipv4Addr::new(10, 0, 0, 1)),
        ("Alias".into(), vpn),
        ("Radmin VPN".into(), vpn),
    ];
    prioritize(&mut rows);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], ("Radmin VPN".into(), vpn));
}

#[cfg(windows)]
fn enumerate(out: &mut Vec<(String, Ipv4Addr)>) {
    use windows_sys::Win32::{
        NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
        Networking::WinSock::{AF_INET, SOCKADDR_IN},
    };
    let mut size = 16384u32;
    for _ in 0..3 {
        if size == 0 || size > 4 * 1024 * 1024 {
            return;
        }
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let first = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: aligned owned buffer covers size bytes. Windows links
        // records inside it on success. No pointer escapes this scope.
        unsafe {
            let result = GetAdaptersAddresses(
                AF_INET.into(),
                GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER,
                std::ptr::null(),
                first,
                &mut size,
            );
            if result == 111 {
                continue;
            }
            if result != 0 {
                return;
            }
            let mut ptr = first;
            while let Some(a) = ptr.as_ref() {
                ptr = a.Next;
                if a.OperStatus != IfOperStatusUp || a.FriendlyName.is_null() {
                    continue;
                }
                let mut len = 0;
                while len < 80 && *a.FriendlyName.add(len) != 0 {
                    len += 1
                }
                let label =
                    String::from_utf16_lossy(std::slice::from_raw_parts(a.FriendlyName, len));
                let mut u = a.FirstUnicastAddress;
                while let Some(addr) = u.as_ref() {
                    u = addr.Next;
                    if addr.Address.iSockaddrLength < size_of::<SOCKADDR_IN>() as i32 {
                        continue;
                    }
                    let Some(sock) = addr.Address.lpSockaddr.cast::<SOCKADDR_IN>().as_ref() else {
                        continue;
                    };
                    if sock.sin_family != AF_INET {
                        continue;
                    }
                    let ip = Ipv4Addr::from(sock.sin_addr.S_un.S_addr.to_ne_bytes());
                    if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() {
                        out.push((label.clone(), ip));
                    }
                }
            }
        }
        return;
    }
}
#[cfg(test)]
#[test]
fn adapter_snapshot_contains_only_usable_addresses() {
    let list = addresses();
    assert!(
        list.iter()
            .all(|(_, ip)| !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified())
    );
    println!("{} eligible addresses", list.len());
}
