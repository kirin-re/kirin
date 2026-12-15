//! Context menu of rows in the Inventory, Context, Strings, and References.
//!
//! The menu offers the same items as the listing for the row's address. These items show
//! the address in the program view and its references, copy the address or name, rename and comment
//! the address, and edit a function or data item. Place [`LocationMenuItems`] inside the
//! `ContextMenuContent` of the caller.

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
/// - `rename` runs an inline rename in place of the Rename… form (as in the Inventory).
/// - `edit_region` is set for a memory region row. The menu then offers Edit region… in place of
///   the naming, comment, and reference items. Those items apply to code and data.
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
        crate::panels::program::navigate(source, address);
        if let Some(range) = function.clone() {
            let program = App::get()
                .hub
                .contexts
                .with_untracked(|c| c.get(&source).map(|c| c.program.clone()));
            if let Some(program) = program {
                crate::panels::program::select(
                    source,
                    Selection::Range {
                        start: program.location(range.start),
                        length: range.end - range.start,
                    },
                );
            }
        }
        crate::workspace::dock::shell::show_panel(source);
    });
    let references =
        UnsyncCallback::new(move |()| crate::panels::references::show(source, address));
    let copy = move |value: String| {
        let clipboard = clipboard.clone();
        UnsyncCallback::new(move |()| {
            if let Some(clipboard) = &clipboard {
                clipboard.set_text(ClipboardKind::Standard, value.clone());
            }
        })
    };
    // The mark is at the top-left corner of the menu, which opens at the pointer. Forms
    // opened from the menu are anchored there.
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
        move |open: fn(ProgramContext, Option<WindowId>)| {
            let (context, here, anchor) = (context.clone(), here.clone(), anchor.clone());
            UnsyncCallback::new(move |()| {
                anchor();
                open((*context).clone(), here.as_ref().map(WindowHandle::id));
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
                tr!("show-in-program-view")
            } else {
                tr!("widget-show-in-closed-program-view")
            }}}
        }
    };
    let references_item = edit_region.is_none().then(|| {
        AnyView::new(view! {
            MenuItem(disabled = Signal::derive_local(move || !available.get()), on_select = references) {
                {{kirin_app::commands::REFERENCES.label()}}
            }
        })
    });
    let copy_items = view! {
        MenuSeparator()
        MenuItem(on_select = copy(format!("0x{address:x}"))) {{kirin_app::commands::COPY_ADDRESS.label()}}
        {name.map(|name| AnyView::new(view! { MenuItem(on_select = copy(name)) {{tr!("copy-name")}} }))}
        MenuSeparator()
    };
    let edits = match edit_region {
        Some(edit) => AnyView::new(view! {
            MenuItem(disabled = unavailable, on_select = edit) {{tr!("widget-edit-region-ellipsis")}}
        }),
        None => {
            let has_inline = rename.is_some();
            let rename_item = rename.map(|rename| {
                AnyView::new(view! {
                    MenuItem(disabled = unavailable, on_select = rename) {{tr!("rename")}}
                })
            });
            let rename_form = (!has_inline).then(|| {
                AnyView::new(view! {
                    MenuItem(
                        disabled = unavailable,
                        on_select = form(|context, _| {
                            crate::forms::annotation::edit(context, Property::Name)
                        })
                    ) {{kirin_app::commands::EDIT_NAME.label()}}
                })
            });
            let comment = view! {
                MenuItem(
                    disabled = unavailable,
                    on_select = form(|context, _| {
                        crate::forms::annotation::edit(context, Property::Comment)
                    })
                ) {{kirin_app::commands::EDIT_COMMENT.label()}}
            };
            // The edits of a function or data item itself, as in the listing.
            let own = if is_function {
                let edit = {
                    let (context, here, file) = (context.clone(), here.clone(), file.clone());
                    UnsyncCallback::new(move |()| {
                        anchor();
                        crate::forms::function::edit(
                            (*context).clone(),
                            file.clone(),
                            None,
                            here.as_ref().map(WindowHandle::id),
                        );
                    })
                };
                Some(AnyView::new(view! {
                    MenuSeparator()
                    MenuItem(disabled = unavailable, on_select = edit) {{kirin_app::commands::EDIT_FUNCTION.label()}}
                    MenuSeparator()
                    MenuItem(
                        disabled = unavailable,
                        destructive = true,
                        on_select = form(crate::forms::function::delete)
                    ) {{kirin_app::commands::DELETE_FUNCTION.label()}}
                }))
            } else if is_data {
                Some(AnyView::new(view! {
                    MenuSeparator()
                    MenuItem(
                        disabled = unavailable,
                        on_select = form(|context, _| crate::forms::classify::change_type(context, None))
                    ) {{kirin_app::commands::DEFINE_DATA.label()}}
                }))
            } else {
                None
            };
            AnyView::new(view! { {rename_item} {rename_form} {comment} {own} })
        }
    };
    let ext_items = crate::workspace::dock::workspaces::Workspaces::get()
        .frontmost()
        .map(|workspace| {
            let mut places = vec![(
                kirin_app::extensions::MenuPlace::Address,
                kirin_app::extensions::Subject::Address(address),
            )];
            if is_function {
                places.push((
                    kirin_app::extensions::MenuPlace::Function,
                    kirin_app::extensions::Subject::Address(address),
                ));
            }
            crate::workspace::commands::menus::extension_context_items(workspace, &places)
        })
        .unwrap_or_default();
    view! {
        box(class = "kirin-menu-mark", node_ref = mark) {}
        {show_item} {references_item} {copy_items} {edits} {ext_items}
    }
}
