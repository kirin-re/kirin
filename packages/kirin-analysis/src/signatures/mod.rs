//! Names library functions by matching signature files against a program.
//!
//! The engine runs its FLIRT and function-ID matchers through the `identify` request of the
//! decompile server (a fork patch). Kirin hands the server its own function starts instead of
//! relying on the engine discovery passes, for two reasons:
//!
//! - The engine passes would only match the starts that engine discovery finds, so raw
//!   images, objects and functions found later by background decoding would be missed.
//! - The engine passes need the full engine listing, which costs several times a function
//!   inventory. The decompile server already has the program loaded.
//!
//! The `export` module writes signature files.

pub mod export;

use crate::{Cancellation, Kuna, Result};
use kirin_core::{
    analysis::{LibraryMatch, SignatureKind},
    program::Program,
    types::EngineTypes,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

// Building the listing for a program with around 100,000 functions takes the engine tens
// of seconds.
const TIMEOUT: Duration = Duration::from_secs(900);

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    names: Vec<Name>,
    #[serde(default)]
    signatures: Vec<Report>,
    #[serde(default)]
    fid_databases: Vec<Report>,
}

#[derive(Deserialize)]
struct Name {
    address: u64,
    name: String,
    by: String,
    #[serde(default)]
    file: Option<PathBuf>,
    #[serde(default)]
    library: Option<String>,
}

#[derive(Deserialize)]
struct Report {
    path: String,
    status: String,
    #[serde(default)]
    reason: Option<String>,
}

/// Library names found by `Kuna::identify`.
#[derive(Default, Debug)]
pub struct Identified {
    /// Matches keyed by function start.
    pub names: BTreeMap<u64, LibraryMatch>,

    /// Messages about signature files that were missing or not used.
    pub notes: Vec<String>,
}

impl Kuna {
    /// Matches the signature files from the analysis options of `program` against its functions.
    ///
    /// Matching covers every function start of `program` and the starts in `created`.
    /// `created` holds starts of functions the user made that the baseline `program` does
    /// not contain.
    ///
    /// - Every start is matched, so a name the program already gives one function is not
    ///   handed out to another function.
    /// - A name claimed by two starts is given to neither.
    /// - The caller applies names only to functions that still carry a placeholder, with
    ///   [`apply`].
    /// - `types` selects the decompile server for the program (`decompile::engine_types`).
    /// - If `background` is true, the request waits for a background engine slot.
    pub fn identify(
        &self,
        input: &Path,
        program: &Program,
        created: &BTreeSet<u64>,
        types: &EngineTypes,
        cancel: &Cancellation,
        background: bool,
    ) -> Result<Identified> {
        let mut identified = Identified::default();
        let Some(options) = &program.analysis else {
            return Ok(identified);
        };
        let present = |kind| -> Vec<&PathBuf> {
            options
                .signatures_of(kind)
                .filter(|path| path.is_file())
                .collect()
        };

        for path in &options.signatures {
            if !path.is_file() {
                identified.notes.push(format!(
                    "Signature file {} is missing; it was not matched",
                    path.display()
                ));
            }
        }
        let (flirt, fid) = (present(SignatureKind::Flirt), present(SignatureKind::Fid));
        let created: Vec<u64> = created
            .iter()
            .copied()
            .filter(|start| program.functions.starting_at(*start).is_none())
            .collect();

        if (flirt.is_empty() && fid.is_empty())
            || (program.functions.is_empty() && created.is_empty())
        {
            return Ok(identified);
        }
        self.version(cancel)?;
        crate::source::verify(input, program.source_identity(), cancel)?;
        let named: Vec<_> = program
            .functions
            .iter()
            .filter(|f| !is_placeholder(&f.name))
            .map(|f| json!({ "address": f.start, "name": f.name }))
            .collect();

        // The decompiler loads one server per instruction set, which matters for 32-bit ARM
        // with both ARM and Thumb functions, so each instruction set gets its own request.
        // Every request carries every named function because FLIRT reference checks
        // read them.
        let mut by_isa: BTreeMap<Option<String>, Vec<u64>> = BTreeMap::new();

        for start in program
            .functions
            .iter()
            .map(|f| f.start)
            .chain(created.iter().copied())
        {
            by_isa
                .entry(crate::decode::isa::at(program, start))
                .or_default()
                .push(start);
        }
        let lanes = match options.lanes {
            kirin_core::analysis::Lanes::Automatic => None,
            kirin_core::analysis::Lanes::Fixed(count) => Some(count.max(1)),
        };
        let mut found: BTreeMap<u64, LibraryMatch> = BTreeMap::new();
        let mut claimed: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();
        let mut reported = BTreeSet::new();

        for (isa, starts) in by_isa {
            let key = self.server_key(input, program, isa.as_deref(), types, cancel)?;
            let mut functions = named.clone();
            functions.extend(
                starts
                    .iter()
                    .filter(|start| {
                        program
                            .functions
                            .starting_at(**start)
                            .is_none_or(|f| is_placeholder(&f.name))
                    })
                    .map(|start| json!({ "address": start })),
            );
            let request = json!({
                "op": "identify",
                "functions": functions,
                "flirt": flirt,
                "fid": fid,
                "lanes": lanes.unwrap_or_else(|| crate::kuna::gate::engine_ceiling().max(1)),
            });
            let (answer, _) = crate::kuna::server::ask(&key, request, cancel, TIMEOUT, background)?;
            let answer: Answer = serde_json::from_value(answer)?;

            for report in answer.signatures.iter().chain(&answer.fid_databases) {
                if report.status != "loaded" && reported.insert(report.path.clone()) {
                    identified.notes.push(format!(
                        "Signature file {} was not used ({}{})",
                        report.path,
                        report.status,
                        report
                            .reason
                            .as_deref()
                            .map(|reason| format!(": {reason}"))
                            .unwrap_or_default()
                    ));
                }
            }
            let starts: BTreeSet<u64> = starts.into_iter().collect();

            // FLIRT names win because they are the original symbols, demangled by the server
            // for C++, Rust, MSVC and Swift. A function-ID database keeps the shorter names
            // it was built with.
            let mut names = answer.names;
            names.sort_by_key(|name| name.by != "flirt");

            for name in names {
                if !starts.contains(&name.address) {
                    continue;
                }
                claimed
                    .entry(name.name.clone())
                    .or_default()
                    .insert(name.address);
                let by = if name.by == "flirt" {
                    SignatureKind::Flirt
                } else {
                    SignatureKind::Fid
                };
                found.entry(name.address).or_insert(LibraryMatch {
                    name: name.name,
                    by,
                    file: name.file,
                    library: name.library,
                });
            }
        }

        // A name claimed by two starts goes to neither, matching what the engine withholds.
        // A name the program already uses is not given out again.
        let used: std::collections::HashSet<&str> =
            program.functions.iter().map(|f| f.name.as_str()).collect();
        identified.names = found
            .into_iter()
            .filter(|(_, matched)| {
                claimed
                    .get(&matched.name)
                    .is_some_and(|starts| starts.len() == 1)
            })
            .filter(|(_, matched)| !used.contains(matched.name.as_str()))
            .collect();

        Ok(identified)
    }
}

/// Applies the matches in `identified` to `program` and returns how many were kept.
///
/// A function that still carries a placeholder name takes the matched name and becomes a
/// library function. Every kept match is also recorded in `program.library_functions`.
/// Matches at starts without a function are kept too. Those belong to functions the user
/// created, and composition names them from this record.
pub fn apply(program: &mut Program, identified: &Identified) -> usize {
    let mut applied = 0;

    for (start, matched) in &identified.names {
        if let Ok(index) = program.functions.binary_search_by_key(start, |f| f.start) {
            let function = &mut program.functions[index];
            if !is_placeholder(&function.name) {
                continue;
            }
            function.name = matched.name.clone();
            function.name_source = kirin_core::program::NameSource::Library;
        }
        program.library_functions.insert(*start, matched.clone());
        applied += 1;
    }

    applied
}

/// Returns where a name the engine gave the function at `start` came from.
///
/// A name shaped like a placeholder counts as a symbol only when a symbol at `start` has
/// the same text. A binary renamed from another tool's output can hold `sub_401000`.
pub fn engine_name_source(
    labels: &std::collections::BTreeMap<u64, String>,
    start: u64,
    name: &str,
) -> kirin_core::program::NameSource {
    use kirin_core::program::NameSource;
    if !is_placeholder(name) || labels.get(&start).is_some_and(|label| label == name) {
        NameSource::Symbol
    } else {
        NameSource::Generated
    }
}

/// Returns `true` if `name` is a generated placeholder such as `sub_401000` or `FUN_00401000`.
pub fn is_placeholder(name: &str) -> bool {
    ["sub_", "FUN_"].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|rest| u64::from_str_radix(rest, 16).is_ok())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn placeholders_are_engine_names_only() {
        assert!(is_placeholder("sub_4017c0"));
        assert!(is_placeholder("FUN_00401000"));
        assert!(!is_placeholder("sub_main"));
        assert!(!is_placeholder("memcpy"));
    }
}
