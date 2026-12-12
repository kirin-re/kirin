//! Code for signature requests.
//!
//! The engine reads the code for signature requests here, from the object file of the loaded
//! program or from the regions of its memory map.
//!
//! For both requests, the engine builds a listing seeded with the function starts of the caller and
//! reads function bytes. For an object file, both come from the constructors that the load-time
//! passes use. A memory map has no object file. Its listing is the headerless one that raw
//! discovery builds over its executable regions, and its bytes come from the loaded view.

use crate::decompile::Session;
use kuna_analysis::fid::kirin_fid::{self, Fingerprint};
use kuna_analysis::flirt::Image;
use kuna_analysis::kuna_imageview::{ImageRegion, ImageView, MappedView};
use kuna_analysis::listing::{Listing, ListingDetail, WalkPlan};
use kuna_console::engine::ConsoleProgram;
use object::{Object, ObjectSection};
use std::rc::Rc;

/// Code of the loaded program.
pub enum Code<'a> {
    Object(Box<object::File<'a>>),
    Map(MappedView<'a>),
}

/// Runs `work` over the code of the program loaded in `session`.
///
/// # Errors
///
/// Returns an error if the program file cannot be read or parsed again.
pub fn read<R>(session: &Session, work: impl FnOnce(&Code<'_>) -> R) -> Result<R, String> {
    if session.memory_map() {
        let view = session
            .program()
            .image_view()
            .expect("a loaded memory map keeps its image view");
        return Ok(work(&Code::Map(view)));
    }
    let binary = session.binary();
    let bytes = std::fs::read(binary).map_err(|e| format!("{binary}: {e}"))?;
    let raw = kuna_analysis::loadimage_object::parse_object(&bytes)
        .map_err(|e| format!("{binary}: {e}"))?;
    // A relocatable object is placed at the addresses of the loaded image, as the load-time passes
    // see it.
    let view = kuna_analysis::loader::kuna_relocrebase::rebased_view(&raw, &bytes);
    let (file, _) = kuna_analysis::loader::kuna_relocrebase::select(raw, &bytes, &view);
    Ok(work(&Code::Object(Box::new(file))))
}

impl Code<'_> {
    /// Builds the partition-only listing seeded with `starts`.
    ///
    /// The extent of each function ends at the next start, so the starts of the caller split the
    /// code the same way that discovery splits it with its own starts.
    pub fn listing(&self, prog: &ConsoleProgram, starts: &[u64]) -> Listing {
        let arch = prog.arch();
        match self {
            Code::Object(file) => Listing::build_with_meta_planned_without_image(
                file,
                arch,
                arch.translate(),
                starts,
                &[],
                &[],
                ListingDetail::PARTITION_ONLY,
                &WalkPlan::from_env(arch),
            ),
            Code::Map(view) => {
                let space = arch
                    .manage()
                    .get_default_code_space()
                    .expect("a loaded memory map has a code space");
                Listing::build_raw(
                    arch,
                    arch.translate(),
                    &Rc::clone(space),
                    &ranges(view, |region| region.code),
                    starts,
                    ListingDetail::PARTITION_ONLY,
                )
            }
        }
    }

    /// Computes the function-ID hashes of the function at `entry` the same way the pass of the
    /// engine computes them for this kind of code.
    ///
    /// # Errors
    ///
    /// Returns the reason why the function cannot be hashed (e.g. `too_short`).
    pub fn fingerprint(
        &self,
        listing: &Listing,
        prog: &ConsoleProgram,
        entry: u64,
    ) -> Result<Fingerprint, &'static str> {
        match self {
            Code::Object(_) => kirin_fid::fingerprint_function(listing, prog.arch(), entry),
            Code::Map(_) => kirin_fid::fingerprint_raw_function(listing, prog.arch(), entry),
        }
    }

    /// Returns the bytes by address, as FLIRT matching reads them.
    pub fn image(&self) -> Image<'_> {
        match self {
            Code::Object(file) => Image::new(file),
            Code::Map(view) => Image::kirin_from_view(view),
        }
    }

    /// Returns the `(start, end)` of every mapped range.
    pub fn mapped(&self) -> Vec<(u64, u64)> {
        match self {
            Code::Object(file) => file
                .sections()
                .filter(|s| s.address() != 0 && s.size() != 0)
                .map(|s| (s.address(), s.address().saturating_add(s.size())))
                .collect(),
            Code::Map(view) => ranges(view, |_| true),
        }
    }

    /// Returns the object file format, or `None` for a memory map.
    pub fn format(&self) -> Option<object::BinaryFormat> {
        match self {
            Code::Object(file) => Some(file.format()),
            Code::Map(_) => None,
        }
    }

    pub fn architecture(&self) -> object::Architecture {
        match self {
            Code::Object(file) => file.architecture(),
            Code::Map(view) => view.architecture(),
        }
    }

    pub fn is_little_endian(&self) -> bool {
        match self {
            Code::Object(file) => file.is_little_endian(),
            Code::Map(view) => view.is_little_endian(),
        }
    }
}

// Returns the `(start, end)` of every non-empty region of `view` that is `wanted`.
fn ranges(view: &MappedView<'_>, wanted: impl Fn(&ImageRegion<'_>) -> bool) -> Vec<(u64, u64)> {
    view.regions()
        .into_iter()
        .filter(|region| region.size != 0 && wanted(region))
        .map(|region| (region.address, region.address.saturating_add(region.size)))
        .collect()
}
