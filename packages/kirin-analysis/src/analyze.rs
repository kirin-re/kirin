//! Opens a program and produces its first listing.
//!
//! The file is first read as its loader sees it (`load`). When analysis is requested, the
//! engine function inventory follows, and then a first listing decoded along the flow of
//! the entry function. Background decoding continues from there (`decode`).

use crate::{
    Cancellation, Engine, Error, Result,
    decode::{self, constprop, flow},
    engine::input,
    load::{container, load_object, raw_image, relocatable, unwind},
    source,
};
use kirin_core::program::{Function, Program};
use kirin_engine_protocol::{LoadFacts, PointerCoverage, Query, Reply};
use std::path::{Path, PathBuf};

/// Program opened by one of the `Engine` analysis entry points.
pub struct Analysis {
    pub program: Program,

    /// Canonical path of the input file.
    pub input: PathBuf,

    /// Entry address of the program.
    pub entry: u64,

    /// Version string reported by the engine that produced the analysis.
    pub engine_version: String,

    /// Messages for the user about parts of the analysis that were limited or unavailable.
    pub notes: Vec<String>,
}

impl Engine {
    /// Analyzes the program at `input` with default options and a full startup listing.
    ///
    /// Every executable region has its first 64 KiB decoded and the string inventory is
    /// read.
    pub fn analyze(&self, input: &Path, cancel: &Cancellation) -> Result<Analysis> {
        self.analyze_impl(input, cancel, false, None, None, Some(&Default::default()))
    }

    /// Loads the program at `input` as its loader reads it, without function discovery.
    ///
    /// `member` selects a member when `input` is an archive. The result holds the bytes,
    /// the regions, loader symbols as labels and, for a relocatable object, the relocated
    /// bytes. Analysis follows later with the options the user chooses.
    pub fn load(
        &self,
        input: &Path,
        member: Option<&str>,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        self.analyze_impl(input, cancel, true, None, member, None)
    }

    /// Analyzes the program at `input` with `options` and returns its first useful listing.
    ///
    /// `member` selects a member when `input` is an archive.
    pub fn analyze_with(
        &self,
        input: &Path,
        member: Option<&str>,
        options: &kirin_core::analysis::AnalysisOptions,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        self.analyze_impl(input, cancel, true, None, member, Some(options))
    }

    /// Analyzes one member of the static library `archive` and returns its first listing.
    ///
    /// `selector` names the member as `name` or `name#K`.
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

    /// Analyzes the program at `input` and decodes only the flow of its entry function.
    ///
    /// The application schedules the remaining known functions in the background.
    pub fn analyze_initial(&self, input: &Path, cancel: &Cancellation) -> Result<Analysis> {
        self.analyze_impl(input, cancel, true, None, None, Some(&Default::default()))
    }

    /// Loads a raw image and prepares it for analysis.
    ///
    /// The entry, if any, becomes a function that background decoding grows from. Kirin's
    /// own analysis, such as strings and data inference, follows in `kirin-app`.
    pub fn analyze_raw(
        &self,
        input: &Path,
        raw: &kirin_core::raw_image::RawImage,
        options: &kirin_core::analysis::AnalysisOptions,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        let mut analysis = self.load_raw(input, raw, cancel)?;
        raw_image::add_entry(&mut analysis.program, raw, options.entry);
        if let Some(entry) = options.entry {
            analysis.entry = entry;
        }
        self.set_analysis_options(&mut analysis.program, options, cancel)?;

        Ok(analysis)
    }

    /// Loads a raw image with its regions and bytes, without classifying anything.
    pub fn load_raw(
        &self,
        input: &Path,
        raw: &kirin_core::raw_image::RawImage,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        self.analyze_impl(input, cancel, true, Some(raw), None, None)
    }

    fn analyze_impl(
        &self,
        input: &Path,
        cancel: &Cancellation,
        initial: bool,
        raw: Option<&kirin_core::raw_image::RawImage>,
        member: Option<&str>,
        options: Option<&kirin_core::analysis::AnalysisOptions>,
    ) -> Result<Analysis> {
        let input = input.canonicalize()?;
        let engine_version = crate::ENGINE.to_owned();
        let source = source::open(&input, cancel)?;
        let (mut program, entry, mut layout) = match raw {
            Some(raw) => {
                // A raw image runs no engine discovery or decoding when it opens. Analysis
                // grows in the background from its entry, if it has one, and from where the
                // user disassembles.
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

        // Engine discovery runs on parallel lanes and produces the same inventory as a serial
        // run. Lanes roughly halve discovery time on large Rust binaries and cost little where
        // the engine reads functions from metadata, such as the Go pclntab or most ELF files.
        // Lanes take memory, so an automatic run stopped by the memory watchdog is retried
        // on one lane.
        let lanes = match options.lanes {
            kirin_core::analysis::Lanes::Automatic => None,
            kirin_core::analysis::Lanes::Fixed(count) => Some(count.max(1)),
        };
        let inventory = |lanes| self.discovery(engine.clone(), lanes, cancel, false);
        let inventory = match inventory(lanes) {
            Err(Error::Memory { .. }) if lanes.is_none() => inventory(Some(1)),
            result => result,
        };
        let mut notes = Vec::new();

        // Discovery finds nothing in hand-written code without function symbols, because
        // assembly labels are untyped. The program still opens with its symbols as plain
        // labels and no functions. Only the first label of each code section is decoded,
        // because a later label may name data instead of code.
        let mut unknown = false;
        let mut inventory = inventory?;
        let facts = std::mem::take(&mut inventory.load_facts);
        if inventory
            .error
            .as_ref()
            .is_some_and(|error| error.contains("no functions discovered"))
        {
            unknown = true;

            // The engine lists the externals of an ELF object as functions. Without that
            // list, the engine places them the way it places COFF externals.
            if let Some(layout) = &mut layout {
                layout.unlisted_externals = true;
            }
            inventory.error = None;
            inventory.functions.clear();
        }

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
            relocatable::add_externals(&mut program);
            program.relocatable = true;
        }

        if raw.is_none() && !unknown {
            program.language = Some(inventory.target);
        }
        apply_load_facts(&mut program, &facts, &mut notes)?;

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
                        noreturn: facts.noreturn.binary_search(&function.address).is_ok(),
                        name_source,
                    });
                }
            }
        }

        if layout.is_none() {
            unwind::join_fragments(&mut program, &facts.function_bodies);
        }
        self.set_analysis_options(&mut program, options, cancel)?;

        // The first listing follows the flow of the entry function, the same way background
        // decoding handles the other known functions.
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

        // A code section starts with code, so decoding follows the flow from its first label
        // as a seed, outside any function. Calls name functions in the background. Later
        // labels decode only if the flow reaches them.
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

        // The decode server background decoding uses, so it loads once.
        let decoder = self.decoder(
            &program,
            &input::decode_input(&input, &program, cancel)?,
            None,
        );
        for region in program
            .regions
            .iter()
            .filter(|r| r.executable && !followed && !unknown)
        {
            // Startup decoding has a fixed budget. Remaining bytes stay mapped and undecoded.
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
            let listing = decode::lift(&decoder, start..start + count, false, cancel, false)?;

            if let Some((address, message)) = &listing.error {
                notes.push(format!(
                    "Decoding stopped at 0x{address:x}: {message}; remaining bytes are undecoded"
                ));
            }

            if listing.truncated {
                notes.push(format!(
                    "The engine returned a partial listing for {}",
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

            for (instruction, flow) in self.unbundle(&decoder, &program, decoded, cancel)? {
                flows.insert(instruction.address, flow);
                program.instructions.push(instruction);
            }
        }
        if !initial && raw.is_none() {
            match self.query(&Query::Strings { input: engine }, cancel, false) {
                Ok(Reply::Strings(strings)) => container::add_strings(&mut program, strings)?,
                Ok(_) => return Err(crate::engine::unexpected()),
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => notes.push(format!("Strings unavailable: {error}")),
            }
        }

        if !followed {
            flow::blocks(&mut program, &flows, &Default::default());
        }
        program.instructions.sort_by_key(|i| i.address);
        program.functions.sort_by_key(|f| f.start);

        // Labels name only addresses in mapped memory that no function starts at.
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

    // Finishes a program loaded without analysis. A relocatable object gets the bytes the
    // engine relocated, and labels keep every loader symbol in mapped memory.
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
        if layout.is_some() {
            self.relocate(&input, &mut program, cancel)?;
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

// Applies the load facts of discovery to `program`.
//
// - Memory takes the bytes the loader writes over the file.
// - Pointer evidence takes the data pointers. Only an aligned word of pointer width can be
//   typed as a single pointer.
fn apply_load_facts(
    program: &mut Program,
    facts: &LoadFacts,
    notes: &mut Vec<String>,
) -> Result<()> {
    program.load_fixups = facts.fixups.clone();
    crate::load::fixups::apply(&mut program.memory, &program.load_fixups);
    if let Some(reason) = &facts.fixups_incomplete {
        notes.push(format!(
            "Some load-time fixups could not be read, so their slots show the file's bytes: {reason}"
        ));
    }

    let width = program.layout.pointer_bytes;
    let evidence = &mut program.evidence;
    evidence.pointers = facts
        .pointers
        .iter()
        .filter(|pointer| {
            u32::from(pointer.width) == u32::from(width) && pointer.slot % u64::from(width) == 0
        })
        .map(|pointer| pointer.slot)
        .collect();
    evidence.relocated = facts.pointer_coverage == PointerCoverage::Complete;
    if let PointerCoverage::Partial {
        reason: Some(reason),
    }
    | PointerCoverage::Unsupported {
        reason: Some(reason),
    } = &facts.pointer_coverage
    {
        evidence.notes.push(format!(
            "Stored pointers are not all typed automatically: {reason}"
        ));
    }
    Ok(())
}
