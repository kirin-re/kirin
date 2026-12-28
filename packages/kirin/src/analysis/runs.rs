//! Starting, cancelling, and applying analysis after import.
//!
//! Importing only loads a program. The Analysis options dialog in
//! [`crate::forms::analysis_options`] lets the user choose how to analyze it and then calls
//! [`start`] or [`apply`].
//! When a run finishes, its result replaces the loaded baseline in every view through
//! [`crate::analysis::decode::replace_baseline`] and is recorded in the project.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kirin_app::analysis::open::{OpenRequest, PreparedProgram};
use kirin_core::analysis::AnalysisOptions;
use kirin_core::note::Note;
use kirin_core::program::Program;
use zgui::prelude::*;

use crate::state::App;
use crate::state::tasks;

/// Program to analyze.
#[derive(Clone, Debug)]
pub struct Target {
    pub image: String,
    pub name: String,
    /// Source file the engine reads for the program. For a static library member, this is the
    /// archive.
    pub source: PathBuf,
    /// Program as it was when analysis was requested.
    ///
    /// If a later baseline is already published when [`start`] runs, the run analyzes that baseline
    /// instead.
    pub program: Arc<Program>,
}

impl Target {
    /// Creates the target for a program that was just opened or imported.
    pub fn imported(prepared: &PreparedProgram) -> Self {
        Self {
            image: prepared.view.program.id.clone(),
            name: prepared.view.program.name.clone(),
            source: prepared.source.clone(),
            program: prepared.view.program.clone(),
        }
    }
}

/// Analysis of a program while it runs or after it failed.
#[derive(Clone)]
pub enum Run {
    Running { request: OpenRequest, id: u64 },
    Failed(String),
}

/// Analysis run as the interface shows it, which is [`Run`] without its handles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunState {
    Running,
    Failed(String),
}

/// Analysis options chosen in the Analysis options dialog or recorded in a project.
///
/// Options from the dialog list only the signature files chosen for this program, and
/// [`Choice::resolve`] adds the files from the signature folder. Options recorded in a project are
/// already resolved.
#[derive(Clone)]
pub struct Choice {
    pub options: AnalysisOptions,
    /// If true, `options.signatures` does not yet include the files from the signature folder.
    pub scan_folder: bool,
}

impl Choice {
    /// Returns the resolved analysis options, with files from the signature folder first.
    ///
    /// Reads directories, so call it on a worker.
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

/// Analysis run service. It is reached through `App::analysis`.
#[derive(Copy, Clone)]
pub struct Analysis {
    runs: RwSignal<BTreeMap<String, Run>, LocalStorage>,
}

impl Analysis {
    pub(crate) fn new() -> Self {
        Self {
            runs: RwSignal::new_local(BTreeMap::new()),
        }
    }
}

fn runs() -> RwSignal<BTreeMap<String, Run>, LocalStorage> {
    App::get().analysis.runs
}

/// Atomic counter that allocates an activity owner ID for each analysis run.
///
/// The counter starts at 2^48, far above the IDs that `kirin_app::identity::allocate` returns.
static RUNS: AtomicU64 = AtomicU64::new(1 << 48);

/// Opens the Analysis options dialog for the imported programs that are not analyzed yet.
pub fn after_import(targets: Vec<Target>, here: Option<WindowHandle>) {
    let targets: Vec<_> = targets
        .into_iter()
        .filter(|target| target.program.analysis.is_none())
        .collect();
    prompt(targets, here);
}

/// Opens the Analysis options dialog for `targets`. Analyze program… uses it, as does the
/// notice in an unanalyzed view.
pub fn prompt(targets: Vec<Target>, here: Option<WindowHandle>) {
    if targets.is_empty() {
        return;
    }
    crate::forms::analysis_options::ask(here.as_ref().map(WindowHandle::id), targets);
}

/// Returns the published baseline of `image`, which analysis and background decoding update.
///
/// Falls back to an open view's program if no baseline is published yet.
pub fn baseline(program_id: &str) -> Option<Arc<Program>> {
    let hub = App::get().hub;
    hub.baselines
        .with_untracked(|b| b.get(program_id).map(|b| b.view.program.clone()))
        .or_else(|| {
            hub.contexts.with_untracked(|c| {
                c.values()
                    .find(|context| context.program.id == program_id)
                    .map(|context| context.program.clone())
            })
        })
}

fn read_run(r: &BTreeMap<String, Run>, program_id: &str) -> Option<RunState> {
    r.get(program_id).map(|run| match run {
        Run::Running { .. } => RunState::Running,
        Run::Failed(error) => RunState::Failed(error.clone()),
    })
}

/// Returns the analysis run of `image` while it runs or after it fails.
pub fn run(program_id: &str) -> Option<RunState> {
    runs().with(|r| read_run(r, program_id))
}

/// Returns the analysis run of `image` without subscribing to changes.
pub fn run_untracked(program_id: &str) -> Option<RunState> {
    runs().with_untracked(|r| read_run(r, program_id))
}

/// Returns `true` while `image` is being analyzed.
pub fn running(program_id: &str) -> bool {
    runs().with(|r| matches!(r.get(program_id), Some(Run::Running { .. })))
}

/// Returns `true` while `image` is being analyzed without subscribing to changes.
pub fn running_untracked(program_id: &str) -> bool {
    runs().with_untracked(|r| matches!(r.get(program_id), Some(Run::Running { .. })))
}

/// Stops the analysis of `image` and leaves the program as it was.
pub fn cancel(program_id: &str) {
    let hub = App::get().hub;
    let mut removed = None;
    if runs().with_untracked(|r| r.contains_key(program_id)) {
        runs().update(|r| removed = r.remove(program_id));
    }
    if let Some(Run::Running { request, id }) = removed {
        request.cancel();
        hub.set_progress(id, None);
    }
}

/// Analyzes each of `targets` with `choice` in the background.
pub fn start(targets: Vec<Target>, choice: Choice) {
    let core = App::get();
    let hub = core.hub;
    for target in targets {
        let program = baseline(&target.image)
            .filter(|program| program.revision >= target.program.revision)
            .unwrap_or_else(|| target.program.clone());
        if running_untracked(&target.image) {
            continue;
        }
        let request = OpenRequest::default();
        let id = RUNS.fetch_add(1, Ordering::Relaxed);
        runs().update(|r| {
            r.insert(
                target.image.clone(),
                Run::Running {
                    request: request.clone(),
                    id,
                },
            );
        });
        hub.set_progress(
            id,
            Some(tr!("analysis-running", program = target.name.as_str())),
        );
        let (choice, source, worker) = (choice.clone(), target.source.clone(), request.clone());
        tasks::run(async move {
            let result = zgui::reactive::blocking(move || {
                let options = choice.resolve();
                worker
                    .analyze(&program, &source, &options)
                    .and_then(|opened| opened.prepare())
            })
            .await;
            let program_id = target.image.clone();
            let current = runs().with_untracked(|r| {
                matches!(r.get(&program_id), Some(Run::Running { id: current, .. }) if *current == id)
            });
            if !current {
                if let Ok(prepared) = result {
                    crate::state::retire::retire(crate::state::retire::parts(prepared.view));
                }
                return;
            }
            hub.set_progress(id, None);
            let open = hub
                .baselines
                .with_untracked(|b| b.contains_key(&program_id))
                || hub
                    .contexts
                    .with_untracked(|c| c.values().any(|c| c.program.id == program_id));
            let published = match result {
                Ok(prepared) if !open => {
                    runs().update(|r| {
                        r.remove(&program_id);
                    });
                    crate::state::retire::retire(crate::state::retire::parts(prepared.view));
                    None
                }
                Ok(prepared) => {
                    runs().update(|r| {
                        r.remove(&program_id);
                    });
                    let program = prepared.view.program.clone();
                    crate::analysis::decode::replace_baseline(
                        &program_id,
                        prepared.view,
                        prepared.notes,
                        target.source,
                        prepared.from_cache,
                    );
                    Some(program)
                }
                Err(_) if request.is_cancelled() => {
                    runs().update(|r| {
                        r.remove(&program_id);
                    });
                    None
                }
                Err(error) => {
                    runs().update(|r| {
                        r.insert(program_id.clone(), Run::Failed(error));
                    });
                    None
                }
            };
            if let Some(program) = published {
                record(program_id, program).await;
            }
        });
    }
}

/// Applies `choice` to each analyzed program in `targets` without reanalyzing it.
///
/// Applying the options changes how functions are named from now on:
///
/// - New signature files are matched against unnamed functions in the background.
/// - Removed signature files are no longer matched against functions, though previously applied
///   names remain.
/// - Registers from a new SVD file are loaded, and mapped registers are typed as data.
///
/// The new baseline is cached and stored in the project like an analysis. If the options cannot
/// be applied, the existing options remain and the reason is added to the analysis notes.
pub fn apply(targets: Vec<Target>, choice: Choice) {
    let hub = App::get().hub;
    for target in targets {
        let Some(program) = baseline(&target.image) else {
            continue;
        };
        if program.analysis.is_none() || running_untracked(&target.image) {
            continue;
        }
        let notes = hub
            .baselines
            .with_untracked(|b| b.get(&target.image).map(|b| b.notes.clone()))
            .unwrap_or_default();
        let revision = program.revision;
        let (worker_choice, source) = (choice.clone(), target.source.clone());
        let choice = choice.clone();
        tasks::run(async move {
            let work = zgui::reactive::blocking(move || {
                let options = worker_choice.resolve();
                let mut program = (*program).clone();
                let old = program.analysis.take().unwrap_or_default();
                if options
                    .signatures
                    .iter()
                    .any(|file| !old.signatures.contains(file))
                {
                    // Functions are matched again, now also with the new files. Names are given
                    // only to functions that are still unnamed.
                    program.identified.clear();
                }
                kirin_app::analysis::peripherals::set_options(&mut program, &options)?;
                program.revision += 1;
                // Reopening a project looks up the cache using the project's stored options.
                let _ = kirin_app::analysis::open::save_cache(&program, &source, &notes);
                kirin_app::program_view::ProgramView::new(program)
                    .map(|view| (view, notes.as_ref().clone()))
            })
            .await;
            let program_id = target.image.clone();
            let (view, notes) = match work {
                Ok(applied) => applied,
                Err(error) => {
                    // The program retains its options, and its analysis notes contain the reason. A
                    // program whose panels closed in the meantime has no notes to show.
                    hub.baselines.update(|baselines| {
                        if let Some(baseline) = baselines.get_mut(&program_id) {
                            Arc::make_mut(&mut baseline.notes)
                                .push(Note::OptionsNotApplied { reason: error });
                        }
                    });
                    return;
                }
            };
            // Background decoding published a newer baseline in the meantime, so the options are
            // applied to that baseline.
            let stale = hub.baselines.with_untracked(|b| {
                b.get(&program_id)
                    .is_some_and(|b| b.view.program.revision != revision)
            });
            if stale {
                crate::state::retire::retire(crate::state::retire::parts(view));
                apply(vec![target], choice);
                return;
            }
            crate::analysis::decode::replace_baseline(
                &program_id,
                view,
                notes,
                target.source.clone(),
                false,
            );
            if let Some(program) = baseline(&program_id) {
                record(program_id, program).await;
            }
        });
    }
}

/// Records that `image` is labelled by hand so that its views stop offering analysis.
///
/// The × of the analysis notice calls this. The Analyze program… command still runs the analysis.
pub fn label_by_hand(program_id: String) {
    let hub = App::get().hub;
    hub.projects.update(|p| {
        if let Some(program) = p
            .get_mut(&program_id)
            .and_then(|s| s.program_mut(&program_id))
        {
            program.manual = true;
        }
    });
    tasks::run(async move {
        let Some(document) = crate::project::knowledge::when_ready(&program_id).await else {
            return;
        };
        let worker = program_id.clone();
        let edit = crate::project::knowledge::edit(&program_id, move || {
            kirin_app::project::set_manual(&document, &worker, true)
        });
        if let Err(error) = edit.await {
            log::warn!(target: "kirin::project", "Could not record labelling by hand: {error}");
        }
    });
}

/// Returns `true` if views of `program` should offer to analyze it.
///
/// Views offer it until the program is analyzed or the user dismisses the offer.
pub fn offered(program: &Program) -> bool {
    program.analysis.is_none()
        && !App::get().hub.projects.with(|p| {
            p.get(&program.id)
                .and_then(|state| state.program(&program.id))
                .is_some_and(|recorded| recorded.manual)
        })
}

/// Records in the project that `program` was analyzed.
///
/// Waits until the project can accept the edit, because an import may still be creating its project.
async fn record(program_id: String, program: Arc<Program>) {
    let Some(document) = crate::project::knowledge::when_ready(&program_id).await else {
        return;
    };
    let hub = App::get().hub;
    hub.projects.update(|p| {
        if let Some(recorded) = p
            .get_mut(&program_id)
            .and_then(|s| s.program_mut(&program_id))
        {
            if let Some(options) = &program.analysis {
                recorded.analysis = Some(options.clone());
            }
            recorded.manual = false;
        }
    });
    let edit = crate::project::knowledge::edit(&program_id, move || {
        kirin_app::project::record_analysis(&document, &program)
    });
    if let Err(error) = edit.await {
        log::warn!(target: "kirin::project", "Could not record the analysis: {error}");
    }
}
