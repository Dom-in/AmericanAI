//! Which addresses of this computer the Bridge may use.
//!
//! The Bridge is meant for the owner's home or office network. It listens on
//! one address the owner chose, never on all of them, and only on a private
//! one: such an address is not reachable from the internet. Devices dial
//! private addresses only, too, so a mistyped or malicious code cannot make
//! this computer connect to a host on the internet.

use crate::error::{BridgeError, BridgeResult};
use serde::Serialize;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

/// One address of this computer in a private network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LocalAddress {
    pub ip: Ipv4Addr,
    /// Name of the network adapter, e.g. `Ethernet` or `Wi-Fi`.
    pub adapter: String,
    /// The one this computer reaches other networks through; usually the
    /// home network rather than a virtual adapter.
    pub main: bool,
}

/// An address the Bridge may listen on or dial: a private IPv4 address
/// (10.x, 172.16-31.x, 192.168.x) or this computer itself.
pub fn is_allowed(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_loopback()
}

/// Read `ip:port` and refuse everything [`is_allowed`] does not allow.
pub fn parse_address(text: &str) -> BridgeResult<SocketAddr> {
    let address: SocketAddr = text
        .trim()
        .parse()
        .map_err(|_| BridgeError::Invalid(format!("{text:?} is not an address like ip:port")))?;
    match address.ip() {
        IpAddr::V4(ip) if is_allowed(ip) && address.port() != 0 => Ok(address),
        _ => Err(BridgeError::Invalid(format!(
            "{address} is not an address in a home network"
        ))),
    }
}

/// This computer's private addresses, the main one first.
pub fn local_addresses() -> Vec<LocalAddress> {
    let main = route_address();
    let networks = match sysinfo::Networks::new_with_refreshed_list() {
        Ok(networks) => networks,
        Err(e) => {
            tracing::error!(error = %e, "this computer's addresses could not be read");
            return Vec::new();
        }
    };
    let mut found: Vec<LocalAddress> = networks
        .iter()
        .flat_map(|(adapter, data)| {
            data.ip_networks().iter().filter_map(|n| match n.addr {
                IpAddr::V4(ip) if ip.is_private() => Some(LocalAddress {
                    ip,
                    adapter: adapter.to_string_lossy().into_owned(),
                    main: Some(ip) == main,
                }),
                _ => None,
            })
        })
        .collect();
    found.sort_by(|a, b| (!a.main, &a.adapter, a.ip).cmp(&(!b.main, &b.adapter, b.ip)));
    found.dedup_by_key(|a| a.ip);
    found
}

/// The address the system would use towards other networks. Connecting a UDP
/// socket only looks up the route; nothing is sent (and 192.0.2.1 is an
/// address reserved for documentation).
fn route_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_private_addresses_are_used() {
        for good in ["192.168.1.20:47873", " 10.0.0.2:1 ", "127.0.0.1:9000"] {
            assert!(parse_address(good).is_ok(), "{good}");
        }
        for bad in [
            "8.8.8.8:47873",
            "0.0.0.0:47873",
            "192.168.1.20:0",
            "192.168.1.20",
            "172.32.0.1:5",
            "169.254.1.1:5",
            "[::1]:5",
            "example.com:80",
            "",
        ] {
            assert!(parse_address(bad).is_err(), "{bad}");
        }
        assert!(local_addresses().iter().all(|a| is_allowed(a.ip)));
    }
}
