//! Stable statusbar slots: background analysis and foreground activity never
//! resize one another when progress, pause state or a decompiler message changes.
use crate::panel_hub;
use gpui_kit::{
    component::{
        ActiveTheme, Icon, IconName, Sizable,
        button::{Button, ButtonVariants},
        progress::Progress,
        spinner::Spinner,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};
use kirin_application::decode::background::BackgroundAnalysis;

pub fn render(
    analysis: Option<BackgroundAnalysis>,
    activity: Option<String>,
    status: String,
    viewport_width: f32,
    cx: &App,
) -> impl IntoElement {
    let width = (viewport_width * 0.58).clamp(180., 560.);
    let analysis_width = width * 0.55;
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
                format!("Analysis idle · {} deferred", progress.failed)
            }
        } else if progress.budget_paused {
            "Analysis paused (limit)".into()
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
            format!("Analysis paused to limit memory: {} / {} functions. Resume to analyze another million instructions.", progress.completed, progress.total)
        } else if progress.stopped {
            "Analysis stopped. See program diagnostics for details.".into()
        } else if idle {
            if progress.failed == 0 { "Known-function analysis complete".into() }
            else { format!("Analysis idle: {} functions deferred or failed. See program diagnostics for details.", progress.failed) }
        } else if progress.total == 0 && !progress.paused {
            "Preparing known-function analysis".into()
        } else {
            format!("{} functions: {} / {}", if progress.paused { "Paused decoding" } else { "Decoding" }, progress.completed, progress.total)
        }
    }).unwrap_or_default();
    let transient = activity.is_some();
    let message = activity.unwrap_or(status);
    let tooltip = message.clone();
    div()
        .flex()
        .items_center()
        .h_full()
        .w(px(width))
        .flex_shrink_0()
        .text_size(px(12.))
        .text_color(cx.theme().muted_foreground)
        .child(
            div()
                .id("status-analysis")
                .flex()
                .items_center()
                .gap_1()
                .h_full()
                .w(px(analysis_width))
                .flex_shrink_0()
                .min_w_0()
                .px_2()
                .border_l_1()
                .border_color(cx.theme().status_bar_border)
                .tooltip(move |window, cx| Tooltip::new(description.clone()).build(window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .child(label.unwrap_or_default()),
                )
                .when(progress_width > 0., |row| {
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
                .child(div().w(px(20.)).flex_shrink_0().when_some(
                    analysis.filter(|_| !idle),
                    |slot, analysis| {
                        let progress = progress.unwrap();
                        slot.child(
                            Button::new("background-analysis")
                                .ghost()
                                .xsmall()
                                .icon(if progress.paused {
                                    IconName::Play
                                } else {
                                    IconName::Pause
                                })
                                .tooltip(if progress.budget_paused {
                                    "Resume another million instructions"
                                } else if progress.paused {
                                    "Resume analysis"
                                } else {
                                    "Pause analysis"
                                })
                                .on_click(move |_, _, cx| {
                                    analysis.toggle_pause();
                                    panel_hub::hub(cx).update(cx, |_, cx| cx.notify());
                                }),
                        )
                    },
                )),
        )
        .child(
            div()
                .id("status-foreground-activity")
                .flex()
                .items_center()
                .gap_2()
                .h_full()
                .flex_1()
                .min_w_0()
                .px_2()
                .border_l_1()
                .border_color(cx.theme().status_bar_border)
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(12.))
                        .flex_shrink_0()
                        .when(transient, |slot| slot.child(Spinner::new().small()))
                        .when(!transient, |slot| {
                            slot.child(Icon::new(IconName::Info).size_3())
                        }),
                )
                .child(div().flex_1().min_w_0().text_ellipsis().child(message)),
        )
}
