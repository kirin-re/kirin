//! End-to-end: a user type applied to a global reaches the decompiler.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_application::{
    classification::ClassificationRequest,
    decompile::DecompileRequest,
    knowledge::{Knowledge, types::TypeEdit},
    types::{c, suggest},
};
use kirin_domain::{data::DataType, types::Provenance};
use kirin_kuna::{Cancellation, Kuna};
use std::{path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires pinned Kuna and an x86-64 C toolchain"]
fn typed_globals_decompile_with_their_field_names() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-user-types-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )));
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
    let analysis = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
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
            "Define Config",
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
#[ignore = "requires pinned Kuna and an x86-64 C toolchain"]
fn local_types_and_signatures_name_fields() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-signatures-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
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
    let analysis = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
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
            "Define Node",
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
        kirin_domain::types::TypeExpr::Pointer(Box::new(kirin_domain::types::TypeExpr::Named(id)));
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

    // A signature names the parameter as well.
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
        kirin_domain::types::TypeKind::Function(signature) => Some(signature),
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
        .edit_signature(knowledge.revision() + 1, &program, walk, Some(&signature))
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

#[test]
#[ignore = "requires pinned Kuna and an x86-64 C toolchain"]
fn recovered_records_adopt_and_rename_fields() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-adopt-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("rec.c");
    // Straight-line reads: the engine declines a pointer that reaches a phi.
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
    let analysis = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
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
    // Naming a field reaches the decompiler through the adopted local type.
    if let kirin_domain::types::TypeKind::Struct { fields, .. } = &mut def.kind {
        fields.iter_mut().find(|f| f.offset == 0).unwrap().name = "kind".into();
    }
    let knowledge = knowledge
        .edit_types(
            knowledge.revision(),
            program,
            "Name kind",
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
    // Once adopted, score's record is offered only as already applied, and
    // weigh, which reads a subset of it, is offered the same type.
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
    assert_eq!(knowledge.undo_label(), Some("Use type score_rec0"));
    // A second field renamed: both functions read both names.
    let mut def = knowledge.types(program).get(id).unwrap().clone();
    if let kirin_domain::types::TypeKind::Struct { fields, .. } = &mut def.kind {
        fields.iter_mut().find(|f| f.offset == 0x10).unwrap().name = "size".into();
    }
    let knowledge = knowledge
        .edit_types(
            knowledge.revision(),
            program,
            "Name size",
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

/// T6 acceptance on an installed binary (`KIRIN_INSTALLED_BINARY`, default
/// `/usr/bin/ls`): adopt a recovered record, apply it where other functions
/// read part of it, rename two fields and read the names in each.
#[test]
#[ignore = "requires pinned Kuna and an installed binary; decompiles many functions"]
fn installed_binary_records_share_adopted_names() {
    let binary = PathBuf::from(
        std::env::var("KIRIN_INSTALLED_BINARY").unwrap_or_else(|_| "/usr/bin/ls".into()),
    );
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-installed-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let analysis = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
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
    // Rename the first two fields every user reads.
    let mut def = knowledge.types(program).get(id).unwrap().clone();
    let renamed: Vec<(String, String)> = {
        let kirin_domain::types::TypeKind::Struct { fields, .. } = &mut def.kind else {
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
            "Rename fields",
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

/// T6 levels 2 and 3: create a structure from a loop walker's uses (the
/// engine makes no record for a pointer through a phi), then auto fill it
/// from another function that reads a field the first never touches.
#[test]
#[ignore = "requires pinned Kuna and an x86-64 C toolchain"]
fn structures_from_uses_and_auto_fill() {
    use kirin_application::types::uses;
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-uses-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )));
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
    let analysis = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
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
        kirin_domain::types::TypeExpr::Pointer(Box::new(kirin_domain::types::TypeExpr::Named(id)));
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

    // Auto fill from `extra`, typed with the structure, adds `extra` at 0x18.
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
            "Auto fill",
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

#[test]
#[ignore = "requires pinned Kuna and an x86-64 C toolchain"]
fn prototype_drafts_save_and_undo_as_one_change() {
    use kirin_application::decompile::{DeclarationEdit, declarations};
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-declarations-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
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
    let analysis = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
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
            "Define Node",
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
    // Name, parameter type and parameter name in one edit.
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
    assert_eq!(saved.undo_label(), Some("Edit prototype"));

    // A member read in the body renames the structure's field.
    let saved = {
        use kirin_application::decompile::{MemberRename, members};
        let table = saved.types(&program);
        let found = members::members(&output.display, &table, program.layout);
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
        assert_eq!(renamed.undo_label(), Some("Rename field val to value"));
        assert!(
            members::members(&after.display, &renamed.types(&program), program.layout)
                .iter()
                .any(|m| &renamed_code[m.range.clone()] == "value")
        );
        let restored = renamed.undo(renamed.revision()).unwrap();
        assert_eq!(restored.undo_label(), Some("Edit prototype"));
        restored
    };
    let undone = saved.undo(saved.revision()).unwrap();
    // One undo takes back the whole edit.
    assert_eq!(undone.undo_label(), Some("Define Node"));
    assert!(undone.signature(&program.location(walk)).is_none());
    let after = request
        .run_with_knowledge(&binary, &program, walk, Some(&undone))
        .unwrap()
        .display;
    assert_eq!(after.code, before.display.code);
}

#[test]
#[ignore = "requires pinned Kuna and an x86-64 C toolchain"]
fn debug_info_types_are_edited_where_the_debug_info_uses_them() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-debug-layer-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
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
    let mut analysis = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
        .unwrap();
    // What opening the program does: the debug info becomes a type layer.
    analysis.program.debug = std::sync::Arc::new(
        kirin_application::types::debug::layer(&analysis.program, &binary).unwrap(),
    );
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
    assert!(node.0 >= kirin_domain::types::DERIVED_BASE);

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
    // The engine's token map names the debug type's fields.
    let members =
        kirin_application::decompile::members::members(&before.display, &table, baseline.layout);
    assert!(
        members
            .iter()
            .any(|m| m.owner == node && m.index == 1 && &code[m.range.clone()] == "val"),
        "{code}\n{members:?}"
    );

    // Renaming a field of the debug-info type reaches the prototype the
    // engine built from the same debug info.
    let mut def = table.get(node).unwrap().clone();
    let kirin_domain::types::TypeKind::Struct { fields, .. } = &mut def.kind else {
        panic!("node is a structure");
    };
    fields[1].name = "value".into();
    let edited = knowledge
        .edit_types(
            knowledge.revision(),
            baseline,
            "Edit struct node",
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

    // Renaming the type itself: the engine still adopts it under its
    // debug-info name, and the output reads the new one.
    let table = edited.types(baseline);
    let mut def = table.get(node).unwrap().clone();
    def.name = "list_node".into();
    let renamed = edited
        .edit_types(
            edited.revision(),
            baseline,
            "Rename struct node",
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
    let members =
        kirin_application::decompile::members::members(&after.display, &table, baseline.layout);
    assert!(
        members
            .iter()
            .any(|m| m.owner == node && &code[m.range.clone()] == "value"),
        "{members:?}"
    );
}

#[test]
#[ignore = "requires pinned Kuna and an x86-64 C toolchain"]
fn debug_info_bit_fields_resolve_without_an_engine_owner() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-debug-bits-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )));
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
    let mut analysis = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
        .unwrap();
    analysis.program.debug = std::sync::Arc::new(
        kirin_application::types::debug::layer(&analysis.program, &binary).unwrap(),
    );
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
    let found: Vec<_> =
        kirin_application::decompile::members::members(&output.display, &table, baseline.layout)
            .into_iter()
            .map(|m| (code[m.range].to_owned(), m.index))
            .collect();
    // `weight` from its token; the bit-fields from the text.
    for (name, index) in [("kind", 1), ("mark", 2), ("weight", 3)] {
        assert!(
            found.contains(&(name.to_owned(), index)),
            "{code}\n{found:?}"
        );
    }
}

#[test]
#[ignore = "requires pinned Kuna and an x86-64 C toolchain"]
fn unnamed_records_of_one_shape_keep_their_own_fields() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-debug-anon-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("regs.c");
    // Both unnamed records are 8 bytes of two members: Kuna gives both the
    // first one's layout unless Kirin declares `regs`.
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
    let mut analysis = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
        .unwrap();
    analysis.program.debug = std::sync::Arc::new(
        kirin_application::types::debug::layer(&analysis.program, &binary).unwrap(),
    );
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

/// A global the debug info types and names is renamed where the decompiler
/// reads it, inside its fields too, and the new name reaches the engine.
#[test]
#[ignore = "requires pinned Kuna and an x86-64 C toolchain"]
fn debug_info_globals_are_renamed_in_the_decompiler() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-debug-global-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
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
    let mut analysis = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
        .unwrap();
    analysis.program.debug = std::sync::Arc::new(
        kirin_application::types::debug::layer(&analysis.program, &binary).unwrap(),
    );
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
    // Every use of the global is editable, though the code reads its fields.
    let fields =
        kirin_application::decompile::symbols::fields(&before.display, program, &knowledge);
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
            kirin_application::decompile::SymbolRename {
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

/// A callee's saved signature types what its callers pass it and receive
/// from it, as Ghidra propagates a prototype into its callers.
#[test]
#[ignore = "requires pinned Kuna and an x86-64 C toolchain"]
fn callee_signatures_type_their_callers() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-callee-signatures-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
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
    let analysis = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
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
            "Define Pair",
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
            kirin_domain::types::TypeKind::Function(signature) => Some(signature),
            _ => None,
        })
        .unwrap();
        knowledge = knowledge
            .edit_signature(
                knowledge.revision(),
                program,
                start(function),
                Some(&signature),
            )
            .unwrap();
    }
    // An argument the caller builds, and a result it reads.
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
