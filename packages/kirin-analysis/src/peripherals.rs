//! Peripheral registers from the SVD file in the analysis options.
//!
//! The engine parses the file, so a decompile server that loads the same file uses the same
//! register names.

use crate::{Cancellation, Engine, Error, Result};
use kirin_core::{analysis::AnalysisOptions, data::DataSymbol, note::Refusal, program::Program};
use kirin_engine_protocol::{Query, Reply};
use std::path::PathBuf;

impl Engine {
    /// Sets the analysis options of `program` and loads its SVD peripheral registers.
    ///
    /// # Errors
    ///
    /// Returns any error from [`Engine::peripheral_registers`].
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

    /// Returns the address-sorted peripheral registers from the SVD file `svd`.
    ///
    /// # Errors
    ///
    /// Returns an error if the file is unavailable or changed, or if the engine cannot read it as a
    /// CMSIS-SVD device description.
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

/// Returns the path of the SVD file `svd` after verifying its content hash.
///
/// # Errors
///
/// Returns an error if no file with that content is registered, or if it changed or is gone.
pub(crate) fn svd_path(svd: &str, cancel: &Cancellation) -> Result<PathBuf> {
    let choose_again = || Error::Refused(Refusal::SvdUnavailable);
    let path = crate::source::location(svd).ok_or_else(choose_again)?;
    match crate::source::verified_stamp(&path, svd, cancel) {
        Ok(_) => Ok(path),
        Err(Error::Cancelled) => Err(Error::Cancelled),
        Err(_) => Err(choose_again()),
    }
}
