//! A file as its loader reads it, before any analysis: the object's memory
//! map, symbols, imports and exports (`container`, `segment_memory`,
//! `linkage`, `data_evidence`), a relocatable object's layout
//! (`relocatable`), a static library's members (`archive`), a raw image's
//! regions (`raw_image`) and a linked ELF's unwind table (`unwind`).
pub mod archive;
pub(crate) mod container;
mod data_evidence;
mod linkage;
pub(crate) mod raw_image;
pub(crate) mod relocatable;
mod segment_memory;
pub(crate) mod unwind;
use crate::{
    Cancellation, Error, Kuna, Result,
    engine::{input, wire},
    source,
};
use kirin_model::program::Program;
use std::{ffi::OsStr, path::Path};

impl Kuna {
    /// The identity a member of the archive at `archive` will have.
    pub fn member_identity(archive: &Path, selector: &str) -> Result<String> {
        Ok(archive::identity(&kirin_model::program::ArchiveMember {
            archive: source::identity(archive, &Cancellation::default())?,
            selector: selector.into(),
        }))
    }
    pub fn raw_image_identity(raw: &kirin_model::raw_image::RawImage) -> Result<String> {
        raw_image::identity(raw)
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
    /// Whether `input` starts with a container format's header (ELF, PE,
    /// Mach-O, COFF, archives and others the object reader knows), read from
    /// its first bytes only. A file without one is a headerless image and
    /// needs a raw-image interpretation before it can be analyzed.
    pub fn has_container_header(input: &Path) -> Result<bool> {
        container::has_header(input)
    }
    pub fn image_identity(input: &Path) -> Result<String> {
        source::identity(input, &Cancellation::default())
    }
}

/// The object in `source`, or its member `member` when it is a static
/// library, with the engine's layout when it is relocatable.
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
