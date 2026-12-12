//! Go To expressions.
//!
//! Kirin resolves Go To expressions to addresses.
//!
//! An expression is an exact symbol name or an address, optionally followed by `+` and `-` offsets.
//! Addresses and offsets are hexadecimal. The `0x` prefix is optional.

use crate::knowledge::{Knowledge, Property};
use kirin_core::program::Program;
use std::collections::BTreeSet;

// Returns the only address whose function name, data label, or user name is exactly `query`.
// Returns an error if several addresses have that name, and `None` if no address has it.
fn symbol(
    program: &Program,
    knowledge: Option<&Knowledge>,
    query: &str,
) -> Result<Option<u64>, String> {
    let mut addresses = BTreeSet::new();

    for function in &program.functions {
        if function.name == query {
            addresses.insert(function.start);
        }
    }
    for data in program.data.iter() {
        if data.label == query {
            addresses.insert(data.address);
        }
    }
    if let Some(knowledge) = knowledge {
        for (location, property, value) in knowledge.annotations(program) {
            if property == Property::Name && value == query {
                addresses.insert(location.virtual_address);
            }
        }
    }
    if addresses.len() > 1 {
        return Err(format!("Symbol {query:?} is ambiguous; enter an address"));
    }
    Ok(addresses.into_iter().next())
}

fn hex(text: &str) -> Result<u64, String> {
    let text = text.trim();
    u64::from_str_radix(
        text.strip_prefix("0x")
            .or_else(|| text.strip_prefix("0X"))
            .unwrap_or(text),
        16,
    )
    .map_err(|_| "Enter a hexadecimal address or exact symbol name".into())
}

// Parses an address operand. A `0x` prefix forces hexadecimal. Without it, a symbol is preferred
// over a hexadecimal number.
fn base(program: &Program, knowledge: Option<&Knowledge>, text: &str) -> Result<u64, String> {
    let text = text.trim();
    if text.starts_with("0x") || text.starts_with("0X") {
        return hex(text);
    }
    symbol(program, knowledge, text)?.map_or_else(|| hex(text), Ok)
}

/// Resolves `query` to an address inside a mapped region.
///
/// A query that starts with an offset (e.g. `+40`) is relative to `origin`.
///
/// # Errors
///
/// Returns a message for the user in these cases:
///
/// - `query` is empty or does not parse.
/// - `query` contains an ambiguous symbol.
/// - The result overflows the 64-bit address space.
/// - The result is outside every region.
pub fn resolve(
    program: &Program,
    knowledge: Option<&Knowledge>,
    origin: u64,
    query: &str,
) -> Result<u64, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("Enter an address or symbol".into());
    }
    let address = evaluate(program, knowledge, origin, query)?;
    if !program
        .regions
        .iter()
        .any(|region| region.contains(address))
    {
        return Err(format!("Address 0x{address:x} is not mapped in this image"));
    }
    Ok(address)
}

// Evaluates `query` as a symbol or hex address followed by `+hex` or `-hex` offsets, applied left
// to right. A query that starts with an offset starts from `origin`. An exact symbol match on the
// whole query is preferred, because names may contain `+` or `-`.
fn evaluate(
    program: &Program,
    knowledge: Option<&Knowledge>,
    origin: u64,
    query: &str,
) -> Result<u64, String> {
    let query = query.trim();
    if !query.starts_with("0x")
        && !query.starts_with("0X")
        && let Some(address) = symbol(program, knowledge, query)?
    {
        return Ok(address);
    }
    let Some(index) = query.rfind(['+', '-']) else {
        return base(program, knowledge, query);
    };
    let (left, right) = query.split_at(index);
    let start = if left.trim().is_empty() {
        origin
    } else {
        evaluate(program, knowledge, origin, left)?
    };
    let offset = hex(&right[1..])?;
    if right.starts_with('+') {
        start.checked_add(offset)
    } else {
        start.checked_sub(offset)
    }
    .ok_or_else(|| "Address arithmetic exceeds the 64-bit address space".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_exact_symbols_hex_offsets_relative_addresses_and_rejects_ambiguity() {
        let mut program = kirin_core::program::sample();
        assert_eq!(resolve(&program, None, 0x1000, "helper"), Ok(0x1040));
        assert_eq!(resolve(&program, None, 0x1000, " main + 12 "), Ok(0x1012));
        assert_eq!(resolve(&program, None, 0x1000, "+40"), Ok(0x1040));
        assert_eq!(resolve(&program, None, 0x1040, "-40"), Ok(0x1000));
        assert_eq!(resolve(&program, None, 0x1000, "0X2000"), Ok(0x2000));
        assert_eq!(resolve(&program, None, 0x1000, "2000"), Ok(0x2000));
        assert_eq!(resolve(&program, None, 0x1000, "0x1000+0x10"), Ok(0x1010));
        assert_eq!(
            resolve(&program, None, 0x1000, "0x1000 + 10 + 0x20 - 8"),
            Ok(0x1028)
        );
        assert_eq!(resolve(&program, None, 0x1000, "main+10-4"), Ok(0x100c));
        assert_eq!(resolve(&program, None, 0x1000, "+10+10"), Ok(0x1020));

        for query in [
            "",
            "help",
            "0x1800",
            "-1001",
            "0xffffffffffffffff+1",
            "0x10000000000000000",
        ] {
            assert!(resolve(&program, None, 0x1000, query).is_err(), "{query}");
        }

        std::sync::Arc::make_mut(&mut program.data)[0].label = "helper".into();
        assert!(
            resolve(&program, None, 0x1000, "helper")
                .unwrap_err()
                .contains("ambiguous")
        );

        std::sync::Arc::make_mut(&mut program.data)[0].label = "dead".into();
        assert_eq!(resolve(&program, None, 0x1000, "dead"), Ok(0x2000));
        std::sync::Arc::make_mut(&mut program.data)[0].label = "main+12".into();
        assert_eq!(resolve(&program, None, 0x1000, "main+12"), Ok(0x2000));
    }
}
