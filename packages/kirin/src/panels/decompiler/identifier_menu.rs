//! Context menu of the decompiled code.
//!
//! The menu starts with the actions for the clicked token, which may be a name, a local, a
//! constant, a union field, or a call. The items for the places where the token leads come next.
//! The signature items follow. Clipboard items come last.

use crate::state::App;
use kirin_app::decompile::references::Target;
use kirin_core::decompiler::{DisplayAs, OutputLanguage};
use zgui::prelude::*;
use zgui_editor::{Clipboard, Command};

use crate::forms::field::Part;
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
                || tr!("decompiler-rename-identifier"),
                |name| tr!("decompiler-rename", name = name),
            );
        let selected = self
            .selection
            .with_untracked(|(range, _)| !range.is_empty());
        let editable = !self.saving.get_untracked()
            && (self.editable_untracked() || self.edit.with_untracked(Option::is_some));
        let local = self.local_at(offset);
        let target = local
            .as_ref()
            .and_then(|local| self.pointed_structure(&local.variable));
        let mut entries = Vec::new();
        if identifier.is_some() {
            entries.push(Entry::item(label, move || {
                self.rename_identifier(generation, offset)
            }));
        }
        if let Some(local) = &local {
            entries.push(Entry::item(
                tr!("decompiler-change-type-of", variable = local.name.as_str()),
                move || self.retype_identifier(generation, offset),
            ));
            entries.push(match target {
                Some((_, name)) => Entry::item(
                    tr!(
                        "decompiler-fill-structure",
                        structure = name,
                        variable = local.name.as_str(),
                    ),
                    move || self.auto_fill(generation, offset),
                ),
                None => Entry::item(
                    tr!(
                        "decompiler-create-structure",
                        variable = local.name.as_str()
                    ),
                    move || self.create_structure(generation, offset),
                ),
            });
        }
        if self.can_edit_knowledge()
            && let Some(entry) = self.adopt_entry(offset)
        {
            entries.push(entry);
        }
        let member = self.member_at(offset);
        if let Some(member) = &member
            && let Some(context) = self.context.get_untracked()
            && let Some(field) = self.result.with_untracked(|r| {
                r.as_ref()?
                    .code
                    .get(member.range.clone())
                    .map(str::to_owned)
            })
        {
            for (label, part) in [
                (
                    tr!("decompiler-field-type", field = field.as_str()),
                    Part::Type,
                ),
                (
                    tr!("decompiler-field-comment", field = field.as_str()),
                    Part::Comment,
                ),
            ] {
                let (context, owner, index) = (context.clone(), member.owner, member.index);
                entries.push(Entry::item(label, move || {
                    crate::forms::field::edit(context.clone(), owner, index, part)
                }));
            }
        }
        if let Some((id, name)) = self.type_at(offset)
            && let Some(context) = self.context.get_untracked()
        {
            // On a field name, the Types window opens at the field.
            let field = member
                .filter(|member| member.owner == id)
                .map(|member| member.index);
            entries.push(Entry::item(
                tr!("decompiler-edit-type", name = name),
                move || match field {
                    Some(index) => crate::windows::types::open_field(context.clone(), id, index),
                    None => crate::windows::types::open(context.clone(), Some(id)),
                },
            ));
        }
        if self.split_at(offset).is_some() {
            entries.push(Entry::item(tr!("decompiler-split-variable"), move || {
                self.split_variable(generation, offset)
            }));
        }
        if let Some((constant, current)) = self.constant_at(offset) {
            entries.push(Entry::Sub {
                label: tr!("decompiler-display-as"),
                entries: self.display_menu(generation, offset, constant, current),
            });
        }
        if let Some((edge, forced)) = self.union_edge_at(offset) {
            // A field is checked when it is forced, or when its name is the one that the code
            // prints.
            let printed = self.token_text(offset).unwrap_or_default();
            let mut fields = vec![
                Entry::check(tr!("automatic"), forced.is_none(), move || {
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
                label: tr!("decompiler-force-union-field", union = edge.union.as_str()),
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
                entries.push(Entry::item(
                    tr!("decompiler-go-to", name = name.as_str()),
                    move || self.follow_token(generation, offset, false),
                ));
                entries.push(Entry::item(
                    tr!("decompiler-show-references-to", name = name),
                    move || self.follow_token(generation, offset, true),
                ));
                entries.push(Entry::Separator);
            }
            (Some(Target::Declaration(_)), _) => {
                entries.push(Entry::item(
                    tr!("decompiler-go-to-declaration"),
                    move || self.follow_token(generation, offset, false),
                ));
                entries.push(Entry::Separator);
            }
            // The name of the shown function in its declaration links nowhere, but its references
            // are the callers of the function.
            (None, Some(context))
                if !self.source_closed.get_untracked() && self.on_declaration_name(offset) =>
            {
                let function = self
                    .result
                    .with_untracked(|r| r.as_ref().map(|r| r.function.virtual_address));
                if let Some(function) = function {
                    let source = context.source;
                    let name = kirin_app::symbols::destination(
                        &context.program,
                        knowledge.as_deref(),
                        function,
                    );
                    entries.push(Entry::item(
                        tr!("decompiler-show-references-to", name = name),
                        move || self.follow(Target::Address(function), source, true),
                    ));
                    entries.push(Entry::Separator);
                }
            }
            _ => {}
        }
        if self.can_edit_knowledge() {
            // Edit function is offered on the name of a function: the callee of a call, or the
            // shown function in its declaration. The Edit function command edits the shown
            // function from anywhere.
            let callee = self.callee_at(offset);
            if callee.is_some() || self.on_declaration_name(offset) {
                let callee_name = callee.zip(context.as_ref()).map(|(callee, context)| {
                    kirin_app::symbols::destination(&context.program, knowledge.as_deref(), callee)
                });
                entries.push(Entry::item(
                    match &callee_name {
                        Some(name) => tr!("decompiler-edit-named-function", name = name.as_str()),
                        None => kirin_app::commands::EDIT_FUNCTION.label(),
                    },
                    move || self.edit_function(generation, callee, Some(offset)),
                ));
            }
            if self.call_at(offset).is_some() {
                entries.push(Entry::item(
                    tr!("decompiler-override-call-signature"),
                    move || self.override_call_signature(generation, offset),
                ));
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
            // The editor handles these keys itself.
            Entry::item(tr!("cut"), command(Command::Cut(Clipboard::Standard)))
                .with_shortcut("secondary-x")
                .disabled_if(!editable || !selected),
            Entry::item(tr!("copy"), command(Command::Copy(Clipboard::Standard)))
                .with_shortcut("secondary-c")
                .disabled_if(!selected),
            Entry::item(tr!("paste"), command(Command::Paste(Clipboard::Standard)))
                .with_shortcut("secondary-v")
                .disabled_if(!editable),
            Entry::Separator,
            Entry::item(tr!("select-all"), command(Command::SelectAll))
                .with_shortcut("secondary-a"),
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
            Entry::check(tr!("number-default"), current.is_none(), choose(None)),
            Entry::Separator,
        ];
        for (label, display) in [
            (tr!("decompiler-display-hexadecimal"), DisplayAs::Hex),
            (tr!("decompiler-display-decimal"), DisplayAs::Decimal),
            (tr!("decompiler-display-octal"), DisplayAs::Octal),
            (tr!("decompiler-display-binary"), DisplayAs::Binary),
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
            Entry::check(
                tr!("decompiler-display-character"),
                current == character,
                choose(character),
            )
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
            enumeration.push(Entry::disabled(tr!(
                "decompiler-no-enumeration-member",
                value = format!("{:#x}", constant.value),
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
            label: tr!("decompiler-display-enumeration"),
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
