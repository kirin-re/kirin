//! Import descriptions of binaries without headers.
//!
//! A [`RawImage`] describes how to load a headerless binary (a raw image): its target,
//! instruction set, and memory regions. The user fills it in with the raw import wizard, choosing
//! a target from the [`Targets`] catalog.

use serde::{Deserialize, Serialize};

//
// MARK: Raw images
//

/// Settings for loading a binary without headers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawImage {
    /// ID of the [`Target`] in the form `processor:endian:size:variant:compiler`.
    pub target: String,

    /// Instruction set chosen from [`Target::instruction_sets`].
    ///
    /// Required if the target has instruction sets.
    pub isa: Option<String>,

    /// Content identity of the imported file.
    pub source_identity: String,

    /// Memory regions where file bytes or zeros are loaded.
    ///
    /// The initial entry point is stored separately in `AnalysisOptions::entry`.
    pub regions: Vec<RawRegion>,
}

/// One memory region of a raw image.
///
/// A region can map any part of a file, leave parts of it unmapped, map the same bytes twice,
/// or add zero-filled memory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawRegion {
    /// Name of the region. It must not be blank or contain control characters.
    pub name: String,

    /// Starting file offset of the region.
    pub offset: u64,
    /// Size of the region in memory in bytes.
    pub length: u64,
    /// If true, the region can be read.
    pub readable: bool,
    /// If true, the region can be written.
    pub writable: bool,
    /// If true, the region can contain code. An image needs at least one executable region.
    pub executable: bool,

    /// Starting load address of the region.
    pub address: u64,

    /// Number of bytes read from `offset`. The rest of the region is filled with zeros.
    ///
    /// If `None`, the whole region is read from the file.
    #[serde(default)]
    pub initialized: Option<u64>,

    /// Content identity (`sha256:<hex>`) of the file that the region's bytes come from.
    ///
    /// `None` means the imported file.
    #[serde(default)]
    pub source: Option<String>,

    /// If true, the region is device memory where every read and write has side effects.
    ///
    /// The decompiler does not fold repeated reads of a volatile region or drop writes that are
    /// never read back. Only a zero-filled region can be volatile, because it has no bytes from a
    /// file.
    #[serde(default)]
    pub volatile: bool,
}

impl RawRegion {
    /// Creates a readable and executable region with `length` bytes of the imported file.
    ///
    /// The bytes start at file `offset` and are loaded at `address`.
    pub fn file(name: &str, offset: u64, length: u64, address: u64) -> Self {
        Self {
            name: name.into(),
            offset,
            length,
            readable: true,
            writable: false,
            executable: true,
            address,
            initialized: None,
            source: None,
            volatile: false,
        }
    }

    /// Returns the number of bytes of this region that come from its file.
    pub fn file_length(&self) -> u64 {
        self.initialized.unwrap_or(self.length)
    }

    /// Returns the identity of the file that this region's bytes come from.
    ///
    /// Returns `None` if that is the imported file.
    pub fn other_source<'a>(&'a self, raw: &RawImage) -> Option<&'a str> {
        self.source
            .as_deref()
            .filter(|source| *source != raw.source_identity)
    }
}

impl RawImage {
    /// Creates an image that loads the whole imported file at `address`.
    ///
    /// The single region is named `image` and is `length` bytes long.
    pub fn whole_file(target: &str, source_identity: &str, address: u64, length: u64) -> Self {
        Self {
            target: target.into(),
            isa: None,
            source_identity: source_identity.into(),
            regions: vec![RawRegion::file("image", 0, length, address)],
        }
    }
}

//
// MARK: Target catalog
//

/// Language that the engine supports for importing a raw image.
///
/// ARM and Thumb share a language. The instruction set is chosen separately.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// Language ID including the compiler, in the form `processor:endian:size:variant:compiler`.
    pub id: String,

    /// Name of the processor as the engine describes it (e.g. `ARM Cortex 32 little
    /// endian`).
    pub description: String,

    /// If true, the language definition is deprecated in favor of another one.
    pub deprecated: bool,

    /// Instruction sets that code for this target can switch between (e.g. `arm` and
    /// `thumb`).
    ///
    /// A raw import of such a target must choose one of them.
    pub instruction_sets: Vec<String>,
}

impl Target {
    /// Returns the language ID without its compiler part.
    ///
    /// The result has the form `processor:endian:size:variant`.
    pub fn language(&self) -> &str {
        language(&self.id)
    }
}

// Returns `target` without its compiler specification.
fn language(target: &str) -> &str {
    target
        .rsplit_once(':')
        .map_or(target, |(language, _)| language)
}

/// Catalog of the targets for raw images. The targets are sorted by description.
#[derive(Clone, Debug, Default)]
pub struct Targets(Vec<Target>);

impl Targets {
    /// Creates the catalog of `targets` and sorts them by description.
    pub fn new(mut targets: Vec<Target>) -> Self {
        targets.sort_by_cached_key(|target| (target.description.to_lowercase(), target.id.clone()));
        Self(targets)
    }

    /// Returns the targets in catalog order.
    pub fn all(&self) -> &[Target] {
        &self.0
    }

    /// Returns the index of the target whose full language ID is `id`.
    ///
    /// The compiler is part of the language ID.
    pub fn index(&self, id: &str) -> Option<usize> {
        self.0.iter().position(|target| target.id == id)
    }

    /// Returns indices of the targets matching `query`.
    ///
    /// Results are ordered from best to worst match. Every query word must match the prefix of a
    /// word in an entry's description or language ID. For `ARM:LE:32:v7`, the words are `ARM`,
    /// `LE`, `32`, and `v7`. Word order does not
    /// matter. Endianness may be abbreviated or spelled out, and common names such as `x86-64` or
    /// `arm64` stand for their processors.
    ///
    /// Matches are ranked by:
    ///
    /// - More whole-word matches first.
    /// - Current languages before deprecated ones.
    /// - Plainer entries with fewer words first so that a search for `x86-64` lists the default
    ///   variant before compatibility modes.
    pub fn search(&self, query: &str) -> Vec<usize> {
        fn words(text: &str) -> Vec<String> {
            text.split(|c: char| !(c.is_alphanumeric() || c == '.' || c == '_'))
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase)
                .collect()
        }

        // Returns the spellings that may stand for `word`. The typed spelling comes first.
        fn alternatives(word: &str) -> Vec<Vec<String>> {
            let list = |items: &[&str]| vec![items.iter().map(|s| s.to_string()).collect()];

            match word {
                "le" => list(&["le", "little"]),
                "little" => list(&["little", "le"]),
                "be" => list(&["be", "big"]),
                "big" => list(&["big", "be"]),
                "arm64" => list(&["arm64", "aarch64"]),
                "amd64" | "x64" | "x86_64" | "x86-64" => {
                    vec![vec!["x86".into()], vec!["64".into()]]
                }
                "i386" | "i686" | "ia32" => vec![vec!["x86".into()], vec!["32".into()]],
                "ppc" => list(&["powerpc", "ppc"]),
                "risc-v" => list(&["riscv"]),
                _ => vec![vec![word.to_owned()]],
            }
        }
        let query: Vec<Vec<String>> = query
            .split_whitespace()
            .flat_map(|word| {
                let word = word.to_lowercase();

                match alternatives(&word).as_slice() {
                    [only] if only.len() == 1 && only[0] == word => {
                        // `ARM:LE:32:v7` is split into four words, the same way as the entries.
                        words(&word).iter().flat_map(|w| alternatives(w)).collect()
                    }
                    _ => alternatives(&word),
                }
            })
            .collect();

        if query.is_empty() {
            return (0..self.0.len()).collect();
        }
        let mut found: Vec<(usize, usize, bool, usize)> = self
            .0
            .iter()
            .enumerate()
            .filter_map(|(index, target)| {
                let haystack: Vec<String> = words(&target.description)
                    .into_iter()
                    .chain(words(target.language()))
                    .collect();
                let mut score = 0;

                for spellings in &query {
                    // The typed spelling (listed first) ranks above its synonyms.
                    let best = spellings
                        .iter()
                        .enumerate()
                        .filter_map(|(alternative, spelling)| {
                            haystack
                                .iter()
                                .filter_map(|word| {
                                    if word == spelling {
                                        Some(if alternative == 0 { 3 } else { 2 })
                                    } else if word.starts_with(spelling.as_str()) {
                                        Some(1)
                                    } else {
                                        None
                                    }
                                })
                                .max()
                        })
                        .max()?;
                    score += best;
                }
                Some((index, score, target.deprecated, haystack.len()))
            })
            .collect();
        found.sort_by_key(|&(index, score, deprecated, words)| {
            (std::cmp::Reverse(score), deprecated, words, index)
        });

        found.into_iter().map(|(index, ..)| index).collect()
    }
}

//
// MARK: Validation
//

/// Reason that a [`RawImage`] cannot be loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RawImageProblem {
    /// The target ID does not contain an address width.
    UnsupportedTarget,
    /// The imported file is empty.
    EmptyFile,
    /// The image has no memory regions.
    NoRegions,
    /// No memory region is executable.
    NoExecutableRegion,
    /// A memory region has an empty name or a name with control characters.
    UnnamedRegion,
    /// A memory region has a length of 0.
    EmptyRegion,
    /// A memory region reads more bytes from its file than its length.
    FileBytesExceedRegion,
    /// A volatile memory region reads bytes from a file.
    VolatileFileBytes,
    /// A memory region reads bytes from a file that is unavailable.
    SourceUnavailable,
    /// A memory region reads bytes past the end of its file.
    OutsideFile,
    /// A memory region extends past the target's address space.
    OutsideAddressSpace,
    /// Two memory regions overlap.
    Overlap,
}

/// Reason that an address cannot be the entry point of a [`RawImage`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryPointProblem {
    /// The address is not in the file bytes of an executable region.
    NotExecutable,
    /// The address is not aligned for the instruction set.
    Misaligned,
}

impl RawImage {
    /// Returns the address width in bits from the target's language ID.
    ///
    /// Returns `None` if the target is not spelled `processor:endian:size:variant:compiler`.
    pub fn address_bits(&self) -> Option<u32> {
        self.target.split(':').nth(2)?.parse().ok()
    }

    /// Returns the content identities of any additional source files referenced by regions.
    ///
    /// The result is sorted and unique.
    pub fn other_sources(&self) -> Vec<&str> {
        let mut sources: Vec<&str> = self
            .regions
            .iter()
            .filter_map(|region| region.other_source(self))
            .collect();
        sources.sort_unstable();
        sources.dedup();
        sources
    }

    /// Checks the image against the `length` of the imported file and of other files.
    ///
    /// `lengths` returns the length of each other file, or `None` if the file is unavailable. A
    /// region with no file bytes may have an unavailable file as its source.
    ///
    /// # Errors
    ///
    /// Returns a [`RawImageProblem`] if:
    ///
    /// - The target ID has no address width, or the imported file is empty.
    /// - The image has no regions.
    /// - No region is executable.
    /// - A region is unnamed or empty, or its file is unavailable.
    /// - A volatile region has bytes from a file.
    /// - A region lies outside its file or the address space.
    /// - Regions overlap.
    pub fn validate_with(
        &self,
        length: u64,
        lengths: &dyn Fn(&str) -> Option<u64>,
    ) -> Result<(), RawImageProblem> {
        let bits = self
            .address_bits()
            .ok_or(RawImageProblem::UnsupportedTarget)?;

        if length == 0 {
            return Err(RawImageProblem::EmptyFile);
        }

        if self.regions.is_empty() {
            return Err(RawImageProblem::NoRegions);
        }
        if !self.regions.iter().any(|region| region.executable) {
            return Err(RawImageProblem::NoExecutableRegion);
        }
        let limit = (bits < 64).then(|| 1u64 << bits);
        let mut spans = Vec::new();

        for region in &self.regions {
            if region.name.trim().is_empty() || region.name.chars().any(char::is_control) {
                return Err(RawImageProblem::UnnamedRegion);
            }
            if region.length == 0 {
                return Err(RawImageProblem::EmptyRegion);
            }
            if region.file_length() > region.length {
                return Err(RawImageProblem::FileBytesExceedRegion);
            }
            if region.volatile && region.file_length() > 0 {
                return Err(RawImageProblem::VolatileFileBytes);
            }
            let file = match region.other_source(self) {
                None => length,
                Some(source) if region.file_length() == 0 => lengths(source).unwrap_or(0),
                Some(source) => lengths(source).ok_or(RawImageProblem::SourceUnavailable)?,
            };
            if region
                .offset
                .checked_add(region.file_length())
                .is_none_or(|end| end > file)
            {
                return Err(RawImageProblem::OutsideFile);
            }
            let start = region.address;
            let end = start
                .checked_add(region.length)
                .ok_or(RawImageProblem::OutsideAddressSpace)?;
            if limit.is_some_and(|limit| end > limit) {
                return Err(RawImageProblem::OutsideAddressSpace);
            }
            spans.push((start, end));
        }
        spans.sort_unstable();

        if spans.windows(2).any(|pair| pair[1].0 < pair[0].1) {
            return Err(RawImageProblem::Overlap);
        }

        Ok(())
    }

    /// Checks that `entry` can start analysis.
    ///
    /// # Errors
    ///
    /// Returns an [`EntryPointProblem`] unless `entry` lies in the file-backed part of an
    /// executable region and is aligned for the instruction set.
    pub fn validate_entry(&self, entry: u64) -> Result<(), EntryPointProblem> {
        let language = self.target.as_str();

        let alignment = if language.starts_with("ARM:") && self.isa.as_deref() == Some("thumb") {
            2
        } else if language.starts_with("ARM:")
            || language.starts_with("AARCH64:")
            || language.starts_with("MIPS:")
            || language.starts_with("PowerPC:")
        {
            4
        } else if language.starts_with("RISCV:") {
            2
        } else {
            1
        };

        if !self.regions.iter().any(|region| {
            region.executable
                && entry
                    .checked_sub(region.address)
                    .is_some_and(|delta| delta < region.file_length())
        }) {
            return Err(EntryPointProblem::NotExecutable);
        }

        if !entry.is_multiple_of(alignment) {
            return Err(EntryPointProblem::Misaligned);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regions_from_other_files_are_checked_against_those_files() {
        let mut raw = RawImage::whole_file("x86:LE:64:default:gcc", "sha256:own", 0x1000, 0x10);
        raw.regions.push(RawRegion {
            executable: false,
            source: Some("sha256:rom".into()),
            ..RawRegion::file("rom", 0, 0x40, 0x9000)
        });
        assert_eq!(raw.other_sources(), ["sha256:rom"]);
        assert_eq!(
            raw.validate_with(0x10, &|_| None),
            Err(RawImageProblem::SourceUnavailable)
        );
        let lengths = |length| move |id: &str| (id == "sha256:rom").then_some(length);
        assert!(raw.validate_with(0x10, &lengths(0x40)).is_ok());
        assert_eq!(
            raw.validate_with(0x10, &lengths(0x3f)),
            Err(RawImageProblem::OutsideFile)
        );

        // Setting the imported file as the source is the same as setting no source.
        raw.regions[1].source = Some("sha256:own".into());
        assert!(raw.other_sources().is_empty());
        assert_eq!(
            raw.validate_with(0x10, &|_| None),
            Err(RawImageProblem::OutsideFile)
        );
    }

    #[test]
    fn regions_place_file_bytes_freely() {
        let mut raw = RawImage::whole_file("x86:LE:64:default:gcc", "", 0x8000, 0x20);
        raw.regions.push(RawRegion {
            executable: false,
            ..RawRegion::file("rodata", 0x20, 0x20, 0x8020)
        });
        assert!(raw.validate_with(0x40, &|_| None).is_ok());

        // Parts of the file may be left unmapped.
        assert!(raw.validate_with(0x41, &|_| None).is_ok());
        assert!(
            raw.validate_with(0x3f, &|_| None).is_err(),
            "bytes past the end of the file"
        );
        raw.regions[1].name = " ".into();
        assert!(raw.validate_with(0x40, &|_| None).is_err());

        // Region 1 becomes RAM. A new region maps the same file bytes at a second address.
        raw.regions[1] = RawRegion {
            initialized: Some(0),
            writable: true,
            executable: false,
            ..RawRegion::file("ram", 0, 0x1000, 0x2000_0000)
        };
        raw.regions.push(RawRegion {
            executable: false,
            ..RawRegion::file("mirror", 0, 0x20, 0x1_0000)
        });
        assert!(raw.validate_with(0x40, &|_| None).is_ok());
        raw.regions[2].address = 0x8010;
        assert_eq!(
            raw.validate_with(0x40, &|_| None),
            Err(RawImageProblem::Overlap)
        );
        raw.regions[2].address = 0x1_0000;
        raw.regions[1].initialized = Some(0x1001);
        assert!(raw.validate_with(0x40, &|_| None).is_err());
        raw.regions[1].initialized = Some(0);

        // MMIO registers. Zero-filled memory can be volatile, but file bytes cannot.
        raw.regions[1].volatile = true;
        assert!(raw.validate_with(0x40, &|_| None).is_ok());
        raw.regions[1].initialized = Some(4);
        assert_eq!(
            raw.validate_with(0x40, &|_| None),
            Err(RawImageProblem::VolatileFileBytes)
        );
        raw.regions[1].initialized = Some(0);
        raw.regions[0].executable = false;
        assert_eq!(
            raw.validate_with(0x40, &|_| None),
            Err(RawImageProblem::NoExecutableRegion)
        );
        raw.regions.clear();
        assert_eq!(
            raw.validate_with(0x40, &|_| None),
            Err(RawImageProblem::NoRegions)
        );
    }

    #[test]
    fn entry_points_need_code_from_a_file() {
        let mut raw = RawImage::whole_file("x86:LE:64:default:gcc", "", 0x8000, 0x20);
        raw.regions.push(RawRegion {
            initialized: Some(0),
            ..RawRegion::file("ram", 0, 0x1000, 0x2000_0000)
        });
        raw.regions.push(RawRegion {
            executable: false,
            ..RawRegion::file("mirror", 0, 0x20, 0x1_0000)
        });
        assert!(raw.validate_entry(0x8000).is_ok());
        assert!(raw.validate_entry(0x2000_0000).is_err(), "zero fill");
        assert!(raw.validate_entry(0x1_0000).is_err(), "not executable");
        assert!(raw.validate_entry(0x8020).is_err(), "past the region");
    }

    #[test]
    fn validates_address_width_extent_and_instruction_alignment() {
        let mut raw = RawImage::whole_file("x86:LE:32:default:gcc", "", 0xfffffff0, 16);
        assert!(raw.validate_with(16, &|_| None).is_ok());
        raw.regions[0].length = 17;
        assert!(raw.validate_with(17, &|_| None).is_err());
        assert!(raw.validate_with(0, &|_| None).is_err());
        raw.regions[0] = RawRegion::file("image", 0, 16, 0x4000);
        raw.target = "ARM:LE:32:v8:default".into();
        raw.isa = Some("thumb".into());
        assert!(raw.validate_entry(0x4001).is_err());
        assert!(raw.validate_entry(0x4002).is_ok());
        raw.target = "x86:LE:64:default:gcc".into();
        raw.isa = None;
        raw.regions[0] = RawRegion::file("image", 0, 1, u64::MAX);
        assert!(raw.validate_with(1, &|_| None).is_err());
    }

    // Returns a catalog of real engine targets, which `Targets::new` then sorts.
    fn catalog() -> Targets {
        let target = |description: &str, id: &str, deprecated| Target {
            id: id.into(),
            description: description.into(),
            deprecated,
            instruction_sets: if id.starts_with("ARM:") {
                vec!["arm".into(), "thumb".into()]
            } else {
                Vec::new()
            },
        };
        Targets::new(vec![
            target("Intel/AMD 64-bit x86", "x86:LE:64:default:gcc", false),
            target(
                "Intel/AMD 64-bit x86 in 32-bit compatibility mode (long mode off)",
                "x86:LE:64:compat32:gcc",
                false,
            ),
            target("Intel/AMD 32-bit x86", "x86:LE:32:default:gcc", false),
            target(
                "Generic ARM/Thumb v7 little endian",
                "ARM:LE:32:v7:default",
                false,
            ),
            target(
                "Generic ARM/Thumb v7 big endian",
                "ARM:BE:32:v7:default",
                false,
            ),
            target(
                "Generic ARM/Thumb v8 little endian",
                "ARM:LE:32:v8:default",
                false,
            ),
            target(
                "ARM Cortex / Thumb little endian",
                "ARM:LE:32:Cortex:default",
                false,
            ),
            target(
                "Generic ARM64 v8.5-A LE instructions, LE data, missing some 8.5 vector",
                "AARCH64:LE:64:v8A:default",
                false,
            ),
            target(
                "MIPS32 32-bit addresses, big endian, with mips16e",
                "MIPS:BE:32:default:default",
                false,
            ),
            target(
                "MIPS32 32-bit addresses, little endian, with mips16e",
                "MIPS:LE:32:default:default",
                false,
            ),
            target(
                "RISC-V 64 little general purpose compressed",
                "RISCV:LE:64:RV64GC:gcc",
                true,
            ),
            target(
                "6502 Microcontroller Family",
                "6502:LE:16:default:default",
                false,
            ),
        ])
    }

    #[test]
    fn catalog_lists_by_description_and_finds_targets_by_id() {
        let targets = catalog();
        let descriptions: Vec<_> = targets.all().iter().map(|t| &t.description).collect();
        assert!(descriptions.is_sorted_by_key(|d| d.to_lowercase()));
        let riscv = targets.index("RISCV:LE:64:RV64GC:gcc").unwrap();
        assert_eq!(targets.all()[riscv].language(), "RISCV:LE:64:RV64GC");
        assert!(targets.index("RISCV:LE:64:RV64GC:default").is_none());
    }

    #[test]
    fn small_address_spaces_bound_the_regions() {
        let mut raw = RawImage::whole_file("6502:LE:16:default:default", "", 0xff00, 0x100);
        assert!(raw.validate_with(0x100, &|_| None).is_ok());
        raw.regions[0].length = 0x101;
        assert!(raw.validate_with(0x101, &|_| None).is_err());
        raw.target = "6502".into();
        raw.regions[0].length = 0x100;
        assert_eq!(
            raw.validate_with(0x100, &|_| None),
            Err(RawImageProblem::UnsupportedTarget)
        );
    }

    #[test]
    fn search_matches_words_in_any_order_with_endianness_synonyms() {
        let targets = catalog();
        let ids = |query: &str| -> Vec<&str> {
            targets
                .search(query)
                .into_iter()
                .map(|i| targets.all()[i].id.as_str())
                .collect()
        };

        for query in ["v7 le", "arm little v7", "le v7 arm", "ARM:LE:32:v7"] {
            assert!(
                ids(query).contains(&"ARM:LE:32:v7:default"),
                "{query}: {:?}",
                ids(query)
            );
        }
        assert!(!ids("v7 le").contains(&"ARM:BE:32:v7:default"));
        let little = ids("arm little");
        assert!(little[0].starts_with("ARM:LE:"), "{little:?}");
        assert!(!little.contains(&"ARM:BE:32:v7:default"));
        assert_eq!(ids("x86-64").first(), Some(&"x86:LE:64:default:gcc"));
        assert!(ids("arm64").iter().all(|id| id.starts_with("AARCH64:")));
        assert!(ids("mips big").iter().all(|id| id.starts_with("MIPS:BE")));
        assert_eq!(
            targets.search(" "),
            (0..targets.all().len()).collect::<Vec<_>>()
        );
        assert!(targets.search("no such processor").is_empty());
    }
}
