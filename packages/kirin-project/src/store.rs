//! SQLite implementation of [`Store`].
//!
//! Each write runs in one immediate SQLite transaction. Before it changes anything, the store
//! checks that the project is still at the caller's expected revision.

use super::*;
use kirin_core::Location;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::{fmt, path::Path, time::Duration};
// The ASCII bytes of "KIRN".
const APPLICATION_ID: i64 = 0x4b49524e;

//
// MARK: Errors
//

/// Errors that [`Store`] operations return.
#[derive(Debug)]
pub enum Error {
    /// An SQLite error.
    Sql(rusqlite::Error),
    /// A file system error.
    Io(std::io::Error),
    /// The file is an SQLite database, but not a Kirin project of schema [`PROJECT_VERSION`].
    ///
    /// `application` and `schema` are the application ID and schema version of the file.
    NotAProject { application: i64, schema: i64 },
    /// The project is no longer at the revision that the caller expects.
    StaleRevision,
    /// An assertion differs from the `before` value of a change to commit.
    AssertionChanged,
    /// There is no transaction to undo.
    NothingToUndo,
    /// There is no undone transaction to redo.
    NothingToRedo,
    /// An assertion differs from the value that the transaction to undo or redo expects.
    HistoryConflict,
    /// A transaction changes the same assertion key more than once.
    DuplicateKey,
    /// An extension namespace has no dot.
    UnqualifiedNamespace,
    /// An extension payload cannot be written or read as JSON.
    Payload(serde_json::Error),
    /// The project has no source file with this identity.
    MissingSource(String),
    /// The size of a source file differs from the length of its bytes.
    SourceSizeMismatch,
    /// A source file is larger than SQLite can store.
    SourceTooLarge,
    /// The path to save a project to has no file name.
    MissingFileName,
    /// The revision counter reached its maximum.
    RevisionExhausted,
}

// English text for logs. `kirin-app` shows the user a translated message instead.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sql(e) => write!(f, "{e}"),
            Self::Io(e) => write!(f, "{e}"),
            Self::NotAProject {
                application,
                schema,
            } => write!(
                f,
                "Unsupported Kirin database (application {application:#x}, schema {schema})"
            ),
            Self::StaleRevision => f.write_str("Project changed since its revision was read"),
            Self::AssertionChanged => f.write_str("Assertion changed before the commit"),
            Self::NothingToUndo => f.write_str("No project edit to undo"),
            Self::NothingToRedo => f.write_str("No project edit to redo"),
            Self::HistoryConflict => f.write_str("History conflicts with current assertions"),
            Self::DuplicateKey => f.write_str("Duplicate assertion key in transaction"),
            Self::UnqualifiedNamespace => f.write_str("Extension namespace must be qualified"),
            Self::Payload(e) => write!(f, "Invalid extension payload: {e}"),
            Self::MissingSource(id) => write!(f, "The project has no source {id}"),
            Self::SourceSizeMismatch => f.write_str("Source size does not match its bytes"),
            Self::SourceTooLarge => f.write_str("Source is too large"),
            Self::MissingFileName => f.write_str("A project file needs a name"),
            Self::RevisionExhausted => f.write_str("Project revision exhausted"),
        }
    }
}

impl std::error::Error for Error {}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sql(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Result type that every [`Store`] operation returns.
pub type Result<T> = std::result::Result<T, Error>;

//
// MARK: Store
//

/// Reads and writes one `.kirin` project database through an open SQLite connection.
pub struct Store {
    connection: Connection,
}

impl Store {
    /// Creates a project database at `path` with `sources` and `images`.
    ///
    /// Parent folders are created as needed. The call fails if `path` already exists. If
    /// creation fails after the file was made, the file is removed.
    pub fn create(
        path: &Path,
        sources: &[(SourceFile, &[u8])],
        images: &[ImageIdentity],
    ) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        let initialized = (|| {
            let mut connection =
                Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            configure(&connection)?;
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(include_str!("schema.sql"))?;

            for (source, bytes) in sources {
                insert_source(&tx, source, bytes)?;
            }
            for image in images {
                tx.execute(
                    "INSERT INTO images VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    params![
                        image.id,
                        image.original_path,
                        image.sha256,
                        image.processor,
                        image.processor_version,
                        image.abi,
                        image.primary_source
                    ],
                )?;
            }
            tx.commit()?;
            Ok(Self { connection })
        })();

        if initialized.is_err() {
            let _ = std::fs::remove_file(path);
        }

        initialized
    }

    /// Opens an existing project database at `path`.
    ///
    /// # Errors
    ///
    /// - [`Error::NotAProject`] if the file does not have the Kirin application ID and current
    ///   schema version.
    /// - [`Error::Sql`] if the file cannot be read as a database.
    pub fn open(path: &Path) -> Result<Self> {
        let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let app: i64 = connection.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if app != APPLICATION_ID || version != PROJECT_VERSION as i64 {
            return Err(Error::NotAProject {
                application: app,
                schema: version,
            });
        }
        configure(&connection)?;
        Ok(Self { connection })
    }

    //
    // MARK: Transactions
    //

    /// Returns the current revision of the project.
    pub fn revision(&self) -> Result<u64> {
        Ok(meta(&self.connection)?.0)
    }

    /// Returns the assertion stored under `key`, or `None` if it is absent.
    pub fn assertion(&self, key: &AssertionKey) -> Result<Option<Assertion>> {
        assertion(&self.connection, key)
    }

    /// Applies `transaction` if the project is still at revision `expected`, and returns the
    /// new revision.
    ///
    /// Committing removes the transactions that were undone, so they can no longer be redone.
    /// Committing an empty transaction changes nothing and returns the current revision.
    ///
    /// # Errors
    ///
    /// - [`Error::StaleRevision`] if the revision differs from `expected`.
    /// - [`Error::AssertionChanged`] if the current value of an assertion differs from its
    ///   `before` value.
    /// - [`Error::DuplicateKey`] if the transaction repeats a key.
    pub fn commit(&mut self, expected: u64, transaction: Transaction) -> Result<u64> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (revision, cursor) = meta(&tx)?;
        check_revision(revision, expected)?;
        let mut keys = std::collections::BTreeSet::new();

        for change in &transaction.changes {
            if !keys.insert(&change.key) {
                return Err(Error::DuplicateKey);
            }
            if assertion(&tx, &change.key)? != change.before {
                return Err(Error::AssertionChanged);
            }
        }

        if transaction.changes.is_empty() {
            return Ok(revision);
        }
        tx.execute("DELETE FROM transactions WHERE id>?1", [cursor])?;
        tx.execute(
            "INSERT INTO transactions(label) VALUES(?1)",
            [&transaction.label],
        )?;
        let id = tx.last_insert_rowid();

        for (ordinal, change) in transaction.changes.iter().enumerate() {
            let before = parts(change.before.as_ref());
            let after = parts(change.after.as_ref());
            tx.execute(
                "INSERT INTO changes VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                params![
                    id,
                    ordinal as i64,
                    change.key.location.image,
                    change.key.location.address_space,
                    change.key.location.virtual_address.to_be_bytes().as_slice(),
                    change.key.property,
                    before.0,
                    before.1,
                    before.2,
                    after.0,
                    after.1,
                    after.2
                ],
            )?;
            put(&tx, &change.key, change.after.as_ref())?;
        }
        let next = advance(&tx, revision, id)?;
        tx.commit()?;

        Ok(next)
    }

    /// Undoes the last transaction and returns the new revision.
    ///
    /// # Errors
    ///
    /// - [`Error::StaleRevision`] if the revision differs from `expected`.
    /// - [`Error::NothingToUndo`] if there is no transaction to undo.
    /// - [`Error::HistoryConflict`] if an assertion no longer matches the history.
    pub fn undo(&mut self, expected: u64) -> Result<u64> {
        self.history(expected, false)
    }

    /// Redoes the last undone transaction and returns the new revision.
    ///
    /// # Errors
    ///
    /// - [`Error::StaleRevision`] if the revision differs from `expected`.
    /// - [`Error::NothingToRedo`] if there is no undone transaction to redo.
    /// - [`Error::HistoryConflict`] if an assertion no longer matches the history.
    pub fn redo(&mut self, expected: u64) -> Result<u64> {
        self.history(expected, true)
    }

    fn history(&mut self, expected: u64, redo: bool) -> Result<u64> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (revision, cursor) = meta(&tx)?;
        check_revision(revision, expected)?;

        let id: Option<i64> = if redo {
            tx.query_row(
                "SELECT min(id) FROM transactions WHERE id>?1",
                [cursor],
                |r| r.get(0),
            )?
        } else {
            (cursor != 0).then_some(cursor)
        };
        let id = id.ok_or(if redo {
            Error::NothingToRedo
        } else {
            Error::NothingToUndo
        })?;
        let transaction = read_transaction(&tx, id)?;

        for change in &transaction.changes {
            let (before, after) = if redo {
                (&change.before, &change.after)
            } else {
                (&change.after, &change.before)
            };
            if assertion(&tx, &change.key)? != *before {
                return Err(Error::HistoryConflict);
            }
            put(&tx, &change.key, after.as_ref())?;
        }

        let next_cursor = if redo {
            id
        } else {
            tx.query_row(
                "SELECT coalesce(max(id),0) FROM transactions WHERE id<?1",
                [id],
                |r| r.get(0),
            )?
        };
        let next = advance(&tx, revision, next_cursor)?;
        tx.commit()?;

        Ok(next)
    }

    //
    // MARK: Project contents
    //

    /// Returns a [`Project`] with the whole contents of the store at the current revision.
    ///
    /// The call reads every image, source, assertion, and transaction. To read one assertion, use
    /// [`Store::assertion`] instead.
    pub fn snapshot(&self) -> Result<Project> {
        let tx = self.connection.unchecked_transaction()?;
        let (revision, cursor) = meta(&tx)?;
        let images=tx.prepare("SELECT id,original_path,sha256,processor,processor_version,abi,primary_source FROM images ORDER BY rowid")?.query_map([],|r|Ok(ImageIdentity {id:r.get(0)?,original_path:r.get(1)?,sha256:r.get(2)?,processor:r.get(3)?,processor_version:r.get(4)?,abi:r.get(5)?,primary_source:r.get(6)?}))?.collect::<std::result::Result<Vec<_>,_>>()?;
        let sources = sources(&tx)?;
        let assertions=tx.prepare("SELECT image,address_space,address,property,value,origin_kind,origin_source FROM assertions ORDER BY image,address_space,address,property")?.query_map([],|r|Ok((read_key(r,0)?, read_assertion(r,4)?.ok_or(rusqlite::Error::InvalidQuery)?)))?.collect::<std::result::Result<Vec<_>,_>>()?;
        let ids = tx
            .prepare("SELECT id FROM transactions ORDER BY id")?
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut undo = Vec::new();
        let mut redo = Vec::new();

        for id in ids {
            let t = read_transaction(&tx, id)?;
            if id <= cursor {
                undo.push(t)
            } else {
                redo.push(t)
            }
        }
        redo.reverse();
        let mut extensions = BTreeMap::new();
        let mut stmt = tx.prepare("SELECT namespace,schema_version,payload FROM extension_data")?;

        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u32>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (name, schema, payload) = row?;
            let value = serde_json::from_str(&payload).map_err(Error::Payload)?;
            extensions.insert(name, ExtensionData { schema, value });
        }
        drop(stmt);
        tx.commit()?;
        Ok(Project {
            schema: PROJECT_VERSION,
            revision,
            images,
            sources,
            assertions,
            undo,
            redo,
            extensions,
        })
    }

    /// Returns metadata for all embedded source files without reading their bytes.
    pub fn sources(&self) -> Result<Vec<SourceFile>> {
        sources(&self.connection)
    }

    /// Embeds a source file unless a file with the same identity is already present.
    ///
    /// If the file is already present, nothing changes. The current revision is returned.
    pub fn add_source(&mut self, expected: u64, source: &SourceFile, bytes: &[u8]) -> Result<u64> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (revision, cursor) = meta(&tx)?;
        check_revision(revision, expected)?;
        if sources(&tx)?.iter().any(|s| s.id == source.id) {
            return Ok(revision);
        }
        insert_source(&tx, source, bytes)?;
        let next = advance(&tx, revision, cursor)?;
        tx.commit()?;
        Ok(next)
    }

    /// Adds `image` to the project in one transaction.
    ///
    /// The `extensions` payloads are written with it, and so are the files of `added` that the
    /// store does not have yet. The addition is not an undo step.
    pub fn add_image(
        &mut self,
        expected: u64,
        image: &ImageIdentity,
        added: &[(&SourceFile, &[u8])],
        extensions: &[(&str, &ExtensionData)],
    ) -> Result<u64> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (revision, cursor) = meta(&tx)?;
        check_revision(revision, expected)?;
        let held = sources(&tx)?;

        for (source, bytes) in added {
            if !held.iter().any(|s| s.id == source.id) {
                insert_source(&tx, source, bytes)?;
            }
        }
        tx.execute(
            "INSERT INTO images VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                image.id,
                image.original_path,
                image.sha256,
                image.processor,
                image.processor_version,
                image.abi,
                image.primary_source
            ],
        )?;

        for (namespace, data) in extensions {
            let payload = serde_json::to_string(&data.value).map_err(Error::Payload)?;
            tx.execute("INSERT INTO extension_data VALUES(?1,?2,?3) ON CONFLICT(namespace) DO UPDATE SET schema_version=excluded.schema_version,payload=excluded.payload",params![namespace,data.schema,payload])?;
        }
        let next = advance(&tx, revision, cursor)?;
        tx.commit()?;

        Ok(next)
    }

    /// Writes the bytes of the embedded source `id` to `out` and returns how many were written.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingSource`] if the project has no source with `id`.
    pub fn read_source(&self, id: &str, out: &mut impl std::io::Write) -> Result<u64> {
        let row: i64 = self
            .connection
            .query_row("SELECT rowid FROM sources WHERE id=?1", [id], |r| r.get(0))
            .optional()?
            .ok_or_else(|| Error::MissingSource(id.to_owned()))?;
        let mut blob =
            self.connection
                .blob_open(rusqlite::MAIN_DB, "sources", "bytes", row, true)?;
        Ok(std::io::copy(&mut blob, out)?)
    }

    /// Writes a compacted copy of the project to `path`.
    ///
    /// The copy is first written to a temporary file beside `path` and then renamed over it, so
    /// `path` changes only once the copy is complete. The store's own file is not changed, and
    /// later edits do not change the copy.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        let directory = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let name = path.file_name().ok_or(Error::MissingFileName)?;
        let temporary = directory.join(format!(
            ".{}.saving-{}",
            name.to_string_lossy(),
            std::process::id()
        ));
        let _ = std::fs::remove_file(&temporary);
        let result = (|| {
            self.connection
                .execute("VACUUM INTO ?1", [temporary.to_string_lossy()])?;
            // Windows flushes only through a handle that may write.
            std::fs::OpenOptions::new()
                .write(true)
                .open(&temporary)?
                .sync_all()?;
            std::fs::rename(&temporary, path)?;
            // Syncing the folder makes the rename itself durable.
            if let Ok(directory) = std::fs::File::open(directory) {
                let _ = directory.sync_all();
            }
            Ok(())
        })();

        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }

        result
    }

    /// Stores `data` under `namespace` and returns the new revision.
    ///
    /// Any earlier payload under `namespace` is replaced.
    ///
    /// Extension payloads are not undo steps.
    ///
    /// # Errors
    ///
    /// - [`Error::StaleRevision`] if the revision differs from `expected`.
    /// - [`Error::UnqualifiedNamespace`] if `namespace` has no dot. A valid namespace looks like
    ///   `example.findings`.
    pub fn set_extension(
        &mut self,
        expected: u64,
        namespace: &str,
        data: &ExtensionData,
    ) -> Result<u64> {
        if !namespace.contains('.') {
            return Err(Error::UnqualifiedNamespace);
        }
        let payload = serde_json::to_string(&data.value).map_err(Error::Payload)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (revision, cursor) = meta(&tx)?;
        check_revision(revision, expected)?;
        tx.execute("INSERT INTO extension_data VALUES(?1,?2,?3) ON CONFLICT(namespace) DO UPDATE SET schema_version=excluded.schema_version,payload=excluded.payload",params![namespace,data.schema,payload])?;
        let next = advance(&tx, revision, cursor)?;
        tx.commit()?;

        Ok(next)
    }
}

//
// MARK: Database access
//

// The bytes go to SQLite in 1 MiB chunks through blob I/O, so SQLite does not buffer the whole
// file.
fn insert_source(c: &Connection, source: &SourceFile, bytes: &[u8]) -> Result<()> {
    if bytes.len() as u64 != source.size {
        return Err(Error::SourceSizeMismatch);
    }
    let size = i64::try_from(source.size).map_err(|_| Error::SourceTooLarge)?;
    c.execute(
        "INSERT INTO sources VALUES(?1,?2,?3,?4,zeroblob(?4))",
        params![source.id, source.name, source.original_path, size],
    )?;
    let row = c.last_insert_rowid();
    let mut blob = c.blob_open(rusqlite::MAIN_DB, "sources", "bytes", row, false)?;

    for chunk in bytes.chunks(1 << 20) {
        std::io::Write::write_all(&mut blob, chunk)?;
    }

    Ok(())
}

fn sources(c: &Connection) -> Result<Vec<SourceFile>> {
    Ok(
        c.prepare("SELECT id,name,original_path,size FROM sources ORDER BY id")?
            .query_map([], |r| {
                Ok(SourceFile {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    original_path: r.get(2)?,
                    size: u64::try_from(r.get::<_, i64>(3)?)
                        .map_err(|_| rusqlite::Error::InvalidQuery)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?,
    )
}

fn configure(c: &Connection) -> Result<()> {
    c.busy_timeout(Duration::from_secs(3))?;
    c.pragma_update(None, "foreign_keys", true)?;
    c.pragma_update(None, "synchronous", "FULL")?;
    Ok(())
}

fn meta(c: &Connection) -> Result<(u64, i64)> {
    Ok(c.query_row(
        "SELECT revision,cursor FROM project_meta WHERE singleton=1",
        [],
        |r| {
            let revision: i64 = r.get(0)?;
            Ok((
                u64::try_from(revision).map_err(|_| rusqlite::Error::InvalidQuery)?,
                r.get(1)?,
            ))
        },
    )?)
}

fn check_revision(actual: u64, expected: u64) -> Result<()> {
    if actual == expected {
        Ok(())
    } else {
        Err(Error::StaleRevision)
    }
}

fn advance(c: &Connection, revision: u64, cursor: i64) -> Result<u64> {
    let next = revision
        .checked_add(1)
        .filter(|v| *v <= i64::MAX as u64)
        .ok_or(Error::RevisionExhausted)?;
    c.execute(
        "UPDATE project_meta SET revision=?1,cursor=?2 WHERE singleton=1",
        params![next as i64, cursor],
    )?;
    Ok(next)
}

fn parts(assertion: Option<&Assertion>) -> (Option<&str>, Option<&str>, Option<&str>) {
    match assertion {
        None => (None, None, None),
        Some(a) => {
            let (kind, source) = match &a.origin {
                Origin::User => ("user", ""),
                Origin::Extension(s) => ("extension", s.as_str()),
                Origin::Imported(s) => ("imported", s.as_str()),
            };
            (Some(&a.value), Some(kind), Some(source))
        }
    }
}

fn read_assertion(r: &rusqlite::Row<'_>, i: usize) -> rusqlite::Result<Option<Assertion>> {
    let Some(value) = r.get::<_, Option<String>>(i)? else {
        return Ok(None);
    };
    let kind: String = r.get(i + 1)?;
    let source: String = r.get(i + 2)?;
    let origin = match kind.as_str() {
        "user" => Origin::User,
        "extension" => Origin::Extension(source),
        "imported" => Origin::Imported(source),
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(Some(Assertion { value, origin }))
}

fn read_key(r: &rusqlite::Row<'_>, i: usize) -> rusqlite::Result<AssertionKey> {
    let bytes: Vec<u8> = r.get(i + 2)?;
    let bytes: [u8; 8] = bytes
        .try_into()
        .map_err(|_| rusqlite::Error::InvalidQuery)?;
    Ok(AssertionKey {
        location: Location {
            image: r.get(i)?,
            address_space: r.get(i + 1)?,
            virtual_address: u64::from_be_bytes(bytes),
        },
        property: r.get(i + 3)?,
    })
}

fn assertion(c: &Connection, key: &AssertionKey) -> Result<Option<Assertion>> {
    Ok(c.query_row("SELECT value,origin_kind,origin_source FROM assertions WHERE image=?1 AND address_space=?2 AND address=?3 AND property=?4",params![key.location.image,key.location.address_space,key.location.virtual_address.to_be_bytes().as_slice(),key.property],|r|read_assertion(r,0)).optional()?.flatten())
}

fn put(c: &Connection, key: &AssertionKey, value: Option<&Assertion>) -> Result<()> {
    if let Some(value) = value {
        let p = parts(Some(value));
        c.execute("INSERT INTO assertions VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(image,address_space,address,property) DO UPDATE SET value=excluded.value,origin_kind=excluded.origin_kind,origin_source=excluded.origin_source",params![key.location.image,key.location.address_space,key.location.virtual_address.to_be_bytes().as_slice(),key.property,p.0,p.1,p.2])?;
    } else {
        c.execute("DELETE FROM assertions WHERE image=?1 AND address_space=?2 AND address=?3 AND property=?4",params![key.location.image,key.location.address_space,key.location.virtual_address.to_be_bytes().as_slice(),key.property])?;
    }
    Ok(())
}

fn read_transaction(c: &Connection, id: i64) -> Result<Transaction> {
    let label = c.query_row("SELECT label FROM transactions WHERE id=?1", [id], |r| {
        r.get(0)
    })?;
    let changes=c.prepare("SELECT image,address_space,address,property,before_value,before_kind,before_source,after_value,after_kind,after_source FROM changes WHERE transaction_id=?1 ORDER BY ordinal")?.query_map([id],|r|Ok(Change {key:read_key(r,0)?,before:read_assertion(r,4)?,after:read_assertion(r,7)?}))?.collect::<std::result::Result<Vec<_>,_>>()?;
    Ok(Transaction { label, changes })
}
