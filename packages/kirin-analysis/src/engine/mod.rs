//! The analysis engine process.
//!
//! Kirin runs its analysis engine, `kirin-engine`, as a separate process and exchanges
//! `kirin-engine-protocol` messages with it.
//!
//! - `process` runs one bounded, cancellable engine process per query.
//! - `memory` sets the memory cap of each run and watches the process that runs under it.
//! - `gate` limits how many engines run at once.
//! - `server` keeps programs loaded in resident server processes that handle repeated requests.
//! - `input` and `memory_map` choose what the engine reads.

pub mod server;

pub(crate) mod gate;
pub(crate) mod input;
pub(crate) mod memory;
mod memory_map;
pub(crate) mod process;

use crate::{Cancellation, Error, Result};
use kirin_core::program::Program;
use kirin_engine_protocol::{
    Discovery, ENGINE, Failure, Hello, Input, PROTOCOL, Query, Reply, frame,
};
use std::{path::PathBuf, time::Duration};

static ENGINE_PATH: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Name of the engine executable.
const EXECUTABLE: &str = if cfg!(windows) {
    "kirin-engine.exe"
} else {
    "kirin-engine"
};

/// Sets the engine executable that [`Engine::discover`] returns, or `None` to search for one.
pub fn set_engine_path(path: Option<PathBuf>) {
    *ENGINE_PATH.write().unwrap() = path;
}

/// Handle to a `kirin-engine` executable, through which every engine request runs.
#[derive(Clone)]
pub struct Engine {
    /// Path of the engine executable, or a bare name to search for on the search path.
    pub(crate) executable: PathBuf,
}

impl Engine {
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
    /// 2. The path in the `KIRIN_ENGINE` environment variable.
    /// 3. A `kirin-engine` executable beside the running executable.
    /// 4. `kirin-engine` on the search path.
    pub fn discover() -> Self {
        if let Some(path) = ENGINE_PATH.read().unwrap().clone() {
            return Self::new(path);
        }
        if let Some(path) = std::env::var_os("KIRIN_ENGINE") {
            return Self::new(path);
        }
        if let Ok(path) = std::env::current_exe() {
            let sibling = path.with_file_name(EXECUTABLE);
            if sibling.is_file() {
                return Self::new(sibling);
            }
        }

        Self::new(EXECUTABLE)
    }

    /// Runs `query` in a one-off engine process and returns the engine's answer.
    ///
    /// If `background` is true, the run waits for a background engine slot.
    pub(crate) fn query(
        &self,
        query: &Query,
        cancel: &Cancellation,
        background: bool,
    ) -> Result<Reply> {
        process::query(
            &self.executable,
            query,
            cancel,
            Duration::from_secs(120),
            background,
        )
    }

    /// Runs function discovery on `input` and returns the load facts of the program with it.
    ///
    /// `lanes` is the number of decode lanes, or `None` for the engine to choose. When discovery
    /// finds no function, the returned [`Discovery`] still contains the load facts, and its `error`
    /// field contains the reason.
    pub(crate) fn discovery(
        &self,
        input: Input,
        lanes: Option<usize>,
        cancel: &Cancellation,
        background: bool,
    ) -> Result<Discovery> {
        match self.query(&Query::Discover { input, lanes }, cancel, background)? {
            Reply::Discovered(discovery) => Ok(*discovery),
            _ => Err(unexpected()),
        }
    }

    // Changes loader names in `program` to the spelling that the engine uses for function names.
    //
    // Container names are linker names, so the engine turns `__ZNSt3__14coutE` into
    // `std::__1::cout`. Mach-O prefixes every symbol with `_`. The engine also drops that prefix
    // from names that it does not demangle, so `_printf` becomes `printf`. Imports and exports keep
    // their link names and get a `demangled` spelling. Labels are only displayed, so their names
    // are replaced. The engine demangles all the names in one run that loads no program.
    pub(crate) fn demangle_names(
        &self,
        program: &mut Program,
        macho: bool,
        cancel: &Cancellation,
    ) -> Result<()> {
        let linkage = &program.linkage;
        let names: Vec<String> = linkage
            .imports
            .iter()
            .map(|import| import.name.clone())
            .chain(linkage.exports.iter().map(|export| export.name.clone()))
            .chain(program.labels.values().cloned())
            .collect();

        if names.is_empty() {
            return Ok(());
        }
        let count = names.len();
        let Reply::Demangled(answers) = self.query(&Query::Demangle { names }, cancel, false)?
        else {
            return Err(unexpected());
        };
        if answers.len() != count {
            return Err(Error::Protocol(format!(
                "The engine demangled {} names of {count}",
                answers.len()
            )));
        }
        let mut answers = answers.into_iter();

        // Returns the engine spelling of `name` when it differs from `name`.
        let mut engine_name = |name: &str| {
            let demangled = answers.next().expect("one answer per name");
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

/// Reads the engine's first frame and checks that the engine uses the protocol of this build.
///
/// # Errors
///
/// Returns an error in these cases:
///
/// - `Error::Protocol` if the stream does not start with a hello.
/// - `Error::Unsupported` if the engine uses another protocol or was built on another Kuna tag.
pub(crate) fn greeted(stream: &mut impl std::io::Read) -> Result<()> {
    let hello: Hello = frame::read(stream)
        .ok()
        .flatten()
        .ok_or_else(|| Error::Protocol("The engine did not identify itself".into()))?;
    if hello.protocol != PROTOCOL {
        return Err(Error::Unsupported(format!(
            "The engine speaks protocol {}, but this Kirin speaks {PROTOCOL}. \
             Use the kirin-engine built with this Kirin.",
            hello.protocol
        )));
    }
    // Analysis caches are tied to the Kuna build. An engine built on another one would label its
    // results wrongly.
    if hello.engine != ENGINE {
        return Err(Error::Unsupported(format!(
            "The engine is built on Kuna {}, but this Kirin expects {ENGINE}. \
             Use the kirin-engine built with this Kirin.",
            hello.engine
        )));
    }
    Ok(())
}

/// Returns the error for an engine failure.
///
/// `limit` is the memory cap of the run. The error for an out-of-memory failure includes it.
pub(crate) fn failure(failure: Failure, limit: Option<u64>) -> Error {
    match failure {
        Failure::Engine(message) => Error::Engine(message),
        Failure::Cancelled => Error::Cancelled,
        Failure::OutOfMemory => match limit {
            Some(limit) => Error::Memory { limit },
            None => Error::Engine("The engine ran out of memory".into()),
        },
    }
}

/// Returns the error for a response of another kind than its request.
pub(crate) fn unexpected() -> Error {
    Error::Protocol("The engine answered another kind of request".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn greeting(hello: &Hello) -> Result<()> {
        greeted(&mut frame::encode(hello).as_slice())
    }

    #[test]
    fn an_engine_of_another_protocol_or_kuna_build_is_refused() {
        assert!(greeting(&Hello::current()).is_ok());
        let older = Hello {
            protocol: PROTOCOL - 1,
            ..Hello::current()
        };
        assert!(matches!(greeting(&older), Err(Error::Unsupported(_))));
        let rebased = Hello {
            engine: "kirin-v0.0.0".into(),
            ..Hello::current()
        };
        assert!(matches!(greeting(&rebased), Err(Error::Unsupported(_))));
        assert!(matches!(
            greeted(&mut [].as_slice()),
            Err(Error::Protocol(_))
        ));
    }
}
