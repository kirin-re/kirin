//! Activity at the right end of the status bar.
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
    let (done, total) = (status.completed, status.total);
    if status.stopped {
        tr!("status-analysis-stopped")
    } else if status.idle {
        if status.failed == 0 {
            tr!("status-analysis-complete")
        } else {
            tr!("status-analysis-idle", count = status.failed)
        }
    } else if status.budget_paused {
        tr!("status-analysis-memory-paused")
    } else if total == 0 && !status.paused {
        tr!("status-analysis-preparing")
    } else if status.paused {
        tr!("status-paused-progress", done = done, total = total)
    } else {
        tr!("status-decoding-progress", done = done, total = total)
    }
}

/// Returns the long description of the analysis slot for `status`. Its tooltip shows it.
pub fn description(status: &Status) -> String {
    let (done, total) = (status.completed, status.total);
    if status.budget_paused {
        tr!(
            "status-analysis-memory-paused-description",
            done = done,
            total = total,
        )
    } else if status.stopped {
        tr!("status-analysis-stopped-description")
    } else if status.idle {
        if status.failed == 0 {
            tr!("status-analysis-complete-description")
        } else {
            tr!("status-analysis-idle-description", count = status.failed)
        }
    } else if total == 0 && !status.paused {
        tr!("status-analysis-preparing")
    } else if status.paused {
        tr!("status-paused-functions", done = done, total = total)
    } else {
        tr!("status-decoding-functions", done = done, total = total)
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
        tr!("status-resume-past-limit")
    } else if status.paused {
        tr!("status-resume-analysis")
    } else {
        tr!("status-pause-analysis")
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
                    a11y:label = tr!("status-analysis-progress")
                )
            }
            if move || running {
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::IconXs,
                    a11y:label = toggle_label.clone(),
                    attr:title = toggle_label.clone(),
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
        assert_eq!(label(&status), "Analysis paused at memory limit");
        let idle = Status {
            idle: true,
            failed: 2,
            ..Status::default()
        };
        assert_eq!(label(&idle), "Analysis idle, 2 functions deferred");
        assert_eq!(label(&Status::default()), "Preparing analysis");
    }
}
