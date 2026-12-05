//! Syntax tokens for assembly text provided by the engine.
//!
//! This module does not decode instructions or infer references. Identifiers of an
//! unknown architecture remain ordinary symbols.

use std::ops::Range;

/// Syntax category of an assembly token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Mnemonic,
    Register,
    Number,
    String,
    Symbol,
    Punctuation,
    Keyword,
    Comment,

    /// Row address, as shown in the listing address column.
    Address,
}

/// Line of assembly text with its tokens.
#[derive(Clone, Debug)]
pub struct Line {
    pub text: String,

    /// Byte ranges into `text` with their kinds, in order and without overlap.
    pub tokens: Vec<(Range<usize>, Kind)>,
}

/// Tokenizes an instruction for `architecture` from its mnemonic and operand text.
///
/// If `aligned` is true, the mnemonic is padded to 10 columns so operands line up.
/// Registers are recognized only for x86 and ARM architectures.
pub fn instruction(architecture: &str, mnemonic: &str, operands: &str, aligned: bool) -> Line {
    let mut text = if aligned {
        format!("{mnemonic:<10} ")
    } else {
        format!("{mnemonic} ")
    };
    let start = text.len();

    text.push_str(operands);
    let mut tokens = vec![(0..mnemonic.len(), Kind::Mnemonic)];
    let architecture = architecture.to_ascii_lowercase();
    let mut offset = start;

    while offset < text.len() {
        let rest = &text[offset..];
        let ch = rest.chars().next().unwrap();
        if ch.is_whitespace() {
            offset += ch.len_utf8();
            continue;
        }
        let (length, kind) = if ch == ';' || rest.starts_with("//") {
            (rest.len(), Kind::Comment)
        } else if ch == '"' || ch == '\'' {
            let mut escaped = false;
            let mut length = rest.len();

            for (index, next) in rest.char_indices().skip(1) {
                if escaped {
                    escaped = false;
                    continue;
                }
                if next == '\\' {
                    escaped = true;
                } else if next == ch {
                    length = index + next.len_utf8();
                    break;
                }
            }
            (length, Kind::String)
        } else if ch.is_alphanumeric() || matches!(ch, '_' | '.' | '$') {
            let length = rest
                .char_indices()
                .find(|(_, c)| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '@')))
                .map_or(rest.len(), |(index, _)| index);
            let word = &rest[..length];
            let lower = word.to_ascii_lowercase();
            let kind = if register(&architecture, &lower) {
                Kind::Register
            } else if number(&lower) {
                Kind::Number
            } else if matches!(
                lower.as_str(),
                "byte"
                    | "word"
                    | "dword"
                    | "qword"
                    | "xmmword"
                    | "ymmword"
                    | "zmmword"
                    | "ptr"
                    | "near"
                    | "far"
            ) {
                Kind::Keyword
            } else {
                Kind::Symbol
            };
            (length, kind)
        } else {
            (ch.len_utf8(), Kind::Punctuation)
        };
        tokens.push((offset..offset + length, kind));
        offset += length;
    }

    Line { text, tokens }
}

/// Returns a label line (`name:`) tokenized as a symbol.
pub fn label(name: &str) -> Line {
    let text = format!("{name}:");
    let length = text.len();
    Line {
        text,
        tokens: vec![(0..length, Kind::Symbol)],
    }
}

/// Returns a data line with the `name:` label followed by the tokenized `display` text.
pub fn data(name: &str, display: &str) -> Line {
    let mut line = instruction("", &format!("{name}:"), display, false);
    line.tokens[0].1 = Kind::Symbol;
    line
}

fn number(word: &str) -> bool {
    let word = word.strip_prefix('$').unwrap_or(word);
    if let Some(hex) = word.strip_prefix("0x").or_else(|| word.strip_suffix('h')) {
        !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit())
    } else if let Some(binary) = word.strip_prefix("0b") {
        !binary.is_empty() && binary.bytes().all(|b| b == b'0' || b == b'1')
    } else {
        !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit())
    }
}

fn numbered(word: &str, prefix: &str, maximum: u32) -> bool {
    word.strip_prefix(prefix).is_some_and(|tail| {
        !tail.is_empty()
            && tail.bytes().all(|b| b.is_ascii_digit())
            && tail.parse::<u32>().is_ok_and(|value| value <= maximum)
    })
}

fn register(architecture: &str, word: &str) -> bool {
    if architecture.contains("x86") || architecture.contains("i386") {
        if matches!(
            word,
            "rax"
                | "rbx"
                | "rcx"
                | "rdx"
                | "rsi"
                | "rdi"
                | "rsp"
                | "rbp"
                | "rip"
                | "eax"
                | "ebx"
                | "ecx"
                | "edx"
                | "esi"
                | "edi"
                | "esp"
                | "ebp"
                | "eip"
                | "ax"
                | "bx"
                | "cx"
                | "dx"
                | "si"
                | "di"
                | "sp"
                | "bp"
                | "ip"
                | "al"
                | "ah"
                | "bl"
                | "bh"
                | "cl"
                | "ch"
                | "dl"
                | "dh"
                | "sil"
                | "dil"
                | "spl"
                | "bpl"
                | "cs"
                | "ds"
                | "es"
                | "fs"
                | "gs"
                | "ss"
                | "eflags"
                | "rflags"
        ) {
            return true;
        }
        if ["xmm", "ymm", "zmm"]
            .iter()
            .any(|prefix| numbered(word, prefix, 31))
        {
            return true;
        }
        if ["mm", "st", "k"]
            .iter()
            .any(|prefix| numbered(word, prefix, 7))
        {
            return true;
        }
        let general = word
            .strip_suffix('b')
            .or_else(|| word.strip_suffix('w'))
            .or_else(|| word.strip_suffix('d'))
            .unwrap_or(word);
        return general
            .strip_prefix('r')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (8..=15).contains(&n));
    }

    if architecture.contains("arm") || architecture.contains("aarch64") {
        return matches!(
            word,
            "sp" | "lr" | "pc" | "fp" | "xzr" | "wzr" | "wsp" | "cpsr" | "nzcv"
        ) || ["x", "w", "v", "q", "d", "s", "h", "b"]
            .iter()
            .any(|prefix| numbered(word, prefix, 31))
            || numbered(word, "r", 15);
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pieces(line: &Line) -> Vec<(&str, Kind)> {
        line.tokens
            .iter()
            .map(|(range, kind)| (&line.text[range.clone()], *kind))
            .collect()
    }

    #[test]
    fn separates_registers_numbers_memory_syntax_and_symbols() {
        let line = instruction("X86_64", "MOV", "R8D, qword ptr [RAX + 0x20], helper", true);
        let parts = pieces(&line);
        assert!(parts.contains(&("MOV", Kind::Mnemonic)));
        assert!(parts.contains(&("R8D", Kind::Register)));
        assert!(parts.contains(&("RAX", Kind::Register)));
        assert!(parts.contains(&("0x20", Kind::Number)));
        assert!(parts.contains(&("ptr", Kind::Keyword)));
        assert!(parts.contains(&("helper", Kind::Symbol)));
        assert_eq!(line.text, "MOV        R8D, qword ptr [RAX + 0x20], helper");
    }

    #[test]
    fn token_ranges_preserve_utf8_quotes_and_comments() {
        let line = instruction("X86_64", "db", "\"hé\\\"llo\", 0ffh ; café", false);
        let parts = pieces(&line);
        assert!(parts.contains(&("\"hé\\\"llo\"", Kind::String)));
        assert!(parts.contains(&("0ffh", Kind::Number)));
        assert!(parts.contains(&("; café", Kind::Comment)));
        assert!(
            line.tokens
                .windows(2)
                .all(|pair| pair[0].0.end <= pair[1].0.start)
        );
    }

    #[test]
    fn register_names_depend_on_architecture_and_hash_is_an_immediate() {
        let arm = instruction("Aarch64", "add", "x0, x1, #16", false);
        assert!(pieces(&arm).contains(&("x0", Kind::Register)));
        assert!(pieces(&arm).contains(&("16", Kind::Number)));
        let unknown = instruction("unknown", "add", "x0, rax", false);
        assert!(pieces(&unknown).contains(&("rax", Kind::Symbol)));
        assert!(
            pieces(&instruction("X86_64", "call", "x0", false)).contains(&("x0", Kind::Symbol))
        );
    }
}
