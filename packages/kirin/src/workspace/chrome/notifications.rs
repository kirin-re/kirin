//! Notification Center at the right end of the status bar.

use std::time::Duration;

use crate::state::App;
use crate::widgets::notifications::{
    NotificationCardProps, NotificationKey, NotificationKind, NotificationSurface,
};
use crate::widgets::{IconProps, icons};
use crate::workspace::frame::Workspace;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui_ui::prelude::*;
use zgui_ui_primitives::{Align, Placement, Side};

use super::status::{StatusSegmentProps, StatusSide};

/// Shows the Notification Center button and flyout at the right end of the status bar.
#[component]
pub fn NotificationCenterStatus(workspace: Workspace) -> impl IntoView {
    let app = App::get();
    let open = RwSignal::new_local(false);
    let tooltip_open = RwSignal::new_local(false);
    let window_id = workspace.frame.window_id();

    let sync_open = RenderEffect::new(move |_| {
        let is_open = open.get();
        app.notifications.set_popover_open(window_id, is_open);
        if is_open {
            tooltip_open.set(false);
            app.notifications.mark_read(window_id);
        }
    });
    on_cleanup_local(move || {
        drop(sync_open);
        app.notifications.set_popover_open(window_id, false);
    });

    let active_keys = Signal::derive_local(move || {
        let (active, _, _) = app.notifications.snapshot(window_id);
        active.into_iter().map(|e| e.key).collect::<Vec<_>>()
    });
    let notice_keys = Signal::derive_local(move || {
        let (_, notices, _) = app.notifications.snapshot(window_id);
        notices.into_iter().map(|e| e.key).collect::<Vec<_>>()
    });
    let tooltip_text = Signal::derive_local(move || {
        let (active, notices, _) = app.notifications.snapshot(window_id);
        let active: Vec<_> = active.into_iter().filter(|e| !e.closing).collect();
        let notice_count = notices.iter().filter(|e| !e.closing).count();
        if let Some(latest) = active.first() {
            match latest.kind {
                NotificationKind::Progress {
                    fraction: Some((done, total)),
                } => format!("{} ({done}/{total})", latest.message),
                _ => latest.message.clone(),
            }
        } else if notice_count > 0 {
            format!("Notifications ({notice_count})")
        } else {
            "Notifications".to_owned()
        }
    });

    view! {
        StatusSegment(side = StatusSide::Right, interactive = true) {
            Tooltip(open = tooltip_open, delay = Duration::from_millis(300)) {
                Popover(open = open) {
                    TooltipTrigger(class = "kirin-status-tooltip-trigger") {
                        PopoverTrigger(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::Xs,
                            class = "kirin-status-segment__button kirin-status-task",
                            a11y:label = move || tooltip_text.get()
                        ) {
                            {move || {
                                let (active, notices, _) = app.notifications.snapshot(window_id);
                                let active: Vec<_> = active.into_iter().filter(|e| !e.closing).collect();
                                let notice_count = notices.iter().filter(|e| !e.closing).count();
                                if let Some(latest) = active.first() {
                                    let extra = active.len().saturating_sub(1);
                                    let latest_pct = match latest.kind {
                                        NotificationKind::Progress { fraction: Some((done, total)) } if total > 0 => {
                                            Some(100.0 * done as f64 / total as f64)
                                        }
                                        _ => None,
                                    };
                                    AnyView::new(view! {
                                        {if let Some(value) = latest_pct {
                                            AnyView::new(view! {
                                                Progress(value = value, class = "kirin-status-task__progress")
                                            })
                                        } else {
                                            AnyView::new(view! { Spinner(class = "kirin-status-spinner") })
                                        }}
                                        text(class = "kirin-status-task__text kirin-ellipsis") {{latest.message.clone()}}
                                        {(extra > 0).then(|| view! {
                                            Badge(variant = BadgeVariant::Secondary, class = "kirin-status-badge") {{format!("+{extra}")}}
                                        }.into_view())}
                                        {(notice_count > 0).then(|| view! {
                                            Badge(variant = BadgeVariant::Default, class = "kirin-status-badge") {{notice_count.to_string()}}
                                        }.into_view())}
                                    })
                                } else if notice_count > 0 {
                                    AnyView::new(view! {
                                        Icon(icon = icons::INBOX, class = "kirin-status-notif-icon")
                                        Badge(variant = BadgeVariant::Default, class = "kirin-status-badge") {{notice_count.to_string()}}
                                    })
                                } else {
                                    AnyView::new(view! {
                                        Icon(icon = icons::INBOX, class = "kirin-status-notif-icon")
                                    })
                                }
                            }}
                        }
                    }
                    PopoverContent(
                        placement = Placement::new(Side::Top, Align::End),
                        offset = 8.0,
                        class = "kirin-progress-popover"
                    ) {
                        row(class = "kirin-progress-popover__header") {
                            PopoverTitle {{"Notifications"}}
                            {move || {
                                (!notice_keys.get().is_empty()).then(|| view! {
                                    Button(
                                        variant = ButtonVariant::Ghost,
                                        size = ButtonSize::Xs,
                                        on:click = move |_| app.notifications.clear_notices(window_id)
                                    ) {{"Clear all"}}
                                }.into_view())
                            }}
                        }
                        column(class = "kirin-progress-popover__list") {
                            {move || {
                                (active_keys.get().is_empty() && notice_keys.get().is_empty()).then(|| view! {
                                    Empty(class = "kirin-progress-popover__empty") {
                                        EmptyHeader {
                                            EmptyDescription {{"No notifications"}}
                                        }
                                    }
                                }.into_view())
                            }}
                            {move || {
                                (!active_keys.get().is_empty()).then(|| view! {
                                    text(class = "kirin-progress-popover__section") {{"Active"}}
                                }.into_view())
                            }}
                            for key in move || active_keys.get(), key = |key: &NotificationKey| *key {
                                NotificationCard(key = key, surface = NotificationSurface::Popover)
                            }
                            {move || {
                                (!active_keys.get().is_empty() && !notice_keys.get().is_empty()).then(|| view! {
                                    text(class = "kirin-progress-popover__section") {{"Notices"}}
                                }.into_view())
                            }}
                            for key in move || notice_keys.get(), key = |key: &NotificationKey| *key {
                                NotificationCard(key = key, surface = NotificationSurface::Popover)
                            }
                        }
                    }
                }
                TooltipContent(placement = Placement::new(Side::Top, Align::End), offset = 8.0) {
                    {move || tooltip_text.get()}
                }
            }
        }
    }
}
