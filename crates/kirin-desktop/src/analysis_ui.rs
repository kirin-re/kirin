//! Analysis after import. Importing only loads a program (bytes, regions,
//! loader symbols) and opens its view; the Analysis options dialog then
//! asks how to analyze it: debug info, signature files, discovery lanes.
//! Analysis runs in the background, can be cancelled from the view's
//! notice or File → Cancel analysis, and replaces the loaded baseline in
//! every view when it finishes. A program left unanalyzed says so in its
//! view and is analyzed later with Analysis → Analyze program….
use crate::{alerts, knowledge_ui, panel_hub, preferences_ui};
use gpui_kit::{
    component::{
        ActiveTheme, Icon, IconName, IndexPath, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        group_box::GroupBox,
        input::{Input, InputState},
        select::{SearchableVec, Select, SelectEvent, SelectState},
        switch::Switch,
    },
    prelude::FluentBuilder,
    *,
};
use kirin_application::open::OpenRequest;
use kirin_domain::{
    analysis::{AnalysisOptions, Lanes, SignatureKind},
    program::Program,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

/// A program to analyze.
#[derive(Clone, Debug)]
pub struct Target {
    pub image: String,
    pub name: String,
    /// Where the engine reads it (an archive member's archive).
    pub source: PathBuf,
    /// The program as it was when analysis was asked for; a later baseline
    /// published meanwhile is analyzed instead.
    pub program: Arc<Program>,
}

/// A program's analysis, while it runs or after it failed.
pub enum Run {
    Running { request: OpenRequest, id: u64 },
    Failed(String),
}

/// What the dialog chose: options with only this program's own signature
/// files, and whether the signature folder's files join them.
#[derive(Clone)]
pub struct Choice {
    pub options: AnalysisOptions,
    /// Whether the signature folder's files join them.
    pub use_folder: bool,
}
impl Choice {
    /// The defaults new imports start from.
    pub fn defaults(cx: &App) -> Self {
        let preferences = preferences_ui::values(cx);
        Self {
            options: AnalysisOptions {
                signatures: Vec::new(),
                ..preferences.analysis
            },
            use_folder: preferences.use_signature_folder,
        }
    }
    /// The options to analyze with: the signature folder's files, then the
    /// program's own. Reads directories; belongs on a worker.
    pub fn resolve(self) -> AnalysisOptions {
        use kirin_application::preferences::{signature_files, signature_folder};
        let mut files = if self.use_folder {
            signature_files(&signature_folder())
        } else {
            Vec::new()
        };
        for file in self.options.signatures.iter() {
            if !files.contains(file) {
                files.push(file.clone());
            }
        }
        AnalysisOptions {
            signatures: files,
            ..self.options
        }
    }
}

/// Programs just imported: asks how to analyze them, or analyzes them with
/// the defaults when the dialog is turned off.
pub fn after_import(targets: Vec<Target>, window: &mut Window, cx: &mut App) {
    let targets: Vec<_> = targets
        .into_iter()
        .filter(|target| target.program.analysis.is_none())
        .collect();
    if targets.is_empty() {
        return;
    }
    if preferences_ui::values(cx).ask_analysis {
        // After the view that opened takes focus.
        window.defer(cx, move |window, cx| prompt(targets, window, cx));
    } else {
        start(targets, Choice::defaults(cx), cx);
    }
}

/// The program's baseline as analysis last published it, else as a view
/// shows it.
fn baseline(image: &str, cx: &App) -> Option<Arc<Program>> {
    let hub = panel_hub::hub(cx).read(cx);
    hub.expanded
        .get(image)
        .map(|(view, _)| view.program.clone())
        .or_else(|| {
            hub.contexts
                .values()
                .find(|context| context.program.image == image)
                .map(|context| context.program.clone())
        })
}

pub fn running(image: &str, cx: &App) -> bool {
    matches!(
        panel_hub::hub(cx).read(cx).analyzing.get(image),
        Some(Run::Running { .. })
    )
}

/// Stops the analysis of `image`; the program stays as it was.
pub fn cancel(image: &str, cx: &mut App) {
    panel_hub::hub(cx).update(cx, |hub, cx| {
        if let Some(Run::Running { request, id }) = hub.analyzing.remove(image) {
            request.cancel();
            crate::panel_hub::set_activity(hub, id, None);
        }
        cx.notify();
    });
}

static RUNS: AtomicU64 = AtomicU64::new(1 << 48);

/// Analyzes each of `targets` with `choice`, in the background.
pub fn start(targets: Vec<Target>, choice: Choice, cx: &mut App) {
    for target in targets {
        let program = baseline(&target.image, cx)
            .filter(|program| program.revision >= target.program.revision)
            .unwrap_or_else(|| target.program.clone());
        if running(&target.image, cx) {
            continue;
        }
        let request = OpenRequest::default();
        let id = RUNS.fetch_add(1, Ordering::Relaxed);
        let entity = panel_hub::hub(cx);
        entity.update(cx, |hub, cx| {
            hub.analyzing.insert(
                target.image.clone(),
                Run::Running {
                    request: request.clone(),
                    id,
                },
            );
            crate::panel_hub::set_activity(hub, id, Some(format!("Analyzing {}", target.name)));
            cx.notify();
        });
        let choice = choice.clone();
        let source = target.source.clone();
        let worker = request.clone();
        let work = cx.background_executor().spawn(async move {
            let options = choice.resolve();
            worker
                .analyze(&program, &source, &options)
                .and_then(|opened| opened.prepare())
        });
        let image = target.image;
        cx.spawn(async move |cx| {
            let result = work.await;
            let published = entity.update(cx, |hub, cx| {
                cx.notify();
                if !matches!(hub.analyzing.get(&image), Some(Run::Running { id: current, .. }) if *current == id)
                {
                    return None;
                }
                crate::panel_hub::set_activity(hub, id, None);
                let open = hub.expanded.contains_key(&image)
                    || hub.contexts.values().any(|c| c.program.image == image);
                match result {
                    Ok(_) if !open => {
                        hub.analyzing.remove(&image);
                        None
                    }
                    Ok(prepared) => {
                        hub.analyzing.remove(&image);
                        let program = prepared.view.program.clone();
                        crate::decode_ui::replace_baseline(
                            hub,
                            &image,
                            prepared.view,
                            prepared.notes,
                            target.source,
                            cx,
                        );
                        Some(program)
                    }
                    Err(_) if request.is_cancelled() => {
                        hub.analyzing.remove(&image);
                        None
                    }
                    Err(error) => {
                        hub.analyzing.insert(image.clone(), Run::Failed(error));
                        None
                    }
                }
            });
            if let Some(program) = published {
                record(image, program, cx).await;
            }
        })
        .detach();
    }
}

/// Saves in the project that `program` was analyzed, once the project can
/// take the edit (an import's project may still be being created).
async fn record(image: String, program: Arc<Program>, cx: &mut AsyncApp) {
    let document = loop {
        let state = cx.update(|cx| {
            let hub = panel_hub::hub(cx).read(cx);
            let project = hub.knowledge.get(&image)?;
            Some(
                knowledge_ui::ready(&image, cx)
                    .then(|| project.document.clone())
                    .flatten(),
            )
        });
        match state {
            // The project closed.
            None => return,
            Some(Some(document)) => break document,
            Some(None) => {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await
            }
        }
    };
    cx.update(|cx| {
        panel_hub::hub(cx).update(cx, |hub, cx| {
            if let Some(state) = hub.knowledge.get_mut(&image) {
                state.busy = true;
                if let Some(options) = &program.analysis {
                    state.analyses.insert(image.clone(), options.clone());
                }
            }
            cx.notify();
        })
    });
    let work = cx
        .background_executor()
        .spawn(async move { kirin_application::project::record_analysis(&document, &program) });
    let result = work.await;
    cx.update(|cx| {
        knowledge_ui::finish(&image, result, false, cx);
    });
}

/// The notice a program view shows above its listing: analysis running,
/// failed, or not run yet.
pub fn notice(program: &Arc<Program>, source: Option<PathBuf>, cx: &App) -> Option<AnyElement> {
    let image = program.image.clone();
    let target = source.map(|source| Target {
        image: image.clone(),
        name: program.name.clone(),
        source,
        program: program.clone(),
    });
    let (tone, message, button): (_, String, Option<Button>) =
        match panel_hub::hub(cx).read(cx).analyzing.get(&image) {
            Some(Run::Running { .. }) => (
                alerts::Tone::Progress,
                format!("Analyzing {}…", program.name),
                Some(
                    Button::new("analysis-cancel")
                        .label("Cancel")
                        .xsmall()
                        .ghost()
                        .on_click(move |_, _, cx| cancel(&image, cx)),
                ),
            ),
            Some(Run::Failed(error)) => (
                alerts::Tone::Error,
                format!("Analysis failed: {error}"),
                target.map(|target| analyze_button("Try again", target)),
            ),
            None if program.analysis.is_none() => (
                alerts::Tone::Info,
                "Not analyzed yet: the listing shows the loaded bytes and symbols.".into(),
                target.map(|target| analyze_button("Analyze…", target)),
            ),
            None => return None,
        };
    Some(
        alerts::strip(tone, None, message, alerts::Density::Compact, cx)
            .children(button)
            .into_any_element(),
    )
}

fn analyze_button(label: &'static str, target: Target) -> Button {
    Button::new("analysis-start")
        .label(label)
        .xsmall()
        .primary()
        .on_click(move |_, window, cx| prompt(vec![target.clone()], window, cx))
}

/// Opens the Analysis options dialog for `targets`.
pub fn prompt(targets: Vec<Target>, window: &mut Window, cx: &mut App) {
    if targets.is_empty() {
        return;
    }
    let preferences = preferences_ui::values(cx);
    let lanes = match preferences.analysis.lanes {
        Lanes::Automatic => 2,
        Lanes::Fixed(count) => count,
    };
    let count = cx.new(|cx| InputState::new(window, cx).default_value(lanes.to_string()));
    let custom = matches!(preferences.analysis.lanes, Lanes::Fixed(_));
    let mode = cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(vec![AUTOMATIC.to_owned(), CUSTOM.to_owned()]),
            Some(IndexPath::new(usize::from(custom))),
            window,
            cx,
        )
    });
    let form = cx.new(|cx| {
        // Files added to the signature folder while the dialog is open are
        // counted when Kirin is back in front.
        cx.observe_window_activation(window, |form: &mut Form, window, cx| {
            if window.is_window_active() {
                form.scan(cx);
            }
        })
        .detach();
        cx.subscribe(
            &mode,
            |form: &mut Form, _, event: &SelectEvent<SearchableVec<String>>, cx| {
                let SelectEvent::Confirm(Some(choice)) = event else {
                    return;
                };
                form.options.lanes = if choice == CUSTOM {
                    Lanes::Fixed(0)
                } else {
                    Lanes::Automatic
                };
                form.error = None;
                cx.notify();
            },
        )
        .detach();
        let mut form = Form {
            options: AnalysisOptions {
                signatures: Vec::new(),
                ..preferences.analysis.clone()
            },
            use_folder: preferences.use_signature_folder,
            folder_files: None,
            mode,
            count,
            targets: targets.clone(),
            error: None,
        };
        form.scan(cx);
        form
    });
    let title = match targets.as_slice() {
        [one] => format!("Analyze {}", one.name),
        many => format!("Analyze {} programs", many.len()),
    };
    window.open_dialog(cx, move |dialog, _, _| {
        let form = form.clone();
        dialog
            .title(title.clone())
            .w(px(600.))
            .overlay_closable(false)
            .child(form.clone())
            // Below the scrolling options, so a short window still shows it.
            .footer(footer(&form))
            .on_ok(move |_, window, cx| form.update(cx, |form, cx| form.analyze(window, cx)))
    });
}

struct Form {
    /// The program's own signature files are `options.signatures`.
    options: AnalysisOptions,
    /// Whether the signature folder's files are matched.
    use_folder: bool,
    /// The signature folder's files, once read.
    folder_files: Option<Vec<PathBuf>>,
    /// Automatic or custom discovery lanes.
    mode: Entity<SelectState<SearchableVec<String>>>,
    /// The custom lane count.
    count: Entity<InputState>,
    targets: Vec<Target>,
    error: Option<String>,
}

impl Form {
    fn scan(&mut self, cx: &mut Context<Self>) {
        let work = cx.background_executor().spawn(async move {
            use kirin_application::preferences::*;
            signature_files(&signature_folder())
        });
        cx.spawn(async move |this, cx| {
            let files = work.await;
            let _ = this.update(cx, |this, cx| {
                this.folder_files = Some(files);
                cx.notify();
            });
        })
        .detach();
    }
    fn choice(&self, cx: &App) -> Result<Choice, String> {
        let mut options = self.options.clone();
        if let Lanes::Fixed(_) = options.lanes {
            let count = self.count.read(cx).value();
            let count: usize = count
                .trim()
                .parse()
                .ok()
                .filter(|count| (1..=256).contains(count))
                .ok_or("Discovery lanes must be a whole number from 1 to 256.")?;
            options.lanes = Lanes::Fixed(count);
        }
        Ok(Choice {
            options,
            use_folder: self.use_folder,
        })
    }
    /// Starts the analysis; returns whether the dialog closes.
    fn analyze(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let choice = match self.choice(cx) {
            Ok(choice) => choice,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return false;
            }
        };
        // The choices (but not this program's own files) are where the
        // dialog starts next time, and how raw images are analyzed.
        let defaults = AnalysisOptions {
            signatures: Vec::new(),
            ..choice.options.clone()
        };
        let use_folder = choice.use_folder;
        preferences_ui::edit(cx, move |preferences| {
            preferences.analysis = defaults;
            preferences.use_signature_folder = use_folder;
        });
        start(self.targets.clone(), choice, cx);
        true
    }
    fn add_files(&mut self, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add signature files".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = selection.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let mut refused = Vec::new();
                for path in paths {
                    if SignatureKind::of(&path).is_none() {
                        refused.push(
                            path.file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                        );
                    } else if !this.options.signatures.contains(&path) {
                        this.options.signatures.push(path);
                    }
                }
                this.error = (!refused.is_empty()).then(|| {
                    format!(
                        "{} not a signature file (FLIRT .sig or Function ID .fid).",
                        match refused.as_slice() {
                            [one] => format!("{one} is"),
                            many => format!("{} are", many.join(", ")),
                        }
                    )
                });
                cx.notify();
            });
        })
        .detach();
    }
}

const AUTOMATIC: &str = "Automatic";
const CUSTOM: &str = "Custom";

/// A row as Preferences draws its settings: title and description on the
/// left, the control on the right.
fn row(
    title: &'static str,
    description: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .w_full()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().text_sm().child(title))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(description.into()),
                ),
        )
        .child(div().flex_shrink_0().child(control))
}
fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
/// A folder as people write it: under the home folder with `~`.
fn tilde(path: &std::path::Path) -> String {
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(home) if path.starts_with(&home) => {
            format!("~/{}", path.strip_prefix(&home).unwrap_or(path).display())
        }
        _ => path.display().to_string(),
    }
}
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl Form {
    /// What the signature folder holds, in a line.
    fn folder_summary(&self) -> String {
        let place = tilde(&kirin_application::preferences::signature_folder());
        match &self.folder_files {
            None => format!("Reading {place}…"),
            Some(files) if files.is_empty() => format!("No .sig or .fid files in {place} yet."),
            Some(files) => {
                let flirt = files
                    .iter()
                    .filter(|f| SignatureKind::of(f) == Some(SignatureKind::Flirt))
                    .count();
                let kinds: Vec<String> = [
                    (flirt, "FLIRT signature", "FLIRT signatures"),
                    (
                        files.len() - flirt,
                        "Function ID database",
                        "Function ID databases",
                    ),
                ]
                .into_iter()
                .filter(|(n, ..)| *n > 0)
                .map(|(n, one, many)| count(n, one, many))
                .collect();
                format!("{} in {place}", kinds.join(" and "))
            }
        }
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let options = &self.options;
        let custom = matches!(options.lanes, Lanes::Fixed(_));
        let files = options.signatures.iter().enumerate().map(|(index, path)| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .h(px(28.))
                .px_2()
                .text_sm()
                .when(index > 0, |row| {
                    row.border_t_1().border_color(cx.theme().border)
                })
                .child(
                    Icon::new(IconName::File)
                        .small()
                        .text_color(cx.theme().muted_foreground),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(file_name(path))
                        .id(("analysis-signature", index))
                        .tooltip({
                            let path = path.display().to_string();
                            move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(path.clone())
                                    .build(window, cx)
                            }
                        }),
                )
                .child(
                    hint(SignatureKind::of(path).map_or("", SignatureKind::label), cx)
                        .flex_shrink_0(),
                )
                .child(
                    Button::new(("analysis-signature-remove", index))
                        .icon(IconName::Close)
                        .xsmall()
                        .ghost()
                        .tooltip("Remove")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.options.signatures.remove(index);
                            cx.notify();
                        })),
                )
        });
        let switch = |id: &'static str, on: bool, set: fn(&mut Form, bool)| {
            Switch::new(id)
                .checked(on)
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    set(this, *checked);
                    cx.notify();
                }))
        };
        let group = |title: &'static str| {
            GroupBox::new().id(title).title(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
        };
        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(hint(
                "The program is open with its bytes and symbols. Choose how to analyze it, \
                 or analyze it later from the Analysis menu.",
                cx,
            ))
            .child(
                group("Debug information")
                    .child(row(
                        "DWARF",
                        "Types, prototypes and local names from the program's debug info.",
                        switch("analysis-dwarf", options.dwarf, |f, on| {
                            f.options.dwarf = on
                        }),
                        cx,
                    ))
                    .child(row(
                        "PDB",
                        "The same from the program's matching .pdb file.",
                        switch("analysis-pdb", options.pdb, |f, on| f.options.pdb = on),
                        cx,
                    )),
            )
            .child(
                group("Library signatures")
                    .child(row(
                        "Signature folder",
                        self.folder_summary(),
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("analysis-folder-open")
                                    .label("Open")
                                    .small()
                                    .ghost()
                                    .tooltip("Show the folder, to add signature files to it")
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        let folder =
                                            kirin_application::preferences::signature_folder();
                                        // Created on first use, so it can be filled.
                                        let _ = std::fs::create_dir_all(&folder);
                                        cx.open_with_system(&folder);
                                    })),
                            )
                            .child(switch("analysis-folder", self.use_folder, |f, on| {
                                f.use_folder = on
                            })),
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(row(
                                "This program's files",
                                "FLIRT .sig and Function ID .fid files matched here only.",
                                Button::new("analysis-signature-add")
                                    .label("Add…")
                                    .small()
                                    .outline()
                                    .on_click(cx.listener(|this, _, _, cx| this.add_files(cx))),
                                cx,
                            ))
                            .when(!options.signatures.is_empty(), |this| {
                                this.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .rounded(cx.theme().radius)
                                        .children(files),
                                )
                            }),
                    ),
            )
            .child(
                group("Function discovery")
                    .child(row(
                        "Lanes",
                        "Discovery walks code on parallel lanes, with the same result. \
                         Fewer use less memory.",
                        div().w(px(140.)).child(Select::new(&self.mode).small()),
                        cx,
                    ))
                    .when(custom, |group| {
                        group.child(row(
                            "Count",
                            "From 1 to 256.",
                            div().w(px(80.)).child(Input::new(&self.count).small()),
                            cx,
                        ))
                    }),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(div().text_sm().text_color(cx.theme().danger).child(error))
            })
    }
}

/// The dialog's footer: Not now and Analyze.
fn footer(form: &Entity<Form>) -> AnyElement {
    let run = form.clone();
    div()
        .flex()
        .justify_end()
        .gap_2()
        .w_full()
        .child(
            Button::new("analysis-later")
                .label("Not now")
                .outline()
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
        .child(
            Button::new("analysis-run")
                .label("Analyze")
                .primary()
                .on_click(move |_, window, cx| {
                    if run.update(cx, |this, cx| this.analyze(window, cx)) {
                        window.close_dialog(cx);
                    }
                }),
        )
        .into_any_element()
}
