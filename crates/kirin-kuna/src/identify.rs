//! Library function names from signature files: the engine's FLIRT and
//! function-ID matchers, run by the program's server (`kuna serve`'s
//! `identify` request, a fork patch) over a listing grown from Kirin's own
//! function starts. The engine's passes would match only the starts its
//! discovery finds, and only with its full listing (several times an
//! inventory); this way raw images, objects and functions background
//! decoding finds later are matched too, and the server is the one
//! decompiles use, so it is loaded once.
use crate::{Cancellation, Kuna, Result};
use kirin_domain::{analysis::SignatureKind, program::Program, types::EngineTypes};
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
}
#[derive(Deserialize)]
struct Report {
    path: String,
    status: String,
    #[serde(default)]
    reason: Option<String>,
}

/// Names by function start, and notes on signature files that were not used.
#[derive(Default, Debug)]
pub struct Identified {
    pub names: BTreeMap<u64, String>,
    pub notes: Vec<String>,
}

impl Kuna {
    /// Matches the signature files of `program`'s analysis options at its
    /// function starts. Every start is matched, so a name the program
    /// already gives another function is not handed out again; the caller
    /// applies names only to functions still carrying a placeholder
    /// ([`apply`]). `types` selects the decompiler's server for the program
    /// (`decompile::engine_types`). A `background` request waits for a
    /// background engine slot.
    pub fn identify(
        &self,
        input: &Path,
        program: &Program,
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
        if (flirt.is_empty() && fid.is_empty()) || program.functions.is_empty() {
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
        for function in program.functions.iter() {
            by_isa
                .entry(crate::isa::at(program, function.start))
                .or_default()
                .push(function.start);
        }
        let lanes = match options.lanes {
            kirin_domain::analysis::Lanes::Automatic => None,
            kirin_domain::analysis::Lanes::Fixed(count) => Some(count.max(1)),
        };
        let mut found: BTreeMap<u64, String> = BTreeMap::new();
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
                            .is_some_and(|f| is_placeholder(&f.name))
                    })
                    .map(|start| json!({ "address": start })),
            );
            let request = json!({
                "op": "identify",
                "functions": functions,
                "flirt": flirt,
                "fid": fid,
                "lanes": lanes.unwrap_or_else(|| crate::process::engine_ceiling().max(1)),
            });
            let (answer, _) = crate::server::ask(&key, request, cancel, TIMEOUT, background)?;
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
                found.entry(name.address).or_insert(name.name);
            }
        }
        // A name two starts claim names neither, as the engine withholds it,
        // and one the program already uses is not given out again.
        let used: std::collections::HashSet<&str> =
            program.functions.iter().map(|f| f.name.as_str()).collect();
        identified.names = found
            .into_iter()
            .filter(|(_, name)| claimed.get(name).is_some_and(|starts| starts.len() == 1))
            .filter(|(_, name)| !used.contains(name.as_str()))
            .collect();
        Ok(identified)
    }
}

/// Names `program`'s functions that still carry a placeholder from
/// `identified`, marking them library functions. Returns how many.
pub fn apply(program: &mut Program, identified: &Identified) -> usize {
    if identified.names.is_empty() {
        return 0;
    }
    let mut applied = 0;
    for function in program.functions.iter_mut() {
        if is_placeholder(&function.name)
            && let Some(name) = identified.names.get(&function.start)
        {
            function.name = name.clone();
            program.library_functions.insert(function.start);
            applied += 1;
        }
    }
    applied
}

/// The engine's (or Kirin's) name for a function nothing named.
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
