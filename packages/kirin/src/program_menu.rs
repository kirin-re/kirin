//! Context actions capture the clicked view and address, never the later active selection.
use crate::{knowledge_ui, program_panel::ProgramPanel};
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    *,
};
use kirin_application::knowledge::Property;

pub fn build(
    view: &WeakEntity<ProgramPanel>,
    address: u64,
    mut menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Ok(Some((context, back, forward))) = view.update(cx, |panel, cx| {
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
        let context = panel.context_at(address, cx);
        Some((
            context,
            panel.view.navigation.can_go_back(),
            panel.view.navigation.can_go_forward(),
        ))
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
    let knowledge = crate::knowledge_ui::snapshot(&program.image, cx);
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
        kirin_domain::Selection::Range {
            start: program.location(address),
            length,
        }
    };
    let bytes = kirin_application::listing_copy::selected_bytes(program, &byte_selection);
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
                kirin_application::symbols::operands(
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
            kirin_application::listing_copy::selected_rows(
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
            "Copy selected listing rows"
        } else {
            "Copy listing (selection exceeds copy limit)"
        }
    } else {
        "Copy instruction or data text"
    };
    let padding = view
        .update(cx, |panel, _| panel.view.listing.padding_at(address))
        .ok()
        .flatten();
    if let Some((range, expanded)) = padding {
        let view = view.clone();
        let size = kirin_application::linear::size_text(range.end - range.start);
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
        // One record is a structure (or union); several of anything an array.
        let noun = program
            .data
            .iter()
            .find(|data| data.address == range.start)
            .and_then(|data| match data.kind {
                kirin_domain::data::DataType::Typed { id, count: 1 } => {
                    program.types.get(id).map(|def| match def.kind {
                        kirin_domain::types::TypeKind::Union { .. } => "union",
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
    if targets.len() > 1 {
        let view = view.clone();
        menu = menu.item(
            PopupMenuItem::new("Follow target…").on_click(move |_, window, cx| {
                let _ = view.update(cx, |panel, cx| panel.follow_at(address, window, cx));
            }),
        );
    }
    for (label, destination) in [
        (
            target.map_or_else(
                || "Follow target (no direct target)".into(),
                |target| {
                    if program.regions.iter().any(|region| region.contains(target)) {
                        format!("Follow target → 0x{target:x}")
                    } else {
                        format!("Follow target → 0x{target:x} (unmapped)")
                    }
                },
            ),
            target.filter(|target| {
                program
                    .regions
                    .iter()
                    .any(|region| region.contains(*target))
            }),
        ),
        (
            "Go to function start".into(),
            function_start.filter(|start| *start != address),
        ),
    ] {
        if targets.len() > 1 && label.starts_with("Follow target") {
            continue;
        }
        let view = view.clone();
        menu = menu.item(
            PopupMenuItem::new(label)
                .disabled(destination.is_none())
                .on_click(move |_, window, cx| {
                    if let Some(destination) = destination {
                        let _ = view.update(cx, |panel, cx| {
                            panel.navigate(destination, cx);
                            window.focus(&panel.focus, cx);
                        });
                    }
                }),
        );
    }
    let reference_view = view.clone();
    menu = menu.item(
        PopupMenuItem::new(format!(
            "References ({} incoming, {} outgoing)",
            context
                .references
                .incoming_item(&context.program, address)
                .len(),
            context.references.outgoing(address).len()
        ))
        .on_click(move |_, window, cx| {
            let _ =
                reference_view.update(cx, |panel, cx| panel.show_references(address, window, cx));
        }),
    );
    menu = menu.separator();
    for (label, backward, enabled) in [("Back", true, back), ("Forward", false, forward)] {
        let view = view.clone();
        menu = menu.item(PopupMenuItem::new(label).disabled(!enabled).on_click(
            move |_, window, cx| {
                let _ = view.update(cx, |panel, cx| {
                    panel.history(backward, cx);
                    window.focus(&panel.focus, cx);
                });
            },
        ));
    }
    menu = menu.separator();
    let bytes_label = if byte_text.is_some() {
        if context.selection.is_range() {
            "Copy selected bytes"
        } else {
            "Copy bytes"
        }
    } else if length > 65536 {
        "Copy bytes (selection exceeds 64 KiB)"
    } else {
        "Copy bytes (unavailable)"
    };
    for (label, value) in [
        ("Copy address", Some(format!("0x{address:x}"))),
        (bytes_label, byte_text),
        (text_label, text),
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
    menu = menu.separator();
    let ready = knowledge_ui::ready(&program.image, cx);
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
            .action(Box::new(crate::commands::InvokeCommand {
                id: command.into(),
            }))
            .disabled(!ready)
            .on_click(move |_, window, cx| {
                knowledge_ui::open_editor(context.clone(), property, window, cx)
            }),
        );
    }
    // What concerns the function: its comment and extent, creating or
    // deleting it, and decoding it again.
    {
        let source = view
            .upgrade()
            .and_then(|view| view.read(cx).source().cloned());
        let starts_here =
            function_start == Some(kirin_application::cursor::item_span(program, address).start);
        let retry_reason = view
            .upgrade()
            .map(|panel| panel.read(cx).retry_decode_target(address, cx).err())
            .unwrap_or(Some("Source view closed"));
        let function_context = function_start.map(|start| {
            let mut function_context = context.clone();
            function_context.selection = kirin_domain::Selection::Object(program.location(start));
            function_context
        });
        let (context, view) = (context.clone(), view.clone());
        menu = menu.submenu("Function", window, cx, move |mut menu, _, _| {
            let suffix = if ready {
                ""
            } else {
                " (annotations unavailable)"
            };
            let command = |id: &str| Box::new(crate::commands::InvokeCommand { id: id.into() });
            if let Some(function_context) = function_context.clone() {
                let (edit, delete) = (context.clone(), context.clone());
                let edit_source = source.clone();
                menu = menu
                    .item(
                        PopupMenuItem::new(format!("Edit function comment…{suffix}"))
                            .disabled(!ready)
                            .on_click(move |_, window, cx| {
                                knowledge_ui::open_editor(
                                    function_context.clone(),
                                    Property::FunctionComment,
                                    window,
                                    cx,
                                )
                            }),
                    )
                    .item(
                        PopupMenuItem::new(format!("Edit function…{suffix}"))
                            .action(command("kirin.edit-function"))
                            .disabled(!ready)
                            .on_click(move |_, window, cx| {
                                crate::function_ui::open_edit(
                                    edit.clone(),
                                    edit_source.clone(),
                                    window,
                                    cx,
                                )
                            }),
                    )
                    .item(
                        PopupMenuItem::new(format!("Delete function{suffix}"))
                            .disabled(!ready)
                            .on_click(move |_, window, cx| {
                                crate::function_ui::delete(delete.clone(), window, cx)
                            }),
                    );
            }
            if !starts_here {
                let (create, source) = (context.clone(), source.clone());
                menu = menu.item(
                    PopupMenuItem::new(format!("Create function here{suffix}"))
                        .action(command("kirin.create-function"))
                        .disabled(!ready)
                        .on_click(move |_, window, cx| {
                            crate::function_ui::create(create.clone(), source.clone(), window, cx)
                        }),
                );
            }
            let retry_view = view.clone();
            menu.item(
                // Unavailable is plain enough: greyed out, without a reason.
                PopupMenuItem::new("Retry function decoding")
                    .disabled(retry_reason.is_some())
                    .on_click(move |_, window, cx| {
                        let _ = retry_view
                            .update(cx, |panel, cx| panel.retry_decoding(address, window, cx));
                    }),
            )
        });
    }
    let source = view
        .upgrade()
        .and_then(|view| view.read(cx).source().cloned());
    // Classification acts on the selection, or the item under the cursor.
    menu = menu.separator();
    let targets = crate::classification_form::target_ranges(&context, None).unwrap_or_default();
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
    let overridden = crate::classification_form::has_override(&context, &targets, cx);
    let selected = context.selection.is_range();
    use kirin_application::knowledge::Classification;
    // ARM raw images choose the mode analysis starts in, after Disassemble.
    let modes = program
        .raw_image
        .as_ref()
        .is_some_and(|raw| raw.isa.is_some())
        && !selected;
    let mode_context = context.clone();
    let unreadable = source.is_none();
    for (label, kind, command, unavailable) in [
        (
            if selected {
                "Disassemble selection"
            } else {
                "Disassemble"
            },
            Some(Classification::Code),
            "kirin.disassemble",
            source.is_none(),
        ),
        (
            if selected {
                "Undefine selection"
            } else {
                "Undefine"
            },
            Some(Classification::Undefined),
            "kirin.undefine",
            !defined,
        ),
        (
            "Restore automatic analysis",
            None,
            "kirin.restore-classification",
            !overridden,
        ),
    ] {
        let context = context.clone();
        let source = source.clone();
        menu = menu.item(
            PopupMenuItem::new(label)
                .action(Box::new(crate::commands::InvokeCommand {
                    id: command.into(),
                }))
                .disabled(!ready || unavailable)
                .on_click(move |_, window, cx| {
                    crate::classification_form::apply_to_selection(
                        context.clone(),
                        kind,
                        source.clone(),
                        window,
                        cx,
                    );
                }),
        );
        if modes && command == "kirin.disassemble" {
            menu = seed_modes(menu, &mode_context, !ready || unreadable);
        }
    }
    let define_context = context.clone();
    menu.submenu(
        if ready {
            "Define data"
        } else {
            "Define data (annotations unavailable)"
        },
        window,
        cx,
        move |mut menu, _, _| {
            use kirin_domain::data::{DataType, Encoding, Scalar};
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
                    item = item.action(Box::new(crate::commands::InvokeCommand {
                        id: command.into(),
                    }));
                }
                menu = menu.item(item.disabled(!ready).on_click(move |_, window, cx| {
                    crate::classification_form::define(context.clone(), kind, window, cx);
                }));
            }
            let array_context = define_context.clone();
            let context = define_context.clone();
            menu.separator()
                .item(
                    PopupMenuItem::new("Array…")
                        .action(Box::new(crate::commands::InvokeCommand {
                            id: "kirin.define-array".into(),
                        }))
                        .disabled(!ready)
                        .on_click(move |_, window, cx| {
                            let context = array_context.clone();
                            let initial = kirin_application::classification::suggested_array(
                                &context.program,
                                context.address(),
                                context.selection.byte_len(),
                            );
                            crate::classification_form::open_type(
                                context,
                                Some(initial),
                                window,
                                cx,
                            );
                        }),
                )
                .item(
                    PopupMenuItem::new("Set type…")
                        .action(Box::new(crate::commands::InvokeCommand {
                            id: "kirin.define-data".into(),
                        }))
                        .disabled(!ready)
                        .on_click(move |_, window, cx| {
                            crate::classification_form::open_type(
                                context.clone(),
                                None,
                                window,
                                cx,
                            );
                        }),
                )
        },
    )
}

/// Rename and comment for a field row of a typed item.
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
    let Some(document) = knowledge_ui::snapshot(&context.program.image, cx) else {
        return menu;
    };
    let Some(target) = kirin_application::types::field_by_path(
        &context.program,
        &document.types(&context.program),
        address,
        path,
    ) else {
        return menu;
    };
    let ready = knowledge_ui::ready(&context.program.image, cx);
    let mut menu = menu.separator();
    for (label, part) in [
        ("Rename field…", crate::field_ui::Part::Name),
        ("Field comment…", crate::field_ui::Part::Comment),
    ] {
        let (context, target) = (context.clone(), target.clone());
        menu = menu.item(PopupMenuItem::new(label).disabled(!ready).on_click(
            move |_, window, cx| {
                crate::field_ui::edit(context.clone(), target.clone(), part, window, cx)
            },
        ));
    }
    let owner = target.owner;
    menu.item(
        PopupMenuItem::new("Edit type…")
            .on_click(move |_, _, cx| crate::types_ui::open(context.clone(), Some(owner), cx)),
    )
}

/// "Disassemble as ARM" and "as Thumb": a seed in the chosen mode.
fn seed_modes(
    mut menu: PopupMenu,
    context: &kirin_application::context::ProgramContext,
    disabled: bool,
) -> PopupMenu {
    for (label, isa, command) in [
        ("Disassemble as ARM", "arm", "kirin.disassemble-arm"),
        ("Disassemble as Thumb", "thumb", "kirin.disassemble-thumb"),
    ] {
        let context = context.clone();
        menu = menu.item(
            PopupMenuItem::new(label)
                .action(Box::new(crate::commands::InvokeCommand {
                    id: command.into(),
                }))
                .disabled(disabled)
                .on_click(move |_, window, cx| {
                    let image = context.program.image.clone();
                    if let Some(document) = crate::knowledge_ui::snapshot(&image, cx) {
                        crate::classification_form::seed(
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
