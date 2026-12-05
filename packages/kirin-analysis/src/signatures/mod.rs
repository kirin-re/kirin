//! Library function names from signature files: the engine's FLIRT and
//! function-ID matchers, run by the program's server (`kuna serve`'s
//! `identify` request, a fork patch) over a listing grown from Kirin's own
//! function starts. The engine's passes would match only the starts its
//! discovery finds, and only with its full listing (several times an
//! inventory); this way raw images, objects and functions background
//! decoding finds later are matched too, and the server is the one
//! decompiles use, so it is loaded once. `export` writes such files.
pub mod export;
use crate::{Cancellation, Kuna, Result};
use kirin_model::{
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

/// The listing a large program needs (dockerd's 109k functions) takes the
/// engine tens of seconds.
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

/// Names by function start with what matched them, and notes on signature
/// files that were not used.
#[derive(Default, Debug)]
pub struct Identified {
    pub names: BTreeMap<u64, LibraryMatch>,
    pub notes: Vec<String>,
}

impl Kuna {
    /// Matches the signature files of `program`'s analysis options at its
    /// function starts and at `created`, starts of functions the user made
    /// that `program` (a baseline) does not hold. Every start is matched, so
    /// a name the program already gives another function is not handed out
    /// again; the caller applies names only to functions still carrying a
    /// placeholder ([`apply`]). `types` selects the decompiler's server for the program
    /// (`decompile::engine_types`). A `background` request waits for a
    /// background engine slot.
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
        // One request for each instruction set the decompiler loads a
        // server for (32-bit ARM with ARM and Thumb functions); every request
        // reads every named function for FLIRT's reference checks.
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
            kirin_model::analysis::Lanes::Automatic => None,
            kirin_model::analysis::Lanes::Fixed(count) => Some(count.max(1)),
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
                "lanes": lanes.unwrap_or_else(|| crate::engine::gate::engine_ceiling().max(1)),
            });
            let (answer, _) =
                crate::engine::server::ask(&key, request, cancel, TIMEOUT, background)?;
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
            // FLIRT first: its names are the symbols' own (the server
            // demangles them as the engine demangles a program's: C++, Rust,
            // MSVC, Swift), while a function-ID database keeps the shorter
            // ones it was built with.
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
        // A name two starts claim names neither, as the engine withholds it,
        // and one the program already uses is not given out again.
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

/// Names `program`'s functions that still carry a placeholder from
/// `identified`, marking them library functions, and keeps the matches at
/// starts it holds no function at (functions the user created, which
/// composition names from them). Returns how many matches were kept.
pub fn apply(program: &mut Program, identified: &Identified) -> usize {
    let mut applied = 0;
    for (start, matched) in &identified.names {
        if let Ok(index) = program.functions.binary_search_by_key(start, |f| f.start) {
            let function = &mut program.functions[index];
            if !is_placeholder(&function.name) {
                continue;
            }
            function.name = matched.name.clone();
            function.name_source = kirin_model::program::NameSource::Library;
        }
        program.library_functions.insert(*start, matched.clone());
        applied += 1;
    }
    applied
}

/// The engine's (or Kirin's) name for a function nothing named.
/// Where a name the engine gave the function at `start` came from: a name
/// shaped like a placeholder is the program's own only when one of its
/// symbols there reads the same (a binary renamed from another tool's
/// output can hold `sub_401000`).
pub fn engine_name_source(
    labels: &std::collections::BTreeMap<u64, String>,
    start: u64,
    name: &str,
) -> kirin_model::program::NameSource {
    use kirin_model::program::NameSource;
    if !is_placeholder(name) || labels.get(&start).is_some_and(|label| label == name) {
        NameSource::Symbol
    } else {
        NameSource::Generated
    }
}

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
