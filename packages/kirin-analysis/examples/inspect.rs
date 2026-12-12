fn main() {
    let path = std::env::args_os().nth(1).expect("binary path required");
    match kirin_analysis::Engine::discover().analyze_with(
        std::path::Path::new(&path),
        None,
        &Default::default(),
        &kirin_analysis::Cancellation::default(),
    ) {
        Ok(analysis) => println!(
            "{}: {} regions, {} functions, {} instructions, {} graphs; {:?}",
            analysis.program.name,
            analysis.program.regions.len(),
            analysis.program.functions.len(),
            analysis.program.instructions.len(),
            analysis
                .program
                .functions
                .iter()
                .filter(|f| !f.blocks.is_empty())
                .count(),
            analysis.notes
        ),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
