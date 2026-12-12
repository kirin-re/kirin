//! Finds the file the engine reads for the program of a form.

use kirin_app::context::ProgramContext;

/// Returns the source file that the engine reads for the program, or `None` if it is not known.
///
/// The decode source is used first, and the program view's source is the fallback.
pub fn source(context: &ProgramContext) -> Option<std::path::PathBuf> {
    crate::analysis::decode::source(&context.program.image)
        .or_else(|| crate::panels::program::source(context.source))
}
