//! Turns the wizard's choices of processor, instruction set and memory map into the settings of a
//! raw image.

use std::path::Path;

use kirin_app::memory::layout::{Backing, Block, Layout};
use kirin_core::raw_image::{RawImage, RawRegion, Target};

/// Returns the memory map a raw import starts with.
///
/// It is the whole file in one readable, executable region at address zero.
pub fn initial_layout(length: u64) -> Layout {
    Layout {
        version: 1,
        blocks: vec![Block {
            name: "image".into(),
            space: "ram".into(),
            start: 0,
            length,
            readable: true,
            writable: false,
            executable: true,
            backing: Backing::File {
                source: None,
                offset: 0,
                initialized: length,
            },
        }],
    }
}

/// Returns the regions a layout describes, as a raw image stores them.
pub fn regions(layout: &Layout) -> Vec<RawRegion> {
    layout
        .blocks
        .iter()
        .map(|block| {
            let (source, offset, initialized, volatile) = match &block.backing {
                Backing::File {
                    source,
                    offset,
                    initialized,
                } => (
                    source.clone(),
                    *offset,
                    (*initialized != block.length).then_some(*initialized),
                    false,
                ),
                Backing::Zero | Backing::Unavailable => (None, 0, Some(0), false),
                Backing::Mmio => (None, 0, Some(0), true),
            };
            RawRegion {
                name: block.name.clone(),
                offset,
                length: block.length,
                readable: block.readable,
                writable: block.writable,
                executable: block.executable,
                address: block.start,
                initialized,
                source,
                volatile,
            }
        })
        .collect()
}

/// Returns the raw image the choices describe, validated.
///
/// `mode` is 0 for Automatic, or 1 plus an index into the instruction sets of `target`.
/// `others` gives the length of each other file a region reads, by identity.
pub fn settings(
    path: &Path,
    length: u64,
    target: &Target,
    mode: usize,
    layout: Option<&Layout>,
    others: &dyn Fn(&str) -> Option<u64>,
) -> Result<RawImage, String> {
    let mut raw = RawImage::whole_file(&target.id, "", 0, length);
    if let Some(layout) = layout {
        raw.regions = regions(layout);
    }
    let sets = &target.instruction_sets;
    raw.isa = match mode {
        _ if sets.is_empty() => None,
        0 => Some(automatic_mode(path, &raw).into()),
        mode => sets.get(mode - 1).cloned(),
    };
    raw.validate_with(length, others)?;
    Ok(raw)
}

/// Returns the instruction set that the first code in the file looks like.
///
/// When the code gives no clear sign, it falls back to the processor's usual instruction set. It
/// reads at most 64 bytes of the file. Analysis still works out each function's mode, and this is
/// only where it starts.
fn automatic_mode(path: &Path, raw: &RawImage) -> &'static str {
    let code = raw
        .regions
        .iter()
        .filter(|region| region.executable && region.source.is_none())
        .filter(|region| region.file_length() > 0)
        .min_by_key(|region| region.address);
    let bytes = code.and_then(|region| {
        use std::io::{Read, Seek};
        let mut file = std::fs::File::open(path).ok()?;
        file.seek(std::io::SeekFrom::Start(region.offset)).ok()?;
        let mut bytes = Vec::with_capacity(64);
        file.take(64.min(region.file_length()))
            .read_to_end(&mut bytes)
            .ok()?;
        Some((bytes, region.address))
    });
    bytes
        .and_then(|(bytes, address)| {
            kirin_core::raw_image::guess_arm_mode(
                &bytes,
                address,
                raw.target.starts_with("ARM:BE:"),
            )
        })
        .unwrap_or_else(|| kirin_core::raw_image::default_arm_mode(&raw.target))
}

/// Returns true if the map is still the one it opened with: the whole file at zero.
pub fn untouched(layout: &Layout) -> bool {
    matches!(
        layout.blocks.as_slice(),
        [Block {
            start: 0,
            backing: Backing::File {
                source: None,
                offset: 0,
                ..
            },
            ..
        }]
    )
}

/// Returns true if every region from the imported file is where `address` places it.
pub fn placed_at(layout: &Layout, address: u64) -> bool {
    layout.blocks.iter().all(|block| match block.backing {
        Backing::File {
            source: None,
            offset,
            ..
        } => address.checked_add(offset) == Some(block.start),
        _ => true,
    })
}

/// Returns `layout` loaded at `address`.
///
/// Each region from the imported file moves to where `address` puts its offset.
pub fn placed(layout: &Layout, address: u64) -> Layout {
    let mut layout = layout.clone();
    for block in &mut layout.blocks {
        if let Backing::File {
            source: None,
            offset,
            ..
        } = block.backing
            && let Some(start) = address.checked_add(offset)
        {
            block.start = start;
        }
    }
    layout
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: &str, instruction_sets: &[&str]) -> Target {
        Target {
            id: id.into(),
            description: String::new(),
            deprecated: false,
            instruction_sets: instruction_sets.iter().map(|set| (*set).into()).collect(),
        }
    }

    fn no_others(_: &str) -> Option<u64> {
        None
    }

    #[test]
    fn the_map_becomes_the_regions() {
        let x86 = target("x86:LE:64:default:gcc", &[]);
        let layout = placed(&initial_layout(0x100), 0x2800);
        let raw = settings(
            Path::new("/nonexistent"),
            0x100,
            &x86,
            0,
            Some(&layout),
            &no_others,
        )
        .expect("valid");
        assert_eq!(raw.regions.len(), 1);
        assert_eq!(raw.regions[0].address, 0x2800);
        assert_eq!(raw.regions[0].initialized, None);
        assert_eq!(raw.isa, None);
    }

    #[test]
    fn zero_fill_reads_nothing() {
        let mut layout = initial_layout(0x100);
        layout.blocks[0].backing = Backing::Zero;
        let regions = regions(&layout);
        assert_eq!(regions[0].initialized, Some(0));
    }

    #[test]
    fn arm_stores_a_resolved_mode() {
        let arm = target("ARM:LE:32:v7:default", &["arm", "thumb"]);
        let raw = settings(
            Path::new("/nonexistent"),
            0x100,
            &arm,
            0,
            Some(&initial_layout(0x100)),
            &no_others,
        )
        .expect("valid");
        assert!(raw.isa.is_some(), "Automatic resolves to a named mode");
    }

    #[test]
    fn a_guess_applies_only_to_the_untouched_map() {
        let layout = initial_layout(0x100);
        assert!(untouched(&layout));
        assert!(placed_at(&layout, 0));
        let moved = placed(&layout, 0x8000000);
        assert!(!untouched(&moved));
        assert!(placed_at(&moved, 0x8000000));
        assert!(!placed_at(&moved, 0));
    }
}
