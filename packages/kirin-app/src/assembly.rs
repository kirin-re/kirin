//! Kirin tokenizes the assembly text that the listing and graph show.
//!
//! This module does not decode instructions or infer references. Instruction text comes from the
//! engine. Without a known architecture, register names are tokenized as symbols.

use std::ops::Range;

/// Syntax category of an assembly token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Instruction mnemonic (for example, `mov`).
    Mnemonic,
    /// Register name of an x86 or ARM architecture.
    Register,
    /// Number (for example, `16`, `0x10`, or `10h`).
    Number,
    /// Quoted string literal. The quotes are part of the token.
    String,
    /// Identifier (for example, a label or a symbol name).
    Symbol,
    /// Any other character (for example, a comma or a bracket).
    Punctuation,
    /// Size or pointer keyword (for example, `ptr` or `qword`).
    Keyword,
    /// Comment that runs to the end of the line.
    Comment,

    /// Row address as shown in the address column of the listing.
    Address,

    /// Type of a data item or field.
    Type,

    /// Element index of an array line (for example, `[4]`).
    Index,

    /// Guides that show the nesting depth of a field.
    Guide,
}

/// One line of assembly text and the kind of each token in it.
#[derive(Clone, Debug)]
pub struct Line {
    /// Text of the line. It may include the padding that aligns its columns.
    pub text: String,

    /// Byte ranges in `text` and their kinds. The ranges are in order and do not overlap.
    pub tokens: Vec<(Range<usize>, Kind)>,
}

/// Tokenizes an instruction for `architecture` from its mnemonic and operand text.
///
/// If `aligned` is true, the mnemonic is padded to 10 columns so that the operands line up.
/// Register names are recognized only for x86, i386, ARM, and AArch64. On other architectures, they
/// are tokenized as symbols.
pub fn instruction(architecture: &str, mnemonic: &str, operands: &str, aligned: bool) -> Line {
    let text = if aligned {
        format!("{mnemonic:<10} ")
    } else {
        format!("{mnemonic} ")
    };
    let mut line = Line {
        text,
        tokens: vec![(0..mnemonic.len(), Kind::Mnemonic)],
    };
    line.push_operands(architecture, operands);
    line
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

/// Returns a data line with the label `name:` followed by the tokens of `display`.
pub fn data(name: &str, display: &str) -> Line {
    let mut line = instruction("", &format!("{name}:"), display, false);
    line.tokens[0].1 = Kind::Symbol;
    line
}

/// Returns a field line in aligned columns. The columns are `name`, `type_text`, and the tokenized
/// `value`.
///
/// `name` follows a `│ ` guide for each level of `depth`. The first element of `columns` is the
/// width of the name column, guides included, and the second is the width of the type column.
pub fn field(
    depth: usize,
    name: &str,
    type_text: &str,
    value: &str,
    columns: (usize, usize),
) -> Line {
    let mut line = Line {
        text: String::new(),
        tokens: Vec::new(),
    };
    line.push_padded(&"│ ".repeat(depth), Kind::Guide, 2 * depth, 0);
    line.push_padded(name, Kind::Symbol, columns.0.saturating_sub(2 * depth), 0);
    line.push_padded(type_text, Kind::Type, columns.1, 2);
    line.text.push_str("  ");
    line.push_operands("", value);
    line.text.truncate(line.text.trim_end().len());
    line
}

/// Returns an array line. The element index is right-aligned in `width` columns and followed by the
/// tokenized `values`.
pub fn elements(index: &str, width: usize, values: &str) -> Line {
    let mut line = Line {
        text: String::new(),
        tokens: Vec::new(),
    };
    line.push_padded(
        index,
        Kind::Index,
        0,
        width.saturating_sub(index.chars().count()),
    );
    line.text.push_str("  ");
    line.push_operands("", values);
    line
}

impl Line {
    // Appends `text` as one token after `before` spaces. The token is padded with spaces to `width`
    // characters.
    fn push_padded(&mut self, text: &str, kind: Kind, width: usize, before: usize) {
        self.text.extend(std::iter::repeat_n(' ', before));
        let start = self.text.len();
        self.text.push_str(text);
        if !text.is_empty() {
            self.tokens.push((start..self.text.len(), kind));
        }
        let padding = width.saturating_sub(text.chars().count());
        self.text.extend(std::iter::repeat_n(' ', padding));
    }

    // Appends `operands` tokenized as instruction operands of `architecture`.
    fn push_operands(&mut self, architecture: &str, operands: &str) {
        let start = self.text.len();
        self.text.push_str(operands);
        let architecture = architecture.to_ascii_lowercase();
        let text = &self.text;
        let tokens = &mut self.tokens;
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
    }
}

// Recognizes decimal numbers, `0x` and `h` hexadecimal, and `0b` binary. A `$` prefix is allowed.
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

// Recognizes a `prefix` followed by a number of at most `maximum` (for example, `x12`).
fn numbered(word: &str, prefix: &str, maximum: u32) -> bool {
    word.strip_prefix(prefix).is_some_and(|tail| {
        !tail.is_empty()
            && tail.bytes().all(|b| b.is_ascii_digit())
            && tail.parse::<u32>().is_ok_and(|value| value <= maximum)
    })
}

// Recognizes the register names of x86 and ARM. `architecture` must be lowercase.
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
