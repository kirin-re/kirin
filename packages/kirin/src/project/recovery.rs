//! Offers crash reports and unsaved work from an earlier session at startup.
//!
//! At startup, Kirin looks for two things:
//!
//! - A crash report that has not been shown yet (`kirin_app::diagnostics`).
//! - Working copies with unsaved changes, left behind when Kirin stopped without closing
//!   their projects (`project::orphans`).
//!
//! A single dialog over the first window shows both. The crash section offers Copy report and
//! Show report. Each project offers Recover, which opens it with its changes still unsaved,
//! and Discard. Projects the user leaves untouched are offered again at the next start.

use crate::workspace::workspaces;
use gpui_kit::{
    component::{
        ActiveTheme, Icon, IconName, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        group_box::GroupBox,
    },
    prelude::FluentBuilder,
    *,
};
use kirin_app::{
    diagnostics::{self, CrashReport},
    project::{self, Orphan},
};
use std::time::SystemTime;

/// Looks for crash reports and left-behind working copies on a background thread.
///
/// If any are found, asks about them in a dialog over the first window.
pub fn check(cx: &mut App) {
    let work = cx
        .background_executor()
        .spawn(async { (diagnostics::unseen_crashes(), project::orphans()) });
    cx.spawn(async move |cx| {
        let (crashes, orphans) = work.await;
        if crashes.is_empty() && orphans.is_empty() {
            return;
        }
        cx.update(|cx| {
            let Some((handle, workspace)) = workspaces::all(cx).into_iter().next() else {
                return;
            };

            for report in &crashes {
                diagnostics::mark_seen(report);
            }
            let _ = handle.update(cx, |_, window, cx| {
                open(crashes, orphans, workspace, window, cx);
            });
        });
    })
    .detach();
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Waiting,

    /// Discard was clicked once, and a second click deletes the working copy.
    Confirming,
    Recovered,
    Discarded,
}

struct Row {
    orphan: Orphan,
    state: State,
}

struct Startup {
    crash: Option<CrashReport>,

    /// Number of further crash reports since the last start, beyond `crash`.
    more: usize,
    rows: Vec<Row>,
    workspace: Entity<crate::workspace::Workspace>,
    copied: bool,
}

fn open(
    crashes: Vec<CrashReport>,
    orphans: Vec<Orphan>,
    workspace: Entity<crate::workspace::Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    let title = if crashes.is_empty() {
        "Recover unsaved changes"
    } else {
        "Kirin quit unexpectedly"
    };
    let more = crashes.len().saturating_sub(1);
    let content = cx.new(|_| Startup {
        crash: crashes.into_iter().next(),
        more,
        rows: orphans
            .into_iter()
            .map(|orphan| Row {
                orphan,
                state: State::Waiting,
            })
            .collect(),
        workspace,
        copied: false,
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        let pending = content
            .read(cx)
            .rows
            .iter()
            .any(|row| matches!(row.state, State::Waiting | State::Confirming));
        dialog
            .title(title)
            .w(px(560.))
            .child(content.clone())
            .footer(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .when(pending, |hint| {
                                hint.child("Projects left as they are are offered again next time.")
                            }),
                    )
                    .child(
                        Button::new("startup-close")
                            .label("Close")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    });
}

impl Startup {
    fn recover(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get_mut(index) else {
            return;
        };
        row.state = State::Recovered;
        let orphan = row.orphan.clone();
        self.workspace.update(cx, |workspace, cx| {
            workspace.recover_project(orphan, window, cx);
        });
        cx.notify();
    }

    fn discard(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get_mut(index) else {
            return;
        };
        if row.state == State::Waiting {
            row.state = State::Confirming;
        } else {
            row.state = State::Discarded;
            let working = row.orphan.working.clone();
            log::info!(target: "kirin::project", "Discarded unsaved changes of {}", row.orphan.name);
            cx.background_executor()
                .spawn(async move { project::discard_orphan(&working) })
                .detach();
        }
        cx.notify();
    }
}

impl Render for Startup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let hint = |text: SharedString| div().text_sm().text_color(muted).child(text);
        let crash = self.crash.clone().map(|report| {
            let path = report.path.clone();
            let when = ago(report.time);
            let message = if report.message.is_empty() {
                "an internal error".to_owned()
            } else {
                format!("an internal error: {}", report.message)
            };
            let more = match self.more {
                0 => String::new(),
                1 => " One more report was saved since.".into(),
                n => format!(" {n} more reports were saved since."),
            };
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(hint(
                    format!(
                        "Kirin stopped {when} because of {message}. A crash report with the \
                         details was saved on this computer; nothing was sent anywhere.{more}"
                    )
                    .into(),
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("startup-copy")
                                .label(if self.copied { "Copied" } else { "Copy report" })
                                .small()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(report) = &this.crash {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            report.text(),
                                        ));
                                        this.copied = true;
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            Button::new("startup-show")
                                .label("Show report")
                                .small()
                                .ghost()
                                .on_click(move |_, _, cx| cx.open_with_system(&path)),
                        ),
                )
        });
        let rows = self.rows.iter().enumerate().map(|(index, row)| {
            let orphan = &row.orphan;
            let place = orphan.file.as_ref().map_or_else(
                || "Untitled project".to_owned(),
                |file| crate::project::analysis::tilde(file),
            );
            let detail = format!("{place} · changed {}", ago(orphan.changed));
            let actions = match row.state {
                State::Waiting | State::Confirming => div()
                    .flex()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        Button::new(("startup-recover", index))
                            .label("Recover")
                            .small()
                            .primary()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.recover(index, window, cx)
                            })),
                    )
                    .child(
                        Button::new(("startup-discard", index))
                            .label(if row.state == State::Confirming {
                                "Discard project?"
                            } else {
                                "Discard"
                            })
                            .small()
                            .map(|button| {
                                if row.state == State::Confirming {
                                    button.danger()
                                } else {
                                    button.ghost()
                                }
                            })
                            .on_click(cx.listener(move |this, _, _, cx| this.discard(index, cx))),
                    ),
                State::Recovered => div().flex_shrink_0().child(hint("Recovered".into())),
                State::Discarded => div().flex_shrink_0().child(hint("Discarded".into())),
            };
            div()
                .flex()
                .items_center()
                .gap_3()
                .py_1()
                .when(index > 0, |row| {
                    row.border_t_1().border_color(cx.theme().border)
                })
                .child(Icon::new(IconName::File).small().text_color(muted))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().truncate().child(orphan.name.clone()))
                        .child(hint(detail.into()).truncate()),
                )
                .child(actions)
        });
        let has_rows = !self.rows.is_empty();
        div()
            .flex()
            .flex_col()
            .gap_5()
            .children(crash)
            .when(has_rows, |content| {
                content.child(
                    GroupBox::new()
                        .id("startup-projects")
                        // Without a crash, the dialog title already names this section.
                        .when(self.crash.is_some(), |group| {
                            group.title(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Unsaved changes"),
                            )
                        })
                        .child(hint(
                            "These projects had changes that were not saved when Kirin \
                             stopped. Recover opens a project with them, still unsaved."
                                .into(),
                        ))
                        .children(rows),
                )
            })
    }
}

// Returns how long ago `time` was in everyday words, such as "2 hours ago".
fn ago(time: SystemTime) -> String {
    let seconds = SystemTime::now()
        .duration_since(time)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (count, unit) = match seconds {
        0..60 => return "just now".into(),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    #[core::prelude::v1::test]
    fn times_read_as_people_say_them() {
        let before = |seconds| SystemTime::now() - Duration::from_secs(seconds);
        assert_eq!(super::ago(before(5)), "just now");
        assert_eq!(super::ago(before(60)), "1 minute ago");
        assert_eq!(super::ago(before(7300)), "2 hours ago");
        assert_eq!(super::ago(before(3 * 86_400 + 10)), "3 days ago");
    }
}
