//! Ctrl+click lookup of decompiler tokens.
//!
//! Kirin looks up the decompiler tokens that Ctrl+click follows when the references do not link
//! them.
//!
//! A token is resolved by name to a place in the program (a function, data, an export, or an
//! import). For a token that does not resolve, Kirin gives an explanation: an unmapped address, an
//! ambiguous name, or an unknown name.

use crate::knowledge::{Knowledge, Property};
use kirin_core::{
    decompiler::{DecompilerOutput, TokenKind},
    program::Program,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use super::references::Reference;

/// Result of resolving a token of decompiled text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The token resolves to one mapped address.
    Address(u64),

    /// This many places have the name.
    Ambiguous(usize),

    /// The token resolves to an address outside every mapped region.
    Unmapped(u64),

    /// No place in the program has the name.
    Unknown,
}

/// Token of decompiled text that Ctrl+click follows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    /// Byte range of the token in the decompiled text.
    pub range: Range<usize>,

    /// Text of the token.
    pub text: String,

    /// Result of resolving the token.
    pub outcome: Outcome,
}

impl Token {
    /// Returns a message for a toast that explains why following the token does nothing.
    ///
    /// Returns `None` if the token resolves to a mapped address.
    pub fn explanation(&self) -> Option<String> {
        let text = &self.text;

        match self.outcome {
            Outcome::Address(_) => None,
            Outcome::Ambiguous(count) => Some(format!(
                "{count} places are named {text}. Use Go to to choose one."
            )),
            Outcome::Unmapped(address) if text.starts_with(|c: char| c.is_ascii_digit()) => {
                Some(format!(
                    "0x{address:x} is not in any mapped memory region, so there is nothing to show."
                ))
            }
            Outcome::Unmapped(address) => Some(format!(
                "{text} is at 0x{address:x}, which is not in any mapped memory region."
            )),
            Outcome::Unknown => Some(format!(
                "No function or data in this program is named {text}."
            )),
        }
    }
}

/// Returns the identifiers and integer literals of `result` that Ctrl+click can follow.
///
/// Locals, tokens that `resolved` already links, and the name of the function itself are left out.
/// The result is empty when `result` comes from another image or address space.
pub fn tokens(
    result: &DecompilerOutput,
    program: &Program,
    knowledge: Option<&Knowledge>,
    resolved: &[Reference],
) -> Vec<Token> {
    if result.function.image != program.image
        || result.function.address_space != program.address_space
    {
        return Vec::new();
    }
    let names = Names::new(program, knowledge);
    let mut excluded: Vec<Range<usize>> = resolved.iter().map(|r| r.range.clone()).collect();
    if let Ok(locals) = super::fields::local_fields(result) {
        excluded.extend(locals.into_iter().map(|field| field.range));
    }

    // The engine links calls and global reads itself. Those links are exact where a
    // name lookup can only guess.
    let mut linked = Vec::new();

    for token in &result.tokens {
        let Some(address) = token.callee.or(token.global) else {
            continue;
        };
        if excluded
            .iter()
            .any(|e| e.start <= token.range.start && token.range.end <= e.end)
        {
            continue;
        }
        excluded.push(token.range.clone());
        linked.push(Token {
            range: token.range.clone(),
            text: result.code[token.range.clone()].to_owned(),
            outcome: if mapped(program, address) {
                Outcome::Address(address)
            } else {
                Outcome::Unmapped(address)
            },
        });
    }
    excluded.extend(super::labels::declaration_name(result).ok());
    let bindings = super::fields::bindings(result);
    let covered = |range: &Range<usize>| {
        excluded
            .iter()
            .any(|e| e.start <= range.start && range.end <= e.end)
    };
    let mut tokens = linked;

    for token in &result.tokens {
        let range = token.range.clone();
        let text = &result.code[range.clone()];
        let outcome = match token.kind {
            // The engine prints a goto target as a syntax token with its label name.
            TokenKind::Variable | TokenKind::Function | TokenKind::Label | TokenKind::Syntax => {
                if token.kind == TokenKind::Syntax && !text.starts_with("label_") {
                    continue;
                }
                // A name in a declaration is declared there, not used. The engine prints
                // some expressions as one token. It prints a null pointer as a variable token.
                if token.declaration.is_some()
                    || !kirin_core::types::identifier(text)
                    || matches!(text, "NULL" | "nil")
                    || bindings.contains(text)
                    || covered(&range)
                {
                    continue;
                }
                match names.lookup(&result.language, &result.name, text) {
                    Outcome::Address(address) if !mapped(program, address) => {
                        Outcome::Unmapped(address)
                    }
                    outcome => outcome,
                }
            }
            // A character literal is a value, never an address.
            TokenKind::Value if text.starts_with('\'') => continue,
            TokenKind::Value => {
                let Some(value) = integer(text) else {
                    continue;
                };
                if mapped(program, value) {
                    Outcome::Address(value)
                } else {
                    Outcome::Unmapped(value)
                }
            }
            _ => continue,
        };
        tokens.push(Token {
            range,
            text: text.to_owned(),
            outcome,
        });
    }
    tokens.sort_by_key(|token| token.range.start);
    tokens
}

fn mapped(program: &Program, address: u64) -> bool {
    program
        .regions
        .iter()
        .any(|region| region.contains(address))
}

// Parses an integer literal such as `0x401000`, `4096`, `0x10U`, or `0x10ULL`.
fn integer(text: &str) -> Option<u64> {
    let text = text.replace(['_', '\''], "");
    let text = text.trim_end_matches(['u', 'U', 'l', 'L']);
    let text = text
        .strip_suffix("usize")
        .or_else(|| text.strip_suffix("u64"))
        .or_else(|| text.strip_suffix("i64"))
        .unwrap_or(text);
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else if text.bytes().all(|b| b.is_ascii_digit()) && !text.is_empty() {
        text.parse().ok()
    } else {
        None
    }
}

// Places of each name in the program, as the Inventory lists them.
struct Names {
    by_name: BTreeMap<String, BTreeSet<u64>>,
}

impl Names {
    fn new(program: &Program, knowledge: Option<&Knowledge>) -> Self {
        let mut by_name: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();
        let mut user = Vec::new();
        let mut renamed = BTreeSet::new();

        if let Some(knowledge) = knowledge {
            for (location, property, name) in knowledge.annotations(program) {
                if property == Property::Name && !name.is_empty() {
                    by_name
                        .entry(name.to_owned())
                        .or_default()
                        .insert(location.virtual_address);
                    renamed.insert(location.virtual_address);
                    user.push(name.to_owned());
                }
            }
        }

        // A user name replaces the analysis name here, as it does everywhere else in Kirin.
        for function in &program.functions {
            if !renamed.contains(&function.start) {
                by_name
                    .entry(function.name.clone())
                    .or_default()
                    .insert(function.start);
            }
        }

        for data in program.data.iter() {
            if !data.label.is_empty() && !renamed.contains(&data.address) {
                by_name
                    .entry(data.label.clone())
                    .or_default()
                    .insert(data.address);
            }
        }

        // Exports are named by their link names and their demangled names, as the Inventory shows
        // them.
        //
        // Imports are placed at the address that `linkage::resolve` gives them, as the Inventory
        // shows them. That place replaces any other place with the same name (e.g. an entry that
        // the engine named after the slot of the import), unless the user named the import.
        for export in &program.linkage.exports {
            for name in std::iter::once(&export.name).chain(&export.demangled) {
                by_name
                    .entry(name.clone())
                    .or_default()
                    .insert(export.address);
            }
        }

        for reached in crate::linkage::resolve(program).imports {
            let import = &program.linkage.imports[reached.import];

            for name in std::iter::once(&import.name).chain(&import.demangled) {
                if user.contains(name) {
                    by_name
                        .entry(name.clone())
                        .or_default()
                        .insert(reached.address);
                } else {
                    by_name.insert(name.clone(), BTreeSet::from([reached.address]));
                }
            }
        }

        Self { by_name }
    }

    fn lookup(&self, language: &str, current: &str, printed: &str) -> Outcome {
        let mut found: BTreeSet<u64> = self.by_name.get(printed).cloned().unwrap_or_default();

        if found.is_empty() && language != "c" {
            for (name, addresses) in &self.by_name {
                if kirin_analysis::identifier::reference_matches(language, name, current, printed) {
                    found.extend(addresses);
                }
            }
        }

        if found.is_empty()
            && let Some(address) = generated(printed)
        {
            found.insert(address);
        }

        let mut found = found.into_iter();

        match (found.next(), found.len()) {
            (None, _) => Outcome::Unknown,
            (Some(address), 0) => Outcome::Address(address),
            (Some(_), more) => Outcome::Ambiguous(more + 1),
        }
    }
}

// Returns the address encoded in a name that the engine or Kirin generates for an
// unnamed place.
fn generated(name: &str) -> Option<u64> {
    let suffix = [
        "dat_", "s_", "sub_", "fun_", "loc_", "label_", "lab_", "ptr_",
    ]
    .iter()
    .find_map(|prefix| name.strip_prefix(prefix))?;
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(suffix, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::{decompiler::Declaration, program::sample};

    fn result(program: &Program, code: &str) -> DecompilerOutput {
        DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: program.location(program.functions[0].start),
            revision: program.revision,
            name: program.functions[0].name.clone(),
            language: "c".into(),
            code: code.into(),
            mappings: vec![],
            warnings: vec![],
            comments: vec![],
            variables: vec![],
        }
    }

    // Returns `result` with engine tokens over each listed word. The first occurrence of a word
    // gets the declaration given for it.
    fn tokenized(
        mut result: DecompilerOutput,
        words: &[(&str, TokenKind, Option<Declaration>)],
    ) -> DecompilerOutput {
        for (word, kind, declaration) in words {
            let mut tokens = super::super::fixtures::word_tokens(&result.code, word, *kind);
            tokens[0].declaration = *declaration;
            result.tokens.extend(tokens);
        }
        result.tokens.sort_by_key(|token| token.range.start);
        result
    }

    #[test]
    fn names_numbers_and_generated_labels_resolve_or_explain() {
        let mut program = sample();
        let mut helper = program.functions[0].clone();
        helper.name = "walk_list".into();
        helper.start = program.functions[0].end;
        helper.end = helper.start + 4;
        program.functions.push(helper);
        let own = program.functions[0].name.clone();
        let other = program.functions.get(1).map(|f| (f.name.clone(), f.start));
        assert!(other.is_some());
        let region = &program.regions[0];
        let inside = region.start + 1;
        let outside = program
            .regions
            .iter()
            .map(|r| r.start + r.length)
            .max()
            .unwrap()
            + 0x1000;
        let call = other
            .as_ref()
            .map_or_else(String::new, |(name, _)| format!("  {name}();\n"));
        let code = format!(
            "void {own}(void)\n{{\n  long v1;\n\n{call}  v1 = 0x{inside:x};\n  v1 = 0x{outside:x} + dat_{outside:x};\n  v1 = strlen(v1);\n  return;\n}}\n"
        );
        let inside_text = format!("0x{inside:x}");
        let outside_text = format!("0x{outside:x}");
        let generated_text = format!("dat_{outside:x}");
        let mut words = vec![
            (
                own.as_str(),
                TokenKind::Function,
                Some(Declaration::Function),
            ),
            ("v1", TokenKind::Variable, Some(Declaration::Local)),
            (inside_text.as_str(), TokenKind::Value, None),
            (outside_text.as_str(), TokenKind::Value, None),
            (generated_text.as_str(), TokenKind::Variable, None),
            ("strlen", TokenKind::Function, None),
        ];
        if let Some((name, _)) = &other {
            words.push((name.as_str(), TokenKind::Function, None));
        }
        let result = tokenized(result(&program, &code), &words);
        let tokens = tokens(&result, &program, None, &[]);
        let find = |text: &str| {
            tokens
                .iter()
                .find(|t| t.text == text)
                .map(|t| t.outcome.clone())
        };

        // The function's own name and a local are not tokens.
        assert_eq!(find(&own), None);
        assert_eq!(find("v1"), None);
        if let Some((name, start)) = other {
            assert_eq!(find(&name), Some(Outcome::Address(start)));
        }

        assert_eq!(
            find(&format!("0x{inside:x}")),
            Some(Outcome::Address(inside))
        );
        assert_eq!(
            find(&format!("0x{outside:x}")),
            Some(Outcome::Unmapped(outside))
        );
        assert_eq!(
            find(&format!("dat_{outside:x}")),
            Some(Outcome::Unmapped(outside))
        );
        assert_eq!(find("strlen"), Some(Outcome::Unknown));
        let explained = tokens
            .iter()
            .find(|t| t.text == "strlen")
            .unwrap()
            .explanation()
            .unwrap();
        assert!(explained.contains("No function or data"), "{explained}");
    }

    #[test]
    fn imports_and_exports_resolve_where_the_inventory_shows_them() {
        use kirin_core::linkage::{Export, Import, Linkage, SymbolKind};
        let mut program = sample();
        let own = program.functions[0].name.clone();
        let stub = program.functions[1].start;
        let region = &program.regions[0];
        let slot = region.start + 8;

        // The engine also named an entry at the slot after the import. That entry alone would
        // make the name ambiguous.
        let mut at_slot = program.functions[1].clone();
        at_slot.start = slot;
        at_slot.end = slot + 8;
        at_slot.name = program.functions[1].name.clone();
        program.functions.push(at_slot);
        program.functions.sort_by_key(|f| f.start);
        let import = |name: &str, slot| Import {
            name: name.into(),
            library: None,
            kind: SymbolKind::Unknown,
            slot: Some(slot),
            stub: None,
            demangled: None,
            address: None,
        };

        program.linkage = Linkage {
            noreturn: Vec::new(),
            imports: vec![
                import(
                    &program
                        .functions
                        .iter()
                        .find(|f| f.start == stub)
                        .unwrap()
                        .name
                        .clone(),
                    slot,
                ),
                import("environ", region.start + 16),
            ],
            exports: vec![Export {
                name: "visible".into(),
                address: region.start + 24,
                kind: SymbolKind::Data,
                demangled: None,
            }],
            notes: vec![],
        };

        let called = program.linkage.imports[0].name.clone();
        let code = format!(
            "void {own}(void)\n{{\n  long v1;\n\n  {called}();\n  v1 = environ + visible;\n  return;\n}}\n"
        );
        let result = tokenized(
            result(&program, &code),
            &[
                (
                    own.as_str(),
                    TokenKind::Function,
                    Some(Declaration::Function),
                ),
                ("v1", TokenKind::Variable, Some(Declaration::Local)),
                (called.as_str(), TokenKind::Function, None),
                ("environ", TokenKind::Variable, None),
                ("visible", TokenKind::Variable, None),
            ],
        );
        let tokens = tokens(&result, &program, None, &[]);
        let find = |text: &str| {
            tokens
                .iter()
                .find(|t| t.text == text)
                .map(|t| t.outcome.clone())
        };
        assert_eq!(find(&called), Some(Outcome::Address(stub)));
        assert_eq!(find("environ"), Some(Outcome::Address(region.start + 16)));
        assert_eq!(find("visible"), Some(Outcome::Address(region.start + 24)));
    }

    #[test]
    fn literals_parse_with_suffixes() {
        assert_eq!(integer("0x10U"), Some(16));
        assert_eq!(integer("0x401000ULL"), Some(0x401000));
        assert_eq!(integer("4096"), Some(4096));
        assert_eq!(integer("1.5"), None);
        assert_eq!(generated("dat_4001e5"), Some(0x4001e5));
        assert_eq!(generated("data_x"), None);
    }
}
