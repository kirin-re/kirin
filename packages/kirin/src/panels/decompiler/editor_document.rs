//! Tracks the editor buffer whose text the decompiler panel last accepted.

use gpui_kit::component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;

/// Rope instance that the panel last accepted as the editor text.
///
/// Comparison is by rope identity, not content, so an edit that keeps the
/// text length still counts as a change.
#[derive(Default)]
pub(super) struct Accepted {
    text: Option<Rope>,
}
impl Accepted {
    /// Returns `true` if `text` is the accepted rope, or if nothing was accepted yet.
    pub fn matches(&self, text: &Rope) -> bool {
        self.text
            .as_ref()
            .is_none_or(|accepted| ropes_are_instances(accepted, text))
    }

    /// Records `text` as accepted and retires the previous rope off the GUI thread.
    pub fn record(&mut self, text: &Rope) {
        if self
            .text
            .as_ref()
            .is_some_and(|accepted| ropes_are_instances(accepted, text))
        {
            return;
        }
        if let Some(old) = self.text.replace(text.clone()) {
            crate::retire::retire([std::sync::Arc::new(old) as _]);
        }
    }
}
impl Drop for Accepted {
    fn drop(&mut self) {
        if let Some(old) = self.text.take() {
            crate::retire::retire([std::sync::Arc::new(old) as _]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_require_acceptance_even_when_their_length_matches() {
        let original = Rope::from_str("int café = 1;");
        let mut accepted = Accepted::default();
        accepted.record(&original);
        assert!(accepted.matches(&original.clone()));
        let replacement = Rope::from_str("int café = 1;");
        accepted.record(&replacement);
        assert!(accepted.matches(&replacement));
        let mut edited = original.clone();
        edited.remove(12..13);
        edited.insert(12, "2");
        assert_eq!(edited.len(), original.len());
        assert!(!accepted.matches(&edited));
        accepted.record(&edited);
        assert!(accepted.matches(&edited));
        assert!(!accepted.matches(&original));

        // Programmatic cancellation can restore an earlier snapshot.
        accepted.record(&original);
        assert!(accepted.matches(&original));
    }
}
