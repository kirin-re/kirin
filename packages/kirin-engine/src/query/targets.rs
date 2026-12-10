//! The targets a raw image can be imported for: every byte-addressed SLEIGH language among the
//! embedded specs that loads as a raw image.

use kirin_core::raw_image::Target;
use kirin_engine_protocol::{Backing, Input, MemoryMap, Region};
use kuna_base::marshal::IdRegistry;
use kuna_decomp::kuna_memoryspecs::SpecRoot;
use kuna_decomp::sleigh_arch::{LanguageDatabase, LanguageDescription, register_sleigh_arch_ids};
use std::collections::BTreeSet;

// Languages are loaded on this many threads, each with an architecture of its own. Loads
// contend with each other, so more threads than this take longer, not less.
const THREADS: usize = 4;

/// Lists every language of the embedded specs that loads as a byte-addressed raw image.
///
/// Left out are Ghidra's `Toy` test processors and x86 real mode, which needs segments that
/// Kirin does not model.
///
/// # Errors
///
/// Returns an error if the specs are not installed or their language definitions do not parse.
pub fn run() -> Result<Vec<Target>, String> {
    let specs = std::env::var_os("KUNA_SPECS").ok_or("the SLEIGH specs are not installed")?;
    let mut registry = IdRegistry::with_base_ids();
    kuna_sleigh::translate::register_translate_ids(&mut registry);
    register_sleigh_arch_ids(&mut registry);
    let mut database = LanguageDatabase::new();
    database.add_spec_root(&SpecRoot::Dir(specs.into()));
    let descriptions = database
        .get_descriptions(&registry)
        .map_err(|error| error.to_string())?;

    let mut seen = BTreeSet::new();
    let candidates: Vec<Target> = descriptions
        .iter()
        .filter(|language| seen.insert(language.get_id().to_owned()))
        .filter(|language| {
            language.get_processor() != "Toy" && !language.get_id().contains("Real Mode")
        })
        .map(target)
        .collect();

    // Kuna sizes its analysis mode from the named file even when a memory map replaces it,
    // so the probes name the engine executable, which always exists.
    let file = std::env::current_exe().map_err(|error| error.to_string())?;
    let chunk = candidates.len().div_ceil(THREADS).max(1);
    let loads: Vec<bool> = std::thread::scope(|scope| {
        let workers: Vec<_> = candidates
            .chunks(chunk)
            .map(|targets| {
                let file = &file;
                scope.spawn(move || {
                    targets
                        .iter()
                        .map(|target| byte_addressed(target, file))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .expect("`guarded` catches the panics of a probe")
            })
            .collect()
    });
    Ok(candidates
        .into_iter()
        .zip(loads)
        .filter_map(|(target, loads)| loads.then_some(target))
        .collect())
}

// Returns the target of `language`, with its `default` compiler, or `gcc`, or its first one.
fn target(language: &LanguageDescription) -> Target {
    let compilers: Vec<&str> = (0..language.num_compilers())
        .map(|index| language.get_compiler_index(index).get_id())
        .collect();
    let compiler = ["default", "gcc"]
        .into_iter()
        .find(|preferred| compilers.contains(preferred))
        .or(compilers.first().copied())
        .unwrap_or("default");
    // ARM and Thumb share a language. Kuna takes the instruction set as a separate setting.
    let instruction_sets = if language.get_processor() == "ARM" {
        vec!["arm".to_owned(), "thumb".to_owned()]
    } else {
        Vec::new()
    };
    Target {
        id: format!("{}:{compiler}", language.get_id()),
        description: language.get_description().to_owned(),
        deprecated: language.is_deprecated(),
        instruction_sets,
    }
}

// Returns `true` if `target` loads as a raw image whose address spaces count bytes.
//
// Kirin models byte addresses only, so word-addressed targets such as AVR or PIC are left out.
fn byte_addressed(target: &Target, file: &std::path::Path) -> bool {
    let mut input = Input::file(file);
    input.memory_map = Some(MemoryMap {
        target: target.id.clone(),
        regions: vec![Region {
            address: 0x1000,
            backing: Backing::Zero {
                length: 0x10,
                volatile: false,
            },
            write: false,
            execute: true,
        }],
    });
    input.isa = target.instruction_sets.first().cloned();
    // A language that does not load, such as one without a compiled specification, is left
    // out with the word-addressed ones.
    crate::server::guarded(|| {
        let program = crate::input::load(&input)?.program(kuna_cli::kirin::Purpose::Functions)?;
        let spaces = program.arch().manage();
        Ok([
            spaces.get_default_code_space(),
            spaces.get_default_data_space(),
        ]
        .into_iter()
        .all(|space| space.is_some_and(|space| space.get_word_size() == 1)))
    })
    .unwrap_or(false)
}
