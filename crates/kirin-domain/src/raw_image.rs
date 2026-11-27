//! Explicit interpretation of a headerless byte image. Addresses are byte addresses.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawImage {
    pub target: String,
    pub isa: Option<String>,
    pub base: u64,
    pub entry: u64,
    pub block_name: String,
    pub writable: bool,
    pub source_identity: String,
}

/// Byte-addressed targets with known defaults. ARM mode is part of the choice.
pub const TARGETS: &[(&str, &str, Option<&str>)] = &[
    ("x86-64 · little endian", "x86:LE:64:default:gcc", None),
    (
        "x86 · 32-bit · little endian",
        "x86:LE:32:default:gcc",
        None,
    ),
    ("AArch64 · little endian", "AARCH64:LE:64:v8A:default", None),
    ("ARM · little endian", "ARM:LE:32:v8:default", Some("arm")),
    (
        "Thumb · little endian",
        "ARM:LE:32:v8:default",
        Some("thumb"),
    ),
    (
        "MIPS · 32-bit · big endian",
        "MIPS:BE:32:default:default",
        None,
    ),
    (
        "MIPS · 32-bit · little endian",
        "MIPS:LE:32:default:default",
        None,
    ),
    (
        "PowerPC · 32-bit · big endian",
        "PowerPC:BE:32:default:default",
        None,
    ),
    (
        "RISC-V · 64-bit · little endian",
        "RISCV:LE:64:RV64GC:default",
        None,
    ),
];
impl RawImage {
    pub fn target_settings(&self) -> Result<(&'static str, Option<&'static str>), &'static str> {
        TARGETS
            .iter()
            .find(|(_, language, isa)| *language == self.target && *isa == self.isa.as_deref())
            .map(|(_, language, isa)| (*language, *isa))
            .ok_or("Unsupported raw-image architecture")
    }
    pub fn validate(&self, length: u64) -> Result<(), &'static str> {
        let (language, _) = self.target_settings()?;
        if length == 0 {
            return Err("The file is empty");
        }
        let end = self
            .base
            .checked_add(length)
            .ok_or("Memory range overflows the address space")?;
        if language.contains(":32:") && end > (1u64 << 32) {
            return Err("Memory range exceeds the 32-bit address space");
        }
        if self.entry < self.base || self.entry >= end {
            return Err("Entry point must be inside the mapped file");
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
        if !self.entry.is_multiple_of(alignment) {
            return Err("Entry point is not aligned for the selected instruction set");
        }
        if self.block_name.trim().is_empty() {
            return Err("Enter a memory block name");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_address_width_extent_and_instruction_alignment() {
        let mut raw = RawImage {
            target: TARGETS[1].1.into(),
            isa: None,
            base: 0xfffffff0,
            entry: 0xfffffff0,
            block_name: "ROM".into(),
            writable: false,
            source_identity: String::new(),
        };
        assert!(raw.validate(16).is_ok());
        assert!(raw.validate(17).is_err());
        assert!(raw.validate(0).is_err());
        raw.base = 0x4000;
        raw.entry = 0x4010;
        assert!(raw.validate(16).is_err());
        raw.entry = 0x4001;
        raw.target = TARGETS[4].1.into();
        raw.isa = Some("thumb".into());
        assert!(raw.validate(16).is_err());
        raw.entry = 0x4002;
        assert!(raw.validate(16).is_ok());
        raw.target = TARGETS[0].1.into();
        raw.isa = None;
        raw.base = u64::MAX;
        raw.entry = u64::MAX;
        assert!(raw.validate(1).is_err());
    }
}
