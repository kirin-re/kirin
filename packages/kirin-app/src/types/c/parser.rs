//! Recursive-descent parser from C tokens to type definitions.
//!
//! The lexer supplies tokens and comments. This module also evaluates the constant
//! expressions of array lengths, bit field widths, and enum values.

use super::lexer::{Comment, Kind, Token, lex, number};
use super::{ParseError, Parsed, Scope};
use crate::types::problems::size_error_text;
use kirin_core::{
    data::{DataLayout, Scalar},
    types::*,
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
};

//
// MARK: Parser
//
pub(super) struct Parser<'a> {
    tokens: Vec<Token>,
    comments: Vec<Comment>,
    pos: usize,
    table: &'a TypeTable,
    layout: DataLayout,
    provenance: Provenance,
    // Type names that the text can use. These are the names of the scope plus any names that the
    // text defines. The map is borrowed from the scope until the first new name copies it.
    names: Cow<'a, HashMap<String, TypeId>>,
    defs: BTreeMap<TypeId, TypeDef>,
    // Tags used without a definition so far. A tag that no definition follows becomes an opaque
    // type in `finish`.
    created: BTreeMap<String, TypeId>,
    next: u32,
    constants: Cow<'a, HashMap<String, i64>>,
    pack: Vec<Option<u64>>,
    warnings: Vec<String>,
    anonymous: usize,
    // Type defined by the last declaration. It gets the leading comment of that declaration.
    last: Option<TypeId>,
}

type PResult<T> = std::result::Result<T, ParseError>;

impl<'a> Parser<'a> {
    pub(super) fn new(text: &str, scope: &'a Scope<'a>, provenance: Provenance) -> PResult<Self> {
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

    /// Parses the whole text as a single declaration, which may be abstract.
    ///
    /// # Errors
    ///
    /// Returns a message if tokens follow the declaration or the declaration uses an unknown type.
    pub(super) fn single_declaration(&mut self) -> Result<(String, TypeExpr), String> {
        let base = self.specifiers(None).map_err(|e| e.message)?;
        let (name, ty) = self.declarator(base).map_err(|e| e.message)?;
        if let Some(token) = self.tokens.get(self.pos) {
            return Err(tr!("c-unexpected-token", token = token.text()));
        }
        if let Some((tag, _)) = self.created.iter().next() {
            return Err(tr!("c-unknown-type", name = tag.as_str()));
        }
        Ok((name, ty))
    }

    pub(super) fn finish(mut self) -> Parsed {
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
                self.warnings
                    .push(tr!("c-declared-opaque", name = tag.as_str()));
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
            match self.tokens.get(self.pos) {
                Some(token) => self.error(tr!(
                    "c-expected-punctuation",
                    expected = punct,
                    found = token.text()
                )),
                None => self.error(tr!("c-expected-punctuation-at-end", expected = punct)),
            }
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

    // Skips attributes, `__declspec(…)`, storage classes, qualifiers, and calling conventions.
    // Returns `true` if one of the attributes is `packed`.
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
    pub(super) fn unit(&mut self) -> PResult<()> {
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

    // Returns the comment lines directly above the next token. A comment after the previous token
    // is not included.
    fn leading_comment(&self) -> String {
        let previous = self.pos.checked_sub(1).map(|i| self.tokens[i].line);
        let mut lines: Vec<&Comment> = self
            .comments
            .iter()
            .filter(|c| c.after == self.pos && Some(c.line) != previous)
            .collect();
        // Only the block of lines next to the declaration counts. A blank line ends it.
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
                return self.error(tr!("c-expected-name"));
            }
            if typedef {
                self.typedef(name, ty)?;
            } else if let TypeExpr::Function(signature) = ty {
                // A prototype is kept as a signature named after the function.
                self.define(name, TypeKind::Function(*signature), String::new())?;
            } else {
                self.warnings
                    .push(tr!("c-variable-skipped", name = name.as_str()));
            }
            if self.eat("=") {
                return self.error(tr!("c-initializer"));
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

        // In `typedef struct {…} X;`, the anonymous record gets the name.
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
            return self.error(tr!("c-defined-twice", name = name.as_str()));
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

    // Resolves a reference to the tag `name` (`struct name`). The result is opaque until a
    // definition of the tag follows.
    fn tag(&mut self, name: &str) -> TypeId {
        if let Some(id) = self.names.get(name) {
            return *id;
        }
        let id = self.id_for(name);
        self.created.insert(name.to_owned(), id);
        id
    }

    // Returns the table with the definitions parsed so far. Sizes are computed from it.
    fn table_so_far(&self) -> TypeTable {
        let mut table = self.table.clone();

        for (id, def) in &self.defs {
            table.insert(*id, def.clone());
        }
        table
    }

    fn size(&self, ty: &TypeExpr) -> std::result::Result<u64, SizeError> {
        self.table_so_far().size_of(ty, self.layout)
    }

    //
    // MARK: Declarators
    //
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
            return self.error(tr!("c-expected-type"));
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

    // Resolves a single-word type name to a user type, a Kirin short name, or a stdint or Windows
    // name.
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
                self.error(tr!("c-unknown-type", name = word))
            }
        }
    }

    // Parses a declarator over `base`. Returns its name and its type. The name is empty for an
    // abstract declarator.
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

        // Parenthesized inner declarator such as `(*name)`, not a parameter list.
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
                    return self.error(tr!("c-array-length"));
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
            return self.error(tr!("c-unexpected-in-declarator"));
        }
        Ok((name, ty))
    }

    // Returns `true` if the `(` at the cursor starts a parameter list and not a declarator. This is
    // the case when a type name, `void`, or `)` follows.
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
    // MARK: Records
    //
    // Parses the rest of a `struct`, `union`, or `enum` specifier, which is either a reference or a
    // definition.
    fn record(&mut self, keyword: &str, parent: Option<&str>) -> PResult<TypeExpr> {
        let mut packed = self.attributes();
        let tag = self.ident();
        packed |= self.attributes();
        if keyword == "enum" {
            return self.enumeration(tag);
        }
        if !self.at("{") {
            let Some(tag) = tag else {
                return self.error(tr!("c-expected-record", keyword = keyword));
            };
            return Ok(TypeExpr::Named(self.tag(&tag)));
        }
        let comment_start = self.pos;
        self.expect("{")?;

        // The parser reads a `// 0x48 bytes` comment on the opening line as the size.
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
                return self.error(tr!(
                    "c-unterminated-record",
                    keyword = keyword,
                    name = name.as_str()
                ));
            }
            if self.eat(";") {
                continue;
            }
            let member_start = self.pos;

            // A `/* 0x10 */` comment right before a member is read as its offset.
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
                    return self.error(tr!("c-expected-member"));
                }
                let bits = if self.eat(":") {
                    let width = self.constant()?;
                    if !(0..=64).contains(&width) {
                        return self.error(tr!("c-bit-field-width"));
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

                    // A `// text` comment on the last line of a member is read as its comment.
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

        // Members with a stated offset keep it. The others are placed by C rules.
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

        // Tail space after a stated size is kept. The size never ends before a field does, so a
        // member added in C can grow the record.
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
            return self.error(tr!("c-defined-twice", name = name.as_str()));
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
                _ => return self.error(tr!("c-enum-type")),
            }
        }
        if !self.at("{") {
            let Some(tag) = tag else {
                return self.error(tr!("c-expected-enum"));
            };
            return Ok(TypeExpr::Named(self.tag(&tag)));
        }
        self.expect("{")?;
        let mut members = Vec::new();
        let mut value = 0i64;

        while !self.eat("}") {
            let Some(name) = self.ident() else {
                return self.error(tr!("c-expected-enumerator"));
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

        // The enum is signed if any value is negative. A 4-byte enum is unsigned when a value
        // is above `i32::MAX`, and 8 bytes wide when a value is above `u32::MAX`.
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
                _ => return self.error(tr!("c-division-by-zero")),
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
                    Err(error) => self.error(size_error_text(&error)),
                }
            }
            Some(Kind::Ident(name)) => match self.constants.get(&name) {
                Some(value) => {
                    self.pos += 1;
                    Ok(*value)
                }
                None => self.error(tr!("c-unknown-constant", name = name.as_str())),
            },
            _ => self.error(tr!("c-expected-number")),
        }
    }
}

//
// MARK: Record layout
//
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
