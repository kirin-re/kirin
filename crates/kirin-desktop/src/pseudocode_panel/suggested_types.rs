//! Records the decompiler recovered (`struct_N`), offered for adoption as
//! project types. Adopting one also types the locals that used it.
use super::*;
use kirin_application::types::suggest::{self, Suggestion};

/// Suggestions for one result and project revision.
#[derive(Default)]
pub(super) struct Cache {
    key: Option<(kirin_domain::Location, u64, u64)>,
    suggestions: Vec<Suggestion>,
}

impl PseudocodePanel {
    pub(super) fn suggestions(&mut self, cx: &App) -> Vec<Suggestion> {
        let (Some(baseline), Some(context)) = (&self.baseline, &self.state.retained) else {
            return Vec::new();
        };
        if !self.is_current() || self.state.source_closed {
            return Vec::new();
        }
        let Some(document) = crate::knowledge_ui::snapshot(&context.program.image, cx) else {
            return Vec::new();
        };
        let key = (
            baseline.function.clone(),
            baseline.revision,
            document.revision(),
        );
        if self.suggested.key.as_ref() != Some(&key) {
            let table = document.types(&context.program);
            let layout = context.program.layout;
            let suggestions = suggest::suggestions(baseline, &table, layout)
                .into_iter()
                // A type already applied to every local that used the record.
                .filter(|suggestion| {
                    suggestion.existing.is_none() || {
                        let (_, locals) = suggest::adoption(baseline, suggestion, &table, layout);
                        locals.iter().any(|(variable, _, ty)| {
                            document
                                .local_type(&baseline.function, variable)
                                .is_none_or(|saved| saved.ty != *ty)
                        })
                    }
                })
                .collect();
            self.suggested = Cache {
                suggestions,
                key: Some(key),
            };
        }
        self.suggested.suggestions.clone()
    }

    pub(super) fn suggestions_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let suggestions = self.suggestions(cx);
        if suggestions.is_empty() {
            return None;
        }
        let weak = cx.entity().downgrade();
        let count = suggestions.len();
        Some(
            Button::new("decompiler-suggested-types")
                .small()
                .ghost()
                .icon(gpui_kit::assets::IconName::Braces)
                .label(count.to_string())
                .tooltip(if count == 1 {
                    "1 recovered type to adopt".to_owned()
                } else {
                    format!("{count} recovered types to adopt")
                })
                .accessibility_label(format!("{count} suggested types"))
                .disabled(self.saving || self.edit_state.is_some())
                .dropdown_menu(move |mut menu, _, _| {
                    menu = menu.label("Recovered by the decompiler");
                    for suggestion in &suggestions {
                        let weak = weak.clone();
                        let users = match suggestion.users.as_slice() {
                            [] => String::new(),
                            users => format!(", used by {}", users.join(", ")),
                        };
                        let suggestion = suggestion.clone();
                        menu = menu.item(
                            PopupMenuItem::new(if suggestion.existing.is_some() {
                                format!(
                                    "Use {} for {} (0x{:x} bytes{users})",
                                    suggestion.def.name, suggestion.engine_name, suggestion.size
                                )
                            } else {
                                format!(
                                    "Adopt {} as {} (0x{:x} bytes{users})",
                                    suggestion.engine_name, suggestion.def.name, suggestion.size
                                )
                            })
                            .on_click(move |_, window, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.adopt(suggestion.clone(), window, cx)
                                });
                            }),
                        );
                    }
                    menu
                })
                .into_any_element(),
        )
    }

    fn adopt(&mut self, suggestion: Suggestion, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(baseline), Some(context)) = (self.baseline.clone(), self.state.retained.clone())
        else {
            return;
        };
        let image = context.program.image.clone();
        let Some(document) = crate::knowledge_ui::snapshot(&image, cx) else {
            return;
        };
        if !crate::knowledge_ui::ready(&image, cx) {
            return;
        }
        let program = context.program.clone();
        let table = document.types(&program);
        let (id, locals) = suggest::adoption(&baseline, &suggestion, &table, program.layout);
        let created = suggestion.existing.is_none();
        panel_hub::hub(cx).update(cx, |hub, cx| {
            if let Some(state) = hub.knowledge.get_mut(&image) {
                state.busy = true;
            }
            cx.notify();
        });
        let def = suggestion.def;
        let work = cx.background_executor().spawn(async move {
            document.adopt_type(document.revision(), &program, &baseline, id, def, &locals)
        });
        cx.spawn_in(window, async move |_, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                match crate::knowledge_ui::finish(&image, result, false, cx) {
                    None if created => crate::types_ui::open(context, Some(id), cx),
                    None => {}
                    Some(error) => crate::alerts::toast(
                        window,
                        crate::alerts::Tone::Error,
                        format!("Could not adopt the type: {error}"),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }
}
