//! User-defined types: structures, unions, enumerations, aliases, function
//! signatures and opaque declarations, with their byte layout.
//!
//! One model serves every view. The layout editor edits `TypeDef`s, the C view
//! prints and parses them, the listing reads bytes through `lines`, and the
//! decompiler receives `kuna_types`. Offsets are explicit, because reverse
//! engineering usually knows where a field is before it knows the whole type.
//! C packing is therefore an operation (`pack`), not the only way to place fields.

use crate::data::{DataLayout, Scalar};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt::Write as _};

//
// MARK: Type model
//
/// Stable identity of a type in one project; names can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TypeId(pub u32);

/// Use of a type, as held by a field, alias, parameter or variable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypeExpr {
    Void,
    Bool,

    /// C `char`, one byte wide and shown as text in arrays.
    Char,
    Scalar(Scalar),
    Named(TypeId),
    Pointer(Box<TypeExpr>),
    Array(Box<TypeExpr>, u32),

    /// Function type, only meaningful behind a pointer, as in a function pointer field.
    Function(Box<Signature>),
}

/// Function signature with a return type and parameters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub ret: TypeExpr,
    pub params: Vec<Param>,
    #[serde(default)]
    pub variadic: bool,
}

/// Named function parameter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    pub ty: TypeExpr,
}

// Returns the position of `bits` in the declaration order of its unit. C fills a unit
// from its high bit on a big-endian target.
fn declared(bits: Bits, layout: DataLayout) -> u8 {
    if layout.big_endian {
        u8::MAX - bits.start
    } else {
        bits.start
    }
}

/// Bits `start..start + width` of the storage unit of a field, counted from its low bit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bits {
    pub start: u8,
    pub width: u8,
}

/// Field of a structure or union.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    /// Byte offset from the start of the record, which for a bit-field is its storage unit.
    pub offset: u64,
    pub name: String,
    pub ty: TypeExpr,
    #[serde(default)]
    pub comment: String,

    /// Bit range within the storage unit at `offset`, for a bit-field.
    #[serde(default)]
    pub bits: Option<Bits>,
}

/// Types in the form the engine installs them, as built by [`TypeTable::kuna_types`].
///
/// Holds C declarations, and records described by their exact layout.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EngineTypes {
    pub declarations: Vec<String>,
    pub records: Vec<EngineRecord>,
}

/// Structure or union layout sent to the engine.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EngineRecord {
    /// Name of the record in C.
    pub name: String,

    /// If true, the fields overlap as in a C union.
    pub union: bool,
    pub size: u64,
    pub align: u64,
    pub fields: Vec<EngineField>,
    pub bits: Vec<EngineBits>,
}

/// Field of an [`EngineRecord`].
///
/// `ty` is a C declaration of a placeholder name, such as `struct node *_`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EngineField {
    pub name: String,
    pub ty: String,
    pub offset: u64,
}

/// Bit-field of an [`EngineRecord`].
///
/// The storage unit is `size` bytes at `offset`, and the field holds bits
/// `lsb..lsb + width` of the value of that unit.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EngineBits {
    pub name: String,
    pub ty: String,
    pub offset: u64,
    pub size: u64,
    pub lsb: u32,
    pub width: u32,
}

/// Named value of an enumeration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnumMember {
    pub name: String,
    pub value: i64,
    #[serde(default)]
    pub comment: String,
}

/// Body of a type definition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypeKind {
    /// Fields at explicit offsets inside `size` bytes.
    ///
    /// Bytes that no field covers are undefined.
    Struct {
        size: u64,
        fields: Vec<Field>,
    },

    /// Every field at offset 0, inside `size` bytes.
    Union {
        size: u64,
        fields: Vec<Field>,
    },
    Enum {
        size: u8,
        signed: bool,
        /// If true, values combine members with `|`.
        #[serde(default)]
        flags: bool,
        members: Vec<EnumMember>,
    },

    /// Another name for a type.
    Typedef(TypeExpr),
    Function(Signature),

    /// Name with no body yet, like `FILE`, whose size may be known.
    Opaque {
        size: Option<u64>,
    },
}

/// Origin of a type.
///
/// Adopted and imported types are user knowledge once they exist. The origin is only
/// shown to the user and never used for identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provenance {
    #[default]
    User,

    /// Adopted from an engine suggestion, keeping its original name.
    Adopted(String),

    /// Imported from the named source, such as a header file, `pasted C` or `debug info`.
    Imported(String),
}

/// Named type definition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeDef {
    pub name: String,
    pub kind: TypeKind,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub provenance: Provenance,
}

/// Spelling of type names produced by [`TypeTable::declare`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spelling {
    /// Kirin's short names (`u32`, `i8`, `ptr`), used in tables and the listing.
    Short,

    /// Standard C (`unsigned int`), used by the C view.
    C,

    /// C for the engine: aliases and named signatures expanded, since Kuna
    /// accepts neither a plain alias nor a function typedef.
    Engine,
}

/// Problem with a type definition, as reported by [`TypeTable::problems`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Index of the field or member the problem concerns, if any.
    pub field: Option<usize>,
    pub message: String,
}

// Deepest nesting followed when sizing or flattening. Deeper nesting means a cycle.
const DEPTH: usize = 64;

/// Maximum number of listing lines a single composite element expands to.
pub const MAX_LINES: usize = 4096;

/// Arrays inside a composite up to this length list one line per element.
pub const INLINE_ELEMENTS: u32 = 64;

const KEYWORDS: &[&str] = &[
    "auto", "bool", "break", "case", "char", "const", "continue", "default", "do", "double",
    "else", "enum", "extern", "float", "for", "goto", "if", "inline", "int", "long", "register",
    "restrict", "return", "short", "signed", "sizeof", "static", "struct", "switch", "typedef",
    "union", "unsigned", "void", "volatile", "while", "_Bool",
];

/// Returns `true` if `name` is a C identifier of at most 128 bytes that is not a keyword.
pub fn identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
        && name.len() <= 128
        && !KEYWORDS.contains(&name)
}

impl TypeKind {
    /// Returns the keyword shown for this kind, such as `struct` or `typedef`.
    pub fn keyword(&self) -> &'static str {
        match self {
            Self::Struct { .. } => "struct",
            Self::Union { .. } => "union",
            Self::Enum { .. } => "enum",
            Self::Typedef(_) => "typedef",
            Self::Function(_) => "function",
            Self::Opaque { .. } => "opaque",
        }
    }

    /// Returns the fields of a structure or union, or an empty slice for other kinds.
    pub fn fields(&self) -> &[Field] {
        match self {
            Self::Struct { fields, .. } | Self::Union { fields, .. } => fields,
            _ => &[],
        }
    }
}

/// First identity of a derived (debug-info) type.
///
/// User types are numbered from 1 and stay below it.
pub const DERIVED_BASE: u32 = 0x8000_0000;

//
// MARK: Debug info
//
/// Stack local named by debug info.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebugLocal {
    pub name: String,

    /// Offset from the stack pointer at function entry, as the engine prints stack offsets.
    pub offset: i64,
    pub ty: TypeExpr,
}

/// Debug info (DWARF or PDB) of a program, expressed in Kirin types.
///
/// Forms a derived layer beneath user knowledge and is rebuilt with analysis.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebugInfo {
    /// Types with identities starting at [`DERIVED_BASE`].
    pub types: TypeTable,

    /// Function signatures keyed by entry address.
    pub functions: BTreeMap<u64, Signature>,

    /// Function names keyed by entry address.
    ///
    /// These name program functions still called `sub_…`. That happens with a PDB the
    /// engine did not find, or with DWARF in a file stripped of its symbol table.
    #[serde(default)]
    pub names: BTreeMap<u64, String>,

    /// Name and type of each variable at a fixed address, keyed by that address.
    pub globals: BTreeMap<u64, (String, TypeExpr)>,

    /// Named stack locals of functions, keyed by function entry address.
    #[serde(default)]
    pub locals: BTreeMap<u64, Vec<DebugLocal>>,

    /// Content identities of separate files the debug info was read from, such as a PDB.
    ///
    /// A project embeds these files beside the program.
    #[serde(default)]
    pub files: Vec<String>,

    /// Language whose debug info only the engine can model, such as C++, Rust or Go.
    ///
    /// When set, the engine reads the debug info itself and these types are for
    /// reference only. `None` means C, where these types are the ones the decompiler uses.
    pub engine_language: Option<String>,
}

impl DebugInfo {
    /// Returns `true` if the debug info holds no types, signatures or globals.
    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.functions.is_empty() && self.globals.is_empty()
    }

    /// Returns `true` if Kirin supplies this debug info to the decompiler rather
    /// than letting the engine read it directly.
    pub fn from_kirin(&self) -> bool {
        self.engine_language.is_none() && !self.is_empty()
    }
}

//
// MARK: Type table
//
/// User-defined and derived types indexed by [`TypeId`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeTable {
    types: BTreeMap<TypeId, TypeDef>,
}

impl TypeTable {
    /// Creates a table from definitions keyed by identity.
    pub fn new(types: BTreeMap<TypeId, TypeDef>) -> Self {
        Self { types }
    }

    /// Returns `true` if the table holds no types.
    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }

    /// Returns the number of types in the table.
    pub fn len(&self) -> usize {
        self.types.len()
    }

    /// Returns the definition of `id`.
    pub fn get(&self, id: TypeId) -> Option<&TypeDef> {
        self.types.get(&id)
    }

    /// Iterates over the definitions in identity order.
    pub fn iter(&self) -> impl Iterator<Item = (TypeId, &TypeDef)> {
        self.types.iter().map(|(id, def)| (*id, def))
    }

    /// Returns the identity of the first type, in identity order, named `name`.
    pub fn by_name(&self, name: &str) -> Option<TypeId> {
        self.types
            .iter()
            .find(|(_, def)| def.name == name)
            .map(|(id, _)| *id)
    }

    /// Returns `stem`, or `stem_2`, `stem_3` and so on, whichever is the first name no type uses.
    pub fn unused_name(&self, stem: &str) -> String {
        if self.by_name(stem).is_none() {
            return stem.to_owned();
        }
        (2..)
            .map(|n| format!("{stem}_{n}"))
            .find(|name| self.by_name(name).is_none())
            .expect("a table holds finitely many names")
    }

    /// Returns the next identity for a user type.
    ///
    /// Derived identities, [`DERIVED_BASE`] and above, are never handed out.
    pub fn next_id(&self) -> TypeId {
        TypeId(
            self.types
                .range(..TypeId(DERIVED_BASE))
                .next_back()
                .map_or(1, |(id, _)| id.0 + 1),
        )
    }

    /// Inserts `def` as the definition of `id`, replacing any previous definition.
    pub fn insert(&mut self, id: TypeId, def: TypeDef) {
        self.types.insert(id, def);
    }

    /// Removes `id` and returns its definition.
    pub fn remove(&mut self, id: TypeId) -> Option<TypeDef> {
        self.types.remove(&id)
    }

    /// Returns the spelling of a use of `id`, such as `struct Node` or `Color_t`.
    ///
    /// A missing type is spelled `missing_type_<id>`.
    pub fn reference(&self, id: TypeId) -> String {
        match self.get(id) {
            None => format!("missing_type_{}", id.0),
            Some(def) => match &def.kind {
                TypeKind::Struct { .. } | TypeKind::Opaque { .. } => format!("struct {}", def.name),
                TypeKind::Union { .. } => format!("union {}", def.name),
                TypeKind::Enum { .. } => format!("enum {}", def.name),
                TypeKind::Typedef(_) | TypeKind::Function(_) => def.name.clone(),
            },
        }
    }

    //
    // MARK: Layout
    //
    /// Returns the size of `ty` in bytes.
    ///
    /// # Errors
    ///
    /// Returns a message for the user if `ty` has no size (`void`, a function, an opaque
    /// type of unknown size), names a missing type, overflows, or contains itself.
    pub fn size_of(&self, ty: &TypeExpr, layout: DataLayout) -> Result<u64, String> {
        self.size_in(ty, layout, 0)
    }

    fn size_in(&self, ty: &TypeExpr, layout: DataLayout, depth: usize) -> Result<u64, String> {
        if depth > DEPTH {
            return Err("Type contains itself".into());
        }
        Ok(match ty {
            TypeExpr::Void => return Err("void has no size".into()),
            TypeExpr::Bool | TypeExpr::Char => 1,
            TypeExpr::Scalar(scalar) => scalar.size(layout),
            TypeExpr::Pointer(_) => layout.pointer_bytes.into(),
            TypeExpr::Array(element, count) => self
                .size_in(element, layout, depth + 1)?
                .checked_mul((*count).into())
                .ok_or("Array is too large")?,
            TypeExpr::Function(_) => return Err("A function has no size; use a pointer".into()),
            TypeExpr::Named(id) => {
                let def = self
                    .get(*id)
                    .ok_or_else(|| format!("Type #{} no longer exists", id.0))?;
                match &def.kind {
                    TypeKind::Struct { size, .. } | TypeKind::Union { size, .. } => *size,
                    TypeKind::Enum { size, .. } => (*size).into(),
                    TypeKind::Typedef(target) => self.size_in(target, layout, depth + 1)?,
                    TypeKind::Function(_) => {
                        return Err(format!("{} is a function; use a pointer", def.name));
                    }
                    TypeKind::Opaque { size } => {
                        size.ok_or_else(|| format!("{} has no known size", def.name))?
                    }
                }
            }
        })
    }

    /// Returns the natural C alignment of `ty` in bytes, as the engine lays out records.
    pub fn align_of(&self, ty: &TypeExpr, layout: DataLayout) -> u64 {
        self.align_in(ty, layout, 0)
    }

    fn align_in(&self, ty: &TypeExpr, layout: DataLayout, depth: usize) -> u64 {
        if depth > DEPTH {
            return 1;
        }

        match ty {
            TypeExpr::Void | TypeExpr::Bool | TypeExpr::Char | TypeExpr::Function(_) => 1,
            TypeExpr::Scalar(scalar) => scalar.size(layout).max(1),
            TypeExpr::Pointer(_) => layout.pointer_bytes.max(1).into(),
            TypeExpr::Array(element, _) => self.align_in(element, layout, depth + 1),
            TypeExpr::Named(id) => match self.get(*id).map(|def| &def.kind) {
                Some(TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) => fields
                    .iter()
                    .map(|field| self.align_in(&field.ty, layout, depth + 1))
                    .max()
                    .unwrap_or(1),
                Some(TypeKind::Enum { size, .. }) => (*size).max(1).into(),
                Some(TypeKind::Typedef(target)) => self.align_in(target, layout, depth + 1),
                _ => 1,
            },
        }
    }

    /// Returns the size in bytes of one item of type `id`.
    ///
    /// # Errors
    ///
    /// Returns the same messages as [`Self::size_of`].
    pub fn def_size(&self, id: TypeId, layout: DataLayout) -> Result<u64, String> {
        self.size_of(&TypeExpr::Named(id), layout)
    }

    // Returns `true` if `ty` holds `target` by value rather than behind a pointer. Nesting
    // too deep to follow counts as containing it, since it means a cycle.
    fn contains(&self, ty: &TypeExpr, target: TypeId, depth: usize) -> bool {
        if depth > DEPTH {
            return true;
        }

        match ty {
            TypeExpr::Named(id) if *id == target => true,
            TypeExpr::Named(id) => match self.get(*id).map(|def| &def.kind) {
                Some(TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) => fields
                    .iter()
                    .any(|field| self.contains(&field.ty, target, depth + 1)),
                Some(TypeKind::Typedef(inner)) => self.contains(inner, target, depth + 1),
                _ => false,
            },
            TypeExpr::Array(element, _) => self.contains(element, target, depth + 1),
            _ => false,
        }
    }

    // Collects every type `ty` names anywhere, pointers included.
    fn named(ty: &TypeExpr, out: &mut Vec<TypeId>) {
        match ty {
            TypeExpr::Named(id) => out.push(*id),
            TypeExpr::Pointer(inner) | TypeExpr::Array(inner, _) => Self::named(inner, out),
            TypeExpr::Function(signature) => {
                Self::named(&signature.ret, out);

                for param in &signature.params {
                    Self::named(&param.ty, out);
                }
            }
            _ => {}
        }
    }

    /// Returns the sorted, unique types that `def` names directly, pointers included.
    pub fn references(def: &TypeDef) -> Vec<TypeId> {
        let mut out = Vec::new();

        match &def.kind {
            TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. } => {
                for field in fields {
                    Self::named(&field.ty, &mut out);
                }
            }
            TypeKind::Typedef(target) => Self::named(target, &mut out),
            TypeKind::Function(signature) => {
                Self::named(&TypeExpr::Function(Box::new(signature.clone())), &mut out)
            }
            TypeKind::Enum { .. } | TypeKind::Opaque { .. } => {}
        }
        out.sort();
        out.dedup();

        out
    }

    /// Returns the other types in this table whose definitions name `id`.
    pub fn users(&self, id: TypeId) -> Vec<TypeId> {
        self.iter()
            .filter(|(other, def)| *other != id && Self::references(def).contains(&id))
            .map(|(other, _)| other)
            .collect()
    }

    //
    // MARK: Validation
    //
    /// Returns the problems with `def` as the definition of `id` in this table.
    ///
    /// An empty list means the definition can be saved and applied.
    pub fn problems(&self, id: TypeId, def: &TypeDef, layout: DataLayout) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut problem =
            |field: Option<usize>, message: String| problems.push(Problem { field, message });

        if !identifier(&def.name) {
            problem(
                None,
                "Name must be a C identifier: letters, digits and _, not starting with a digit or a C keyword".into(),
            );
        } else if self
            .iter()
            .any(|(other, existing)| other != id && existing.name == def.name)
        {
            problem(None, format!("Another type is already named {}", def.name));
        }

        // Check field types against the table as it will be, with this draft in.
        let mut table = self.clone();
        table.insert(id, def.clone());
        let check_type = |ty: &TypeExpr| -> Result<(), String> {
            let mut named = Vec::new();
            Self::named(ty, &mut named);
            if let Some(missing) = named.iter().find(|n| table.get(**n).is_none()) {
                return Err(format!("Type #{} no longer exists", missing.0));
            }
            Ok(())
        };

        match &def.kind {
            TypeKind::Struct { size, fields } | TypeKind::Union { size, fields } => {
                let union = matches!(def.kind, TypeKind::Union { .. });
                if *size == 0 {
                    problem(None, "Size must be at least 1 byte".into());
                }
                let mut names = std::collections::BTreeSet::new();

                for (index, field) in fields.iter().enumerate() {
                    let at = Some(index);
                    if !identifier(&field.name) {
                        problem(at, format!("“{}” is not a valid field name", field.name));
                    } else if !names.insert(field.name.as_str()) {
                        problem(at, format!("Duplicate field name {}", field.name));
                    }
                    if let Err(message) = check_type(&field.ty) {
                        problem(at, message);
                        continue;
                    }
                    if table.contains(&field.ty, id, 0) {
                        problem(
                            at,
                            format!("{} cannot contain itself; use a pointer", def.name),
                        );
                        continue;
                    }
                    let field_size = match table.size_of(&field.ty, layout) {
                        Ok(size) => size,
                        Err(message) => {
                            problem(at, message);
                            continue;
                        }
                    };
                    if union && field.offset != 0 {
                        problem(at, "Union members start at offset 0".into());
                    }
                    if let Some(bits) = field.bits {
                        let scalar = matches!(
                            field.ty,
                            TypeExpr::Scalar(Scalar::Unsigned(_) | Scalar::Signed(_))
                                | TypeExpr::Bool
                                | TypeExpr::Char
                        ) || matches!(&field.ty, TypeExpr::Named(n)
                            if matches!(table.get(*n).map(|d| &d.kind), Some(TypeKind::Enum { .. })));
                        if !scalar {
                            problem(at, "Bit fields need an integer or enum type".into());
                        } else if bits.width == 0
                            || u64::from(bits.start) + u64::from(bits.width) > field_size * 8
                        {
                            problem(
                                at,
                                format!(
                                    "Bits {}..{} do not fit in {} bytes",
                                    bits.start,
                                    u32::from(bits.start) + u32::from(bits.width),
                                    field_size
                                ),
                            );
                        }
                    }
                    if field.offset.saturating_add(field_size) > *size {
                        problem(
                            at,
                            format!(
                                "{} ends at 0x{:x}, past the end (0x{size:x})",
                                field.name,
                                field.offset.saturating_add(field_size)
                            ),
                        );
                    }
                }
                if !union {
                    let mut spans: Vec<_> = fields
                        .iter()
                        .enumerate()
                        .filter_map(|(index, field)| {
                            let size = table.size_of(&field.ty, layout).ok()?;
                            Some((field.offset, field.offset.saturating_add(size), index))
                        })
                        .collect();
                    spans.sort();

                    for pair in spans.windows(2) {
                        let ((start_a, end_a, a), (start_b, _, b)) = (pair[0], pair[1]);
                        if start_b < end_a {
                            // Bit fields may share one storage unit.
                            let shared = match (fields[a].bits, fields[b].bits) {
                                (Some(x), Some(y)) => {
                                    start_a == start_b
                                        && fields[a].ty == fields[b].ty
                                        && (x.start + x.width <= y.start
                                            || y.start + y.width <= x.start)
                                }
                                _ => false,
                            };
                            if !shared {
                                problem(
                                    Some(b),
                                    format!(
                                        "{} overlaps {} at 0x{start_b:x}",
                                        fields[b].name, fields[a].name
                                    ),
                                );
                            }
                        }
                    }
                }
            }
            TypeKind::Enum { size, members, .. } => {
                if ![1, 2, 4, 8].contains(size) {
                    problem(None, "Enumerations are 1, 2, 4 or 8 bytes".into());
                }
                let mut names = std::collections::BTreeSet::new();

                for (index, member) in members.iter().enumerate() {
                    if !identifier(&member.name) {
                        problem(
                            Some(index),
                            format!("“{}” is not a valid name", member.name),
                        );
                    } else if !names.insert(member.name.as_str()) {
                        problem(Some(index), format!("Duplicate member {}", member.name));
                    }
                }
            }
            TypeKind::Typedef(target) => {
                if let Err(message) = check_type(target) {
                    problem(None, message);
                } else if table.contains(target, id, 0) {
                    problem(None, format!("{} cannot name itself", def.name));
                }
            }
            TypeKind::Function(signature) => {
                if let Err(message) = check_type(&TypeExpr::Function(Box::new(signature.clone()))) {
                    problem(None, message);
                }
                for (index, param) in signature.params.iter().enumerate() {
                    if !param.name.is_empty() && !identifier(&param.name) {
                        problem(Some(index), format!("“{}” is not a valid name", param.name));
                    }
                }
            }
            TypeKind::Opaque { .. } => {}
        }

        problems
    }

    /// Lays out again the records that `changed` types resize, so a structure follows a
    /// member that grew.
    ///
    /// Only records laid out exactly as C lays them out under `before` are packed again
    /// in this table. Hand-placed layouts are kept. Changes propagate to the records that
    /// hold a changed record in turn.
    ///
    /// # Returns
    ///
    /// Returns the new definitions of the records whose layout changed.
    pub fn reflow(
        &self,
        before: &TypeTable,
        changed: &[TypeId],
        layout: DataLayout,
    ) -> Vec<(TypeId, TypeDef)> {
        let mut table = self.clone();
        let mut out: Vec<(TypeId, TypeDef)> = Vec::new();
        let mut pending: Vec<TypeId> = changed.to_vec();
        let mut seen = std::collections::BTreeSet::new();

        while let Some(id) = pending.pop() {
            for user in table.users(id) {
                if !seen.insert(user) {
                    continue;
                }
                let Some(old) = before.get(user) else {
                    continue;
                };
                let (TypeKind::Struct { size, fields } | TypeKind::Union { size, fields }) =
                    &old.kind
                else {
                    continue;
                };
                let union = matches!(old.kind, TypeKind::Union { .. });
                let mut natural = fields.clone();
                if before.pack(&mut natural, union, layout) != *size || natural != *fields {
                    continue;
                }
                let Some(current) = table.get(user).cloned() else {
                    continue;
                };
                let mut def = current.clone();
                let (TypeKind::Struct { size, fields } | TypeKind::Union { size, fields }) =
                    &mut def.kind
                else {
                    continue;
                };
                *size = table.pack(fields, union, layout);
                if def != current {
                    table.insert(user, def.clone());
                    out.retain(|(id, _)| *id != user);
                    out.push((user, def));
                    pending.push(user);
                }
            }
        }

        out
    }

    /// Lays out `fields` as C does and returns the record size.
    ///
    /// Bit fields fill a unit from its low bit, or from its high bit on a big-endian
    /// target. `Bits::start` always counts from the low bit.
    pub fn pack(&self, fields: &mut [Field], union: bool, layout: DataLayout) -> u64 {
        let size = self.pack_low_first(fields, union, layout);
        self.storage_order(fields, layout);
        size
    }

    /// Converts bit fields placed in declaration order into their storage positions.
    ///
    /// The input counts each field from the low bit of its unit. On a little-endian
    /// target, nothing changes. On a big-endian target, fields are placed from the
    /// high bit of the unit.
    pub fn storage_order(&self, fields: &mut [Field], layout: DataLayout) {
        if !layout.big_endian {
            return;
        }
        for field in fields {
            let unit = self.size_of(&field.ty, layout).unwrap_or(1) * 8;
            if let Some(bits) = &mut field.bits
                && u64::from(bits.start) + u64::from(bits.width) <= unit
            {
                bits.start = (unit - u64::from(bits.start) - u64::from(bits.width)) as u8;
            }
        }
    }

    // Places `fields` in order with natural C alignment and returns the record size,
    // rounded to its alignment. Consecutive bit fields of one type share a storage unit
    // while their bits fit, filled from the low bit.
    fn pack_low_first(&self, fields: &mut [Field], union: bool, layout: DataLayout) -> u64 {
        let mut end = 0u64;
        let mut align = 1u64;
        let mut unit: Option<(u64, TypeExpr, u8, u64)> = None; // offset, type, next bit, size
        for field in fields.iter_mut() {
            let size = self.size_of(&field.ty, layout).unwrap_or(1);
            let field_align = self.align_of(&field.ty, layout);
            align = align.max(field_align);
            if union {
                field.offset = 0;
                if let Some(bits) = &mut field.bits {
                    bits.start = 0;
                }
                end = end.max(size);
                continue;
            }
            if let Some(bits) = &mut field.bits {
                if let Some((offset, ty, next, unit_size)) = &mut unit
                    && *ty == field.ty
                    && u64::from(*next) + u64::from(bits.width) <= *unit_size * 8
                {
                    field.offset = *offset;
                    bits.start = *next;
                    *next += bits.width;
                    continue;
                }
                let offset = end.div_ceil(field_align) * field_align;
                field.offset = offset;
                bits.start = 0;
                unit = Some((offset, field.ty.clone(), bits.width, size));
                end = offset + size;
                continue;
            }
            unit = None;
            let offset = end.div_ceil(field_align) * field_align;
            field.offset = offset;
            end = offset + size;
        }

        end.max(1).div_ceil(align) * align
    }

    //
    // MARK: C rendering
    //
    /// Returns a C declaration of `name` with type `ty`.
    ///
    /// `name` may be empty for an abstract declarator. Examples are `char *name`,
    /// `int (*callback)(void *)` and `struct Node items[4]`.
    pub fn declare(&self, ty: &TypeExpr, name: &str, spelling: Spelling) -> String {
        self.declarator(ty, name.to_owned(), spelling, 0)
    }

    fn declarator(&self, ty: &TypeExpr, inner: String, spelling: Spelling, depth: usize) -> String {
        if depth > DEPTH {
            return format!("void {inner}").trim_end().to_owned();
        }
        let base = |text: &str| {
            if inner.is_empty() {
                text.to_owned()
            } else if inner.starts_with('[') {
                // An abstract array: `char[12]`, not `char [12]`.
                format!("{text}{inner}")
            } else {
                format!("{text} {inner}")
            }
        };

        match ty {
            TypeExpr::Void => base("void"),
            TypeExpr::Bool => base("bool"),
            TypeExpr::Char => base("char"),
            TypeExpr::Scalar(scalar) => base(&scalar_name(*scalar, spelling)),
            TypeExpr::Pointer(target) => {
                let inner = format!("*{inner}");

                match target.as_ref() {
                    TypeExpr::Array(..) | TypeExpr::Function(_) => {
                        self.declarator(target, format!("({inner})"), spelling, depth + 1)
                    }
                    TypeExpr::Named(id)
                        if spelling == Spelling::Engine
                            && matches!(
                                self.get(*id).map(|d| &d.kind),
                                Some(TypeKind::Function(_))
                            ) =>
                    {
                        self.declarator(target, format!("({inner})"), spelling, depth + 1)
                    }
                    _ => self.declarator(target, inner, spelling, depth + 1),
                }
            }
            TypeExpr::Array(element, count) => {
                self.declarator(element, format!("{inner}[{count}]"), spelling, depth + 1)
            }
            TypeExpr::Function(signature) => {
                let mut params: Vec<_> = signature
                    .params
                    .iter()
                    .map(|param| {
                        self.declarator(&param.ty, param.name.clone(), spelling, depth + 1)
                    })
                    .collect();
                if signature.variadic {
                    params.push("...".into());
                }
                let params = if params.is_empty() {
                    "void".into()
                } else {
                    params.join(", ")
                };
                self.declarator(
                    &signature.ret,
                    format!("{inner}({params})"),
                    spelling,
                    depth + 1,
                )
            }
            TypeExpr::Named(id) => match (spelling, self.get(*id).map(|d| &d.kind)) {
                (Spelling::Engine, Some(TypeKind::Typedef(target))) => {
                    self.declarator(target, inner, spelling, depth + 1)
                }
                (Spelling::Engine, Some(TypeKind::Function(signature))) => self.declarator(
                    &TypeExpr::Function(Box::new(signature.clone())),
                    inner,
                    spelling,
                    depth + 1,
                ),
                _ => base(&self.reference(*id)),
            },
        }
    }

    /// Returns the C text of `id` for the editor.
    ///
    /// Bytes no field covers are spelled as `_gap_0x…` arrays. With `offsets`, comments
    /// give each field offset and the record size. A missing type gives an empty string.
    pub fn to_c(&self, id: TypeId, layout: DataLayout, offsets: bool) -> String {
        let Some(def) = self.get(id) else {
            return String::new();
        };
        let mut out = String::new();

        if !def.comment.is_empty() {
            for line in def.comment.lines() {
                let _ = writeln!(out, "// {line}");
            }
        }

        match &def.kind {
            TypeKind::Struct { size, fields } | TypeKind::Union { size, fields } => {
                let union = matches!(def.kind, TypeKind::Union { .. });
                let _ = writeln!(
                    out,
                    "{} {} {{{}",
                    if union { "union" } else { "struct" },
                    def.name,
                    if offsets {
                        format!(" // 0x{size:x} bytes")
                    } else {
                        String::new()
                    }
                );
                let mut order: Vec<_> = fields.iter().collect();
                order.sort_by_key(|f| (f.offset, f.bits.map(|b| declared(b, layout))));
                let mut end = 0u64;
                let line = |out: &mut String, offset: u64, text: String, comment: &str| {
                    let mut text = format!("    {text};");
                    if offsets {
                        text = format!("    /* 0x{offset:02x} */{}", &text[3..]);
                    }
                    if !comment.is_empty() {
                        let _ = write!(text, " // {}", comment.replace('\n', " "));
                    }
                    let _ = writeln!(out, "{text}");
                };

                for field in order {
                    let field_size = self.size_of(&field.ty, layout).unwrap_or(0);
                    if !union && field.offset > end {
                        line(
                            &mut out,
                            end,
                            format!("unsigned char _gap_0x{end:x}[{}]", field.offset - end),
                            "",
                        );
                    }
                    let mut text = self.declare(&field.ty, &field.name, Spelling::C);
                    if let Some(bits) = field.bits {
                        let _ = write!(text, " : {}", bits.width);
                    }
                    line(&mut out, field.offset, text, &field.comment);
                    end = end.max(field.offset + field_size);
                }
                if end < *size {
                    line(
                        &mut out,
                        end,
                        format!("unsigned char _gap_0x{end:x}[{}]", size - end),
                        "",
                    );
                }
                out.push_str("};\n");
            }
            TypeKind::Enum {
                size,
                signed,
                members,
                ..
            } => {
                let underlying = if *size == 4 && *signed {
                    String::new()
                } else {
                    format!(
                        " : {}",
                        scalar_name(
                            if *signed {
                                Scalar::Signed(*size)
                            } else {
                                Scalar::Unsigned(*size)
                            },
                            Spelling::C
                        )
                    )
                };
                let _ = writeln!(out, "enum {}{underlying} {{", def.name);

                for member in members {
                    let mut text = format!("    {} = {},", member.name, enum_value(member.value));
                    if !member.comment.is_empty() {
                        let _ = write!(text, " // {}", member.comment.replace('\n', " "));
                    }
                    let _ = writeln!(out, "{text}");
                }
                out.push_str("};\n");
            }
            TypeKind::Typedef(target) => {
                let _ = writeln!(
                    out,
                    "typedef {};",
                    self.declare(target, &def.name, Spelling::C)
                );
            }
            TypeKind::Function(signature) => {
                let _ = writeln!(
                    out,
                    "typedef {};",
                    self.declare(
                        &TypeExpr::Function(Box::new(signature.clone())),
                        &def.name,
                        Spelling::C
                    )
                );
            }
            TypeKind::Opaque { size } => {
                let _ = writeln!(
                    out,
                    "struct {};{}",
                    def.name,
                    size.map_or(String::new(), |size| format!(
                        " // opaque, 0x{size:x} bytes"
                    ))
                );
            }
        }

        out
    }

    //
    // MARK: Engine types
    //
    /// Returns `roots` and every type they need, pointers included, sorted by identity.
    pub fn closure(&self, roots: &[TypeId]) -> Vec<TypeId> {
        let mut seen = std::collections::BTreeSet::new();
        let mut stack = roots.to_vec();

        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(def) = self.get(id) {
                stack.extend(Self::references(def));
            }
        }
        seen.into_iter().collect()
    }

    /// Returns the types the engine needs for `roots`, in the order it installs them.
    ///
    /// C declarations (forward declarations and enumerations) come first. Record layouts
    /// follow, each after the records it holds by value.
    ///
    /// # Returns
    ///
    /// Returns the engine types, and the records that could only be approximated with
    /// the reason for each.
    pub fn kuna_types(
        &self,
        roots: &[TypeId],
        layout: DataLayout,
    ) -> (EngineTypes, Vec<(TypeId, String)>) {
        self.kuna_types_beside(roots, layout, &|_| false)
    }

    /// Returns [`Self::kuna_types`], leaving out approximated records the engine already has.
    ///
    /// `engine_has` reports a record the engine already holds exactly. When Kirin could
    /// only approximate such a record, the layout of the engine is the better one, so
    /// only a forward declaration is sent. A record that an installed record holds by
    /// value is still sent, since the engine could not complete the holder otherwise.
    pub fn kuna_types_beside(
        &self,
        roots: &[TypeId],
        layout: DataLayout,
        engine_has: &dyn Fn(TypeId) -> bool,
    ) -> (EngineTypes, Vec<(TypeId, String)>) {
        let ids = self.closure(roots);
        let mut out = EngineTypes::default();
        let mut approximated = Vec::new();
        let records: Vec<TypeId> = ids
            .iter()
            .copied()
            .filter(|id| {
                matches!(
                    self.get(*id).map(|d| &d.kind),
                    Some(TypeKind::Struct { .. } | TypeKind::Union { .. })
                )
            })
            .collect();

        // Records left to the engine: approximated ones it holds exactly,
        // unless a record that is installed holds one by value, which the
        // engine could not then complete.
        let mut skipped: std::collections::BTreeSet<TypeId> = records
            .iter()
            .copied()
            .filter(|id| engine_has(*id) && !self.engine_record(*id, layout).1.is_empty())
            .collect();

        loop {
            let mut needed = Vec::new();

            for id in records.iter().filter(|id| !skipped.contains(id)) {
                if let Some(TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) =
                    self.get(*id).map(|d| &d.kind)
                {
                    for field in fields {
                        by_value(self, &field.ty, &mut needed, 0);
                    }
                }
            }
            let before = skipped.len();

            for id in needed {
                skipped.remove(&id);
            }
            if skipped.len() == before {
                break;
            }
        }

        // Forward declarations: opaque names, and the records the engine
        // keeps, which the installed types may point at.
        for id in &ids {
            let Some(def) = self.get(*id) else { continue };

            match def.kind {
                TypeKind::Opaque { .. } => out.declarations.push(format!("struct {};", def.name)),
                TypeKind::Struct { .. } if skipped.contains(id) => {
                    out.declarations.push(format!("struct {};", def.name))
                }
                TypeKind::Union { .. } if skipped.contains(id) => {
                    out.declarations.push(format!("union {};", def.name))
                }
                _ => {}
            }
        }

        for id in &ids {
            if let Some(TypeDef {
                name,
                kind:
                    TypeKind::Enum {
                        size,
                        signed,
                        members,
                        ..
                    },
                ..
            }) = self.get(*id)
            {
                let underlying = scalar_name(
                    if *signed {
                        Scalar::Signed(*size)
                    } else {
                        Scalar::Unsigned(*size)
                    },
                    Spelling::Engine,
                );
                let members: Vec<_> = members
                    .iter()
                    .map(|m| format!("{} = {}", m.name, enum_value(m.value)))
                    .collect();
                out.declarations.push(format!(
                    "enum {name} : {underlying} {{ {} }};",
                    members.join(", ")
                ));
            }
        }

        // Record layouts in by-value dependency order.
        let mut done = std::collections::BTreeSet::new();
        #[allow(clippy::too_many_arguments)]
        fn visit(
            table: &TypeTable,
            id: TypeId,
            layout: DataLayout,
            done: &mut std::collections::BTreeSet<TypeId>,
            out: &mut EngineTypes,
            approximated: &mut Vec<(TypeId, String)>,
            skipped: &std::collections::BTreeSet<TypeId>,
            depth: usize,
        ) {
            if depth > DEPTH || !done.insert(id) {
                return;
            }
            let Some(def) = table.get(id) else { return };
            let (TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) = &def.kind
            else {
                return;
            };

            for field in fields {
                let mut named = Vec::new();
                by_value(table, &field.ty, &mut named, 0);

                for dependency in named {
                    visit(
                        table,
                        dependency,
                        layout,
                        done,
                        out,
                        approximated,
                        skipped,
                        depth + 1,
                    );
                }
            }

            if skipped.contains(&id) {
                return;
            }
            let (record, notes) = table.engine_record(id, layout);

            if !notes.is_empty() {
                approximated.push((id, notes.join("; ")));
            }
            out.records.push(record);
        }
        fn by_value(table: &TypeTable, ty: &TypeExpr, out: &mut Vec<TypeId>, depth: usize) {
            if depth > DEPTH {
                return;
            }
            match ty {
                TypeExpr::Array(element, _) => by_value(table, element, out, depth + 1),
                TypeExpr::Named(id) => match table.get(*id).map(|d| &d.kind) {
                    Some(TypeKind::Typedef(target)) => by_value(table, target, out, depth + 1),
                    Some(TypeKind::Struct { .. } | TypeKind::Union { .. }) => out.push(*id),
                    _ => {}
                },
                _ => {}
            }
        }

        for id in &ids {
            visit(
                self,
                *id,
                layout,
                &mut done,
                &mut out,
                &mut approximated,
                &skipped,
                0,
            );
        }

        (out, approximated)
    }

    // Returns the layout of one record for the engine, with notes for what it leaves out.
    //
    // Every field is placed at its offset, each bit-field in its storage unit, together
    // with the size and the alignment the record can have. The engine cannot hold these,
    // so they are left out and reported in the notes:
    //
    // - Overlapping fields.
    // - Flexible array members.
    // - Bit-fields in unions or outside their unit.
    fn engine_record(&self, id: TypeId, layout: DataLayout) -> (EngineRecord, Vec<String>) {
        let def = self.get(id).expect("caller checked");

        let (union, size, fields) = match &def.kind {
            TypeKind::Struct { size, fields } => (false, *size, fields),
            TypeKind::Union { size, fields } => (true, *size, fields),
            _ => unreachable!(),
        };

        // Its alignment divides its size: the largest field alignment that
        // does (a packed record's is 1).
        let limit = 1u64 << size.max(1).trailing_zeros().min(4);
        let align = fields
            .iter()
            .map(|f| self.align_of(&f.ty, layout))
            .max()
            .unwrap_or(1)
            .min(limit)
            .max(1);
        let mut record = EngineRecord {
            name: def.name.clone(),
            union,
            size,
            align,
            fields: Vec::new(),
            bits: Vec::new(),
        };
        let mut notes = Vec::new();
        let mut order: Vec<_> = fields.iter().collect();
        order.sort_by_key(|f| (f.offset, f.bits.map(|b| b.start)));
        let mut end = 0u64;

        for field in order {
            let field_size = self.size_of(&field.ty, layout).unwrap_or(1);
            let ty = self.declare(&field.ty, "_", Spelling::Engine);
            if matches!(field.ty, TypeExpr::Array(_, 0)) {
                // The engine reads neither `[]` nor `[0]`.
                notes.push(format!("flexible array {} is left out", field.name));
                continue;
            }
            if let Some(bits) = field.bits {
                let start = u32::from(bits.start);
                let width = u32::from(bits.width);
                if union || width == 0 || u64::from(start + width) > field_size * 8 {
                    notes.push(format!("bit field {} is left out", field.name));
                    continue;
                }
                record.bits.push(EngineBits {
                    name: field.name.clone(),
                    ty,
                    offset: field.offset,
                    size: field_size,
                    lsb: start,
                    width,
                });
                end = end.max(field.offset + field_size);
                continue;
            }
            if !union && field.offset < end {
                notes.push(format!(
                    "{} overlaps the field before it and is left out",
                    field.name
                ));
                continue;
            }
            record.fields.push(EngineField {
                name: field.name.clone(),
                ty,
                offset: if union { 0 } else { field.offset },
            });
            end = if union {
                end.max(field_size)
            } else {
                field.offset + field_size
            };
        }

        (record, notes)
    }

    //
    // MARK: Field lines
    //
    /// Returns the listing lines of one item of type `id`, flattened in byte order.
    ///
    /// Stops at [`MAX_LINES`] lines.
    pub fn lines(&self, id: TypeId, layout: DataLayout) -> Vec<FieldLine> {
        let mut lines = Vec::new();
        self.flatten(
            &TypeExpr::Named(id),
            0,
            0,
            String::new(),
            layout,
            &mut lines,
            0,
        );
        lines
    }

    #[allow(clippy::too_many_arguments)]
    fn flatten(
        &self,
        ty: &TypeExpr,
        offset: u64,
        depth: u8,
        path: String,
        layout: DataLayout,
        lines: &mut Vec<FieldLine>,
        guard: usize,
    ) {
        if lines.len() >= MAX_LINES || guard > DEPTH {
            return;
        }

        match self.resolve(ty) {
            TypeExpr::Named(id) => {
                let Some(def) = self.get(*id) else { return };

                match &def.kind {
                    TypeKind::Struct { size, fields } | TypeKind::Union { size, fields } => {
                        let union = matches!(def.kind, TypeKind::Union { .. });
                        let mut order: Vec<_> = fields.iter().collect();
                        order.sort_by_key(|f| (f.offset, f.bits.map(|b| declared(b, layout))));
                        let mut end = 0;

                        for field in order {
                            let field_size = self.size_of(&field.ty, layout).unwrap_or(0);
                            if !union && field.offset > end {
                                lines.push(FieldLine::gap(offset + end, field.offset - end, depth));
                            }
                            let path = if path.is_empty() {
                                field.name.clone()
                            } else {
                                format!("{path}.{}", field.name)
                            };
                            if let Some(bits) = field.bits {
                                lines.push(FieldLine {
                                    offset: offset + field.offset,
                                    size: field_size,
                                    depth,
                                    path,
                                    type_text: format!(
                                        "{} : {}",
                                        self.declare(&field.ty, "", Spelling::Short),
                                        bits.width
                                    ),
                                    value: Value::Bits(self.integer(&field.ty), bits),
                                    comment: field.comment.clone(),
                                });
                            } else {
                                self.field_line(
                                    &field.ty,
                                    offset + field.offset,
                                    depth,
                                    path,
                                    &field.comment,
                                    layout,
                                    lines,
                                    guard + 1,
                                );
                            }
                            end = end.max(field.offset + field_size);
                            if lines.len() >= MAX_LINES {
                                return;
                            }
                        }
                        if !union && end < *size {
                            lines.push(FieldLine::gap(offset + end, size - end, depth));
                        }
                    }
                    _ => self.field_line(ty, offset, depth, path, "", layout, lines, guard + 1),
                }
            }
            _ => self.field_line(ty, offset, depth, path, "", layout, lines, guard + 1),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn field_line(
        &self,
        ty: &TypeExpr,
        offset: u64,
        depth: u8,
        path: String,
        comment: &str,
        layout: DataLayout,
        lines: &mut Vec<FieldLine>,
        guard: usize,
    ) {
        let size = self.size_of(ty, layout).unwrap_or(0);
        let type_text = self.declare(ty, "", Spelling::Short);
        let line = |value| FieldLine {
            offset,
            size,
            depth,
            path: path.clone(),
            type_text: type_text.clone(),
            value,
            comment: comment.to_owned(),
        };

        match self.resolve(ty) {
            TypeExpr::Named(id) => match self.get(*id).map(|d| &d.kind) {
                Some(TypeKind::Struct { .. } | TypeKind::Union { .. }) => {
                    lines.push(line(Value::Open));
                    self.flatten(
                        ty,
                        offset,
                        depth.saturating_add(1),
                        path.clone(),
                        layout,
                        lines,
                        guard,
                    );
                }
                Some(TypeKind::Enum {
                    size,
                    signed,
                    flags,
                    ..
                }) => lines.push(line(Value::Enum {
                    id: *id,
                    scalar: if *signed {
                        Scalar::Signed(*size)
                    } else {
                        Scalar::Unsigned(*size)
                    },
                    flags: *flags,
                })),
                _ => lines.push(line(Value::Bytes)),
            },
            TypeExpr::Array(element, count) => {
                let element_size = self.size_of(element, layout).unwrap_or(0);
                if matches!(self.resolve(element), TypeExpr::Char) {
                    lines.push(line(Value::Text));
                } else if *count <= INLINE_ELEMENTS && element_size > 0 {
                    lines.push(line(Value::Open));

                    for index in 0..u64::from(*count) {
                        self.field_line(
                            element,
                            offset + index * element_size,
                            depth.saturating_add(1),
                            format!("{path}[{index}]"),
                            "",
                            layout,
                            lines,
                            guard + 1,
                        );
                        if lines.len() >= MAX_LINES {
                            return;
                        }
                    }
                } else {
                    lines.push(line(Value::Bytes));
                }
            }
            TypeExpr::Pointer(_) => lines.push(line(Value::Scalar(Scalar::Pointer))),
            TypeExpr::Scalar(scalar) => lines.push(line(Value::Scalar(*scalar))),
            TypeExpr::Bool => lines.push(line(Value::Scalar(Scalar::Unsigned(1)))),
            TypeExpr::Char => lines.push(line(Value::Text)),
            TypeExpr::Void | TypeExpr::Function(_) => lines.push(line(Value::Bytes)),
        }
    }

    /// Returns the structure or union declaring the field that a listing `path` names.
    ///
    /// `path` is relative to an item of type `ty`, such as `header.flags`, `[2].next` or
    /// `entries[3].len`. The result pairs the declaring type with the index of the field
    /// in its declaration.
    pub fn field_owner(&self, ty: &TypeExpr, path: &str) -> Option<(TypeId, usize)> {
        let mut ty = ty;
        let mut owner = None;

        for segment in path.split('.') {
            let name = segment.split('[').next().unwrap_or("");
            if name.is_empty() {
                // An element index of the item itself.
                ty = self.element(ty);
                continue;
            }
            let TypeExpr::Named(id) = self.resolve(self.element(ty)) else {
                return None;
            };
            let (TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) =
                &self.get(*id)?.kind
            else {
                return None;
            };
            let index = fields.iter().position(|f| f.name == name)?;
            owner = Some((*id, index));
            ty = &fields[index].ty;

            // `entries[3]` indexes the field's own array.
            if segment.contains('[') {
                ty = self.element(ty);
            }
        }

        owner
    }

    // Returns the element type of an array, through typedefs, and other types as they are.
    fn element<'a>(&'a self, ty: &'a TypeExpr) -> &'a TypeExpr {
        match self.resolve(ty) {
            TypeExpr::Array(element, _) => element,
            _ => ty,
        }
    }

    /// Follows aliases to the type they name.
    pub fn resolve<'a>(&'a self, mut ty: &'a TypeExpr) -> &'a TypeExpr {
        for _ in 0..DEPTH {
            match ty {
                TypeExpr::Named(id) => match self.get(*id).map(|d| &d.kind) {
                    Some(TypeKind::Typedef(target)) => ty = target,
                    _ => return ty,
                },
                _ => return ty,
            }
        }
        ty
    }

    fn integer(&self, ty: &TypeExpr) -> Scalar {
        match self.resolve(ty) {
            TypeExpr::Scalar(scalar) => *scalar,
            TypeExpr::Named(id) => match self.get(*id).map(|d| &d.kind) {
                Some(TypeKind::Enum { size, signed, .. }) if *signed => Scalar::Signed(*size),
                Some(TypeKind::Enum { size, .. }) => Scalar::Unsigned(*size),
                _ => Scalar::Unsigned(1),
            },
            _ => Scalar::Unsigned(1),
        }
    }

    //
    // MARK: Values
    //
    /// Returns the value text of `line`, read from the bytes of its item.
    ///
    /// `bytes[0]` is the first byte of the item. Returns `?` when `bytes` is too short.
    pub fn value_text(&self, line: &FieldLine, bytes: &[u8], layout: DataLayout) -> String {
        let start = line.offset as usize;
        let Some(field) = bytes.get(start..start.saturating_add(line.size as usize)) else {
            return "?".into();
        };

        match &line.value {
            Value::Open => String::new(),
            Value::Scalar(scalar) => scalar.value_text(field, layout),
            Value::Bits(scalar, bits) => match scalar.read(field, layout) {
                Some(value) => {
                    let mask = if bits.width >= 64 {
                        u64::MAX
                    } else {
                        (1u64 << bits.width) - 1
                    };
                    format!("0x{:x}", (value >> bits.start) & mask)
                }
                None => "?".into(),
            },
            Value::Enum { id, scalar, flags } => {
                let Some(value) = scalar.read(field, layout) else {
                    return "?".into();
                };
                let value = match scalar {
                    Scalar::Signed(width) => {
                        let shift = 64 - 8 * u32::from(*width);
                        (((value << shift) as i64) >> shift) as u64
                    }
                    _ => value,
                };
                self.enum_text(*id, value as i64, *flags)
                    .unwrap_or_else(|| scalar.value_text(field, layout))
            }
            Value::Text => {
                let length = field.iter().position(|b| *b == 0).unwrap_or(field.len());
                let mut text = String::from("\"");

                for byte in &field[..length.min(120)] {
                    match *byte {
                        b'"' => text.push_str("\\\""),
                        b'\\' => text.push_str("\\\\"),
                        b'\n' => text.push_str("\\n"),
                        b if (0x20..0x7f).contains(&b) => text.push(b as char),
                        b => {
                            let _ = write!(text, "\\x{b:02x}");
                        }
                    }
                }
                text.push_str(if length > 120 { "…\"" } else { "\"" });
                text
            }
            Value::Bytes | Value::Gap => {
                let mut text = String::new();

                for byte in field.iter().take(8) {
                    let _ = write!(text, "{byte:02x} ");
                }
                if field.len() > 8 {
                    text.push('…');
                }
                text.trim_end().to_owned()
            }
        }
    }

    /// Returns the names enum `id` gives a constant of `size` bytes holding `value`.
    ///
    /// The names are spelled as an equate:
    ///
    /// - A single member name.
    /// - Members joined by `|`, for flags whose members cover every set bit.
    /// - Either form after `~`, when the members name the complement of `value`.
    ///
    /// # Returns
    ///
    /// Returns `None` when no member names the value exactly.
    pub fn enum_names(&self, id: TypeId, value: u64, size: u32) -> Option<String> {
        let Some(TypeKind::Enum { members, flags, .. }) = self.get(id).map(|d| &d.kind) else {
            return None;
        };

        let mask = if size >= 8 {
            u64::MAX
        } else {
            (1u64 << (8 * size.max(1))) - 1
        };
        let names = |value: u64| -> Option<String> {
            if let Some(member) = members.iter().find(|m| m.value as u64 & mask == value) {
                return Some(member.name.clone());
            }
            if !flags || value == 0 {
                return None;
            }
            let mut rest = value;
            let mut names = Vec::new();

            for member in members {
                let bits = member.value as u64 & mask;
                if bits != 0 && rest & bits == bits {
                    names.push(member.name.as_str());
                    rest &= !bits;
                }
            }
            (rest == 0 && !names.is_empty()).then(|| names.join("|"))
        };

        names(value & mask).or_else(|| names(!value & mask).map(|names| format!("~{names}")))
    }

    /// Returns the listing text of `value` in enum `id`.
    ///
    /// Gives a member name, or members joined by ` | ` when `flags` is set. Bits that no
    /// flag member covers are appended in hex.
    ///
    /// # Returns
    ///
    /// Returns `None` when no member matches.
    pub fn enum_text(&self, id: TypeId, value: i64, flags: bool) -> Option<String> {
        let Some(TypeKind::Enum { members, .. }) = self.get(id).map(|d| &d.kind) else {
            return None;
        };

        if let Some(member) = members.iter().find(|m| m.value == value) {
            return Some(member.name.clone());
        }

        if !flags || value == 0 {
            return None;
        }
        let mut rest = value as u64;
        let mut names = Vec::new();

        for member in members {
            let bits = member.value as u64;
            if bits != 0 && rest & bits == bits {
                names.push(member.name.clone());
                rest &= !bits;
            }
        }

        if names.is_empty() {
            return None;
        }

        if rest != 0 {
            names.push(format!("0x{rest:x}"));
        }

        Some(names.join(" | "))
    }
}

/// Listing line of a composite item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldLine {
    /// Byte offset from the start of the item.
    pub offset: u64,
    pub size: u64,

    /// Nesting level, 0 for the fields of the item itself.
    pub depth: u8,

    /// Field path such as `name`, `header.flags` or `entries[3].next`, empty for gaps.
    pub path: String,

    /// Type in short spelling, such as `u32`, `struct Node *` or `char[16]`.
    pub type_text: String,
    pub value: Value,

    /// Field comment from the type definition.
    pub comment: String,
}

/// Interpretation of the bytes of a [`FieldLine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// Nested record or array whose members follow, one level deeper.
    Open,
    Scalar(Scalar),

    /// Bit-field read from a storage unit of this scalar type.
    Bits(Scalar, Bits),
    Enum {
        id: TypeId,
        scalar: Scalar,
        flags: bool,
    },

    /// Character array shown as text.
    Text,

    /// Bytes without a value interpretation, shown in hex.
    Bytes,

    /// Bytes no field covers.
    Gap,
}

impl FieldLine {
    fn gap(offset: u64, size: u64, depth: u8) -> Self {
        Self {
            offset,
            size,
            depth,
            path: String::new(),
            type_text: format!("undefined[{size}]"),
            value: Value::Gap,
            comment: String::new(),
        }
    }

    /// Returns `true` if the value of this line is a pointer that can be followed.
    pub fn is_pointer(&self) -> bool {
        self.value == Value::Scalar(Scalar::Pointer)
    }

    /// Returns the last part of the path, such as `flags` for `header.flags`.
    pub fn name(&self) -> &str {
        path_name(&self.path)
    }
}

/// Returns the last part of a field path: `flags` for `header.flags`, or `[3]` for `entries[3]`.
pub fn path_name(path: &str) -> &str {
    match path.rfind(['.', '[']) {
        Some(index) if path.as_bytes()[index] == b'.' => &path[index + 1..],
        Some(index) => &path[index..],
        None => path,
    }
}

fn enum_value(value: i64) -> String {
    // Small and negative values read best in decimal, masks in hex.
    if value < 1024 {
        value.to_string()
    } else {
        format!("0x{value:x}")
    }
}

/// Returns the name of `scalar` in `spelling`.
///
/// 64-bit integers are `long long` in C, so the same text works on 32-bit targets.
pub fn scalar_name(scalar: Scalar, spelling: Spelling) -> String {
    if spelling == Spelling::Short {
        return match scalar {
            Scalar::Pointer => "void *".into(),
            other => other.to_string(),
        };
    }

    match scalar {
        Scalar::Unsigned(1) => "unsigned char",
        Scalar::Unsigned(2) => "unsigned short",
        Scalar::Unsigned(4) => "unsigned int",
        Scalar::Unsigned(_) => "unsigned long long",
        Scalar::Signed(1) => "signed char",
        Scalar::Signed(2) => "short",
        Scalar::Signed(4) => "int",
        Scalar::Signed(_) => "long long",
        Scalar::Float(4) => "float",
        Scalar::Float(_) => "double",
        Scalar::Pointer => "void *",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unused_names_are_numbered_past_names_in_use() {
        let mut table = TypeTable::default();
        assert_eq!(table.unused_name("node"), "node");
        let empty = || TypeKind::Struct {
            size: 1,
            fields: Vec::new(),
        };
        table.insert(TypeId(1), def("node", empty()));
        assert_eq!(table.unused_name("node"), "node_2");
        table.insert(TypeId(2), def("node_2", empty()));
        assert_eq!(table.unused_name("node"), "node_3");
    }

    #[test]
    fn listing_paths_name_their_declaring_field() {
        let mut table = table();
        let list = TypeId(2);
        table.insert(
            list,
            def(
                "List",
                TypeKind::Struct {
                    size: 0x48,
                    fields: vec![
                        field(0, "count", TypeExpr::Scalar(Scalar::Unsigned(8))),
                        field(
                            8,
                            "nodes",
                            TypeExpr::Array(Box::new(TypeExpr::Named(TypeId(1))), 2),
                        ),
                    ],
                },
            ),
        );
        let item = TypeExpr::Named(list);
        assert_eq!(table.field_owner(&item, "count"), Some((list, 0)));
        assert_eq!(
            table.field_owner(&item, "nodes[1].value"),
            Some((TypeId(1), 1))
        );
        let array = TypeExpr::Array(Box::new(item.clone()), 4);
        assert_eq!(
            table.field_owner(&array, "[3].nodes[0].name"),
            Some((TypeId(1), 2))
        );
        assert_eq!(table.field_owner(&item, "missing"), None);
        assert_eq!(table.field_owner(&item, "[2]"), None);
    }

    const LP64: DataLayout = DataLayout {
        pointer_bytes: 8,
        big_endian: false,
    };

    fn field(offset: u64, name: &str, ty: TypeExpr) -> Field {
        Field {
            offset,
            name: name.into(),
            ty,
            comment: String::new(),
            bits: None,
        }
    }

    fn def(name: &str, kind: TypeKind) -> TypeDef {
        TypeDef {
            name: name.into(),
            kind,
            comment: String::new(),
            provenance: Provenance::User,
        }
    }

    // Builds a table holding `struct Node { struct Node *next; u32 value; char name[8]; bits; }`.
    fn table() -> TypeTable {
        let mut table = TypeTable::default();
        let node = TypeId(1);
        let mut flags = field(0x18, "kind", TypeExpr::Scalar(Scalar::Unsigned(4)));
        flags.bits = Some(Bits { start: 0, width: 3 });
        let mut more = field(0x18, "dirty", TypeExpr::Scalar(Scalar::Unsigned(4)));
        more.bits = Some(Bits { start: 3, width: 1 });
        table.insert(
            node,
            def(
                "Node",
                TypeKind::Struct {
                    size: 0x20,
                    fields: vec![
                        field(
                            0,
                            "next",
                            TypeExpr::Pointer(Box::new(TypeExpr::Named(node))),
                        ),
                        field(8, "value", TypeExpr::Scalar(Scalar::Unsigned(4))),
                        field(0x10, "name", TypeExpr::Array(Box::new(TypeExpr::Char), 8)),
                        flags,
                        more,
                    ],
                },
            ),
        );
        table.insert(
            TypeId(2),
            def(
                "Color",
                TypeKind::Enum {
                    size: 1,
                    signed: false,
                    flags: false,
                    members: vec![
                        EnumMember {
                            name: "RED".into(),
                            value: 1,
                            comment: String::new(),
                        },
                        EnumMember {
                            name: "BLUE".into(),
                            value: 4,
                            comment: String::new(),
                        },
                    ],
                },
            ),
        );
        table.insert(
            TypeId(3),
            def(
                "List",
                TypeKind::Struct {
                    size: 0x48,
                    fields: vec![
                        field(
                            0,
                            "nodes",
                            TypeExpr::Array(Box::new(TypeExpr::Named(node)), 2),
                        ),
                        field(0x40, "color", TypeExpr::Named(TypeId(2))),
                        field(0x44, "count", TypeExpr::Scalar(Scalar::Signed(4))),
                    ],
                },
            ),
        );

        table
    }

    #[test]
    fn layout_sizes_alignment_and_problems() {
        let table = table();
        assert_eq!(table.def_size(TypeId(1), LP64), Ok(0x20));
        assert_eq!(table.def_size(TypeId(3), LP64), Ok(0x48));
        assert_eq!(table.align_of(&TypeExpr::Named(TypeId(3)), LP64), 8);

        for (id, def) in table.iter() {
            assert_eq!(table.problems(id, def, LP64), [], "{}", def.name);
        }

        // Holding itself by value, overlapping, past the end, bad names.
        let mut bad = table.get(TypeId(1)).unwrap().clone();

        if let TypeKind::Struct { fields, .. } = &mut bad.kind {
            fields.push(field(0x20, "self_", TypeExpr::Named(TypeId(1))));
            fields.push(field(4, "inside", TypeExpr::Scalar(Scalar::Unsigned(8))));
            fields.push(field(9, "2bad", TypeExpr::Char));
        }
        let messages: Vec<_> = table
            .problems(TypeId(1), &bad, LP64)
            .into_iter()
            .map(|p| p.message)
            .collect();
        assert!(
            messages.iter().any(|m| m.contains("cannot contain itself")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("overlaps")),
            "{messages:?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| m.contains("not a valid field name")),
            "{messages:?}"
        );
        let renamed = TypeDef {
            name: "Color".into(),
            ..table.get(TypeId(1)).unwrap().clone()
        };
        assert!(
            table.problems(TypeId(1), &renamed, LP64)[0]
                .message
                .contains("already named")
        );
    }

    #[test]
    fn packing_follows_c_rules() {
        let table = TypeTable::default();
        let mut fields = vec![
            field(0, "c", TypeExpr::Char),
            field(0, "x", TypeExpr::Scalar(Scalar::Signed(8))),
            field(0, "s", TypeExpr::Scalar(Scalar::Signed(2))),
        ];
        assert_eq!(table.pack(&mut fields, false, LP64), 24);
        assert_eq!(
            fields.iter().map(|f| f.offset).collect::<Vec<_>>(),
            [0, 8, 16]
        );
        let mut bits = vec![
            Field {
                bits: Some(Bits { start: 9, width: 3 }),
                ..field(0, "a", TypeExpr::Scalar(Scalar::Unsigned(4)))
            },
            Field {
                bits: Some(Bits { start: 0, width: 5 }),
                ..field(0, "b", TypeExpr::Scalar(Scalar::Unsigned(4)))
            },
        ];
        assert_eq!(table.pack(&mut bits, false, LP64), 4);
        assert_eq!(bits[1].bits.unwrap().start, 3);

        // A big-endian target fills the unit from its high bit; C text keeps
        // the declaration order and the engine is told the low bit first.
        let big = DataLayout {
            big_endian: true,
            ..LP64
        };
        assert_eq!(table.pack(&mut bits, false, big), 4);
        assert_eq!(bits[0].bits.unwrap().start, 29);
        assert_eq!(bits[1].bits.unwrap().start, 24);
        let mut table = TypeTable::default();
        table.insert(
            TypeId(1),
            def(
                "flags",
                TypeKind::Struct {
                    size: 4,
                    fields: bits,
                },
            ),
        );
        let c = table.to_c(TypeId(1), big, false);
        assert!(c.find("a : 3").unwrap() < c.find("b : 5").unwrap(), "{c}");

        // The engine is given each bit-field's bits of the unit's value.
        let (types, notes) = table.kuna_types(&[TypeId(1)], big);
        let placed: Vec<_> = types.records[0]
            .bits
            .iter()
            .map(|b| (b.name.as_str(), b.offset, b.size, b.lsb, b.width))
            .collect();
        assert_eq!(placed, [("b", 0, 4, 24, 5), ("a", 0, 4, 29, 3)]);
        assert!(notes.is_empty());
    }

    #[test]
    fn c_text_and_engine_declarations() {
        let table = table();
        let c = table.to_c(TypeId(1), LP64, true);
        assert!(c.contains("struct Node *next;"), "{c}");
        assert!(c.contains("/* 0x08 */ unsigned int value;"), "{c}");
        assert!(c.contains("unsigned char _gap_0xc[4];"), "{c}");
        assert!(c.contains("char name[8];"), "{c}");
        assert!(c.contains("unsigned int kind : 3;"), "{c}");
        assert!(
            table
                .to_c(TypeId(2), LP64, false)
                .contains("enum Color : unsigned char {")
        );
        let (types, notes) = table.kuna_types(&[TypeId(3)], LP64);
        let names: Vec<_> = types.records.iter().map(|r| r.name.as_str()).collect();

        // A record follows those it holds by value.
        assert_eq!(names, ["Node", "List"]);
        assert!(
            types
                .declarations
                .iter()
                .any(|d| d.starts_with("enum Color : unsigned char"))
        );
        let node = &types.records[0];
        assert_eq!((node.size, node.align), (32, 8));
        let fields: Vec<_> = node
            .fields
            .iter()
            .map(|f| (f.name.as_str(), f.ty.as_str(), f.offset))
            .collect();
        assert!(
            fields.contains(&("next", "struct Node *_", 0)),
            "{fields:?}"
        );
        assert!(
            fields.contains(&("value", "unsigned int _", 8)),
            "{fields:?}"
        );
        let bits: Vec<_> = node
            .bits
            .iter()
            .map(|b| (b.name.as_str(), b.lsb, b.width))
            .collect();
        assert_eq!(bits, [("kind", 0, 3), ("dirty", 3, 1)]);
        assert!(notes.is_empty(), "{notes:?}");

        // A record with a misaligned field is laid out as it is, types kept.
        let mut odd = TypeTable::default();
        odd.insert(
            TypeId(1),
            def(
                "Odd",
                TypeKind::Struct {
                    size: 9,
                    fields: vec![
                        field(0, "tag", TypeExpr::Char),
                        field(1, "value", TypeExpr::Scalar(Scalar::Unsigned(8))),
                    ],
                },
            ),
        );
        let (types, notes) = odd.kuna_types(&[TypeId(1)], LP64);
        let odd = &types.records[0];
        assert_eq!((odd.size, odd.align, odd.fields[1].offset), (9, 1, 1));
        assert_eq!(odd.fields[1].ty, "unsigned long long _");
        assert!(notes.is_empty(), "{notes:?}");

        // Aliases and signatures are expanded for the engine.
        let mut alias = table.clone();
        alias.insert(
            TypeId(4),
            def(
                "callback_t",
                TypeKind::Function(Signature {
                    ret: TypeExpr::Scalar(Scalar::Signed(4)),
                    params: vec![Param {
                        name: "node".into(),
                        ty: TypeExpr::Pointer(Box::new(TypeExpr::Named(TypeId(1)))),
                    }],
                    variadic: false,
                }),
            ),
        );
        let pointer = TypeExpr::Pointer(Box::new(TypeExpr::Named(TypeId(4))));
        assert_eq!(
            alias.declare(&pointer, "visit", Spelling::Engine),
            "int (*visit)(struct Node *node)"
        );
        assert_eq!(
            alias.declare(&pointer, "visit", Spelling::C),
            "callback_t *visit"
        );
    }

    #[test]
    fn lines_flatten_nested_records_and_read_values() {
        let table = table();
        let lines = table.lines(TypeId(3), LP64);
        let paths: Vec<_> = lines.iter().map(|l| l.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "nodes",
                "nodes[0]",
                "nodes[0].next",
                "nodes[0].value",
                "",
                "nodes[0].name",
                "nodes[0].kind",
                "nodes[0].dirty",
                "",
                "nodes[1]",
                "nodes[1].next",
                "nodes[1].value",
                "",
                "nodes[1].name",
                "nodes[1].kind",
                "nodes[1].dirty",
                "",
                "color",
                "",
                "count"
            ]
        );
        let mut bytes = vec![0u8; 0x48];
        bytes[8] = 7;
        bytes[0x10..0x13].copy_from_slice(b"abc");
        bytes[0x18] = 0b1101;
        bytes[0x40] = 4;
        bytes[0x44] = 0xff;
        bytes[0x45] = 0xff;
        bytes[0x46] = 0xff;
        bytes[0x47] = 0xff;
        let value = |path: &str| {
            let line = lines.iter().find(|l| l.path == path).unwrap();
            table.value_text(line, &bytes, LP64)
        };
        assert_eq!(value("nodes[0].value"), "0x7");
        assert_eq!(value("nodes[0].name"), "\"abc\"");
        assert_eq!(value("nodes[0].kind"), "0x5");
        assert_eq!(value("nodes[0].dirty"), "0x1");
        assert_eq!(value("color"), "BLUE");
        assert_eq!(value("count"), "-1");
        assert_eq!(lines[2].type_text, "struct Node *");
    }
}
