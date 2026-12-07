//! Runs the Kuna engine and talks to it.
//!
//! - `process`: one bounded, cancellable process per query.
//! - `memory`: the memory cap for each run and the watchdog that enforces it.
//! - `gate`: how many engines run at once.
//! - `server`: resident servers that keep a program loaded between requests.
//! - `wire`: the JSON the engine prints.
//! - `input`: the file the engine is given to read.
//! - `memory_map`: the memory-map document that a raw image is read through.

pub mod server;

pub(crate) mod gate;
pub(crate) mod input;
pub(crate) mod memory;
mod memory_map;
pub(crate) mod process;
pub(crate) mod wire;

use crate::{Cancellation, Error, Result, TESTED_VERSION};
use kirin_core::program::Program;
use std::{ffi::OsStr, path::PathBuf, time::Duration};

static ENGINE_PATH: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Sets the engine executable that [`Kuna::discover`] returns, or `None` to search for one.
pub fn set_engine_path(path: Option<PathBuf>) {
    *ENGINE_PATH.write().unwrap() = path;
}

/// Handle to a Kuna executable, through which every engine request runs.
#[derive(Clone)]
pub struct Kuna {
    pub(crate) executable: PathBuf,
}

impl Kuna {
    /// Creates a handle for the engine at `executable`.
    ///
    /// A bare name is looked up on the search path when the engine starts.
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
        }
    }

    /// Finds the engine executable.
    ///
    /// The search order is:
    ///
    /// 1. The path set with [`set_engine_path`], which comes from the user preferences.
    /// 2. The path in the `KIRIN_KUNA` environment variable.
    /// 3. A `kuna` executable beside the running executable.
    /// 4. `kuna` on the search path.
    pub fn discover() -> Self {
        if let Some(path) = ENGINE_PATH.read().unwrap().clone() {
            return Self::new(path);
        }
        if let Some(path) = std::env::var_os("KIRIN_KUNA") {
            return Self::new(path);
        }
        if let Ok(path) = std::env::current_exe() {
            let sibling = path.with_file_name(if cfg!(windows) { "kuna.exe" } else { "kuna" });
            if sibling.is_file() {
                return Self::new(sibling);
            }
        }

        Self::new("kuna")
    }

    /// Returns the engine version after checking it against [`TESTED_VERSION`].
    ///
    /// The answer is cached per executable while its size and modification time stay the
    /// same. Every decompile checks the version, and asking the engine starts a process.
    ///
    /// # Errors
    ///
    /// Returns `Error::Unsupported` if the engine reports a different version, and
    /// `Error::Protocol` if the executable does not identify itself as Kuna.
    pub fn version(&self, cancel: &Cancellation) -> Result<String> {
        type Known = std::collections::HashMap<PathBuf, (u64, std::time::SystemTime, String)>;
        static KNOWN: std::sync::Mutex<Option<Known>> = std::sync::Mutex::new(None);

        // A bare name resolves through the search path, the same way the process starts it.
        let file = if self.executable.components().count() == 1 {
            std::env::var_os("PATH")
                .and_then(|paths| {
                    std::env::split_paths(&paths)
                        .map(|directory| directory.join(&self.executable))
                        .find(|candidate| candidate.is_file())
                })
                .unwrap_or_else(|| self.executable.clone())
        } else {
            self.executable.clone()
        };
        let stamp = std::fs::metadata(&file)
            .ok()
            .and_then(|metadata| Some((metadata.len(), metadata.modified().ok()?)));

        if let Some((length, modified)) = stamp
            && let Some((known_length, known_modified, version)) = KNOWN
                .lock()
                .unwrap()
                .get_or_insert_default()
                .get(&self.executable)
            && (*known_length, *known_modified) == (length, modified)
        {
            return Ok(version.clone());
        }
        let version = self.ask_version(cancel)?;

        if let Some((length, modified)) = stamp {
            KNOWN
                .lock()
                .unwrap()
                .get_or_insert_default()
                .insert(self.executable.clone(), (length, modified, version.clone()));
        }

        Ok(version)
    }

    fn ask_version(&self, cancel: &Cancellation) -> Result<String> {
        let bytes = process::run(
            &self.executable,
            &[OsStr::new("--version")],
            cancel,
            Duration::from_secs(10),
        )?;
        let version = String::from_utf8_lossy(&bytes)
            .trim()
            .strip_prefix("kuna ")
            .ok_or_else(|| Error::Protocol("Executable did not identify itself as Kuna".into()))?
            .to_owned();

        if version != TESTED_VERSION {
            return Err(Error::Unsupported(format!(
                "Kuna {version} is not supported by this adapter; expected {TESTED_VERSION}"
            )));
        }

        Ok(version)
    }

    pub(crate) fn query<T: serde::de::DeserializeOwned>(
        &self,
        args: &[&OsStr],
        cancel: &Cancellation,
    ) -> Result<T> {
        Ok(serde_json::from_slice(&process::run(
            &self.executable,
            args,
            cancel,
            Duration::from_secs(120),
        )?)?)
    }

    /// Runs function discovery (`functions --json --load-facts`) with `args`.
    ///
    /// When discovery finds no function, the engine exits with an error but still prints
    /// the inventory, with the reason in `error`. The load facts in it hold all the same,
    /// so that inventory is returned.
    pub(crate) fn discovery(
        &self,
        args: &[&OsStr],
        cancel: &Cancellation,
    ) -> Result<wire::Discovery> {
        let output = process::run_output(&self.executable, args, cancel, Duration::from_secs(120))?;
        if !output.status.success()
            && let Ok(discovery) = serde_json::from_slice::<wire::Discovery>(&output.stdout)
            && discovery.inventory.error.is_some()
        {
            return Ok(discovery);
        }
        Ok(serde_json::from_slice(&process::checked_output(output)?)?)
    }

    // Gives loader names in `program` the spelling the engine uses for function names.
    //
    // Container names are linker names, so `kuna demangle` turns `__ZNSt3__14coutE` into
    // `std::__1::cout`. Mach-O prefixes every symbol with `_`, and the engine also drops that
    // prefix from names it does not demangle, so `_printf` becomes `printf`. Imports and
    // exports keep their link names and gain `demangled`. Labels are only displayed, so they
    // are replaced. All names go through one engine run, which loads no program.
    pub(crate) fn demangle_names(
        &self,
        program: &mut Program,
        macho: bool,
        cancel: &Cancellation,
    ) -> Result<()> {
        // The engine reads one name per line, so a name holding a line break is not sent.
        let sendable = |name: &str| !name.is_empty() && !name.contains(['\n', '\r']);
        let linkage = &program.linkage;
        let names: Vec<&str> = linkage
            .imports
            .iter()
            .map(|import| import.name.as_str())
            .chain(linkage.exports.iter().map(|export| export.name.as_str()))
            .chain(program.labels.values().map(String::as_str))
            .filter(|name| sendable(name))
            .collect();

        if names.is_empty() {
            return Ok(());
        }
        let mut input = names.join("\n");
        input.push('\n');
        let output = process::run_with_input(
            &self.executable,
            &[OsStr::new("demangle")],
            input.into_bytes(),
            cancel,
            Duration::from_secs(120),
        )?;
        let answers: Vec<Option<String>> = serde_json::from_slice(&output)?;

        if answers.len() != names.len() {
            return Err(Error::Protocol(format!(
                "kuna demangle answered {} names for {}",
                answers.len(),
                names.len()
            )));
        }
        let mut answers = answers.into_iter();

        // Returns the engine spelling of `name` when it differs from `name`.
        let mut engine_name = |name: &str| {
            let demangled = if sendable(name) {
                answers.next().flatten()
            } else {
                None
            };
            let plain = || {
                macho
                    .then(|| name.strip_prefix('_'))
                    .flatten()
                    .filter(|rest| !rest.is_empty())
                    .map(str::to_owned)
            };
            demangled.or_else(plain).filter(|text| text != name)
        };
        let linkage = &mut program.linkage;

        for import in &mut linkage.imports {
            import.demangled = engine_name(&import.name);
        }
        for export in &mut linkage.exports {
            export.demangled = engine_name(&export.name);
        }

        for label in program.labels.values_mut() {
            if let Some(name) = engine_name(label) {
                *label = name;
            }
        }

        Ok(())
    }
}
