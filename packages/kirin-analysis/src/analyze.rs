//! Opening a program: the file as its loader reads it (`load`), then, when
//! analysis is asked for, the engine's function inventory and a first
//! listing decoded along the entry's flow. Background decoding goes on from
//! there (`decode`).
use crate::{
    Cancellation, Error, Kuna, Result,
    decode::{self, constprop, decode_listing, flow},
    engine::{input, process, wire},
    load::{container, load_object, raw_image, relocatable, unwind},
    source,
};
use kirin_model::program::{Function, Program};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    time::Duration,
};

pub struct Analysis {
    pub program: Program,
    pub input: PathBuf,
    pub entry: u64,
    pub engine_version: String,
    pub notes: Vec<String>,
}
impl Kuna {
    pub fn analyze(&self, input: &Path, cancel: &Cancellation) -> Result<Analysis> {
        self.analyze_impl(input, cancel, false, None, None, Some(&Default::default()))
    }
    /// The program at `input` (or its archive member `member`) as the loader
    /// reads it, without discovery: bytes, regions, loader symbols as
    /// labels, a relocatable object's relocated bytes. Analysis comes later,
    /// with the options the user chooses.
    pub fn load(
        &self,
        input: &Path,
        member: Option<&str>,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        self.analyze_impl(input, cancel, true, None, member, None)
    }
    /// First useful listing of the program at `input` (or its archive member
    /// `member`), analyzed with `options`.
    pub fn analyze_with(
        &self,
        input: &Path,
        member: Option<&str>,
        options: &kirin_model::analysis::AnalysisOptions,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        self.analyze_impl(input, cancel, true, None, member, Some(options))
    }
    /// First useful listing of one member of the static library `archive`,
    /// named by its selector (`name` or `name#K`).
    pub fn analyze_member(
        &self,
        archive: &Path,
        selector: &str,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        self.analyze_impl(
            archive,
            cancel,
            true,
            None,
            Some(selector),
            Some(&Default::default()),
        )
    }
    /// First useful listing: decode the entry seed, then let the application
    /// schedule the remaining known functions in the background.
    pub fn analyze_initial(&self, input: &Path, cancel: &Cancellation) -> Result<Analysis> {
        self.analyze_impl(input, cancel, true, None, None, Some(&Default::default()))
    }
    /// A raw image ready for analysis: loaded, with its entry as a function
    /// for background decoding to grow from. Kirin's own analysis (strings,
    /// data inference) follows in `kirin-application`.
    pub fn analyze_raw(
        &self,
        input: &Path,
        raw: &kirin_model::raw_image::RawImage,
        options: &kirin_model::analysis::AnalysisOptions,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        let mut analysis = self.load_raw(input, raw, cancel)?;
        raw_image::add_entry(&mut analysis.program, raw, options.entry);
        if let Some(entry) = options.entry {
            analysis.entry = entry;
        }
        analysis.program.analysis = Some(options.clone());
        Ok(analysis)
    }
    /// A raw image only loaded: its regions and bytes, nothing classified.
    pub fn load_raw(
        &self,
        input: &Path,
        raw: &kirin_model::raw_image::RawImage,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        self.analyze_impl(input, cancel, true, Some(raw), None, None)
    }
    fn analyze_impl(
        &self,
        input: &Path,
        cancel: &Cancellation,
        initial: bool,
        raw: Option<&kirin_model::raw_image::RawImage>,
        member: Option<&str>,
        options: Option<&kirin_model::analysis::AnalysisOptions>,
    ) -> Result<Analysis> {
        let input = input.canonicalize()?;
        let engine_version = self.version(cancel)?;
        let source = source::open(&input, cancel)?;
        let (mut program, entry, mut layout) = match raw {
            Some(raw) => {
                // A raw image runs no engine discovery or decoding when it
                // opens: analysis grows in the background from its entry, if
                // it has one, and from where the user disassembles.
                let (program, entry) =
                    raw_image::inspect(&input, &source.bytes, &source.identity, raw)?;
                program
                    .listing()
                    .map_err(|error| Error::Protocol(error.into()))?;
                return Ok(Analysis {
                    program,
                    input,
                    entry,
                    engine_version,
                    notes: vec![],
                });
            }
            None => {
                let mut loaded = load_object(&input, &source, member)?;
                let macho = matches!(
                    object::FileKind::parse(&*source.bytes),
                    Ok(object::FileKind::MachO32 | object::FileKind::MachO64)
                );
                match self.demangle_names(&mut loaded.0, macho, cancel) {
                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                    Err(error) => loaded
                        .0
                        .linkage
                        .notes
                        .push(format!("Names could not be demangled: {error}")),
                    Ok(()) => {}
                }
                loaded
            }
        };
        let Some(options) = options else {
            return self.loaded(
                input,
                source,
                program,
                entry,
                layout,
                engine_version,
                cancel,
            );
        };
        let engine = input::for_program(&input, &program, cancel)?;
        // Discovery walks on parallel lanes inside the engine, with the
        // serial inventory byte for byte: typst (30 MB of Rust) 7.5 s to
        // 3.1 s; where the engine declines (Go's pclntab, most ELFs it
        // reads from metadata) it costs ~0.1 s. Lanes take memory; an
        // automatic run the watchdog stops goes again on one.
        let lanes = match options.lanes {
            kirin_model::analysis::Lanes::Automatic => None,
            kirin_model::analysis::Lanes::Fixed(count) => Some(count.max(1).to_string()),
        };
        let jobs = lanes.as_deref().unwrap_or("auto");
        let inventory = |jobs: &str| {
            self.query::<wire::Inventory>(
                &[
                    OsStr::new("functions"),
                    engine.path.as_os_str(),
                    OsStr::new("--json"),
                    OsStr::new("--jobs"),
                    OsStr::new(jobs),
                ]
                .into_iter()
                .chain(engine.args())
                .collect::<Vec<_>>(),
                cancel,
            )
        };
        let inventory = match inventory(jobs) {
            Err(Error::Memory { .. }) if lanes.is_none() => inventory("1"),
            result => result,
        };
        let mut notes = Vec::new();
        // Nothing names a function: hand-written code without function
        // symbols (an assembly file's labels are untyped). The program still
        // opens with its symbols as plain labels and no functions, and only
        // the first label of each code section is decoded (below): a later
        // label may name data as well as code.
        let mut unknown = false;
        let inventory = match inventory {
            Ok(inventory) => inventory,
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(error) if error.to_string().contains("no functions discovered") => {
                unknown = true;
                // The engine lists an ELF object's externals as functions;
                // without a list it places them as it does a COFF object's.
                if let Some(layout) = &mut layout {
                    layout.unlisted_externals = true;
                }
                wire::Inventory {
                    error: None,
                    functions: vec![],
                }
            }
            Err(error) => return Err(error),
        };
        if let Some(layout) = &layout {
            let functions: Vec<_> = inventory
                .functions
                .iter()
                .map(|f| (f.name.clone(), f.address, f.object_location))
                .collect();
            relocatable::reconcile(
                layout,
                program.architecture == "Arm",
                &functions,
                &mut program.linkage,
            )?;
            self.relocate(&input, &mut program, layout, cancel)?;
            relocatable::add_externals(&mut program);
            program.relocatable = true;
        }
        if let Some(error) = inventory.error {
            if raw.is_some() {
                notes.push(format!("Function discovery unavailable: {error}"));
            } else {
                return Err(Error::Engine(error));
            }
        }
        if !program.overlays.is_empty() {
            notes.push(format!("{} alternative ELF mappings preserved in overlay address spaces; automatic analysis uses the primary load mapping", program.overlays.len()));
        }
        let mut flows = std::collections::BTreeMap::new();
        for function in inventory.functions {
            if program
                .regions
                .iter()
                .any(|r| r.executable && r.contains(function.address))
            {
                let end = function
                    .address
                    .checked_add(function.size)
                    .ok_or_else(|| Error::Protocol("Function address overflow".into()))?
                    .min(
                        program
                            .mapped_end(function.address, true)
                            .expect("validated region"),
                    );
                if end > function.address {
                    let name_source = crate::signatures::engine_name_source(
                        &program.labels,
                        function.address,
                        &function.name,
                    );
                    program.functions.push(Function {
                        name: function.name,
                        start: function.address,
                        end,
                        blocks: vec![],
                        isa: None,
                        noreturn: false,
                        name_source,
                    });
                }
            }
        }
        if layout.is_none() {
            unwind::join_fragments(&mut program, &unwind::extents(&source.bytes));
        }
        program.analysis = Some(options.clone());
        // The first listing follows the entry function's flow, as background
        // decoding of the other known functions will.
        let entry_function = program
            .functions
            .iter()
            .find(|f| f.start == entry)
            .map(|f| f.start..f.end.min(f.start.saturating_add(4096)));
        let followed = match entry_function.filter(|_| initial) {
            Some(range) => {
                program.functions.sort_by_key(|f| f.start);
                match self.decode_range_mut(
                    &input,
                    &mut program,
                    range,
                    cancel,
                    false,
                    decode::Decoding::Functions,
                ) {
                    Ok(more) => notes.extend(more.notes),
                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                    Err(error) => notes.push(format!("Entry decoding unavailable: {error}")),
                }
                true
            }
            None => false,
        };
        // A code section starts with code: decode along the flow from its
        // first label, as a seed does, into no function. Calls name
        // functions in the background; later labels decode only if reached.
        if unknown {
            let starts: Vec<_> = program
                .regions
                .iter()
                .filter(|region| region.executable)
                .filter_map(|region| {
                    let end = region.end()?;
                    let (start, _) = program.labels.range(region.start..end).next()?;
                    Some(*start..end.min(start.saturating_add(64 * 1024)))
                })
                .collect();
            for range in starts {
                match self.decode_range_mut(
                    &input,
                    &mut program,
                    range,
                    cancel,
                    false,
                    decode::Decoding::Seed,
                ) {
                    Ok(more) => notes.extend(more.notes),
                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                    Err(error) => notes.push(format!("Label decoding unavailable: {error}")),
                }
            }
        }
        for region in program
            .regions
            .iter()
            .filter(|r| r.executable && !followed && !unknown)
        {
            // This is an explicit initial-analysis budget; remaining bytes stay mapped and undecoded.
            let start = if initial {
                if region.contains(entry) {
                    entry
                } else {
                    continue;
                }
            } else {
                region.start
            };
            let count = if initial {
                program
                    .functions
                    .iter()
                    .find(|f| f.start <= entry && entry < f.end)
                    .map_or(256, |f| f.end - entry)
                    .min(4096)
                    .min(region.end().unwrap() - start)
            } else {
                region.length.min(64 * 1024)
            };
            if !initial && count < region.length {
                notes.push(format!(
                    "Startup decoding is limited to the first 64 KiB of {}; additional known functions decode in the background",
                    region.name
                ));
            }
            let range = format!("0x{:x}-0x{:x}", start, start + count);
            let limit = count.to_string();
            let output = process::run_output(
                &self.executable,
                &[
                    OsStr::new("raw-pcode"),
                    engine.path.as_os_str(),
                    OsStr::new(&range),
                    OsStr::new("--count"),
                    OsStr::new(&limit),
                    OsStr::new("--bytes"),
                    OsStr::new(&limit),
                    OsStr::new("--json"),
                ]
                .into_iter()
                .chain(engine.args())
                .chain(
                    crate::decode::isa::decode_mode(&program)
                        .iter()
                        .map(|arg| arg.as_os_str()),
                )
                .collect::<Vec<_>>(),
                cancel,
                Duration::from_secs(120),
            )?;
            let listing = decode_listing(output)?;
            if let Some(error) = &listing.error {
                notes.push(format!(
                    "Decoding stopped at 0x{:x}: {}; remaining bytes are undecoded",
                    error.address, error.message
                ));
            }
            if listing.truncated {
                notes.push(format!(
                    "Kuna returned a partial listing for {}",
                    region.name
                ));
            }
            notes.extend(listing.notes);
            let mut propagator = constprop::Propagator::new(program.layout.big_endian);
            let mut decoded = Vec::with_capacity(listing.instructions.len());
            let memory = decode::memory_reader(&program);
            for instruction in listing.instructions {
                let resolved = propagator.step(&instruction, &memory);
                let formed = propagator.formed().to_vec();
                let (mut instruction, mut flow) = decode::convert(
                    instruction,
                    &program.architecture,
                    region.start..region.end().expect("validated region"),
                )?;
                decode::resolve_computed(&program, &mut instruction, &mut flow, resolved);
                decode::add_formed(&program, &mut instruction, &formed);
                decoded.push((instruction, flow));
            }
            drop(memory);
            for (instruction, flow) in self.unbundle(&engine, &program, None, decoded, cancel)? {
                flows.insert(instruction.address, flow);
                program.instructions.push(instruction);
            }
        }
        if !initial && raw.is_none() {
            match self.query::<wire::Strings>(
                &[
                    OsStr::new("strings"),
                    engine.path.as_os_str(),
                    OsStr::new("--encoding"),
                    OsStr::new("all"),
                    OsStr::new("--no-xrefs"),
                    OsStr::new("--json"),
                ]
                .into_iter()
                .chain(engine.args())
                .collect::<Vec<_>>(),
                cancel,
            ) {
                Ok(strings) => container::add_strings(&mut program, strings.strings)?,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => notes.push(format!("Strings unavailable: {error}")),
            }
        }
        if !followed {
            flow::blocks(&mut program, &flows, &Default::default());
        }
        program.instructions.sort_by_key(|i| i.address);
        program.functions.sort_by_key(|f| f.start);
        // Labels add names only where no function has one, inside mapped
        // memory.
        let functions = &program.functions;
        let regions = &program.regions;
        program.labels.retain(|address, _| {
            functions
                .binary_search_by_key(address, |f| f.start)
                .is_err()
                && regions.iter().any(|r| r.contains(*address))
        });
        program
            .listing()
            .map_err(|error| Error::Protocol(error.into()))?;
        if source::Stamp::read(&input)? != source.stamp {
            return Err(Error::Engine(
                "Input changed during analysis; reopen it to analyze a consistent image".into(),
            ));
        }
        Ok(Analysis {
            program,
            input,
            entry,
            engine_version,
            notes,
        })
    }
    /// A program as loaded, before analysis: a relocatable object's bytes
    /// are already the engine's relocated ones, its labels all of the
    /// loader's symbols in mapped memory.
    #[allow(clippy::too_many_arguments)]
    fn loaded(
        &self,
        input: PathBuf,
        source: source::Source,
        mut program: Program,
        entry: u64,
        layout: Option<relocatable::Layout>,
        engine_version: String,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        let mut notes = Vec::new();
        if let Some(layout) = &layout {
            self.relocate(&input, &mut program, layout, cancel)?;
            program.relocatable = true;
        }
        if !program.overlays.is_empty() {
            notes.push(format!("{} alternative ELF mappings preserved in overlay address spaces; automatic analysis uses the primary load mapping", program.overlays.len()));
        }
        let regions = &program.regions;
        program
            .labels
            .retain(|address, _| regions.iter().any(|r| r.contains(*address)));
        program
            .listing()
            .map_err(|error| Error::Protocol(error.into()))?;
        if source::Stamp::read(&input)? != source.stamp {
            return Err(Error::Engine(
                "Input changed while it was loaded; import it again".into(),
            ));
        }
        Ok(Analysis {
            program,
            input,
            entry,
            engine_version,
            notes,
        })
    }
}
