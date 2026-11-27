use super::*;
use kirin_domain::Location;
use std::path::PathBuf;
struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!(
                "kirin-sqlite-{}-{}.kirin",
                std::process::id(),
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
fn image(id: &str) -> ImageIdentity {
    ImageIdentity {
        id: id.into(),
        original_path: "binary".into(),
        sha256: "hash".into(),
        processor: "test".into(),
        processor_version: "1".into(),
        abi: "unknown".into(),
    }
}
fn change(image: &str, address: u64, before: Option<&str>, after: Option<&str>) -> Change {
    let assertion = |v: &str| Assertion {
        value: v.into(),
        origin: Origin::User,
    };
    Change {
        key: AssertionKey {
            location: Location {
                image: image.into(),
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
fn file_is_sqlite_and_unsigned_addresses_are_qualified_by_image() {
    let path = Database::new();
    let mut store = Store::create(&path.0, &[image("a"), image("b")]).unwrap();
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
    assert_eq!(store.snapshot().unwrap().images.len(), 2);
}
#[test]
fn late_constraint_failure_rolls_back_changes_history_and_revision() {
    let path = Database::new();
    let mut store = Store::create(&path.0, &[image("a")]).unwrap();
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
    drop(Store::create(&path.0, &[image("a")]).unwrap());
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
            .filter(|r| matches!(r, Err(Error::Conflict(_))))
            .count(),
        1
    );
    assert_eq!(Store::open(&path.0).unwrap().revision().unwrap(), 1);
}
#[test]
fn history_survives_reopen_and_new_edits_discard_the_redo_branch() {
    let path = Database::new();
    let mut store = Store::create(&path.0, &[image("a")]).unwrap();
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
    let mut store = Store::create(&path.0, &[image("a")]).unwrap();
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
    assert!(Store::create(&path.0, &[]).is_err());
    assert_eq!(std::fs::read(&path.0).unwrap(), b"{\"schema\":1}");
    std::fs::remove_file(&path.0).unwrap();
    drop(Store::create(&path.0, &[]).unwrap());
    let connection = rusqlite::Connection::open(&path.0).unwrap();
    connection.pragma_update(None, "user_version", 999).unwrap();
    drop(connection);
    let before = std::fs::read(&path.0).unwrap();
    assert!(Store::open(&path.0).is_err());
    assert_eq!(std::fs::read(&path.0).unwrap(), before);
}

#[test]
fn indexed_pages_preserve_unsigned_order_and_detect_revision_changes() {
    let path = Database::new();
    let mut store = Store::create(&path.0, &[image("a")]).unwrap();
    let mut second_property = change("a", 0, None, Some("comment"));
    second_property.key.property = "comment".into();
    store
        .commit(
            0,
            transaction(
                "Addresses",
                vec![
                    change("a", u64::MAX, None, Some("high")),
                    change("a", 0, None, Some("zero")),
                    change("a", 1 << 63, None, Some("kernel")),
                    second_property,
                ],
            ),
        )
        .unwrap();
    let first = store.assertions_page(1, "a", "ram", None, 1).unwrap();
    assert_eq!(first[0].0.location.virtual_address, 0);
    assert_eq!(first[0].0.property, "comment");
    let rest = store
        .assertions_page(1, "a", "ram", Some(&first[0].0), 10)
        .unwrap();
    assert_eq!(
        rest.iter()
            .map(|r| r.0.location.virtual_address)
            .collect::<Vec<_>>(),
        vec![0, 1 << 63, u64::MAX]
    );
    store
        .commit(
            1,
            transaction("New", vec![change("a", 3, None, Some("later"))]),
        )
        .unwrap();
    assert!(
        store
            .assertions_page(1, "a", "ram", Some(&first[0].0), 10)
            .is_err()
    );
}
