//! Expansion and collapse of arrays and padding in the listing.
//!
//! Toggles are coalesced into a single background rebuild of the listing. The visible listing
//! stays usable while the rebuild runs.

use super::ProgramPanel;
use gpui_kit::*;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Default)]
pub(super) struct State {
    choices: BTreeMap<(bool, u64), bool>,
    generation: u64,
    running: bool,
    image: Option<(String, String)>,
}

impl State {
    fn toggle(&mut self, key: (bool, u64), visible: bool) {
        let expanded = self.choices.get(&key).copied().unwrap_or(visible);
        self.choices.insert(key, !expanded);
        self.generation += 1;
    }
}

impl ProgramPanel {
    pub(super) fn toggle_expansion(&mut self, array: bool, address: u64, cx: &mut Context<Self>) {
        let item = if array {
            self.view.listing.array_at(address)
        } else {
            self.view.listing.padding_at(address)
        };
        let Some((range, expanded)) = item else {
            return;
        };
        let key = (array, range.start);
        let image = (
            self.view.program.image.clone(),
            self.view.program.address_space.clone(),
        );
        if self.expansion.image.as_ref() != Some(&image) {
            self.expansion.choices.clear();
            self.expansion.image = Some(image);
        }
        self.expansion.toggle(key, expanded);
        self.prepare_expansion(cx);
    }

    fn prepare_expansion(&mut self, cx: &mut Context<Self>) {
        if self.expansion.running || self.expansion.choices.is_empty() {
            return;
        }
        if self.expansion.image.as_ref().is_none_or(|(image, space)| {
            image != &self.view.program.image || space != &self.view.program.address_space
        }) {
            self.expansion.choices.clear();
            return;
        }
        self.expansion.running = true;
        let generation = self.expansion.generation;
        let choices = self.expansion.choices.clone();
        let mut view = self.view.clone();
        let program = Arc::downgrade(&view.program);
        let listing = Arc::downgrade(&view.listing);
        let job = cx.background_executor().spawn(async move {
            view.set_expansions(&choices);

            // A closed panel or rejected result must also release large parts
            // off the GUI thread.
            crate::retire::retire([
                view.program.clone() as _,
                view.references.clone() as _,
                view.listing.clone() as _,
                view.overview.clone() as _,
                view.expanded_padding.clone() as _,
                view.collapsed_arrays.clone() as _,
            ]);
            view
        });
        cx.spawn(async move |this, cx| {
            let view = job.await;
            let _ = this.update(cx, |this, cx| {
                this.expansion.running = false;
                let current = generation == this.expansion.generation
                    && program.ptr_eq(&Arc::downgrade(&this.view.program))
                    && listing.ptr_eq(&Arc::downgrade(&this.view.listing));
                if current {
                    // Navigation and selection may have changed during preparation.
                    // Replace only the parts owned by expansion.
                    this.view.navigation = this.snapshot();
                    crate::retire::retire([
                        std::mem::replace(&mut this.view.listing, view.listing) as _,
                        std::mem::replace(&mut this.view.overview, view.overview) as _,
                        std::mem::replace(&mut this.view.expanded_padding, view.expanded_padding)
                            as _,
                        std::mem::replace(&mut this.view.collapsed_arrays, view.collapsed_arrays)
                            as _,
                    ]);
                    this.expansion.choices.clear();
                    this.restore_scroll();
                }

                // Clicks made during the rebuild start another one. If the analysis snapshot
                // changed, the same requested choices are applied to the new listing.
                this.prepare_expansion(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn rapid_toggles_follow_pending_intent_instead_of_the_visible_snapshot() {
        let mut state = State::default();
        state.toggle((true, 0x1000), true);
        let first_generation = state.generation;
        assert!(!state.choices[&(true, 0x1000)]);
        state.toggle((true, 0x1000), true);
        state.toggle((false, 0x2000), false);
        assert!(state.generation > first_generation);
        assert_eq!(state.choices.len(), 2);
        assert!(state.choices[&(true, 0x1000)]);
        assert!(state.choices[&(false, 0x2000)]);
    }
}
