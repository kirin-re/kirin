//! Extensions: WebAssembly components that add commands to Kirin.
//!
//! The user installs an extension by putting its `.wasm` file in the extensions folder
//! (`kirin_analysis::extension::folder`). [`discover`] reads the manifest of each one through the
//! extension host. [`run`] runs a command on a program and commits what the command changed as
//! one undo step.
//!
//! The extension runs in the host process. While it runs, a [`Session`] on the calling thread
//! answers its calls from the snapshots that the command started with. Reading the program needs no
//! permission. Every other call checks the permissions that the user granted, which the caller
//! passes in.
//!
//! `agents/docs/extensions.md` describes the whole design and the API.

mod session;

pub use kirin_analysis::{
    Cancellation,
    extension::{Host, Report, folder},
};
pub use kirin_extension_protocol::{Invocation, Level, Manifest, Permission};
pub use session::Session;

use crate::{knowledge::Knowledge, knowledge::action::Action, references::Index};
use kirin_analysis::extension::Error;
use kirin_core::program::Program;
use kirin_extension_protocol::{Command, Failure};
use std::path::{Path, PathBuf};

/// Extension that loaded, with the manifest it described itself with.
#[derive(Clone, Debug)]
pub struct Extension {
    /// Path of the component.
    pub path: PathBuf,
    pub manifest: Manifest,
}

/// Extension file that did not load, or the extension folder if it cannot be read.
#[derive(Clone, Debug)]
pub struct Broken {
    pub path: PathBuf,
    /// Reason for the user.
    pub reason: String,
}

/// Reads the manifest of every `.wasm` file in `folder`.
///
/// The extensions are returned in order of path. An extension whose ID repeats that of an earlier
/// one is broken, because commands and grants are keyed by the ID. A missing folder contains no
/// extensions, and a folder that cannot be read is returned as the only broken entry.
pub fn discover(
    host: &Host,
    folder: &Path,
    cancel: &Cancellation,
) -> (Vec<Extension>, Vec<Broken>) {
    let mut paths: Vec<PathBuf> = match std::fs::read_dir(folder) {
        Ok(entries) => entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "wasm")
            })
            .collect(),
        // The folder does not exist until the user installs an extension.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            let broken = Broken {
                path: folder.to_path_buf(),
                reason: error.to_string(),
            };
            return (Vec::new(), vec![broken]);
        }
    };
    paths.sort();
    let mut extensions: Vec<Extension> = Vec::new();
    let mut broken = Vec::new();
    for path in paths {
        match host.describe(&path, cancel) {
            Ok(manifest) if extensions.iter().any(|e| e.manifest.id == manifest.id) => {
                broken.push(Broken {
                    reason: tr!("extension-duplicate-id", id = manifest.id.as_str()),
                    path,
                })
            }
            Ok(manifest) => extensions.push(Extension { path, manifest }),
            Err(error) => broken.push(Broken {
                reason: error_text(&error),
                path,
            }),
        }
    }
    (extensions, broken)
}

/// Command of an extension to run, and the state it runs on.
pub struct Run<'a> {
    pub extension: &'a Extension,
    pub command: &'a Command,
    pub invocation: Invocation,
    pub program: &'a Program,
    /// Reference index of `program`.
    pub references: &'a Index,
    pub knowledge: &'a Knowledge,
    /// Permissions that the user granted the extension.
    pub granted: &'a [Permission],
}

/// Result of a command that finished.
pub struct Ran {
    /// Message for the user that the command returned.
    pub message: Option<String>,
    /// Snapshot with the command's changes committed, or `None` if it changed nothing.
    pub knowledge: Option<Knowledge>,
}

/// Reason a command did not finish.
#[derive(Debug)]
pub enum RunError {
    Cancelled,
    /// The run failed. The text is for the user.
    Failed(String),
}

/// Runs a command and commits its changes as one undo step.
///
/// `report` receives the log lines and progress of the extension. The call blocks until the
/// command finishes, so callers run it on a worker thread.
///
/// # Errors
///
/// Returns `RunError::Failed` if the extension fails or returns an error, or if the project changed
/// while the command ran. Nothing is committed then.
pub fn run(
    host: &Host,
    run: Run<'_>,
    cancel: &Cancellation,
    report: impl FnMut(Report),
) -> Result<Ran, RunError> {
    let Run {
        extension,
        command,
        invocation,
        program,
        references,
        knowledge,
        granted,
    } = run;
    let manifest = &extension.manifest;
    let mut session = Session::new(program, references, knowledge, &manifest.id, granted);
    let message = host
        .run(
            &extension.path,
            &command.id,
            invocation,
            cancel,
            |call| session.answer(call),
            report,
        )
        .map_err(|error| match error {
            Error::Cancelled => RunError::Cancelled,
            error => RunError::Failed(error_text(&error)),
        })?;
    let batch = session.into_batch();
    if batch.is_empty() {
        return Ok(Ran {
            message,
            knowledge: None,
        });
    }
    let action = Action::RunExtension {
        extension: manifest.name.clone(),
        command: command.label.clone(),
    };
    let committed = knowledge
        .commit_batch(knowledge.revision(), action, batch)
        .map_err(RunError::Failed)?;
    Ok(Ran {
        message,
        knowledge: Some(committed),
    })
}

/// Returns the text that tells the user why an extension request failed.
pub fn error_text(error: &Error) -> String {
    match error {
        Error::Start(reason) => tr!("extension-host-missing", reason = reason.as_str()),
        Error::Crashed(reason) | Error::Protocol(reason) => {
            tr!("extension-host-failed", reason = reason.as_str())
        }
        Error::Failed(Failure::Command(message)) => message.clone(),
        Error::Failed(Failure::Unsupported(reason)) => {
            tr!("extension-unsupported", reason = reason.as_str())
        }
        Error::Failed(Failure::Load(reason)) => {
            tr!("extension-load-failed", reason = reason.as_str())
        }
        Error::Failed(Failure::Trap(reason)) => tr!("extension-trapped", reason = reason.as_str()),
        Error::Failed(Failure::Manifest(reason)) => {
            tr!("extension-bad-manifest", reason = reason.as_str())
        }
        Error::Memory => tr!("extension-out-of-memory"),
        Error::TimedOut => tr!("extension-timed-out"),
        Error::Cancelled => tr!("extension-cancelled"),
    }
}
