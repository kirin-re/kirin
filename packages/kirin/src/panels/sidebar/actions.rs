//! Sidebar panels request these actions from program views and other windows.

use crate::state::App;
use crate::state::hub::Reveal;
use kirin_app::context::ProgramContext;
use kirin_core::Selection;

/// Shows `address` in the program view of `context`, in whichever window contains that view.
///
/// When `function` is true, also selects the whole function that starts at `address`. This is the
/// same selection as clicking the heading of the function.
pub fn go(context: &ProgramContext, address: u64, function: bool) {
    let app = App::get();
    app.hub.reveal.emit(&Reveal {
        source: context.source,
        address,
    });
    if function
        && let Some(found) = context.program.functions.starting_at(address)
        && found.end > found.start
    {
        crate::panels::program::select(
            context.source,
            Selection::Range {
                start: context.program.location(found.start),
                length: found.end - found.start,
            },
        );
    }
}
