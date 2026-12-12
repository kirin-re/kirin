//! Records recovered by the engine, offered as project types.
//!
//! Adopting a record also gives its type to the locals that used it.

use crate::state::App;
use crate::widgets::alerts::Tone;
use kirin_app::types::suggest::{self, Suggestion};
use zgui::prelude::*;

use crate::panels::decompiler::menu::Entry;
use crate::panels::decompiler::model::Decompiler;
use crate::project::knowledge;

/// Cache of the suggestions for one result and project revision.
#[derive(Default)]
pub(crate) struct Cache {
    /// Inputs for which `suggestions` were computed. A change to any of them makes the cache stale.
    key: Option<(kirin_core::Location, u64, u64)>,
    suggestions: Vec<Suggestion>,
}

impl Decompiler {
    /// Returns the records to offer for the shown result.
    ///
    /// The read tracks the result and knowledge, so a view that calls this function updates
    /// when either changes.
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
            // An existing type is hidden if every local that uses the record already has it.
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
    pub(crate) fn suggestions_untracked(self) -> Vec<Suggestion> {
        self.inner
            .with_value(|inner| inner.suggested.suggestions.clone())
    }

    /// Returns one menu entry per suggestion. Each entry adopts the record or uses the matching
    /// type.
    pub(crate) fn suggestions_menu(self, suggestions: Vec<Suggestion>) -> Vec<Entry> {
        let mut entries = vec![Entry::Label(tr!("decompiler-recovered-by-decompiler"))];
        for suggestion in suggestions {
            entries.push(Entry::item(label(&suggestion), move || {
                self.adopt(suggestion.clone())
            }));
        }
        entries
    }

    /// Returns the entry that adopts the recovered record at `offset`, if there is one.
    ///
    /// The record is at `offset` when the code shows its name, one of its field names, or a local
    /// that uses it there.
    pub(crate) fn adopt_entry(self, offset: usize) -> Option<Entry> {
        let (result, baseline) = (self.result.get_untracked()?, self.baseline.get_untracked()?);
        let suggestions = self.suggestions_untracked();
        let suggestion = suggest::recovered_at(&result, &baseline, &suggestions, offset)
            .or_else(|| {
                let local = self.local_at(offset)?;
                suggestions
                    .iter()
                    .find(|s| s.users.contains(&local.selector))
            })?
            .clone();
        Some(Entry::item(label(&suggestion), move || {
            self.adopt(suggestion.clone())
        }))
    }

    /// Gives the type of the record of the suggestion to the locals that used the record.
    ///
    /// If this creates a type, the Types window opens for it.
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
        let def = suggestion.def;
        let here = self.here();
        let edit = knowledge::edit(&image, move || {
            document.adopt_type(document.revision(), &program, &baseline, id, def, &locals)
        });
        self.spawn(async move {
            match edit.await {
                Ok(()) if created => {
                    crate::windows::types::open(context, Some(id));
                }
                Ok(()) => {}
                Err(error) => App::get().toasts.show(
                    here.map(|h| h.id()),
                    Tone::Error,
                    tr!("decompiler-adopt-type-failed", error = error),
                ),
            }
        });
    }
}

/// Returns the menu label that offers to adopt the record of `suggestion` or to use its match.
fn label(suggestion: &Suggestion) -> String {
    let size = format!("{:#x}", suggestion.size);
    let (ours, engine) = (
        suggestion.def.name.as_str(),
        suggestion.engine_name.as_str(),
    );
    let users = suggestion.users.join(", ");
    match (suggestion.existing.is_some(), users.is_empty()) {
        (true, true) => {
            tr!(
                "decompiler-use-type",
                ours = ours,
                engine = engine,
                size = size
            )
        }
        (true, false) => tr!(
            "decompiler-use-type-users",
            ours = ours,
            engine = engine,
            size = size,
            users = users,
        ),
        (false, true) => {
            tr!(
                "decompiler-adopt-type",
                ours = ours,
                engine = engine,
                size = size
            )
        }
        (false, false) => tr!(
            "decompiler-adopt-type-users",
            ours = ours,
            engine = engine,
            size = size,
            users = users,
        ),
    }
}
