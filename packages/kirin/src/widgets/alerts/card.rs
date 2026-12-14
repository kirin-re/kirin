//! Shared notification card and floating toast overlay.

use std::cell::Cell;
use std::rc::Rc;

use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::Boxed;
use crate::state::App;
use crate::widgets::{IconProps, icons};

use super::notifications::{NotificationKey, NotificationKind};
use super::Tone;

const MAX_VISIBLE_TOASTS: usize = 5;

/// Where a [`NotificationCard`] is rendered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotificationSurface {
    /// Inside the Notification Center flyout popover.
    Popover,
    /// Inside the floating bottom-right toast overlay.
    Toast,
}

impl NotificationSurface {
    const fn key(self) -> &'static str {
        match self {
            Self::Popover => "popover",
            Self::Toast => "toast",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DismissAction {
    /// Permanently closes a notice (removes it from both toast stack and Notification Center).
    Close,
    /// Hides an active progress toast while keeping it running in the status bar and popover.
    HideToast,
}

fn install_sheet() {
    install_stylesheet("kirin-notifications", include_str!("notifications.css"));
}

/// Renders one notification (notice or live progress item) shared between the floating toast
/// overlay and the Notification Center popover.
#[component]
pub fn NotificationCard(key: NotificationKey, surface: NotificationSurface) -> impl IntoView {
    install_sheet();
    let notifications = App::get().notifications;

    let entry = Signal::derive_local(move || notifications.get(key));
    let tone = Signal::derive_local(move || {
        entry.get().map_or(Tone::Info, |e| match e.kind {
            NotificationKind::Notice { tone } => tone,
            NotificationKind::Progress { .. } => Tone::Progress,
        })
    });
    let is_determinate = Signal::derive_local(move || {
        entry.get().is_some_and(|e| {
            matches!(
                e.kind,
                NotificationKind::Progress {
                    fraction: Some((_, total))
                } if total > 0
            )
        })
    });
    let progress_pct = Signal::derive_local(move || {
        entry.get().and_then(|e| match e.kind {
            NotificationKind::Progress {
                fraction: Some((done, total)),
            } if total > 0 => Some(100.0 * done as f64 / total as f64),
            _ => None,
        })
    });
    let count_text = Signal::derive_local(move || {
        entry.get().and_then(|e| match e.kind {
            NotificationKind::Progress {
                fraction: Some((done, total)),
            } if total > 0 => Some(format!("{done} / {total}")),
            _ => None,
        })
    });
    let dismiss_action = Signal::derive_local(move || {
        entry.get().and_then(|e| match (e.kind, surface) {
            (NotificationKind::Notice { .. }, _) => Some(DismissAction::Close),
            (NotificationKind::Progress { .. }, NotificationSurface::Toast) => {
                Some(DismissAction::HideToast)
            }
            (NotificationKind::Progress { .. }, NotificationSurface::Popover) => None,
        })
    });
    let is_closing = Signal::derive_local(move || {
        entry.get().is_some_and(|e| match surface {
            NotificationSurface::Toast => e.toast_closing || e.closing,
            NotificationSurface::Popover => e.closing,
        })
    });

    view! {
        row(
            class = "kirin-notif-card",
            attr:data-tone = move || Some(tone.get().key().to_owned()),
            attr:data-surface = surface.key(),
            attr:data-state = move || Some(if is_closing.get() { "closing" } else { "open" }.to_owned()),
            a11y:role = Role::Status
        ) {
            {move || {
                let current_tone = tone.get();
                if current_tone == Tone::Progress {
                    if is_determinate.get() {
                        AnyView::new(())
                    } else {
                        AnyView::new(view! {
                            box(class = "kirin-notif-card__icon") {
                                Spinner(class = "kirin-notif-card__spinner")
                            }
                        })
                    }
                } else {
                    AnyView::new(view! {
                        box(class = "kirin-notif-card__icon") {
                            Icon(icon = current_tone.icon())
                        }
                    })
                }
            }}
            column(class = "kirin-notif-card__body") {
                row(class = "kirin-notif-card__top") {
                    text(
                        class = "kirin-notif-card__title",
                        attr:data-truncate = move || is_determinate.get().then(|| "true".to_owned())
                    ) {{move || entry.get().map(|e| e.message).unwrap_or_default()}}
                    {move || count_text.get().map(|count| view! {
                        text(class = "kirin-notif-card__count") {{count}}
                    }.into_view())}
                }
                {move || entry.get().and_then(|e| e.source).map(|src| view! {
                    text(class = "kirin-notif-card__source") {{src}}
                }.into_view())}
                {move || is_determinate.get().then(|| view! {
                    Progress(value = progress_pct, class = "kirin-notif-card__bar")
                }.into_view())}
                {move || {
                    let actions = entry.get().map(|e| e.actions).unwrap_or_default();
                    (!actions.is_empty()).then(|| {
                        let buttons: Vec<AnyView> = actions
                            .into_iter()
                            .map(|action| {
                                let run = action.on_click;
                                view! {
                                    Button(
                                        variant = ButtonVariant::Outline,
                                        size = ButtonSize::Xs,
                                        on:click = move |_| run()
                                    ) {{action.label}}
                                }
                                .boxed()
                            })
                            .collect();
                        view! {
                            row(class = "kirin-notif-card__actions") {
                                {buttons}
                            }
                        }
                        .into_view()
                    })
                }}
            }
            {move || dismiss_action.get().map(|action| {
                let (icon, label) = match action {
                    DismissAction::Close => (icons::X, "Close"),
                    DismissAction::HideToast => (icons::CHEVRON_DOWN, "Hide"),
                };
                view! {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::IconXs,
                        class = "kirin-notif-card__dismiss",
                        a11y:label = label,
                        on:click = move |_| match action {
                            DismissAction::Close => notifications.clear(key),
                            DismissAction::HideToast => notifications.dismiss_toast(key),
                        }
                    ) {
                        Icon(icon = icon)
                    }
                }.into_view()
            })}
        }
    }
}

/// Floating bottom-right toast overlay rendered in `OverlayLayer::Toast`.
#[component]
pub fn NotificationToaster(
    window: Option<WindowId>,
    #[prop(into)] has_statusbar: Signal<bool, LocalStorage>,
) -> impl IntoView {
    install_sheet();
    let notifications = App::get().notifications;

    let hovered = Rc::new(Cell::new(false));
    let enter = {
        let hovered = Rc::clone(&hovered);
        move || {
            if !hovered.replace(true) {
                notifications.hold_toasts();
            }
        }
    };
    let leave = {
        let hovered = Rc::clone(&hovered);
        move || {
            if hovered.replace(false) {
                notifications.release_toasts();
            }
        }
    };
    {
        let leave = leave.clone();
        on_cleanup_local(leave);
    }

    let visible_keys = Signal::derive_local({
        let leave = leave.clone();
        move || {
            if notifications.is_popover_open(window) {
                leave();
                return Vec::new();
            }
            let keys = notifications.toast_keys(window, MAX_VISIBLE_TOASTS);
            if keys.is_empty() {
                leave();
            }
            keys
        }
    });

    view! {
        Portal(layer = {OverlayLayer::Toast}) {
            column(
                class = "kirin-toast-stack",
                attr:data-statusbar = move || Some(if has_statusbar.get() { "true" } else { "false" }.to_owned()),
                attr:data-empty = move || Some(if visible_keys.get().is_empty() { "true" } else { "false" }.to_owned()),
                a11y:role = Role::Status,
                a11y:label = "Notifications",
                on:pointer_enter = {
                    let enter = enter.clone();
                    move |_| enter()
                },
                on:pointer_leave = {
                    let leave = leave.clone();
                    move |_| leave()
                }
            ) {
                for key in move || visible_keys.get(), key = |key: &NotificationKey| *key {
                    NotificationCard(key = key, surface = NotificationSurface::Toast)
                }
            }
        }
    }
}
