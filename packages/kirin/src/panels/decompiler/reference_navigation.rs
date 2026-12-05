//! Follows Ctrl+clicked tokens in the decompiler to addresses and local declarations.

use super::*;
use kirin_app::decompile::{
    lookup::{self, Outcome},
    references::{self, Reference, Target},
};

#[derive(Clone, PartialEq, Eq)]
struct CacheKey {
    output: Option<(String, u64, u64)>,
    generation: u64,
    annotations: Option<u64>,
}

#[derive(Default)]
pub(super) struct State {
    key: Option<CacheKey>,
    /// Followable links in the shown output, sorted by start offset.
    links: Vec<Reference>,
    /// Tokens that a Ctrl+click cannot follow, each with the reason.
    unfollowable: Vec<lookup::Token>,
    pub hovered: Option<Reference>,
}

/// Returns `true` if only the platform command key is held (Cmd on macOS, Ctrl elsewhere).
fn control_only(modifiers: Modifiers) -> bool {
    crate::keybindings::command_only(modifiers)
}

impl DecompilerPanel {
    /// Returns the followable link under `position`.
    fn reference_at(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<Reference> {
        self.token_at(position, cx).and_then(Result::ok)
    }

    /// Returns the link under `position`, or otherwise a token there that a Ctrl+click
    /// cannot follow.
    ///
    /// Returns `None` while the output is edited or saved, is not current, or its source
    /// view is closed.
    fn token_at(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<Result<Reference, lookup::Token>> {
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
            let knowledge = crate::project::knowledge::snapshot(&context.program.image, cx);
            let mut links = references::resolve(result, &context.program, knowledge.as_deref());

            // The engine links only the names it knew while decompiling. Lookup adds
            // names the program learned later, such as a function found after this
            // decompilation, and addresses written as numbers.
            let (followable, unfollowable): (Vec<_>, Vec<_>) =
                lookup::tokens(result, &context.program, knowledge.as_deref(), &links)
                    .into_iter()
                    .partition(|token| matches!(token.outcome, Outcome::Address(_)));
            links.extend(
                followable
                    .into_iter()
                    .filter_map(|token| match token.outcome {
                        Outcome::Address(address) => Some(Reference {
                            range: token.range,
                            target: Target::Address(address),
                        }),
                        _ => None,
                    }),
            );
            links.sort_by_key(|reference| reference.range.start);
            self.reference_navigation.links = links;
            self.reference_navigation.unfollowable = unfollowable;
            self.reference_navigation.key = Some(key);
        }
        let hit = |range: &std::ops::Range<usize>| {
            editor
                .range_to_bounds(range)
                .is_some_and(|bounds| bounds.contains(&position))
        };

        if let Some(reference) = self
            .reference_navigation
            .links
            .iter()
            .find(|reference| hit(&reference.range))
        {
            return Some(Ok(reference.clone()));
        }
        self.reference_navigation
            .unfollowable
            .iter()
            .find(|token| hit(&token.range))
            .cloned()
            .map(Err)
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
        let reference = match self.token_at(event.position, cx) {
            Some(Ok(reference)) => reference,
            Some(Err(token)) => {
                // Explain why nothing happens instead of ignoring the click.
                if let Some(message) = token.explanation() {
                    window.prevent_default();
                    cx.stop_propagation();
                    crate::widgets::alerts::toast(
                        window,
                        crate::widgets::alerts::Tone::Info,
                        message,
                        cx,
                    );
                }
                return;
            }
            None => return,
        };

        // Consume the click before the editor starts a selection, so following a
        // link does not overwrite the current selection or history before navigating.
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

/// Creates an overlay that shows a pointing-hand cursor over the hovered link.
///
/// The hitbox is painted after the I-beam region of the editor so it takes precedence.
/// It covers only the hovered token, so editor selection handling stays intact elsewhere.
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
