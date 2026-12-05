//! Builds the context menu for a right-clicked Inventory or Context entry.

use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    *,
};
use kirin_app::{context::ProgramContext, knowledge::Property};

/// Action supplied by the panel that owns the row, such as renaming in place.
pub type InlineRename = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

/// Appends the items for the entry at `address` to `menu`.
///
/// - `whole_function` makes "Show in program view" select the whole function.
/// - `rename` replaces the "Rename…" form item with an inline rename.
/// - `edit_region` marks a memory region row. Its "Edit region…" item replaces the
///   reference, naming, comment and function items, which describe code and data.
pub fn build(
    mut context: ProgramContext,
    address: u64,
    whole_function: bool,
    rename: Option<InlineRename>,
    edit_region: Option<InlineRename>,
    mut menu: PopupMenu,
    cx: &mut App,
) -> PopupMenu {
    context.selection = kirin_core::Selection::Object(context.program.location(address));
    let source = crate::panel_hub::hub(cx)
        .read(cx)
        .views
        .get(&context.source)
        .cloned();
    let mapped = context.program.regions.iter().any(|r| r.contains(address));
    let available = mapped && source.as_ref().and_then(|v| v.upgrade()).is_some();
    let view = source.clone();
    menu = menu.item(
        PopupMenuItem::new(if available {
            "Show in program view"
        } else {
            "Show in program view (source unavailable)"
        })
        .disabled(!available)
        .on_click(move |_, window, cx| {
            if let Some(view) = &view {
                let _ = view.update(cx, |panel, cx| {
                    panel.navigate(address, cx);

                    if whole_function {
                        panel.select_function(address, cx);
                    }
                    window.focus(&panel.focus, cx);
                });
            }
        }),
    );
    let view = source.clone();

    if edit_region.is_none() {
        menu = menu.item(
            PopupMenuItem::new("Show references…")
                .disabled(!available)
                .on_click(move |_, window, cx| {
                    if let Some(view) = &view {
                        let _ =
                            view.update(cx, |panel, cx| panel.show_references(address, window, cx));
                    }
                }),
        );
    }
    menu = menu.separator();
    let knowledge = crate::project::knowledge::snapshot(&context.program.image, cx);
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
    for (label, value) in [
        ("Copy address", Some(format!("0x{address:x}"))),
        ("Copy name", name),
    ] {
        if value.is_none() {
            continue;
        }
        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
            if let Some(value) = &value {
                cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
            }
        }));
    }
    let ready = mapped && crate::project::knowledge::ready(&context.program.image, cx);
    let has_inline = rename.is_some();
    menu = menu.separator();

    if let Some(edit) = edit_region {
        return menu.item(
            PopupMenuItem::new("Edit region…")
                .disabled(!ready)
                .on_click(move |_, window, cx| edit(window, cx)),
        );
    }
    if let Some(rename) = rename {
        menu = menu.item(
            PopupMenuItem::new("Rename")
                .disabled(!ready)
                .on_click(move |_, window, cx| rename(window, cx)),
        );
    }
    for (label, property) in [
        ("Rename…", Property::Name),
        ("Edit comment…", Property::Comment),
    ]
    .into_iter()
    .filter(|(_, property)| *property != Property::Name || !has_inline)
    {
        let context = context.clone();
        menu = menu.item(PopupMenuItem::new(label).disabled(!ready).on_click(
            move |_, window, cx| {
                crate::project::knowledge::open_editor(context.clone(), property, window, cx)
            },
        ));
    }

    // Edits for the function or data item that starts here, matching the listing menu.
    let file = source
        .as_ref()
        .and_then(|view| view.upgrade())
        .and_then(|view| view.read(cx).source().cloned());
    if context.program.functions.starting_at(address).is_some() {
        let (edit, signature, delete) = (context.clone(), context.clone(), context.clone());
        menu = menu
            .separator()
            .item(
                PopupMenuItem::new("Edit function…")
                    .disabled(!ready)
                    .on_click(move |_, window, cx| {
                        crate::forms::function::open_edit(edit.clone(), file.clone(), window, cx)
                    }),
            )
            .item(
                PopupMenuItem::new("Edit signature…")
                    .disabled(!ready)
                    .on_click(move |_, window, cx| {
                        crate::forms::signature::edit_function(
                            signature.clone(),
                            address,
                            None,
                            window,
                            cx,
                        )
                    }),
            )
            .separator()
            .item(
                PopupMenuItem::new("Delete function")
                    .danger()
                    .disabled(!ready)
                    .on_click(move |_, window, cx| {
                        crate::forms::function::delete(delete.clone(), window, cx)
                    }),
            );
    } else if context
        .program
        .data_at(address)
        .is_some_and(|data| data.address == address)
    {
        menu = menu.separator().item(
            PopupMenuItem::new("Change type…")
                .disabled(!ready)
                .on_click(move |_, window, cx| {
                    crate::forms::classification::open_type(context.clone(), None, window, cx)
                }),
        );
    }
    menu
}
