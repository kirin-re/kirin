//! Actions for a captured Explorer/Context location, independent of active focus.
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    *,
};
use kirin_application::{context::ProgramContext, knowledge::Property};

/// A panel-provided action, such as renaming in place.
pub type InlineRename = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

/// `edit_region` marks a memory region row: it replaces naming, comment and
/// reference items, which describe code and data, with editing the region.
pub fn build(
    mut context: ProgramContext,
    address: u64,
    whole_function: bool,
    rename: Option<InlineRename>,
    edit_region: Option<InlineRename>,
    mut menu: PopupMenu,
    cx: &mut App,
) -> PopupMenu {
    context.selection = kirin_domain::Selection::Object(context.program.location(address));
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
    menu = menu.item(
        PopupMenuItem::new("Inspect bytes…")
            .disabled(!available)
            .on_click(move |_, window, cx| {
                if let Some(view) = &view {
                    let _ = view.update(cx, |panel, cx| panel.inspect_bytes(address, window, cx));
                }
            }),
    );
    let view = source;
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
    let knowledge = crate::knowledge_ui::snapshot(&context.program.image, cx);
    let name = kirin_application::symbols::name(&context.program, knowledge.as_deref(), address)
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
        menu = menu.item(
            PopupMenuItem::new(label)
                .disabled(value.is_none())
                .on_click(move |_, _, cx| {
                    if let Some(value) = &value {
                        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                    }
                }),
        );
    }
    let ready = mapped && crate::knowledge_ui::ready(&context.program.image, cx);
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
                crate::knowledge_ui::open_editor(context.clone(), property, window, cx)
            },
        ));
    }
    menu
}
