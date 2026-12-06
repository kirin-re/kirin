//! Settings controlling automatic analysis.
//!
//! Importing a binary only loads its bytes and headers. The user picks these
//! options in the Analysis dialog, and the project stores them alongside the
//! program so that reopening or reanalyzing behaves identically.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Options controlling automatic program analysis.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalysisOptions {
    /// If true, read types, prototypes, and locals from DWARF debug info.
    pub dwarf: bool,

    /// If true, read types, prototypes, and locals from a matching PDB.
    pub pdb: bool,

    /// Number of discovery lanes the engine's function inventory walks in parallel.
    pub lanes: Lanes,

    /// Controls whether signature files from the user's signature folder are matched.
    pub folder: bool,

    /// Signature files naming library functions (FLIRT `.sig`, Kuna `.fid`).
    ///
    /// Resolved when analysis is configured, combining files from the signature
    /// folder (when `folder` is enabled) with files chosen for this program alone.
    pub signatures: Vec<PathBuf>,

    /// Optional entry point for a raw image.
    ///
    /// When set, analysis creates a function named `entry` at this address.
    /// If unset, analysis only starts from addresses the user explicitly disassembles.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<u64>,

    /// Content identity of a CMSIS-SVD file that names and types peripheral registers.
    ///
    /// The registers become `Program::peripheral_registers`, and the decompiler reads the
    /// file itself. Neither needs discovery, so changing the file takes effect without
    /// analyzing again. The project embeds the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub svd: Option<String>,
}

impl Default for AnalysisOptions {
    fn default() -> Self {
        Self {
            dwarf: true,
            pdb: true,
            lanes: Lanes::Automatic,
            folder: true,
            signatures: Vec::new(),
            entry: None,
            svd: None,
        }
    }
}

impl AnalysisOptions {
    /// Yields signature file paths of `kind` in configured order.
    pub fn signatures_of(&self, kind: SignatureKind) -> impl Iterator<Item = &PathBuf> {
        self.signatures
            .iter()
            .filter(move |path| SignatureKind::of(path) == Some(kind))
    }
}

/// Function discovery concurrency inside the engine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "mode", content = "count")]
pub enum Lanes {
    /// Uses as many discovery lanes as the engine selects.
    #[default]
    Automatic,

    /// Uses an explicit lane count (`1` runs serially).
    Fixed(usize),
}

/// Signature file format matched by the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignatureKind {
    /// IDA FLIRT signatures (`.sig`).
    Flirt,

    /// Kuna function-ID databases (`.fid`).
    Fid,
}

impl SignatureKind {
    /// Infers the signature format from `path`'s file extension.
    pub fn of(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "sig" => Some(Self::Flirt),
            "fid" => Some(Self::Fid),
            _ => None,
        }
    }

    /// Returns the human-readable format name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Flirt => "FLIRT",
            Self::Fid => "Function ID",
        }
    }
}

/// Signature match that identified a library function.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryMatch {
    /// Matched symbol name, also used if the user creates a function at this address later.
    pub name: String,
    pub by: SignatureKind,

    /// Signature file or database that matched, if the engine reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,

    /// Library named in the header of a matching FLIRT file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
}

impl LibraryMatch {
    /// Returns the matching signature file name, or the format label if no file is recorded.
    pub fn source(&self) -> String {
        self.file
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.by.label().to_owned())
    }

    /// Formats a lowercase phrase for headings and titles (e.g. `"matched by libc.sig"`).
    pub fn describe(&self) -> String {
        format!("matched by {}", self.source())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signature_kinds_follow_extensions() {
        assert_eq!(
            SignatureKind::of(Path::new("a/libc.SIG")),
            Some(SignatureKind::Flirt)
        );
        assert_eq!(
            SignatureKind::of(Path::new("std.fid")),
            Some(SignatureKind::Fid)
        );
        assert_eq!(SignatureKind::of(Path::new("std.pat")), None);
        let options = AnalysisOptions {
            signatures: vec!["a.sig".into(), "b.fid".into(), "c.sig".into()],
            ..AnalysisOptions::default()
        };
        assert_eq!(options.signatures_of(SignatureKind::Flirt).count(), 2);
    }
}
