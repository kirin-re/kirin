//! Context of dependent panels.
//!
//! Kirin tracks which program and selection each dependent panel shows.
//!
//! Dependent panels (e.g. the decompiler and References) show information about the
//! selection in a program panel. Each one has a `Binding` that picks the program panel to follow.
//! The panel stores the last context that it showed.

use crate::navigation::{Binding, PanelId, Sources, WindowId};
use kirin_core::{Selection, program::Program};
use std::{collections::BTreeMap, sync::Arc};

/// Program and selection that a program panel publishes to its dependent panels.
#[derive(Clone)]
pub struct ProgramContext {
    /// Program panel that published this context.
    pub source: PanelId,

    /// Program snapshot that the selection belongs to.
    pub program: Arc<Program>,

    /// Reference index of `program`.
    pub references: Arc<crate::references::Index>,

    /// Selection in `program` that the dependent panels show.
    pub selection: Selection,
}

impl ProgramContext {
    /// Returns the virtual address of the selection.
    pub fn address(&self) -> u64 {
        self.selection.location().virtual_address
    }
}

/// Context that a dependent panel shows, with the binding that chooses it.
pub struct BoundContext {
    /// Binding that chooses the program panel to follow.
    pub binding: Binding,

    /// Context that the panel shows. It is kept after its source panel closes.
    pub retained: Option<ProgramContext>,

    /// If true, the program panel behind `retained` has closed.
    pub source_closed: bool,
}

impl Default for BoundContext {
    fn default() -> Self {
        Self {
            binding: Binding::FollowActive,
            retained: None,
            source_closed: false,
        }
    }
}

impl BoundContext {
    /// Updates `retained` and `source_closed` from the current program panels.
    ///
    /// This runs when program panels open, close, activate, or change selection. Focus changes in
    /// ordinary controls do not trigger it.
    ///
    /// - A pinned binding restores its selection from a context with the same image, address space,
    ///   and revision. Without such a context, the panel keeps its current content.
    /// - Other bindings take the context of the panel that they resolve to. If that panel is gone,
    ///   the previous context is kept and `source_closed` is set.
    pub fn refresh(
        &mut self,
        sources: &Sources,
        contexts: &BTreeMap<PanelId, ProgramContext>,
        window: WindowId,
    ) {
        // A `FollowView` binding shows its retained content while a restored layout
        // registers its panels asynchronously. Once the window has an active panel
        // with a context, the binding switches to `FollowActive`.
        if matches!(self.binding, Binding::FollowView(_))
            && sources
                .resolve(&Binding::FollowActive, window)
                .is_some_and(|source| contexts.contains_key(&source))
        {
            self.binding = Binding::FollowActive;
        }
        if let Binding::Pinned {
            selection,
            revision,
        } = &self.binding
        {
            if self.retained.is_none() {
                let location = selection.location();
                if let Some(context) = contexts.values().find(|context| {
                    context.program.image == location.image
                        && context.program.address_space == location.address_space
                        && context.program.revision == *revision
                }) {
                    let mut restored = context.clone();
                    restored.selection = selection.clone();
                    self.retained = Some(restored);
                }
            }
            self.source_closed = self.retained.as_ref().is_some_and(|context| {
                !sources.programs.contains_key(&context.source)
                    || !contexts.contains_key(&context.source)
            });
            return;
        }
        if let Some(id) = sources.resolve(&self.binding, window)
            && let Some(context) = contexts.get(&id)
        {
            self.retained = Some(context.clone());
            self.source_closed = false;
        } else {
            self.source_closed = self.retained.is_some();
        }
    }

    /// Links the panel to the active program panel, or pins the retained selection.
    ///
    /// Unlinking does nothing if the panel has no retained context.
    pub fn set_linked(&mut self, linked: bool) {
        if linked {
            self.binding = Binding::FollowActive;
        } else if let Some(context) = &self.retained {
            self.binding = Binding::Pinned {
                selection: context.selection.clone(),
                revision: context.program.revision,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linking_follows_active_program_and_unlinking_freezes_the_snapshot() {
        let program = Arc::new(kirin_core::program::sample());
        let context = |source, address| ProgramContext {
            references: Arc::new(crate::references::Index::new(&program)),
            source,
            program: program.clone(),
            selection: Selection::Object(program.location(address)),
        };
        let mut contexts = BTreeMap::from([(1, context(1, 0x1000)), (2, context(2, 0x1040))]);
        let mut sources = Sources::default();
        let mut bound = BoundContext {
            binding: Binding::FollowView(1),
            retained: Some(context(1, 0x1000)),
            source_closed: false,
        };

        // Restoring a fixed-source panel does not clear its content while program
        // registration and activation have not yet completed.
        bound.refresh(&sources, &BTreeMap::new(), 1);
        assert_eq!(bound.retained.as_ref().unwrap().address(), 0x1000);
        sources.programs.extend([(1, 1), (2, 1)]);
        sources.activate_program(2);
        bound.refresh(&sources, &contexts, 1);
        assert_eq!(bound.binding, Binding::FollowActive);
        assert_eq!(bound.retained.as_ref().unwrap().source, 2);
        bound.set_linked(false);
        sources.activate_program(1);
        contexts.get_mut(&2).unwrap().selection = Selection::Object(program.location(0x1001));
        bound.refresh(&sources, &contexts, 1);
        assert_eq!(bound.retained.as_ref().unwrap().address(), 0x1040);
        bound.set_linked(true);
        bound.refresh(&sources, &contexts, 1);
        assert_eq!(bound.retained.as_ref().unwrap().source, 1);
        assert_eq!(bound.retained.as_ref().unwrap().address(), 0x1000);

        // Ordinary controls cannot change Sources::last_active.
        bound.refresh(&sources, &contexts, 1);
        assert_eq!(bound.retained.as_ref().unwrap().source, 1);
    }

    #[test]
    fn restored_pin_requires_its_original_revision() {
        let program = Arc::new(kirin_core::program::sample());
        let selection = Selection::Object(program.location(0x1000));
        let mut bound = BoundContext {
            binding: Binding::Pinned {
                selection: selection.clone(),
                revision: 2,
            },
            ..Default::default()
        };
        let contexts = BTreeMap::from([(
            1,
            ProgramContext {
                references: Arc::new(crate::references::Index::new(&program)),
                source: 1,
                program,
                selection,
            },
        )]);
        bound.refresh(&Sources::default(), &contexts, 1);
        assert!(bound.retained.is_none());
        if let Binding::Pinned { revision, .. } = &mut bound.binding {
            *revision = 1;
        }

        bound.refresh(&Sources::default(), &contexts, 1);
        assert_eq!(bound.retained.as_ref().unwrap().address(), 0x1000);
    }

    #[test]
    fn pinned_source_closure_is_reported_without_rebinding_or_losing_snapshot() {
        let program = Arc::new(kirin_core::program::sample());
        let mut sources = Sources::default();
        sources.programs.insert(1, 1);
        sources.activate_program(1);
        let original = ProgramContext {
            references: Arc::new(crate::references::Index::new(&program)),
            source: 1,
            program: program.clone(),
            selection: Selection::Object(program.location(0x1000)),
        };
        let mut contexts = BTreeMap::from([(1, original.clone())]);
        let mut bound = BoundContext::default();
        bound.refresh(&sources, &contexts, 1);
        bound.set_linked(false);
        assert!(!bound.source_closed);

        sources.close(1);
        contexts.remove(&1);
        sources.programs.insert(2, 1);
        sources.activate_program(2);
        contexts.insert(
            2,
            ProgramContext {
                references: Arc::new(crate::references::Index::new(&program)),
                source: 2,
                program: program.clone(),
                selection: Selection::Object(program.location(0x1040)),
            },
        );

        bound.refresh(&sources, &contexts, 1);
        assert!(bound.source_closed);
        let retained = bound.retained.as_ref().unwrap();
        assert_eq!(retained.source, 1);
        assert_eq!(retained.address(), 0x1000);
        assert!(Arc::ptr_eq(&retained.program, &program));

        // Reattaching a surviving handle during layout recovery clears the warning.
        sources.programs.insert(1, 1);
        contexts.insert(1, original);
        bound.refresh(&sources, &contexts, 1);
        assert!(!bound.source_closed);
        assert_eq!(bound.retained.as_ref().unwrap().address(), 0x1000);

        bound.binding = Binding::FollowActive;
        bound.refresh(&sources, &contexts, 1);
        assert_eq!(bound.retained.as_ref().unwrap().source, 2);
        assert_eq!(bound.retained.as_ref().unwrap().address(), 0x1040);
    }

    #[test]
    fn pinned_and_closed_source_content_is_retained() {
        let program = Arc::new(kirin_core::program::sample());
        let mut sources = Sources::default();
        sources.programs.insert(1, 1);
        sources.activate_program(1);
        let mut contexts = BTreeMap::from([(
            1,
            ProgramContext {
                references: Arc::new(crate::references::Index::new(&program)),
                source: 1,
                program: program.clone(),
                selection: Selection::Object(program.location(0x1000)),
            },
        )]);
        let mut bound = BoundContext::default();
        bound.refresh(&sources, &contexts, 1);
        bound.set_linked(false);
        contexts.get_mut(&1).unwrap().selection = Selection::Object(program.location(0x1040));
        bound.refresh(&sources, &contexts, 1);
        assert_eq!(bound.retained.as_ref().unwrap().address(), 0x1000);
        bound.set_linked(true);
        bound.refresh(&sources, &contexts, 1);
        assert_eq!(bound.retained.as_ref().unwrap().address(), 0x1040);
        sources.close(1);
        contexts.remove(&1);
        bound.refresh(&sources, &contexts, 1);
        assert!(bound.source_closed);
        assert_eq!(bound.retained.as_ref().unwrap().address(), 0x1040);
    }
}
