//! Tests of Display As on decompiled constants.
//!
//! Display As is a feature of Binary Ninja with the same name.
//!
//! A constant can be shown in a format, as the member names of an enumeration, or in the default
//! form. With the default, the decompiler chooses how to show the value. The members of a flag
//! enumeration are joined with `|`, and a complement is written with `~`.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_analysis::{Cancellation, Engine};
use kirin_app::knowledge::action::Action;
use kirin_app::{
    decompile::{ConstantDisplayEdit, Decompilation, DecompileRequest},
    knowledge::Knowledge,
};
use kirin_core::decompiler::DisplayAs;
use std::{path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn constants_display_as_formats_and_enumerations() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-constant-display-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("fixture.c");
    let binary = fixture.0.join("fixture.so");

    std::fs::write(
        &source,
        "enum mode { READ = 1, WRITE = 2, EXEC = 4 };\n\
         enum mode current;\n\
         extern int sys(int, int);\n\
         int open_it(int fd) { return sys(fd, READ | WRITE) + sys(fd, 100) + sys(fd, 65); }\n\
         int mask(int x) { return x & ~EXEC; }\n\
         int pick(void *p) { return ((int *)p)[3] + ((int *)p)[13]; }\n",
    )
    .unwrap();

    assert!(
        Command::new("cc")
            .args(["-O1", "-g", "-shared", "-fPIC", "-Wl,--build-id=none"])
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
    let start = |name: &str| {
        program
            .functions
            .iter()
            .find(|function| function.name == name)
            .unwrap()
            .start
    };
    let knowledge =
        Knowledge::load_at(&program, Some(&binary), fixture.0.join("project.kirin")).unwrap();

    // Defines a user enumeration, matching the Types panel.
    let parsed = kirin_app::types::c::parse(
        "enum mode { READ = 1, WRITE = 2, EXEC = 4 };",
        &knowledge.types(&program),
        program.layout,
        kirin_core::types::Provenance::User,
    )
    .unwrap();
    let (mode, mut def) = parsed.types[0].clone();

    if let kirin_core::types::TypeKind::Enum { ref mut flags, .. } = def.kind {
        *flags = true;
    }

    let knowledge = knowledge
        .edit_types(
            knowledge.revision(),
            &program,
            Action::AddType,
            &[kirin_app::knowledge::types::TypeEdit::Set(mode, def)],
        )
        .unwrap();
    let request = DecompileRequest::default();
    let decompile = |knowledge: &Knowledge, name: &str| {
        request
            .run_with_knowledge(&binary, &program, start(name), Some(knowledge))
            .unwrap()
    };
    let constant = |output: &Decompilation, text: &str| {
        output
            .display
            .tokens
            .iter()
            .find(|t| &output.display.code[t.range.clone()] == text)
            .and_then(|t| t.constant)
            .unwrap_or_else(|| panic!("no constant {text} in {}", output.display.code))
    };
    let display = |knowledge: &Knowledge, output: &Decompilation, text: &str, display| {
        request
            .display_constant(
                &binary,
                &program,
                knowledge,
                ConstantDisplayEdit {
                    baseline: &output.baseline,
                    constant: constant(output, text),
                    display,
                },
            )
            .unwrap()
    };
    let first = decompile(&knowledge, "open_it");
    let (knowledge, output) = display(&knowledge, &first, "100", Some(DisplayAs::Binary));

    assert!(
        output.display.code.contains("0b01100100"),
        "{}",
        output.display.code
    );

    // Shows 0x41 as a character literal, which C types as an int. The output remains valid C.
    let (knowledge, output) = display(&knowledge, &output, "0x41", Some(DisplayAs::Character));
    assert!(
        output.display.code.contains("'A'"),
        "{}",
        output.display.code
    );

    let (knowledge, output) = display(&knowledge, &output, "3", Some(DisplayAs::Enumeration(mode)));
    let code = &output.display.code;

    assert!(
        code.contains("READ | WRITE") && code.contains("0b01100100"),
        "{code}"
    );

    // Showing 3 as WRITE leaves the constant's value unchanged.
    assert_eq!(constant(&output, "WRITE").value, 3);

    // 0xfffffffb is the complement of EXEC. The output spells it with `~`.
    let masked = decompile(&knowledge, "mask");
    let (knowledge, output) = display(
        &knowledge,
        &masked,
        "0xfffffffb",
        Some(DisplayAs::Enumeration(mode)),
    );

    assert!(
        output.display.code.contains("~EXEC"),
        "{}",
        output.display.code
    );

    // Showing 100 as mode is refused, because mode has no member with that value.
    let named = decompile(&knowledge, "open_it");
    let refused = request.display_constant(
        &binary,
        &program,
        &knowledge,
        ConstantDisplayEdit {
            baseline: &named.baseline,
            constant: constant(&named, "0b01100100"),
            display: Some(DisplayAs::Enumeration(mode)),
        },
    );
    assert!(refused.is_err());

    // The decompiler reads the byte offset `p + 0x34` as `int`s and writes it as the index 13.
    // A format can be set for that index too. The format is still applied when the function is
    // decompiled again.
    let picked = decompile(&knowledge, "pick");
    let (knowledge, output) = display(&knowledge, &picked, "0xd", Some(DisplayAs::Decimal));

    assert!(
        output.display.code.contains("((int *)p)[13]"),
        "{}",
        output.display.code
    );
    assert!(
        decompile(&knowledge, "pick")
            .display
            .code
            .contains("((int *)p)[13]")
    );

    // Clearing the format lets the decompiler choose again. Undoing that edit restores the
    // enumeration names.
    let (knowledge, output) = display(&knowledge, &named, "WRITE", None);
    assert!(
        output.display.code.contains("sys(fd,3)") || output.display.code.contains(",3)"),
        "{}",
        output.display.code
    );

    let undone = knowledge.undo(knowledge.revision()).unwrap();
    assert!(
        decompile(&undone, "open_it")
            .display
            .code
            .contains("READ | WRITE")
    );
    assert!(
        output
            .display
            .warnings
            .iter()
            .all(|w| !w.contains("constant")),
        "{:?}",
        output.display.warnings
    );
}
