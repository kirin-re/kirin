//! Collects the defined data symbols of an object.
//!
//! Pointer words come later, with function discovery (`functions --load-facts`), because the
//! engine reads every relocation format.

use kirin_core::data::{DataEvidence, DataSymbol};
use object::{Object, ObjectSymbol, SymbolKind};

/// Returns evidence holding the data symbols of `object`.
pub fn collect(object: &object::File) -> DataEvidence {
    DataEvidence {
        symbols: symbols(object),
        ..Default::default()
    }
}

// Returns the defined data symbols, one per address. Where the static and dynamic tables
// disagree, the larger extent wins, and the static spelling is kept at equal size.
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
