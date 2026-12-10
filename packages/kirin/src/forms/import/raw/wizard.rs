//! State of the raw-import wizard, covering the processor and the memory map.

use std::path::PathBuf;
use std::rc::Rc;

use crate::widgets::dialogs::pick_file;
use crate::widgets::dialogs::{Modal, PickFile};
use kirin_app::memory::layout::Layout;
use kirin_core::load_address_guess::LoadAddressGuess;
use kirin_core::raw_image::{RawImage, Target, Targets};
use zgui::prelude::*;

use super::settings;
use crate::widgets::region_editor::{FileChoice, Options, RegionEditor};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Processor,
    Memory,
}

type Import = Rc<dyn Fn(RawImage)>;

#[derive(Copy, Clone)]
pub struct Wizard {
    pub path: StoredValue<PathBuf, LocalStorage>,
    pub length: u64,
    /// Opened because the file has no header, not by choice.
    pub detected: bool,
    /// Processors the engine offers, listed on a worker when the wizard opens.
    pub targets: RwSignal<Targets, LocalStorage>,
    /// If true, the engine is still listing its processors.
    pub loading: RwSignal<bool, LocalStorage>,
    pub search: RwSignal<String, LocalStorage>,
    /// Catalog indices matching the search.
    pub matches: RwSignal<Vec<usize>, LocalStorage>,
    /// Catalog index of the chosen processor, if any.
    pub target: RwSignal<Option<usize>, LocalStorage>,
    /// Instruction set on targets with several: automatic, then each named.
    pub mode: RwSignal<usize, LocalStorage>,
    /// Bumped to scroll the catalog to the chosen processor.
    pub reveal: RwSignal<u64, LocalStorage>,
    pub step: RwSignal<Step, LocalStorage>,
    /// The memory map draft.
    pub regions: RegionEditor,
    /// If true, the memory step was reached, which opens the map's first region.
    prepared: StoredValue<bool, LocalStorage>,
    /// The load address guessed for a processor, keyed by its index in the catalog. It is only set
    /// when one address clearly stands out.
    pub guess: RwSignal<Option<(usize, Option<LoadAddressGuess>)>, LocalStorage>,
    /// The processor a guess is being made for.
    guessing: StoredValue<Option<usize>, LocalStorage>,
    /// Other files that regions read, with their lengths.
    ///
    /// They are registered by identity, and embedded in the project the import creates.
    others: RwSignal<Vec<(FileChoice, u64)>, LocalStorage>,
    pub error: RwSignal<Option<String>, LocalStorage>,
    /// Owner of the wizard, which keeps its tasks alive while the step views come and go.
    owner: StoredValue<Owner, LocalStorage>,
    modal: Modal,
    import: StoredValue<Import, LocalStorage>,
}

impl Wizard {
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
                name: format!("{name} (imported)"),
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
        // A local draft: accept each change at once.
        regions.on_commit(move |layout: Layout| {
            regions.set_layout(layout);
            regions.finished(Ok(()));
        });
        regions.on_add_file(move || wizard.add_file());
        wizard.list_targets();
        wizard
    }

    /// Lists the processors on a worker, and opens the list on the most common choice.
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
                    .set(Some(format!("Could not list the processors: {error}"))),
            }
        });
    }

    pub fn name(self) -> String {
        self.path.with_value(|p| kirin_app::text::file_name(p))
    }

    /// Updates the processor search for `query`.
    ///
    /// Searching selects the best match, so Enter takes it.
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

    pub fn choose(self, target: usize) {
        self.target.set(Some(target));
        self.error.set(None);
    }

    /// Returns the chosen processor, tracking the choice.
    pub fn chosen(self) -> Option<Target> {
        let index = self.target.get()?;
        Some(self.targets.with(|targets| targets.all()[index].clone()))
    }

    fn chosen_untracked(self) -> Option<Target> {
        let index = self.target.get_untracked()?;
        Some(
            self.targets
                .with_untracked(|targets| targets.all()[index].clone()),
        )
    }

    pub fn has_modes(self) -> bool {
        self.chosen()
            .is_some_and(|target| !target.instruction_sets.is_empty())
    }

    fn editing(self) -> bool {
        self.regions.editing_untracked()
    }

    pub fn next(self) {
        // Enter in a region's page belongs to that page, and the memory map needs a processor.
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
            // Typing the load address and Enter places it.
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
    /// The guess runs on a worker. It fills in the start of the map, as long as the map still
    /// places the whole file at zero and the user has not changed the start.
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
        // The step change that starts the guess also unmounts the processor step it was started
        // from, which would cancel a task spawned under that step.
        self.spawn(async move {
            let found = zgui::reactive::blocking(move || {
                use std::io::Read;
                let mut bytes = Vec::new();
                std::fs::File::open(&path)
                    .ok()?
                    .take(kirin_core::load_address_guess::READ_LIMIT as u64)
                    .read_to_end(&mut bytes)
                    .ok()?;
                kirin_core::load_address_guess::guess(&bytes, &id)
            })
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

    /// Returns the guessed load address for the chosen processor.
    pub fn current_guess(self) -> Option<LoadAddressGuess> {
        let target = self.target.get()?;
        self.guess
            .with(|g| g.filter(|(t, _)| *t == target).and_then(|(_, found)| found))
    }

    /// Returns true if every region of the imported file is where loading at `address` would put
    /// it.
    pub fn placed_at(self, address: u64) -> bool {
        settings::placed_at(&self.regions.layout(), address)
    }

    /// Loads the file at `address`.
    pub fn use_guess(self, address: u64) {
        let layout = settings::placed(&self.regions.layout_untracked(), address);
        self.regions.set_layout(layout);
        self.error.set(None);
    }

    /// Asks for another file for regions to read, hashing it on a worker.
    fn add_file(self) {
        spawn_local(async move {
            let picked = pick_file(PickFile {
                title: "Add file".into(),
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

    pub fn cancel(self) {
        self.modal.close();
    }
}
