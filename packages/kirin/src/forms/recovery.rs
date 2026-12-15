//! Prompts about crash reports and unsaved work at startup.
//!
//! If Kirin stopped without closing its projects, their working copies may contain unsaved changes
//! (`project::orphans`). One dialog over the first window shows the latest crash report with Copy
//! report and Show report buttons. It also lists each such project. Recovering a project opens it
//! with its changes still unsaved, and discarding deletes them. Projects that the user leaves alone
//! are offered again at the next start.

use crate::state::App;
use crate::widgets::dialogs::show_modal;
use kirin_app::diagnostics::{self, CrashReport};
use kirin_app::project::{self, Orphan};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::widgets::{IconProps, icons};
use kirin_app::text::{ago, tilde};

/// Looks for unseen crash reports and abandoned working copies and opens the recovery dialog.
///
/// Shows the dialog over `window`, or over the window whose modal host registered last if `window`
/// is `None`. The search runs off the UI thread.
pub fn check(window: Option<WindowId>) {
    let app = App::get();
    let _ = app;
    spawn_local(async move {
        let (crashes, orphans) =
            zgui::reactive::blocking(|| (diagnostics::unseen_crashes(), project::orphans())).await;
        if crashes.is_empty() && orphans.is_empty() {
            return;
        }
        show(window, crashes, orphans);
    });
}

/// Shows the recovery dialog for `crashes` and `orphans` over `window`.
///
/// `crashes` is ordered newest first. The first report is shown. The others are only counted.
pub fn show(window: Option<WindowId>, crashes: Vec<CrashReport>, orphans: Vec<Orphan>) {
    let shown = show_modal(window, move |modal| {
        let startup = Startup::new(crashes, orphans);
        let _ = modal;
        view! { StartupDialog(startup) }
    });
    if shown.is_none() {
        log::warn!(target: "kirin::ui", "No window to show recovery in");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Waiting,
    /// The user clicked Discard once. A second click deletes the working copy.
    Confirming,
    Recovering,
    Discarding,
    Recovered,
    Discarded,
}

impl State {
    /// Returns `true` while the row still shows its buttons.
    fn open(self) -> bool {
        matches!(
            self,
            Self::Waiting | Self::Confirming | Self::Recovering | Self::Discarding
        )
    }

    /// Returns `true` while the row recovers or discards its project.
    fn busy(self) -> bool {
        matches!(self, Self::Recovering | Self::Discarding)
    }
}

/// Shared state of the recovery dialog. Each row of unsaved projects has its own state.
#[derive(Copy, Clone)]
struct Startup {
    /// Newest crash report, or `None` if Kirin did not crash.
    crash: StoredValue<Option<CrashReport>, LocalStorage>,
    /// Number of reports saved since the last start beyond the one shown.
    more: usize,
    orphans: StoredValue<Vec<Orphan>, LocalStorage>,
    states: RwSignal<Vec<State>, LocalStorage>,
    copied: RwSignal<bool, LocalStorage>,
}

impl Startup {
    fn new(crashes: Vec<CrashReport>, orphans: Vec<Orphan>) -> Self {
        for report in &crashes {
            report.mark_seen();
        }
        let more = crashes.len().saturating_sub(1);
        let states = vec![State::Waiting; orphans.len()];
        Self {
            crash: StoredValue::new_local(crashes.into_iter().next()),
            more,
            orphans: StoredValue::new_local(orphans),
            states: RwSignal::new_local(states),
            copied: RwSignal::new_local(false),
        }
    }

    fn state(self, index: usize) -> State {
        self.states
            .with(|s| s.get(index).copied().unwrap_or(State::Discarded))
    }

    /// Sets the state of row `index`, or does nothing once the dialog is closed.
    fn set(self, index: usize, state: State) {
        self.states.try_update(|s| {
            if let Some(slot) = s.get_mut(index) {
                *slot = state;
            }
        });
    }

    fn recover(self, index: usize) {
        let Some(orphan) = self.orphans.with_value(|o| o.get(index).cloned()) else {
            return;
        };
        let Some(workspace) = crate::workspace::dock::workspaces::Workspaces::get().frontmost() else {
            return;
        };
        self.set(index, State::Recovering);
        crate::workspace::session::projects::recover_project(workspace, orphan, move |recovered| {
            let state = if recovered {
                State::Recovered
            } else {
                State::Waiting
            };
            self.set(index, state);
        });
    }

    fn discard(self, index: usize) {
        let state = self
            .states
            .with_untracked(|s| s.get(index).copied().unwrap_or(State::Discarded));
        if state == State::Waiting {
            self.set(index, State::Confirming);
            return;
        }
        let Some(orphan) = self.orphans.with_value(|o| o.get(index).cloned()) else {
            return;
        };
        self.set(index, State::Discarding);
        let working = orphan.working;
        // The deletion finishes even if the dialog closes first.
        crate::state::tasks::run(async move {
            zgui::reactive::blocking(move || project::discard_orphan(&working)).await;
            log::info!(target: "kirin::project", "Discarded unsaved changes of {}", orphan.name);
            self.set(index, State::Discarded);
        });
    }

    fn pending(self) -> bool {
        self.states.with(|s| {
            s.iter()
                .any(|s| matches!(s, State::Waiting | State::Confirming))
        })
    }
}

/// Returns the description of a crash. `more` counts the reports saved after `report`.
fn crash_description(report: &CrashReport, more: usize) -> String {
    let time = ago(report.time);
    if report.message.is_empty() {
        tr!("form-crash-description", ago = time, more = more)
    } else {
        tr!(
            "form-crash-description-message",
            ago = time,
            message = report.message.as_str(),
            more = more,
        )
    }
}

#[component]
fn StartupDialog(startup: Startup) -> impl IntoView {
    crate::widgets::controls::install();
    let crashed = startup.crash.with_value(Option::is_some);
    let title = StoredValue::new_local(if crashed {
        tr!("form-crash-title")
    } else {
        tr!("form-recover-title")
    });
    let has_rows = startup.orphans.with_value(|o| !o.is_empty());
    view! {
        DialogContent(class = "ki-dialog-medium") {
            column(class = "ki-dialog-body") {
                DialogHeader {
                    DialogTitle {{title.get_value()}}
                }
                if move || crashed {
                    CrashPart(startup)
                } else {}
                if move || has_rows {
                    SettingsGroup(a11y:label = tr!("unsaved-changes"), class = "ki-dialog-fill") {
                        // The dialog title already labels the section when nothing crashed.
                        if move || crashed {
                            SettingsGroupLabel {{tr!("unsaved-changes")}}
                        } else {}
                        SettingsGroupDescription {{tr!("form-recover-description")}}
                        ItemGroup(class = "kirin-item-list ki-dialog-fill ki-dialog-scroll") {
                            for index in move || (0..startup.orphans.with_value(Vec::len)).collect::<Vec<_>>(), key = |index: &usize| *index {
                                OrphanRow(startup, index)
                            }
                        }
                    }
                } else {}
                row(class = "ki-dialog-actions") {
                    text(class = "kirin-hint kirin-spacer") {
                        {move || if startup.pending() { tr!("form-recover-later") } else { String::new() }}
                    }
                    DialogClose(variant = ButtonVariant::Outline) {{tr!("close")}}
                }
            }
        }
    }
}

#[component]
fn CrashPart(startup: Startup) -> impl IntoView {
    let text = startup.crash.with_value(|report| {
        report
            .as_ref()
            .map(|report| crash_description(report, startup.more))
    });
    let clipboard = try_use_clipboard();
    view! {
        column(class = "ki-dialog-body") {
            text(class = "kirin-hint") {{text.unwrap_or_default()}}
            row(class = "kirin-actions") {
                Button(
                    size = ButtonSize::Sm,
                    variant = ButtonVariant::Outline,
                    on:click = move |_| {
                        if let (Some(clipboard), Some(report)) = (clipboard.as_ref(), startup.crash.get_value()) {
                            clipboard.set_text(ClipboardKind::Standard, report.text());
                            startup.copied.set(true);
                        }
                    }
                ) {{move || if startup.copied.get() { tr!("copied") } else { tr!("form-crash-copy-report") }}}
                Button(
                    size = ButtonSize::Sm,
                    variant = ButtonVariant::Ghost,
                    on:click = move |_| {
                        if let Some(report) = startup.crash.get_value() {
                            if let Err(error) = opener::open(&report.path) {
                                log::warn!(target: "kirin::ui", "Could not open {}: {error}", report.path.display());
                            }
                        }
                    }
                ) {{tr!("form-crash-show-report")}}
            }
        }
    }
}

#[component]
fn OrphanRow(startup: Startup, index: usize) -> impl IntoView {
    let orphan = startup
        .orphans
        .with_value(|o| o.get(index).cloned())
        .expect("rows are the orphans");
    let place = orphan
        .file
        .as_deref()
        .map_or_else(|| tr!("project-untitled"), tilde);
    let detail = tr!(
        "form-recover-detail",
        place = place,
        ago = ago(orphan.changed),
    );
    let state = move || startup.state(index);
    let open = move || state().open();
    let busy = Signal::derive_local(move || state().busy());
    let confirming = move || matches!(state(), State::Confirming | State::Discarding);
    view! {
        Item(size = ItemSize::Sm) {
            ItemMedia { Icon(icon = icons::FILE, class = "kirin-muted") }
            ItemContent(class = "kirin-item-text") {
                ItemTitle {{orphan.name.clone()}}
                ItemDescription {{detail}}
            }
            if move || open() {
                ItemActions {
                    Button(size = ButtonSize::Sm, disabled = busy, on:click = move |_| startup.recover(index)) {
                        if move || state() == State::Recovering { Spinner() } else {}
                        {{tr!("recover")}}
                    }
                    if move || confirming() {
                        Button(
                            size = ButtonSize::Sm,
                            variant = ButtonVariant::Destructive,
                            disabled = busy,
                            on:click = move |_| startup.discard(index)
                        ) {
                            if move || state() == State::Discarding { Spinner() } else {}
                            {{tr!("form-recover-discard-confirm")}}
                        }
                    } else {
                        Button(
                            size = ButtonSize::Sm,
                            variant = ButtonVariant::Ghost,
                            disabled = busy,
                            on:click = move |_| startup.discard(index)
                        ) {{tr!("discard")}}
                    }
                }
            } else {
                text(class = "kirin-hint") {{move || if state() == State::Recovered { tr!("form-recover-recovered") } else { tr!("form-recover-discarded") }}}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn further_reports_are_counted() {
        let mut report = CrashReport {
            path: "/x".into(),
            time: std::time::SystemTime::now(),
            message: String::new(),
        };
        let saved = "A crash report was saved on this computer and was not sent anywhere.";
        assert_eq!(
            crash_description(&report, 0),
            format!("Kirin stopped just now because of an internal error. {saved}")
        );
        report.message = "index out of bounds".into();
        assert_eq!(
            crash_description(&report, 1),
            format!(
                "Kirin stopped just now because of an internal error: index out of bounds. \
                 {saved} One more report was saved since then."
            )
        );
        assert!(crash_description(&report, 3).ends_with(" 3 more reports were saved since then."));
    }
}
