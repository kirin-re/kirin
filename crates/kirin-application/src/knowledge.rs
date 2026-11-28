//! Durable annotation operations. These assertions do not change engine analysis.
use kirin_domain::{Location, program::Program};
use kirin_project::{
    Assertion, AssertionKey, Change, ImageIdentity, Origin, Project, Store, Transaction,
};
use std::path::{Path, PathBuf};
mod classification;
mod functions;
pub mod local_comments;
pub mod locals;
mod memory;
pub mod signatures;
pub mod types;
pub use classification::{Classification, ClassifiedRange};
pub use functions::{FunctionEdit, apply as apply_function_edits};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Property {
    Name,
    Comment,
    FunctionComment,
    Bookmark,
}
impl Property {
    fn key(self) -> &'static str {
        match self {
            Self::Name => "annotation.name",
            Self::Comment => "annotation.comment",
            Self::FunctionComment => "annotation.function-comment",
            Self::Bookmark => "annotation.bookmark",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Comment => "comment",
            Self::FunctionComment => "function comment",
            Self::Bookmark => "bookmark",
        }
    }
}
/// Keep result rows compact; the complete annotation remains in Context and the editor.
pub fn annotation_preview(value: &str) -> String {
    let mut chars = value
        .chars()
        .map(|ch| if ch.is_whitespace() { ' ' } else { ch });
    let mut preview: String = chars.by_ref().take(120).collect();
    if chars.next().is_some() {
        preview.push('…');
    }
    preview
}

#[derive(Clone)]
pub struct Knowledge {
    project: Project,
    path: PathBuf,
}
impl Knowledge {
    pub fn project_path(&self) -> &Path {
        &self.path
    }
    pub fn storage_path(image: &str) -> Result<PathBuf, String> {
        let filename = if image == "kirin.sample.v1" {
            "sample-v1"
        } else {
            image
                .strip_prefix("sha256:")
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or("Invalid image identity")?
        };
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .ok_or("No persistent data directory is configured")?;
        Ok(base
            .join("kirin/projects")
            .join(format!("{filename}.kirin")))
    }
    pub fn load(program: &Program, source: Option<&Path>) -> Result<Self, String> {
        Self::load_at(program, source, Self::storage_path(&program.image)?)
    }
    pub fn load_at(
        program: &Program,
        source: Option<&Path>,
        path: PathBuf,
    ) -> Result<Self, String> {
        let image = ImageIdentity {
            id: program.image.clone(),
            original_path: source
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            sha256: program
                .source_identity()
                .strip_prefix("sha256:")
                .unwrap_or("")
                .into(),
            processor: program.architecture.clone(),
            processor_version: kirin_kuna::TESTED_VERSION.into(),
            abi: "unknown".into(),
        };
        let mut store = if path.try_exists().map_err(|e| e.to_string())? {
            Store::open(&path)
        } else {
            match Store::create(&path, &[image]) {
                Err(kirin_project::Error::Io(error))
                    if error.kind() == std::io::ErrorKind::AlreadyExists =>
                {
                    Store::open(&path)
                }
                result => result,
            }
        }
        .map_err(|e| format!("Project knowledge unavailable: {e}"))?;
        let mut project = store.snapshot().map_err(|e| e.to_string())?;
        if !project.images.iter().any(|i| i.id == program.image) {
            return Err("Project knowledge belongs to a different image".into());
        }
        if let (Some(raw), Some(source)) = (&program.raw_image, source) {
            let value = serde_json::json!({"source": source, "settings": raw});
            if !project
                .extensions
                .get("kirin.raw-import")
                .is_some_and(|data| data.value == value)
            {
                store
                    .set_extension(
                        project.revision,
                        "kirin.raw-import",
                        &kirin_project::ExtensionData { schema: 1, value },
                    )
                    .map_err(|e| e.to_string())?;
                project = store.snapshot().map_err(|e| e.to_string())?;
            }
        }
        Ok(Self { project, path })
    }
    pub fn annotations<'a>(
        &'a self,
        program: &'a Program,
    ) -> impl Iterator<Item = (&'a Location, Property, &'a str)> {
        self.project
            .assertions()
            .filter_map(move |(key, assertion)| {
                let location = &key.location;
                if location.image != program.image
                    || location.address_space != program.address_space
                    || !program
                        .regions
                        .iter()
                        .any(|region| region.contains(location.virtual_address))
                {
                    return None;
                }
                let property = match key.property.as_str() {
                    "annotation.name" => Property::Name,
                    "annotation.comment" => Property::Comment,
                    "annotation.function-comment" => Property::FunctionComment,
                    _ => return None,
                };
                Some((location, property, assertion.value.as_str()))
            })
    }
    pub fn revision(&self) -> u64 {
        self.project.revision
    }
    pub fn value(&self, location: &Location, property: Property) -> Option<&str> {
        self.project
            .assertion(&AssertionKey {
                location: location.clone(),
                property: property.key().into(),
            })
            .map(|a| a.value.as_str())
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.project.redo_label()
    }
    pub fn undo_label(&self) -> Option<&str> {
        self.project.undo_label()
    }
    pub fn edit(
        &self,
        expected_revision: u64,
        program: &Program,
        location: Location,
        property: Property,
        value: String,
    ) -> Result<Self, String> {
        if expected_revision != self.revision() {
            return Err("Project changed; reopen the form before saving".into());
        }
        match self.annotation_change(program, location, property, value)? {
            None => Ok(self.clone()),
            Some(change) => self.commit_changes(
                expected_revision,
                format!("Edit {}", property.label()),
                vec![change],
            ),
        }
    }
    /// The change that sets one annotation, or `None` when it already holds.
    fn annotation_change(
        &self,
        program: &Program,
        location: Location,
        property: Property,
        value: String,
    ) -> Result<Option<Change>, String> {
        if location.image != program.image
            || location.address_space != program.address_space
            || !program
                .regions
                .iter()
                .any(|r| r.contains(location.virtual_address))
        {
            return Err("Annotation target is not mapped in this program".into());
        }
        let value = if property == Property::Name {
            value.trim().to_owned()
        } else {
            value
        };
        if property == Property::Name
            && (value.chars().count() > 128 || value.chars().any(char::is_control))
        {
            return Err(
                "Names must be at most 128 characters and contain no control characters".into(),
            );
        }
        if value.len() > 65536 {
            return Err("Annotation exceeds 64 KiB".into());
        }
        if property == Property::Bookmark && !value.is_empty() && value != "true" {
            return Err("Invalid bookmark value".into());
        }
        let key = AssertionKey {
            location,
            property: property.key().into(),
        };
        let before = self.project.assertion(&key).cloned();
        let after = if value.trim().is_empty() {
            None
        } else {
            Some(Assertion {
                value,
                origin: Origin::User,
            })
        };
        Ok((before != after).then_some(Change { key, before, after }))
    }
    fn commit_changes(
        &self,
        expected_revision: u64,
        label: String,
        changes: Vec<Change>,
    ) -> Result<Self, String> {
        if expected_revision != self.revision() {
            return Err("Project changed; reload before editing".into());
        }
        if changes.is_empty() {
            return Ok(self.clone());
        }
        let mut store = Store::open(&self.path).map_err(|e| e.to_string())?;
        store
            .commit(expected_revision, Transaction { label, changes })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            project: store.snapshot().map_err(|e| e.to_string())?,
            path: self.path.clone(),
        })
    }
    pub fn undo(&self, expected_revision: u64) -> Result<Self, String> {
        let mut store = Store::open(&self.path).map_err(|e| e.to_string())?;
        store.undo(expected_revision).map_err(|e| e.to_string())?;
        Ok(Self {
            project: store.snapshot().map_err(|e| e.to_string())?,
            path: self.path.clone(),
        })
    }
    pub fn redo(&self, expected_revision: u64) -> Result<Self, String> {
        let mut store = Store::open(&self.path).map_err(|e| e.to_string())?;
        store.redo(expected_revision).map_err(|e| e.to_string())?;
        Ok(Self {
            project: store.snapshot().map_err(|e| e.to_string())?,
            path: self.path.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn annotations_survive_reload_reject_stale_edits_and_undo_durably() {
        let program = kirin_domain::program::sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-knowledge-{}-{}.kirin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let empty = Knowledge::load_at(&program, None, path.clone()).unwrap();
        let location = program.location(0x1000);
        let renamed = empty
            .edit(
                0,
                &program,
                location.clone(),
                Property::Name,
                "entry_checked".into(),
            )
            .unwrap();
        assert_eq!(renamed.revision(), 1);
        assert!(
            empty
                .edit(
                    0,
                    &program,
                    location.clone(),
                    Property::Name,
                    "stale".into()
                )
                .is_err()
        );
        let loaded = Knowledge::load_at(&program, None, path.clone()).unwrap();
        assert_eq!(
            loaded.value(&location, Property::Name),
            Some("entry_checked")
        );
        let commented = loaded
            .edit(
                1,
                &program,
                location.clone(),
                Property::Comment,
                "Validated entry".into(),
            )
            .unwrap();
        let found =
            crate::search::search_with_knowledge(&program, Some(&commented), "VALIDATED", 20);
        assert_eq!(found.matches.len(), 1);
        assert_eq!(found.matches[0].destination, location);
        assert!(found.matches[0].description.contains("comment annotation"));
        let inventory =
            crate::inventory::rows_with_knowledge(&program, Some(&commented), "ENTRY_CHECKED");
        assert_eq!(inventory.len(), 4);
        assert!(inventory[0].label.starts_with("Functions"));
        assert_eq!(inventory[1].label, "entry_checked");
        assert_eq!(inventory[1].address, Some(0x1000));
        assert!(inventory[2].label.starts_with("Annotations"));
        assert_eq!(
            crate::symbols::name(&program, Some(&commented), 0x1000),
            Some("entry_checked")
        );
        assert_eq!(crate::symbols::name(&program, None, 0x1000), Some("main"));
        assert_eq!(
            crate::symbols::name(&program, Some(&commented), 0x1001),
            None
        );
        assert_eq!(
            crate::symbols::name(&program, Some(&commented), 0x2000),
            Some("greeting")
        );
        assert_eq!(program.function_at(0x1000).unwrap().name, "main");
        assert_eq!(
            crate::goto::resolve(&program, Some(&commented), 0x1040, "entry_checked+12"),
            Ok(0x1012)
        );
        assert_eq!(
            crate::goto::resolve(&program, Some(&commented), 0x1040, "main"),
            Ok(0x1000)
        );
        assert_eq!(
            crate::symbols::operands(&program, Some(&commented), "0x1000", Some(0x1000)),
            "entry_checked"
        );
        assert_eq!(
            crate::symbols::operands(&program, Some(&commented), "main", Some(0x1000)),
            "entry_checked"
        );
        assert_eq!(
            crate::symbols::operands(&program, Some(&commented), "0x1012", Some(0x1012)),
            "loc_1012"
        );
        let original = crate::inventory::rows_with_knowledge(&program, Some(&commented), "main");
        assert_eq!(original[1].label, "entry_checked");
        let limited = crate::search::search_with_knowledge(&program, Some(&commented), "entry", 1);
        assert_eq!(limited.matches.len(), 1);
        assert!(limited.truncated);
        let mut other = program.clone();
        other.image = "other-image".into();
        assert_eq!(commented.annotations(&other).count(), 0);
        other = program.clone();
        other.regions.clear();
        assert_eq!(commented.annotations(&other).count(), 0);
        let undone = commented.undo(2).unwrap();
        assert_eq!(
            undone.value(&location, Property::Name),
            Some("entry_checked")
        );
        assert_eq!(undone.value(&location, Property::Comment), None);
        assert!(
            crate::search::search_with_knowledge(&program, Some(&undone), "Validated", 20)
                .matches
                .is_empty()
        );
        assert_eq!(
            Knowledge::load_at(&program, None, path.clone())
                .unwrap()
                .revision(),
            3
        );
        assert!(
            undone
                .edit(
                    3,
                    &program,
                    program.location(0x9999),
                    Property::Comment,
                    "unmapped".into()
                )
                .is_err()
        );
        let reloaded = Knowledge::load_at(&program, None, path.clone()).unwrap();
        assert!(reloaded.redo_label().is_some());
        assert!(reloaded.redo(2).is_err());
        let redone = reloaded.redo(3).unwrap();
        assert_eq!(
            redone.value(&location, Property::Comment),
            Some("Validated entry")
        );
        assert!(redone.redo_label().is_none());
        let reloaded = Knowledge::load_at(&program, None, path.clone()).unwrap();
        assert_eq!(reloaded.revision(), 4);
        assert_eq!(
            reloaded.value(&location, Property::Comment),
            Some("Validated entry")
        );
        std::fs::remove_file(path).unwrap();
    }
}
