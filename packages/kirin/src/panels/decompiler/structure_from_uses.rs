//! Creating or filling a structure from the uses of a decompiler local.
//!
//! Ghidra's *Create structure from uses* and *Auto fill* do the same.
//!
//! The function is decompiled once more with the local typed as `void *`. Each offset that the code
//! reads or writes through the local then becomes a field.

use std::sync::Arc;

use crate::state::App;
use crate::widgets::alerts::Tone;
use kirin_app::decompile::DecompileRequest;
use kirin_app::types::uses;
use kirin_core::decompiler::Variable;
use kirin_core::types::{TypeExpr, TypeId, TypeKind};
use zgui::prelude::*;

use crate::panels::decompiler::model::Decompiler;
use crate::project::knowledge;

impl Decompiler {
    /// Returns the user structure that a local points at. The structure comes from the saved type
    /// of the local or from a signature parameter.
    pub(crate) fn pointed_structure(self, variable: &Variable) -> Option<(TypeId, String)> {
        let context = self.context.get_untracked()?;
        let baseline = self.baseline.get_untracked()?;
        let document = crate::project::knowledge::snapshot(&context.program.image)?;
        let ty = document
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
            })?;
        let TypeExpr::Pointer(inner) = ty else {
            return None;
        };
        let TypeExpr::Named(id) = *inner else {
            return None;
        };
        let table = document.types(&context.program);
        let def = table.get(id)?;
        matches!(def.kind, TypeKind::Struct { .. }).then(|| (id, def.name.clone()))
    }

    /// Creates a structure from the uses of the local at `offset`.
    pub(crate) fn create_structure(self, generation: u64, offset: usize) {
        if generation != self.generation.get_untracked() {
            return;
        }
        let (Some(local), Some(context), Some(baseline), Some(source)) = (
            self.local_at(offset),
            self.context.get_untracked(),
            self.baseline.get_untracked(),
            self.source(),
        ) else {
            return;
        };
        let crate::panels::decompiler::actions::Local {
            variable,
            selector,
            name: shown,
        } = local;
        let image = context.program.image.clone();
        let Some(document) = knowledge::document(&image) else {
            return;
        };
        let program = context.program.clone();
        let table = document.types(&program);
        let id = table.next_id();
        let stem = if kirin_core::types::identifier(&baseline.name) {
            format!("{}_{shown}", baseline.name)
        } else {
            format!("rec_{:x}_{shown}", baseline.function.virtual_address)
        };
        let name = table.unused_name(&stem);
        let here = self.here();
        let edit = knowledge::edit(&image, move || {
            let request = DecompileRequest::default();
            let found = uses::measure(&request, &source, &program, &baseline, &selector, &table)?;
            let def = uses::structure(&name, id, &found, &table, program.layout)
                .ok_or_else(|| tr!("decompiler-no-fields-found"))?;
            let pointer = TypeExpr::Pointer(Box::new(TypeExpr::Named(id)));
            document.adopt_type(
                document.revision(),
                &program,
                &baseline,
                id,
                def,
                &[(variable, selector, pointer)],
            )
        });
        self.spawn(async move {
            match edit.await {
                Ok(()) => {
                    crate::windows::types::open(context, Some(id));
                }
                Err(error) => App::get().toasts.show(
                    here.map(|h| h.id()),
                    Tone::Error,
                    tr!("decompiler-create-structure-failed", error = error),
                ),
            }
        });
    }

    /// Fills in the structure that the local at `offset` points at from the uses of the local.
    pub(crate) fn auto_fill(self, generation: u64, offset: usize) {
        if generation != self.generation.get_untracked() {
            return;
        }
        let (Some(local), Some(context), Some(baseline), Some(source)) = (
            self.local_at(offset),
            self.context.get_untracked(),
            self.baseline.get_untracked(),
            self.source(),
        ) else {
            return;
        };
        let crate::panels::decompiler::actions::Local {
            variable, selector, ..
        } = local;
        let Some((id, name)) = self.pointed_structure(&variable) else {
            return;
        };
        let image = context.program.image.clone();
        let Some(document) = knowledge::document(&image) else {
            return;
        };
        let program = context.program.clone();
        let table = document.types(&program);
        let function = baseline.name.clone();
        let here = self.here();
        let edit = knowledge::edit(&image, move || {
            let request = DecompileRequest::default();
            let found = uses::measure(&request, &source, &program, &baseline, &selector, &table)?;
            let fill = uses::fill(id, &found, &table, program.layout);
            let knowledge = match &fill.def {
                Some(def) => Arc::new(document.edit_types(
                    document.revision(),
                    &program,
                    kirin_app::knowledge::action::Action::FillType {
                        name: name.clone(),
                        function: function.clone(),
                    },
                    &[kirin_app::knowledge::types::TypeEdit::Set(id, def.clone())],
                )?),
                None => document,
            };
            Ok::<_, String>((knowledge, (fill.added, fill.conflicts)))
        });
        self.spawn(async move {
            let app = App::get();
            let window = here.as_ref().map(|h| h.id());
            let (added, conflicts) = match edit.await {
                Ok(report) => report,
                Err(error) => {
                    app.toasts.show(
                        window,
                        Tone::Error,
                        tr!("decompiler-fill-structure-failed", error = error),
                    );
                    return;
                }
            };
            let tone = if conflicts.is_empty() {
                Tone::Info
            } else {
                Tone::Warning
            };
            app.toasts
                .show(window, tone, fill_report(added, &conflicts));
            if added > 0 {
                crate::windows::types::open(context, Some(id));
            }
        });
    }
}

/// Returns the message that Fill shows for the fields that it added and any conflicts that it
/// found.
fn fill_report(added: usize, conflicts: &[String]) -> String {
    if conflicts.is_empty() {
        tr!("decompiler-fill-report", added = added)
    } else {
        tr!(
            "decompiler-fill-report-conflicts",
            added = added,
            conflicts = conflicts.len(),
            list = conflicts.join("; "),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::fill_report;

    #[test]
    fn fill_reports_count_fields_and_conflicts() {
        assert_eq!(
            fill_report(0, &[]),
            "No new fields were added. Every access matches an existing field."
        );
        assert_eq!(fill_report(1, &[]), "Added 1 field");
        assert_eq!(
            fill_report(2, &["a".into()]),
            "Added 2 fields. 1 access does not match an existing field: a."
        );
        assert_eq!(
            fill_report(0, &["a".into(), "b".into()]),
            "No new fields were added. 2 accesses do not match existing fields: a; b."
        );
    }
}
