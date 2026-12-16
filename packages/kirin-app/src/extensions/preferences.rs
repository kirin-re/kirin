//! Service for the `preferences` extension API interface and WASI capability
//! resolution from preferences + manifest.

use crate::{extensions::session::Session, preferences::ExtensionGrant};
use kirin_extension_protocol::{
    FilesystemPolicy, GrantedDirectory, Manifest, NetworkPolicy, Permission, Preference,
    PreferenceKind, PreferenceValue, SocketEndpoint,
    capabilities::extract_url_authority,
    preferences::{Call, Return},
};
use std::{collections::BTreeMap, path::PathBuf};

/// Effective set of permissions and WASI capabilities requested by an extension given its
/// manifest and current stored preferences.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestedCapabilities {
    pub permissions: Vec<Permission>,
    pub http_hosts: Vec<String>,
    pub socket_endpoints: Vec<SocketEndpoint>,
    pub directories: Vec<GrantedDirectory>,
}

impl RequestedCapabilities {
    /// Returns `true` if the extension requests no permissions and no WASI capabilities.
    pub fn is_empty(&self) -> bool {
        self.permissions.is_empty()
            && self.http_hosts.is_empty()
            && self.socket_endpoints.is_empty()
            && self.directories.is_empty()
    }
}

/// Computes all permissions and WASI capabilities requested by `manifest` combined with `stored`
/// preference values (extracting authorities from URL preferences and host paths from directory
/// preferences).
pub fn requested_capabilities(
    manifest: &Manifest,
    stored: Option<&BTreeMap<String, serde_json::Value>>,
) -> RequestedCapabilities {
    let mut http_hosts = manifest.capabilities.http_hosts.clone();
    let mut directories = Vec::new();

    for pref in &manifest.preferences {
        match &pref.kind {
            PreferenceKind::Url(url_pref) => {
                let raw = stored.and_then(|map| map.get(&pref.key));
                let configured = resolve_url_string(raw, url_pref.default.as_deref());
                if let Some(url) = configured
                    && let Ok(authority) = extract_url_authority(&url)
                    && !http_hosts.contains(&authority)
                {
                    http_hosts.push(authority);
                }
            }
            PreferenceKind::Directory(dir_pref) => {
                let raw = stored.and_then(|map| map.get(&pref.key));
                let configured = resolve_directory_string(raw, dir_pref.default.as_deref());
                if let Some(host_path) = configured {
                    directories.push(GrantedDirectory {
                        key: pref.key.clone(),
                        host_path: PathBuf::from(host_path),
                        access: dir_pref.access,
                    });
                }
            }
            _ => {}
        }
    }

    RequestedCapabilities {
        permissions: manifest.permissions.clone(),
        http_hosts,
        socket_endpoints: manifest.capabilities.socket_endpoints.clone(),
        directories,
    }
}

/// Returns `true` if the user must review and approve `requested` before running the extension.
pub fn needs_approval(
    requested: &RequestedCapabilities,
    grant: Option<&ExtensionGrant>,
    file_name: &str,
) -> bool {
    if requested.is_empty() {
        return false;
    }
    let Some(grant) = grant else {
        return true;
    };
    if grant.file_name != file_name {
        return true;
    }
    let missing_perm = requested
        .permissions
        .iter()
        .any(|p| !grant.permissions.contains(p));
    let missing_host = requested
        .http_hosts
        .iter()
        .any(|h| !grant.http_hosts.contains(h));
    let missing_socket = requested
        .socket_endpoints
        .iter()
        .any(|ep| !grant.socket_endpoints.contains(ep));
    let missing_dir = requested
        .directories
        .iter()
        .any(|d| !grant.directories.contains(d));
    missing_perm || missing_host || missing_socket || missing_dir
}

/// Computes the effective `(NetworkPolicy, FilesystemPolicy)` as the intersection of `requested`
/// and `grant`.
pub fn effective_policies(
    requested: &RequestedCapabilities,
    grant: Option<&ExtensionGrant>,
) -> (NetworkPolicy, FilesystemPolicy) {
    let Some(grant) = grant else {
        return (NetworkPolicy::DenyAll, FilesystemPolicy::None);
    };
    let http_hosts: Vec<String> = requested
        .http_hosts
        .iter()
        .filter(|h| grant.http_hosts.contains(h))
        .cloned()
        .collect();
    let socket_endpoints: Vec<SocketEndpoint> = requested
        .socket_endpoints
        .iter()
        .filter(|ep| grant.socket_endpoints.contains(ep))
        .cloned()
        .collect();
    let directories: Vec<GrantedDirectory> = requested
        .directories
        .iter()
        .filter(|d| grant.directories.contains(d))
        .cloned()
        .collect();
    (
        NetworkPolicy::scoped(http_hosts, socket_endpoints),
        FilesystemPolicy::scoped(directories),
    )
}

/// Builds an updated [`ExtensionGrant`] approving all items in `requested` for `(file_name, sha256)`.
pub fn approve_grant(
    requested: &RequestedCapabilities,
    file_name: String,
    sha256: String,
) -> ExtensionGrant {
    ExtensionGrant {
        permissions: requested.permissions.clone(),
        http_hosts: requested.http_hosts.clone(),
        socket_endpoints: requested.socket_endpoints.clone(),
        directories: requested.directories.clone(),
        file_name,
        sha256,
    }
}

/// Resolves all declared preferences of `manifest` against optional stored JSON values and the
/// active [`FilesystemPolicy`].
///
/// Any stored value whose type or bounds no longer fit the manifest declaration is replaced by
/// the manifest's default and logged. Directory preferences never expose host paths; they return
/// `Some("/kirin/<key>")` only when that key is actively mounted in `filesystem`, and `None`
/// otherwise.
pub fn resolve(
    manifest: &Manifest,
    stored: Option<&BTreeMap<String, serde_json::Value>>,
    filesystem: &FilesystemPolicy,
) -> BTreeMap<String, PreferenceValue> {
    let mut resolved = BTreeMap::new();
    for pref in &manifest.preferences {
        let value = match &pref.kind {
            PreferenceKind::Directory(_) => {
                let mounted = match filesystem {
                    FilesystemPolicy::None => false,
                    FilesystemPolicy::Scoped(dirs) => dirs.iter().any(|d| d.key == pref.key),
                };
                PreferenceValue::Directory(mounted.then(|| format!("/kirin/{}", pref.key)))
            }
            PreferenceKind::Url(u) => {
                let raw = stored.and_then(|map| map.get(&pref.key));
                PreferenceValue::Url(resolve_url_string(raw, u.default.as_deref()))
            }
            _ => match stored.and_then(|map| map.get(&pref.key)) {
                Some(raw) => match parse_value(pref, raw) {
                    Some(valid) => valid,
                    None => {
                        log::info!(
                            target: "kirin::extension",
                            "{}: stored preference {:?} no longer fits its declaration; using default",
                            manifest.id,
                            pref.key
                        );
                        default_value(&pref.kind)
                    }
                },
                None => default_value(&pref.kind),
            },
        };
        resolved.insert(pref.key.clone(), value);
    }
    resolved
}

fn resolve_url_string(raw: Option<&serde_json::Value>, default: Option<&str>) -> Option<String> {
    match raw {
        Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else if extract_url_authority(trimmed).is_ok() {
                Some(trimmed.to_owned())
            } else {
                default.map(str::to_owned)
            }
        }
        Some(_) => default.map(str::to_owned),
        None => default.map(str::to_owned),
    }
}

fn resolve_directory_string(
    raw: Option<&serde_json::Value>,
    default: Option<&str>,
) -> Option<String> {
    match raw {
        Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        }
        Some(_) => default.filter(|s| !s.trim().is_empty()).map(str::to_owned),
        None => default.filter(|s| !s.trim().is_empty()).map(str::to_owned),
    }
}

fn default_value(kind: &PreferenceKind) -> PreferenceValue {
    match kind {
        PreferenceKind::Toggle(default) => PreferenceValue::Toggle(*default),
        PreferenceKind::Number(n) => PreferenceValue::Number(n.default),
        PreferenceKind::Decimal(d) => PreferenceValue::Decimal(d.default),
        PreferenceKind::Text(default) => PreferenceValue::Text(default.clone()),
        PreferenceKind::Choice(c) => PreferenceValue::Choice(c.default.clone()),
        PreferenceKind::Directory(_) => PreferenceValue::Directory(None),
        PreferenceKind::Url(u) => PreferenceValue::Url(u.default.clone()),
    }
}

fn parse_value(pref: &Preference, raw: &serde_json::Value) -> Option<PreferenceValue> {
    match &pref.kind {
        PreferenceKind::Toggle(_) => raw.as_bool().map(PreferenceValue::Toggle),
        PreferenceKind::Number(n) => {
            let value = raw.as_i64()?;
            if n.min.is_some_and(|min| value < min) || n.max.is_some_and(|max| value > max) {
                return None;
            }
            Some(PreferenceValue::Number(value))
        }
        PreferenceKind::Decimal(d) => {
            let value = raw.as_f64()?;
            if !value.is_finite()
                || d.min.is_some_and(|min| value < min)
                || d.max.is_some_and(|max| value > max)
            {
                return None;
            }
            Some(PreferenceValue::Decimal(value))
        }
        PreferenceKind::Text(_) => raw.as_str().map(|s| PreferenceValue::Text(s.to_owned())),
        PreferenceKind::Choice(c) => {
            let value = raw.as_str()?;
            c.options
                .iter()
                .any(|opt| opt.value == value)
                .then(|| PreferenceValue::Choice(value.to_owned()))
        }
        PreferenceKind::Directory(_) | PreferenceKind::Url(_) => None,
    }
}

impl Session<'_> {
    pub(crate) fn answer_preferences(&mut self, call: Call) -> Return {
        match call {
            Call::Get(key) => Return::Value(self.preferences.get(&key).cloned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_extension_protocol::{
        Capabilities, DirectoryPreference, FsAccess, SocketProtocol, UrlPreference,
    };

    fn sample_manifest() -> Manifest {
        Manifest {
            api: "0.1.0".into(),
            id: "example.sync".into(),
            name: "Sync".into(),
            version: "1.0.0".into(),
            description: String::new(),
            permissions: vec![Permission::EditProject],
            capabilities: Capabilities {
                http_hosts: vec!["api.example.com".into()],
                socket_endpoints: vec![SocketEndpoint {
                    host: "127.0.0.1".into(),
                    port: Some(1234),
                    protocol: SocketProtocol::Tcp,
                    allow_bind: false,
                }],
            },
            commands: Vec::new(),
            menu_items: Vec::new(),
            preferences: vec![
                Preference {
                    key: "endpoint".into(),
                    label: "Endpoint".into(),
                    description: String::new(),
                    kind: PreferenceKind::Url(UrlPreference {
                        default: Some("https://default.example.com/v1".into()),
                    }),
                },
                Preference {
                    key: "export-dir".into(),
                    label: "Export Folder".into(),
                    description: String::new(),
                    kind: PreferenceKind::Directory(DirectoryPreference {
                        access: FsAccess::ReadWrite,
                        default: None,
                    }),
                },
            ],
            panels: Vec::new(),
            service: None,
        }
    }

    #[test]
    fn capability_resolution_approval_and_directory_masking() {
        let manifest = sample_manifest();
        let mut stored = BTreeMap::new();
        stored.insert(
            "endpoint".into(),
            serde_json::json!("http://localhost:8080/api"),
        );
        stored.insert("export-dir".into(), serde_json::json!("/tmp/kirin-exports"));

        let requested = requested_capabilities(&manifest, Some(&stored));
        assert_eq!(
            requested.http_hosts,
            vec!["api.example.com", "localhost:8080"]
        );
        assert_eq!(requested.directories.len(), 1);
        assert_eq!(requested.directories[0].key, "export-dir");
        assert_eq!(
            requested.directories[0].host_path,
            PathBuf::from("/tmp/kirin-exports")
        );

        // Unapproved -> DenyAll / None, and directory preference resolves to None (no path leak).
        assert!(needs_approval(&requested, None, "sync.wasm"));
        let (net, fs) = effective_policies(&requested, None);
        assert_eq!(net, NetworkPolicy::DenyAll);
        assert_eq!(fs, FilesystemPolicy::None);
        let prefs = resolve(&manifest, Some(&stored), &fs);
        assert_eq!(
            prefs.get("export-dir"),
            Some(&PreferenceValue::Directory(None))
        );
        assert_eq!(
            prefs.get("endpoint"),
            Some(&PreferenceValue::Url(Some(
                "http://localhost:8080/api".into()
            )))
        );

        // Approved -> Scoped policies, and directory preference resolves to `/kirin/export-dir`.
        let grant = approve_grant(&requested, "sync.wasm".into(), "abc".into());
        assert!(!needs_approval(&requested, Some(&grant), "sync.wasm"));
        let (net, fs) = effective_policies(&requested, Some(&grant));
        assert!(net.allows_http("http", "localhost:8080"));
        assert!(net.allows_http("https", "api.example.com"));
        let prefs = resolve(&manifest, Some(&stored), &fs);
        assert_eq!(
            prefs.get("export-dir"),
            Some(&PreferenceValue::Directory(Some(
                "/kirin/export-dir".into()
            )))
        );

        // Changing directory path triggers re-approval.
        stored.insert("export-dir".into(), serde_json::json!("/tmp/other"));
        let requested2 = requested_capabilities(&manifest, Some(&stored));
        assert!(needs_approval(&requested2, Some(&grant), "sync.wasm"));
    }
}
