//! Reads a file the way its loader does, before any analysis.
//!
//! - `container`, `segment_memory`, `linkage` and `data_evidence`: the memory map, symbols,
//!   imports and exports of an object.
//! - `relocatable`: the layout of a relocatable object.
//! - `archive`: the members of a static library.
//! - `raw_image`: the regions of a raw image.
//! - `unwind`: the unwind table of a linked ELF file.

pub mod archive;

pub(crate) mod container;
pub(crate) mod raw_image;
pub(crate) mod relocatable;
pub(crate) mod unwind;

mod data_evidence;
mod linkage;
mod segment_memory;

use crate::{
    Cancellation, Error, Kuna, Result,
    kuna::{input, wire},
    source,
};
use kirin_core::program::Program;
use std::{ffi::OsStr, path::Path};

impl Kuna {
    /// Returns the identity that the member `selector` of the archive at `archive` will have.
    pub fn member_identity(archive: &Path, selector: &str) -> Result<String> {
        Ok(archive::identity(&kirin_core::program::ArchiveMember {
            archive: source::identity(archive, &Cancellation::default())?,
            selector: selector.into(),
        }))
    }

    /// Returns the identity of the raw image `raw`, which covers its source and settings.
    pub fn raw_image_identity(raw: &kirin_core::raw_image::RawImage) -> Result<String> {
        raw_image::identity(raw)
    }

    /// Returns the memory blocks of the raw image `raw`, read from `input`.
    ///
    /// # Errors
    ///
    /// Returns an error if `input` no longer has the source hash recorded in `raw`.
    pub fn raw_memory(
        input: &Path,
        raw: &kirin_core::raw_image::RawImage,
    ) -> Result<Vec<kirin_core::program::MemoryBlock>> {
        let source = source::verified(input, &raw.source_identity, &Cancellation::default())?;
        Ok(
            raw_image::inspect(input, &source.bytes, &source.identity, raw)?
                .0
                .memory,
        )
    }

    /// Returns the bytes of the whole source file after checking its hash.
    ///
    /// Large files are memory-mapped and the bytes are shared without copies.
    pub fn verified_image_bytes(
        input: &Path,
        expected_image: &str,
    ) -> Result<kirin_core::bytes::Bytes> {
        Ok(source::verified(input, expected_image, &Cancellation::default())?.bytes)
    }

    /// Loads the mapped bytes of `program` again from `input`.
    ///
    /// `program` is an object or an archive member. The engine relocates relocatable
    /// objects.
    ///
    /// # Errors
    ///
    /// Returns `Error::Engine` if `input` no longer holds the image of `program`.
    pub fn loaded_memory(
        input: &Path,
        program: &Program,
    ) -> Result<Vec<kirin_core::program::MemoryBlock>> {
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

    /// Replaces the file bytes of a relocatable object or member with the engine-relocated bytes.
    pub(crate) fn relocate(
        &self,
        input: &Path,
        program: &mut Program,
        layout: &relocatable::Layout,
        cancel: &Cancellation,
    ) -> Result<()> {
        let engine = input::for_program(input, program, cancel)?;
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

    /// Returns `true` if `input` starts with the header of a known container format.
    ///
    /// Formats include ELF, PE, Mach-O, COFF, archives and others that the object reader
    /// knows. Only the first bytes of the file are read. A file without such a header is a
    /// headerless image and needs a raw-image interpretation before it can be analyzed.
    pub fn has_container_header(input: &Path) -> Result<bool> {
        container::has_header(input)
    }

    /// Returns the content hash that identifies the file at `input`.
    pub fn image_identity(input: &Path) -> Result<String> {
        source::identity(input, &Cancellation::default())
    }
}

/// Loads the object in `source`, or its member `member` when `source` is a static library.
///
/// Returns the program, its entry address and, for a relocatable object, the engine layout.
///
/// # Errors
///
/// Returns `Error::Unsupported` for a static library without `member`.
pub(crate) fn load_object(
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
    let (mut program, entry) = container::inspect_at(input, &bytes, offset)?;
    let object = object::File::parse(&*bytes)
        .map_err(|e| Error::Unsupported(format!("Unsupported binary container: {e}")))?;
    let layout = relocatable::is_relocatable(&object)
        .then(|| relocatable::layout(&object))
        .transpose()?;

    if let Some(selector) = member {
        let member = kirin_core::program::ArchiveMember {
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

// Returns every named symbol of the object at its address.
//
// These labels come from plain symbols, in addition to the names of functions and data. A
// global name wins over a local name at the same address.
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
