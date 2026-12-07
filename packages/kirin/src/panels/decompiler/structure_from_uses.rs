//! Creates a structure from the uses of a decompiler local, and fills an existing one, like
//! Ghidra's *Create structure from uses* and *Auto fill*.
//!
//! The function is decompiled once more with the local typed as `void *`, and each offset the code
//! reads or writes through it becomes a field.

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
    /// Returns the user structure a local points at, from its saved type or signature parameter.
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
        let (Some((variable, selector)), Some(context), Some(baseline), Some(source)) = (
            self.local_at(offset),
            self.context.get_untracked(),
            self.baseline.get_untracked(),
            self.source(),
        ) else {
            return;
        };
        let image = context.program.image.clone();
        let Some(document) = knowledge::document(&image) else {
            return;
        };
        let program = context.program.clone();
        let table = document.types(&program);
        let id = table.next_id();
        let stem = if kirin_core::types::identifier(&baseline.name) {
            format!("{}_{selector}", baseline.name)
        } else {
            format!("rec_{:x}_{selector}", baseline.function.virtual_address)
        };
        let name = (1..)
            .map(|n| {
                if n == 1 {
                    stem.clone()
                } else {
                    format!("{stem}_{n}")
                }
            })
            .find(|name| table.by_name(name).is_none())
            .expect("an unused name");
        knowledge::set_busy(&image, true);
        let here = self.here();
        self.spawn(async move {
            let result = zgui::reactive::blocking(move || {
                let request = DecompileRequest::default();
                let found =
                    uses::measure(&request, &source, &program, &baseline, &selector, &table)?;
                let def = uses::structure(&name, id, &found, &table, program.layout)
                    .ok_or("No fields were found")?;
                let pointer = TypeExpr::Pointer(Box::new(TypeExpr::Named(id)));
                document.adopt_type(
                    document.revision(),
                    &program,
                    &baseline,
                    id,
                    def,
                    &[(variable, selector, pointer)],
                )
            })
            .await;
            match knowledge::finish(&image, result, false) {
                None => {
                    crate::windows::types::open(App::get(), context, Some(id));
                }
                Some(error) => App::get().toasts.show(
                    here.map(|h| h.id()),
                    Tone::Error,
                    format!("Could not create the structure: {error}"),
                ),
            }
        });
    }

    /// Fills in the structure the local at `offset` points at, from its uses.
    pub(crate) fn auto_fill(self, generation: u64, offset: usize) {
        if generation != self.generation.get_untracked() {
            return;
        }
        let (Some((variable, selector)), Some(context), Some(baseline), Some(source)) = (
            self.local_at(offset),
            self.context.get_untracked(),
            self.baseline.get_untracked(),
            self.source(),
        ) else {
            return;
        };
        let Some((id, name)) = self.pointed_structure(&variable) else {
            return;
        };
        let image = context.program.image.clone();
        let Some(document) = knowledge::document(&image) else {
            return;
        };
        let program = context.program.clone();
        let table = document.types(&program);
        knowledge::set_busy(&image, true);
        let function = baseline.name.clone();
        let here = self.here();
        self.spawn(async move {
            let result = zgui::reactive::blocking(move || {
                let request = DecompileRequest::default();
                let found =
                    uses::measure(&request, &source, &program, &baseline, &selector, &table)?;
                let fill = uses::fill(id, &found, &table, program.layout);
                let knowledge = match &fill.def {
                    Some(def) => document.edit_types(
                        document.revision(),
                        &program,
                        &format!("Auto fill {name} from {function}"),
                        &[kirin_app::knowledge::types::TypeEdit::Set(id, def.clone())],
                    )?,
                    None => (*document).clone(),
                };
                Ok::<_, String>((knowledge, fill.added, fill.conflicts))
            })
            .await;
            let app = App::get();
            let window = here.as_ref().map(|h| h.id());
            let (result, report) = match result {
                Ok((knowledge, added, conflicts)) => (Ok(knowledge), Some((added, conflicts))),
                Err(error) => (Err(error), None),
            };
            if let Some(error) = knowledge::finish(&image, result, false) {
                app.toasts.show(
                    window,
                    Tone::Error,
                    format!("Could not fill the structure: {error}"),
                );
                return;
            }
            let Some((added, conflicts)) = report else {
                return;
            };
            let tone = if conflicts.is_empty() {
                Tone::Info
            } else {
                Tone::Warning
            };
            app.toasts
                .show(window, tone, fill_report(added, &conflicts));
            if added > 0 {
                crate::windows::types::open(app, context, Some(id));
            }
        });
    }
}

/// Returns the report that Auto fill shows for what it did.
fn fill_report(added: usize, conflicts: &[String]) -> String {
    let mut message = match added {
        0 => "No new fields: every access matches a field".to_owned(),
        1 => "Added 1 field".to_owned(),
        n => format!("Added {n} fields"),
    };
    if !conflicts.is_empty() {
        message.push_str(&format!(
            ". {} access{} disagree{} with existing fields: {}",
            conflicts.len(),
            if conflicts.len() == 1 { "" } else { "es" },
            if conflicts.len() == 1 { "s" } else { "" },
            conflicts.join("; ")
        ));
    }
    message
}

#[cfg(test)]
mod tests {
    use super::fill_report;

    #[test]
    fn fill_reports_count_fields_and_conflicts() {
        assert_eq!(
            fill_report(0, &[]),
            "No new fields: every access matches a field"
        );
        assert_eq!(fill_report(1, &[]), "Added 1 field");
        assert_eq!(
            fill_report(2, &["a".into()]),
            "Added 2 fields. 1 access disagrees with existing fields: a"
        );
        assert_eq!(
            fill_report(0, &["a".into(), "b".into()]),
            "No new fields: every access matches a field. 2 accesses disagree with existing fields: a; b"
        );
    }
}
