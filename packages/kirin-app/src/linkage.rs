//! Resolves where imports are reached and which addresses are exported.
//!
//! Combines the loader linkage with analysis results. An import is reached through
//! code that the engine names after it, such as an ELF PLT entry or a PE jump thunk.
//! If there is no such code, it is reached through the slot that the loader fills
//! with its address.

use kirin_core::{
    linkage::{Export, Import},
    program::Program,
};
use std::collections::{HashMap, HashSet};

/// Import together with the address where it is shown.
pub struct Reached {
    /// Index into `program.linkage.imports`.
    pub import: usize,
    pub address: u64,

    /// If true, `address` is code, such as the import stub, and not a slot.
    pub function: bool,
}

/// Imports that have an address, in the order of `program.linkage.imports`.
#[derive(Default)]
pub struct Resolved {
    pub imports: Vec<Reached>,
}

/// Resolves the address of each import, preferring its stub over its slot.
///
/// A stub is the address the loader reports, or otherwise a function named after the
/// import. Imports with neither a stub, a slot nor an engine-placed address are left out.
pub fn resolve(program: &Program) -> Resolved {
    let linkage = &program.linkage;
    let slots: HashSet<u64> = linkage.imports.iter().filter_map(|i| i.slot).collect();

    // The engine may also name a slot after its import, but only code counts as a stub.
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
    /// Stub that the engine names after an import, or the slot that the loader fills.
    Import(&'a Import),
    Export(&'a Export),
}

impl Link<'_> {
    /// Returns a lowercase phrase such as "imported from libc.so.6" or "exported as main".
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

/// Returns the linkage role of `address`, matching what [`resolve`] shows.
///
/// The address matches an import slot or stub, a function named after an import, or an
/// export. Only the import and export lists are scanned, so the call is cheap enough to
/// make for every row.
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

/// Returns a library name without its folder, file extension and version, for a narrow column.
///
/// For example, `libc.so.6` becomes `libc`, `KERNEL32.dll` becomes `KERNEL32` and
/// `/usr/lib/libSystem.B.dylib` becomes `libSystem.B`.
pub fn short_library(library: &str) -> String {
    let file = library.rsplit(['/', '\\']).next().unwrap_or(library);
    let lower = file.to_ascii_lowercase();
    let end = if let Some(at) = lower.find(".so") {
        // `.so` counts only at the end or before a version, as in `libc.so.6`.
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
        // Mach-O names each stub's import; the engine names the stub
        // demangled, which no import name matches.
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
