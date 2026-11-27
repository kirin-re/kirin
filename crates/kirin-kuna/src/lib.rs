//! Kuna is Kirin's only analysis engine. Its CLI protocol is private to this crate.
//! The process boundary provides cancellation and crash isolation, not a sandbox.
mod decode;
pub use decode::DecodeSession;
mod data_evidence;
mod elf_memory;
mod flow;
pub mod identifier;
mod image;
mod process;
mod pseudocode;
mod raw_image;
mod wire;
use kirin_domain::program::{Function, Program};
pub use process::Cancellation;
use std::{
    ffi::OsStr,
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

pub const TESTED_VERSION: &str = "1.1007";
#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Protocol(String),
    Engine(String),
    Unsupported(String),
    Cancelled,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Protocol(error) | Self::Engine(error) | Self::Unsupported(error) => {
                f.write_str(error)
            }
            Self::Cancelled => f.write_str("Analysis cancelled"),
        }
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::Protocol(format!("Invalid Kuna response: {error}"))
    }
}
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Clone)]
pub struct Kuna {
    executable: PathBuf,
}
pub struct Analysis {
    pub program: Program,
    pub input: PathBuf,
    pub entry: u64,
    pub engine_version: String,
    pub notes: Vec<String>,
}
impl Kuna {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
        }
    }
    pub fn discover() -> Self {
        if let Some(path) = std::env::var_os("KIRIN_KUNA") {
            return Self::new(path);
        }
        if let Ok(path) = std::env::current_exe() {
            let sibling = path.with_file_name(if cfg!(windows) { "kuna.exe" } else { "kuna" });
            if sibling.is_file() {
                return Self::new(sibling);
            }
        }
        Self::new("kuna")
    }
    pub fn version(&self, cancel: &Cancellation) -> Result<String> {
        let bytes = process::run(
            &self.executable,
            &[OsStr::new("--version")],
            cancel,
            Duration::from_secs(10),
        )?;
        let version = String::from_utf8_lossy(&bytes)
            .trim()
            .strip_prefix("kuna ")
            .ok_or_else(|| Error::Protocol("Executable did not identify itself as Kuna".into()))?
            .to_owned();
        if version != TESTED_VERSION {
            return Err(Error::Unsupported(format!(
                "Kuna {version} is not supported by this adapter; expected {TESTED_VERSION}"
            )));
        }
        Ok(version)
    }
    fn query<T: serde::de::DeserializeOwned>(
        &self,
        args: &[&OsStr],
        cancel: &Cancellation,
    ) -> Result<T> {
        Ok(serde_json::from_slice(&process::run(
            &self.executable,
            args,
            cancel,
            Duration::from_secs(120),
        )?)?)
    }
    pub fn analyze(&self, input: &Path, cancel: &Cancellation) -> Result<Analysis> {
        self.analyze_impl(input, cancel, false, None)
    }
    /// First useful listing: decode the entry seed, then let the application
    /// schedule the remaining known functions in the background.
    pub fn analyze_initial(&self, input: &Path, cancel: &Cancellation) -> Result<Analysis> {
        self.analyze_impl(input, cancel, true, None)
    }
    pub fn raw_image_identity(raw: &kirin_domain::raw_image::RawImage) -> Result<String> {
        raw_image::identity(raw)
    }
    pub fn analyze_raw(
        &self,
        input: &Path,
        raw: &kirin_domain::raw_image::RawImage,
        cancel: &Cancellation,
    ) -> Result<Analysis> {
        self.analyze_impl(input, cancel, true, Some(raw))
    }
    pub fn raw_memory(
        input: &Path,
        raw: &kirin_domain::raw_image::RawImage,
    ) -> Result<Vec<kirin_domain::program::MemoryBlock>> {
        let bytes = Self::verified_image_bytes(input, &raw.source_identity)?;
        Ok(raw_image::inspect(input, &bytes, raw)?.0.memory)
    }
    pub fn verified_image_bytes(input: &Path, expected_image: &str) -> Result<Vec<u8>> {
        use sha2::{Digest, Sha256};
        if std::fs::metadata(input)?.len() > 256 * 1024 * 1024 {
            return Err(Error::Unsupported(
                "Input exceeds the supported analysis size".into(),
            ));
        }
        let bytes = std::fs::read(input)?;
        if format!("sha256:{:x}", Sha256::digest(&bytes)) != expected_image {
            return Err(Error::Engine(
                "Original binary changed; reopen it before editing memory".into(),
            ));
        }
        Ok(bytes)
    }
    pub fn loaded_memory(
        input: &Path,
        expected_image: &str,
    ) -> Result<Vec<kirin_domain::program::MemoryBlock>> {
        if std::fs::metadata(input)?.len() > 256 * 1024 * 1024 {
            return Err(Error::Unsupported(
                "Input exceeds the supported analysis size".into(),
            ));
        }
        let bytes = std::fs::read(input)?;
        let (program, _) = image::inspect(input, &bytes)?;
        if program.image != expected_image {
            return Err(Error::Engine("Source image changed".into()));
        }
        Ok(program.memory)
    }
    pub fn image_identity(input: &Path) -> Result<String> {
        use sha2::{Digest, Sha256};
        if std::fs::metadata(input)?.len() > 256 * 1024 * 1024 {
            return Err(Error::Unsupported(
                "Input exceeds the supported analysis size".into(),
            ));
        }
        Ok(format!(
            "sha256:{:x}",
            Sha256::digest(std::fs::read(input)?)
        ))
    }
    fn analyze_impl(
        &self,
        input: &Path,
        cancel: &Cancellation,
        initial: bool,
        raw: Option<&kirin_domain::raw_image::RawImage>,
    ) -> Result<Analysis> {
        let input = input.canonicalize()?;
        let engine_version = self.version(cancel)?;
        if std::fs::metadata(&input)?.len() > 256 * 1024 * 1024 {
            return Err(Error::Unsupported(
                "Inputs larger than 256 MiB require paginated loading, which is not yet available"
                    .into(),
            ));
        }
        let bytes = std::fs::read(&input)?;
        let (mut program, entry) = match raw {
            Some(raw) => raw_image::inspect(&input, &bytes, raw)?,
            None => image::inspect(&input, &bytes)?,
        };
        let options = raw_image::options(&program)?;
        let options: Vec<&OsStr> = options.iter().map(|s| s.as_os_str()).collect();
        let entry_text = format!("0x{entry:x}");
        let entry_args = if raw.is_some() {
            vec![OsStr::new("--entry"), OsStr::new(&entry_text)]
        } else {
            vec![]
        };
        let inventory = self.query::<wire::Inventory>(
            &[
                OsStr::new("functions"),
                input.as_os_str(),
                OsStr::new("--json"),
            ]
            .into_iter()
            .chain(options.iter().copied())
            .chain(entry_args)
            .collect::<Vec<_>>(),
            cancel,
        );
        let mut notes = Vec::new();
        let inventory = match inventory {
            Ok(inventory) => inventory,
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(error) if raw.is_some() => {
                notes.push(format!(
                    "Function discovery unavailable: {error}. The raw bytes remain mapped."
                ));
                wire::Inventory {
                    error: None,
                    functions: vec![],
                }
            }
            Err(error) => return Err(error),
        };
        if let Some(error) = inventory.error {
            if raw.is_some() {
                notes.push(format!("Function discovery unavailable: {error}"));
            } else {
                return Err(Error::Engine(error));
            }
        }
        if !program.overlays.is_empty() {
            notes.push(format!("{} alternative ELF mappings preserved in overlay address spaces; automatic analysis uses the primary load mapping", program.overlays.len()));
        }
        let mut flows = std::collections::BTreeMap::new();
        for function in inventory.functions {
            if program
                .regions
                .iter()
                .any(|r| r.executable && r.contains(function.address))
            {
                let end = function
                    .address
                    .checked_add(function.size)
                    .ok_or_else(|| Error::Protocol("Function address overflow".into()))?
                    .min(
                        program
                            .mapped_end(function.address, true)
                            .expect("validated region"),
                    );
                if end > function.address {
                    program.functions.push(Function {
                        name: function.name,
                        start: function.address,
                        end,
                        blocks: vec![],
                    });
                }
            }
        }
        for region in program.regions.iter().filter(|r| r.executable) {
            // This is an explicit initial-analysis budget; remaining bytes stay mapped and undecoded.
            let start = if initial {
                if region.contains(entry) {
                    entry
                } else {
                    continue;
                }
            } else {
                region.start
            };
            let count = if initial {
                program
                    .functions
                    .iter()
                    .find(|f| f.start <= entry && entry < f.end)
                    .map_or(256, |f| f.end - entry)
                    .min(4096)
                    .min(region.end().unwrap() - start)
            } else {
                region.length.min(64 * 1024)
            };
            if !initial && count < region.length {
                notes.push(format!(
                    "Startup decoding is limited to the first 64 KiB of {}; additional known functions decode in the background",
                    region.name
                ));
            }
            let range = format!("0x{:x}-0x{:x}", start, start + count);
            let limit = count.to_string();
            let output = process::run_output(
                &self.executable,
                &[
                    OsStr::new("raw-pcode"),
                    input.as_os_str(),
                    OsStr::new(&range),
                    OsStr::new("--count"),
                    OsStr::new(&limit),
                    OsStr::new("--bytes"),
                    OsStr::new(&limit),
                    OsStr::new("--json"),
                ]
                .into_iter()
                .chain(options.iter().copied())
                .collect::<Vec<_>>(),
                cancel,
                Duration::from_secs(120),
            )?;
            let listing = decode_listing(output)?;
            if let Some(error) = &listing.error {
                notes.push(format!(
                    "Decoding stopped at 0x{:x}: {}; remaining bytes are undecoded",
                    error.address, error.message
                ));
            }
            if listing.truncated {
                notes.push(format!(
                    "Kuna returned a partial listing for {}",
                    region.name
                ));
            }
            notes.extend(listing.notes);
            for instruction in listing.instructions {
                let (instruction, flow) = decode::convert(
                    instruction,
                    &program.architecture,
                    region.start..region.end().expect("validated region"),
                )?;
                flows.insert(instruction.address, flow);
                program.instructions.push(instruction);
            }
        }
        if !initial && raw.is_none() {
            match self.query::<wire::Strings>(
                &[
                    OsStr::new("strings"),
                    input.as_os_str(),
                    OsStr::new("--encoding"),
                    OsStr::new("all"),
                    OsStr::new("--no-xrefs"),
                    OsStr::new("--json"),
                ],
                cancel,
            ) {
                Ok(strings) => image::add_strings(&mut program, &bytes, strings.strings)?,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => notes.push(format!("Strings unavailable: {error}")),
            }
        }
        flow::blocks(&mut program, &flows);
        program.instructions.sort_by_key(|i| i.address);
        program.functions.sort_by_key(|f| f.start);
        program
            .listing()
            .map_err(|error| Error::Protocol(error.into()))?;
        if std::fs::read(&input)? != bytes {
            return Err(Error::Engine(
                "Input changed during analysis; reopen it to analyze a consistent image".into(),
            ));
        }
        Ok(Analysis {
            program,
            input,
            entry,
            engine_version,
            notes,
        })
    }
}

/// Kuna keeps valid instructions in its JSON when the walk reaches an undecodable
/// byte or cuts through an instruction. Only that documented partial result is usable.
fn decode_listing(output: std::process::Output) -> Result<wire::Disassembly> {
    if output.status.success() {
        return Ok(serde_json::from_slice(&output.stdout)?);
    }
    if output.status.code() == Some(1)
        && let Ok(listing) = serde_json::from_slice::<wire::Disassembly>(&output.stdout)
        && listing.truncated
        && listing.error.is_some()
        && listing.stop_reason.as_deref() == Some("decode_error")
    {
        return Ok(listing);
    }
    process::checked_output(output)?;
    unreachable!("unsuccessful output is rejected")
}

#[cfg(all(test, unix))]
mod partial_listing_tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    fn output(code: i32, body: &[u8]) -> std::process::Output {
        std::process::Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: body.to_vec(),
            stderr: b"decode stopped".to_vec(),
        }
    }

    #[test]
    fn decode_boundary_keeps_valid_instructions_and_reports_the_stop() {
        let body = br#"{
            "instructions": [{"address": 4096, "size": 1, "bytes": "90",
                "mnemonic": "NOP", "operands": "", "ops": []}],
            "truncated": true, "notes": [], "stop_reason": "decode_error",
            "error": {"address": 4097, "message": "instruction crosses the requested or mapped boundary"}
        }"#;
        let listing = decode_listing(output(1, body)).unwrap();
        assert_eq!(listing.instructions.len(), 1);
        assert_eq!(listing.instructions[0].address, 4096);
        assert_eq!(listing.error.unwrap().address, 4097);
        assert!(decode_listing(output(2, body)).is_err());
    }

    #[test]
    fn process_errors_are_not_mistaken_for_partial_analysis() {
        assert!(decode_listing(output(1, b"not JSON")).is_err());
        assert!(
            decode_listing(output(
                1,
                br#"{
            "instructions": [], "truncated": false, "notes": [],
            "stop_reason": "complete", "error": null
        }"#
            ))
            .is_err()
        );
    }
}
