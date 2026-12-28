//! Memory layout overlay applied on top of a loaded container image.
//!
//! When the user edits memory regions in a container binary, the engine still loads the original
//! file so that symbols, debug info, relocations, imports, and ABI metadata are preserved.
//! Installing the overlay in `Observer::before_analyses` wraps the translator's [`LoadImage`]
//! before `readonly_ranges` and the load-time analysis passes run.

use kirin_engine_protocol::{Backing, Input, Region};
use kuna_base::address::{Address, RangeList};
use kuna_base::error::{KunaError, KunaResult};
use kuna_base::space::AddrSpace;
use kuna_console::kirin_observer::{self, Observer};
use kuna_decomp::architecture::Architecture;
use kuna_sleigh::loadimage::{
    FixupCoverage, ImageBytes, LoadImage, LoadImageFunc, LoadImageSection, section_flags,
};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Debug)]
struct OverlayRegion {
    start: u64,
    end: u64,
    bytes: Option<Arc<[u8]>>,
    write: bool,
    execute: bool,
}

/// Read-only snapshot of edited primary-space regions ready to wrap a [`LoadImage`].
#[derive(Debug)]
pub struct OverlayBytes {
    regions: Vec<OverlayRegion>,
}

impl OverlayBytes {
    /// Reads all file-backed regions from disk and validates bounds.
    ///
    /// # Errors
    ///
    /// Returns an error if a file cannot be read or a region overflows the address space.
    pub fn from_protocol(regions: &[Region]) -> Result<Self, String> {
        let mut out = Vec::with_capacity(regions.len());
        for region in regions {
            let (length, bytes) = match &region.backing {
                Backing::File {
                    path,
                    offset,
                    length,
                } => (
                    *length,
                    Some(crate::input::file_bytes(path, *offset, *length)?),
                ),
                Backing::Zero { length, .. } => (*length, None),
            };
            let end = region.address.checked_add(length).ok_or_else(|| {
                format!("region at 0x{:x} overflows address space", region.address)
            })?;
            out.push(OverlayRegion {
                start: region.address,
                end,
                bytes,
                write: region.write,
                execute: region.execute,
            });
        }
        out.sort_by_key(|region| region.start);
        Ok(Self { regions: out })
    }

    /// Loads `input.memory_overrides` when present.
    pub fn for_input(input: &Input) -> Result<Option<Arc<Self>>, String> {
        input
            .memory_overrides
            .as_deref()
            .map(Self::from_protocol)
            .transpose()
            .map(|opt| opt.map(Arc::new))
    }

    fn region_at(&self, address: u64) -> Option<&OverlayRegion> {
        let index = self
            .regions
            .partition_point(|region| region.start <= address)
            .checked_sub(1)?;
        let region = &self.regions[index];
        (address < region.end).then_some(region)
    }
}

impl ImageBytes for OverlayBytes {
    fn fill_span(&self, dst: &mut [u8], start: u64) -> usize {
        if dst.is_empty() {
            return 0;
        }
        if self.region_at(start).is_none() {
            return dst.len();
        }
        let mut written = 0usize;
        while written < dst.len() {
            let Some(address) = start.checked_add(written as u64) else {
                dst[written..].fill(0);
                break;
            };
            let Some(region) = self.region_at(address) else {
                let next_start = self
                    .regions
                    .iter()
                    .find(|candidate| candidate.start > address)
                    .map_or(u64::MAX, |candidate| candidate.start);
                let gap =
                    (next_start.saturating_sub(address)).min((dst.len() - written) as u64) as usize;
                dst[written..written + gap].fill(0);
                written += gap;
                continue;
            };
            let available = (region.end - address).min((dst.len() - written) as u64) as usize;
            match &region.bytes {
                Some(bytes) => {
                    let offset = (address - region.start) as usize;
                    dst[written..written + available]
                        .copy_from_slice(&bytes[offset..offset + available]);
                }
                None => dst[written..written + available].fill(0),
            }
            written += available;
        }
        0
    }

    fn mapped_covers(&self, lo: u64, hi: u64) -> bool {
        if lo >= hi {
            return lo == hi;
        }
        let mut cursor = lo;
        while cursor < hi {
            let Some(region) = self.region_at(cursor) else {
                return false;
            };
            cursor = region.end;
        }
        true
    }
}

struct OverlayLoadImage {
    inner: Box<dyn LoadImage>,
    bytes: Arc<OverlayBytes>,
    space: Option<Rc<AddrSpace>>,
}

impl LoadImage for OverlayLoadImage {
    fn is_elf_exported_function(&self, entry: &Address) -> bool {
        self.inner.is_elf_exported_function(entry)
    }

    fn fixup_coverage(&self) -> FixupCoverage {
        self.inner.fixup_coverage()
    }

    fn is_interposable_function(&self, entry: &Address) -> bool {
        self.inner.is_interposable_function(entry)
    }

    fn is_elf_import_entry(&self, entry: &Address) -> bool {
        self.inner.is_elf_import_entry(entry)
    }

    fn is_elf_import_slot(&self, entry: &Address) -> bool {
        self.inner.is_elf_import_slot(entry)
    }

    fn is_unresolved_fixup(&self, addr: &Address, size: u32) -> bool {
        self.inner.is_unresolved_fixup(addr, size)
    }

    fn arm_vfp_args(&self) -> bool {
        self.inner.arm_vfp_args()
    }

    fn float_arg_registers(&self) -> Option<bool> {
        self.inner.float_arg_registers()
    }

    fn float_hardware(&self) -> Option<bool> {
        self.inner.float_hardware()
    }

    fn callee_extends_returns(&self) -> Option<bool> {
        self.inner.callee_extends_returns()
    }

    fn built_by_clang(&self) -> bool {
        self.inner.built_by_clang()
    }

    fn get_file_name(&self) -> &str {
        self.inner.get_file_name()
    }

    fn load_fill(&mut self, ptr: &mut [u8], addr: &Address) -> KunaResult<()> {
        if self.bytes.fill_span(ptr, addr.get_offset()) == 0 {
            Ok(())
        } else {
            Err(KunaError::data_unavail(format!(
                "address 0x{:x} is not mapped in the edited memory layout",
                addr.get_offset()
            )))
        }
    }

    fn supplied_bytes(&self, addr: &Address, size: u32) -> Option<bool> {
        let start = addr.get_offset();
        let end = start.checked_add(u64::from(size))?;
        Some(self.bytes.mapped_covers(start, end))
    }

    fn backing_segment_flags(&self, offset: u64) -> Option<u32> {
        let region = self.bytes.region_at(offset)?;
        let mut flags = if region.execute {
            section_flags::CODE
        } else {
            section_flags::DATA
        };
        if !region.write {
            flags |= section_flags::READONLY;
        }
        Some(flags)
    }

    fn open_symbols(&self) {
        self.inner.open_symbols();
    }

    fn close_symbols(&self) {
        self.inner.close_symbols();
    }

    fn get_next_symbol(&self, record: &mut LoadImageFunc) -> bool {
        self.inner.get_next_symbol(record)
    }

    fn open_section_info(&self) {
        self.inner.open_section_info();
    }

    fn close_section_info(&self) {
        self.inner.close_section_info();
    }

    fn get_next_section(&self, record: &mut LoadImageSection) -> bool {
        self.inner.get_next_section(record)
    }

    fn get_segments(&self) -> Vec<(u64, u64, u32)> {
        self.bytes
            .regions
            .iter()
            .map(|region| {
                let mut flags = if region.execute {
                    section_flags::CODE
                } else {
                    section_flags::DATA
                };
                if !region.write {
                    flags |= section_flags::READONLY;
                }
                (region.start, region.end - region.start, flags)
            })
            .collect()
    }

    fn kuna_section_names(&self) -> Vec<(u64, u64, String)> {
        self.inner.kuna_section_names()
    }

    fn inaccessible_segments(&self) -> Vec<(u64, u64)> {
        self.inner.inaccessible_segments()
    }

    fn shared_bytes(&self) -> Option<Arc<dyn ImageBytes>> {
        Some(Arc::clone(&self.bytes) as Arc<dyn ImageBytes>)
    }

    fn get_readonly(&self, list: &mut RangeList) {
        let Some(space) = self.space.as_ref() else {
            self.inner.get_readonly(list);
            return;
        };
        for region in &self.bytes.regions {
            if !region.write && region.end > region.start {
                list.insert_range(Rc::clone(space), region.start, region.end - 1);
            }
        }
    }

    fn get_arch_type(&self) -> Vec<u8> {
        self.inner.get_arch_type()
    }

    fn adjust_vma(&mut self, adjust: i64) {
        self.inner.adjust_vma(adjust);
    }
}

/// Replaces `arch`'s loader with an overlay backed by `bytes`.
///
/// The original container loader is retained inside the wrapper so that symbols, imports, debug
/// metadata, and ABI flags remain intact.
pub fn install_on_arch(arch: &Architecture, bytes: Arc<OverlayBytes>) {
    let manage = arch.manage();
    let space = manage
        .get_default_data_space()
        .or_else(|| manage.get_default_code_space())
        .cloned();
    let loader_rc = arch.translate().loader_rc();
    let mut slot = loader_rc.borrow_mut();
    let placeholder: Box<dyn LoadImage> = Box::new(EmptyLoader);
    let inner = std::mem::replace(&mut *slot, placeholder);
    *slot = Box::new(OverlayLoadImage {
        inner,
        bytes,
        space,
    });
}

struct OverlayObserver(Arc<OverlayBytes>);

impl Observer for OverlayObserver {
    fn before_analyses(&self, arch: &Architecture) {
        install_on_arch(arch, Arc::clone(&self.0));
    }
}

/// Runs `f` with `input.memory_overrides` installed as a `kirin_observer` hook.
pub fn with_observer<T>(input: &Input, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let Some(bytes) = OverlayBytes::for_input(input)? else {
        return f();
    };
    kirin_observer::install(Some(Rc::new(OverlayObserver(bytes))));
    let result = f();
    kirin_observer::install(None);
    result
}

struct EmptyLoader;

impl LoadImage for EmptyLoader {
    fn get_file_name(&self) -> &str {
        ""
    }

    fn load_fill(&mut self, _ptr: &mut [u8], _addr: &Address) -> KunaResult<()> {
        Err(KunaError::data_unavail("loader replaced"))
    }

    fn get_arch_type(&self) -> Vec<u8> {
        Vec::new()
    }

    fn adjust_vma(&mut self, _adjust: i64) {}
}
