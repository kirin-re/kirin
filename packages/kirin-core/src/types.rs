//! Type definitions with explicit byte layouts and the type table of a project.
//!
//! A [`TypeDef`] is the definition of one structure, union, enumeration, alias, function signature,
//! or opaque declaration. Each type has an explicit byte layout. A [`TypeTable`] contains the types
//! of a project.
//!
//! Every view uses the same model. The layout editor edits [`TypeDef`]s, the C view prints and
//! parses them, and the listing reads bytes through [`TypeTable::lines`]. The engine receives them
//! through `kirin-engine-protocol`.
//!
//! Offsets are explicit, because a reverse engineer often learns where a field is before learning
//! the whole type. C packing is therefore an operation ([`TypeTable::pack`]), not the only way to
//! place fields.

use crate::data::{DataLayout, Scalar};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt::Write as _};

//
// MARK: Type model
//
/// Stable identity of a type in one project. Unlike the name, it does not change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TypeId(pub u32);

/// Type of a field, alias, parameter, or variable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypeExpr {
    /// The C `void` type, which has no size.
    Void,
    /// The C `bool` type, one byte wide.
    Bool,

    /// C `char`, one byte wide and shown as text in arrays.
    Char,
    /// A number of the given kind and width.
    Scalar(Scalar),
    /// The type with the given identity.
    Named(TypeId),
    /// A pointer to the wrapped type.
    Pointer(Box<TypeExpr>),
    /// The element type, repeated the given number of times.
    Array(Box<TypeExpr>, u32),

    /// Function type. It is only meaningful behind a pointer (as in a function pointer field).
    Function(Box<Signature>),
}

/// Function signature with a return type and parameters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    /// Return type.
    pub ret: TypeExpr,
    /// Parameters in declaration order.
    pub params: Vec<Param>,
    /// If true, `...` follows the parameters.
    #[serde(default)]
    pub variadic: bool,
}

/// Parameter of a function signature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Param {
    /// Parameter name. It is empty for an unnamed parameter.
    pub name: String,
    /// Type of the parameter.
    pub ty: TypeExpr,
}

// Returns the position of `bits` in the declaration order of its unit. On a big-endian target, C
// compilers fill a unit from its high bit.
fn declared(bits: Bits, layout: DataLayout) -> u8 {
    if layout.big_endian {
        u8::MAX - bits.start
    } else {
        bits.start
    }
}

/// Position of a bit-field within its storage unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bits {
    /// Position of the lowest bit of the field. Bits are counted from the low bit of the unit.
    pub start: u8,
    /// Number of bits in the field.
    pub width: u8,
}

/// Field of a structure or union.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    /// Byte offset from the start of the record.
    ///
    /// For a bit-field, this is the offset of its storage unit.
    pub offset: u64,
    /// Name of the field. It is the field's segment in listing paths.
    pub name: String,
    /// Type of the field. For a bit-field, this is the type of its storage unit.
    pub ty: TypeExpr,
    /// Comment shown beside the field in C text and in the listing.
    #[serde(default)]
    pub comment: String,

    /// Bit range of a bit-field within the storage unit at `offset`. It is `None` for other fields.
    #[serde(default)]
    pub bits: Option<Bits>,
}

/// Named value of an enumeration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnumMember {
    /// Name of the member. It must be a C identifier.
    pub name: String,
    /// Integer value that the member stands for.
    pub value: i64,
    /// Comment shown beside the member in C text.
    #[serde(default)]
    pub comment: String,
}

/// Body of a type definition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypeKind {
    /// Structure with fields at explicit offsets inside `size` bytes.
    ///
    /// Bytes outside every field are undefined.
    Struct {
        /// Size of the record in bytes.
        size: u64,
        /// Fields, each at its explicit offset.
        fields: Vec<Field>,
    },

    /// Union of fields that all start at offset 0, inside `size` bytes.
    Union {
        /// Size of the record in bytes.
        size: u64,
        /// Fields, all at offset 0.
        fields: Vec<Field>,
    },
    /// Enumeration of named integer values.
    Enum {
        /// Size of the underlying integer in bytes.
        size: u8,
        /// If true, the underlying integer is signed.
        signed: bool,
        /// If true, a value can be a combination of members joined with `|`.
        #[serde(default)]
        flags: bool,
        /// Members in declaration order.
        members: Vec<EnumMember>,
    },

    /// Another name for a type.
    Typedef(TypeExpr),
    /// Named function type that a `typedef` declares.
    Function(Signature),

    /// Type whose name is known but whose body is not (e.g. `FILE`).
    Opaque {
        /// Size in bytes. It is `None` if the size is unknown.
        size: Option<u64>,
    },
}

/// Origin of a type.
///
/// Kirin shows the origin beside the type.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provenance {
    /// Written by the user.
    #[default]
    User,

    /// Adopted from an engine suggestion. The string is the type's original name.
    Adopted(String),

    /// Imported from a source. The string is the name of that source (e.g. a header file,
    /// `pasted C`, or `debug info`).
    Imported(String),
}

/// Definition of a type that other types refer to by its [`TypeId`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeDef {
    /// Name of the type. It should be unique within its table.
    pub name: String,
    /// Body of the type. For a record, this contains the fields, and for an enumeration, the
    /// members.
    pub kind: TypeKind,
    /// Comment shown above the type in C text.
    #[serde(default)]
    pub comment: String,
    /// Origin of the type.
    #[serde(default)]
    pub provenance: Provenance,
}

/// Spelling of type names produced by [`TypeTable::declare`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spelling {
    /// Kirin's short names (`u32`, `i8`, `void *`). They are used in tables and in the listing.
    Short,

    /// Standard C names (`unsigned int`). The C view uses them.
    C,

    /// C text for the engine. Aliases and named signatures are expanded, because Kuna accepts
    /// neither a plain alias nor a function typedef.
    Engine,
}

/// Problem with a type definition that [`TypeTable::problems`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Index of the field or member with the problem. It is `None` for a problem with the whole
    /// type.
    pub field: Option<usize>,
    pub kind: ProblemKind,
}

/// Rule of a valid type definition that a [`Problem`] breaks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProblemKind {
    /// The type name is not a C identifier, or it is a C keyword.
    InvalidTypeName,
    /// Another type of the table has the same name.
    DuplicateTypeName { name: String },
    /// The definition refers to a type that the table does not contain.
    MissingType(TypeId),
    /// A structure or union is declared with a size of 0 bytes.
    ZeroSize,
    /// A field name is not a C identifier.
    InvalidFieldName { name: String },
    /// Two fields of one record have the same name.
    DuplicateField { name: String },
    /// The record `name` contains itself by value instead of through a pointer.
    ContainsItself { name: String },
    /// A field has a type without a size.
    FieldSize(SizeError),
    /// A union member starts at an offset other than 0.
    UnionOffset,
    /// A bit field has a type other than an integer or an enumeration.
    BitFieldType,
    /// Bits `start..end` of a bit field do not fit in the `bytes` of its type.
    BitsOutOfRange { start: u32, end: u32, bytes: u64 },
    /// The field `name` ends at offset `end`, past the `size` of its record.
    PastEnd { name: String, end: u64, size: u64 },
    /// The field `name` starts at `offset`, inside the earlier field `other`.
    Overlap {
        name: String,
        other: String,
        offset: u64,
    },
    /// An enumeration has a size other than 1, 2, 4, or 8 bytes.
    EnumSize,
    /// An enumeration member or a parameter has a name that is not a C identifier.
    InvalidName { name: String },
    /// Two members of one enumeration have the same name.
    DuplicateMember { name: String },
    /// The alias `name` refers to itself.
    AliasOfItself { name: String },
}

/// Reason that [`TypeTable::size_of`] cannot size a type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SizeError {
    /// The type contains itself, or its nesting is deeper than [`DEPTH`].
    Recursive,
    /// The type is `void`.
    Void,
    /// The type is an unnamed function signature. Only a pointer to it has a size.
    Function,
    /// The type `name` is a function signature. Only a pointer to it has a size.
    NamedFunction { name: String },
    /// The type refers to a type that the table does not contain.
    MissingType(TypeId),
    /// The type `name` is opaque and its size is unknown.
    Unknown { name: String },
    /// The size of an array exceeds `u64`.
    TooLarge,
}

/// Deepest nesting that Kirin follows when it sizes, flattens, or encodes types.
///
/// Nesting deeper than this is treated as a cycle.
pub const DEPTH: usize = 64;

/// Maximum number of listing lines a single composite element expands to.
pub const MAX_LINES: usize = 4096;

/// Maximum length of an array inside a composite that is listed with one line per element.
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
    /// Returns the keyword shown for this kind. The keywords are `struct`, `union`, `enum`,
    /// `typedef`, `function`, and `opaque`.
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
/// User types are numbered from 1 and remain below it.
pub const DERIVED_BASE: u32 = 0x8000_0000;

//
// MARK: Debug info
//
/// Stack local that has a name in the debug info.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebugLocal {
    /// Name of the local in the debug info.
    pub name: String,

    /// Offset from the stack pointer at function entry (as the engine prints stack offsets).
    pub offset: i64,
    /// Type of the local.
    pub ty: TypeExpr,
}

/// Debug info (DWARF or PDB) of a program, expressed in Kirin types.
///
/// This derived layer is beneath user knowledge. Analysis rebuilds it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebugInfo {
    /// Types with identities starting at [`DERIVED_BASE`].
    pub types: TypeTable,

    /// Function signatures keyed by entry address.
    pub functions: BTreeMap<u64, Signature>,

    /// Function names keyed by entry address.
    ///
    /// They are names for program functions that are still called `sub_…`. Such functions exist
    /// when the engine did not find a PDB or when the DWARF comes from a file without a symbol
    /// table.
    #[serde(default)]
    pub names: BTreeMap<u64, String>,

    /// Name and type of each global variable keyed by its address.
    pub globals: BTreeMap<u64, (String, TypeExpr)>,

    /// Named stack locals keyed by the entry address of their function.
    #[serde(default)]
    pub locals: BTreeMap<u64, Vec<DebugLocal>>,

    /// Content identities of the separate files that the debug info was read from. A PDB is
    /// one such file.
    ///
    /// A project embeds these files beside the program.
    #[serde(default)]
    pub files: Vec<String>,

    /// Language whose debug info only the engine can model, such as C++, Rust, or Go.
    ///
    /// When set, the engine reads the debug info itself and [`DebugInfo::types`] is kept only for
    /// reference. `None` means C, in which case the decompiler uses [`DebugInfo::types`] directly.
    pub engine_language: Option<String>,
}

impl DebugInfo {
    /// Returns `true` if the debug info contains no types, signatures, or globals.
    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.functions.is_empty() && self.globals.is_empty()
    }

    /// Returns `true` if Kirin supplies this debug info to the decompiler.
    ///
    /// Otherwise the engine reads the debug info itself.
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

    /// Returns `true` if the table contains no types.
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

    /// Returns the definitions in identity order.
    pub fn iter(&self) -> impl Iterator<Item = (TypeId, &TypeDef)> {
        self.types.iter().map(|(id, def)| (*id, def))
    }

    /// Returns the lowest identity of a type named `name`.
    pub fn by_name(&self, name: &str) -> Option<TypeId> {
        self.types
            .iter()
            .find(|(_, def)| def.name == name)
            .map(|(id, _)| *id)
    }

    /// Returns `stem` if no type has that name.
    ///
    /// Otherwise returns the first of `stem_2`, `stem_3`, and so on that is unused.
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
    /// The identity is one more than the highest user identity in the table, or 1 if there is
    /// none. Derived identities, [`DERIVED_BASE`] and above, are never handed out.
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

    /// Returns the spelling of a use of `id`.
    ///
    /// A structure or opaque type is spelled `struct Name`, a union `union Name`, and an
    /// enumeration `enum Name`. An alias or function type is spelled by its name alone. A missing
    /// type is spelled `missing_type_<id>`.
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
    /// Returns a [`SizeError`] in these cases:
    ///
    /// - `ty` has no size. This is the case for `void`, a function, and an opaque type of unknown
    ///   size.
    /// - `ty` refers to a type that the table does not contain.
    /// - An array is too large to size.
    /// - `ty` contains itself.
    pub fn size_of(&self, ty: &TypeExpr, layout: DataLayout) -> Result<u64, SizeError> {
        self.size_in(ty, layout, 0)
    }

    fn size_in(&self, ty: &TypeExpr, layout: DataLayout, depth: usize) -> Result<u64, SizeError> {
        if depth > DEPTH {
            return Err(SizeError::Recursive);
        }
        Ok(match ty {
            TypeExpr::Void => return Err(SizeError::Void),
            TypeExpr::Bool | TypeExpr::Char => 1,
            TypeExpr::Scalar(scalar) => scalar.size(layout),
            TypeExpr::Pointer(_) => layout.pointer_bytes.into(),
            TypeExpr::Array(element, count) => self
                .size_in(element, layout, depth + 1)?
                .checked_mul((*count).into())
                .ok_or(SizeError::TooLarge)?,
            TypeExpr::Function(_) => return Err(SizeError::Function),
            TypeExpr::Named(id) => {
                let def = self.get(*id).ok_or(SizeError::MissingType(*id))?;
                match &def.kind {
                    TypeKind::Struct { size, .. } | TypeKind::Union { size, .. } => *size,
                    TypeKind::Enum { size, .. } => (*size).into(),
                    TypeKind::Typedef(target) => self.size_in(target, layout, depth + 1)?,
                    TypeKind::Function(_) => {
                        return Err(SizeError::NamedFunction {
                            name: def.name.clone(),
                        });
                    }
                    TypeKind::Opaque { size } => size.ok_or_else(|| SizeError::Unknown {
                        name: def.name.clone(),
                    })?,
                }
            }
        })
    }

    /// Returns the natural C alignment of `ty` in bytes.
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
    /// Returns the same errors as [`Self::size_of`].
    pub fn def_size(&self, id: TypeId, layout: DataLayout) -> Result<u64, SizeError> {
        self.size_of(&TypeExpr::Named(id), layout)
    }

    // Returns `true` if `ty` contains `target` by value rather than behind a pointer. Nesting
    // deeper than `DEPTH` counts as containing it, because it means a cycle.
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

    // Collects every type that `ty` refers to. Types behind pointers are included.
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

    /// Returns the types that `def` refers to directly.
    ///
    /// Types behind pointers are included. The result is sorted and unique.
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

    /// Returns the other types in this table whose definitions refer to `id`.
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
    /// When the list is empty, `def` can be saved and applied.
    pub fn problems(&self, id: TypeId, def: &TypeDef, layout: DataLayout) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut problem =
            |field: Option<usize>, kind: ProblemKind| problems.push(Problem { field, kind });

        if !identifier(&def.name) {
            problem(None, ProblemKind::InvalidTypeName);
        } else if self
            .iter()
            .any(|(other, existing)| other != id && existing.name == def.name)
        {
            problem(
                None,
                ProblemKind::DuplicateTypeName {
                    name: def.name.clone(),
                },
            );
        }

        // Checks field types against the table as it would be with `def` inserted.
        let mut table = self.clone();
        table.insert(id, def.clone());
        let check_type = |ty: &TypeExpr| -> Result<(), ProblemKind> {
            let mut named = Vec::new();
            Self::named(ty, &mut named);
            match named.into_iter().find(|n| table.get(*n).is_none()) {
                Some(missing) => Err(ProblemKind::MissingType(missing)),
                None => Ok(()),
            }
        };

        match &def.kind {
            TypeKind::Struct { size, fields } | TypeKind::Union { size, fields } => {
                let union = matches!(def.kind, TypeKind::Union { .. });
                if *size == 0 {
                    problem(None, ProblemKind::ZeroSize);
                }
                let mut names = std::collections::BTreeSet::new();

                for (index, field) in fields.iter().enumerate() {
                    let at = Some(index);
                    if !identifier(&field.name) {
                        problem(
                            at,
                            ProblemKind::InvalidFieldName {
                                name: field.name.clone(),
                            },
                        );
                    } else if !names.insert(field.name.as_str()) {
                        problem(
                            at,
                            ProblemKind::DuplicateField {
                                name: field.name.clone(),
                            },
                        );
                    }
                    if let Err(kind) = check_type(&field.ty) {
                        problem(at, kind);
                        continue;
                    }
                    if table.contains(&field.ty, id, 0) {
                        problem(
                            at,
                            ProblemKind::ContainsItself {
                                name: def.name.clone(),
                            },
                        );
                        continue;
                    }
                    let field_size = match table.size_of(&field.ty, layout) {
                        Ok(size) => size,
                        Err(error) => {
                            problem(at, ProblemKind::FieldSize(error));
                            continue;
                        }
                    };
                    if union && field.offset != 0 {
                        problem(at, ProblemKind::UnionOffset);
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
                            problem(at, ProblemKind::BitFieldType);
                        } else if bits.width == 0
                            || u64::from(bits.start) + u64::from(bits.width) > field_size * 8
                        {
                            problem(
                                at,
                                ProblemKind::BitsOutOfRange {
                                    start: bits.start.into(),
                                    end: u32::from(bits.start) + u32::from(bits.width),
                                    bytes: field_size,
                                },
                            );
                        }
                    }
                    if field.offset.saturating_add(field_size) > *size {
                        problem(
                            at,
                            ProblemKind::PastEnd {
                                name: field.name.clone(),
                                end: field.offset.saturating_add(field_size),
                                size: *size,
                            },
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
                                    ProblemKind::Overlap {
                                        name: fields[b].name.clone(),
                                        other: fields[a].name.clone(),
                                        offset: start_b,
                                    },
                                );
                            }
                        }
                    }
                }
            }
            TypeKind::Enum { size, members, .. } => {
                if ![1, 2, 4, 8].contains(size) {
                    problem(None, ProblemKind::EnumSize);
                }
                let mut names = std::collections::BTreeSet::new();

                for (index, member) in members.iter().enumerate() {
                    if !identifier(&member.name) {
                        problem(
                            Some(index),
                            ProblemKind::InvalidName {
                                name: member.name.clone(),
                            },
                        );
                    } else if !names.insert(member.name.as_str()) {
                        problem(
                            Some(index),
                            ProblemKind::DuplicateMember {
                                name: member.name.clone(),
                            },
                        );
                    }
                }
            }
            TypeKind::Typedef(target) => {
                if let Err(kind) = check_type(target) {
                    problem(None, kind);
                } else if table.contains(target, id, 0) {
                    problem(
                        None,
                        ProblemKind::AliasOfItself {
                            name: def.name.clone(),
                        },
                    );
                }
            }
            TypeKind::Function(signature) => {
                if let Err(kind) = check_type(&TypeExpr::Function(Box::new(signature.clone()))) {
                    problem(None, kind);
                }
                for (index, param) in signature.params.iter().enumerate() {
                    if !param.name.is_empty() && !identifier(&param.name) {
                        problem(
                            Some(index),
                            ProblemKind::InvalidName {
                                name: param.name.clone(),
                            },
                        );
                    }
                }
            }
            TypeKind::Opaque { .. } => {}
        }

        problems
    }

    /// Repacks the records that use a `changed` type so that a structure is laid out again when a
    /// member grows.
    ///
    /// Only records whose fields are laid out the way C lays them out under `before` are packed
    /// again. Fields placed by hand are not moved. Repacking a record can resize its users, and
    /// those users are then repacked in turn.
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
    /// Bit fields are placed in their unit from the low bit, or from the high bit on a big-endian
    /// target. In both cases, `Bits::start` counts from the low bit.
    pub fn pack(&self, fields: &mut [Field], union: bool, layout: DataLayout) -> u64 {
        let size = self.pack_low_first(fields, union, layout);
        self.storage_order(fields, layout);
        size
    }

    /// Mirrors bit-field positions within their storage units on a big-endian target.
    ///
    /// A field in bits `start..start + width` of a unit of `unit` bits is moved to `unit - start -
    /// width`. On a little-endian target, nothing changes.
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

    // Places `fields` in order with natural C alignment and returns the record size, rounded to its
    // alignment. Consecutive bit fields of one type share a storage unit while their bits fit. The
    // unit is filled from the low bit.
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
                // An abstract array is written `char[12]` without a space.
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
    /// Bytes outside every field are written as `_gap_0x…` arrays. If `offsets` is true, each field
    /// line has its offset as a comment. The record line has the record size.
    ///
    /// Returns an empty string for a missing type.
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
    // MARK: Dependencies
    //
    /// Returns `roots` and every type that they need. Types behind pointers are included.
    ///
    /// The result is sorted by identity.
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

    //
    // MARK: Field lines
    //
    /// Returns the listing lines of one item of type `id` in byte order.
    ///
    /// Nested records are flattened. The result has at most [`MAX_LINES`] lines.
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

    /// Returns the structure or union that declares the field at a listing `path`.
    ///
    /// `path` is relative to an item of type `ty` (e.g. `header.flags`, `[2].next`, or
    /// `entries[3].len`).
    ///
    /// # Returns
    ///
    /// Returns the declaring type's ID and the index of the field in it, or `None` if `path` does
    /// not resolve to a field.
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

    // Returns the element type of an array, resolving typedefs first. Other types are returned
    // unchanged.
    fn element<'a>(&'a self, ty: &'a TypeExpr) -> &'a TypeExpr {
        match self.resolve(ty) {
            TypeExpr::Array(element, _) => element,
            _ => ty,
        }
    }

    /// Follows typedefs to the type that they stand for. At most [`DEPTH`] typedefs are followed.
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
    /// Reads the value of `line` from the bytes of its item and returns it as text.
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

    /// Returns the spelling of `value` as members of the enumeration `id`.
    ///
    /// The spelling is one of these:
    ///
    /// - A single member name.
    /// - Members joined by `|`, if the enumeration is flags and its members cover every set bit.
    /// - Either form after `~`, if the members cover the complement of `value`.
    ///
    /// # Returns
    ///
    /// Returns `None` in these cases:
    ///
    /// - `id` is not an enumeration.
    /// - No member has the value, and no combination of flags makes it.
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

    /// Returns the listing text of `value` in the enumeration `id`.
    ///
    /// Returns a member name, or members joined by ` | ` when `flags` is set. Bits that no
    /// flag member covers are appended in hex.
    ///
    /// # Returns
    ///
    /// Returns `None` in these cases:
    ///
    /// - `id` is not an enumeration.
    /// - No member has the value, and `flags` is unset or no members combine into it.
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

//
// MARK: Listing lines
//

/// One line of the listing of a composite item. A line shows a field, an array element, or a gap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldLine {
    /// Byte offset from the start of the item.
    pub offset: u64,
    /// Number of bytes shown on the line.
    pub size: u64,

    /// Nesting level. The fields of the item itself are at level 0.
    pub depth: u8,

    /// Field path (e.g. `name`, `header.flags`, or `entries[3].next`). It is empty for a
    /// gap.
    pub path: String,

    /// Type in short spelling (e.g. `u32`, `struct Node *`, or `char[16]`).
    pub type_text: String,
    /// Interpretation of the bytes of the line.
    pub value: Value,

    /// Field comment from the type definition.
    pub comment: String,
}

/// Interpretation of the bytes of a [`FieldLine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// Nested record or array. Its members follow on the next level.
    Open,
    /// A number with the given scalar type.
    Scalar(Scalar),

    /// Bit-field read from a storage unit of this scalar type.
    Bits(Scalar, Bits),
    /// Enumeration value, read as `scalar` and shown with the member names of the enumeration `id`.
    Enum {
        /// Identity of the enumeration whose members are shown.
        id: TypeId,
        /// Scalar type that the value is read as.
        scalar: Scalar,
        /// If true, the value is spelled as a combination of flags.
        flags: bool,
    },

    /// Character array shown as text.
    Text,

    /// Bytes without a value interpretation. They are shown in hex.
    Bytes,

    /// Bytes outside every field.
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

    /// Returns the last part of the path (`flags` for `header.flags`).
    pub fn name(&self) -> &str {
        path_name(&self.path)
    }
}

/// Returns the last part of a field path. This is `flags` for `header.flags` and `[3]` for
/// `entries[3]`.
pub fn path_name(path: &str) -> &str {
    match path.rfind(['.', '[']) {
        Some(index) if path.as_bytes()[index] == b'.' => &path[index + 1..],
        Some(index) => &path[index..],
        None => path,
    }
}

/// Returns the C spelling of an enumeration member value.
///
/// Values below 1024, including negative ones, are written in decimal. Larger values are written
/// in hexadecimal, since they are usually masks.
pub fn enum_value(value: i64) -> String {
    if value < 1024 {
        value.to_string()
    } else {
        format!("0x{value:x}")
    }
}

/// Returns the name of `scalar` in `spelling`.
///
/// Under [`Spelling::C`] and [`Spelling::Engine`], integers wider than 32 bits are spelled
/// `long long` (or `unsigned long long`), which C defines as at least 64 bits.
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

    // Builds a table with `struct Node { struct Node *next; u32 value; char name[8]; bits; }`.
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

        // This definition contains itself by value, overlaps its fields, runs past the end,
        // and has bad names.
        let mut bad = table.get(TypeId(1)).unwrap().clone();

        if let TypeKind::Struct { fields, .. } = &mut bad.kind {
            fields.push(field(0x20, "self_", TypeExpr::Named(TypeId(1))));
            fields.push(field(4, "inside", TypeExpr::Scalar(Scalar::Unsigned(8))));
            fields.push(field(9, "2bad", TypeExpr::Char));
        }
        let kinds: Vec<_> = table
            .problems(TypeId(1), &bad, LP64)
            .into_iter()
            .map(|p| p.kind)
            .collect();
        assert!(
            kinds
                .iter()
                .any(|k| matches!(k, ProblemKind::ContainsItself { .. })),
            "{kinds:?}"
        );
        assert!(
            kinds
                .iter()
                .any(|k| matches!(k, ProblemKind::Overlap { .. })),
            "{kinds:?}"
        );
        assert!(
            kinds.contains(&ProblemKind::InvalidFieldName {
                name: "2bad".into()
            }),
            "{kinds:?}"
        );
        let renamed = TypeDef {
            name: "Color".into(),
            ..table.get(TypeId(1)).unwrap().clone()
        };
        assert_eq!(
            table.problems(TypeId(1), &renamed, LP64)[0].kind,
            ProblemKind::DuplicateTypeName {
                name: "Color".into()
            }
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

        // On a big-endian target, the unit is filled from its high bit. The C text is still in
        // declaration order.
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
