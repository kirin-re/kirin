//! Signature file export.
//!
//! Kirin writes signature files from the named functions of a program.
//!
//! This is the reverse of [`crate::signatures`]. A decompile server fingerprints each function with
//! the code that the matcher uses (`SignatureRecords`), and then writes a FLIRT `.sig` or a
//! function-ID `.fid` file (`WriteSignatures`). With the file, the same functions can be named in
//! other programs built from the same code.

use crate::{Cancellation, Engine, Error, Result};
use kirin_core::{analysis::SignatureKind, program::Program};
use kirin_engine_protocol::EngineTypes;
use kirin_engine_protocol::{Answer, Request, SignatureRecords, WriteSignatures};
use std::{collections::BTreeMap, path::Path, time::Duration};

// Fingerprinting builds the whole engine listing first, so it needs the same time budget
// as matching.
const TIMEOUT: Duration = Duration::from_secs(900);

/// Result of writing a signature file with `Engine::export_signatures`.
#[derive(Debug, Default)]
pub struct Exported {
    /// Number of FLIRT modules or function-ID records written to the file.
    pub written: usize,

    /// Names of functions left out of the file.
    ///
    /// A function is left out when the engine cannot fingerprint it. For FLIRT, that includes
    /// a function with too few fixed leading bytes.
    pub skipped: Vec<String>,

    /// Groups of FLIRT names left out because the file contains nothing that tells their functions
    /// apart.
    pub collisions: Vec<Vec<String>>,
}

impl Engine {
    /// Writes `functions` of `program` to `path` as a signature file of `kind`.
    ///
    /// Each entry of `functions` pairs a function start with its name. `library` is the library
    /// name stored in a FLIRT file. `types` are the user types that the decompile servers
    /// install for the program.
    ///
    /// The file is written beside `path` and then moved over it. A failed export therefore
    /// leaves an existing file unchanged.
    ///
    /// # Errors
    ///
    /// Returns `Error::Unsupported` if `functions` is empty or if no function is long enough
    /// to fingerprint.
    #[allow(clippy::too_many_arguments)]
    pub fn export_signatures(
        &self,
        input: &Path,
        program: &Program,
        functions: &[(u64, String)],
        kind: SignatureKind,
        path: &Path,
        library: &str,
        types: &EngineTypes,
        cancel: &Cancellation,
    ) -> Result<Exported> {
        if functions.is_empty() {
            return Err(Error::Unsupported(
                "The program has no named functions".into(),
            ));
        }
        crate::source::verify(input, program.source_identity(), cancel)?;

        // The decompiler loads one server per instruction set, which matters for 32-bit ARM
        // with both ARM and Thumb functions. Records from every server go into one file.
        let mut by_isa: BTreeMap<Option<String>, Vec<(u64, String)>> = BTreeMap::new();

        for (start, name) in functions {
            by_isa
                .entry(crate::decode::isa::at(program, *start))
                .or_default()
                .push((*start, name.clone()));
        }
        let lanes = crate::engine::gate::engine_ceiling().max(1);
        let mut records = Vec::new();
        let mut last = None;

        for (isa, functions) in by_isa {
            let key = self.server_key(input, program, isa.as_deref(), types, cancel)?;
            let request = Request::SignatureRecords(SignatureRecords { functions, lanes });
            let (answer, _) = crate::engine::server::ask(&key, request, cancel, TIMEOUT, false)?;
            let Answer::SignatureRecords(found) = answer else {
                return Err(crate::engine::unexpected());
            };
            records.extend(found);
            last = Some(key);
        }
        let key = last.expect("functions were grouped");
        let skipped: Vec<String> = records
            .iter()
            .filter(|record| match kind {
                SignatureKind::Flirt => record.pattern.is_none(),
                SignatureKind::Fid => record.fid.is_none(),
            })
            .map(|record| record.name.clone())
            .collect();

        if skipped.len() == records.len() {
            return Err(Error::Unsupported(
                "None of the named functions is long enough to fingerprint".into(),
            ));
        }

        // The partial file sits beside the destination, so the rename stays on one filesystem.
        let partial = path.with_file_name(format!(
            ".{}.partial",
            path.file_name()
                .map_or_else(Default::default, |n| n.to_string_lossy())
        ));
        let (flirt, fid) = match kind {
            SignatureKind::Flirt => (Some(partial.clone()), None),
            SignatureKind::Fid => (None, Some(partial.clone())),
        };
        let request = Request::WriteSignatures(WriteSignatures {
            records,
            flirt,
            fid,
            library: library.to_owned(),
        });
        let written = crate::engine::server::ask(&key, request, cancel, TIMEOUT, false)
            .and_then(|(answer, _)| match answer {
                Answer::SignaturesWritten(written) => {
                    std::fs::rename(&partial, path)?;
                    Ok(written)
                }
                _ => Err(crate::engine::unexpected()),
            })
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&partial);
            })?;
        Ok(Exported {
            written: match kind {
                SignatureKind::Flirt => written.flirt_modules,
                SignatureKind::Fid => written.fid_records,
            },
            skipped,
            collisions: written.collisions,
        })
    }
}
