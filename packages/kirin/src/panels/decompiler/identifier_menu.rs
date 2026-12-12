//! Code context menu.
//!
//! The code has a context menu.
//!
//! The menu starts with the actions for the clicked token, which may be a name, a local, a
//! constant, a union field, or a call. The items for the places where the token leads come next.
//! The signature items follow. Clipboard items come last.

use crate::state::App;
use kirin_app::decompile::references::Target;
use kirin_core::decompiler::{DisplayAs, OutputLanguage};
use zgui::prelude::*;
use zgui_editor::{Clipboard, Command};

use crate::panels::decompiler::menu::Entry;
use crate::panels::decompiler::model::Decompiler;

impl Decompiler {
    /// Returns the context menu entries for the token at `offset`.
    pub(crate) fn identifier_menu(self, offset: usize) -> Vec<Entry> {
        let generation = self.generation.get_untracked();
        let identifier = self.identifier_at(offset);
        let label = identifier
            .as_ref()
            .and_then(|range| {
                self.result
                    .with_untracked(|r| r.as_ref()?.code.get(range.clone()).map(str::to_owned))
            })
            .map_or_else(
                || "Rename identifier".to_owned(),
                |name| format!("Rename {name}"),
            );
        let selected = self
            .selection
            .with_untracked(|(range, _)| !range.is_empty());
        let editable = !self.saving.get_untracked()
            && (self.editable_untracked() || self.edit.with_untracked(Option::is_some));
        let local = self.local_at(offset);
        let target = local
            .as_ref()
            .and_then(|(variable, _)| self.pointed_structure(variable));
        let selector = local.as_ref().map(|(_, selector)| selector.clone());
        let mut entries = Vec::new();
        if identifier.is_some() {
            entries.push(Entry::item(label, move || {
                self.rename_identifier(generation, offset)
            }));
        }
        if let Some(selector) = &selector {
            entries.push(Entry::item(
                format!("Change type of {selector}…"),
                move || self.retype_identifier(generation, offset),
            ));
            entries.push(match target {
                Some((_, name)) => Entry::item(
                    format!("Auto fill {name} from {selector}'s uses"),
                    move || self.auto_fill(generation, offset),
                ),
                None => Entry::item(
                    format!("Create structure from {selector}'s uses"),
                    move || self.create_structure(generation, offset),
                ),
            });
        }
        if self.split_at(offset).is_some() {
            entries.push(Entry::item("Split out as new variable", move || {
                self.split_variable(generation, offset)
            }));
        }
        if let Some((constant, current)) = self.constant_at(offset) {
            entries.push(Entry::Sub {
                label: "Display as".into(),
                entries: self.display_menu(generation, offset, constant, current),
            });
        }
        if let Some((edge, forced)) = self.union_edge_at(offset) {
            // A field is checked when it is forced, or when its name is the one that the code
            // prints.
            let printed = self.token_text(offset).unwrap_or_default();
            let mut fields = vec![
                Entry::check("Automatic", forced.is_none(), move || {
                    self.force_union_field(generation, offset, None)
                }),
                Entry::Separator,
            ];
            for (index, name) in edge.fields.iter().enumerate() {
                let checked = match &forced {
                    Some(forced) => forced.field as usize == index,
                    None => *name == printed,
                };
                fields.push(Entry::check(name.clone(), checked, move || {
                    self.force_union_field(generation, offset, Some(index))
                }));
            }
            entries.push(Entry::Sub {
                label: format!("Force {} field", edge.union),
                entries: fields,
            });
        }
        entries.push(Entry::Separator);
        // The places to which Ctrl+click leads from the token.
        let context = self.context.get_untracked();
        let knowledge = context
            .as_ref()
            .and_then(|c| crate::project::knowledge::snapshot(&c.program.image));
        match (self.link_at(offset).map(|link| link.target), &context) {
            (Some(Target::Address(address)), Some(context)) => {
                let name = kirin_app::symbols::destination(
                    &context.program,
                    knowledge.as_deref(),
                    address,
                );
                entries.push(Entry::item(format!("Go to {name}"), move || {
                    self.follow_token(generation, offset, false)
                }));
                entries.push(Entry::item(
                    format!("Show references to {name}…"),
                    move || self.follow_token(generation, offset, true),
                ));
                entries.push(Entry::Separator);
            }
            (Some(Target::Declaration(_)), _) => {
                entries.push(Entry::item("Go to declaration", move || {
                    self.follow_token(generation, offset, false)
                }));
                entries.push(Entry::Separator);
            }
            _ => {}
        }
        // The function to edit is the callee of a call, or the shown function otherwise.
        if self.can_edit_knowledge() {
            let callee = self.callee_at(offset);
            let callee_name = callee.zip(context.as_ref()).map(|(callee, context)| {
                kirin_app::symbols::destination(&context.program, knowledge.as_deref(), callee)
            });
            entries.push(Entry::item(
                match &callee_name {
                    Some(name) => format!("Edit function {name}…"),
                    None => "Edit function…".to_owned(),
                },
                move || self.edit_function(generation, callee, Some(offset)),
            ));
            if self.call_at(offset).is_some() {
                entries.push(Entry::item("Override call signature…", move || {
                    self.override_call_signature(generation, offset)
                }));
            }
        }
        let command = move |command: Command| {
            move || {
                if let Some(handle) = self.editor.get_untracked() {
                    handle.command(command.clone());
                }
            }
        };
        entries.extend([
            Entry::Separator,
            Entry::item("Cut", command(Command::Cut(Clipboard::Standard)))
                .disabled_if(!editable || !selected),
            Entry::item("Copy", command(Command::Copy(Clipboard::Standard))).disabled_if(!selected),
            Entry::item("Paste", command(Command::Paste(Clipboard::Standard)))
                .disabled_if(!editable),
            Entry::Separator,
            Entry::item("Select all", command(Command::SelectAll)),
        ]);
        entries
    }

    /// Returns the Display as submenu for the constant at `offset`.
    fn display_menu(
        self,
        generation: u64,
        offset: usize,
        constant: kirin_core::decompiler::Constant,
        current: Option<DisplayAs>,
    ) -> Vec<Entry> {
        let choose = move |display: Option<DisplayAs>| {
            move || self.display_constant(generation, offset, display)
        };
        let mut entries = vec![
            Entry::check("Default", current.is_none(), choose(None)),
            Entry::Separator,
        ];
        for (label, display) in [
            ("Hexadecimal", DisplayAs::Hex),
            ("Decimal", DisplayAs::Decimal),
            ("Octal", DisplayAs::Octal),
            ("Binary", DisplayAs::Binary),
        ] {
            entries.push(Entry::check(
                label,
                current == Some(display),
                choose(Some(display)),
            ));
        }
        // Character is greyed out when the output language has no character literal for the value,
        // unless it is already chosen.
        let language = self
            .result
            .with_untracked(|r| r.as_ref().and_then(|r| OutputLanguage::parse(&r.language)))
            .unwrap_or(OutputLanguage::C);
        let character = Some(DisplayAs::Character);
        entries.push(
            Entry::check("Character", current == character, choose(character))
                .disabled_if(!constant.has_character(language) && current != character),
        );
        // Enumerations whose members name the value.
        let types = self
            .context
            .with_untracked(|c| {
                let c = c.as_ref()?;
                Some(crate::project::knowledge::snapshot(&c.program.image)?.types(&c.program))
            })
            .unwrap_or_default();
        let mut enums: Vec<(String, DisplayAs)> = types
            .iter()
            .filter_map(|(id, def)| {
                let names = types.enum_names(id, constant.value, constant.size)?;
                let label = format!("{} ({})", def.name, names.replace('|', " | "));
                Some((label, DisplayAs::Enumeration(id)))
            })
            .collect();
        enums.sort_by_key(|(label, _)| label.to_lowercase());
        let mut enumeration = Vec::new();
        if enums.is_empty() {
            enumeration.push(Entry::disabled(format!(
                "No enumeration names 0x{:x}",
                constant.value
            )));
        }
        for (label, display) in enums {
            enumeration.push(Entry::check(
                label,
                current == Some(display),
                choose(Some(display)),
            ));
        }
        entries.push(Entry::Separator);
        entries.push(Entry::Sub {
            label: "Enumeration".into(),
            entries: enumeration,
        });
        entries
    }

    /// Returns the window in which the panel is shown. Toasts and forms use it.
    pub(crate) fn here(self) -> Option<WindowHandle> {
        self.here.get_value().or_else(|| {
            let _app = App::get();
            let window = self.window.get_untracked()?;
            crate::workspace::shell::handle(window)
        })
    }
}
