//! A notice above the listing reports on the analysis of the program.
//!
//! The notice is shown while analysis runs, after it fails, and while the program has not been
//! analyzed. The last notice goes away once the user dismisses the offer for this program.

use std::path::PathBuf;
use std::sync::Arc;

use crate::widgets::alerts::{AlertStripProps, Density, Tone};
use crate::widgets::{IconProps, icons};
use kirin_core::program::Program;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::analysis::runs::{self, RunState, Target};

/// Shows the analysis notice for `program`.
///
/// `source` is the file from which the engine reads the program, if it is known. Without it, the
/// notice has no button that starts analysis. The notice shows nothing when no state applies.
#[component]
pub fn AnalysisNotice(
    #[prop(into)] program: Signal<Arc<Program>, LocalStorage>,
    #[prop(into)] source: Signal<Option<PathBuf>, LocalStorage>,
) -> impl IntoView {
    let here = try_use_window();
    let target = move || {
        let program = program.get_untracked();
        source.get_untracked().map(|source| Target {
            image: program.image.clone(),
            name: program.name.clone(),
            source,
            program,
        })
    };
    let prompt = move || {
        if let Some(target) = target() {
            runs::prompt(vec![target], here.clone());
        }
    };
    move || {
        let program = program.get();
        let image = program.image.clone();
        let analyze = |label: &'static str| {
            let prompt = prompt.clone();
            source.with(Option::is_some).then(|| {
                AnyView::new(view! {
                    Button(
                        variant = ButtonVariant::Default,
                        size = ButtonSize::Xs,
                        on:click = move |_| prompt()
                    ) { {label} }
                })
            })
        };
        let view = match runs::run(&image) {
            Some(RunState::Running) => {
                let message = format!("Analyzing {}…", program.name);
                AnyView::new(view! {
                    AlertStrip(tone = Tone::Progress, message = message, density = Density::Compact) {
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::Xs,
                            on:click = move |_| runs::cancel(&image)
                        ) { "Cancel" }
                    }
                })
            }
            Some(RunState::Failed(error)) => {
                let message = format!("Analysis failed: {error}");
                let retry = analyze("Try again");
                AnyView::new(view! {
                    AlertStrip(tone = Tone::Error, message = message, density = Density::Compact) {
                        {retry}
                    }
                })
            }
            None if runs::offered(&program) => {
                let start = analyze("Analyze");
                let dismiss = "Label by hand: don't offer analysis for this program";
                AnyView::new(view! {
                    AlertStrip(
                        tone = Tone::Info,
                        message = "This program hasn't been analyzed yet, so the program listing remains unclassified.".to_owned(),
                        density = Density::Compact
                    ) {
                        {start}
                        Tooltip {
                            TooltipTrigger {
                                Button(
                                    variant = ButtonVariant::Ghost,
                                    size = ButtonSize::IconXs,
                                    a11y:label = dismiss,
                                    on:click = move |_| runs::label_by_hand(image.clone())
                                ) {
                                    Icon(icon = icons::X)
                                }
                            }
                            TooltipContent { {dismiss} }
                        }
                    }
                })
            }
            None => return None,
        };
        Some(view)
    }
}
