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
mod overlay;
mod query;
mod references;
mod server;
mod signatures;
mod specs;

use std::process::ExitCode;

fn main() -> ExitCode {
    if let Err(error) = specs::install() {
        eprintln!("error: the engine could not install its SLEIGH specs: {error}");
        return ExitCode::FAILURE;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => query::run(),
        [command] if command == "serve" => server::run(),
        _ => kuna_cli::main(),
    }
}
