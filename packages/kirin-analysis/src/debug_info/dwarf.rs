//! DWARF debug info as C declarations.
//!
//! The text is used in the debug-info layer and on the import page of the Types panel. The import
//! uses the same parser, preview, and undo step as a pasted header, so the result matches what the
//! user saw.
//!
//! Record layouts are written out rather than recomputed. A struct member is written with its byte
//! offset (`/* 0x10 */`), and a record is written with its size (`// 0x48 bytes`).
//!
//! Only types with C names are written, so C++ templates and similar names are skipped. A member of
//! such a type becomes a byte array of its size, and a pointer to such a type becomes `void *`.
//! Each type name is written once, with its first definition.

use gimli::{AttributeValue, EndianSlice, Reader as _, RunTimeEndian};
use object::{Object, ObjectSection};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fmt::Write as _,
};

//
// MARK: Declarations
//

/// C declarations read by [`declarations`] from an object's debug info.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Declarations {
    /// C text defining every written type.
    pub text: String,

    /// Number of types written to `text`.
    pub count: usize,

    /// Number of definitions skipped because an earlier definition with the same name has
    /// a different layout.
    pub duplicates: usize,

    /// C declarations of the functions with code. They use the types in `text`.
    ///
    /// An example declaration is `long sum(struct node *list)`.
    pub functions: Vec<Entity>,

    /// C declarations of the variables at fixed addresses (e.g. `struct cfg config`).
    pub globals: Vec<Entity>,

    /// Distinct source languages of the compilation units (e.g. `DW_LANG_C99`).
    pub languages: Vec<String>,

    /// If true, the object is relocatable.
    ///
    /// Its addresses are section offsets, so the caller matches entities to the program by name.
    pub relocatable: bool,

    /// Offset of the call frame address (CFA) from the stack pointer at function entry.
    ///
    /// The engine applies this offset to the `DW_OP_fbreg` offsets of locals. `None` means
    /// the architecture has no known offset.
    pub cfa: Option<i64>,
}

/// Function or variable with a known address in the debug info.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entity {
    /// Name of the function or variable. It is a C identifier.
    pub name: String,

    /// Address of the entity. For a relocatable object, it is a section offset.
    pub address: u64,

    /// C declaration of the entity.
    pub declaration: String,

    /// Name, frame-base offset, and C declaration for each named stack local in the function.
    ///
    /// The offset comes from `DW_OP_fbreg`. Only direct children of the function are listed, so
    /// locals in nested blocks are left out.
    pub locals: Vec<(String, i64, String)>,
}

// Deepest nesting followed while spelling a type.
const DEPTH: usize = 32;

type Reader<'a> = gimli::RelocateReader<EndianSlice<'a, RunTimeEndian>, &'a Relocations>;

#[derive(Debug, Default)]
struct Relocations(object::read::RelocationMap);
impl gimli::read::Relocate<usize> for &Relocations {
    fn relocate_address(&self, offset: usize, value: u64) -> gimli::Result<u64> {
        Ok(self.0.relocate(offset as u64, value))
    }

    fn relocate_offset(&self, offset: usize, value: usize) -> gimli::Result<usize> {
        <usize as gimli::ReaderOffset>::from_u64(self.0.relocate(offset as u64, value as u64))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum Tag {
    Base,
    Struct,
    Union,
    Enum,
    Typedef,
    Pointer,
    Array,
    Function,

    /// Qualifier such as const, volatile, restrict, or atomic. Its `ty` is the qualified type.
    Qualifier,
    Member,

    /// C++ base class. The writer spells it as a `_base` member.
    Inheritance,

    /// C++ pointer to a member. It is an offset, or a function pointer and an adjustment.
    MemberPointer,
    Enumerator,
    Parameter,
    Variadic,
    Subrange,

    /// Function with code. Its `ty` is the return type, and its children are the parameters.
    Subprogram,

    /// Variable. It has an `address` only if it is at a fixed address.
    Variable,

    /// Entry that the writer does not spell (e.g. a namespace). Its children are still
    /// read.
    #[default]
    Other,
}

/// Debug-info entry in the graph that `write` spells as C.
///
/// Entries are linked by key. For DWARF the key is the `.debug_info` offset, and for a PDB
/// it is a type index or a generated number.
#[derive(Debug, Default)]
pub(super) struct Die {
    pub(super) tag: Tag,
    pub(super) name: Option<String>,

    /// Size of the type in bytes.
    pub(super) size: Option<u64>,

    /// Type of the entry. For a pointer or typedef it is the target, and for a function it is
    /// the return type.
    pub(super) ty: Option<usize>,

    /// If true, the entry is only a declaration of its record or function.
    pub(super) declaration: bool,

    /// Encoding of a base type (`DW_ATE_*`). Examples are signed and float.
    pub(super) encoding: Option<gimli::DwAte>,

    /// Byte offset of a member, or the value of an enumerator.
    pub(super) location: Option<i64>,

    /// Width in bits of a bitfield member.
    pub(super) bit_size: Option<u64>,

    /// Bit offset from the start of the containing record (DWARF 4 and later).
    pub(super) data_bit_offset: Option<u64>,

    /// Element count of a subrange.
    pub(super) count: Option<u64>,

    /// If true, the function type has an explicit parameter prototype.
    ///
    /// When false, a function type without parameters accepts any arguments.
    pub(super) prototyped: bool,

    /// Entry address of a subprogram, or the fixed address of a variable.
    pub(super) address: Option<u64>,

    /// Offset of a local from the frame base (`DW_OP_fbreg`).
    pub(super) frame_offset: Option<i64>,

    /// Key of the entry that this one completes or copies.
    ///
    /// It is the declaration in `DW_AT_specification` or the abstract instance in
    /// `DW_AT_abstract_origin`.
    pub(super) origin: Option<usize>,
    pub(super) children: Vec<usize>,
}

/// Writes a graph of debug-info entries as C declarations.
///
/// The graph comes from DWARF or from another format translated into the same shape.
/// Types are written first, then the placed functions and globals.
pub(super) fn write(dies: &HashMap<usize, Die>, pointer: usize) -> Declarations {
    Writer::new(dies, pointer).write()
}

/// Reason a file's DWARF could not be read as declarations.
#[derive(Debug)]
pub enum DwarfError {
    /// The file has no `.debug_info` section.
    Missing,

    /// The file or archive member could not be opened.
    Source(crate::Error),

    /// The file or its DWARF is malformed. Contains the reader's English error message.
    Unreadable(String),
}

impl std::fmt::Display for DwarfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => f.write_str("The file has no DWARF debug info"),
            Self::Source(error) => write!(f, "{error}"),
            Self::Unreadable(text) => f.write_str(text),
        }
    }
}

// The readers below report malformed input as text.
impl From<String> for DwarfError {
    fn from(text: String) -> Self {
        Self::Unreadable(text)
    }
}

/// Reads the embedded DWARF of `object` as C declarations.
///
/// `object` is an object file (an ELF, Mach-O, or PE file).
///
/// # Errors
///
/// Returns `DwarfError::Missing` if `object` has no `.debug_info` section, and
/// `DwarfError::Unreadable` if the file or its DWARF cannot be read.
pub fn declarations(object: &[u8]) -> Result<Declarations, DwarfError> {
    declarations_with(object, None)
}

//
// MARK: Sections
//

// Decompressed DWARF sections and their relocations keyed by section name.
type Sections<'a> = HashMap<&'static str, (Cow<'a, [u8]>, Relocations)>;

fn sections<'a>(file: &object::File<'a>) -> Result<Sections<'a>, String> {
    let mut sections = HashMap::new();

    for id in [
        gimli::SectionId::DebugAbbrev,
        gimli::SectionId::DebugInfo,
        gimli::SectionId::DebugStr,
        gimli::SectionId::DebugStrOffsets,
        gimli::SectionId::DebugLine,
        gimli::SectionId::DebugLineStr,
        gimli::SectionId::DebugAddr,
        gimli::SectionId::DebugRngLists,
        gimli::SectionId::DebugRanges,
    ] {
        // In a separate debug file, the other program sections are NOBITS and contain no debug
        // info.
        if let Some(section) = file
            .section_by_name(id.name())
            .filter(|s| s.kind() != object::SectionKind::UninitializedData)
        {
            let data = section
                .uncompressed_data()
                .map_err(|e| format!("{} could not be decompressed: {e}", id.name()))?;
            let relocations = section.relocation_map().unwrap_or_default();
            sections.insert(id.name(), (data, Relocations(relocations)));
        }
    }

    Ok(sections)
}

fn load<'a>(
    sections: &'a Sections<'_>,
    endian: RunTimeEndian,
    empty: &'a Relocations,
) -> Result<gimli::Dwarf<Reader<'a>>, String> {
    gimli::Dwarf::load(|id| -> Result<Reader<'_>, gimli::Error> {
        let (data, relocations) = sections
            .get(id.name())
            .map_or((&[][..], empty), |(d, r)| (&**d, r));
        Ok(gimli::RelocateReader::new(
            EndianSlice::new(data, endian),
            relocations,
        ))
    })
    .map_err(|e| e.to_string())
}

/// Reads the DWARF of `object` like [`declarations`] and resolves references into `sup`.
///
/// `sup` is the supplementary file named in `.gnu_debugaltlink`, which dwz writes for a
/// package's debug files.
///
/// # Errors
///
/// Returns an error if `object` has no DWARF, if a file cannot be read, or if the debug info
/// imports supplementary units and `sup` is `None`.
pub fn declarations_with(object: &[u8], sup: Option<&[u8]>) -> Result<Declarations, DwarfError> {
    let file = object::File::parse(object).map_err(|e| format!("Not an object file: {e}"))?;

    let endian = if file.is_little_endian() {
        RunTimeEndian::Little
    } else {
        RunTimeEndian::Big
    };
    let main = sections(&file)?;
    if !main.contains_key(".debug_info") {
        return Err(DwarfError::Missing);
    }

    let sup_file = sup
        .map(|bytes| object::File::parse(bytes).map_err(|e| format!("Not an object file: {e}")))
        .transpose()?;
    let sup_sections = sup_file.as_ref().map(sections).transpose()?;
    let empty = Relocations::default();
    let mut dwarf = load(&main, endian, &empty)?;
    let sup_dwarf = sup_sections
        .as_ref()
        .map(|found| load(found, endian, &empty))
        .transpose()?
        .map(std::sync::Arc::new);
    if let Some(sup) = &sup_dwarf {
        dwarf.sup = Some(sup.clone());
    }

    let mut dies = Dies::default();
    let mut units = dwarf.units();

    while let Some(header) = units.next().map_err(|e| e.to_string())? {
        let unit = dwarf.unit(header).map_err(|e| e.to_string())?;
        dies.read_unit(&dwarf, &unit)
            .map_err(|e| format!("Invalid debug info: {e}"))?;
    }

    // Reads the supplementary units that the program imports, along with their own imports.
    if let Some(sup) = &sup_dwarf {
        dies.sup = true;

        // An import is the offset of an entry inside a unit. The unit is found by the range it
        // spans.
        let mut headers = Vec::new();
        let mut units = sup.units();

        while let Some(header) = units.next().map_err(|e| e.to_string())? {
            let start = header.offset().0;
            headers.push((start, start + header.length_including_self(), header));
        }
        let mut read = HashSet::new();

        while let Some(offset) = dies.imported.pop() {
            let Some((start, _, header)) = headers
                .iter()
                .find(|(start, end, _)| (*start..*end).contains(&offset))
            else {
                continue;
            };
            if !read.insert(*start) {
                continue;
            }
            let unit = sup.unit(header.clone()).map_err(|e| e.to_string())?;
            dies.read_unit(sup, &unit)
                .map_err(|e| format!("Invalid supplementary debug info: {e}"))?;
        }
    } else if !dies.imported.is_empty() {
        return Err(DwarfError::Unreadable(
            "This debug info refers to a supplementary file (dwz) that was not found".into(),
        ));
    }

    let mut declarations = Writer::new(&dies.dies, file.is_64() as usize * 4 + 4).write();
    declarations.languages = dies.languages;
    declarations.relocatable = file.kind() == object::ObjectKind::Relocatable;
    declarations.cfa = {
        use object::Architecture as A;

        match file.architecture() {
            A::X86_64 | A::X86_64_X32 => Some(8),
            A::I386 => Some(4),
            A::Aarch64 | A::Arm | A::Sparc64 | A::PowerPc | A::PowerPc64 => Some(0),
            A::Riscv64 => Some(8),
            _ => None,
        }
    };

    Ok(declarations)
}

//
// MARK: Entries
//

#[derive(Default)]
struct Dies {
    // Entries keyed by `.debug_info` offset. The `SUP` bit is set in the keys of supplementary
    // entries.
    dies: HashMap<usize, Die>,
    languages: Vec<String>,
    // If true, the units being read come from the supplementary file.
    sup: bool,
    // Offsets of imported supplementary units that are still to be read.
    imported: Vec<usize>,
}

// Bit that marks an offset in the supplementary file.
const SUP: usize = 1 << (usize::BITS - 1);

impl Dies {
    fn global(&self, unit: &gimli::Unit<Reader<'_>>, offset: gimli::UnitOffset) -> usize {
        offset.to_unit_section_offset(unit).0 | if self.sup { SUP } else { 0 }
    }

    fn reference(
        &self,
        unit: &gimli::Unit<Reader<'_>>,
        value: AttributeValue<Reader<'_>>,
    ) -> Option<usize> {
        match value {
            AttributeValue::UnitRef(offset) => Some(self.global(unit, offset)),
            AttributeValue::DebugInfoRef(offset) => Some(offset.0 | if self.sup { SUP } else { 0 }),
            AttributeValue::DebugInfoRefSup(offset) => Some(offset.0 | SUP),
            _ => None,
        }
    }

    fn read_unit<'a>(
        &mut self,
        dwarf: &gimli::Dwarf<Reader<'a>>,
        unit: &gimli::Unit<Reader<'a>>,
    ) -> gimli::Result<()> {
        let mut tree = unit.entries_tree(None)?;
        let root = tree.root()?;
        if let Some(AttributeValue::Language(language)) =
            root.entry().attr_value(gimli::DW_AT_language)
        {
            let name = language
                .static_string()
                .map_or_else(|| format!("DW_LANG_{:#x}", language.0), str::to_owned);
            if !self.languages.contains(&name) {
                self.languages.push(name);
            }
        }
        self.read_node(dwarf, unit, root)?;
        Ok(())
    }

    fn read_node<'a>(
        &mut self,
        dwarf: &gimli::Dwarf<Reader<'a>>,
        unit: &gimli::Unit<Reader<'a>>,
        node: gimli::EntriesTreeNode<'_, '_, Reader<'a>>,
    ) -> gimli::Result<Option<usize>> {
        let entry = node.entry();
        let offset = self.global(unit, entry.offset());
        if entry.tag() == gimli::DW_TAG_imported_unit {
            // This unit includes a unit from the supplementary file.
            match entry.attr_value(gimli::DW_AT_import) {
                Some(AttributeValue::DebugInfoRefSup(target)) => self.imported.push(target.0),
                Some(AttributeValue::DebugInfoRef(target)) if self.sup => {
                    self.imported.push(target.0)
                }
                _ => {}
            }
        }
        let tag = match entry.tag() {
            gimli::DW_TAG_base_type => Tag::Base,
            gimli::DW_TAG_structure_type | gimli::DW_TAG_class_type => Tag::Struct,
            gimli::DW_TAG_union_type => Tag::Union,
            gimli::DW_TAG_enumeration_type => Tag::Enum,
            gimli::DW_TAG_typedef => Tag::Typedef,
            gimli::DW_TAG_pointer_type
            | gimli::DW_TAG_reference_type
            | gimli::DW_TAG_rvalue_reference_type => Tag::Pointer,
            gimli::DW_TAG_array_type => Tag::Array,
            gimli::DW_TAG_subroutine_type => Tag::Function,
            gimli::DW_TAG_const_type
            | gimli::DW_TAG_volatile_type
            | gimli::DW_TAG_restrict_type
            | gimli::DW_TAG_atomic_type => Tag::Qualifier,
            gimli::DW_TAG_member => Tag::Member,
            gimli::DW_TAG_inheritance => Tag::Inheritance,
            gimli::DW_TAG_ptr_to_member_type => Tag::MemberPointer,
            gimli::DW_TAG_enumerator => Tag::Enumerator,
            gimli::DW_TAG_formal_parameter => Tag::Parameter,
            gimli::DW_TAG_unspecified_parameters => Tag::Variadic,
            gimli::DW_TAG_subrange_type => Tag::Subrange,
            gimli::DW_TAG_subprogram => Tag::Subprogram,
            gimli::DW_TAG_variable => Tag::Variable,
            _ => Tag::Other,
        };
        let mut die = Die {
            tag,
            name: None,
            size: None,
            ty: None,
            declaration: false,
            encoding: None,
            location: None,
            bit_size: None,
            data_bit_offset: None,
            count: None,
            prototyped: false,
            address: None,
            frame_offset: None,
            origin: None,
            children: Vec::new(),
        };
        let mut upper = None;
        let mut lower = 0i64;
        if tag != Tag::Other {
            for attribute in entry.attrs() {
                let value = attribute.value();

                match attribute.name() {
                    gimli::DW_AT_name => {
                        die.name = dwarf
                            .attr_string(unit, value)
                            .ok()
                            .and_then(|s| s.to_string_lossy().ok().map(|s| s.into_owned()));
                    }
                    gimli::DW_AT_byte_size => die.size = attribute.udata_value(),
                    gimli::DW_AT_type => die.ty = self.reference(unit, value),
                    gimli::DW_AT_declaration => die.declaration = true,
                    gimli::DW_AT_prototyped => die.prototyped = true,
                    gimli::DW_AT_encoding => {
                        if let AttributeValue::Encoding(encoding) = value {
                            die.encoding = Some(encoding);
                        }
                    }
                    gimli::DW_AT_data_member_location => {
                        die.location = attribute.udata_value().map(|v| v as i64)
                    }
                    gimli::DW_AT_const_value => {
                        // Reading a signed enumerator value through `udata` returns an unsigned
                        // value, so read it using the attribute's own encoding.
                        die.location = match value {
                            AttributeValue::Sdata(v) => Some(v),
                            AttributeValue::Udata(v) => Some(v as i64),
                            AttributeValue::Data1(v) => Some(v.into()),
                            AttributeValue::Data2(v) => Some(v.into()),
                            AttributeValue::Data4(v) => Some(v.into()),
                            AttributeValue::Data8(v) => Some(v as i64),
                            _ => None,
                        }
                    }
                    gimli::DW_AT_bit_size => die.bit_size = attribute.udata_value(),
                    gimli::DW_AT_data_bit_offset => die.data_bit_offset = attribute.udata_value(),
                    gimli::DW_AT_count => die.count = attribute.udata_value(),
                    gimli::DW_AT_upper_bound => upper = attribute.sdata_value(),
                    gimli::DW_AT_lower_bound => lower = attribute.sdata_value().unwrap_or(0),
                    gimli::DW_AT_low_pc => die.address = dwarf.attr_address(unit, value)?,
                    gimli::DW_AT_location => {
                        if let AttributeValue::Exprloc(expression) = value {
                            die.frame_offset = frame_offset(unit, expression.clone());
                            die.address = fixed_address(dwarf, unit, expression);
                        }
                    }
                    gimli::DW_AT_specification | gimli::DW_AT_abstract_origin => {
                        die.origin = self.reference(unit, value)
                    }
                    _ => {}
                }
            }
        }
        if tag == Tag::Subrange && die.count.is_none() {
            die.count = upper.and_then(|upper| u64::try_from(upper - lower + 1).ok());
        }
        let mut children = node.children();

        while let Some(child) = children.next()? {
            if let Some(child) = self.read_node(dwarf, unit, child)? {
                die.children.push(child);
            }
        }
        if tag == Tag::Other {
            // Types nested in functions, namespaces, or the unit itself are reached through their
            // own entries.
            return Ok(None);
        }
        self.dies.insert(offset, die);
        Ok(Some(offset))
    }
}

// Reads a location that is a single fixed address (`DW_OP_addr` or `DW_OP_addrx`),
// optionally plus a constant.
fn fixed_address<'a>(
    dwarf: &gimli::Dwarf<Reader<'a>>,
    unit: &gimli::Unit<Reader<'a>>,
    expression: gimli::Expression<Reader<'a>>,
) -> Option<u64> {
    let mut operations = expression.operations(unit.encoding());
    let address = match operations.next().ok()?? {
        gimli::Operation::Address { address } => address,
        gimli::Operation::AddressIndex { index } => dwarf.address(unit, index).ok()?,
        _ => return None,
    };

    // A global merged by clang global merging is an offset into the merged block.
    match operations.next().ok()? {
        None => Some(address),
        Some(gimli::Operation::PlusConstant { value }) => operations
            .next()
            .ok()?
            .is_none()
            .then(|| address.checked_add(value))
            .flatten(),
        Some(_) => None,
    }
}

// Reads a location that is a single offset from the frame base (`DW_OP_fbreg`).
fn frame_offset(
    unit: &gimli::Unit<Reader<'_>>,
    expression: gimli::Expression<Reader<'_>>,
) -> Option<i64> {
    let mut operations = expression.operations(unit.encoding());
    let gimli::Operation::FrameOffset { offset } = operations.next().ok()?? else {
        return None;
    };
    operations.next().ok()?.is_none().then_some(offset)
}

// Builtin names of the C parser. Typedefs with these names are not written.
const BUILTIN: &[&str] = &[
    "int8_t",
    "int16_t",
    "int32_t",
    "int64_t",
    "uint8_t",
    "uint16_t",
    "uint32_t",
    "uint64_t",
    "size_t",
    "ssize_t",
    "intptr_t",
    "uintptr_t",
    "ptrdiff_t",
    "off_t",
    "wchar_t",
    "char16_t",
    "bool",
    "u8",
    "u16",
    "u32",
    "u64",
    "i8",
    "i16",
    "i32",
    "i64",
    "f32",
    "f64",
    "byte",
    "word",
    "dword",
    "qword",
    "uint",
    "ulong",
    "uchar",
    "ushort",
    "ptr",
    "pointer",
    "BYTE",
    "WORD",
    "DWORD",
    "QWORD",
    "BOOL",
    "INT",
    "LONG",
    "UINT",
    "ULONG",
    "UCHAR",
    "USHORT",
    "SHORT",
    "CHAR",
    "WCHAR",
    "PVOID",
    "LPVOID",
    "SIZE_T",
    "LONGLONG",
    "ULONGLONG",
    "ULONG_PTR",
    "LONG_PTR",
    "DWORD_PTR",
    "undefined",
    "undefined1",
    "undefined2",
    "undefined4",
    "undefined8",
    "float4",
    "float8",
];

//
// MARK: Writer
//

struct Writer<'a> {
    dies: &'a HashMap<usize, Die>,
    pointer: u64,
    // Entry chosen to be written for each type name.
    chosen: HashMap<String, usize>,
    // Typedef names of unnamed records (`typedef struct { } T;`) keyed by record.
    named_by: HashMap<usize, String>,
    done: HashSet<usize>,
    writing: HashSet<usize>,
    text: String,
    count: usize,
    duplicates: usize,
}

impl<'a> Writer<'a> {
    fn new(dies: &'a HashMap<usize, Die>, pointer: usize) -> Self {
        let mut named_by = HashMap::new();
        let mut typedefs: Vec<(&usize, &Die)> =
            dies.iter().filter(|(_, d)| d.tag == Tag::Typedef).collect();
        typedefs.sort_unstable_by_key(|(offset, _)| **offset);

        for (_, typedef) in typedefs {
            if let (Some(target), Some(name)) = (typedef.ty, &typedef.name)
                && dies.get(&target).is_some_and(|t| t.name.is_none())
            {
                named_by.entry(target).or_insert_with(|| name.clone());
            }
        }

        Self {
            dies,
            pointer: pointer as u64,
            chosen: HashMap::new(),
            named_by,
            done: HashSet::new(),
            writing: HashSet::new(),
            text: String::new(),
            count: 0,
            duplicates: 0,
        }
    }

    fn write(mut self) -> Declarations {
        // Candidates are visited in offset order, so the definition from the first unit is used.
        let mut offsets: Vec<usize> = self.dies.keys().copied().collect();
        offsets.sort_unstable();

        for offset in &offsets {
            let die = &self.dies[offset];
            let Some(name) = self.writable_name(*offset) else {
                continue;
            };
            if die.tag == Tag::Typedef && BUILTIN.contains(&name.as_str()) {
                continue;
            }
            match self.chosen.get(&name) {
                Some(&first) if first != *offset => {
                    if !self.same(first, *offset) {
                        self.duplicates += 1;
                    }
                }
                Some(_) => {}
                None => {
                    self.chosen.insert(name, *offset);
                }
            }
        }

        // Names reserved to the implementation, such as `__uint8_t` or `_IO_FILE`, are
        // written only when a type uses them.
        let mut chosen: Vec<usize> = self
            .chosen
            .iter()
            .filter(|(name, _)| !reserved(name))
            .map(|(_, offset)| *offset)
            .collect();
        chosen.sort_unstable();

        for offset in chosen {
            self.emit(offset);
        }

        let (functions, globals) = self.entities(&offsets);
        Declarations {
            text: self.text,
            count: self.count,
            duplicates: self.duplicates,
            functions,
            globals,
            ..Default::default()
        }
    }

    // Declares the functions with code and the variables at fixed addresses in C. The types that
    // they use are written first, even behind a pointer so that every declaration can be parsed
    // against the text.
    fn entities(&mut self, offsets: &[usize]) -> (Vec<Entity>, Vec<Entity>) {
        let mut functions = Vec::new();
        let mut globals = Vec::new();
        let mut placed = HashSet::new();

        for offset in offsets {
            let die = &self.dies[offset];
            let Some(address) = die.address else {
                continue;
            };
            if die.declaration || !matches!(die.tag, Tag::Subprogram | Tag::Variable) {
                continue;
            }
            if !placed.insert((die.tag == Tag::Subprogram, address)) {
                continue;
            }
            let chain = self.origins(*offset);
            let Some(name) = chain
                .iter()
                .find_map(|o| self.dies[o].name.clone())
                .filter(|name| kirin_core::types::identifier(name))
            else {
                continue;
            };
            let ty = chain.iter().find_map(|o| self.dies[o].ty);
            if die.tag == Tag::Variable {
                let Some(ty) = ty else {
                    continue;
                };
                self.require(ty, 0);
                let declaration = self.declare(Some(ty), &name, 0);
                globals.push(Entity {
                    name,
                    address,
                    declaration,
                    locals: Vec::new(),
                });
                continue;
            }

            // An abstract instance has all of the parameters, but an optimized copy may not.
            let source = chain
                .iter()
                .rev()
                .copied()
                .find(|o| {
                    self.dies[o]
                        .children
                        .iter()
                        .any(|c| matches!(self.dies[c].tag, Tag::Parameter | Tag::Variadic))
                })
                .unwrap_or(*offset);
            let prototyped = chain.iter().any(|o| self.dies[o].prototyped);
            let mut params = Vec::new();
            let mut variadic = false;
            let mut known = HashSet::new();

            for child in &self.dies[&source].children {
                let param = &self.dies[child];

                match param.tag {
                    Tag::Variadic => variadic = true,
                    Tag::Parameter => {
                        let links = self.origins(*child);
                        let ty = links.iter().find_map(|o| self.dies[o].ty);
                        let name = links
                            .iter()
                            .find_map(|o| self.dies[o].name.clone())
                            .filter(|n| kirin_core::types::identifier(n) && known.insert(n.clone()))
                            .unwrap_or_default();
                        params.push((ty, name));
                    }
                    _ => {}
                }
            }

            // Without a prototype or parameters, the arguments are unknown.
            if !prototyped && params.is_empty() {
                continue;
            }
            if params.iter().any(|(ty, _)| ty.is_none()) {
                continue;
            }
            for (ty, _) in &params {
                self.require(ty.unwrap(), 0);
            }
            if let Some(ty) = ty {
                self.require(ty, 0);
            }
            let mut list: Vec<String> = params
                .iter()
                .map(|(ty, name)| self.declare(*ty, name, 1))
                .collect();
            if variadic {
                list.push("...".into());
            }
            if list.is_empty() {
                list.push("void".into());
            }
            let declaration = self.declare(ty, &format!("{name}({})", list.join(", ")), 0);
            let found: Vec<_> = self.dies[offset]
                .children
                .iter()
                .map(|c| &self.dies[c])
                .filter_map(|c| {
                    // A parameter's stack slot is listed with a `_1` suffix (`count_1`) so
                    // that its name does not collide with the parameter.
                    let name = match c.tag {
                        Tag::Variable => c.name.clone()?,
                        Tag::Parameter => format!("{}_1", c.name.as_ref()?),
                        _ => return None,
                    };
                    Some((name, c.frame_offset?, c.ty?))
                })
                .filter(|(name, _, _)| kirin_core::types::identifier(name))
                .collect();
            let mut locals = Vec::new();

            for (local, frame, ty) in found {
                self.require(ty, 0);
                let declaration = self.declare(Some(ty), &local, 1);
                locals.push((local, frame, declaration));
            }
            functions.push(Entity {
                name,
                address,
                declaration,
                locals,
            });
        }

        (functions, globals)
    }

    // Returns `offset` followed by the entries reached through `origin`. Nearer entries come
    // first.
    fn origins(&self, offset: usize) -> Vec<usize> {
        let mut chain = vec![offset];

        while chain.len() < 8 {
            match self.dies[chain.last().unwrap()].origin {
                Some(next) if self.dies.contains_key(&next) && !chain.contains(&next) => {
                    chain.push(next)
                }
                _ => break,
            }
        }
        chain
    }

    // Writes every named type that can be reached from `ty`. Types behind pointers are included.
    fn require(&mut self, ty: usize, depth: usize) {
        if depth > DEPTH {
            return;
        }

        let Some(die) = self.dies.get(&ty) else {
            return;
        };

        match die.tag {
            Tag::Pointer | Tag::Array | Tag::Qualifier => {
                if let Some(next) = die.ty {
                    self.require(next, depth + 1);
                }
            }
            Tag::Function => {
                let mut uses: Vec<usize> = die.ty.into_iter().collect();
                uses.extend(die.children.iter().filter_map(|c| self.dies[c].ty));

                for used in uses {
                    self.require(used, depth + 1);
                }
            }
            Tag::Struct | Tag::Union | Tag::Enum | Tag::Typedef => {
                if let Some(name) = self.writable_name(ty)
                    && self.chosen.get(&name) == Some(&ty)
                {
                    self.emit(ty);
                } else if die.tag == Tag::Typedef
                    && let Some(next) = die.ty
                {
                    self.require(next, depth + 1);
                } else {
                    self.prepare(ty, depth);
                }
            }
            _ => {}
        }
    }

    // Returns the name used when writing `offset`, or `None` if `offset` is not a type
    // definition with a C name.
    fn writable_name(&self, offset: usize) -> Option<String> {
        let die = &self.dies[&offset];

        let name = match die.tag {
            Tag::Struct | Tag::Union | Tag::Enum if !die.declaration => {
                return self.record_name(offset);
            }
            Tag::Typedef => {
                let name = die.name.clone()?;

                // For `typedef struct node node;` and `typedef struct { } T;`, only the record is
                // written, under its name. Kirin has a single type namespace, so the typedef is
                // not written.
                if let Some(target) = die.ty.and_then(|t| self.dies.get(&t))
                    && matches!(target.tag, Tag::Struct | Tag::Union | Tag::Enum)
                    && (target.name.is_none() || target.name.as_deref() == Some(&name))
                {
                    return None;
                }
                name
            }
            _ => return None,
        };

        kirin_core::types::identifier(&name).then_some(name)
    }

    // Returns the name of a record, using its typedef name (`typedef struct { } T;`) when
    // unnamed.
    fn record_name(&self, offset: usize) -> Option<String> {
        let die = &self.dies[&offset];
        if let Some(name) = &die.name {
            return kirin_core::types::identifier(name).then(|| name.clone());
        }
        let name = self.named_by.get(&offset)?;
        kirin_core::types::identifier(name).then(|| name.clone())
    }

    // Returns `true` if two definitions have the same layout. This happens when several units
    // include the same header. Such definitions are not counted as duplicates.
    fn same(&self, a: usize, b: usize) -> bool {
        let (a, b) = (&self.dies[&a], &self.dies[&b]);
        a.tag == b.tag
            && a.size == b.size
            && a.children.len() == b.children.len()
            && a.children.iter().zip(&b.children).all(|(x, y)| {
                let (x, y) = (&self.dies[x], &self.dies[y]);
                x.name == y.name && x.location == y.location
            })
    }

    fn emit(&mut self, offset: usize) {
        if self.done.contains(&offset) || !self.writing.insert(offset) {
            return;
        }

        let die = &self.dies[&offset];

        // Types used by name are written first.
        let mut uses = Vec::new();

        match die.tag {
            Tag::Typedef => uses.extend(die.ty),
            Tag::Struct | Tag::Union => {
                uses.extend(die.children.iter().filter_map(|c| self.dies[c].ty));
            }
            _ => {}
        }

        for used in uses {
            self.prepare(used, 0);
        }

        let mut text = String::new();

        match die.tag {
            Tag::Struct | Tag::Union => {
                let name = self.record_name(offset).unwrap_or_default();
                text.push_str(&self.record(offset, &name, 0));
                text.push_str(";\n\n");
            }
            Tag::Enum => {
                let name = self.record_name(offset).unwrap_or_default();
                text.push_str(&self.enumeration(offset, &name));
                text.push_str(";\n\n");
            }
            Tag::Typedef => {
                let name = die.name.clone().unwrap_or_default();
                let _ = writeln!(text, "typedef {};\n", self.declare(die.ty, &name, 0));
            }
            _ => {}
        }

        self.writing.remove(&offset);
        self.done.insert(offset);
        self.text.push_str(&text);
        self.count += 1;
    }

    // Writes the named types that can be reached from `ty` so that the spelling of `ty` can use
    // them.
    fn prepare(&mut self, ty: usize, depth: usize) {
        if depth > DEPTH {
            return;
        }

        let Some(die) = self.dies.get(&ty) else {
            return;
        };

        match die.tag {
            // Behind a pointer, a record is spelled by its tag, and a typedef that is not written
            // is spelled as its target type. Nothing needs to be written first.
            Tag::Pointer => {}
            Tag::Array | Tag::Qualifier => {
                if let Some(next) = die.ty {
                    self.prepare(next, depth + 1)
                }
            }
            Tag::Function => {
                let mut uses: Vec<usize> = die.ty.into_iter().collect();
                uses.extend(die.children.iter().filter_map(|c| self.dies[c].ty));

                for used in uses {
                    self.prepare(used, depth + 1);
                }
            }
            Tag::Struct | Tag::Union | Tag::Enum | Tag::Typedef => {
                if let Some(name) = self.writable_name(ty)
                    && self.chosen.get(&name) == Some(&ty)
                {
                    self.emit(ty);
                } else if die.tag == Tag::Typedef
                    && !die.name.as_deref().is_some_and(|n| BUILTIN.contains(&n))
                {
                    // For a typedef that names a record, the record is written under that name.
                    if let Some(target) = die.ty {
                        self.prepare(target, depth + 1);
                    }
                } else if die.name.is_none() && die.tag != Tag::Typedef {
                    // Anonymous records are written inline. The types of their members come first.
                    let uses: Vec<usize> = die
                        .children
                        .iter()
                        .filter_map(|c| self.dies[c].ty)
                        .collect();
                    for used in uses {
                        self.prepare(used, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }

    fn record(&self, offset: usize, name: &str, depth: usize) -> String {
        let die = &self.dies[&offset];

        let keyword = if die.tag == Tag::Union {
            "union"
        } else {
            "struct"
        };
        let indent = "    ".repeat(depth + 1);

        let mut text = if name.is_empty() {
            format!("{keyword} {{")
        } else {
            format!("{keyword} {name} {{")
        };

        if let Some(size) = die.size {
            let _ = write!(text, " // {size:#x} bytes");
        }

        text.push('\n');
        let mut unnamed = 0;

        for child in &die.children {
            let member = &self.dies[child];
            if !matches!(member.tag, Tag::Member | Tag::Inheritance) {
                continue;
            }

            // A member without a type is skipped, which leaves its bytes undefined in the C text.
            if member.ty.is_none_or(|t| !self.dies.contains_key(&t)) {
                continue;
            }
            let (byte, width) = match (member.bit_size, member.data_bit_offset) {
                (Some(width), Some(bits)) => {
                    let unit = member
                        .ty
                        .and_then(|t| self.size_of(t, 0))
                        .filter(|&s| s > 0)
                        .unwrap_or(4);
                    (Some(bits / (unit * 8) * unit), Some(width))
                }
                (Some(width), None) => (member.location.map(|l| l as u64), Some(width)),
                _ => (member.location.map(|l| l as u64), None),
            };
            let field = match &member.name {
                _ if member.tag == Tag::Inheritance => {
                    unnamed += 1;
                    if unnamed == 1 {
                        "_base".into()
                    } else {
                        format!("_base_{unnamed}")
                    }
                }
                Some(n) if kirin_core::types::identifier(n) => n.clone(),
                _ => {
                    unnamed += 1;
                    format!("_field_{unnamed}")
                }
            };
            text.push_str(&indent);
            if die.tag == Tag::Struct
                && let Some(byte) = byte
            {
                let _ = write!(text, "/* {byte:#x} */ ");
            }
            text.push_str(&self.declare(member.ty, &field, depth + 1));
            if let Some(width) = width {
                let _ = write!(text, " : {width}");
            }
            text.push_str(";\n");
        }

        text.push_str(&"    ".repeat(depth));
        text.push('}');

        text
    }

    fn enumeration(&self, offset: usize, name: &str) -> String {
        let die = &self.dies[&offset];
        let values: Vec<(String, i64)> = die
            .children
            .iter()
            .map(|c| &self.dies[c])
            .filter(|c| c.tag == Tag::Enumerator)
            .filter_map(|c| Some((c.name.clone()?, c.location?)))
            .filter(|(n, _)| kirin_core::types::identifier(n))
            .collect();
        let size = die.size.unwrap_or(4);
        let signed = values.iter().any(|(_, v)| *v < 0)
            || die
                .ty
                .and_then(|t| self.dies.get(&t))
                .and_then(|t| t.encoding)
                .is_some_and(|e| e == gimli::DW_ATE_signed || e == gimli::DW_ATE_signed_char);

        let underlying = match (size, signed) {
            (1, false) => "unsigned char",
            (1, true) => "signed char",
            (2, false) => "unsigned short",
            (2, true) => "short",
            (8, false) => "unsigned long long",
            (8, true) => "long long",
            (_, false) => "unsigned int",
            (_, true) => "int",
        };

        let mut text = if name.is_empty() {
            format!("enum : {underlying} {{")
        } else {
            format!("enum {name} : {underlying} {{")
        };

        for (i, (member, value)) in values.iter().enumerate() {
            let separator = if i == 0 { " " } else { ", " };
            let _ = write!(text, "{separator}{member} = {value}");
        }

        text.push_str(" }");

        text
    }

    fn size_of(&self, ty: usize, depth: usize) -> Option<u64> {
        if depth > DEPTH {
            return None;
        }

        let die = self.dies.get(&ty)?;

        match die.tag {
            Tag::Pointer => Some(die.size.unwrap_or(self.pointer)),
            Tag::MemberPointer => Some(die.size.unwrap_or_else(|| self.member_pointer(die))),
            Tag::Typedef | Tag::Qualifier => self.size_of(die.ty?, depth + 1),
            Tag::Array => {
                let element = self.size_of(die.ty?, depth + 1)?;
                let count: u64 = die
                    .children
                    .iter()
                    .map(|c| self.dies[c].count.unwrap_or(0))
                    .product();
                Some(element * count)
            }
            _ => die.size,
        }
    }

    // Returns the declaration of `inner` with type `ty`. `inner` is a name or a declarator built
    // around a name.
    fn declare(&self, ty: Option<usize>, inner: &str, depth: usize) -> String {
        let join = |base: &str, inner: &str| {
            if inner.is_empty() {
                base.to_owned()
            } else {
                format!("{base} {inner}")
            }
        };
        let Some(ty) = ty else {
            return join("void", inner);
        };
        let Some(die) = self.dies.get(&ty) else {
            return join("void", inner);
        };

        if depth > DEPTH {
            return join("void", inner);
        }

        match die.tag {
            Tag::Qualifier => self.declare(die.ty, inner, depth + 1),
            Tag::MemberPointer => self.bytes(ty, inner),
            Tag::Base => match base(die) {
                Some(base) => join(&base, inner),
                None => self.bytes(ty, inner),
            },
            Tag::Pointer => {
                let target = die.ty.and_then(|t| self.dies.get(&t));

                // A pointer to a type that cannot be written is `void *`.
                if target.is_some_and(|t| !self.spellable(t, die.ty.unwrap(), depth + 1)) {
                    return join("void", &format!("*{inner}"));
                }
                let wrapped = match target.map(|t| t.tag) {
                    Some(Tag::Array | Tag::Function) => format!("(*{inner})"),
                    _ => format!("*{inner}"),
                };
                self.declare(die.ty, &wrapped, depth + 1)
            }
            Tag::Array => {
                let counts: String = die
                    .children
                    .iter()
                    .map(|c| &self.dies[c])
                    .filter(|c| c.tag == Tag::Subrange)
                    .map(|c| format!("[{}]", c.count.unwrap_or(0)))
                    .collect();
                let counts = if counts.is_empty() {
                    "[0]".into()
                } else {
                    counts
                };
                self.declare(die.ty, &format!("{inner}{counts}"), depth + 1)
            }
            Tag::Function => {
                let mut params: Vec<String> = die
                    .children
                    .iter()
                    .map(|c| &self.dies[c])
                    .filter(|c| c.tag == Tag::Parameter)
                    .map(|c| self.declare(c.ty, "", depth + 1))
                    .collect();
                if die
                    .children
                    .iter()
                    .any(|c| self.dies[c].tag == Tag::Variadic)
                    || (!die.prototyped && params.is_empty())
                {
                    params.push("...".into());
                }
                if params.is_empty() {
                    params.push("void".into());
                }
                if params == ["..."] {
                    // C needs a named parameter before `...`.
                    params = vec!["void".into()];
                }
                self.declare(
                    die.ty,
                    &format!("{inner}({})", params.join(", ")),
                    depth + 1,
                )
            }
            Tag::Struct | Tag::Union | Tag::Enum => {
                let keyword = match die.tag {
                    Tag::Struct => "struct",
                    Tag::Union => "union",
                    _ => "enum",
                };

                match self.record_name(ty) {
                    // In C, a record tag may appear before its definition. An enumeration is
                    // referred to by name only if it is written.
                    Some(name)
                        if self.chosen.contains_key(&name)
                            || die.declaration
                            || die.tag != Tag::Enum =>
                    {
                        join(&format!("{keyword} {name}"), inner)
                    }
                    None if die.name.is_none() && die.tag != Tag::Enum => {
                        join(&self.record(ty, "", depth), inner)
                    }
                    None if die.name.is_none() => join(&self.enumeration(ty, ""), inner),
                    _ => self.bytes(ty, inner),
                }
            }
            Tag::Typedef => match &die.name {
                Some(name)
                    if BUILTIN.contains(&name.as_str())
                        || (self.chosen.get(name) == Some(&ty) && self.done.contains(&ty)) =>
                {
                    join(name, inner)
                }

                // A typedef that names a record is spelled as that record.
                _ if die
                    .ty
                    .and_then(|t| self.dies.get(&t))
                    .is_some_and(|t| matches!(t.tag, Tag::Struct | Tag::Union | Tag::Enum)) =>
                {
                    self.declare(die.ty, inner, depth + 1)
                }
                _ => self.declare(die.ty, inner, depth + 1),
            },
            _ => join("void", inner),
        }
    }

    // Returns `true` if a pointer target can be spelled. A named record can always be spelled by
    // its tag. An unnamed C++ entity cannot.
    fn spellable(&self, die: &Die, ty: usize, depth: usize) -> bool {
        if depth > DEPTH {
            return false;
        }

        match die.tag {
            Tag::Struct | Tag::Union | Tag::Enum => {
                self.record_name(ty).is_some() || die.name.is_none()
            }
            Tag::Qualifier | Tag::Typedef => die
                .ty
                .and_then(|t| Some((self.dies.get(&t)?, t)))
                .is_none_or(|(d, t)| {
                    (die.tag == Tag::Typedef
                        && die
                            .name
                            .as_deref()
                            .is_some_and(kirin_core::types::identifier))
                        || self.spellable(d, t, depth + 1)
                }),
            // A pointer to a byte-array type would be parsed as an array of pointers.
            Tag::Base => base(die).is_some(),
            Tag::MemberPointer => false,
            Tag::Other
            | Tag::Member
            | Tag::Inheritance
            | Tag::Enumerator
            | Tag::Parameter
            | Tag::Variadic
            | Tag::Subrange => false,
            _ => true,
        }
    }

    // Returns the Itanium ABI size of a member pointer. A data member pointer is an
    // offset, and a member function pointer is a function pointer and an adjustment.
    fn member_pointer(&self, die: &Die) -> u64 {
        let function = die
            .ty
            .and_then(|t| self.dies.get(&t))
            .is_some_and(|t| t.tag == Tag::Function);
        if function {
            self.pointer * 2
        } else {
            self.pointer
        }
    }

    // Spells a type that cannot be written in C as a byte array of its size.
    fn bytes(&self, ty: usize, inner: &str) -> String {
        match self.size_of(ty, 0) {
            Some(size) if size > 0 => format!("u8 {inner}[{size}]"),
            _ => format!("u8 {inner}[1]"),
        }
    }
}

// Returns `true` if `name` is reserved to the implementation (`__x` or `_X`).
fn reserved(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next() == Some('_')
        && chars
            .next()
            .is_some_and(|c| c == '_' || c.is_ascii_uppercase())
}

// Returns the Kirin short name of a base type. Kirin short names include the size. Returns `None`
// for a base type that only a byte array can represent.
fn base(die: &Die) -> Option<String> {
    let size = die.size.unwrap_or(4);

    Some(match die.encoding {
        Some(gimli::DW_ATE_boolean) if size == 1 => "bool".into(),
        Some(gimli::DW_ATE_float) if size == 4 => "f32".into(),
        Some(gimli::DW_ATE_float) if size == 8 => "f64".into(),
        Some(gimli::DW_ATE_signed_char | gimli::DW_ATE_unsigned_char)
            if size == 1 && die.name.as_deref() == Some("char") =>
        {
            "char".into()
        }
        Some(gimli::DW_ATE_signed | gimli::DW_ATE_signed_char) if matches!(size, 1 | 2 | 4 | 8) => {
            format!("i{}", size * 8)
        }
        Some(
            gimli::DW_ATE_unsigned
            | gimli::DW_ATE_unsigned_char
            | gimli::DW_ATE_boolean
            | gimli::DW_ATE_UTF,
        ) if matches!(size, 1 | 2 | 4 | 8) => format!("u{}", size * 8),
        // long double, __int128, and complex types are spelled as bytes.
        _ => return None,
    })
}

/// Reads the embedded DWARF from the program at `path` as C declarations.
///
/// `member` selects an archive member. The file is read synchronously, so call this function on a
/// worker thread.
///
/// # Errors
///
/// Returns an error if the file or member cannot be read, or if it has no readable DWARF.
pub fn from_source(
    path: &std::path::Path,
    member: Option<&str>,
) -> Result<Declarations, DwarfError> {
    let source =
        crate::source::open(path, &crate::Cancellation::default()).map_err(DwarfError::Source)?;
    match member {
        Some(selector) => {
            let (bytes, _) = crate::archive::member_bytes(&source.bytes, selector)
                .map_err(DwarfError::Source)?;
            declarations(&bytes)
        }
        None => declarations(&source.bytes),
    }
}
