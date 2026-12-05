//! Opens, saves and closes project files, and asks about unsaved changes.
//!
//! A project is found by the image identity of any of its programs, see
//! `project::knowledge::Projects`. The members of a static library, and files added to a
//! project, share a single project. Each main window holds at most one project.
//! Edits land in a private working copy immediately, and Save writes the project file.

use crate::{
    panel_hub, panels::program::ProgramPanel, project::knowledge, widgets::alerts,
    workspace::Workspace,
};
use gpui_kit::{
    component::{
        ActiveTheme, WindowExt,
        button::{Button, ButtonVariants},
        dock::{DockLayout, DockPlacement, panel_handle},
    },
    *,
};
use kirin_app::project;
use std::{cell::Cell, path::PathBuf, rc::Rc};

/// Event emitted when the last view of a project closes.
///
/// The workspace of the window decides what happens to the project.
pub struct ViewsClosed {
    pub image: String,

    /// Id of the main window that held the view.
    pub window: u64,

    /// Held until the user decides, so Cancel can put the view back.
    pub panel: Entity<ProgramPanel>,
}
impl EventEmitter<ViewsClosed> for panel_hub::PanelHub {}

/// Emits `ViewsClosed` if the program view leaving the dock was the last view of its project.
///
/// The check runs after the current update, so a view replaced in the same update, such
/// as during a layout reset, does not count as closing its project.
pub fn view_removed(image: String, panel: Entity<ProgramPanel>, window: &mut Window, cx: &mut App) {
    let id = super::workspaces::id(window);
    window.defer(cx, move |_, cx| {
        let hub = panel_hub::hub(cx);
        let open = {
            let hub = hub.read(cx);

            // A view of any program in the project keeps the project open.
            hub.knowledge.get(&image).is_none_or(|project| {
                hub.contexts
                    .values()
                    .any(|c| project.images.contains(&c.program.image))
            })
        };
        if !open {
            hub.update(cx, |_, cx| {
                cx.emit(ViewsClosed {
                    image,
                    window: id,
                    panel,
                })
            });
        }
    });
}

/// Returns the project image and title if `panel` is the last view of a modified project.
fn last_view_of_modified(panel: component::dock::PanelId, cx: &App) -> Option<(String, String)> {
    let hub = panel_hub::hub(cx).read(cx);
    let (id, view) = hub.views.iter().find_map(|(id, view)| {
        let view = view.upgrade()?;
        (component::dock::PanelId::from(view.entity_id()) == panel).then_some((*id, view))
    })?;
    let image = view.read(cx).view.program.image.clone();
    let project = hub.knowledge.get(&image)?;
    let others = hub
        .contexts
        .iter()
        .any(|(other, context)| *other != id && project.images.contains(&context.program.image));
    (!others && project.modified()).then(|| (image, project.title()))
}

/// User decision about unsaved changes.
#[derive(Clone, Copy)]
enum Choice {
    Save,
    Discard,
    Cancel,
}

/// Source that `Workspace::load` opens.
///
/// This is a project file, or a working copy left behind by a Kirin process that stopped.
enum Load {
    File(PathBuf),
    Recovered(project::Orphan),
}
impl Load {
    /// Returns the project file, or `None` for a recovered untitled project.
    fn file(&self) -> Option<PathBuf> {
        match self {
            Load::File(file) => Some(file.clone()),
            Load::Recovered(orphan) => orphan.file.clone(),
        }
    }

    /// Returns the file to read: the project file or the recovered working copy.
    fn path(&self) -> PathBuf {
        match self {
            Load::File(file) => file.clone(),
            Load::Recovered(orphan) => orphan.working.clone(),
        }
    }

    fn label(&self) -> String {
        match self {
            Load::File(file) => file
                .file_name()
                .unwrap_or(file.as_os_str())
                .to_string_lossy()
                .into_owned(),
            Load::Recovered(orphan) => orphan.name.clone(),
        }
    }
}

/// Asks Save, Don't save or Cancel, and passes the choice to `then`.
///
/// Dismissing the dialog counts as Cancel.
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

/// Formats project names as a sentence: "a", "a and b", "a, b and 2 others".
fn names(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} others", rest.len()),
    }
}

impl Workspace {
    pub(super) fn choose_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    /// Returns the first image of the project in this window.
    pub(super) fn project(&self, cx: &App) -> Option<String> {
        panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .of_window(self.window_id)
            .map(|(image, _)| image.clone())
    }

    /// Returns `true` if this window has a project or is busy creating one.
    ///
    /// Another project then opens in a new window.
    pub(super) fn occupied(&self, cx: &App) -> bool {
        self.pending.is_some() || self.project(cx).is_some() || self.has_views(cx)
    }

    /// Opens a project file.
    ///
    /// If the project is already open, shows it. Otherwise, opens it in this window, or in a
    /// new window when this window is occupied.
    pub(crate) fn open_project(
        &mut self,
        file: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open: Vec<String> = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .keys()
            .cloned()
            .collect();
        let path = file.clone();
        let work = cx.background_executor().spawn(async move {
            project::images_of(&path)
                .ok()
                .and_then(|images| images.into_iter().find(|image| open.contains(image)))
        });
        cx.spawn_in(window, async move |this, cx| {
            let already = work.await;
            let _ = this.update_in(cx, |this, window, cx| match already {
                Some(image) => {
                    this.show_open_project(&image, "That project is open already.", window, cx)
                }
                None if this.occupied(cx) => {
                    super::workspaces::open_then(cx, move |this, window, cx| {
                        this.load_project(file, window, cx)
                    })
                }
                None => this.load_project(file, window, cx),
            });
        })
        .detach();
    }

    /// Shows the open project holding `image` in whichever window has it, with `message`.
    pub(super) fn show_open_project(
        &mut self,
        image: &str,
        message: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(image)
            .map(|project| project.window);
        match owner.and_then(|owner| super::workspaces::by_id(owner, cx)) {
            Some((handle, workspace)) if owner != Some(self.window_id) => {
                // The toast also appears here, because a compositor may refuse to raise the
                // other window.
                alerts::toast(
                    window,
                    alerts::Tone::Info,
                    format!("{message} It is in another window."),
                    cx,
                );
                let image = image.to_owned();
                let _ = handle.update(cx, |_, window, cx| {
                    window.activate_window();
                    workspace.update(cx, |workspace, cx| {
                        workspace.reveal_project(&image, window, cx);
                    });
                });
            }
            _ => {
                self.reveal_project(image, window, cx);
                alerts::toast(window, alerts::Tone::Info, message, cx);
            }
        }
    }

    /// Opens a project file in this window: first its working copy, then its analysis.
    pub(super) fn load_project(
        &mut self,
        file: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.load(Load::File(file), window, cx)
    }

    /// Recovers a working copy left behind by a Kirin process that stopped.
    ///
    /// The project opens in this window, or in a new window when this window is occupied.
    pub(crate) fn recover_project(
        &mut self,
        orphan: project::Orphan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.occupied(cx) {
            super::workspaces::open_then(cx, move |this, window, cx| {
                this.load(Load::Recovered(orphan), window, cx)
            });
        } else {
            self.load(Load::Recovered(orphan), window, cx);
        }
    }

    fn load(&mut self, load: Load, window: &mut Window, cx: &mut Context<Self>) {
        let file = load.file();
        let recovered = match &load {
            Load::Recovered(orphan) => Some(orphan.clone()),
            Load::File(_) => None,
        };

        if let Some(request) = self.pending.take() {
            request.cancel();
        }
        let request = kirin_app::analysis::open::OpenRequest::default();
        self.pending = Some(request.clone());
        self.generation += 1;
        let generation = self.generation;
        self.dismiss_banner("open");
        self.opening_name = Some(load.label());
        let open: Vec<String> = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .keys()
            .cloned()
            .collect();
        let path = load.path();
        let label = load.label();
        cx.notify();
        type Pending = Option<kirin_core::analysis::AnalysisOptions>;
        enum Outcome {
            Opened(
                Box<(
                    project::Opened,
                    Vec<(kirin_app::analysis::open::PreparedProgram, Pending)>,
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
            let opened = match &load {
                Load::File(file) => project::open(file)?,
                Load::Recovered(orphan) => project::recover(orphan)?,
            };
            let analyses = opened
                .programs
                .iter()
                .map(|program| {
                    let (opened, pending) = request.load_program(program)?;
                    Ok((opened.prepare()?, pending))
                })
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
                        let name = match (&file, &recovered) {
                            (Some(file), _) => file
                                .file_stem()
                                .map_or_else(String::new, |s| s.to_string_lossy().into_owned()),
                            (None, Some(orphan)) => orphan.name.clone(),
                            (None, None) => String::new(),
                        };
                        let image = opened.programs.first().map(|p| p.image.clone());
                        knowledge::install(
                            opened.programs,
                            name,
                            opened.knowledge,
                            file.clone(),
                            this.window_id,
                            cx,
                        );

                        // Recovered changes are not in the project file yet, so the project
                        // keeps the saved revision recorded with the working copy.
                        if let (Some(orphan), Some(image)) = (&recovered, image) {
                            panel_hub::hub(cx).update(cx, |hub, cx| {
                                if let Some(state) = hub.knowledge.get_mut(&image) {
                                    state.saved = orphan.saved;
                                }
                                cx.notify();
                            });
                        }
                        for (prepared, pending) in prepared {
                            // Analysis missing from the cache runs again in the background,
                            // with the options the project recorded.
                            let target = super::import_target::imported(&prepared);
                            this.open_analyzed(prepared, file.clone(), window, cx);

                            if let Some(options) = pending {
                                crate::project::analysis::start(
                                    vec![target],
                                    crate::project::analysis::Choice {
                                        options,
                                        scan_folder: false,
                                    },
                                    cx,
                                );
                            }
                        }
                    }
                    Ok(Outcome::AlreadyOpen(image)) => {
                        this.show_open_project(&image, "That project is open already.", window, cx)
                    }
                    Err(error) => {
                        let name = label;
                        this.show_banner(super::Banner {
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

    /// Shows and focuses a view of the project holding `image`.
    pub(super) fn reveal_project(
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
            self.show_view(view, |_, _| {}, window, cx);
        }
    }

    //
    // MARK: Saving
    //
    /// Saves the project, asking for a file if it has none or if `choose` is set.
    ///
    /// `then` receives `true` if the project was saved.
    pub(super) fn save_project(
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
            .or_else(dirs::home_dir)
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
        document: std::sync::Arc<kirin_app::knowledge::Knowledge>,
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

    /// Adds a saved project to the recent files.
    pub(super) fn remember_project(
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
        let title = file
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        let detail = match program.as_ref().and_then(|p| p.raw_image.as_ref()) {
            Some(raw) => raw_label(raw, source.as_deref().unwrap_or(file)),
            None => file.display().to_string(),
        };
        super::workspaces::update_recent(cx, |recent| {
            recent.opened(file.to_owned());
            recent.set_label(file.to_owned(), title, detail);
        });
    }

    //
    // MARK: Closing
    //
    /// Closes every view of a project, asking about unsaved changes first.
    pub(super) fn close_project(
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
        // Forgets the project first, so closing its views does not ask again.
        knowledge::close(image, cx);
        let views: Vec<_> = {
            let hub = panel_hub::hub(cx).read(cx);
            hub.contexts
                .iter()
                .filter(|(_, context)| images.contains(&context.program.image))
                .filter_map(|(id, _)| hub.views.get(id)?.upgrade())
                .collect()
        };

        // Views in detached windows are removed from the docks of those windows.
        for (handle, host) in super::detached::of(self.window_id, cx) {
            let dock = host.read(cx).dock.clone();
            let views = views.clone();
            let _ = handle.update(cx, |_, window, cx| {
                dock.update(cx, |dock, cx| {
                    for view in views {
                        dock.remove_panel(view, window, cx);
                    }
                })
            });
        }
        self.dock.update(cx, |dock, cx| {
            for view in views {
                dock.remove_panel(view, window, cx);
            }
        });
        self.save(cx);
        cx.notify();
    }

    /// Closes a dock panel with `close`, asking first about unsaved changes when needed.
    ///
    /// The question appears only when the panel is the last view of a modified project.
    ///
    /// - Save closes the panel once the project is saved.
    /// - Don't save closes the panel and discards the changes.
    /// - Cancel leaves everything as it was.
    pub(super) fn close_view_asking(
        &mut self,
        panel: component::dock::PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
        close: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some((image, title)) = last_view_of_modified(panel, cx) else {
            close(self, window, cx);
            return;
        };
        let workspace = cx.entity().downgrade();
        let close = Rc::new(Cell::new(Some(close)));
        ask_unsaved(
            format!("Save changes to {title}?"),
            "This is its last open view. Your changes are lost if you don't save them.".into(),
            "Save",
            window,
            cx,
            move |choice, window, cx| {
                let Some(close) = close.take() else { return };
                let image = image.clone();
                let _ = workspace.update(cx, |this, cx| match choice {
                    Choice::Save => this.save_project(
                        image,
                        false,
                        move |this, saved, window, cx| {
                            if saved {
                                close(this, window, cx);
                            }
                        },
                        window,
                        cx,
                    ),
                    Choice::Discard => {
                        // Forgets the project first, so closing the view does not ask again.
                        knowledge::close(&image, cx);
                        close(this, window, cx);
                    }
                    Choice::Cancel => {}
                });
            },
        );
    }

    /// Handles the last view of a modified project closing without being asked about first.
    ///
    /// Close commands normally ask beforehand through `close_view_asking`. This asks
    /// afterwards, and Cancel puts the view back.
    pub(super) fn views_closed(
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
            knowledge::close(&event.image, cx);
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
                                knowledge::close(&image, cx);
                            } else {
                                this.reopen_view(panel, window, cx);
                            }
                        },
                        window,
                        cx,
                    ),
                    Choice::Discard => knowledge::close(&image, cx),
                    Choice::Cancel => this.reopen_view(panel, window, cx),
                });
            },
        );
    }

    /// Puts a closed view back in the center of the dock.
    fn reopen_view(
        &mut self,
        panel: Entity<ProgramPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = panel.read(cx).focus.clone();
        let replace_empty = !self.has_views(cx);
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

    //
    // MARK: Quitting
    //
    /// Quits once every modified project is saved or discarded.
    pub(super) fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::project::cleanup::quitting(cx) {
            return;
        }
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
                // Cancelling Save As also cancels quitting.
                if saved {
                    this.save_then_quit(images, window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Closes untitled projects in every window, deletes every working copy, and quits.
    ///
    /// Untitled projects close because a later session could not reopen them.
    fn finish_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::project::cleanup::begin_quit(cx) {
            return;
        }
        for (handle, workspace) in super::workspaces::all(cx) {
            // The workspace of this window is being updated, so it is read through `self`
            // instead of its entity.
            let window_id = if workspace == cx.entity() {
                self.window_id
            } else {
                workspace.read(cx).window_id
            };
            let untitled: Vec<String> = panel_hub::hub(cx)
                .read(cx)
                .knowledge
                .iter()
                .filter(|(_, state)| state.file.is_none() && state.window == window_id)
                .map(|(image, _)| image.clone())
                .collect();
            if untitled.is_empty() {
                continue;
            }
            if workspace == cx.entity() {
                for image in untitled {
                    self.remove_project(&image, window, cx);
                }
            } else {
                let _ = handle.update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        for image in untitled {
                            workspace.remove_project(&image, window, cx);
                        }
                    })
                });
            }
        }

        // Saved projects stay open, so the session records their files.
        let documents: Vec<_> = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .values()
            .filter_map(|state| state.document.clone())
            .collect();
        for document in documents {
            crate::project::cleanup::discard(document, cx);
        }
        crate::project::cleanup::quit_when_idle(cx);
    }

    /// Closes this window and its project, asking about unsaved changes first.
    ///
    /// Closing the last window quits Kirin instead.
    pub(super) fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if super::workspaces::all(cx).len() <= 1 {
            self.quit(window, cx);
            return;
        }
        let Some(image) = self.project(cx) else {
            self.remove_window(window, cx);
            return;
        };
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
            self.remove_window(window, cx);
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
                                this.remove_window(window, cx);
                            }
                        },
                        window,
                        cx,
                    ),
                    Choice::Discard => {
                        this.remove_project(&image, window, cx);
                        this.remove_window(window, cx);
                    }
                    Choice::Cancel => {}
                });
            },
        );
    }

    /// Removes this window and its detached windows after its project has closed.
    fn remove_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(request) = self.pending.take() {
            request.cancel();
        }
        super::workspaces::unregister(self.handle, cx);
        super::detached::close_all(self.window_id, cx);
        self.save(cx);
        window.remove_window();
    }
}

/// Describes a raw import for the recent files list.
///
/// The interpretation comes before the path, so long paths truncate first:
/// "Generic ARM/Thumb v7 little endian · Thumb at 0x8000000, /path".
fn raw_label(raw: &kirin_core::raw_image::RawImage, source: &std::path::Path) -> String {
    let processor = kirin_core::raw_image::target_index(&raw.target)
        .map(|i| kirin_core::raw_image::TARGETS[i].0)
        .map_or(raw.target.as_str(), |label| {
            label.split_once(" — ").map_or(label, |(name, _)| name)
        });
    // ARM and Thumb share a processor entry, so the mode tells them apart.
    let mode = match raw.isa.as_deref() {
        Some("thumb") => " · Thumb",
        Some("arm") => " · ARM",
        _ => "",
    };

    // The lowest region address is usually the image base.
    let at = raw.regions.iter().map(|r| r.address).min().unwrap_or(0);
    format!("{processor}{mode} at 0x{at:x}, {}", source.display())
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
