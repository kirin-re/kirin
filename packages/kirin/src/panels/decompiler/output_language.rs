//! Provides the menu that chooses the decompiler output language for the current function.
//!
//! The engine prints a whole image in one language, so a C++ binary with some
//! Rust linked in comes out as Rust. A choice made here is stored as a project
//! assertion and can be undone like any other edit.

use super::*;
use crate::project::knowledge;
use kirin_core::decompiler::OutputLanguage;

impl DecompilerPanel {
    pub(super) fn language_menu(&self, current: bool, cx: &App) -> AnyElement {
        let target = self
            .state
            .retained
            .as_ref()
            .zip(self.key.as_ref())
            .map(|(context, (_, _, function))| (context.program.clone(), *function));
        let chosen = target.as_ref().and_then(|(program, function)| {
            knowledge::snapshot(&program.image, cx)?
                .decompiler_language(&program.location(*function))
        });
        let shown = self
            .result
            .as_ref()
            .filter(|_| current)
            .and_then(|result| OutputLanguage::parse(&result.language));
        let ready = target
            .as_ref()
            .is_some_and(|(program, _)| knowledge::ready(&program.image, cx));
        let label = shown.or(chosen).map_or("Language", OutputLanguage::label);
        Button::new("decompiler-language")
            .small()
            .ghost()
            .label(label)
            .child(Icon::new(IconName::ChevronDown).size_3())
            // A choice is saved per function, and a preview has no function to save it on.
            .disabled(!ready || self.saving || self.edit_state.is_some() || self.preview.is_some())
            .tooltip(if chosen.is_some() {
                "Output language chosen for this function"
            } else {
                "Output language (automatic: follows the binary)"
            })
            .dropdown_menu(move |mut menu, _, _| {
                let Some((program, function)) = target.clone() else {
                    return menu;
                };
                let choices = std::iter::once((None, "Automatic".to_owned())).chain(
                    OutputLanguage::ALL.map(|language| {
                        let label = match language {
                            OutputLanguage::C => "C (also for C++)".to_owned(),
                            _ => language.label().to_owned(),
                        };
                        (Some(language), label)
                    }),
                );
                menu = menu.label("Decompile this function as");

                for (language, label) in choices {
                    let program = program.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(chosen == language)
                            .on_click(move |_, _, cx| {
                                let program = program.clone();
                                knowledge::change(
                                    &program.image.clone(),
                                    move |knowledge, revision| {
                                        knowledge.edit_decompiler_language(
                                            revision, &program, function, language,
                                        )
                                    },
                                    cx,
                                );
                            }),
                    );

                    if language.is_none() {
                        menu = menu.separator();
                    }
                }
                menu
            })
            .into_any_element()
    }
}
