//! Static library import tests.
//!
//! These tests import the members of a static library into one project. They save and reopen that
//! project with isolated project and cache directories.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_app::{
    analysis::open::{self, OpenRequest, Target},
    knowledge::Property,
    project,
};
use std::process::Command;

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn archive_members_share_one_project_across_reopening() {
    let Some(root) = std::env::var_os("KIRIN_ARCHIVE_TEST_ROOT") else {
        let root = std::env::temp_dir().join(format!("kirin-archive-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "archive_members_share_one_project_across_reopening",
                "--ignored",
                "--nocapture",
            ])
            .env("KIRIN_ARCHIVE_TEST_ROOT", &root)
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_CACHE_HOME", root.join("cache"))
            .status()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
        assert!(result.success());
        return;
    };
    let root = std::path::PathBuf::from(root);

    for (name, code) in [
        ("one.c", "int one(int n) { return n + 1; }\n"),
        ("two.c", "int two(int n) { return n * 2; }\n"),
    ] {
        std::fs::write(root.join(name), code).unwrap();
        let status = Command::new("cc")
            .current_dir(&root)
            .args(["-c", "-O1", name])
            .status()
            .unwrap();
        assert!(status.success());
    }

    let status = Command::new("ar")
        .current_dir(&root)
        .args(["q", "libpair.a", "one.o", "two.o"])
        .status()
        .unwrap();
    assert!(status.success());
    let library = root.join("libpair.a");
    assert!(open::is_archive(&library));
    let request = OpenRequest::default();
    let members = request.members(&library).unwrap();

    assert_eq!(
        members
            .iter()
            .map(|m| m.selector.as_str())
            .collect::<Vec<_>>(),
        ["one.o", "two.o"]
    );

    let one = request
        .open(
            Target::ArchiveMember {
                archive: &library,
                selector: "one.o",
            },
            &Default::default(),
        )
        .unwrap();
    let two = request
        .open(
            Target::ArchiveMember {
                archive: &library,
                selector: "two.o",
            },
            &Default::default(),
        )
        .unwrap();
    let knowledge = project::create(&one.program, Some(&library)).unwrap();
    let knowledge = project::add_program(&knowledge, &two.program, &library).unwrap();
    assert_eq!(knowledge.images().len(), 2);
    assert_eq!(knowledge.sources().len(), 1, "both members read one file");
    let function = two
        .program
        .functions
        .iter()
        .find(|f| f.name == "two")
        .unwrap();
    let knowledge = knowledge
        .edit(
            knowledge.revision(),
            &two.program,
            two.program.location(function.start),
            Property::Comment,
            "doubles".into(),
        )
        .unwrap();
    let file = root.join("pair.kirin");
    project::save(&knowledge, &file).unwrap();
    project::discard(&knowledge);

    // Without the cache or the library file, the project still opens both members.
    std::fs::remove_dir_all(root.join("cache")).unwrap();
    std::fs::remove_file(&library).unwrap();
    let reopened = project::open(&file).unwrap();
    assert_eq!(
        project::images_of(&file).unwrap(),
        [one.program.image.clone(), two.program.image.clone()]
    );

    let members: Vec<_> = reopened.programs.iter().map(|p| p.member.clone()).collect();
    assert_eq!(members, [Some("one.o".into()), Some("two.o".into())]);

    for (program, expected) in reopened.programs.iter().zip([&one, &two]) {
        let request = OpenRequest::default();
        let (loaded, pending) = request.load_program(program).unwrap();
        let options = pending.expect("an analyzed member without a cache is analyzed later");
        let analysis = request
            .analyze(&loaded.program, &loaded.source, &options)
            .unwrap();
        assert_eq!(analysis.program.image, expected.program.image);
        assert_eq!(
            analysis.program.functions.len(),
            expected.program.functions.len()
        );
    }

    assert_eq!(
        reopened
            .knowledge
            .value(&two.program.location(function.start), Property::Comment),
        Some("doubles")
    );

    project::discard(&reopened.knowledge);

    // A thin archive contains the paths of the member files on disk. Each member is imported as its
    // own object file, so the project embeds those files.
    let status = Command::new("ar")
        .current_dir(&root)
        .args(["qT", "libthin.a", "one.o", "two.o"])
        .status()
        .unwrap();
    assert!(status.success());
    let thin = root.join("libthin.a");
    assert!(open::is_archive(&thin));
    let selectors: Vec<_> = request
        .members(&thin)
        .unwrap()
        .into_iter()
        .map(|m| m.selector)
        .collect();
    assert_eq!(selectors, ["one.o", "two.o"]);
    let one = request
        .open(
            Target::ArchiveMember {
                archive: &thin,
                selector: "one.o",
            },
            &Default::default(),
        )
        .unwrap();
    let two = request
        .open(
            Target::ArchiveMember {
                archive: &thin,
                selector: "two.o",
            },
            &Default::default(),
        )
        .unwrap();

    assert_eq!(
        one.program.image,
        request
            .open(Target::File(&root.join("one.o")), &Default::default())
            .unwrap()
            .program
            .image
    );
    assert!(one.program.member.is_none());
    assert!(two.program.functions.iter().any(|f| f.name == "two"));
    let knowledge = project::create(&one.program, Some(&one.source)).unwrap();
    let knowledge = project::add_program(&knowledge, &two.program, &two.source).unwrap();
    assert_eq!(knowledge.sources().len(), 2, "each member is its own file");
    project::discard(&knowledge);
}

#[test]
#[ignore = "requires kirin-engine, clang and llvm-ar"]
fn coff_objects_and_libraries_load() {
    let Some(root) = std::env::var_os("KIRIN_COFF_TEST_ROOT") else {
        let root = std::env::temp_dir().join(format!("kirin-coff-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "coff_objects_and_libraries_load",
                "--ignored",
                "--nocapture",
            ])
            .env("KIRIN_COFF_TEST_ROOT", &root)
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_CACHE_HOME", root.join("cache"))
            .status()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
        assert!(result.success());
        return;
    };
    let root = std::path::PathBuf::from(root);

    std::fs::write(
        root.join("win.c"),
        "int counter = 7;\nconst char message[] = \"coff\";\nextern int external(int);\n\
         int first(int a) { return a + counter + message[a]; }\n\
         int second(int a) { return external(a) * 3; }\n",
    )
    .unwrap();

    let status = Command::new("clang")
        .current_dir(&root)
        .args([
            "--target=x86_64-pc-windows-msvc",
            "-c",
            "-O1",
            "win.c",
            "-o",
            "win.obj",
        ])
        .status()
        .unwrap();
    assert!(status.success());
    let status = Command::new("llvm-ar")
        .current_dir(&root)
        .args(["rc", "win.lib", "win.obj"])
        .status()
        .unwrap();
    assert!(status.success());
    let request = OpenRequest::default();
    let object = request
        .open(Target::File(&root.join("win.obj")), &Default::default())
        .unwrap();
    let library = root.join("win.lib");
    assert!(open::is_archive(&library));
    let member = request
        .open(
            Target::ArchiveMember {
                archive: &library,
                selector: "win.obj",
            },
            &Default::default(),
        )
        .unwrap();

    for opened in [&object, &member] {
        let program = &opened.program;
        let start = |name: &str| {
            program
                .functions
                .iter()
                .find(|f| f.name == name)
                .unwrap_or_else(|| panic!("{name} missing"))
                .start
        };
        assert_eq!(start("first"), 0x40_0000);
        assert!(start("second") > start("first"));
        // The engine places the external after the sections. The sections here are small, so the
        // external is placed at 0x40_2000.
        let external = program
            .linkage
            .imports
            .iter()
            .find(|i| i.name == "external");
        assert_eq!(
            external.and_then(|i| i.address),
            Some(0x40_2000),
            "the external is placed where the engine put it"
        );
        assert!(
            program
                .regions
                .iter()
                .any(|r| r.name == ".text" && r.executable)
        );
        assert!(
            program
                .regions
                .iter()
                .any(|r| r.name == ".data" && r.writable)
        );
    }
}
