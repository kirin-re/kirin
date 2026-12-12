//! Lexer that splits C text into tokens and comments.
//!
//! The C lexer splits C text into tokens and comments. It evaluates numeric `#define`s and records
//! `#pragma pack` changes as tokens.

use super::ParseError;
use std::{borrow::Cow, collections::HashMap};

/// Kind of a token and its value, if it has one.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    /// Identifier or keyword.
    Ident(String),

    /// Integer or character literal.
    Number(i128),

    /// Punctuation or operator from `PUNCTS`.
    Punct(&'static str),

    /// A `#pragma pack` change.
    ///
    /// `Some(Some(cap))` pushes an alignment cap, `Some(None)` pushes a state with no cap,
    /// and `None` pops the previous state.
    Pack(Option<Option<u64>>),
}

/// Token in the C source.
#[derive(Clone, Debug)]
pub(super) struct Token {
    /// Kind of the token.
    pub(super) kind: Kind,

    /// Line where the token starts, counted from 1.
    pub(super) line: usize,

    /// Column where the token starts, counted from 1.
    pub(super) column: usize,
}

impl Token {
    /// Returns the text of the token.
    ///
    /// Numbers are shown in decimal, and a pack change is shown as `#pragma`.
    pub(super) fn text(&self) -> String {
        match &self.kind {
            Kind::Ident(name) => name.clone(),
            Kind::Number(value) => value.to_string(),
            Kind::Punct(p) => (*p).to_owned(),
            Kind::Pack(_) => "#pragma".into(),
        }
    }
}

/// Comment in the source. Its position among the tokens is given by `after`.
pub(super) struct Comment {
    /// Number of tokens before the comment.
    pub(super) after: usize,

    /// Line where the comment starts.
    pub(super) line: usize,

    /// Text of the comment. The delimiters and surrounding space are removed.
    pub(super) text: String,

    /// If true, the comment is a `/* */` block comment.
    pub(super) block: bool,
}

/// Punctuation that `lex` recognizes.
///
/// Longer entries come before their prefixes, so the first match is the longest one.
const PUNCTS: &[&str] = &[
    "...", "<<", ">>", "::", "{", "}", "(", ")", "[", "]", ";", ",", "*", ":", "=", "+", "-", "/",
    "%", "&", "|", "^", "~", "!", "<", ">", "?", ".",
];

/// Returns the tokens and comments of `text`.
///
/// Numeric `#define`s are added to `constants`. A message is added to `warnings` for each macro or
/// directive that is not evaluated.
///
/// # Errors
///
/// Returns an error for an unterminated comment, an invalid number or character literal, or an
/// unexpected character.
pub(super) fn lex(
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

                // Preprocessor line markers (`# 12 "file.h"`) declare nothing.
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

/// Parses a C integer literal in hexadecimal, binary, octal, or decimal form.
///
/// Trailing `u` and `l` suffixes are ignored. Returns `None` if the digits are not valid.
pub(super) fn number(word: &str) -> Option<i128> {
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
