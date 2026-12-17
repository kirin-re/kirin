//! Structured permission and capability approval prompt for extensions.

use std::rc::Rc;

use kirin_app::extensions::{
    Extension, FsAccess, Permission, RequestedCapabilities, SocketProtocol,
};
use zgui::prelude::*;
use zgui_ui::prelude::{
    BadgeProps, BadgeVariant, ItemContentProps, ItemDescriptionProps, ItemMediaProps,
    ItemMediaVariant, ItemProps, ItemSize, ItemTitleProps,
};

use crate::Boxed;
use crate::widgets::alert_strip::{AlertStripProps, Density, Tone as AlertTone};
use crate::widgets::dialogs::{Choice, Prompt};
use crate::widgets::{IconProps, icons};

/// Context in which a permission approval prompt is shown.
pub enum ApprovalContext {
    /// Triggered from Preferences when approving and enabling an extension.
    Enable,
    /// Triggered when running an extension command that has ungranted capabilities.
    Command { command_label: String },
}

struct CapabilityItem {
    icon: &'static str,
    elevated: bool,
    title: String,
    badge: Option<(String, bool)>,
    detail: String,
    mono_detail: bool,
}

/// Builds a structured modal [`Prompt`] listing each requested permission and capability.
pub fn build_approval_prompt(
    extension: &Extension,
    requested: &RequestedCapabilities,
    hash_changed: bool,
    context: ApprovalContext,
    on_allow: Rc<dyn Fn()>,
    on_deny: Rc<dyn Fn()>,
) -> Prompt {
    let manifest = &extension.manifest;
    let items = collect_items(requested);
    let has_edit_project = requested.permissions.contains(&Permission::EditProject);

    let (description, footnote, deny_label, allow_label) = match context {
        ApprovalContext::Enable => (
            tr!(
                "extension-permission-enable-description",
                extension = manifest.name.as_str(),
                version = manifest.version.as_str(),
                id = manifest.id.as_str()
            ),
            tr!("extension-permission-note"),
            tr!("cancel"),
            tr!("extension-permission-approve-enable"),
        ),
        ApprovalContext::Command { command_label } => {
            let note = if has_edit_project {
                tr!("extension-permission-command-edit-note")
            } else {
                tr!("extension-permission-note")
            };
            (
                tr!(
                    "extension-permission-command-description",
                    extension = manifest.name.as_str(),
                    command = command_label.as_str()
                ),
                note,
                tr!("cancel"),
                tr!("extension-permission-allow-run"),
            )
        }
    };

    let items = Rc::new(items);
    let body: Rc<dyn Fn() -> AnyView> = Rc::new(move || {
        let list = render_items(&items);
        let note = footnote.clone();
        AnyView::new(view! {
            column(class = "kirin-perm-prompt") {
                {hash_changed.then(|| view! {
                    AlertStrip(
                        tone = AlertTone::Warning,
                        density = Density::Compact,
                        message = tr!("extensions-sha-changed")
                    )
                }.boxed())}
                {list}
                text(class = "kirin-perm-prompt__note") {{note}}
            }
        })
    });

    Prompt::new(
        tr!(
            "extension-permission-title",
            extension = manifest.name.as_str()
        ),
        description,
    )
    .with_body(move || body())
    .with_choices([
        Choice::normal(deny_label, move || on_deny()),
        Choice::primary(allow_label, move || on_allow()),
    ])
}

/// Renders a read-only structured list of all requested permissions and capabilities.
pub fn render_capabilities_list(requested: &RequestedCapabilities) -> AnyView {
    let items = collect_items(requested);
    render_items(&items)
}

fn render_items(items: &[CapabilityItem]) -> AnyView {
    install_stylesheet("kirin-ext-perm-prompt", include_str!("permissions.css"));
    let rows: Vec<AnyView> = items.iter().map(render_item).collect();
    AnyView::new(view! {
        column(class = "kirin-perm-prompt__list") {
            {rows}
        }
    })
}

fn collect_items(requested: &RequestedCapabilities) -> Vec<CapabilityItem> {
    let mut items = Vec::new();
    for &perm in &requested.permissions {
        items.push(match perm {
            Permission::EditProject => CapabilityItem {
                icon: icons::PENCIL,
                elevated: false,
                title: tr!("extension-permission-edit-project-title"),
                badge: None,
                detail: tr!("extension-permission-edit-project-detail"),
                mono_detail: false,
            },
            Permission::RunInBackground => CapabilityItem {
                icon: icons::CPU,
                elevated: false,
                title: tr!("extension-permission-background-title"),
                badge: None,
                detail: tr!("extension-permission-background-detail"),
                mono_detail: false,
            },
            Permission::ManageProjects => CapabilityItem {
                icon: icons::FOLDER_OPEN,
                elevated: true,
                title: tr!("extension-permission-manage-projects-title"),
                badge: None,
                detail: tr!("extension-permission-manage-projects-detail"),
                mono_detail: false,
            },
        });
    }
    for host in &requested.http_hosts {
        items.push(CapabilityItem {
            icon: icons::NETWORK,
            elevated: false,
            title: tr!("extension-capability-http-title"),
            badge: Some(("HTTP".to_owned(), false)),
            detail: host.clone(),
            mono_detail: true,
        });
    }
    for ep in &requested.socket_endpoints {
        let proto = match ep.protocol {
            SocketProtocol::Tcp => "TCP",
            SocketProtocol::Udp => "UDP",
            SocketProtocol::Any => "TCP/UDP",
        };
        let target = match ep.port {
            Some(port) => format!("{}:{port}", ep.host),
            None => ep.host.clone(),
        };
        let (title, badge) = if ep.allow_bind {
            (
                tr!("extension-capability-socket-listen-title"),
                (
                    tr!("extension-capability-socket-listen-badge", protocol = proto),
                    true,
                ),
            )
        } else {
            (
                tr!("extension-capability-socket-connect-title"),
                (proto.to_owned(), false),
            )
        };
        items.push(CapabilityItem {
            icon: icons::NETWORK,
            elevated: ep.allow_bind,
            title,
            badge: Some(badge),
            detail: target,
            mono_detail: true,
        });
    }
    for dir in &requested.directories {
        let (badge_text, rw) = match dir.access {
            FsAccess::Read => (tr!("extension-capability-read-only"), false),
            FsAccess::ReadWrite => (tr!("extension-capability-read-write"), true),
        };
        items.push(CapabilityItem {
            icon: icons::FOLDER,
            elevated: rw,
            title: tr!("extension-capability-folder-title"),
            badge: Some((badge_text, rw)),
            detail: dir.host_path.display().to_string(),
            mono_detail: true,
        });
    }
    items
}

fn render_item(item: &CapabilityItem) -> AnyView {
    let icon = item.icon;
    let icon_tone = item.elevated.then(|| "warning".to_owned());
    let title = item.title.clone();
    let badge = item.badge.clone();
    let detail = item.detail.clone();
    let detail_class = if item.mono_detail {
        "kirin-perm-prompt__target"
    } else {
        "kirin-perm-prompt__detail"
    };
    view! {
        Item(size = ItemSize::Sm, class = "kirin-perm-prompt__row") {
            ItemMedia(
                variant = ItemMediaVariant::Icon,
                class = "kirin-perm-prompt__icon",
                attr:data-tone = icon_tone
            ) {
                Icon(icon = icon)
            }
            ItemContent {
                ItemTitle {
                    text {{title}}
                    {badge.map(|(label, warn)| {
                        let variant = if warn {
                            BadgeVariant::Warning
                        } else {
                            BadgeVariant::Secondary
                        };
                        view! {
                            Badge(variant = variant) {{label}}
                        }.boxed()
                    })}
                }
                ItemDescription(class = detail_class) {{detail}}
            }
        }
    }
    .boxed()
}
