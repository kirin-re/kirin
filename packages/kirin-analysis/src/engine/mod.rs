//! Running Kuna: one bounded, cancellable process per query (`process`),
//! under a memory cap (`memory`) and a limit on how many run at once
//! (`gate`); resident servers that keep a program loaded (`server`); the
//! engine's JSON (`wire`); and the file it is given to read (`input`).
pub(crate) mod gate;
pub(crate) mod input;
pub(crate) mod memory;
pub(crate) mod process;
pub mod server;
pub(crate) mod wire;
use crate::{Cancellation, Error, Result, TESTED_VERSION};
use kirin_model::program::Program;
use std::{ffi::OsStr, path::PathBuf, time::Duration};

#[derive(Clone)]
pub struct Kuna {
    pub(crate) executable: PathBuf,
}
impl Kuna {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
        }
    }
    pub fn discover() -> Self {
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

    /// The engine's version, checked against the one this adapter was
    /// tested with. Remembered per executable while its size and
    /// modification time stay the same: every decompile checks it, and
    /// asking starts a process.
    pub fn version(&self, cancel: &Cancellation) -> Result<String> {
        type Known = std::collections::HashMap<PathBuf, (u64, std::time::SystemTime, String)>;
        static KNOWN: std::sync::Mutex<Option<Known>> = std::sync::Mutex::new(None);
        // A bare name is the one on the search path, as the process starts it.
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

    /// Gives the loader's names in `program` (import and export names,

    /// labels) the spelling the engine gives function names (`kuna
    /// demangle`), since the container's are the linker's:
    /// `__ZNSt3__14coutE` reads `std::__1::cout`. Mach-O prefixes every
    /// symbol with `_`, which the engine drops from the names it does not
    /// demangle too (`_printf` is `printf`). Imports and exports keep their
    /// link names and gain `demangled`; labels are only shown, so they are
    /// replaced. One engine run for all of them; it loads no program.
    pub(crate) fn demangle_names(
        &self,
        program: &mut Program,
        macho: bool,
        cancel: &Cancellation,
    ) -> Result<()> {
        // One name per line: a name holding a line break is not sent.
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
        // The engine's name for `name`, when it differs.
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
