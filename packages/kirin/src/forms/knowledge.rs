//! Finds the file the engine reads for the program of a form.

use kirin_app::context::ProgramContext;

/// Returns the file the program's engine reads, once known.
pub fn source(context: &ProgramContext) -> Option<std::path::PathBuf> {
    crate::analysis::decode::source(&context.program.image)
        .or_else(|| crate::panels::program::source(context.source))
}
