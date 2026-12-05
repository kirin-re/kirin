//! Creates or fills a structure from the uses of a decompiler local.
//!
//! These are the equivalents of Ghidra's *Auto Create Structure* and *Auto Fill in Structure*.
//! The function is decompiled again with the local typed as `void *`, and the offsets
//! that the local reads and writes become fields.

use super::*;
use kirin_app::types::uses;
use kirin_core::types::{TypeExpr, TypeId, TypeKind};

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = decompiler, no_json)]
pub(super) struct CreateStructure {
    pub(super) offset: usize,
    pub(super) generation: u64,
}

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = decompiler, no_json)]
pub(super) struct AutoFill {
    pub(super) offset: usize,
    pub(super) generation: u64,
}

impl DecompilerPanel {
    /// Returns the user structure that a local points at, with its name.
    ///
    /// The pointer type comes from the saved local type, or otherwise from the
    /// matching parameter in the saved signature.
    pub(super) fn pointed_structure(
        &self,
        variable: &kirin_core::decompiler::Variable,
        cx: &App,
    ) -> Option<(TypeId, String)> {
        let context = self.state.retained.as_ref()?;
        let baseline = self.baseline.as_ref()?;
        let document = crate::project::knowledge::snapshot(&context.program.image, cx)?;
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

    /// Returns the path of the binary open in the source program view.
    pub(super) fn source(&self, cx: &App) -> Option<std::path::PathBuf> {
        let context = self.state.retained.as_ref()?;
        panel_hub::hub(cx)
            .read(cx)
            .views
            .get(&context.source)
            .and_then(|view| view.upgrade())
            .and_then(|view| view.read(cx).source().cloned())
    }

    pub(super) fn create_structure(
        &mut self,
        action: &CreateStructure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.generation != self.generation {
            return;
        }
        let (Some((variable, selector)), Some(context), Some(baseline), Some(source)) = (
            self.local_at(action.offset),
            self.state.retained.clone(),
            self.baseline.clone(),
            self.source(cx),
        ) else {
            return;
        };
        let image = context.program.image.clone();
        let Some(document) = crate::project::knowledge::snapshot(&image, cx) else {
            return;
        };

        if !crate::project::knowledge::ready(&image, cx) {
            return;
        }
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
        busy(&image, cx);
        let request = DecompileRequest::default();
        let work = cx.background_executor().spawn(async move {
            let found = uses::measure(&request, &source, &program, &baseline, &selector, &table)?;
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
        });
        cx.spawn_in(window, async move |_, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                match crate::project::knowledge::finish(&image, result, false, cx) {
                    None => crate::windows::types::open(context, Some(id), cx),
                    Some(error) => crate::widgets::alerts::toast(
                        window,
                        crate::widgets::alerts::Tone::Error,
                        format!("Could not create the structure: {error}"),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    pub(super) fn auto_fill(
        &mut self,
        action: &AutoFill,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.generation != self.generation {
            return;
        }
        let (Some((variable, selector)), Some(context), Some(baseline), Some(source)) = (
            self.local_at(action.offset),
            self.state.retained.clone(),
            self.baseline.clone(),
            self.source(cx),
        ) else {
            return;
        };
        let Some((id, name)) = self.pointed_structure(&variable, cx) else {
            return;
        };
        let image = context.program.image.clone();
        let Some(document) = crate::project::knowledge::snapshot(&image, cx) else {
            return;
        };

        if !crate::project::knowledge::ready(&image, cx) {
            return;
        }
        let program = context.program.clone();
        let table = document.types(&program);
        busy(&image, cx);
        let request = DecompileRequest::default();
        let function = baseline.name.clone();
        let work = cx.background_executor().spawn(async move {
            let found = uses::measure(&request, &source, &program, &baseline, &selector, &table)?;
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
        });
        cx.spawn_in(window, async move |_, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                let (result, report) = match result {
                    Ok((knowledge, added, conflicts)) => (Ok(knowledge), Some((added, conflicts))),
                    Err(error) => (Err(error), None),
                };

                if let Some(error) = crate::project::knowledge::finish(&image, result, false, cx) {
                    crate::widgets::alerts::toast(
                        window,
                        crate::widgets::alerts::Tone::Error,
                        format!("Could not fill the structure: {error}"),
                        cx,
                    );
                    return;
                }
                let Some((added, conflicts)) = report else {
                    return;
                };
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
                crate::widgets::alerts::toast(
                    window,
                    if conflicts.is_empty() {
                        crate::widgets::alerts::Tone::Info
                    } else {
                        crate::widgets::alerts::Tone::Warning
                    },
                    message,
                    cx,
                );

                if added > 0 {
                    crate::windows::types::open(context, Some(id), cx);
                }
            });
        })
        .detach();
    }
}

fn busy(image: &str, cx: &mut App) {
    panel_hub::hub(cx).update(cx, |hub, cx| {
        if let Some(state) = hub.knowledge.get_mut(image) {
            state.busy = true;
        }
        cx.notify();
    });
}
