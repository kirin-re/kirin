//! Local MCP and scripting server page of Preferences.

use crate::server::ServerStatus;
use crate::state::App;
use kirin_app::preferences::DEFAULT_SERVER_PORT;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::parts::*;
use crate::widgets::settings::SettingsCardProps;
use crate::widgets::{IconProps, icons};

#[component]
pub fn ServerPane() -> impl IntoView {
    let app = App::get();
    let clipboard = try_use_clipboard();
    let copied = RwSignal::new_local(0u8); // 0=none, 1=stdio cmd, 2=stdio cfg, 3=http cfg, 4=token
    let show_token = RwSignal::new_local(false);

    let enabled = Binding::controlled(
        Signal::derive_local(move || app.prefs.values.with(|p| p.server.enabled)),
        move |on: bool| {
            copied.set(0);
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
        copied.set(0);
        app.prefs.edit(|p| p.server.port = port);
    });

    let cb_stdio_cmd = clipboard.clone();
    let cb_stdio_cfg = clipboard.clone();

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
        SettingsCard(title = tr!("preferences-server-mcp-setup")) {
            SettingsItem(
                label = tr!("preferences-server-stdio"),
                description = tr!("preferences-server-stdio-description"),
            ) {
                row(class = "kirin-prefs__buttons") {
                    Button(
                        variant = ButtonVariant::Outline,
                        size = ButtonSize::Sm,
                        on:click = move |_| {
                            if let Some(cb) = cb_stdio_cmd.as_ref() {
                                cb.set_text(ClipboardKind::Standard, "kirin mcp".to_owned());
                                copied.set(1);
                            }
                        },
                    ) {
                        {{move || if copied.get() == 1 {
                            tr!("preferences-server-copied")
                        } else {
                            tr!("preferences-server-stdio-copy-command")
                        }}}
                    }
                    Button(
                        variant = ButtonVariant::Outline,
                        size = ButtonSize::Sm,
                        on:click = move |_| {
                            if let Some(cb) = cb_stdio_cfg.as_ref() {
                                cb.set_text(
                                    ClipboardKind::Standard,
                                    kirin_app::local_server::mcp_stdio_config_json(),
                                );
                                copied.set(2);
                            }
                        },
                    ) {
                        {{move || if copied.get() == 2 {
                            tr!("preferences-server-copied")
                        } else {
                            tr!("preferences-server-stdio-copy-config")
                        }}}
                    }
                }
            }
        }
        SettingsCard(title = tr!("preferences-server-http")) {
            {{move || {
                let status = app.server.status.get();
                let revealed = show_token.get();
                let is_running = matches!(status, ServerStatus::Running(_));
                let status_description = match &status {
                    ServerStatus::Stopped => tr!("preferences-server-status-stopped"),
                    ServerStatus::Running(info) => tr!(
                        "preferences-server-status-running",
                        url = info.mcp_url.clone(),
                        rpc = info.rpc_url.clone(),
                    ),
                    ServerStatus::Failed(reason) => {
                        tr!("preferences-server-status-failed", reason = reason.clone())
                    }
                };
                let token_description = match &status {
                    ServerStatus::Running(info) if revealed => info.token.clone(),
                    ServerStatus::Running(info) => {
                        let suffix = info.token.get(info.token.len().saturating_sub(6)..).unwrap_or("");
                        format!("••••••••••••••••{suffix}")
                    }
                    _ => tr!("preferences-server-token-stopped"),
                };
                let cb_cfg = clipboard.clone();
                let cb_tok = clipboard.clone();
                view! {
                    SettingsItem(
                        label = tr!("preferences-server-status"),
                        description = status_description,
                    ) {
                        Button(
                            variant = ButtonVariant::Outline,
                            size = ButtonSize::Sm,
                            disabled = !is_running,
                            on:click = move |_| {
                                if let ServerStatus::Running(info) = app.server.status.get_untracked()
                                    && let Some(cb) = cb_cfg.as_ref()
                                {
                                    cb.set_text(ClipboardKind::Standard, info.mcp_client_config_json());
                                    copied.set(3);
                                }
                            },
                            {..use_settings_item_attrs()}
                        ) {
                            {{move || if copied.get() == 3 {
                                tr!("preferences-server-copied")
                            } else {
                                tr!("preferences-server-copy-config")
                            }}}
                        }
                    }
                    SettingsItem(
                        label = tr!("preferences-server-token"),
                        description = token_description,
                    ) {
                        row(class = "kirin-prefs__buttons") {
                            Button(
                                variant = ButtonVariant::Outline,
                                size = ButtonSize::IconSm,
                                disabled = !is_running,
                                a11y:label = if revealed {
                                    tr!("preferences-server-token-hide")
                                } else {
                                    tr!("preferences-server-token-show")
                                },
                                attr:title = if revealed {
                                    tr!("preferences-server-token-hide")
                                } else {
                                    tr!("preferences-server-token-show")
                                },
                                on:click = move |_| {
                                    show_token.update(|v| *v = !*v);
                                },
                            ) {
                                Icon(icon = if revealed { icons::EYE_OFF } else { icons::EYE })
                            }
                            Button(
                                variant = ButtonVariant::Outline,
                                size = ButtonSize::Sm,
                                disabled = !is_running,
                                on:click = move |_| {
                                    if let ServerStatus::Running(info) = app.server.status.get_untracked()
                                        && let Some(cb) = cb_tok.as_ref()
                                    {
                                        cb.set_text(ClipboardKind::Standard, info.token);
                                        copied.set(4);
                                    }
                                },
                            ) {
                                {{move || if copied.get() == 4 {
                                    tr!("preferences-server-copied")
                                } else {
                                    tr!("preferences-server-token-copy")
                                }}}
                            }
                            Button(
                                variant = ButtonVariant::Outline,
                                size = ButtonSize::Sm,
                                on:click = move |_| {
                                    app.server.regenerate_token();
                                    copied.set(0);
                                },
                            ) {
                                text {{tr!("preferences-server-token-regenerate")}}
                            }
                        }
                    }
                }
                .into_view()
            }}}
        }
    }
}
