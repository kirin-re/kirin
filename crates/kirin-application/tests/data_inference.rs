//! Automatic data typing on installed binaries. Prints what was inferred so
//! changes to the heuristics can be compared; asserts only structural facts.
use kirin_domain::data::{DataType, Scalar};

#[test]
#[ignore = "requires the pinned Kuna executable and installed binaries"]
fn installed_binaries_gain_typed_data_without_breaking_the_listing() {
    let inputs = std::env::var("KIRIN_DATA_INPUTS").unwrap_or("/usr/bin/bash /usr/bin/ls".into());
    for input in inputs.split_whitespace() {
        let analysis = kirin_kuna::Kuna::discover()
            .analyze(input.as_ref(), &Default::default())
            .unwrap();
        let mut program = analysis.program;
        let strings_only = program.data.len();
        let started = std::time::Instant::now();
        kirin_application::data_analysis::infer(&mut program);
        let seconds = started.elapsed().as_secs_f64();
        program.listing().unwrap();
        let mut kinds = std::collections::BTreeMap::<String, usize>::new();
        for item in &program.data {
            let kind = match item.kind {
                DataType::Array { element, .. } => format!("{element}[]"),
                kind => kind.to_string(),
            };
            *kinds.entry(kind).or_default() += 1;
        }
        let named = program
            .data
            .iter()
            .filter(|d| !d.label.starts_with("dat_") && !d.label.starts_with("str_"))
            .count();
        let evidence = &program.evidence;
        println!(
            "{input}: {} instructions; evidence {} symbols, {} relocated words, {} strings {:?}; \
             data {strings_only} -> {} ({named} named) in {seconds:.3}s; {kinds:?}",
            program.instructions.len(),
            evidence.symbols.len(),
            evidence.pointers.len(),
            evidence.strings.len(),
            evidence.notes,
            program.data.len(),
        );
        assert!(program.data.len() > strings_only);
        assert!(program.data.iter().any(|d| matches!(
            d.kind,
            DataType::Scalar(Scalar::Pointer)
                | DataType::Array {
                    element: Scalar::Pointer,
                    ..
                }
        )));
        let executable = |address: u64| {
            program
                .regions
                .iter()
                .any(|r| r.executable && r.contains(address))
        };
        assert!(program.data.iter().all(|d| !executable(d.address)));
    }
}
