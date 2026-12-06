//! The last editor text the panel accepted. Comparing against it means only real edits start a
//! draft.

use ropey::Rope;

#[derive(Default)]
pub(crate) struct Accepted {
    text: Option<Rope>,
}

impl Accepted {
    pub fn matches(&self, text: &Rope) -> bool {
        self.text
            .as_ref()
            .is_none_or(|accepted| accepted.is_instance(text))
    }

    pub fn record(&mut self, text: &Rope) {
        if self
            .text
            .as_ref()
            .is_some_and(|accepted| accepted.is_instance(text))
        {
            return;
        }
        self.text = Some(text.clone());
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
        edited.remove(11..12);
        edited.insert(11, "2");
        assert_eq!(edited.len_bytes(), original.len_bytes());
        assert!(!accepted.matches(&edited));
        accepted.record(&edited);
        assert!(accepted.matches(&edited));
        assert!(!accepted.matches(&original));
        // Programmatic cancellation can restore an earlier snapshot.
        accepted.record(&original);
        assert!(accepted.matches(&original));
    }
}
