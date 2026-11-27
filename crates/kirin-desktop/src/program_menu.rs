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
    let data = program.data.iter().find(|data| data.address == address);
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
    let byte_view = view.clone();
    menu = menu.item(
        PopupMenuItem::new("Inspect bytes").on_click(move |_, window, cx| {
            let _ = byte_view.update(cx, |panel, cx| panel.inspect_bytes(address, window, cx));
        }),
    );
    let reference_view = view.clone();
    menu = menu.item(
        PopupMenuItem::new(format!(
            "References ({} incoming, {} outgoing)",
            context.references.incoming(address).len(),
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
    for (label, property) in [
        ("Rename…", Property::Name),
        ("Edit comment…", Property::Comment),
    ] {
        let context = context.clone();
        menu = menu.item(
            PopupMenuItem::new(if ready {
                label.to_owned()
            } else {
                format!("{label} (annotations unavailable)")
            })
            .disabled(!ready)
            .on_click(move |_, window, cx| {
                knowledge_ui::open_editor(context.clone(), property, window, cx)
            }),
        );
    }
    if let Some(start) = function_start {
        let mut function_context = context.clone();
        function_context.selection = kirin_domain::Selection::Object(program.location(start));
        menu = menu.item(
            PopupMenuItem::new(if ready {
                "Edit function comment…"
            } else {
                "Edit function comment… (annotations unavailable)"
            })
            .disabled(!ready)
            .on_click(move |_, window, cx| {
                knowledge_ui::open_editor(
                    function_context.clone(),
                    Property::FunctionComment,
                    window,
                    cx,
                )
            }),
        );
    }
    let retry_reason = view
        .upgrade()
        .map(|panel| panel.read(cx).retry_decode_target(address, cx).err())
        .unwrap_or(Some("Source view closed"));
    let retry_view = view.clone();
    menu = menu.item(
        PopupMenuItem::new(retry_reason.map_or_else(
            || "Retry function decoding".to_owned(),
            |reason| format!("Retry function decoding ({reason})"),
        ))
        .disabled(retry_reason.is_some())
        .on_click(move |_, window, cx| {
            let _ = retry_view.update(cx, |panel, cx| panel.retry_decoding(address, window, cx));
        }),
    );
    let source = view
        .upgrade()
        .and_then(|view| view.read(cx).source().cloned());
    menu = menu.separator();
    for (label, kind) in [
        (
            "Disassemble range…",
            Some(kirin_application::knowledge::Classification::Code),
        ),
        (
            "Undefine range…",
            Some(kirin_application::knowledge::Classification::Undefined),
        ),
        ("Restore automatic classification…", None),
    ] {
        let context = context.clone();
        let source = source.clone();
        let unavailable = !ready
            || (kind == Some(kirin_application::knowledge::Classification::Code)
                && source.is_none());
        menu = menu.item(PopupMenuItem::new(label).disabled(unavailable).on_click(
            move |_, window, cx| {
                crate::classification_form::open(context.clone(), kind, source.clone(), window, cx);
            },
        ));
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
            for (label, kind) in [
                ("Byte (u8)", DataType::Scalar(Scalar::Unsigned(1))),
                ("Word (u16)", DataType::Scalar(Scalar::Unsigned(2))),
                ("Dword (u32)", DataType::Scalar(Scalar::Unsigned(4))),
                ("Qword (u64)", DataType::Scalar(Scalar::Unsigned(8))),
                ("Pointer", DataType::Scalar(Scalar::Pointer)),
                ("String", DataType::String(Encoding::Ascii)),
                ("UTF-16 string", DataType::String(Encoding::Utf16)),
            ] {
                let context = define_context.clone();
                menu = menu.item(PopupMenuItem::new(label).disabled(!ready).on_click(
                    move |_, window, cx| {
                        crate::classification_form::define(context.clone(), kind, window, cx);
                    },
                ));
            }
            let context = define_context.clone();
            menu.separator()
                .item(PopupMenuItem::new("Other type…").disabled(!ready).on_click(
                    move |_, window, cx| {
                        crate::classification_form::open(
                            context.clone(),
                            Some(kirin_application::knowledge::Classification::Data(
                                DataType::Scalar(Scalar::Unsigned(4)),
                            )),
                            None,
                            window,
                            cx,
                        );
                    },
                ))
        },
    )
}
