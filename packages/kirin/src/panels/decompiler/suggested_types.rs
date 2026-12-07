//! Offers the records the decompiler recovered, named `struct_N`, for adoption as project types.
//!
//! Adopting a record also gives its type to the locals that used it.

use crate::state::App;
use crate::widgets::alerts::Tone;
use kirin_app::types::suggest::{self, Suggestion};
use zgui::prelude::*;

use crate::panels::decompiler::menu::Entry;
use crate::panels::decompiler::model::Decompiler;
use crate::project::knowledge;

/// Suggestions for one result and project revision.
#[derive(Default)]
pub(crate) struct Cache {
    key: Option<(kirin_core::Location, u64, u64)>,
    suggestions: Vec<Suggestion>,
}

impl Decompiler {
    /// Returns the records to offer for the shown result. The value updates when the result or the
    /// knowledge changes.
    pub(crate) fn suggestions(self) -> Vec<Suggestion> {
        let app = App::get();
        let Some(baseline) = self.baseline.get() else {
            return Vec::new();
        };
        if !self.editable() || self.source_closed.get() {
            return Vec::new();
        }
        let Some(context) = self.context.get() else {
            return Vec::new();
        };
        let Some(document) = app.hub.knowledge(&context.program.image) else {
            return Vec::new();
        };
        let key = (
            baseline.function.clone(),
            baseline.revision,
            document.revision(),
        );
        let cached = self.inner.with_value(|inner| {
            (inner.suggested.key.as_ref() == Some(&key))
                .then(|| inner.suggested.suggestions.clone())
        });
        if let Some(cached) = cached {
            return cached;
        }
        let table = document.types(&context.program);
        let layout = context.program.layout;
        let suggestions: Vec<Suggestion> = suggest::suggestions(&baseline, &table, layout)
            .into_iter()
            // A type already applied to every local that used the record.
            .filter(|suggestion| {
                suggestion.existing.is_none() || {
                    let (_, locals) = suggest::adoption(&baseline, suggestion, &table, layout);
                    locals.iter().any(|(variable, _, ty)| {
                        document
                            .local_type(&baseline.function, variable)
                            .is_none_or(|saved| saved.ty != *ty)
                    })
                }
            })
            .collect();
        self.inner.update_value(|inner| {
            inner.suggested = Cache {
                suggestions: suggestions.clone(),
                key: Some(key),
            }
        });
        suggestions
    }

    /// Returns the cached suggestions without tracking.
    pub(crate) fn suggestions_now(self) -> Vec<Suggestion> {
        self.inner
            .with_value(|inner| inner.suggested.suggestions.clone())
    }

    /// Returns the recovered types menu.
    pub(crate) fn suggestions_menu(self, suggestions: Vec<Suggestion>) -> Vec<Entry> {
        let mut entries = vec![Entry::Label("Recovered by the decompiler".into())];
        for suggestion in suggestions {
            let users = match suggestion.users.as_slice() {
                [] => String::new(),
                users => format!(", used by {}", users.join(", ")),
            };
            let label = if suggestion.existing.is_some() {
                format!(
                    "Use {} for {} (0x{:x} bytes{users})",
                    suggestion.def.name, suggestion.engine_name, suggestion.size
                )
            } else {
                format!(
                    "Adopt {} as {} (0x{:x} bytes{users})",
                    suggestion.engine_name, suggestion.def.name, suggestion.size
                )
            };
            entries.push(Entry::item(label, move || self.adopt(suggestion.clone())));
        }
        entries
    }

    fn adopt(self, suggestion: Suggestion) {
        let (Some(baseline), Some(context)) =
            (self.baseline.get_untracked(), self.context.get_untracked())
        else {
            return;
        };
        let image = context.program.image.clone();
        let Some(document) = knowledge::document(&image) else {
            return;
        };
        let program = context.program.clone();
        let table = document.types(&program);
        let (id, locals) = suggest::adoption(&baseline, &suggestion, &table, program.layout);
        let created = suggestion.existing.is_none();
        knowledge::set_busy(&image, true);
        let def = suggestion.def;
        let here = self.here();
        self.spawn(async move {
            let result = zgui::reactive::blocking(move || {
                document.adopt_type(document.revision(), &program, &baseline, id, def, &locals)
            })
            .await;
            match knowledge::finish(&image, result, false) {
                None if created => {
                    crate::windows::types::open(App::get(), context, Some(id));
                }
                None => {}
                Some(error) => App::get().toasts.show(
                    here.map(|h| h.id()),
                    Tone::Error,
                    format!("Could not adopt the type: {error}"),
                ),
            }
        });
    }
}
