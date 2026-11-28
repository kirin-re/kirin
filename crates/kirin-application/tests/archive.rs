//! Static libraries: members imported into one project, saved and reopened,
//! with isolated project and cache directories.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_application::{
    knowledge::Property,
    open::{self, OpenRequest},
    project,
};
use std::process::Command;

#[test]
#[ignore = "requires the pinned Kuna executable and an x86-64 C toolchain"]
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
    let one = request.run_member(&library, "one.o").unwrap();
    let two = request.run_member(&library, "two.o").unwrap();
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

    // Without the cache or the library, the project opens both members.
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
        let analysis = OpenRequest::default().run_program(program).unwrap();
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
}
