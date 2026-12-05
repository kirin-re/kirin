//! Signature files from a program's named functions, the reverse of
//! [`crate::signatures`]: the program's server (fork requests
//! `signature-records` and `write-signatures`) fingerprints each function
//! with the matcher's own code and writes a FLIRT `.sig` or a function-ID
//! `.fid`, so the file names the same functions in other programs built
//! from the same code.
use crate::{Cancellation, Error, Kuna, Result};
use kirin_model::{analysis::SignatureKind, program::Program, types::EngineTypes};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, time::Duration};

/// Fingerprinting reads the whole listing first, as matching does.
const TIMEOUT: Duration = Duration::from_secs(900);

/// What an export wrote.
#[derive(Debug, Default)]
pub struct Exported {
    /// Functions in the file.
    pub written: usize,
    /// Names of functions the file could not hold: too short to fingerprint,
    /// or (FLIRT) with too few fixed leading bytes.
    pub skipped: Vec<String>,
    /// FLIRT names that share their bytes and could not be told apart, so
    /// were left out.
    pub collisions: Vec<Vec<String>>,
}

impl Kuna {
    /// Writes `functions` (start and name) of `program` to `path` as a
    /// signature file of `kind`; `library` names a FLIRT file's library.
    /// `types` selects the program's server (`decompile::engine_types`).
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
        // One request for each instruction set the program's servers load
        // (32-bit ARM with ARM and Thumb functions), written together.
        let mut by_isa: BTreeMap<Option<String>, Vec<Value>> = BTreeMap::new();
        for (start, name) in functions {
            by_isa
                .entry(crate::decode::isa::at(program, *start))
                .or_default()
                .push(json!({ "address": start, "name": name }));
        }
        let lanes = crate::engine::gate::engine_ceiling().max(1);
        let mut records: Vec<Value> = Vec::new();
        let mut last = None;
        for (isa, named) in by_isa {
            let key = self.server_key(input, program, isa.as_deref(), types, cancel)?;
            let request = json!({ "op": "signature-records", "functions": named, "lanes": lanes });
            let (answer, _) = crate::engine::server::ask(&key, request, cancel, TIMEOUT, false)?;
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
        // Written beside the destination and moved over it, so a failed
        // export leaves an existing file as it was.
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
        let written = crate::engine::server::ask(&key, request, cancel, TIMEOUT, false)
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
