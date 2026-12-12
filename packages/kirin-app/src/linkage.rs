//! Where imports are reached and which addresses are exported.
//!
//! This combines the loader linkage with analysis results. An import is reached through its stub
//! when one is known. The stub is either the address that the loader reports or a function named
//! after the import. Otherwise the import is reached through the slot that the loader fills with
//! its address.

use kirin_core::{
    linkage::{Export, Import},
    program::Program,
};
use std::collections::{HashMap, HashSet};

/// Import with the address through which code reaches it.
pub struct Reached {
    /// Index into `program.linkage.imports`.
    pub import: usize,
    /// Address of the stub or slot through which the import is reached.
    pub address: u64,

    /// If true, `address` is code (e.g. the import stub) and not a slot.
    pub function: bool,
}

/// Imports that have an address, in the order of `program.linkage.imports`.
#[derive(Default)]
pub struct Resolved {
    /// One entry for each resolved import.
    pub imports: Vec<Reached>,
}

/// Resolves the address of each import, preferring its stub over its slot.
///
/// A stub is the address the loader reports, or otherwise a function named after the
/// import. Imports without a stub, a slot, or an engine-placed address are left out.
pub fn resolve(program: &Program) -> Resolved {
    let linkage = &program.linkage;
    let slots: HashSet<u64> = linkage.imports.iter().filter_map(|i| i.slot).collect();

    // The engine may name a slot after its import. A function at a slot address is that slot,
    // not code, so it cannot serve as a stub.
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
            let stub = import
                .stub
                .or_else(|| by_name.get(import.name.as_str()).copied());
            let (address, function) = match (stub, import.slot) {
                (Some(stub), _) => (stub, true),
                (None, Some(slot)) => (slot, false),
                // An external symbol of an object file, placed by the engine.
                (None, None) => (
                    import.address?,
                    import.kind != kirin_core::linkage::SymbolKind::Data,
                ),
            };
            Some(Reached {
                import: index,
                address,
                function,
            })
        })
        .collect();
    Resolved { imports }
}

/// Linkage role of an address in the image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link<'a> {
    /// The import is reached at this address. [`at`] lists the ways an import can be reached.
    Import(&'a Import),
    /// The export is at this address.
    Export(&'a Export),
}

impl Link<'_> {
    /// Returns a lowercase phrase such as "imported from libc.so.6" or "exported as main".
    pub fn describe(&self) -> String {
        match self {
            Link::Import(import) => match &import.library {
                Some(library) => tr!("linkage-imported-from", library = library.as_str()),
                None => tr!("linkage-imported"),
            },
            Link::Export(export) => tr!("linkage-exported-as", name = export.name.as_str()),
        }
    }

    /// Returns a sentence-case phrase such as "Imported from libc.so.6" that the Context panel shows.
    pub fn detail(&self) -> String {
        match self {
            Link::Import(import) => match &import.library {
                Some(library) => {
                    tr!("linkage-detail-imported-from", library = library.as_str())
                }
                None => tr!("linkage-detail-imported"),
            },
            Link::Export(export) => {
                tr!("linkage-detail-exported-as", name = export.name.as_str())
            }
        }
    }
}

/// Returns the linkage role of `address`. The result agrees with [`resolve`].
///
/// The address can be the slot, stub, or address of an import, a function named after an import, or
/// an export. The lookup scans the import and export lists on each call and builds no index, so it
/// can run for every row of the listing.
pub fn at(program: &Program, address: u64) -> Option<Link<'_>> {
    let imports = &program.linkage.imports;

    if let Some(import) = imports.iter().find(|import| {
        import.slot == Some(address)
            || import.stub == Some(address)
            || import.address == Some(address)
    }) {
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

/// Returns the stem of a library file name. The folder, extension, and version are removed.
///
/// The result is short enough for a narrow column. For example, `libc.so.6` becomes `libc`,
/// `KERNEL32.dll` becomes `KERNEL32`, and `/usr/lib/libSystem.B.dylib` becomes `libSystem.B`.
pub fn short_library(library: &str) -> String {
    let file = library.rsplit(['/', '\\']).next().unwrap_or(library);
    let lower = file.to_ascii_lowercase();
    let end = if let Some(at) = lower.find(".so") {
        // The stem ends at `.so` only when it is last or a version follows, as in `libc.so.6`.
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

    use kirin_core::linkage::{Export, Import, Linkage, SymbolKind};

    fn import(name: &str, slot: Option<u64>) -> Import {
        Import {
            name: name.into(),
            library: Some("libc.so.6".into()),
            kind: SymbolKind::Function,
            slot,
            stub: None,
            demangled: None,
            address: None,
        }
    }

    #[test]
    fn imports_are_reached_through_their_stub_or_else_their_slot() {
        let mut program = kirin_core::program::sample();
        let stub = program.functions[0].start;
        let name = program.functions[0].name.clone();

        program.linkage = Linkage {
            noreturn: Vec::new(),
            imports: vec![
                import(&name, Some(0x9000)),
                import("environ", Some(0x9008)),
                import("unreached", None),
            ],
            exports: vec![Export {
                name: "main".into(),
                address: 0x1234,
                kind: SymbolKind::Function,
                demangled: None,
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

    #[test]
    fn a_known_stub_wins_over_names() {
        // The engine names the stub with its demangled symbol. No function name matches the
        // import name, so the stub is the only way to find the import.
        let mut program = kirin_core::program::sample();
        let stub = program.functions[0].start;
        program.linkage.imports = vec![Import {
            stub: Some(stub),
            ..import("__ZNSt3__14coutE", Some(0x9000))
        }];
        let resolved = resolve(&program);
        assert_eq!(resolved.imports[0].address, stub);
        assert!(resolved.imports[0].function);
        assert!(
            matches!(at(&program, stub), Some(Link::Import(i)) if i.name == "__ZNSt3__14coutE")
        );
    }
}
