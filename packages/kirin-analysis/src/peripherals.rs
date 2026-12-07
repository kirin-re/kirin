//! Reads the peripheral registers that the SVD file of the analysis options names.
//!
//! The engine parses the file, so the registers carry the names that the decompiler gives
//! them when a decompile server loads the same file.

use crate::{Cancellation, Engine, Error, Result};
use kirin_core::{analysis::AnalysisOptions, data::DataSymbol, program::Program};
use kirin_engine_protocol::{Query, Reply};
use std::path::PathBuf;

impl Engine {
    /// Sets `options` as the analysis options of `program`, with the registers of their SVD file.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Engine::peripheral_registers`].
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
        match self.query(&Query::SvdRegisters { path }, cancel, false)? {
            Reply::SvdRegisters(registers) => Ok(registers),
            _ => Err(crate::engine::unexpected()),
        }
    }
}

/// Returns the path of the SVD file with content identity `svd`, verified to hold it.
///
/// # Errors
///
/// Returns an error if no file with that content is registered, or if it changed or is gone.
pub(crate) fn svd_path(svd: &str, cancel: &Cancellation) -> Result<PathBuf> {
    let choose_again =
        || Error::Engine("The SVD file changed or is unavailable; choose it again".into());
    let path = crate::source::location(svd).ok_or_else(choose_again)?;
    match crate::source::verified_stamp(&path, svd, cancel) {
        Ok(_) => Ok(path),
        Err(Error::Cancelled) => Err(Error::Cancelled),
        Err(_) => Err(choose_again()),
    }
}
