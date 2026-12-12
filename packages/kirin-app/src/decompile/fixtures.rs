//! Decompiler output fixtures for tests.
//!
//! The tests of this crate build their decompiler outputs with these functions.

use super::DecompilerOutput;

// Returns a token of `kind` for each whole-word occurrence of `word` in `code`. Each token
// has no variable or declaration.
pub(crate) fn word_tokens(
    code: &str,
    word: &str,
    kind: kirin_core::decompiler::TokenKind,
) -> Vec<kirin_core::decompiler::Token> {
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    code.match_indices(word)
        .filter(|(start, _)| {
            !part(code[..*start].chars().next_back())
                && !part(code[start + word.len()..].chars().next())
        })
        .map(|(start, _)| kirin_core::decompiler::Token {
            range: start..start + word.len(),
            kind,
            address: None,
            callee: None,
            variable: None,
            declaration: None,
            ty: None,
            field: None,
            global: None,
            split: None,
            union_edge: None,
            constant: None,
            call: None,
        })
        .collect()
}

// Parses the engine output in `json` and places it at address 0x1000 of `program`. The output
// is saved under `tests/fixtures/identifiers`.
pub(crate) fn fixture(json: &str, program: &kirin_core::program::Program) -> DecompilerOutput {
    let mut result: DecompilerOutput = serde_json::from_str(json).unwrap();
    result.function = program.location(0x1000);
    result.revision = program.revision;
    result
}

// Returns `result` with a token map lexed from its code. The code is a small C function.
//
// A parameter is bound to the argument row at its position, and any other name to the row with its
// name. A name that matches two rows is left unbound. The declaration of a local spans its type and
// name. A name after `->` or `.` is a field, and a name before `(` is a call.
pub(crate) fn c_tokens(mut result: DecompilerOutput) -> DecompilerOutput {
    use kirin_core::decompiler::{Declaration, Token, TokenKind};
    let code = result.code.clone();
    let mut lexed: Vec<(std::ops::Range<usize>, TokenKind)> = Vec::new();
    let mut at = 0;

    while at < code.len() {
        let rest = &code[at..];
        let c = rest.chars().next().unwrap();
        let (len, kind) = if c.is_whitespace() {
            at += c.len_utf8();
            continue;
        } else if rest.starts_with("/*") {
            (
                rest.find("*/").map_or(rest.len(), |end| end + 2),
                TokenKind::Comment,
            )
        } else if rest.starts_with("//") {
            (rest.find('\n').unwrap_or(rest.len()), TokenKind::Comment)
        } else if c == '"' || c == '\'' {
            (rest[1..].find(c).unwrap() + 2, TokenKind::Value)
        } else if c.is_alphanumeric() || c == '_' {
            let len = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let kind = if c.is_ascii_digit() {
                TokenKind::Value
            } else {
                TokenKind::Variable
            };
            (len, kind)
        } else if rest.starts_with("->") {
            (2, TokenKind::Op)
        } else {
            (c.len_utf8(), TokenKind::Syntax)
        };
        lexed.push((at..at + len, kind));
        at += len;
    }
    let text = |index: usize| &code[lexed[index].0.clone()];
    let word = |index: usize| {
        lexed
            .get(index)
            .is_some_and(|(_, kind)| *kind == TokenKind::Variable)
    };
    let body = (0..lexed.len())
        .find(|&index| text(index) == "{")
        .unwrap_or(lexed.len());
    let unique = |name: &str, argument: Option<usize>| {
        let mut rows = result
            .variables
            .iter()
            .enumerate()
            .filter(|(_, row)| match argument {
                Some(index) => row.kind == "arg" && row.arg_index == Some(index as u64),
                None => row.kind != "arg" && row.name == name,
            });
        match (rows.next(), rows.next()) {
            (Some((index, _)), None) => Some(index),
            _ => None,
        }
    };
    let mut tokens = Vec::new();
    let mut parameters: std::collections::BTreeMap<&str, Option<usize>> = Default::default();
    let mut depth = 0;
    let mut argument = 0;
    let mut declaring = false;

    for index in 0..lexed.len() {
        let (range, mut kind) = lexed[index].clone();
        let mut variable = None;
        let mut declaration = None;
        let next = lexed.get(index + 1).map(|_| text(index + 1));
        let previous = index.checked_sub(1).map(text);
        if index < body {
            match text(index) {
                "(" => depth += 1,
                ")" => depth -= 1,
                "," => argument += 1,
                _ => {}
            }
            if kind == TokenKind::Variable && depth == 0 && next == Some("(") {
                kind = TokenKind::Function;
                declaration = Some(Declaration::Function);
            } else if kind == TokenKind::Variable && depth == 1 && matches!(next, Some("," | ")")) {
                variable = unique("", Some(argument));
                parameters.insert(text(index), variable);
                declaration = Some(Declaration::Param);
            } else if kind == TokenKind::Variable {
                kind = TokenKind::Type;
                declaration = (depth == 1).then_some(Declaration::Param);
            }
        } else if matches!(
            text(index),
            "return" | "goto" | "if" | "else" | "while" | "for"
        ) {
            kind = TokenKind::Syntax;
        } else if kind == TokenKind::Variable {
            let starts = matches!(previous, Some("{" | ";" | "}"));
            if starts && word(index + 1) {
                declaring = true;
            }
            if matches!(previous, Some("->" | ".")) {
                kind = TokenKind::Field;
            } else if next == Some("(") {
                kind = TokenKind::Function;
            } else if declaring && word(index + 1) {
                kind = TokenKind::Type;
            } else {
                variable = parameters
                    .get(text(index))
                    .copied()
                    .unwrap_or_else(|| unique(text(index), None));
            }
            if declaring {
                declaration = Some(Declaration::Local);
            }
        } else if declaring && text(index) == "," {
            declaration = Some(Declaration::Local);
        } else if matches!(text(index), ";" | "=") {
            declaring = false;
        }
        tokens.push(Token {
            range,
            kind,
            address: None,
            callee: None,
            variable,
            declaration,
            ty: None,
            field: None,
            global: None,
            split: None,
            union_edge: None,
            constant: None,
            call: None,
        });
    }
    result.tokens = tokens;
    result
}
