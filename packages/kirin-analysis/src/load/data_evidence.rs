//! Data evidence of object files.
//!
//! The loader collects data symbols from an object file's symbol tables. Pointer words are added
//! later by function discovery (`functions --load-facts`), because the engine can read every
//! relocation format.

use kirin_core::data::{DataEvidence, DataSymbol};
use object::{Object, ObjectSymbol, SymbolKind};

/// Returns the data symbols of `object` as data evidence.
///
/// The pointer words are left empty, since function discovery supplies them.
pub fn collect(object: &object::File) -> DataEvidence {
    DataEvidence {
        symbols: symbols(object),
        ..Default::default()
    }
}

// Returns the defined data symbols, one per address.
//
// The static and dynamic tables can both list a symbol at the same address. The larger symbol
// is kept. When the sizes are equal, the name from the static table is kept.
fn symbols(object: &object::File) -> Vec<DataSymbol> {
    let mut symbols: Vec<_> = object
        .symbols()
        .chain(object.dynamic_symbols())
        .filter(|symbol| symbol.kind() == SymbolKind::Data && !symbol.is_undefined())
        .filter_map(|symbol| {
            let name = symbol.name().ok().filter(|name| !name.is_empty())?;
            Some(DataSymbol {
                address: symbol.address(),
                size: symbol.size(),
                name: name.to_owned(),
            })
        })
        .collect();
    symbols.sort_by_key(|symbol| (symbol.address, std::cmp::Reverse(symbol.size)));
    symbols.dedup_by_key(|symbol| symbol.address);

    symbols
}
