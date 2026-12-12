//! One-query mode that reads a query from stdin and writes a reply to stdout.
//!
//! The engine runs one query in this mode. It reads one [`Query`] from stdin and writes one
//! [`Reply`] to stdout.

mod discover;
mod facts;
mod strings;
mod targets;

use kirin_engine_protocol::{ArchiveMember, Failure, Hello, Query, Reply, frame};
use std::process::ExitCode;

/// Runs the query read from stdin and writes its reply to stdout.
pub fn run() -> ExitCode {
    let mut frames = crate::output::take();
    crate::output::send(&mut frames, &Hello::current());
    let query: Query = match frame::read(&mut std::io::stdin().lock()) {
        Ok(Some(query)) => query,
        Ok(None) => return ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: unreadable query: {error}");
            return ExitCode::FAILURE;
        }
    };
    let reply: Result<Reply, Failure> =
        crate::server::guarded(|| answer(query)).map_err(Failure::Engine);
    crate::output::send(&mut frames, &reply);
    ExitCode::SUCCESS
}

fn answer(query: Query) -> Result<Reply, String> {
    match query {
        Query::Discover { input, lanes } => {
            discover::run(&input, lanes).map(|discovery| Reply::Discovered(Box::new(discovery)))
        }
        Query::Strings { input } => strings::run(&input).map(Reply::Strings),
        Query::Demangle { names } => Ok(Reply::Demangled(
            names
                .iter()
                .map(|name| kuna_analysis::demangle::demangle_name(name))
                .collect(),
        )),
        Query::SvdRegisters { path } => svd_registers(&path).map(Reply::SvdRegisters),
        Query::Targets => targets::run().map(Reply::Targets),
        Query::ArchiveMembers { path } => {
            let members = kuna_cli::kirin::archive_members(&path.to_string_lossy())?;
            Ok(Reply::ArchiveMembers(
                members
                    .into_iter()
                    .map(|member| ArchiveMember {
                        selector: member.selector,
                        size: member.size,
                        object: member.object,
                    })
                    .collect(),
            ))
        }
    }
}

// Returns the registers that the decompiler declares for an SVD file, which are the volatile
// globals that `--svd` adds to a program. The list is sorted by address.
fn svd_registers(path: &std::path::Path) -> Result<Vec<kirin_core::data::DataSymbol>, String> {
    use kuna_console::assertions::Body;
    let mut registers = kuna_cli::kirin::svd_directives(&path.to_string_lossy())?
        .into_iter()
        .filter_map(|directive| match directive.body {
            Body::Data { addr, decl, .. } => Some((addr, decl)),
            _ => None,
        })
        .map(|(address, decl)| {
            // Each register is declared as `volatile uint<bytes> <name>`.
            decl.strip_prefix("volatile uint")
                .and_then(|rest| rest.split_once(' '))
                .and_then(|(bytes, name)| {
                    Some(kirin_core::data::DataSymbol {
                        address,
                        size: bytes.parse().ok()?,
                        name: name.to_owned(),
                    })
                })
                .ok_or_else(|| format!("unexpected register declaration: {decl}"))
        })
        .collect::<Result<Vec<_>, String>>()?;
    registers.sort_by_key(|register| register.address);
    Ok(registers)
}
