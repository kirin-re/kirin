//! Project files: opening, saving, closing and the unsaved-changes prompts.
//!
//! A project is found by any of its programs' image identities (see
//! `knowledge_ui::Projects`); a static library's members can share one.
//! Its edits land in a private working copy at once; Save writes the file.
use crate::{Workspace, alerts, knowledge_ui, panel_hub, program_panel::ProgramPanel};
use gpui_kit::{
    component::{
        ActiveTheme, WindowExt,
        button::{Button, ButtonVariants},
        dock::{DockLayout, DockPlacement, panel_handle},
    },
    *,
};
use kirin_application::project;
use std::{cell::Cell, path::PathBuf, rc::Rc};

/// The project of the active program view.
pub fn active_image(cx: &App) -> Option<String> {
    let hub = panel_hub::hub(cx).read(cx);
    hub.sources
        .last_active
        .get(&1)
        .and_then(|id| hub.contexts.get(id))
        .map(|context| context.program.image.clone())
}

/// The last view of a project was closed; the workspace decides what
/// happens to the project.
pub struct ViewsClosed {
    pub image: String,
    /// Held until the user decides, so Cancel can put the view back.
    pub panel: Entity<ProgramPanel>,
}
impl EventEmitter<ViewsClosed> for panel_hub::PanelHub {}

/// Called when a program view leaves the dock. Checked after the current
/// update, so a view replaced in the same update (a layout reset) does not
/// count as closing its project.
pub fn view_removed(image: String, panel: Entity<ProgramPanel>, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |_, cx| {
        let hub = panel_hub::hub(cx);
        let open = {
            let hub = hub.read(cx);
            // Any view of any of the project's programs keeps it open.
            hub.knowledge.get(&image).is_none_or(|project| {
                hub.contexts
                    .values()
                    .any(|c| project.images.contains(&c.program.image))
            })
        };
        if !open {
            hub.update(cx, |_, cx| cx.emit(ViewsClosed { image, panel }));
        }
    });
}

/// What to do with unsaved changes.
#[derive(Clone, Copy)]
enum Choice {
    Save,
    Discard,
    Cancel,
}

/// Asks Save / Don't save / Cancel. Dismissing the dialog cancels.
fn ask_unsaved(
    title: String,
    description: String,
    save: &'static str,
    window: &mut Window,
    cx: &mut App,
    then: impl Fn(Choice, &mut Window, &mut App) + 'static,
) {
    let then = Rc::new(then);
    let decided = Rc::new(Cell::new(false));
    window.open_dialog(cx, move |dialog, _, cx| {
        let choose = |id: &'static str, label: &'static str, choice: Choice| {
            let (then, decided) = (then.clone(), decided.clone());
            Button::new(id).label(label).on_click(move |_, window, cx| {
                decided.set(true);
                window.close_dialog(cx);
                then(choice, window, cx);
            })
        };
        let (closed, decided_on_close) = (then.clone(), decided.clone());
        dialog
            .title(title.clone())
            .overlay_closable(false)
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(description.clone()),
            )
            .on_close(move |_, window, cx| {
                if !decided_on_close.replace(true) {
                    closed(Choice::Cancel, window, cx);
                }
            })
            .footer(
                div()
                    .flex()
                    .gap_2()
                    .child(choose("unsaved-save", save, Choice::Save).primary())
                    .child(choose("unsaved-discard", "Don't save", Choice::Discard).ghost())
                    .child(choose("unsaved-cancel", "Cancel", Choice::Cancel).ghost()),
            )
    });
}

/// Sentence listing project names: "a", "a and b", "a, b and 2 others".
fn names(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} others", rest.len()),
    }
}

impl Workspace {
    pub(crate) fn choose_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open project".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = selection.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| this.open_project(path, window, cx));
            }
        })
        .detach();
    }

    /// Opens a project file: its working copy, then its analysis.
    pub(crate) fn open_project(
        &mut self,
        file: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(request) = self.pending.take() {
            request.cancel();
        }
        let request = kirin_application::open::OpenRequest::default();
        self.pending = Some(request.clone());
        self.generation += 1;
        let generation = self.generation;
        self.dismiss_banner("open");
        self.opening_name = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let open: Vec<String> = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .keys()
            .cloned()
            .collect();
        let path = file.clone();
        cx.notify();
        enum Outcome {
            Opened(
                Box<(
                    project::Opened,
                    Vec<kirin_application::open::PreparedProgram>,
                )>,
            ),
            AlreadyOpen(String),
        }
        let work = cx.background_executor().spawn(async move {
            if let Ok(images) = project::images_of(&path)
                && let Some(image) = images.into_iter().find(|image| open.contains(image))
            {
                return Ok(Outcome::AlreadyOpen(image));
            }
            let opened = project::open(&path)?;
            let analyses = opened
                .programs
                .iter()
                .map(|program| request.run_program(program)?.prepare())
                .collect::<Result<Vec<_>, String>>();
            match analyses {
                Ok(prepared) => Ok(Outcome::Opened(Box::new((opened, prepared)))),
                Err(error) => {
                    project::discard(&opened.knowledge);
                    Err(error)
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    if let Ok(Outcome::Opened(opened)) = result {
                        project::discard(&opened.0.knowledge);
                    }
                    return;
                }
                this.pending = None;
                this.opening_name = None;
                match result {
                    Ok(Outcome::Opened(opened)) => {
                        let (opened, prepared) = *opened;
                        let name = file
                            .file_stem()
                            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                        knowledge_ui::install(
                            opened.programs,
                            name,
                            opened.knowledge,
                            Some(file.clone()),
                            cx,
                        );
                        for prepared in prepared {
                            this.open_analyzed(prepared, Some(file.clone()), window, cx);
                        }
                    }
                    Ok(Outcome::AlreadyOpen(image)) => {
                        this.reveal_project(&image, window, cx);
                        alerts::toast(
                            window,
                            alerts::Tone::Info,
                            "That project is already open.",
                            cx,
                        );
                    }
                    Err(error) => {
                        let name = file
                            .file_name()
                            .unwrap_or(file.as_os_str())
                            .to_string_lossy()
                            .into_owned();
                        this.show_banner(crate::Banner {
                            key: "open",
                            tone: alerts::Tone::Error,
                            title: Some(format!("Could not open {name}")),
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

    /// Focuses a view of the project.
    pub(crate) fn reveal_project(
        &mut self,
        image: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = {
            let hub = panel_hub::hub(cx).read(cx);
            hub.contexts
                .iter()
                .find(|(_, context)| context.program.image == image)
                .and_then(|(id, _)| hub.views.get(id))
                .and_then(|view| view.upgrade())
        };
        if let Some(view) = view {
            let id = panel_handle(view.clone()).panel_id(cx);
            let focus = view.read(cx).focus.clone();
            self.dock
                .update(cx, |dock, cx| dock.select_panel(id, window, cx));
            window.focus(&focus, cx);
        }
    }

    /// Saves the project, asking for a file when it has none or `choose`.
    /// `then` learns whether it was saved.
    pub(crate) fn save_project(
        &mut self,
        image: String,
        choose: bool,
        then: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(&image)
            .map(|state| {
                (
                    state.document.clone(),
                    state.file.clone(),
                    state.source.clone(),
                    state.title(),
                )
            });
        let Some((Some(document), file, source, title)) = state else {
            alerts::toast(
                window,
                alerts::Tone::Info,
                "The project is still being prepared. Try again in a moment.",
                cx,
            );
            then(self, false, window, cx);
            return;
        };
        if let Some(file) = file.clone().filter(|_| !choose) {
            self.write_project(image, document, file, then, window, cx);
            return;
        }
        let directory = file
            .as_ref()
            .or(source.as_ref())
            .and_then(|path| path.parent())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let suggested = format!("{title}.{}", project::EXTENSION);
        let selection = cx.prompt_for_new_path(&directory, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let chosen = selection.await;
            let _ = this.update_in(cx, |this, window, cx| match chosen {
                Ok(Ok(Some(path))) => {
                    let path = project::with_extension(&path);
                    this.write_project(image, document, path, then, window, cx);
                }
                Ok(Ok(None)) => then(this, false, window, cx),
                error => {
                    alerts::toast(
                        window,
                        alerts::Tone::Error,
                        format!("Could not show the file picker: {error:?}"),
                        cx,
                    );
                    then(this, false, window, cx);
                }
            });
        })
        .detach();
    }

    fn write_project(
        &mut self,
        image: String,
        document: std::sync::Arc<kirin_application::knowledge::Knowledge>,
        file: PathBuf,
        then: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revision = document.revision();
        let target = file.clone();
        let work = cx
            .background_executor()
            .spawn(async move { project::save(&document, &target) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    let raw = panel_hub::hub(cx).update(cx, |hub, cx| {
                        let state = hub.knowledge.get_mut(&image)?;
                        state.file = Some(file.clone());
                        state.saved = revision;
                        cx.notify();
                        Some(state.source.clone())
                    });
                    this.remember_project(&image, &file, raw.flatten(), cx);
                    this.save(cx);
                    then(this, true, window, cx);
                }
                Err(error) => {
                    alerts::toast(window, alerts::Tone::Error, error, cx);
                    then(this, false, window, cx);
                }
            });
        })
        .detach();
    }

    /// Lists a saved project among the recent files.
    pub(crate) fn remember_project(
        &mut self,
        image: &str,
        file: &std::path::Path,
        source: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let program = {
            let hub = panel_hub::hub(cx).read(cx);
            hub.contexts
                .values()
                .find(|context| context.program.image == image)
                .map(|context| context.program.clone())
        };
        self.recent.opened(file.to_owned());
        let title = file
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        let detail = match program.as_ref().and_then(|p| p.raw_image.as_ref()) {
            Some(raw) => crate::raw_label(raw, source.as_deref().unwrap_or(file)),
            None => file.display().to_string(),
        };
        self.recent.set_label(file.to_owned(), title, detail);
        self.persist_recent(cx);
    }

    /// Closes every view of a project, asking about unsaved changes first.
    pub(crate) fn close_project(
        &mut self,
        image: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((modified, title)) = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(&image)
            .map(|state| (state.modified(), state.title()))
        else {
            return;
        };
        if !modified {
            self.remove_project(&image, window, cx);
            return;
        }
        let workspace = cx.entity().downgrade();
        ask_unsaved(
            format!("Save changes to {title}?"),
            "Your changes are lost if you don't save them.".into(),
            "Save",
            window,
            cx,
            move |choice, window, cx| {
                let image = image.clone();
                let _ = workspace.update(cx, |this, cx| match choice {
                    Choice::Save => this.save_project(
                        image.clone(),
                        false,
                        move |this, saved, window, cx| {
                            if saved {
                                this.remove_project(&image, window, cx);
                            }
                        },
                        window,
                        cx,
                    ),
                    Choice::Discard => this.remove_project(&image, window, cx),
                    Choice::Cancel => {}
                });
            },
        );
    }

    /// Forgets a project and removes its views, without asking.
    fn remove_project(&mut self, image: &str, window: &mut Window, cx: &mut Context<Self>) {
        let images = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(image)
            .map_or_else(|| vec![image.to_owned()], |project| project.images.clone());
        // Forget it first, so its views closing do not ask again.
        knowledge_ui::close(image, cx);
        let views: Vec<_> = {
            let hub = panel_hub::hub(cx).read(cx);
            hub.contexts
                .iter()
                .filter(|(_, context)| images.contains(&context.program.image))
                .filter_map(|(id, _)| hub.views.get(id)?.upgrade())
                .collect()
        };
        self.dock.update(cx, |dock, cx| {
            for view in views {
                dock.remove_panel(view, window, cx);
            }
        });
        self.save(cx);
        cx.notify();
    }

    /// The last view of a project was closed from its tab.
    pub(crate) fn views_closed(
        &mut self,
        event: &ViewsClosed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((modified, title)) = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(&event.image)
            .map(|state| (state.modified(), state.title()))
        else {
            return;
        };
        if !modified {
            knowledge_ui::close(&event.image, cx);
            return;
        }
        let (image, panel) = (event.image.clone(), event.panel.clone());
        let workspace = cx.entity().downgrade();
        ask_unsaved(
            format!("Save changes to {title}?"),
            "This was its last open view. Your changes are lost if you don't save them.".into(),
            "Save",
            window,
            cx,
            move |choice, window, cx| {
                let (image, panel) = (image.clone(), panel.clone());
                let _ = workspace.update(cx, |this, cx| match choice {
                    Choice::Save => this.save_project(
                        image.clone(),
                        false,
                        move |this, saved, window, cx| {
                            if saved {
                                knowledge_ui::close(&image, cx);
                            } else {
                                this.reopen_view(panel, window, cx);
                            }
                        },
                        window,
                        cx,
                    ),
                    Choice::Discard => knowledge_ui::close(&image, cx),
                    Choice::Cancel => this.reopen_view(panel, window, cx),
                });
            },
        );
    }

    /// Puts a closed view back, as if it had not been closed.
    fn reopen_view(
        &mut self,
        panel: Entity<ProgramPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = panel.read(cx).focus.clone();
        let replace_empty = panel_hub::hub(cx).read(cx).views.is_empty();
        self.dock.update(cx, |dock, cx| {
            if replace_empty {
                dock.set_center(
                    DockLayout::tabs().panel_view(panel_handle(panel), cx),
                    window,
                    cx,
                );
            } else {
                dock.add_panel_view(panel_handle(panel), DockPlacement::Center, None, window, cx);
            }
        });
        window.focus(&focus, cx);
        self.save(cx);
    }

    /// Quits once every modified project is saved or discarded.
    pub(crate) fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let modified: Vec<(String, String)> = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .iter()
            .filter(|(_, state)| state.modified())
            .map(|(image, state)| (image.clone(), state.title()))
            .collect();
        if modified.is_empty() {
            self.finish_quit(window, cx);
            return;
        }
        let titles: Vec<String> = modified.iter().map(|(_, title)| title.clone()).collect();
        let (title, save) = if titles.len() == 1 {
            (
                format!("Save changes to {} before quitting?", titles[0]),
                "Save",
            )
        } else {
            (
                format!("Save changes to {} projects before quitting?", titles.len()),
                "Save all",
            )
        };
        let workspace = cx.entity().downgrade();
        let images: Vec<String> = modified.into_iter().map(|(image, _)| image).collect();
        ask_unsaved(
            title,
            if titles.len() == 1 {
                "Your changes are lost if you don't save them.".into()
            } else {
                format!(
                    "Unsaved: {}. Your changes are lost if you don't save them.",
                    names(&titles)
                )
            },
            save,
            window,
            cx,
            move |choice, window, cx| {
                let images = images.clone();
                let _ = workspace.update(cx, |this, cx| match choice {
                    Choice::Save => this.save_then_quit(images, window, cx),
                    Choice::Discard => this.finish_quit(window, cx),
                    Choice::Cancel => {}
                });
            },
        );
    }

    fn save_then_quit(
        &mut self,
        mut images: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(image) = images.pop() else {
            self.finish_quit(window, cx);
            return;
        };
        self.save_project(
            image,
            false,
            move |this, saved, window, cx| {
                // A cancelled Save As cancels quitting.
                if saved {
                    this.save_then_quit(images, window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Closes untitled projects (a later session could not reopen them),
    /// deletes every working copy and quits.
    fn finish_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let untitled: Vec<String> = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .iter()
            .filter(|(_, state)| state.file.is_none())
            .map(|(image, _)| image.clone())
            .collect();
        for image in untitled {
            self.remove_project(&image, window, cx);
        }
        // Saved projects stay listed, so the session records their files.
        for state in panel_hub::hub(cx).read(cx).knowledge.values() {
            if let Some(document) = &state.document {
                project::discard(document);
            }
        }
        cx.quit();
    }
}

#[cfg(test)]
mod tests {
    #[core::prelude::v1::test]
    fn unsaved_project_names_read_as_a_sentence() {
        let list = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(super::names(&list(&["a"])), "a");
        assert_eq!(super::names(&list(&["a", "b"])), "a and b");
        assert_eq!(
            super::names(&list(&["a", "b", "c", "d"])),
            "a, b and 2 others"
        );
    }
}
