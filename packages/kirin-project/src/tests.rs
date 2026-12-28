//! Tests for project storage and its undo and redo transactions.

use super::*;
use kirin_core::Location;
use std::path::PathBuf;
struct Database(PathBuf);
impl Database {
    // Returns a database path unique to this call.
    //
    // Tests run in parallel and the macOS clock reads in microseconds, so two tests can
    // collide on the same timestamp.
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "kirin-sqlite-{}-{}-{}.kirin",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )))
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn empty_source(id: &str) -> (SourceFile, &'static [u8]) {
    (
        SourceFile {
            id: format!("sha256:{id}"),
            name: id.into(),
            size: 0,
        },
        &[],
    )
}

fn image(id: &str) -> ProgramRecord {
    ProgramRecord {
        id: id.into(),
        name: id.into(),
        processor: "test".into(),
        engine_version: "1".into(),
        primary_source: format!("sha256:{id}"),
        member: None,
        raw_import: None,
        analysis_options: None,
        analysis_manual: false,
    }
}

fn program_for(id: &str, source: &SourceFile) -> ProgramRecord {
    let mut record = image(id);
    record.primary_source = source.id.clone();
    record
}

fn change(image: &str, address: u64, before: Option<&str>, after: Option<&str>) -> Change {
    let assertion = |v: &str| Assertion {
        value: v.into(),
        origin: Origin::User,
    };
    Change {
        key: AssertionKey {
            location: Location {
                program: image.into(),
                address_space: "ram".into(),
                virtual_address: address,
            },
            property: "name".into(),
        },
        before: before.map(assertion),
        after: after.map(assertion),
    }
}

fn transaction(label: &str, changes: Vec<Change>) -> Transaction {
    Transaction {
        label: label.into(),
        changes,
    }
}

#[test]
fn snapshot_lookup_keeps_sql_and_deserialized_key_order() {
    let path = Database::new();
    let mut store = Store::create(
        &path.0,
        &[empty_source("a"), empty_source("b")],
        &[image("a"), image("b")],
    )
    .unwrap();
    let mut changes = Vec::new();

    for image in ["b", "a"] {
        for space in ["ram", "kirin.types"] {
            for address in [u64::MAX, 256, 255, 0] {
                for property in ["name", "comment"] {
                    let mut entry = change(image, address, None, Some(property));
                    entry.key.location.address_space = space.into();
                    entry.key.property = property.into();
                    changes.push(entry);
                }
            }
        }
    }
    store
        .commit(0, transaction("Annotations", changes.clone()))
        .unwrap();
    let snapshot = store.snapshot().unwrap();
    let mut json = serde_json::to_value(&snapshot).unwrap();
    json["assertions"].as_array_mut().unwrap().reverse();
    let restored: Project = serde_json::from_value(json).unwrap();

    for project in [&snapshot, &restored] {
        for entry in &changes {
            assert_eq!(project.assertion(&entry.key), entry.after.as_ref());
            let mut absent = entry.key.clone();
            absent.property = "missing".into();
            assert!(project.assertion(&absent).is_none());
        }
    }
    store.undo(1).unwrap();
    assert!(
        store
            .snapshot()
            .unwrap()
            .assertion(&changes[0].key)
            .is_none()
    );
    store.redo(2).unwrap();
    assert_eq!(
        store.snapshot().unwrap().assertion(&changes[0].key),
        changes[0].after.as_ref()
    );
}

#[test]
fn file_is_sqlite_and_unsigned_addresses_are_qualified_by_image() {
    let path = Database::new();
    let mut store = Store::create(
        &path.0,
        &[empty_source("a"), empty_source("b")],
        &[image("a"), image("b")],
    )
    .unwrap();
    let a = change("a", u64::MAX, None, Some("high_a"));
    let b = change("b", u64::MAX, None, Some("high_b"));
    store
        .commit(0, transaction("Names", vec![a.clone(), b.clone()]))
        .unwrap();
    drop(store);
    assert!(
        std::fs::read(&path.0)
            .unwrap()
            .starts_with(b"SQLite format 3\0")
    );
    let store = Store::open(&path.0).unwrap();
    assert_eq!(store.assertion(&a.key).unwrap(), a.after);
    assert_eq!(store.assertion(&b.key).unwrap(), b.after);
    assert_eq!(store.snapshot().unwrap().programs.len(), 2);
}

#[test]
fn late_constraint_failure_rolls_back_changes_history_and_revision() {
    let path = Database::new();
    let mut store = Store::create(&path.0, &[empty_source("a")], &[image("a")]).unwrap();
    let valid = change("a", 1, None, Some("valid"));
    let bad = change("missing", 2, None, Some("invalid"));
    assert!(
        store
            .commit(
                0,
                transaction("Invalid bulk edit", vec![valid.clone(), bad])
            )
            .is_err()
    );
    assert_eq!(store.revision().unwrap(), 0);
    assert!(store.assertion(&valid.key).unwrap().is_none());
    assert!(store.snapshot().unwrap().undo_label().is_none());
    assert!(
        store
            .commit(0, transaction("Duplicate key", vec![valid.clone(), valid]))
            .is_err()
    );
    assert_eq!(store.revision().unwrap(), 0);
}

#[test]
fn independent_connections_cannot_both_commit_the_same_revision() {
    let path = Database::new();
    drop(Store::create(&path.0, &[empty_source("a")], &[image("a")]).unwrap());
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let handles: Vec<_> = (0..2)
        .map(|i| {
            let path = path.0.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let mut store = Store::open(&path).unwrap();
                barrier.wait();
                store.commit(
                    0,
                    transaction("Race", vec![change("a", i, None, Some("name"))]),
                )
            })
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, Err(Error::StaleRevision)))
            .count(),
        1
    );
    assert_eq!(Store::open(&path.0).unwrap().revision().unwrap(), 1);
}

#[test]
fn history_survives_reopen_and_new_edits_discard_the_redo_branch() {
    let path = Database::new();
    let mut store = Store::create(&path.0, &[empty_source("a")], &[image("a")]).unwrap();
    store
        .commit(
            0,
            transaction("First", vec![change("a", 1, None, Some("one"))]),
        )
        .unwrap();
    store
        .commit(
            1,
            transaction("Second", vec![change("a", 1, Some("one"), Some("two"))]),
        )
        .unwrap();
    store.undo(2).unwrap();
    drop(store);
    let mut store = Store::open(&path.0).unwrap();
    assert_eq!(store.snapshot().unwrap().redo_label(), Some("Second"));
    store.redo(3).unwrap();
    store.undo(4).unwrap();
    store
        .commit(
            5,
            transaction("Branch", vec![change("a", 1, Some("one"), Some("branch"))]),
        )
        .unwrap();
    assert!(store.redo(6).is_err());
    let snapshot = store.snapshot().unwrap();
    assert_eq!(snapshot.revision, 6);
    assert_eq!(snapshot.undo_label(), Some("Branch"));
    assert!(snapshot.redo_label().is_none());
}

#[test]
fn extension_payloads_are_namespaced_versioned_and_revision_checked() {
    let path = Database::new();
    let mut store = Store::create(&path.0, &[empty_source("a")], &[image("a")]).unwrap();
    let data = ExtensionData {
        schema: 7,
        value: serde_json::json!({"unknown_field":[1,"retained"]}),
    };
    store.set_extension(0, "example.findings", &data).unwrap();
    assert!(store.set_extension(0, "example.findings", &data).is_err());
    drop(store);
    let snapshot = Store::open(&path.0).unwrap().snapshot().unwrap();
    assert_eq!(snapshot.extensions["example.findings"].schema, 7);
    assert_eq!(snapshot.extensions["example.findings"].value, data.value);
}

#[test]
fn json_and_future_schemas_are_rejected_without_rewriting() {
    let path = Database::new();
    std::fs::write(&path.0, b"{\"schema\":1}").unwrap();
    assert!(Store::open(&path.0).is_err());
    assert!(Store::create(&path.0, &[], &[]).is_err());
    assert_eq!(std::fs::read(&path.0).unwrap(), b"{\"schema\":1}");
    std::fs::remove_file(&path.0).unwrap();
    drop(Store::create(&path.0, &[], &[]).unwrap());
    let connection = rusqlite::Connection::open(&path.0).unwrap();
    connection.pragma_update(None, "user_version", 999).unwrap();
    drop(connection);
    let before = std::fs::read(&path.0).unwrap();
    assert!(Store::open(&path.0).is_err());
    assert_eq!(std::fs::read(&path.0).unwrap(), before);

    // Earlier schemas are refused too, because this version has no migration path.
    let connection = rusqlite::Connection::open(&path.0).unwrap();
    connection.pragma_update(None, "user_version", 1).unwrap();
    drop(connection);
    let before = std::fs::read(&path.0).unwrap();
    assert!(Store::open(&path.0).is_err());
    assert_eq!(std::fs::read(&path.0).unwrap(), before);
}

fn source(bytes: &[u8], name: &str) -> SourceFile {
    SourceFile {
        id: format!("sha256:{name}"),
        name: name.into(),
        size: bytes.len() as u64,
    }
}

#[test]
fn sources_are_embedded_deduplicated_and_streamed_back() {
    let path = Database::new();
    let firmware = vec![0x5au8; 3 << 20];
    let main = source(&firmware, "firmware");
    let mut primary = image("a");
    primary.primary_source = main.id.clone();
    let mut store = Store::create(&path.0, &[(main.clone(), &firmware)], &[primary]).unwrap();
    assert_eq!(store.revision().unwrap(), 0);

    // The same file again changes nothing.
    assert_eq!(store.add_source(0, &main, &firmware).unwrap(), 0);
    let overlay = b"second file";
    let second = source(overlay, "overlay");
    assert_eq!(store.add_source(0, &second, overlay).unwrap(), 1);
    assert!(
        store.add_source(0, &second, overlay).is_err(),
        "stale revision"
    );
    let wrong = SourceFile {
        size: 3,
        ..source(b"x", "bad")
    };
    assert!(store.add_source(1, &wrong, b"x").is_err());
    let snapshot = Store::open(&path.0).unwrap().snapshot().unwrap();
    assert_eq!(snapshot.sources, vec![main.clone(), second.clone()]);
    assert_eq!(
        Some(snapshot.programs[0].primary_source.as_str()),
        Some(main.id.as_str())
    );
    let mut read = Vec::new();
    assert_eq!(
        store.read_source(&main.id, &mut read).unwrap(),
        firmware.len() as u64
    );
    assert_eq!(read, firmware);
    assert!(
        store
            .read_source("sha256:missing", &mut Vec::new())
            .is_err()
    );

    // A primary source must exist.
    let other = Database::new();
    let mut orphan = image("b");
    orphan.primary_source = "sha256:missing".into();
    assert!(Store::create(&other.0, &[], &[orphan]).is_err());
    assert!(!other.0.exists());
}

#[test]
fn saving_writes_a_complete_copy_atomically() {
    let path = Database::new();
    let bytes = b"binary bytes".to_vec();
    let main = source(&bytes, "main");
    let mut store = Store::create(
        &path.0,
        &[(main.clone(), &bytes)],
        &[program_for("a", &main)],
    )
    .unwrap();
    store
        .commit(
            0,
            transaction("Name", vec![change("a", 0x10, None, Some("entry"))]),
        )
        .unwrap();
    let saved = Database::new();
    std::fs::write(&saved.0, b"previous project").unwrap();
    store.save_to(&saved.0).unwrap();
    let copy = Store::open(&saved.0).unwrap();
    let snapshot = copy.snapshot().unwrap();
    assert_eq!(snapshot.revision, 1);
    assert_eq!(snapshot.undo_label(), Some("Name"));
    let mut read = Vec::new();
    copy.read_source(&main.id, &mut read).unwrap();
    assert_eq!(read, bytes);

    // No temporary file is left beside it.
    let directory = saved.0.parent().unwrap();
    let name = saved.0.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        std::fs::read_dir(directory)
            .unwrap()
            .flatten()
            .all(|entry| !entry
                .file_name()
                .to_string_lossy()
                .starts_with(&format!(".{name}.saving")))
    );

    // Editing the working copy afterwards leaves the saved file unchanged.
    store
        .commit(
            1,
            transaction("Comment", vec![change("a", 0x20, None, Some("later"))]),
        )
        .unwrap();
    assert_eq!(Store::open(&saved.0).unwrap().revision().unwrap(), 1);
}

#[test]
fn saving_over_existing_project_updates_in_place_without_replacing_file() {
    let path = Database::new();
    let bytes = vec![0x5au8; 256 * 1024];
    let main = source(&bytes, "main");
    let mut store = Store::create(
        &path.0,
        &[(main.clone(), &bytes)],
        &[program_for("a", &main)],
    )
    .unwrap();
    let saved = Database::new();
    store.save_to(&saved.0).unwrap();

    #[cfg(unix)]
    let inode_before = {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(&saved.0).unwrap().ino()
    };

    // Commit edits, undo, add an extension payload, and add a second source.
    let r1 = store
        .commit(
            0,
            transaction("Name", vec![change("a", 0x10, None, Some("entry"))]),
        )
        .unwrap();
    let r2 = store
        .commit(
            r1,
            transaction("Comment", vec![change("a", 0x20, None, Some("note"))]),
        )
        .unwrap();
    let r3 = store.undo(r2).unwrap();
    let r4 = store
        .set_extension(
            r3,
            "example.ext",
            &ExtensionData {
                schema: 1,
                value: serde_json::json!({ "ok": true }),
            },
        )
        .unwrap();
    let extra_bytes = b"extra region".to_vec();
    let extra = source(&extra_bytes, "extra");
    let r5 = store.add_source(r4, &extra, &extra_bytes).unwrap();

    store.save_to(&saved.0).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(std::fs::metadata(&saved.0).unwrap().ino(), inode_before);
    }

    let copy = Store::open(&saved.0).unwrap();
    let snapshot = copy.snapshot().unwrap();
    assert_eq!(snapshot.revision, r5);
    assert_eq!(snapshot.undo_label(), Some("Name"));
    assert_eq!(snapshot.redo_label(), Some("Comment"));
    assert_eq!(snapshot.extensions["example.ext"].value["ok"], true);

    let mut read_main = Vec::new();
    copy.read_source(&main.id, &mut read_main).unwrap();
    assert_eq!(read_main, bytes);

    let mut read_extra = Vec::new();
    copy.read_source(&extra.id, &mut read_extra).unwrap();
    assert_eq!(read_extra, extra_bytes);
}

#[test]
fn saving_over_unrelated_project_falls_back_to_compacted_copy() {
    let first_path = Database::new();
    let first_bytes = vec![0x11u8; 256 * 1024];
    let first_source = source(&first_bytes, "first");
    let first = Store::create(
        &first_path.0,
        &[(first_source.clone(), &first_bytes)],
        &[program_for("first", &first_source)],
    )
    .unwrap();
    let saved = Database::new();
    first.save_to(&saved.0).unwrap();

    let second_path = Database::new();
    let second_bytes = b"small".to_vec();
    let second_source = source(&second_bytes, "second");
    let second = Store::create(
        &second_path.0,
        &[(second_source.clone(), &second_bytes)],
        &[program_for("second", &second_source)],
    )
    .unwrap();
    second.save_to(&saved.0).unwrap();

    let copy = Store::open(&saved.0).unwrap();
    assert_eq!(copy.sources().unwrap().len(), 1);
    assert_eq!(copy.sources().unwrap()[0].id, second_source.id);
    // Compacted copy drops the old 256 KiB BLOB instead of keeping it as free pages.
    assert!(std::fs::metadata(&saved.0).unwrap().len() < 128 * 1024);
}
