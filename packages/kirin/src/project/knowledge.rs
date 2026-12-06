//! Tracks the open projects and applies UI annotation edits to their knowledge stores.

use crate::{
    panel_hub,
    widgets::{alerts, form_popover},
};
use gpui_kit::{
    component::{
        Disableable,
        button::{Button, ButtonVariants},
        input::{Input, InputState, Textarea, TextareaState},
    },
    *,
};
use kirin_app::{
    context::ProgramContext,
    knowledge::{Knowledge, Property},
};
use kirin_core::program::Program;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

/// Open project with its knowledge, its save location and its modification state.
///
/// A project holds one or more programs, such as the members of a static library or files
/// added to it. Each project belongs to a single main window.
#[derive(Default)]
pub struct State {
    /// ID of the main window that shows the project (see `workspaces::id`).
    pub window: u64,

    /// Images of the programs in the project, in the order they were added.
    pub images: Vec<String>,

    /// Path that the source of each program is read from, keyed by image.
    pub sources: BTreeMap<String, PathBuf>,

    /// Static-library member name of each program that is a member, keyed by image.
    pub members: BTreeMap<String, String>,

    /// Display name of each program, keyed by image.
    pub names: BTreeMap<String, String>,

    /// Analysis options of each analyzed program, keyed by image.
    ///
    /// A program without an entry is only loaded.
    pub analyses: BTreeMap<String, kirin_core::analysis::AnalysisOptions>,

    /// Images of programs labeled by hand, which do not ask to be analyzed.
    pub manual: std::collections::BTreeSet<String>,
    pub document: Option<Arc<Knowledge>>,
    pub busy: bool,
    pub error: Option<String>,

    /// Project file path, or `None` until an untitled project is saved.
    pub file: Option<PathBuf>,

    /// Knowledge revision that was last saved or opened.
    pub saved: u64,

    /// Project name used in prompts and suggested file names.
    pub name: String,

    /// Binary that the project was imported from, used by the Save As dialog.
    pub source: Option<PathBuf>,
}
impl State {
    /// Returns `true` if the project has changes that are not in its file.
    pub fn modified(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| document.revision() != self.saved)
    }

    /// Returns the name shown in tabs, titles and prompts.
    ///
    /// Uses the file stem of the project file, or the project name while untitled.
    pub fn title(&self) -> String {
        self.file
            .as_ref()
            .and_then(|file| file.file_stem())
            .map_or_else(
                || self.name.clone(),
                |stem| stem.to_string_lossy().into_owned(),
            )
    }
}

/// Set of open projects, each found by the image of any of its programs.
#[derive(Default)]
pub struct Projects(Vec<State>);
impl Projects {
    /// Returns the project holding `image`.
    pub fn get(&self, image: &str) -> Option<&State> {
        self.0
            .iter()
            .find(|state| state.images.iter().any(|i| i == image))
    }

    /// Returns the project holding `image` for editing.
    pub fn get_mut(&mut self, image: &str) -> Option<&mut State> {
        self.0
            .iter_mut()
            .find(|state| state.images.iter().any(|i| i == image))
    }

    /// Returns `true` if a project holds `image`.
    pub fn contains_key(&self, image: &str) -> bool {
        self.get(image).is_some()
    }

    /// Adds a project for `image` and the other images in `state`.
    ///
    /// Replaces any existing project that holds one of those images.
    pub fn insert(&mut self, image: String, mut state: State) {
        if !state.images.contains(&image) {
            state.images.insert(0, image);
        }
        self.0
            .retain(|old| !old.images.iter().any(|i| state.images.contains(i)));
        self.0.push(state);
    }

    /// Removes and returns the whole project that holds `image`.
    pub fn remove(&mut self, image: &str) -> Option<State> {
        let index = self
            .0
            .iter()
            .position(|state| state.images.iter().any(|i| i == image))?;
        Some(self.0.remove(index))
    }

    /// Returns the project that holds `image`, creating an empty project if no project holds it.
    pub fn get_or_default(&mut self, image: &str) -> &mut State {
        if !self.contains_key(image) {
            self.insert(image.into(), State::default());
        }
        self.get_mut(image).unwrap()
    }

    /// Returns the project of the main window `window`, together with its first image.
    pub fn of_window(&self, window: u64) -> Option<(&String, &State)> {
        self.iter().find(|(_, state)| state.window == window)
    }

    /// Iterates over each project once, together with its first image.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &State)> {
        self.0
            .iter()
            .filter_map(|state| Some((state.images.first()?, state)))
    }

    /// Iterates over the images of all open programs.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.iter().flat_map(|state| &state.images)
    }

    /// Iterates over the open projects.
    pub fn values(&self) -> impl Iterator<Item = &State> {
        self.0.iter()
    }
}

/// Returns the current knowledge of the project that holds `image`, if it is loaded.
pub fn snapshot(image: &str, cx: &App) -> Option<Arc<Knowledge>> {
    panel_hub::hub(cx)
        .read(cx)
        .knowledge
        .get(image)
        .and_then(|s| s.document.clone())
}

/// Starts an untitled project for a program that has no project yet.
///
/// This is used for a program just imported from `source`. The knowledge store is created on
/// a background thread.
pub fn ensure(program: Arc<Program>, source: Option<PathBuf>, window: u64, cx: &mut App) {
    let hub = panel_hub::hub(cx);

    if hub.read(cx).knowledge.contains_key(&program.image) {
        return;
    }
    let image = program.image.clone();
    hub.update(cx, |hub, cx| {
        hub.knowledge.insert(
            image.clone(),
            State {
                window,
                names: BTreeMap::from([(image.clone(), program.name.clone())]),
                analyses: program
                    .analysis
                    .iter()
                    .map(|options| (image.clone(), options.clone()))
                    .collect(),
                manual: Default::default(),
                images: vec![image.clone()],
                sources: source
                    .iter()
                    .map(|path| (image.clone(), path.clone()))
                    .collect(),
                busy: true,
                name: program.name.clone(),
                source: source.clone(),
                ..State::default()
            },
        );
        let work = cx
            .background_executor()
            .spawn(async move { kirin_app::project::create(&program, source.as_deref()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |hub, cx| {
                let Some(state) = hub.knowledge.get_mut(&image) else {
                    // The project was closed while its knowledge was being created.
                    if let Ok(document) = &result {
                        kirin_app::project::discard(document);
                    }
                    return;
                };
                state.busy = false;

                match result {
                    Ok(document) => {
                        state.saved = document.revision();
                        state.document = Some(Arc::new(document));
                    }
                    Err(error) => state.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    });
}

/// Adopts a project opened from `file`.
///
/// `file` is `None` for an untitled project, such as the members of a static library just
/// imported into one project. `programs` lists the images of the project, each with the path
/// that its source is read from.
pub fn install(
    programs: Vec<kirin_app::project::ProjectProgram>,
    name: String,
    document: Knowledge,
    file: Option<PathBuf>,
    window: u64,
    cx: &mut App,
) {
    let Some((image, source)) = programs
        .first()
        .map(|program| (program.image.clone(), program.source.clone()))
    else {
        kirin_app::project::discard(&document);
        return;
    };
    panel_hub::hub(cx).update(cx, |hub, cx| {
        for program in &programs {
            if let Some(old) = hub
                .knowledge
                .get(&program.image)
                .and_then(|s| s.document.clone())
            {
                kirin_app::project::discard(&old);
            }
        }
        hub.knowledge.insert(
            image,
            State {
                window,
                images: programs.iter().map(|p| p.image.clone()).collect(),
                sources: programs
                    .iter()
                    .map(|p| (p.image.clone(), p.source.clone()))
                    .collect(),
                members: programs
                    .iter()
                    .filter_map(|p| Some((p.image.clone(), p.member.clone()?)))
                    .collect(),
                names: programs
                    .iter()
                    .map(|p| (p.image.clone(), p.name.clone()))
                    .collect(),
                analyses: programs
                    .iter()
                    .filter_map(|p| Some((p.image.clone(), p.analysis.clone()?)))
                    .collect(),
                manual: programs
                    .iter()
                    .filter(|p| p.manual)
                    .map(|p| p.image.clone())
                    .collect(),
                saved: document.revision(),
                document: Some(Arc::new(document)),
                file,
                name,
                source: Some(source),
                ..State::default()
            },
        );
        cx.notify();
    });
}

/// Adds programs to the open project that holds the image `project`.
///
/// `document` is the project knowledge that now describes the added programs. The project
/// stays unsaved until the user saves it.
pub fn add_programs(
    project: &str,
    programs: Vec<kirin_app::project::ProjectProgram>,
    document: Knowledge,
    cx: &mut App,
) {
    panel_hub::hub(cx).update(cx, |hub, cx| {
        let Some(state) = hub.knowledge.get_mut(project) else {
            kirin_app::project::discard(&document);
            return;
        };

        for program in programs {
            if !state.images.contains(&program.image) {
                state.images.push(program.image.clone());
            }
            state
                .sources
                .insert(program.image.clone(), program.source.clone());
            state
                .names
                .insert(program.image.clone(), program.name.clone());
            if let Some(options) = program.analysis {
                state.analyses.insert(program.image.clone(), options);
            }
            if program.manual {
                state.manual.insert(program.image.clone());
            }
            if let Some(member) = program.member {
                state.members.insert(program.image, member);
            }
        }
        state.busy = false;
        state.document = Some(Arc::new(document));
        cx.notify();
    });
}

/// Removes a closed project and deletes its working copy.
pub fn close(image: &str, cx: &mut App) {
    panel_hub::hub(cx).update(cx, |hub, cx| {
        if let Some(state) = hub.knowledge.remove(image) {
            kirin_app::decompile::release(&state.images);
            if let Some(document) = state.document {
                crate::project::cleanup::discard(document, cx);
            }
        }
        cx.notify();
    });
}

/// Returns `true` if the knowledge for `image` is loaded and accepts edits.
pub fn ready(image: &str, cx: &App) -> bool {
    if crate::project::cleanup::quitting(cx) {
        return false;
    }
    panel_hub::hub(cx)
        .read(cx)
        .knowledge
        .get(image)
        .is_some_and(|s| s.document.is_some() && !s.busy && s.error.is_none())
}
pub(crate) fn finish(
    image: &str,
    result: Result<Knowledge, String>,
    report_error: bool,
    cx: &mut App,
) -> Option<String> {
    let error = result.as_ref().err().cloned();
    panel_hub::hub(cx).update(cx, |hub, cx| {
        let state = hub.knowledge.get_or_default(image);
        state.busy = false;

        match result {
            Ok(document) => {
                state.document = Some(Arc::new(document));
                state.error = None;
            }
            Err(error) => state.error = report_error.then_some(error),
        }
        cx.notify();
    });
    error
}

/// Undoes the last change in the project of `context`.
pub fn undo(context: ProgramContext, cx: &mut App) {
    change_history(context, Knowledge::undo, cx);
}

/// Redoes the last undone change in the project of `context`.
pub fn redo(context: ProgramContext, cx: &mut App) {
    change_history(context, Knowledge::redo, cx);
}

fn change_history(
    context: ProgramContext,
    operation: fn(&Knowledge, u64) -> Result<Knowledge, String>,
    cx: &mut App,
) {
    change(&context.program.image, operation, cx);
}

/// Applies `operation` to the current knowledge of `image` on a background thread.
///
/// The operation receives the current revision. An error is stored on the project state,
/// where other knowledge errors are shown.
pub fn change(
    image: &str,
    operation: impl FnOnce(&Knowledge, u64) -> Result<Knowledge, String> + Send + 'static,
    cx: &mut App,
) {
    if !ready(image, cx) {
        return;
    }
    let Some(document) = snapshot(image, cx) else {
        return;
    };
    let image = image.to_owned();
    panel_hub::hub(cx).update(cx, |hub, cx| {
        hub.knowledge.get_mut(&image).unwrap().busy = true;
        let work = cx
            .background_executor()
            .spawn(async move { operation(&document, document.revision()) });
        cx.spawn(async move |_, cx| {
            let result = work.await;
            cx.update(|cx| {
                finish(&image, result, true, cx);
            });
        })
        .detach();
        cx.notify();
    });
}
enum Field {
    Name(Entity<InputState>),
    Comment(Entity<TextareaState>),
}
impl Field {
    fn value(&self, cx: &App) -> String {
        match self {
            Self::Name(s) => s.read(cx).value().to_string(),
            Self::Comment(s) => s.read(cx).value().to_string(),
        }
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        let focus = match self {
            Self::Name(s) => s.focus_handle(cx),
            Self::Comment(s) => s.focus_handle(cx),
        };
        window.focus(&focus, cx);
    }
}
struct EditForm {
    context: ProgramContext,
    document: Arc<Knowledge>,
    property: Property,
    field: Field,

    /// Explains what an empty field means.
    hint: &'static str,
    busy: bool,
    error: Option<String>,
}

/// Opens the form that edits `property` of the location in `context`.
///
/// Inside a typed item, names and comments open the field form instead.
pub fn open_editor(context: ProgramContext, property: Property, window: &mut Window, cx: &mut App) {
    if !ready(&context.program.image, cx) {
        return;
    }
    let Some(document) = snapshot(&context.program.image, cx) else {
        return;
    };

    // Inside a typed item, a name or comment belongs to the field at that address.
    if matches!(property, Property::Name | Property::Comment)
        && let Some(target) = kirin_app::types::field_at(
            &context.program,
            &document.types(&context.program),
            context.address(),
        )
    {
        let part = if property == Property::Name {
            crate::forms::field::Part::Name
        } else {
            crate::forms::field::Part::Comment
        };
        crate::forms::field::edit(context, target, part, window, cx);
        return;
    }
    let location = context.program.location(context.address());
    let value = document.value(&location, property).unwrap_or("").to_owned();
    let address = context.address();
    let title = {
        let item = kirin_app::symbols::name(&context.program, Some(&document), address)
            .map_or_else(|| format!("0x{address:x}"), str::to_owned);
        match property {
            Property::Name => format!("Rename: {item}"),
            _ => format!("Edit {}: {item}", property.label()),
        }
    };

    // An empty name falls back to the name the analysis gives the address.
    let analysis_name =
        kirin_app::symbols::name(&context.program, None, address).map(str::to_owned);
    let hint = match (property, &analysis_name) {
        (Property::Name, Some(_)) => "Leave empty to use the analysis name.",
        (Property::Name, None) => "Leave empty to remove the name.",
        _ => "Shift+Enter starts a new line. Leave empty to remove the comment.",
    };
    form_popover::open(title, px(500.), window, cx, move |window, cx| {
        let field = if property == Property::Name {
            Field::Name(cx.new(|cx| {
                let state = InputState::new(window, cx).default_value(value);
                match analysis_name {
                    Some(name) => state.placeholder(name),
                    None => state,
                }
            }))
        } else {
            Field::Comment(cx.new(|cx| TextareaState::new(window, cx).default_value(value)))
        };
        let form = cx.new(|cx| {
            if let Field::Name(state) = &field {
                cx.subscribe_in(
                    state,
                    window,
                    |this: &mut EditForm,
                     _,
                     event: &gpui_kit::component::input::InputEvent,
                     window,
                     cx| {
                        if matches!(
                            event,
                            gpui_kit::component::input::InputEvent::PressEnter { .. }
                        ) {
                            this.save(window, cx);
                        }
                    },
                )
                .detach();
            }
            EditForm {
                context,
                document,
                property,
                field,
                hint,
                busy: false,
                error: None,
            }
        });
        form.update(cx, |form, cx| form.field.focus(window, cx));
        let (footer, busy) = (form.clone(), form.clone());
        form_popover::Content::new(form)
            .busy(move |cx| busy.read(cx).busy)
            .footer(move |_, cx| {
                let busy = footer.read(cx).busy;
                let save = footer.clone();
                form_popover::buttons(
                    None,
                    Button::new("save-annotation")
                        .primary()
                        .tooltip("Save (Enter)")
                        .label(if busy { "Saving…" } else { "Save" })
                        .disabled(busy)
                        .on_click(move |_, window, cx| {
                            save.update(cx, |form, cx| form.save(window, cx));
                        }),
                    busy,
                )
            })
    });
}
impl EditForm {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let image = self.context.program.image.clone();

        if !ready(&image, cx) {
            self.error = Some(
                "Project is busy or unavailable; reload annotations and reopen this form.".into(),
            );
            cx.notify();
            return;
        }
        let current = snapshot(&image, cx).unwrap();

        if current.revision() != self.document.revision() {
            self.error = Some("Project changed; reopen the form before saving.".into());
            cx.notify();
            return;
        }
        let document = self.document.clone();
        let program = self.context.program.clone();
        let property = self.property;
        let location = program.location(self.context.address());
        let value = self.field.value(cx);
        self.busy = true;
        self.error = None;
        panel_hub::hub(cx).update(cx, |hub, cx| {
            hub.knowledge.get_mut(&image).unwrap().busy = true;
            cx.notify();
        });
        let work = cx.background_executor().spawn(async move {
            document.edit(document.revision(), &program, location, property, value)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                let error = finish(&image, result, false, cx);
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.error = error;

                    if this.error.is_none() {
                        form_popover::close(window, cx);
                    } else {
                        cx.notify();
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }
}
impl Render for EditForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = match &self.field {
            Field::Name(state) => Input::new(state).disabled(self.busy).into_any_element(),
            Field::Comment(state) => Textarea::new(state)
                .h(px(130.))
                .disabled(self.busy)
                .into_any_element(),
        };
        let label = match self.property {
            Property::Name => "Name",
            Property::Comment => "Comment",
            Property::FunctionComment => "Function comment",
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(form_popover::field(
                label,
                field,
                Some(self.hint.into()),
                cx,
            ))
            .children(self.error.clone().map(|error| {
                alerts::strip(
                    alerts::Tone::Error,
                    None,
                    error,
                    alerts::Density::Compact,
                    cx,
                )
            }))
            .capture_action(cx.listener(
                |this, action: &gpui_kit::component::input::Enter, window, cx| {
                    if let Field::Comment(state) = &this.field
                        && state.focus_handle(cx).is_focused(window)
                        && !action.shift
                    {
                        this.save(window, cx);
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                },
            ))
    }
}
