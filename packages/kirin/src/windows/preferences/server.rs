//! Local MCP and scripting server page of Preferences.

use crate::server::ServerStatus;
use crate::state::App;
use kirin_app::preferences::DEFAULT_SERVER_PORT;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::parts::*;
use crate::widgets::settings::SettingsCardProps;

#[component]
pub fn ServerPane() -> impl IntoView {
    let app = App::get();
    let clipboard = try_use_clipboard();
    let copied = RwSignal::new_local(false);

    let enabled = Binding::controlled(
        Signal::derive_local(move || app.prefs.values.with(|p| p.server.enabled)),
        move |on: bool| {
            copied.set(false);
            app.prefs.edit(|p| p.server.enabled = on);
        },
    );

    let read_only = Binding::controlled(
        Signal::derive_local(move || app.prefs.values.with(|p| p.server.read_only)),
        move |on: bool| {
            app.prefs.edit(|p| p.server.read_only = on);
        },
    );

    let initial_port = f64::from(app.prefs.values.with_untracked(|p| p.server.port));
    let on_port = UnsyncCallback::new(move |value: f64| {
        let port = value.round().clamp(0.0, f64::from(u16::MAX)) as u16;
        copied.set(false);
        app.prefs.edit(|p| p.server.port = port);
    });

    view! {
        PaneHeading(
            title = tr!("preferences-server"),
            description = tr!("preferences-server-description"),
        )
        SettingsCard(title = tr!("preferences-server-connection")) {
            SettingsItem(
                label = tr!("preferences-server-enable"),
                description = tr!("preferences-server-enable-description"),
            ) {
                Switch(checked = enabled, size = SwitchSize::Sm, {..use_settings_item_attrs()})
            }
            SettingsItem(
                label = tr!("preferences-server-read-only"),
                description = tr!("preferences-server-read-only-description"),
            ) {
                Switch(checked = read_only, size = SwitchSize::Sm, {..use_settings_item_attrs()})
            }
            SettingsItem(
                label = tr!("preferences-server-port"),
                description = tr!("preferences-server-port-description", default = DEFAULT_SERVER_PORT),
            ) {
                Number(
                    initial = initial_port,
                    min = 0.0,
                    max = f64::from(u16::MAX),
                    whole = true,
                    on_change = on_port,
                )
            }
        }
        SettingsCard(title = tr!("preferences-server-client")) {
            {{move || {
                let status = app.server.status.get();
                let is_running = matches!(status, ServerStatus::Running(_));
                let description = match status {
                    ServerStatus::Stopped => tr!("preferences-server-status-stopped"),
                    ServerStatus::Running(info) => tr!(
                        "preferences-server-status-running",
                        url = info.mcp_url,
                        rpc = info.rpc_url,
                    ),
                    ServerStatus::Failed(reason) => {
                        tr!("preferences-server-status-failed", reason = reason)
                    }
                };
                let cb = clipboard.clone();
                view! {
                    SettingsItem(
                        label = tr!("preferences-server-status"),
                        description = description,
                    ) {
                        Button(
                            variant = ButtonVariant::Outline,
                            size = ButtonSize::Sm,
                            disabled = !is_running,
                            on:click = move |_| {
                                if let ServerStatus::Running(info) = app.server.status.get_untracked()
                                    && let Some(cb) = cb.as_ref()
                                {
                                    cb.set_text(ClipboardKind::Standard, info.mcp_client_config_json());
                                    copied.set(true);
                                }
                            },
                            {..use_settings_item_attrs()}
                        ) {
                            {{move || if copied.get() {
                                tr!("preferences-server-copied")
                            } else {
                                tr!("preferences-server-copy-config")
                            }}}
                        }
                    }
                }
                .into_view()
            }}}
        }
    }
}
