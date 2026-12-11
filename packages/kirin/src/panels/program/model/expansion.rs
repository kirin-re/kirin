//! Expands and collapses folds, which cover padding, arrays and items with a type the user set.
//!
//! The listing is reshaped on a worker while the current listing stays usable. When the user
//! toggles folds quickly, the toggles are combined and the latest one wins. Which folds are open is
//! view state and never becomes project knowledge.

use std::collections::BTreeMap;
use std::sync::Arc;

use kirin_app::program_view::linear::FoldKind;
use zgui::prelude::*;

use super::ProgramModel;

/// The toggles waiting to be applied, by fold kind and start: expanded or not.
#[derive(Default)]
pub(crate) struct State {
    choices: BTreeMap<(FoldKind, u64), bool>,
    generation: u64,
    running: bool,
    image: Option<(String, String)>,
}

impl State {
    fn toggle(&mut self, key: (FoldKind, u64), visible: bool) {
        let expanded = self.choices.get(&key).copied().unwrap_or(visible);
        self.choices.insert(key, !expanded);
        self.generation += 1;
    }
}

#[derive(Copy, Clone)]
pub struct Expansion {
    state: StoredValue<State, LocalStorage>,
}

impl Expansion {
    pub(super) fn new() -> Self {
        Self {
            state: StoredValue::new_local(State::default()),
        }
    }
}

impl ProgramModel {
    /// Expands or collapses the fold of `kind` that holds `address`.
    pub fn toggle_fold(self, kind: FoldKind, address: u64) {
        let (item, image) = self.view.with_untracked(|v| {
            let item = v.listing.fold_at(kind, address);
            (
                item,
                (v.program.image.clone(), v.program.address_space.clone()),
            )
        });
        let Some((range, expanded)) = item else {
            return;
        };
        self.expansion.state.update_value(|state| {
            if state.image.as_ref() != Some(&image) {
                state.choices.clear();
                state.image = Some(image);
            }
            state.toggle((kind, range.start), expanded);
        });
        self.prepare_expansion();
    }

    fn prepare_expansion(self) {
        let state = self.expansion.state;
        let (image, space, view) = self.view.with_untracked(|v| {
            (
                v.program.image.clone(),
                v.program.address_space.clone(),
                v.clone(),
            )
        });
        let start = state.try_update_value(|state| {
            if state.running || state.choices.is_empty() {
                return None;
            }
            if state
                .image
                .as_ref()
                .is_none_or(|(i, s)| *i != image || *s != space)
            {
                state.choices.clear();
                return None;
            }
            state.running = true;
            Some((state.generation, state.choices.clone()))
        });
        let Some(Some((generation, choices))) = start else {
            return;
        };
        let program = Arc::downgrade(&view.program);
        let listing = Arc::downgrade(&view.listing);
        // Detached: the panel's view may be rebuilt meanwhile, and the result still applies.
        zgui::reactive::spawn_detached(async move {
            let reshaped = blocking(move || {
                let mut view = view;
                view.set_expansions(&choices);
                view
            })
            .await;
            if state.try_update_value(|s| s.running = false).is_none() {
                // The panel closed meanwhile.
                crate::state::retire::one(reshaped);
                return;
            }
            let current = state.with_value(|s| s.generation) == generation
                && self.view.with_untracked(|v| {
                    program.ptr_eq(&Arc::downgrade(&v.program))
                        && listing.ptr_eq(&Arc::downgrade(&v.listing))
                });
            if current {
                // Navigation and selection may have changed meanwhile: replace only the parts
                // expansion owns.
                let navigation = self.snapshot();
                let mut old = None;
                self.view.update(|v| {
                    v.navigation = navigation;
                    old = Some((
                        std::mem::replace(&mut v.listing, reshaped.listing.clone()),
                        std::mem::replace(&mut v.overview, reshaped.overview.clone()),
                        std::mem::replace(
                            &mut v.expanded_padding,
                            reshaped.expanded_padding.clone(),
                        ),
                        std::mem::replace(&mut v.collapsed_items, reshaped.collapsed_items.clone()),
                    ));
                });
                crate::state::retire::one(old);
                state.update_value(|s| s.choices.clear());
                self.restore_scroll();
            }
            crate::state::retire::one(reshaped);
            // Newer toggles win; a changed snapshot gets the same choices on its own listing.
            self.prepare_expansion();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_toggles_follow_pending_intent_instead_of_the_visible_snapshot() {
        let mut state = State::default();
        state.toggle((FoldKind::Item, 0x1000), true);
        let first_generation = state.generation;
        assert!(!state.choices[&(FoldKind::Item, 0x1000)]);
        state.toggle((FoldKind::Item, 0x1000), true);
        state.toggle((FoldKind::Padding, 0x2000), false);
        assert!(state.generation > first_generation);
        assert_eq!(state.choices.len(), 2);
        assert!(state.choices[&(FoldKind::Item, 0x1000)]);
        assert!(state.choices[&(FoldKind::Padding, 0x2000)]);
    }
}
