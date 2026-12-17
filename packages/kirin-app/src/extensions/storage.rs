//! Service for the `storage` extension API interface.
//!
//! - User scope is stored in `<extensions_dir>/<extension_id>/storage.json` (limit 64 MiB), staged
//!   during a run and written atomically when the command succeeds.
//! - Project scope is stored in the project's `extension_data` table under
//!   `extension.<extension_id>` (limit 16 MiB), requiring `Permission::EditProject`.
//! - Address data is stored as project assertions under `extension.<extension_id>.<key>` inside
//!   the run's [`crate::knowledge::Batch`], requiring `Permission::EditProject`.

use crate::extensions::session::{PAGE, Session};
use kirin_extension_protocol::{
    CallError, Permission,
    storage::{Call, Return, Scope},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
};

/// Maximum total size of an extension's user-scope storage in bytes (64 MiB).
pub const USER_STORAGE_LIMIT: usize = 64 << 20;

/// Maximum total size of an extension's project-scope storage in bytes (16 MiB).
pub const PROJECT_STORAGE_LIMIT: usize = 16 << 20;

/// Staged user-scope and project-scope key-value maps for a single extension run.
#[derive(Clone)]
pub struct StagedStorage {
    pub extension_id: String,
    pub user_path: PathBuf,
    pub user_values: BTreeMap<String, String>,
    pub user_dirty: bool,
    pub project_values: BTreeMap<String, String>,
    pub project_dirty: bool,
}

impl StagedStorage {
    /// Creates an empty in-memory storage stage with no disk backing.
    pub(crate) fn empty(extension_id: &str) -> Self {
        Self {
            extension_id: extension_id.to_owned(),
            user_path: PathBuf::new(),
            user_values: BTreeMap::new(),
            user_dirty: false,
            project_values: BTreeMap::new(),
            project_dirty: false,
        }
    }

    pub(crate) fn take_staged_copy(&mut self) -> Self {
        let copy = self.clone();
        self.user_dirty = false;
        self.project_dirty = false;
        copy
    }

    pub(crate) fn load(
        extensions_folder: &Path,
        extension_id: &str,
        project_payload: Option<&serde_json::Value>,
    ) -> Self {
        let user_path = user_storage_path(extensions_folder, extension_id);
        let user_values = read_map_file(&user_path);
        let project_values = project_payload
            .and_then(|v| serde_json::from_value::<BTreeMap<String, String>>(v.clone()).ok())
            .unwrap_or_default();
        Self {
            extension_id: extension_id.to_owned(),
            user_path,
            user_values,
            user_dirty: false,
            project_values,
            project_dirty: false,
        }
    }

    /// Commits staged user-scope storage to disk atomically if modified.
    ///
    /// # Errors
    ///
    /// Returns an I/O error message if writing `storage.json` fails.
    pub fn commit_user(&self) -> Result<(), String> {
        if !self.user_dirty {
            return Ok(());
        }
        write_map_file(&self.user_path, &self.user_values)
            .map_err(|e| format!("Cannot save extension storage: {e}"))
    }

    /// Returns the project `extension_data` namespace (`extension.<id>`) and JSON payload if
    /// project-scope storage was modified during the run.
    pub fn project_update(&self) -> Option<(String, serde_json::Value)> {
        if !self.project_dirty {
            return None;
        }
        let namespace = format!("extension.{}", self.extension_id);
        let value = serde_json::to_value(&self.project_values).ok()?;
        Some((namespace, value))
    }
}

/// Returns the path to an extension's user-scope `storage.json`.
pub fn user_storage_path(extensions_folder: &Path, extension_id: &str) -> PathBuf {
    extensions_folder.join(extension_id).join("storage.json")
}

/// Returns the size in bytes of an extension's user-scope storage file, or `0` if none exists.
pub fn user_storage_bytes(extensions_folder: &Path, extension_id: &str) -> u64 {
    std::fs::metadata(user_storage_path(extensions_folder, extension_id))
        .map(|meta| meta.len())
        .unwrap_or(0)
}

/// Deletes an extension's user-scope storage file if present.
///
/// # Errors
///
/// Returns an I/O error if removal fails for a reason other than the file not existing.
pub fn clear_user_storage(extensions_folder: &Path, extension_id: &str) -> io::Result<()> {
    match std::fs::remove_file(user_storage_path(extensions_folder, extension_id)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn read_map_file(path: &Path) -> BTreeMap<String, String> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_map_file(path: &Path, map: &BTreeMap<String, String>) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let bytes = serde_json::to_vec(map)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if let Err(error) =
        std::fs::write(&temporary, bytes).and_then(|()| std::fs::rename(&temporary, path))
    {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

fn map_bytes(map: &BTreeMap<String, String>) -> usize {
    map.iter().map(|(k, v)| k.len() + v.len()).sum()
}

fn address_property(extension_id: &str, key: &str) -> String {
    format!("extension.{extension_id}.{key}")
}

impl Session<'_> {
    pub(crate) fn answer_storage(&mut self, call: Call) -> Return {
        match call {
            Call::Get { scope, key } => {
                let map = match scope {
                    Scope::User => &self.storage.user_values,
                    Scope::Project => &self.storage.project_values,
                };
                Return::Value(map.get(&key).cloned())
            }
            Call::Set { scope, key, value } => Return::Edited(self.set_scoped(scope, key, value)),
            Call::Remove { scope, key } => Return::Edited(self.remove_scoped(scope, &key)),
            Call::Keys {
                scope,
                prefix,
                after,
                limit,
            } => {
                let map = match scope {
                    Scope::User => &self.storage.user_values,
                    Scope::Project => &self.storage.project_values,
                };
                let cap = limit.min(PAGE) as usize;
                let keys = map
                    .keys()
                    .filter(|key| key.starts_with(&prefix) && key.as_str() > after.as_str())
                    .take(cap)
                    .cloned()
                    .collect();
                Return::Keys(keys)
            }
            Call::AddressData { address, key } => {
                let property = address_property(&self.storage.extension_id, &key);
                let location = self.program.location(address);
                let value = match self.batch.raw_value(&location, &property) {
                    Some(staged) => staged,
                    None => self.knowledge.raw_value(&location, &property),
                };
                Return::Value(value.map(str::to_owned))
            }
            Call::SetAddressData {
                address,
                key,
                value,
            } => Return::Edited(self.set_address_data(address, &key, Some(value))),
            Call::RemoveAddressData { address, key } => {
                Return::Edited(self.set_address_data(address, &key, None))
            }
            Call::AddressesWith { key, start, limit } => {
                let property = address_property(&self.storage.extension_id, &key);
                let mut addresses: BTreeSet<u64> = self
                    .knowledge
                    .addresses_with_property(self.program, &property)
                    .into_iter()
                    .collect();
                for (address, present) in self.batch.staged_addresses_for_property(
                    &self.program.image,
                    &self.program.address_space,
                    &property,
                ) {
                    if present {
                        addresses.insert(address);
                    } else {
                        addresses.remove(&address);
                    }
                }
                let cap = limit.min(PAGE) as usize;
                let page = addresses.range(start..).copied().take(cap).collect();
                Return::Addresses(page)
            }
        }
    }

    fn set_scoped(&mut self, scope: Scope, key: String, value: String) -> Result<(), CallError> {
        if key.is_empty() {
            return Err(CallError::Invalid("Storage key must not be empty".into()));
        }
        if scope == Scope::Project && !self.has_permission(Permission::EditProject) {
            return Err(CallError::Denied(Permission::EditProject));
        }
        let (map, dirty, limit) = match scope {
            Scope::User => (
                &mut self.storage.user_values,
                &mut self.storage.user_dirty,
                USER_STORAGE_LIMIT,
            ),
            Scope::Project => (
                &mut self.storage.project_values,
                &mut self.storage.project_dirty,
                PROJECT_STORAGE_LIMIT,
            ),
        };
        let old_len = map.get(&key).map_or(0, |old| key.len() + old.len());
        let new_total = map_bytes(map) - old_len + key.len() + value.len();
        if new_total > limit {
            return Err(CallError::Invalid(format!(
                "Storage limit of {} MiB exceeded",
                limit >> 20
            )));
        }
        map.insert(key, value);
        *dirty = true;
        Ok(())
    }

    fn remove_scoped(&mut self, scope: Scope, key: &str) -> Result<(), CallError> {
        if scope == Scope::Project && !self.has_permission(Permission::EditProject) {
            return Err(CallError::Denied(Permission::EditProject));
        }
        let (map, dirty) = match scope {
            Scope::User => (&mut self.storage.user_values, &mut self.storage.user_dirty),
            Scope::Project => (
                &mut self.storage.project_values,
                &mut self.storage.project_dirty,
            ),
        };
        if map.remove(key).is_some() {
            *dirty = true;
        }
        Ok(())
    }

    fn set_address_data(
        &mut self,
        address: u64,
        key: &str,
        value: Option<String>,
    ) -> Result<(), CallError> {
        if key.is_empty() {
            return Err(CallError::Invalid(
                "Address data key must not be empty".into(),
            ));
        }
        if !self.has_permission(Permission::EditProject) {
            return Err(CallError::Denied(Permission::EditProject));
        }
        let property = address_property(&self.storage.extension_id, key);
        self.knowledge
            .batch_extension_data(
                &mut self.batch,
                self.program,
                self.program.location(address),
                property,
                value,
            )
            .map_err(CallError::Invalid)
    }
}
