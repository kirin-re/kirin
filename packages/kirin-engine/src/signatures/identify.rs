//! Library function identification.
//!
//! The engine identifies library functions at the function starts that the caller gives.
//!
//! The FLIRT and function-ID passes of the engine run only over the listing that its own discovery
//! builds. This module builds the same listing seeded with the starts of the caller and then runs
//! the matchers of those passes over it:
//!
//! - FLIRT runs `flirt::match_all` with reference sites. Names are demangled the way the engine
//!   demangles the symbols of a program.
//! - Function ID looks up the fingerprint of each unnamed start in every database in Kuna or Ghidra
//!   format. The name is picked the way the pass picks it (`fid::kirin_fid::select`).

use super::code::Code;
use kirin_engine_protocol::{Identified, Identify, LibraryName, Matcher, SignatureFile};
use kuna_analysis::fid::kirin_fid;
use kuna_analysis::fid::kuna_fidapply::LoadedFid;
use kuna_analysis::listing::Listing;
use kuna_console::engine::ConsoleProgram;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// Identifies library functions at the function starts of the request.
pub fn identify(prog: &ConsoleProgram, code: &Code<'_>, request: &Identify) -> Identified {
    let mut starts: Vec<u64> = request
        .functions
        .iter()
        .map(|(address, _)| *address)
        .collect();
    starts.sort_unstable();
    starts.dedup();
    let known: HashMap<u64, String> = request
        .functions
        .iter()
        .filter_map(|(address, name)| Some((*address, name.clone()?)))
        .collect();

    super::set_lanes(request.lanes);
    let listing = code.listing(prog, &starts);

    let mut identified = Identified {
        names: Vec::new(),
        files: Vec::new(),
    };
    if !request.flirt.is_empty() {
        flirt(
            code,
            &listing,
            &starts,
            known.clone(),
            &request.flirt,
            &mut identified,
        );
    }
    if !request.fid.is_empty() {
        let unnamed: Vec<u64> = starts
            .iter()
            .copied()
            .filter(|a| !known.contains_key(a))
            .collect();
        fid(prog, code, &listing, &unnamed, request, &mut identified);
    }
    identified
}

fn flirt(
    code: &Code<'_>,
    listing: &Listing,
    starts: &[u64],
    known: HashMap<u64, String>,
    paths: &[impl AsRef<Path>],
    identified: &mut Identified,
) {
    // FLIRT file type numbers. A memory map has no file type, so the format check passes for
    // every signature.
    let file_type = match code.format() {
        Some(object::BinaryFormat::Elf) => Some(18),
        Some(object::BinaryFormat::Pe) => Some(11),
        Some(object::BinaryFormat::Coff) => Some(10),
        Some(object::BinaryFormat::MachO) => Some(25),
        _ => None,
    };
    let mut signatures = Vec::new();
    let mut loaded = Vec::new();
    for path in paths {
        let path = path.as_ref();
        let unused = match std::fs::read(path) {
            Err(e) => Some(format!("unreadable: {e}")),
            Ok(data) if !kuna_analysis::flirt::applies_to(&data, file_type) => {
                Some("a startup signature, or not for this file type".to_owned())
            }
            Ok(data) => match flirt_sig::Signature::parse(&data) {
                Ok(signature) => {
                    signatures.push(signature);
                    loaded.push(path);
                    None
                }
                Err(e) => Some(format!("invalid: {e}")),
            },
        };
        identified.files.push(SignatureFile {
            path: path.to_owned(),
            kind: Matcher::Flirt,
            unused,
        });
    }

    let endian = if code.is_little_endian() {
        flirt_sig::Endian::Little
    } else {
        flirt_sig::Endian::Big
    };
    let matchers: Vec<_> = signatures
        .iter()
        .map(|s| flirt_sig::Matcher::new(s, endian))
        .collect();
    let found =
        kuna_analysis::flirt::match_all(&matchers, &code.image(), listing, starts, known, true);

    // `match_all` returns only names, so each name is credited to the first loaded signature
    // that declares it.
    let mut declared: BTreeMap<&[u8], usize> = BTreeMap::new();
    for (index, signature) in signatures.iter().enumerate() {
        for module in &signature.modules {
            for public in &module.publics {
                declared.entry(public.name.as_slice()).or_insert(index);
            }
        }
    }
    for (address, name) in found {
        let index = *declared
            .get(name.as_bytes())
            .expect("FLIRT matches only names that a loaded signature declares");
        let library = signatures[index].header.library_name.trim();
        identified.names.push(LibraryName {
            address,
            // FLIRT returns the mangled library symbol. It is demangled the way the engine
            // demangles the program's own symbols.
            name: kuna_analysis::demangle::demangle_name(&name).unwrap_or(name),
            by: Matcher::Flirt,
            file: loaded[index].to_owned(),
            library: (!library.is_empty()).then(|| library.to_owned()),
        });
    }
}

fn fid(
    prog: &ConsoleProgram,
    code: &Code<'_>,
    listing: &Listing,
    unnamed: &[u64],
    request: &Identify,
    identified: &mut Identified,
) {
    let arch = prog.arch();
    let mut databases = Vec::new();
    for path in &request.fid {
        let (report, database) = kuna_analysis::fid::kuna_fidapply::open_any(path, arch);
        let unused = match &database {
            LoadedFid::None => Some(match report.reason {
                Some(reason) => format!("{}: {reason}", report.status.as_str()),
                None => report.status.as_str().to_owned(),
            }),
            LoadedFid::Kuna(_) | LoadedFid::Ghidra(_) => None,
        };
        identified.files.push(SignatureFile {
            path: path.clone(),
            kind: Matcher::Fid,
            unused,
        });
        if !matches!(database, LoadedFid::None) {
            databases.push((path, database));
        }
    }
    if databases.is_empty() {
        return;
    }

    let fingerprint = |entries: &[u64]| -> Vec<LibraryName> {
        let mut found = Vec::new();
        for &entry in entries {
            let Ok(fingerprint) = code.fingerprint(listing, prog, entry) else {
                continue;
            };
            // Each database is matched on its own, so one function can get a name from each.
            for (path, database) in &databases {
                // Only strict mode vetoes a match, and strict mode is off unless a load option
                // turns it on.
                if let Some(selected) = kirin_fid::select(arch, database, &fingerprint.hashes)
                    .filter(|selected| !selected.vetoed)
                {
                    found.push(LibraryName {
                        address: entry,
                        name: selected.name.to_owned(),
                        by: Matcher::Fid,
                        file: (*path).clone(),
                        library: None,
                    });
                }
            }
        }
        found
    };
    // Fingerprinting decodes the operand masks of every instruction of each start. That is slow
    // on a large program, so the starts are divided among forked copies (`shared`).
    identified
        .names
        .extend(shared(unnamed, request.lanes, fingerprint));
}

/// Runs `work` over `items` divided among `workers` forked copies of this process.
///
/// Each copy writes its names as one frame to a pipe. If a copy fails, this process runs its
/// share itself. A failed fork therefore costs time but cannot lose names.
#[cfg(unix)]
fn shared(
    items: &[u64],
    workers: usize,
    work: impl Fn(&[u64]) -> Vec<LibraryName>,
) -> Vec<LibraryName> {
    use kirin_engine_protocol::frame;
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::FromRawFd;

    // Below a few hundred functions per copy, the fork costs more than it saves.
    let workers = workers.clamp(1, 16).min(items.len().div_ceil(256).max(1));
    if workers == 1 {
        return work(items);
    }
    let shares: Vec<Vec<u64>> = (0..workers)
        .map(|w| items.iter().copied().skip(w).step_by(workers).collect())
        .collect();
    let mut running = Vec::new();
    for share in &shares {
        let mut fds = [0 as libc::c_int; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            running.push(None);
            continue;
        }
        // SAFETY: `pipe` returned two open descriptors that nothing else owns.
        let (reader, writer) = unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
        match unsafe { libc::fork() } {
            0 => {
                drop(reader);
                #[cfg(target_os = "linux")]
                unsafe {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                }
                let mut writer = writer;
                let written = writer.write_all(&frame::encode(&work(share)));
                unsafe { libc::_exit(i32::from(written.is_err())) }
            }
            -1 => running.push(None),
            pid => {
                drop(writer);
                running.push(Some((pid, reader)));
            }
        }
    }
    let mut found = Vec::new();
    for (share, child) in shares.iter().zip(running) {
        let answer = child.and_then(|(pid, mut reader)| {
            let mut bytes = Vec::new();
            let read = reader.read_to_end(&mut bytes);
            let mut status = 0;
            unsafe { libc::waitpid(pid, &mut status, 0) };
            let exited = libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0;
            (exited && read.is_ok() && bytes.len() >= 4)
                .then(|| frame::decode::<Vec<LibraryName>>(&bytes[4..]).ok())
                .flatten()
        });
        // A copy that fails to start, crashes, or writes a frame that does not decode leaves its
        // share to this process.
        found.extend(answer.unwrap_or_else(|| work(share)));
    }
    found
}

#[cfg(not(unix))]
fn shared(
    items: &[u64],
    _workers: usize,
    work: impl Fn(&[u64]) -> Vec<LibraryName>,
) -> Vec<LibraryName> {
    work(items)
}
