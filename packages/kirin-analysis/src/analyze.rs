//! Kirin opens a program and produces its first listing.
//!
//! The file is first read the way its loader lays it out (`load`). When analysis is requested, the
//! engine's function inventory follows. A first listing is then lifted linearly from the entry
//! function, and background decoding continues from there (`decode`).

use crate::{
    Cancellation, Engine, Error, Result,
    decode::{self, flow},
    engine::input,
    load::{Object, fixups, raw_image, unwind},
    source,
};
use kirin_core::{
    analysis::Lanes,
    linkage::SymbolKind,
    program::{Function, Program},
};
use kirin_engine_protocol::{Discovery, Input, LoadFacts, PointerCoverage};
use std::path::{Path, PathBuf};

/// Result of opening a program with one of the `Engine` entry points.
pub struct Analysis {
    /// Loaded program. It has functions and instructions only if analysis ran.
    pub program: Program,

    /// Canonical path of the input file.
    pub input: PathBuf,

    /// Messages for the user about parts of the analysis that were limited or unavailable.
    pub notes: Vec<String>,
}

impl Engine {
    /// Loads the program at `input` the way its loader reads it. Its functions are not analyzed.
    ///
    /// `member` selects a member when `input` is an archive.
    ///
    /// A relocatable object is the one exception. The engine must place its sections before the
    /// object can be read, so discovery runs for it.
    ///
    /// The result contains the bytes, the regions, and the loader symbols as labels. For a
    /// relocatable object, it also contains the relocated bytes. Analysis runs later with the
    /// options that the user chooses.
    pub fn load(
        &self,
        input: &Path,
        member: Option<&str>,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        self.analyze_impl(input, cancel, None, member, None)
    }

    /// Analyzes the program at `input` with `options` and returns its first listing.
    ///
    /// `member` selects a member when `input` is an archive.
    pub fn analyze_with(
        &self,
        input: &Path,
        member: Option<&str>,
        options: &kirin_core::analysis::AnalysisOptions,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        self.analyze_impl(input, cancel, None, member, Some(options))
    }

    /// Loads a raw image and prepares it for analysis.
    ///
    /// If an entry is set, it becomes a function that background decoding starts from. Kirin's own
    /// analysis (strings and data inference, for example) runs afterward in `kirin-app`.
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
            analysis.program.entry = entry;
        }
        self.set_analysis_options(&mut analysis.program, options, cancel)?;

        Ok(analysis)
    }

    /// Loads the regions and bytes of a raw image. No code is discovered or decoded.
    pub fn load_raw(
        &self,
        input: &Path,
        raw: &kirin_core::raw_image::RawImage,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        self.analyze_impl(input, cancel, Some(raw), None, None)
    }

    fn analyze_impl(
        &self,
        input: &Path,
        cancel: &Cancellation,
        raw: Option<&kirin_core::raw_image::RawImage>,
        member: Option<&str>,
        options: Option<&kirin_core::analysis::AnalysisOptions>,
    ) -> Result<Analysis> {
        let input = input.canonicalize()?;
        let source = source::open(&input, cancel)?;
        let (mut program, discovery) = match raw {
            Some(raw) => {
                // Opening a raw image runs no engine discovery or decoding. Background decoding
                // starts from the entry, if there is one, and from the addresses that the user
                // disassembles.
                let program = raw_image::inspect(&input, &source.bytes, &source.identity, raw)?;
                program
                    .check()
                    .map_err(|error| Error::Protocol(error.into()))?;
                return Ok(Analysis {
                    program,
                    input,
                    notes: vec![],
                });
            }
            None => {
                let object = Object::read(&source, member)?;

                // A relocatable object has no addresses until the engine places it, so its
                // discovery runs before the program is read.
                let discovery = if object.is_relocatable() {
                    let lanes = options.map_or(Lanes::Automatic, |options| options.lanes);
                    Some(self.inventory(input::container(&input, member), lanes, cancel)?)
                } else {
                    None
                };
                let layout = discovery
                    .as_ref()
                    .and_then(|discovery| discovery.load_facts.object.as_ref());
                let mut program = object.load(&input, layout)?;
                let macho = matches!(
                    object::FileKind::parse(&*source.bytes),
                    Ok(object::FileKind::MachO32 | object::FileKind::MachO64)
                );

                match self.demangle_names(&mut program, macho, cancel) {
                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                    Err(error) => program
                        .linkage
                        .notes
                        .push(format!("Names could not be demangled: {error}")),
                    Ok(()) => {}
                }

                (program, discovery)
            }
        };

        let Some(options) = options else {
            return self.loaded(input, source, program, discovery);
        };
        let mut inventory = match discovery {
            Some(discovery) => discovery,
            None => self.inventory(input::container(&input, member), options.lanes, cancel)?,
        };
        let mut notes = Vec::new();

        // When discovery finds no functions, the program still opens with its symbols as plain
        // labels and no functions. Only the first label of each code section is decoded, because a
        // later label may mark data instead of code.
        let mut unknown = false;
        let facts = std::mem::take(&mut inventory.load_facts);
        if inventory
            .error
            .as_ref()
            .is_some_and(|error| error.contains("no functions discovered"))
        {
            unknown = true;
            inventory.error = None;
            inventory.functions.clear();
        }

        // The engine lists each external of a relocatable object that code calls as a function at
        // the address where it placed the external. An import of unknown kind at such an address
        // becomes a function.
        if !program.object_sections.is_empty() {
            let functions: std::collections::HashSet<u64> =
                inventory.functions.iter().map(|f| f.address).collect();
            for import in &mut program.linkage.imports {
                if import.kind == SymbolKind::Unknown
                    && import.address.is_some_and(|at| functions.contains(&at))
                {
                    import.kind = SymbolKind::Function;
                }
            }
        }

        if raw.is_none() && !unknown {
            program.language = Some(inventory.target);
        }
        apply_load_facts(&mut program, &facts, &mut notes)?;
        program.linkage.noreturn = facts.noreturn.clone();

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

        if program.object_sections.is_empty() {
            unwind::join_fragments(&mut program, &facts.function_bodies);
        }
        self.set_analysis_options(&mut program, options, cancel)?;

        // A code section starts with code, so the walk starts from its first label. Because
        // discovery found no functions, no function contains that label. Later labels are decoded
        // only if the walk reaches them.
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
            let roots: Vec<u64> = starts.iter().map(|range| range.start).collect();
            let decoded = self
                .walked_code(&input, &program, &roots, cancel)
                .and_then(|code| {
                    let mut failures = Vec::new();
                    for range in starts {
                        match self.decode_range_mut(
                            &input,
                            &mut program,
                            range,
                            cancel,
                            false,
                            decode::Decoding::Walked(&code),
                        ) {
                            Ok(more) => notes.extend(more),
                            Err(Error::Cancelled) => return Err(Error::Cancelled),
                            Err(error) => failures.push(error),
                        }
                    }
                    Ok(failures)
                });
            let failures = match decoded {
                Ok(failures) => failures,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => vec![error],
            };
            notes.extend(
                failures
                    .into_iter()
                    .map(|error| format!("Label decoding unavailable: {error}")),
            );
        }

        // Background decoding uses the same decode server key, so the program is loaded once.
        let decoder = self.decoder(
            &program,
            &input::decode_input(&input, &program, cancel)?,
            None,
        );
        let entry = program.entry;
        for region in program.regions.iter().filter(|r| r.executable && !unknown) {
            // Startup decoding lifts the entry function, up to 4096 bytes. If no function contains
            // the entry, it lifts 256 bytes. The rest is decoded in the background.
            if !region.contains(entry) {
                continue;
            }
            let start = entry;
            let count = program
                .functions
                .iter()
                .find(|f| f.start <= entry && entry < f.end)
                .map_or(256, |f| f.end - entry)
                .min(4096)
                .min(region.end().unwrap() - start);
            let window = start..start + count;
            let listing = decode::lift(&decoder, std::slice::from_ref(&window), cancel, false)?
                .pop()
                .expect("a lift answers each window it was asked for");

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
            let mut decoded = Vec::with_capacity(listing.instructions.len());
            for instruction in listing.instructions {
                decoded.push(decode::convert(
                    instruction,
                    &program.architecture,
                    region.start..region.end().expect("validated region"),
                )?);
            }

            for (instruction, flow) in self.unbundle(&decoder, &program, decoded, cancel)? {
                flows.insert(instruction.address, flow);
                program.instructions.push(instruction);
            }
        }
        program.instructions.sort_by_key(|i| i.address);
        program.functions.sort_by_key(|f| f.start);
        let blocks: Vec<_> = program
            .functions
            .iter()
            .map(|function| flow::blocks(&program, function, &flows))
            .collect();
        for (function, blocks) in program.functions.iter_mut().zip(blocks) {
            function.blocks = blocks;
        }

        // Labels are added only at addresses in mapped memory where no function starts.
        let functions = &program.functions;
        let regions = &program.regions;
        program.labels.retain(|address, _| {
            functions
                .binary_search_by_key(address, |f| f.start)
                .is_err()
                && regions.iter().any(|r| r.contains(*address))
        });
        program
            .check()
            .map_err(|error| Error::Protocol(error.into()))?;

        if source::Stamp::read(&input)? != source.stamp {
            return Err(Error::Engine(
                "Input changed during analysis; reopen it to analyze a consistent image".into(),
            ));
        }
        Ok(Analysis {
            program,
            input,
            notes,
        })
    }

    // Runs function discovery for `engine` on the lanes that `lanes` selects.
    //
    // Discovery on parallel lanes produces the same inventory as a serial run. Lanes roughly halve
    // discovery time on large Rust binaries. They cost little where the engine reads functions from
    // metadata (the Go pclntab or most ELF files). Lanes also use more memory, so an automatic run
    // that the memory watchdog stops is retried on one lane.
    fn inventory(&self, engine: Input, lanes: Lanes, cancel: &Cancellation) -> Result<Discovery> {
        let lanes = match lanes {
            Lanes::Automatic => None,
            Lanes::Fixed(count) => Some(count.max(1)),
        };
        let discovery = |lanes| self.discovery(engine.clone(), lanes, cancel, false);
        match discovery(lanes) {
            Err(Error::Memory { .. }) if lanes.is_none() => discovery(Some(1)),
            result => result,
        }
    }

    // Finishes a program loaded without analysis. Relocations from `discovery` are applied to the
    // memory of a relocatable object, and labels outside mapped memory are dropped.
    fn loaded(
        &self,
        input: PathBuf,
        source: source::Source,
        mut program: Program,
        discovery: Option<Discovery>,
    ) -> Result<Analysis> {
        let mut notes = Vec::new();
        if let Some(discovery) = discovery {
            program.load_fixups = discovery.load_facts.fixups;
            fixups::apply(&mut program.memory, &program.load_fixups);
        }
        if !program.overlays.is_empty() {
            notes.push(format!("{} alternative ELF mappings preserved in overlay address spaces; automatic analysis uses the primary load mapping", program.overlays.len()));
        }
        let regions = &program.regions;
        program
            .labels
            .retain(|address, _| regions.iter().any(|r| r.contains(*address)));
        program
            .check()
            .map_err(|error| Error::Protocol(error.into()))?;

        if source::Stamp::read(&input)? != source.stamp {
            return Err(Error::Engine(
                "Input changed while it was loaded; import it again".into(),
            ));
        }
        Ok(Analysis {
            program,
            input,
            notes,
        })
    }
}

// Applies the load facts of discovery to `program`.
//
// - The loader's fixups replace the file bytes in memory.
// - The data pointers become pointer evidence. Only the pointers that have pointer width and are
//   aligned to it are kept.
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
