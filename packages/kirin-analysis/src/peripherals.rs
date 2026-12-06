//! Reads the peripheral registers that the SVD file of the analysis options names.
//!
//! The engine parses the file (`kuna svd-registers`), so the registers carry the names
//! that the decompiler gives them with `--svd`.

use crate::{Cancellation, Error, Kuna, Result};
use kirin_core::{analysis::AnalysisOptions, data::DataSymbol, program::Program};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
struct Registers {
    registers: Vec<DataSymbol>,
}

impl Kuna {
    /// Sets `options` as the analysis options of `program`, with the registers of their SVD file.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Kuna::peripheral_registers`].
    pub fn set_analysis_options(
        &self,
        program: &mut Program,
        options: &AnalysisOptions,
        cancel: &Cancellation,
    ) -> Result<()> {
        program.peripheral_registers = std::sync::Arc::new(match &options.svd {
            Some(svd) => self.peripheral_registers(svd, cancel)?,
            None => Vec::new(),
        });
        program.analysis = Some(options.clone());
        Ok(())
    }

    /// Returns the registers of the SVD file with content identity `svd`, sorted by address.
    ///
    /// # Errors
    ///
    /// Returns an error if the file is unavailable or changed, or if the engine cannot read
    /// it as a CMSIS-SVD device description.
    pub fn peripheral_registers(
        &self,
        svd: &str,
        cancel: &Cancellation,
    ) -> Result<Vec<DataSymbol>> {
        let path = svd_path(svd, cancel)?;
        let listed: Registers =
            self.query(&["svd-registers".as_ref(), path.as_os_str()], cancel)?;
        Ok(listed.registers)
    }
}

/// Returns the path of the SVD file with content identity `svd`, verified to hold it.
///
/// # Errors
///
/// Returns an error if no file with that content is registered, or if it changed.
pub(crate) fn svd_path(svd: &str, cancel: &Cancellation) -> Result<PathBuf> {
    let path = crate::source::location(svd)
        .ok_or_else(|| Error::Engine("The SVD file is unavailable; choose it again".into()))?;
    crate::source::verified_stamp(&path, svd, cancel)?;
    Ok(path)
}
