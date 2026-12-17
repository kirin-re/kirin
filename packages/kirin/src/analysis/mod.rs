//! Analysis of open programs.
//!
//! An analysis run builds the baseline of a program after import. Background decoding then extends
//! that baseline function by function. Classification combines the baseline with the project's
//! edits to produce the program shown in views.

pub mod classification;
pub mod decode;
pub mod pcode;
pub mod runs;

use zgui::prelude::*;

use crate::state::App;

/// Starts recomposing and decoding every program that a view shows for as long as Kirin runs.
pub fn register() {
    let driver = zgui::reactive::RenderEffect::new(move |_| drive());
    StoredValue::new_local(driver);
    pcode::start();
}

/// Recomposes the classification and drives the background decoding of every image that a view
/// shows.
///
/// The active view of each window supplies the function to decode first.
fn drive() {
    let app = App::get();
    let hub = app.hub;
    app.decode.track();
    // The inputs change with the baselines, the knowledge, and the open views with their
    // selections.
    hub.baselines.track();
    hub.projects.track();
    let sources = hub.sources.get();
    let viewed: Vec<(String, Option<u64>)> = hub.contexts.with(|contexts| {
        let mut viewed: Vec<(String, Option<u64>)> = Vec::new();
        for (panel, context) in contexts {
            let active = sources.last_active.values().any(|id| id == panel);
            let priority = active
                .then(|| {
                    context
                        .program
                        .function_at(context.address())
                        .map(|function| function.start)
                })
                .flatten();
            match viewed
                .iter_mut()
                .find(|(image, _)| *image == context.program.image)
            {
                Some((_, existing)) => *existing = existing.or(priority),
                None => viewed.push((context.program.image.clone(), priority)),
            }
        }
        viewed
    });
    for (image, priority) in viewed {
        if !hub.baselines.with_untracked(|b| b.contains_key(&image)) {
            continue;
        }
        classification::refresh(&image);
        decode::refresh(&image, priority);
    }
}
