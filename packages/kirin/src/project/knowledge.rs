//! Bridges UI annotation edits to the project knowledge store.
use crate::panel_hub;
use gpui_kit::{
    component::{
        Disableable,
        button::{Button, ButtonVariants},
        input::{Input, InputState, Textarea, TextareaState},
    },
    *,
};
use kirin_application::{
    context::ProgramContext,
    knowledge::{Knowledge, Property},
};
use kirin_model::program::Program;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};
/// An open project: its knowledge, where it is saved and whether it changed.
/// A project holds one program or several (members of a static library, or
/// files added to it) and belongs to one main window.
#[derive(Default)]
pub struct State {
    /// The main window showing it (`workspaces::id`).
    pub window: u64,
    /// Its programs' images, in the order they were added.
    pub images: Vec<String>,
    /// Where each program's source is read, by image.
    pub sources: BTreeMap<String, PathBuf>,
    /// The static-library member each program is, by image.
    pub members: BTreeMap<String, String>,
    /// What each program is called, by image.
    pub names: BTreeMap<String, String>,
    /// How each analyzed program was analyzed, by image; a program it
    /// lacks is only loaded.
    pub analyses: BTreeMap<String, kirin_model::analysis::AnalysisOptions>,
    /// Programs labelled by hand, which do not ask to be analyzed.
    pub manual: std::collections::BTreeSet<String>,
    pub document: Option<Arc<Knowledge>>,
    pub busy: bool,
    pub error: Option<String>,
    /// The project file; `None` until an untitled project is saved.
    pub file: Option<PathBuf>,
    /// The revision last saved or opened.
    pub saved: u64,
    /// The program's name, for prompts and suggested file names.
    pub name: String,
    /// The binary it was imported from, for the Save As dialog.
    pub source: Option<PathBuf>,
}
impl State {
    /// Whether the project has changes that are not in its file.
    pub fn modified(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| document.revision() != self.saved)
    }
    /// The name shown in tabs, titles and prompts.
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
/// The open projects, found by any of their programs' images.
#[derive(Default)]
pub struct Projects(Vec<State>);
impl Projects {
    pub fn get(&self, image: &str) -> Option<&State> {
        self.0
            .iter()
            .find(|state| state.images.iter().any(|i| i == image))
    }
    pub fn get_mut(&mut self, image: &str) -> Option<&mut State> {
        self.0
            .iter_mut()
            .find(|state| state.images.iter().any(|i| i == image))
    }
    pub fn contains_key(&self, image: &str) -> bool {
        self.get(image).is_some()
    }
    /// Adds a project for `image` (and the state's other images), in place
    /// of any project holding one of them.
    pub fn insert(&mut self, image: String, mut state: State) {
        if !state.images.contains(&image) {
            state.images.insert(0, image);
        }
        self.0
            .retain(|old| !old.images.iter().any(|i| state.images.contains(i)));
        self.0.push(state);
    }
    /// Forgets the whole project holding `image`.
    pub fn remove(&mut self, image: &str) -> Option<State> {
        let index = self
            .0
            .iter()
            .position(|state| state.images.iter().any(|i| i == image))?;
        Some(self.0.remove(index))
    }
    /// The project holding `image`, created empty when there is none.
    pub fn get_or_default(&mut self, image: &str) -> &mut State {
        if !self.contains_key(image) {
            self.insert(image.into(), State::default());
        }
        self.get_mut(image).unwrap()
    }
    /// The project of the main window `window`, by its first image.
    pub fn of_window(&self, window: u64) -> Option<(&String, &State)> {
        self.iter().find(|(_, state)| state.window == window)
    }
    /// Each project once, with its first image.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &State)> {
        self.0
            .iter()
            .filter_map(|state| Some((state.images.first()?, state)))
    }
    /// Every open program's image.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.iter().flat_map(|state| &state.images)
    }
    pub fn values(&self) -> impl Iterator<Item = &State> {
        self.0.iter()
    }
}

pub fn snapshot(image: &str, cx: &App) -> Option<Arc<Knowledge>> {
    panel_hub::hub(cx)
        .read(cx)
        .knowledge
        .get(image)
        .and_then(|s| s.document.clone())
}
/// Starts an untitled project for a program that has none yet: a program
/// just imported from `source`.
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
            .spawn(async move { kirin_application::project::create(&program, source.as_deref()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |hub, cx| {
                let Some(state) = hub.knowledge.get_mut(&image) else {
                    // Closed while it was created.
                    if let Ok(document) = &result {
                        kirin_application::project::discard(document);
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
/// Adopts a project opened from `file` (untitled when `None`: a static
/// library's members just imported into one project). `programs` are its
/// images, each with the path its source is read from.
pub fn install(
    programs: Vec<kirin_application::project::ProjectProgram>,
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
        kirin_application::project::discard(&document);
        return;
    };
    panel_hub::hub(cx).update(cx, |hub, cx| {
        for program in &programs {
            if let Some(old) = hub
                .knowledge
                .get(&program.image)
                .and_then(|s| s.document.clone())
            {
                kirin_application::project::discard(&old);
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
/// Adds programs to the open project holding `project`, whose knowledge
/// `document` now describes them. It stays unsaved until the user saves.
pub fn add_programs(
    project: &str,
    programs: Vec<kirin_application::project::ProjectProgram>,
    document: Knowledge,
    cx: &mut App,
) {
    panel_hub::hub(cx).update(cx, |hub, cx| {
        let Some(state) = hub.knowledge.get_mut(project) else {
            kirin_application::project::discard(&document);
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
/// Forgets a closed project and deletes its working copy.
pub fn close(image: &str, cx: &mut App) {
    panel_hub::hub(cx).update(cx, |hub, cx| {
        if let Some(state) = hub.knowledge.remove(image) {
            kirin_application::decompile::release(&state.images);
            if let Some(document) = state.document {
                crate::project::cleanup::discard(document, cx);
            }
        }
        cx.notify();
    });
}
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
pub fn undo(context: ProgramContext, cx: &mut App) {
    change_history(context, Knowledge::undo, cx);
}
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
/// Applies `operation` to the image's current knowledge on a worker, at its
/// current revision; errors appear where knowledge errors do.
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
    busy: bool,
    error: Option<String>,
}
pub fn open_editor(context: ProgramContext, property: Property, window: &mut Window, cx: &mut App) {
    if !ready(&context.program.image, cx) {
        return;
    }
    let Some(document) = snapshot(&context.program.image, cx) else {
        return;
    };
    // Inside a typed item, a name or comment belongs to the field there.
    if matches!(property, Property::Name | Property::Comment)
        && let Some(target) = kirin_application::types::field_at(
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
    let title = {
        let address = context.address();
        let item = kirin_application::symbols::name(&context.program, Some(&document), address)
            .map_or_else(|| format!("0x{address:x}"), str::to_owned);
        format!("Edit {}: {item}", property.label())
    };
    let key = format!(
        "annotation:{}:{:x}:{}",
        context.program.image,
        context.address(),
        property.label()
    );
    let height = if property == Property::Name {
        230.
    } else {
        330.
    };
    crate::widgets::dialog_window::open(
        key,
        title,
        size(px(500.), px(height)),
        window,
        cx,
        move |window, cx| {
            let field = if property == Property::Name {
                Field::Name(cx.new(|cx| InputState::new(window, cx).default_value(value)))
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
                    busy: false,
                    error: None,
                }
            });
            form.update(cx, |form, cx| form.field.focus(window, cx));
            let (footer, busy) = (form.clone(), form.clone());
            crate::widgets::dialog_window::Content::new(form)
                .busy(move |cx| busy.read(cx).busy)
                .footer(move |_, cx| {
                    let busy = footer.read(cx).busy;
                    let save = footer.clone();
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("cancel-annotation")
                                .ghost()
                                .label("Cancel")
                                .disabled(busy)
                                .on_click(|_, window, _| window.remove_window()),
                        )
                        .child(
                            Button::new("save-annotation")
                                .primary()
                                .tooltip(if property == Property::Name {
                                    "Save (Enter)"
                                } else {
                                    "Save (Enter). New line (Shift+Enter)"
                                })
                                .label(if busy { "Saving…" } else { "Save" })
                                .disabled(busy)
                                .on_click(move |_, window, cx| {
                                    save.update(cx, |form, cx| form.save(window, cx));
                                }),
                        )
                        .into_any_element()
                })
        },
    );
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
                        window.remove_window();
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
        let mut body=div().flex().flex_col().gap_3().child(format!("{} at 0x{:x}",self.context.program.name,self.context.address()))
            .child("User annotation only. Engine analysis is unchanged. Clear the field to remove the annotation.")
            .child(field);
        if let Some(error) = &self.error {
            body = body.child(error.clone());
        }
        body.capture_action(cx.listener(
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
