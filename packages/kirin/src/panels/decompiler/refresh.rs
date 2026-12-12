//! Decompile targets and refresh.
//!
//! The decompiler decides what to decompile as the bound program view moves, and keeps the shown
//! text current.

use kirin_app::commands;
use std::sync::Arc;

use crate::state::App;
use kirin_app::decompile::{self, DecompileRequest};
use kirin_app::navigation::Binding;
use kirin_core::decompiler::DecompilerOutput;
use zgui::prelude::*;

use crate::panels::decompiler::model::Decompiler;
use crate::panels::decompiler::semantic_style;
use crate::panels::decompiler::status::{Status, empty_status};

/// Publishes the prototype in `result` to the listing heading of its function.
pub(crate) fn publish_signature(result: &DecompilerOutput) {
    let app = App::get();
    let Some(signature) = decompile::signature(&result.code) else {
        return;
    };
    let key = (
        result.function.image.clone(),
        result.function.virtual_address,
    );
    let unchanged = app
        .hub
        .signatures
        .with_untracked(|s| s.get(&key) == Some(&signature));
    if !unchanged {
        app.hub.signatures.update(|s| {
            s.insert(key, signature);
        });
    }
}

impl Decompiler {
    /// Decompiles again even when nothing changed. The Refresh button of the toolbar calls this.
    pub(crate) fn retry(self) {
        self.retry.update(|n| *n += 1);
    }

    /// Resolves the bound context and decompiles the function at its cursor.
    pub(crate) fn refresh(self) {
        let app = App::get();
        let retry_count = self.retry.get();
        // Background refreshes never overwrite an open draft.
        if self.edit.with(Option::is_some) {
            return;
        }
        let window = self.window.get();
        let binding = self.binding.get();
        let resolved = app.hub.sources.with(|sources| {
            app.hub.contexts.with(|contexts| {
                self.with_bound(|bound| {
                    bound.binding = binding.clone();
                    bound.refresh(sources, contexts, window.unwrap_or_default());
                    (
                        bound.binding.clone(),
                        bound.retained.clone(),
                        bound.source_closed,
                    )
                })
            })
        });
        let Some((binding_now, context, source_closed)) = resolved else {
            return;
        };
        if binding_now != binding {
            self.binding.set(binding_now);
        }
        if self.source_closed.get_untracked() != source_closed {
            self.source_closed.set(source_closed);
        }
        let changed_context = self.context.with_untracked(|old| match (old, &context) {
            (Some(old), Some(new)) => {
                !Arc::ptr_eq(&old.program, &new.program)
                    || old.source != new.source
                    || old.selection != new.selection
            }
            (None, None) => false,
            _ => true,
        });
        if changed_context {
            self.context.set(context.clone());
        }
        let retry = self.inner.try_update_value(|inner| {
            let retry = inner.retry_seen != retry_count;
            inner.retry_seen = retry_count;
            retry
        }) == Some(true);

        let knowledge = context
            .as_ref()
            .and_then(|c| app.hub.knowledge(&c.program.image));
        let annotation_revision = knowledge.as_ref().map(|k| k.revision());
        let previous_source = self.inner.with_value(|inner| inner.previous_source);
        self.inner
            .update_value(|inner| inner.previous_source = context.as_ref().map(|c| c.source));
        let owners = app.hub.selection_owners.get_value();
        let key = context.as_ref().and_then(|c| {
            self.result
                .with_untracked(|result| {
                    decompile::function_for_address(
                        &c.program,
                        c.address(),
                        result
                            .as_deref()
                            .filter(|_| previous_source == Some(c.source)),
                        owners.get(&c.source) == Some(&self.id),
                    )
                })
                .map(|entry| (c.program.image.clone(), c.program.revision, entry))
        });
        // Code outside every function is previewed from where it starts.
        let preview = context
            .as_ref()
            .filter(|_| key.is_none())
            .and_then(|c| decompile::preview(&c.program, knowledge.as_deref(), c.address()));
        let key = key.or_else(|| {
            let c = context.as_ref()?;
            let run = preview.as_ref()?;
            Some((c.program.image.clone(), c.program.revision, run.start))
        });
        // Without a function, the message depends on what the selection is. It changes as analysis
        // decodes more code.
        let empty = key.is_none().then(|| {
            let unclassified = context
                .as_ref()
                .zip(knowledge.as_ref())
                .is_some_and(|(c, k)| {
                    let location = c.program.location(c.address());
                    let revision = c.program.revision;
                    let cached = self.inner.with_value(|inner| {
                        inner.unclassified.as_ref().and_then(
                            |(old_location, old_revision, old_knowledge, value)| {
                                (*old_location == location
                                    && *old_revision == revision
                                    && *old_knowledge == k.revision())
                                .then_some(*value)
                            },
                        )
                    });
                    if let Some(value) = cached {
                        return value;
                    }
                    let value = decompile::manually_unclassified(&c.program, k, c.address());
                    self.inner.update_value(|inner| {
                        inner.unclassified = Some((location, revision, k.revision(), value))
                    });
                    value
                });
            empty_status(
                context.as_ref(),
                unclassified,
                app.keymap.label(&commands::DISASSEMBLE.id),
                app.keymap.label(&commands::CREATE_FUNCTION.id),
            )
        });
        let old_key = self.key.get_untracked();
        let old_annotations = self.inner.with_value(|inner| inner.annotation_revision);
        let old_preview = self.preview.get_untracked();
        if old_key == key
            && old_annotations == annotation_revision
            && !retry
            && (empty.is_none() || self.status.get_untracked() == empty)
            && old_preview.as_ref().map(|run| run.start) == preview.as_ref().map(|run| run.start)
        {
            return;
        }
        let inputs =
            context
                .as_ref()
                .zip(key.as_ref())
                .and_then(|(c, (_, _, entry))| match &preview {
                    Some(run) => Some(decompile::preview_inputs(&c.program, run)),
                    None => decompile::inputs(&c.program, *entry),
                });
        // Only the program revision moved. The result or the pending result is rebased to the new
        // revision so that it stays current and its references can still be followed.
        let same_inputs = self
            .inner
            .with_value(|inner| inputs.is_some() && inputs == inner.inputs);
        if !retry
            && old_annotations == annotation_revision
            && same_inputs
            && old_preview.is_some() == preview.is_some()
            && let (Some(old), Some(new)) = (&old_key, &key)
            && old.0 == new.0
            && old.2 == new.2
        {
            let revision = new.1;
            self.key.set(key.clone());
            if self.valid.get_untracked() {
                for signal in [self.result, self.baseline] {
                    let moved = signal
                        .with_untracked(|r| r.as_ref().is_some_and(|r| r.revision != revision));
                    if moved {
                        signal.update(|result| {
                            if let Some(result) = result {
                                decompile::rebase(Arc::make_mut(result), revision);
                            }
                        });
                    }
                }
            }
            return;
        }
        self.inner.update_value(|inner| {
            inner.inputs = inputs;
            inner.annotation_revision = annotation_revision;
        });
        self.preview.set(preview.clone());
        self.key.set(key.clone());
        let generation = self.generation.get_untracked() + 1;
        self.generation.set(generation);
        self.warnings_open.set(false);
        self.valid.set(false);
        if let Some(request) = self
            .inner
            .try_update_value(|inner| inner.request.take())
            .flatten()
        {
            request.cancel();
        }
        self.pending.set(false);
        let Some((_, _, function)) = key else {
            app.hub.set_activity(self.id, None);
            self.result.set(None);
            self.baseline.set(None);
            self.spans.set(Arc::new(Vec::new()));
            self.fields.set(Arc::new(Vec::new()));
            self.show_text("", 0..0, false);
            self.status.set(empty);
            return;
        };
        let context = context.expect("a function requires a context");
        app.hub.set_activity(self.id, None);
        let Some(source) = crate::panels::program::source(context.source) else {
            self.status.set(Some(Status::SourceUnavailable));
            return;
        };
        self.status.set(None);
        app.hub.set_activity(
            self.id,
            Some(
                if self.result.with_untracked(Option::is_some) {
                    "Refreshing decompiler (previous text shown)…"
                } else {
                    "Decompiling function…"
                }
                .into(),
            ),
        );
        let request = DecompileRequest::default();
        self.inner
            .update_value(|inner| inner.request = Some(request.clone()));
        self.pending.set(true);
        self.spawn(async move {
            let program = context.program.clone();
            let result = zgui::reactive::blocking(move || {
                let result = match preview {
                    Some(run) => request.run_preview(&source, &program, run, knowledge.as_deref()),
                    None => request.run_with_knowledge(
                        &source,
                        &program,
                        function,
                        knowledge.as_deref(),
                    ),
                };
                result.map(|output| {
                    let spans = semantic_style::spans(&output.display, Some(&program));
                    (output, spans)
                })
            })
            .await;
            if self.generation.try_get_untracked() != Some(generation) {
                return;
            }
            self.finish_decompile(result);
        });
    }

    /// Shows a decompilation that finished for the current generation.
    fn finish_decompile(
        self,
        result: Result<
            (decompile::Decompilation, Vec<semantic_style::Span>),
            impl std::fmt::Display,
        >,
    ) {
        let app = App::get();
        self.inner.update_value(|inner| inner.request = None);
        self.pending.set(false);
        app.hub.set_activity(self.id, None);
        let (mut result, spans) = match result {
            Ok(done) => done,
            Err(error) => {
                self.status.set(Some(Status::Failed(error.to_string())));
                return;
            }
        };
        // The program may have moved on with the same inputs while this ran, so the result is
        // rebased to the revision of the current key.
        if let Some((_, revision, _)) = self.key.get_untracked() {
            decompile::rebase(&mut result.baseline, revision);
            decompile::rebase(&mut result.display, revision);
        }
        let display = result.display;
        self.fields.set(Arc::new(
            decompile::fields::local_fields(&display).unwrap_or_default(),
        ));
        // The place of the reader is kept when the same function comes back.
        let cursor = self.cursor();
        let retained = self.result.with_untracked(|previous| {
            previous
                .as_ref()
                .filter(|previous| previous.function == display.function)
                .map(|previous| {
                    previous
                        .addresses_for_selection(cursor..cursor)
                        .into_iter()
                        .find_map(|address| display.mapped_ranges(address).first().map(|r| r.start))
                        .unwrap_or_else(|| floor_char_boundary(&display.code, cursor))
                })
        });
        let position = retained.unwrap_or(0);
        self.baseline.set(Some(Arc::new(result.baseline)));
        self.spans.set(Arc::new(spans));
        if retained.is_none()
            && let Some(handle) = self.editor.get_untracked()
        {
            handle.command(zgui_editor::Command::Scroll(
                zgui_editor::ScrollCmd::ToExact {
                    line: 0.0,
                    x_px: 0.0,
                },
            ));
        }
        self.show_text(&display.code, position..position, false);
        // A preview has no function, so its prototype is not published.
        if self.preview.with_untracked(Option::is_none) {
            publish_signature(&display);
        }
        let program = self
            .context
            .with_untracked(|c| c.as_ref().map(|c| c.program.clone()));
        self.type_scope
            .update_value(|scope| scope.show(program, &display));
        self.result.set(Some(Arc::new(display)));
        self.valid.set(true);
        if retained.is_none() {
            self.inner
                .update_value(|inner| inner.synced_selection = None);
        }
    }

    /// Shows the selection of the program view in the editor when it changed there.
    pub(crate) fn sync_from_program(self) {
        let app = App::get();
        let current = self.is_current();
        let editing = self.edit.with(Option::is_some);
        let closed = self.source_closed.get();
        let pinned = self.binding.with(|b| matches!(b, Binding::Pinned { .. }));
        if !current || editing || closed || pinned {
            return;
        }
        let Some((source, selection)) = self
            .context
            .with(|c| c.as_ref().map(|c| (c.source, c.selection.clone())))
        else {
            return;
        };
        let owner = app
            .hub
            .selection_owners
            .with_value(|owners| owners.get(&source).copied());
        let target = (source, selection.clone(), owner);
        let synced = self
            .inner
            .with_value(|inner| inner.synced_selection.as_ref() == Some(&target));
        if synced {
            return;
        }
        self.inner
            .update_value(|inner| inner.synced_selection = Some(target));
        let ranges = self.result.with_untracked(|result| {
            result
                .as_ref()
                .map(|r| r.ranges_for_selection(&selection))
                .unwrap_or_default()
        });
        let cursor = self.cursor();
        let position = if ranges.iter().any(|r| r.contains(&cursor)) {
            cursor
        } else {
            ranges.first().map_or(cursor, |r| r.start)
        };
        // Incoming program selections replace any independent editor selection.
        self.select_text(position..position, false, false);
    }

    /// Tells the program view that the selection of the editor moved when the editor owns the
    /// gesture.
    pub(crate) fn sync_to_program(self, text_selection: std::ops::Range<usize>) {
        let app = App::get();
        if self.edit.with_untracked(Option::is_some)
            || !self.focused.get_untracked()
            || !self.current_untracked()
            || self.source_closed.get_untracked()
            || self.pinned()
        {
            return;
        }
        // The context is resolved again, because a source may have changed since the last refresh.
        let window = self.window.get_untracked().unwrap_or_default();
        let context = app.hub.sources.with_untracked(|sources| {
            app.hub.contexts.with_untracked(|contexts| {
                self.with_bound(|bound| {
                    bound.refresh(sources, contexts, window);
                    bound.retained.clone()
                })
            })
        });
        let (Some(Some(context)), Some(result)) = (context, self.result.get_untracked()) else {
            return;
        };
        let owners = app.hub.selection_owners.get_value();
        if result.function.image != context.program.image
            || result.revision != context.program.revision
            || decompile::function_for_address(
                &context.program,
                context.address(),
                Some(&result),
                owners.get(&context.source) == Some(&self.id),
            ) != Some(result.function.virtual_address)
            || crate::panels::program::model(context.source).is_none()
        {
            return;
        }
        let selection = decompile::selection_for_text(&result, &context.program, text_selection)
            .unwrap_or_else(|| {
                kirin_core::Selection::Object(context.program.location(context.address()))
            });
        self.inner.update_value(|inner| {
            inner.synced_selection = Some((context.source, selection.clone(), Some(self.id)))
        });
        crate::panels::program::select(context.source, selection);
        app.hub.selection_owners.update_value(|owners| {
            owners.insert(context.source, self.id);
        });
    }
}

/// Returns `offset` moved back to a character boundary of `text` and clamped to its length.
pub(crate) fn floor_char_boundary(text: &str, offset: usize) -> usize {
    let mut position = offset.min(text.len());
    while !text.is_char_boundary(position) {
        position -= 1;
    }
    position
}
