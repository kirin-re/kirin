//! Tests that user types appear in the decompiler output.
//!
//! Each test compiles a small C program, runs the engine on it, and checks the decompiled code. The
//! tests are ignored by default because they need `kirin-engine` and a C toolchain.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_analysis::{Cancellation, Engine};
use kirin_app::knowledge::action::Action;
use kirin_app::{
    classification::ClassificationRequest,
    decompile::{DecompileRequest, RecoveredRename},
    knowledge::{Knowledge, Prototype, types::TypeEdit},
    types::{c, suggest},
};
use kirin_core::{data::DataType, types::Provenance};
use std::{path::PathBuf, process::Command};

//
// MARK: Globals and locals
//

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn typed_globals_decompile_with_their_field_names() {
    let fixture = Fixture(
        std::env::temp_dir().join(format!("kirin-user-types-{}", kirin_app::scratch::unique())),
    );
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("config.c");
    std::fs::write(
        &source,
        "struct Config { long limit; int mode; int flags; char *label; };\n\
         struct Config config = { 10, 1, 2, 0 };\n\
         __attribute__((noinline)) long check(long value) {\n\
           if (config.mode == 3) return config.flags;\n\
           return value > config.limit ? config.limit : value;\n\
         }\n\
         void _start(void) { check(5); for (;;) {} }\n",
    )
    .unwrap();

    let binary = fixture.0.join("config");
    assert!(
        Command::new("cc")
            .args(["-O1", "-nostdlib", "-no-pie", "-fno-stack-protector"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    let analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();
    let baseline = &analysis.program;
    let check = baseline
        .functions
        .iter()
        .find(|f| f.name == "check")
        .unwrap()
        .start;
    let config = Command::new("nm")
        .arg(&binary)
        .output()
        .ok()
        .and_then(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .find_map(|line| {
                    let mut words = line.split_whitespace();
                    let address = words.next()?;
                    (words.nth(1)? == "config").then(|| u64::from_str_radix(address, 16).ok())?
                })
        })
        .expect("nm locates config");

    let knowledge = Knowledge::load_at(baseline, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let parsed = c::parse(
        "struct Config { long limit; int mode; int flags; char *label; };",
        &knowledge.types(baseline),
        baseline.layout,
        Provenance::User,
    )
    .unwrap();
    let (id, def) = parsed.types[0].clone();
    let knowledge = knowledge
        .edit_types(
            knowledge.revision(),
            baseline,
            Action::AddType,
            &[
                TypeEdit::Set(id, def),
                TypeEdit::Apply(config..config + 24, DataType::Typed { id, count: 1 }),
            ],
        )
        .unwrap();
    let (program, notes) = ClassificationRequest::default()
        .run(Some(&binary), baseline, &knowledge)
        .unwrap();

    assert!(notes.is_empty(), "{notes:?}");
    assert!(program.data.iter().any(|d| d.address == config
        && d.label == "config"
        && d.kind == DataType::Typed { id, count: 1 }));

    let request = DecompileRequest::default();
    let result = request
        .run_with_knowledge(&binary, &program, check, Some(&knowledge))
        .unwrap();
    let code = &result.display.code;

    assert!(
        code.contains("config.mode") && code.contains("config.limit"),
        "fields named:\n{code}\nwarnings: {:?}",
        result.display.warnings
    );
    assert!(
        !result
            .display
            .warnings
            .iter()
            .any(|w| w.contains("declined")),
        "{:?}",
        result.display.warnings
    );
    assert!(
        !result.baseline.code.contains(".mode"),
        "{}",
        result.baseline.code
    );
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn local_types_and_signatures_name_fields() {
    let fixture = Fixture(
        std::env::temp_dir().join(format!("kirin-signatures-{}", kirin_app::scratch::unique())),
    );
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("walk.c");
    std::fs::write(
        &source,
        "struct Node { struct Node *next; long val; };\n\
         __attribute__((noinline)) long walk(struct Node *n) { long s = 0; while (n) { s += n->val; n = n->next; } return s; }\n\
         void _start(void) { walk(0); for (;;) {} }\n",
    )
    .unwrap();

    let binary = fixture.0.join("walk");
    assert!(
        Command::new("cc")
            .args(["-O1", "-nostdlib", "-no-pie", "-fno-stack-protector"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    let analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();
    let baseline_program = &analysis.program;
    let walk = baseline_program
        .functions
        .iter()
        .find(|f| f.name == "walk")
        .unwrap()
        .start;
    let knowledge =
        Knowledge::load_at(baseline_program, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let parsed = c::parse(
        "struct Node { struct Node *next; long val; };",
        &knowledge.types(baseline_program),
        baseline_program.layout,
        Provenance::User,
    )
    .unwrap();
    let (id, def) = parsed.types[0].clone();
    let knowledge = knowledge
        .edit_types(
            knowledge.revision(),
            baseline_program,
            Action::AddType,
            &[TypeEdit::Set(id, def)],
        )
        .unwrap();
    let compose = |knowledge: &Knowledge| {
        ClassificationRequest::default()
            .run(Some(&binary), baseline_program, knowledge)
            .unwrap()
            .0
    };
    let program = compose(&knowledge);
    let request = DecompileRequest::default();
    let plain = request.run(&binary, &program, walk).unwrap();
    let argument = plain
        .variables
        .iter()
        .find(|v| v.arg_index == Some(0))
        .unwrap()
        .clone();
    let pointer =
        kirin_core::types::TypeExpr::Pointer(Box::new(kirin_core::types::TypeExpr::Named(id)));
    let knowledge = knowledge
        .edit_local_type(
            knowledge.revision(),
            &program,
            &plain,
            &argument,
            &argument.name,
            Some(&pointer),
        )
        .unwrap();
    let retyped = request
        .run_with_knowledge(&binary, &program, walk, Some(&knowledge))
        .unwrap()
        .display;

    assert!(
        retyped.code.contains("->val") && retyped.code.contains("->next"),
        "retyped:\n{}\n{:?}",
        retyped.code,
        retyped.warnings
    );

    // A function signature also contains the parameter name.
    let signature = match c::parse(
        "long walk(struct Node *list);",
        &knowledge.types(baseline_program),
        baseline_program.layout,
        Provenance::User,
    )
    .unwrap()
    .types
    .into_iter()
    .find_map(|(_, def)| match def.kind {
        kirin_core::types::TypeKind::Function(signature) => Some(signature),
        _ => None,
    }) {
        Some(signature) => signature,
        None => panic!("prototype parses"),
    };
    let knowledge = knowledge
        .edit_local_type(
            knowledge.revision(),
            &program,
            &plain,
            &argument,
            &argument.name,
            None,
        )
        .unwrap()
        .edit_function(
            knowledge.revision() + 1,
            &program,
            walk,
            None,
            Prototype {
                signature: Some(Some(signature)),
                ..Default::default()
            },
            &[],
        )
        .unwrap();
    let signed = request
        .run_with_knowledge(&binary, &program, walk, Some(&knowledge))
        .unwrap()
        .display;

    assert!(
        signed.code.contains("list->val"),
        "signed:\n{}\n{:?}",
        signed.code,
        signed.warnings
    );
}

//
// MARK: Recovered records
//

// Compiles a program whose functions `score` and `weigh` read a record through a pointer, so that
// the engine recovers the record. Returns the path of the binary.
fn compile_records(fixture: &Fixture) -> PathBuf {
    let source = fixture.0.join("rec.c");

    // The reads are straight-line code, because the engine declines a pointer that reaches a phi.
    std::fs::write(
        &source,
        "struct Item { int kind; short flags; char tag; char *name; long size; struct Item *next; };\n\
         __attribute__((noinline)) long score(struct Item *it) {\n\
           if (it->kind == 2 && (it->flags & 4)) return it->size * it->tag;\n\
           return it->name[0] + (long)it->next;\n\
         }\n\
         __attribute__((noinline)) long weigh(struct Item *it) {\n\
           return it->size * 3 + it->kind + it->name[1];\n\
         }\n\
         void _start(void) { score(0); weigh(0); for (;;) {} }\n",
    )
    .unwrap();

    let binary = fixture.0.join("rec");
    assert!(
        Command::new("cc")
            .args(["-O1", "-nostdlib", "-no-pie", "-fno-stack-protector"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    binary
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn recovered_records_adopt_and_rename_fields() {
    let fixture =
        Fixture(std::env::temp_dir().join(format!("kirin-adopt-{}", kirin_app::scratch::unique())));
    std::fs::create_dir(&fixture.0).unwrap();
    let binary = compile_records(&fixture);

    let analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();
    let program = &analysis.program;
    let score = program
        .functions
        .iter()
        .find(|f| f.name == "score")
        .unwrap()
        .start;
    let knowledge = Knowledge::load_at(program, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let request = DecompileRequest::default();
    let plain = request.run(&binary, program, score).unwrap();
    let table = knowledge.types(program);
    let offered = suggest::suggestions(&plain, &table, program.layout);
    assert_eq!(offered.len(), 1, "types: {:?}", plain.types);
    let suggestion = offered[0].clone();
    assert_eq!(suggestion.def.name, "score_rec0");
    let (id, locals) = suggest::adoption(&plain, &suggestion, &table, program.layout);
    assert_eq!(locals.len(), 1);
    let mut def = suggestion.def.clone();
    let knowledge = knowledge
        .adopt_type(
            knowledge.revision(),
            program,
            &plain,
            id,
            def.clone(),
            &locals,
        )
        .unwrap();

    // Naming a field changes the decompiler output through the adopted local type.
    if let kirin_core::types::TypeKind::Struct { fields, .. } = &mut def.kind {
        fields.iter_mut().find(|f| f.offset == 0).unwrap().name = "kind".into();
    }

    let knowledge = knowledge
        .edit_types(
            knowledge.revision(),
            program,
            Action::AddType,
            &[TypeEdit::Set(id, def)],
        )
        .unwrap();
    let typed = request
        .run_with_knowledge(&binary, program, score, Some(&knowledge))
        .unwrap()
        .display;

    assert!(
        typed.code.contains("score_rec0 *") && typed.code.contains("->kind"),
        "typed:\n{}\n{:?}",
        typed.code,
        typed.warnings
    );

    // After adoption, the suggestion for the record of `score` is offered as already applied.
    // `weigh` reads a subset of that record, so the same type is offered for `weigh`.
    let table = knowledge.types(program);
    let offered = suggest::suggestions(&plain, &table, program.layout);
    assert_eq!(offered[0].existing, Some(id));
    let weigh = program
        .functions
        .iter()
        .find(|f| f.name == "weigh")
        .unwrap()
        .start;
    let other = request.run(&binary, program, weigh).unwrap();
    let offered = suggest::suggestions(&other, &table, program.layout);
    assert_eq!(offered.len(), 1, "types: {:?}", other.types);
    assert_eq!(offered[0].existing, Some(id), "{:?}", other.types);
    let (same, locals) = suggest::adoption(&other, &offered[0], &table, program.layout);
    assert_eq!(same, id);
    let knowledge = knowledge
        .adopt_type(
            knowledge.revision(),
            program,
            &other,
            id,
            offered[0].def.clone(),
            &locals,
        )
        .unwrap();
    assert_eq!(
        knowledge.undo_label().as_deref(),
        Some("use type score_rec0")
    );

    // The second rename of `size` appears in both functions, since each function reads `kind` and
    // `size`.
    let mut def = knowledge.types(program).get(id).unwrap().clone();
    if let kirin_core::types::TypeKind::Struct { fields, .. } = &mut def.kind {
        fields.iter_mut().find(|f| f.offset == 0x10).unwrap().name = "size".into();
    }

    let knowledge = knowledge
        .edit_types(
            knowledge.revision(),
            program,
            Action::AddType,
            &[TypeEdit::Set(id, def)],
        )
        .unwrap();

    for function in [score, weigh] {
        let code = request
            .run_with_knowledge(&binary, program, function, Some(&knowledge))
            .unwrap()
            .display
            .code;
        assert!(code.contains("->kind") && code.contains("->size"), "{code}");
    }
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn typing_a_recovered_field_name_adopts_the_record() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-adopt-field-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let binary = compile_records(&fixture);
    let analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();
    let program = &analysis.program;
    let score = program
        .functions
        .iter()
        .find(|f| f.name == "score")
        .unwrap()
        .start;
    let knowledge = Knowledge::load_at(program, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let request = DecompileRequest::default();
    let before = request
        .run_with_knowledge(&binary, program, score, Some(&knowledge))
        .unwrap();
    let table = knowledge.types(program);
    let offered = suggest::suggestions(&before.baseline, &table, program.layout);
    let found =
        suggest::recovered_members(&before.display, &before.baseline, &offered, program.layout);
    let code = &before.display.code;
    let field = found
        .iter()
        .find(|m| &code[m.range.clone()] == "field_0x10")
        .unwrap_or_else(|| panic!("field_0x10 resolved in:\n{code}\n{found:?}"));
    let suggestion = offered
        .iter()
        .find(|s| s.engine_name == field.engine_name)
        .unwrap();
    assert_eq!(
        suggest::recovered_at(
            &before.display,
            &before.baseline,
            &offered,
            field.range.start
        ),
        Some(suggestion)
    );
    let type_name = code.find("struct_0").unwrap();
    assert_eq!(
        suggest::recovered_at(&before.display, &before.baseline, &offered, type_name),
        Some(suggestion),
        "the type name offers its record"
    );

    let (saved, after) = request
        .adopt_member(
            &binary,
            program,
            &knowledge,
            RecoveredRename {
                baseline: &before.baseline,
                display: &before.display,
                suggestion,
                index: field.index,
                name: "size",
            },
        )
        .unwrap();
    let renamed = &after.display.code;

    // One edit adopts the record, retypes the local that used it, and renames the field.
    assert!(
        renamed.contains("score_rec0 *") && renamed.contains("->size"),
        "renamed:\n{renamed}\n{:?}",
        after.display.warnings
    );
    assert_eq!(saved.undo_label().as_deref(), Some("adopt type score_rec0"));
    let undone = saved.undo(saved.revision()).unwrap();
    assert!(undone.types(program).by_name("score_rec0").is_none());
}

/// Adopts a recovered record from an installed binary and renames two of its fields.
///
/// The binary is `KIRIN_INSTALLED_BINARY`, or `/usr/bin/ls` when that is unset. The test adopts a
/// record with at least three fields that other functions also read. It then renames the first two
/// fields that every user of the record reads and checks the output of each user for the new names.
#[test]
#[ignore = "requires kirin-engine and an installed binary; decompiles many functions"]
fn installed_binary_records_share_adopted_names() {
    let binary = PathBuf::from(
        std::env::var("KIRIN_INSTALLED_BINARY").unwrap_or_else(|_| "/usr/bin/ls".into()),
    );
    let fixture = Fixture(
        std::env::temp_dir().join(format!("kirin-installed-{}", kirin_app::scratch::unique())),
    );
    std::fs::create_dir(&fixture.0).unwrap();
    let analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();
    let program = &analysis.program;
    let mut knowledge =
        Knowledge::load_at(program, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let request = DecompileRequest::default();
    let mut adopted = None;
    let mut users = Vec::new();

    for function in program.functions.iter().take(400) {
        let Ok(plain) = request.run(&binary, program, function.start) else {
            continue;
        };
        let table = knowledge.types(program);
        for suggestion in suggest::suggestions(&plain, &table, program.layout) {
            let fields = suggestion.def.kind.fields().len();
            match (adopted, suggestion.existing) {
                (None, None) if fields >= 3 && !suggestion.users.is_empty() => {}
                (Some(id), Some(existing)) if id == existing => {}
                _ => continue,
            }
            let (id, locals) = suggest::adoption(&plain, &suggestion, &table, program.layout);
            if locals.is_empty() {
                continue;
            }
            knowledge = knowledge
                .adopt_type(
                    knowledge.revision(),
                    program,
                    &plain,
                    id,
                    suggestion.def.clone(),
                    &locals,
                )
                .unwrap();
            adopted = Some(id);
            users.push(function.start);
            break;
        }
        if users.len() >= 3 {
            break;
        }
    }

    let id = adopted.expect("a recovered record to adopt");
    assert!(
        users.len() >= 2,
        "no other function read the adopted record; users {users:x?}"
    );

    // The first two fields that every user reads are renamed.
    let mut def = knowledge.types(program).get(id).unwrap().clone();
    let renamed: Vec<(String, String)> = {
        let kirin_core::types::TypeKind::Struct { fields, .. } = &mut def.kind else {
            panic!("a structure")
        };
        let mut renamed = Vec::new();
        for field in fields.iter_mut() {
            let old = field.name.clone();
            let used = users.iter().all(|&start| {
                request
                    .run_with_knowledge(&binary, program, start, Some(&knowledge))
                    .is_ok_and(|output| output.display.code.contains(&format!("->{old}")))
            });
            if used {
                field.name = format!("renamed_{:x}", field.offset);
                renamed.push((old, field.name.clone()));
            }
            if renamed.len() == 2 {
                break;
            }
        }
        renamed
    };
    assert_eq!(renamed.len(), 2, "two fields read by every user");
    let knowledge = knowledge
        .edit_types(
            knowledge.revision(),
            program,
            Action::AddType,
            &[TypeEdit::Set(id, def)],
        )
        .unwrap();

    for start in &users {
        let code = request
            .run_with_knowledge(&binary, program, *start, Some(&knowledge))
            .unwrap()
            .display
            .code;
        for (old, new) in &renamed {
            assert!(
                code.contains(&format!("->{new}")) && !code.contains(&format!("->{old}")),
                "0x{start:x}:\n{code}"
            );
        }
    }

    eprintln!(
        "{}: adopted type #{} in {} functions {users:x?}, renamed {renamed:?}",
        binary.display(),
        id.0,
        users.len()
    );
}

/// Builds a structure from the uses in a loop walker and then auto-fills it from another function.
///
/// The engine makes no record for a pointer that reaches a phi, as in a loop walker, so the test
/// builds the structure from the uses. Auto fill then adds a field that only the other function
/// reads.
#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn structures_from_uses_and_auto_fill() {
    use kirin_app::types::uses;
    let fixture =
        Fixture(std::env::temp_dir().join(format!("kirin-uses-{}", kirin_app::scratch::unique())));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("walk.c");
    std::fs::write(
        &source,
        "struct Node { struct Node *next; long val; int kind; short tag; long extra; };\n\
         __attribute__((noinline)) long walk(struct Node *n) { long s = 0; while (n) { if (n->kind == 3) s += n->tag; s += n->val; n = n->next; } return s; }\n\
         __attribute__((noinline)) long extra(struct Node *n) { return n->extra * 5 + n->val; }\n\
         void _start(void) { walk(0); extra(0); for (;;) {} }\n",
    )
    .unwrap();

    let binary = fixture.0.join("walk");
    assert!(
        Command::new("cc")
            .args(["-O1", "-nostdlib", "-no-pie", "-fno-stack-protector"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    let analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();
    let program = &analysis.program;
    let start = |name: &str| {
        program
            .functions
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .start
    };
    let knowledge = Knowledge::load_at(program, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let request = DecompileRequest::default();
    let plain = request.run(&binary, program, start("walk")).unwrap();
    let table = knowledge.types(program);
    let found = uses::measure(&request, &binary, program, &plain, "a0", &table).unwrap();
    let id = table.next_id();
    let def = uses::structure("Node", id, &found, &table, program.layout).unwrap();
    let offsets: Vec<_> = def.kind.fields().iter().map(|f| f.offset).collect();
    assert_eq!(offsets, [0, 8, 0x10, 0x14], "{def:?}");
    let argument = plain
        .variables
        .iter()
        .find(|v| v.arg_index == Some(0))
        .unwrap()
        .clone();
    let pointer =
        kirin_core::types::TypeExpr::Pointer(Box::new(kirin_core::types::TypeExpr::Named(id)));
    let knowledge = knowledge
        .adopt_type(
            knowledge.revision(),
            program,
            &plain,
            id,
            def,
            &[(argument, "a0".into(), pointer.clone())],
        )
        .unwrap();
    let code = request
        .run_with_knowledge(&binary, program, start("walk"), Some(&knowledge))
        .unwrap()
        .display
        .code;

    assert!(
        code.contains("->field_0x8") && code.contains("->field_0x0"),
        "{code}"
    );

    // After its argument is typed with the structure, auto fill from `extra` adds a field at 0x18.
    let other = request.run(&binary, program, start("extra")).unwrap();
    let argument = other
        .variables
        .iter()
        .find(|v| v.arg_index == Some(0))
        .unwrap()
        .clone();
    let knowledge = knowledge
        .edit_local_type(
            knowledge.revision(),
            program,
            &other,
            &argument,
            "a0",
            Some(&pointer),
        )
        .unwrap();
    let table = knowledge.types(program);
    let found = uses::measure(&request, &binary, program, &other, "a0", &table).unwrap();
    let filled = uses::fill(id, &found, &table, program.layout);
    assert_eq!(filled.added, 1, "{filled:?}");
    assert!(filled.conflicts.is_empty(), "{filled:?}");
    let def = filled.def.unwrap();
    assert!(def.kind.fields().iter().any(|f| f.offset == 0x18));
    let knowledge = knowledge
        .edit_types(
            knowledge.revision(),
            program,
            Action::AddType,
            &[TypeEdit::Set(id, def)],
        )
        .unwrap();
    let code = request
        .run_with_knowledge(&binary, program, start("extra"), Some(&knowledge))
        .unwrap()
        .display
        .code;
    assert!(code.contains("->field_0x18"), "{code}");
}

//
// MARK: Prototype drafts
//

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn prototype_drafts_save_and_undo_as_one_change() {
    use kirin_app::decompile::{DeclarationEdit, declarations};
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-declarations-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("walk.c");
    std::fs::write(
        &source,
        "struct Node { struct Node *next; long val; };\n\
         __attribute__((noinline)) long walk(struct Node *n) { long s = 0; while (n) { s += n->val; n = n->next; } return s; }\n\
         void _start(void) { walk(0); for (;;) {} }\n",
    )
    .unwrap();

    let binary = fixture.0.join("walk");
    assert!(
        Command::new("cc")
            .args(["-O1", "-nostdlib", "-no-pie", "-fno-stack-protector"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    let analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();
    let baseline_program = &analysis.program;
    let walk = baseline_program
        .functions
        .iter()
        .find(|f| f.name == "walk")
        .unwrap()
        .start;
    let knowledge =
        Knowledge::load_at(baseline_program, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let parsed = c::parse(
        "struct Node { struct Node *next; long val; };",
        &knowledge.types(baseline_program),
        baseline_program.layout,
        Provenance::User,
    )
    .unwrap();
    let (id, def) = parsed.types[0].clone();
    let knowledge = knowledge
        .edit_types(
            knowledge.revision(),
            baseline_program,
            Action::AddType,
            &[TypeEdit::Set(id, def)],
        )
        .unwrap();
    let program = ClassificationRequest::default()
        .run(Some(&binary), baseline_program, &knowledge)
        .unwrap()
        .0;
    let request = DecompileRequest::default();
    let before = request
        .run_with_knowledge(&binary, &program, walk, Some(&knowledge))
        .unwrap();
    let region = declarations::regions(&before.display)
        .into_iter()
        .find(|region| region.prototype)
        .expect("the prototype is a region");

    // The declaration text sets the function name, parameter type, and parameter name in one edit.
    let (saved, output) = request
        .edit_declaration(
            &binary,
            &program,
            &knowledge,
            DeclarationEdit {
                baseline: &before.baseline,
                display: &before.display,
                region: &region,
                text: "long sum(struct Node *list)",
            },
        )
        .unwrap();
    let code = &output.display.code;

    assert!(
        code.contains("sum(") && code.contains("list->val") && code.contains("list->next"),
        "edited:\n{code}\n{:?}",
        output.display.warnings
    );
    assert_eq!(saved.undo_label().as_deref(), Some("edit prototype"));

    // Renaming the member `val` in the body renames the field of the structure.
    let saved = {
        use kirin_app::decompile::{MemberRename, members};
        let table = saved.types(&program);
        let found = members::members(&output.display, &table);
        let val = found
            .iter()
            .find(|m| &code[m.range.clone()] == "val")
            .unwrap_or_else(|| panic!("val resolved in:\n{code}\n{found:?}"));
        assert!(found.iter().any(|m| &code[m.range.clone()] == "next"));
        assert!(
            request
                .rename_member(
                    &binary,
                    &program,
                    &saved,
                    MemberRename {
                        baseline: &output.baseline,
                        display: &output.display,
                        owner: val.owner,
                        index: val.index,
                        name: "next",
                    },
                )
                .is_err(),
            "a duplicate field name is refused"
        );
        let (renamed, after) = request
            .rename_member(
                &binary,
                &program,
                &saved,
                MemberRename {
                    baseline: &output.baseline,
                    display: &output.display,
                    owner: val.owner,
                    index: val.index,
                    name: "value",
                },
            )
            .unwrap();
        let renamed_code = &after.display.code;
        assert!(
            renamed_code.contains("list->value") && !renamed_code.contains("->val;"),
            "{renamed_code}"
        );
        assert_eq!(
            renamed.undo_label().as_deref(),
            Some("rename field val to value")
        );
        assert!(
            members::members(&after.display, &renamed.types(&program))
                .iter()
                .any(|m| &renamed_code[m.range.clone()] == "value")
        );
        let restored = renamed.undo(renamed.revision()).unwrap();
        assert_eq!(restored.undo_label().as_deref(), Some("edit prototype"));
        restored
    };
    let undone = saved.undo(saved.revision()).unwrap();

    // One undo takes back the whole edit.
    assert_eq!(undone.undo_label().as_deref(), Some("add type"));
    assert!(undone.signature(&program.location(walk)).is_none());
    let after = request
        .run_with_knowledge(&binary, &program, walk, Some(&undone))
        .unwrap()
        .display;
    assert_eq!(after.code, before.display.code);
}

//
// MARK: Debug info
//

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn debug_info_types_are_edited_where_the_debug_info_uses_them() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-debug-layer-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("list.c");
    std::fs::write(
        &source,
        "struct node { struct node *next; long val; };\n\
         __attribute__((noinline)) long sum(struct node *list) {\n\
           long total = 0;\n\
           while (list) { total += list->val; list = list->next; }\n\
           return total;\n\
         }\n\
         void _start(void) { sum(0); for (;;) {} }\n",
    )
    .unwrap();

    let binary = fixture.0.join("list");
    assert!(
        Command::new("cc")
            .args(["-g", "-O1", "-nostdlib", "-no-pie", "-fno-stack-protector"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    let mut analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();

    // Opening a program stores its debug info as a type layer, so the test does the same.
    analysis.program.debug =
        std::sync::Arc::new(kirin_app::types::debug::layer(&analysis.program, &binary).unwrap());
    let baseline = &analysis.program;
    let sum = baseline
        .functions
        .iter()
        .find(|f| f.name == "sum")
        .unwrap()
        .start;
    let knowledge = Knowledge::load_at(baseline, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let table = knowledge.types(baseline);
    let node = table.by_name("node").expect("node from debug info");
    assert!(node.0 >= kirin_core::types::DERIVED_BASE);

    let request = DecompileRequest::default();
    let decompile = |knowledge: &Knowledge| {
        let program = ClassificationRequest::default()
            .run(Some(&binary), baseline, knowledge)
            .unwrap()
            .0;
        request
            .run_with_knowledge(&binary, &program, sum, Some(knowledge))
            .unwrap()
    };
    let before = decompile(&knowledge);
    let code = &before.display.code;
    assert!(code.contains("->val") && code.contains("->next"), "{code}");

    // Kirin finds the member through the token map of the engine, so its owner is the debug-info
    // type.
    let members = kirin_app::decompile::members::members(&before.display, &table);
    assert!(
        members
            .iter()
            .any(|m| m.owner == node && m.index == 1 && &code[m.range.clone()] == "val"),
        "{code}\n{members:?}"
    );

    // Renaming a field of the debug-info type also changes the prototype that the engine built from
    // the same debug info.
    let mut def = table.get(node).unwrap().clone();
    let kirin_core::types::TypeKind::Struct { fields, .. } = &mut def.kind else {
        panic!("node is a structure");
    };

    fields[1].name = "value".into();
    let edited = knowledge
        .edit_types(
            knowledge.revision(),
            baseline,
            Action::AddType,
            &[TypeEdit::Set(node, def)],
        )
        .unwrap();
    let after = decompile(&edited);
    let code = &after.display.code;

    assert!(
        code.contains("->value") && !code.contains("->val;"),
        "{code}\n{:?}",
        after.display.warnings
    );
    assert!(
        after.display.rejected.is_empty(),
        "{:?}",
        after.display.rejected
    );

    // Renaming the type changes its name in the output.
    let table = edited.types(baseline);
    let mut def = table.get(node).unwrap().clone();
    def.name = "list_node".into();
    let renamed = edited
        .edit_types(
            edited.revision(),
            baseline,
            Action::AddType,
            &[TypeEdit::Set(node, def)],
        )
        .unwrap();
    let after = decompile(&renamed);
    let code = &after.display.code;

    assert!(
        code.contains("list_node *") && code.contains("->value") && !code.contains("(node *"),
        "{code}\n{:?}",
        after.display.warnings
    );

    let table = renamed.types(baseline);
    let members = kirin_app::decompile::members::members(&after.display, &table);

    assert!(
        members
            .iter()
            .any(|m| m.owner == node && &code[m.range.clone()] == "value"),
        "{members:?}"
    );
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn debug_info_bit_fields_resolve_without_an_engine_owner() {
    let fixture = Fixture(
        std::env::temp_dir().join(format!("kirin-debug-bits-{}", kirin_app::scratch::unique())),
    );
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("bits.c");
    std::fs::write(
        &source,
        "struct flags { struct flags *next; unsigned kind : 3; unsigned mark : 1; long weight; };\n\
         __attribute__((noinline)) long probe(struct flags *f) { return f->kind + f->mark + f->weight; }\n\
         void _start(void) { probe(0); for (;;) {} }\n",
    )
    .unwrap();

    let binary = fixture.0.join("bits");
    assert!(
        Command::new("cc")
            .args(["-g", "-O1", "-nostdlib", "-no-pie", "-fno-stack-protector"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    let mut analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();
    analysis.program.debug =
        std::sync::Arc::new(kirin_app::types::debug::layer(&analysis.program, &binary).unwrap());
    let baseline = &analysis.program;
    let probe = baseline
        .functions
        .iter()
        .find(|f| f.name == "probe")
        .unwrap()
        .start;
    let knowledge = Knowledge::load_at(baseline, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let program = ClassificationRequest::default()
        .run(Some(&binary), baseline, &knowledge)
        .unwrap()
        .0;
    let output = DecompileRequest::default()
        .run_with_knowledge(&binary, &program, probe, Some(&knowledge))
        .unwrap();
    let code = &output.display.code;
    let table = knowledge.types(baseline);
    let found: Vec<_> = kirin_app::decompile::members::members(&output.display, &table)
        .into_iter()
        .map(|m| (code[m.range].to_owned(), m.index))
        .collect();

    // `weight` is matched by its token. The bit-fields have no token offset, so they are matched
    // by name alone.
    for (name, index) in [("kind", 1), ("mark", 2), ("weight", 3)] {
        assert!(
            found.contains(&(name.to_owned(), index)),
            "{code}\n{found:?}"
        );
    }
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn unnamed_records_of_one_shape_keep_their_own_fields() {
    let fixture = Fixture(
        std::env::temp_dir().join(format!("kirin-debug-anon-{}", kirin_app::scratch::unique())),
    );
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("regs.c");

    // Both unnamed records are 8 bytes long with two members each, so their shapes match. `y[1].d`
    // checks that each record keeps its own fields.
    std::fs::write(
        &source,
        "struct regs { struct { unsigned a; unsigned b; } x[2]; struct { unsigned c; unsigned d; } y[2]; };\n\
         __attribute__((noinline)) unsigned probe(struct regs *r) { return r->y[1].d; }\n\
         void _start(void) { probe(0); for (;;) {} }\n",
    )
    .unwrap();

    let binary = fixture.0.join("regs");
    assert!(
        Command::new("cc")
            .args(["-g", "-O1", "-nostdlib", "-no-pie", "-fno-stack-protector"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    let mut analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();
    analysis.program.debug =
        std::sync::Arc::new(kirin_app::types::debug::layer(&analysis.program, &binary).unwrap());
    let baseline = &analysis.program;
    let probe = baseline
        .functions
        .iter()
        .find(|f| f.name == "probe")
        .unwrap()
        .start;
    let knowledge = Knowledge::load_at(baseline, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let program = ClassificationRequest::default()
        .run(Some(&binary), baseline, &knowledge)
        .unwrap()
        .0;
    let output = DecompileRequest::default()
        .run_with_knowledge(&binary, &program, probe, Some(&knowledge))
        .unwrap();
    let code = &output.display.code;

    assert!(
        code.contains("y[1].d"),
        "{code}\nengine: {}",
        output.baseline.code
    );
    assert!(
        output.display.rejected.is_empty(),
        "{:?}",
        output.display.rejected
    );
}

/// Renames a global that has a type and a name from debug info and checks the new name in the
/// output.
///
/// The new name also replaces the global in the field accesses of the code.
#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn debug_info_globals_are_renamed_in_the_decompiler() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-debug-global-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("settings.c");
    std::fs::write(
        &source,
        "struct cfg { int level; int mode; long limit; };\n\
         struct cfg settings = { 1, 2, 3 };\n\
         __attribute__((noinline)) long current(void) { return settings.mode + settings.limit; }\n\
         void _start(void) { settings.mode = 4; current(); for (;;) {} }\n",
    )
    .unwrap();

    let binary = fixture.0.join("settings");
    assert!(
        Command::new("cc")
            .args(["-g", "-O1", "-nostdlib", "-no-pie", "-fno-stack-protector"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    let mut analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();
    analysis.program.debug =
        std::sync::Arc::new(kirin_app::types::debug::layer(&analysis.program, &binary).unwrap());
    let program = &analysis.program;
    let current = program
        .functions
        .iter()
        .find(|f| f.name == "current")
        .unwrap()
        .start;
    let (&settings, _) = program
        .debug
        .globals
        .iter()
        .find(|(_, (name, _))| name == "settings")
        .expect("settings from debug info");
    let knowledge = Knowledge::load_at(program, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let request = DecompileRequest::default();
    let before = request
        .run_with_knowledge(&binary, program, current, Some(&knowledge))
        .unwrap();
    let code = &before.display.code;
    assert!(code.contains("settings.mode"), "{code}");

    // Each use of the global is editable, even where the code reads one of its fields.
    let fields = kirin_app::decompile::symbols::fields(&before.display, program);
    let uses: Vec<_> = fields
        .iter()
        .filter(|f| &code[f.range.clone()] == "settings")
        .collect();

    assert!(
        !uses.is_empty() && uses.iter().all(|f| f.address == settings),
        "{code}\n{fields:?}"
    );

    let (knowledge, renamed) = request
        .rename_symbol(
            &binary,
            program,
            &knowledge,
            kirin_app::decompile::SymbolRename {
                baseline: &before.display,
                address: settings,
                name: "prefs",
            },
        )
        .unwrap();

    assert!(
        renamed.display.code.contains("prefs.mode"),
        "{}",
        renamed.display.code
    );

    let after = request
        .run_with_knowledge(&binary, program, current, Some(&knowledge))
        .unwrap();
    let code = &after.display.code;

    assert!(
        code.contains("prefs.mode") && !code.contains("settings"),
        "{code}"
    );
}

//
// MARK: Callee signatures
//

/// Checks that the saved signature of a callee sets the types of arguments that its callers pass
/// and of results that they receive.
///
/// The test follows Ghidra, which propagates a prototype into its callers.
#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn callee_signatures_type_their_callers() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-callee-signatures-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("pair.c");
    std::fs::write(
        &source,
        "struct Pair { long first; long second; };\n\
         struct Pair pool;\n\
         __attribute__((noinline)) long total(struct Pair *p) { return p->first + p->second; }\n\
         __attribute__((noinline)) struct Pair *make(void) { return &pool; }\n\
         __attribute__((noinline)) long build(long x) { struct Pair local; local.first = x; local.second = x * 3; return total(&local); }\n\
         __attribute__((noinline)) long reader(void) { return make()->second; }\n\
         void _start(void) { build(5); reader(); for (;;) {} }\n",
    )
    .unwrap();

    let binary = fixture.0.join("pair");
    assert!(
        Command::new("cc")
            .args(["-O1", "-nostdlib", "-no-pie", "-fno-stack-protector"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    let analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();
    let program = &analysis.program;
    let start = |name: &str| {
        program
            .functions
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .start
    };
    let knowledge = Knowledge::load_at(program, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let parsed = c::parse(
        "struct Pair { long first; long second; };",
        &knowledge.types(program),
        program.layout,
        Provenance::User,
    )
    .unwrap();
    let (id, def) = parsed.types[0].clone();
    let mut knowledge = knowledge
        .edit_types(
            knowledge.revision(),
            program,
            Action::AddType,
            &[TypeEdit::Set(id, def)],
        )
        .unwrap();
    let request = DecompileRequest::default();
    let decompile = |knowledge: &Knowledge, name: &str| {
        request
            .run_with_knowledge(&binary, program, start(name), Some(knowledge))
            .unwrap()
            .display
    };
    let before = (
        decompile(&knowledge, "build"),
        decompile(&knowledge, "reader"),
    );
    assert!(!before.0.code.contains("Pair"), "{}", before.0.code);
    assert!(!before.1.code.contains("second"), "{}", before.1.code);

    for (function, prototype) in [
        ("total", "long total(struct Pair *p);"),
        ("make", "struct Pair *make(void);"),
    ] {
        let signature = c::parse(
            prototype,
            &knowledge.types(program),
            program.layout,
            Provenance::User,
        )
        .unwrap()
        .types
        .into_iter()
        .find_map(|(_, def)| match def.kind {
            kirin_core::types::TypeKind::Function(signature) => Some(signature),
            _ => None,
        })
        .unwrap();
        knowledge = knowledge
            .edit_function(
                knowledge.revision(),
                program,
                start(function),
                None,
                Prototype {
                    signature: Some(Some(signature)),
                    ..Default::default()
                },
                &[],
            )
            .unwrap();
    }

    // `build` builds the argument that `total` receives, and `reader` reads the result of `make`.
    let build = decompile(&knowledge, "build");
    assert!(
        build.code.contains("Pair ") && build.code.contains(".first = "),
        "build:\n{}\n{:?}",
        build.code,
        build.warnings
    );

    let reader = decompile(&knowledge, "reader");
    assert!(
        reader.code.contains("->second"),
        "reader:\n{}\n{:?}",
        reader.code,
        reader.warnings
    );
}
