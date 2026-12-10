//! Parses C declarations for the type editor, header import and engine suggestions.
//!
//! The parser reads what headers and the C view contain: records, enums, typedefs,
//! function prototypes, pointers, arrays, function pointers, bit fields,
//! `__attribute__((packed))` and `#pragma pack`. The C that Kirin writes round-trips:
//!
//! - `/* 0x10 */` before a member fixes its offset;
//! - `_gap_…` byte arrays are undefined space;
//! - `// comment` after a member is its comment.
//!
//! It is not a preprocessor. Numeric `#define`s become constants, and other directives
//! are skipped with a warning. Headers that depend on them need a preprocessor first.

use kirin_core::{
    data::{DataLayout, Scalar},
    types::*,
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
};

/// Error in C text, with the 1-based line and column of the offending token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}
impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}:{}: {}", self.line, self.column, self.message)
    }
}

/// Types defined by a C text.
///
/// Names already in the table keep their identity, and the text replaces their
/// definition. New names get new identities.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parsed {
    pub types: Vec<(TypeId, TypeDef)>,

    /// User-facing notes about skipped directives, variables and undefined tags.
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
/// New types get `provenance`. Redefined types keep the provenance they have in `table`.
/// Tags used but never defined become opaque types.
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

/// Parses C declarations like [`parse`], numbering new types from `first`.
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
    let scope = Scope::new(table, layout);
    let mut parser = Parser::new(text, &scope, provenance)?;
    parser.next = first.0;
    parser.unit()?;
    Ok(parser.finish())
}

/// Parses a single type use, such as `struct Node *`, `u32[4]` or `int (*)(void *)`.
///
/// The type columns of the editor use this. Kirin short names are accepted.
///
/// # Errors
///
/// Returns a message if the text is not a type, names a declarator, or uses an
/// unknown type.
pub fn parse_type(text: &str, table: &TypeTable, layout: DataLayout) -> Result<TypeExpr, String> {
    let scope = Scope::new(table, layout);
    let mut parser = Parser::new(text, &scope, Provenance::User).map_err(|e| e.message)?;
    let base = parser.specifiers(None).map_err(|e| e.message)?;
    let (name, ty) = parser.declarator(base).map_err(|e| e.message)?;
    if !name.is_empty() {
        return Err(format!("Unexpected name {name} in a type"));
    }
    if parser.pos < parser.tokens.len() {
        return Err(format!("Unexpected “{}”", parser.tokens[parser.pos].text()));
    }
    if let Some((tag, _)) = parser.created.iter().next() {
        return Err(format!("Unknown type {tag}"));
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

/// Type names and enum constants of a table, gathered once to parse many declarations.
///
/// Gathering them walks the whole table, which dominates the cost of parsing a single
/// declaration against a large table. The scope also holds the next free type identity.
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

    /// Parses a single declaration like [`parse_declaration`].
    ///
    /// # Errors
    ///
    /// Returns a message if the text is not a declaration or uses an unknown type.
    pub fn declaration(&self, text: &str) -> Result<(String, TypeExpr), String> {
        let text = text.trim().trim_end_matches(';');
        let mut parser = Parser::new(text, self, Provenance::User).map_err(|e| e.message)?;
        let base = parser.specifiers(None).map_err(|e| e.message)?;
        let (name, ty) = parser.declarator(base).map_err(|e| e.message)?;
        if parser.pos < parser.tokens.len() {
            return Err(format!("Unexpected “{}”", parser.tokens[parser.pos].text()));
        }
        if let Some((tag, _)) = parser.created.iter().next() {
            return Err(format!("Unknown type {tag}"));
        }
        Ok((name, ty))
    }
}

/// Returns the byte range of the function name `name` in the prototype `text`.
///
/// The name is the first whole occurrence of `name` that a parameter list follows, so a type
/// with the same name is skipped. Returns `None` if `name` is empty or not found.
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
/// Analysis names are not always C identifiers, so `name` is parsed as a stand-in. Another
/// name in its place must be a C identifier, and it is ignored.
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
        _ => Err("Write a prototype, such as long walk(struct Node *list)".into()),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Ident(String),
    Number(i128),
    Punct(&'static str),
    // `#pragma pack` change. `Some(cap)` pushes an alignment cap, where `Some(None)` pushes
    // no cap. `None` pops the previous state.
    Pack(Option<Option<u64>>),
}
#[derive(Clone, Debug)]
struct Token {
    kind: Kind,
    line: usize,
    column: usize,
}
impl Token {
    fn text(&self) -> String {
        match &self.kind {
            Kind::Ident(name) => name.clone(),
            Kind::Number(value) => value.to_string(),
            Kind::Punct(p) => (*p).to_owned(),
            Kind::Pack(_) => "#pragma".into(),
        }
    }
}

// Comment in the source, positioned by the number of tokens before it.
struct Comment {
    after: usize,
    line: usize,
    text: String,
    block: bool,
}

const PUNCTS: &[&str] = &[
    "...", "<<", ">>", "::", "{", "}", "(", ")", "[", "]", ";", ",", "*", ":", "=", "+", "-", "/",
    "%", "&", "|", "^", "~", "!", "<", ">", "?", ".",
];

fn lex(
    text: &str,
    constants: &mut Cow<'_, HashMap<String, i64>>,
    warnings: &mut Vec<String>,
) -> Result<(Vec<Token>, Vec<Comment>), ParseError> {
    let mut tokens = Vec::new();
    let mut comments = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let (mut i, mut line, mut column) = (0usize, 1usize, 1usize);
    let error = |line, column, message: String| ParseError {
        line,
        column,
        message,
    };
    let mut start_of_line = true;

    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            i += 1;
            line += 1;
            column = 1;
            start_of_line = true;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            column += 1;
            continue;
        }
        if c == '#' && start_of_line {
            let end = chars[i..]
                .iter()
                .position(|c| *c == '\n')
                .map_or(chars.len(), |n| i + n);
            let directive: String = chars[i + 1..end].iter().collect();
            let directive = directive.trim();
            let mut words = directive.split_whitespace();

            match words.next() {
                Some("pragma") if directive.contains("pack") => {
                    let inside = directive
                        .split_once('(')
                        .and_then(|(_, rest)| rest.split_once(')'))
                        .map_or("", |(inside, _)| inside);
                    let parts: Vec<_> = inside.split(',').map(str::trim).collect();
                    let value = parts
                        .iter()
                        .find_map(|part| part.parse::<u64>().ok());
                    let kind = if parts.first() == Some(&"pop") || inside.trim().is_empty() {
                        Kind::Pack(None)
                    } else {
                        Kind::Pack(Some(value))
                    };
                    tokens.push(Token { kind, line, column });
                }
                Some("define") => {
                    let name = words.next().unwrap_or_default();
                    let value: String = words.collect::<Vec<_>>().join(" ");
                    if name.contains('(') {
                        warnings.push(format!("line {line}: function-like macro {name} skipped"));
                    } else if let Some(number) = simple_number(&value, constants) {
                        constants.to_mut().insert(name.to_owned(), number);
                    } else if !value.is_empty() {
                        warnings.push(format!("line {line}: macro {name} skipped"));
                    }
                }

                // Preprocessor line markers (`# 12 "file.h"`) carry no declarations.
                Some(word) if word.chars().all(|c| c.is_ascii_digit()) => {}
                Some("include") => warnings.push(format!(
                    "line {line}: #include not followed; import the included header too, or use a preprocessor"
                )),
                Some(other) => warnings.push(format!("line {line}: #{other} ignored")),
                None => {}
            }
            column += end - i;
            i = end;
            continue;
        }
        start_of_line = false;
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            let end = chars[i..]
                .iter()
                .position(|c| *c == '\n')
                .map_or(chars.len(), |n| i + n);
            comments.push(Comment {
                after: tokens.len(),
                line,
                text: chars[i + 2..end]
                    .iter()
                    .collect::<String>()
                    .trim()
                    .to_owned(),
                block: false,
            });
            column += end - i;
            i = end;
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            let (start_line, start_column) = (line, column);
            let mut j = i + 2;

            while j + 1 < chars.len() && !(chars[j] == '*' && chars[j + 1] == '/') {
                if chars[j] == '\n' {
                    line += 1;
                    column = 0;
                }
                j += 1;
                column += 1;
            }
            if j + 1 >= chars.len() {
                return Err(error(
                    start_line,
                    start_column,
                    "Unterminated comment".into(),
                ));
            }
            comments.push(Comment {
                after: tokens.len(),
                line: start_line,
                text: chars[i + 2..j].iter().collect::<String>().trim().to_owned(),
                block: true,
            });
            column += 2;
            i = j + 2;
            continue;
        }
        let (token_line, token_column) = (line, column);
        if c.is_ascii_alphabetic() || c == '_' {
            let mut j = i;

            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            let word: String = chars[i..j].iter().collect();
            column += j - i;
            i = j;
            tokens.push(Token {
                kind: Kind::Ident(word),
                line: token_line,
                column: token_column,
            });
            continue;
        }
        if c.is_ascii_digit() {
            let mut j = i;

            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            let word: String = chars[i..j].iter().collect();
            let value = number(&word)
                .ok_or_else(|| error(line, column, format!("Invalid number {word}")))?;
            column += j - i;
            i = j;
            tokens.push(Token {
                kind: Kind::Number(value),
                line: token_line,
                column: token_column,
            });
            continue;
        }
        if c == '\'' {
            let (value, length) = match (chars.get(i + 1), chars.get(i + 2), chars.get(i + 3)) {
                (Some('\\'), Some(escaped), Some('\'')) => (
                    match escaped {
                        'n' => 10,
                        't' => 9,
                        'r' => 13,
                        '0' => 0,
                        other => *other as i128,
                    },
                    4,
                ),
                (Some(ch), Some('\''), _) => (*ch as i128, 3),
                _ => return Err(error(line, column, "Invalid character literal".into())),
            };
            tokens.push(Token {
                kind: Kind::Number(value),
                line: token_line,
                column: token_column,
            });
            i += length;
            column += length;
            continue;
        }
        let rest: String = chars[i..(i + 3).min(chars.len())].iter().collect();
        let Some(punct) = PUNCTS.iter().find(|p| rest.starts_with(**p)) else {
            return Err(error(line, column, format!("Unexpected character “{c}”")));
        };
        tokens.push(Token {
            kind: Kind::Punct(punct),
            line: token_line,
            column: token_column,
        });
        i += punct.len();
        column += punct.len();
    }
    Ok((tokens, comments))
}

fn number(word: &str) -> Option<i128> {
    let word = word.trim_end_matches(['u', 'U', 'l', 'L']);
    if let Some(hex) = word.strip_prefix("0x").or_else(|| word.strip_prefix("0X")) {
        i128::from_str_radix(hex, 16).ok()
    } else if let Some(binary) = word.strip_prefix("0b").or_else(|| word.strip_prefix("0B")) {
        i128::from_str_radix(binary, 2).ok()
    } else if word.len() > 1 && word.starts_with('0') {
        i128::from_str_radix(&word[1..], 8).ok()
    } else {
        word.parse().ok()
    }
}

// Evaluates a `#define` value that is a number or a known constant.
// The value may be parenthesized or negated.
fn simple_number(value: &str, constants: &HashMap<String, i64>) -> Option<i64> {
    let value = value.trim();
    let value = value
        .strip_prefix('(')
        .and_then(|v| v.strip_suffix(')'))
        .unwrap_or(value)
        .trim();
    if let Some(rest) = value.strip_prefix('-') {
        return simple_number(rest, constants).map(|v| -v);
    }
    constants
        .get(value)
        .copied()
        .or_else(|| number(value).and_then(|v| i64::try_from(v).ok()))
}

// Recursive-descent parser over the tokens of a C text.
struct Parser<'a> {
    tokens: Vec<Token>,
    comments: Vec<Comment>,
    pos: usize,
    table: &'a TypeTable,
    layout: DataLayout,
    provenance: Provenance,
    // Every visible type name: existing types, then those this text defines. Borrowed
    // from the scope until the text defines a name.
    names: Cow<'a, HashMap<String, TypeId>>,
    defs: BTreeMap<TypeId, TypeDef>,
    // Tags referenced before or without their definition, opaque until defined.
    created: BTreeMap<String, TypeId>,
    next: u32,
    constants: Cow<'a, HashMap<String, i64>>,
    pack: Vec<Option<u64>>,
    warnings: Vec<String>,
    anonymous: usize,
    // Type defined last, which receives the comment above its declaration.
    last: Option<TypeId>,
}

type PResult<T> = std::result::Result<T, ParseError>;

impl<'a> Parser<'a> {
    fn new(text: &str, scope: &'a Scope<'a>, provenance: Provenance) -> PResult<Self> {
        let mut constants = Cow::Borrowed(&scope.constants);
        let mut warnings = Vec::new();
        let (tokens, comments) = lex(text, &mut constants, &mut warnings)?;
        Ok(Self {
            tokens,
            comments,
            pos: 0,
            table: scope.table,
            layout: scope.layout,
            provenance,
            names: Cow::Borrowed(&scope.names),
            defs: BTreeMap::new(),
            created: BTreeMap::new(),
            next: scope.next.0,
            constants,
            pack: Vec::new(),
            warnings,
            anonymous: 0,
            last: None,
        })
    }

    fn finish(mut self) -> Parsed {
        for (tag, id) in std::mem::take(&mut self.created) {
            if !self.defs.contains_key(&id) {
                self.defs.insert(
                    id,
                    TypeDef {
                        name: tag.clone(),
                        kind: TypeKind::Opaque { size: None },
                        comment: String::new(),
                        provenance: self.provenance.clone(),
                    },
                );
                self.warnings.push(format!(
                    "{tag} is used but not defined; it is declared opaque"
                ));
            }
        }
        Parsed {
            types: self.defs.into_iter().collect(),
            warnings: self.warnings,
        }
    }

    //
    // MARK: Tokens
    //
    fn peek(&self) -> Option<&Kind> {
        self.tokens.get(self.pos).map(|t| &t.kind)
    }

    fn at(&self, punct: &str) -> bool {
        matches!(self.peek(), Some(Kind::Punct(p)) if *p == punct)
    }

    fn at_word(&self, word: &str) -> bool {
        matches!(self.peek(), Some(Kind::Ident(w)) if w == word)
    }

    fn eat(&mut self, punct: &str) -> bool {
        let found = self.at(punct);
        if found {
            self.pos += 1;
        }
        found
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let found = self.at_word(word);
        if found {
            self.pos += 1;
        }
        found
    }

    fn error<T>(&self, message: impl Into<String>) -> PResult<T> {
        let token = self.tokens.get(self.pos).or_else(|| self.tokens.last());
        Err(ParseError {
            line: token.map_or(1, |t| t.line),
            column: token.map_or(1, |t| t.column),
            message: message.into(),
        })
    }

    fn expect(&mut self, punct: &str) -> PResult<()> {
        if self.eat(punct) {
            Ok(())
        } else {
            let found = self
                .tokens
                .get(self.pos)
                .map_or("the end".to_owned(), |t| format!("“{}”", t.text()));
            self.error(format!("Expected “{punct}”, found {found}"))
        }
    }

    fn ident(&mut self) -> Option<String> {
        match self.peek() {
            Some(Kind::Ident(word)) => {
                let word = word.clone();
                self.pos += 1;
                Some(word)
            }
            _ => None,
        }
    }

    // Skips attributes, `__declspec(…)`, storage classes, qualifiers and calling
    // conventions. Returns true if an attribute said `packed`.
    fn attributes(&mut self) -> bool {
        let mut packed = false;

        loop {
            match self.peek() {
                Some(Kind::Ident(word))
                    if matches!(
                        word.as_str(),
                        "__attribute__" | "__attribute" | "__declspec" | "__asm__" | "__asm"
                    ) =>
                {
                    self.pos += 1;
                    let start = self.pos;
                    if self.eat("(") {
                        let mut depth = 1;

                        while depth > 0 && self.pos < self.tokens.len() {
                            match &self.tokens[self.pos].kind {
                                Kind::Punct("(") => depth += 1,
                                Kind::Punct(")") => depth -= 1,
                                Kind::Ident(w) if w == "packed" || w == "__packed__" => {
                                    packed = true
                                }
                                _ => {}
                            }
                            self.pos += 1;
                        }
                    }
                    let _ = start;
                }
                Some(Kind::Ident(word))
                    if matches!(
                        word.as_str(),
                        "const"
                            | "volatile"
                            | "restrict"
                            | "__restrict"
                            | "__restrict__"
                            | "__const"
                            | "__extension__"
                            | "__inline"
                            | "inline"
                            | "static"
                            | "extern"
                            | "register"
                            | "__cdecl"
                            | "__stdcall"
                            | "__fastcall"
                            | "__thiscall"
                            | "__vectorcall"
                            | "_cdecl"
                            | "WINAPI"
                            | "__ptr64"
                            | "__unaligned"
                            | "__far"
                            | "__near"
                    ) =>
                {
                    self.pos += 1
                }
                _ => return packed,
            }
        }
    }

    //
    // MARK: Declarations
    //
    fn unit(&mut self) -> PResult<()> {
        while self.pos < self.tokens.len() {
            if let Some(Kind::Pack(change)) = self.peek().cloned() {
                self.pos += 1;

                match change {
                    Some(value) => self.pack.push(value),
                    None => {
                        self.pack.pop();
                    }
                }
                continue;
            }
            if self.eat(";") {
                continue;
            }
            self.declaration()?;
        }
        Ok(())
    }

    fn declaration(&mut self) -> PResult<()> {
        let comment = self.leading_comment();
        self.last = None;
        let result = self.declaration_body();

        // `// text` lines directly above a definition become its comment.
        if result.is_ok()
            && let Some(id) = self.last
            && let Some(def) = self.defs.get_mut(&id)
        {
            def.comment = comment;
        }
        result
    }

    // Returns the comment lines directly above the next token, excluding a comment that
    // trails the previous token.
    fn leading_comment(&self) -> String {
        let previous = self.pos.checked_sub(1).map(|i| self.tokens[i].line);
        let mut lines: Vec<&Comment> = self
            .comments
            .iter()
            .filter(|c| c.after == self.pos && Some(c.line) != previous)
            .collect();
        // Only the block touching the declaration counts. A blank line ends it.
        let mut next = self.tokens.get(self.pos).map(|t| t.line);
        let mut kept = Vec::new();

        while let Some(comment) = lines.pop() {
            let height = comment.text.lines().count().max(1);
            if next.is_some_and(|line| comment.line + height < line) {
                break;
            }
            next = Some(comment.line);
            kept.push(comment.text.as_str());
        }
        kept.reverse();
        kept.join("\n")
    }

    fn declaration_body(&mut self) -> PResult<()> {
        let typedef = self.eat_word("typedef");
        self.attributes();
        let base = self.specifiers(None)?;

        // A bare `struct X;` or `struct X {…};` declares no name.
        if self.eat(";") {
            return Ok(());
        }
        loop {
            let (name, ty) = self.declarator(base.clone())?;
            self.attributes();
            if name.is_empty() {
                return self.error("Expected a name");
            }
            if typedef {
                self.typedef(name, ty)?;
            } else if let TypeExpr::Function(signature) = ty {
                // A prototype is kept as a signature named after the function.
                self.define(name, TypeKind::Function(*signature), String::new())?;
            } else {
                self.warnings
                    .push(format!("variable {name} is not a type and was skipped"));
            }
            if self.eat("=") {
                return self.error("Initializers are not supported");
            }
            if !self.eat(",") {
                break;
            }
        }
        self.expect(";")
    }

    fn typedef(&mut self, name: String, ty: TypeExpr) -> PResult<()> {
        // `typedef struct X X;` names the record itself, so it adds no second type.
        if let TypeExpr::Named(id) = &ty
            && self.name_of(*id).as_deref() == Some(name.as_str())
        {
            return Ok(());
        }

        // In `typedef struct {…} X;` the anonymous record takes the name.
        if let TypeExpr::Named(id) = &ty
            && let Some(def) = self.defs.get(id)
            && def.name.starts_with("__anon_")
        {
            let mut def = self.defs.remove(id).unwrap();
            self.names.to_mut().remove(&def.name);
            def.name = name.clone();
            self.names.to_mut().insert(name, *id);
            self.defs.insert(*id, def);
            self.last = Some(*id);
            return Ok(());
        }
        match ty {
            TypeExpr::Function(signature) => {
                self.define(name, TypeKind::Function(*signature), String::new())
            }
            other => self.define(name, TypeKind::Typedef(other), String::new()),
        }
    }

    fn name_of(&self, id: TypeId) -> Option<String> {
        self.defs
            .get(&id)
            .or_else(|| self.table.get(id))
            .map(|d| d.name.clone())
            .or_else(|| {
                self.created
                    .iter()
                    .find(|(_, other)| **other == id)
                    .map(|(name, _)| name.clone())
            })
    }

    // Returns the existing identity for `name`, or allocates a new one.
    fn id_for(&mut self, name: &str) -> TypeId {
        if let Some(id) = self.names.get(name) {
            return *id;
        }
        let id = TypeId(self.next);
        self.next += 1;
        self.names.to_mut().insert(name.to_owned(), id);
        id
    }

    fn define(&mut self, name: String, kind: TypeKind, comment: String) -> PResult<()> {
        let id = self.id_for(&name);
        self.created.remove(&name);
        let provenance = self
            .table
            .get(id)
            .map_or(self.provenance.clone(), |old| old.provenance.clone());
        if self.defs.contains_key(&id) && !matches!(self.defs[&id].kind, TypeKind::Opaque { .. }) {
            return self.error(format!("{name} is defined twice"));
        }
        self.last = Some(id);
        self.defs.insert(
            id,
            TypeDef {
                name,
                kind,
                comment,
                provenance,
            },
        );
        Ok(())
    }

    // Resolves a reference to tag `name` (`struct name`), which stays opaque until defined.
    fn tag(&mut self, name: &str) -> TypeId {
        if let Some(id) = self.names.get(name) {
            return *id;
        }
        let id = self.id_for(name);
        self.created.insert(name.to_owned(), id);
        id
    }

    // Parses declaration specifiers into the base type of a declaration.
    fn specifiers(&mut self, parent: Option<&str>) -> PResult<TypeExpr> {
        self.attributes();
        let mut signed = None;
        let mut short = false;
        let mut longs = 0;
        let mut base: Option<&str> = None;
        let mut seen = false;

        loop {
            self.attributes();
            let Some(Kind::Ident(word)) = self.peek().cloned() else {
                break;
            };

            match word.as_str() {
                "struct" | "union" | "enum" => {
                    self.pos += 1;
                    return self.record(&word, parent);
                }
                "signed" | "__signed__" => signed = Some(true),
                "unsigned" => signed = Some(false),
                "short" => short = true,
                "long" => longs += 1,
                "int" | "char" | "void" | "float" | "double" | "_Bool" | "bool" => {
                    base = Some(match word.as_str() {
                        "int" => "int",
                        "char" => "char",
                        "void" => "void",
                        "float" => "float",
                        "double" => "double",
                        _ => "bool",
                    })
                }
                _ if seen || signed.is_some() || short || longs > 0 || base.is_some() => break,
                _ => {
                    self.pos += 1;
                    return self.named(&word);
                }
            }
            seen = true;
            self.pos += 1;
        }
        if !seen {
            return self.error("Expected a type");
        }
        let width: u8 = match (base, short, longs) {
            (Some("char"), ..) => 1,
            (_, true, _) => 2,
            (Some("double"), _, _) => {
                return Ok(TypeExpr::Scalar(Scalar::Float(8)));
            }
            (_, _, 0) => 4,
            (_, _, 1) => self.layout.pointer_bytes.max(4),
            _ => 8,
        };
        Ok(match base {
            Some("void") => TypeExpr::Void,
            Some("bool") => TypeExpr::Bool,
            Some("float") => TypeExpr::Scalar(Scalar::Float(4)),
            Some("char") => match signed {
                None => TypeExpr::Char,
                Some(true) => TypeExpr::Scalar(Scalar::Signed(1)),
                Some(false) => TypeExpr::Scalar(Scalar::Unsigned(1)),
            },
            _ => TypeExpr::Scalar(if signed == Some(false) {
                Scalar::Unsigned(width)
            } else {
                Scalar::Signed(width)
            }),
        })
    }

    // Resolves a single-word type name: a user type, a Kirin short name, or a stdint or
    // Windows name.
    fn named(&mut self, word: &str) -> PResult<TypeExpr> {
        if let Some(id) = self.names.get(word) {
            return Ok(TypeExpr::Named(*id));
        }
        let pointer = self.layout.pointer_bytes;
        let scalar = |s| Ok(TypeExpr::Scalar(s));

        match word {
            "u8" | "uint8_t" | "byte" | "BYTE" | "UCHAR" | "undefined1" | "undefined" | "uchar" => {
                scalar(Scalar::Unsigned(1))
            }
            "u16" | "uint16_t" | "word" | "WORD" | "USHORT" | "undefined2" | "ushort" => {
                scalar(Scalar::Unsigned(2))
            }
            "u32" | "uint32_t" | "dword" | "DWORD" | "UINT" | "ULONG" | "undefined4" | "uint" => {
                scalar(Scalar::Unsigned(4))
            }
            "u64" | "uint64_t" | "qword" | "QWORD" | "ULONGLONG" | "undefined8" | "ulong" => {
                scalar(Scalar::Unsigned(8))
            }
            "i8" | "int8_t" | "CHAR" => scalar(Scalar::Signed(1)),
            "i16" | "int16_t" | "SHORT" => scalar(Scalar::Signed(2)),
            "i32" | "int32_t" | "INT" | "LONG" | "BOOL" => scalar(Scalar::Signed(4)),
            "i64" | "int64_t" | "LONGLONG" => scalar(Scalar::Signed(8)),
            "f32" => scalar(Scalar::Float(4)),
            "f64" => scalar(Scalar::Float(8)),
            "size_t" | "uintptr_t" | "SIZE_T" | "ULONG_PTR" | "DWORD_PTR" => {
                scalar(Scalar::Unsigned(pointer))
            }
            "ssize_t" | "intptr_t" | "ptrdiff_t" | "LONG_PTR" | "off_t" => {
                scalar(Scalar::Signed(pointer))
            }
            "ptr" | "pointer" | "PVOID" | "LPVOID" => {
                Ok(TypeExpr::Pointer(Box::new(TypeExpr::Void)))
            }
            "wchar_t" | "WCHAR" | "char16_t" => scalar(Scalar::Unsigned(2)),
            "float4" => scalar(Scalar::Float(4)),
            "float8" => scalar(Scalar::Float(8)),
            _ => {
                self.pos -= 1;
                self.error(format!("Unknown type {word}"))
            }
        }
    }

    // Parses the rest of a `struct`, `union` or `enum` specifier: a reference or a definition.
    fn record(&mut self, keyword: &str, parent: Option<&str>) -> PResult<TypeExpr> {
        let mut packed = self.attributes();
        let tag = self.ident();
        packed |= self.attributes();
        if keyword == "enum" {
            return self.enumeration(tag);
        }
        if !self.at("{") {
            let Some(tag) = tag else {
                return self.error(format!("Expected a {keyword} name or body"));
            };
            return Ok(TypeExpr::Named(self.tag(&tag)));
        }
        let comment_start = self.pos;
        self.expect("{")?;

        // `// 0x48 bytes` on the opening line states the size.
        let open_line = self.tokens[comment_start].line;
        let stated_size = self
            .comments
            .iter()
            .find(|c| c.after == comment_start + 1 && c.line == open_line && !c.block)
            .and_then(|c| {
                let text = c.text.trim();
                let number = text.strip_suffix("bytes")?.trim();
                number_text(number)
            });
        let name = match tag {
            Some(tag) => tag,
            None => {
                self.anonymous += 1;

                match parent {
                    Some(parent) => format!("__anon_{parent}_{}", self.anonymous),
                    None => format!("__anon_{}", self.anonymous),
                }
            }
        };
        let id = self.id_for(&name);
        let union = keyword == "union";
        let mut fields: Vec<Field> = Vec::new();
        let mut explicit = Vec::new();
        let mut gaps_end = 0u64;

        while !self.eat("}") {
            if self.pos >= self.tokens.len() {
                return self.error(format!("Unterminated {keyword} {name}"));
            }
            if self.eat(";") {
                continue;
            }
            let member_start = self.pos;

            // `/* 0x10 */` right before a member states its offset.
            let offset = self
                .comments
                .iter()
                .find(|c| c.after == member_start && c.block)
                .and_then(|c| number_text(&c.text));
            let base = self.specifiers(Some(&name))?;
            if self.eat(";") {
                // An anonymous nested record becomes a member with a generated name.
                if let TypeExpr::Named(nested) = &base {
                    self.anonymous += 1;
                    fields.push(Field {
                        offset: 0,
                        name: format!("_anon_{}", self.anonymous),
                        ty: TypeExpr::Named(*nested),
                        comment: String::new(),
                        bits: None,
                    });
                    explicit.push(offset);
                }
                continue;
            }
            loop {
                let (field_name, ty) = self.declarator(base.clone())?;
                if field_name.is_empty() && !self.at(":") {
                    return self.error("Expected a member name");
                }
                let bits = if self.eat(":") {
                    let width = self.constant()?;
                    if !(0..=64).contains(&width) {
                        return self.error("Bit field width must be 0 to 64");
                    }
                    Some(Bits {
                        start: 0,
                        width: width as u8,
                    })
                } else {
                    None
                };
                self.attributes();
                let end_line = self.tokens[self.pos.saturating_sub(1)].line;
                let gap = field_name.starts_with("_gap_")
                    && matches!(&ty, TypeExpr::Array(element, _)
                        if matches!(**element, TypeExpr::Scalar(Scalar::Unsigned(1)) | TypeExpr::Char));
                if gap {
                    if let (Some(offset), Ok(size)) = (offset, self.size(&ty)) {
                        gaps_end = gaps_end.max(offset + size);
                    }
                } else if !field_name.is_empty() {
                    fields.push(Field {
                        offset: 0,
                        name: field_name,
                        ty,
                        comment: String::new(),
                        bits,
                    });
                    explicit.push(offset);
                }
                let more = self.eat(",");
                if !more {
                    self.expect(";")?;

                    // `// text` on the last line of the member becomes its comment.
                    if let Some(field) = fields.last_mut()
                        && let Some(comment) = self
                            .comments
                            .iter()
                            .find(|c| c.after == self.pos && c.line == end_line && !c.block)
                    {
                        field.comment = comment.text.clone();
                    }
                    break;
                }
            }
        }
        packed |= self.attributes();

        // Stated offsets win. Members without one follow C placement rules.
        let max_align = if packed {
            Some(1)
        } else {
            self.pack.last().copied().flatten()
        };
        let table = self.table_so_far();
        let natural = {
            let mut placed = fields.clone();
            pack_capped(&table, &mut placed, union, self.layout, max_align)
        };
        let mut size = natural.0;
        if explicit.iter().any(Option::is_some) {
            let mut end = 0u64;
            let mut unit: Option<(u64, u8, u64)> = None;

            for (field, stated) in fields.iter_mut().zip(&explicit) {
                let field_size = table.size_of(&field.ty, self.layout).unwrap_or(1);

                match stated {
                    Some(offset) => field.offset = *offset,
                    None if union => field.offset = 0,
                    None => {
                        let align = capped(table.align_of(&field.ty, self.layout), max_align);
                        field.offset = end.div_ceil(align) * align;
                    }
                }
                if let Some(bits) = &mut field.bits {
                    match &mut unit {
                        Some((offset, next, _)) if *offset == field.offset => {
                            bits.start = *next;
                            *next += bits.width;
                        }
                        _ => {
                            bits.start = 0;
                            unit = Some((field.offset, bits.width, field_size));
                        }
                    }
                } else {
                    unit = None;
                }
                end = end.max(field.offset + field_size);
            }
            size = end.max(gaps_end);
            table.storage_order(&mut fields, self.layout);
        } else {
            fields = natural.1;
        }

        // A stated size keeps tail space but never cuts a field off, so adding a member
        // in C grows the record.
        let end = fields
            .iter()
            .map(|f| f.offset + table.size_of(&f.ty, self.layout).unwrap_or(1))
            .max()
            .unwrap_or(0);
        let size = stated_size.map_or(size, |stated| stated.max(end)).max(1);
        let kind = if union {
            TypeKind::Union { size, fields }
        } else {
            TypeKind::Struct { size, fields }
        };
        self.created.remove(&name);
        let provenance = self
            .table
            .get(id)
            .map_or(self.provenance.clone(), |old| old.provenance.clone());
        if self
            .defs
            .get(&id)
            .is_some_and(|d| !matches!(d.kind, TypeKind::Opaque { .. }))
        {
            return self.error(format!("{name} is defined twice"));
        }
        self.last = Some(id);
        self.defs.insert(
            id,
            TypeDef {
                name,
                kind,
                comment: String::new(),
                provenance,
            },
        );
        Ok(TypeExpr::Named(id))
    }

    fn enumeration(&mut self, tag: Option<String>) -> PResult<TypeExpr> {
        let mut size = 4u8;
        let mut signed = true;
        if self.eat(":") {
            match self.specifiers(None)? {
                TypeExpr::Scalar(Scalar::Unsigned(width)) => {
                    size = width;
                    signed = false
                }
                TypeExpr::Scalar(Scalar::Signed(width)) => size = width,
                TypeExpr::Char | TypeExpr::Bool => size = 1,
                _ => return self.error("An enumeration's type must be an integer"),
            }
        }
        if !self.at("{") {
            let Some(tag) = tag else {
                return self.error("Expected an enum name or body");
            };
            return Ok(TypeExpr::Named(self.tag(&tag)));
        }
        self.expect("{")?;
        let mut members = Vec::new();
        let mut value = 0i64;

        while !self.eat("}") {
            let Some(name) = self.ident() else {
                return self.error("Expected an enumerator");
            };
            if self.eat("=") {
                value = self.constant()?;
            }
            self.constants.to_mut().insert(name.clone(), value);
            members.push(EnumMember {
                name,
                value,
                comment: String::new(),
            });
            value = value.wrapping_add(1);
            if !self.eat(",") {
                self.expect("}")?;
                break;
            }
            if let Some(member) = members.last_mut()
                && let Some(comment) = self
                    .comments
                    .iter()
                    .find(|c| c.after == self.pos && !c.block)
            {
                member.comment = comment.text.clone();
            }
        }

        // A negative value forces a signed enum. Without an explicit type, values above
        // `i32::MAX` make it unsigned, and values above `u32::MAX` widen it to 8 bytes.
        if members.iter().any(|m| m.value < 0) {
            signed = true;
        } else if size == 4 && members.iter().any(|m| m.value > i64::from(i32::MAX)) {
            signed = false;
            if members.iter().any(|m| m.value > i64::from(u32::MAX)) {
                size = 8;
            }
        }
        let name = tag.unwrap_or_else(|| {
            self.anonymous += 1;
            format!("__anon_{}", self.anonymous)
        });
        let id = self.id_for(&name);
        self.created.remove(&name);
        let provenance = self
            .table
            .get(id)
            .map_or(self.provenance.clone(), |old| old.provenance.clone());
        self.last = Some(id);
        self.defs.insert(
            id,
            TypeDef {
                name,
                kind: TypeKind::Enum {
                    size,
                    signed,
                    flags: self
                        .table
                        .get(id)
                        .is_some_and(|d| matches!(d.kind, TypeKind::Enum { flags: true, .. })),
                    members,
                },
                comment: String::new(),
                provenance,
            },
        );
        Ok(TypeExpr::Named(id))
    }

    // Returns the table with the definitions parsed so far, for computing sizes.
    fn table_so_far(&self) -> TypeTable {
        let mut table = self.table.clone();

        for (id, def) in &self.defs {
            table.insert(*id, def.clone());
        }
        table
    }

    fn size(&self, ty: &TypeExpr) -> std::result::Result<u64, String> {
        self.table_so_far().size_of(ty, self.layout)
    }

    // Parses a declarator over `base`. Returns its name, empty when abstract, and its type.
    fn declarator(&mut self, base: TypeExpr) -> PResult<(String, TypeExpr)> {
        // Leading pointers bind to the base before suffixes and inner declarators apply.
        let mut pointers = 0;

        loop {
            self.attributes();
            if self.eat("*") {
                pointers += 1;
            } else {
                break;
            }
        }

        // A parenthesized inner declarator such as `(*name)`, not a parameter list.
        let inner = if self.at("(")
            && matches!(
                self.tokens.get(self.pos + 1).map(|t| &t.kind),
                Some(Kind::Punct("*")) | Some(Kind::Punct("(")) | Some(Kind::Ident(_))
            )
            && !self.parameter_list_ahead()
        {
            self.pos += 1;
            let start = self.pos;
            let mut depth = 1;

            while depth > 0 && self.pos < self.tokens.len() {
                match self.tokens[self.pos].kind {
                    Kind::Punct("(") => depth += 1,
                    Kind::Punct(")") => depth -= 1,
                    _ => {}
                }
                self.pos += 1;
            }
            Some((start, self.pos - 1))
        } else {
            None
        };
        let name = if inner.is_none() {
            self.attributes();
            self.ident().unwrap_or_default()
        } else {
            String::new()
        };

        // Suffixes bind tighter than the pointers that precede them.
        let mut suffixes = Vec::new();

        loop {
            if self.eat("[") {
                let count = if self.at("]") { 0 } else { self.constant()? };
                if !(0..=i64::from(u32::MAX)).contains(&count) {
                    return self.error("Array length out of range");
                }
                self.expect("]")?;
                suffixes.push(Suffix::Array(count as u32));
            } else if self.at("(") {
                self.pos += 1;
                suffixes.push(Suffix::Function(self.parameters()?));
            } else {
                break;
            }
        }
        let mut ty = base;

        for _ in 0..pointers {
            ty = TypeExpr::Pointer(Box::new(ty));
        }
        for suffix in suffixes.into_iter().rev() {
            ty = match suffix {
                Suffix::Array(count) => TypeExpr::Array(Box::new(ty), count),
                Suffix::Function(signature) => TypeExpr::Function(Box::new(Signature {
                    ret: ty,
                    ..signature
                })),
            };
        }
        let Some((start, end)) = inner else {
            return Ok((name, ty));
        };

        // The inner declarator wraps the type built so far.
        let resume = self.pos;
        let saved = std::mem::take(&mut self.tokens);
        self.tokens = saved[start..end].to_vec();
        self.pos = 0;
        let result = self.declarator(ty);
        let leftover = self.pos < self.tokens.len();
        self.tokens = saved;
        self.pos = resume;
        let (name, ty) = result?;
        if leftover {
            return self.error("Unexpected text inside a declarator");
        }
        Ok((name, ty))
    }

    // Returns true if the `(` at the cursor opens a parameter list rather than a
    // declarator, because a type name, `void` or `)` follows.
    fn parameter_list_ahead(&self) -> bool {
        match self.tokens.get(self.pos + 1).map(|t| &t.kind) {
            Some(Kind::Punct(")")) => true,
            Some(Kind::Ident(word)) => {
                matches!(
                    word.as_str(),
                    "void"
                        | "char"
                        | "int"
                        | "short"
                        | "long"
                        | "unsigned"
                        | "signed"
                        | "float"
                        | "double"
                        | "struct"
                        | "union"
                        | "enum"
                        | "const"
                        | "volatile"
                        | "bool"
                        | "_Bool"
                ) || self.names.contains_key(word)
                    || matches!(
                        word.as_str(),
                        "u8" | "u16"
                            | "u32"
                            | "u64"
                            | "i8"
                            | "i16"
                            | "i32"
                            | "i64"
                            | "size_t"
                            | "uint8_t"
                            | "uint16_t"
                            | "uint32_t"
                            | "uint64_t"
                            | "int8_t"
                            | "int16_t"
                            | "int32_t"
                            | "int64_t"
                    )
            }
            _ => false,
        }
    }

    // Parses the parameters after `(` up to and including `)`.
    fn parameters(&mut self) -> PResult<Signature> {
        let mut params = Vec::new();
        let mut variadic = false;
        if self.eat(")") {
            return Ok(Signature {
                ret: TypeExpr::Void,
                params,
                variadic,
            });
        }
        if self.at_word("void")
            && matches!(
                self.tokens.get(self.pos + 1).map(|t| &t.kind),
                Some(Kind::Punct(")"))
            )
        {
            self.pos += 2;
            return Ok(Signature {
                ret: TypeExpr::Void,
                params,
                variadic,
            });
        }
        loop {
            if self.eat("...") {
                variadic = true;
                self.expect(")")?;
                break;
            }
            let base = self.specifiers(None)?;
            let (name, ty) = self.declarator(base)?;

            // Array and function parameters decay to pointers.
            let ty = match ty {
                TypeExpr::Array(element, _) => TypeExpr::Pointer(element),
                function @ TypeExpr::Function(_) => TypeExpr::Pointer(Box::new(function)),
                other => other,
            };
            params.push(Param { name, ty });
            if self.eat(")") {
                break;
            }
            self.expect(",")?;
        }
        Ok(Signature {
            ret: TypeExpr::Void,
            params,
            variadic,
        })
    }

    //
    // MARK: Constant expressions
    //
    fn constant(&mut self) -> PResult<i64> {
        self.binary(0)
    }

    fn binary(&mut self, level: usize) -> PResult<i64> {
        const LEVELS: &[&[&str]] = &[
            &["|"],
            &["^"],
            &["&"],
            &["<<", ">>"],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut value = self.binary(level + 1)?;

        loop {
            let Some(Kind::Punct(op)) = self.peek().cloned() else {
                return Ok(value);
            };
            if !LEVELS[level].contains(&op) {
                return Ok(value);
            }
            self.pos += 1;
            let right = self.binary(level + 1)?;
            value = match op {
                "|" => value | right,
                "^" => value ^ right,
                "&" => value & right,
                "<<" => value.wrapping_shl(right as u32),
                ">>" => value.wrapping_shr(right as u32),
                "+" => value.wrapping_add(right),
                "-" => value.wrapping_sub(right),
                "*" => value.wrapping_mul(right),
                "/" if right != 0 => value / right,
                "%" if right != 0 => value % right,
                _ => return self.error("Division by zero"),
            };
        }
    }

    fn unary(&mut self) -> PResult<i64> {
        if self.eat("-") {
            return Ok(self.unary()?.wrapping_neg());
        }
        if self.eat("+") {
            return self.unary();
        }
        if self.eat("~") {
            return Ok(!self.unary()?);
        }
        if self.eat("(") {
            let value = self.constant()?;
            self.expect(")")?;
            return Ok(value);
        }
        match self.peek().cloned() {
            Some(Kind::Number(value)) => {
                self.pos += 1;
                Ok(value as i64)
            }
            Some(Kind::Ident(name)) if name == "sizeof" => {
                self.pos += 1;
                self.expect("(")?;
                let base = self.specifiers(None)?;
                let (_, ty) = self.declarator(base)?;
                self.expect(")")?;

                match self.size(&ty) {
                    Ok(size) => Ok(size as i64),
                    Err(message) => self.error(message),
                }
            }
            Some(Kind::Ident(name)) => match self.constants.get(&name) {
                Some(value) => {
                    self.pos += 1;
                    Ok(*value)
                }
                None => self.error(format!("Unknown constant {name}")),
            },
            _ => self.error("Expected a number"),
        }
    }
}

enum Suffix {
    Array(u32),
    Function(Signature),
}

fn number_text(text: &str) -> Option<u64> {
    number(text.trim()).and_then(|v| u64::try_from(v).ok())
}

fn capped(align: u64, max: Option<u64>) -> u64 {
    max.map_or(align, |max| align.min(max.max(1)))
}

// Places fields by C rules with alignment capped by packing. Returns the size and fields.
fn pack_capped(
    table: &TypeTable,
    fields: &mut [Field],
    union: bool,
    layout: DataLayout,
    max_align: Option<u64>,
) -> (u64, Vec<Field>) {
    let size = match max_align {
        None => table.pack(fields, union, layout),
        Some(max) => {
            // `TypeTable::pack` has no alignment cap, so packed records are placed here.
            let mut end = 0u64;
            let mut align_all = 1u64;
            let mut unit: Option<(u64, TypeExpr, u8, u64)> = None;

            for field in fields.iter_mut() {
                let size = table.size_of(&field.ty, layout).unwrap_or(1);
                let align = capped(table.align_of(&field.ty, layout), Some(max));
                align_all = align_all.max(align);
                if union {
                    field.offset = 0;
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
                    field.offset = end.div_ceil(align) * align;
                    bits.start = 0;
                    unit = Some((field.offset, field.ty.clone(), bits.width, size));
                    end = field.offset + size;
                    continue;
                }
                unit = None;
                field.offset = end.div_ceil(align) * align;
                end = field.offset + size;
            }
            table.storage_order(fields, layout);
            end.max(1).div_ceil(align_all) * align_all
        }
    };
    (size, fields.to_vec())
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
        // A tag the previous declaration referred to stays unknown to the next one.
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

    /// A 30-type header with forward declarations and function pointers imports and
    /// round-trips through Kirin C, and editing one type in C updates only that type.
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

        // Every record is valid and sized as a C compiler would.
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

        // Packed `wire` is hand-placed by C rules of its own and stays put.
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

        // What the editor prints comes back unchanged.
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

        // Type columns accept Kirin, stdint and C spellings.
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
        // As Kuna prints recovered records.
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
