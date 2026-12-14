//! Per-section host adapters shared across API worlds.

pub mod notifications_v0_1_0;
pub mod annotations_v0_1_0;
pub mod commands_v0_1_0;
pub mod common_v0_1_0;
pub mod data_v0_1_0;
mod decompiler_v0_1_0;
pub mod dialogs_v0_1_0;
pub mod functions_v0_1_0;
pub mod instructions_v0_1_0;
pub mod log_v0_1_0;
pub mod panel_control_v0_1_0;
pub mod preferences_v0_1_0;
pub mod program_v0_1_0;
pub mod references_v0_1_0;
pub mod storage_v0_1_0;
pub mod transactions_v0_1_0;
pub mod types_v0_1_0;
pub mod workspace_v0_1_0;

use kirin_extension_protocol::Return;

pub(crate) fn unexpected(answer: Return) -> wasmtime::Error {
    wasmtime::format_err!("Kirin answered with {answer:?}")
}
