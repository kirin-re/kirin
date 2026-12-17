//! Extension list rows, status badges, and context menus.

use kirin_app::extensions::Extension;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::extensions as desktop_ext;
use crate::state::App;

use super::CatalogEntry;
use super::detail::confirm_remove_extension;

fn extension_status(ext: &Extension, disabled: bool) -> (String, BadgeVariant) {
    if disabled {
        (tr!("extensions-status-disabled"), BadgeVariant::Secondary)
    } else if desktop_ext::needs_approval(ext) {
        (tr!("extensions-status-approval"), BadgeVariant::Warning)
    } else if desktop_ext::is_service_running(&ext.manifest.id) {
        (tr!("extensions-status-running"), BadgeVariant::Default)
    } else {
        (tr!("extensions-status-loaded"), BadgeVariant::Outline)
    }
}

#[component]
pub(super) fn ExtensionRow(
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
                        BadgeVariant::Destructive,
                    )
                }
            })
        })
    };

    view! {
        {move || row_data().map(|(name, sub, badge, tone)| view! {
            row(class = "kirin-master-list__two-line-top") {
                text(class = "kirin-master-list__two-line-name kirin-ellipsis") {{name}}
                Badge(variant = tone) {{badge}}
            }
            text(class = "kirin-master-list__two-line-sub kirin-mono kirin-ellipsis") {{sub}}
        }.into_view())}
    }
}

#[component]
pub(super) fn ExtensionMenu(
    entries: Signal<Vec<CatalogEntry>, LocalStorage>,
    index: usize,
    window: Option<WindowId>,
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
                        desktop_ext::set_enabled(&id_toggle, enable_action, window);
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
                            window,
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
                                window,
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
