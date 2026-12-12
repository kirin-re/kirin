//! Identifiers in decompiler output.
//!
//! Kuna prints identifiers in decompiler output in its own spelling. The functions here check
//! whether a printed identifier is the spelling of a native symbol name.
//!
//! Callers pair a match with address evidence. This module checks only the spelling.

// The spelling rules follow the Kuna printers in
// `decompiler/crates/kuna-decomp/src/p9_emit` (`printc`, `kuna_rusttypes`, `kuna_langgo`).

/// Returns `true` if `printed` is how Kuna spells the native name `native` in `language`.
///
/// `current` is the name of the function being decompiled. Go output omits the package
/// prefix for names in the package of `current`. Unknown languages never match.
pub fn reference_matches(language: &str, native: &str, current: &str, printed: &str) -> bool {
    match language {
        "c" => native == printed,
        "rust" => {
            let expected = native
                .split("::")
                .map(|part| {
                    // Characters that a Rust identifier cannot contain become `_`, and a leading
                    // digit is prefixed with `_`.
                    let mut normalized: String = part
                        .chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() || c == '_' {
                                c
                            } else {
                                '_'
                            }
                        })
                        .collect();
                    if normalized.starts_with(|c: char| c.is_ascii_digit()) {
                        normalized.insert(0, '_');
                    }
                    normalized
                })
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("::");

            !expected.is_empty() && expected == printed
        }
        "go" => {
            let native = native.replace("::", ".");
            let current = current.replace("::", ".");
            let bare = current
                .rsplit_once('.')
                .and_then(|(package, _)| native.strip_prefix(package)?.strip_prefix('.'))
                .unwrap_or(&native);
            let native: Vec<_> = bare.split('.').collect();
            let printed: Vec<_> = printed.split('.').collect();
            native.len() == printed.len()
                && native.iter().zip(printed).all(|(native, printed)| {
                    // Kuna writes a name that is not a plain Go identifier as `_kuna_ident_`
                    // followed by the hex bytes of the name.
                    if let Some(encoded) = printed.strip_prefix("_kuna_ident_") {
                        if encoded.len() % 2 != 0 || !encoded.bytes().all(|c| c.is_ascii_hexdigit())
                        {
                            return false;
                        }
                        let decoded: Option<Vec<_>> = encoded
                            .as_bytes()
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|pair| {
                                u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()
                            })
                            .collect();
                        decoded.as_deref() == Some(native.as_bytes())
                    } else {
                        *native == printed
                    }
                })
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn printer_paths_preserve_package_context_and_escape_identity() {
        assert!(reference_matches(
            "rust",
            "pkg::read.part.0",
            "main",
            "pkg::read_part_0"
        ));
        assert!(reference_matches(
            "go",
            "read_line.part.0",
            "_start",
            "read_line.part._kuna_ident_30"
        ));
        assert!(reference_matches(
            "go",
            "pkg::helper",
            "pkg::main",
            "helper"
        ));
        assert!(!reference_matches(
            "go",
            "pkg::helper",
            "other::main",
            "helper"
        ));
        assert!(reference_matches(
            "go",
            "type",
            "main",
            "_kuna_ident_74797065"
        ));
        assert!(!reference_matches(
            "go",
            "_kuna_ident_30",
            "main",
            "_kuna_ident_30"
        ));
        assert!(!reference_matches("go", "0", "main", "_kuna_ident_3"));
        assert!(!reference_matches("unknown", "helper", "main", "helper"));
    }
}
