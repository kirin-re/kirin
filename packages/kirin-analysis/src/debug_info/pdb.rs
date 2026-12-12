//! Types from the PDB of a PE program.
//!
//! The program database is translated into the same entry graph that the DWARF reader builds
//! ([`super::dwarf`]). The shared writer spells both as C. The debug-info layer, the decompiler
//! directives, and the Types window all use the result.
//!
//! The engine reads only names and procedure extents from a PDB, never its types. The decompiler
//! therefore uses the types read here for every source language.
//!
//! The shared writer spells C++ classes as C. Base classes become `_base` members, and a record
//! whose name is not a C identifier becomes a byte array.
//!
//! Kirin searches these places for a PDB and stops at the first one whose GUID and age match the
//! CodeView record:
//!
//! - The path in the CodeView record.
//! - The file name from that path, beside the program.
//! - `<program>.pdb` beside the program.
//! - The PDBs registered by GUID and age.
//!
//! A project embeds the PDB that its program read. When the project opens, its embedded PDBs are
//! registered by GUID and age ([`register`]), so they are still found after the program moves.

use super::dwarf::{Declarations, Die, Tag};
use object::{Object, ObjectKind};
use pdb::{FallibleIterator, PrimitiveKind, SymbolData, TypeData, TypeIndex};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

//
// MARK: Locating PDBs
//

/// CodeView record of a PE file. It contains the GUID, age, and path of the PDB that the PE was
/// linked with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// GUID bytes in the mixed-endian Microsoft layout stored in the record.
    pub guid: [u8; 16],

    /// Age that the linker stored with the GUID. A PDB must match both values.
    pub age: u32,

    /// PDB path that the linker wrote. It is often a Windows path.
    pub path: String,
}

/// Returns the CodeView record of the PE file `object`.
///
/// Returns `None` if `object` is not a PE or has no CodeView record.
pub fn record(object: &[u8]) -> Option<Record> {
    let file = object::File::parse(object).ok()?;
    if !matches!(file.format(), object::BinaryFormat::Pe) {
        return None;
    }
    let info = file.pdb_info().ok()??;
    Some(Record {
        guid: info.guid(),
        age: info.age(),
        path: String::from_utf8_lossy(info.path()).into_owned(),
    })
}

// GUID and age of a PDB in the byte order of the CodeView record.
type Fingerprint = ([u8; 16], u32);

// Registered PDBs keyed by fingerprint. They are registered from PDBs embedded in open projects and
// from PDBs chosen by the user.
static REGISTERED: Mutex<Option<HashMap<Fingerprint, PathBuf>>> = Mutex::new(None);

/// Registers the PDB at `path` so that [`locate`] finds it by GUID and age.
///
/// The PDB is then found wherever its program is read from. Files that cannot be read as a PDB are
/// ignored.
pub fn register(path: &Path) {
    let Some(key) = std::fs::read(path)
        .ok()
        .and_then(|bytes| fingerprint(&bytes))
    else {
        return;
    };
    REGISTERED
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(key, path.to_owned());
}

fn fingerprint(bytes: &[u8]) -> Option<Fingerprint> {
    let mut pdb = pdb::PDB::open(std::io::Cursor::new(bytes)).ok()?;
    let info = pdb.pdb_information().ok()?;
    Some((info.guid.to_bytes_le(), info.age))
}

/// Registers `path`, chosen by the user, as the PDB for the PE `object`.
///
/// # Errors
///
/// Returns a user-facing message if the program does not refer to a PDB, or if `path` cannot be
/// read, is not a PDB, or does not match the GUID and age in the CodeView record.
pub fn choose(object: &[u8], path: &Path) -> Result<(), String> {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned();
    let record = record(object).ok_or("This program names no PDB.")?;
    let bytes = std::fs::read(path).map_err(|e| format!("{name} could not be read: {e}"))?;
    if !is_pdb(&bytes) {
        return Err(format!("{name} is not a PDB file."));
    }

    let (guid, age) =
        fingerprint(&bytes).ok_or_else(|| format!("{name} could not be read as a PDB."))?;

    if guid != record.guid {
        return Err(format!(
            "{name} belongs to a different build: this program was not linked with it."
        ));
    }

    if age != record.age {
        return Err(format!(
            "{name} is from another link of this program (age {age}, the program expects {}).",
            record.age
        ));
    }

    register(path);

    Ok(())
}

/// Returns `true` if `bytes` start with the MSF 7.00 signature of a program database.
pub fn is_pdb(bytes: &[u8]) -> bool {
    bytes.starts_with(b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0")
}

/// Finds the PDB that the PE `object`, read from `source`, was linked with.
///
/// Returns the path and bytes of the first candidate whose GUID and age match. The candidates are
/// listed in the module docs.
///
/// # Returns
///
/// Returns `None` if the program does not refer to a PDB or no candidate matches.
pub fn locate(object: &[u8], source: &Path) -> Option<(PathBuf, Vec<u8>)> {
    let record = record(object)?;
    let named = record
        .path
        .rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    let mut candidates = vec![PathBuf::from(&record.path)];

    if let Some(directory) = source.parent() {
        candidates.extend(named.as_ref().map(|name| directory.join(name)));
        if let Some(stem) = source.file_stem() {
            candidates.push(directory.join(stem).with_extension("pdb"));
        }
    }

    if let Some(path) = REGISTERED
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|registered| registered.get(&(record.guid, record.age)))
    {
        candidates.push(path.clone());
    }

    candidates.into_iter().find_map(|path| {
        let bytes = std::fs::read(&path).ok()?;
        (fingerprint(&bytes)? == (record.guid, record.age)).then_some((path, bytes))
    })
}

//
// MARK: Declarations
//

/// Translates the PDB `pdb` of the PE `object` into C declarations.
///
/// Functions and globals are placed at their virtual addresses. Stack locals are placed
/// at offsets from the stack pointer at entry.
///
/// # Errors
///
/// Returns an error if `object` is not a linked program or the PDB cannot be read.
pub fn declarations(object: &[u8], pdb: &[u8]) -> Result<Declarations, String> {
    let file = object::File::parse(object).map_err(|e| format!("Not an object file: {e}"))?;
    if file.kind() == ObjectKind::Relocatable {
        return Err("A PDB describes a linked program, not an object file".into());
    }

    let base = file.relative_address_base();
    let pointer = if file.is_64() { 8 } else { 4 };
    let x86 = matches!(file.architecture(), object::Architecture::I386);
    let error = |e: pdb::Error| format!("The PDB could not be read: {e}");
    let mut pdb = pdb::PDB::open(std::io::Cursor::new(pdb)).map_err(error)?;
    let types = pdb.type_information().map_err(error)?;
    let mut graph = Graph::new(pointer, x86);
    graph.read_types(&types).map_err(error)?;
    let map = pdb.address_map().map_err(error)?;
    let address = |offset: pdb::PdbInternalSectionOffset| {
        offset.to_rva(&map).map(|rva| base + u64::from(rva.0))
    };

    // Typedefs and globals are read from the global symbol stream. Procedures, statics, and locals
    // are read from the symbol stream of each module.
    let globals = pdb.global_symbols().map_err(error)?;
    let mut symbols = globals.iter();

    while let Some(symbol) = symbols.next().map_err(error)? {
        match symbol.parse() {
            Ok(SymbolData::UserDefinedType(udt)) => {
                graph.typedef(&udt.name.to_string(), udt.type_index)
            }
            Ok(SymbolData::Data(data)) => {
                if let Some(address) = address(data.offset) {
                    graph.global(&data.name.to_string(), data.type_index, address);
                }
            }
            _ => {}
        }
    }

    let information = pdb.debug_information().map_err(error)?;
    let mut modules = information.modules().map_err(error)?;

    while let Some(module) = modules.next().map_err(error)? {
        let Some(info) = pdb.module_info(&module).map_err(error)? else {
            continue;
        };
        let mut symbols = info.symbols().map_err(error)?;
        let mut procedure: Option<Procedure> = None;
        let mut depth = 0usize;

        while let Some(symbol) = symbols.next().map_err(error)? {
            let kind = symbol.raw_kind();
            let bytes = symbol.raw_bytes();

            match symbol.parse() {
                Ok(SymbolData::Procedure(proc)) => {
                    procedure = address(proc.offset).map(|address| Procedure {
                        name: proc.name.to_string().into_owned(),
                        address,
                        ty: proc.type_index,
                        frame: None,
                        locals: Vec::new(),
                    });
                    depth = 1;
                    continue;
                }
                Ok(SymbolData::Data(data)) => {
                    if depth == 0
                        && let Some(address) = address(data.offset)
                    {
                        graph.global(&data.name.to_string(), data.type_index, address);
                    }
                }
                Ok(SymbolData::UserDefinedType(udt)) if depth == 0 => {
                    graph.typedef(&udt.name.to_string(), udt.type_index)
                }
                Ok(SymbolData::Local(local)) if depth == 1 => {
                    if let Some(procedure) = &mut procedure {
                        procedure.locals.push(Local {
                            name: local.name.to_string().into_owned(),
                            ty: local.type_index,
                            param: local.flags.isparam,
                            home: None,
                        });
                    }
                }
                Ok(SymbolData::RegisterRelative(local)) if depth == 1 => {
                    if let Some(procedure) = &mut procedure {
                        procedure.locals.push(Local {
                            name: local.name.to_string().into_owned(),
                            ty: local.type_index,
                            param: false,
                            home: Some(Home::Register(local.register.0, local.offset)),
                        });
                    }
                }
                _ => {}
            }
            if let Some(procedure) = &mut procedure
                && depth == 1
            {
                match kind {
                    S_FRAMEPROC => procedure.frame = Frame::read(bytes),
                    // These records contain the location of the preceding S_LOCAL.
                    S_DEFRANGE_FRAMEPOINTER_REL | S_DEFRANGE_FRAMEPOINTER_REL_FULL_SCOPE => {
                        if let (Some(local), Some(offset)) =
                            (procedure.locals.last_mut(), read_i32(bytes, 2))
                            && local.home.is_none()
                        {
                            local.home = Some(Home::Frame(offset));
                        }
                    }
                    S_DEFRANGE_REGISTER_REL => {
                        if let (Some(local), Some(register), Some(offset)) = (
                            procedure.locals.last_mut(),
                            read_u16(bytes, 2),
                            read_i32(bytes, 6),
                        ) && local.home.is_none()
                        {
                            local.home = Some(Home::Register(register, offset));
                        }
                    }
                    _ => {}
                }
            }
            if symbol.starts_scope() {
                depth += 1;
            } else if symbol.ends_scope() {
                depth = depth.saturating_sub(1);
                if depth == 0
                    && let Some(procedure) = procedure.take()
                {
                    graph.procedure(procedure);
                }
            }
        }
    }

    let mut declarations = super::dwarf::write(&graph.dies, pointer as usize);

    // Local offsets are already relative to the stack pointer at entry.
    declarations.cfa = Some(0);

    Ok(declarations)
}

//
// MARK: Symbols
//

const S_FRAMEPROC: u16 = 0x1012;
const S_DEFRANGE_FRAMEPOINTER_REL: u16 = 0x1142;
const S_DEFRANGE_FRAMEPOINTER_REL_FULL_SCOPE: u16 = 0x1144;
const S_DEFRANGE_REGISTER_REL: u16 = 0x1145;

// CodeView register numbers.
const CV_REG_ESP: u16 = 21;
const CV_REG_EBP: u16 = 22;
const CV_AMD64_RSP: u16 = 335;

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn read_i32(bytes: &[u8], at: usize) -> Option<i32> {
    read_u32(bytes, at).map(|v| v as i32)
}

// Frame layout of a procedure, read from its `S_FRAMEPROC` record.
#[derive(Clone, Copy, Debug)]
struct Frame {
    // Bytes of locals below the saved registers.
    size: u32,
    // Bytes of callee-saved registers pushed at entry.
    saved: u32,
    // Base registers from which locals and parameters are addressed:
    //
    // - 1 is the stack pointer after the prologue.
    // - 2 is the frame pointer.
    // - 3 is VFRAME on x86 (below the saved registers), or R13 on x64.
    locals: u32,
    parameters: u32,
}

impl Frame {
    fn read(bytes: &[u8]) -> Option<Self> {
        Some(Self {
            size: read_u32(bytes, 2)?,
            saved: read_u32(bytes, 14)?,
            locals: (read_u32(bytes, 24)? >> 14) & 3,
            parameters: (read_u32(bytes, 24)? >> 16) & 3,
        })
    }
}

// Location of a local for its whole scope.
#[derive(Clone, Copy, Debug)]
enum Home {
    // Offset from the local base register of the frame.
    Frame(i32),
    // Offset from the register with the given CodeView number.
    Register(u16, i32),
}

struct Local {
    name: String,
    ty: TypeIndex,
    param: bool,
    home: Option<Home>,
}

struct Procedure {
    name: String,
    address: u64,
    ty: TypeIndex,
    frame: Option<Frame>,
    locals: Vec<Local>,
}

//
// MARK: Types
//

// Entry graph under construction for the DWARF writer.
//
// Entries for type records are keyed by type index, which is below `SYNTHETIC`.
// Other entries are numbered from `SYNTHETIC`.
struct Graph<'t> {
    dies: HashMap<usize, Die>,
    records: HashMap<TypeIndex, TypeData<'t>>,
    // Complete record definitions keyed by unique name. A record without a unique name is keyed by
    // its plain name.
    complete: HashMap<String, TypeIndex>,
    next: usize,
    pointer: u64,
    x86: bool,
    // Type finder that decodes primitive type indices. Primitive types are not records in the type
    // stream.
    finder: Option<pdb::TypeFinder<'t>>,
}

// First key of entries that are not type records.
const SYNTHETIC: usize = 1 << 40;

// Deepest nesting followed while translating a type.
const DEPTH: usize = 64;

impl<'t> Graph<'t> {
    fn new(pointer: u64, x86: bool) -> Self {
        Self {
            dies: HashMap::new(),
            records: HashMap::new(),
            complete: HashMap::new(),
            next: SYNTHETIC,
            pointer,
            x86,
            finder: None,
        }
    }

    fn read_types(&mut self, types: &'t pdb::TypeInformation<'_>) -> pdb::Result<()> {
        self.finder = Some(types.finder());
        let mut iter = types.iter();

        while let Some(item) = iter.next()? {
            // Records that the `pdb` crate cannot parse are left out.
            let Ok(data) = item.parse() else {
                continue;
            };
            let key = match &data {
                TypeData::Class(c) if !c.properties.forward_reference() => {
                    Some(c.unique_name.unwrap_or(c.name).to_string().into_owned())
                }
                TypeData::Union(u) if !u.properties.forward_reference() => {
                    Some(u.unique_name.unwrap_or(u.name).to_string().into_owned())
                }
                TypeData::Enumeration(e) if !e.properties.forward_reference() => {
                    Some(e.unique_name.unwrap_or(e.name).to_string().into_owned())
                }
                _ => None,
            };
            if let Some(key) = key {
                self.complete.entry(key).or_insert(item.index());
            }
            self.records.insert(item.index(), data);
        }

        // Every record is translated so that the writer also gets the types that no symbol refers
        // to.
        let mut indices: Vec<TypeIndex> = self.records.keys().copied().collect();
        indices.sort_unstable_by_key(|index| index.0);

        for index in indices {
            if matches!(
                self.records[&index],
                TypeData::Class(_) | TypeData::Union(_) | TypeData::Enumeration(_)
            ) {
                self.ty(index, 0);
            }
        }

        Ok(())
    }

    fn synthetic(&mut self, die: Die) -> usize {
        let key = self.next;
        self.next += 1;
        self.dies.insert(key, die);
        key
    }

    // Resolves a forward reference to its complete definition. Returns `index` unchanged if the PDB
    // has no complete definition.
    fn resolve(&self, index: TypeIndex) -> TypeIndex {
        let unique = |name: pdb::RawString<'_>, unique: Option<pdb::RawString<'_>>| {
            self.complete
                .get(&*unique.unwrap_or(name).to_string())
                .copied()
        };
        let found = match self.records.get(&index) {
            Some(TypeData::Class(c)) if c.properties.forward_reference() => {
                unique(c.name, c.unique_name)
            }
            Some(TypeData::Union(u)) if u.properties.forward_reference() => {
                unique(u.name, u.unique_name)
            }
            Some(TypeData::Enumeration(e)) if e.properties.forward_reference() => {
                unique(e.name, e.unique_name)
            }
            _ => None,
        };
        found.unwrap_or(index)
    }

    // Returns the entry for type `index` and creates it on first use. Returns `None` for the
    // absence of a type (a `void` return or the end of a variadic list).
    fn ty(&mut self, index: TypeIndex, depth: usize) -> Option<usize> {
        if index.0 == 0 || depth > DEPTH {
            return None;
        }

        if index.0 < 0x1000 {
            return self.primitive(index);
        }

        let index = self.resolve(index);
        let key = index.0 as usize;
        if self.dies.contains_key(&key) {
            return Some(key);
        }

        let data = self.records.get(&index)?.clone();

        // The entry is inserted before its parts are translated. A member whose type is its own
        // record then gets this entry.
        self.dies.insert(key, Die::default());

        let die = match data {
            TypeData::Class(class) => {
                let mut die = Die {
                    tag: Tag::Struct,
                    name: record_name(&class.name.to_string()),
                    size: Some(class.size),
                    declaration: class.properties.forward_reference(),
                    ..Die::default()
                };
                if let Some(fields) = class.fields {
                    die.children = self.fields(fields, depth);
                }
                die
            }
            TypeData::Union(union) => Die {
                tag: Tag::Union,
                name: record_name(&union.name.to_string()),
                size: Some(union.size),
                declaration: union.properties.forward_reference(),
                children: self.fields(union.fields, depth),
                ..Die::default()
            },
            TypeData::Enumeration(enumeration) => {
                let underlying = self.ty(enumeration.underlying_type, depth + 1);
                let size = underlying.and_then(|u| self.dies[&u].size);
                Die {
                    tag: Tag::Enum,
                    name: record_name(&enumeration.name.to_string()),
                    size,
                    ty: underlying,
                    declaration: enumeration.properties.forward_reference(),
                    children: self.fields(enumeration.fields, depth),
                    ..Die::default()
                }
            }
            TypeData::Pointer(pointer) => {
                let target = self.ty(pointer.underlying_type, depth + 1);
                let size = u64::from(pointer.attributes.size());
                Die {
                    tag: if pointer.attributes.pointer_to_member() {
                        Tag::MemberPointer
                    } else {
                        Tag::Pointer
                    },
                    ty: Some(target.unwrap_or_else(|| self.void())),
                    size: (size > 0).then_some(size),
                    ..Die::default()
                }
            }
            TypeData::Modifier(modifier) => Die {
                tag: Tag::Qualifier,
                ty: self.ty(modifier.underlying_type, depth + 1),
                ..Die::default()
            },
            TypeData::Array(array) => {
                let element = self.ty(array.element_type, depth + 1);
                let element_size = element.and_then(|e| self.size_of(e, 0)).unwrap_or(0);

                // Each dimension is a size in bytes. The outermost one comes last.
                let bytes = array.dimensions.last().copied().unwrap_or(0) as u64;
                let count = bytes.checked_div(element_size).unwrap_or(0);
                let subrange = self.synthetic(Die {
                    tag: Tag::Subrange,
                    count: Some(count),
                    ..Die::default()
                });
                Die {
                    tag: Tag::Array,
                    ty: element,
                    children: vec![subrange],
                    ..Die::default()
                }
            }
            TypeData::Procedure(procedure) => {
                let ret = procedure.return_type.and_then(|r| self.ty(r, depth + 1));
                Die {
                    tag: Tag::Function,
                    ty: ret,
                    prototyped: true,
                    children: self.arguments(procedure.argument_list, None, depth),
                    ..Die::default()
                }
            }
            TypeData::MemberFunction(function) => {
                let ret = self.ty(function.return_type, depth + 1);
                Die {
                    tag: Tag::Function,
                    ty: ret,
                    prototyped: true,
                    children: self.arguments(
                        function.argument_list,
                        function.this_pointer_type,
                        depth,
                    ),
                    ..Die::default()
                }
            }
            TypeData::Bitfield(bits) => {
                // A bitfield is only the type of a member. The bit range is stored on the member.
                let underlying = self.ty(bits.underlying_type, depth + 1);
                self.dies.remove(&key);
                return underlying;
            }
            _ => Die {
                tag: Tag::Other,
                ..Die::default()
            },
        };
        self.dies.insert(key, die);

        Some(key)
    }

    fn void(&mut self) -> usize {
        self.synthetic(Die {
            tag: Tag::Other,
            name: Some("void".into()),
            ..Die::default()
        })
    }

    fn size_of(&self, key: usize, depth: usize) -> Option<u64> {
        let die = self.dies.get(&key)?;
        if depth > DEPTH {
            return None;
        }
        match die.tag {
            Tag::Pointer => Some(die.size.unwrap_or(self.pointer)),
            Tag::Qualifier | Tag::Typedef => self.size_of(die.ty?, depth + 1),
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

    // Translates the parameters of a function type.
    // Methods get `this` first, and a trailing no-type argument becomes `...`.
    fn arguments(&mut self, list: TypeIndex, this: Option<TypeIndex>, depth: usize) -> Vec<usize> {
        let mut children = Vec::new();

        if let Some(this) = this {
            let ty = self.ty(this, depth + 1);
            children.push(self.synthetic(Die {
                tag: Tag::Parameter,
                ty,
                name: Some("this".into()),
                ..Die::default()
            }));
        }

        let Some(TypeData::ArgumentList(arguments)) = self.records.get(&list).cloned() else {
            return children;
        };

        for argument in arguments.arguments {
            if argument.0 == 0 {
                children.push(self.synthetic(Die {
                    tag: Tag::Variadic,
                    ..Die::default()
                }));
                continue;
            }
            let ty = self.ty(argument, depth + 1);

            // `f(void)` has a single `void` argument in its list.
            if ty.is_some_and(|t| self.dies[&t].tag == Tag::Other) {
                continue;
            }
            children.push(self.synthetic(Die {
                tag: Tag::Parameter,
                ty,
                ..Die::default()
            }));
        }

        children
    }

    // Translates the members, base classes, and enumerators of a field list.
    // Continuation lists are followed.
    fn fields(&mut self, list: TypeIndex, depth: usize) -> Vec<usize> {
        let mut children = Vec::new();
        let mut next = Some(list);
        let mut seen = std::collections::HashSet::new();

        while let Some(index) = next.take() {
            if !seen.insert(index) {
                break;
            }
            let Some(TypeData::FieldList(list)) = self.records.get(&index).cloned() else {
                break;
            };
            next = list.continuation;

            for field in list.fields {
                let die = match field {
                    TypeData::Member(member) => {
                        let (bits, underlying) = match self.records.get(&member.field_type) {
                            Some(TypeData::Bitfield(bits)) => {
                                (Some((bits.length, bits.position)), bits.underlying_type)
                            }
                            _ => (None, member.field_type),
                        };
                        let ty = self.ty(underlying, depth + 1);
                        Die {
                            tag: Tag::Member,
                            name: Some(member.name.to_string().into_owned()),
                            ty,
                            location: Some(member.offset as i64),
                            bit_size: bits.map(|(length, _)| u64::from(length)),
                            data_bit_offset: bits
                                .map(|(_, position)| member.offset * 8 + u64::from(position)),
                            ..Die::default()
                        }
                    }
                    TypeData::BaseClass(base) => Die {
                        tag: Tag::Inheritance,
                        ty: self.ty(base.base_class, depth + 1),
                        location: Some(i64::from(base.offset)),
                        ..Die::default()
                    },
                    TypeData::VirtualFunctionTablePointer(_) => {
                        let void = self.void();
                        let pointer = self.synthetic(Die {
                            tag: Tag::Pointer,
                            ty: Some(void),
                            ..Die::default()
                        });
                        Die {
                            tag: Tag::Member,
                            name: Some("_vfptr".into()),
                            ty: Some(pointer),
                            location: Some(0),
                            ..Die::default()
                        }
                    }
                    TypeData::Enumerate(value) => Die {
                        tag: Tag::Enumerator,
                        name: Some(value.name.to_string().into_owned()),
                        location: Some(variant(value.value)),
                        ..Die::default()
                    },
                    _ => continue,
                };
                children.push(self.synthetic(die));
            }
        }

        children
    }

    // Translates a primitive type index to a scalar or a pointer to one.
    fn primitive(&mut self, index: TypeIndex) -> Option<usize> {
        let key = index.0 as usize;
        if self.dies.contains_key(&key) {
            return Some(key);
        }

        let mode = (index.0 >> 8) & 0xf;

        if mode != 0 {
            let target = self.primitive(TypeIndex(index.0 & 0xff));
            let size = match mode {
                4 | 5 => 4,
                6 => 8,
                _ => self.pointer,
            };
            let ty = Some(target.unwrap_or_else(|| self.void()));
            self.dies.insert(
                key,
                Die {
                    tag: Tag::Pointer,
                    ty,
                    size: Some(size),
                    ..Die::default()
                },
            );
            return Some(key);
        }

        let kind = match self.finder.as_ref()?.find(index).ok()?.parse().ok()? {
            TypeData::Primitive(p) => p.kind,
            _ => return None,
        };

        use gimli::{
            DW_ATE_UTF, DW_ATE_boolean, DW_ATE_float, DW_ATE_signed, DW_ATE_signed_char,
            DW_ATE_unsigned, DW_ATE_unsigned_char,
        };

        let (name, encoding, size) = match kind {
            PrimitiveKind::NoType => return None,
            PrimitiveKind::Void => {
                let die = Die {
                    tag: Tag::Other,
                    name: Some("void".into()),
                    ..Die::default()
                };
                self.dies.insert(key, die);
                return Some(key);
            }
            PrimitiveKind::Char | PrimitiveKind::RChar => ("char", DW_ATE_signed_char, 1),
            PrimitiveKind::UChar => ("unsigned char", DW_ATE_unsigned_char, 1),
            PrimitiveKind::WChar | PrimitiveKind::RChar16 => ("wchar_t", DW_ATE_UTF, 2),
            PrimitiveKind::RChar32 => ("char32_t", DW_ATE_UTF, 4),
            PrimitiveKind::I8 => ("signed char", DW_ATE_signed, 1),
            PrimitiveKind::U8 => ("unsigned char", DW_ATE_unsigned, 1),
            PrimitiveKind::Short | PrimitiveKind::I16 => ("short", DW_ATE_signed, 2),
            PrimitiveKind::UShort | PrimitiveKind::U16 => ("unsigned short", DW_ATE_unsigned, 2),
            PrimitiveKind::Long | PrimitiveKind::I32 | PrimitiveKind::HRESULT => {
                ("int", DW_ATE_signed, 4)
            }
            PrimitiveKind::ULong | PrimitiveKind::U32 => ("unsigned int", DW_ATE_unsigned, 4),
            PrimitiveKind::Quad | PrimitiveKind::I64 => ("long long", DW_ATE_signed, 8),
            PrimitiveKind::UQuad | PrimitiveKind::U64 => ("unsigned long long", DW_ATE_unsigned, 8),
            PrimitiveKind::Octa | PrimitiveKind::I128 => ("__int128", DW_ATE_signed, 16),
            PrimitiveKind::UOcta | PrimitiveKind::U128 => ("__uint128", DW_ATE_unsigned, 16),
            PrimitiveKind::F16 => ("_Float16", DW_ATE_float, 2),
            PrimitiveKind::F32 | PrimitiveKind::F32PP => ("float", DW_ATE_float, 4),
            PrimitiveKind::F48 => ("float48", DW_ATE_float, 6),
            PrimitiveKind::F64 => ("double", DW_ATE_float, 8),
            PrimitiveKind::F80 => ("long double", DW_ATE_float, 10),
            PrimitiveKind::F128 => ("__float128", DW_ATE_float, 16),
            PrimitiveKind::Bool8 => ("bool", DW_ATE_boolean, 1),
            PrimitiveKind::Bool16 => ("bool16", DW_ATE_boolean, 2),
            PrimitiveKind::Bool32 => ("bool32", DW_ATE_boolean, 4),
            PrimitiveKind::Bool64 => ("bool64", DW_ATE_boolean, 8),
            PrimitiveKind::Complex32 => ("complex32", DW_ATE_float, 8),
            PrimitiveKind::Complex64 => ("complex64", DW_ATE_float, 16),
            PrimitiveKind::Complex80 => ("complex80", DW_ATE_float, 20),
            PrimitiveKind::Complex128 => ("complex128", DW_ATE_float, 32),
            _ => return None,
        };

        self.dies.insert(
            key,
            Die {
                tag: Tag::Base,
                name: Some(name.into()),
                encoding: Some(encoding),
                size: Some(size),
                ..Die::default()
            },
        );

        Some(key)
    }

    // Adds `typedef ty name` from an `S_UDT` record.
    fn typedef(&mut self, name: &str, index: TypeIndex) {
        let Some(ty) = self.ty(index, 0) else {
            return;
        };
        self.synthetic(Die {
            tag: Tag::Typedef,
            name: Some(name.to_owned()),
            ty: Some(ty),
            ..Die::default()
        });
    }

    fn global(&mut self, name: &str, index: TypeIndex, address: u64) {
        let ty = self.ty(index, 0);
        self.synthetic(Die {
            tag: Tag::Variable,
            name: Some(name.to_owned()),
            ty,
            address: Some(address),
            ..Die::default()
        });
    }

    fn procedure(&mut self, procedure: Procedure) {
        // The signature is read from the function type. Parameter names come from the locals of the
        // procedure.
        let Some(function) = self.ty(procedure.ty, 0) else {
            return;
        };
        let signature = &self.dies[&function];
        if signature.tag != Tag::Function {
            return;
        }

        let ret = signature.ty;
        let parameters: Vec<usize> = signature.children.clone();
        let named: Vec<&Local> = procedure.locals.iter().filter(|l| l.param).collect();
        let formal = parameters
            .iter()
            .filter(|p| self.dies[p].tag == Tag::Parameter)
            .count();
        let mut children = Vec::new();
        let mut names = named.iter();

        for parameter in parameters {
            let source = &self.dies[&parameter];
            let mut die = Die {
                tag: source.tag,
                ty: source.ty,
                name: source.name.clone(),
                ..Die::default()
            };
            if source.tag == Tag::Parameter
                && named.len() == formal
                && let Some(local) = names.next()
            {
                die.name = Some(local.name.clone());
                die.frame_offset = self.entry_offset(&procedure, local.home, true);
            }
            children.push(self.synthetic(die));
        }

        for local in procedure.locals.iter().filter(|l| !l.param) {
            let ty = self.ty(local.ty, 0);
            let frame_offset = self.entry_offset(&procedure, local.home, false);
            children.push(self.synthetic(Die {
                tag: Tag::Variable,
                name: Some(local.name.clone()),
                ty,
                frame_offset,
                ..Die::default()
            }));
        }

        self.synthetic(Die {
            tag: Tag::Subprogram,
            name: Some(procedure.name),
            ty: ret,
            prototyped: true,
            address: Some(procedure.address),
            children,
            ..Die::default()
        });
    }

    // Converts the location of a local into an offset from the stack pointer at entry, where
    // the stack pointer points at the return address. Returns `None` if the location cannot
    // be placed.
    fn entry_offset(
        &self,
        procedure: &Procedure,
        home: Option<Home>,
        parameter: bool,
    ) -> Option<i64> {
        let frame = procedure.frame?;
        let saved = i64::from(frame.saved);

        // Below the return address lie the saved registers, then the locals.
        let from_stack = |offset: i32| i64::from(offset) - saved - i64::from(frame.size);
        let base = if parameter {
            frame.parameters
        } else {
            frame.locals
        };

        match home? {
            Home::Frame(offset) => match base {
                1 => Some(from_stack(offset)),
                // After `push ebp; mov ebp, esp`, EBP is one slot below the return address.
                2 if self.x86 => Some(i64::from(offset) - 4),
                // VFRAME is below the saved registers.
                3 if self.x86 => Some(i64::from(offset) - 4 - saved),
                _ => None,
            },
            Home::Register(CV_AMD64_RSP | CV_REG_ESP, offset) => Some(from_stack(offset)),
            Home::Register(CV_REG_EBP, offset) if self.x86 => Some(i64::from(offset) - 4),
            Home::Register(..) => None,
        }
    }
}

// Returns the record name for the writer, or `None` for an anonymous record.
fn record_name(name: &str) -> Option<String> {
    let anonymous = name.is_empty()
        || name.starts_with('<')
        || name.starts_with("__unnamed")
        || name.contains("<unnamed-")
        || name.contains("<anonymous-");
    (!anonymous).then(|| name.to_owned())
}

fn variant(value: pdb::Variant) -> i64 {
    match value {
        pdb::Variant::U8(v) => v.into(),
        pdb::Variant::U16(v) => v.into(),
        pdb::Variant::U32(v) => v.into(),
        pdb::Variant::U64(v) => v as i64,
        pdb::Variant::I8(v) => v.into(),
        pdb::Variant::I16(v) => v.into(),
        pdb::Variant::I32(v) => v.into(),
        pdb::Variant::I64(v) => v,
    }
}
