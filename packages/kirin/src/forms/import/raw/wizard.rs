//! Raw-import wizard state.
//!
//! The raw-import wizard asks for the processor and memory map.

use std::path::PathBuf;
use std::rc::Rc;

use crate::widgets::dialogs::pick_file;
use crate::widgets::dialogs::{Modal, PickFile};
use kirin_app::memory::layout::Layout;
use kirin_app::raw_guess::LoadAddressGuess;
use kirin_core::raw_image::{RawImage, Target, Targets};
use zgui::prelude::*;

use super::settings;
use crate::widgets::region_editor::{FileChoice, Options, RegionEditor};

/// Steps of the wizard in the order in which the user passes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Processor,
    Memory,
}

type Import = Rc<dyn Fn(RawImage)>;

/// State of one run of the raw-import wizard. Its steps use it.
#[derive(Copy, Clone)]
pub struct Wizard {
    pub path: StoredValue<PathBuf, LocalStorage>,
    pub length: u64,
    /// If true, the wizard opened because the file has no executable header.
    pub detected: bool,
    /// Processors that the engine offers. They are listed on a worker when the wizard opens.
    pub targets: RwSignal<Targets, LocalStorage>,
    /// If true, the engine is still listing its processors.
    pub loading: RwSignal<bool, LocalStorage>,
    pub search: RwSignal<String, LocalStorage>,
    /// Catalog indices matching the search.
    pub matches: RwSignal<Vec<usize>, LocalStorage>,
    /// Catalog index of the chosen processor, or `None` if none is chosen.
    pub target: RwSignal<Option<usize>, LocalStorage>,
    /// Instruction set of a processor with several sets. Index 0 is Automatic, and each later index
    /// selects one set.
    pub mode: RwSignal<usize, LocalStorage>,
    /// Counter incremented to scroll the catalog to the chosen processor.
    pub reveal: RwSignal<u64, LocalStorage>,
    pub step: RwSignal<Step, LocalStorage>,
    /// Memory map draft.
    pub regions: RegionEditor,
    /// If true, the memory step has already opened the first region of the map for editing.
    prepared: StoredValue<bool, LocalStorage>,
    /// Load address guessed for a processor, keyed by its catalog index. The guess is `None` when
    /// no address clearly stands out.
    pub guess: RwSignal<Option<(usize, Option<LoadAddressGuess>)>, LocalStorage>,
    /// Processor for which a guess is being made.
    guessing: StoredValue<Option<usize>, LocalStorage>,
    /// Other files that regions read, with their lengths.
    ///
    /// Each file is identified by its ID. The project that the import creates embeds it.
    others: RwSignal<Vec<(FileChoice, u64)>, LocalStorage>,
    pub error: RwSignal<Option<String>, LocalStorage>,
    /// Owner of the tasks of the wizard. The tasks outlive the step views that start them.
    owner: StoredValue<Owner, LocalStorage>,
    modal: Modal,
    import: StoredValue<Import, LocalStorage>,
}

impl Wizard {
    /// Creates the wizard for the file at `path` and starts listing its processors.
    pub fn new(
        path: PathBuf,
        length: u64,
        detected: bool,
        modal: Modal,
        import: impl Fn(RawImage) + 'static,
    ) -> Self {
        let name = kirin_app::text::file_name(&path);
        let regions = RegionEditor::new(
            settings::initial_layout(length),
            "ram".into(),
            Some(0),
            Options {
                structure: true,
                spaces: false,
                mmio: true,
            },
        );
        regions.set_files(
            vec![FileChoice {
                id: None,
                name: tr!("form-raw-imported-file", file = name),
                length: Some(length),
            }],
            None,
        );
        let wizard = Self {
            path: StoredValue::new_local(path),
            length,
            detected,
            targets: RwSignal::new_local(Targets::default()),
            loading: RwSignal::new_local(true),
            search: RwSignal::new_local(String::new()),
            matches: RwSignal::new_local(Vec::new()),
            target: RwSignal::new_local(None),
            mode: RwSignal::new_local(0),
            reveal: RwSignal::new_local(0),
            step: RwSignal::new_local(Step::Processor),
            regions,
            prepared: StoredValue::new_local(false),
            guess: RwSignal::new_local(None),
            guessing: StoredValue::new_local(None),
            others: RwSignal::new_local(Vec::new()),
            error: RwSignal::new_local(None),
            owner: StoredValue::new_local(
                Owner::current().expect("the wizard is created in its modal"),
            ),
            modal,
            import: StoredValue::new_local(Rc::new(import)),
        };
        // The memory map is a local draft, so each committed change applies at once.
        regions.on_commit(move |layout: Layout| {
            regions.set_layout(layout);
            regions.finished(Ok(()));
        });
        regions.on_add_file(move || wizard.add_file());
        wizard.list_targets();
        wizard
    }

    /// Lists the processors on a worker and starts with the x86-64 processor chosen.
    fn list_targets(self) {
        self.spawn(async move {
            let result = zgui::reactive::blocking(kirin_app::analysis::open::raw_targets).await;
            if self.loading.try_get_untracked().is_none() {
                return;
            }
            self.loading.set(false);
            match result {
                Ok(targets) => {
                    self.target.set(targets.index("x86:LE:64:default:gcc"));
                    self.targets.set(targets);
                    // The user may have typed while the list loaded.
                    self.searched(&self.search.get_untracked());
                }
                Err(error) => self
                    .error
                    .set(Some(tr!("form-raw-processors-failed", error = error))),
            }
        });
    }

    pub fn name(self) -> String {
        self.path.with_value(|p| kirin_app::text::file_name(p))
    }

    /// Updates the processor search for `query`.
    ///
    /// If the chosen processor is not among the matches, the first match is chosen, and pressing
    /// Enter then chooses it.
    pub fn searched(self, query: &str) {
        let matches = self.targets.with_untracked(|targets| targets.search(query));
        if self
            .target
            .get_untracked()
            .is_none_or(|target| !matches.contains(&target))
            && let Some(&best) = matches.first()
        {
            self.target.set(Some(best));
        }
        self.matches.set(matches);
        self.reveal.update(|n| *n += 1);
    }

    /// Chooses the processor at catalog index `target` and clears any error.
    pub fn choose(self, target: usize) {
        self.target.set(Some(target));
        self.error.set(None);
    }

    /// Returns the chosen processor. Reading it in a view tracks the choice.
    pub fn chosen(self) -> Option<Target> {
        let index = self.target.get()?;
        Some(self.targets.with(|targets| targets.all()[index].clone()))
    }

    /// Returns the chosen processor without tracking it.
    fn chosen_untracked(self) -> Option<Target> {
        let index = self.target.get_untracked()?;
        Some(
            self.targets
                .with_untracked(|targets| targets.all()[index].clone()),
        )
    }

    /// Returns `true` if the chosen processor has named instruction sets.
    pub fn has_modes(self) -> bool {
        self.chosen()
            .is_some_and(|target| !target.instruction_sets.is_empty())
    }

    fn editing(self) -> bool {
        self.regions.editing_untracked()
    }

    pub fn next(self) {
        // Enter in an open region page belongs to that page. The memory map also needs a processor.
        if self.editing() || self.target.get_untracked().is_none() {
            return;
        }
        if self.step.get_untracked() == Step::Memory {
            return self.finish();
        }
        self.step.set(Step::Memory);
        self.error.set(None);
        if !self.prepared.get_value() {
            self.prepared.set_value(true);
            // The page of the first region opens so that the user can type the load address.
            // Pressing Enter places it.
            self.regions.edit_start();
        }
        self.start_guess();
    }

    pub fn back(self) {
        if self.editing() {
            return;
        }
        self.step.set(Step::Processor);
        self.error.set(None);
        self.reveal.update(|n| *n += 1);
    }

    /// Guesses the load address for the chosen processor. Each processor is guessed at most once.
    ///
    /// The guess runs on a worker. If it finds an address, the start of the map moves there. The
    /// move happens only if the same processor is still chosen and the memory map still places the
    /// whole file at zero.
    fn start_guess(self) {
        let Some(target) = self.target.get_untracked() else {
            return;
        };
        if self
            .guess
            .with_untracked(|g| g.is_some_and(|(t, _)| t == target))
            || self.guessing.get_value() == Some(target)
        {
            return;
        }
        self.guessing.set_value(Some(target));
        let path = self.path.get_value();
        let id = self
            .targets
            .with_untracked(|targets| targets.all()[target].id.clone());
        // The step change that starts the guess also unmounts the processor step from which it was
        // started, which would cancel a task spawned under that step.
        self.spawn(async move {
            let found =
                zgui::reactive::blocking(move || kirin_app::raw_guess::load_address(&path, &id))
                    .await;
            if self.guessing.try_get_value().is_none() {
                return;
            }
            self.guessing.set_value(None);
            self.guess.set(Some((target, found)));
            if let Some(found) = found
                && self.target.get_untracked() == Some(target)
                && settings::untouched(&self.regions.layout_untracked())
            {
                self.regions.propose_start(found.address, false);
            }
        });
    }

    /// Runs `future` for as long as the wizard is open.
    fn spawn(self, future: impl Future<Output = ()> + 'static) {
        self.owner
            .with_value(|owner| owner.with(|| spawn_local(future)));
    }

    /// Returns the load address guessed for the chosen processor, or `None` if no address stands
    /// out.
    pub fn current_guess(self) -> Option<LoadAddressGuess> {
        let target = self.target.get()?;
        self.guess
            .with(|g| g.filter(|(t, _)| *t == target).and_then(|(_, found)| found))
    }

    /// Returns `true` if every region of the imported file is where loading at `address` would put
    /// it.
    pub fn placed_at(self, address: u64) -> bool {
        settings::placed_at(&self.regions.layout(), address)
    }

    /// Places the regions of the file at `address`.
    pub fn use_guess(self, address: u64) {
        let layout = settings::placed(&self.regions.layout_untracked(), address);
        self.regions.set_layout(layout);
        self.error.set(None);
    }

    /// Asks for another file that regions can read and identifies it on a worker.
    fn add_file(self) {
        spawn_local(async move {
            let picked = pick_file(PickFile {
                title: tr!("add-file"),
                ..PickFile::default()
            })
            .await;
            let Some(path) = picked.into_iter().next() else {
                return;
            };
            let result = zgui::reactive::blocking(move || {
                kirin_app::project::identify(&path).map(|f| (f.id, f.name, f.size))
            })
            .await;
            if self.others.try_get_untracked().is_none() {
                return;
            }
            match result {
                Ok((id, name, length)) => {
                    if !self
                        .others
                        .with_untracked(|o| o.iter().any(|(f, _)| f.id.as_deref() == Some(&id)))
                    {
                        self.others.update(|o| {
                            o.push((
                                FileChoice {
                                    id: Some(id.clone()),
                                    name,
                                    length: Some(length),
                                },
                                length,
                            ))
                        });
                    }
                    let mut files = vec![self.regions.files()[0].clone()];
                    files.extend(
                        self.others.with_untracked(|o| {
                            o.iter().map(|(f, _)| f.clone()).collect::<Vec<_>>()
                        }),
                    );
                    self.regions.show_error(None);
                    self.regions.set_files(files, Some(id));
                }
                Err(error) => self.regions.show_error(Some(error)),
            }
        });
    }

    /// Validates the settings and imports the raw image, or shows the error in the wizard.
    fn finish(self) {
        let target = self
            .chosen_untracked()
            .expect("the memory step follows a chosen processor");
        let others = self.others.get_untracked();
        let layout = self.regions.layout_untracked();
        let result = self.path.with_value(|path| {
            settings::settings(
                path,
                self.length,
                &target,
                self.mode.get_untracked(),
                Some(&layout),
                &|id| {
                    others
                        .iter()
                        .find(|(file, _)| file.id.as_deref() == Some(id))
                        .map(|(_, length)| *length)
                },
            )
        });
        match result {
            Ok(raw) => {
                let import = self.import.get_value();
                self.modal.close();
                import(raw);
            }
            Err(error) => self.error.set(Some(error)),
        }
    }

    /// Closes the wizard without importing anything.
    pub fn cancel(self) {
        self.modal.close();
    }
}
