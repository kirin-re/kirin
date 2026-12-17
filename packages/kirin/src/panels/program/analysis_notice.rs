//! Notice above the listing showing the program's analysis status.
//!
//! The notice is shown while analysis runs, after it fails, and while the program has not been
//! analyzed. The last notice goes away once the user dismisses the offer for this program.

use std::path::PathBuf;
use std::sync::Arc;

use crate::widgets::alert_strip::{AlertStripProps, Density, Tone};
use crate::widgets::{IconProps, icons};
use kirin_core::program::Program;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::analysis::runs::{self, RunState, Target};
use crate::panels::program::model::ProgramModel;
use crate::state::App;
use kirin_app::pcode::Representation;

/// Shows the analysis notice for `program`.
///
/// `source` is the file the engine reads the program from, if known. Without it, the notice
/// omits the button to start analysis. Renders nothing when no state applies.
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
        let analyze = |label: String| {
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
                let message = tr!("analysis-running", program = program.name.as_str());
                AnyView::new(view! {
                    AlertStrip(tone = Tone::Progress, message = message, density = Density::Compact) {
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::Xs,
                            on:click = move |_| runs::cancel(&image)
                        ) { {{tr!("cancel")}} }
                    }
                })
            }
            Some(RunState::Failed(error)) => {
                let message = tr!("listing-analysis-failed", error = error.as_str());
                let retry = analyze(tr!("try-again"));
                AnyView::new(view! {
                    AlertStrip(tone = Tone::Error, message = message, density = Density::Compact) {
                        {retry}
                    }
                })
            }
            None if runs::offered(&program) => {
                let start = analyze(tr!("analyze"));
                let dismiss = tr!("listing-skip-analysis");
                let dismiss_label = dismiss.clone();
                AnyView::new(view! {
                    AlertStrip(
                        tone = Tone::Info,
                        message = tr!("listing-not-analyzed"),
                        density = Density::Compact
                    ) {
                        {start}
                        Tooltip {
                            TooltipTrigger {
                                Button(
                                    variant = ButtonVariant::Ghost,
                                    size = ButtonSize::IconXs,
                                    a11y:label = dismiss_label.clone(),
                                    on:click = move |_| runs::label_by_hand(image.clone())
                                ) {
                                    Icon(icon = icons::X)
                                }
                            }
                            TooltipContent { {dismiss.clone()} }
                        }
                    }
                })
            }
            None => return None,
        };
        Some(view)
    }
}


/// Shows a compact error strip when P-code lifting cannot run or fails for `model`.
#[component]
pub fn PcodeNotice(model: ProgramModel) -> impl IntoView {
    let hub = App::get().hub;
    move || {
        if model.representation.get() != Representation::Pcode {
            return None;
        }
        let image = model.program.with(|p| p.image.clone());
        let switch_to_assembly = move || {
            model.representation.set(Representation::Assembly);
            model.focus();
        };
        if model.source.with(Option::is_none) {
            return Some(AnyView::new(view! {
                AlertStrip(
                    tone = Tone::Error,
                    message = tr!("listing-pcode-no-source"),
                    density = Density::Compact
                ) {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::Xs,
                        on:click = move |_| switch_to_assembly()
                    ) { {{tr!("listing-rep-assembly")}} }
                }
            }));
        }
        let error = hub.pcode_error.with(|map| map.get(&image).cloned())?;
        let message = tr!("listing-pcode-failed", error = error.as_str());
        let retry_image = image.clone();
        Some(AnyView::new(view! {
            AlertStrip(tone = Tone::Error, message = message, density = Density::Compact) {
                Button(
                    variant = ButtonVariant::Default,
                    size = ButtonSize::Xs,
                    on:click = move |_| {
                        hub.retry_pcode(&retry_image);
                        model.focus();
                    }
                ) { {{tr!("try-again")}} }
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Xs,
                    on:click = move |_| switch_to_assembly()
                ) { {{tr!("listing-rep-assembly")}} }
            }
        }))
    }
}
