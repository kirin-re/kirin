//! Types panel frame.
//!
//! The frame places the type list beside the selected type.
//!
//! Escape clears a multiple selection first, and then leaves the import page.

use crate::state::App;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use super::body::MainProps;
use super::model::Model;
use super::sidebar::SidebarProps;
use super::truncate::TruncateDialogProps;
use crate::panels::bound::Bound;

#[component]
pub(crate) fn TypesFrame(model: Model, bound: Bound) -> impl IntoView {
    install_stylesheet("kirin-types", include_str!("types.css"));
    // The model is reloaded when the knowledge of the program changes (e.g. after an undo or an
    // edit in another panel). The reload does not run while a save is in progress.
    let reload = RenderEffect::new(move |_| {
        let image = model.image();
        let revision = App::get().hub.knowledge(&image).map_or(0, |d| d.revision());
        model.table.track();
        if revision != model.revision.get_value() && !model.busy.get_untracked() {
            model.reload();
        }
    });
    on_cleanup_local(move || drop(reload));
    let focus = focused_node();
    // Focus moves to the name field while `name_focus` is set, and then the flag is cleared.
    let name = RenderEffect::new(move |_| {
        let node = focus.get();
        if !model.name_focus.get() {
            return;
        }
        if node.is_some_and(|node| model.name_field.contains(node)) {
            model.name_focus.set(false);
        } else {
            model.name_field.focus();
            model.name_field.select_all();
        }
    });
    on_cleanup_local(move || drop(name));

    view! {
        column(
            class = "kirin-types-panel",
            on:key_down = move |ev| {
                if ev.key == Key::Named(NamedKey::Escape) && !ev.repeat && model.escape() {
                    ev.prevent_default();
                }
            }
        ) {
            row(class = "kirin-types-columns") {
                Sidebar(model = model, bound = bound)
                Main(model = model)
            }
            TruncateDialog(model = model)
        }
    }
}
