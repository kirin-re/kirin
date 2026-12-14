//! Example extension that reports and records the callers of functions.
//!
//! Build it with `cargo build -p kirin-extension-api --example callers --target wasm32-wasip2`.
//! The component is `target/wasm32-wasip2/debug/examples/callers.wasm`.

use kirin_extension_api::{
    annotations::{self, AnnotationKind},
    commands::{self, AppliesTo, Command, Invocation, Subject},
    functions,
    log::{self, Level},
    manifest::{Capabilities, MenuItem, MenuPlace, Permission},
    preferences::{self, Preference, PreferenceKind, PreferenceValue},
    prelude::*,
    program,
    references::{self, ReferenceKind},
    storage::{self, Scope},
};

struct Callers;

impl Extension for Callers {
    fn manifest() -> Manifest {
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
                    applies_to: AppliesTo::Program,
                },
                Command {
                    id: "comment-callers".into(),
                    label: "Comment on callers".into(),
                    description: "Records the callers of the function at the cursor in its \
                                  function comment."
                        .into(),
                    applies_to: AppliesTo::Function,
                },
            ],
            menu_items: vec![
                MenuItem {
                    command: "summary".into(),
                    place: MenuPlace::Extensions,
                },
                MenuItem {
                    command: "comment-callers".into(),
                    place: MenuPlace::Function,
                },
                MenuItem {
                    command: "comment-callers".into(),
                    place: MenuPlace::Address,
                },
            ],
            preferences: vec![Preference {
                key: "comment-prefix".into(),
                label: "Comment prefix".into(),
                description: "Text placed before the list of callers in generated comments.".into(),
                kind: PreferenceKind::Text("Called from".into()),
            }],
            panels: vec![],
            capabilities: Capabilities {
                http_hosts: vec![],
                socket_endpoints: vec![],
            },
            service: None,
        }
    }

    fn run_command(command: String, invocation: Invocation) -> Result<Option<String>, String> {
        match command.as_str() {
            "summary" => Ok(Some(summary())),
            "comment-callers" => {
                let address = match invocation.subject {
                    Subject::Address(address) => address,
                    Subject::Selection(ranges) => ranges
                        .first()
                        .map(|range| range.start)
                        .ok_or_else(|| "No address selected".to_owned())?,
                    Subject::DecompilerToken(token) => token.address.unwrap_or(token.function),
                    Subject::None => return Err("No open program".to_owned()),
                };
                comment_callers(address).map(Some)
            }
            _ => Err(format!("Unknown command {command}")),
        }
    }
}

// Pages through every function, as an extension that visits the whole program does.
fn summary() -> String {
    let info = program::info();
    let mut count = 0;
    let mut start = 0;
    loop {
        let page = functions::functions(start, 1024);
        let Some(last) = page.last() else { break };
        count += page.len();
        let Some(next) = last.entry.checked_add(1) else {
            break;
        };
        start = next;
        commands::progress(count as u64, 0, "Counting functions");
    }
    let regions = program::regions().len();
    let _ = storage::set(Scope::User, "last-summary-program", &info.name);
    format!(
        "{} ({}) has {count} functions in {regions} regions.",
        info.name, info.architecture
    )
}

fn comment_callers(address: u64) -> Result<String, String> {
    let function = functions::function_at(address)
        .ok_or_else(|| format!("No function contains {address:#x}"))?;
    let mut callers: Vec<String> = Vec::new();
    let mut start = 0;
    loop {
        let page = references::references_to(function.entry, start, 4096);
        let Some(last) = page.last() else { break };
        for reference in &page {
            if reference.kind == ReferenceKind::Call {
                let caller = match functions::function_at(reference.source) {
                    Some(caller) => caller.name,
                    None => format!("{:#x}", reference.source),
                };
                callers.push(caller);
            }
        }
        let Some(next) = last.source.checked_add(1) else {
            break;
        };
        start = next;
    }
    callers.sort();
    callers.dedup();
    log::log(
        Level::Info,
        &format!("{} has {} callers", function.name, callers.len()),
    );
    let prefix = match preferences::get("comment-prefix") {
        Some(PreferenceValue::Text(prefix)) if !prefix.is_empty() => prefix,
        _ => "Called from".to_owned(),
    };
    let comment = if callers.is_empty() {
        "No known callers.".to_owned()
    } else {
        format!("{prefix} {}.", callers.join(", "))
    };
    annotations::set_annotation(function.entry, AnnotationKind::FunctionComment, &comment)
        .map_err(|error| format!("{error:?}"))?;
    storage::set_address_data(function.entry, "caller-count", &callers.len().to_string())
        .map_err(|error| format!("{error:?}"))?;
    storage::set(Scope::Project, "last-commented", &function.name)
        .map_err(|error| format!("{error:?}"))?;
    Ok(format!("{}: {comment}", function.name))
}

export!(Callers);
