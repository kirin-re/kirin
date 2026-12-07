//! The Details tab of the Context panel. It describes what is selected, then what the item is, then
//! the program.

use std::sync::Arc;

use crate::state::App;
use crate::widgets::alerts::{AlertStripProps, Density, Tone};
use crate::widgets::location_menu::LocationMenuItemsProps;
use crate::widgets::{IconProps, icons};
use kirin_app::context::ProgramContext;
use kirin_app::inventory::Symbol;
use kirin_app::knowledge::{Knowledge, Property};
use kirin_core::Selection;
use kirin_core::data::DataType;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::panels::sidebar::actions;
use crate::widgets::assembly::AssemblyProps;

/// Returns a symbol kind's icon and its colour class, as the Inventory shows them.
fn symbol_icon(symbol: Symbol) -> (&'static str, &'static str) {
    match symbol {
        Symbol::Function => (icons::SQUARE_FUNCTION, "kirin-symbol-function"),
        Symbol::Library => (icons::SQUARE_LIBRARY, "kirin-symbol-library"),
        Symbol::Data => (icons::VARIABLE, "kirin-symbol-data"),
        Symbol::String => (icons::QUOTE, "kirin-symbol-string"),
        Symbol::Label => (icons::TAG, "kirin-symbol-label"),
    }
}

/// Shows the details of the selection in `context`, using `knowledge` from the same moment.
#[component]
pub fn Details(
    context: ProgramContext,
    knowledge: Option<Arc<Knowledge>>,
    /// Controls at the end of the address row.
    #[prop(optional)]
    children: Option<Children>,
) -> impl IntoView {
    let app = App::get();
    let here = try_use_window();
    let address = context.address();
    let program = Arc::clone(&context.program);
    let knowledge = knowledge.as_deref();
    let mut parts: Vec<AnyView> = Vec::new();

    // Location
    let selection = match &context.selection {
        Selection::Range { start, length } => Some(format!(
            "0x{:x}..0x{:x}, {length} bytes",
            start.virtual_address,
            start.virtual_address.saturating_add(*length)
        )),
        Selection::Ranges { ranges, .. } => Some(format!(
            "{} ranges, {} bytes",
            ranges.len(),
            context.selection.byte_len().unwrap_or(0)
        )),
        Selection::Object(_) => None,
    };
    let menu_context = context.clone();
    parts.push(AnyView::new(view! {
        row(class = "kirin-details__head") {
            ContextMenu {
                ContextMenuTrigger(class = "kirin-details__location") {
                    text(class = "kirin-details__address kirin-mono") {{format!("0x{address:x}")}}
                    {selection.map(|s| view! { text(class = "kirin-details__selection kirin-mono") {{s}} })}
                }
                ContextMenuContent {
                    LocationMenuItems(context = menu_context.clone(), address = address)
                }
            }
            {children.map(|c| c.into_view_once())}
        }
    }));

    let function = program.function_at(address);
    if let Some(function) = function {
        let name = kirin_app::symbols::name(&program, knowledge, function.start)
            .unwrap_or(&function.name)
            .to_owned();
        let offset = address - function.start;
        let start = function.start;
        let go = context.clone();
        parts.push(detail(
            "Function",
            AnyView::new(view! {
                text(
                    class = "kirin-mono kirin-syntax-function kirin-details__link",
                    on:pointer_down = move |ev| {
                        if ev.button == Some(PointerButton::Primary) {
                            actions::go(app, &go, start, true);
                        }
                    }
                ) {{name}}
                {(offset != 0).then(|| view! {
                    text(class = "kirin-mono kirin-syntax-number") {{format!("+0x{offset:x}")}}
                })}
            }),
        ));
    }
    // An import's stub or slot, or an export: the function's start or the address itself.
    let link = function
        .and_then(|function| kirin_app::linkage::at(&program, function.start))
        .or_else(|| kirin_app::linkage::at(&program, address));
    if let Some(link) = link {
        // The kind of symbol, as the Inventory shows imports and exports.
        let (icon, class) = symbol_icon(if function.is_some() {
            Symbol::Function
        } else {
            Symbol::Data
        });
        let mut text = link.describe();
        if let Some(first) = text.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        parts.push(detail(
            "Linkage",
            AnyView::new(view! {
                Icon(icon = icon, class = class)
                text {{text}}
            }),
        ));
    }
    // The source that named the function here, when a signature did.
    if let Some(matched) = function.and_then(|f| program.library_functions.get(&f.start)) {
        let source = matched.source();
        let text = match &matched.library {
            Some(library) => format!("{library} · {source}"),
            None if matched.file.is_some() => format!("{source} ({})", matched.by.label()),
            None => source,
        };
        let (icon, class) = symbol_icon(Symbol::Library);
        let row = AnyView::new(view! {
            Icon(icon = icon, class = class)
            text {{text}}
        });
        let row = match &matched.file {
            Some(file) => {
                let path = file.display().to_string();
                AnyView::new(view! {
                    Tooltip {
                        TooltipTrigger(class = "kirin-details__value") {{row}}
                        TooltipContent {{path.clone()}}
                    }
                })
            }
            None => row,
        };
        parts.push(detail("Library", row));
    }
    let region = program
        .regions
        .partition_point(|region| region.start <= address)
        .checked_sub(1)
        .map(|index| &program.regions[index])
        .filter(|region| region.contains(address));
    parts.push(detail(
        "Region",
        match region {
            Some(region) => {
                let permissions = format!(
                    "{}{}{}",
                    if region.readable { "r" } else { "-" },
                    if region.writable { "w" } else { "-" },
                    if region.executable { "x" } else { "-" }
                );
                AnyView::new(view! {
                    text(class = "kirin-mono") {{region.name.clone()}}
                    text(class = "kirin-mono kirin-muted") {{permissions}}
                })
            }
            None => AnyView::new(view! { text(class = "kirin-mono kirin-muted") {"Unmapped"} }),
        },
    ));

    // The item at the address: a decoded instruction or defined data.
    let instruction = program
        .instructions
        .partition_point(|instruction| instruction.address <= address)
        .checked_sub(1)
        .map(|index| &program.instructions[index])
        .filter(|instruction| {
            address
                < instruction
                    .address
                    .saturating_add(instruction.bytes.len().max(1) as u64)
        });
    let data = program
        .data
        .partition_point(|data| data.address <= address)
        .checked_sub(1)
        .map(|index| &program.data[index])
        .filter(|data| address < data.address.saturating_add(data.bytes.len().max(1) as u64));
    if let Some(instruction) = instruction {
        let operands = kirin_app::symbols::operands(
            &program,
            knowledge,
            instruction.address,
            &instruction.operands,
            instruction.target,
        );
        let line = kirin_app::program_view::assembly::instruction(
            &program.architecture,
            &instruction.mnemonic,
            &operands,
            false,
        );
        let bytes = instruction
            .bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .join(" ");
        parts.push(section("Instruction", None));
        parts.push(AnyView::new(
            view! { Assembly(line = line, class = "kirin-ellipsis") },
        ));
        parts.push(detail("Bytes", mono(bytes, "kirin-muted")));
        if instruction.address != address {
            parts.push(detail(
                "Starts at",
                mono(
                    format!("0x{:x}", instruction.address),
                    "kirin-syntax-number",
                ),
            ));
        }
        if let Some(target) = instruction.target {
            let name = kirin_app::symbols::name(&program, knowledge, target).map(str::to_owned);
            let go = context.clone();
            parts.push(detail(
                "Target",
                AnyView::new(view! {
                    row(
                        class = "kirin-details__value kirin-details__link",
                        on:pointer_down = move |ev| {
                            if ev.button == Some(PointerButton::Primary) {
                                actions::go(app, &go, target, false);
                            }
                        }
                    ) {
                        text(class = "kirin-mono kirin-syntax-number") {{format!("0x{target:x}")}}
                        {name.map(|name| view! { text(class = "kirin-mono kirin-syntax-function") {{name}} })}
                    }
                }),
            ));
        }
    } else if let Some(data) = data {
        let value_class = if matches!(data.kind, DataType::String(_)) {
            "kirin-syntax-string"
        } else {
            "kirin-syntax-number"
        };
        let name = kirin_app::symbols::name(&program, knowledge, data.address)
            .unwrap_or(&data.label)
            .to_owned();
        parts.push(section("Data", None));
        parts.push(detail("Name", mono(name, "kirin-syntax-variable")));
        parts.push(detail(
            "Type",
            mono(data.kind.description(&program.types), "kirin-syntax-type"),
        ));
        let value = data.display.clone();
        parts.push(detail(
            "Value",
            AnyView::new(view! {
                box(class = "kirin-details__wrap kirin-details__value-text kirin-mono", class = value_class) {
                    text {{value}}
                }
            }),
        ));
        parts.push(detail(
            "Size",
            mono(format!("{} bytes", data.bytes.len()), "kirin-muted"),
        ));
    }

    // Annotations, edited from the section header.
    let image = program.image.clone();
    let editable = Signal::derive_local(move || crate::project::knowledge::ready(&image));
    let edit = |property: Property, icon: &'static str, tooltip: &'static str| {
        let context = context.clone();
        let _here = here.clone();
        AnyView::new(view! {
            Tooltip {
                TooltipTrigger {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::IconXs,
                        disabled = Signal::derive_local(move || !editable.get()),
                        a11y:label = tooltip,
                        on:click = move |_| {
                            crate::forms::annotation::edit(
                                App::get(),
                                context.clone(),
                                property,
                            );
                        }
                    ) {
                        Icon(icon = icon)
                    }
                }
                TooltipContent {{tooltip}}
            }
        })
    };
    parts.push(section(
        "Annotations",
        Some(vec![
            edit(Property::Name, icons::PENCIL, "Edit name"),
            edit(Property::Comment, icons::MESSAGE_SQUARE, "Edit comment"),
        ]),
    ));
    let location = program.location(address);
    let value = |property| {
        knowledge
            .and_then(|k| k.value(&location, property))
            .map(str::to_owned)
    };
    let (name, comment) = (value(Property::Name), value(Property::Comment));
    if name.is_none() && comment.is_none() {
        parts.push(AnyView::new(view! {
            text(class = "kirin-details__note") {"No name or comment at this address."}
        }));
    }
    if let Some(name) = name {
        parts.push(detail("Name", mono(name, "kirin-syntax-function")));
    }
    if let Some(comment) = comment {
        parts.push(detail(
            "Comment",
            AnyView::new(view! {
                scroll(class = "kirin-details__comment kirin-mono") { text {{comment}} }
            }),
        ));
    }
    let image = program.image.clone();
    let error = app
        .hub
        .projects
        .with_untracked(|p| p.get(&image).and_then(|s| s.error.clone()));
    if let Some(error) = error {
        parts.push(AnyView::new(view! {
            AlertStrip(tone = Tone::Error, message = error, density = Density::Compact)
        }));
    }

    // Program-wide facts last: they do not change with the selection.
    parts.push(section("Program", None));
    parts.push(detail(
        "Image",
        AnyView::new(view! { text {{program.name.clone()}} }),
    ));
    parts.push(detail(
        "Architecture",
        mono(program.architecture.clone(), ""),
    ));
    parts.push(detail(
        "Address space",
        mono(program.address_space.clone(), ""),
    ));

    view! { column(class = "kirin-details") {{parts}} }
}

/// Creates a section with a title and `actions` at its end.
fn section(label: &'static str, actions: Option<Vec<AnyView>>) -> AnyView {
    AnyView::new(view! {
        row(class = "kirin-details__section") {
            text {{label}}
            {actions}
        }
    })
}

/// Creates a row showing a label and its value.
fn detail(label: &'static str, value: AnyView) -> AnyView {
    AnyView::new(view! {
        row(class = "kirin-details__row") {
            text(class = "kirin-details__label") {{label}}
            row(class = "kirin-details__value") {{value}}
        }
    })
}

/// Creates monospace text in a colour class.
fn mono(text: String, class: &'static str) -> AnyView {
    AnyView::new(view! { text(class = "kirin-mono", class = class) {{text}} })
}
