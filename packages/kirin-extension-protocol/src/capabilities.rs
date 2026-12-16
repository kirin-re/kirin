//! Scoped WASI 0.3 network and filesystem capability types and policy matching.

use crate::preferences::FsAccess;
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::PathBuf,
};

/// Maximum fixed HTTP hosts an extension manifest may declare.
pub const MAX_HTTP_HOSTS: usize = 64;

/// Maximum fixed raw socket endpoints an extension manifest may declare.
pub const MAX_SOCKET_ENDPOINTS: usize = 32;

/// Transport protocol allowed for a raw [`SocketEndpoint`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SocketProtocol {
    Tcp,
    Udp,
    Any,
}

/// Raw TCP/UDP endpoint requested by an extension.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SocketEndpoint {
    /// Hostname or IP literal (e.g. `"127.0.0.1"`, `"localhost"`, `"192.168.1.50"`).
    pub host: String,
    /// Specific port, or `None` for any port on `host`.
    pub port: Option<u16>,
    /// Allowed transport protocol.
    pub protocol: SocketProtocol,
    /// Whether the extension may also bind/listen on this endpoint.
    pub allow_bind: bool,
}

impl SocketEndpoint {
    /// Returns a human-readable summary of this endpoint for prompts and settings.
    pub fn display_label(&self) -> String {
        let proto = match self.protocol {
            SocketProtocol::Tcp => "TCP",
            SocketProtocol::Udp => "UDP",
            SocketProtocol::Any => "TCP/UDP",
        };
        let port = match self.port {
            Some(p) => p.to_string(),
            None => "*".to_owned(),
        };
        let bind = if self.allow_bind {
            " (connect & bind)"
        } else {
            ""
        };
        format!("{proto} {}:{port}{bind}", self.host)
    }
}

/// Fixed WASI 0.3 network capabilities declared in an extension's manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// Fixed allowed HTTP(S) hosts (`host` or `host:port`, optional leading `*.` wildcard).
    #[serde(default)]
    pub http_hosts: Vec<String>,
    /// Fixed allowed raw TCP/UDP endpoints.
    #[serde(default)]
    pub socket_endpoints: Vec<SocketEndpoint>,
}

impl Capabilities {
    /// Returns `true` if no fixed network capabilities are declared.
    pub fn is_empty(&self) -> bool {
        self.http_hosts.is_empty() && self.socket_endpoints.is_empty()
    }
}

/// Effective network policy enforced by `kirin-extension-host` during a single run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NetworkPolicy {
    /// No network access (used during `manifest()` and when no network grants are active).
    #[default]
    DenyAll,
    /// Access limited to the explicitly granted HTTP hosts and raw socket endpoints.
    Scoped {
        http_hosts: Vec<String>,
        socket_endpoints: Vec<SocketEndpoint>,
    },
}

impl NetworkPolicy {
    /// Returns `NetworkPolicy::DenyAll` if both lists are empty, otherwise `NetworkPolicy::Scoped`.
    pub fn scoped(http_hosts: Vec<String>, socket_endpoints: Vec<SocketEndpoint>) -> Self {
        if http_hosts.is_empty() && socket_endpoints.is_empty() {
            Self::DenyAll
        } else {
            Self::Scoped {
                http_hosts,
                socket_endpoints,
            }
        }
    }

    /// Returns `true` if `authority` (`host` or `host:port`) and `scheme` (`"http"` / `"https"`)
    /// are permitted by this policy.
    pub fn allows_http(&self, scheme: &str, authority: &str) -> bool {
        let Self::Scoped { http_hosts, .. } = self else {
            return false;
        };
        let (host, port) = split_authority(authority);
        if host.is_empty() {
            return false;
        }
        let scheme_ok = match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => is_loopback_host(host),
            _ => false,
        };
        if !scheme_ok {
            return false;
        }
        http_hosts
            .iter()
            .any(|pattern| host_matches_pattern(host, port, pattern))
    }

    /// Returns `true` if `http_hosts` explicitly allows connecting to a private/loopback IP.
    pub fn explicitly_allows_private_host(&self, authority: &str) -> bool {
        let Self::Scoped { http_hosts, .. } = self else {
            return false;
        };
        let (host, port) = split_authority(authority);
        if !is_loopback_host(host) && !host.parse::<IpAddr>().is_ok_and(is_private_or_special_ip) {
            return false;
        }
        http_hosts
            .iter()
            .any(|pattern| host_matches_pattern(host, port, pattern))
    }

    /// Returns `true` if this policy allows DNS resolution for raw sockets.
    pub fn allows_socket_dns(&self) -> bool {
        matches!(
            self,
            Self::Scoped {
                socket_endpoints,
               ..
            } if !socket_endpoints.is_empty()
        )
    }
}

/// One granted host directory mounted inside the guest at `/kirin/<key>`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GrantedDirectory {
    /// Preference key; mounted at `/kirin/<key>`.
    pub key: String,
    /// Resolved host directory path.
    pub host_path: PathBuf,
    /// Read-only or read-write access.
    pub access: FsAccess,
}

/// Effective filesystem policy passed on `Load` to `kirin-extension-host`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilesystemPolicy {
    /// No preopens (used during `manifest()` and when no directory grants are active).
    #[default]
    None,
    /// Only explicitly granted `/kirin/<key>` directories.
    Scoped(Vec<GrantedDirectory>),
}

impl FilesystemPolicy {
    /// Returns `FilesystemPolicy::None` if `directories` is empty, otherwise `Scoped`.
    pub fn scoped(mut directories: Vec<GrantedDirectory>) -> Self {
        if directories.is_empty() {
            Self::None
        } else {
            directories.sort();
            Self::Scoped(directories)
        }
    }
}

/// Validates an HTTP host allowlist pattern (`host`, `host:port`, or `*.domain[:port]`).
pub fn validate_http_host_pattern(pattern: &str) -> Result<(), String> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Err("HTTP host pattern cannot be empty".into());
    }
    if trimmed.contains("://")
        || trimmed.contains('/')
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return Err(format!(
            "HTTP host pattern {pattern:?} must be host[:port], without scheme or path"
        ));
    }
    let (host, port_part) = split_authority_raw(trimmed)?;
    if host.is_empty() {
        return Err(format!(
            "HTTP host pattern {pattern:?} is missing a hostname"
        ));
    }
    if let Some(rest) = host.strip_prefix("*.") {
        if rest.is_empty() || rest.contains('*') || !rest.contains('.') {
            return Err(format!(
                "HTTP wildcard pattern {pattern:?} must have at least two domain labels after '*.'"
            ));
        }
    } else if host.contains('*') {
        return Err(format!(
            "HTTP host pattern {pattern:?} may only use '*' as a leading '*.' wildcard"
        ));
    }
    if let Some(p) = port_part {
        p.parse::<u16>()
            .map_err(|_| format!("invalid port in HTTP host pattern {pattern:?}"))?;
    }
    Ok(())
}

/// Extracts a normalized `host[:port]` authority from a validated `http://` or `https://` URL.
///
/// Rejects URLs with non-HTTP(S) schemes, missing hosts, whitespace, or userinfo (`user@host`).
pub fn extract_url_authority(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .ok_or_else(|| "URL must start with https:// or http://".to_owned())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err("URL is missing a host".into());
    }
    if authority.contains('@') {
        return Err("URL must not contain userinfo (user@host)".into());
    }
    if authority.chars().any(char::is_whitespace) {
        return Err("URL must not contain whitespace".into());
    }
    let (host, port_part) = split_authority_raw(authority)?;
    if host.is_empty() {
        return Err("URL is missing a host".into());
    }
    let port = match port_part {
        Some(p) => Some(
            p.parse::<u16>()
                .map_err(|_| "URL has an invalid port".to_owned())?,
        ),
        None => None,
    };
    let lower_host = host.to_ascii_lowercase();
    Ok(match port {
        Some(p) if lower_host.contains(':') => format!("[{lower_host}]:{p}"),
        Some(p) => format!("{lower_host}:{p}"),
        None if lower_host.contains(':') => format!("[{lower_host}]"),
        None => lower_host,
    })
}

/// Returns `true` if `host` (lowercase) is a loopback name or address.
pub fn is_loopback_host(host: &str) -> bool {
    let h = host
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") {
        return true;
    }
    h.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Returns `true` if `ip` is loopback, private, link-local, unspecified, or cloud-metadata.
pub fn is_private_or_special_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_or_special_v4(v4),
        IpAddr::V6(v6) => is_private_or_special_v6(v6),
    }
}

fn is_private_or_special_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        // CGNAT 100.64.0.0/10
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64)
}

fn is_private_or_special_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_private_or_special_v4(v4);
    }
    let segs = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // Unique local fc00::/7
        || (segs[0] & 0xfe00) == 0xfc00
        // Link-local fe80::/10
        || (segs[0] & 0xffc0) == 0xfe80
}

/// Splits an authority string (`host`, `host:port`, `[::1]`, `[::1]:8080`) into `(host, port)`.
pub fn split_authority(authority: &str) -> (&str, Option<u16>) {
    match split_authority_raw(authority) {
        Ok((host, port)) => (host, port.and_then(|p| p.parse::<u16>().ok())),
        Err(_) => ("", None),
    }
}

fn split_authority_raw(authority: &str) -> Result<(&str, Option<&str>), String> {
    if let Some(after_open) = authority.strip_prefix('[') {
        let close = after_open
            .find(']')
            .ok_or_else(|| format!("unclosed IPv6 bracket in {authority:?}"))?;
        let host = &after_open[..close];
        let rest = &after_open[close + 1..];
        if rest.is_empty() {
            Ok((host, None))
        } else if let Some(port) = rest.strip_prefix(':') {
            Ok((host, Some(port)))
        } else {
            Err(format!("invalid authority {authority:?}"))
        }
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if host.contains(':') {
            return Err(format!("IPv6 address must be bracketed in {authority:?}"));
        }
        Ok((host, Some(port)))
    } else {
        Ok((authority, None))
    }
}

/// Checks whether `(host, port)` matches an allowlist `pattern` (`host[:port]` or `*.domain[:port]`).
pub fn host_matches_pattern(host: &str, port: Option<u16>, pattern: &str) -> bool {
    let (pat_host, pat_port) = split_authority(pattern);
    if pat_host.is_empty() {
        return false;
    }
    if let Some(required_port) = pat_port
        && port != Some(required_port)
    {
        return false;
    }
    let host_l = host
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    let pat_l = pat_host
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    if let Some(suffix) = pat_l.strip_prefix("*.") {
        host_l.len() > suffix.len() + 1
            && host_l.ends_with(suffix)
            && host_l.as_bytes()[host_l.len() - suffix.len() - 1] == b'.'
    } else {
        host_l == pat_l
    }
}

/// Checks whether a resolved `SocketAddr` and operation match a [`SocketEndpoint`].
pub fn socket_addr_matches_endpoint(
    addr: SocketAddr,
    is_tcp: bool,
    is_bind: bool,
    endpoint: &SocketEndpoint,
    resolved_ips: &[IpAddr],
) -> bool {
    if is_bind && !endpoint.allow_bind {
        return false;
    }
    let proto_ok = match endpoint.protocol {
        SocketProtocol::Tcp => is_tcp,
        SocketProtocol::Udp => !is_tcp,
        SocketProtocol::Any => true,
    };
    if !proto_ok {
        return false;
    }
    if let Some(port) = endpoint.port
        && addr.port() != port
    {
        return false;
    }
    resolved_ips.contains(&addr.ip())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_policy_checks_scheme_hosts_wildcards_and_loopback() {
        let policy = NetworkPolicy::scoped(
            vec![
                "api.openai.com".into(),
                "*.virustotal.com".into(),
                "localhost:11434".into(),
            ],
            Vec::new(),
        );
        assert!(policy.allows_http("https", "api.openai.com"));
        assert!(policy.allows_http("https", "api.openai.com:443"));
        // Non-loopback plain HTTP is rejected.
        assert!(!policy.allows_http("http", "api.openai.com"));
        // Wildcard matches subdomains, not bare apex.
        assert!(policy.allows_http("https", "www.virustotal.com"));
        assert!(!policy.allows_http("https", "virustotal.com"));
        assert!(!policy.allows_http("https", "evilvirustotal.com"));
        // Loopback allows plain HTTP on the exact granted port.
        assert!(policy.allows_http("http", "localhost:11434"));
        assert!(!policy.allows_http("http", "localhost:8080"));
        assert!(!NetworkPolicy::DenyAll.allows_http("https", "api.openai.com"));
    }

    #[test]
    fn extract_url_authority_handles_ipv4_ipv6_ports_and_rejects_bad_urls() {
        assert_eq!(
            extract_url_authority("https://My-Server.Internal:8443/hook?x=1").unwrap(),
            "my-server.internal:8443"
        );
        assert_eq!(
            extract_url_authority("http://[::1]:11434/api/chat").unwrap(),
            "[::1]:11434"
        );
        assert!(extract_url_authority("ftp://example.com/file").is_err());
        assert!(extract_url_authority("https://user:pass@example.com").is_err());
        assert!(extract_url_authority("https://").is_err());
    }

    #[test]
    fn private_ip_detection_catches_loopback_rfc1918_metadata_and_ipv6_mapped() {
        assert!(is_private_or_special_ip("127.0.0.1".parse().unwrap()));
        assert!(is_private_or_special_ip("10.0.0.5".parse().unwrap()));
        assert!(is_private_or_special_ip("192.168.1.1".parse().unwrap()));
        assert!(is_private_or_special_ip("169.254.169.254".parse().unwrap()));
        assert!(is_private_or_special_ip("::1".parse().unwrap()));
        assert!(is_private_or_special_ip(
            "::ffff:127.0.0.1".parse().unwrap()
        ));
        assert!(!is_private_or_special_ip("8.8.8.8".parse().unwrap()));
        assert!(!is_private_or_special_ip(
            "2606:4700:4700::1111".parse().unwrap()
        ));
    }
}
