//! Example extension that reports and records the callers of functions.
//!
//! Build it with `cargo build -p kirin-extension-api --example callers --target wasm32-wasip2`.
//! The component is `target/wasm32-wasip2/debug/examples/callers.wasm`.

use kirin_extension_api::{
    Command, Extension, Invocation, Manifest, export,
    host::{self, Level},
    program::{self, AnnotationKind, ReferenceKind},
    project,
    types::Permission,
};

struct Callers;

impl Extension for Callers {
    fn describe() -> Manifest {
        Manifest {
            id: "example.callers".into(),
            name: "Callers".into(),
            version: "0.1.0".into(),
            description: "Lists and records the callers of functions.".into(),
            permissions: vec![Permission::EditProject],
            commands: vec![
                Command {
                    id: "summary".into(),
                    label: "Summarize program".into(),
                    description: "Counts the functions and mapped regions of the program.".into(),
                },
                Command {
                    id: "comment-callers".into(),
                    label: "Comment on callers".into(),
                    description: "Records the callers of the function at the cursor in its \
                                  function comment."
                        .into(),
                },
            ],
        }
    }

    fn run(command: String, invocation: Invocation) -> Result<Option<String>, String> {
        match command.as_str() {
            "summary" => Ok(Some(summary())),
            "comment-callers" => comment_callers(invocation.address).map(Some),
            _ => Err(format!("Unknown command {command}")),
        }
    }
}

// Pages through every function, as an extension that visits the whole program does.
fn summary() -> String {
    let info = program::info();
    let mut functions = 0;
    let mut start = 0;
    loop {
        let page = program::functions(start, 1024);
        let Some(last) = page.last() else { break };
        functions += page.len();
        start = last.entry + 1;
        host::progress(functions as u64, 0, "Counting functions");
    }
    let regions = program::regions().len();
    format!(
        "{} ({}) has {functions} functions in {regions} regions.",
        info.name, info.architecture
    )
}

fn comment_callers(address: u64) -> Result<String, String> {
    let function = program::function_at(address)
        .ok_or_else(|| format!("No function contains {address:#x}"))?;
    let mut callers: Vec<String> = program::references_to(function.entry, 4096)
        .into_iter()
        .filter(|reference| reference.kind == ReferenceKind::Call)
        .map(|reference| match program::function_at(reference.source) {
            Some(caller) => caller.name,
            None => format!("{:#x}", reference.source),
        })
        .collect();
    callers.sort();
    callers.dedup();
    host::log(
        Level::Info,
        &format!("{} has {} callers", function.name, callers.len()),
    );
    let comment = if callers.is_empty() {
        "No known callers.".to_owned()
    } else {
        format!("Called from {}.", callers.join(", "))
    };
    project::set_annotation(function.entry, AnnotationKind::FunctionComment, &comment)
        .map_err(|error| format!("{error:?}"))?;
    Ok(format!("{}: {comment}", function.name))
}

export!(Callers);
