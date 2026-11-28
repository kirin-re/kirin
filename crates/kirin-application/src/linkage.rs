//! Where the image's imports are reached and which addresses it exports,
//! composed from loader linkage and analysis.
//!
//! An import is reached through code the engine names after it (an ELF PLT
//! entry, a PE jump thunk) or, without one, through the slot the loader
//! fills with its address.
use kirin_domain::{
    linkage::{Export, Import},
    program::Program,
};
use std::collections::{HashMap, HashSet};

/// An import and the address it is shown at.
pub struct Reached {
    /// Index into `program.linkage.imports`.
    pub import: usize,
    pub address: u64,
    /// Whether `address` is a function (its stub) rather than a slot.
    pub function: bool,
}

#[derive(Default)]
pub struct Resolved {
    pub imports: Vec<Reached>,
    /// Stubs and slots of imports.
    pub import_addresses: HashSet<u64>,
    pub exports: HashSet<u64>,
}

pub fn resolve(program: &Program) -> Resolved {
    let linkage = &program.linkage;
    let slots: HashSet<u64> = linkage.imports.iter().filter_map(|i| i.slot).collect();
    // The engine may also name a slot after its import; a stub is code.
    let mut by_name: HashMap<&str, u64> = HashMap::new();
    for function in &program.functions {
        if !slots.contains(&function.start) {
            by_name
                .entry(function.name.as_str())
                .or_insert(function.start);
        }
    }
    let imports: Vec<Reached> = linkage
        .imports
        .iter()
        .enumerate()
        .filter_map(|(index, import)| {
            let (address, function) = match by_name.get(import.name.as_str()) {
                Some(&stub) => (stub, true),
                None => (import.slot?, false),
            };
            Some(Reached {
                import: index,
                address,
                function,
            })
        })
        .collect();
    let import_addresses = imports
        .iter()
        .map(|reached| reached.address)
        .chain(slots)
        .collect();
    Resolved {
        imports,
        import_addresses,
        exports: linkage.exports.iter().map(|e| e.address).collect(),
    }
}

/// What an address is to the image's linkage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link<'a> {
    /// The stub the engine names after an import, or the slot it fills.
    Import(&'a Import),
    Export(&'a Export),
}

impl Link<'_> {
    /// A lowercase phrase: "imported from libc.so.6", "exported as main".
    pub fn describe(&self) -> String {
        match self {
            Link::Import(import) => match &import.library {
                Some(library) => format!("imported from {library}"),
                None => "imported".into(),
            },
            Link::Export(export) => format!("exported as {}", export.name),
        }
    }
}

/// What `address` is to the linkage, as `resolve` would show it: an import's
/// slot, a function named after an import (its stub), or an export. Scans
/// only the import and export lists, so it is cheap enough per row.
pub fn at(program: &Program, address: u64) -> Option<Link<'_>> {
    let imports = &program.linkage.imports;
    if let Some(import) = imports.iter().find(|import| import.slot == Some(address)) {
        return Some(Link::Import(import));
    }
    if let Some(function) = program
        .functions
        .binary_search_by_key(&address, |function| function.start)
        .ok()
        .map(|index| &program.functions[index])
        && let Some(import) = imports.iter().find(|import| import.name == function.name)
    {
        return Some(Link::Import(import));
    }
    program
        .linkage
        .exports
        .iter()
        .find(|export| export.address == address)
        .map(Link::Export)
}

/// A library's name without its file extension and version, for a narrow
/// column: `libc.so.6` is `libc`, `KERNEL32.dll` is `KERNEL32`,
/// `/usr/lib/libSystem.B.dylib` is `libSystem.B`.
pub fn short_library(library: &str) -> String {
    let file = library.rsplit(['/', '\\']).next().unwrap_or(library);
    let lower = file.to_ascii_lowercase();
    let end = if let Some(at) = lower.find(".so") {
        // `.so` followed by nothing or a version: `libc.so.6`.
        let rest = &lower[at + 3..];
        if rest.is_empty() || rest.starts_with('.') {
            at
        } else {
            file.len()
        }
    } else if lower.ends_with(".dll") || lower.ends_with(".exe") || lower.ends_with(".sys") {
        file.len() - 4
    } else if lower.ends_with(".dylib") {
        file.len() - 6
    } else {
        file.len()
    };
    file[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_names_shorten_to_their_stem() {
        assert_eq!(short_library("libc.so.6"), "libc");
        assert_eq!(short_library("ld-linux-x86-64.so.2"), "ld-linux-x86-64");
        assert_eq!(short_library("libfoo.so"), "libfoo");
        assert_eq!(short_library("KERNEL32.dll"), "KERNEL32");
        assert_eq!(short_library("/usr/lib/libSystem.B.dylib"), "libSystem.B");
        assert_eq!(short_library("libsomething.socket"), "libsomething.socket");
    }
    use kirin_domain::linkage::{Export, Import, Linkage, SymbolKind};

    fn import(name: &str, slot: Option<u64>) -> Import {
        Import {
            name: name.into(),
            library: Some("libc.so.6".into()),
            kind: SymbolKind::Function,
            slot,
        }
    }

    #[test]
    fn imports_are_reached_through_their_stub_or_else_their_slot() {
        let mut program = kirin_domain::program::sample();
        let stub = program.functions[0].start;
        let name = program.functions[0].name.clone();
        program.linkage = Linkage {
            imports: vec![
                import(&name, Some(0x9000)),
                import("environ", Some(0x9008)),
                import("unreached", None),
            ],
            exports: vec![Export {
                name: "main".into(),
                address: 0x1234,
                kind: SymbolKind::Function,
            }],
            notes: vec![],
        };
        let resolved = resolve(&program);
        let shown: Vec<_> = resolved
            .imports
            .iter()
            .map(|r| (r.import, r.address, r.function))
            .collect();
        assert_eq!(shown, vec![(0, stub, true), (1, 0x9008, false)]);
        assert!(resolved.import_addresses.contains(&stub));
        assert!(resolved.import_addresses.contains(&0x9000));
        assert!(resolved.exports.contains(&0x1234));
        assert_eq!(
            at(&program, stub).map(|link| link.describe()).as_deref(),
            Some("imported from libc.so.6")
        );
        assert!(matches!(at(&program, 0x9008), Some(Link::Import(i)) if i.name == "environ"));
        assert_eq!(
            at(&program, 0x1234).map(|link| link.describe()).as_deref(),
            Some("exported as main")
        );
        assert_eq!(at(&program, 0x4321), None);
    }
}
