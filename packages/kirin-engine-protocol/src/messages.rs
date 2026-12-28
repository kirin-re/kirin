//! Request and response messages for one-off engine runs and persistent servers.
//!
//! One-off runs exchange a [`Query`] for a [`Reply`]. Servers read an [`Open`] message to load a
//! program, reply with [`Opened`], and then exchange [`Request`] and [`Answer`] messages. Any
//! failed operation returns a [`Failure`].

use crate::{EngineTypes, Input, Op};
use kirin_core::{
    data::{DataSymbol, Encoding},
    decompiler::{CommentSpan, EngineType, LineMapping, Split, Token, UnionField, Variable},
    program::{
        InstructionReference, LoadFixup, NameSource, ObjectSection, WalkedInstruction, WalkedTable,
    },
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Why a request failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    /// Error message from the engine, such as a load error or a panic.
    Engine(String),

    /// The request allocated more than its allowance.
    OutOfMemory,

    /// The request was cancelled.
    Cancelled,
}

//
// MARK: One-off runs
//

/// Request that a one-off run reads.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Query {
    /// Loads a program and lists its functions.
    Discover {
        /// Program to load.
        input: Input,

        /// Number of decode lanes for discovery. `None` uses the engine default.
        lanes: Option<usize>,
    },

    /// Lists the strings in the mapped bytes of a program.
    Strings { input: Input },

    /// Demangles each name.
    Demangle { names: Vec<String> },

    /// Lists the registers of a CMSIS-SVD device description.
    SvdRegisters { path: PathBuf },

    /// Lists the members of an archive.
    ArchiveMembers { path: PathBuf },

    /// Lists the available targets for raw image import.
    Targets,
}

/// Reply that a one-off run writes. Each [`Query`] variant has a matching variant here.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Reply {
    /// Reply to [`Query::Discover`].
    Discovered(Box<Discovery>),
    /// Reply to [`Query::Strings`].
    Strings(Vec<FoundString>),

    /// Reply to [`Query::Demangle`].
    ///
    /// The names are in the order of the query. A name is `None` if it is not mangled.
    Demangled(Vec<Option<String>>),

    /// Reply to [`Query::SvdRegisters`]. The registers are sorted by address.
    SvdRegisters(Vec<DataSymbol>),
    /// Reply to [`Query::ArchiveMembers`].
    ArchiveMembers(Vec<ArchiveMember>),

    /// Reply to [`Query::Targets`]. The targets are in the order of the language definitions.
    Targets(Vec<kirin_core::raw_image::Target>),
}

/// Result of discovering the functions of a program.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Discovery {
    /// SLEIGH language ID that the program was loaded with.
    pub target: String,

    /// Reason that discovery found no executable function.
    ///
    /// `None` if discovery found at least one executable function.
    pub error: Option<String>,
    /// Functions that discovery found.
    pub functions: Vec<Function>,
    /// Facts established while loading the program.
    pub load_facts: LoadFacts,
}

/// Function the engine discovered.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Function {
    /// Name of the function.
    pub name: String,
    /// Starting address of the function.
    pub address: u64,
    /// Size of the function in bytes.
    pub size: u64,
    /// Origin of `name`, or `None` if the engine did not record one.
    pub name_source: Option<NameSource>,
}

/// Facts that the loader established from the file and its metadata.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LoadFacts {
    /// Slots whose loaded bytes differ from the file. They are sorted by address.
    pub fixups: Vec<LoadFixup>,

    /// Reason that some fixups could not be read. `None` if every fixup was read.
    pub fixups_incomplete: Option<String>,

    /// Data slots that contain a pointer. They are sorted by address.
    pub pointers: Vec<DataPointer>,
    /// Part of the program that [`LoadFacts::pointers`] covers.
    pub pointer_coverage: PointerCoverage,

    /// Sorted entry addresses of the functions that never return.
    pub noreturn: Vec<u64>,

    /// Sorted extents of single functions that unwind or debug metadata describe.
    pub function_bodies: Vec<(u64, u64)>,

    /// Layout that the loader chose for a relocatable object, which has no addresses of its own.
    ///
    /// `None` if the program is not a relocatable object.
    pub object: Option<ObjectLayout>,
}

/// Section and external-symbol addresses assigned by the loader for a relocatable object.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectLayout {
    /// Sections of the object in address order.
    pub sections: Vec<ObjectSection>,

    /// `(symbol index, address)` for each external symbol referenced by a relocation.
    ///
    /// Includes COMMON symbols at their storage addresses.
    pub externals: Vec<(usize, u64)>,

    /// Address range of the external symbol slots, which contain no bytes.
    pub external_range: Option<std::ops::Range<u64>>,
}

/// Data slot that contains a pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataPointer {
    /// Address of the slot.
    pub slot: u64,

    /// Width of the slot in bytes.
    pub width: u8,
}

/// Part of the program's data pointers that [`LoadFacts::pointers`] lists.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PointerCoverage {
    /// The list contains every pointer in the metadata.
    Complete,

    /// The list contains pointers from the readable portion of the metadata.
    Partial { reason: Option<String> },

    /// The program has pointer metadata of a kind the engine does not read.
    Unsupported { reason: Option<String> },

    /// The program has no pointer metadata.
    #[default]
    None,
}

/// String found in mapped bytes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FoundString {
    /// Starting address of the string.
    pub address: u64,

    /// Length in bytes, including the terminator.
    pub byte_length: u64,

    /// Encoding of the characters: ASCII, UTF-8 with a multi-byte sequence, or
    /// little-endian UTF-16.
    pub encoding: Encoding,
    /// If true, the string ends with a NUL terminator.
    pub nul_terminated: bool,
    /// Characters of the string.
    pub text: String,
}

/// Member of an archive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveMember {
    /// Selector of the member, which is `name` or `name#K`.
    pub selector: String,
    /// Size of the member in bytes.
    pub size: u64,

    /// If true, the engine can load the member as an object file.
    pub object: bool,
}

//
// MARK: Servers
//

/// First message that a server reads.
///
/// It contains the program to load and the work to do on it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Open {
    /// Program to load.
    pub input: Input,
    /// Server mode for this program, which also determines how the engine loads it.
    pub purpose: Purpose,

    /// Bytes that each request may allocate beyond the loaded program.
    ///
    /// The limit applies only on platforms that can enforce it.
    pub memory: Option<u64>,
}

/// Work that a server does with its program.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Purpose {
    /// Decompiling, identifying, and fingerprinting functions.
    Decompile {
        /// Types to install before the load-time passes so that debug info uses them.
        types: EngineTypes,

        /// Program-scoped directives to apply at load time, such as `typedef`.
        directives: Vec<String>,

        /// CMSIS-SVD file whose registers are declared as volatile globals.
        svd: Option<PathBuf>,
    },

    /// Lifting code windows. Loading skips the discovery walk over the whole image.
    Decode,

    /// Finding references by walking every function of the program.
    ///
    /// The walk starts when the server opens the program. The answer to each
    /// [`Request::References`] contains what the walk found since the previous one.
    References {
        /// Address ranges of peripheral registers that no region maps.
        ///
        /// Accesses to these registers count as references in the same way as accesses to mapped
        /// memory.
        peripherals: Vec<std::ops::Range<u64>>,
    },
}

/// Response written after [`Open`] once the program has loaded.
///
/// If loading fails, the server writes a [`Failure`] instead.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Opened {
    /// Number of seconds that loading took.
    pub seconds: f64,

    /// `(declaration, reason)` for each declaration that the engine could not install.
    pub refused: Vec<(String, String)>,
}

/// Request to a server. Each variant has a matching [`Answer`] variant.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Request {
    /// Decompiles a function.
    Decompile(Decompile),
    /// Identifies library functions.
    Identify(Identify),
    /// Fingerprints named functions.
    SignatureRecords(SignatureRecords),
    /// Writes signature files.
    WriteSignatures(WriteSignatures),

    /// Lifts the instructions of each window to raw p-code. One answer contains every window.
    ///
    /// A window ends at the first code unit that does not decode.
    Lift(Vec<Window>),

    /// Lists instructions as plain disassembly shows them.
    Disassemble(Window),

    /// Returns what the walk found since the previous request.
    ///
    /// The server sends the answer once the walk finishes another function or ends.
    References {
        /// Function entry for the walk to visit next if that entry is still queued.
        first: Option<u64>,
    },

    /// Stops the request with this envelope ID.
    Cancel,
}

/// Answer of a server to a [`Request`]. Each request variant has a matching variant here.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Answer {
    /// Answer to [`Request::Decompile`].
    Decompiled(Box<Decompiled>),
    /// Answer to [`Request::Identify`].
    Identified(Identified),
    /// Answer to [`Request::SignatureRecords`].
    SignatureRecords(Vec<SignatureRecord>),
    /// Answer to [`Request::WriteSignatures`].
    SignaturesWritten(SignaturesWritten),
    /// Answer to [`Request::Lift`]. Windows appear in the same order as in the request.
    Lifted(Vec<Lifted>),
    /// Answer to [`Request::Disassemble`].
    Disassembled(Vec<PlainInstruction>),
    /// Answer to [`Request::References`].
    References(WalkedReferences),
    /// The request failed for the reason in [`Failure`].
    Failed(Failure),
}

//
// MARK: References
//

/// Incremental results from a [`Purpose::References`] server's reference walk since the
/// previous answer.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WalkedReferences {
    /// References found in functions walked since the previous answer.
    ///
    /// When `complete` is true, they cover the whole program.
    pub references: Vec<InstructionReference>,

    /// If true, the walk is complete and `references` replaces the provisional results from
    /// earlier answers.
    ///
    /// Earlier answers are provisional. The walk settles some references only after it has
    /// walked every function. On 32-bit ARM, it can also walk a function again with another
    /// start.
    pub complete: bool,

    /// Entries of the functions walked since the previous answer.
    pub entries: Vec<u64>,

    /// Instructions decoded since the previous answer.
    ///
    /// The walk decodes each instruction once, so when it has walked a function, every
    /// instruction reachable from its entry was in this or an earlier answer.
    pub instructions: Vec<WalkedInstruction>,

    /// Jump tables read since the previous answer.
    pub tables: Vec<WalkedTable>,
}

//
// MARK: Decompiling
//

/// Request to decompile one function.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Decompile {
    /// Address of the function.
    pub address: u64,

    /// Program-scoped directives (`prototype`, `data`) for this request only.
    pub program: Vec<String>,

    /// Function-scoped directives, such as `name`, `type`, and `comment`.
    pub function: Vec<String>,

    /// Print language, such as `rust-language`. `None` uses the program's print language.
    pub language: Option<String>,

    /// Values split out of their variables.
    pub splits: Vec<Split>,

    /// Union fields forced at data-flow edges.
    pub facets: Vec<UnionField>,
}

/// Answer to [`Decompile`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decompiled {
    /// Print language, such as `c-language`.
    pub language: String,

    /// Outcome of each directive in the request.
    ///
    /// Program-scoped directives come first, and each group is in request order.
    pub directives: Vec<DirectiveOutcome>,

    /// One flag per split in the request.
    ///
    /// A flag is true if the value ended up in a variable of its own.
    pub splits: Vec<bool>,

    /// One flag per facet in the request.
    ///
    /// A flag is true if the forced field was read at that edge.
    pub facets: Vec<bool>,

    /// Decompiled function, or the reason that the engine could not decompile it.
    pub function: Result<DecompiledFunction, String>,
}

/// Output of decompiling one function.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DecompiledFunction {
    /// Name of the function.
    pub name: String,
    /// Text of the decompiled function.
    pub code: String,

    /// Byte ranges of the instructions that make up the function.
    pub ranges: Vec<(u64, u64)>,

    /// Analysis warnings. Each includes its line and address when they are known.
    pub warnings: Vec<String>,
    /// Instructions that contribute to each line of `code`.
    pub line_mappings: Vec<LineMapping>,
    /// Variables of the function.
    pub variables: Vec<Variable>,
    /// Types that the engine used or recovered for the function.
    pub types: Vec<EngineType>,

    /// Token map of `code`, or empty if it could not be verified.
    pub tokens: Vec<Token>,

    /// Spans of the comments that the request placed. They are in request order.
    pub comments: Vec<CommentSpan>,
}

/// Outcome of one directive.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DirectiveOutcome {
    /// Text of the directive.
    pub directive: String,

    /// Engine status word, such as `applied`, `unused`, or `rejected`.
    pub status: String,
    /// Detail that comes with the status, if any.
    pub detail: Option<String>,

    /// If true, the directive stopped the decompile.
    pub fatal: bool,
}

//
// MARK: Signatures
//

/// Request to identify library functions at known function starts.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Identify {
    /// `(start, name)` of each function to identify. The name is `None` if the function has no
    /// name yet.
    pub functions: Vec<(u64, Option<String>)>,
    /// FLIRT signature files to match against.
    pub flirt: Vec<PathBuf>,
    /// Function-ID databases to match against.
    pub fid: Vec<PathBuf>,

    /// Number of decode lanes for building the listing.
    pub lanes: usize,
}

/// Answer to [`Identify`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Identified {
    /// Library name of each function that a signature matched.
    pub names: Vec<LibraryName>,

    /// Outcome for each signature file and each function-ID database.
    pub files: Vec<SignatureFile>,
}

/// Library name for a function.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibraryName {
    /// Address of the function.
    pub address: u64,
    /// Library name of the function.
    pub name: String,
    /// Kind of signature that matched the function.
    pub by: Matcher,

    /// Signature file or database that matched.
    pub file: PathBuf,

    /// Library name from the FLIRT file header, if present.
    pub library: Option<String>,
}

/// Kind of signature that matched a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Matcher {
    /// FLIRT signature.
    Flirt,
    /// Function-ID database.
    Fid,
}

/// Outcome for one signature file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignatureFile {
    /// Signature file or database.
    pub path: PathBuf,
    /// Kind of the file.
    pub kind: Matcher,

    /// Reason that the file was not used. `None` if it was used.
    pub unused: Option<String>,
}

/// Request to fingerprint named functions.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignatureRecords {
    /// `(address, name)` of each function to fingerprint.
    pub functions: Vec<(u64, String)>,
    /// Number of decode lanes for fingerprinting.
    pub lanes: usize,
}

/// Signatures computed for one named function.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignatureRecord {
    /// Address of the function.
    pub address: u64,
    /// Name of the function.
    pub name: String,

    /// Function-ID hashes. `None` for a function too short to hash.
    pub fid: Option<FidHashes>,

    /// FLIRT pattern in hex, where each variable byte is written as `..`.
    ///
    /// `None` for a function with too few fixed leading bytes.
    pub pattern: Option<String>,
}

/// Function-ID hashes of a function.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct FidHashes {
    /// Operand-masked digest independent of function position and relocations.
    ///
    /// Records in the function-ID database are indexed by this hash.
    pub full_hash: u64,
    /// Digest that also folds in usable scalar values.
    ///
    /// Used to break ties between functions with the same `full_hash`.
    pub specific_hash: u64,
    /// Number of code units in the function. Calls are not counted.
    pub code_unit_size: i16,
    /// Count of the scalar values that `specific_hash` folds in. The count is capped at 127.
    pub specific_addl: u8,
    /// If true, the hashed body ends with a terminator, such as a return or a halt.
    pub terminated: bool,
}

/// Request to write signature files from [`SignatureRecord`]s.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WriteSignatures {
    /// Fingerprints to write into the files.
    pub records: Vec<SignatureRecord>,
    /// FLIRT file to write, if any.
    pub flirt: Option<PathBuf>,
    /// Function-ID database to write, if any.
    pub fid: Option<PathBuf>,

    /// Library name written into the FLIRT header.
    pub library: String,
}

/// Answer to [`WriteSignatures`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignaturesWritten {
    /// Number of function-ID records written.
    pub fid_records: usize,
    /// Number of FLIRT modules written.
    pub flirt_modules: usize,

    /// Groups of names that were left out of the FLIRT file because their functions have
    /// identical bytes.
    pub collisions: Vec<Vec<String>>,
}

//
// MARK: Decoding
//

/// Range of code to lift or list. An instruction count or a byte count bounds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    /// Address where the window starts.
    pub start: u64,

    /// Largest number of instructions in the window.
    pub count: Option<u32>,

    /// Largest number of bytes in the window.
    pub bytes: Option<u64>,
}

/// Lifted window of a [`Request::Lift`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Lifted {
    /// Names of the address spaces. [`crate::Varnode::space`] indexes this list.
    pub spaces: Vec<String>,
    /// Instructions of the window in decode order.
    pub instructions: Vec<Instruction>,

    /// P-code operations of every instruction in the window.
    ///
    /// Each instruction's operations immediately follow the previous instruction's. All
    /// instructions share this one list so that a window of thousands of instructions does not
    /// allocate a list for each one.
    pub ops: Vec<Op>,

    /// Inputs of every operation in `ops`.
    ///
    /// Each operation's inputs immediately follow the previous operation's.
    pub inputs: Vec<crate::Varnode>,

    /// Architectural names of registers used in this window, as `(offset, size, name)`.
    pub registers: Vec<(u64, u64, String)>,

    /// Decode failure that ended the window. `None` if the window ended for another reason.
    pub error: Option<DecodeError>,
    /// Why the window ended.
    pub stop: Stop,

    /// If true, the window ended before it reached the bounds of the request.
    pub truncated: bool,
    /// Notes that the lift recorded about the window.
    pub notes: Vec<String>,
}

/// Why a lifted window ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stop {
    /// An instruction did not decode.
    DecodeError,

    /// The window reached its instruction count.
    InstructionLimit,

    /// The window reached the end of mapped memory.
    MappedEnd,

    /// The window reached its byte count.
    RangeEnd,
}

/// Instruction of a lifted window.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Instruction {
    /// Address of the instruction.
    pub address: u64,
    /// Bytes of the instruction.
    pub bytes: Vec<u8>,
    /// Mnemonic, such as `mov`.
    pub mnemonic: String,
    /// Operands as the engine prints them.
    pub operands: String,

    /// Number of p-code operations for this instruction in [`Lifted::ops`].
    ///
    /// Each instruction's operations immediately follow the previous instruction's.
    pub ops: u32,

    /// Number of context writes committed by the instruction.
    ///
    /// For example, a Thumb `it` instruction commits the condition for the next instructions. An
    /// instruction with no p-code and no commits does nothing.
    pub context_commits: u32,

    /// Compact encoded operand pieces tiling `operands` ([`kirin_core::encoding::OperandPieces`]).
    pub operand_pieces: Vec<u8>,
}

/// Code unit that failed to decode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodeError {
    /// Address of the code unit.
    pub address: u64,
    /// Error message from the decoder.
    pub message: String,
}

/// Instruction as plain disassembly shows it. A delay slot is its own instruction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlainInstruction {
    /// Address of the instruction.
    pub address: u64,
    /// Size of the instruction in bytes.
    pub size: u64,
    /// Mnemonic, such as `mov`.
    pub mnemonic: String,
    /// Operands as the engine prints them.
    pub operands: String,
}
