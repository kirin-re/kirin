//! Explicit interpretation of a headerless byte image. Addresses are byte addresses.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawImage {
    pub target: String,
    pub isa: Option<String>,
    pub base: u64,
    /// Where execution starts, if the user knows: the first place automatic
    /// analysis grows from. Absent, the image opens unanalysed until the user
    /// disassembles somewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<u64>,
    pub block_name: String,
    pub writable: bool,
    pub source_identity: String,
    /// Named partition of the file chosen at import, in file order. Empty for
    /// imports that predate it, which map one region named `block_name`.
    /// Skipped when empty so those imports keep their identity.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<RawRegion>,
}

/// One region of a raw image. Regions may map any part of the file, leave
/// parts out, map the same bytes twice, or add zero-filled memory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawRegion {
    pub name: String,
    /// File offset of the region's first byte.
    pub offset: u64,
    pub length: u64,
    pub readable: bool,
    pub writable: bool,
    pub executable: bool,
    /// Load address. Absent, the region sits at `base + offset`, so changing
    /// the base moves it; regions from before free placement omit it, which
    /// keeps their identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<u64>,
    /// Bytes read from the file from `offset`; the rest reads as zero.
    /// Absent, the whole region comes from the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initialized: Option<u64>,
    /// The file `offset` points into: absent for the imported file, else
    /// another file's content identity (`sha256:<hex>`). Part of the image's
    /// identity, so the same layout over different files never collides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl RawRegion {
    /// Load address for an image based at `base`. Valid after `validate`.
    pub fn start(&self, base: u64) -> u64 {
        self.address.unwrap_or(base.wrapping_add(self.offset))
    }
    /// Bytes this region reads from the file.
    pub fn file_length(&self) -> u64 {
        self.initialized.unwrap_or(self.length)
    }
    /// The other file this region reads, if not the imported one.
    pub fn other_source<'a>(&'a self, raw: &RawImage) -> Option<&'a str> {
        self.source
            .as_deref()
            .filter(|source| *source != raw.source_identity)
    }
}

impl RawImage {
    /// The regions to map: the chosen layout, or the legacy single region.
    pub fn mapped_regions(&self, length: u64) -> Vec<RawRegion> {
        if !self.regions.is_empty() {
            return self.regions.clone();
        }
        vec![RawRegion {
            name: self.block_name.clone(),
            offset: 0,
            length,
            readable: true,
            writable: self.writable,
            executable: true,
            address: None,
            initialized: None,
            source: None,
        }]
    }
}

/// Every byte-addressed language the pinned engine loads as a raw image, once
/// each. ARM and Thumb share a language; see [`instruction_sets`].
pub use crate::raw_targets::TARGETS;

/// `processor:endian:size:variant`, without the compiler specification.
fn language(target: &str) -> &str {
    target
        .rsplit_once(':')
        .map_or(target, |(language, _)| language)
}

/// The catalog entry for a stored target. Projects from before the full
/// catalog may name another compiler specification for the same language.
pub fn target_index(target: &str) -> Option<usize> {
    TARGETS
        .iter()
        .position(|(_, id)| *id == target)
        .or_else(|| {
            TARGETS
                .iter()
                .position(|(_, id)| language(id) == language(target))
        })
}

/// The instruction sets a target switches between, which an import must name
/// one of: ARM and Thumb on 32-bit ARM, none elsewhere.
pub fn instruction_sets(target: &str) -> &'static [&'static str] {
    if target.starts_with("ARM:") {
        &["arm", "thumb"]
    } else {
        &[]
    }
}

/// The instruction set `bytes` at `address` look like, when they are clear. An
/// ARM instruction word holds a condition in its top four bits, nearly always
/// "always" (0xe); Thumb read as words seldom does. A start that is not word
/// aligned can only be Thumb. Reads at most 16 words.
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

/// The instruction set a target starts in without other evidence: Cortex-M
/// profiles and the "Thumb is default" variants run Thumb, the rest ARM.
pub fn default_arm_mode(target: &str) -> &'static str {
    let variant = language(target).rsplit(':').next().unwrap_or("");
    if matches!(variant, "Cortex" | "v8-m" | "v8T") {
        "thumb"
    } else {
        "arm"
    }
}

/// Catalog indices matching `query`, best first. Every word of the query must
/// match the start of a word in an entry's description or language ID ("v7",
/// "LE" in `ARM:LE:32:v7`), so word order does not matter; endianness may be
/// abbreviated or spelled out, and common names stand for their processors.
/// Entries matching more whole words rank first, then current languages before
/// deprecated ones, then plainer entries (fewer words: "x86-64" puts the
/// default variant before compatibility modes).
pub fn search(query: &str) -> Vec<usize> {
    fn words(text: &str) -> Vec<String> {
        text.split(|c: char| !(c.is_alphanumeric() || c == '.' || c == '_'))
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    }
    /// Each query word with the spellings that may stand for it.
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
        return (0..TARGETS.len()).collect();
    }
    let mut found: Vec<(usize, usize, bool, usize)> = TARGETS
        .iter()
        .enumerate()
        .filter_map(|(index, (label, id))| {
            let haystack: Vec<String> = words(label).into_iter().chain(words(id)).collect();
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
            Some((
                index,
                score,
                label.ends_with("(deprecated)"),
                haystack.len(),
            ))
        })
        .collect();
    found.sort_by_key(|&(index, score, deprecated, words)| {
        (std::cmp::Reverse(score), deprecated, words, index)
    });
    found.into_iter().map(|(index, ..)| index).collect()
}

impl RawImage {
    /// The catalog's target ID and the chosen instruction set, when valid.
    pub fn target_settings(&self) -> Result<(&'static str, Option<&'static str>), &'static str> {
        let index = target_index(&self.target).ok_or("Unsupported raw-image architecture")?;
        let target = TARGETS[index].1;
        let sets = instruction_sets(target);
        match self.isa.as_deref() {
            None if sets.is_empty() => Ok((target, None)),
            Some(isa) => sets
                .iter()
                .find(|set| **set == isa)
                .map(|set| (target, Some(*set)))
                .ok_or("Unsupported instruction set for this processor"),
            None => Err("Choose ARM or Thumb instructions"),
        }
    }
    /// Address width in bits, from the language identifier.
    pub fn address_bits(&self) -> Option<u32> {
        let (target, _) = self.target_settings().ok()?;
        target.split(':').nth(2)?.parse().ok()
    }
    /// Files other than the imported one that regions read, in order.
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
    /// Checks the image against the imported file's length, for an image
    /// that reads no other file.
    pub fn validate(&self, length: u64) -> Result<(), &'static str> {
        self.validate_with(length, &|_| None)
    }
    /// Checks the image; `lengths` gives each other file's length, or `None`
    /// when that file is unavailable.
    pub fn validate_with(
        &self,
        length: u64,
        lengths: &dyn Fn(&str) -> Option<u64>,
    ) -> Result<(), &'static str> {
        let (language, _) = self.target_settings()?;
        if length == 0 {
            return Err("The file is empty");
        }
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
        if self.block_name.trim().is_empty() {
            return Err("Enter a memory region name");
        }
        let limit = self
            .address_bits()
            .filter(|bits| *bits < 64)
            .map(|bits| 1u64 << bits);
        let mut spans = Vec::new();
        for region in self.mapped_regions(length) {
            if region.name.trim().is_empty() || region.name.chars().any(char::is_control) {
                return Err("Enter a name for every memory region");
            }
            if region.length == 0 {
                return Err("Memory regions must not be empty");
            }
            if region.file_length() > region.length {
                return Err("A region cannot read more bytes from the file than it holds");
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
            let start = match region.address {
                Some(address) => address,
                None => self
                    .base
                    .checked_add(region.offset)
                    .ok_or("Memory range overflows the address space")?,
            };
            let end = start
                .checked_add(region.length)
                .ok_or("Memory range overflows the address space")?;
            if limit.is_some_and(|limit| end > limit) {
                return Err("Memory range exceeds the architecture's address space");
            }
            spans.push((start, end, region.executable, start + region.file_length()));
        }
        spans.sort_unstable();
        if spans.windows(2).any(|pair| pair[1].0 < pair[0].1) {
            return Err("Memory regions must not overlap");
        }
        let Some(entry) = self.entry else {
            return Ok(());
        };
        if !spans
            .iter()
            .any(|(start, _, executable, loaded)| *executable && *start <= entry && entry < *loaded)
        {
            return Err("Entry point must be in an executable region with bytes from the file");
        }
        if !entry.is_multiple_of(alignment) {
            return Err("Entry point is not aligned for the selected instruction set");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regions_from_other_files_are_checked_against_those_files() {
        let region = |name: &str, length, address, source: Option<&str>| RawRegion {
            name: name.into(),
            offset: 0,
            length,
            readable: true,
            writable: false,
            executable: source.is_none(),
            address,
            initialized: None,
            source: source.map(str::to_owned),
        };
        let mut raw = RawImage {
            target: "x86:LE:64:default:gcc".into(),
            isa: None,
            base: 0x1000,
            entry: Some(0x1000),
            block_name: "code".into(),
            writable: false,
            source_identity: "sha256:own".into(),
            regions: vec![
                region("code", 0x10, None, None),
                region("rom", 0x40, Some(0x9000), Some("sha256:rom")),
            ],
        };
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
    fn regions_place_file_bytes_freely_and_legacy_imports_map_one() {
        let region = |name: &str, offset, length| RawRegion {
            name: name.into(),
            offset,
            length,
            readable: true,
            writable: false,
            executable: offset == 0,
            address: None,
            initialized: None,
            source: None,
        };
        let mut raw = RawImage {
            target: "x86:LE:64:default:gcc".into(),
            isa: None,
            base: 0x8000,
            entry: Some(0x8000),
            block_name: "ROM".into(),
            writable: true,
            source_identity: String::new(),
            regions: vec![],
        };
        let legacy = raw.mapped_regions(0x40);
        assert_eq!(legacy.len(), 1);
        assert!(legacy[0].writable && legacy[0].executable);
        assert!(!serde_json::to_string(&raw).unwrap().contains("regions"));
        raw.regions = vec![region("code", 0, 0x20), region("rodata", 0x20, 0x20)];
        assert!(raw.validate(0x40).is_ok());
        assert_eq!(raw.mapped_regions(0x40), raw.regions);
        // Older partitions keep their serialized form, and so their identity.
        assert!(!serde_json::to_string(&raw).unwrap().contains("address"));
        // Parts of the file may stay unmapped.
        assert!(raw.validate(0x41).is_ok());
        assert!(
            raw.validate(0x3f).is_err(),
            "bytes past the end of the file"
        );
        raw.regions[1] = region(" ", 0x20, 0x20);
        assert!(raw.validate(0x40).is_err());
        // RAM elsewhere, and the same bytes mapped at a second address.
        raw.regions[1] = RawRegion {
            address: Some(0x2000_0000),
            initialized: Some(0),
            source: None,
            writable: true,
            ..region("ram", 0, 0x1000)
        };
        raw.regions.push(RawRegion {
            address: Some(0x1_0000),
            executable: false,
            ..region("mirror", 0, 0x20)
        });
        assert!(raw.validate(0x40).is_ok());
        assert_eq!(raw.regions[1].start(raw.base), 0x2000_0000);
        assert_eq!(raw.regions[0].start(raw.base), 0x8000);
        raw.regions[2].address = Some(0x8010);
        assert_eq!(raw.validate(0x40), Err("Memory regions must not overlap"));
        raw.regions[2].address = Some(0x1_0000);
        raw.regions[1].initialized = Some(0x1001);
        assert!(raw.validate(0x40).is_err());
        // The entry needs code from the file.
        raw.regions[1].initialized = Some(0);
        raw.entry = Some(0x2000_0000);
        assert!(raw.validate(0x40).is_err());
        raw.entry = Some(0x1_0000);
        assert!(raw.validate(0x40).is_err(), "mirror is not executable");
        // Without an entry, nothing needs to be code.
        raw.entry = None;
        assert!(raw.validate(0x40).is_ok());
    }
    #[test]
    fn validates_address_width_extent_and_instruction_alignment() {
        let mut raw = RawImage {
            target: "x86:LE:32:default:gcc".into(),
            isa: None,
            base: 0xfffffff0,
            entry: Some(0xfffffff0),
            block_name: "ROM".into(),
            writable: false,
            source_identity: String::new(),
            regions: vec![],
        };
        assert!(raw.validate(16).is_ok());
        assert!(raw.validate(17).is_err());
        assert!(raw.validate(0).is_err());
        raw.base = 0x4000;
        raw.entry = Some(0x4010);
        assert!(raw.validate(16).is_err());
        raw.entry = Some(0x4001);
        raw.target = "ARM:LE:32:v8:default".into();
        raw.isa = Some("thumb".into());
        assert!(raw.validate(16).is_err());
        raw.entry = Some(0x4002);
        assert!(raw.validate(16).is_ok());
        raw.target = "x86:LE:64:default:gcc".into();
        raw.isa = None;
        raw.base = u64::MAX;
        raw.entry = Some(u64::MAX);
        assert!(raw.validate(1).is_err());
    }
    #[test]
    fn catalog_resolves_legacy_compilers_and_bounds_small_address_spaces() {
        assert!(TARGETS.len() > 100);
        let legacy = target_index("RISCV:LE:64:RV64GC:default").unwrap();
        assert_eq!(TARGETS[legacy].1, "RISCV:LE:64:RV64GC:gcc");
        // One entry per language; the instruction set is part of the settings.
        let mut ids: Vec<_> = TARGETS.iter().map(|(_, id)| language(id)).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), TARGETS.len());
        let mut arm = RawImage {
            target: "ARM:LE:32:v8:default".into(),
            isa: Some("thumb".into()),
            base: 0,
            entry: Some(0),
            block_name: "image".into(),
            writable: false,
            source_identity: String::new(),
            regions: vec![],
        };
        assert_eq!(
            arm.target_settings(),
            Ok(("ARM:LE:32:v8:default", Some("thumb")))
        );
        arm.isa = None;
        assert!(arm.target_settings().is_err());
        arm.isa = Some("mips16".into());
        assert!(arm.target_settings().is_err());
        let raw = RawImage {
            target: "6502:LE:16:default:default".into(),
            isa: None,
            base: 0xff00,
            entry: Some(0xff00),
            block_name: "ROM".into(),
            writable: false,
            source_identity: String::new(),
            regions: vec![],
        };
        assert!(raw.validate(0x100).is_ok());
        assert!(raw.validate(0x101).is_err());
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
        let ids = |query: &str| -> Vec<&str> {
            search(query).into_iter().map(|i| TARGETS[i].1).collect()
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
        assert_eq!(search(" "), (0..TARGETS.len()).collect::<Vec<_>>());
        assert!(search("no such processor").is_empty());
    }
}
