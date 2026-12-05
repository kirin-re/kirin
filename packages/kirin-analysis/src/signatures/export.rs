//! Writes signature files from the named functions of a program.
//!
//! This is the reverse of [`crate::signatures`]. The decompile server fingerprints each
//! function with the same code the matcher uses, through the fork requests
//! `signature-records` and `write-signatures`. It writes a FLIRT `.sig` or a function-ID
//! `.fid` file, which then names the same functions in other programs built from the same
//! code.

use crate::{Cancellation, Error, Kuna, Result};
use kirin_core::{analysis::SignatureKind, program::Program, types::EngineTypes};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, time::Duration};

// Fingerprinting builds the whole engine listing first, so it needs the same time budget
// as matching.
const TIMEOUT: Duration = Duration::from_secs(900);

/// Summary of a signature file written by `Kuna::export_signatures`.
#[derive(Debug, Default)]
pub struct Exported {
    /// Number of functions written to the file.
    pub written: usize,

    /// Names of functions left out of the file.
    ///
    /// A function is left out when it is too short to fingerprint or, for FLIRT, when it
    /// has too few fixed leading bytes.
    pub skipped: Vec<String>,

    /// Groups of FLIRT names left out because their functions have identical bytes.
    pub collisions: Vec<Vec<String>>,
}

impl Kuna {
    /// Writes `functions` of `program` to `path` as a signature file of `kind`.
    ///
    /// Each entry of `functions` is a function start and its name. `library` is the library
    /// name stored in a FLIRT file. `types` selects the decompile server for the program
    /// (`decompile::engine_types`).
    ///
    /// The file is written beside `path` and then moved over it, so a failed export leaves
    /// an existing file unchanged.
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
        self.version(cancel)?;
        crate::source::verify(input, program.source_identity(), cancel)?;

        // The decompiler loads one server per instruction set, which matters for 32-bit ARM
        // with both ARM and Thumb functions. Records from every server go into one file.
        let mut by_isa: BTreeMap<Option<String>, Vec<Value>> = BTreeMap::new();

        for (start, name) in functions {
            by_isa
                .entry(crate::decode::isa::at(program, *start))
                .or_default()
                .push(json!({ "address": start, "name": name }));
        }
        let lanes = crate::kuna::gate::engine_ceiling().max(1);
        let mut records: Vec<Value> = Vec::new();
        let mut last = None;

        for (isa, named) in by_isa {
            let key = self.server_key(input, program, isa.as_deref(), types, cancel)?;
            let request = json!({ "op": "signature-records", "functions": named, "lanes": lanes });
            let (answer, _) = crate::kuna::server::ask(&key, request, cancel, TIMEOUT, false)?;
            if let Some(Value::Array(found)) = answer.get("records") {
                records.extend(found.iter().cloned());
            }
            last = Some(key);
        }
        let key = last.expect("functions were grouped");
        let field = match kind {
            SignatureKind::Flirt => "pattern",
            SignatureKind::Fid => "fid",
        };
        let skipped: Vec<String> = records
            .iter()
            .filter(|record| record.get(field).is_none_or(Value::is_null))
            .filter_map(|record| record["name"].as_str().map(str::to_owned))
            .collect();

        if skipped.len() == records.len() {
            return Err(Error::Unsupported(
                "None of the named functions is long enough to fingerprint".into(),
            ));
        }

        // Written beside the destination and moved over it, so a failed export leaves an
        // existing file unchanged.
        let partial = path.with_file_name(format!(
            ".{}.partial",
            path.file_name()
                .map_or_else(Default::default, |n| n.to_string_lossy())
        ));
        let destination = match kind {
            SignatureKind::Flirt => "flirt",
            SignatureKind::Fid => "fid",
        };
        let request = json!({
            "op": "write-signatures",
            "records": records,
            destination: partial,
            "library": library,
        });
        let written = crate::kuna::server::ask(&key, request, cancel, TIMEOUT, false)
            .and_then(|(answer, _)| {
                std::fs::rename(&partial, path)?;
                Ok(answer)
            })
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&partial);
            })?;
        let count = match kind {
            SignatureKind::Flirt => &written["flirt_modules"],
            SignatureKind::Fid => &written["fid_records"],
        };
        Ok(Exported {
            written: count.as_u64().unwrap_or_default() as usize,
            skipped,
            collisions: serde_json::from_value(written["collisions"].clone()).unwrap_or_default(),
        })
    }
}
