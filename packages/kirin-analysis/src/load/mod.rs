//! Loading of files into memory the way the system or device lays them out.
//!
//! Each submodule handles one kind of input:
//!
//! - `container` maps the segments of an ELF, PE, or Mach-O file. `segment_memory` does the ELF and
//!   Mach-O mapping. `linkage` and `data_evidence` read the imports, exports, and data symbols of
//!   the same file.
//! - `relocatable` reads an ELF or COFF object at the addresses where the engine placed it.
//! - `archive` reads the members of a static library, and `raw_image` builds the regions of a raw
//!   image.
//! - `unwind` joins engine functions that lie in one unwind extent into one function.
//! - `fixups` applies the bytes that the loader writes over a program's file, including
//!   relocations.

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
    note::Unsupported,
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

    /// Returns the content identity of the raw image `raw`.
    ///
    /// The identity is computed from the source file and every setting of the import.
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
    /// Large files are memory-mapped, so their bytes are not copied.
    pub fn verified_image_bytes(
        input: &Path,
        expected_image: &str,
    ) -> Result<kirin_core::bytes::Bytes> {
        Ok(source::verified(input, expected_image, &Cancellation::default())?.bytes)
    }

    /// Returns the memory of `program` again, read from `input`.
    ///
    /// The load fixups of `program` are applied to the memory, so the memory matches the
    /// bytes that the decompiler reads. The sections of an object are placed at the addresses
    /// that `program` records.
    ///
    /// # Errors
    ///
    /// Returns `Error::Refused` if `input` no longer has the image of `program`.
    pub fn loaded_memory(
        input: &Path,
        program: &Program,
    ) -> Result<Vec<kirin_core::program::MemoryBlock>> {
        let source = source::open(input, &Cancellation::default())?;
        let object = Object::read(
            &source,
            program.member.as_ref().map(|m| m.selector.as_str()),
        )?;

        // The memory of an object depends only on where its sections are placed. The program
        // records those places.
        let layout = ObjectLayout {
            sections: program.object_sections.clone(),
            ..ObjectLayout::default()
        };
        let mut loaded = object.load(input, Some(&layout))?;

        if loaded.image != program.image {
            return Err(crate::source::changed());
        }

        fixups::apply(&mut loaded.memory, &program.load_fixups);

        Ok(loaded.memory)
    }

    /// Returns `true` if `input` starts with the header of a known container format.
    ///
    /// Formats include ELF, PE, Mach-O, COFF, archives, and any other format that the `object`
    /// crate reads. Only the first bytes of the file are read.
    ///
    /// A file without such a header is a headerless image. It needs a raw-image interpretation
    /// before analysis.
    pub fn has_container_header(input: &Path) -> Result<bool> {
        container::has_header(input)
    }

    /// Returns the content hash of the file at `input` in the form `sha256:<hex>`.
    pub fn image_identity(input: &Path) -> Result<String> {
        source::identity(input, &Cancellation::default())
    }
}

/// Object file or archive member that has been read from its source but not yet loaded.
pub(crate) struct Object {
    bytes: Bytes,

    /// Offset of `bytes` in the source file. Only an archive member has a nonzero offset.
    offset: u64,
    member: Option<ArchiveMember>,
    relocatable: bool,
}

impl Object {
    /// Reads the object in `source`, or the member selected by `member` when `source` is a static
    /// library.
    ///
    /// # Errors
    ///
    /// Returns `Error::Unsupported` for a static library without `member`, for a container
    /// that the object reader does not know, and for a relocatable object Kirin cannot read.
    pub(crate) fn read(source: &source::Source, member: Option<&str>) -> Result<Self> {
        let (bytes, offset) = match member {
            Some(selector) => archive::member_bytes(&source.bytes, selector)?,
            None if archive::is_archive(&source.bytes) => {
                return Err(Error::Unsupported(Unsupported::StaticLibrary));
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

    /// Returns `true` if the object is relocatable. Such an object has no addresses until the
    /// engine places it.
    pub(crate) fn is_relocatable(&self) -> bool {
        self.relocatable
    }

    /// Loads the object, read from `input`, into a program without analysis.
    ///
    /// A relocatable object is placed at the addresses in `layout`, which the engine reports
    /// when it loads the object. Other objects have addresses of their own, and `layout` is not
    /// used for them.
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

// Returns the error for a container that its format reader rejects. `detail` is the reader's text.
fn malformed(detail: impl Into<String>) -> Error {
    Error::Unsupported(Unsupported::Malformed {
        detail: detail.into(),
    })
}

fn parse(bytes: &Bytes) -> Result<object::File<'_>> {
    object::File::parse(&**bytes).map_err(|e| {
        Error::Unsupported(Unsupported::UnknownContainer {
            detail: e.to_string(),
        })
    })
}

// Returns the name of each symbol keyed by the address of the symbol.
//
// Section and file symbols are skipped, and so are names that start with `$` (e.g. the ARM mapping
// symbols). If several symbols have the same address, a global one is preferred over a
// local one. On ARM, the mode bit of a Thumb function address is cleared.
//
// `sections` contains the placement of the sections of a relocatable object. It is empty for other
// objects.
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
