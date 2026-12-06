//! Expansion and collapse of arrays, user-typed items and padding in the listing.
//!
//! Each fold has a chevron in the fold column before the addresses, and a double-click on
//! its row also toggles it. Toggles are coalesced into a single background rebuild of the
//! listing. The visible listing stays usable while the rebuild runs.

use super::ProgramPanel;
use gpui_kit::{
    component::{ActiveTheme, Icon, IconName},
    *,
};
use kirin_core::program::{Fold, FoldKind};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Default)]
pub(super) struct State {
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

impl ProgramPanel {
    /// Expands or collapses the fold of `kind` that contains `address`.
    pub(super) fn toggle_fold(&mut self, kind: FoldKind, address: u64, cx: &mut Context<Self>) {
        let Some((range, expanded)) = self.view.listing.fold_at(kind, address) else {
            return;
        };
        let key = (kind, range.start);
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
                view.collapsed_items.clone() as _,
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
                        std::mem::replace(&mut this.view.collapsed_items, view.collapsed_items)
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

/// Returns the fold column cell of the row `index`, which shows a chevron when the row
/// controls `fold`.
///
/// Every row has the cell, so the addresses line up whether or not a row folds.
pub(super) fn fold_toggle(
    fold: Option<Fold>,
    index: usize,
    scale: f32,
    view: WeakEntity<ProgramPanel>,
    cx: &App,
) -> AnyElement {
    let cell = div()
        .id(("listing-fold", index))
        .w(px(14. * scale))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();
    let Some(fold) = fold else {
        return cell.into_any_element();
    };
    cell.cursor_pointer()
        .text_color(cx.theme().muted_foreground)
        .hover(|cell| cell.text_color(cx.theme().foreground))
        .child(
            Icon::new(if fold.expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(12. * scale)),
        )
        // The row selects on mouse down, so the chevron stops it there.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            let _ = view.update(cx, |panel, cx| panel.toggle_fold(fold.kind, fold.start, cx));
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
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
