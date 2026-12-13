//! Extensions management window (RFC 0010).
//!
//! Lists every installed extension (loaded, disabled, or failed), shows its declared permissions
//! and storage usage, and lets the user enable, disable, reload, revoke permissions, clear
//! storage, or remove extensions without restarting Kirin.

use kirin_app::extensions::{self, folder};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::Boxed;
use crate::extensions as desktop_ext;
use crate::forms::frame::*;
use crate::state::App;

/// Opens the Extensions management window, or raises it if it is already open.
pub fn open() {
    let app = App::get();
    let options = crate::widgets::window::options(tr!("extensions-window-title"))
        .with_size(640.0, 520.0)
        .with_min_size(520.0, 380.0)
        .with_resizable(true);
    if app
        .dialogs
        .open("extensions", options, || view! { ExtensionsWindow() })
        .is_none()
    {
        log::warn!(target: "kirin::ui", "Could not open Extensions window: no window is open yet");
    }
}

#[component]
fn ExtensionsWindow() -> impl IntoView {
    crate::forms::style::install();
    let storage_tick = RwSignal::new_local(0u64);

    let open_folder = move |_: &mut EventCx<'_, events::Click>| {
        let dir = folder();
        let _ = std::fs::create_dir_all(&dir);
        crate::desktop::open(&dir);
    };

    view! {
        FormFrame(title = tr!("extensions-window-title"), focus_window = true, resizable = true) {
            column(class = "kirin-form") {
                row(class = "kirin-form__actions") {
                    Button(
                        variant = ButtonVariant::Secondary,
                        size = ButtonSize::Sm,
                        on:click = move |_| desktop_ext::reload_all()
                    ) {{tr!("extensions-reload-all")}}
                    Button(
                        variant = ButtonVariant::Outline,
                        size = ButtonSize::Sm,
                        on:click = open_folder
                    ) {{tr!("extensions-open-folder")}}
                }
                Separator()
                column(class = "kirin-form__body") {
                    {move || render_list(storage_tick)}
                }
            }
        }
    }
}

fn render_list(storage_tick: RwSignal<u64, LocalStorage>) -> Vec<AnyView> {
    let _ = storage_tick.get();
    let Some(mgr) = desktop_ext::manager() else {
        return vec![];
    };
    let catalog = mgr.catalog.get();
    let prefs = App::get().prefs.values.get();

    if catalog.loaded.is_empty() && catalog.broken.is_empty() {
        return vec![
            view! {
                text(class = "kirin-hint") {{tr!("extensions-empty", folder = folder().display().to_string())}}
            }
            .boxed(),
        ];
    }

    let mut rows: Vec<AnyView> = Vec::new();
    for ext in catalog.loaded {
        let manifest = &ext.manifest;
        let id = manifest.id.clone();
        let disabled = prefs.disabled_extensions.contains(&id);
        let grant = prefs.extension_grants.get(&id).cloned();
        let sha_changed = grant
            .as_ref()
            .is_some_and(|g| !g.sha256.is_empty() && g.sha256 != ext.sha256);
        let storage_bytes = extensions::user_storage_bytes(&folder(), &id);
        let status_text = if disabled {
            tr!("extensions-status-disabled")
        } else {
            tr!("extensions-status-loaded")
        };

        let id_toggle = id.clone();
        let path_reload = ext.path.clone();
        let id_clear = id.clone();
        let path_remove = ext.path.clone();
        let id_remove = id.clone();

        let permission_views: Vec<AnyView> = manifest
            .permissions
            .iter()
            .copied()
            .map(|permission| {
                let is_granted = grant
                    .as_ref()
                    .is_some_and(|g| g.permissions.contains(&permission));
                let ext_for_perm = ext.clone();
                let label = desktop_ext::permission_text(permission);
                let checked = Binding::controlled(
                    Signal::derive_local(move || Checked::from(is_granted)),
                    move |next: Checked| {
                        desktop_ext::set_permission(&ext_for_perm, permission, next.is_checked());
                    },
                );
                view! {
                    row(class = "kirin-form__row") {
                        Checkbox(checked = checked)
                        text {{label}}
                    }
                }
                .boxed()
            })
            .collect();

        let summary = tr!(
            "extensions-contributions",
            commands = manifest.commands.len(),
            menus = manifest.menu_items.len(),
            preferences = manifest.preferences.len(),
            storage = kirin_app::text::byte_size(storage_bytes)
        );
        let title = format!("{} {} ({})", manifest.name, manifest.version, manifest.id);
        let description = manifest.description.clone();
        let toggle_label = if disabled {
            tr!("extensions-enable")
        } else {
            tr!("extensions-disable")
        };

        rows.push(
            view! {
                column(class = "kirin-form__section") {
                    row(class = "kirin-form__row") {
                        text(class = "kirin-subject") {{title}}
                        text(class = "kirin-hint") {{status_text}}
                    }
                    text(class = "kirin-hint") {{description}}
                    text(class = "kirin-hint") {{summary}}
                    {sha_changed.then(|| view! {
                        text(class = "kirin-error") {{tr!("extensions-sha-changed")}}
                    })}
                    {(!permission_views.is_empty()).then(|| view! {
                        column {{permission_views}}
                    })}
                    row(class = "kirin-form__actions") {
                        Button(
                            variant = ButtonVariant::Secondary,
                            size = ButtonSize::Sm,
                            on:click = move |_| desktop_ext::set_enabled(&id_toggle, disabled)
                        ) {{toggle_label}}
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::Sm,
                            on:click = move |_| desktop_ext::reload_one(path_reload.clone())
                        ) {{tr!("extensions-reload")}}
                        {(storage_bytes > 0).then(|| view! {
                            Button(
                                variant = ButtonVariant::Ghost,
                                size = ButtonSize::Sm,
                                on:click = move |_| {
                                    let _ = desktop_ext::clear_storage(&id_clear);
                                    storage_tick.update(|n| *n = n.wrapping_add(1));
                                }
                            ) {{tr!("extensions-clear-storage")}}
                        }.boxed())}
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::Sm,
                            on:click = move |_| {
                                let _ = desktop_ext::remove_extension(
                                    path_remove.clone(),
                                    Some(id_remove.clone()),
                                );
                            }
                        ) {{tr!("extensions-remove")}}
                    }
                    Separator()
                }
            }
            .boxed(),
        );
    }

    for broken in catalog.broken {
        let name = broken
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| broken.path.display().to_string());
        let reason = broken.reason.clone();
        let path_reload = broken.path.clone();
        let path_remove = broken.path.clone();
        rows.push(
            view! {
                column(class = "kirin-form__section") {
                    row(class = "kirin-form__row") {
                        text(class = "kirin-subject") {{name}}
                        text(class = "kirin-error") {{tr!("extensions-status-failed")}}
                    }
                    text(class = "kirin-hint") {{reason}}
                    row(class = "kirin-form__actions") {
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::Sm,
                            on:click = move |_| desktop_ext::reload_one(path_reload.clone())
                        ) {{tr!("extensions-reload")}}
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::Sm,
                            on:click = move |_| {
                                let _ = desktop_ext::remove_extension(path_remove.clone(), None);
                            }
                        ) {{tr!("extensions-remove")}}
                    }
                    Separator()
                }
            }
            .boxed(),
        );
    }

    rows
}
