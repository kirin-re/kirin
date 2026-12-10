//! Provides the decoding session that background jobs use over a single verified source.

use super::{Decoded, Decoding, LARGEST_FUNCTION, free_seeds};
use crate::{Cancellation, Engine, Error, Result, engine::process, references::WalkedCode};
use kirin_core::program::Program;
use kirin_engine_protocol::{Query, Reply};
use std::{ops::Range, path::Path, time::Duration};

/// Engine session over a verified source file, used by bounded background jobs.
///
/// Hashing happens once per session instead of once per function. Each query then
/// re-checks the file stamp, so results for changed bytes are never published.
pub struct DecodeSession {
    engine: Engine,
    source: std::path::PathBuf,

    /// Stamp under which the content was hashed.
    stamp: crate::source::Stamp,
    image: String,
}

impl DecodeSession {
    /// Opens a session over `source` after checking the source hash.
    ///
    /// # Errors
    ///
    /// Returns an error if `source` no longer has the content hash of `program`.
    pub fn new(source: &Path, program: &Program, cancel: &Cancellation) -> Result<Self> {
        let stamp = crate::source::verified_stamp(source, program.source_identity(), cancel)?;
        Ok(Self {
            engine: Engine::discover(),
            source: source.into(),
            stamp,
            image: program.image.clone(),
        })
    }

    fn unchanged(&self) -> Result<()> {
        if crate::source::Stamp::read(&self.source)? != self.stamp {
            return Err(crate::source::changed());
        }
        Ok(())
    }

    /// Reads the engine string inventory and adds it to `program` as string data.
    pub fn discover_strings(&self, program: &mut Program, cancel: &Cancellation) -> Result<()> {
        let input = crate::engine::input::for_program(&self.source, program, cancel)?;
        let query = Query::Strings { input };
        let reply = process::query(
            &self.engine.executable,
            &query,
            cancel,
            Duration::from_secs(10),
            true,
        )?;
        let Reply::Strings(strings) = reply else {
            return Err(crate::engine::unexpected());
        };
        self.unchanged()?;
        crate::load::container::add_strings(program, strings)?;
        program.revision += 1;

        Ok(())
    }

    /// Returns the reference walk of `program` from `roots`, which starts with the first
    /// call to [`crate::references::ReferenceWalk::next`].
    ///
    /// # Errors
    ///
    /// Returns an error if the memory map of a raw image cannot be built.
    pub fn reference_walk(
        &self,
        program: &Program,
        roots: &[u64],
        cancel: &Cancellation,
    ) -> Result<crate::references::ReferenceWalk> {
        self.engine
            .reference_walk(&self.source, program, roots, cancel)
    }

    /// Runs discovery again with `seeds` as declared entries and adds the functions it finds.
    ///
    /// ARM code pointers in `seeds` keep their Thumb bit. Only functions that start in
    /// executable memory outside every known function are added, and `accept` further limits
    /// where a new function may start. Their extents come from discovery, bounded by the next
    /// function or free seed.
    ///
    /// Returns the starts of the added functions.
    pub fn discover_functions(
        &self,
        program: &mut Program,
        seeds: &[u64],
        accept: &dyn Fn(u64) -> bool,
        cancel: &Cancellation,
    ) -> Result<Vec<u64>> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }
        if seeds.is_empty() {
            return Ok(vec![]);
        }
        let mut input = crate::engine::input::for_program(&self.source, program, cancel)?;
        input.functions = seeds.to_vec();
        let query = Query::Discover { input, lanes: None };
        let reply = process::query(
            &self.engine.executable,
            &query,
            cancel,
            Duration::from_secs(60),
            true,
        )?;
        let Reply::Discovered(discovery) = reply else {
            return Err(crate::engine::unexpected());
        };
        self.unchanged()?;

        if let Some(error) = discovery.error {
            return Err(Error::Engine(error));
        }
        let mut added = Vec::new();

        for function in discovery.functions {
            let start = function.address;
            let known = program
                .functions
                .iter()
                .any(|f| f.start <= start && start < f.end.max(f.start + 1));
            let inside_instruction = {
                let next = program.instructions.partition_point(|i| i.address <= start);
                program.instructions[..next]
                    .last()
                    .is_some_and(|i| i.address < start && start < i.address + i.bytes.len() as u64)
            };

            let Some(mapped) = program.mapped_end(start, true) else {
                continue;
            };

            if known || inside_instruction || !accept(start) {
                continue;
            }
            let next = program
                .functions
                .iter()
                .map(|f| f.start)
                .chain(free_seeds(program))
                .filter(|s| *s > start)
                .min()
                .unwrap_or(u64::MAX);
            let end = start
                .saturating_add(function.size.max(1))
                .min(mapped)
                .min(next);

            // An ARM seed with the Thumb bit set names a Thumb function.
            let isa = crate::decode::isa::seed(program, seeds, start);
            let name_source =
                crate::signatures::engine_name_source(&program.labels, start, &function.name);
            program.functions.push(kirin_core::program::Function {
                name: function.name,
                start,
                end,
                blocks: vec![],
                isa,
                noreturn: false,
                name_source,
            });
            added.push(start);
        }

        if !added.is_empty() {
            program.functions.sort_by_key(|f| f.start);
            program.revision += 1;
        }

        Ok(added)
    }

    /// Checks that `program` belongs to this session and that the source file is unchanged.
    pub fn verify(&self, program: &Program) -> Result<()> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }
        self.unchanged()
    }

    /// Decodes `range` linearly, without inferring function boundaries.
    ///
    /// # Errors
    ///
    /// Returns `Error::Unsupported` if `range` is larger than 64 KiB.
    pub fn decode_range(
        &self,
        program: &mut Program,
        range: Range<u64>,
        cancel: &Cancellation,
    ) -> Result<Vec<String>> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }
        if range.end.saturating_sub(range.start) > 64 * 1024 {
            return Err(Error::Unsupported("Function exceeds the automatic 64 KiB job budget; disassemble a smaller range manually".into()));
        }
        let notes = self.engine.decode_range_mut(
            &self.source,
            program,
            range,
            cancel,
            true,
            Decoding::Linear,
        )?;
        self.unchanged()?;

        Ok(notes)
    }

    /// Decodes the adjacent known functions in `range`, or the code of a seed, as a single
    /// job from the code the reference walk decoded there.
    ///
    /// Leaves `program` unchanged. [`DecodeSession::apply`] adds the result to it, together
    /// with the other jobs decoded from the same program.
    ///
    /// On a raw image, the caller first adds the walk's entries as functions, and flow
    /// decides where each function ends. Every function and seed in `range` must be [`WalkedCode::ready`].
    ///
    /// # Errors
    ///
    /// Returns `Error::Unsupported` if `range` is larger than `LARGEST_FUNCTION`, or larger
    /// than 64 KiB while holding several functions.
    pub fn decode_walked(
        &self,
        program: &Program,
        range: Range<u64>,
        code: &WalkedCode,
        cancel: &Cancellation,
    ) -> Result<Decoded> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }

        // A job of several functions stays within 64 KiB. A single function may be larger,
        // since generated or heavily inlined code such as Rust often exceeds 100 KiB. It is
        // read in one window, and the engine output is split the same way as for a
        // smaller window.
        let size = range.end.saturating_sub(range.start);
        let first = program.functions.partition_point(|f| f.start < range.start);
        let alone = program.functions[first..]
            .get(1)
            .is_none_or(|next| next.start >= range.end);

        if size > LARGEST_FUNCTION || (size > 64 * 1024 && !alone) {
            return Err(Error::Unsupported("Function exceeds the automatic 1 MiB job budget; disassemble a smaller range manually".into()));
        }
        self.engine.decode(
            &self.source,
            program,
            range,
            cancel,
            true,
            Decoding::Walked(code),
        )
    }

    /// Adds the code of `decoded` to `program`, which it was all decoded from.
    ///
    /// Returns the notes of the decoded code.
    ///
    /// # Errors
    ///
    /// Returns an `OutOfMemory` I/O error if the instructions do not fit in memory, and an
    /// error if the source file changed since the code was decoded. `program` is unchanged
    /// after an error.
    pub fn apply(&self, program: &mut Program, decoded: Vec<Decoded>) -> Result<Vec<String>> {
        self.verify(program)?;
        crate::decode::apply(program, decoded)
    }
}
