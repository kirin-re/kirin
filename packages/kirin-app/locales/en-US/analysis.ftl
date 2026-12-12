## Failures of analysis operations. $detail is text from the engine, the operating system, or a
## file reader, and it is not translated.

analysis-io-failed = A file could not be read or written: { $detail }
analysis-protocol-failed = The engine sent an answer that Kirin cannot use: { $detail }
analysis-engine-failed = The engine failed: { $detail }
analysis-timed-out = The engine did not answer in time
analysis-output-limit = The engine produced more output than Kirin accepts
# $limit is a size such as "2.0 GiB".
analysis-memory-limit = Analysis needs more than the { $limit } of memory available to it. Close other applications and try again.
analysis-out-of-memory = The engine ran out of memory. Close other applications and try again.
analysis-cancelled = Analysis cancelled

## Input or engine builds that Kirin does not support.

analysis-static-library = This file is a static library. Import it to choose its members.
analysis-unknown-container = Kirin cannot read this file format: { $detail }
analysis-malformed = The file is malformed: { $detail }
analysis-no-mapped-segments = The file has no segments that Kirin can map into memory
analysis-compressed-sections = The file has compressed sections that are loaded into memory, and Kirin cannot read them
# $format is the name of an object file format, such as MachO.
analysis-object-format = Kirin cannot load { $format } object files. It loads ELF and COFF object files.
analysis-no-allocated-sections = The object file has no sections that are loaded into memory
analysis-thin-archive = This is a thin archive, which only refers to the files of its members. Import those files instead.
analysis-thin-member-missing = The member file “{ $path }” of the thin archive does not exist
analysis-no-member = The archive has no member “{ $selector }”
# $problem is the reason that the settings do not fit.
analysis-raw-image = The raw import settings do not fit the file: { $problem }
# $found and $expected are protocol version numbers.
analysis-engine-protocol = The engine uses protocol { $found }, but this version of Kirin uses protocol { $expected }. Use the kirin-engine that was built with this version of Kirin.
# $found and $expected are Kuna release tags.
analysis-engine-build = The engine is built on Kuna { $found }, but this version of Kirin expects { $expected }. Use the kirin-engine that was built with this version of Kirin.

## Requests that Kirin refuses until the user changes something. $address is a hexadecimal
## address, and $range is a range of addresses.

analysis-input-changed = The file changed since it was imported. Import it again.
analysis-input-changed-while-read = The file changed while Kirin read it. Try again.
# $identity is the start of the content hash of the file.
analysis-file-unavailable = The file { $identity } is not available. Open the project that contains it.
analysis-region-file-unavailable = A memory region reads a file that is not available
analysis-svd-unavailable = The SVD file changed or is not available. Choose it again.
analysis-disassembly-changed-mapping = Kirin cannot disassemble memory whose mapping was changed. Restore the loader layout first.
analysis-decompile-changed-mapping = Kirin cannot decompile while the memory layout differs from the file. Restore the loader layout first.
analysis-not-a-function = Select a known function to decompile
analysis-no-instruction-at = No instruction decodes at { $address }
analysis-no-instructions-in = No instructions decode in { $range }
analysis-unmapped = { $address } is not in mapped memory
analysis-range-unmapped = The range { $range } is empty or is not in contiguous mapped memory
analysis-overlaps-data = The range overlaps defined data. Undefine the data first.
analysis-splits-instruction = The range starts or ends inside an existing instruction. Undefine the instruction first.
analysis-decoding-splits-instruction = Decoding would end inside an existing instruction, so the existing analysis was kept
# $limit is a size such as "64.0 KiB".
analysis-function-too-large = The function is larger than the { $limit } that automatic decoding handles. Disassemble it in smaller ranges.
analysis-invalid-local-name = The local variable name is not a valid C identifier of at most 128 characters
analysis-invalid-comment = The comment is empty, too long, or contains a null character
analysis-invalid-declaration = The type declaration is empty, too long, or contains control characters
analysis-annotation-rejected = The decompiler did not apply the change: { $reason }
analysis-no-named-functions = The program has no named functions
analysis-nothing-to-fingerprint = None of the named functions is long enough to fingerprint

## Debug info that could not be read.

analysis-dwarf-missing = The file has no DWARF debug info
analysis-dwarf-unreadable = The DWARF debug info could not be read: { $detail }

## Analysis notes. $error is a failure from the messages above. $reason is text from the engine,
## a file reader, or another part of Kirin.

analysis-note-imports-unreadable = The imports could not be read: { $reason }
analysis-note-exports-unreadable = The exports could not be read: { $reason }
analysis-note-names-not-demangled = Names could not be demangled: { $error }
analysis-note-overlays =
    { $count ->
        [one] One alternative ELF mapping is kept in an overlay address space.
       *[other] { $count } alternative ELF mappings are kept in overlay address spaces.
    } Automatic analysis uses the primary mapping.
analysis-note-fixups-incomplete = Some load-time fixups could not be read, so their slots show the bytes of the file: { $reason }
analysis-note-pointers-incomplete = Some stored pointers were not typed automatically: { $reason }
analysis-note-discovery-unavailable = Function discovery failed: { $reason }
analysis-note-label-decoding-failed = Decoding from labels failed: { $error }
analysis-note-decoding-stopped = Decoding { $range } stopped at { $address }: { $reason }
analysis-note-decoding-incomplete = Decoding { $range } is incomplete
analysis-note-walk-mismatch =
    { $count ->
        [one] One instruction that the reference walk decoded in { $range } decodes differently in the listing
       *[other] { $count } instructions that the reference walk decoded in { $range } decode differently in the listing
    }
analysis-note-automatic-decoding-failed = Automatic decoding at { $address } failed: { $error }
analysis-note-pointer-discovery-failed = Function discovery from code pointers failed: { $error }
analysis-note-strings-unavailable = Strings could not be found: { $error }
analysis-note-references-unavailable = References could not be found: { $error }
analysis-note-signature-file-missing = The signature file “{ $path }” does not exist, so it was not matched
analysis-note-signature-file-unused = The signature file “{ $path }” was not used: { $reason }
analysis-note-signature-matching-failed = Signature matching failed: { $error }
analysis-note-debug-info-unavailable = The debug info could not be read: { $reason }
# $resident and $available are sizes such as "2.0 GiB", or "?" if the system does not report them.
analysis-note-analysis-paused = Automatic analysis paused to keep memory free. Kirin uses { $resident }, and { $available } is available. Resume from the status bar, or change Analysis memory in Preferences → Analysis.
analysis-note-saved-code-suspended = The disassembly saved at { $address } is not applied while the memory regions are edited
analysis-note-saved-data-unmapped = The data saved at { $address } is not applied, because its bytes are not mapped
analysis-note-analysis-stopped = Background analysis stopped: { $reason }
analysis-note-rebuild-failed = The analysis could not be rebuilt: { $reason }
analysis-note-cache-not-saved = The analysis could not be saved to the cache: { $reason }
analysis-note-options-not-applied = The analysis options were not applied: { $reason }
analysis-note-classification-failed = The saved classifications could not be applied: { $reason }

## Facts about a function that the listing and previews show in a list separated by " · ".
## They start in lowercase.

# $file is the name of a signature file, such as libc.sig, or a format such as FLIRT.
analysis-matched-by = matched by { $file }
# $library is the file name of a shared library, such as libc.so.6.
linkage-imported-from = imported from { $library }
linkage-imported = imported
# $name is the exported symbol name.
linkage-exported-as = exported as { $name }

## Opening and analyzing programs.

open-no-file = This program has no file to open
open-is-project = This is a Kirin project. Open it with File → Open project…
open-file-read-differently = This version of Kirin reads the project's file differently and cannot open it. Import the binary again.
open-file-changed-while-restoring = The file changed while its analysis was being restored. Open it again.
# $error is the reason from the operating system or the cache reader, in English.
open-saved-analysis-unusable = The saved analysis could not be used: { $error }. Open the binary again to analyze it.
open-saved-analysis-other-program = The saved analysis is for another program. Open the binary again to analyze it.
# $error is the reason from the operating system, in English.
analysis-paused-error = Automatic analysis paused: { $error }

## Linkage and signature matches in the Context panel.

linkage-detail-imported-from = Imported from { $library }
linkage-detail-imported = Imported
linkage-detail-exported-as = Exported as { $name }
# $library is a library name from a FLIRT file, and $file is the signature file, such as libc.sig.
analysis-match-library = { $library } · { $file }
# $format is FLIRT or Function ID.
analysis-match-file = { $file } ({ $format })
