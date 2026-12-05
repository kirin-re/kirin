//! Shows the Preferences window and holds the preferences as observable app state.

use gpui_kit::{
    component::{
        ActiveTheme, IconName, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        group_box::GroupBoxVariant,
        setting::{SettingField, SettingGroup, SettingItem, SettingPage, Settings},
    },
    *,
};
use kirin_app::preferences::Preferences;
use std::sync::Arc;

actions!(preferences, [ClosePreferences]);

/// Preferences shown by the window, with the state that saves changes.
pub struct State {
    pub values: Preferences,
    error: Option<String>,
    writer: Arc<kirin_app::session::Writer>,
}
struct Shared {
    state: Entity<State>,
    window: Option<AnyWindowHandle>,
}
impl Global for Shared {}

/// Loads the preferences, applies them and installs the window state.
pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "escape",
        ClosePreferences,
        Some("PreferencesWindow"),
    )]);
    let (values, error) = match kirin_app::preferences::load() {
        Ok(values) => (values, None),
        Err(error) => (Preferences::default(), Some(error)),
    };
    kirin_app::preferences::apply(&values);
    let state = cx.new(|_| State {
        values,
        error,
        writer: Arc::new(kirin_app::session::Writer::new(
            kirin_app::preferences::path(),
        )),
    });
    cx.set_global(Shared {
        state,
        window: None,
    });
}

/// Returns the observable preferences state.
pub fn state(cx: &App) -> Entity<State> {
    cx.global::<Shared>().state.clone()
}

/// Returns a copy of the current preferences.
pub fn values(cx: &App) -> Preferences {
    state(cx).read(cx).values.clone()
}

/// Shows or hides the listing minimap.
pub fn set_minimap_visible(visible: bool, cx: &mut App) {
    update(cx, |values| values.linear_minimap = visible);
}

fn change(field: usize, value: bool, cx: &mut App) {
    update(cx, |values| match field {
        0 => values.linear_bytes = value,
        1 => values.linear_comments = value,
        3 => values.linear_arrows = value,
        _ => values.linear_minimap = value,
    });
}

/// Changes preferences from outside the Preferences window and saves them.
///
/// The Analysis options dialog uses this to remember its choices.
pub fn edit(cx: &mut App, edit: impl FnOnce(&mut Preferences)) {
    update(cx, edit);
}

fn update(cx: &mut App, edit: impl FnOnce(&mut Preferences)) {
    state(cx).update(cx, |state, cx| {
        edit(&mut state.values);
        kirin_app::preferences::apply(&state.values);
        let values = state.values.clone();
        let writer = state.writer.clone();
        let generation = writer.request();
        let work = cx
            .background_executor()
            .spawn(async move { writer.write(generation, &values) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |state, cx| {
                if !matches!(result, Ok(false)) {
                    state.error = result
                        .err()
                        .map(|error| format!("Preferences could not be saved: {error}"));
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    });
}

/// Opens the Preferences window, or raises it when it is already open.
pub fn open(cx: &mut App) {
    if let Some(window) = cx.global::<Shared>().window
        && window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let result = gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(840.), px(600.)),
                cx,
            ))),
            window_min_size: Some(size(px(480.), px(480.))),
            kind: WindowKind::Dialog,
            focus: true,
            is_minimizable: false,
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Transparent,
            ..TitleBar::window_options()
        },
        cx,
        |window, cx| {
            cx.new(|cx| {
                cx.observe(&state(cx), |_, _, cx| cx.notify()).detach();
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                PreferencesWindow {
                    focus,
                    folder_error: None,
                }
            })
        },
    );

    match result {
        Ok((window, _)) => cx.global_mut::<Shared>().window = Some(window),
        Err(error) => log::warn!(target: "kirin::ui", "Could not open preferences: {error}"),
    }
}
struct PreferencesWindow {
    focus: FocusHandle,
    folder_error: Option<String>,
}
impl PreferencesWindow {
    fn open_themes_folder(&mut self, cx: &mut Context<Self>) {
        self.folder_error = None;
        let work = cx.background_executor().spawn(async {
            let directory = crate::themes::directory();
            std::fs::create_dir_all(&directory).map_err(|error| {
                format!(
                    "Could not create themes folder {}: {error}",
                    directory.display()
                )
            })?;
            Ok::<_, String>(directory)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(directory) => cx.open_with_system(&directory),
                    Err(error) => this.folder_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
impl Render for PreferencesWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut group = SettingGroup::new().title("Linear listing");

        for (index, title, description) in [
            (0, "Show bytes", "Instruction and data byte previews."),
            (1, "Show comments", "Comment previews in the listing."),
            (2, "Show minimap", "Overview and scrollbar for the listing."),
            (
                3,
                "Show branch arrows",
                "Jumps within a function, drawn beside the addresses. Hidden in narrow views.",
            ),
        ] {
            group = group.item(
                SettingItem::new(
                    title,
                    SettingField::switch(
                        move |cx| {
                            let values = values(cx);

                            match index {
                                0 => values.linear_bytes,
                                1 => values.linear_comments,
                                3 => values.linear_arrows,
                                _ => values.linear_minimap,
                            }
                        },
                        move |value, cx| change(index, value, cx),
                    )
                    .default_value(true),
                )
                .description(description),
            );
        }
        let mut options = vec![("System".into(), "Follow system".into())];
        options.extend(
            cx.global::<crate::themes::Catalog>()
                .themes
                .keys()
                .map(|name| (name.clone().into(), name.clone().into())),
        );
        let current = values(cx).theme;
        let missing = current != "System"
            && !cx
                .global::<crate::themes::Catalog>()
                .themes
                .contains_key(&current);
        if missing {
            options.push((
                current.clone().into(),
                format!("{current} (unavailable)").into(),
            ));
        }
        let preferences = cx.entity().downgrade();
        let folder_error = self.folder_error.clone();
        let appearance = SettingPage::new("Appearance")
            .group(
                SettingGroup::new()
                    .title("Theme")
                    .item(
                        SettingItem::new(
                            "Color theme",
                            SettingField::scrollable_dropdown(
                                options,
                                |cx| values(cx).theme.into(),
                                |name, cx| {
                                    update(cx, |values| values.theme = name.to_string());
                                    crate::themes::apply(None, cx);
                                },
                            )
                            .default_value("System"),
                        )
                        .description("Colors for the interface and syntax highlighting."),
                    )
                    .item(
                        SettingItem::new(
                            "Theme files",
                            SettingField::render(move |_, _, _| {
                                let preferences = preferences.clone();
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        Button::new("open-themes-folder")
                                            .icon(IconName::FolderOpen)
                                            .label("Open folder")
                                            .tooltip(
                                                crate::themes::directory().display().to_string(),
                                            )
                                            .on_click(move |_, _, cx| {
                                                let _ = preferences.update(cx, |this, cx| {
                                                    this.open_themes_folder(cx)
                                                });
                                            }),
                                    )
                                    .child(
                                        Button::new("reload-themes")
                                            .icon(IconName::RefreshCw)
                                            .tooltip("Reload themes")
                                            .accessibility_label("Reload themes")
                                            .on_click(|_, _, cx| crate::themes::reload(cx)),
                                    )
                            }),
                        )
                        .description(
                            "Add JSON theme files to the themes folder, then reload them.",
                        ),
                    )
                    .items(folder_error.map(|error| {
                        SettingItem::render(move |_, _, cx| {
                            div()
                                .text_sm()
                                .text_color(cx.theme().danger)
                                .child(error.clone())
                        })
                    })),
            )
            .group(fonts_group(cx))
            .description("Choose colors and fonts for all windows.");
        let mut theme_errors = cx.global::<crate::themes::Catalog>().errors.clone();

        if missing {
            theme_errors.push(format!(
                "Theme {current} is unavailable; using Default Dark until it is restored."
            ));
        }
        let decompiler = decompiler_page(cx);
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        div()
            .key_context("PreferencesWindow")
            .track_focus(&self.focus)
            .on_action(|_: &ClosePreferences, window, _| window.remove_window())
            .size_full()
            .flex()
            .flex_col()
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .id("preferences-titlebar")
                    .flex()
                    .items_center()
                    .h_8()
                    .flex_shrink_0()
                    .px_2()
                    .border_b_1()
                    .border_color(cx.theme().title_bar_border)
                    .rounded_tl(radii.top_left)
                    .rounded_tr(radii.top_right)
                    .child(
                        div()
                            .id("preferences-drag-handle")
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .text_sm()
                            .child("Preferences")
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.start_window_move();
                                cx.stop_propagation();
                            }),
                    )
                    .child(
                        Button::new("close-preferences")
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .accessibility_label("Close preferences")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(
                div().flex_1().min_h_0().child(
                    Settings::new("preferences")
                        .sidebar_width(px(180.))
                        .with_group_variant(GroupBoxVariant::Outline)
                        .page(appearance)
                        .page(
                            SettingPage::new("Program view")
                                .description("Changes apply immediately to all program views.")
                                .group(group),
                        )
                        .page(decompiler),
                ),
            )
            .children(
                theme_errors
                    .into_iter()
                    .map(|error| div().p_2().text_sm().child(error)),
            )
            .children(
                state(cx)
                    .read(cx)
                    .error
                    .clone()
                    .map(|error| div().p_3().text_sm().child(error)),
            )
    }
}

fn fonts_group(cx: &App) -> SettingGroup {
    let preferences = values(cx);
    let mut group = SettingGroup::new().title("Fonts");

    for (monospace, title, description, current) in [
        (
            false,
            "Interface font",
            "Menus, buttons and panel titles.",
            &preferences.ui_font,
        ),
        (
            true,
            "Code font",
            "Listings, graphs, addresses and the decompiler.",
            &preferences.mono_font,
        ),
    ] {
        group = group.item(
            SettingItem::new(
                title,
                SettingField::scrollable_dropdown(
                    crate::fonts::options(monospace, current, cx),
                    move |cx| {
                        let values = values(cx);
                        crate::fonts::selected(
                            if monospace {
                                &values.mono_font
                            } else {
                                &values.ui_font
                            },
                            monospace,
                        )
                    },
                    move |name, cx| {
                        update(cx, |values| {
                            let choice = crate::fonts::choice(&name);

                            if monospace {
                                values.mono_font = choice;
                            } else {
                                values.ui_font = choice;
                            }
                        });
                        crate::fonts::apply(cx);
                    },
                )
                .default_value(if monospace { "bundled" } else { "system" }),
            )
            .description(description),
        );
    }
    group
        .item(SettingItem::render(|_, _, cx| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .font_family(cx.theme().font_family.clone())
                        .child("The quick brown fox jumps over the lazy dog."),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(
                            div()
                                .text_color(cx.theme().muted_foreground)
                                .child("00401000"),
                        )
                        .child(crate::widgets::assembly_style::render(
                            kirin_app::program_view::assembly::instruction(
                                "x86_64",
                                "mov",
                                "rax, [rbp + 0x10]  // 0O 1Il",
                                false,
                            ),
                            cx,
                        )),
                )
        }))
        .footer(
            |_, _| "Installed fonts are listed at startup. Restart Kirin after installing a font.",
        )
}

fn decompiler_page(cx: &App) -> SettingPage {
    use kirin_app::preferences::EngineMemory;
    let automatic = automatic_limit_text();
    let mode = values(cx).engine_memory;
    let mut group = engines_group(cx).item(
        SettingItem::new(
            "Memory limit",
            SettingField::dropdown(
                vec![
                    (
                        "automatic".into(),
                        format!("Automatic ({automatic})").into(),
                    ),
                    ("custom".into(), "Custom".into()),
                    ("unlimited".into(), "No limit".into()),
                ],
                |cx| {
                    match values(cx).engine_memory {
                        EngineMemory::Automatic => "automatic",
                        EngineMemory::Limit(_) => "custom",
                        EngineMemory::Unlimited => "unlimited",
                    }
                    .into()
                },
                |mode, cx| {
                    update(cx, |values| {
                        values.engine_memory = match mode.as_ref() {
                            "custom" => EngineMemory::Limit(match values.engine_memory {
                                EngineMemory::Limit(gib) => gib,
                                _ => 4.,
                            }),
                            "unlimited" => EngineMemory::Unlimited,
                            _ => EngineMemory::Automatic,
                        }
                    })
                },
            )
            .default_value("automatic"),
        )
        .description(
            "Memory one engine process may use; background engines running together share \
             it. A process that needs more stops with an error instead of exhausting system \
             memory.",
        ),
    );

    if let EngineMemory::Limit(_) = mode {
        group = group.item(
            SettingItem::new(
                "Limit (GiB)",
                SettingField::number_input(
                    gpui_kit::component::setting::NumberFieldOptions {
                        min: 0.25,
                        max: 1024.,
                        step: 0.5,
                    },
                    |cx| match values(cx).engine_memory {
                        EngineMemory::Limit(gib) => gib,
                        _ => 4.,
                    },
                    |gib, cx| {
                        update(cx, |values| {
                            values.engine_memory = EngineMemory::Limit(gib.max(0.25))
                        })
                    },
                )
                .default_value(4.),
            )
            .description("Memory each engine process may use."),
        );
    }
    if mode == EngineMemory::Unlimited {
        group = group.item(SettingItem::render(|_, _, cx| {
            div().text_sm().text_color(cx.theme().warning).child(
                "Without a limit, a large binary can exhaust memory and close other applications.",
            )
        }));
    }
    SettingPage::new("Analysis")
        .description("Applies to analysis and decompilation started from now on.")
        .group(signatures_group())
        .group(group)
        .group(analysis_memory_group(cx))
}

// Returns the group that opens the folder for library signature files.
fn signatures_group() -> SettingGroup {
    SettingGroup::new().title("Library signatures").item(
        SettingItem::new(
            "Signature folder",
            SettingField::render(|_, _, _| {
                let folder = kirin_app::preferences::signature_folder();
                Button::new("open-signatures-folder")
                    .icon(IconName::FolderOpen)
                    .label("Open folder")
                    .tooltip(folder.display().to_string())
                    .on_click(move |_, _, cx| {
                        // Create the folder on first use, so the user can fill it.
                        let _ = std::fs::create_dir_all(&folder);
                        cx.open_with_system(&folder);
                    })
            }),
        )
        .description(
            "FLIRT (.sig) and Function ID (.fid) files in this folder and its subfolders name \
             library functions when analyzing.",
        ),
    )
}

// Returns the group that sets how much memory Kirin analysis may hold before background
// decoding pauses.
fn analysis_memory_group(cx: &App) -> SettingGroup {
    use kirin_app::preferences::AnalysisMemory;
    let automatic = kirin_app::preferences::automatic_analysis_memory()
        .map_or("60% of memory".into(), |bytes| {
            format!("{:.1} GiB", bytes as f64 / (1u64 << 30) as f64)
        });
    let mode = values(cx).analysis_memory;
    let mut group = SettingGroup::new().title("Background analysis").item(
        SettingItem::new(
            "Analysis memory",
            SettingField::dropdown(
                vec![
                    (
                        "automatic".into(),
                        format!("Automatic (up to {automatic})").into(),
                    ),
                    ("custom".into(), "Custom".into()),
                    ("unlimited".into(), "No limit".into()),
                ],
                |cx| {
                    match values(cx).analysis_memory {
                        AnalysisMemory::Automatic => "automatic",
                        AnalysisMemory::Limit(_) => "custom",
                        AnalysisMemory::Unlimited => "unlimited",
                    }
                    .into()
                },
                |mode, cx| {
                    update(cx, |values| {
                        values.analysis_memory = match mode.as_ref() {
                            "custom" => AnalysisMemory::Limit(match values.analysis_memory {
                                AnalysisMemory::Limit(gib) => gib,
                                _ => 8.,
                            }),
                            "unlimited" => AnalysisMemory::Unlimited,
                            _ => AnalysisMemory::Automatic,
                        }
                    })
                },
            )
            .default_value("automatic"),
        )
        .description(
            "Memory Kirin may hold for decoded code before background analysis pauses. \
             It also pauses while less than a tenth of the machine's memory is free. \
             Resuming from the status bar goes on past it.",
        ),
    );

    if let AnalysisMemory::Limit(_) = mode {
        group = group.item(SettingItem::new(
            "Limit (GiB)",
            SettingField::number_input(
                gpui_kit::component::setting::NumberFieldOptions {
                    min: 0.5,
                    max: 4096.,
                    step: 1.,
                },
                |cx| match values(cx).analysis_memory {
                    AnalysisMemory::Limit(gib) => gib,
                    _ => 8.,
                },
                |gib, cx| {
                    update(cx, |values| {
                        values.analysis_memory = AnalysisMemory::Limit(gib.max(0.5))
                    })
                },
            )
            .default_value(8.),
        ));
    }
    if mode == AnalysisMemory::Unlimited {
        group = group.item(SettingItem::render(|_, _, cx| {
            div().text_sm().text_color(cx.theme().warning).child(
                "Without a limit, analysing a large binary can exhaust memory and close other \
                 applications.",
            )
        }));
    }
    group
}

// Returns the item that sets the Kuna executable, or clears it to search for one.
fn engine_path_item() -> SettingItem {
    SettingItem::new(
        "Engine path",
        SettingField::input(
            |cx| {
                values(cx)
                    .engine_path
                    .map_or_else(String::new, |path| path.display().to_string())
                    .into()
            },
            |text, cx| {
                update(cx, |values| {
                    let text = text.trim();
                    values.engine_path = (!text.is_empty()).then(|| text.into());
                })
            },
        ),
    )
    .description(
        "Path of the Kuna executable. Leave empty to use KIRIN_KUNA, a kuna beside Kirin, or \
         kuna on the search path.",
    )
}

// Returns the group that sets how many engines decode in the background at once.
fn engines_group(cx: &App) -> SettingGroup {
    use kirin_app::preferences::BackgroundEngines;
    let ceiling = kirin_app::preferences::engine_ceiling();

    // A custom count starts at half the automatic ceiling.
    let start = (ceiling / 2).max(1);
    let mut group = SettingGroup::new()
        .title("Engine processes")
        .item(engine_path_item())
        .item(
        SettingItem::new(
            "Engines",
            SettingField::dropdown(
                vec![
                    (
                        "automatic".into(),
                        format!("Automatic (up to {ceiling})").into(),
                    ),
                    ("custom".into(), "Custom".into()),
                ],
                |cx| {
                    match values(cx).background_engines {
                        BackgroundEngines::Automatic => "automatic",
                        BackgroundEngines::Fixed(_) => "custom",
                    }
                    .into()
                },
                move |mode, cx| {
                    update(cx, |values| {
                        values.background_engines = match mode.as_ref() {
                            "custom" => BackgroundEngines::Fixed(match values.background_engines {
                                BackgroundEngines::Fixed(count) => count,
                                BackgroundEngines::Automatic => start,
                            }),
                            _ => BackgroundEngines::Automatic,
                        }
                    })
                },
            )
            .default_value("automatic"),
        )
        .description(
            "Engines decoding in the background at once. Automatic adds one while analysis waits \
             for them and removes one while their results wait, using every core but one. \
             No more than fit in memory run at once.",
        ),
    );

    if let BackgroundEngines::Fixed(_) = values(cx).background_engines {
        group = group.item(
            SettingItem::new(
                "Count",
                SettingField::number_input(
                    gpui_kit::component::setting::NumberFieldOptions {
                        min: 1.,
                        max: 64.,
                        step: 1.,
                    },
                    move |cx| match values(cx).background_engines {
                        BackgroundEngines::Fixed(count) => count as f64,
                        BackgroundEngines::Automatic => start as f64,
                    },
                    |count, cx| {
                        update(cx, |values| {
                            values.background_engines =
                                BackgroundEngines::Fixed(count.round().clamp(1., 64.) as usize)
                        })
                    },
                )
                .default_value(start as f64),
            )
            .description("At most this many, as memory allows."),
        );
    }
    group
}

fn automatic_limit_text() -> String {
    kirin_app::preferences::automatic_memory_limit().map_or("40% of free memory".into(), |bytes| {
        format!("{:.1} GiB now", bytes as f64 / (1u64 << 30) as f64)
    })
}
