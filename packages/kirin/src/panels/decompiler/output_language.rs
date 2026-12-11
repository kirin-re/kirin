//! The output language of the shown function.
//!
//! The engine prints a whole image in one language, so C++ with some Rust linked in comes out as
//! Rust. Choosing a language here records an assertion in the project, which can be undone like any
//! other edit.

use crate::state::App;
use kirin_core::decompiler::OutputLanguage;
use zgui::prelude::*;

use crate::panels::decompiler::menu::Entry;
use crate::panels::decompiler::model::Decompiler;
use crate::project::knowledge;

/// What the language button shows and offers.
pub(crate) struct LanguageState {
    pub label: &'static str,
    pub tooltip: &'static str,
    pub disabled: bool,
}

impl Decompiler {
    /// Returns the language chosen for the shown function, if any.
    fn chosen_language(self) -> Option<OutputLanguage> {
        let (_, _, function) = self.key.get()?;
        self.context.with(|context| {
            let context = context.as_ref()?;
            App::get()
                .hub
                .knowledge(&context.program.image)?
                .decompiler_language(&context.program.location(function))
        })
    }

    /// Returns the same answer as [`Self::chosen_language`] without tracking.
    fn chosen_language_untracked(self) -> Option<OutputLanguage> {
        let (_, _, function) = self.key.get_untracked()?;
        let context = self.context.get_untracked()?;
        crate::project::knowledge::snapshot(&context.program.image)?
            .decompiler_language(&context.program.location(function))
    }

    /// Returns the state of the language button.
    pub(crate) fn language_state(self) -> LanguageState {
        let chosen = self.chosen_language();
        let current = self.is_current();
        let shown = self.result.with(|r| {
            r.as_ref()
                .filter(|_| current)
                .and_then(|r| OutputLanguage::parse(&r.language))
        });
        let ready = self
            .context
            .with(|c| c.as_ref().map(|c| c.program.image.clone()))
            .is_some_and(|image| {
                self.key.with(Option::is_some) && crate::project::knowledge::ready(&image)
            });
        LanguageState {
            label: shown.or(chosen).map_or("Language", OutputLanguage::label),
            tooltip: if chosen.is_some() {
                "Output language chosen for this function"
            } else {
                "Output language (automatic: follows the binary)"
            },
            // A choice is saved per function; a preview has none.
            disabled: !ready
                || self.saving.get()
                || self.edit.with(Option::is_some)
                || self.preview.with(Option::is_some),
        }
    }

    /// Returns the language menu's entries.
    pub(crate) fn language_menu(self) -> Vec<Entry> {
        let chosen = self.chosen_language_untracked();
        let target = self.context.get_untracked().zip(self.key.get_untracked());
        let Some((context, (_, _, function))) = target else {
            return Vec::new();
        };
        let mut entries = vec![Entry::Label("Decompile this function as".into())];
        let choices = std::iter::once((None, "Automatic".to_owned())).chain(
            OutputLanguage::ALL.map(|language| {
                let label = match language {
                    OutputLanguage::C => "C (also for C++)".to_owned(),
                    _ => language.label().to_owned(),
                };
                (Some(language), label)
            }),
        );
        for (language, label) in choices {
            let program = context.program.clone();
            entries.push(Entry::check(label, chosen == language, move || {
                let program = program.clone();
                knowledge::change(&program.image.clone(), move |knowledge, revision| {
                    knowledge.edit_decompiler_language(revision, &program, function, language)
                });
            }));
            if language.is_none() {
                entries.push(Entry::Separator);
            }
        }
        entries
    }
}
