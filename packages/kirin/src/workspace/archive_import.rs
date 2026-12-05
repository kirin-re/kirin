//! Imports a static library after the user chooses its members.
//!
//! The chosen members become the programs of a single project, each in its own program view.

use super::*;
use gpui_kit::component::{
    Icon, IconName, WindowExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
};
use kirin_app::analysis::open::Member;
use std::collections::BTreeSet;

impl Workspace {
    /// Asks which members of the static library at `path` to import.
    pub(super) fn archive_import_form(
        &mut self,
        path: PathBuf,
        members: Vec<Member>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter members"));
        let workspace = cx.weak_entity();
        let picker = cx.new(|cx| {
            // Every object starts chosen, because most imports want the whole library.
            let chosen = (0..members.len()).filter(|&i| members[i].object).collect();
            MemberPicker {
                _search: cx.subscribe(&search, |this: &mut MemberPicker, search, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.filter = search.read(cx).value().to_lowercase();
                        cx.notify();
                    }
                }),
                search: search.clone(),
                filter: String::new(),
                members,
                chosen,
                path: path.clone(),
                workspace,
                error: None,
            }
        });
        let title = format!(
            "Import members of {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        window.open_dialog(cx, move |dialog, _, _| {
            let picker = picker.clone();
            dialog
                .title(title.clone())
                .w(px(560.))
                .overlay_closable(false)
                .child(picker.clone())
                .on_ok(move |_, window, cx| {
                    picker.update(cx, |picker, cx| picker.import(window, cx))
                })
        });
        cx.defer_in(window, move |_, window, cx| {
            search.update(cx, |input, cx| input.focus(window, cx));
        });
    }

    /// Imports the members `selectors` of the static library at `path`.
    ///
    /// The members go into the project of this window, or into a new untitled project when
    /// the window has none. Each member opens in its own program view.
    pub(super) fn import_members(
        &mut self,
        path: PathBuf,
        selectors: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(request) = self.pending.take() {
            request.cancel();
        }
        let request = OpenRequest::default();
        self.pending = Some(request.clone());
        self.generation += 1;
        let generation = self.generation;
        self.dismiss_banner("open");

        // `None` creates a new project instead of adding to the project of this window.
        let target = self.import_target(cx);
        let open: Vec<String> = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .keys()
            .cloned()
            .collect();
        let adding = target.is_some();
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        self.opening_name = Some(name.clone());
        cx.notify();
        let source = path.clone();
        let work = cx.background_executor().spawn(async move {
            let mut opened = Vec::new();

            for selector in &selectors {
                let program = request
                    .import_member_with(&source, selector, None)
                    .map_err(|e| format!("{selector}: {e}"))?;
                let prepared = program.prepare()?;

                // Members that are already open, in any project, are not added twice.
                if !open.contains(&prepared.view.program.image) {
                    opened.push(prepared);
                }
            }
            if adding {
                return Ok((None, opened));
            }
            let [first, rest @ ..] = opened.as_slice() else {
                return Err("Those members are open already".to_owned());
            };
            let mut knowledge =
                kirin_app::project::create(&first.view.program, Some(&first.source))?;
            for program in rest {
                match kirin_app::project::add_program(
                    &knowledge,
                    &program.view.program,
                    &program.source,
                ) {
                    Ok(added) => knowledge = added,
                    Err(error) => {
                        kirin_app::project::discard(&knowledge);
                        return Err(error);
                    }
                }
            }
            Ok((Some(knowledge), opened))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    if let Ok((Some(knowledge), _)) = &result {
                        kirin_app::project::discard(knowledge);
                    }
                    return;
                }
                this.pending = None;
                this.opening_name = None;

                match result {
                    Ok((None, opened)) => match target {
                        Some(project) if !opened.is_empty() => {
                            this.add_to_project(project, opened, window, cx)
                        }
                        _ => alerts::toast(
                            window,
                            alerts::Tone::Info,
                            "Those members are open already.",
                            cx,
                        ),
                    },
                    Ok((Some(knowledge), opened)) => {
                        let stem = path
                            .file_stem()
                            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                        // The members of a thin archive are files, which may share a name in
                        // different directories.
                        let names = kirin_app::project::distinct_names(
                            &opened
                                .iter()
                                .map(|p| p.source.as_path())
                                .collect::<Vec<_>>(),
                        );
                        knowledge::install(
                            opened
                                .iter()
                                .zip(names)
                                .map(|(p, name)| kirin_app::project::ProjectProgram {
                                    image: p.view.program.image.clone(),
                                    name: match &p.view.program.member {
                                        Some(_) => p.view.program.name.clone(),
                                        None => name,
                                    },
                                    source: p.source.clone(),
                                    raw: None,
                                    analysis: p.view.program.analysis.clone(),
                                    manual: false,
                                    member: p
                                        .view
                                        .program
                                        .member
                                        .as_ref()
                                        .map(|member| member.selector.clone()),
                                })
                                .collect(),
                            stem,
                            knowledge,
                            None,
                            this.window_id,
                            cx,
                        );
                        let imported = opened.iter().map(super::import_target::imported).collect();

                        for prepared in opened {
                            this.open_analyzed(prepared, None, window, cx);
                        }
                        crate::project::analysis::after_import(imported, window, cx);
                    }
                    Err(error) => {
                        this.show_banner(Banner {
                            key: "open",
                            tone: alerts::Tone::Error,
                            title: Some(format!("Could not import {name}")),
                            message: error,
                            retry: None,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

struct MemberPicker {
    search: Entity<InputState>,
    _search: Subscription,

    /// Lowercase filter text.
    filter: String,
    members: Vec<Member>,

    /// Indices into `members`.
    chosen: BTreeSet<usize>,
    path: PathBuf,
    workspace: WeakEntity<Workspace>,
    error: Option<String>,
}
impl MemberPicker {
    fn shown(&self) -> Vec<usize> {
        (0..self.members.len())
            .filter(|&i| {
                self.filter.is_empty()
                    || self.members[i]
                        .selector
                        .to_lowercase()
                        .contains(&self.filter)
            })
            .collect()
    }

    /// Imports the chosen members and returns `true` if the dialog should close.
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let selectors: Vec<String> = self
            .chosen
            .iter()
            .map(|&i| self.members[i].selector.clone())
            .collect();
        if selectors.is_empty() {
            self.error = Some("Choose at least one member to import.".into());
            cx.notify();
            return false;
        }
        let path = self.path.clone();
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.import_members(path, selectors, window, cx)
        });
        true
    }

    /// Chooses every shown object, or clears the shown members.
    fn choose_shown(&mut self, choose: bool, cx: &mut Context<Self>) {
        for i in self.shown() {
            if choose && self.members[i].object {
                self.chosen.insert(i);
            } else if !choose {
                self.chosen.remove(&i);
            }
        }
        self.error = None;
        cx.notify();
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.0),
    }
}
impl Render for MemberPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown();
        let objects = self.members.iter().filter(|m| m.object).count();
        let weak = cx.entity().downgrade();
        let rows = shown.clone();
        let list = div()
            .h(px(320.))
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .p_1()
            .child(if rows.is_empty() {
                div()
                    .p_3()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("No member matches this filter.")
                    .into_any_element()
            } else {
                let members = self.members.clone();
                let chosen = self.chosen.clone();
                uniform_list("archive-members", rows.len(), move |range, _, cx| {
                    range
                        .map(|row| {
                            let index = rows[row];
                            let member = &members[index];
                            let weak = weak.clone();
                            div()
                                .w_full()
                                .h(px(28.))
                                .px_2()
                                .flex()
                                .items_center()
                                .gap_3()
                                .text_sm()
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Checkbox::new(("archive-member", index))
                                            .label(member.selector.clone())
                                            .checked(chosen.contains(&index))
                                            .disabled(!member.object)
                                            .on_click(move |checked: &bool, _, cx| {
                                                let _ = weak.update(cx, |this, cx| {
                                                    if *checked {
                                                        this.chosen.insert(index);
                                                    } else {
                                                        this.chosen.remove(&index);
                                                    }
                                                    this.error = None;
                                                    cx.notify();
                                                });
                                            }),
                                    ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(if member.object {
                                            size(member.size)
                                        } else {
                                            "Not an object file".into()
                                        }),
                                )
                        })
                        .collect::<Vec<_>>()
                })
                .size_full()
                .into_any_element()
            });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "This is a static library. The members you choose are imported into \
                         one project, each in its own view.",
                    ),
            )
            .child(
                Input::new(&self.search)
                    .prefix(Icon::new(IconName::Search).text_color(cx.theme().muted_foreground)),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("archive-all")
                            .label("Select all")
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| this.choose_shown(true, cx))),
                    )
                    .child(
                        Button::new("archive-none")
                            .label("Select none")
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| this.choose_shown(false, cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{} of {objects} chosen", self.chosen.len())),
                    )
                    .child(
                        Button::new("archive-import")
                            .label("Import")
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.import(window, cx) {
                                    window.close_dialog(cx);
                                }
                            })),
                    ),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(div().text_sm().text_color(cx.theme().danger).child(error))
            })
    }
}
