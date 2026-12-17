//! Listing row context menu.
//!
//! The rows of the graph use the same menu.
//!
//! The menu offers only actions that apply to the clicked address. An action that applies but
//! cannot run right now is disabled, and a disabled item at the top of the menu shows the reason.
//! Items that run commands show the key of the command. Opening the menu selects the clicked
//! address unless the selection already contains it so that the commands act there.

use crate::state::App;
use crate::state::commands::Invocation;
use kirin_app::commands;
use kirin_app::program_view::linear::{FoldKind, ItemKind, Row};
use kirin_core::Selection;
use kirin_core::data::{DataType, Encoding, Scalar};
use zgui::prelude::*;

use crate::panels::program::Boxed;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::forms::type_field::Part;
use crate::panels::program::model::ProgramModel;
use kirin_app::types::FieldTarget;

//
// MARK: Address facts
//

/// Facts about one address, collected when its menu opens.
///
/// The menu reads them to determine which items to offer.
struct Facts {
    /// Padding fold at the address as its range and whether it is expanded.
    padding: Option<(std::ops::Range<u64>, bool)>,
    /// Array or typed item under the menu, as an expanded flag and its kind.
    item: Option<(bool, ItemKind)>,
    /// Target addresses referenced at this address.
    targets: Vec<u64>,
    /// Start of the function that contains the address.
    function_start: Option<u64>,
    incoming: usize,
    outgoing: usize,
    /// Label and text of the copy rows item. The item is disabled if the text is `None`.
    copy_rows: Option<(String, Option<String>)>,
    /// Label and text of the copy bytes item. The item is disabled if the text is `None`.
    copy_bytes: Option<(String, Option<String>)>,
    range: bool,
    /// If true, a defined instruction or data item overlaps the ranges being classified.
    defined: bool,
    /// If true, a user classification overlaps the ranges being classified.
    overridden: bool,
    /// If true, the item at the address starts its function.
    starts_here: bool,
    /// If true, the ISA-specific disassemble items apply.
    ///
    /// That is the case for a raw image with an ISA and no range.
    modes: bool,
    /// If true, the view has a source file for the engine to read.
    source: bool,
    /// If true, the function at the address can be decoded again.
    retry: bool,
    /// Field of a typed item where the menu was requested.
    field: Option<FieldTarget>,
}

fn copy(clipboard: &Option<Clipboards>, text: String) {
    if let Some(clipboard) = clipboard {
        clipboard.set_text(ClipboardKind::Standard, text);
    }
}

fn facts(model: ProgramModel, address: u64, field: Option<&str>) -> Facts {
    let context = model.context_at(address);
    let program = &context.program;
    let knowledge = crate::project::knowledge::snapshot(&program.image);
    let (listing, references) = model
        .view
        .with_untracked(|v| (v.listing.clone(), v.references.clone()));
    let instruction = program
        .instructions
        .binary_search_by_key(&address, |i| i.address)
        .ok()
        .map(|index| &program.instructions[index]);
    let data = program.data_at(address);
    let targets = references
        .targets(program, address)
        .into_iter()
        .map(|r| r.target)
        .collect::<Vec<_>>();
    let function_start = program.function_at(address).map(|f| f.start);
    let length = instruction
        .map(|i| i.bytes.len() as u64)
        .or_else(|| data.map(|d| d.bytes.len() as u64))
        .unwrap_or_else(|| {
            program
                .regions
                .iter()
                .find(|r| r.contains(address))
                .and_then(|r| r.end())
                .map_or(0, |end| (end - address).min(16))
        });
    let range = context.selection.is_range();
    let length = context.selection.byte_len().unwrap_or(length);
    let byte_selection = if range {
        context.selection.clone()
    } else {
        Selection::Range {
            start: program.location(address),
            length,
        }
    };
    let bytes = kirin_app::program_view::linear::copy::selected_bytes(program, &byte_selection)
        .map(|bytes| {
            bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<Vec<_>>()
                .join(" ")
        });
    let copy_bytes = match (&bytes, range) {
        (Some(_), true) => Some((tr!("listing-copy-selected-bytes"), bytes)),
        (Some(_), false) => Some((tr!("listing-copy-bytes"), bytes)),
        (None, _) if length > 65536 => Some((tr!("listing-copy-bytes-too-large"), None)),
        _ => None,
    };
    let pcode = (model.representation.get_untracked()
        == kirin_app::pcode::Representation::Pcode)
        .then(|| {
            crate::App::get()
                .hub
                .pcode_for_untracked(&program.image, program.revision)
        })
        .flatten();
    let text = instruction
        .map(|i| {
            if let Some(lines) = pcode
                .as_deref()
                .and_then(|map| map.format_instruction(program, knowledge.as_deref(), i.address))
            {
                return lines
                    .iter()
                    .map(|l| l.line.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            format!(
                "{} {}",
                i.mnemonic,
                kirin_app::symbols::operands(
                    program,
                    knowledge.as_deref(),
                    i.address,
                    &i.operands,
                    i.target
                )
            )
            .trim_end()
            .to_owned()
        })
        .or_else(|| data.map(|d| format!("{}: {}", d.label, d.display)));
    let copy_rows = if range {
        let rows = kirin_app::program_view::linear::copy::selected_rows(
            program,
            &listing,
            &context.selection,
            knowledge.as_deref(),
            pcode.as_deref(),
        );
        Some(match rows {
            Some(rows) => (tr!("listing-copy-selected-rows"), Some(rows)),
            None => (tr!("listing-copy-selected-rows-too-large"), None),
        })
    } else if instruction.is_some() {
        Some((tr!("listing-copy-instruction"), text))
    } else {
        text.map(|text| (tr!("listing-copy-data"), Some(text)))
    };
    // Resolve the item's kind from its heading row via the listing.
    let item = listing.item_at(address).and_then(|(range, expanded)| {
        match listing.row(listing.row_for_address(range.start)?)? {
            Row::Item { kind, .. } => Some((expanded, kind)),
            _ => None,
        }
    });
    // Classification acts on the selection, or on the item under the cursor.
    let targets_ranges = classification_ranges(&context);
    let defined = targets_ranges.iter().any(|range| {
        let overlaps = |start: u64, length: usize| {
            start < range.end && range.start < start.saturating_add(length as u64)
        };
        let i = program
            .instructions
            .partition_point(|i| i.address < range.end);
        let d = program.data.partition_point(|d| d.address < range.end);
        program.instructions[..i]
            .last()
            .is_some_and(|i| overlaps(i.address, i.bytes.len()))
            || program.data[..d]
                .last()
                .is_some_and(|d| overlaps(d.address, d.bytes.len()))
    });
    let overridden = knowledge.as_ref().is_some_and(|knowledge| {
        knowledge.classifications(program).is_ok_and(|edits| {
            targets_ranges.iter().any(|range| {
                edits
                    .iter()
                    .any(|e| e.range.start < range.end && range.start < e.range.end)
            })
        })
    });
    // Look up the clicked row's field by path, since a record's first field shares the record's
    // address and nested fields can share addresses too.
    let field = field.zip(knowledge.as_ref()).and_then(|(path, knowledge)| {
        kirin_app::types::field_by_path(program, &knowledge.types(program), address, path)
    });
    Facts {
        padding: listing.padding_at(address),
        item,
        targets,
        function_start,
        incoming: references.incoming_item(program, address).len(),
        outgoing: references.outgoing(address).len(),
        copy_rows,
        copy_bytes,
        range,
        defined,
        overridden,
        starts_here: function_start
            == Some(kirin_app::program_view::linear::cursor::item_span(program, address).start),
        modes: program
            .raw_image
            .as_ref()
            .is_some_and(|raw| raw.isa.is_some())
            && !range,
        source: model.source.get_untracked().is_some(),
        retry: crate::analysis::decode::retry_decode_target(program, address).is_some(),
        field,
    }
}

/// Returns the ranges a classification applies to: the selection, or the item at the cursor.
fn classification_ranges(
    context: &kirin_app::context::ProgramContext,
) -> Vec<std::ops::Range<u64>> {
    match context.selection.byte_ranges() {
        Some(ranges) => ranges,
        None => {
            let address = context.address();
            vec![kirin_app::program_view::linear::cursor::item_span(
                &context.program,
                address,
            )]
        }
    }
}

//
// MARK: Listing menu
//

/// Creates a menu item that runs command `id` on the view's window and shows its shortcut.
#[component]
fn CommandItem(
    model: ProgramModel,
    id: &'static str,
    #[prop(into)] label: String,
    #[prop(default = false)] disabled: bool,
    #[prop(default = false)] destructive: bool,
) -> impl IntoView {
    let app = App::get();
    let here = try_use_window();
    let shortcut = app.keymap.label(id);
    view! {
        MenuItem(
            disabled = disabled,
            destructive = destructive,
            shortcut = shortcut,
            on_select = UnsyncCallback::new(move |()| run(model, id, here.clone()))
        ) {{label}}
    }
}

/// Runs command `id` for the view in the window `here` where it was requested.
pub fn run(model: ProgramModel, id: &str, here: Option<WindowHandle>) {
    let Some(window) = model.window.get_untracked() else {
        return;
    };
    model.publish(true);
    let invocation = Invocation {
        window,
        here,
        subject: None,
        source: kirin_app::extensions::InvocationSource::ContextMenu,
    };
    if let Some(frame) = crate::workspace::dock::workspaces::Workspaces::get().asked_in(&invocation)
    {
        crate::workspace::commands::dispatch::run(frame, id);
    }
}

/// Creates a menu item that runs `action`.
#[component]
fn ActionItem(
    #[prop(into)] label: String,
    #[prop(default = false)] disabled: bool,
    action: UnsyncCallback<()>,
) -> impl IntoView {
    view! { MenuItem(disabled = disabled, on_select = action) {{label}} }
}

fn action(f: impl Fn() + 'static) -> UnsyncCallback<()> {
    UnsyncCallback::new(move |()| f())
}

/// Creates the context menu for the listing row at `address`.
///
/// For an address outside every memory region, the menu offers only a disabled notice and a copy
/// item.
#[component]
pub fn ListingMenu(
    model: ProgramModel,
    address: Option<u64>,
    #[prop(optional)] field: Option<String>,
) -> impl IntoView {
    let app = App::get();
    let clipboard = try_use_clipboard();
    let Some(address) = address else {
        return ().boxed();
    };
    let mapped = model
        .view
        .with_untracked(|v| v.program.regions.iter().any(|r| r.contains(address)));
    if !mapped {
        return view! {
            MenuItem(disabled = true) {{tr!("listing-unmapped-address")}}
            ActionItem(label = commands::COPY_ADDRESS.label(), action = action(move || copy(&clipboard, format!("0x{address:x}"))))
        }
        .boxed();
    }
    model.focus();
    let facts = facts(model, address, field.as_deref());
    let ready = crate::project::knowledge::ready(&model.image());
    let here = try_use_window();
    let mut items: Vec<AnyView> = Vec::new();
    let separator = || view! { MenuSeparator() }.boxed();
    if !ready {
        items.push(view! { MenuItem(disabled = true) {{tr!("project-loading")}} }.boxed());
        items.push(separator());
    }

    if let Some((range, expanded)) = facts.padding.clone() {
        let size = kirin_app::text::byte_size(range.end - range.start);
        let label = if expanded {
            tr!("listing-collapse-padding", size = size)
        } else {
            tr!("listing-expand-padding", size = size)
        };
        items.push(view! { ActionItem(label = label, action = action(move || model.toggle_fold(FoldKind::Padding, address))) }.boxed());
        items.push(separator());
    }
    if let Some((expanded, kind)) = facts.item {
        let label = match (expanded, kind) {
            (true, ItemKind::Array) => tr!("listing-collapse-array"),
            (true, ItemKind::Structure) => tr!("listing-collapse-structure"),
            (true, ItemKind::Union) => tr!("listing-collapse-union"),
            (false, ItemKind::Array) => tr!("listing-expand-array"),
            (false, ItemKind::Structure) => tr!("listing-expand-structure"),
            (false, ItemKind::Union) => tr!("listing-expand-union"),
        };
        items.push(view! { ActionItem(label = label, action = action(move || model.toggle_fold(FoldKind::Item, address))) }.boxed());
        items.push(separator());
    }
    // Navigation items for references at this address.
    let mut leads = false;
    let mapped_target = |target: u64| {
        model
            .view
            .with_untracked(|v| v.program.regions.iter().any(|r| r.contains(target)))
    };
    let follow_key = app.keymap.label(&commands::FOLLOW_TARGET.id);
    if facts.targets.len() > 1 {
        items.push(view! {
            MenuItem(shortcut = follow_key, on_select = action(move || model.follow_at(address))) {{tr!("listing-follow-target-ellipsis")}}
        }.boxed());
        leads = true;
    } else if let Some(target) = facts.targets.first().copied() {
        let mapped = mapped_target(target);
        let target_text = format!("{target:#x}");
        let label = if mapped {
            tr!("listing-follow-target", target = target_text.as_str())
        } else {
            tr!("listing-follow-target-unmapped", target = target_text)
        };
        items.push(
            view! {
                MenuItem(disabled = !mapped, shortcut = follow_key, on_select = action(move || {
                    model.navigate(target);
                    model.focus();
                })) {{label}}
            }
            .boxed(),
        );
        leads = true;
    }
    if let Some(start) = facts.function_start.filter(|start| *start != address) {
        let key = app.keymap.label(&commands::FUNCTION_START.id);
        items.push(
            view! {
                MenuItem(shortcut = key, on_select = action(move || {
                    model.navigate(start);
                    model.focus();
                })) {{commands::FUNCTION_START.label()}}
            }
            .boxed(),
        );
        leads = true;
    }
    if facts.incoming + facts.outgoing > 0 {
        let label = tr!(
            "listing-show-references",
            incoming = facts.incoming,
            outgoing = facts.outgoing,
        );
        let key = app.keymap.label(&commands::REFERENCES.id);
        items.push(view! {
            MenuItem(shortcut = key, on_select = action(move || model.show_references(address))) {{label}}
        }.boxed());
        leads = true;
    }
    if facts.function_start.is_some() {
        // The decompiler shows the function at the cursor, which the menu selected.
        items.push(
            view! { CommandItem(model = model, id = &commands::SHOW_DECOMPILER.id, label = tr!("listing-decompile")) }
                .boxed(),
        );
        leads = true;
    }
    if leads {
        items.push(separator());
    }
    let copy_address = clipboard.clone();
    items.push(view! { ActionItem(label = commands::COPY_ADDRESS.label(), action = action(move || copy(&copy_address, format!("0x{address:x}")))) }.boxed());
    for (label, value) in [facts.copy_bytes, facts.copy_rows].into_iter().flatten() {
        let disabled = value.is_none();
        let clipboard = clipboard.clone();
        items.push(
            view! {
                ActionItem(label = label, disabled = disabled, action = action(move || {
                    if let Some(value) = &value {
                        copy(&clipboard, value.clone());
                    }
                }))
            }
            .boxed(),
        );
    }
    items.push(separator());
    for (label, id) in [
        (commands::EDIT_NAME.label(), &commands::EDIT_NAME.id),
        (commands::EDIT_COMMENT.label(), &commands::EDIT_COMMENT.id),
    ] {
        items.push(
            view! { CommandItem(model = model, id = id, label = label, disabled = !ready) }.boxed(),
        );
    }
    items.push(separator());
    // The disassemble labels refer to the selection when the menu covers a range.
    let selected = facts.range;
    if facts.source {
        let label = if selected {
            tr!("listing-disassemble-selection")
        } else {
            commands::DISASSEMBLE.label()
        };
        items.push(view! { CommandItem(model = model, id = &commands::DISASSEMBLE.id, label = label, disabled = !ready) }.boxed());
        if facts.modes {
            items.push(view! { CommandItem(model = model, id = &commands::DISASSEMBLE_ARM.id, label = commands::DISASSEMBLE_ARM.label(), disabled = !ready) }.boxed());
            items.push(view! { CommandItem(model = model, id = &commands::DISASSEMBLE_THUMB.id, label = commands::DISASSEMBLE_THUMB.label(), disabled = !ready) }.boxed());
        }
    }
    if !facts.starts_here {
        items.push(view! { CommandItem(model = model, id = &commands::CREATE_FUNCTION.id, label = commands::CREATE_FUNCTION.label(), disabled = !ready) }.boxed());
    }
    if facts.defined {
        let label = if selected {
            tr!("listing-undefine-selection")
        } else {
            commands::UNDEFINE.label()
        };
        items.push(view! { CommandItem(model = model, id = &commands::UNDEFINE.id, label = label, disabled = !ready) }.boxed());
    }
    if facts.overridden {
        items.push(view! { CommandItem(model = model, id = &commands::RESTORE_CLASSIFICATION.id, label = commands::RESTORE_CLASSIFICATION.label(), disabled = !ready) }.boxed());
    }
    let here_defines = StoredValue::new_local(here.clone());
    items.push(view! {
        MenuSub {
            MenuSubTrigger {{tr!("define-data")}}
            MenuSubContent {
                {move || defines(model, ready, here_defines.get_value())}
                MenuSeparator()
                CommandItem(model = model, id = &commands::DEFINE_ARRAY.id, label = commands::DEFINE_ARRAY.label(), disabled = !ready)
                CommandItem(model = model, id = &commands::DEFINE_DATA.id, label = commands::DEFINE_DATA.label(), disabled = !ready)
            }
        }
    }.boxed());
    // The Function submenu appears when the cursor is in a function or can be decoded again.
    if facts.function_start.is_some() || facts.retry {
        items.push(separator());
        let (function, retry) = (facts.function_start.is_some(), facts.retry);
        items.push(view! {
            MenuSub {
                MenuSubTrigger {{tr!("listing-function-menu")}}
                MenuSubContent {{move || function_items(model, address, function, retry, ready)}}
            }
        }.boxed());
    }
    if let Some(target) = facts.field.clone() {
        items.push(separator());
        for (label, part) in [
            (tr!("listing-rename-field"), Part::Name),
            (tr!("listing-field-type"), Part::Type),
            (tr!("listing-field-comment"), Part::Comment),
        ] {
            let (owner, index) = (target.owner, target.index);
            items.push(
                view! {
                    ActionItem(label = label, disabled = !ready, action = action(move || {
                        crate::forms::type_field::edit(model.context(), owner, index, part)
                    }))
                }
                .boxed(),
            );
        }
        let (owner, index) = (target.owner, target.index);
        items.push(
            view! {
                ActionItem(label = tr!("listing-edit-type"), action = action(move || {
                    crate::panels::types::open_field(model.context(), owner, index)
                }))
            }
            .boxed(),
        );
    }
    if let Some(workspace) = crate::workspace::dock::workspaces::Workspaces::get().frontmost() {
        let mut places = vec![(
            kirin_app::extensions::MenuPlace::Address,
            kirin_app::extensions::Subject::Address(address),
        )];
        if let Some(entry) = facts.function_start {
            places.push((
                kirin_app::extensions::MenuPlace::Function,
                kirin_app::extensions::Subject::Address(entry),
            ));
        }
        if facts.range
            && let Some(ranges) = model.context_at(address).selection.byte_ranges()
            && !ranges.is_empty()
        {
            places.push((
                kirin_app::extensions::MenuPlace::Selection,
                kirin_app::extensions::Subject::Selection(ranges),
            ));
        }
        items.extend(crate::workspace::commands::menus::extension_context_items(
            workspace, &places,
        ));
    }
    items.boxed()
}

//
// MARK: Submenus
//

/// Returns the items for the Define data submenu, which apply a data type to the selection.
fn defines(model: ProgramModel, ready: bool, here: Option<WindowHandle>) -> Vec<AnyView> {
    let scalars = [
        (
            tr!("listing-define-byte"),
            DataType::Scalar(Scalar::Unsigned(1)),
        ),
        (
            tr!("listing-define-word"),
            DataType::Scalar(Scalar::Unsigned(2)),
        ),
        (
            tr!("listing-define-dword"),
            DataType::Scalar(Scalar::Unsigned(4)),
        ),
        (
            tr!("listing-define-qword"),
            DataType::Scalar(Scalar::Unsigned(8)),
        ),
        (
            tr!("listing-define-pointer"),
            DataType::Scalar(Scalar::Pointer),
        ),
    ];
    let strings = [
        (
            tr!("listing-define-encoded-string", encoding = "UTF-8"),
            Encoding::Utf8,
        ),
        (
            tr!("listing-define-encoded-string", encoding = "UTF-16"),
            Encoding::Utf16,
        ),
        (
            tr!("listing-define-encoded-string", encoding = "UTF-32"),
            Encoding::Utf32,
        ),
    ];
    let define = move |label: String, kind: DataType, here: Option<WindowHandle>| {
        view! {
            ActionItem(label = label, disabled = !ready, action = action(move || {
                crate::forms::classify::apply_to_selection(model.context(), Some(kirin_app::knowledge::Classification::Data(kind)), None, here.as_ref().map(WindowHandle::id))
            }))
        }
        .boxed()
    };
    let mut items: Vec<AnyView> = scalars
        .into_iter()
        .map(|(label, kind)| define(label, kind, here.clone()))
        .collect();
    items.push(view! { CommandItem(model = model, id = &commands::DEFINE_STRING.id, label = tr!("listing-define-string"), disabled = !ready) }.boxed());
    items.extend(
        strings
            .into_iter()
            .map(|(label, encoding)| define(label, DataType::String(encoding), here.clone())),
    );
    items
}

/// Returns the Function submenu for the function at the cursor.
///
/// Includes an item to decode the function again.
fn function_items(
    model: ProgramModel,
    address: u64,
    function: bool,
    retry: bool,
    ready: bool,
) -> Vec<AnyView> {
    let mut items: Vec<AnyView> = Vec::new();
    if function {
        for (label, id) in [
            (commands::EDIT_FUNCTION.label(), &commands::EDIT_FUNCTION.id),
            (
                commands::EDIT_FUNCTION_COMMENT.label(),
                &commands::EDIT_FUNCTION_COMMENT.id,
            ),
        ] {
            items.push(
                view! { CommandItem(model = model, id = id, label = label, disabled = !ready) }
                    .boxed(),
            );
        }
    }
    if retry {
        items.push(
            view! {
                ActionItem(label = tr!("listing-retry-function-decoding"), action = action(move || {
                    crate::analysis::decode::retry_decoding(&model.program_untracked(), address)
                }))
            }
            .boxed(),
        );
    }
    if function {
        items.push(view! { MenuSeparator() }.boxed());
        items.push(view! { CommandItem(model = model, id = &commands::DELETE_FUNCTION.id, label = commands::DELETE_FUNCTION.label(), disabled = !ready, destructive = true) }.boxed());
    }
    items
}
