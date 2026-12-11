//! Reads a file the way its loader does, before any analysis.
//!
//! - `container`, `segment_memory`, `linkage` and `data_evidence`: the memory map, symbols,
//!   imports and exports of an object.
//! - `relocatable`: a relocatable object at the addresses the engine placed it.
//! - `archive`: the members of a static library.
//! - `raw_image`: the regions of a raw image.
//! - `unwind`: joins function fragments that unwind extents describe.
//! - `fixups`: the bytes the loader writes over a program's file, relocations included.

pub mod archive;

pub(crate) mod container;
pub(crate) mod fixups;
pub(crate) mod raw_image;
pub(crate) mod relocatable;
pub(crate) mod unwind;

mod data_evidence;
mod linkage;
mod segment_memory;

use crate::{Cancellation, Engine, Error, Result, source};
use kirin_core::{
    bytes::Bytes,
    program::{ArchiveMember, ObjectSection, Program},
};
use kirin_engine_protocol::ObjectLayout;
use std::path::Path;

impl Engine {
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
        Ok(raw_image::inspect(input, &source.bytes, &source.identity, raw)?.memory)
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
    /// `program` is an object or an archive member. Its load fixups, which hold the
    /// relocations of a relocatable object, are applied again.
    ///
    /// # Errors
    ///
    /// Returns `Error::Engine` if `input` no longer holds the image of `program`.
    pub fn loaded_memory(
        input: &Path,
        program: &Program,
    ) -> Result<Vec<kirin_core::program::MemoryBlock>> {
        let source = source::open(input, &Cancellation::default())?;
        let object = Object::read(
            &source,
            program.member.as_ref().map(|m| m.selector.as_str()),
        )?;

        // Memory depends only on where the sections are, which the program keeps.
        let layout = ObjectLayout {
            sections: program.object_sections.clone(),
            ..ObjectLayout::default()
        };
        let mut loaded = object.load(input, Some(&layout))?;

        if loaded.image != program.image {
            return Err(Error::Engine("Source image changed".into()));
        }

        fixups::apply(&mut loaded.memory, &program.load_fixups);

        Ok(loaded.memory)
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

/// Object file or archive member, read from its source but not yet loaded.
pub(crate) struct Object {
    bytes: Bytes,

    /// Offset of `bytes` in the source file, which is nonzero for an archive member.
    offset: u64,
    member: Option<ArchiveMember>,
    relocatable: bool,
}

impl Object {
    /// Reads the object in `source`, or its member `member` when `source` is a static library.
    ///
    /// # Errors
    ///
    /// Returns `Error::Unsupported` for a static library without `member`, for a container
    /// that the object reader does not know, and for a relocatable object Kirin cannot read.
    pub(crate) fn read(source: &source::Source, member: Option<&str>) -> Result<Self> {
        let (bytes, offset) = match member {
            Some(selector) => archive::member_bytes(&source.bytes, selector)?,
            None if archive::is_archive(&source.bytes) => {
                return Err(Error::Unsupported(
                    "This is a static library; import it to choose its members".into(),
                ));
            }
            None => (source.bytes.clone(), 0),
        };
        let object = parse(&bytes)?;
        let relocatable = relocatable::is_relocatable(&object);
        if relocatable {
            relocatable::check_format(&object)?;
        }
        Ok(Self {
            member: member.map(|selector| ArchiveMember {
                archive: source.identity.clone(),
                selector: selector.into(),
            }),
            bytes,
            offset,
            relocatable,
        })
    }

    /// Returns `true` if the object is relocatable, so it has no addresses until the engine
    /// places it.
    pub(crate) fn is_relocatable(&self) -> bool {
        self.relocatable
    }

    /// Loads the object, read from `input`, into a program without analysis.
    ///
    /// A relocatable object takes its addresses from `layout`, which the engine reports when
    /// it loads the object. Other objects have addresses of their own and ignore it.
    ///
    /// # Errors
    ///
    /// Returns `Error::Protocol` for a relocatable object without `layout`, and
    /// `Error::Unsupported` if the container cannot be read.
    pub(crate) fn load(&self, input: &Path, layout: Option<&ObjectLayout>) -> Result<Program> {
        let object = parse(&self.bytes)?;
        let mut program = match (self.relocatable, layout) {
            (false, _) => container::inspect(input, &self.bytes)?,
            (true, Some(layout)) => {
                relocatable::program(input, &self.bytes, self.offset, &object, layout)?
            }
            (true, None) => {
                return Err(Error::Protocol(
                    "The engine did not report where it placed this object".into(),
                ));
            }
        };
        if let Some(member) = &self.member {
            program.image = archive::identity(member);
            program.name = member.selector.clone();
            program.member = Some(member.clone());
        }
        program.labels = labels(&object, &program.object_sections);
        Ok(program)
    }
}

fn parse(bytes: &Bytes) -> Result<object::File<'_>> {
    object::File::parse(&**bytes)
        .map_err(|e| Error::Unsupported(format!("Unsupported binary container: {e}")))
}

// Returns every named symbol of the object at its address.
//
// These labels come from plain symbols, in addition to the names of functions and data. A
// global name wins over a local name at the same address.
//
// `sections` places the sections of a relocatable object, and is empty for other objects.
fn labels(
    object: &object::File,
    sections: &[ObjectSection],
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
        let address = if sections.is_empty() {
            symbol.address()
        } else {
            match relocatable::start_of(sections, index.0) {
                Some(start) => start.saturating_add(symbol.address()),
                None => continue,
            }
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
