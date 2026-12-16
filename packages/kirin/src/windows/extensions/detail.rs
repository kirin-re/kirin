//! Loaded and failed extension detail views and removal confirmation.

use std::path::PathBuf;
use std::sync::Arc;

use kirin_app::extensions::{self, Activation, Broken, Extension, folder};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::Boxed;
use crate::extensions as desktop_ext;
use crate::state::App;
use crate::widgets::alert_strip::{AlertStripProps, Density, Tone as AlertTone};
use crate::widgets::dialogs::{ButtonStyle, Prompt, show_prompt};
use crate::widgets::master_list::PropertyProps;
use crate::widgets::settings::SettingsCardProps;

use super::preferences::render_preference_row;

pub(super) fn render_loaded_detail(
    ext: Arc<Extension>,
    storage_tick: RwSignal<u64, LocalStorage>,
    window: Option<WindowId>,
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
        commands = tr!(
            "extensions-provides-commands",
            count = manifest.commands.len()
        ),
        menus = tr!(
            "extensions-provides-menus",
            count = manifest.menu_items.len()
        ),
        panels = tr!("extensions-provides-panels", count = manifest.panels.len())
    );
    let ext_name = manifest.name.clone();
    let name_remove = ext_name.clone();
    let ext_id = manifest.id.clone();
    let ext_version = format!("v{}", manifest.version);
    let description = manifest.description.clone();
    let has_security_section = !requested_caps.is_empty();
    let capabilities_list = has_security_section
        .then(|| crate::extensions::permissions::render_capabilities_list(&requested_caps));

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
                on:click = move |_| desktop_ext::set_enabled(&id_toggle, enable_action, window)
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
                        window,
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

pub(super) fn confirm_remove_extension(
    window: Option<WindowId>,
    name: String,
    path: PathBuf,
    id: Option<String>,
) {
    let file = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let prompt = Prompt::confirm(
        tr!("extensions-remove-confirm-title", name = name.as_str()),
        tr!(
            "extensions-remove-confirm-description",
            file = file.as_str()
        ),
        tr!("extensions-remove"),
        ButtonStyle::Destructive,
        move || {
            let _ = desktop_ext::remove_extension(path, id);
        },
    );
    let _ = show_prompt(window, prompt);
}

pub(super) fn render_broken_detail(broken: Broken, window: Option<WindowId>) -> AnyView {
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
                    confirm_remove_extension(window, name_remove.clone(), path_remove.clone(), None);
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
