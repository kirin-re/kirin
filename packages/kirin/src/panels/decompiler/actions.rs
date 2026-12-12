//! Actions on tokens in the decompiled code.
//!
//! The context menu offers these actions, and Ctrl+click follows the link of a token. The edits
//! that act on a single token are Split out as new variable, Force union field, Display as, Change
//! type, Edit function, Override call signature, and Rename.
//!
//! Each action takes the generation in which it was offered and does nothing once the shown
//! function has changed.

use std::ops::Range;
use std::sync::Arc;

use crate::state::App;
use crate::widgets::alerts::Tone;
use kirin_app::decompile::members::Member;
use kirin_app::decompile::{
    self, ConstantDisplayEdit, DecompileRequest, LocalSplit, UnionFieldEdit,
    references::{Reference, Target},
};
use kirin_app::knowledge::Knowledge;
use kirin_app::types::{c, suggest};
use kirin_core::data::DataType;
use kirin_core::decompiler::{
    CallSite, Constant, DisplayAs, Split, TokenKind, UnionEdge, UnionField, Variable,
};
use kirin_core::types::{TypeExpr, TypeId};
use zgui::prelude::*;

use crate::panels::decompiler::model::Decompiler;
use crate::project::knowledge;

/// Local variable under the pointer in the decompiled code.
pub(crate) struct Local {
    pub variable: Variable,
    /// Name of the local in the baseline output, which knowledge edits use as its key.
    pub selector: String,
    /// Name of the local as the code shows it, which is the user's name after a rename.
    pub name: String,
}

impl Decompiler {
    /// Returns the local that the baseline output prints at `offset`.
    pub(crate) fn local_at(self, offset: usize) -> Option<Local> {
        if !self.editable_untracked()
            || self.saving.get_untracked()
            || self.edit.with_untracked(Option::is_some)
            || self.source_closed.get_untracked()
        {
            return None;
        }
        let fields = self.fields.get_untracked();
        let field = fields.iter().find(|field| field.range.contains(&offset))?;
        let result = self.result.get_untracked()?;
        let (variable, selector) =
            decompile::fields::original_local(&*self.baseline.get_untracked()?, &result, field)
                .ok()?;
        let name = result.code.get(field.range.clone())?.to_owned();
        Some(Local {
            variable,
            selector,
            name,
        })
    }

    /// Returns `true` if the shown result can take a knowledge edit now.
    ///
    /// That needs an editable result with no save or draft in progress, a followed program view
    /// that is still open, and a binding that is not pinned.
    pub(crate) fn can_edit_knowledge(self) -> bool {
        self.editable_untracked()
            && !self.saving.get_untracked()
            && self.edit.with_untracked(Option::is_none)
            && !self.source_closed.get_untracked()
            && !self.pinned()
    }

    /// Returns the value that `read` produces for the token at `offset`, or `None` if there is
    /// none.
    fn token_at<T>(
        self,
        offset: usize,
        read: impl FnOnce(&kirin_core::decompiler::Token, &str) -> Option<T>,
    ) -> Option<T> {
        self.result.with_untracked(|result| {
            let result = result.as_ref()?;
            let token = result
                .tokens
                .iter()
                .find(|token| token.range.contains(&offset))?;
            read(token, &result.code)
        })
    }

    /// Returns the split for the variable token at `offset`, with the instruction that it
    /// represents.
    ///
    /// Only a variable that merges values which could be kept apart can be split.
    pub(crate) fn split_at(self, offset: usize) -> Option<(Split, u64)> {
        if !self.can_edit_knowledge() || self.baseline.with_untracked(Option::is_none) {
            return None;
        }
        self.result.with_untracked(|result| {
            let token = result
                .as_ref()?
                .tokens
                .iter()
                .find(|token| token.range.contains(&offset) && token.split.is_some())?;
            let split = token.split?;
            Some((split, token.address.unwrap_or(split.address)))
        })
    }

    /// Returns the knowledge of the shown program without tracking.
    fn knowledge(self) -> Option<Arc<Knowledge>> {
        let image = self
            .context
            .with_untracked(|c| c.as_ref().map(|c| c.program.image.clone()))?;
        crate::project::knowledge::snapshot(&image)
    }

    /// Returns the union edge of the field token at `offset`, with any field forced there.
    pub(crate) fn union_edge_at(self, offset: usize) -> Option<(UnionEdge, Option<UnionField>)> {
        if !self.can_edit_knowledge() || self.baseline.with_untracked(Option::is_none) {
            return None;
        }
        let edge = self.token_at(offset, |token, _| token.union_edge.clone())?;
        let function = self
            .result
            .with_untracked(|r| r.as_ref().map(|r| r.function.clone()))?;
        let forced = self
            .knowledge()?
            .union_fields(&function)
            .into_iter()
            .find(|field| field.at(&edge));
        Some((edge, forced))
    }

    /// Returns the constant that the token at `offset` prints and its chosen display, if any.
    pub(crate) fn constant_at(self, offset: usize) -> Option<(Constant, Option<DisplayAs>)> {
        if !self.can_edit_knowledge() || self.baseline.with_untracked(Option::is_none) {
            return None;
        }
        let constant = self.token_at(offset, |token, _| token.constant)?;
        let function = self
            .result
            .with_untracked(|r| r.as_ref().map(|r| r.function.clone()))?;
        let display = self
            .knowledge()?
            .constant_displays(&function)
            .into_iter()
            .find(|(c, _)| *c == constant)
            .map(|(_, display)| display);
        Some((constant, display))
    }

    /// Returns the call whose expression contains the token at `offset`.
    pub(crate) fn call_at(self, offset: usize) -> Option<CallSite> {
        self.token_at(offset, |token, _| token.call.clone())
    }

    /// Returns the text of the token at `offset`.
    pub(crate) fn token_text(self, offset: usize) -> Option<String> {
        self.token_at(offset, |token, code| {
            code.get(token.range.clone()).map(str::to_owned)
        })
    }

    /// Returns the entry address of the callee at `offset`, unless it is the shown function.
    pub(crate) fn callee_at(self, offset: usize) -> Option<u64> {
        let function = self
            .result
            .with_untracked(|r| r.as_ref().map(|r| r.function.virtual_address));
        self.token_at(offset, |token, _| token.callee)
            .filter(|callee| Some(*callee) != function)
    }

    /// Returns the type of `variable` that the project saved for the local or for the parameter in
    /// the signature of the function.
    pub(crate) fn saved_local_type(self, variable: &Variable) -> Option<TypeExpr> {
        let context = self.context.get_untracked()?;
        let baseline = self.baseline.get_untracked()?;
        let document = knowledge::snapshot(&context.program.image)?;
        document
            .local_type(&baseline.function, variable)
            .map(|record| record.ty)
            .or_else(|| {
                let index = usize::try_from(variable.arg_index?).ok()?;
                Some(
                    document
                        .signature(&baseline.function)?
                        .params
                        .get(index)?
                        .ty
                        .clone(),
                )
            })
    }

    /// Returns the field of a user type whose name the code shows at `offset`.
    pub(crate) fn member_at(self, offset: usize) -> Option<Member> {
        let context = self.context.get_untracked()?;
        let result = self.result.get_untracked()?;
        let document = knowledge::snapshot(&context.program.image)?;
        decompile::members::members(&result, &document.types(&context.program))
            .into_iter()
            .find(|member| member.range.contains(&offset))
    }

    /// Returns the type in the type table that the token at `offset` is about, with its name.
    ///
    /// The type is one of these:
    ///
    /// - the declaring structure or union of a field name
    /// - the type of a type name
    /// - the user type of the data item at a global
    /// - the type of a local behind any pointers and arrays
    pub(crate) fn type_at(self, offset: usize) -> Option<(TypeId, String)> {
        let context = self.context.get_untracked()?;
        let document = knowledge::snapshot(&context.program.image)?;
        let table = document.types(&context.program);
        let member = self.member_at(offset).map(|member| member.owner);
        // The token of a type name contains the whole printed type, such as `Node *`.
        let named = || {
            let text = self.token_at(offset, |token, code| {
                (token.kind == TokenKind::Type)
                    .then(|| code.get(token.range.clone()).map(str::to_owned))
                    .flatten()
            })?;
            innermost(c::parse_type(&text, &table, context.program.layout).ok()?)
        };
        let global = || {
            let address = self.token_at(offset, |token, _| token.global)?;
            match context.program.data_at(address)?.kind {
                DataType::Typed { id, .. } => Some(id),
                _ => None,
            }
        };
        let local = || {
            let local = self.local_at(offset)?;
            // Without a saved type, the engine's spelling of the type is parsed. It names types of
            // the table, such as `Node *`.
            let ty = self.saved_local_type(&local.variable).or_else(|| {
                c::parse_type(
                    local.variable.ty.as_deref()?,
                    &table,
                    context.program.layout,
                )
                .ok()
            })?;
            innermost(ty)
        };
        let id = member.or_else(named).or_else(global).or_else(local)?;
        Some((id, table.get(id)?.name.clone()))
    }

    /// Returns `true` if `offset` is on the name of the shown function in its declaration.
    pub(crate) fn on_declaration_name(self, offset: usize) -> bool {
        self.result.with_untracked(|result| {
            result.as_ref().is_some_and(|result| {
                decompile::labels::declaration_name(result)
                    .is_ok_and(|range| range.contains(&offset))
            })
        })
    }

    /// Returns the range of the name at `offset`, or `None` if Rename cannot draft it.
    ///
    /// Rename can draft locals, the function, globals, and members.
    pub(crate) fn identifier_at(self, offset: usize) -> Option<Range<usize>> {
        if !self.editable_untracked()
            || self.saving.get_untracked()
            || self.edit.with_untracked(Option::is_some)
            || self.source_closed.get_untracked()
            || self.pinned()
        {
            return None;
        }
        let result = self.result.get_untracked()?;
        let context = self.context.get_untracked()?;
        self.fields
            .get_untracked()
            .iter()
            .find(|field| field.range.contains(&offset))
            .map(|field| field.range.clone())
            .or_else(|| {
                decompile::labels::declaration_name(&result)
                    .ok()
                    .filter(|range| range.contains(&offset))
            })
            .or_else(|| {
                decompile::symbols::fields(&result, &context.program)
                    .into_iter()
                    .find(|field| field.range.contains(&offset))
                    .map(|field| field.range)
            })
            .or_else(|| {
                let knowledge = crate::project::knowledge::snapshot(&context.program.image)?;
                decompile::members::members(&result, &knowledge.types(&context.program))
                    .into_iter()
                    .find(|member| member.range.contains(&offset))
                    .map(|member| member.range)
            })
            .or_else(|| {
                let baseline = self.baseline.get_untracked()?;
                let suggestions = self.suggestions_untracked();
                suggest::recovered_members(&result, &baseline, &suggestions, context.program.layout)
                    .into_iter()
                    .find(|member| member.range.contains(&offset))
                    .map(|member| member.range)
            })
    }

    /// Returns the link at `offset`, which a Ctrl+click there follows.
    pub(crate) fn link_at(self, offset: usize) -> Option<Reference> {
        if self.edit.with_untracked(Option::is_some)
            || self.saving.get_untracked()
            || !self.current_untracked()
            || self.source_closed.get_untracked()
        {
            return None;
        }
        self.links().and_then(|links| {
            links
                .followable
                .iter()
                .find(|link| link.range.contains(&offset))
                .cloned()
        })
    }

    /// Opens a draft on the name at `offset` with the name selected. The Rename menu item uses
    /// this.
    pub(crate) fn rename_identifier(self, generation: u64, offset: usize) {
        if generation != self.generation.get_untracked() {
            return;
        }
        let Some(range) = self.identifier_at(offset) else {
            return;
        };
        let Some(text) = self
            .result
            .with_untracked(|r| r.as_ref().map(|r| r.code.clone()))
        else {
            return;
        };
        let previous = self.selection.get_untracked();
        self.selection.set((range.clone(), false));
        // Opening a draft does not change the text. It goes through the same path as typing, with
        // the same resolver, save, and cancel handling, and with the captured knowledge revision.
        if !self.accept_edit(&text) {
            self.selection.set(previous);
            return;
        }
        self.select_text(range, false, true);
    }

    /// Opens Change type of… for the local at `offset`.
    pub(crate) fn retype_identifier(self, generation: u64, offset: usize) {
        if generation != self.generation.get_untracked() {
            return;
        }
        let (Some(local), Some(context), Some(baseline)) = (
            self.local_at(offset),
            self.context.get_untracked(),
            self.baseline.get_untracked(),
        ) else {
            return;
        };
        crate::forms::signature::retype(
            context,
            (*baseline).clone(),
            local.variable,
            local.selector,
            local.name,
        );
    }

    /// Opens Edit function… for the shown function, or for `function` (a callee) chosen at
    /// `offset`.
    pub(crate) fn edit_function(
        self,
        generation: u64,
        function: Option<u64>,
        offset: Option<usize>,
    ) {
        if generation != self.generation.get_untracked() || !self.can_edit_knowledge() {
            return;
        }
        let (Some(context), Some(result)) =
            (self.context.get_untracked(), self.result.get_untracked())
        else {
            return;
        };
        let shown = result.function.virtual_address;
        let (target, prototype) = match function.filter(|callee| *callee != shown) {
            // For a callee other than the shown function, the prototype comes from the call.
            Some(callee) => (
                callee,
                offset
                    .and_then(|offset| self.call_at(offset))
                    .map(|call| call.prototype),
            ),
            None => (shown, decompile::signature(&result.code)),
        };
        let mut context = context;
        context.selection = kirin_core::Selection::Object(context.program.location(target));
        let source = crate::forms::knowledge::source(&context);
        let here = self.here().as_ref().map(WindowHandle::id);
        crate::forms::function::edit(context, source, prototype, here);
    }

    /// Opens Override call signature… for the call that contains the token at `offset`.
    pub(crate) fn override_call_signature(self, generation: u64, offset: usize) {
        if generation != self.generation.get_untracked() || !self.can_edit_knowledge() {
            return;
        }
        let (Some(call), Some(context), Some(function)) = (
            self.call_at(offset),
            self.context.get_untracked(),
            self.result
                .with_untracked(|r| r.as_ref().map(|r| r.function.virtual_address)),
        ) else {
            return;
        };
        crate::forms::signature::override_call_signature(context, function, call);
    }

    /// Follows the link of the token at `offset`, as Ctrl+click does.
    ///
    /// If `references` is true, shows the references to the linked address instead.
    pub(crate) fn follow_token(self, generation: u64, offset: usize, references: bool) {
        if generation != self.generation.get_untracked() {
            return;
        }
        let (Some(link), Some(source)) = (
            self.link_at(offset),
            self.context
                .with_untracked(|c| c.as_ref().map(|c| c.source)),
        ) else {
            return;
        };
        self.follow(link.target, source, references);
    }

    /// Follows `target` by revealing an address in the program view or the declaration of a local
    /// here.
    pub(crate) fn follow(
        self,
        target: Target,
        source: kirin_app::navigation::PanelId,
        references: bool,
    ) {
        let app = App::get();
        match target {
            Target::Address(address) if references => {
                crate::panels::sidebar::register::show_references(source, address);
            }
            Target::Address(address) => {
                app.hub
                    .reveal
                    .emit(&crate::state::hub::Reveal { source, address });
            }
            Target::Declaration(range) => {
                // The far end is also revealed so that a parameter near the right edge is fully
                // visible after following a short use below it.
                self.select_text(range, true, true);
            }
        }
    }

    /// Runs a knowledge edit on a worker and shows `activity` while it runs.
    ///
    /// If `work` fails, no knowledge is installed, and a toast shows `failure` with the error.
    fn run_edit(
        self,
        activity: String,
        failure: String,
        work: impl FnOnce(
            &std::path::Path,
            &kirin_core::program::Program,
            &Knowledge,
            &DecompileRequest,
        ) -> Result<Knowledge, String>
        + Send
        + 'static,
    ) {
        let (Some(context), Some(source)) = (self.context.get_untracked(), self.source()) else {
            return;
        };
        let image = context.program.image.clone();
        let Some(document) = knowledge::document(&image) else {
            return;
        };
        let app = App::get();
        let program = context.program.clone();
        let request = DecompileRequest::default();
        self.inner
            .update_value(|inner| inner.request = Some(request.clone()));
        self.pending.set(true);
        self.saving.set(true);
        app.hub.set_activity(self.id, Some(activity));
        let here = self.here();
        let edit = knowledge::edit(&image, move || work(&source, &program, &document, &request));
        self.spawn(async move {
            let result = edit.await;
            self.inner.update_value(|inner| inner.request = None);
            self.pending.set(false);
            self.saving.set(false);
            app.hub.set_activity(self.id, None);
            if let Err(error) = result {
                app.toasts.show(
                    here.map(|h| h.id()),
                    Tone::Error,
                    tr!("decompiler-edit-failed", failure = failure, error = error),
                );
            }
        });
    }

    /// Splits the variable token at `offset` out as a new variable.
    pub(crate) fn split_variable(self, generation: u64, offset: usize) {
        if generation != self.generation.get_untracked() {
            return;
        }
        let (Some((split, at)), Some(baseline)) =
            (self.split_at(offset), self.baseline.get_untracked())
        else {
            return;
        };
        self.run_edit(
            tr!("decompiler-splitting-variable"),
            tr!("decompiler-split-variable-failed"),
            move |source, program, knowledge, request| {
                request
                    .split_local(
                        source,
                        program,
                        knowledge,
                        LocalSplit {
                            baseline: &baseline,
                            split,
                            at,
                        },
                    )
                    .map(|(knowledge, _)| knowledge)
            },
        );
    }

    /// Forces the union field of the token at `offset`, or sets Automatic if `field` is `None`.
    pub(crate) fn force_union_field(self, generation: u64, offset: usize, field: Option<usize>) {
        if generation != self.generation.get_untracked() {
            return;
        }
        let (Some((edge, _)), Some(baseline)) =
            (self.union_edge_at(offset), self.baseline.get_untracked())
        else {
            return;
        };
        self.run_edit(
            tr!("decompiler-forcing-union-field"),
            tr!("decompiler-force-union-field-failed"),
            move |source, program, knowledge, request| {
                request
                    .force_union_field(
                        source,
                        program,
                        knowledge,
                        UnionFieldEdit {
                            baseline: &baseline,
                            edge: &edge,
                            field,
                        },
                    )
                    .map(|(knowledge, _)| knowledge)
            },
        );
    }

    /// Sets how the constant at `offset` is displayed, or sets Default if the display is `None`.
    pub(crate) fn display_constant(
        self,
        generation: u64,
        offset: usize,
        display: Option<DisplayAs>,
    ) {
        if generation != self.generation.get_untracked() {
            return;
        }
        let (Some((constant, _)), Some(baseline)) =
            (self.constant_at(offset), self.baseline.get_untracked())
        else {
            return;
        };
        self.run_edit(
            tr!("decompiler-changing-constant-display"),
            tr!("decompiler-change-constant-display-failed"),
            move |source, program, knowledge, request| {
                request
                    .display_constant(
                        source,
                        program,
                        knowledge,
                        ConstantDisplayEdit {
                            baseline: &baseline,
                            constant,
                            display,
                        },
                    )
                    .map(|(knowledge, _)| knowledge)
            },
        );
    }
}

/// Returns the type in the type table that `ty` refers to behind any pointers and arrays.
fn innermost(mut ty: TypeExpr) -> Option<TypeId> {
    loop {
        match ty {
            TypeExpr::Pointer(inner) | TypeExpr::Array(inner, _) => ty = *inner,
            TypeExpr::Named(id) => return Some(id),
            _ => return None,
        }
    }
}
