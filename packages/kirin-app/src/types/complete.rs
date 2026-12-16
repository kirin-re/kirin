//! Completion of type names wherever the user types a type.
//!
//! This covers field types, typedef targets, retyped locals, prototypes, and data definitions. The
//! identifier at the cursor is completed only where a type name is allowed. Candidates come from
//! project types and the parser's built-in type names.

use kirin_core::{
    data::DataLayout,
    types::{TypeKind, TypeTable},
};
use std::ops::Range;

/// Type name offered as a completion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Text that replaces the word being typed.
    pub name: String,

    /// Kind label: `struct`, `union`, `enum`, `typedef`, `opaque`, `function`, or `built-in`.
    pub kind: String,

    /// Size text such as `0x18 bytes`. A built-in also has a note after the size.
    ///
    /// It is empty when the size of a project type cannot be computed.
    pub detail: String,

    /// If true, the candidate is a project type rather than a built-in name.
    pub user: bool,
}

/// Word being typed, with the type names that can replace it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    /// Byte range of the word in the text. A chosen candidate replaces it.
    pub range: Range<usize>,

    /// Text of the word at `range`.
    pub word: String,

    /// Candidates. The best match comes first.
    pub items: Vec<Candidate>,
}

// Built-in C names, their sizes in bytes, and a note for each. Kirin's short spellings come first.
// A size of 0 means pointer-sized, except for `void`.
const BUILT_INS: &[(&str, u64, Note)] = &[
    ("u8", 1, Note::Unsigned),
    ("u16", 2, Note::Unsigned),
    ("u32", 4, Note::Unsigned),
    ("u64", 8, Note::Unsigned),
    ("i8", 1, Note::Signed),
    ("i16", 2, Note::Signed),
    ("i32", 4, Note::Signed),
    ("i64", 8, Note::Signed),
    ("f32", 4, Note::Float),
    ("f64", 8, Note::Float),
    ("char", 1, Note::Character),
    ("bool", 1, Note::Boolean),
    ("void", 0, Note::Void),
    ("ptr", 0, Note::UntypedPointer),
    ("size_t", 0, Note::UnsignedPointerSized),
    ("intptr_t", 0, Note::SignedPointerSized),
    ("wchar_t", 2, Note::Utf16Character),
    ("int", 4, Note::Signed),
    ("unsigned", 4, Note::UnsignedInt),
    ("short", 2, Note::Signed),
    ("long", 0, Note::SignedPointerSized),
    ("float", 4, Note::Float),
    ("double", 8, Note::Float),
];

// Built-in names that a data definition accepts, their sizes in bytes, and a note for each. A size
// of 0 means pointer-sized for `ptr` and variable-length for strings.
const DATA_BUILT_INS: &[(&str, u64, Note)] = &[
    ("u8", 1, Note::Unsigned),
    ("u16", 2, Note::Unsigned),
    ("u32", 4, Note::Unsigned),
    ("u64", 8, Note::Unsigned),
    ("i8", 1, Note::Signed),
    ("i16", 2, Note::Signed),
    ("i32", 4, Note::Signed),
    ("i64", 8, Note::Signed),
    ("f32", 4, Note::Float),
    ("f64", 8, Note::Float),
    ("ptr", 0, Note::Pointer),
    ("string", 0, Note::String("ASCII")),
    ("utf8", 0, Note::String("UTF-8")),
    ("utf16", 0, Note::String("UTF-16")),
    ("utf32", 0, Note::String("UTF-32")),
];

// Description of a built-in name that completion shows after its size.
#[derive(Clone, Copy)]
enum Note {
    Unsigned,
    Signed,
    Float,
    Character,
    Boolean,
    Void,
    UntypedPointer,
    UnsignedPointerSized,
    SignedPointerSized,
    Utf16Character,
    UnsignedInt,
    Pointer,
    // A NUL-terminated string in the named encoding.
    String(&'static str),
}

impl Note {
    fn text(self) -> String {
        match self {
            Self::Unsigned => tr!("type-note-unsigned"),
            Self::Signed => tr!("type-note-signed"),
            Self::Float => tr!("type-note-float"),
            Self::Character => tr!("type-note-character"),
            Self::Boolean => tr!("type-note-boolean"),
            Self::Void => tr!("type-note-void"),
            Self::UntypedPointer => tr!("type-note-untyped-pointer"),
            Self::UnsignedPointerSized => tr!("type-note-unsigned-pointer-sized"),
            Self::SignedPointerSized => tr!("type-note-signed-pointer-sized"),
            Self::Utf16Character => tr!("type-note-utf16-character"),
            Self::UnsignedInt => tr!("type-note-unsigned-int"),
            Self::Pointer => tr!("type-note-pointer"),
            Self::String(encoding) => tr!("type-note-string", encoding = encoding),
        }
    }
}

/// Grammar of the text being completed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Vocabulary {
    /// C type or declaration (e.g. `struct Node *` or `long walk(u32 n)`).
    #[default]
    C,

    /// Data definition. It is a built-in or project type, optionally followed by `[N]`.
    Data,
}

// C qualifiers that can precede a type name (e.g. `const` in `const Node`).
const QUALIFIERS: &[&str] = &["const", "volatile", "unsigned", "signed"];

/// Returns C type-name candidates for the word at byte offset `cursor` in `text`.
///
/// # Returns
///
/// Returns `None` in these cases:
///
/// - No type name is allowed at `cursor` (at a parameter name, after `*`, or at a number, for
///   example).
/// - No candidate matches the word.
pub fn complete(
    text: &str,
    cursor: usize,
    table: &TypeTable,
    layout: DataLayout,
) -> Option<Completion> {
    complete_in(Vocabulary::C, text, cursor, table, layout)
}

/// Returns type-name candidates like [`complete`], using `vocabulary`'s grammar.
pub fn complete_in(
    vocabulary: Vocabulary,
    text: &str,
    cursor: usize,
    table: &TypeTable,
    layout: DataLayout,
) -> Option<Completion> {
    let cursor = cursor.min(text.len());
    if !text.is_char_boundary(cursor) {
        return None;
    }
    let word_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let start = text[..cursor]
        .char_indices()
        .rev()
        .take_while(|(_, c)| word_char(*c))
        .last()
        .map_or(cursor, |(i, _)| i);
    let end = cursor
        + text[cursor..]
            .char_indices()
            .find(|(_, c)| !word_char(*c))
            .map_or(text.len() - cursor, |(i, _)| i);
    let word = &text[start..end];
    if word.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }

    // Whether a type name is allowed here depends on the text before the word.
    let before = text[..start].trim_end();
    let previous_word = before
        .rsplit(|c: char| !word_char(c))
        .next()
        .filter(|w| !w.is_empty() && before.ends_with(*w));
    let record = match previous_word {
        Some(keyword @ ("struct" | "union" | "enum")) => Some(keyword),
        Some(word) if vocabulary == Vocabulary::C && QUALIFIERS.contains(&word) => None,
        // After any other name the word is a declarator, as in `u32 count` or `long walk`.
        Some(_) => return None,
        None => match (vocabulary, before.chars().last()) {
            (_, None) | (Vocabulary::C, Some('(' | ',')) => None,
            _ => return None,
        },
    };
    let lower = word.to_ascii_lowercase();
    let rank = |name: &str| -> Option<u8> {
        let name = name.to_ascii_lowercase();
        if lower.is_empty() || name == lower {
            Some(0)
        } else if name.starts_with(&lower) {
            Some(1)
        } else if name.split('_').skip(1).any(|part| part.starts_with(&lower)) {
            Some(2)
        } else if name.contains(&lower) {
            Some(3)
        } else {
            None
        }
    };
    let mut ranked: Vec<(u8, Candidate)> = Vec::new();

    for (id, def) in table.iter() {
        let kind = match (&def.kind, record) {
            (TypeKind::Struct { .. }, None | Some("struct")) => "struct".to_owned(),
            (TypeKind::Union { .. }, None | Some("union")) => "union".to_owned(),
            (TypeKind::Enum { .. }, None | Some("enum")) => "enum".to_owned(),
            (TypeKind::Typedef(_), None) => "typedef".to_owned(),
            (TypeKind::Opaque { .. }, None | Some("struct")) => tr!("type-kind-opaque"),
            (TypeKind::Function(_), None) if vocabulary == Vocabulary::C => {
                tr!("type-kind-function")
            }
            _ => continue,
        };
        if def.name.starts_with("__anon_") {
            continue;
        }
        let Some(score) = rank(&def.name) else {
            continue;
        };
        let detail = match table.def_size(id, layout) {
            Ok(size) => tr!("type-size-hex", size = format!("0x{size:x}")),
            Err(_) => String::new(),
        };
        ranked.push((
            score,
            Candidate {
                name: def.name.clone(),
                kind,
                detail,
                user: true,
            },
        ));
    }
    let built_ins = match vocabulary {
        Vocabulary::C => BUILT_INS,
        Vocabulary::Data => DATA_BUILT_INS,
    };
    if record.is_none() {
        for (name, size, note) in built_ins {
            let Some(score) = rank(name) else {
                continue;
            };
            let size = match (*size, *name) {
                (0, "void" | "string" | "utf8" | "utf16" | "utf32") => 0,
                (0, _) => layout.pointer_bytes as u64,
                (size, _) => size,
            };
            let detail = match size {
                0 => note.text(),
                size => tr!("type-size-note", size = size, note = note.text()),
            };
            ranked.push((
                score,
                Candidate {
                    name: name.to_string(),
                    kind: tr!("type-kind-built-in"),
                    detail,
                    user: false,
                },
            ));
        }
    }

    // Best match first. Among equal matches, project types come first, then shorter names.
    ranked.sort_by(|(a, x), (b, y)| {
        a.cmp(b)
            .then(y.user.cmp(&x.user))
            .then(x.name.len().cmp(&y.name.len()))
            .then(x.name.cmp(&y.name))
    });
    let mut seen = std::collections::HashSet::new();
    let items: Vec<_> = ranked
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| seen.insert(c.name.clone()))
        .collect();
    (!items.is_empty()).then(|| Completion {
        range: start..end,
        word: word.to_owned(),
        items,
    })
}

/// Replaces the completed word in `text` with `candidate`.
///
/// Returns the new text with the cursor offset just after the inserted name.
pub fn apply(text: &str, completion: &Completion, candidate: &Candidate) -> (String, usize) {
    let mut out = String::with_capacity(text.len() + candidate.name.len());
    out.push_str(&text[..completion.range.start]);
    out.push_str(&candidate.name);
    let cursor = out.len();
    out.push_str(&text[completion.range.end..]);
    (out, cursor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::types::{Field, Provenance, TypeDef, TypeExpr, TypeId};

    const LP64: DataLayout = DataLayout {
        pointer_bytes: 8,
        big_endian: false,
    };

    fn table() -> TypeTable {
        let mut table = TypeTable::default();
        let record = |name: &str, kind| TypeDef {
            name: name.into(),
            kind,
            comment: String::new(),
            provenance: Provenance::User,
        };

        table.insert(
            TypeId(1),
            record(
                "Node",
                TypeKind::Struct {
                    size: 16,
                    fields: vec![Field {
                        offset: 0,
                        name: "next".into(),
                        ty: TypeExpr::Pointer(Box::new(TypeExpr::Named(TypeId(1)))),
                        comment: String::new(),
                        bits: None,
                    }],
                },
            ),
        );

        table.insert(
            TypeId(2),
            record(
                "node_kind",
                TypeKind::Enum {
                    size: 4,
                    signed: false,
                    flags: false,
                    members: vec![],
                },
            ),
        );

        table
    }

    fn names(completion: Option<Completion>) -> Vec<String> {
        completion
            .map(|c| c.items.into_iter().map(|i| i.name).collect())
            .unwrap_or_default()
    }

    #[test]
    fn ranks_project_types_and_built_ins_by_match() {
        let table = table();
        let found = names(complete("no", 2, &table, LP64));
        assert_eq!(found[..2], ["Node".to_owned(), "node_kind".to_owned()]);

        // `kind` matches the start of a word inside `node_kind`.
        assert_eq!(names(complete("kind", 4, &table, LP64)), ["node_kind"]);
        assert_eq!(names(complete("u3", 2, &table, LP64)), ["u32"]);

        // An empty field shows everything. The project's types come first.
        let all = names(complete("", 0, &table, LP64));
        assert_eq!(all[0], "Node");
        assert!(all.contains(&"u8".to_owned()));
        let size = complete("size", 4, &table, LP64).unwrap();
        assert_eq!(size.items[0].detail, "8 bytes, unsigned, pointer-sized");
    }

    #[test]
    fn completes_only_where_a_type_name_goes() {
        let table = table();

        // Only records are offered after `struct`.
        assert_eq!(names(complete("struct N", 8, &table, LP64)), ["Node"]);
        assert!(names(complete("enum ", 5, &table, LP64)) == ["node_kind"]);

        // A pointer's name, a parameter name, and a number are not types.
        assert!(complete("Node *n", 7, &table, LP64).is_none());
        assert!(complete("long walk(Node *list, u32 c", 27, &table, LP64).is_none());
        assert!(complete("u8[4", 4, &table, LP64).is_none());

        // A parameter type can follow `(` or `,`.
        assert_eq!(
            names(complete("long walk(Node *list, u3", 24, &table, LP64)),
            ["u32"]
        );
        assert_eq!(names(complete("const Nod", 9, &table, LP64))[0], "Node");
    }

    #[test]
    fn data_definitions_offer_data_names() {
        let table = table();
        assert_eq!(
            names(complete_in(Vocabulary::Data, "st", 2, &table, LP64)),
            ["string"]
        );

        // C-only spellings are not data types, but project types are.
        assert!(names(complete_in(Vocabulary::Data, "", 0, &table, LP64)).contains(&"Node".into()));
        assert!(!names(complete_in(Vocabulary::Data, "", 0, &table, LP64)).contains(&"int".into()));

        // No candidates are offered inside an array length.
        assert!(complete_in(Vocabulary::Data, "u8[1", 4, &table, LP64).is_none());
    }

    #[test]
    fn applying_replaces_the_whole_word() {
        let table = table();
        let text = "struct Nxx *";

        // With the cursor inside the word, the whole word is replaced.
        let completion = complete(text, 8, &table, LP64).unwrap_or(Completion {
            range: 7..10,
            word: "Nxx".into(),
            items: vec![],
        });
        let candidate = Candidate {
            name: "Node".into(),
            kind: "struct".into(),
            detail: String::new(),
            user: true,
        };

        assert_eq!(completion.range, 7..10);
        assert_eq!(
            apply(text, &completion, &candidate),
            ("struct Node *".into(), 11)
        );
    }
}
