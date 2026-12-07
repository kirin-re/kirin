//! Discovery: the functions of a program and the facts its load established.

use kirin_engine_protocol::{Discovery, Function, Input, ObjectLocation};

/// Loads `input` as `kuna functions` does and lists its functions.
///
/// # Errors
///
/// Returns the loader's message.
pub fn run(input: &Input, lanes: Option<usize>) -> Result<Discovery, String> {
    let mut argv = crate::input::arguments(input);
    let lanes = lanes.map_or_else(|| "auto".to_owned(), |lanes| lanes.to_string());
    argv.extend(["--jobs".into(), lanes]);
    let load = crate::input::parse(input, argv)?;
    let (prog, entries, error) = load.functions()?;
    let functions = entries
        .iter()
        .map(|entry| Function {
            name: entry.name.clone(),
            address: prog.output_code_offset(entry.addr.get_offset()),
            size: entry.size,
            object_location: entry
                .object_location
                .as_ref()
                .map(|location| ObjectLocation {
                    section_index: location.section_index,
                    offset: location.offset,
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
