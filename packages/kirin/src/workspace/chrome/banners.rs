//! Banners under the title bar for imports and messages.
//!
//! The first one shows an import in progress and has a Cancel button. The others show messages that
//! the user can dismiss. A failed import can be retried from its banner.

use crate::widgets::alert_strip::{AlertStripProps, Tone};
use crate::widgets::{IconProps, icons};
use kirin_app::commands;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::workspace::frame::{Banner, Workspace};

#[component]
pub fn Banners(workspace: Workspace) -> impl IntoView {
    let opening = workspace.opening.name;
    view! {
        column(class = "kirin-banners") {
            {{move || opening.get().map(|name| view! {
                AlertStrip(tone = Tone::Progress, message = tr!("status-importing", file = name)) {
                    Button(
                        size = ButtonSize::Xs,
                        variant = ButtonVariant::Outline,
                        on:click = move |_| crate::workspace::commands::dispatch::run(workspace.frame, &commands::CANCEL_ANALYSIS.id)
                    ) {{tr!("cancel")}}
                }
            }.into_view())}}
            for banner in move || workspace.banners.get(), key = |banner: &Banner| banner.key {
                BannerStrip(workspace = workspace, banner = banner)
            }
        }
    }
}

#[component]
fn BannerStrip(workspace: Workspace, banner: Banner) -> impl IntoView {
    let key = banner.key;
    let retry = banner.retry.clone().map(|(path, raw)| {
        view! {
            Button(
                size = ButtonSize::Xs,
                variant = ButtonVariant::Outline,
                on:click = move |_| crate::workspace::session::import::run(workspace, path.clone(), raw.clone())
            ) {{tr!("retry")}}
        }
        .into_view()
    });
    view! {
        AlertStrip(tone = banner.tone, title = banner.title.clone(), message = banner.message.clone()) {
            {retry}
            Button(
                size = ButtonSize::IconXs,
                variant = ButtonVariant::Ghost,
                a11y:label = tr!("dismiss"),
                on:click = move |_| workspace.dismiss_banner(key)
            ) {
                Icon(icon = icons::X)
            }
        }
    }
}
