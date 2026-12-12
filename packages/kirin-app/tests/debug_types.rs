//! Tests of the types read from debug info.
//!
//! The DWARF is written out as C declarations. The type parser reads them back with the layouts of
//! the compiler. The tests cover an executable, a relocatable object, and a member of a static
//! library. The DWARF of a relocatable object needs its relocations applied.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_analysis::debug_info::dwarf;
use kirin_app::types::c;
use kirin_core::{
    data::{DataLayout, Scalar},
    types::*,
};
use std::process::Command;

const SOURCE: &str = r#"
#include <stdint.h>
enum color { RED = 1, GREEN = 2, BLUE = -4 };
typedef enum { SMALL_A, SMALL_B } __attribute__((packed)) small_t;
struct node;
typedef int (*visit_fn)(struct node *, void *);
typedef struct { uint16_t x, y; } point_t;
struct node {
    struct node *next;
    char name[12];
    unsigned flags : 3;
    unsigned mode : 5;
    union { int32_t i; float f; } value;
    point_t where;
    enum color color;
    small_t small;
    visit_fn visit;
    long double precise;
    const char *const *labels;
    int grid[2][3];
};
struct __attribute__((packed)) wire { uint8_t kind; uint32_t length; };
typedef struct node node;
struct node *head;
struct wire wire;
small_t small;
int main(void) { return head != 0; }
"#;

fn compile(root: &std::path::Path, args: &[&str], out: &str) -> std::path::PathBuf {
    let status = Command::new("cc")
        .current_dir(root)
        .args(["-g", "-O0", "-x", "c", "types.c", "-o", out])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success());
    root.join(out)
}

#[test]
#[ignore = "requires an x86-64 C toolchain"]
fn debug_info_types_import_with_their_layouts() {
    let root = std::env::temp_dir().join(format!("kirin-debug-types-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("types.c"), SOURCE).unwrap();
    let object = compile(&root, &["-c"], "types.o");
    let executable = compile(&root, &[], "types");
    let status = Command::new("ar")
        .current_dir(&root)
        .args(["q", "libtypes.a", "types.o"])
        .status()
        .unwrap();
    assert!(status.success());
    let library = root.join("libtypes.a");

    for (path, member) in [
        (executable, None),
        (object, None),
        (library, Some("types.o")),
    ] {
        let declarations =
            dwarf::from_source(&path, member).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let parsed = c::parse(
            &declarations.text,
            &TypeTable::default(),
            DataLayout::default(),
            Provenance::Imported("debug info".into()),
        )
        .unwrap_or_else(|e| panic!("{}: {e}\n{}", path.display(), declarations.text));
        let table = parsed.merged(&TypeTable::default());
        let def = |name: &str| {
            table
                .get(
                    table
                        .by_name(name)
                        .unwrap_or_else(|| panic!("{name} missing from\n{}", declarations.text)),
                )
                .unwrap()
                .clone()
        };
        let TypeKind::Struct { size, fields } = def("node").kind else {
            panic!("node is not a structure");
        };
        let offset = |name: &str| fields.iter().find(|f| f.name == name).unwrap().offset;
        assert_eq!(size, 96, "{}", declarations.text);
        assert_eq!(offset("next"), 0);
        assert_eq!(offset("name"), 8);
        assert_eq!(offset("flags"), 20);
        assert_eq!(offset("value"), 24);
        assert_eq!(offset("where"), 28);
        assert_eq!(offset("color"), 32);
        assert_eq!(offset("small"), 36);
        assert_eq!(offset("visit"), 40);
        assert_eq!(offset("precise"), 48);
        assert_eq!(offset("labels"), 64);
        assert_eq!(offset("grid"), 72);
        let mode = fields.iter().find(|f| f.name == "mode").unwrap();
        assert_eq!(mode.bits.map(|b| (b.start, b.width)), Some((3, 5)));
        let TypeKind::Struct { size, fields } = def("wire").kind else {
            panic!("wire is not a structure");
        };
        assert_eq!((size, fields[1].offset), (5, 1));
        // The anonymous structure gets its name, point_t, from the typedef.
        assert!(matches!(
            def("point_t").kind,
            TypeKind::Struct { size: 4, .. }
        ));
        let TypeKind::Enum { size, members, .. } = def("color").kind else {
            panic!("color is not an enumeration");
        };
        assert_eq!(size, 4);
        assert!(members.iter().any(|m| m.name == "BLUE" && m.value == -4));
        assert!(matches!(
            def("small_t").kind,
            TypeKind::Enum { size: 1, .. }
        ));
        assert!(matches!(
            def("visit_fn").kind,
            TypeKind::Typedef(TypeExpr::Pointer(_))
        ));
        assert!(
            def("node").provenance == Provenance::Imported("debug info".into()),
            "imported types say where they came from"
        );
        // The parser already defines standard names such as uint16_t, so they are not
        // imported. Reserved names that no type uses, such as __uint16_t, are left out.
        assert!(table.by_name("uint16_t").is_none());
        assert!(
            table.by_name("__uint16_t").is_none(),
            "{}",
            declarations.text
        );
        let where_field = fields_of(&table, "point_t");
        assert_eq!(where_field[0].ty, TypeExpr::Scalar(Scalar::Unsigned(2)));
    }

    // The same file is also used for a program's derived layer. Its types are numbered from
    // DERIVED_BASE, above every user type, and are marked with debug-info provenance.
    let mut program = kirin_core::program::sample();
    program.raw_image = None;
    program.member = None;
    let layer = kirin_app::types::debug::layer(&program, &root.join("types")).unwrap();
    let node = layer
        .types
        .by_name("node")
        .expect("node in the debug layer");
    assert!(node.0 >= DERIVED_BASE);
    assert_eq!(
        layer.types.get(node).unwrap().provenance,
        Provenance::Imported(kirin_app::types::debug::PROVENANCE.into())
    );

    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn files_without_debug_info_have_an_empty_layer() {
    let mut program = kirin_core::program::sample();
    program.raw_image = None;
    program.member = None;
    let path = std::env::temp_dir().join(format!("kirin-no-debug-{}", std::process::id()));
    std::fs::copy("/bin/sh", &path).unwrap();
    let layer = kirin_app::types::debug::layer(&program, &path);
    std::fs::remove_file(&path).unwrap();
    assert!(layer.unwrap().is_empty());
}

fn fields_of(table: &TypeTable, name: &str) -> Vec<Field> {
    table
        .get(table.by_name(name).unwrap())
        .unwrap()
        .kind
        .fields()
        .to_vec()
}

#[test]
fn files_without_debug_info_say_so() {
    let error = dwarf::declarations(b"not an object").unwrap_err();
    assert!(
        matches!(&error, dwarf::DwarfError::Unreadable(text) if text.starts_with("Not an object file")),
        "{error}"
    );
}
