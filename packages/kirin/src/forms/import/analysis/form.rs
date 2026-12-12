//! Analysis options state.
//!
//! The Analysis options dialog keeps its state here and runs the actions of its buttons.

use std::path::PathBuf;

use crate::state::App;
use crate::widgets::dialogs::pick_file;
use crate::widgets::dialogs::{Modal, PickFile};
use kirin_app::types::debug::{self, Available, DebugFile};
use kirin_core::analysis::{AnalysisOptions, Lanes, SignatureKind};
use zgui::prelude::*;

use crate::analysis::runs::{Choice, Target};

/// Kind of separate debug file that the dialog can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Separate {
    Pdb,
    Dwarf,
}

/// State of an Analysis options dialog. Its methods run the actions behind the buttons.
#[derive(Copy, Clone)]
pub struct Form {
    /// Options that the dialog edits. Their `signatures` are the signature files of the program
    /// itself, not those of the signature folder.
    pub options: RwSignal<AnalysisOptions, LocalStorage>,
    /// Options with which the program was analyzed, or `None` if it has not been analyzed.
    ///
    /// Apply changes how functions are named from now on without analyzing again.
    pub current: StoredValue<Option<AnalysisOptions>, LocalStorage>,
    /// Files of the signature folder. It is `None` until the folder is read.
    pub folder_files: RwSignal<Option<Vec<PathBuf>>, LocalStorage>,
    /// Custom lane count as typed.
    pub count: RwSignal<String, LocalStorage>,
    /// Entry point of a raw image, typed in hexadecimal. Empty text means no entry point.
    ///
    /// It is `None` for programs that are not a single raw image.
    pub entry: Option<RwSignal<String, LocalStorage>>,
    /// Programs that the dialog analyzes.
    pub targets: StoredValue<Vec<Target>, LocalStorage>,
    /// Error shown in the dialog. A failed check or action sets it.
    pub error: RwSignal<Option<String>, LocalStorage>,
    /// Debug information that the programs offer. It is `None` until it is read.
    pub debug: RwSignal<Option<Available>, LocalStorage>,
    /// If true, the user chose a debug file in this dialog. Apply is then unavailable, because only
    /// analyzing reads the file.
    pub chose_file: RwSignal<bool, LocalStorage>,
    /// Modal that shows the dialog. The buttons close it.
    pub modal: Modal,
}

impl Form {
    pub fn new(
        targets: Vec<Target>,
        start: AnalysisOptions,
        current: Option<AnalysisOptions>,
        modal: Modal,
    ) -> Self {
        // A raw image has no loader entry, so the user chooses where analysis starts.
        let entry = match targets.as_slice() {
            [one] if one.program.raw_image.is_some() => Some(RwSignal::new_local(
                start
                    .entry
                    .map(|entry| format!("{entry:x}"))
                    .unwrap_or_default(),
            )),
            _ => None,
        };
        let lanes = match start.lanes {
            Lanes::Automatic => 2,
            Lanes::Fixed(count) => count,
        };
        let form = Self {
            options: RwSignal::new_local(start),
            current: StoredValue::new_local(current),
            folder_files: RwSignal::new_local(None),
            count: RwSignal::new_local(lanes.to_string()),
            entry,
            targets: StoredValue::new_local(targets),
            error: RwSignal::new_local(None),
            debug: RwSignal::new_local(None),
            chose_file: RwSignal::new_local(false),
            modal,
        };
        form.scan();
        form.detect();
        form
    }

    pub fn analyzed(self) -> bool {
        self.current.with_value(Option::is_some)
    }

    pub fn single(self) -> bool {
        self.targets.with_value(|t| t.len() == 1)
    }

    /// Returns `true` if engine discovery runs, which never happens on raw images.
    pub fn discovery(self) -> bool {
        !self
            .targets
            .with_value(|t| t.iter().all(|target| target.program.raw_image.is_some()))
    }

    /// Reads the debug information that the programs offer.
    ///
    /// With several programs (e.g. the members of an archive), no PDB is offered, and only
    /// DWARF is reported.
    fn detect(self) {
        let targets: Vec<_> = self.targets.with_value(|t| {
            t.iter()
                .map(|t| (t.program.clone(), t.source.clone()))
                .collect()
        });
        spawn_local(async move {
            let found = zgui::reactive::blocking(move || {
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
            })
            .await;
            if self.debug.try_get_untracked().is_some() {
                self.debug.set(Some(found));
            }
        });
    }

    /// Reads the signature folder.
    ///
    /// The dialog calls this again when its window gets focus so that files added in the meantime
    /// are counted.
    pub fn scan(self) {
        spawn_local(async move {
            let files = zgui::reactive::blocking(|| {
                use kirin_app::preferences::{signature_files, signature_folder};
                signature_files(&signature_folder())
            })
            .await;
            if self.folder_files.try_get_untracked().is_some() {
                self.folder_files.set(Some(files));
            }
        });
    }

    /// Asks the user for the separate debug file of `kind` that the program refers to and checks
    /// that it matches.
    pub fn choose_debug_file(self, kind: Separate) {
        let Some(source) = self.targets.with_value(|t| match t.as_slice() {
            [one] => Some(one.source.clone()),
            _ => None,
        }) else {
            return;
        };
        spawn_local(async move {
            let title = match kind {
                Separate::Pdb => "Choose PDB",
                Separate::Dwarf => "Choose debug file",
            };
            let picked = pick_file(PickFile {
                title: title.into(),
                ..PickFile::default()
            })
            .await;
            let Some(path) = picked.into_iter().next() else {
                return;
            };
            let checked = path.clone();
            let result = zgui::reactive::blocking(move || match kind {
                Separate::Pdb => debug::choose_pdb(&source, &checked),
                Separate::Dwarf => debug::choose_debug_file(&source, &checked),
            })
            .await;
            if self.error.try_get_untracked().is_none() {
                return;
            }
            match result {
                Ok(()) => {
                    self.debug.update(|debug| {
                        if let Some(debug) = debug {
                            let slot = match kind {
                                Separate::Pdb => &mut debug.pdb,
                                Separate::Dwarf => &mut debug.dwarf_file,
                            };
                            *slot = Some(DebugFile::Found(path));
                        }
                    });
                    self.options.update(|options| match kind {
                        Separate::Pdb => options.pdb = true,
                        Separate::Dwarf => options.dwarf = true,
                    });
                    self.chose_file.set(true);
                    self.error.set(None);
                }
                Err(error) => self.error.set(Some(error)),
            }
        });
    }

    /// Asks for the CMSIS-SVD file of the device and checks that it can be read.
    ///
    /// The project embeds it when the options are applied or used for analysis.
    pub fn choose_svd(self) {
        spawn_local(async move {
            let picked = pick_file(PickFile {
                title: "Choose SVD file".into(),
                ..PickFile::default()
            })
            .await;
            let Some(path) = picked.into_iter().next() else {
                return;
            };
            let result = zgui::reactive::blocking(move || {
                let file = kirin_app::project::identify(&path)?;
                kirin_app::analysis::peripherals::check(&file.id)?;
                Ok::<_, String>(file)
            })
            .await;
            if self.error.try_get_untracked().is_none() {
                return;
            }
            match result {
                Ok(file) => {
                    self.options.update(|options| options.svd = Some(file.id));
                    self.error.set(None);
                }
                Err(error) => self.error.set(Some(error)),
            }
        });
    }

    /// Asks for the signature files of this program itself.
    pub fn add_files(self) {
        spawn_local(async move {
            let paths = pick_file(PickFile {
                title: "Add signature files".into(),
                multiple: true,
                ..PickFile::default()
            })
            .await;
            if paths.is_empty() || self.error.try_get_untracked().is_none() {
                return;
            }
            let mut refused = Vec::new();
            self.options.update(|options| {
                for path in paths {
                    if SignatureKind::of(&path).is_none() {
                        refused.push(kirin_app::text::file_name(&path));
                    } else if !options.signatures.contains(&path) {
                        options.signatures.push(path);
                    }
                }
            });
            self.error.set(refused_files(&refused));
        });
    }

    /// Returns the options that the user chose after checking the lane count and entry point.
    pub fn choice(self) -> Result<Choice, String> {
        let mut options = self.options.get_untracked();
        if let Lanes::Fixed(_) = options.lanes {
            options.lanes = Lanes::Fixed(lanes(&self.count.get_untracked())?);
        }
        options.entry = self.entry_untracked()?;
        Ok(Choice {
            options,
            scan_folder: true,
        })
    }

    fn entry_untracked(self) -> Result<Option<u64>, String> {
        let Some(input) = self.entry else {
            return Ok(None);
        };
        self.check_entry(&input.get_untracked())
    }

    /// Returns the typed entry point after checking it against the memory map of the raw image.
    pub fn entry(self) -> Result<Option<u64>, String> {
        let Some(input) = self.entry else {
            return Ok(None);
        };
        self.check_entry(&input.get())
    }

    fn check_entry(self, text: &str) -> Result<Option<u64>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let entry = kirin_app::text::parse_hex(text)
            .ok_or_else(|| "Enter the entry point in hexadecimal.".to_owned())?;
        self.targets.with_value(|targets| {
            if let [target] = targets.as_slice()
                && let Some(raw) = &target.program.raw_image
            {
                raw.validate_entry(entry)
                    .map_err(|error| format!("{error}."))?;
            }
            Ok(Some(entry))
        })
    }

    /// Returns `true` if the entry point differs from the one with which the program was analyzed.
    pub fn entry_changed(self) -> bool {
        let entry = self.entry();
        self.current
            .with_value(|current| current.as_ref().is_some_and(|c| entry != Ok(c.entry)))
    }

    /// Returns `true` if Apply can use these options.
    ///
    /// Debug information and the entry point are read only during analysis, so a change to them
    /// needs Reanalyze.
    pub fn applicable(self) -> bool {
        let (dwarf, pdb) = self.options.with(|o| (o.dwarf, o.pdb));
        self.applies(dwarf, pdb, self.entry(), self.chose_file.get())
    }

    fn applicable_untracked(self) -> bool {
        let (dwarf, pdb) = self.options.with_untracked(|o| (o.dwarf, o.pdb));
        let entry = self.entry_untracked();
        self.applies(dwarf, pdb, entry, self.chose_file.get_untracked())
    }

    fn applies(
        self,
        dwarf: bool,
        pdb: bool,
        entry: Result<Option<u64>, String>,
        chose: bool,
    ) -> bool {
        !chose
            && self.current.with_value(|current| {
                current.as_ref().is_some_and(|current| {
                    current.dwarf == dwarf
                        && current.pdb == pdb
                        && entry.as_ref().is_ok_and(|entry| *entry == current.entry)
                })
            })
    }

    /// Applies the signature and lane options to the analyzed program.
    pub fn apply(self) {
        if !self.applicable_untracked() {
            return;
        }
        match self.choice() {
            Ok(choice) => {
                let targets = self.targets.get_value();
                self.modal.close();
                crate::analysis::runs::apply(targets, choice);
            }
            Err(error) => self.error.set(Some(error)),
        }
    }

    /// Starts the analysis.
    pub fn analyze(self) {
        let choice = match self.choice() {
            Ok(choice) => choice,
            Err(error) => {
                self.error.set(Some(error));
                return;
            }
        };
        // The choices become the defaults for the next dialog. The files, entry point, and SVD file
        // of this program itself are not kept.
        let defaults = AnalysisOptions {
            signatures: Vec::new(),
            entry: None,
            svd: None,
            ..choice.options.clone()
        };
        App::get()
            .prefs
            .edit(move |preferences| preferences.analysis = defaults);
        let targets = self.targets.get_value();
        self.modal.close();
        crate::analysis::runs::start(targets, choice);
    }

    /// Confirms the dialog. Applies the options to an analyzed program and analyzes any other
    /// program.
    ///
    /// Enter calls this.
    pub fn confirm(self) {
        if self.analyzed() {
            self.apply();
        } else {
            self.analyze();
        }
    }
}

/// Returns the lane count written in `text`.
///
/// # Errors
///
/// Returns an error unless `text` is a whole number from 1 to 256.
pub fn lanes(text: &str) -> Result<usize, String> {
    text.trim()
        .parse()
        .ok()
        .filter(|count| (1..=256).contains(count))
        .ok_or_else(|| "Discovery lanes must be a whole number from 1 to 256.".to_owned())
}

/// Returns a note that lists the files that were not signature files, or `None` if there are none.
pub fn refused_files(refused: &[String]) -> Option<String> {
    (!refused.is_empty()).then(|| {
        format!(
            "{} not a signature file (FLIRT .sig or Function ID .fid).",
            match refused {
                [one] => format!("{one} is"),
                many => format!("{} are", many.join(", ")),
            }
        )
    })
}

/// Returns a one-line summary of the signature files in `place`.
///
/// `files` is `None` while the folder is still being read.
pub fn folder_summary(files: Option<&[PathBuf]>, place: &str) -> String {
    match files {
        None => format!("Reading {place}…"),
        Some([]) => format!("No .sig or .fid files in {place} yet."),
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
            .map(|(n, one, many)| kirin_app::text::count(n, one, many))
            .collect();
            format!("{} in {place}", kinds.join(" and "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanes_are_counted_from_one_to_256() {
        assert_eq!(lanes(" 8 "), Ok(8));
        assert!(lanes("0").is_err());
        assert!(lanes("257").is_err());
        assert_eq!(
            lanes("x").unwrap_err(),
            "Discovery lanes must be a whole number from 1 to 256."
        );
    }

    #[test]
    fn the_folder_reads_as_a_sentence() {
        let place = "~/.local/share/kirin/signatures";
        assert_eq!(folder_summary(None, place), format!("Reading {place}…"));
        assert_eq!(
            folder_summary(Some(&[]), place),
            format!("No .sig or .fid files in {place} yet.")
        );
        let files = [
            PathBuf::from("a.sig"),
            PathBuf::from("b.fid"),
            PathBuf::from("c.fid"),
        ];
        assert_eq!(
            folder_summary(Some(&files), place),
            format!("1 FLIRT signature and 2 Function ID databases in {place}")
        );
    }

    #[test]
    fn refused_files_are_named() {
        assert_eq!(refused_files(&[]), None);
        assert_eq!(
            refused_files(&["a.txt".into()]).unwrap(),
            "a.txt is not a signature file (FLIRT .sig or Function ID .fid)."
        );
        assert_eq!(
            refused_files(&["a".into(), "b".into()]).unwrap(),
            "a, b are not a signature file (FLIRT .sig or Function ID .fid)."
        );
    }
}
