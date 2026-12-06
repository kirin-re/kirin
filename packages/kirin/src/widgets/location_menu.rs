//! The context menu for a row in the Inventory, Context, Strings or References.
//!
//! It offers the same items as the listing for the row's address: where the item leads, copying,
//! renaming and commenting, and the edits for functions and data items. Place [`LocationMenuItems`]
//! inside the caller's `ContextMenuContent`.

use std::rc::Rc;

use kirin_app::context::ProgramContext;
use kirin_app::knowledge::Property;
use kirin_core::Selection;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::state::App;

/// Shows the context menu items for the row at `address`.
///
/// - `context` is the program view that the row belongs to.
/// - `whole_function` selects the whole extent of the function when showing it.
/// - `rename` is the rename in place of a panel, such as the Inventory, which replaces Rename….
/// - `edit_region` marks a memory region row. Editing the region replaces the naming, comment and
///   reference items, which describe code and data.
#[component]
pub fn LocationMenuItems(
    context: ProgramContext,
    address: u64,
    #[prop(default = false)] whole_function: bool,
    #[prop(optional)] rename: Option<UnsyncCallback<()>>,
    #[prop(optional)] edit_region: Option<UnsyncCallback<()>>,
) -> impl IntoView {
    let core = App::get();
    let app = core;
    let here = try_use_window();
    let clipboard = try_use_clipboard();
    let mut context = context;
    context.selection = Selection::Object(context.program.location(address));
    let context = Rc::new(context);
    let source = context.source;
    let image = context.program.image.clone();
    let mapped = context.program.regions.iter().any(|r| r.contains(address));
    let available =
        Signal::derive_local(move || mapped && app.hub.contexts.with(|c| c.contains_key(&source)));
    let ready = Signal::derive_local({
        let image = image.clone();
        move || mapped && crate::project::knowledge::ready(&image)
    });
    let unavailable = Signal::derive_local(move || !ready.get());
    let knowledge = crate::project::knowledge::snapshot(&image);
    let name = kirin_app::symbols::name(&context.program, knowledge.as_deref(), address)
        .map(str::to_owned)
        .or_else(|| {
            context
                .program
                .regions
                .iter()
                .find(|r| r.start == address)
                .map(|r| r.name.clone())
        });
    let function = whole_function
        .then(|| context.program.functions.starting_at(address))
        .flatten()
        .map(|f| f.start..f.end);

    let show = UnsyncCallback::new(move |()| {
        crate::panels::program::navigate(app, source, address);
        if let Some(range) = function.clone() {
            let program = App::get()
                .hub
                .contexts
                .with_untracked(|c| c.get(&source).map(|c| c.program.clone()));
            if let Some(program) = program {
                crate::panels::program::select(
                    app,
                    source,
                    Selection::Range {
                        start: program.location(range.start),
                        length: range.end - range.start,
                    },
                );
            }
        }
        crate::workspace::shell::show_panel(source);
    });
    let references = {
        let here = here.clone();
        UnsyncCallback::new(move |()| {
            crate::panels::sidebar::register::show_references(app, source, address, here.clone())
        })
    };
    let copy = move |value: String| {
        let clipboard = clipboard.clone();
        UnsyncCallback::new(move |()| {
            if let Some(clipboard) = &clipboard {
                clipboard.set_text(ClipboardKind::Standard, value.clone());
            }
        })
    };
    // The menu's top-left corner, where the pointer asked for it: forms the menu opens appear
    // there.
    let mark = NodeRef::new();
    let anchor = {
        let here = here.clone();
        move || {
            if let (Some(window), Some(at)) = (&here, crate::widgets::dialogs::Rect::of(mark)) {
                crate::widgets::dialogs::anchor_at_pointer(window.id(), at.x, at.y);
            }
        }
    };
    let form = {
        let (context, here, anchor) = (context.clone(), here.clone(), anchor.clone());
        move |open: fn(App, ProgramContext, Option<WindowId>)| {
            let (context, here, anchor) = (context.clone(), here.clone(), anchor.clone());
            UnsyncCallback::new(move |()| {
                anchor();
                open(app, (*context).clone(), here.as_ref().map(WindowHandle::id));
            })
        }
    };
    let is_function = context.program.functions.starting_at(address).is_some();
    let is_data = !is_function
        && context
            .program
            .data_at(address)
            .is_some_and(|data| data.address == address);
    let file = crate::analysis::decode::source(&image);

    let show_item = view! {
        MenuItem(disabled = Signal::derive_local(move || !available.get()), on_select = show) {
            {{move || if available.get() {
                "Show in program view"
            } else {
                "Show in program view (source unavailable)"
            }}}
        }
    };
    let references_item = edit_region.is_none().then(|| {
        AnyView::new(view! {
            MenuItem(disabled = Signal::derive_local(move || !available.get()), on_select = references) {
                "Show references…"
            }
        })
    });
    let copy_items = view! {
        MenuSeparator()
        MenuItem(on_select = copy(format!("0x{address:x}"))) { "Copy address" }
        {name.map(|name| AnyView::new(view! { MenuItem(on_select = copy(name)) { "Copy name" } }))}
        MenuSeparator()
    };
    let edits = match edit_region {
        Some(edit) => AnyView::new(view! {
            MenuItem(disabled = unavailable, on_select = edit) { "Edit region…" }
        }),
        None => {
            let has_inline = rename.is_some();
            let rename_item = rename.map(|rename| {
                AnyView::new(view! {
                    MenuItem(disabled = unavailable, on_select = rename) { "Rename" }
                })
            });
            let rename_form = (!has_inline).then(|| {
                AnyView::new(view! {
                    MenuItem(
                        disabled = unavailable,
                        on_select = form(|app, context, _| {
                            crate::forms::annotation::edit(app, context, Property::Name)
                        })
                    ) { "Rename…" }
                })
            });
            let comment = view! {
                MenuItem(
                    disabled = unavailable,
                    on_select = form(|app, context, _| {
                        crate::forms::annotation::edit(app, context, Property::Comment)
                    })
                ) { "Edit comment…" }
            };
            // A function's or data item's own edits, as in the listing.
            let own = if is_function {
                let edit = {
                    let (context, here, file) = (context.clone(), here.clone(), file.clone());
                    UnsyncCallback::new(move |()| {
                        anchor();
                        crate::forms::function::edit(
                            app,
                            (*context).clone(),
                            file.clone(),
                            None,
                            here.as_ref().map(WindowHandle::id),
                        );
                    })
                };
                Some(AnyView::new(view! {
                    MenuSeparator()
                    MenuItem(disabled = unavailable, on_select = edit) { "Edit function…" }
                    MenuSeparator()
                    MenuItem(
                        disabled = unavailable,
                        destructive = true,
                        on_select = form(crate::forms::function::delete)
                    ) { "Delete function" }
                }))
            } else if is_data {
                Some(AnyView::new(view! {
                    MenuSeparator()
                    MenuItem(
                        disabled = unavailable,
                        on_select = form(|_, context, _| crate::forms::classify::change_type(context, None))
                    ) { "Change type…" }
                }))
            } else {
                None
            };
            AnyView::new(view! { {rename_item} {rename_form} {comment} {own} })
        }
    };
    view! {
        box(class = "kirin-menu-mark", node_ref = mark) {}
        {show_item} {references_item} {copy_items} {edits}
    }
}
