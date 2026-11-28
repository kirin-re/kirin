//! Exercise durable import provenance with isolated project/cache directories.
use kirin_application::{
    open::{self, OpenRequest},
    project,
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
            .env("XDG_STATE_HOME", root.join("state"))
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
    let knowledge = project::create(&opened.program, Some(&input)).unwrap();
    let snapshot = kirin_project::Store::open(knowledge.project_path())
        .unwrap()
        .snapshot()
        .unwrap();
    assert_eq!(
        snapshot.images[0].sha256,
        raw.source_identity.strip_prefix("sha256:").unwrap()
    );
    assert_ne!(snapshot.images[0].id, raw.source_identity);
    assert_eq!(
        snapshot.images[0].primary_source.as_deref(),
        Some(raw.source_identity.as_str())
    );
    assert_eq!(
        snapshot.extensions["kirin.raw-import"].value["images"][&opened.program.image]["base"],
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
    let file = root.join("firmware.kirin");
    project::save(&updated, &file).unwrap();
    project::discard(&updated);

    // Without the cache or the original file, the project still opens: its
    // embedded bytes are unpacked for the engine.
    std::fs::remove_dir_all(root.join("cache")).unwrap();
    std::fs::rename(&input, root.join("moved.bin")).unwrap();
    let reloaded = project::open(&file).unwrap();
    assert_eq!(reloaded.programs[0].image, opened.program.image);
    assert_ne!(reloaded.programs[0].source, input);
    let settings = reloaded.programs[0].raw.clone().unwrap();
    assert_eq!(settings, raw);
    let reopened = OpenRequest::default()
        .run_raw(&reloaded.programs[0].source, &settings)
        .unwrap();
    assert_eq!(reopened.program.image, opened.program.image);
    assert_eq!(
        reopened.program.memory[0].bytes.as_ref(),
        [0xb8, 42, 0, 0, 0, 0xc3]
    );
    let saved = &reloaded.knowledge;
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
    project::discard(saved);
    let restored = open::restore_from(&opened.program.image, &reloaded.programs[0].source).unwrap();
    assert_eq!(restored.program.raw_image.as_ref(), Some(&raw));
    let mut second = raw.clone();
    second.base = 0x8000;
    second.entry = 0x8000;
    let other = OpenRequest::default()
        .run_raw(&reloaded.programs[0].source, &second)
        .unwrap();
    assert_ne!(other.program.image, opened.program.image);

    // A second file backs a region of the same import.
    let rom = root.join("rom.bin");
    std::fs::write(&rom, [0x90, 0xb8, 7, 0, 0, 0, 0xc3]).unwrap();
    let rom_file = project::identify(&rom).unwrap();
    let mut two = settings.clone();
    two.regions = vec![
        kirin_domain::raw_image::RawRegion {
            name: "code".into(),
            offset: 0,
            length: 6,
            readable: true,
            writable: false,
            executable: true,
            address: None,
            initialized: None,
            source: None,
        },
        kirin_domain::raw_image::RawRegion {
            name: "rom".into(),
            offset: 1,
            length: 6,
            readable: true,
            writable: false,
            executable: true,
            address: Some(0x9000),
            initialized: None,
            source: Some(rom_file.id.clone()),
        },
    ];
    let both = OpenRequest::default()
        .run_raw(&reloaded.programs[0].source, &two)
        .unwrap();
    assert_ne!(both.program.image, opened.program.image);
    let block = both
        .program
        .memory
        .iter()
        .find(|block| block.start == 0x9000)
        .unwrap();
    assert_eq!(block.bytes.as_ref(), [0xb8, 7, 0, 0, 0, 0xc3]);
    assert_eq!(block.source.as_deref(), Some(rom_file.id.as_str()));
    // The project embeds both files and reopens without either original.
    let knowledge = project::create(&both.program, Some(&reloaded.programs[0].source)).unwrap();
    assert_eq!(knowledge.sources().len(), 2);
    let file = root.join("two.kirin");
    project::save(&knowledge, &file).unwrap();
    project::discard(&knowledge);
    std::fs::remove_file(&rom).unwrap();
    std::fs::remove_dir_all(root.join("cache")).unwrap();
    let again = project::open(&file).unwrap();
    let rerun = OpenRequest::default()
        .run_raw(
            &again.programs[0].source,
            again.programs[0].raw.as_ref().unwrap(),
        )
        .unwrap();
    assert_eq!(rerun.program.image, both.program.image);
    let block = rerun
        .program
        .memory
        .iter()
        .find(|block| block.start == 0x9000)
        .unwrap();
    assert_eq!(block.bytes.as_ref(), [0xb8, 7, 0, 0, 0, 0xc3]);
    project::discard(&again.knowledge);
}
