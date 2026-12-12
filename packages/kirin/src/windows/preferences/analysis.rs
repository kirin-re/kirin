//! Analysis page of Preferences.
//!
//! On the Analysis page of Preferences, the user sets the library signatures, the engine processes
//! and their memory limits, and how much memory background analysis may use.

use crate::state::App;
use crate::widgets::{IconProps, icons};
use kirin_app::preferences::{self, AnalysisMemory, BackgroundEngines, EngineMemory};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::parts::*;
use crate::widgets::controls::ErrorLineProps;
use crate::widgets::settings::SettingsCardProps;

fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / (1u64 << 30) as f64)
}

#[component]
pub fn AnalysisPane() -> impl IntoView {
    view! {
        PaneHeading(title = "Analysis", description = "Applies to analysis and decompilation started from now on.")
        SignaturesGroup()
        EnginesGroup()
        AnalysisMemoryGroup()
    }
}

/// Shows the folder for library signature files.
#[component]
fn SignaturesGroup() -> impl IntoView {
    let folder = preferences::signature_folder();
    let tooltip = folder.display().to_string();
    let error = RwSignal::new_local(None::<String>);
    let open = move |_: &mut EventCx<'_, events::Click>| {
        let folder = folder.clone();
        error.set(None);
        spawn_local(async move {
            if let Err(failure) = crate::desktop::open_folder(folder.clone()).await {
                error.try_set(Some(failure.describe("signature folder", &folder)));
            }
        });
    };
    view! {
        SettingsCard(title = "Library signatures") {
            SettingsItem(
                label = "Signature folder",
                description = "FLIRT (.sig) and Function ID (.fid) files in this folder and its subfolders name library functions when analyzing."
            ) {
                Tooltip {
                    TooltipTrigger {
                        Button(variant = ButtonVariant::Outline, size = ButtonSize::Sm, on:click = open) {
                            Icon(icon = icons::FOLDER_OPEN)
                            text {"Open folder"}
                        }
                    }
                    TooltipContent {{tooltip.clone()}}
                }
            }
            ErrorLine(error = error)
        }
    }
}

/// Shows the engine path, how many engines decode in the background at once, and how much memory
/// each engine process may use.
#[component]
fn EnginesGroup() -> impl IntoView {
    let app = App::get();
    let ceiling = preferences::engine_ceiling();
    // A custom count starts at half the automatic ceiling.
    let start = (ceiling / 2).max(1);
    let engines = move || app.prefs.values.with(|v| v.background_engines);
    let memory = move || app.prefs.values.with(|v| v.engine_memory);
    let automatic = preferences::automatic_memory_limit().map_or_else(
        || "40% of free memory".to_owned(),
        |bytes| format!("{} now", gib(bytes)),
    );

    let engine_choices = vec![
        (
            "automatic".to_owned(),
            format!("Automatic (up to {ceiling})"),
        ),
        ("custom".to_owned(), "Custom".to_owned()),
    ];
    let choose_engines = UnsyncCallback::new(move |mode: String| {
        app.prefs.edit(|values| {
            values.background_engines = match mode.as_str() {
                "custom" => BackgroundEngines::Fixed(match values.background_engines {
                    BackgroundEngines::Fixed(count) => count,
                    BackgroundEngines::Automatic => start,
                }),
                _ => BackgroundEngines::Automatic,
            }
        })
    });
    let memory_choices = vec![
        ("automatic".to_owned(), format!("Automatic ({automatic})")),
        ("custom".to_owned(), "Custom".to_owned()),
        ("unlimited".to_owned(), "No limit".to_owned()),
    ];
    let choose_memory = UnsyncCallback::new(move |mode: String| {
        app.prefs.edit(|values| {
            values.engine_memory = match mode.as_str() {
                "custom" => EngineMemory::Limit(match values.engine_memory {
                    EngineMemory::Limit(gib) => gib,
                    _ => 4.,
                }),
                "unlimited" => EngineMemory::Unlimited,
                _ => EngineMemory::Automatic,
            }
        })
    });
    // The field shows the path as typed. With an empty path, Kirin searches for the engine.
    let path = RwSignal::new_local(app.prefs.values.with_untracked(|v| {
        v.engine_path
            .as_ref()
            .map_or_else(String::new, |path| path.display().to_string())
    }));
    let path_changed = UnsyncCallback::new(move |text: String| {
        app.prefs.edit(move |values| {
            let text = text.trim();
            values.engine_path = (!text.is_empty()).then(|| text.into());
        })
    });
    view! {
        SettingsCard(title = "Engine processes") {
            SettingsItem(
                label = "Engine path",
                description = "Path of the kirin-engine executable. Leave empty to use KIRIN_ENGINE, a kirin-engine beside Kirin, or kirin-engine on the search path."
            ) {
                Input(
                    value = path,
                    on_change = path_changed,
                    placeholder = "Search for kirin-engine",
                    label = "Engine path",
                    class = "kirin-prefs__control kirin-prefs__path kirin-mono"
                )
            }
            SettingsItem(
                label = "Engines",
                description = "Engines decoding in the background at once. Automatic adds one while analysis waits for them and removes one while their results wait, using every core but one. No more than fit in memory run at once."
            ) {
                Choice(
                    choices = Signal::stored_local(engine_choices),
                    value = Signal::derive_local(move || match engines() {
                        BackgroundEngines::Automatic => "automatic".to_owned(),
                        BackgroundEngines::Fixed(_) => "custom".to_owned(),
                    }),
                    on_choose = choose_engines
                )
            }
            if move || matches!(engines(), BackgroundEngines::Fixed(_)) {
                SettingsItem(label = "Count", description = "At most this many, as memory allows.") {
                    Number(
                        initial = match engines() {
                            BackgroundEngines::Fixed(count) => count as f64,
                            BackgroundEngines::Automatic => start as f64,
                        },
                        min = 1.0,
                        max = 64.0,
                        whole = true,
                        on_change = UnsyncCallback::new(move |count: f64| {
                            app.prefs.edit(|values| {
                                values.background_engines = BackgroundEngines::Fixed(count.round().clamp(1., 64.) as usize)
                            })
                        })
                    )
                }
            }
            SettingsItem(
                label = "Memory limit",
                description = "Memory one engine process may use; background engines running together share it. A process that needs more stops with an error instead of exhausting system memory."
            ) {
                Choice(
                    choices = Signal::stored_local(memory_choices),
                    value = Signal::derive_local(move || match memory() {
                        EngineMemory::Automatic => "automatic".to_owned(),
                        EngineMemory::Limit(_) => "custom".to_owned(),
                        EngineMemory::Unlimited => "unlimited".to_owned(),
                    }),
                    on_choose = choose_memory
                )
            }
            if move || matches!(memory(), EngineMemory::Limit(_)) {
                SettingsItem(label = "Limit (GiB)", description = "Memory each engine process may use.") {
                    Number(
                        initial = match memory() {
                            EngineMemory::Limit(gib) => gib,
                            _ => 4.,
                        },
                        min = 0.25,
                        max = 1024.0,
                        on_change = UnsyncCallback::new(move |gib: f64| {
                            app.prefs.edit(|values| values.engine_memory = EngineMemory::Limit(gib.max(0.25)))
                        })
                    )
                }
            }
            if move || memory() == EngineMemory::Unlimited {
                Warning(text = "Without a limit, a large binary can exhaust memory and close other applications.")
            }
        }
    }
}

/// Shows how much memory Kirin's own analysis may use before background decoding pauses.
#[component]
fn AnalysisMemoryGroup() -> impl IntoView {
    let app = App::get();
    let automatic = kirin_app::analysis::decode::background::allowance::automatic_allowance()
        .map_or_else(|| "60% of memory".to_owned(), gib);
    let mode = move || app.prefs.values.with(|v| v.analysis_memory);
    let choices = vec![
        (
            "automatic".to_owned(),
            format!("Automatic (up to {automatic})"),
        ),
        ("custom".to_owned(), "Custom".to_owned()),
        ("unlimited".to_owned(), "No limit".to_owned()),
    ];
    let choose = UnsyncCallback::new(move |chosen: String| {
        app.prefs.edit(|values| {
            values.analysis_memory = match chosen.as_str() {
                "custom" => AnalysisMemory::Limit(match values.analysis_memory {
                    AnalysisMemory::Limit(gib) => gib,
                    _ => 8.,
                }),
                "unlimited" => AnalysisMemory::Unlimited,
                _ => AnalysisMemory::Automatic,
            }
        })
    });
    view! {
        SettingsCard(title = "Background analysis") {
            SettingsItem(
                label = "Analysis memory",
                description = "Memory Kirin may hold for decoded code before background analysis pauses. It also pauses while less than a tenth of the machine's memory is free. Resuming from the status bar goes on past it."
            ) {
                Choice(
                    choices = Signal::stored_local(choices),
                    value = Signal::derive_local(move || match mode() {
                        AnalysisMemory::Automatic => "automatic".to_owned(),
                        AnalysisMemory::Limit(_) => "custom".to_owned(),
                        AnalysisMemory::Unlimited => "unlimited".to_owned(),
                    }),
                    on_choose = choose
                )
            }
            if move || matches!(mode(), AnalysisMemory::Limit(_)) {
                SettingsItem(label = "Limit (GiB)") {
                    Number(
                        initial = match mode() {
                            AnalysisMemory::Limit(gib) => gib,
                            _ => 8.,
                        },
                        min = 0.5,
                        max = 4096.0,
                        on_change = UnsyncCallback::new(move |gib: f64| {
                            app.prefs.edit(|values| values.analysis_memory = AnalysisMemory::Limit(gib.max(0.5)))
                        })
                    )
                }
            }
            if move || mode() == AnalysisMemory::Unlimited {
                Warning(text = "Without a limit, analysing a large binary can exhaust memory and close other applications.")
            }
        }
    }
}

/// Shows a warning under a setting.
#[component]
fn Warning(text: &'static str) -> impl IntoView {
    view! {
        row(class = "kirin-prefs__warning", a11y:role = Role::Alert) {
            Icon(icon = icons::TRIANGLE_ALERT)
            text {{text}}
        }
    }
}
