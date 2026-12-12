//! Listing row context menu.
//!
//! The rows of the graph use the same menu.
//!
//! The menu offers only actions that apply to the clicked address. An action that applies but
//! cannot run right now is disabled, and its label shows the reason. Items that run commands show
//! the key of the command. Opening the menu selects the clicked address unless the selection
//! already contains it so that the commands act there.

use crate::state::App;
use crate::state::commands::Invocation;
use kirin_app::commands;
use kirin_app::program_view::linear::{FoldKind, Row};
use kirin_core::Selection;
use kirin_core::data::{DataType, Encoding, Scalar};
use zgui::prelude::*;

use crate::panels::program::Boxed;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::forms::field::Part;
use crate::panels::program::model::ProgramModel;
use kirin_app::types::FieldTarget;

//
// MARK: Address facts
//

/// Facts about one address, collected when its menu opens.
///
/// The menu reads them to decide what it offers.
struct Facts {
    /// Padding fold at the address as its range and whether it is expanded.
    padding: Option<(std::ops::Range<u64>, bool)>,
    /// Array or typed item under the menu, as an expanded flag and the lowercase tag of its kind.
    item: Option<(bool, String)>,
    /// Targets of the references at the address.
    targets: Vec<u64>,
    /// Start of the function that contains the address.
    function_start: Option<u64>,
    incoming: usize,
    outgoing: usize,
    /// Label and text of the copy rows item. The item is disabled if the text is `None`.
    copy_rows: Option<(String, Option<String>)>,
    /// Label and text of the copy bytes item. The item is disabled if the text is `None`.
    copy_bytes: Option<(&'static str, Option<String>)>,
    range: bool,
    /// If true, a defined instruction or data item overlaps the ranges to which a classification
    /// applies.
    defined: bool,
    /// If true, a user classification overlaps the ranges to which a classification applies.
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
    /// Field of a typed item on which the menu was requested.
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
        (Some(_), true) => Some(("Copy selected bytes", bytes)),
        (Some(_), false) => Some(("Copy bytes", bytes)),
        (None, _) if length > 65536 => Some(("Copy bytes (selection exceeds 64 KiB)", None)),
        _ => None,
    };
    let text = instruction
        .map(|i| {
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
        );
        Some(match rows {
            Some(rows) => ("Copy selected rows".to_owned(), Some(rows)),
            None => (
                "Copy selected rows (selection exceeds copy limit)".to_owned(),
                None,
            ),
        })
    } else if instruction.is_some() {
        Some(("Copy instruction".to_owned(), text))
    } else {
        text.map(|text| ("Copy data".to_owned(), Some(text)))
    };
    // The kind of the item comes from its heading row, as the listing resolves it.
    let item = listing.item_at(address).and_then(|(range, expanded)| {
        match listing.row(listing.row_for_address(range.start)?)? {
            Row::Item { kind, .. } => Some((
                expanded,
                kirin_app::program_view::linear::text::item_tag(kind).to_lowercase(),
            )),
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
    // The field of the clicked row is found by its path. The first field of a record has the same
    // address as the record, and nested fields can have the same addresses as each other.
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
        retry: crate::analysis::decode::retry_decode_target(program, address).is_ok(),
        field,
    }
}

/// Returns the ranges to which a classification applies: the selection, or the item at the cursor.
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

/// Creates a menu item that runs command `id` on the window of the view and shows its key.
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

/// Runs command `id` for the view in the window `here` in which it was requested.
pub fn run(model: ProgramModel, id: &str, here: Option<WindowHandle>) {
    let Some(window) = model.window.get_untracked() else {
        return;
    };
    model.publish(true);
    let invocation = Invocation { window, here };
    if let Some(frame) = crate::workspace::workspaces::Workspaces::get().asked_in(&invocation) {
        crate::workspace::dispatch::run(frame, id);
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
            MenuItem(disabled = true) {"Unmapped address"}
            ActionItem(label = "Copy address", action = action(move || copy(&clipboard, format!("0x{address:x}"))))
        }
        .boxed();
    }
    model.focus();
    let facts = facts(model, address, field.as_deref());
    let ready = crate::project::knowledge::ready(&model.image());
    let suffix = if ready {
        ""
    } else {
        " (annotations unavailable)"
    };
    let here = try_use_window();
    let mut items: Vec<AnyView> = Vec::new();
    let separator = || view! { MenuSeparator() }.boxed();

    if let Some((range, expanded)) = facts.padding.clone() {
        let size = kirin_app::text::byte_size(range.end - range.start);
        let label = if expanded {
            format!("Collapse padding ({size})")
        } else {
            format!("Expand padding ({size})")
        };
        items.push(view! { ActionItem(label = label, action = action(move || model.toggle_fold(FoldKind::Padding, address))) }.boxed());
        items.push(separator());
    }
    if let Some((expanded, noun)) = facts.item.clone() {
        let label = if expanded {
            format!("Collapse {noun}")
        } else {
            format!("Expand {noun}")
        };
        items.push(view! { ActionItem(label = label, action = action(move || model.toggle_fold(FoldKind::Item, address))) }.boxed());
        items.push(separator());
    }
    // These are navigation items for the references of the address.
    let mut leads = false;
    let mapped_target = |target: u64| {
        model
            .view
            .with_untracked(|v| v.program.regions.iter().any(|r| r.contains(target)))
    };
    let follow_key = app.keymap.label(&commands::FOLLOW_TARGET.id);
    if facts.targets.len() > 1 {
        items.push(view! {
            MenuItem(shortcut = follow_key, on_select = action(move || model.follow_at(address))) {"Follow target…"}
        }.boxed());
        leads = true;
    } else if let Some(target) = facts.targets.first().copied() {
        let mapped = mapped_target(target);
        let label = if mapped {
            format!("Follow target → 0x{target:x}")
        } else {
            format!("Follow target → 0x{target:x} (unmapped)")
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
                })) {"Go to function start"}
            }
            .boxed(),
        );
        leads = true;
    }
    if facts.incoming + facts.outgoing > 0 {
        let label = format!(
            "Show references… ({} in, {} out)",
            facts.incoming, facts.outgoing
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
            view! { CommandItem(model = model, id = &commands::SHOW_DECOMPILER.id, label = "Decompile") }
                .boxed(),
        );
        leads = true;
    }
    if leads {
        items.push(separator());
    }
    let copy_address = clipboard.clone();
    items.push(view! { ActionItem(label = "Copy address", action = action(move || copy(&copy_address, format!("0x{address:x}")))) }.boxed());
    for entry in [
        facts.copy_bytes.map(|(l, v)| (l.to_owned(), v)),
        facts.copy_rows.clone(),
    ]
    .into_iter()
    .flatten()
    {
        let (label, value) = entry;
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
        ("Rename…", &commands::EDIT_NAME.id),
        ("Edit comment…", &commands::EDIT_COMMENT.id),
    ] {
        let label = format!("{label}{suffix}");
        items.push(
            view! { CommandItem(model = model, id = id, label = label, disabled = !ready) }.boxed(),
        );
    }
    items.push(separator());
    // The disassemble labels refer to the selection when the menu covers a range.
    let selected = facts.range;
    if facts.source {
        let label = if selected {
            "Disassemble selection"
        } else {
            "Disassemble"
        };
        items.push(view! { CommandItem(model = model, id = &commands::DISASSEMBLE.id, label = format!("{label}{suffix}"), disabled = !ready) }.boxed());
        if facts.modes {
            items.push(view! { CommandItem(model = model, id = &commands::DISASSEMBLE_ARM.id, label = "Disassemble as ARM", disabled = !ready) }.boxed());
            items.push(view! { CommandItem(model = model, id = &commands::DISASSEMBLE_THUMB.id, label = "Disassemble as Thumb", disabled = !ready) }.boxed());
        }
    }
    if !facts.starts_here {
        items.push(view! { CommandItem(model = model, id = &commands::CREATE_FUNCTION.id, label = format!("Create function{suffix}"), disabled = !ready) }.boxed());
    }
    if facts.defined {
        let label = if selected {
            "Undefine selection"
        } else {
            "Undefine"
        };
        items.push(view! { CommandItem(model = model, id = &commands::UNDEFINE.id, label = format!("{label}{suffix}"), disabled = !ready) }.boxed());
    }
    if facts.overridden {
        items.push(view! { CommandItem(model = model, id = &commands::RESTORE_CLASSIFICATION.id, label = format!("Restore automatic analysis{suffix}"), disabled = !ready) }.boxed());
    }
    let here_defines = StoredValue::new_local(here.clone());
    let define_label = if ready {
        "Define data"
    } else {
        "Define data (annotations unavailable)"
    };
    items.push(view! {
        MenuSub {
            MenuSubTrigger {{define_label}}
            MenuSubContent {
                {move || defines(model, ready, here_defines.get_value())}
                MenuSeparator()
                CommandItem(model = model, id = &commands::DEFINE_ARRAY.id, label = "Array…", disabled = !ready)
                CommandItem(model = model, id = &commands::DEFINE_DATA.id, label = "Change type…", disabled = !ready)
            }
        }
    }.boxed());
    // The Function submenu appears when the cursor is in a function or can be decoded again.
    if facts.function_start.is_some() || facts.retry {
        items.push(separator());
        let (function, retry) = (facts.function_start.is_some(), facts.retry);
        items.push(view! {
            MenuSub {
                MenuSubTrigger {"Function"}
                MenuSubContent {{move || function_items(model, address, function, retry, ready)}}
            }
        }.boxed());
    }
    if let Some(target) = facts.field.clone() {
        items.push(separator());
        for (label, part) in [
            ("Rename field…", Part::Name),
            ("Field comment…", Part::Comment),
        ] {
            let target = target.clone();
            items.push(
                view! {
                    ActionItem(label = label, disabled = !ready, action = action(move || {
                        crate::forms::field::edit(model.context(), target.clone(), part)
                    }))
                }
                .boxed(),
            );
        }
        let owner = target.owner;
        items.push(
            view! {
                ActionItem(label = "Edit type…", action = action(move || {
                    crate::windows::types::open(model.context(), Some(owner))
                }))
            }
            .boxed(),
        );
    }
    items.boxed()
}

//
// MARK: Submenus
//

/// Returns the items of the Define data submenu, which apply a data type to the selection.
fn defines(model: ProgramModel, ready: bool, here: Option<WindowHandle>) -> Vec<AnyView> {
    let scalars = [
        ("Byte (u8)", DataType::Scalar(Scalar::Unsigned(1))),
        ("Word (u16)", DataType::Scalar(Scalar::Unsigned(2))),
        ("Dword (u32)", DataType::Scalar(Scalar::Unsigned(4))),
        ("Qword (u64)", DataType::Scalar(Scalar::Unsigned(8))),
        ("Pointer", DataType::Scalar(Scalar::Pointer)),
    ];
    let strings = [
        ("UTF-8 string", Encoding::Utf8),
        ("UTF-16 string", Encoding::Utf16),
        ("UTF-32 string", Encoding::Utf32),
    ];
    let define = move |label: &'static str, kind: DataType, here: Option<WindowHandle>| {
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
    items.push(view! { CommandItem(model = model, id = &commands::DEFINE_STRING.id, label = "String", disabled = !ready) }.boxed());
    items.extend(
        strings
            .into_iter()
            .map(|(label, encoding)| define(label, DataType::String(encoding), here.clone())),
    );
    items
}

/// Returns the Function submenu for the function at the cursor. The submenu includes decoding it
/// again.
fn function_items(
    model: ProgramModel,
    address: u64,
    function: bool,
    retry: bool,
    ready: bool,
) -> Vec<AnyView> {
    let suffix = if ready {
        ""
    } else {
        " (annotations unavailable)"
    };
    let mut items: Vec<AnyView> = Vec::new();
    if function {
        for (label, id) in [
            ("Edit function…", &commands::EDIT_FUNCTION.id),
            (
                "Edit function comment…",
                &commands::EDIT_FUNCTION_COMMENT.id,
            ),
        ] {
            items.push(view! { CommandItem(model = model, id = id, label = format!("{label}{suffix}"), disabled = !ready) }.boxed());
        }
    }
    if retry {
        items.push(
            view! {
                ActionItem(label = "Retry function decoding", action = action(move || {
                    crate::analysis::decode::retry_decoding(&model.program_untracked(), address)
                }))
            }
            .boxed(),
        );
    }
    if function {
        items.push(view! { MenuSeparator() }.boxed());
        items.push(view! { CommandItem(model = model, id = &commands::DELETE_FUNCTION.id, label = format!("Delete function{suffix}"), disabled = !ready, destructive = true) }.boxed());
    }
    items
}
