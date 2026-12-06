//! Runs program analysis after import and owns the Analysis options dialog.
//!
//! Importing only loads a program, with its bytes, regions and loader symbols, and opens its
//! view. The Analysis options dialog then asks how to analyze it: debug information, signature
//! files and discovery lanes.
//!
//! Analysis runs in the background. It can be cancelled from the view notice or with
//! Analysis → Cancel analysis. When it finishes, it replaces the loaded baseline in every view.
//! A program left unanalyzed says so in its view and can be analyzed later with
//! Analysis → Analyze program….

use crate::{panel_hub, project::knowledge, widgets::alerts, windows::preferences};
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Icon, IconName, IndexPath, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        group_box::{GroupBox, GroupBoxVariants},
        input::{Input, InputEvent, InputState},
        select::{SearchableVec, Select, SelectEvent, SelectState},
        switch::Switch,
    },
    prelude::FluentBuilder,
    *,
};
use kirin_app::analysis::open::OpenRequest;
use kirin_app::types::debug::{self, Available, DebugFile};
use kirin_core::{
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

/// Program to analyze.
#[derive(Clone, Debug)]
pub struct Target {
    pub image: String,
    pub name: String,

    /// Path that the engine reads the program from.
    ///
    /// For an archive member, this is the archive.
    pub source: PathBuf,

    /// Program as it was when analysis was requested.
    ///
    /// If a later baseline is published before the analysis starts, that baseline is analyzed
    /// instead.
    pub program: Arc<Program>,
}

/// Analysis of a program while it runs or after it failed.
pub enum Run {
    Running { request: OpenRequest, id: u64 },
    Failed(String),
}

/// Analysis options chosen in the dialog or recorded in a project.
///
/// Options from the dialog list only the program's own signature files. [`Choice::resolve`]
/// adds the files from the signature folder when `options.folder` is set. Options recorded in a
/// project are already resolved.
#[derive(Clone)]
pub struct Choice {
    pub options: AnalysisOptions,

    /// If true, `options.signatures` does not include the signature folder files yet.
    pub scan_folder: bool,
}
impl Choice {
    /// Returns the options to analyze with.
    ///
    /// The signatures list the signature folder files first, then the program's own files.
    /// This reads directories, so call it on a background thread.
    pub fn resolve(self) -> AnalysisOptions {
        use kirin_app::preferences::{signature_files, signature_folder};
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

/// Asks how to analyze the programs just imported that have no analysis yet.
pub fn after_import(targets: Vec<Target>, window: &mut Window, cx: &mut App) {
    let targets: Vec<_> = targets
        .into_iter()
        .filter(|target| target.program.analysis.is_none())
        .collect();
    if targets.is_empty() {
        return;
    }

    // Defer the dialog until the view that just opened has taken focus.
    window.defer(cx, move |window, cx| prompt(targets, window, cx));
}

// Returns the program baseline as analysis last published it, or otherwise as a view
// shows it.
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

/// Returns `true` if an analysis of `image` is running.
pub fn running(image: &str, cx: &App) -> bool {
    matches!(
        panel_hub::hub(cx).read(cx).analyzing.get(image),
        Some(Run::Running { .. })
    )
}

/// Stops the analysis of `image`.
///
/// The program stays as it was before the analysis.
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

//
// MARK: Running
//
/// Analyzes each of `targets` with `choice` on a background thread.
///
/// Targets that are already being analyzed are skipped.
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
                        crate::panels::program::decode::replace_baseline(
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

/// Applies the options of `choice` to each analyzed program of `targets` without reanalyzing.
///
/// The options decide how functions are named from this point on.
///
/// - New signature files are matched against unnamed functions on a background thread.
/// - Removed signature files name no further functions, but names they already gave stay.
/// - The registers of a new SVD file are read, and the mapped ones are typed as data.
/// - The new baseline is cached and recorded in the project like an analysis.
///
/// If the options cannot be applied, the program keeps its options and its analysis notes
/// say why.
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
                // Match all signature files again, including the new ones. Matching only
                // names functions that are still unnamed.
                program.identified.clear();
            }
            kirin_app::analysis::peripherals::set_options(&mut program, &options)?;
            program.revision += 1;

            // Cache the baseline under the new options, which a reopened project looks up.
            let _ = kirin_app::analysis::decode::background::checkpoint(
                &program,
                source,
                notes.as_ref().clone(),
            );
            kirin_app::program_view::ProgramView::new(program)
                .map(|view| (view, notes.as_ref().clone()))
                .map_err(str::to_owned)
        });
        let (image, choice) = (target.image.clone(), choice.clone());
        cx.spawn(async move |cx| {
            let (view, notes) = match work.await {
                Ok(applied) => applied,
                Err(error) => {
                    // The program keeps its options, and the analysis notes say why. A
                    // program whose panels closed meanwhile has no notes to show.
                    entity.update(cx, |hub, cx| {
                        if let Some((_, notes)) = hub.expanded.get_mut(&image) {
                            Arc::make_mut(notes)
                                .push(format!("The analysis options were not applied: {error}"));
                            cx.notify();
                        }
                    });
                    return;
                }
            };
            let stale = entity.update(cx, |hub, cx| {
                // Background decoding published a newer baseline, so apply to that instead.
                if hub
                    .expanded
                    .get(&image)
                    .is_some_and(|(view, _)| view.program.revision != revision)
                {
                    return true;
                }
                crate::panels::program::decode::replace_baseline(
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

// Records that `image` is labeled by hand, so its view stops offering analysis.
// Analysis → Analyze program… still offers it.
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
            .spawn(async move { kirin_app::project::set_manual(&document, &worker, true) })
            .await;
        cx.update(|cx| knowledge::finish(&image, result, false, cx));
    })
    .detach();
}

// Waits until the project holding `image` can take an edit and returns its knowledge.
// The project of an import may still be being created. Returns `None` if the project closed.
async fn project_document(
    image: &str,
    cx: &mut AsyncApp,
) -> Option<Arc<kirin_app::knowledge::Knowledge>> {
    loop {
        let state = cx.update(|cx| {
            let hub = panel_hub::hub(cx).read(cx);
            let project = hub.knowledge.get(image)?;
            Some(
                knowledge::ready(image, cx)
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

// Records the analysis of `program` in its project once the project can take the edit.
// The project of an import may still be being created.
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
        .spawn(async move { kirin_app::project::record_analysis(&document, &program) });
    let result = work.await;
    cx.update(|cx| {
        knowledge::finish(&image, result, false, cx);
    });
}

//
// MARK: Notice
//
/// Returns the notice that a program view shows above its listing.
///
/// The notice reports a running or failed analysis, or offers analysis for a program that has
/// not been analyzed. Returns `None` when there is nothing to report.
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

//
// MARK: Options dialog
//
/// Opens the Analysis options dialog for `targets`.
pub fn prompt(targets: Vec<Target>, window: &mut Window, cx: &mut App) {
    if targets.is_empty() {
        return;
    }
    let preferences = preferences::values(cx);

    // A program that is already analyzed starts from its own options. Its own signature files
    // are those outside the signature folder.
    let current = match targets.as_slice() {
        [one] => baseline(&one.image, cx)
            .and_then(|program| program.analysis.clone())
            .or_else(|| one.program.analysis.clone()),
        _ => None,
    };
    let start = match &current {
        Some(options) => {
            let folder = kirin_app::preferences::signature_folder();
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

    // A raw image has no loader entry point, so the user says where analysis starts.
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
        // Rescan when Kirin is back in front, so files added to the signature folder while the
        // dialog is open are counted.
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
            // Rerender on each change, because Apply and Reanalyze depend on the entry point.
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
            // The footer sits below the scrolling options, so a short window still shows it.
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

// Kind of separate debug file that the dialog can ask for.
#[derive(Clone, Copy)]
enum Separate {
    Pdb,
    Dwarf,
}

struct Form {
    /// Options being edited, where `signatures` holds only the program's own signature files.
    options: AnalysisOptions,

    /// Current options of an already analyzed program.
    ///
    /// When set, Apply changes how functions are named from this point on without analyzing
    /// again.
    current: Option<AnalysisOptions>,

    /// Files in the signature folder, or `None` until the folder has been read.
    folder_files: Option<Vec<PathBuf>>,

    /// Picker that chooses between automatic and custom discovery lanes.
    mode: Entity<SelectState<SearchableVec<String>>>,

    /// Lane count used in custom mode.
    count: Entity<InputState>,

    /// Entry point of a raw image in hexadecimal, or empty if not set.
    ///
    /// `None` for programs that are not raw images.
    entry: Option<Entity<InputState>>,
    targets: Vec<Target>,
    error: Option<String>,

    /// Debug information that the programs offer, or `None` until it has been read.
    debug: Option<Available>,

    /// If true, a separate debug file was chosen in this dialog.
    ///
    /// Only analyzing reads that file, so Apply is unavailable.
    chose_file: bool,
}

impl Form {
    // Reads which debug information the programs offer on a background thread.
    // Several programs, such as the members of an archive, never read a PDB.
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

    // Asks for the separate debug file of `kind` that the program names, and checks that the
    // chosen file matches.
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
            use kirin_app::preferences::*;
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

    // Parses the typed entry point and checks it against the memory map of the raw image.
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

    // Returns `true` if Apply can take these options. Debug information and the entry point
    // are read only by analyzing, so changes to them need Reanalyze.
    fn applicable(&self, cx: &App) -> bool {
        !self.chose_file
            && self.current.as_ref().is_some_and(|current| {
                current.dwarf == self.options.dwarf
                    && current.pdb == self.options.pdb
                    && self.entry(cx).is_ok_and(|entry| entry == current.entry)
            })
    }

    // Applies the signature and lane options to the analyzed program.
    // Returns `true` if the dialog should close.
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

    // Starts the analysis. Returns `true` if the dialog should close.
    fn analyze(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let choice = match self.choice(cx) {
            Ok(choice) => choice,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return false;
            }
        };

        // Save the choices as the starting point for the next dialog, without the program's
        // own signature files, entry point or SVD file.
        let defaults = AnalysisOptions {
            signatures: Vec::new(),
            entry: None,
            svd: None,
            ..choice.options.clone()
        };
        preferences::edit(cx, move |preferences| preferences.analysis = defaults);
        start(self.targets.clone(), choice, cx);
        true
    }

    // Asks for the SVD file of the device. The project embeds it when the options are applied
    // or analyzed with.
    fn choose_svd(&mut self, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose SVD file".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = selection.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    let file = kirin_app::project::identify(&path)?;
                    kirin_app::analysis::peripherals::check(&file.id)?;
                    Ok::<_, String>(file)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(file) => {
                        this.options.svd = Some(file.id);
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // Returns the row that names the SVD file, with buttons to choose and remove it.
    fn svd_row(&self, cx: &mut Context<Self>) -> Div {
        let chosen = self.options.svd.as_deref();
        let description = match chosen.map(kirin_app::project::registered_name) {
            None => "Name and type memory-mapped peripheral registers from the CMSIS-SVD file of the device.".to_owned(),
            Some(Some(name)) => format!("Peripheral registers are named and typed from {name}."),
            Some(None) => "The SVD file is unavailable. Choose it again.".to_owned(),
        };
        let controls = div()
            .flex()
            .items_center()
            .gap_2()
            .when(chosen.is_some(), |controls| {
                controls.child(
                    Button::new("analysis-svd-remove")
                        .icon(IconName::Close)
                        .small()
                        .ghost()
                        .tooltip("Remove the SVD file")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.options.svd = None;
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("analysis-svd-choose")
                    .label("Choose…")
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.choose_svd(cx))),
            );
        row("SVD file", description, controls, cx)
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

// Returns a settings row laid out like Preferences, with the title and description on the
// left and the control on the right.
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

/// Returns `path` for display, with the home folder abbreviated to `~`.
pub(crate) fn tilde(path: &std::path::Path) -> String {
    match dirs::home_dir() {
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
    // Returns the row for a debug format.
    //
    // The row shows a switch when the debug information is available. `file` names the
    // separate file if there is one. If the separate file is missing, the row offers a
    // button to choose it.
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

    // Summarizes the contents of the signature folder in a single line.
    fn folder_summary(&self) -> String {
        let place = tilde(&kirin_app::preferences::signature_folder());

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
        // Build the debug and SVD rows first, because their listeners need the context that
        // the rows below borrow.
        let svd_row = self.svd_row(cx);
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

        // Groups match the style of Preferences.
        let group = |title: &'static str| GroupBox::new().id(title).outline().title(title);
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
                            group.footer("A new entry point applies by reanalyzing.")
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
                        |group| group.footer("Debug information changes apply by reanalyzing."),
                    ),
            )
            .child(group("Peripherals").child(svd_row))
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
                                            kirin_app::preferences::signature_folder();
                                        // Create the folder on first use, so the user can
                                        // fill it.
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

// Returns the dialog footer. It shows Not now and Analyze, or Cancel, Reanalyze and Apply
// for an analyzed program.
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
