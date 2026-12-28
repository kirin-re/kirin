//! Function discovery and load facts.
//!
//! [`run`] loads a program as `kuna functions` does and returns its discovered functions together
//! with the [`kirin_engine_protocol::LoadFacts`] collected during loading.

use kirin_core::program::NameSource;
use kirin_engine_protocol::{Discovery, Function, Input};
use kuna_analysis::kuna_namesource::NameSource as KunaNameSource;

/// Loads `input` as `kuna functions` does and lists its functions.
///
/// # Errors
///
/// Returns the loader's error message.
pub fn run(input: &Input, lanes: Option<usize>) -> Result<Discovery, String> {
    let mut argv = crate::input::arguments(input);
    let lanes = lanes.map_or_else(|| "auto".to_owned(), |lanes| lanes.to_string());
    argv.extend(["--jobs".into(), lanes]);
    let load = crate::input::parse(input, argv)?;
    let (prog, entries, error) = crate::overlay::with_observer(input, || load.functions())?;
    let functions = entries
        .iter()
        .map(|entry| Function {
            name: entry.name.clone(),
            address: prog.output_code_offset(entry.addr.get_offset()),
            size: entry.size,
            name_source: entry.origin.as_ref().map(|origin| match origin.source {
                KunaNameSource::Placeholder => NameSource::Generated,
                KunaNameSource::DebugInfo => NameSource::Debug,
                KunaNameSource::Signature => NameSource::Library,
                KunaNameSource::SymbolTable
                | KunaNameSource::OrdinalTable
                | KunaNameSource::RuntimeMetadata
                | KunaNameSource::KnownBody
                | KunaNameSource::Composed
                | KunaNameSource::LcMainConvention
                | KunaNameSource::Declared => NameSource::Symbol,
            }),
        })
        .collect();
    Ok(Discovery {
        target: prog.arch().archid.clone(),
        error,
        functions,
        load_facts: super::facts::of(&prog, &load, input.memory_map.is_some()),
    })
}
