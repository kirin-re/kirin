//! Kirin's engine process, which runs Kuna behind the messages of `kirin-engine-protocol`.
//!
//! The arguments choose one of three modes:
//!
//! - With no arguments, the engine runs one query. It reads a `Query` frame from stdin and
//!   writes a `Hello` frame and a reply frame to stdout (`query`).
//! - `serve` loads one program and runs the requests about it (`server`).
//! - Any other arguments run Kuna's command line. Kuna's parallel discovery re-executes the
//!   running binary as its workers, so the engine must accept their arguments as `kuna` does.

mod decode;
mod decompile;
mod input;
mod output;
mod query;
mod references;
mod server;
mod signatures;

use std::process::ExitCode;

fn main() -> ExitCode {
    if let Err(error) = install_specs() {
        eprintln!("error: the engine could not unpack its SLEIGH specs: {error}");
        return ExitCode::FAILURE;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => query::run(),
        [command] if command == "serve" => server::run(),
        _ => kuna_cli::main(),
    }
}

// Sets `KUNA_SPECS` to the SLEIGH specs embedded in this binary, unpacked once into the user
// cache. A `KUNA_SPECS` that is already set points to another spec tree, which is used instead.
fn install_specs() -> Result<(), String> {
    if std::env::var_os("KUNA_SPECS").is_some_and(|value| !value.is_empty()) {
        return Ok(());
    }
    let root = kuna_cli::kirin::unpack_specs(kirin_specs::ID, kirin_specs::FILES)?;
    // SAFETY: no other thread exists yet, so nothing reads the environment concurrently.
    unsafe { std::env::set_var("KUNA_SPECS", root) };
    Ok(())
}
