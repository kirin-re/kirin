//! Builds the decompiler context menu for the token under the cursor and runs its actions.

use super::*;
use gpui_kit::component::{input, native_menu::NativeMenu};
use std::ops::Range;

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = decompiler, no_json)]
pub(super) struct RenameIdentifier {
    offset: usize,
    generation: u64,
}

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = decompiler, no_json)]
pub(super) struct RetypeIdentifier {
    offset: usize,
    generation: u64,
}

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = decompiler, no_json)]
pub(super) struct EditSignature {
    generation: u64,

    /// Start address of a callee, or `None` for the decompiled function.
    function: Option<u64>,

    /// Offset of the call where the callee was chosen.
    ///
    /// The form starts from the prototype of this call if the callee was not
    /// decompiled in this session.
    offset: Option<usize>,
}

/// Goes to what a token names, like a Ctrl+click.
///
/// If `references` is true, shows the references to the named address instead.
#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = decompiler, no_json)]
pub(super) struct FollowToken {
    offset: usize,
    generation: u64,
    references: bool,
}

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = decompiler, no_json)]
pub(super) struct OverrideCallSignature {
    offset: usize,
    generation: u64,
}

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = decompiler, no_json)]
pub(super) struct SplitVariable {
    offset: usize,
    generation: u64,
}

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = decompiler, no_json)]
pub(super) struct ForceUnionField {
    offset: usize,
    generation: u64,

    /// Index of the field in the union, or `None` to let the decompiler choose.
    field: Option<usize>,
}

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = decompiler, no_json)]
pub(super) struct DisplayConstant {
    offset: usize,
    generation: u64,

    /// Requested display format, or `None` to print the constant as the decompiler chooses.
    display: Option<kirin_core::decompiler::DisplayAs>,
}

impl DecompilerPanel {
    /// Returns the local printed at `offset` and its selector, as known to the unannotated
    /// result.
    pub(super) fn local_at(
        &self,
        offset: usize,
    ) -> Option<(kirin_core::decompiler::Variable, String)> {
        if !self.editable() || self.saving || self.edit_state.is_some() || self.state.source_closed
        {
            return None;
        }
        let field = self
            .fields
            .iter()
            .find(|field| field.range.contains(&offset))?;
        kirin_app::decompile::fields::original_local(
            self.baseline.as_ref()?,
            self.result.as_ref()?,
            field,
        )
        .ok()
    }

    /// Returns the split for the variable token at `offset` and the address it stands for.
    ///
    /// A split exists only when the variable merged values that can stand apart.
    fn split_at(&self, offset: usize) -> Option<(kirin_core::decompiler::Split, u64)> {
        if !self.can_edit_signature() || self.baseline.is_none() {
            return None;
        }
        let token = self
            .result
            .as_ref()?
            .tokens
            .iter()
            .find(|token| token.range.contains(&offset) && token.split.is_some())?;
        let split = token.split?;
        Some((split, token.address.unwrap_or(split.address)))
    }

    /// Returns the union edge of the field token at `offset` and the field forced there,

    /// if any.
    fn union_edge_at(
        &self,
        offset: usize,
        cx: &App,
    ) -> Option<(
        kirin_core::decompiler::UnionEdge,
        Option<kirin_core::decompiler::UnionField>,
    )> {
        if !self.can_edit_signature() || self.baseline.is_none() {
            return None;
        }
        let result = self.result.as_ref()?;
        let edge = result
            .tokens
            .iter()
            .find(|token| token.range.contains(&offset))?
            .union_edge
            .clone()?;
        let context = self.state.retained.as_ref()?;
        let knowledge = crate::project::knowledge::snapshot(&context.program.image, cx)?;
        let forced = knowledge
            .union_fields(&result.function)
            .into_iter()
            .find(|field| field.at(&edge));
        Some((edge, forced))
    }
    pub(super) fn force_union_field(
        &mut self,
        action: &ForceUnionField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.generation != self.generation {
            return;
        }
        let (Some((edge, _)), Some(context), Some(baseline), Some(source)) = (
            self.union_edge_at(action.offset, cx),
            self.state.retained.clone(),
            self.baseline.clone(),
            self.source(cx),
        ) else {
            return;
        };
        let image = context.program.image.clone();
        let Some(knowledge) = crate::project::knowledge::snapshot(&image, cx) else {
            return;
        };

        if !crate::project::knowledge::ready(&image, cx) {
            return;
        }
        let program = context.program.clone();
        let request = DecompileRequest::default();
        let field = action.field;
        self.pending = Some(request.clone());
        self.saving = true;
        panel_hub::activity(self.id, Some("Forcing union field…".into()), cx);
        let work = cx.background_executor().spawn(async move {
            request
                .force_union_field(
                    &source,
                    &program,
                    &knowledge,
                    kirin_app::decompile::UnionFieldEdit {
                        baseline: &baseline,
                        edge: &edge,
                        field,
                    },
                )
                .map(|(knowledge, _)| knowledge)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pending = None;
                this.saving = false;
                panel_hub::activity(this.id, None, cx);

                if let Some(error) = crate::project::knowledge::finish(&image, result, false, cx) {
                    crate::widgets::alerts::toast(
                        window,
                        crate::widgets::alerts::Tone::Error,
                        format!("Could not force the union field: {error}"),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Returns the constant printed by the token at `offset` and its saved display format,

    /// if any.
    fn constant_at(
        &self,
        offset: usize,
        cx: &App,
    ) -> Option<(
        kirin_core::decompiler::Constant,
        Option<kirin_core::decompiler::DisplayAs>,
    )> {
        if !self.can_edit_signature() || self.baseline.is_none() {
            return None;
        }
        let result = self.result.as_ref()?;
        let constant = result
            .tokens
            .iter()
            .find(|token| token.range.contains(&offset))?
            .constant?;
        let context = self.state.retained.as_ref()?;
        let knowledge = crate::project::knowledge::snapshot(&context.program.image, cx)?;
        let display = knowledge
            .constant_displays(&result.function)
            .into_iter()
            .find(|(c, _)| *c == constant)
            .map(|(_, display)| display);
        Some((constant, display))
    }

    /// Builds the Display as submenu for the constant at `offset`.
    fn display_menu(
        &self,
        offset: usize,
        constant: kirin_core::decompiler::Constant,
        current: Option<kirin_core::decompiler::DisplayAs>,
        cx: &App,
    ) -> NativeMenu {
        use kirin_core::decompiler::DisplayAs;
        let action = |display| {
            Box::new(DisplayConstant {
                offset,
                generation: self.generation,
                display,
            })
        };
        let mut menu = NativeMenu::new()
            .menu_with_check("Default", current.is_none(), action(None))
            .separator();
        for (label, display) in [
            ("Hexadecimal", DisplayAs::Hex),
            ("Decimal", DisplayAs::Decimal),
            ("Octal", DisplayAs::Octal),
            ("Binary", DisplayAs::Binary),
        ] {
            menu = menu.menu_with_check(label, current == Some(display), action(Some(display)));
        }

        // Character display is offered only where the output language has a valid
        // literal for the value, or when it is already the saved choice.
        let language = self
            .result
            .as_ref()
            .and_then(|result| kirin_core::decompiler::OutputLanguage::parse(&result.language))
            .unwrap_or(kirin_core::decompiler::OutputLanguage::C);
        let character = Some(DisplayAs::Character);
        menu = if constant.has_character(language) || current == character {
            menu.menu_with_check("Character", current == character, action(character))
        } else {
            menu.menu_with_disabled("Character", true, action(character))
        };

        // Enumerations that have members matching the value, sorted by name.
        let types = self
            .state
            .retained
            .as_ref()
            .and_then(|context| {
                let knowledge = crate::project::knowledge::snapshot(&context.program.image, cx)?;
                Some(knowledge.types(&context.program))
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
        let mut enumeration = NativeMenu::new();

        if enums.is_empty() {
            enumeration = enumeration.menu_with_disabled(
                format!("No enumeration names 0x{:x}", constant.value),
                true,
                action(None),
            );
        }
        for (label, display) in enums {
            enumeration =
                enumeration.menu_with_check(label, current == Some(display), action(Some(display)));
        }
        menu.separator().submenu("Enumeration", enumeration)
    }
    pub(super) fn display_constant(
        &mut self,
        action: &DisplayConstant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.generation != self.generation {
            return;
        }
        let (Some((constant, _)), Some(context), Some(baseline), Some(source)) = (
            self.constant_at(action.offset, cx),
            self.state.retained.clone(),
            self.baseline.clone(),
            self.source(cx),
        ) else {
            return;
        };
        let image = context.program.image.clone();
        let Some(knowledge) = crate::project::knowledge::snapshot(&image, cx) else {
            return;
        };

        if !crate::project::knowledge::ready(&image, cx) {
            return;
        }
        let program = context.program.clone();
        let request = DecompileRequest::default();
        let display = action.display;
        self.pending = Some(request.clone());
        self.saving = true;
        panel_hub::activity(
            self.id,
            Some("Changing how the constant displays…".into()),
            cx,
        );
        let work = cx.background_executor().spawn(async move {
            request
                .display_constant(
                    &source,
                    &program,
                    &knowledge,
                    kirin_app::decompile::ConstantDisplayEdit {
                        baseline: &baseline,
                        constant,
                        display,
                    },
                )
                .map(|(knowledge, _)| knowledge)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pending = None;
                this.saving = false;
                panel_hub::activity(this.id, None, cx);

                if let Some(error) = crate::project::knowledge::finish(&image, result, false, cx) {
                    crate::widgets::alerts::toast(
                        window,
                        crate::widgets::alerts::Tone::Error,
                        format!("Could not change how the constant displays: {error}"),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn split_variable(
        &mut self,
        action: &SplitVariable,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.generation != self.generation {
            return;
        }
        let (Some((split, at)), Some(context), Some(baseline), Some(source)) = (
            self.split_at(action.offset),
            self.state.retained.clone(),
            self.baseline.clone(),
            self.source(cx),
        ) else {
            return;
        };
        let image = context.program.image.clone();
        let Some(knowledge) = crate::project::knowledge::snapshot(&image, cx) else {
            return;
        };

        if !crate::project::knowledge::ready(&image, cx) {
            return;
        }
        let program = context.program.clone();
        let request = DecompileRequest::default();
        self.pending = Some(request.clone());
        self.saving = true;
        panel_hub::activity(self.id, Some("Splitting variable…".into()), cx);
        let work = cx.background_executor().spawn(async move {
            request
                .split_local(
                    &source,
                    &program,
                    &knowledge,
                    kirin_app::decompile::LocalSplit {
                        baseline: &baseline,
                        split,
                        at,
                    },
                )
                .map(|(knowledge, _)| knowledge)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pending = None;
                this.saving = false;
                panel_hub::activity(this.id, None, cx);

                if let Some(error) = crate::project::knowledge::finish(&image, result, false, cx) {
                    crate::widgets::alerts::toast(
                        window,
                        crate::widgets::alerts::Tone::Error,
                        format!("Could not split the variable: {error}"),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn can_edit_signature(&self) -> bool {
        self.editable()
            && !self.saving
            && self.edit_state.is_none()
            && !self.state.source_closed
            && !matches!(self.state.binding, Binding::Pinned { .. })
    }
    pub(super) fn retype_identifier(
        &mut self,
        action: &RetypeIdentifier,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.generation != self.generation {
            return;
        }
        let (Some((variable, selector)), Some(context), Some(baseline)) = (
            self.local_at(action.offset),
            self.state.retained.clone(),
            self.baseline.clone(),
        ) else {
            return;
        };
        crate::forms::signature::retype(context, baseline, variable, selector, window, cx);
    }
    pub(super) fn edit_signature(
        &mut self,
        action: &EditSignature,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.generation != self.generation || !self.can_edit_signature() {
            return;
        }
        let (Some(context), Some(result)) = (self.state.retained.clone(), self.result.as_ref())
        else {
            return;
        };
        let function = result.function.virtual_address;

        match action.function.filter(|callee| *callee != function) {
            Some(callee) => {
                let fallback = action
                    .offset
                    .and_then(|offset| self.call_at(offset))
                    .map(|call| call.prototype);
                crate::forms::signature::edit_function(context, callee, fallback, window, cx);
            }
            None => {
                let name = result.name.clone();
                let current = kirin_app::decompile::signature(&result.code);
                crate::forms::signature::edit_signature(
                    context, function, name, current, window, cx,
                );
            }
        }
    }

    /// Returns the link at `offset` that a Ctrl+click there would follow.
    fn link_at(
        &self,
        offset: usize,
        cx: &App,
    ) -> Option<kirin_app::decompile::references::Reference> {
        use kirin_app::decompile::{lookup, references};

        if self.edit_state.is_some()
            || self.saving
            || !self.is_current()
            || self.state.source_closed
        {
            return None;
        }
        let context = self.state.retained.as_ref()?;
        let result = self.result.as_ref()?;
        let knowledge = crate::project::knowledge::snapshot(&context.program.image, cx);
        let links = references::resolve(result, &context.program, knowledge.as_deref());

        if let Some(link) = links.iter().find(|link| link.range.contains(&offset)) {
            return Some(link.clone());
        }
        lookup::tokens(result, &context.program, knowledge.as_deref(), &links)
            .into_iter()
            .find(|token| token.range.contains(&offset))
            .and_then(|token| match token.outcome {
                lookup::Outcome::Address(address) => Some(references::Reference {
                    range: token.range,
                    target: references::Target::Address(address),
                }),
                _ => None,
            })
    }

    pub(super) fn follow_token(
        &mut self,
        action: &FollowToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use kirin_app::decompile::references::Target;

        if action.generation != self.generation {
            return;
        }
        let (Some(link), Some(context)) =
            (self.link_at(action.offset, cx), self.state.retained.clone())
        else {
            return;
        };

        match link.target {
            Target::Address(address) if action.references => {
                let view = panel_hub::hub(cx)
                    .read(cx)
                    .views
                    .get(&context.source)
                    .cloned();
                if let Some(view) = view {
                    let _ = view.update(cx, |panel, cx| panel.show_references(address, window, cx));
                }
            }
            Target::Address(address) => {
                let source = context.source;
                panel_hub::hub(cx).update(cx, |_, cx| {
                    cx.emit(panel_hub::RevealProgram { source, address })
                });
            }
            Target::Declaration(range) => {
                self.editor.update(cx, |editor, cx| {
                    editor.set_selected_range_with_direction(range, true, cx);
                    editor.focus_handle(cx).focus(window, cx);
                });
            }
        }
        cx.notify();
    }

    /// Returns the call whose expression holds the token at `offset`.
    fn call_at(&self, offset: usize) -> Option<kirin_core::decompiler::CallSite> {
        let result = self.result.as_ref()?;
        result
            .tokens
            .iter()
            .find(|token| token.range.contains(&offset))?
            .call
            .clone()
    }
    pub(super) fn override_call_signature(
        &mut self,
        action: &OverrideCallSignature,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.generation != self.generation || !self.can_edit_signature() {
            return;
        }
        let (Some(call), Some(context), Some(result)) = (
            self.call_at(action.offset),
            self.state.retained.clone(),
            self.result.as_ref(),
        ) else {
            return;
        };
        let function = result.function.virtual_address;
        crate::forms::signature::override_call_signature(context, function, call, window, cx);
    }

    fn identifier_at(&self, offset: usize, cx: &App) -> Option<Range<usize>> {
        if !self.editable()
            || self.saving
            || self.edit_state.is_some()
            || self.state.source_closed
            || matches!(self.state.binding, Binding::Pinned { .. })
        {
            return None;
        }
        let result = self.result.as_ref()?;
        self.fields
            .iter()
            .find(|field| field.range.contains(&offset))
            .map(|field| field.range.clone())
            .or_else(|| {
                kirin_app::decompile::labels::declaration_name(result)
                    .ok()
                    .filter(|range| range.contains(&offset))
            })
            .or_else(|| {
                let context = self.state.retained.as_ref()?;
                let knowledge = crate::project::knowledge::snapshot(&context.program.image, cx)?;
                kirin_app::decompile::symbols::fields(result, &context.program, &knowledge)
                    .into_iter()
                    .find(|field| field.range.contains(&offset))
                    .map(|field| field.range)
            })
            .or_else(|| {
                let context = self.state.retained.as_ref()?;
                let knowledge = crate::project::knowledge::snapshot(&context.program.image, cx)?;
                kirin_app::decompile::members::members(
                    result,
                    &knowledge.types(&context.program),
                    context.program.layout,
                )
                .into_iter()
                .find(|member| member.range.contains(&offset))
                .map(|member| member.range)
            })
    }

    pub(super) fn identifier_menu(&self, menu: NativeMenu, cx: &App) -> NativeMenu {
        let editor = self.editor.read(cx);
        let offset = editor.context_menu_offset().unwrap_or(editor.cursor());
        let identifier = self.identifier_at(offset, cx);
        let label = identifier
            .as_ref()
            .and_then(|range| self.result.as_ref()?.code.get(range.clone()))
            .map_or_else(
                || "Rename identifier".to_owned(),
                |name| format!("Rename {name}"),
            );
        let selected = !editor.selected_range().is_empty();
        let editable = !self.saving && (self.editable() || self.edit_state.is_some());
        let local = self.local_at(offset);
        let target = local
            .as_ref()
            .and_then(|(variable, _)| self.pointed_structure(variable, cx));
        let selector = local.as_ref().map(|(_, selector)| selector.clone());
        let structure = match &selector {
            Some(selector) => format!("Create structure from {selector}'s uses"),
            None => "Create structure from uses".to_owned(),
        };
        let fill = target
            .zip(selector.clone())
            .map(|((_, name), selector)| format!("Auto fill {name} from {selector}'s uses"));
        // The menu lists only the items that apply to the clicked token, such as a
        // name, a local, a constant, a union field or a call.
        let action = |offset| RenameIdentifier {
            offset,
            generation: self.generation,
        };
        let mut menu = menu;
        let mut any = false;

        if identifier.is_some() {
            menu = menu.menu(label, Box::new(action(offset)));
            any = true;
        }
        if let Some(selector) = &selector {
            menu = menu.menu(
                format!("Change type of {selector}…"),
                Box::new(RetypeIdentifier {
                    offset,
                    generation: self.generation,
                }),
            );
            menu = match fill {
                Some(label) => menu.menu(
                    label,
                    Box::new(super::structure_from_uses::AutoFill {
                        offset,
                        generation: self.generation,
                    }),
                ),
                None => menu.menu(
                    structure,
                    Box::new(super::structure_from_uses::CreateStructure {
                        offset,
                        generation: self.generation,
                    }),
                ),
            };
            any = true;
        }
        if self.split_at(offset).is_some() {
            menu = menu.menu(
                "Split out as new variable",
                Box::new(SplitVariable {
                    offset,
                    generation: self.generation,
                }),
            );
            any = true;
        }
        let menu = match self.constant_at(offset, cx) {
            Some((constant, current)) => menu.submenu(
                "Display as",
                self.display_menu(offset, constant, current, cx),
            ),
            None => menu,
        };
        let menu = match self.union_edge_at(offset, cx) {
            Some((edge, forced)) => {
                let action = |field| {
                    Box::new(ForceUnionField {
                        offset,
                        generation: self.generation,
                        field,
                    })
                };

                // The checked field is the one printed, whether forced or chosen by the
                // decompiler.
                let printed = self
                    .result
                    .as_ref()
                    .and_then(|result| {
                        let token = result.tokens.iter().find(|t| t.range.contains(&offset))?;
                        result.code.get(token.range.clone())
                    })
                    .unwrap_or_default();
                let mut fields =
                    NativeMenu::new().menu_with_check("Automatic", forced.is_none(), action(None));
                fields = fields.separator();

                for (index, name) in edge.fields.iter().enumerate() {
                    let checked = match &forced {
                        Some(forced) => forced.field as usize == index,
                        None => name == printed,
                    };
                    fields = fields.menu_with_check(name.clone(), checked, action(Some(index)));
                }
                menu.submenu(format!("Force {} field", edge.union), fields)
            }
            None => menu,
        };
        let menu = if any
            || self.constant_at(offset, cx).is_some()
            || self.union_edge_at(offset, cx).is_some()
        {
            menu.separator()
        } else {
            menu
        };

        // Navigation items follow the same link as a Ctrl+click.
        let context = self.state.retained.as_ref();
        let knowledge =
            context.and_then(|c| crate::project::knowledge::snapshot(&c.program.image, cx));
        let follow = |references| {
            Box::new(FollowToken {
                offset,
                generation: self.generation,
                references,
            })
        };
        let mut menu = match (self.link_at(offset, cx).map(|link| link.target), context) {
            (Some(kirin_app::decompile::references::Target::Address(address)), Some(context)) => {
                let name = kirin_app::symbols::destination(
                    &context.program,
                    knowledge.as_deref(),
                    address,
                );
                menu.menu(format!("Go to {name}"), follow(false))
                    .menu(format!("Show references to {name}…"), follow(true))
                    .separator()
            }
            (Some(kirin_app::decompile::references::Target::Declaration(_)), _) => {
                menu.menu("Go to declaration", follow(false)).separator()
            }
            _ => menu,
        };

        // On a call, the signature item edits the callee. Otherwise it edits the
        // decompiled function.
        let function = self.result.as_ref().map(|r| r.function.virtual_address);
        let callee = self.result.as_ref().and_then(|result| {
            result
                .tokens
                .iter()
                .find(|token| token.range.contains(&offset))?
                .callee
                .filter(|callee| Some(*callee) != function)
        });

        if self.can_edit_signature() {
            let callee_name = callee.zip(context).map(|(callee, context)| {
                kirin_app::symbols::destination(&context.program, knowledge.as_deref(), callee)
            });
            menu = menu.menu(
                match &callee_name {
                    Some(name) => format!("Edit {name} signature…"),
                    None => "Edit signature…".to_owned(),
                },
                Box::new(EditSignature {
                    generation: self.generation,
                    function: callee,
                    offset: Some(offset),
                }),
            );

            if self.call_at(offset).is_some() {
                menu = menu.menu(
                    "Override call signature…",
                    Box::new(OverrideCallSignature {
                        offset,
                        generation: self.generation,
                    }),
                );
            }
        }
        menu.separator()
            .menu_with_disabled("Cut", !editable || !selected, Box::new(input::Cut))
            .menu_with_disabled("Copy", !selected, Box::new(input::Copy))
            .menu_with_disabled("Paste", !editable, Box::new(input::Paste))
            .separator()
            .menu("Select all", Box::new(input::SelectAll))
    }

    pub(super) fn rename_identifier(
        &mut self,
        action: &RenameIdentifier,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.generation != self.generation {
            return;
        }
        let Some(range) = self.identifier_at(action.offset, cx) else {
            return;
        };
        let text = self
            .result
            .as_ref()
            .expect("resolved identifier has output")
            .code
            .clone();
        let previous = self.last_text_selection.clone();
        self.last_text_selection = range.clone();

        // Opening a field draft does not change its contents. Direct typing uses the
        // same resolver, captured knowledge revision, and save and cancel path.
        if !self.accept_edit(&text, cx) {
            self.last_text_selection = previous;
            return;
        }
        let scroll = self.editor.read(cx).scroll_offset();
        self.editor.update(cx, |editor, cx| {
            editor.set_selected_range(range, cx);
            editor.set_scroll_offset(scroll, cx);
            editor.focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }
}
