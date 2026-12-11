//! Applies the SVD file of the analysis options to a program.
//!
//! The registers of the file name accesses in the listing. Registers in mapped memory are
//! also typed as data, like the data symbols of a loader.

use kirin_core::{analysis::AnalysisOptions, program::Program};

/// Sets `options` as the analysis options of `program`, with the registers of their SVD file.
///
/// Data is inferred again when the registers change, so mapped registers become data items.
///
/// # Errors
///
/// Returns a message if the SVD file is unavailable, changed, or not a device description
/// that the engine reads.
pub fn set_options(program: &mut Program, options: &AnalysisOptions) -> Result<(), String> {
    let before = program.peripheral_registers.clone();
    kirin_analysis::Engine::discover()
        .set_analysis_options(program, options, &Default::default())
        .map_err(|e| e.to_string())?;

    if program.peripheral_registers != before {
        kirin_analysis::data::infer(program);
    }
    Ok(())
}

/// Checks that the engine reads the file with content identity `svd` as an SVD file.
///
/// # Errors
///
/// Returns a message if the engine cannot read the file as a CMSIS-SVD device description.
pub fn check(svd: &str) -> Result<(), String> {
    kirin_analysis::Engine::discover()
        .peripheral_registers(svd, &Default::default())
        .map(|_| ())
        .map_err(|e| e.to_string())
}
