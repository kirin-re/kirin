//! Parsing of C declarations for the type editor, header import, and engine suggestions.
//!
//! The parser accepts the C that headers and the C view contain. That covers records, enums,
//! typedefs, function prototypes, pointers, arrays, function pointers, bit fields,
//! `__attribute__((packed))`, and `#pragma pack`. Kirin's own C output parses back to the same
//! definitions. The parser gives a meaning to these comments and names:
//!
//! - A `/* 0x10 */` comment before a member is read as its offset.
//! - A `_gap_…` byte array is read as undefined space.
//! - A `// comment` after a member is read as its comment.
//!
//! The parser is not a preprocessor. Numeric `#define`s become constants, and other directives are
//! skipped with a warning. Headers whose types depend on skipped directives need a preprocessor
//! first.

mod lexer;
mod parser;

use kirin_core::{data::DataLayout, types::*};
use parser::Parser;
use std::collections::HashMap;

/// Error in C text at the line and column of the offending token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// 1-based line of the offending token.
    pub line: usize,

    /// 1-based column of the offending token.
    pub column: usize,

    /// Description of the error. The user sees it.
    pub message: String,
}
impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = tr!(
            "c-error-at",
            line = self.line,
            column = self.column,
            message = self.message.as_str()
        );
        f.write_str(&text)
    }
}

/// Types defined by a C text and their identities.
///
/// If `table` already has a type of the same name, that type keeps its identity. The text replaces
/// its definition. A new name is assigned a new identity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parsed {
    /// Defined types in ascending identity order. Tags that were used but not defined are included
    /// as opaque types.
    pub types: Vec<(TypeId, TypeDef)>,

    /// User-facing notes about skipped directives, variables, and undefined tags.
    pub warnings: Vec<String>,
}
impl Parsed {
    /// Returns a copy of `table` with the parsed types inserted.
    pub fn merged(&self, table: &TypeTable) -> TypeTable {
        let mut table = table.clone();

        for (id, def) in &self.types {
            table.insert(*id, def.clone());
        }
        table
    }
}

/// Parses C declarations against the types in `table`.
///
/// Each new type is assigned `provenance`. A type already in `table` keeps its own provenance.
/// A tag that is used but never defined becomes an opaque type.
///
/// # Errors
///
/// Returns the position and message of the first syntax or definition error.
pub fn parse(
    text: &str,
    table: &TypeTable,
    layout: DataLayout,
    provenance: Provenance,
) -> Result<Parsed, ParseError> {
    let scope = Scope::new(table, layout);
    let mut parser = Parser::new(text, &scope, provenance)?;
    parser.unit()?;
    Ok(parser.finish())
}

/// Parses C declarations as [`parse`] does, but numbers new types from `first`.
///
/// Loading debug info passes [`DERIVED_BASE`] as `first`. This keeps those types apart from user
/// types, which are numbered from 1.
///
/// # Errors
///
/// Returns the position and message of the first syntax or definition error.
pub fn parse_numbered(
    text: &str,
    table: &TypeTable,
    layout: DataLayout,
    provenance: Provenance,
    first: TypeId,
) -> Result<Parsed, ParseError> {
    let mut scope = Scope::new(table, layout);
    scope.next = first;
    let mut parser = Parser::new(text, &scope, provenance)?;
    parser.unit()?;
    Ok(parser.finish())
}

/// Parses a single type use (e.g. `struct Node *`, `u32[4]`, or `int (*)(void *)`).
///
/// The type columns of the editor call this. Kirin's short names such as `u32` are accepted too.
///
/// # Errors
///
/// Returns a message if the text is not a type, contains a declarator name, or uses an unknown
/// type.
pub fn parse_type(text: &str, table: &TypeTable, layout: DataLayout) -> Result<TypeExpr, String> {
    let scope = Scope::new(table, layout);
    let mut parser = Parser::new(text, &scope, Provenance::User).map_err(|e| e.message)?;
    let (name, ty) = parser.single_declaration()?;
    if !name.is_empty() {
        return Err(tr!("c-unexpected-name", name = name));
    }
    Ok(ty)
}

/// Parses a single declaration such as `struct Node *list` or `long walk(u32 n)`.
///
/// Returns the declared name and type. A trailing `;` is allowed. To parse many
/// declarations against one table, use a [`Scope`].
///
/// # Errors
///
/// Returns a message if the text is not a declaration or uses an unknown type.
pub fn parse_declaration(
    text: &str,
    table: &TypeTable,
    layout: DataLayout,
) -> Result<(String, TypeExpr), String> {
    Scope::new(table, layout).declaration(text)
}

/// Names and enum constants of a table, gathered once for parsing many declarations.
///
/// Gathering walks the whole table, which costs more than parsing one declaration against a large
/// table. Gathering also finds the next free type identity. Parsing a declaration leaves the scope
/// unchanged, so each declaration parsed with it is independent.
#[derive(Clone)]
pub struct Scope<'a> {
    table: &'a TypeTable,
    layout: DataLayout,
    names: HashMap<String, TypeId>,
    constants: HashMap<String, i64>,
    next: TypeId,
}

impl<'a> Scope<'a> {
    /// Gathers the names and constants of `table`.
    pub fn new(table: &'a TypeTable, layout: DataLayout) -> Self {
        let mut constants = HashMap::new();

        for (_, def) in table.iter() {
            if let TypeKind::Enum { members, .. } = &def.kind {
                for member in members {
                    constants.insert(member.name.clone(), member.value);
                }
            }
        }
        Self {
            table,
            layout,
            names: table
                .iter()
                .map(|(id, def)| (def.name.clone(), id))
                .collect(),
            constants,
            next: table.next_id(),
        }
    }

    /// Parses a single declaration as [`parse_declaration`] does.
    ///
    /// # Errors
    ///
    /// Returns a message if the text is not a declaration or uses an unknown type.
    pub fn declaration(&self, text: &str) -> Result<(String, TypeExpr), String> {
        let text = text.trim().trim_end_matches(';');
        Parser::new(text, self, Provenance::User)
            .map_err(|e| e.message)?
            .single_declaration()
    }
}

/// Returns the byte range of the function name `name` in the prototype `text`.
///
/// The match is the first whole occurrence of `name` that is followed by a parameter list. An
/// occurrence of a type with the same name is skipped.
///
/// # Returns
///
/// Returns `None` if `name` is empty or does not occur as a function name.
pub fn function_name_span(text: &str, name: &str) -> Option<std::ops::Range<usize>> {
    if name.is_empty() {
        return None;
    }
    let identifier = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(name)
        .map(|(at, _)| at..at + name.len())
        .find(|span| {
            !text[..span.start].ends_with(identifier)
                && !text[span.end..].starts_with(identifier)
                && text[span.end..].trim_start().starts_with('(')
        })
}

/// Parses a function prototype such as `long walk(struct Node *list)` for the function `name`.
///
/// Analysis names (e.g. `std::walk`) are not always C identifiers. When `text` contains
/// `name` as a function name, that occurrence is replaced by a C identifier before parsing. The
/// name that the text itself declares is not compared with `name`.
///
/// # Errors
///
/// Returns a message if the text does not declare a function or uses an unknown type.
pub fn parse_prototype(
    text: &str,
    name: &str,
    table: &TypeTable,
    layout: DataLayout,
) -> Result<Signature, String> {
    let mut text = text.to_owned();

    if let Some(span) = function_name_span(&text, name) {
        text.replace_range(span, "__kirin_function");
    }
    match parse_declaration(&text, table, layout)?.1 {
        TypeExpr::Function(signature) => Ok(*signature),
        _ => Err(tr!("prototype-example")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LP64: DataLayout = DataLayout {
        pointer_bytes: 8,
        big_endian: false,
    };
    fn parse_ok(text: &str) -> (TypeTable, Parsed) {
        let parsed = parse(text, &TypeTable::default(), LP64, Provenance::User).unwrap();
        (parsed.merged(&TypeTable::default()), parsed)
    }

    #[test]
    fn a_scope_parses_declarations_independently() {
        let (table, _) = parse_ok("struct node { int x; }; enum mode { FAST = 3 };");
        let scope = Scope::new(&table, LP64);
        let node = table.by_name("node").unwrap();

        assert_eq!(
            scope.declaration("struct node *list;").unwrap(),
            (
                "list".into(),
                TypeExpr::Pointer(Box::new(TypeExpr::Named(node)))
            )
        );
        assert!(scope.declaration("struct { int y; } inline_record").is_ok());
        assert!(scope.declaration("int values[FAST]").is_ok());
        // An undefined tag is an error in every declaration that uses it, not only the first.
        assert!(scope.declaration("struct missing *p").is_err());
        assert!(scope.declaration("struct missing *p").is_err());
        assert!(scope.declaration("struct node *again").is_ok());
    }

    #[test]
    fn prototypes_parse_with_names_that_are_not_identifiers() {
        let (table, _) = parse_ok("struct walk { int x; };");
        let text = "struct walk *walk(struct walk *list, int n)";
        assert_eq!(function_name_span(text, "walk"), Some(13..17));

        let signature =
            parse_prototype("long std::walk(int n);", "std::walk", &table, LP64).unwrap();
        assert_eq!(signature.params.len(), 1);
        assert_eq!(signature.params[0].name, "n");
        assert!(parse_prototype("long walk(int n)", "other", &table, LP64).is_ok());
        assert!(parse_prototype("long n", "n", &table, LP64).is_err());
    }

    fn by_name<'a>(table: &'a TypeTable, name: &str) -> &'a TypeDef {
        table.get(table.by_name(name).unwrap()).unwrap()
    }

    #[test]
    fn headers_with_records_pointers_functions_and_bits() {
        let (table, parsed) = parse_ok(
            r#"
            #define NAME_LEN 8
            struct Node;
            typedef int (*visit_fn)(struct Node *node, void *context);
            enum Color : unsigned char { RED = 1, GREEN, BLUE = 1 << 3 };
            struct Node {
                struct Node *next;     // following node
                const char *label;
                visit_fn visit;
                unsigned int kind : 3, dirty : 1;
                enum Color color;
                char name[NAME_LEN];
                long long values[2][3];
                union { int i; float f; } as;
            };
            typedef struct { short x, y; } Point;
            typedef struct Node Node;
            typedef struct Node *NodePtr;
            int process(NodePtr list, size_t count, ...);
            "#,
        );
        assert_eq!(parsed.warnings, Vec::<String>::new());
        let node = by_name(&table, "Node");
        let TypeKind::Struct { size, fields } = &node.kind else {
            panic!()
        };
        let offsets: Vec<_> = fields.iter().map(|f| (f.name.as_str(), f.offset)).collect();
        assert_eq!(
            offsets,
            [
                ("next", 0),
                ("label", 8),
                ("visit", 16),
                ("kind", 24),
                ("dirty", 24),
                ("color", 28),
                ("name", 29),
                ("values", 40),
                ("as", 88)
            ]
        );
        assert_eq!(*size, 96);
        assert_eq!(fields[0].comment, "following node");
        assert_eq!(fields[4].bits, Some(Bits { start: 3, width: 1 }));
        let TypeKind::Enum {
            size,
            signed,
            members,
            ..
        } = &by_name(&table, "Color").kind
        else {
            panic!()
        };
        assert_eq!((*size, *signed), (1, false));
        assert_eq!(
            members.iter().map(|m| m.value).collect::<Vec<_>>(),
            [1, 2, 8]
        );
        assert!(matches!(
            by_name(&table, "Point").kind,
            TypeKind::Struct { size: 4, .. }
        ));
        assert!(matches!(
            by_name(&table, "visit_fn").kind,
            TypeKind::Typedef(TypeExpr::Pointer(_))
        ));
        assert!(matches!(
            by_name(&table, "NodePtr").kind,
            TypeKind::Typedef(_)
        ));
        let TypeKind::Function(process) = &by_name(&table, "process").kind else {
            panic!()
        };
        assert!(process.variadic);
        assert_eq!(process.params.len(), 2);

        for (id, def) in table.iter() {
            assert_eq!(table.problems(id, def, LP64), [], "{}", def.name);
        }
    }

    /// Imports a 30-type header with forward declarations and function pointers and checks that it
    /// round-trips through Kirin C. Editing one type in C then changes only that type.
    #[test]
    fn thirty_type_header_round_trips() {
        let header = r#"
#define NAME_LEN 16
#define SLOTS 4
struct device;
struct driver;
typedef struct device device_t;
typedef unsigned long size_t;
typedef int (*probe_fn)(struct device *dev, const char *name);
typedef void (*release_fn)(struct device *);
enum state { STATE_OFF, STATE_ON = 4, STATE_ERROR = -1 };
enum __attribute__((packed)) small { SMALL_A, SMALL_B };
union value { int i; float f; void *p; unsigned char raw[8]; };
struct list_head { struct list_head *next, *prev; };
struct ops {
    probe_fn probe;
    release_fn release;
    int (*ioctl)(struct device *, unsigned int cmd, unsigned long arg);
};
struct resource { size_t start; size_t end; const char *name; unsigned flags : 4; unsigned busy : 1; };
struct driver { char name[NAME_LEN]; const struct ops *ops; struct list_head devices; };
struct device {
    struct list_head node;
    struct driver *driver;
    device_t *parent;
    struct resource res[SLOTS];
    enum state state;
    union value private_data;
};
typedef struct { int x, y; } point;
typedef struct { point a, b; } rect;
struct window { rect bounds; char *title; struct window *children[8]; };
#pragma pack(push, 1)
struct wire { unsigned char tag; unsigned int length; unsigned short crc; };
#pragma pack(pop)
struct header { unsigned int magic; unsigned short version; unsigned short count; };
struct entry { unsigned int offset; unsigned int size; char name[12]; };
struct archive { struct header head; struct entry entries[32]; };
typedef struct archive archive_t;
struct node;
struct tree { struct node *root; size_t count; int (*compare)(const void *, const void *); };
struct node { struct node *left, *right; void *key; };
typedef enum { RED, GREEN, BLUE } color;
struct pixel { color c; unsigned char alpha; };
struct image { unsigned width, height; struct pixel *pixels; };
struct callback { void (*fn)(void *); void *arg; struct callback *next; };
struct timer { unsigned long expires; struct callback cb; struct list_head link; };
union packet { struct wire wire; unsigned char bytes[7]; };
struct stats { unsigned long long sent, received; double rate; };
typedef unsigned short u16_t;
struct port { u16_t number; struct stats stats; };
"#;
        let (table, parsed) = parse_ok(header);
        let named: Vec<_> = parsed
            .types
            .iter()
            .filter(|(_, d)| !d.name.starts_with("__anon_"))
            .collect();
        assert!(
            named.len() >= 30,
            "{} types: {:?}",
            named.len(),
            named.iter().map(|(_, d)| &d.name).collect::<Vec<_>>()
        );
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);

        // Every record is valid and has the size that a C compiler would give it.
        for (id, def) in table.iter() {
            assert!(
                table.problems(id, def, LP64).is_empty(),
                "{}: {:?}",
                def.name,
                table.problems(id, def, LP64)
            );
        }
        let size = |name: &str| table.def_size(table.by_name(name).unwrap(), LP64).unwrap();
        assert_eq!(size("device"), 16 + 8 + 8 + 4 * 32 + 4 + 4 + 8);
        assert_eq!(size("wire"), 7);
        assert_eq!(size("archive"), 8 + 32 * 20);
        assert_eq!(size("ops"), 24);
        assert_eq!(size("rect"), 16);

        // Kirin's C for every type reads back as the same definitions.
        let printed: String = table
            .iter()
            .map(|(id, _)| table.to_c(id, LP64, true))
            .collect::<Vec<_>>()
            .join("\n");
        let again = parse(&printed, &table, LP64, Provenance::User).unwrap();

        for (id, def) in &again.types {
            assert_eq!(Some(def), table.get(*id), "{printed}");
        }

        // Editing one type in C changes only that type.
        let edited = parse(
            "struct header { unsigned int magic; unsigned int version; unsigned int count; };",
            &table,
            LP64,
            Provenance::User,
        )
        .unwrap();
        assert_eq!(edited.types.len(), 1);
        assert_eq!(edited.types[0].0, table.by_name("header").unwrap());
        let mut merged = edited.merged(&table);
        let header = table.by_name("header").unwrap();

        for (id, def) in merged.reflow(&table, &[header], LP64) {
            merged.insert(id, def);
        }

        // Packed `wire` follows its own C placement rules, so the reflow does not move it.
        assert_eq!(
            merged
                .def_size(merged.by_name("wire").unwrap(), LP64)
                .unwrap(),
            7
        );
        assert_eq!(
            merged
                .def_size(merged.by_name("archive").unwrap(), LP64)
                .unwrap(),
            12 + 32 * 20
        );
    }

    #[test]
    fn comments_above_a_definition_are_its_comment() {
        let (table, _) = parse_ok(
            "// unrelated\n\n// A list node.\n// Second line.\nstruct Node { int v; }; // trailing\ntypedef unsigned int handle;\n/* Colours */\nenum Colour { RED };\n",
        );
        let comment = |name: &str| {
            table
                .get(table.by_name(name).unwrap())
                .unwrap()
                .comment
                .clone()
        };
        assert_eq!(comment("Node"), "A list node.\nSecond line.");
        assert_eq!(
            comment("handle"),
            "",
            "a trailing comment belongs to the line before"
        );
        assert_eq!(comment("Colour"), "Colours");

        // Text that the editor prints is parsed back unchanged.
        let id = table.by_name("Node").unwrap();
        let text = table.to_c(id, LP64, true);
        let (again, _) = parse_ok(&text);
        assert_eq!(
            again.get(again.by_name("Node").unwrap()).unwrap().comment,
            "A list node.\nSecond line."
        );
    }

    #[test]
    fn kirin_output_round_trips_explicit_offsets_gaps_and_comments() {
        let (table, _) = parse_ok(
            "struct Odd { // 0x20 bytes\n    /* 0x00 */ char tag; // kind\n    /* 0x01 */ unsigned char _gap_0x1[3];\n    /* 0x04 */ unsigned int value;\n    /* 0x0a */ short misaligned;\n};\n",
        );
        let id = table.by_name("Odd").unwrap();
        let TypeKind::Struct { size, fields } = &table.get(id).unwrap().kind else {
            panic!()
        };
        assert_eq!(*size, 0x20);
        assert_eq!(
            fields.iter().map(|f| f.offset).collect::<Vec<_>>(),
            [0, 4, 0xa]
        );
        assert_eq!(fields[0].comment, "kind");
        let grown = parse(
            "struct Odd { // 0x4 bytes\n    /* 0x00 */ int a;\n    /* 0x04 */ int b;\n};",
            &TypeTable::default(),
            LP64,
            Provenance::User,
        )
        .unwrap();
        assert!(matches!(
            grown.types[0].1.kind,
            TypeKind::Struct { size: 8, .. }
        ));
        let printed = table.to_c(id, LP64, true);
        let again = parse(&printed, &TypeTable::default(), LP64, Provenance::User).unwrap();
        assert_eq!(again.types[0].1, *table.get(id).unwrap(), "{printed}");
    }

    #[test]
    fn packing_and_existing_names() {
        let (table, _) = parse_ok(
            "#pragma pack(push, 1)\nstruct P { char c; int x; };\n#pragma pack(pop)\nstruct Q { char c; int x; } __attribute__((packed));\nstruct R { char c; int x; };",
        );
        assert!(matches!(
            by_name(&table, "P").kind,
            TypeKind::Struct { size: 5, .. }
        ));
        assert!(matches!(
            by_name(&table, "Q").kind,
            TypeKind::Struct { size: 5, .. }
        ));
        assert!(matches!(
            by_name(&table, "R").kind,
            TypeKind::Struct { size: 8, .. }
        ));

        // Redefining an existing name keeps its identity.
        let id = table.by_name("R").unwrap();
        let parsed = parse("struct R { long a; };", &table, LP64, Provenance::User).unwrap();
        assert_eq!(parsed.types[0].0, id);

        // Type columns accept Kirin, stdint, and C spellings.
        for (text, size) in [
            ("u32", 4),
            ("uint16_t[4]", 8),
            ("struct R *", 8),
            ("int (*)(void *)", 8),
            ("char[16]", 16),
            ("unsigned long long", 8),
        ] {
            let ty = parse_type(text, &table, LP64).unwrap();
            assert_eq!(table.size_of(&ty, LP64), Ok(size), "{text}");
        }
        assert!(parse_type("struct Missing", &table, LP64).is_err());
        assert!(parse_type("nonsense_t", &table, LP64).is_err());
        let error = parse("struct S { int a }", &table, LP64, Provenance::User).unwrap_err();
        assert_eq!(error.line, 1);
        assert!(error.message.contains("Expected “;”"), "{error}");
    }

    #[test]
    fn engine_definitions_parse() {
        // Records in the form that Kuna prints for recovered types.
        let (table, _) = parse_ok(
            "struct struct_26 {\n    char *field_0x0;\n    char field_0x8[104];\n    long field_0x70;\n    long field_0x78;\n    char field_0x80[40];\n    int field_0xa8;\n    unsigned int field_0xac;\n};\n",
        );
        assert_eq!(
            table.def_size(table.by_name("struct_26").unwrap(), LP64),
            Ok(176)
        );
        let (table, _) = parse_ok("typedef struct FILE FILE; /* opaque */\n");
        assert!(matches!(
            by_name(&table, "FILE").kind,
            TypeKind::Opaque { .. }
        ));
    }
}
