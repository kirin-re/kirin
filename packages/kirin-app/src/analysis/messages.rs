//! Text of analysis errors and notes for the user.
//!
//! `kirin-analysis` and `kirin-core` report failures and notes as data. The functions here turn
//! them into translated messages. Text that the engine, the operating system, or a file reader
//! produced is shown inside a translated message, without translation of its own.

use kirin_core::analysis::LibraryMatch;
use kirin_core::note::{Failure, Note, Refusal, Unsupported};
use std::ops::Range;

/// Returns the message for `error` that the user sees.
pub fn error_text(error: &kirin_analysis::Error) -> String {
    failure_text(&error.into())
}

/// Returns a lowercase phrase such as "matched by libc.sig" that lists facts of a function show.
pub fn library_match_text(matched: &LibraryMatch) -> String {
    tr!("analysis-matched-by", file = matched.source())
}

/// Returns the library and signature file that matched a function, as the Context panel shows them.
///
/// The text is the FLIRT library name and the file name. Without a library name, it is the file
/// name and its format, or the format alone if no file is recorded.
pub fn library_match_source(matched: &LibraryMatch) -> String {
    let source = matched.source();
    match &matched.library {
        Some(library) => tr!(
            "analysis-match-library",
            library = library.as_str(),
            file = source
        ),
        None if matched.file.is_some() => tr!(
            "analysis-match-file",
            file = source,
            format = matched.by.label()
        ),
        None => source,
    }
}

/// Returns the message for `note` that the user sees.
pub fn note_text(note: &Note) -> String {
    match note {
        Note::Engine(text) => text.clone(),
        Note::ImportsUnreadable { reason } => {
            tr!("analysis-note-imports-unreadable", reason = reason.as_str())
        }
        Note::ExportsUnreadable { reason } => {
            tr!("analysis-note-exports-unreadable", reason = reason.as_str())
        }
        Note::NamesNotDemangled { failure } => {
            tr!(
                "analysis-note-names-not-demangled",
                error = failure_text(failure)
            )
        }
        Note::Overlays { count } => tr!("analysis-note-overlays", count = *count),
        Note::FixupsIncomplete { reason } => {
            tr!("analysis-note-fixups-incomplete", reason = reason.as_str())
        }
        Note::PointersIncomplete { reason } => {
            tr!(
                "analysis-note-pointers-incomplete",
                reason = reason.as_str()
            )
        }
        Note::DiscoveryUnavailable { reason } => {
            tr!(
                "analysis-note-discovery-unavailable",
                reason = reason.as_str()
            )
        }
        Note::LabelDecodingFailed { failure } => {
            tr!(
                "analysis-note-label-decoding-failed",
                error = failure_text(failure)
            )
        }
        Note::DecodingStopped {
            range,
            address,
            reason,
        } => tr!(
            "analysis-note-decoding-stopped",
            range = range_text(range),
            address = address_text(*address),
            reason = reason.as_str(),
        ),
        Note::DecodingIncomplete { range } => {
            tr!(
                "analysis-note-decoding-incomplete",
                range = range_text(range)
            )
        }
        Note::WalkMismatch { count, range } => tr!(
            "analysis-note-walk-mismatch",
            count = *count,
            range = range_text(range),
        ),
        Note::AutomaticDecodingFailed { address, failure } => tr!(
            "analysis-note-automatic-decoding-failed",
            address = address_text(*address),
            error = failure_text(failure),
        ),
        Note::PointerDiscoveryFailed { failure } => {
            tr!(
                "analysis-note-pointer-discovery-failed",
                error = failure_text(failure)
            )
        }
        Note::StringsUnavailable { failure } => {
            tr!(
                "analysis-note-strings-unavailable",
                error = failure_text(failure)
            )
        }
        Note::ReferencesUnavailable { failure } => {
            tr!(
                "analysis-note-references-unavailable",
                error = failure_text(failure)
            )
        }
        Note::SignatureFileMissing { path } => tr!(
            "analysis-note-signature-file-missing",
            path = path.display().to_string(),
        ),
        Note::SignatureFileUnused { path, reason } => tr!(
            "analysis-note-signature-file-unused",
            path = path.display().to_string(),
            reason = reason.as_str(),
        ),
        Note::SignatureMatchingFailed { failure } => {
            tr!(
                "analysis-note-signature-matching-failed",
                error = failure_text(failure)
            )
        }
        Note::DebugInfoUnavailable { reason } => {
            tr!(
                "analysis-note-debug-info-unavailable",
                reason = reason.as_str()
            )
        }
        Note::AnalysisPaused {
            resident,
            available,
        } => {
            let size = |bytes: Option<u64>| bytes.map_or_else(|| "?".to_owned(), gib);
            tr!(
                "analysis-note-analysis-paused",
                resident = size(*resident),
                available = size(*available),
            )
        }
        Note::SavedCodeSuspended { address } => tr!(
            "analysis-note-saved-code-suspended",
            address = address_text(*address),
        ),
        Note::SavedDataUnmapped { address } => tr!(
            "analysis-note-saved-data-unmapped",
            address = address_text(*address),
        ),
        Note::AnalysisStopped { reason } => {
            tr!("analysis-note-analysis-stopped", reason = reason.as_str())
        }
        Note::RebuildFailed { reason } => {
            tr!("analysis-note-rebuild-failed", reason = reason.as_str())
        }
        Note::CacheNotSaved { reason } => {
            tr!("analysis-note-cache-not-saved", reason = reason.as_str())
        }
        Note::OptionsNotApplied { reason } => {
            tr!(
                "analysis-note-options-not-applied",
                reason = reason.as_str()
            )
        }
        Note::ClassificationFailed { reason } => {
            tr!(
                "analysis-note-classification-failed",
                reason = reason.as_str()
            )
        }
    }
}

fn failure_text(failure: &Failure) -> String {
    match failure {
        Failure::Io(detail) => tr!("analysis-io-failed", detail = detail.as_str()),
        Failure::Protocol(detail) => tr!("analysis-protocol-failed", detail = detail.as_str()),
        Failure::Engine(detail) => tr!("analysis-engine-failed", detail = detail.as_str()),
        Failure::Unsupported(unsupported) => unsupported_text(unsupported),
        Failure::Refused(refusal) => refusal_text(refusal),
        Failure::TimedOut => tr!("analysis-timed-out"),
        Failure::OutputLimit => tr!("analysis-output-limit"),
        Failure::Memory { limit: Some(limit) } => tr!("analysis-memory-limit", limit = gib(*limit)),
        Failure::Memory { limit: None } => tr!("analysis-out-of-memory"),
        Failure::Cancelled => tr!("analysis-cancelled"),
    }
}

fn unsupported_text(unsupported: &Unsupported) -> String {
    match unsupported {
        Unsupported::StaticLibrary => tr!("analysis-static-library"),
        Unsupported::UnknownContainer { detail } => {
            tr!("analysis-unknown-container", detail = detail.as_str())
        }
        Unsupported::Malformed { detail } => tr!("analysis-malformed", detail = detail.as_str()),
        Unsupported::NoMappedSegments => tr!("analysis-no-mapped-segments"),
        Unsupported::CompressedSections => tr!("analysis-compressed-sections"),
        Unsupported::ObjectFormat { format } => {
            tr!("analysis-object-format", format = format.as_str())
        }
        Unsupported::NoAllocatedSections => tr!("analysis-no-allocated-sections"),
        Unsupported::ThinArchive => tr!("analysis-thin-archive"),
        Unsupported::ThinMemberMissing { path } => tr!(
            "analysis-thin-member-missing",
            path = path.display().to_string(),
        ),
        Unsupported::NoMember { selector } => {
            tr!("analysis-no-member", selector = selector.as_str())
        }
        Unsupported::RawImage(problem) => tr!(
            "analysis-raw-image",
            problem = super::open::raw_image_problem_text(*problem),
        ),
        Unsupported::EngineProtocol { found, expected } => tr!(
            "analysis-engine-protocol",
            found = *found,
            expected = *expected,
        ),
        Unsupported::EngineBuild { found, expected } => tr!(
            "analysis-engine-build",
            found = found.as_str(),
            expected = expected.as_str(),
        ),
    }
}

fn refusal_text(refusal: &Refusal) -> String {
    match refusal {
        Refusal::InputChanged => tr!("analysis-input-changed"),
        Refusal::InputChangedWhileRead => tr!("analysis-input-changed-while-read"),
        Refusal::FileUnavailable { identity } => {
            tr!("analysis-file-unavailable", identity = identity.as_str())
        }
        Refusal::RegionFileUnavailable => tr!("analysis-region-file-unavailable"),
        Refusal::SvdUnavailable => tr!("analysis-svd-unavailable"),
        Refusal::DisassemblyInChangedMapping => tr!("analysis-disassembly-changed-mapping"),
        Refusal::DecompileWithChangedMapping => tr!("analysis-decompile-changed-mapping"),
        Refusal::NotAFunction => tr!("analysis-not-a-function"),
        Refusal::NoInstructionAt { address } => {
            tr!(
                "analysis-no-instruction-at",
                address = address_text(*address)
            )
        }
        Refusal::NoInstructionsIn { range } => {
            tr!("analysis-no-instructions-in", range = range_text(range))
        }
        Refusal::Unmapped { address } => {
            tr!("analysis-unmapped", address = address_text(*address))
        }
        Refusal::RangeUnmapped { range } => {
            tr!("analysis-range-unmapped", range = range_text(range))
        }
        Refusal::OverlapsData => tr!("analysis-overlaps-data"),
        Refusal::SplitsInstruction => tr!("analysis-splits-instruction"),
        Refusal::DecodingSplitsInstruction => tr!("analysis-decoding-splits-instruction"),
        Refusal::FunctionTooLarge { limit } => tr!(
            "analysis-function-too-large",
            limit = crate::text::byte_size(*limit),
        ),
        Refusal::InvalidLocalName => tr!("analysis-invalid-local-name"),
        Refusal::InvalidComment => tr!("analysis-invalid-comment"),
        Refusal::InvalidDeclaration => tr!("analysis-invalid-declaration"),
        Refusal::AnnotationRejected { reason } => {
            tr!("analysis-annotation-rejected", reason = reason.as_str())
        }
        Refusal::NoNamedFunctions => tr!("analysis-no-named-functions"),
        Refusal::NothingToFingerprint => tr!("analysis-nothing-to-fingerprint"),
    }
}

fn address_text(address: u64) -> String {
    format!("0x{address:x}")
}

fn range_text(range: &Range<u64>) -> String {
    format!("0x{:x}–0x{:x}", range.start, range.end)
}

// Memory sizes are shown in GiB, because the allowance and the engine caps are several GiB.
fn gib(bytes: u64) -> String {
    tr!(
        "size-gib",
        size = format!("{:.1}", bytes as f64 / (1u64 << 30) as f64)
    )
}
