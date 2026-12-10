//! Loader configuration and memory map for headerless (raw) binaries.

use serde::{Deserialize, Serialize};

/// Loader configuration and memory map for a headerless (raw) binary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawImage {
    /// Target id, `processor:endian:size:variant:compiler`, as [`Target::id`] spells it.
    pub target: String,

    /// Instruction set chosen from [`Target::instruction_sets`], required where the target
    /// has any.
    pub isa: Option<String>,

    /// Content identity of the imported file.
    pub source_identity: String,

    /// Memory regions describing how file bytes or zero-fill are mapped.
    ///
    /// The initial entry point is stored separately in `AnalysisOptions::entry`.
    pub regions: Vec<RawRegion>,
}

/// One memory region of a raw image.
///
/// Regions may map any part of a file, omit parts, map the same bytes twice, or
/// add zero-filled memory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawRegion {
    pub name: String,

    /// File offset of the first byte of the region.
    pub offset: u64,
    pub length: u64,
    pub readable: bool,
    pub writable: bool,
    pub executable: bool,

    /// Load address of the first byte of the region.
    pub address: u64,

    /// Number of bytes read from `offset`, with the rest of the region zero-filled.
    ///
    /// If `None`, the whole region reads from the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initialized: Option<u64>,

    /// Content identity (`sha256:<hex>`) of the file that `offset` refers to.
    ///
    /// `None` means the imported file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,

    /// If true, the region is device memory whose reads and writes all take effect.
    ///
    /// The decompiler keeps every access to a volatile region instead of folding repeated
    /// reads or dropping writes that are never read back. Only a zero-filled region, which
    /// reads no file bytes, can be volatile.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub volatile: bool,
}

impl RawRegion {
    /// Creates a readable, executable region loading `length` bytes of the imported file.
    ///
    /// The bytes start at file `offset` and load at `address`.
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

    /// Returns the number of bytes this region reads from its file.
    pub fn file_length(&self) -> u64 {
        self.initialized.unwrap_or(self.length)
    }

    /// Returns the identity of the file this region reads, if it is not the imported file.
    pub fn other_source<'a>(&'a self, raw: &RawImage) -> Option<&'a str> {
        self.source
            .as_deref()
            .filter(|source| *source != raw.source_identity)
    }
}

impl RawImage {
    /// Creates an image that loads the whole imported file at `address`.
    ///
    /// The single region is named `image` and covers `length` bytes.
    pub fn whole_file(target: &str, source_identity: &str, address: u64, length: u64) -> Self {
        Self {
            target: target.into(),
            isa: None,
            source_identity: source_identity.into(),
            regions: vec![RawRegion::file("image", 0, length, address)],
        }
    }
}

/// Language that a raw image can be imported for, as the engine reports it.
///
/// ARM and Thumb share a language. The instruction set is chosen separately.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// Language id with its compiler, `processor:endian:size:variant:compiler`.
    pub id: String,

    /// Name of the processor, such as `ARM Cortex 32 little endian`.
    pub description: String,

    /// If true, the language is kept only for older programs and another one replaces it.
    pub deprecated: bool,

    /// Instruction sets the target switches between, such as `arm` and `thumb`.
    ///
    /// A raw import of such a target must name one of them.
    pub instruction_sets: Vec<String>,
}

impl Target {
    /// Returns the language id without the compiler, `processor:endian:size:variant`.
    pub fn language(&self) -> &str {
        language(&self.id)
    }
}

// Returns `processor:endian:size:variant`, without the compiler specification.
fn language(target: &str) -> &str {
    target
        .rsplit_once(':')
        .map_or(target, |(language, _)| language)
}

/// Targets the engine offers for raw images, sorted by description.
#[derive(Clone, Debug, Default)]
pub struct Targets(Vec<Target>);

impl Targets {
    /// Creates the catalog of `targets`, sorted by description.
    pub fn new(mut targets: Vec<Target>) -> Self {
        targets.sort_by_cached_key(|target| (target.description.to_lowercase(), target.id.clone()));
        Self(targets)
    }

    /// Returns the targets in catalog order.
    pub fn all(&self) -> &[Target] {
        &self.0
    }

    /// Returns the index of the target with language id `id`, compiler included.
    pub fn index(&self, id: &str) -> Option<usize> {
        self.0.iter().position(|target| target.id == id)
    }

    /// Returns indices of the targets matching `query`, best match first.
    ///
    /// Every word of the query must match the start of a word in the description or
    /// language id of an entry, such as `v7` or `LE` in `ARM:LE:32:v7`. Word order does not
    /// matter. Endianness may be abbreviated or spelled out, and common names such as
    /// `x86-64` or `arm64` stand for their processors.
    ///
    /// Matches are ranked by:
    ///
    /// - More whole-word matches first.
    /// - Current languages before deprecated ones.
    /// - Plainer entries with fewer words first, so `x86-64` lists the default variant
    ///   before compatibility modes.
    pub fn search(&self, query: &str) -> Vec<usize> {
        fn words(text: &str) -> Vec<String> {
            text.split(|c: char| !(c.is_alphanumeric() || c == '.' || c == '_'))
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase)
                .collect()
        }

        // Returns each query word with the spellings that may stand for it, typed spelling first.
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
                        // `ARM:LE:32:v7` is four words, as in the entries.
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
                    // The spelling typed (listed first) outranks its synonyms.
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

/// Guesses whether `bytes` at `address` are ARM (`"arm"`) or Thumb (`"thumb"`) code.
///
/// An ARM instruction word holds a condition in its top four bits, which is nearly
/// always "always" (`0xe`). Thumb code read as words seldom has that pattern. A start
/// that is not word aligned can only be Thumb. Reads at most 16 words.
///
/// # Returns
///
/// Returns `None` if the words are not clearly either, or if there are fewer than two.
pub fn guess_arm_mode(bytes: &[u8], address: u64, big_endian: bool) -> Option<&'static str> {
    if address % 4 == 2 {
        return Some("thumb");
    }
    let words: Vec<_> = bytes.as_chunks::<4>().0.iter().take(16).collect();

    if words.len() < 2 {
        return None;
    }
    let always = words
        .iter()
        .filter(|word| (if big_endian { word[0] } else { word[3] }) >> 4 == 0xe)
        .count();

    if always * 10 >= words.len() * 6 {
        Some("arm")
    } else if always * 10 <= words.len() * 2 {
        Some("thumb")
    } else {
        None
    }
}

/// Returns the instruction set an ARM `target` starts in without other evidence.
///
/// Cortex-M profiles and the "Thumb is default" variants start in `"thumb"`. Other
/// variants start in `"arm"`.
pub fn default_arm_mode(target: &str) -> &'static str {
    let variant = language(target).rsplit(':').next().unwrap_or("");
    if matches!(variant, "Cortex" | "v8-m" | "v8T") {
        "thumb"
    } else {
        "arm"
    }
}

impl RawImage {
    /// Returns the address width in bits from the language id of the target.
    ///
    /// Returns `None` if the target is not spelled `processor:endian:size:variant:compiler`.
    pub fn address_bits(&self) -> Option<u32> {
        self.target.split(':').nth(2)?.parse().ok()
    }

    /// Returns the sorted, unique identities of the other files that regions read.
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

    /// Checks an image that reads no other file against the `length` of the imported file.
    ///
    /// # Errors
    ///
    /// Returns the same messages as `validate_with`.
    pub fn validate(&self, length: u64) -> Result<(), &'static str> {
        self.validate_with(length, &|_| None)
    }

    /// Checks the image against the `length` of the imported file and of other files.
    ///
    /// `lengths` gives the length of each other file, or `None` when that file is
    /// unavailable. A region that reads no bytes may name an unavailable file.
    ///
    /// # Errors
    ///
    /// Returns a message for the user if:
    ///
    /// - The target id names no address width, or the file is empty.
    /// - No region is executable.
    /// - A region is unnamed or empty, or reads a file that is unavailable.
    /// - A volatile region reads file bytes.
    /// - A region lies outside its file or the address space.
    /// - Regions overlap.
    pub fn validate_with(
        &self,
        length: u64,
        lengths: &dyn Fn(&str) -> Option<u64>,
    ) -> Result<(), &'static str> {
        let bits = self
            .address_bits()
            .ok_or("Unsupported raw-image architecture")?;

        if length == 0 {
            return Err("The file is empty");
        }

        if self.regions.is_empty() {
            return Err("Add a memory region");
        }
        if !self.regions.iter().any(|region| region.executable) {
            return Err("Mark at least one memory region as executable");
        }
        let limit = (bits < 64).then(|| 1u64 << bits);
        let mut spans = Vec::new();

        for region in &self.regions {
            if region.name.trim().is_empty() || region.name.chars().any(char::is_control) {
                return Err("Enter a name for every memory region");
            }
            if region.length == 0 {
                return Err("Memory regions must not be empty");
            }
            if region.file_length() > region.length {
                return Err("A region cannot read more bytes from the file than it holds");
            }
            if region.volatile && region.file_length() > 0 {
                return Err("Only zero-filled memory regions can be volatile");
            }
            let file = match region.other_source(self) {
                None => length,
                Some(source) if region.file_length() == 0 => lengths(source).unwrap_or(0),
                Some(source) => {
                    lengths(source).ok_or("A region reads a file that is unavailable")?
                }
            };
            if region
                .offset
                .checked_add(region.file_length())
                .is_none_or(|end| end > file)
            {
                return Err("Region bytes must lie within the file");
            }
            let start = region.address;
            let end = start
                .checked_add(region.length)
                .ok_or("Memory range overflows the address space")?;
            if limit.is_some_and(|limit| end > limit) {
                return Err("Memory range exceeds the architecture's address space");
            }
            spans.push((start, end));
        }
        spans.sort_unstable();

        if spans.windows(2).any(|pair| pair[1].0 < pair[0].1) {
            return Err("Memory regions must not overlap");
        }

        Ok(())
    }

    /// Checks that `entry` can start analysis.
    ///
    /// # Errors
    ///
    /// Returns a message for the user unless `entry` lies in the file-backed part of an
    /// executable region and is aligned for the instruction set.
    pub fn validate_entry(&self, entry: u64) -> Result<(), &'static str> {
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
            return Err("The entry point must be in an executable region with bytes from a file");
        }

        if !entry.is_multiple_of(alignment) {
            return Err("The entry point is not aligned for the instruction set");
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
            raw.validate(0x10),
            Err("A region reads a file that is unavailable")
        );
        let lengths = |length| move |id: &str| (id == "sha256:rom").then_some(length);
        assert!(raw.validate_with(0x10, &lengths(0x40)).is_ok());
        assert_eq!(
            raw.validate_with(0x10, &lengths(0x3f)),
            Err("Region bytes must lie within the file")
        );

        // Naming the imported file is the same as naming none.
        raw.regions[1].source = Some("sha256:own".into());
        assert!(raw.other_sources().is_empty());
        assert_eq!(
            raw.validate(0x10),
            Err("Region bytes must lie within the file")
        );
    }

    #[test]
    fn regions_place_file_bytes_freely() {
        let mut raw = RawImage::whole_file("x86:LE:64:default:gcc", "", 0x8000, 0x20);
        raw.regions.push(RawRegion {
            executable: false,
            ..RawRegion::file("rodata", 0x20, 0x20, 0x8020)
        });
        assert!(raw.validate(0x40).is_ok());

        // Parts of the file may stay unmapped.
        assert!(raw.validate(0x41).is_ok());
        assert!(
            raw.validate(0x3f).is_err(),
            "bytes past the end of the file"
        );
        raw.regions[1].name = " ".into();
        assert!(raw.validate(0x40).is_err());

        // RAM elsewhere, and the same bytes mapped at a second address.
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
        assert!(raw.validate(0x40).is_ok());
        raw.regions[2].address = 0x8010;
        assert_eq!(raw.validate(0x40), Err("Memory regions must not overlap"));
        raw.regions[2].address = 0x1_0000;
        raw.regions[1].initialized = Some(0x1001);
        assert!(raw.validate(0x40).is_err());
        raw.regions[1].initialized = Some(0);

        // MMIO registers: zero-filled memory can be volatile, file bytes cannot.
        raw.regions[1].volatile = true;
        assert!(raw.validate(0x40).is_ok());
        raw.regions[1].initialized = Some(4);
        assert_eq!(
            raw.validate(0x40),
            Err("Only zero-filled memory regions can be volatile")
        );
        raw.regions[1].initialized = Some(0);
        raw.regions[0].executable = false;
        assert_eq!(
            raw.validate(0x40),
            Err("Mark at least one memory region as executable")
        );
        raw.regions.clear();
        assert_eq!(raw.validate(0x40), Err("Add a memory region"));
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
        assert!(raw.validate(16).is_ok());
        raw.regions[0].length = 17;
        assert!(raw.validate(17).is_err());
        assert!(raw.validate(0).is_err());
        raw.regions[0] = RawRegion::file("image", 0, 16, 0x4000);
        raw.target = "ARM:LE:32:v8:default".into();
        raw.isa = Some("thumb".into());
        assert!(raw.validate_entry(0x4001).is_err());
        assert!(raw.validate_entry(0x4002).is_ok());
        raw.target = "x86:LE:64:default:gcc".into();
        raw.isa = None;
        raw.regions[0] = RawRegion::file("image", 0, 1, u64::MAX);
        assert!(raw.validate(1).is_err());
    }

    // Returns a catalog of real engine targets, out of catalog order.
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
        assert!(raw.validate(0x100).is_ok());
        raw.regions[0].length = 0x101;
        assert!(raw.validate(0x101).is_err());
        raw.target = "6502".into();
        raw.regions[0].length = 0x100;
        assert_eq!(
            raw.validate(0x100),
            Err("Unsupported raw-image architecture")
        );
    }

    #[test]
    fn arm_mode_follows_condition_codes_alignment_and_profile() {
        let words =
            |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
        let arm = words(&[0xe92d_4010, 0xe1a0_4000, 0xe8bd_8010, 0xe12f_ff1e]);
        let thumb = words(&[0x4604_b510, 0xbd10_2000, 0x4770_4608, 0x2101_6800]);
        assert_eq!(guess_arm_mode(&arm, 0x1000, false), Some("arm"));
        assert_eq!(guess_arm_mode(&thumb, 0x1000, false), Some("thumb"));
        assert_eq!(guess_arm_mode(&arm, 0x1002, false), Some("thumb"));
        assert_eq!(guess_arm_mode(&arm[..4], 0x1000, false), None);
        assert_eq!(default_arm_mode("ARM:LE:32:v8-m:default"), "thumb");
        assert_eq!(default_arm_mode("ARM:LE:32:v7:default"), "arm");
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
