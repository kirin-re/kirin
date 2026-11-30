//! How a program's automatic analysis runs. Importing only loads a
//! program; the user then chooses these in the Analysis options dialog (or
//! leaves the program unanalyzed), and the project keeps them with the
//! program so a reopened project analyzes it the same way.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalysisOptions {
    /// Read types, prototypes and locals from DWARF debug info.
    pub dwarf: bool,
    /// Read types, prototypes and locals from a matching PDB.
    pub pdb: bool,
    /// How many discovery lanes the engine's function inventory walks.
    pub lanes: Lanes,
    /// Whether the signature folder's files are matched.
    pub folder: bool,
    /// Signature files naming library functions (FLIRT `.sig`, Kuna
    /// `.fid`), as resolved when the analysis was chosen: the signature
    /// folder's files (with `folder`) and any chosen for this program alone.
    pub signatures: Vec<PathBuf>,
    /// Where a raw image's analysis starts, if the user knows: the first
    /// function, named `entry`. Absent, analysis grows only from where the
    /// user disassembles. Other programs' entry is the loader's. Never one
    /// of the defaults new analyses start from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<u64>,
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
        }
    }
}

impl AnalysisOptions {
    /// The signature files of one kind, in order.
    pub fn signatures_of(&self, kind: SignatureKind) -> impl Iterator<Item = &PathBuf> {
        self.signatures
            .iter()
            .filter(move |path| SignatureKind::of(path) == Some(kind))
    }
}

/// Function discovery lanes inside the engine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "mode", content = "count")]
pub enum Lanes {
    /// As many as the engine finds useful.
    #[default]
    Automatic,
    /// Exactly this many (1 is the serial walk).
    Fixed(usize),
}

/// The signature formats the engine matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignatureKind {
    /// IDA FLIRT signatures (`.sig`).
    Flirt,
    /// Kuna function-ID databases (`.fid`).
    Fid,
}

impl SignatureKind {
    /// The kind a file holds, by its extension.
    pub fn of(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "sig" => Some(Self::Flirt),
            "fid" => Some(Self::Fid),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Flirt => "FLIRT",
            Self::Fid => "Function ID",
        }
    }
}

/// What named a library function: the kind of match, the signature file
/// or database that matched and, for FLIRT, the library its header names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryMatch {
    /// The name it matched, which also names a function the user creates
    /// there later.
    pub name: String,
    pub by: SignatureKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
}

impl LibraryMatch {
    /// The file's name, else the kind of match: "libc.sig", "FLIRT".
    pub fn source(&self) -> String {
        self.file
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.by.label().to_owned())
    }
    /// A lowercase phrase for headings and titles: "matched by libc.sig".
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
