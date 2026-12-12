//! Engine source files for forms.
//!
//! Forms find the file that the engine reads for their program here.

use kirin_app::context::ProgramContext;

/// Returns the source file that the engine reads for the program, or `None` if it is not known.
///
/// The decode source is preferred. The source of the program view is the fallback.
pub fn source(context: &ProgramContext) -> Option<std::path::PathBuf> {
    crate::analysis::decode::source(&context.program.image)
        .or_else(|| crate::panels::program::source(context.source))
}
