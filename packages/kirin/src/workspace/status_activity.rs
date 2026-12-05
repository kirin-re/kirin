//! Renders the status bar slots for ambient state.
//!
//! Background analysis shows on the left, and running tasks show with a spinner on the
//! right. The task slot is blank when nothing runs. Errors and confirmations never appear
//! here, because they are banners or toasts (see `alerts`).

use crate::panel_hub;
use gpui_kit::{
    component::{
        ActiveTheme, IconName, Sizable,
        button::{Button, ButtonVariants},
        progress::Progress,
        spinner::Spinner,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};
use kirin_app::analysis::decode::background::BackgroundAnalysis;

/// Renders the background analysis and running task slots of the status bar.
pub fn render(
    analysis: Option<BackgroundAnalysis>,
    activity: Option<String>,
    viewport_width: f32,
    cx: &App,
) -> impl IntoElement {
    // Slots size to their content. Running analysis keeps a minimum width, so changing
    // counts do not make it jitter, and the right edge of the bar never moves.
    let running_width = (viewport_width * 0.18).clamp(150., 220.);
    let progress_width = if viewport_width >= 1000. { 48. } else { 0. };
    let progress = analysis.as_ref().map(BackgroundAnalysis::progress);
    let idle = analysis.as_ref().is_none_or(BackgroundAnalysis::idle);
    let label = progress.map(|progress| {
        if progress.stopped {
            "Analysis stopped".into()
        } else if idle {
            if progress.failed == 0 {
                "Analysis complete".into()
            } else {
                format!("Analysis idle, {} deferred", progress.failed)
            }
        } else if progress.budget_paused {
            "Analysis paused (memory)".into()
        } else if progress.total == 0 && !progress.paused {
            "Preparing analysis".into()
        } else {
            format!(
                "{} {} / {}",
                if progress.paused {
                    "Paused"
                } else {
                    "Decoding"
                },
                progress.completed,
                progress.total
            )
        }
    });
    let description = progress.map(|progress| {
        if progress.budget_paused {
            format!("Analysis paused to keep memory free: {} / {} functions. Resume to go on, or change Analysis memory in Preferences → Analysis.", progress.completed, progress.total)
        } else if progress.stopped {
            "Analysis stopped. See analysis notes for details.".into()
        } else if idle {
            if progress.failed == 0 { "Known-function analysis complete".into() }
            else { format!("Analysis idle: {} functions deferred or failed. See analysis notes for details.", progress.failed) }
        } else if progress.total == 0 && !progress.paused {
            "Preparing known-function analysis".into()
        } else {
            format!("{} functions: {} / {}", if progress.paused { "Paused decoding" } else { "Decoding" }, progress.completed, progress.total)
        }
    }).unwrap_or_default();
    let tooltip = activity.clone().unwrap_or_default();
    let foreground = activity.map(|activity| {
        div()
            .id("status-foreground-activity")
            .flex()
            .items_center()
            .gap_2()
            .h_full()
            .min_w_0()
            .max_w(px(280.))
            .px_2()
            .border_l_1()
            .border_color(cx.theme().status_bar_border)
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .child(Spinner::new().xsmall())
            .child(div().min_w_0().text_ellipsis().child(activity))
    });
    let running = !idle;
    let analysis_slot = label.map(|label| {
        div()
            .id("status-analysis")
            .flex()
            .items_center()
            .gap_1()
            .h_full()
            .when(running, |slot| slot.min_w(px(running_width)))
            .max_w(px(340.))
            .flex_shrink_0()
            .px_2()
            .border_l_1()
            .border_color(cx.theme().status_bar_border)
            .tooltip(move |window, cx| Tooltip::new(description.clone()).build(window, cx))
            .child(div().flex_grow(1.).min_w_0().text_ellipsis().child(label))
            .when(progress_width > 0. && running, |row| {
                row.child(div().w(px(progress_width)).flex_shrink_0().when_some(
                    progress.filter(|p| !idle && p.total > 0),
                    |slot, progress| {
                        slot.child(
                            Progress::new("decode-progress")
                                .w_full()
                                .small()
                                .value(100. * progress.completed as f32 / progress.total as f32)
                                .accessibility_label("Known-function decoding progress"),
                        )
                    },
                ))
            })
            .when_some(analysis.filter(|_| running), |row, analysis| {
                row.child(div().w(px(20.)).flex_shrink_0().child({
                    let progress = progress.unwrap();
                    Button::new("background-analysis")
                        .ghost()
                        .xsmall()
                        .icon(if progress.paused {
                            IconName::Play
                        } else {
                            IconName::Pause
                        })
                        .tooltip(if progress.budget_paused {
                            "Resume past the memory limit"
                        } else if progress.paused {
                            "Resume analysis"
                        } else {
                            "Pause analysis"
                        })
                        .on_click(move |_, _, cx| {
                            analysis.toggle_pause();
                            panel_hub::hub(cx).update(cx, |_, cx| cx.notify());
                        })
                }))
            })
    });
    div()
        .flex()
        .items_center()
        .h_full()
        .min_w_0()
        .text_size(px(12.))
        .text_color(cx.theme().muted_foreground)
        .children(foreground)
        .children(analysis_slot)
}
