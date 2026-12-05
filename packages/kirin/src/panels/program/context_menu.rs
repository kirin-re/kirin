//! Context menu for the program listing, anchored to the clicked address.

use crate::{panels::program::ProgramPanel, project::knowledge};
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    *,
};
use kirin_app::knowledge::Property;

/// Builds the context menu for the item at `address`.
pub fn build(
    view: &WeakEntity<ProgramPanel>,
    address: u64,
    mut menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Ok(Some(context)) = view.update(cx, |panel, cx| {
        if !panel
            .view
            .program
            .regions
            .iter()
            .any(|region| region.contains(address))
        {
            return None;
        }
        window.focus(&panel.focus, cx);
        Some(panel.context_at(address, cx))
    }) else {
        return menu
            .item(PopupMenuItem::new("Unmapped address").disabled(true))
            .item(
                PopupMenuItem::new("Copy address").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(format!("0x{address:x}")));
                }),
            );
    };
    let program = &context.program;
    let knowledge = crate::project::knowledge::snapshot(&program.image, cx);
    let instruction = program
        .instructions
        .iter()
        .find(|instruction| instruction.address == address);
    let data = program.data_at(address);
    let targets = context.references.targets(program, address);
    let target = (targets.len() == 1).then(|| targets[0].target);
    let function_start = program.function_at(address).map(|function| function.start);
    let length = instruction
        .map(|instruction| instruction.bytes.len() as u64)
        .or_else(|| data.map(|data| data.bytes.len() as u64))
        .unwrap_or_else(|| {
            program
                .regions
                .iter()
                .find(|region| region.contains(address))
                .and_then(|region| region.end())
                .map_or(0, |end| (end - address).min(16))
        });
    let length = context.selection.byte_len().unwrap_or(length);
    let byte_selection = if context.selection.is_range() {
        context.selection.clone()
    } else {
        kirin_core::Selection::Range {
            start: program.location(address),
            length,
        }
    };
    let bytes = kirin_app::program_view::copy::selected_bytes(program, &byte_selection);
    let byte_text = bytes.map(|bytes| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    });
    let text = instruction
        .map(|instruction| {
            format!(
                "{} {}",
                instruction.mnemonic,
                kirin_app::symbols::operands(
                    program,
                    knowledge.as_deref(),
                    instruction.address,
                    &instruction.operands,
                    instruction.target
                )
            )
            .trim_end()
            .to_owned()
        })
        .or_else(|| data.map(|data| format!("{}: {}", data.label, data.display)));
    let is_range = context.selection.is_range();
    let text = if is_range {
        view.update(cx, |panel, _| {
            kirin_app::program_view::copy::selected_rows(
                program,
                &panel.view.listing,
                &context.selection,
                knowledge.as_deref(),
            )
        })
        .ok()
        .flatten()
    } else {
        text
    };
    let text_label = if is_range {
        if text.is_some() {
            "Copy selected rows"
        } else {
            "Copy selected rows (selection exceeds copy limit)"
        }
    } else if instruction.is_some() {
        "Copy instruction"
    } else if text.is_some() {
        "Copy data"
    } else {
        ""
    };
    let padding = view
        .update(cx, |panel, _| panel.view.listing.padding_at(address))
        .ok()
        .flatten();
    if let Some((range, expanded)) = padding {
        let view = view.clone();
        let size = kirin_app::program_view::linear::size_text(range.end - range.start);
        menu = menu
            .item(
                PopupMenuItem::new(if expanded {
                    format!("Collapse padding ({size})")
                } else {
                    format!("Expand padding ({size})")
                })
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |panel, cx| panel.toggle_padding(address, cx));
                }),
            )
            .separator();
    }
    let array = view
        .update(cx, |panel, _| panel.view.listing.array_at(address))
        .ok()
        .flatten();
    if let Some((range, expanded)) = array {
        let view = view.clone();

        // A single record is a structure or union. Several elements of any type form an array.
        let noun = program
            .data
            .iter()
            .find(|data| data.address == range.start)
            .and_then(|data| match data.kind {
                kirin_core::data::DataType::Typed { id, count: 1 } => {
                    program.types.get(id).map(|def| match def.kind {
                        kirin_core::types::TypeKind::Union { .. } => "union",
                        _ => "structure",
                    })
                }
                _ => None,
            })
            .unwrap_or("array");
        menu = menu
            .item(
                PopupMenuItem::new(if expanded {
                    format!("Collapse {noun}")
                } else {
                    format!("Expand {noun}")
                })
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |panel, cx| panel.toggle_array(address, cx));
                }),
            )
            .separator();
    }

    // Navigation items. Each item carries its command so the menu shows its shortcut.
    let command = |id: &str| crate::keybindings::command_action(id);
    let mapped = |target: u64| program.regions.iter().any(|region| region.contains(target));
    let mut leads = false;

    if targets.len() > 1 {
        let view = view.clone();
        menu = menu.item(
            PopupMenuItem::new("Follow target…")
                .action(command("kirin.follow-target"))
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |panel, cx| panel.follow_at(address, window, cx));
                }),
        );
        leads = true;
    } else if let Some(target) = target {
        let view = view.clone();
        let label = if mapped(target) {
            format!("Follow target → 0x{target:x}")
        } else {
            format!("Follow target → 0x{target:x} (unmapped)")
        };
        menu = menu.item(
            PopupMenuItem::new(label)
                .action(command("kirin.follow-target"))
                .disabled(!mapped(target))
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |panel, cx| {
                        panel.navigate(target, cx);
                        window.focus(&panel.focus, cx);
                    });
                }),
        );
        leads = true;
    }
    if let Some(start) = function_start.filter(|start| *start != address) {
        let view = view.clone();
        menu = menu.item(
            PopupMenuItem::new("Go to function start")
                .action(command("kirin.function-start"))
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |panel, cx| {
                        panel.navigate(start, cx);
                        window.focus(&panel.focus, cx);
                    });
                }),
        );
        leads = true;
    }
    let incoming = context
        .references
        .incoming_item(&context.program, address)
        .len();
    let outgoing = context.references.outgoing(address).len();

    if incoming + outgoing > 0 {
        let reference_view = view.clone();
        menu = menu.item(
            PopupMenuItem::new(format!("Show references… ({incoming} in, {outgoing} out)"))
                .action(command("kirin.references"))
                .on_click(move |_, window, cx| {
                    let _ = reference_view
                        .update(cx, |panel, cx| panel.show_references(address, window, cx));
                }),
        );
        leads = true;
    }
    if function_start.is_some() {
        // The decompiler shows the function at the cursor, and the right-click placed
        // the cursor here.
        menu = menu.item(PopupMenuItem::new("Decompile").action(command("kirin.show-decompiler")));
        leads = true;
    }
    if leads {
        menu = menu.separator();
    }
    let bytes_label = if byte_text.is_some() {
        if context.selection.is_range() {
            "Copy selected bytes"
        } else {
            "Copy bytes"
        }
    } else if length > 65536 {
        "Copy bytes (selection exceeds 64 KiB)"
    } else {
        ""
    };

    for (label, value) in [
        ("Copy address", Some(format!("0x{address:x}"))),
        (bytes_label, byte_text),
        (text_label, text),
    ] {
        if label.is_empty() {
            continue;
        }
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
    menu = menu.separator();
    let ready = knowledge::ready(&program.image, cx);

    for (label, property, command) in [
        ("Rename…", Property::Name, "kirin.edit-name"),
        ("Edit comment…", Property::Comment, "kirin.edit-comment"),
    ] {
        let context = context.clone();
        menu = menu.item(
            PopupMenuItem::new(if ready {
                label.to_owned()
            } else {
                format!("{label} (annotations unavailable)")
            })
            .action(crate::keybindings::command_action(command))
            .disabled(!ready)
            .on_click(move |_, window, cx| {
                knowledge::open_editor(context.clone(), property, window, cx)
            }),
        );
    }
    let source = view
        .upgrade()
        .and_then(|view| view.read(cx).source().cloned());
    let command = |id: &str| crate::keybindings::command_action(id);
    let suffix = if ready {
        ""
    } else {
        " (annotations unavailable)"
    };
    let starts_here =
        function_start == Some(kirin_app::program_view::cursor::item_span(program, address).start);
    // Classification acts on the selection, or the item under the cursor.
    menu = menu.separator();
    let targets = crate::forms::classification::target_ranges(&context, None).unwrap_or_default();
    let defined = targets.iter().any(|range| {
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
    let overridden = crate::forms::classification::has_override(&context, &targets, cx);
    let selected = context.selection.is_range();
    use kirin_app::knowledge::Classification;

    // Raw ARM images offer the starting ISA mode for analysis after the Disassemble items.
    let modes = program
        .raw_image
        .as_ref()
        .is_some_and(|raw| raw.isa.is_some())
        && !selected;
    let mode_context = context.clone();

    // List only the items that apply here:
    // - Disassemble needs the source file.
    // - Undefine needs something defined in the targets.
    // - Restore needs a manual classification to remove.
    for (label, kind, id, applies) in [
        (
            if selected {
                "Disassemble selection"
            } else {
                "Disassemble"
            },
            Some(Classification::Code),
            "kirin.disassemble",
            source.is_some(),
        ),
        (
            if selected {
                "Undefine selection"
            } else {
                "Undefine"
            },
            Some(Classification::Undefined),
            "kirin.undefine",
            defined,
        ),
        (
            "Restore automatic analysis",
            None,
            "kirin.restore-classification",
            overridden,
        ),
    ] {
        if applies {
            let context = context.clone();
            let source = source.clone();
            menu = menu.item(
                PopupMenuItem::new(format!("{label}{suffix}"))
                    .action(command(id))
                    .disabled(!ready)
                    .on_click(move |_, window, cx| {
                        crate::forms::classification::apply_to_selection(
                            context.clone(),
                            kind,
                            source.clone(),
                            window,
                            cx,
                        );
                    }),
            );
        }
        if id == "kirin.disassemble" {
            if modes && source.is_some() {
                menu = seed_modes(menu, &mode_context, !ready);
            }
            if !starts_here {
                let (create, source) = (context.clone(), source.clone());
                menu = menu.item(
                    PopupMenuItem::new(format!("Create function{suffix}"))
                        .action(command("kirin.create-function"))
                        .disabled(!ready)
                        .on_click(move |_, window, cx| {
                            crate::forms::function::create(
                                create.clone(),
                                source.clone(),
                                window,
                                cx,
                            )
                        }),
                );
            }
        }
    }
    let define_context = context.clone();
    let menu = menu.submenu(
        if ready {
            "Define data"
        } else {
            "Define data (annotations unavailable)"
        },
        window,
        cx,
        move |mut menu, _, _| {
            use kirin_core::data::{DataType, Encoding, Scalar};

            for (label, kind, command) in [
                ("Byte (u8)", DataType::Scalar(Scalar::Unsigned(1)), None),
                ("Word (u16)", DataType::Scalar(Scalar::Unsigned(2)), None),
                ("Dword (u32)", DataType::Scalar(Scalar::Unsigned(4)), None),
                ("Qword (u64)", DataType::Scalar(Scalar::Unsigned(8)), None),
                ("Pointer", DataType::Scalar(Scalar::Pointer), None),
                (
                    "String",
                    DataType::String(Encoding::Ascii),
                    Some("kirin.define-string"),
                ),
                ("UTF-8 string", DataType::String(Encoding::Utf8), None),
                ("UTF-16 string", DataType::String(Encoding::Utf16), None),
                ("UTF-32 string", DataType::String(Encoding::Utf32), None),
            ] {
                let context = define_context.clone();
                let mut item = PopupMenuItem::new(label);

                if let Some(command) = command {
                    item = item.action(crate::keybindings::command_action(command));
                }
                menu = menu.item(item.disabled(!ready).on_click(move |_, window, cx| {
                    crate::forms::classification::define(context.clone(), kind, window, cx);
                }));
            }
            let array_context = define_context.clone();
            let context = define_context.clone();
            menu.separator()
                .item(
                    PopupMenuItem::new("Array…")
                        .action(crate::keybindings::command_action("kirin.define-array"))
                        .disabled(!ready)
                        .on_click(move |_, window, cx| {
                            let context = array_context.clone();
                            let initial = kirin_app::classification::suggested_array(
                                &context.program,
                                context.address(),
                                context.selection.byte_len(),
                            );
                            crate::forms::classification::open_type(
                                context,
                                Some(initial),
                                window,
                                cx,
                            );
                        }),
                )
                .item(
                    PopupMenuItem::new("Change type…")
                        .action(crate::keybindings::command_action("kirin.define-data"))
                        .disabled(!ready)
                        .on_click(move |_, window, cx| {
                            crate::forms::classification::open_type(
                                context.clone(),
                                None,
                                window,
                                cx,
                            );
                        }),
                )
        },
    );
    function_menu(
        view,
        address,
        function_start,
        &context,
        ready,
        menu,
        window,
        cx,
    )
}

/// Appends the Function submenu for the function at the cursor.
///
/// The submenu also offers decoding the function again. It is omitted outside functions,
/// unless decoding can be retried at `address`.
#[allow(clippy::too_many_arguments)]
fn function_menu(
    view: &WeakEntity<ProgramPanel>,
    address: u64,
    function_start: Option<u64>,
    context: &kirin_app::context::ProgramContext,
    ready: bool,
    menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let source = view
        .upgrade()
        .and_then(|view| view.read(cx).source().cloned());
    let retry = view
        .upgrade()
        .is_some_and(|panel| panel.read(cx).retry_decode_target(address, cx).is_ok());
    if function_start.is_none() && !retry {
        return menu;
    }
    let program = &context.program;
    let function_context = function_start.map(|start| {
        let mut function_context = context.clone();
        function_context.selection = kirin_core::Selection::Object(program.location(start));
        function_context
    });
    let (context, view) = (context.clone(), view.clone());
    menu.separator()
        .submenu("Function", window, cx, move |mut menu, _, _| {
            let suffix = if ready {
                ""
            } else {
                " (annotations unavailable)"
            };
            let command = |id: &str| crate::keybindings::command_action(id);

            if let (Some(function_context), Some(start)) =
                (function_context.clone(), function_start)
            {
                let (edit, signature) = (context.clone(), context.clone());
                let edit_source = source.clone();
                menu = menu
                    .item(
                        PopupMenuItem::new(format!("Edit function…{suffix}"))
                            .action(command("kirin.edit-function"))
                            .disabled(!ready)
                            .on_click(move |_, window, cx| {
                                crate::forms::function::open_edit(
                                    edit.clone(),
                                    edit_source.clone(),
                                    window,
                                    cx,
                                )
                            }),
                    )
                    .item(
                        PopupMenuItem::new(format!("Edit signature…{suffix}"))
                            .action(command("kirin.edit-signature"))
                            .disabled(!ready)
                            .on_click(move |_, window, cx| {
                                crate::forms::signature::edit_function(
                                    signature.clone(),
                                    start,
                                    None,
                                    window,
                                    cx,
                                )
                            }),
                    )
                    .item(
                        PopupMenuItem::new(format!("Edit function comment…{suffix}"))
                            .action(command("kirin.edit-function-comment"))
                            .disabled(!ready)
                            .on_click(move |_, window, cx| {
                                knowledge::open_editor(
                                    function_context.clone(),
                                    Property::FunctionComment,
                                    window,
                                    cx,
                                )
                            }),
                    );
            }
            if retry {
                let retry_view = view.clone();
                menu = menu.item(PopupMenuItem::new("Retry function decoding").on_click(
                    move |_, window, cx| {
                        let _ = retry_view
                            .update(cx, |panel, cx| panel.retry_decoding(address, window, cx));
                    },
                ));
            }
            if function_start.is_some() {
                let delete = context.clone();
                menu = menu.separator().item(
                    PopupMenuItem::new(format!("Delete function{suffix}"))
                        .action(command("kirin.delete-function"))
                        .danger()
                        .disabled(!ready)
                        .on_click(move |_, window, cx| {
                            crate::forms::function::delete(delete.clone(), window, cx)
                        }),
                );
            }
            menu
        })
}

/// Appends the rename and comment items for a field row of a typed item.
pub fn field_items(
    view: &WeakEntity<ProgramPanel>,
    address: u64,
    path: Option<&str>,
    menu: PopupMenu,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(path) = path else {
        return menu;
    };
    let Ok(context) = view.update(cx, |panel, cx| panel.context_at(address, cx)) else {
        return menu;
    };
    let Some(document) = knowledge::snapshot(&context.program.image, cx) else {
        return menu;
    };
    let Some(target) = kirin_app::types::field_by_path(
        &context.program,
        &document.types(&context.program),
        address,
        path,
    ) else {
        return menu;
    };
    let ready = knowledge::ready(&context.program.image, cx);
    let mut menu = menu.separator();

    for (label, part) in [
        ("Rename field…", crate::forms::field::Part::Name),
        ("Field comment…", crate::forms::field::Part::Comment),
    ] {
        let (context, target) = (context.clone(), target.clone());
        menu = menu.item(PopupMenuItem::new(label).disabled(!ready).on_click(
            move |_, window, cx| {
                crate::forms::field::edit(context.clone(), target.clone(), part, window, cx)
            },
        ));
    }
    let owner = target.owner;
    menu.item(
        PopupMenuItem::new("Edit type…").on_click(move |_, _, cx| {
            crate::windows::types::open(context.clone(), Some(owner), cx)
        }),
    )
}

/// Appends "Disassemble as ARM" and "Disassemble as Thumb", which seed analysis in that mode.
fn seed_modes(
    mut menu: PopupMenu,
    context: &kirin_app::context::ProgramContext,
    disabled: bool,
) -> PopupMenu {
    for (label, isa, command) in [
        ("Disassemble as ARM", "arm", "kirin.disassemble-arm"),
        ("Disassemble as Thumb", "thumb", "kirin.disassemble-thumb"),
    ] {
        let context = context.clone();
        menu = menu.item(
            PopupMenuItem::new(label)
                .action(crate::keybindings::command_action(command))
                .disabled(disabled)
                .on_click(move |_, window, cx| {
                    let image = context.program.image.clone();

                    if let Some(document) = crate::project::knowledge::snapshot(&image, cx) {
                        crate::forms::classification::seed(
                            context.clone(),
                            document,
                            Some(isa.into()),
                            window,
                            cx,
                        );
                    }
                }),
        );
    }
    menu
}
