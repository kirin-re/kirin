//! Analysis after import. Importing only loads a program (bytes, regions,
//! loader symbols) and opens its view; the Analysis options dialog then
//! asks how to analyze it: debug info, signature files, discovery lanes.
//! Analysis runs in the background, can be cancelled from the view's
//! notice or Analysis → Cancel analysis, and replaces the loaded baseline in
//! every view when it finishes. A program left unanalyzed says so in its
//! view and is analyzed later with Analysis → Analyze program….
use crate::{alerts, knowledge_ui, panel_hub, preferences_ui};
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Icon, IconName, IndexPath, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        group_box::GroupBox,
        input::{Input, InputEvent, InputState},
        select::{SearchableVec, Select, SelectEvent, SelectState},
        switch::Switch,
    },
    prelude::FluentBuilder,
    *,
};
use kirin_application::open::OpenRequest;
use kirin_application::types::debug::{self, Available, DebugFile};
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
/// files, to which `resolve` adds the signature folder's (with `folder`),
/// or options a project recorded, already resolved.
#[derive(Clone)]
pub struct Choice {
    pub options: AnalysisOptions,
    /// Whether `options.signatures` still lacks the folder's files.
    pub scan_folder: bool,
}
impl Choice {
    /// The options to analyze with: the signature folder's files, then the
    /// program's own. Reads directories; belongs on a worker.
    pub fn resolve(self) -> AnalysisOptions {
        use kirin_application::preferences::{signature_files, signature_folder};
        let mut files = if self.scan_folder && self.options.folder {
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

/// Programs just imported: asks how to analyze them.
pub fn after_import(targets: Vec<Target>, window: &mut Window, cx: &mut App) {
    let targets: Vec<_> = targets
        .into_iter()
        .filter(|target| target.program.analysis.is_none())
        .collect();
    if targets.is_empty() {
        return;
    }
    // After the view that opened takes focus.
    window.defer(cx, move |window, cx| prompt(targets, window, cx));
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

/// Gives each analyzed program of `targets` the options of `choice` without
/// analyzing it again: they decide how functions are named from now on.
/// Signature files it did not have before are matched against its unnamed
/// functions in the background; files it no longer has name nothing more,
/// though names they gave stay. The new baseline is cached and recorded in
/// the project like an analysis.
pub fn apply(targets: Vec<Target>, choice: Choice, cx: &mut App) {
    for target in targets {
        let Some(program) = baseline(&target.image, cx) else {
            continue;
        };
        if program.analysis.is_none() || running(&target.image, cx) {
            continue;
        }
        let entity = panel_hub::hub(cx);
        let notes = entity
            .read(cx)
            .expanded
            .get(&target.image)
            .map(|(_, notes)| notes.clone())
            .unwrap_or_default();
        let revision = program.revision;
        let (worker_choice, source) = (choice.clone(), target.source.clone());
        let work = cx.background_executor().spawn(async move {
            let options = worker_choice.resolve();
            let mut program = (*program).clone();
            let old = program.analysis.take().unwrap_or_default();
            if options
                .signatures
                .iter()
                .any(|file| !old.signatures.contains(file))
            {
                // Matched again, now with the new files too; names are only
                // given to functions still unnamed.
                program.identified.clear();
            }
            program.analysis = Some(options);
            program.revision += 1;
            // A reopened project finds the cache with the options it records.
            let _ =
                kirin_application::decode::background::checkpoint(&program, source, notes.clone());
            kirin_application::program_view::ProgramView::new(program)
                .map(|view| (view, notes))
                .map_err(str::to_owned)
        });
        let (image, choice) = (target.image.clone(), choice.clone());
        cx.spawn(async move |cx| {
            let Ok((view, notes)) = work.await else {
                return;
            };
            let stale = entity.update(cx, |hub, cx| {
                // Background decoding published meanwhile: apply to that.
                if hub
                    .expanded
                    .get(&image)
                    .is_some_and(|(view, _)| view.program.revision != revision)
                {
                    return true;
                }
                crate::decode_ui::replace_baseline(
                    hub,
                    &image,
                    view,
                    notes,
                    target.source.clone(),
                    cx,
                );
                cx.notify();
                false
            });
            if stale {
                cx.update(|cx| apply(vec![target], choice, cx));
                return;
            }
            let program = cx.update(|cx| baseline(&image, cx));
            if let Some(program) = program {
                record(image, program, cx).await;
            }
        })
        .detach();
    }
}

/// Records that `image` is labelled by hand: its view stops offering
/// analysis (Analysis → Analyze program… still does).
fn label_by_hand(image: String, cx: &mut App) {
    panel_hub::hub(cx).update(cx, |hub, cx| {
        if let Some(state) = hub.knowledge.get_mut(&image) {
            state.manual.insert(image.clone());
        }
        cx.notify();
    });
    cx.spawn(async move |cx| {
        let Some(document) = project_document(&image, cx).await else {
            return;
        };
        cx.update(|cx| {
            panel_hub::hub(cx).update(cx, |hub, _| {
                if let Some(state) = hub.knowledge.get_mut(&image) {
                    state.busy = true;
                }
            })
        });
        let worker = image.clone();
        let result = cx
            .background_executor()
            .spawn(async move { kirin_application::project::set_manual(&document, &worker, true) })
            .await;
        cx.update(|cx| knowledge_ui::finish(&image, result, false, cx));
    })
    .detach();
}

/// The project holding `image` once it can take an edit (an import's
/// project may still be being created); `None` when it closed.
async fn project_document(
    image: &str,
    cx: &mut AsyncApp,
) -> Option<Arc<kirin_application::knowledge::Knowledge>> {
    loop {
        let state = cx.update(|cx| {
            let hub = panel_hub::hub(cx).read(cx);
            let project = hub.knowledge.get(image)?;
            Some(
                knowledge_ui::ready(image, cx)
                    .then(|| project.document.clone())
                    .flatten(),
            )
        });
        match state {
            None => return None,
            Some(Some(document)) => return Some(document),
            Some(None) => {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await
            }
        }
    }
}

/// Saves in the project that `program` was analyzed, once the project can
/// take the edit (an import's project may still be being created).
async fn record(image: String, program: Arc<Program>, cx: &mut AsyncApp) {
    let Some(document) = project_document(&image, cx).await else {
        return;
    };
    cx.update(|cx| {
        panel_hub::hub(cx).update(cx, |hub, cx| {
            if let Some(state) = hub.knowledge.get_mut(&image) {
                state.busy = true;
                if let Some(options) = &program.analysis {
                    state.analyses.insert(image.clone(), options.clone());
                }
                state.manual.remove(&image);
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
    let hub = panel_hub::hub(cx).read(cx);
    let manual = hub
        .knowledge
        .get(&image)
        .is_some_and(|state| state.manual.contains(&image));
    let mut dismiss = None;
    let (tone, message, button): (_, String, Option<Button>) = match hub.analyzing.get(&image) {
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
        None if program.analysis.is_none() && !manual => {
            let image = image.clone();
            dismiss = Some(
                Button::new("analysis-dismiss")
                    .icon(IconName::Close)
                    .xsmall()
                    .ghost()
                    .tooltip("Label by hand: don't offer analysis for this program")
                    .on_click(move |_, _, cx| label_by_hand(image.clone(), cx)),
            );
            (
                alerts::Tone::Info,
                "This program hasn't been analyzed yet, so the program listing remains unclassified.".into(),
                target.map(|target| analyze_button("Analyze", target)),
            )
        }
        None => return None,
    };
    Some(
        alerts::strip(tone, None, message, alerts::Density::Compact, cx)
            .children(button)
            .children(dismiss)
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
    // A program already analyzed starts from its own options, its own
    // signature files being those outside the folder.
    let current = match targets.as_slice() {
        [one] => baseline(&one.image, cx)
            .and_then(|program| program.analysis.clone())
            .or_else(|| one.program.analysis.clone()),
        _ => None,
    };
    let start = match &current {
        Some(options) => {
            let folder = kirin_application::preferences::signature_folder();
            AnalysisOptions {
                signatures: options
                    .signatures
                    .iter()
                    .filter(|file| !file.starts_with(&folder))
                    .cloned()
                    .collect(),
                ..options.clone()
            }
        }
        None => AnalysisOptions {
            signatures: Vec::new(),
            entry: None,
            ..preferences.analysis.clone()
        },
    };
    // A raw image has no loader entry: the user says where analysis starts.
    let entry = match targets.as_slice() {
        [one] if one.program.raw_image.is_some() => {
            let value = start
                .entry
                .map(|entry| format!("{entry:x}"))
                .unwrap_or_default();
            Some(cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("None")
                    .default_value(value)
            }))
        }
        _ => None,
    };
    let lanes = match start.lanes {
        Lanes::Automatic => 2,
        Lanes::Fixed(count) => count,
    };
    let count = cx.new(|cx| InputState::new(window, cx).default_value(lanes.to_string()));
    let custom = matches!(start.lanes, Lanes::Fixed(_));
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
        if let Some(entry) = &entry {
            // Apply and Reanalyze follow what it holds.
            cx.subscribe(entry, |form: &mut Form, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    form.error = None;
                    cx.notify();
                }
            })
            .detach();
        }
        let mut form = Form {
            options: start,
            current,
            folder_files: None,
            mode,
            count,
            entry,
            targets: targets.clone(),
            error: None,
            debug: None,
            chose_file: false,
        };
        form.scan(cx);
        form.detect(cx);
        form
    });
    let title = match targets.as_slice() {
        [one] if form.read(cx).current.is_some() => format!("Analysis of {}", one.name),
        [one] => format!("Analyze {}", one.name),
        many => format!("Analyze {} programs", many.len()),
    };
    window.open_dialog(cx, move |dialog, _, cx| {
        let form = form.clone();
        dialog
            .title(title.clone())
            .w(px(600.))
            .overlay_closable(false)
            .child(form.clone())
            // Below the scrolling options, so a short window still shows it.
            .footer(footer(&form, cx))
            .on_ok(move |_, window, cx| {
                form.update(cx, |form, cx| {
                    if form.current.is_some() {
                        form.apply(cx)
                    } else {
                        form.analyze(window, cx)
                    }
                })
            })
    });
}

/// A kind of separate debug file the dialog can ask for.
#[derive(Clone, Copy)]
enum Separate {
    Pdb,
    Dwarf,
}

struct Form {
    /// The program's own signature files are `options.signatures`.
    options: AnalysisOptions,
    /// The program's options, when it is analyzed already: then Apply
    /// changes how functions are named from now on, without analyzing
    /// again.
    current: Option<AnalysisOptions>,
    /// The signature folder's files, once read.
    folder_files: Option<Vec<PathBuf>>,
    /// Automatic or custom discovery lanes.
    mode: Entity<SelectState<SearchableVec<String>>>,
    /// The custom lane count.
    count: Entity<InputState>,
    /// A raw image's entry point, in hexadecimal; empty for none.
    entry: Option<Entity<InputState>>,
    targets: Vec<Target>,
    error: Option<String>,
    /// The debug information the programs offer, once read.
    debug: Option<Available>,
    /// A PDB was chosen by hand in this dialog, which only analyzing reads.
    chose_file: bool,
}

impl Form {
    /// Reads what debug information the programs offer. Several programs
    /// (an archive's members) never read a PDB.
    fn detect(&mut self, cx: &mut Context<Self>) {
        let targets: Vec<_> = self
            .targets
            .iter()
            .map(|t| (t.program.clone(), t.source.clone()))
            .collect();
        let work = cx.background_executor().spawn(async move {
            let found: Vec<Available> = targets
                .iter()
                .map(|(program, source)| debug::available(program, source))
                .collect();
            match found.as_slice() {
                [one] => one.clone(),
                many => Available {
                    dwarf: many.iter().any(|a| a.dwarf),
                    dwarf_file: None,
                    pdb: None,
                },
            }
        });
        cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                this.debug = Some(found);
                cx.notify();
            });
        })
        .detach();
    }
    /// Asks for the separate debug file of `kind` the program names and
    /// checks it matches.
    fn choose_debug_file(&mut self, kind: Separate, cx: &mut Context<Self>) {
        let [target] = self.targets.as_slice() else {
            return;
        };
        let source = target.source.clone();
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                match kind {
                    Separate::Pdb => "Choose PDB",
                    Separate::Dwarf => "Choose debug file",
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = selection.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let checked = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    match kind {
                        Separate::Pdb => debug::choose_pdb(&source, &checked),
                        Separate::Dwarf => debug::choose_debug_file(&source, &checked),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        if let Some(debug) = &mut this.debug {
                            let slot = match kind {
                                Separate::Pdb => &mut debug.pdb,
                                Separate::Dwarf => &mut debug.dwarf_file,
                            };
                            *slot = Some(DebugFile::Found(path));
                        }
                        match kind {
                            Separate::Pdb => this.options.pdb = true,
                            Separate::Dwarf => this.options.dwarf = true,
                        }
                        this.chose_file = true;
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }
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
        options.entry = self.entry(cx)?;
        Ok(Choice {
            options,
            scan_folder: true,
        })
    }
    /// The entry point typed, checked against the raw image's memory map.
    fn entry(&self, cx: &App) -> Result<Option<u64>, String> {
        let Some(input) = &self.entry else {
            return Ok(None);
        };
        let text = input.read(cx).value();
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let entry = u64::from_str_radix(text.strip_prefix("0x").unwrap_or(text), 16)
            .map_err(|_| "Enter the entry point in hexadecimal.".to_owned())?;
        if let [target] = self.targets.as_slice()
            && let Some(raw) = &target.program.raw_image
        {
            raw.validate_entry(entry)
                .map_err(|error| format!("{error}."))?;
        }
        Ok(Some(entry))
    }
    /// Whether Apply can take these options: debug information and the
    /// entry point are read only by analyzing.
    fn applicable(&self, cx: &App) -> bool {
        !self.chose_file
            && self.current.as_ref().is_some_and(|current| {
                current.dwarf == self.options.dwarf
                    && current.pdb == self.options.pdb
                    && self.entry(cx).is_ok_and(|entry| entry == current.entry)
            })
    }
    /// Applies the signature and lane options to the analyzed program;
    /// returns whether the dialog closes.
    fn apply(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.applicable(cx) {
            return false;
        }
        let choice = match self.choice(cx) {
            Ok(choice) => choice,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return false;
            }
        };
        apply(self.targets.clone(), choice, cx);
        true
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
        // The choices (but not this program's own files or entry) are where
        // the dialog starts next time.
        let defaults = AnalysisOptions {
            signatures: Vec::new(),
            entry: None,
            ..choice.options.clone()
        };
        preferences_ui::edit(cx, move |preferences| preferences.analysis = defaults);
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
pub(crate) fn tilde(path: &std::path::Path) -> String {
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
    /// The row of a debug format: a switch when its debug information is
    /// at hand (`file`, when it is a separate file, names it), else a way
    /// to choose the separate file.
    fn debug_row(&self, kind: Separate, file: Option<&DebugFile>, cx: &mut Context<Self>) -> Div {
        let (title, id, on) = match kind {
            Separate::Pdb => ("PDB", "analysis-pdb", self.options.pdb),
            Separate::Dwarf => ("DWARF", "analysis-dwarf", self.options.dwarf),
        };
        let switch = Switch::new(id).checked(on).on_click(cx.listener(
            move |this, checked: &bool, _, cx| {
                match kind {
                    Separate::Pdb => this.options.pdb = *checked,
                    Separate::Dwarf => this.options.dwarf = *checked,
                }
                cx.notify();
            },
        ));
        match file {
            None => row(
                title,
                "Import types, function signatures and labels from the program's DWARF debug information.",
                switch,
                cx,
            ),
            Some(DebugFile::Found(path)) => row(
                title,
                format!(
                    "Import types, function signatures and labels from {}.",
                    file_name(path)
                ),
                switch,
                cx,
            ),
            Some(DebugFile::Missing { name }) => row(
                title,
                match kind {
                    Separate::Pdb => format!(
                        "This program was linked with {name}, which was not found beside it. Choose it to import its types, function signatures and labels."
                    ),
                    Separate::Dwarf => format!(
                        "This program's debug information is in a separate file, {name}, which was not found. Install its debug package or choose the file."
                    ),
                },
                Button::new(SharedString::from(format!("{id}-choose")))
                    .label("Choose…")
                    .small()
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_debug_file(kind, cx))),
                cx,
            ),
        }
    }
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
        // Built first: its listeners need the context the rows below borrow.
        let debug_rows: Vec<Div> = match self.debug.clone() {
            Some(found) => [
                (found.dwarf || found.dwarf_file.is_some())
                    .then(|| self.debug_row(Separate::Dwarf, found.dwarf_file.as_ref(), cx)),
                found
                    .pdb
                    .as_ref()
                    .map(|pdb| self.debug_row(Separate::Pdb, Some(pdb), cx)),
            ]
            .into_iter()
            .flatten()
            .collect(),
            None => Vec::new(),
        };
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
        let entry_changed = self
            .current
            .as_ref()
            .is_some_and(|current| self.entry(cx) != Ok(current.entry));
        // Engine discovery never runs on raw images.
        let discovery = !self
            .targets
            .iter()
            .all(|target| target.program.raw_image.is_some());
        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(hint(
                if self.current.is_some() {
                    "Apply changes how functions are automatically labeled for analysis-related actions. \
                    \"Reanalyze\" will rerun the analysis sweep across the whole program again."
                } else {
                    "Analysis uses available information to identify code and data in the program. Settings \
                    configured here will also affect future actions through the Analysis menu."
                },
                cx,
            ))
            .when_some(self.entry.clone(), |this, entry| {
                this.child(
                    group("Code")
                        .child(row(
                            "Entry point",
                            "Where analysis starts, in hexadecimal. Without one, it starts where you disassemble.",
                            div().w(px(140.)).child(Input::new(&entry).small()),
                            cx,
                        ))
                        .when(entry_changed, |group| {
                            group.child(hint("A new entry point applies by reanalyzing.", cx))
                        }),
                )
            })
            .child(
                group("Debug information")
                    .map(|group| match &self.debug {
                        None => group.child(hint("Reading debug information…", cx)),
                        Some(_) if debug_rows.is_empty() => group.child(hint(
                            if self.targets.len() == 1 {
                                "No debug information available for this program."
                            } else {
                                "No debug information available for these programs."
                            },
                            cx,
                        )),
                        Some(_) => group.children(debug_rows),
                    })
                    .when(
                        self.current.is_some() && !self.applicable(cx) && !entry_changed,
                        |group| {
                            group.child(hint(
                                "Debug information changes apply by reanalyzing.",
                                cx,
                            ))
                        },
                    ),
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
                                    .tooltip("Show the folder to add signature files to it")
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        let folder =
                                            kirin_application::preferences::signature_folder();
                                        // Created on first use, so it can be filled.
                                        let _ = std::fs::create_dir_all(&folder);
                                        cx.open_with_system(&folder);
                                    })),
                            )
                            .child(switch("analysis-folder", self.options.folder, |f, on| {
                                f.options.folder = on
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
            .when(discovery, |this| {
                this.child(
                group("Function discovery")
                    .child(row(
                        "Lanes",
                        "Function discovery analyzes code in parallel. Fewer lanes use less memory, but will be slower.",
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
            })
            .when_some(self.error.clone(), |this, error| {
                this.child(div().text_sm().text_color(cx.theme().danger).child(error))
            })
    }
}

/// The dialog's footer: Not now and Analyze, or for an analyzed program
/// Cancel, Reanalyze and Apply.
fn footer(form: &Entity<Form>, cx: &App) -> AnyElement {
    let state = form.read(cx);
    let (run, apply) = (form.clone(), form.clone());
    let analyzed = state.current.is_some();
    let analyze = Button::new("analysis-run")
        .label(if analyzed { "Reanalyze" } else { "Analyze" })
        .on_click(move |_, window, cx| {
            if run.update(cx, |this, cx| this.analyze(window, cx)) {
                window.close_dialog(cx);
            }
        });
    div()
        .flex()
        .justify_end()
        .gap_2()
        .w_full()
        .child(
            Button::new("analysis-later")
                .label(if analyzed { "Cancel" } else { "Not now" })
                .outline()
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
        .map(|row| {
            if analyzed {
                let applicable = state.applicable(cx);
                row.child(analyze.outline()).child(
                    Button::new("analysis-apply")
                        .label("Apply")
                        .primary()
                        .disabled(!applicable)
                        .when(!applicable, |button| {
                            button
                                .tooltip("Debug information and entry point changes need Reanalyze")
                        })
                        .on_click(move |_, window, cx| {
                            if apply.update(cx, |this, cx| this.apply(cx)) {
                                window.close_dialog(cx);
                            }
                        }),
                )
            } else {
                row.child(analyze.primary())
            }
        })
        .into_any_element()
}
