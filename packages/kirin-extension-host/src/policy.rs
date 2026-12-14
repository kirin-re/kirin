//! Runtime WASI 0.3 network and filesystem policy enforcement in `kirin-extension-host`.

use http::Request;
use http_body_util::BodyExt;
use kirin_extension_protocol::{
    FilesystemPolicy, FsAccess, NetworkPolicy, SocketEndpoint, SocketProtocol,
    capabilities::{
        is_private_or_special_ip, socket_addr_matches_endpoint, split_authority,
    },
};
use std::{
    future::Future,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use wasmtime_wasi::{FsPerms, WasiCtxBuilder, sockets::SocketAddrUse};
use wasmtime_wasi_http::{Error as HttpError, RequestOptions, WasiBody, WasiHttpHooks};

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_FIRST_BYTE_TIMEOUT: Duration = Duration::from_secs(120);
const DEFAULT_BETWEEN_BYTES_TIMEOUT: Duration = Duration::from_secs(120);

/// Pre-resolved network policy shared between the request loop, `WasiHttpHooks`, and
/// `WasiCtxBuilder::socket_addr_check`.
#[derive(Clone, Default)]
pub(crate) struct ResolvedNetworkPolicy {
    pub(crate) policy: NetworkPolicy,
    /// `(endpoint, resolved IPs)` pairs computed when a request begins.
    pub(crate) resolved_endpoints: Vec<(SocketEndpoint, Vec<IpAddr>)>,
}

impl ResolvedNetworkPolicy {
    pub(crate) fn from_policy(policy: NetworkPolicy) -> Self {
        let resolved_endpoints = match &policy {
            NetworkPolicy::DenyAll => Vec::new(),
            NetworkPolicy::Scoped {
                socket_endpoints,..
            } => socket_endpoints
               .iter()
               .map(|ep| {
                    let ips = resolve_endpoint_ips(&ep.host, ep.port.unwrap_or(0));
                    (ep.clone(), ips)
                })
               .collect(),
        };
        Self {
            policy,
            resolved_endpoints,
        }
    }

    pub(crate) fn allows_socket(&self, addr: SocketAddr, use_kind: SocketAddrUse) -> bool {
        if matches!(self.policy, NetworkPolicy::DenyAll) {
            return false;
        }
        let is_ephemeral_unspecified = addr.ip().is_unspecified() && addr.port() == 0;
        match use_kind {
            SocketAddrUse::TcpBind => {
                if is_ephemeral_unspecified {
                    // Implicit ephemeral bind performed by the OS before `connect`.
                    self.resolved_endpoints
                       .iter()
                       .any(|(ep, _)| matches!(ep.protocol, SocketProtocol::Tcp | SocketProtocol::Any))
                } else {
                    self.resolved_endpoints
                       .iter()
                       .any(|(ep, ips)| socket_addr_matches_endpoint(addr, true, true, ep, ips))
                }
            }
            SocketAddrUse::TcpListen => self
               .resolved_endpoints
               .iter()
               .any(|(ep, ips)| socket_addr_matches_endpoint(addr, true, true, ep, ips)),
            SocketAddrUse::TcpAccept => self
               .resolved_endpoints
               .iter()
               .any(|(ep, _)| matches!(ep.protocol, SocketProtocol::Tcp | SocketProtocol::Any) && ep.allow_bind),
            SocketAddrUse::TcpConnect => self
               .resolved_endpoints
               .iter()
               .any(|(ep, ips)| socket_addr_matches_endpoint(addr, true, false, ep, ips)),
            SocketAddrUse::UdpBind => {
                if is_ephemeral_unspecified {
                    self.resolved_endpoints
                       .iter()
                       .any(|(ep, _)| matches!(ep.protocol, SocketProtocol::Udp | SocketProtocol::Any))
                } else {
                    self.resolved_endpoints
                       .iter()
                       .any(|(ep, ips)| socket_addr_matches_endpoint(addr, false, true, ep, ips))
                }
            }
            SocketAddrUse::UdpSend => self
               .resolved_endpoints
               .iter()
               .any(|(ep, ips)| socket_addr_matches_endpoint(addr, false, false, ep, ips)),
            _ => {
                // Incoming UDP datagrams on an allowed bound socket or from an allowed peer.
                self.resolved_endpoints.iter().any(|(ep, ips)| {
                    (matches!(ep.protocol, SocketProtocol::Udp | SocketProtocol::Any) && ep.allow_bind)
                        || socket_addr_matches_endpoint(addr, false, false, ep, ips)
                })
            }
        }
    }
}

fn resolve_endpoint_ips(host: &str, port: u16) -> Vec<IpAddr> {
    let trimmed = host.trim_matches(|c| c == '[' || c == ']');
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return vec![ip];
    }
    let mut ips = Vec::new();
    if let Ok(addrs) = (trimmed, port).to_socket_addrs() {
        for addr in addrs {
            if !ips.contains(&addr.ip()) {
                ips.push(addr.ip());
            }
        }
    }
    ips
}

/// Shared handle updated at the start and end of every request.
#[derive(Clone, Default)]
pub(crate) struct PolicyHandle {
    running: Arc<AtomicBool>,
    network: Arc<RwLock<ResolvedNetworkPolicy>>,
}

impl PolicyHandle {
    pub(crate) fn begin_request(&self, network: NetworkPolicy) {
        let resolved = ResolvedNetworkPolicy::from_policy(network);
        *self.network.write().expect("network policy lock") = resolved;
        self.running.store(true, Ordering::Release);
    }

    pub(crate) fn end_request(&self) {
        self.running.store(false, Ordering::Release);
        *self.network.write().expect("network policy lock") = ResolvedNetworkPolicy::default();
    }

    pub(crate) fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub(crate) fn allows_socket(&self, addr: SocketAddr, use_kind: SocketAddrUse) -> bool {
        if !self.is_running() {
            return false;
        }
        self.network
           .read()
           .expect("network policy lock")
           .allows_socket(addr, use_kind)
    }

    pub(crate) fn snapshot_network(&self) -> NetworkPolicy {
        self.network
           .read()
           .expect("network policy lock")
           .policy
           .clone()
    }
}

/// Applies [`FilesystemPolicy`] preopens to `builder` before building `WasiCtx`.
pub(crate) fn apply_filesystem_policy(
    builder: &mut WasiCtxBuilder,
    filesystem: &FilesystemPolicy,
) {
    let FilesystemPolicy::Scoped(directories) = filesystem else {
        return;
    };
    for dir in directories {
        let perms = match dir.access {
            FsAccess::Read => FsPerms::ReadOnly,
            FsAccess::ReadWrite => FsPerms::ReadWrite,
        };
        let guest_path = format!("/kirin/{}", dir.key);
        if let Err(err) = builder.preopened_dir(&dir.host_path, &guest_path, perms) {
            eprintln!(
                "kirin-extension-host: cannot preopen {} at {guest_path}: {err:#}",
                dir.host_path.display()
            );
        }
    }
}

/// `WasiHttpHooks` implementation enforcing per-run [`NetworkPolicy`], HTTPS-or-loopback,
/// SSRF protection, and bounded timeouts.
#[derive(Clone)]
pub(crate) struct KirinHttpHooks {
    policy: PolicyHandle,
}

impl KirinHttpHooks {
    pub(crate) fn new(policy: PolicyHandle) -> Self {
        Self { policy }
    }
}

impl WasiHttpHooks for KirinHttpHooks {
    fn send_request(
        &mut self,
        request: Request<WasiBody>,
        options: Option<RequestOptions>,
        fut: Box<dyn Future<Output = Result<(), HttpError>> + Send>,
    ) -> Box<
        dyn Future<
                Output = wasmtime_wasi_http::Result<(
                    http::Response<WasiBody>,
                    Box<dyn Future<Output = Result<(), HttpError>> + Send>,
                )>,
            > + Send,
    > {
        _ = fut;
        let policy_handle = self.policy.clone();
        Box::new(async move {
            if !policy_handle.is_running() {
                return Err(HttpError::HttpRequestDenied.into());
            }
            let policy = policy_handle.snapshot_network();
            let scheme = request
               .uri()
               .scheme_str()
               .unwrap_or("https")
               .to_owned();
            let authority = request
               .uri()
               .authority()
               .map(|a| a.as_str().to_owned())
               .unwrap_or_default();
            if !policy.allows_http(&scheme, &authority) {
                return Err(HttpError::HttpRequestDenied.into());
            }

            // SSRF guard: resolve host and verify no private/special IPs unless explicitly granted.
            let (host, port_opt) = split_authority(&authority);
            let default_port = if scheme.eq_ignore_ascii_case("http") {
                80
            } else {
                443
            };
            let port = port_opt.unwrap_or(default_port);
            let clean_host = host.trim_matches(|c| c == '[' || c == ']').to_owned();
            if !policy.explicitly_allows_private_host(&authority) {
                let addrs = tokio::net::lookup_host((clean_host.as_str(), port))
                   .await
                   .map_err(|_| HttpError::DnsError {
                        rcode: None,
                        info_code: None,
                    })?;
                let mut any = false;
                for addr in addrs {
                    any = true;
                    if is_private_or_special_ip(addr.ip()) {
                        return Err(HttpError::HttpRequestDenied.into());
                    }
                }
                if !any {
                    return Err(HttpError::DnsError {
                        rcode: None,
                        info_code: None,
                    }
                   .into());
                }
            }

            let bounded = bound_options(options);
            let (res, io) = wasmtime_wasi_http::default_send_request(request, Some(bounded)).await?;
            Ok((
                res.map(BodyExt::boxed_unsync),
                Box::new(io) as Box<dyn Future<Output = Result<(), HttpError>> + Send>,
            ))
        })
    }
}

fn bound_options(options: Option<RequestOptions>) -> RequestOptions {
    let mut opts = options.unwrap_or_default();
    opts.connect_timeout = Some(
        opts.connect_timeout
           .map_or(DEFAULT_CONNECT_TIMEOUT, |t| t.min(DEFAULT_CONNECT_TIMEOUT)),
    );
    opts.first_byte_timeout = Some(
        opts.first_byte_timeout
           .map_or(DEFAULT_FIRST_BYTE_TIMEOUT, |t| {
                t.min(DEFAULT_FIRST_BYTE_TIMEOUT)
            }),
    );
    opts.between_bytes_timeout = Some(
        opts.between_bytes_timeout
           .map_or(DEFAULT_BETWEEN_BYTES_TIMEOUT, |t| {
                t.min(DEFAULT_BETWEEN_BYTES_TIMEOUT)
            }),
    );
    opts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_policy_enforces_running_protocol_port_and_bind() {
        let handle = PolicyHandle::default();
        let addr_1234: SocketAddr = "127.0.0.1:1234".parse().unwrap();
        let addr_8080: SocketAddr = "127.0.0.1:8080".parse().unwrap();

        // Not running -> denied.
        assert!(!handle.allows_socket(addr_1234, SocketAddrUse::TcpConnect));

        handle.begin_request(NetworkPolicy::scoped(
            Vec::new(),
            vec![SocketEndpoint {
                host: "127.0.0.1".into(),
                port: Some(1234),
                protocol: SocketProtocol::Tcp,
                allow_bind: false,
            }],
        ));
        assert!(handle.allows_socket(addr_1234, SocketAddrUse::TcpConnect));
        assert!(!handle.allows_socket(addr_1234, SocketAddrUse::TcpBind));
        assert!(!handle.allows_socket(addr_1234, SocketAddrUse::UdpSend));
        assert!(!handle.allows_socket(addr_8080, SocketAddrUse::TcpConnect));

        handle.end_request();
        assert!(!handle.allows_socket(addr_1234, SocketAddrUse::TcpConnect));
    }
}
