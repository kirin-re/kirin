//! Decompiler annotation tests.
//!
//! These tests check project annotations from end to end. Each annotation is stored in a project,
//! passed to the engine with the decompile request, and shown in the displayed output.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_analysis::{Cancellation, Engine};
use kirin_app::{decompile::DecompileRequest, knowledge::Knowledge};
use std::{path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn project_annotations_reapply_with_fresh_mappings_and_explain_rejections() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-annotations-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("source.S");
    let binary = fixture.0.join("example");

    std::fs::write(
        &source,
        include_str!("../../kirin-analysis/tests/fixtures/example.S"),
    )
    .unwrap();

    assert!(
        Command::new("cc")
            .args(["-nostdlib", "-no-pie", "-Wl,--build-id=none"])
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
    let function = program
        .functions
        .iter()
        .find(|f| f.name == "helper")
        .unwrap();
    let request = DecompileRequest::default();
    let baseline = request.run(&binary, program, function.start).unwrap();
    let variable = baseline
        .variables
        .iter()
        .find(|v| v.arg_index == Some(0))
        .unwrap();
    let path = fixture.0.join("project.kirin");
    let knowledge = Knowledge::load_at(program, Some(&binary), path.clone()).unwrap();
    let (knowledge, renamed) = request
        .rename_local(
            &binary,
            program,
            &knowledge,
            kirin_app::decompile::LocalRename {
                baseline: &baseline,
                variable,
                selector: "a0",
                name: "input_value",
            },
        )
        .unwrap();

    assert!(renamed.display.code.contains("input_value"));
    assert!(
        request
            .rename_local(
                &binary,
                program,
                &knowledge,
                kirin_app::decompile::LocalRename {
                    baseline: &baseline,
                    variable,
                    selector: "a0",
                    name: "two words"
                }
            )
            .is_err()
    );
    assert_eq!(
        Knowledge::load_at(program, Some(&binary), path.clone())
            .unwrap()
            .revision(),
        1,
        "an engine rejection must not commit a project transaction"
    );

    let (knowledge, _) = request
        .edit_comment(
            &binary,
            program,
            &knowledge,
            kirin_app::decompile::CommentEdit {
                baseline: &baseline,
                address: function.start,
                text: "Check input\nKeep both paths",
            },
        )
        .unwrap();
    let reopened = Knowledge::load_at(program, Some(&binary), path.clone()).unwrap();
    let output = request
        .run_with_knowledge(&binary, program, function.start, Some(&reopened))
        .unwrap();
    assert!(output.baseline.code.contains("int a0"));
    assert!(!output.baseline.code.contains("Check input"));
    assert!(output.display.code.contains("input_value"));
    assert!(output.display.code.contains("Check input"));
    assert!(output.display.code.contains("Keep both paths"));
    assert_eq!(output.display.comments.len(), 1);
    let comment = &output.display.comments[0];
    assert_eq!(comment.address, function.start);
    // The second line of a multiline comment is indented to the column of the comment in the code.
    // Reading the comment back removes that indent.
    assert!(
        output.display.code[comment.range.clone()].contains("\n "),
        "{}",
        output.display.code
    );
    assert_eq!(
        shown_comment(&output.display, 0),
        "Check input\nKeep both paths"
    );
    assert_eq!(
        output
            .display
            .addresses_for_selection(comment.range.clone()),
        [function.start]
    );

    let mapped = output
        .display
        .mappings
        .iter()
        .find(|m| m.addresses.contains(&function.start))
        .unwrap();
    let line = output.display.line_range(mapped.line).unwrap();

    assert!(
        output.display.code[line].contains("if (input_value)"),
        "multiline comments must not leave instruction mappings on comment text"
    );

    for (code, selector) in [(&output.baseline, "a0"), (&output.display, "input_value")] {
        let fields = kirin_app::decompile::fields::local_fields(code).unwrap();
        assert_eq!(
            fields.len(),
            2,
            "parameter declaration and its conditional use"
        );
        assert!(fields.iter().all(|field| field.selector == "a0"
            && &code.code[field.range.clone()] == selector
            && code.variables[field.variable].arg_index == Some(0)));
    }

    assert!(
        output
            .display
            .mappings
            .iter()
            .all(|m| output.display.line_range(m.line).is_some())
    );

    let undone = knowledge.undo(2).unwrap();
    let output = request
        .run_with_knowledge(&binary, program, function.start, Some(&undone))
        .unwrap();
    assert!(output.display.code.contains("input_value"));
    assert!(!output.display.code.contains("Check input"));
    assert!(
        undone
            .edit_local_name(3, program, &baseline, variable, "a0", "two words")
            .is_err()
    );

    // An invalid annotation is written straight to storage without input validation. The test can
    // then check that a rejected saved record can be recovered.
    let mut store = kirin_project::Store::open(&path).unwrap();
    let key = kirin_project::AssertionKey {
        location: baseline.function.clone(),
        property: "annotation.local-name.a0".into(),
    };
    let before = store.assertion(&key).unwrap();
    let mut after = before.clone().unwrap();
    let mut record: serde_json::Value = serde_json::from_str(&after.value).unwrap();
    record["name"] = "two words".into();
    after.value = serde_json::to_string(&record).unwrap();
    store
        .commit(
            3,
            kirin_project::Transaction {
                label: "Invalid identifier".into(),
                changes: vec![kirin_project::Change {
                    key,
                    before,
                    after: Some(after),
                }],
            },
        )
        .unwrap();

    let rejected = Knowledge::load_at(program, Some(&binary), path.clone()).unwrap();
    let output = request
        .run_with_knowledge(&binary, program, function.start, Some(&rejected))
        .unwrap();
    assert_eq!(output.display.code, output.baseline.code);
    assert!(
        output
            .display
            .warnings
            .iter()
            .any(|w| w.contains("Saved local label"))
    );

    // The rejected record is kept in the project so that it can be corrected.
    assert_eq!(
        rejected.local_names(&baseline.function).unwrap()[0].name,
        "two words"
    );

    let clean = rejected
        .edit_local_name(rejected.revision(), program, &baseline, variable, "a0", "")
        .unwrap();
    let (commented, _) = request
        .edit_comment(
            &binary,
            program,
            &clean,
            kirin_app::decompile::CommentEdit {
                baseline: &baseline,
                address: function.start,
                text: "Transient note",
            },
        )
        .unwrap();
    let (removed, output) = request
        .edit_comment(
            &binary,
            program,
            &commented,
            kirin_app::decompile::CommentEdit {
                baseline: &baseline,
                address: function.start,
                text: "",
            },
        )
        .unwrap();

    assert!(output.display.comments.is_empty());
    assert!(!output.display.code.contains("Transient note"));
    assert!(
        removed
            .value(
                &program.location(function.start),
                kirin_app::knowledge::Property::Comment
            )
            .is_none()
    );

    let restored = removed.undo(removed.revision()).unwrap();
    assert_eq!(
        restored.value(
            &program.location(function.start),
            kirin_app::knowledge::Property::Comment
        ),
        Some("Transient note")
    );
    assert!(
        request
            .rename_function(&binary, program, &restored, &baseline, "a0")
            .is_err()
    );
    assert_eq!(
        Knowledge::load_at(program, Some(&binary), path.clone())
            .unwrap()
            .revision(),
        restored.revision()
    );

    let (labeled, _) = request
        .rename_function(&binary, program, &restored, &baseline, "read_line.part.0")
        .unwrap();

    assert!(
        request
            .rename_function(&binary, program, &labeled, &baseline, "bad\nlabel")
            .is_err()
    );

    let unchanged = Knowledge::load_at(program, Some(&binary), path.clone()).unwrap();
    assert_eq!(unchanged.revision(), labeled.revision());
    assert_eq!(
        unchanged.value(&baseline.function, kirin_app::knowledge::Property::Name),
        Some("read_line.part.0")
    );

    let output = request
        .run_with_knowledge(&binary, program, function.start, Some(&labeled))
        .unwrap();
    assert_eq!(output.baseline.name, "helper");
    assert_eq!(output.display.name, "read_line.part.0");
    let caller = program
        .functions
        .iter()
        .find(|function| function.name == "_start")
        .unwrap();
    let caller_output = request
        .run_with_knowledge(&binary, program, caller.start, Some(&labeled))
        .unwrap();
    assert!(caller_output.baseline.code.contains("helper("));
    assert!(
        caller_output.display.code.contains("read_line.part.0("),
        "{}",
        caller_output.display.code
    );
    assert!(!caller_output.display.code.contains("helper("));
    assert!(output.display.code.contains("read_line.part.0(int a0)"));
    assert!(output.baseline.code.contains("helper(int a0)"));
    let comment = &output.display.comments[0];
    assert_eq!(
        &output.display.code[comment.range.clone()],
        "Transient note"
    );
    assert_eq!(
        kirin_app::decompile::fields::local_fields(&output.display)
            .unwrap()
            .len(),
        2
    );

    let invalid = labeled
        .edit(
            labeled.revision(),
            program,
            baseline.function.clone(),
            kirin_app::knowledge::Property::Name,
            "a0".into(),
        )
        .unwrap();
    let output = request
        .run_with_knowledge(&binary, program, function.start, Some(&invalid))
        .unwrap();
    assert_eq!(output.display.name, "helper");
    assert!(
        output
            .display
            .warnings
            .iter()
            .any(|warning| warning.contains("Saved function label was not applied"))
    );

    let (headed, output) = request
        .edit_function_comment(
            &binary,
            program,
            &invalid,
            &baseline,
            "Function overview\nSecond line",
        )
        .unwrap();

    assert!(
        output
            .display
            .code
            .starts_with("/* Function overview\nSecond line */\n")
    );
    assert!(output.display.code.contains("Transient note"));
    assert_eq!(output.display.comments.len(), 2);
    assert_eq!(
        output.display.comments[0].kind,
        kirin_core::decompiler::CommentKind::Function
    );

    let mapped = output
        .display
        .mappings
        .iter()
        .find(|m| m.addresses.contains(&function.start))
        .unwrap();

    assert!(
        output.display.code[output.display.line_range(mapped.line).unwrap()].contains("if (a0)")
    );

    let reopened = Knowledge::load_at(program, Some(&binary), path.clone()).unwrap();
    assert_eq!(
        reopened.value(
            &baseline.function,
            kirin_app::knowledge::Property::FunctionComment
        ),
        Some("Function overview\nSecond line")
    );

    let (removed, output) = request
        .edit_function_comment(&binary, program, &headed, &baseline, "")
        .unwrap();

    assert!(!output.display.code.contains("Function overview"));
    assert!(output.display.code.contains("Transient note"));
    let restored = removed.undo(removed.revision()).unwrap();
    assert_eq!(
        restored.value(
            &baseline.function,
            kirin_app::knowledge::Property::FunctionComment
        ),
        Some("Function overview\nSecond line")
    );
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn local_comments_survive_engine_renames_and_reopen() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-local-comments-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("source.c");
    let binary = fixture.0.join("example");

    std::fs::write(&source, "__attribute__((noinline)) long calculate(long a) { long sum = 0; for(long i = 0; i < a; i++) sum += i * 3; return sum; } int main(void) { return calculate(8); }").unwrap();
    assert!(
        Command::new("cc")
            .args(["-O0", "-fno-pie", "-no-pie", "-Wl,--build-id=none"])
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
    let function = program
        .functions
        .iter()
        .find(|function| function.name == "calculate")
        .unwrap();
    let request = DecompileRequest::default();
    let baseline = request.run(&binary, program, function.start).unwrap();
    let field = kirin_app::decompile::fields::local_comment_fields(&baseline)
        .unwrap()
        .remove(0);
    let variable = &baseline.variables[field.variable];
    let path = fixture.0.join("project.kirin");
    let knowledge = Knowledge::load_at(program, Some(&binary), path.clone()).unwrap();
    let (knowledge, output) = request
        .edit_local_comment(
            &binary,
            program,
            &knowledge,
            kirin_app::decompile::LocalCommentEdit {
                baseline: &baseline,
                variable,
                selector: &field.selector,
                text: "Loop index\nCounts iterations",
            },
        )
        .unwrap();

    assert_eq!(
        shown_comment(&output.display, 0),
        "Loop index\nCounts iterations"
    );
    assert!(
        !kirin_app::decompile::fields::local_fields(&output.display)
            .unwrap()
            .is_empty()
    );

    let (knowledge, output) = request
        .rename_local(
            &binary,
            program,
            &knowledge,
            kirin_app::decompile::LocalRename {
                baseline: &baseline,
                variable,
                selector: &field.selector,
                name: "index",
            },
        )
        .unwrap();

    assert!(output.display.code.contains("index"));
    assert_eq!(
        shown_comment(&output.display, 0),
        "Loop index\nCounts iterations"
    );

    let loaded = Knowledge::load_at(program, Some(&binary), path).unwrap();
    let output = request
        .run_with_knowledge(&binary, program, function.start, Some(&loaded))
        .unwrap();

    assert_eq!(
        shown_comment(&output.display, 0),
        "Loop index\nCounts iterations"
    );

    let (removed, output) = request
        .edit_local_comment(
            &binary,
            program,
            &knowledge,
            kirin_app::decompile::LocalCommentEdit {
                baseline: &baseline,
                variable,
                selector: &field.selector,
                text: "",
            },
        )
        .unwrap();

    assert!(output.display.comments.is_empty());
    assert!(output.display.code.contains("index"));
    let restored = removed.undo(removed.revision()).unwrap();
    assert_eq!(
        restored.local_comments(&baseline.function).unwrap()[0].text,
        "Loop index\nCounts iterations"
    );
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn call_and_global_edits_keep_caller_context_and_reapply_labels() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-external-labels-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("source.S");
    let binary = fixture.0.join("example");

    std::fs::write(
        &source,
        include_str!("../../kirin-analysis/tests/fixtures/example.S"),
    )
    .unwrap();

    assert!(
        Command::new("cc")
            .args(["-nostdlib", "-no-pie", "-Wl,--build-id=none"])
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
    let caller = program
        .functions
        .iter()
        .find(|function| function.name == "_start")
        .unwrap()
        .start;
    let callee = program
        .functions
        .iter()
        .find(|function| function.name == "helper")
        .unwrap()
        .start;
    let request = DecompileRequest::default();
    let baseline = request.run(&binary, program, caller).unwrap();
    let path = fixture.0.join("project.kirin");
    let knowledge = Knowledge::load_at(program, Some(&binary), path.clone()).unwrap();
    let fields = kirin_app::decompile::symbols::fields(&baseline, program);
    let global = fields
        .iter()
        .find(|field| baseline.code[field.range.clone()].starts_with("dat_"))
        .unwrap()
        .address;
    let string = fields
        .iter()
        .find(|field| baseline.code[field.range.clone()].starts_with("s_"))
        .unwrap()
        .address;
    let rename = |knowledge: &Knowledge, address, name| {
        request.rename_symbol(
            &binary,
            program,
            knowledge,
            kirin_app::decompile::SymbolRename {
                baseline: &baseline,
                address,
                name,
            },
        )
    };
    let (knowledge, output) = rename(&knowledge, callee, "classify_input").unwrap();

    assert_eq!(output.display.function.virtual_address, caller);
    assert!(output.display.code.contains("classify_input("));
    assert!(output.baseline.code.contains("helper("));
    let (knowledge, output) = rename(&knowledge, global, "output_buffer").unwrap();
    assert!(output.display.code.contains("output_buffer ="));
    assert!(output.display.code.contains("classify_input("));
    let (knowledge, output) = rename(&knowledge, string, "message_text").unwrap();
    assert!(output.display.code.contains("message_text[0]"));
    assert!(
        kirin_app::decompile::symbols::fields(&output.display, program)
            .iter()
            .any(|field| field.address == string
                && &output.display.code[field.range.clone()] == "message_text")
    );
    assert!(rename(&knowledge, callee, "output_buffer").is_err());
    assert_eq!(
        Knowledge::load_at(program, Some(&binary), path.clone())
            .unwrap()
            .revision(),
        knowledge.revision()
    );

    let (knowledge, output) = rename(&knowledge, global, "result_storage").unwrap();
    assert!(output.display.code.contains("result_storage ="));
    let loaded = Knowledge::load_at(program, Some(&binary), path).unwrap();
    let output = request
        .run_with_knowledge(&binary, program, caller, Some(&loaded))
        .unwrap();

    assert!(
        output
            .display
            .code
            .contains("result_storage = message_text[0]")
    );

    let target = request
        .run_with_knowledge(&binary, program, callee, Some(&loaded))
        .unwrap();
    assert_eq!(target.display.name, "classify_input");
    let undone = knowledge.undo(knowledge.revision()).unwrap();
    assert_eq!(
        undone.value(
            &program.location(global),
            kirin_app::knowledge::Property::Name
        ),
        Some("output_buffer")
    );
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn compiler_suffixes_resolve_in_original_output_and_remain_editable() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-native-identifiers-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("source.S");
    let binary = fixture.0.join("example");

    std::fs::write(&source, include_str!("fixtures/identifiers/fixture.S")).unwrap();
    assert!(
        Command::new("cc")
            .args(["-nostdlib", "-no-pie", "-Wl,--build-id=none"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    let program = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap()
        .program;
    let caller = program
        .functions
        .iter()
        .find(|function| function.name == "_start")
        .unwrap()
        .start;
    let callee = program
        .functions
        .iter()
        .find(|function| function.name == "read_line.part.0")
        .unwrap()
        .start;
    let request = DecompileRequest::default();
    let knowledge =
        Knowledge::load_at(&program, Some(&binary), fixture.0.join("project.kirin")).unwrap();
    let baseline = request.run(&binary, &program, callee).unwrap();
    let declaration = kirin_app::decompile::labels::declaration_name(&baseline).unwrap();
    assert_eq!(&baseline.code[declaration], "read_line.part.0");
    let locals = kirin_app::decompile::fields::local_fields(&baseline).unwrap();
    assert_eq!(locals.len(), 2);
    let caller_baseline = request.run(&binary, &program, caller).unwrap();
    let fields = kirin_app::decompile::symbols::fields(&caller_baseline, &program);
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].address, callee);
    assert_eq!(
        &caller_baseline.code[fields[0].range.clone()],
        "read_line.part.0"
    );

    let (knowledge, output) = request
        .rename_symbol(
            &binary,
            &program,
            &knowledge,
            kirin_app::decompile::SymbolRename {
                baseline: &caller_baseline,
                address: callee,
                name: "module::読み込み.cold",
            },
        )
        .unwrap();

    assert_eq!(output.display.function.virtual_address, caller);
    let fields = kirin_app::decompile::symbols::fields(&output.display, &program);
    assert_eq!(
        &output.display.code[fields[0].range.clone()],
        "module::読み込み.cold"
    );

    let reopened = request
        .run_with_knowledge(&binary, &program, callee, Some(&knowledge))
        .unwrap();
    assert_eq!(reopened.display.name, "module::読み込み.cold");
    assert_eq!(
        kirin_app::decompile::fields::local_fields(&reopened.display)
            .unwrap()
            .len(),
        2
    );

    let field = &locals[0];
    let (knowledge, renamed_local) = request
        .rename_local(
            &binary,
            &program,
            &knowledge,
            kirin_app::decompile::LocalRename {
                baseline: &baseline,
                variable: &baseline.variables[field.variable],
                selector: &field.selector,
                name: "input.part.0::値",
            },
        )
        .unwrap();

    assert_eq!(renamed_local.display.name, "module::読み込み.cold");
    assert!(
        kirin_app::decompile::fields::local_fields(&renamed_local.display)
            .unwrap()
            .iter()
            .all(|field| &renamed_local.display.code[field.range.clone()] == "input.part.0::値")
    );
    assert_eq!(renamed_local.display.variables, baseline.variables);
    let (_, reedited) = request
        .rename_local(
            &binary,
            &program,
            &knowledge,
            kirin_app::decompile::LocalRename {
                baseline: &renamed_local.baseline,
                variable: &baseline.variables[field.variable],
                selector: &field.selector,
                name: "input::改訂",
            },
        )
        .unwrap();
    let fields = kirin_app::decompile::fields::local_fields(&reedited.display).unwrap();
    assert_eq!(fields.len(), 2);
    assert!(fields.iter().all(|local| local.selector == field.selector
        && &reedited.display.code[local.range.clone()] == "input::改訂"));
}

// Returns the text of the comment at `index` as the comment editor shows it.
fn shown_comment(output: &kirin_core::decompiler::DecompilerOutput, index: usize) -> String {
    let range = output.comments[index].range.clone();
    let column = kirin_app::decompile::fields::comment_column(&output.code, range.clone());
    kirin_app::decompile::fields::unindent_comment(&output.code[range], column)
}
