//! Bound sidebar panels.
//!
//! A sidebar panel follows a program view and shows its context.

use std::sync::Arc;

use crate::state::App;
use crate::state::hub::WindowKey;
use crate::state::reactive::Shared;
use crate::widgets::source_menu::{SourceMode, SourceState};
use kirin_app::context::{BoundContext, ProgramContext};
use kirin_app::navigation::Binding;
use kirin_core::program::Program;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

/// Resolves the binding of a sidebar panel to the program context that it shows.
///
/// A linked panel follows the active program view of its window. An unlinked panel keeps the
/// selection and program revision that it had when it was unlinked.
#[derive(Copy, Clone)]
pub struct Bound {
    pub binding: RwSignal<Binding, LocalStorage>,
    /// Main window that contains the panel, as the workspace reports it.
    pub window: RwSignal<Option<WindowKey>, LocalStorage>,
    /// Context that the panel shows. It is the context of the followed view, or the last context
    /// kept after that view closed.
    pub retained: RwSignal<Option<ProgramContext>, LocalStorage>,
    /// If true, the program view of the retained context has closed.
    pub source_closed: RwSignal<bool, LocalStorage>,
    /// Program of the retained context, compared by identity.
    pub program: Memo<Option<Shared<Program>>>,
    /// Address of the retained context.
    pub address: Memo<u64>,
}

impl Bound {
    /// Creates a bound panel that follows `binding`.
    ///
    /// Following stops when the current reactive owner is cleaned up.
    pub fn new(binding: Binding) -> Self {
        let app = App::get();
        let binding = RwSignal::new_local(binding);
        let window = RwSignal::new_local(None::<WindowKey>);
        let retained = RwSignal::new_local(None::<ProgramContext>);
        let source_closed = RwSignal::new_local(false);
        let state = StoredValue::new_local(BoundContext::default());
        let effect = RenderEffect::new(move |_| {
            let current = binding.get();
            let window = window.get().unwrap_or_default();
            let (context, closed, canonical) = app.hub.sources.with(|sources| {
                app.hub.contexts.with(|contexts| {
                    state.update_value(|state| {
                        state.binding = current.clone();
                        state.refresh(sources, contexts, window);
                    });
                    state.with_value(|s| (s.retained.clone(), s.source_closed, s.binding.clone()))
                })
            });
            if canonical != current {
                binding.set(canonical);
            }
            let unchanged = retained.with_untracked(|old| match (old, &context) {
                (Some(old), Some(new)) => same(old, new),
                (None, None) => true,
                _ => false,
            });
            if !unchanged {
                retained.set(context);
            }
            if source_closed.get_untracked() != closed {
                source_closed.set(closed);
            }
        });
        on_cleanup_local(move || drop(effect));
        let program = Memo::new(move |_| {
            retained.with(|c| c.as_ref().map(|c| Shared::new(Arc::clone(&c.program))))
        });
        let address =
            Memo::new(move |_| retained.with(|c| c.as_ref().map_or(0, ProgramContext::address)));
        Self {
            binding,
            window,
            retained,
            source_closed,
            program,
            address,
        }
    }

    /// Returns `true` if the panel no longer follows the active program view.
    pub fn pinned(self) -> bool {
        self.binding.with(|b| matches!(b, Binding::Pinned { .. }))
    }

    /// Links the panel to the active program view, or pins it to the retained selection.
    ///
    /// Unlinking does nothing if the panel has no retained context.
    pub fn set_linked(self, linked: bool) {
        let mut state = BoundContext {
            binding: self.binding.get_untracked(),
            retained: self.retained.get_untracked(),
            source_closed: self.source_closed.get_untracked(),
        };
        state.set_linked(linked);
        self.binding.set(state.binding);
    }

    /// Returns the state that the Follow and Unfollow controls show.
    pub fn source_state(self) -> SourceState {
        SourceState {
            pinned: self.pinned(),
            retained: self
                .retained
                .with(|c| c.as_ref().map(|c| (c.program.name.clone(), c.address()))),
            source_closed: self.source_closed.get(),
        }
    }

    /// Applies the Follow or Unfollow choice of a source toggle.
    pub fn apply(self, mode: SourceMode) {
        self.set_linked(mode == SourceMode::Linked);
    }

    /// Returns the retained context without tracking.
    pub fn context(self) -> Option<ProgramContext> {
        self.retained.get_untracked()
    }
}

/// Returns `true` if two contexts have the same source and selection, and point to the same program
/// and references.
fn same(a: &ProgramContext, b: &ProgramContext) -> bool {
    a.source == b.source
        && Arc::ptr_eq(&a.program, &b.program)
        && Arc::ptr_eq(&a.references, &b.references)
        && a.selection == b.selection
}
