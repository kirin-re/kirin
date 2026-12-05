//! Turns a file into a `Program`: container loading, flow analysis and
//! decompilation, through Kuna, Kirin's headless analysis engine.
//!
//! Kuna runs out-of-process for cancellation and crash isolation (not sandboxing);
//! its CLI and server wire protocols are private to this crate.
pub mod archive;
mod decode;
pub mod paths;
pub use decode::{DecodeSession, free_seeds};
mod constprop;
mod container;
mod data_evidence;
mod decompiler;
mod flow;
pub mod identifier;
pub mod identify;
mod image;
pub mod isa;
mod linkage;
mod process;
mod raw_image;
mod relocatable;
mod segment_memory;
pub mod server;
pub mod signature_export;
pub mod source;
mod unwind;
mod wire;
use kirin_model::program::{Function, Program};
pub use process::{
    Cancellation, EngineCount, MINIMUM_LIMIT, Memory, MemoryPolicy, automatic_limit,
    background_parallelism, engine_ceiling, memory_now, set_engine_count, set_memory_policy,
};
use std::{
    ffi::OsStr,
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

pub const TESTED_VERSION: &str = "1.1011-kirin.15";
#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Protocol(String),
    Engine(String),
    Unsupported(String),
    /// The engine reached its memory cap; `limit` is in bytes.
    Memory {
        limit: u64,
    },
    Cancelled,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Protocol(error) | Self::Engine(error) | Self::Unsupported(error) => {
                f.write_str(error)
            }
            Self::Cancelled => f.write_str("Analysis cancelled"),
            Self::Memory { limit } => write!(
                f,
                "Analysis needs more than the {:.1} GiB of memory available to it. \
                 Close other applications and try again.",
                *limit as f64 / (1u64 << 30) as f64
            ),
        }
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::Protocol(format!("Invalid Kuna response: {error}"))
    }
}
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Clone)]
pub struct Kuna {
    executable: PathBuf,
}
pub struct Analysis {
    pub program: Program,
    pub input: PathBuf,
    pub entry: u64,
    pub engine_version: String,
    pub notes: Vec<String>,
}
impl Kuna {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
        }
    }
    pub fn discover() -> Self {
        if let Some(path) = std::env::var_os("KIRIN_KUNA") {
            return Self::new(path);
        }
        if let Ok(path) = std::env::current_exe() {
            let sibling = path.with_file_name(if cfg!(windows) { "kuna.exe" } else { "kuna" });
            if sibling.is_file() {
                return Self::new(sibling);
            }
        }
        Self::new("kuna")
    }
    /// The engine's version, checked against the one this adapter was
    /// tested with. Remembered per executable while its size and
    /// modification time stay the same: every decompile checks it, and
    /// asking starts a process.
    pub fn version(&self, cancel: &Cancellation) -> Result<String> {
        type Known = std::collections::HashMap<PathBuf, (u64, std::time::SystemTime, String)>;
        static KNOWN: std::sync::Mutex<Option<Known>> = std::sync::Mutex::new(None);
        // A bare name is the one on the search path, as the process starts it.
        let file = if self.executable.components().count() == 1 {
            std::env::var_os("PATH")
                .and_then(|paths| {
                    std::env::split_paths(&paths)
                        .map(|directory| directory.join(&self.executable))
                        .find(|candidate| candidate.is_file())
                })
                .unwrap_or_else(|| self.executable.clone())
        } else {
            self.executable.clone()
        };
        let stamp = std::fs::metadata(&file)
            .ok()
            .and_then(|metadata| Some((metadata.len(), metadata.modified().ok()?)));
        if let Some((length, modified)) = stamp
            && let Some((known_length, known_modified, version)) = KNOWN
                .lock()
                .unwrap()
                .get_or_insert_default()
                .get(&self.executable)
            && (*known_length, *known_modified) == (length, modified)
        {
            return Ok(version.clone());
        }
        let version = self.ask_version(cancel)?;
        if let Some((length, modified)) = stamp {
            KNOWN
                .lock()
                .unwrap()
                .get_or_insert_default()
                .insert(self.executable.clone(), (length, modified, version.clone()));
        }
        Ok(version)
    }

    fn ask_version(&self, cancel: &Cancellation) -> Result<String> {
        let bytes = process::run(
            &self.executable,
            &[OsStr::new("--version")],
            cancel,
            Duration::from_secs(10),
        )?;
        let version = String::from_utf8_lossy(&bytes)
            .trim()
            .strip_prefix("kuna ")
            .ok_or_else(|| Error::Protocol("Executable did not identify itself as Kuna".into()))?
            .to_owned();
        if version != TESTED_VERSION {
            return Err(Error::Unsupported(format!(
                "Kuna {version} is not supported by this adapter; expected {TESTED_VERSION}"
            )));
        }
        Ok(version)
    }
    fn query<T: serde::de::DeserializeOwned>(
        &self,
        args: &[&OsStr],
        cancel: &Cancellation,
    ) -> Result<T> {
        Ok(serde_json::from_slice(&process::run(
            &self.executable,
            args,
            cancel,
            Duration::from_secs(120),
        )?)?)
    }
    /// Gives the loader's names in `program` (import and export names,
    /// labels) the spelling the engine gives function names (`kuna
    /// demangle`), since the container's are the linker's:
    /// `__ZNSt3__14coutE` reads `std::__1::cout`. Mach-O prefixes every
    /// symbol with `_`, which the engine drops from the names it does not
    /// demangle too (`_printf` is `printf`). Imports and exports keep their
    /// link names and gain `demangled`; labels are only shown, so they are
    /// replaced. One engine run for all of them; it loads no program.
    fn demangle_names(
        &self,
        program: &mut Program,
        macho: bool,
        cancel: &Cancellation,
    ) -> Result<()> {
        // One name per line: a name holding a line break is not sent.
        let sendable = |name: &str| !name.is_empty() && !name.contains(['\n', '\r']);
        let linkage = &program.linkage;
        let names: Vec<&str> = linkage
            .imports
            .iter()
            .map(|import| import.name.as_str())
            .chain(linkage.exports.iter().map(|export| export.name.as_str()))
            .chain(program.labels.values().map(String::as_str))
            .filter(|name| sendable(name))
            .collect();
        if names.is_empty() {
            return Ok(());
        }
        let mut input = names.join("\n");
        input.push('\n');
        let output = process::run_with_input(
            &self.executable,
            &[OsStr::new("demangle")],
            input.into_bytes(),
            cancel,
            Duration::from_secs(120),
        )?;
        let answers: Vec<Option<String>> = serde_json::from_slice(&output)?;
        if answers.len() != names.len() {
            return Err(Error::Protocol(format!(
                "kuna demangle answered {} names for {}",
                answers.len(),
                names.len()
            )));
        }
        let mut answers = answers.into_iter();
        // The engine's name for `name`, when it differs.
        let mut engine_name = |name: &str| {
            let demangled = if sendable(name) {
                answers.next().flatten()
            } else {
                None
            };
            let plain = || {
                macho
                    .then(|| name.strip_prefix('_'))
                    .flatten()
                    .filter(|rest| !rest.is_empty())
                    .map(str::to_owned)
            };
            demangled.or_else(plain).filter(|text| text != name)
        };
        let linkage = &mut program.linkage;
        for import in &mut linkage.imports {
            import.demangled = engine_name(&import.name);
        }
        for export in &mut linkage.exports {
            export.demangled = engine_name(&export.name);
        }
        for label in program.labels.values_mut() {
            if let Some(name) = engine_name(label) {
                *label = name;
            }
        }
        Ok(())
    }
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
    /// The identity a member of the archive at `archive` will have.
    pub fn member_identity(archive: &Path, selector: &str) -> Result<String> {
        Ok(archive::identity(&kirin_model::program::ArchiveMember {
            archive: source::identity(archive, &Cancellation::default())?,
            selector: selector.into(),
        }))
    }
    /// First useful listing: decode the entry seed, then let the application
    /// schedule the remaining known functions in the background.
    pub fn analyze_initial(&self, input: &Path, cancel: &Cancellation) -> Result<Analysis> {
        self.analyze_impl(input, cancel, true, None, None, Some(&Default::default()))
    }
    pub fn raw_image_identity(raw: &kirin_model::raw_image::RawImage) -> Result<String> {
        raw_image::identity(raw)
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
    pub fn raw_memory(
        input: &Path,
        raw: &kirin_model::raw_image::RawImage,
    ) -> Result<Vec<kirin_model::program::MemoryBlock>> {
        let source = source::verified(input, &raw.source_identity, &Cancellation::default())?;
        Ok(
            raw_image::inspect(input, &source.bytes, &source.identity, raw)?
                .0
                .memory,
        )
    }
    /// The whole source file, shared and usually mapped, after checking its hash.
    pub fn verified_image_bytes(
        input: &Path,
        expected_image: &str,
    ) -> Result<kirin_model::bytes::Bytes> {
        Ok(source::verified(input, expected_image, &Cancellation::default())?.bytes)
    }
    /// The mapped bytes of `program`, an object or archive member, loaded
    /// again from `input`. Relocatable objects are relocated by the engine.
    pub fn loaded_memory(
        input: &Path,
        program: &Program,
    ) -> Result<Vec<kirin_model::program::MemoryBlock>> {
        let cancel = Cancellation::default();
        let source = source::open(input, &cancel)?;
        let (mut loaded, _, layout) = load_object(
            input,
            &source,
            program.member.as_ref().map(|m| m.selector.as_str()),
        )?;
        if loaded.image != program.image {
            return Err(Error::Engine("Source image changed".into()));
        }
        if let Some(layout) = layout {
            Kuna::discover().relocate(input, &mut loaded, &layout, &cancel)?;
        }
        Ok(loaded.memory)
    }
    /// Reads the relocated bytes of a relocatable object (or member) into
    /// its memory, in place of the file's.
    fn relocate(
        &self,
        input: &Path,
        program: &mut Program,
        layout: &relocatable::Layout,
        cancel: &Cancellation,
    ) -> Result<()> {
        let engine = container::input(input, program, cancel)?;
        let span = format!("0x{:x}-0x{:x}", relocatable::BASE, layout.end);
        let read: wire::Read = self.query(
            &[
                OsStr::new("read"),
                engine.path.as_os_str(),
                OsStr::new(&span),
                OsStr::new("--addr"),
                OsStr::new("--json"),
            ]
            .into_iter()
            .chain(engine.args())
            .collect::<Vec<_>>(),
            cancel,
        )?;
        if read.truncated {
            return Err(Error::Protocol(
                "The engine returned only part of the object's bytes".into(),
            ));
        }
        relocatable::relocated(&mut program.memory, layout, read.start, &read.hex)
    }
    /// Whether `input` starts with a container format's header (ELF, PE,
    /// Mach-O, COFF, archives and others the object reader knows), read from
    /// its first bytes only. A file without one is a headerless image and
    /// needs a raw-image interpretation before it can be analyzed.
    pub fn has_container_header(input: &Path) -> Result<bool> {
        image::has_header(input)
    }
    pub fn image_identity(input: &Path) -> Result<String> {
        source::identity(input, &Cancellation::default())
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
        let engine = container::input(&input, &program, cancel)?;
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
                    let name_source = crate::identify::engine_name_source(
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
                    crate::isa::decode_mode(&program)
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
                Ok(strings) => image::add_strings(&mut program, strings.strings)?,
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

/// The object in `source`, or its member `member` when it is a static
/// library, with the engine's layout when it is relocatable.
fn load_object(
    input: &Path,
    source: &source::Source,
    member: Option<&str>,
) -> Result<(Program, u64, Option<relocatable::Layout>)> {
    let (bytes, offset) = match member {
        Some(selector) => archive::member_bytes(&source.bytes, selector)?,
        None if archive::is_archive(&source.bytes) => {
            return Err(Error::Unsupported(
                "This is a static library; import it to choose its members".into(),
            ));
        }
        None => (source.bytes.clone(), 0),
    };
    let (mut program, entry) = image::inspect_at(input, &bytes, offset)?;
    let object = object::File::parse(&*bytes)
        .map_err(|e| Error::Unsupported(format!("Unsupported binary container: {e}")))?;
    let layout = relocatable::is_relocatable(&object)
        .then(|| relocatable::layout(&object))
        .transpose()?;
    if let Some(selector) = member {
        let member = kirin_model::program::ArchiveMember {
            archive: source.identity.clone(),
            selector: selector.into(),
        };
        program.image = archive::identity(&member);
        program.name = selector.into();
        program.member = Some(member);
    }
    program.labels = labels(&object, layout.as_ref());
    Ok((program, entry, layout))
}

/// Every named symbol of the object at its address: the labels plain
/// symbols give, besides functions' and data's names. A global name wins
/// over a local one at the same address.
fn labels(
    object: &object::File,
    layout: Option<&relocatable::Layout>,
) -> std::collections::BTreeMap<u64, String> {
    use object::{Object, ObjectSymbol, SymbolKind};
    let arm = object.architecture() == object::Architecture::Arm;
    let mut labels = std::collections::BTreeMap::new();
    let mut global = std::collections::BTreeSet::new();
    for symbol in object.symbols() {
        let (Some(index), Ok(name)) = (symbol.section_index(), symbol.name()) else {
            continue;
        };
        if name.is_empty()
            || name.starts_with('$')
            || matches!(symbol.kind(), SymbolKind::Section | SymbolKind::File)
        {
            continue;
        }
        let address = match layout {
            Some(layout) => match layout.start_of(index.0) {
                Some(start) => start.saturating_add(symbol.address()),
                None => continue,
            },
            None => symbol.address(),
        };
        let address = if arm && symbol.kind() == SymbolKind::Text {
            address & !1
        } else {
            address
        };
        if symbol.is_global() {
            if global.insert(address) {
                labels.insert(address, name.to_owned());
            }
        } else if !global.contains(&address) {
            labels.entry(address).or_insert_with(|| name.to_owned());
        }
    }
    labels
}

/// Kuna keeps valid instructions in its JSON when the walk reaches an undecodable
/// byte or cuts through an instruction. Only that documented partial result is usable.
fn decode_listing(output: std::process::Output) -> Result<wire::Disassembly> {
    if output.status.success() {
        return Ok(serde_json::from_slice(&output.stdout)?);
    }
    if output.status.code() == Some(1)
        && let Ok(listing) = serde_json::from_slice::<wire::Disassembly>(&output.stdout)
        && listing.truncated
        && listing.error.is_some()
        && listing.stop_reason.as_deref() == Some("decode_error")
    {
        return Ok(listing);
    }
    process::checked_output(output)?;
    unreachable!("unsuccessful output is rejected")
}

#[cfg(all(test, unix))]
mod partial_listing_tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    fn output(code: i32, body: &[u8]) -> std::process::Output {
        std::process::Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: body.to_vec(),
            stderr: b"decode stopped".to_vec(),
        }
    }

    #[test]
    fn decode_boundary_keeps_valid_instructions_and_reports_the_stop() {
        let body = br#"{
            "instructions": [{"address": 4096, "size": 1, "bytes": "90",
                "mnemonic": "NOP", "operands": "", "ops": []}],
            "truncated": true, "notes": [], "stop_reason": "decode_error",
            "error": {"address": 4097, "message": "instruction crosses the requested or mapped boundary"}
        }"#;
        let listing = decode_listing(output(1, body)).unwrap();
        assert_eq!(listing.instructions.len(), 1);
        assert_eq!(listing.instructions[0].address, 4096);
        assert_eq!(listing.error.unwrap().address, 4097);
        assert!(decode_listing(output(2, body)).is_err());
    }

    #[test]
    fn process_errors_are_not_mistaken_for_partial_analysis() {
        assert!(decode_listing(output(1, b"not JSON")).is_err());
        assert!(
            decode_listing(output(
                1,
                br#"{
            "instructions": [], "truncated": false, "notes": [],
            "stop_reason": "complete", "error": null
        }"#
            ))
            .is_err()
        );
    }
}
