//! Display As on decompiled constants (Binary Ninja's terms): a format, an
//! enumeration's member names (flags joined, a complement after `~`), and
//! Default to let the decompiler choose again.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_analysis::{Cancellation, Kuna};
use kirin_application::{
    decompile::{ConstantDisplayEdit, Decompilation, DecompileRequest},
    knowledge::Knowledge,
};
use kirin_model::decompiler::DisplayAs;
use std::{path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires pinned Kuna and an x86-64 C toolchain"]
fn constants_display_as_formats_and_enumerations() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-constant-display-{}",
        kirin_application::scratch::unique()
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
    let program = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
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
    // A user enumeration, as the Types window would define it.
    let parsed = kirin_application::types::c::parse(
        "enum mode { READ = 1, WRITE = 2, EXEC = 4 };",
        &knowledge.types(&program),
        program.layout,
        kirin_model::types::Provenance::User,
    )
    .unwrap();
    let (mode, mut def) = parsed.types[0].clone();
    if let kirin_model::types::TypeKind::Enum { ref mut flags, .. } = def.kind {
        *flags = true;
    }
    let knowledge = knowledge
        .edit_types(
            knowledge.revision(),
            &program,
            "Define mode",
            &[kirin_application::knowledge::types::TypeEdit::Set(
                mode, def,
            )],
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
    // An ASCII character literal, valid C (`'A'` is an int).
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
    // The names are still the constant's.
    assert_eq!(constant(&output, "WRITE").value, 3);
    // A complement is spelled with `~`.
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
    // An enumeration without a member for the value is refused.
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
    // An array index the decompiler makes from a byte offset (`p + 0x34`
    // read as `int`s) takes a format too, and keeps it.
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
    // Default lets the decompiler choose again; undo brings the names back.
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
