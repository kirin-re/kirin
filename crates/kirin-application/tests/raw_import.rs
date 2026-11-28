//! Exercise durable import provenance with isolated project/cache directories.
use kirin_application::{
    knowledge::Knowledge,
    open::{self, OpenRequest},
};
use kirin_domain::raw_image::RawImage;

#[test]
#[ignore = "requires the pinned Kuna executable"]
fn raw_import_survives_cache_loss_and_memory_edits() {
    let Some(root) = std::env::var_os("KIRIN_RAW_TEST_ROOT") else {
        let root = std::env::temp_dir().join(format!("kirin-raw-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "raw_import_survives_cache_loss_and_memory_edits",
                "--ignored",
                "--nocapture",
            ])
            .env("KIRIN_RAW_TEST_ROOT", &root)
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_CACHE_HOME", root.join("cache"))
            .status()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
        assert!(result.success());
        return;
    };
    let root = std::path::PathBuf::from(root);
    let input = root.join("firmware.bin");
    std::fs::write(&input, [0xb8, 42, 0, 0, 0, 0xc3]).unwrap();
    let raw = RawImage {
        target: "x86:LE:64:default:gcc".into(),
        isa: None,
        base: 0x4000,
        entry: 0x4000,
        block_name: "ROM".into(),
        writable: false,
        source_identity: open::source_identity(&input).unwrap(),
        regions: vec![],
    };
    let opened = OpenRequest::default().run_raw(&input, &raw).unwrap();
    let knowledge = Knowledge::load(&opened.program, Some(&input)).unwrap();
    let project_path = knowledge.project_path().to_owned();
    let project = kirin_project::Store::open(&project_path)
        .unwrap()
        .snapshot()
        .unwrap();
    assert_eq!(
        project.images[0].sha256,
        raw.source_identity.strip_prefix("sha256:").unwrap()
    );
    assert_ne!(project.images[0].id, raw.source_identity);
    assert_eq!(
        project.extensions["kirin.raw-import"].value["settings"]["base"],
        0x4000
    );
    let mut layout = kirin_application::memory_layout::Layout::from_program(&opened.program);
    layout.blocks[0].name = "Code".into();
    let updated = knowledge
        .edit_memory_layout(
            knowledge.revision(),
            &opened.program,
            Some(&input),
            Some(layout),
        )
        .unwrap();
    assert!(updated.revision() > knowledge.revision());
    std::fs::remove_dir_all(root.join("cache")).unwrap();
    let reopened = OpenRequest::default().run(&project_path).unwrap();
    assert_eq!(reopened.program.image, opened.program.image);
    assert_eq!(reopened.program.raw_image.as_ref(), Some(&raw));
    assert_eq!(
        reopened.program.memory[0].bytes.as_ref(),
        [0xb8, 42, 0, 0, 0, 0xc3]
    );
    let saved = Knowledge::load(&reopened.program, Some(&input)).unwrap();
    assert_eq!(saved.revision(), updated.revision());
    assert_eq!(
        saved
            .memory_layout(&reopened.program)
            .unwrap()
            .unwrap()
            .blocks[0]
            .name,
        "Code"
    );
    std::fs::remove_dir_all(root.join("cache")).unwrap();
    let restored = open::restore(&opened.program.image).unwrap();
    assert_eq!(restored.program.raw_image.as_ref(), Some(&raw));
    let mut second = raw.clone();
    second.base = 0x8000;
    second.entry = 0x8000;
    let other = OpenRequest::default().run_raw(&input, &second).unwrap();
    assert_ne!(other.program.image, opened.program.image);
    std::fs::write(&input, [0x90; 6]).unwrap();
    assert!(OpenRequest::default().run(&project_path).is_err());
}
