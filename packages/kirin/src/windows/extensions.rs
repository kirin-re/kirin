//! Standalone Extensions window.
//!
//! Lists every installed extension (loaded, disabled, or failed) in a shared [`MasterList`] beside
//! a detail view showing its preferences, metadata, permissions, capabilities, and storage usage.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use kirin_app::extensions::{
    self, Activation, Broken, Extension, FsAccess, Preference, PreferenceKind, folder,
};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::Boxed;
use crate::extensions as desktop_ext;
use crate::forms::frame::*;
use crate::state::App;
use crate::widgets::alerts::{AlertStripProps, Density, Tone as AlertTone};
use crate::widgets::master_list::{self, MasterListProps, PropertyProps, RowView, TWO_LINE_ROW};
use crate::widgets::panel_state::{EmptyStateProps, Tone as PanelTone};
use crate::widgets::settings::SettingsCardProps;
use crate::widgets::{IconProps, icons};
use crate::workspace::prompt::{Choice, Emphasis, Prompt, PromptOverlayProps};

#[derive(Clone, PartialEq, Eq)]
enum SelectedItem {
    Loaded(String),
    Broken(PathBuf),
}

#[derive(Clone)]
enum CatalogEntry {
    Loaded(Arc<Extension>),
    Broken(Broken),
}

impl CatalogEntry {
    fn key(&self) -> SelectedItem {
        match self {
            Self::Loaded(ext) => SelectedItem::Loaded(ext.manifest.id.clone()),
            Self::Broken(broken) => SelectedItem::Broken(broken.path.clone()),
        }
    }

    fn matches(&self, needle: &str) -> bool {
        match self {
            Self::Loaded(ext) => {
                ext.manifest.name.to_ascii_lowercase().contains(needle)
                    || ext.manifest.id.to_ascii_lowercase().contains(needle)
                    || ext.manifest.description.to_ascii_lowercase().contains(needle)
            }
            Self::Broken(broken) => {
                broken.path.to_string_lossy().to_ascii_lowercase().contains(needle)
                    || broken.reason.to_ascii_lowercase().contains(needle)
            }
        }
    }
}

const KEY: &str = "extensions";

/// Opens the Extensions window, or raises it if it is already open.
pub fn open() {
    let app = App::get();
    let options = crate::widgets::window::options(tr!("extensions-window-title"))
        .with_size(860.0, 620.0)
        .with_min_size(520.0, 420.0);
    if app
        .dialogs
        .open(KEY, options, || view! { ExtensionsWindow() })
        .is_none()
    {
        log::warn!(target: "kirin::ui", "Could not open Extensions: no window is open yet");
    }
}

#[component]
fn ExtensionsWindow() -> impl IntoView {
    crate::forms::style::install();
    master_list::install();
    install_stylesheet("kirin-extensions-window", include_str!("extensions.css"));
    let keeper = NodeRef::new();
    let host = zgui::view::current_host();
    let focused = zgui::view::focused_node();
    let refocus = zgui::reactive::RenderEffect::new(move |_| {
        if focused.get().is_none()
            && let (Some(host), Some(node)) = (host.as_ref(), keeper.get_untracked())
        {
            host.focus(node);
        }
    });
    on_cleanup_local(move || drop(refocus));
    let storage_tick = RwSignal::new_local(0u64);
    let selected = RwSignal::new_local(None::<SelectedItem>);
    let query = RwSignal::new_local(String::new());
    let prompt = RwSignal::new_local(None::<Prompt>);

    let all_entries = Signal::derive_local(move || {
        let Some(mgr) = desktop_ext::manager() else {
            return Vec::new();
        };
        let catalog = mgr.catalog.get();
        let mut list: Vec<CatalogEntry> = catalog
            .loaded
            .into_iter()
            .map(CatalogEntry::Loaded)
            .collect();
        list.extend(catalog.broken.into_iter().map(CatalogEntry::Broken));
        list
    });

    let entries = Signal::derive_local(move || {
        let needle = query.get().trim().to_ascii_lowercase();
        all_entries.with(|list| {
            if needle.is_empty() {
                return list.clone();
            }
            list.iter()
                .filter(|entry| entry.matches(&needle))
                .cloned()
                .collect()
        })
    });

    let total_count = Signal::derive_local(move || all_entries.with(Vec::len));
    let count = Signal::derive_local(move || entries.with(Vec::len));
    let summary = Signal::derive_local(move || {
        let shown = count.get();
        let total = total_count.get();
        if shown != total {
            tr!("extensions-count-filtered", shown = shown, total = total)
        } else {
            tr!("extensions-count", count = total)
        }
    });

    let selected_index = Signal::derive_local(move || {
        entries.with(|list| {
            if list.is_empty() {
                return None;
            }
            selected
                .get()
                .and_then(|key| list.iter().position(|e| e.key() == key))
                .or(Some(0))
        })
    });

    let on_select = UnsyncCallback::new(move |index: usize| {
        let key = entries.with_untracked(|list| list.get(index).map(CatalogEntry::key));
        if key.is_some() {
            selected.set(key);
        }
    });

    let open_folder = move |_: &mut EventCx<'_, events::Click>| {
        let dir = folder();
        let _ = std::fs::create_dir_all(&dir);
        crate::desktop::open(&dir);
    };

    let row: RowView = Rc::new(move |index| {
        AnyView::new(view! { ExtensionRow(entries = entries, index = index) })
    });
    let menu: RowView = Rc::new(move |index| {
        AnyView::new(view! { ExtensionMenu(entries = entries, index = index, prompt = prompt) })
    });

    let detail_content = move || {
        let _ = storage_tick.get();
        let active = entries.with(|list| {
            let idx = selected_index.get()?;
            list.get(idx).cloned()
        });
        match active {
            Some(CatalogEntry::Loaded(ext)) => render_loaded_detail(ext, storage_tick, prompt),
            Some(CatalogEntry::Broken(broken)) => render_broken_detail(broken, prompt),
            None if total_count.get() > 0 => AnyView::new(view! {
                EmptyState(
                    icon = icons::SEARCH,
                    tone = PanelTone::Neutral,
                    title = tr!("extensions-no-matches-title"),
                    detail = tr!("extensions-no-matches-detail")
                )
            }),
            None => AnyView::new(view! {
                EmptyState(
                    icon = icons::INBOX,
                    tone = PanelTone::Neutral,
                    title = tr!("extensions-window-title"),
                    detail = tr!("extensions-empty", folder = folder().display().to_string())
                )
            }),
        }
    };

    view! {
        FormFrame(title = tr!("extensions-window-title"), focus_window = true) {
            column(class = "kirin-ext-win__focus", node_ref = keeper, tabindex = Focus::Programmatic) {
                row(class = "kirin-master-detail") {
            MasterList(
                summary = summary,
                count = count,
                row_size = TWO_LINE_ROW,
                row_class = "kirin-master-list__two-line",
                label = tr!("extensions-window-title"),
                selected = selected_index,
                on_select = on_select,
                search = query,
                search_placeholder = tr!("extensions-filter"),
                row = row,
                menu = menu
            ) {
                Tooltip {
                    TooltipTrigger {
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::IconXs,
                            a11y:label = tr!("extensions-reload-all"),
                            on:click = move |_| desktop_ext::reload_all()
                        ) {
                            Icon(icon = icons::ROTATE_CW)
                        }
                    }
                    TooltipContent {{tr!("extensions-reload-all")}}
                }
                Tooltip {
                    TooltipTrigger {
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::IconXs,
                            a11y:label = tr!("extensions-open-folder"),
                            on:click = open_folder
                        ) {
                            Icon(icon = icons::FOLDER_OPEN)
                        }
                    }
                    TooltipContent {{tr!("extensions-open-folder")}}
                }
            }
            scroll(class = "kirin-master-detail__detail") {
                column(class = "kirin-master-detail__content") {
                    {detail_content}
                }
            }
                }
            }
            PromptOverlay(target = prompt)
        }
    }
}

fn extension_status(ext: &Extension, disabled: bool) -> (String, &'static str) {
    if disabled {
        (tr!("extensions-status-disabled"), "muted")
    } else if desktop_ext::needs_approval(ext) {
        (tr!("extensions-status-approval"), "warning")
    } else if desktop_ext::is_service_running(&ext.manifest.id) {
        (tr!("extensions-status-running"), "active")
    } else {
        (tr!("extensions-status-loaded"), "loaded")
    }
}

#[component]
fn ExtensionRow(
    entries: Signal<Vec<CatalogEntry>, LocalStorage>,
    index: usize,
) -> impl IntoView {
    let row_data = move || {
        let prefs = App::get().prefs.values.get();
        entries.with(|list| {
            let entry = list.get(index)?;
            Some(match entry {
                CatalogEntry::Loaded(ext) => {
                    let disabled = prefs.disabled_extensions.contains(&ext.manifest.id);
                    let (badge, tone) = extension_status(ext, disabled);
                    (
                        ext.manifest.name.clone(),
                        format!("v{} · {}", ext.manifest.version, ext.manifest.id),
                        badge,
                        tone,
                    )
                }
                CatalogEntry::Broken(broken) => {
                    let name = broken
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| broken.path.display().to_string());
                    (
                        name,
                        broken.path.display().to_string(),
                        tr!("extensions-status-failed"),
                        "error",
                    )
                }
            })
        })
    };

    view! {
        {move || row_data().map(|(name, sub, badge, tone)| view! {
            row(class = "kirin-master-list__two-line-top") {
                text(class = "kirin-master-list__two-line-name kirin-ellipsis") {{name}}
                text(class = "kirin-ext-win__badge", attr:data-tone = tone) {{badge}}
            }
            text(class = "kirin-master-list__two-line-sub kirin-mono kirin-ellipsis") {{sub}}
        }.into_view())}
    }
}

#[component]
fn ExtensionMenu(
    entries: Signal<Vec<CatalogEntry>, LocalStorage>,
    index: usize,
    prompt: RwSignal<Option<Prompt>, LocalStorage>,
) -> impl IntoView {
    let entry = entries.with_untracked(|list| list.get(index).cloned());
    let Some(entry) = entry else {
        return Vec::<AnyView>::new();
    };
    match entry {
        CatalogEntry::Loaded(ext) => {
            let id = ext.manifest.id.clone();
            let disabled = App::get()
                .prefs
                .values
                .with_untracked(|v| v.disabled_extensions.contains(&id));
            let pending_approval = desktop_ext::needs_approval(&ext);
            let enable_action = disabled || pending_approval;
            let toggle_label = if pending_approval {
                tr!("extension-permission-approve-enable")
            } else if disabled {
                tr!("extensions-enable")
            } else {
                tr!("extensions-disable")
            };
            let id_toggle = id.clone();
            let path_reload = ext.path.clone();
            let name_remove = ext.manifest.name.clone();
            let path_remove = ext.path.clone();
            let id_remove = id;

            let mut items = vec![AnyView::new(view! {
                MenuItem(
                    on_select = UnsyncCallback::new(move |()| {
                        desktop_ext::set_enabled(&id_toggle, enable_action, Some(prompt));
                    })
                ) {{toggle_label}}
            })];
            items.push(AnyView::new(view! {
                MenuItem(
                    on_select = UnsyncCallback::new(move |()| desktop_ext::reload_one(path_reload.clone()))
                ) {{tr!("extensions-reload")}}
            }));
            items.push(AnyView::new(view! { MenuSeparator() }));
            items.push(AnyView::new(view! {
                MenuItem(
                    destructive = true,
                    on_select = UnsyncCallback::new(move |()| {
                        confirm_remove_extension(
                            prompt,
                            name_remove.clone(),
                            path_remove.clone(),
                            Some(id_remove.clone()),
                        );
                    })
                ) {{tr!("extensions-remove")}}
            }));
            items
        }
        CatalogEntry::Broken(broken) => {
            let name_remove = broken
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| broken.path.display().to_string());
            let path_reload = broken.path.clone();
            let path_remove = broken.path;
            vec![
                AnyView::new(view! {
                    MenuItem(
                        on_select = UnsyncCallback::new(move |()| desktop_ext::reload_one(path_reload.clone()))
                    ) {{tr!("extensions-reload")}}
                }),
                AnyView::new(view! { MenuSeparator() }),
                AnyView::new(view! {
                    MenuItem(
                        destructive = true,
                        on_select = UnsyncCallback::new(move |()| {
                            confirm_remove_extension(
                                prompt,
                                name_remove.clone(),
                                path_remove.clone(),
                                None,
                            );
                        })
                    ) {{tr!("extensions-remove")}}
                }),
            ]
        }
    }
}

fn render_loaded_detail(
    ext: Arc<Extension>,
    storage_tick: RwSignal<u64, LocalStorage>,
    prompt: RwSignal<Option<Prompt>, LocalStorage>,
) -> AnyView {
    let prefs = App::get().prefs.values.get();
    let manifest = &ext.manifest;
    let id = manifest.id.clone();
    let disabled = prefs.disabled_extensions.contains(&id);
    let grant = prefs.extension_grants.get(&id).cloned();
    let sha_changed = grant
        .as_ref()
        .is_some_and(|g| !g.sha256.is_empty() && g.sha256 != ext.sha256);
    let storage_bytes = extensions::user_storage_bytes(&folder(), &id);
    let pending_approval = desktop_ext::needs_approval(&ext);

    let service_summary = manifest.service.as_ref().map(|svc| match svc.activation {
        Activation::OnDemand => tr!("extensions-service-on-demand"),
        Activation::OnWorkspaceOpen => tr!("extensions-service-on-workspace-open"),
        Activation::OnProgramOpen => tr!("extensions-service-on-program-open"),
    });

    let id_toggle = id.clone();
    let path_reload = ext.path.clone();
    let id_clear = id.clone();
    let path_remove = ext.path.clone();
    let id_remove = id.clone();
    let ext_for_revoke = ext.clone();
    let enable_action = disabled || pending_approval;
    let toggle_label = if pending_approval {
        tr!("extension-permission-approve-enable")
    } else if disabled {
        tr!("extensions-enable")
    } else {
        tr!("extensions-disable")
    };

    let stored_ext_prefs = prefs.extension_preferences.get(&id);
    let requested_caps = extensions::requested_capabilities(manifest, stored_ext_prefs);
    let has_grant = grant.is_some();

    let pref_rows: Vec<AnyView> = manifest
        .preferences
        .iter()
        .map(|pref| render_preference_row(&id, pref, stored_ext_prefs))
        .collect();

    let contributions = tr!(
        "extensions-provides",
        commands = tr!("extensions-provides-commands", count = manifest.commands.len()),
        menus = tr!("extensions-provides-menus", count = manifest.menu_items.len()),
        panels = tr!("extensions-provides-panels", count = manifest.panels.len())
    );
    let ext_name = manifest.name.clone();
    let name_remove = ext_name.clone();
    let ext_id = manifest.id.clone();
    let ext_version = format!("v{}", manifest.version);
    let description = manifest.description.clone();
    let has_security_section = !requested_caps.is_empty();
    let capabilities_list = has_security_section
        .then(|| crate::extension_permissions::render_capabilities_list(&requested_caps));

    AnyView::new(view! {
        column(class = "kirin-master-detail__stack") {
        column(class = "kirin-master-detail__title") {
            text(class = "kirin-master-detail__name") {{ext_name}}
            {(!description.is_empty()).then(|| view! {
                text(class = "kirin-hint") {{description}}
            }.boxed())}
        }
        row(class = "kirin-master-detail__actions") {
            Button(
                variant = ButtonVariant::Outline,
                size = ButtonSize::Sm,
                on:click = move |_| desktop_ext::set_enabled(&id_toggle, enable_action, Some(prompt))
            ) {{toggle_label}}
            Button(
                variant = ButtonVariant::Outline,
                size = ButtonSize::Sm,
                on:click = move |_| desktop_ext::reload_one(path_reload.clone())
            ) {{tr!("extensions-reload")}}
            Button(
                variant = ButtonVariant::Destructive,
                size = ButtonSize::Sm,
                on:click = move |_| {
                    confirm_remove_extension(
                        prompt,
                        name_remove.clone(),
                        path_remove.clone(),
                        Some(id_remove.clone()),
                    );
                }
            ) {{tr!("extensions-remove")}}
        }
        {sha_changed.then(|| view! {
            AlertStrip(
                tone = AlertTone::Warning,
                density = Density::Compact,
                message = tr!("extensions-sha-changed")
            )
        }.boxed())}
        {(!pref_rows.is_empty()).then(|| view! {
            Separator()
            SettingsCard(title = tr!("extensions-section-preferences")) {
                {pref_rows}
            }
        }.boxed())}
        Separator()
        Property(label = tr!("extensions-field-id"), value = ext_id, mono = true)
        Property(label = tr!("extensions-field-version"), value = ext_version, mono = true)
        Property(label = tr!("extensions-field-provides"), value = contributions) {}
        {service_summary.map(|svc| view! {
            Property(label = tr!("extensions-field-service"), value = svc)
        }.boxed())}
        {(storage_bytes > 0).then(|| view! {
            row(class = "kirin-property") {
                text(class = "kirin-property__label") {{tr!("extensions-field-storage")}}
                row(class = "kirin-ext-win__inline-value") {
                    text(class = "kirin-property__value kirin-mono") {{kirin_app::text::byte_size(storage_bytes)}}
                    Button(
                        variant = ButtonVariant::Outline,
                        size = ButtonSize::Xs,
                        on:click = move |_| {
                            let _ = desktop_ext::clear_storage(&id_clear);
                            storage_tick.update(|n| *n = n.wrapping_add(1));
                        }
                    ) {{tr!("extensions-clear-storage")}}
                }
            }
        }.boxed())}
        {capabilities_list.map(|list| view! {
            Separator()
            text(class = "kirin-master-detail__section") {{tr!("extensions-section-permissions")}}
            {list}
            {has_grant.then(|| view! {
                row(class = "kirin-master-detail__actions") {
                    Button(
                        variant = ButtonVariant::Outline,
                        size = ButtonSize::Sm,
                        on:click = move |_| desktop_ext::revoke_approval(&ext_for_revoke)
                    ) {{tr!("extensions-revoke-approval")}}
                }
            }.boxed())}
        }.boxed())}
        }
    })
}

fn confirm_remove_extension(
    prompt: RwSignal<Option<Prompt>, LocalStorage>,
    name: String,
    path: PathBuf,
    id: Option<String>,
) {
    let file = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    prompt.set(Some(Prompt {
        title: tr!("extensions-remove-confirm-title", name = name.as_str()),
        description: tr!("extensions-remove-confirm-description", file = file.as_str()),
        body: None,
        choices: vec![
            Choice {
                label: tr!("cancel"),
                emphasis: Emphasis::Secondary,
                run: Rc::new(|| {}),
            },
            Choice {
                label: tr!("extensions-remove"),
                emphasis: Emphasis::Destructive,
                run: Rc::new(move || {
                    let _ = desktop_ext::remove_extension(path.clone(), id.clone());
                }),
            },
        ],
        dismiss: None,
    }));
}

fn render_broken_detail(
    broken: Broken,
    prompt: RwSignal<Option<Prompt>, LocalStorage>,
) -> AnyView {
    let name = broken
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| broken.path.display().to_string());
    let name_remove = name.clone();
    let path_str = broken.path.display().to_string();
    let reason = broken.reason;
    let path_reload = broken.path.clone();
    let path_remove = broken.path;

    AnyView::new(view! {
        column(class = "kirin-master-detail__stack") {
        column(class = "kirin-master-detail__title") {
            text(class = "kirin-master-detail__name kirin-mono") {{name}}
            text(class = "kirin-hint kirin-mono") {{path_str}}
        }
        row(class = "kirin-master-detail__actions") {
            Button(
                variant = ButtonVariant::Outline,
                size = ButtonSize::Sm,
                on:click = move |_| desktop_ext::reload_one(path_reload.clone())
            ) {{tr!("extensions-reload")}}
            Button(
                variant = ButtonVariant::Destructive,
                size = ButtonSize::Sm,
                on:click = move |_| {
                    confirm_remove_extension(prompt, name_remove.clone(), path_remove.clone(), None);
                }
            ) {{tr!("extensions-remove")}}
        }
        Separator()
        AlertStrip(
            tone = AlertTone::Error,
            title = tr!("extensions-load-failed-title"),
            message = reason
        )
        }
    })
}

fn render_preference_row(
    ext_id: &str,
    pref: &Preference,
    stored: Option<&BTreeMap<String, serde_json::Value>>,
) -> AnyView {
    let ext_id = ext_id.to_owned();
    let pref_key = pref.key.clone();
    let label = pref.label.clone();
    let description = pref.description.clone();
    let raw = stored.and_then(|m| m.get(&pref.key));

    let wrap = |label: String, description: String, control: AnyView| -> AnyView {
        if description.is_empty() {
            AnyView::new(view! {
                SettingsItem(label = label) {
                    {control}
                }
            })
        } else {
            AnyView::new(view! {
                SettingsItem(label = label, description = description) {
                    {control}
                }
            })
        }
    };

    match &pref.kind {
        PreferenceKind::Toggle(default) => {
            let initial = raw.and_then(serde_json::Value::as_bool).unwrap_or(*default);
            let value = RwSignal::new_local(initial);
            let checked = Binding::controlled(
                Signal::derive_local(move || value.get()),
                move |on: bool| {
                    value.set(on);
                    desktop_ext::set_extension_preference(
                        &ext_id,
                        &pref_key,
                        Some(serde_json::Value::Bool(on)),
                    );
                },
            );
            wrap(
                label,
                description,
                AnyView::new(view! { Switch(checked = checked, size = SwitchSize::Sm) }),
            )
        }
        PreferenceKind::Number(num) => {
            let initial = raw
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(num.default);
            let min = num.min;
            let max = num.max;
            let draft = RwSignal::new_local(initial.to_string());
            let binding = Binding::controlled(
                Signal::derive_local(move || draft.get()),
                move |next: String| {
                    draft.set(next.clone());
                    if let Ok(parsed) = next.trim().parse::<i64>() {
                        let in_min = min.is_none_or(|lo| parsed >= lo);
                        let in_max = max.is_none_or(|hi| parsed <= hi);
                        if in_min && in_max {
                            desktop_ext::set_extension_preference(
                                &ext_id,
                                &pref_key,
                                Some(serde_json::Value::Number(parsed.into())),
                            );
                        }
                    }
                },
            );
            wrap(
                label,
                description,
                AnyView::new(view! { Input(value = binding, class = "kirin-ext-win__number") }),
            )
        }
        PreferenceKind::Decimal(dec) => {
            let initial = raw
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(dec.default);
            let min = dec.min;
            let max = dec.max;
            let draft = RwSignal::new_local(initial.to_string());
            let binding = Binding::controlled(
                Signal::derive_local(move || draft.get()),
                move |next: String| {
                    draft.set(next.clone());
                    if let Ok(parsed) = next.trim().parse::<f64>()
                        && parsed.is_finite()
                        && min.is_none_or(|lo| parsed >= lo)
                        && max.is_none_or(|hi| parsed <= hi)
                        && let Some(num) = serde_json::Number::from_f64(parsed)
                    {
                        desktop_ext::set_extension_preference(
                            &ext_id,
                            &pref_key,
                            Some(serde_json::Value::Number(num)),
                        );
                    }
                },
            );
            wrap(
                label,
                description,
                AnyView::new(view! { Input(value = binding, class = "kirin-ext-win__number") }),
            )
        }
        PreferenceKind::Text(default) => {
            let initial = raw
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| default.clone());
            let draft = RwSignal::new_local(initial);
            let binding = Binding::controlled(
                Signal::derive_local(move || draft.get()),
                move |next: String| {
                    draft.set(next.clone());
                    desktop_ext::set_extension_preference(
                        &ext_id,
                        &pref_key,
                        Some(serde_json::Value::String(next)),
                    );
                },
            );
            wrap(
                label,
                description,
                AnyView::new(view! { Input(value = binding, class = "kirin-ext-win__control") }),
            )
        }
        PreferenceKind::Choice(choice) => {
            let initial = raw
                .and_then(serde_json::Value::as_str)
                .filter(|v| choice.options.iter().any(|o| o.value == *v))
                .map(str::to_owned)
                .unwrap_or_else(|| choice.default.clone());
            let current = RwSignal::new_local(initial);
            let binding = Binding::controlled(
                Signal::derive_local(move || current.get()),
                move |next: String| {
                    current.set(next.clone());
                    desktop_ext::set_extension_preference(
                        &ext_id,
                        &pref_key,
                        Some(serde_json::Value::String(next)),
                    );
                },
            );
            let aria_label = label.clone();
            let options = StoredValue::new_local(choice.options.clone());
            wrap(
                label,
                description,
                AnyView::new(view! {
                    Select(value = binding) {
                        SelectTrigger(
                            size = SelectTriggerSize::Sm,
                            label = aria_label,
                            class = "kirin-ext-win__control"
                        ) {
                            SelectValue()
                        }
                        SelectContent {
                            {options
                                .get_value()
                                .into_iter()
                                .map(|opt| {
                                    view! {
                                        SelectItem(value = opt.value, text = opt.label.clone()) {{opt.label}}
                                    }
                                    .boxed()
                                })
                                .collect::<Vec<_>>()}
                        }
                    }
                }),
            )
        }
        PreferenceKind::Directory(dir) => {
            let current = raw
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .or_else(|| dir.default.clone())
                .filter(|p| !p.trim().is_empty());
            let access = match dir.access {
                FsAccess::Read => tr!("extension-capability-read-only"),
                FsAccess::ReadWrite => tr!("extension-capability-read-write"),
            };
            let heading = tr!(
                "extensions-pref-folder-label",
                label = label.as_str(),
                access = access.as_str()
            );
            let display = current
                .clone()
                .unwrap_or_else(|| tr!("extensions-pref-not-configured"));
            let pick_ext = ext_id.clone();
            let pick_key = pref_key.clone();
            let pick_title = label;
            let clear_ext = ext_id;
            let clear_key = pref_key;
            let has_value = current.is_some();
            wrap(
                heading,
                display,
                AnyView::new(view! {
                    row(class = "kirin-ext-win__buttons") {
                        Button(
                            variant = ButtonVariant::Outline,
                            size = ButtonSize::Xs,
                            on:click = move |_| {
                                let ext_id = pick_ext.clone();
                                let key = pick_key.clone();
                                let title = pick_title.clone();
                                crate::state::tasks::run(async move {
                                    let picked = zgui::reactive::blocking(move || {
                                        rfd::FileDialog::new()
                                            .set_title(&title)
                                            .pick_folder()
                                    })
                                    .await;
                                    if let Some(folder) = picked {
                                        desktop_ext::set_extension_preference(
                                            &ext_id,
                                            &key,
                                            Some(serde_json::Value::String(
                                                folder.display().to_string(),
                                            )),
                                        );
                                    }
                                });
                            }
                        ) {{tr!("extensions-pref-choose")}}
                        {has_value.then(|| view! {
                            Button(
                                variant = ButtonVariant::Ghost,
                                size = ButtonSize::Xs,
                                on:click = move |_| {
                                    desktop_ext::set_extension_preference(
                                        &clear_ext,
                                        &clear_key,
                                        None,
                                    );
                                }
                            ) {{tr!("extensions-pref-clear")}}
                        }.boxed())}
                    }
                }),
            )
        }
        PreferenceKind::Url(url_pref) => {
            let initial = raw
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .or_else(|| url_pref.default.clone())
                .unwrap_or_default();
            let draft = RwSignal::new_local(initial);
            let binding = Binding::controlled(
                Signal::derive_local(move || draft.get()),
                move |next: String| {
                    draft.set(next.clone());
                    let trimmed = next.trim();
                    if trimmed.is_empty() {
                        desktop_ext::set_extension_preference(&ext_id, &pref_key, None);
                    } else {
                        desktop_ext::set_extension_preference(
                            &ext_id,
                            &pref_key,
                            Some(serde_json::Value::String(trimmed.to_owned())),
                        );
                    }
                },
            );
            wrap(
                label,
                description,
                AnyView::new(view! {
                    Input(
                        value = binding,
                        placeholder = "https://example.com",
                        class = "kirin-ext-win__control"
                    )
                }),
            )
        }
    }
}
