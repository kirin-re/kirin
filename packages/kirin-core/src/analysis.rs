//! Settings that control automatic analysis of a program.
//!
//! [`AnalysisOptions`] are the settings that control automatic analysis of a program.
//!
//! Importing a binary loads only its bytes and headers. The user then picks these options in the
//! Analysis options dialog. The project stores them with the program so that reopening or analyzing
//! again gives the same result.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Options that control automatic analysis of a program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalysisOptions {
    /// If true, read types, prototypes, and locals from DWARF debug info.
    pub dwarf: bool,

    /// If true, read types, prototypes, and locals from a matching PDB.
    pub pdb: bool,

    /// Number of discovery lanes that the engine runs in parallel while it finds functions.
    pub lanes: Lanes,

    /// Controls whether signature files from the user's signature folder are matched.
    pub folder: bool,

    /// Signature files (FLIRT `.sig` and Kuna `.fid`) that the engine matches to name library
    /// functions.
    ///
    /// The list is built when analysis is configured. It contains the files in the signature folder
    /// (when `folder` is true) and any files chosen for this program alone.
    pub signatures: Vec<PathBuf>,

    /// Optional entry point for a raw image.
    ///
    /// When set, analysis creates a function named `entry` at this address.
    /// If unset, analysis only starts from addresses the user explicitly disassembles.
    pub entry: Option<u64>,

    /// Content identity of the CMSIS-SVD file with the device's peripheral registers.
    ///
    /// Kirin reads the registers into `Program::peripheral_registers`. The decompiler reads the
    /// file itself. Neither step needs discovery, so a new file takes effect without analyzing
    /// again. The project embeds the file.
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
    /// Returns the paths of the signature files of `kind` in the order they were configured.
    pub fn signatures_of(&self, kind: SignatureKind) -> impl Iterator<Item = &PathBuf> {
        self.signatures
            .iter()
            .filter(move |path| SignatureKind::of(path) == Some(kind))
    }
}

/// Number of lanes that the engine uses to discover functions in parallel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lanes {
    /// Uses as many discovery lanes as the engine selects.
    #[default]
    Automatic,

    /// Uses an explicit lane count (`1` runs serially).
    Fixed(usize),
}

/// Format of a signature file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignatureKind {
    /// IDA FLIRT signatures (`.sig`).
    Flirt,

    /// Kuna function-ID databases (`.fid`).
    Fid,
}

impl SignatureKind {
    /// Infers the signature format from the file extension of `path`.
    ///
    /// The extension is compared without regard to case. Returns `None` for any other extension.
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

/// Signature match for a library function.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryMatch {
    /// Matched symbol name. The name is also used if the user creates a function at this
    /// address later.
    pub name: String,
    /// Format of the signature file or database that matched.
    pub by: SignatureKind,

    /// Signature file or database that matched. It is `None` if the engine did not report one.
    #[serde(default)]
    pub file: Option<PathBuf>,

    /// Library name from the header of the matching FLIRT file.
    #[serde(default)]
    pub library: Option<String>,
}

impl LibraryMatch {
    /// Returns the name of the matching signature file, or the format label if no file is recorded.
    pub fn source(&self) -> String {
        self.file
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.by.label().to_owned())
    }

    /// Returns a lowercase phrase such as `matched by libc.sig` for headings and titles.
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
