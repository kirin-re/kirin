//! Status bar activity.
//!
//! The right end of the status bar shows activity.
//!
//! The running task appears first with a spinner, followed by the background analysis of the active
//! program. Each slot is as wide as its content and appears only when it has something to show.
//! While analysis runs, the analysis slot has a minimum width so that changing counts do not make
//! it jump.

use crate::analysis::decode::Status;
use crate::state::App;
use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::workspace::frame::Workspace;

/// Returns the short text of the analysis slot for `status`.
pub fn label(status: &Status) -> String {
    if status.stopped {
        "Analysis stopped".into()
    } else if status.idle {
        if status.failed == 0 {
            "Analysis complete".into()
        } else {
            format!("Analysis idle, {} deferred", status.failed)
        }
    } else if status.budget_paused {
        "Analysis paused (memory)".into()
    } else if status.total == 0 && !status.paused {
        "Preparing analysis".into()
    } else {
        format!(
            "{} {} / {}",
            if status.paused { "Paused" } else { "Decoding" },
            status.completed,
            status.total
        )
    }
}

/// Returns the long description of the analysis slot for `status`. Its tooltip shows it.
pub fn description(status: &Status) -> String {
    if status.budget_paused {
        format!(
            "Analysis paused to keep memory free: {} / {} functions. Resume to go on, or change \
             Analysis memory in Preferences → Analysis.",
            status.completed, status.total
        )
    } else if status.stopped {
        "Analysis stopped. See analysis notes for details.".into()
    } else if status.idle {
        if status.failed == 0 {
            "Known-function analysis complete".into()
        } else {
            format!(
                "Analysis idle: {} functions deferred or failed. See analysis notes for details.",
                status.failed
            )
        }
    } else if status.total == 0 && !status.paused {
        "Preparing known-function analysis".into()
    } else {
        format!(
            "{} functions: {} / {}",
            if status.paused {
                "Paused decoding"
            } else {
                "Decoding"
            },
            status.completed,
            status.total
        )
    }
}

/// Shows the running task and analysis slot.
#[component]
pub fn Activity(workspace: Workspace) -> impl IntoView {
    let app = App::get();
    let task = Memo::new(move |_| {
        // The classification service sets the "Applying analysis changes…" activity under its own
        // key.
        let activities: Vec<String> = app.hub.activity.with(|a| a.values().cloned().collect());
        (!activities.is_empty()).then(|| activities.join(" · "))
    });
    // A program that is not analyzed shows its notice in the view, not in the status bar.
    let analyzed = Memo::new(move |_| {
        workspace
            .active_context()
            .filter(|context| context.program.analysis.is_some())
            .map(|context| context.program.image.clone())
    });
    let status = Memo::new(move |_| {
        analyzed
            .get()
            .and_then(|image| crate::analysis::decode::status(&image))
    });
    view! {
        {{move || task.get().map(|text| view! {
            row(class = "kirin-status-task", attr:title = text.clone()) {
                Spinner(class = "kirin-status-spinner")
                text(class = "kirin-status-task__text kirin-ellipsis") {{text}}
            }
        }.into_view())}}
        {{move || status.get().map(|status| view! {
            AnalysisSlot(workspace = workspace, status = status, image = analyzed.get_untracked().unwrap_or_default())
        }.into_view())}}
    }
}

#[component]
fn AnalysisSlot(workspace: Workspace, status: Status, image: String) -> impl IntoView {
    let running = !status.idle;
    let width = move || {
        let window = workspace.frame.size.get().0;
        running.then(|| format!("{}px", (window * 0.18).clamp(150.0, 220.0)))
    };
    let wide = move || workspace.frame.size.get().0 >= 1000.0;
    let share = (status.total > 0).then(|| 100.0 * status.completed as f64 / status.total as f64);
    let toggle_label = if status.budget_paused {
        "Resume past the memory limit"
    } else if status.paused {
        "Resume analysis"
    } else {
        "Pause analysis"
    };
    let icon = if status.paused {
        icons::PLAY
    } else {
        icons::PAUSE
    };
    view! {
        row(
            class = "kirin-status-analysis",
            attr:title = description(&status),
            style:min-width = width
        ) {
            text(class = "kirin-status-analysis__label kirin-ellipsis") {{label(&status)}}
            if move || running && wide() && share.is_some() {
                Progress(
                    value = share.unwrap_or(0.0),
                    class = "kirin-status-analysis__progress",
                    a11y:label = "Known-function decoding progress"
                )
            }
            if move || running {
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::IconXs,
                    a11y:label = toggle_label,
                    attr:title = toggle_label,
                    on:click = {
                        let image = image.clone();
                        move |_| crate::analysis::decode::toggle_pause(&image)
                    }
                ) {
                    Icon(icon = icon)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slot_reads_progress_as_people_say_it() {
        let mut status = Status {
            completed: 3,
            total: 10,
            ..Status::default()
        };
        assert_eq!(label(&status), "Decoding 3 / 10");
        status.paused = true;
        assert_eq!(label(&status), "Paused 3 / 10");
        status.budget_paused = true;
        assert_eq!(label(&status), "Analysis paused (memory)");
        let idle = Status {
            idle: true,
            failed: 2,
            ..Status::default()
        };
        assert_eq!(label(&idle), "Analysis idle, 2 deferred");
        assert_eq!(label(&Status::default()), "Preparing analysis");
    }
}
