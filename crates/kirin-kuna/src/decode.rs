//! Incremental decoding against a verified immutable input snapshot.
use crate::{Cancellation, Error, Kuna, Result, decode_listing, flow, process, wire};
use kirin_domain::program::{Instruction, Program, ReferenceKind};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, ffi::OsStr, ops::Range, path::Path, time::Duration};

pub(crate) fn convert(
    instruction: wire::Instruction,
    architecture: &str,
    range: Range<u64>,
) -> Result<(Instruction, flow::Flow)> {
    let bytes = wire::hex_bytes(&instruction.bytes)?;
    if bytes.is_empty() || bytes.len() as u64 != instruction.size {
        return Err(Error::Protocol(
            "Instruction size disagrees with its bytes".into(),
        ));
    }
    let end = instruction
        .address
        .checked_add(instruction.size)
        .ok_or_else(|| Error::Protocol("Instruction address overflow".into()))?;
    if instruction.address < range.start || end > range.end {
        return Err(Error::Protocol(
            "Kuna returned an instruction outside the requested range".into(),
        ));
    }
    let flow = instruction.flow();
    let memory_references = instruction.memory_references(architecture);
    let (target, reference_kind) = match flow {
        flow::Flow::Call(target) => (Some(target), ReferenceKind::Call),
        flow::Flow::Jump(target) => (Some(target), ReferenceKind::Branch),
        flow::Flow::Conditional(target) => (Some(target), ReferenceKind::ConditionalBranch),
        _ => (None, ReferenceKind::Unknown),
    };
    Ok((
        Instruction {
            address: instruction.address,
            bytes,
            mnemonic: instruction.mnemonic.into(),
            operands: instruction.operands.into(),
            target,
            memory_references,
            reference_kind,
        },
        flow,
    ))
}

impl Kuna {
    pub fn decode_function(
        &self,
        input: &Path,
        program: &Program,
        address: u64,
        cancel: &Cancellation,
    ) -> Result<(Program, Vec<String>)> {
        let function = program
            .functions
            .iter()
            .find(|f| f.start == address)
            .ok_or_else(|| Error::Protocol("No function starts at the requested address".into()))?;
        self.decode_range(input, program, function.start..function.end, cancel)
    }

    /// Decode a bounded linear range without requiring function metadata.
    /// This returns analysis facts; persisting a user's classification is the
    /// application's responsibility. No function boundaries are inferred here.
    pub fn decode_range(
        &self,
        input: &Path,
        program: &Program,
        requested: Range<u64>,
        cancel: &Cancellation,
    ) -> Result<(Program, Vec<String>)> {
        let mut updated = program.clone();
        let notes = self.decode_range_mut(input, &mut updated, requested, cancel, false)?;
        Ok((updated, notes))
    }

    fn decode_range_mut(
        &self,
        input: &Path,
        program: &mut Program,
        requested: Range<u64>,
        cancel: &Cancellation,
        verified: bool,
    ) -> Result<Vec<String>> {
        if program
            .analysis_exclusions
            .iter()
            .any(|range| range.start < requested.end && requested.start < range.end)
        {
            return Err(Error::Unsupported("Disassembly of changed memory mappings is unavailable; restore the loader layout first".into()));
        }
        if !program.contains_range(&requested) {
            return Err(Error::Protocol(
                "Disassembly range must be nonempty and contained in contiguous mapped memory"
                    .into(),
            ));
        }
        if program.data.iter().any(|data| {
            data.address < requested.end
                && data.address.saturating_add(data.bytes.len() as u64) > requested.start
        }) {
            return Err(Error::Protocol(
                "Disassembly overlaps defined data; undefine the data first".into(),
            ));
        }
        let splits_instruction = |boundary| {
            program.instructions.iter().any(|instruction| {
                instruction.address < boundary
                    && boundary
                        < instruction
                            .address
                            .saturating_add(instruction.bytes.len() as u64)
            })
        };
        if splits_instruction(requested.start) || splits_instruction(requested.end) {
            return Err(Error::Protocol(
                "Disassembly range splits an existing instruction; undefine it first".into(),
            ));
        }
        let verify = || -> Result<()> {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if std::fs::metadata(input)?.len() > 256 * 1024 * 1024 {
                return Err(Error::Unsupported(
                    "Input exceeds the supported analysis size".into(),
                ));
            }
            if format!("sha256:{:x}", Sha256::digest(std::fs::read(input)?))
                != program.source_identity()
            {
                return Err(Error::Engine(
                    "Input changed; reopen it before decoding".into(),
                ));
            }
            Ok(())
        };
        if !verified {
            self.version(cancel)?;
            verify()?;
        }
        let range = format!("0x{:x}-0x{:x}", requested.start, requested.end);
        let limit = (requested.end - requested.start).to_string();
        let options = crate::raw_image::options(program)?;
        let listing = decode_listing(process::run_output_with_priority(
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
            .chain(options.iter().map(|s| s.as_os_str()))
            .collect::<Vec<_>>(),
            cancel,
            Duration::from_secs(if verified { 2 } else { 120 }),
            verified,
        )?)?;
        if !verified {
            verify()?;
        }
        let mut notes = listing.notes;
        if let Some(error) = listing.error {
            notes.push(format!(
                "Decoding {} stopped at 0x{:x}: {}",
                range, error.address, error.message
            ));
        }
        if listing.truncated {
            notes.push(format!("Decoding {range} is incomplete"));
        }
        let mut decoded = Vec::new();
        let mut flows = BTreeMap::new();
        let mut cursor = requested.start;
        for instruction in listing.instructions {
            let (instruction, flow) =
                convert(instruction, &program.architecture, requested.clone())?;
            if instruction.address != cursor {
                return Err(Error::Protocol(
                    "Kuna returned noncontiguous instructions for linear decoding".into(),
                ));
            }
            cursor += instruction.bytes.len() as u64;
            if instruction.bytes.iter().enumerate().any(|(offset, byte)| {
                program.byte_at(instruction.address + offset as u64) != Some(*byte)
            }) {
                return Err(Error::Protocol(
                    "Decoded bytes disagree with the loaded image".into(),
                ));
            }
            flows.insert(instruction.address, flow);
            decoded.push(instruction);
        }
        if decoded.is_empty() {
            return Err(Error::Engine(format!(
                "No instructions decoded for {range}"
            )));
        }
        decoded.sort_by_key(|i| i.address);
        let start = decoded[0].address;
        let end = decoded
            .last()
            .map(|i| i.address + i.bytes.len() as u64)
            .unwrap();
        if splits_instruction(end) {
            return Err(Error::Protocol(
                "Partial decoding would split an existing instruction; original analysis was retained"
                    .into(),
            ));
        }
        let updated = program;
        let first = updated.instructions.partition_point(|i| i.address < start);
        let last = updated.instructions.partition_point(|i| i.address < end);
        updated.instructions.splice(first..last, decoded);
        // Preserve unrelated functions, and invalidate affected CFGs unless
        // this response supplies every instruction's flow semantics.
        let mut functions = std::mem::take(&mut updated.functions);
        for function in &mut functions {
            if function.start >= end || function.end <= start {
                continue;
            }
            function.blocks.clear();
            if updated.instructions[updated
                .instructions
                .partition_point(|i| i.address < function.start)
                ..updated
                    .instructions
                    .partition_point(|i| i.address < function.end)]
                .iter()
                .all(|i| flows.contains_key(&i.address))
            {
                updated.functions.push(function.clone());
                flow::blocks(updated, &flows);
                *function = updated.functions.pop().unwrap();
            }
        }
        updated.functions = functions;
        updated.revision = updated
            .revision
            .checked_add(1)
            .ok_or_else(|| Error::Protocol("Analysis revision overflow".into()))?;
        if !verified {
            updated
                .listing()
                .map_err(|error| Error::Protocol(error.into()))?;
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(notes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_cannot_destroy_defined_data_or_split_existing_instructions() {
        let program = kirin_domain::program::sample();
        let kuna = Kuna::new("/nonexistent-kirin-range-test");
        for range in [0x2000..0x2004, 0x1002..0x1004, 0x1001..0x1003] {
            let error = kuna
                .decode_range(
                    Path::new("unused"),
                    &program,
                    range,
                    &Cancellation::default(),
                )
                .unwrap_err();
            assert!(matches!(error, Error::Protocol(_)), "{error}");
            assert!(error.to_string().contains("undefine"), "{error}");
        }
    }
}

/// An engine session reads a private verified copy. Source hashing and version
/// negotiation happen once, not once per function. Only bounded jobs use this API.
pub struct DecodeSession {
    kuna: Kuna,
    input: tempfile::NamedTempFile,
    source: std::path::PathBuf,
    stamp: SourceStamp,
    image: String,
}
#[derive(PartialEq, Eq)]
struct SourceStamp {
    length: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    changed: (i64, i64, u64, u64),
}
impl SourceStamp {
    fn read(path: &Path) -> Result<Self> {
        let metadata = std::fs::metadata(path)?;
        Ok(Self {
            length: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            changed: {
                use std::os::unix::fs::MetadataExt;
                (
                    metadata.ctime(),
                    metadata.ctime_nsec(),
                    metadata.dev(),
                    metadata.ino(),
                )
            },
        })
    }
}
impl DecodeSession {
    pub fn new(source: &Path, program: &Program, cancel: &Cancellation) -> Result<Self> {
        use std::io::Write;
        let kuna = Kuna::discover();
        kuna.version(cancel)?;
        let stamp = SourceStamp::read(source)?;
        if stamp.length > 256 * 1024 * 1024 {
            return Err(Error::Unsupported(
                "Input exceeds the supported analysis size".into(),
            ));
        }
        let bytes = std::fs::read(source)?;
        if format!("sha256:{:x}", Sha256::digest(&bytes)) != program.source_identity()
            || SourceStamp::read(source)? != stamp
        {
            return Err(Error::Engine(
                "Input changed; reopen it before decoding".into(),
            ));
        }
        let mut input = tempfile::Builder::new()
            .prefix("kirin-analysis-")
            .tempfile()?;
        input.write_all(&bytes)?;
        input.flush()?;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(Self {
            kuna,
            input,
            source: source.into(),
            stamp,
            image: program.image.clone(),
        })
    }
    pub fn discover_strings(&self, program: &mut Program, cancel: &Cancellation) -> Result<()> {
        if program.raw_image.is_some() {
            return Ok(());
        }
        let bytes = process::run_output_with_priority(
            &self.kuna.executable,
            &[
                OsStr::new("strings"),
                self.input.path().as_os_str(),
                OsStr::new("--encoding"),
                OsStr::new("ascii"),
                OsStr::new("--no-xrefs"),
                OsStr::new("--json"),
            ],
            cancel,
            Duration::from_secs(10),
            true,
        )?;
        let strings: wire::Strings = serde_json::from_slice(&process::checked_output(bytes)?)?;
        crate::image::add_strings(program, &std::fs::read(self.input.path())?, strings.strings)?;
        program.revision += 1;
        Ok(())
    }
    pub fn verify(&self, program: &Program) -> Result<()> {
        if program.image != self.image || SourceStamp::read(&self.source)? != self.stamp {
            return Err(Error::Engine(
                "Input changed; reopen it before decoding".into(),
            ));
        }
        Ok(())
    }
    pub fn decode_function(
        &self,
        program: &mut Program,
        address: u64,
        cancel: &Cancellation,
    ) -> Result<Vec<String>> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }
        let function = program
            .functions
            .iter()
            .find(|f| f.start == address)
            .ok_or_else(|| Error::Protocol("Unknown function".into()))?;
        if function.end - function.start > 64 * 1024 {
            return Err(Error::Unsupported("Function exceeds the automatic 64 KiB job budget; use manual disassembly for a bounded range".into()));
        }
        let range = function.start..function.end;
        self.decode_range(program, range, cancel)
    }
    pub fn decode_range(
        &self,
        program: &mut Program,
        range: Range<u64>,
        cancel: &Cancellation,
    ) -> Result<Vec<String>> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }
        if range.end.saturating_sub(range.start) > 64 * 1024 {
            return Err(Error::Unsupported("Function exceeds the automatic 64 KiB job budget; disassemble a smaller range manually".into()));
        }
        self.kuna
            .decode_range_mut(self.input.path(), program, range, cancel, true)
    }
}
