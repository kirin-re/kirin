use super::*;
use kirin_application::decompile::references::{self, Reference, Target};

#[derive(Clone, PartialEq, Eq)]
struct CacheKey {
    output: Option<(String, u64, u64)>,
    generation: u64,
    annotations: Option<u64>,
}

#[derive(Default)]
pub(super) struct State {
    key: Option<CacheKey>,
    links: Vec<Reference>,
    pub hovered: Option<Reference>,
}

fn control_only(modifiers: Modifiers) -> bool {
    modifiers.control && !modifiers.alt && !modifiers.shift && !modifiers.platform
}

impl PseudocodePanel {
    fn reference_at(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<Reference> {
        if self.edit_state.is_some()
            || self.saving
            || !self.is_current()
            || self.state.source_closed
        {
            return None;
        }
        let context = self.state.retained.as_ref()?;
        let result = self.result.as_ref()?;
        let editor = self.editor.read(cx);
        if !editor
            .text_bounds()
            .is_some_and(|bounds| bounds.contains(&position))
        {
            return None;
        }
        let key = CacheKey {
            output: self.key.clone(),
            generation: self.generation,
            annotations: self.annotation_revision,
        };
        if self.reference_navigation.key.as_ref() != Some(&key) {
            let knowledge = crate::knowledge_ui::snapshot(&context.program.image, cx);
            self.reference_navigation.links =
                references::resolve(result, &context.program, knowledge.as_deref());
            self.reference_navigation.key = Some(key);
        }
        self.reference_navigation
            .links
            .iter()
            .find(|reference| {
                editor
                    .range_to_bounds(&reference.range)
                    .is_some_and(|bounds| bounds.contains(&position))
            })
            .cloned()
    }

    pub(super) fn hover_reference(
        &mut self,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let hovered = control_only(modifiers)
            .then(|| self.reference_at(position, cx))
            .flatten();
        if self.reference_navigation.hovered != hovered {
            self.reference_navigation.hovered = hovered;
            cx.notify();
        }
    }

    pub(super) fn follow_reference(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left || !control_only(event.modifiers) {
            return;
        }
        let Some(reference) = self.reference_at(event.position, cx) else {
            return;
        };
        // Consume before the editor starts a selection: following must not
        // overwrite the caller's selection/history before navigating.
        window.prevent_default();
        cx.stop_propagation();
        self.reference_navigation.hovered = None;
        match reference.target {
            Target::Address(address) => {
                let Some(context) = &self.state.retained else {
                    return;
                };
                let source = context.source;
                panel_hub::hub(cx).update(cx, |_, cx| {
                    cx.emit(panel_hub::RevealProgram { source, address })
                });
            }
            Target::Declaration(range) => {
                self.editor.update(cx, |editor, cx| {
                    // Reveal the far end too, so a parameter near the right edge
                    // is fully visible after following a short use below it.
                    editor.set_selected_range_with_direction(range, true, cx);
                    editor.focus_handle(cx).focus(window, cx);
                });
            }
        }
        cx.notify();
    }
}

/// Paint the cursor after the editor's own I-beam region. This hitbox covers only
/// the hovered token and leaves the editor's selection handling intact elsewhere.
pub(super) fn pointer(
    editor: Entity<EditorState>,
    range: std::ops::Range<usize>,
) -> impl IntoElement {
    canvas(
        move |_, window, cx| {
            let editor = editor.read(cx);
            let bounds = editor.range_to_bounds(&range)?;
            let viewport = editor.text_bounds()?;
            Some(window.insert_hitbox(bounds.intersect(&viewport), HitboxBehavior::Normal))
        },
        |_, hitbox, window, _| {
            if let Some(hitbox) = hitbox {
                window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
            }
        },
    )
    .absolute()
    .size_full()
}
