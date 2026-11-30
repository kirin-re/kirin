//! The decompiler's language for the current function. The engine prints a
//! whole image in one language, so C++ with some Rust linked in comes out as
//! Rust; choosing one here is a project assertion, undone like any other.
use super::*;
use crate::knowledge_ui;
use kirin_domain::decompiler::OutputLanguage;

impl DecompilerPanel {
    pub(super) fn language_menu(&self, current: bool, cx: &App) -> AnyElement {
        let target = self
            .state
            .retained
            .as_ref()
            .zip(self.key.as_ref())
            .map(|(context, (_, _, function))| (context.program.clone(), *function));
        let chosen = target.as_ref().and_then(|(program, function)| {
            knowledge_ui::snapshot(&program.image, cx)?
                .decompiler_language(&program.location(*function))
        });
        let shown = self
            .result
            .as_ref()
            .filter(|_| current)
            .and_then(|result| OutputLanguage::parse(&result.language));
        let ready = target
            .as_ref()
            .is_some_and(|(program, _)| knowledge_ui::ready(&program.image, cx));
        let label = shown.or(chosen).map_or("Language", OutputLanguage::label);
        Button::new("decompiler-language")
            .small()
            .ghost()
            .label(label)
            .child(Icon::new(IconName::ChevronDown).size_3())
            // A choice is saved per function; a preview has none.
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
                                knowledge_ui::change(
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
