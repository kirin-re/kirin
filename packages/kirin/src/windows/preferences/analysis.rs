//! Analysis page of Preferences.
//!
//! There, the user sets the library signatures, the engine processes and their memory limits, and
//! how much memory background analysis may use.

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
    let size = format!("{:.1}", bytes as f64 / (1u64 << 30) as f64);
    tr!("size-gib", size = size)
}

#[component]
pub fn AnalysisPane() -> impl IntoView {
    view! {
        PaneHeading(title = tr!("preferences-analysis"), description = tr!("preferences-analysis-description"))
        SignaturesGroup()
        SleighGroup()
        EnginesGroup()
        AnalysisMemoryGroup()
        CacheGroup()
    }
}

/// Shows the folder for library signature files.
#[component]
fn SignaturesGroup() -> impl IntoView {
    view! {
        FolderCard(
            title = tr!("library-signatures"),
            label = tr!("signature-folder"),
            description = tr!("preferences-signature-folder-description"),
            folder = preferences::signature_folder(),
            create_failed = |path, cause| tr!("desktop-signature-folder-create-failed", path = path, cause = cause),
            open_failed = |path, cause| tr!("desktop-signature-folder-open-failed", path = path, cause = cause)
        )
    }
}

/// Shows the folder for custom SLEIGH processor specifications.
#[component]
fn SleighGroup() -> impl IntoView {
    view! {
        FolderCard(
            title = tr!("preferences-sleigh-specs"),
            label = tr!("preferences-sleigh-folder"),
            description = tr!("preferences-sleigh-folder-description"),
            folder = preferences::sleigh_folder(),
            create_failed = |path, cause| tr!("preferences-sleigh-folder-create-failed", path = path, cause = cause),
            open_failed = |path, cause| tr!("preferences-sleigh-folder-open-failed", path = path, cause = cause)
        )
    }
}

#[component]
fn FolderCard(
    #[prop(into)] title: String,
    #[prop(into)] label: String,
    #[prop(into)] description: String,
    folder: std::path::PathBuf,
    create_failed: fn(String, String) -> String,
    open_failed: fn(String, String) -> String,
) -> impl IntoView {
    let tooltip = folder.display().to_string();
    let error = RwSignal::new_local(None::<String>);
    let open = move |_: &mut EventCx<'_, events::Click>| {
        let folder = folder.clone();
        error.set(None);
        spawn_local(async move {
            let path = folder.display().to_string();
            let result = zgui::reactive::blocking(move || {
                if let Err(err) = std::fs::create_dir_all(&folder) {
                    return Err(create_failed(path, err.to_string()));
                }
                opener::open(&folder).map_err(|err| open_failed(path, err.to_string()))
            })
            .await;
            if let Err(message) = result {
                error.try_set(Some(message));
            }
        });
    };
    view! {
        SettingsCard(title = title) {
            SettingsItem(label = label, description = description) {
                Tooltip {
                    TooltipTrigger {
                        Button(variant = ButtonVariant::Outline, size = ButtonSize::Sm, on:click = open) {
                            Icon(icon = icons::FOLDER_OPEN)
                            text {{tr!("open-folder")}}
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
        || tr!("preferences-engine-memory-fallback"),
        |bytes| tr!("preferences-engine-memory-now", size = gib(bytes)),
    );

    let engine_choices = vec![
        (
            "automatic".to_owned(),
            tr!("preferences-engines-automatic", ceiling = ceiling),
        ),
        ("custom".to_owned(), tr!("custom")),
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
        (
            "automatic".to_owned(),
            tr!("preferences-engine-memory-automatic", limit = automatic),
        ),
        ("custom".to_owned(), tr!("custom")),
        ("unlimited".to_owned(), tr!("no-limit")),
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
        SettingsCard(title = tr!("preferences-engine-processes")) {
            SettingsItem(
                label = tr!("preferences-engine-path"),
                description = tr!("preferences-engine-path-description")
            ) {
                Input(
                    value = path,
                    on_change = path_changed,
                    placeholder = tr!("preferences-engine-path-placeholder"),
                    label = tr!("preferences-engine-path"),
                    class = "kirin-prefs__control kirin-prefs__path kirin-mono"
                )
            }
            SettingsItem(
                label = tr!("preferences-engines"),
                description = tr!("preferences-engines-description")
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
                SettingsItem(label = tr!("field-count"), description = tr!("preferences-engine-count-description")) {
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
                label = tr!("preferences-engine-memory"),
                description = tr!("preferences-engine-memory-description")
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
                SettingsItem(label = tr!("field-limit-gib"), description = tr!("preferences-engine-memory-limit-description")) {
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
                Warning(text = tr!("preferences-no-memory-limit-warning"))
            }
        }
    }
}

/// Shows how much memory Kirin's own analysis may use before background decoding pauses.
#[component]
fn AnalysisMemoryGroup() -> impl IntoView {
    let app = App::get();
    let automatic = kirin_app::analysis::decode::background::allowance::automatic_allowance()
        .map_or_else(|| tr!("preferences-analysis-memory-fallback"), gib);
    let mode = move || app.prefs.values.with(|v| v.analysis_memory);
    let choices = vec![
        (
            "automatic".to_owned(),
            tr!("preferences-analysis-memory-automatic", limit = automatic),
        ),
        ("custom".to_owned(), tr!("custom")),
        ("unlimited".to_owned(), tr!("no-limit")),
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
        SettingsCard(title = tr!("preferences-background-analysis")) {
            SettingsItem(
                label = tr!("preferences-analysis-memory"),
                description = tr!("preferences-analysis-memory-description")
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
                SettingsItem(label = tr!("field-limit-gib")) {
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
                Warning(text = tr!("preferences-no-memory-limit-warning"))
            }
        }
    }
}

/// Shows the on-disk analysis cache size and lets the user clear it.
#[component]
fn CacheGroup() -> impl IntoView {
    let size = RwSignal::new_local(None::<u64>);
    let clearing = RwSignal::new_local(false);
    let error = RwSignal::new_local(None::<String>);
    spawn_local(async move {
        let bytes = zgui::reactive::blocking(kirin_app::analysis::open::cache_size).await;
        size.try_set(Some(bytes));
    });
    let clear = move |_: &mut EventCx<'_, events::Click>| {
        if clearing.get_untracked() {
            return;
        }
        clearing.set(true);
        error.set(None);
        spawn_local(async move {
            let result = zgui::reactive::blocking(kirin_app::analysis::open::clear_cache).await;
            match result {
                Ok(()) => {
                    size.try_set(Some(0));
                }
                Err(cause) => {
                    let bytes =
                        zgui::reactive::blocking(kirin_app::analysis::open::cache_size).await;
                    size.try_set(Some(bytes));
                    error.try_set(Some(tr!("preferences-clear-cache-failed", cause = cause)));
                }
            }
            clearing.try_set(false);
        });
    };
    let description = move || match size.get() {
        Some(0) => format!(
            "{} {}",
            tr!("preferences-analysis-cache-description"),
            tr!("preferences-analysis-cache-empty")
        ),
        Some(bytes) => format!(
            "{} {}",
            tr!("preferences-analysis-cache-description"),
            tr!(
                "preferences-analysis-cache-size",
                size = kirin_app::text::byte_size(bytes)
            )
        ),
        None => tr!("preferences-analysis-cache-description"),
    };
    let disabled = Signal::derive_local(move || clearing.get() || size.get() == Some(0));
    view! {
        SettingsCard(title = tr!("preferences-analysis-cache")) {
            {move || view! {
                SettingsItem(
                    label = tr!("preferences-analysis-cache"),
                    description = description()
                ) {
                    Button(
                        variant = ButtonVariant::Outline,
                        size = ButtonSize::Sm,
                        disabled = disabled,
                        on:click = clear
                    ) {
                        Icon(icon = icons::TRASH_2)
                        text {{tr!("preferences-clear-cache")}}
                    }
                }
            }}
            ErrorLine(error = error)
        }
    }
}

/// Shows a warning under a setting.
#[component]
fn Warning(#[prop(into)] text: String) -> impl IntoView {
    view! {
        Alert(icon = false, class = "kirin-prefs__warning") {
            Icon(icon = icons::TRIANGLE_ALERT)
            AlertDescription {{text}}
        }
    }
}
