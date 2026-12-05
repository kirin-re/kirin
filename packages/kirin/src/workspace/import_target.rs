//! Decides where an import goes.
//!
//! A window holds a single project. Importing into a window that already has a project asks
//! whether to add the file to that project or to import it into a new window as a project
//! of its own.

use super::*;
use gpui_kit::component::{
    WindowExt,
    button::{Button, ButtonVariants},
};
use kirin_app::{analysis::open::PreparedProgram, project::ProjectProgram};

impl Workspace {
    /// Imports `path`, through the raw import wizard if `raw` is set.
    ///
    /// When this window already has a project, asks first where the import goes.
    pub(super) fn begin_import(
        &mut self,
        path: PathBuf,
        raw: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let start = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if raw {
                this.raw_import_form(path, false, window, cx);
            } else {
                this.open_path(path, window, cx);
            }
        };
        let Some(project) = self.project(cx) else {
            self.import_into = None;
            start(self, window, cx);
            return;
        };
        let title = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(&project)
            .map(|state| state.title())
            .unwrap_or_default();
        let workspace = cx.entity().downgrade();
        let start = std::rc::Rc::new(std::cell::RefCell::new(Some(start)));
        window.open_dialog(cx, move |dialog, _, cx| {
            let choose = |id: &'static str, label: String, add: Option<bool>| {
                let (workspace, start, project) =
                    (workspace.clone(), start.clone(), project.clone());
                Button::new(id).label(label).on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    let (Some(add), Some(start)) = (add, start.borrow_mut().take()) else {
                        return;
                    };

                    if add {
                        let project = project.clone();
                        let _ = workspace.update(cx, |this, cx| {
                            this.import_into = Some(project);
                            start(this, window, cx);
                        });
                    } else {
                        super::workspaces::open_then(cx, move |this, window, cx| {
                            this.import_into = None;
                            start(this, window, cx);
                        });
                    }
                })
            };
            dialog
                .title(format!("Import {file}"))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "This window holds {title}. Add {file} to it, or import it into a \
                             new window as a project of its own."
                        )),
                )
                .footer(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            choose("import-add", format!("Add to {title}"), Some(true)).primary(),
                        )
                        .child(
                            choose("import-new-window", "New window".into(), Some(false)).ghost(),
                        )
                        .child(choose("import-cancel", "Cancel".into(), None).ghost()),
                )
        });
    }

    /// Shows an imported program in the project that the import adds to.
    ///
    /// Without a target project, the program opens in a new untitled project. A program that
    /// is already open is shown where it is instead.
    pub(super) fn finish_import(
        &mut self,
        prepared: PreparedProgram,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let image = prepared.view.program.image.clone();
        let target = self.import_target(cx);
        if panel_hub::hub(cx).read(cx).knowledge.contains_key(&image) {
            self.show_open_project(&image, "That file is open already.", window, cx);
            return;
        }
        match target {
            Some(project) => self.add_to_project(project, vec![prepared], window, cx),
            None => {
                let imported = vec![imported(&prepared)];
                self.open_analyzed(prepared, None, window, cx);
                crate::project::analysis::after_import(imported, window, cx);
            }
        }
    }

    /// Takes the project that the import in progress adds to.
    ///
    /// Returns `None` if the import creates a new project, or if the target project is no
    /// longer the project of this window.
    pub(super) fn import_target(&mut self, cx: &App) -> Option<String> {
        let target = self.import_into.take()?;
        (self.project(cx).as_ref() == Some(&target)).then_some(target)
    }

    /// Adds imported programs to the project holding `project`, then shows them.
    ///
    /// The project stays modified until the user saves it.
    pub(super) fn add_to_project(
        &mut self,
        project: String,
        prepared: Vec<PreparedProgram>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(&project)
            .map(|state| (state.document.clone(), state.file.clone(), state.busy));
        let Some((Some(document), file, false)) = state else {
            alerts::toast(
                window,
                alerts::Tone::Info,
                "The project is busy. Import the file again in a moment.",
                cx,
            );
            return;
        };
        panel_hub::hub(cx).update(cx, |hub, cx| {
            if let Some(state) = hub.knowledge.get_mut(&project) {
                state.busy = true;
            }
            cx.notify();
        });
        let programs: Vec<ProjectProgram> = prepared
            .iter()
            .map(|p| ProjectProgram {
                image: p.view.program.image.clone(),
                name: p.view.program.name.clone(),
                source: p.source.clone(),
                raw: p.view.program.raw_image.clone(),
                analysis: p.view.program.analysis.clone(),
                manual: false,
                member: p
                    .view
                    .program
                    .member
                    .as_ref()
                    .map(|member| member.selector.clone()),
            })
            .collect();
        let added: Vec<_> = prepared
            .iter()
            .map(|p| (p.view.program.clone(), p.source.clone()))
            .collect();
        let work = cx.background_executor().spawn(async move {
            let mut knowledge: Option<kirin_app::knowledge::Knowledge> = None;

            for (program, source) in &added {
                let next = kirin_app::project::add_program(
                    knowledge.as_ref().unwrap_or(&document),
                    program,
                    source,
                )?;
                knowledge = Some(next);
            }
            knowledge.ok_or_else(|| "Nothing to add".to_owned())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(knowledge) => {
                    knowledge::add_programs(&project, programs, knowledge, cx);
                    let imported = prepared.iter().map(imported).collect();

                    for prepared in prepared {
                        this.open_analyzed(prepared, file.clone(), window, cx);
                    }
                    crate::project::analysis::after_import(imported, window, cx);
                }
                Err(error) => {
                    panel_hub::hub(cx).update(cx, |hub, cx| {
                        if let Some(state) = hub.knowledge.get_mut(&project) {
                            state.busy = false;
                        }
                        cx.notify();
                    });
                    alerts::toast(
                        window,
                        alerts::Tone::Error,
                        format!("The file could not be added to the project: {error}"),
                        cx,
                    );
                }
            });
        })
        .detach();
    }
}

/// Returns the analysis target for the program that `prepared` describes.
pub(crate) fn imported(prepared: &PreparedProgram) -> crate::project::analysis::Target {
    crate::project::analysis::Target {
        image: prepared.view.program.image.clone(),
        name: prepared.view.program.name.clone(),
        source: prepared.source.clone(),
        program: prepared.view.program.clone(),
    }
}
