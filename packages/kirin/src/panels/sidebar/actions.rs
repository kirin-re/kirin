//! Actions that sidebar panels ask of program views and other windows.

use crate::state::App;
use crate::state::hub::Reveal;
use kirin_app::context::ProgramContext;
use kirin_core::Selection;

/// Shows `address` in the program view of `context`, in whichever window holds that view.
///
/// When `function` is true, it also selects the whole function starting at `address`, the same as
/// clicking the function's heading.
pub fn go(app: App, context: &ProgramContext, address: u64, function: bool) {
    app.hub.reveal.emit(&Reveal {
        source: context.source,
        address,
    });
    if function
        && let Some(found) = context.program.functions.starting_at(address)
        && found.end > found.start
    {
        crate::panels::program::select(
            app,
            context.source,
            Selection::Range {
                start: context.program.location(found.start),
                length: found.end - found.start,
            },
        );
    }
}
