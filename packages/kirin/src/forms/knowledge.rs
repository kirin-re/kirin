//! Finds the file the engine reads for the program of a form.

use crate::state::App;
use kirin_app::context::ProgramContext;

/// Returns the file the program's engine reads, once known.
pub fn source(app: App, context: &ProgramContext) -> Option<std::path::PathBuf> {
    crate::analysis::decode::source(&context.program.image)
        .or_else(|| crate::panels::program::source(app, context.source))
}
