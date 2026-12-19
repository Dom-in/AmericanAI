//! Server-side request forgery protection.
//!
//! Every URL an employee asks for, and every redirect hop, goes through three
//! checks, all in code and none of them advisory:
//!
//! 1. [`check_url`]: scheme, embedded credentials, port, and the host as
//!    written (IP literals and internal host names).
//! 2. [`resolve_and_check`]: the host is resolved and *every* returned address
//!    is classified. One blocked address rejects the request, so a name with a
//!    public and a private record cannot be used to slip through.
//! 3. Pinning: the caller connects only to the addresses returned by step 2
//!    (see `fetch::Fetcher`), so a second DNS answer cannot replace them.

use crate::BrowserError;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use url::{Host, Url};

/// Why a URL or address was refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockReason {
    Scheme(String),
    Credentials,
    Port(u16),
    NoHost,
    Loopback,
    Private,
    LinkLocal,
    Cgnat,
    Multicast,
    Unspecified,
    Broadcast,
    Ipv4Mapped,
    /// NAT64, 6to4, Teredo and IPv4-compatible IPv6: addresses that tunnel to an IPv4 address.
    TransitionAddress,
    CloudMetadata,
    Documentation,
    Reserved,
    /// Single-label names and internal suffixes (`.internal`, `.local`, ...).
    InternalHostname,
    HttpsDowngrade,
    /// The name resolved to no addresses.
    NoAddresses,
}

impl fmt::Display for BlockReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scheme(s) => write!(f, "scheme {s:?} is not http or https"),
            Self::Credentials => f.write_str("credentials in the URL are not allowed"),
            Self::Port(p) => write!(f, "port {p} is not allowed"),
            Self::NoHost => f.write_str("the URL has no host"),
            Self::Loopback => f.write_str("loopback address"),
            Self::Private => f.write_str("private network address"),
            Self::LinkLocal => f.write_str("link-local address"),
            Self::Cgnat => f.write_str("carrier-grade NAT address"),
            Self::Multicast => f.write_str("multicast address"),
            Self::Unspecified => f.write_str("unspecified address"),
            Self::Broadcast => f.write_str("broadcast address"),
            Self::Ipv4Mapped => f.write_str("IPv4-mapped IPv6 address"),
            Self::TransitionAddress => {
                f.write_str("IPv6 transition address embedding an IPv4 address")
            }
            Self::CloudMetadata => f.write_str("cloud metadata endpoint"),
            Self::Documentation => f.write_str("documentation address range"),
            Self::Reserved => f.write_str("reserved address range"),
            Self::InternalHostname => f.write_str("internal host name"),
            Self::HttpsDowngrade => f.write_str("redirect from https to http"),
            Self::NoAddresses => f.write_str("the host resolved to no addresses"),
        }
    }
}

/// What the network layer may reach. The default reaches the public internet
/// on ports 80 and 443 only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkPolicy {
    /// Permit loopback addresses (127.0.0.0/8, ::1, `localhost`). Exists for
    /// tests and for explicitly configured local tools. Nothing else that is
    /// blocked becomes reachable through this switch.
    pub allow_loopback: bool,
    /// Ports allowed in addition to 80 and 443.
    pub extra_ports: Vec<u16>,
    /// Permit any port. Intended for tests against ephemeral loopback ports.
    pub allow_any_port: bool,
    /// Permit a redirect from https to http.
    pub allow_https_downgrade: bool,
}

impl NetworkPolicy {
    /// Loopback on any port. For tests against local servers only.
    pub fn loopback_for_tests() -> Self {
        Self {
            allow_loopback: true,
            extra_ports: Vec::new(),
            allow_any_port: true,
            allow_https_downgrade: false,
        }
    }

    fn port_allowed(&self, port: u16) -> bool {
        self.allow_any_port || port == 80 || port == 443 || self.extra_ports.contains(&port)
    }
}

/// Well-known metadata service addresses. Most also fall in a blocked range;
/// they are listed so the refusal names the real reason.
const METADATA_V4: [Ipv4Addr; 4] = [
    Ipv4Addr::new(169, 254, 169, 254), // AWS, Azure, GCP, DigitalOcean, OpenStack
    Ipv4Addr::new(169, 254, 170, 2),   // AWS ECS task metadata
    Ipv4Addr::new(100, 100, 100, 200), // Alibaba Cloud
    Ipv4Addr::new(192, 0, 0, 192),     // Oracle Cloud
];
const METADATA_V6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254); // AWS IMDS over IPv6
const METADATA_HOSTS: [&str; 4] = [
    "metadata.google.internal",
    "metadata.goog",
    "metadata.azure.internal",
    "instance-data.ec2.internal",
];
const INTERNAL_SUFFIXES: [&str; 8] = [
    ".internal",
    ".local",
    ".lan",
    ".intranet",
    ".corp",
    ".home",
    ".home.arpa",
    ".localdomain",
];

/// Classify an address. `None` means publicly routable as far as this table knows.
pub fn classify_ip(ip: IpAddr) -> Option<BlockReason> {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => classify_v6(v6),
    }
}

fn classify_v4(ip: Ipv4Addr) -> Option<BlockReason> {
    let o = ip.octets();
    if METADATA_V4.contains(&ip) {
        return Some(BlockReason::CloudMetadata);
    }
    let reason = match o {
        [0, ..] => BlockReason::Unspecified,
        [127, ..] => BlockReason::Loopback,
        [10, ..] => BlockReason::Private,
        [172, b, ..] if (16..=31).contains(&b) => BlockReason::Private,
        [192, 168, ..] => BlockReason::Private,
        [169, 254, ..] => BlockReason::LinkLocal,
        [100, b, ..] if (64..=127).contains(&b) => BlockReason::Cgnat,
        [255, 255, 255, 255] => BlockReason::Broadcast,
        [a, ..] if (224..=239).contains(&a) => BlockReason::Multicast,
        [a, ..] if a >= 240 => BlockReason::Reserved,
        [192, 0, 0, _] => BlockReason::Reserved, // IETF protocol assignments
        [192, 88, 99, _] => BlockReason::Reserved, // deprecated 6to4 relay anycast
        [198, b, ..] if b == 18 || b == 19 => BlockReason::Reserved, // benchmarking
        [192, 0, 2, _] | [198, 51, 100, _] | [203, 0, 113, _] => BlockReason::Documentation,
        _ => return None,
    };
    Some(reason)
}

fn classify_v6(ip: Ipv6Addr) -> Option<BlockReason> {
    let s = ip.segments();
    if ip.is_unspecified() {
        return Some(BlockReason::Unspecified);
    }
    if ip.is_loopback() {
        return Some(BlockReason::Loopback);
    }
    // ::ffff:a.b.c.d. Blocked outright, whatever the embedded address is: a
    // mapped address is never needed to reach a public site and is a classic
    // way around IPv4-only filters.
    if s[..5] == [0, 0, 0, 0, 0] && s[5] == 0xffff {
        return Some(BlockReason::Ipv4Mapped);
    }
    if ip == METADATA_V6 {
        return Some(BlockReason::CloudMetadata);
    }
    // IPv4-compatible (::a.b.c.d), NAT64 (64:ff9b::/96, 64:ff9b:1::/48), 6to4 (2002::/16), Teredo (2001::/32).
    if s[..6] == [0, 0, 0, 0, 0, 0]
        || (s[0] == 0x0064 && s[1] == 0xff9b)
        || s[0] == 0x2002
        || (s[0] == 0x2001 && s[1] == 0)
    {
        return Some(BlockReason::TransitionAddress);
    }
    if s[0] & 0xfe00 == 0xfc00 {
        return Some(BlockReason::Private); // unique local fc00::/7
    }
    if s[0] & 0xffc0 == 0xfe80 {
        return Some(BlockReason::LinkLocal);
    }
    if s[0] & 0xffc0 == 0xfec0 {
        return Some(BlockReason::Private); // deprecated site-local
    }
    if s[0] & 0xff00 == 0xff00 {
        return Some(BlockReason::Multicast);
    }
    if s[0] == 0x2001 && s[1] == 0x0db8 {
        return Some(BlockReason::Documentation);
    }
    if s[..4] == [0x0100, 0, 0, 0] {
        return Some(BlockReason::Reserved); // discard-only 100::/64
    }
    None
}

/// Apply the policy to one address.
pub fn check_ip(ip: IpAddr, policy: &NetworkPolicy) -> Result<(), BlockReason> {
    match classify_ip(ip) {
        None => Ok(()),
        Some(BlockReason::Loopback) if policy.allow_loopback => Ok(()),
        Some(reason) => Err(reason),
    }
}

fn check_hostname(name: &str, policy: &NetworkPolicy) -> Result<(), BlockReason> {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() {
        return Err(BlockReason::NoHost);
    }
    if name == "localhost" || name.ends_with(".localhost") {
        // Still resolved and address-checked afterwards.
        return if policy.allow_loopback {
            Ok(())
        } else {
            Err(BlockReason::Loopback)
        };
    }
    if METADATA_HOSTS.contains(&name.as_str()) {
        return Err(BlockReason::CloudMetadata);
    }
    if !name.contains('.') || INTERNAL_SUFFIXES.iter().any(|s| name.ends_with(s)) {
        return Err(BlockReason::InternalHostname);
    }
    Ok(())
}

/// Static checks on a URL: scheme, credentials, port and the host as written.
/// Does not resolve names; see [`resolve_and_check`].
pub fn check_url(url: &Url, policy: &NetworkPolicy) -> Result<(), BlockReason> {
    match url.scheme() {
        "http" | "https" => {}
        other => return Err(BlockReason::Scheme(other.to_string())),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(BlockReason::Credentials);
    }
    let port = url.port_or_known_default().ok_or(BlockReason::NoHost)?;
    if !policy.port_allowed(port) {
        return Err(BlockReason::Port(port));
    }
    match url.host() {
        None => Err(BlockReason::NoHost),
        Some(Host::Ipv4(ip)) => check_ip(IpAddr::V4(ip), policy),
        Some(Host::Ipv6(ip)) => check_ip(IpAddr::V6(ip), policy),
        Some(Host::Domain(name)) => check_hostname(name, policy),
    }
}

/// Name resolution seam, so tests can prove the post-resolution check without real DNS.
#[async_trait]
pub trait Resolver: Send + Sync {
    async fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<IpAddr>>;
}

/// The operating system resolver.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemResolver;

#[async_trait]
impl Resolver for SystemResolver {
    async fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<IpAddr>> {
        let addrs = tokio::net::lookup_host((host, port)).await?;
        Ok(addrs.map(|a| a.ip()).collect())
    }
}

/// A host whose addresses have passed the policy. Connections must use exactly these addresses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedTarget {
    pub host: String,
    pub port: u16,
    pub addrs: Vec<SocketAddr>,
    /// True when the URL held an IP literal (nothing was resolved).
    pub ip_literal: bool,
}

/// Run the static checks, resolve the host and check every resolved address.
pub async fn resolve_and_check(
    url: &Url,
    policy: &NetworkPolicy,
    resolver: &dyn Resolver,
) -> Result<PinnedTarget, BrowserError> {
    let blocked = |reason: BlockReason| BrowserError::Blocked {
        url: url.to_string(),
        reason,
    };
    check_url(url, policy).map_err(blocked)?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| blocked(BlockReason::NoHost))?;
    match url.host() {
        None => Err(blocked(BlockReason::NoHost)),
        Some(Host::Ipv4(ip)) => Ok(PinnedTarget {
            host: ip.to_string(),
            port,
            addrs: vec![SocketAddr::new(IpAddr::V4(ip), port)],
            ip_literal: true,
        }),
        Some(Host::Ipv6(ip)) => Ok(PinnedTarget {
            host: ip.to_string(),
            port,
            addrs: vec![SocketAddr::new(IpAddr::V6(ip), port)],
            ip_literal: true,
        }),
        Some(Host::Domain(name)) => {
            let ips = resolver
                .resolve(name, port)
                .await
                .map_err(|e| BrowserError::Dns {
                    host: name.to_string(),
                    message: e.to_string(),
                })?;
            if ips.is_empty() {
                return Err(blocked(BlockReason::NoAddresses));
            }
            for ip in &ips {
                check_ip(*ip, policy).map_err(blocked)?;
            }
            let addrs = ips
                .into_iter()
                .map(|ip| SocketAddr::new(ip, port))
                .collect();
            Ok(PinnedTarget {
                host: name.to_string(),
                port,
                addrs,
                ip_literal: false,
            })
        }
    }
}

#[cfg(test)]
mod tests;
