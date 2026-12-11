//! Headless application layer shared by all windows of the desktop frontend.
//!
//! The crate owns navigation, panel bindings, commands, project and knowledge editing,
//! decompiler interaction and workspace persistence. GUI toolkit details and Kuna
//! engine internals stay out of its public API.
//!
//! # Top-level modules
//!
//! - Application state: `commands`, `keybindings`, `preferences`, `session`, `recent`,
//!   `diagnostics`.
//! - Panel tracking: `navigation`, `context` and `identity` decide which view each
//!   panel follows.
//! - Addresses: `symbols`, `references`, `linkage`, `search` and `goto` name addresses
//!   and resolve what they refer to.
//! - Table rows: `inventory`, `strings` and `reference_listing` build rows for panels
//!   and windows.
//! - Text: `assembly` splits engine assembly text into syntax tokens, and `text` formats
//!   numbers, sizes, paths and times.
//! - Tests: `scratch` creates unique temporary file names.
//!
//! # Module folders
//!
//! - `analysis`: derived facts, such as opening programs, background decoding and data
//!   inference.
//! - `project`, `knowledge` and `types`: the facts the user records.
//! - `classification`: user classifications layered over the analysis.
//! - `program_view`: the linear listing and the graph.
//! - `decompile`: decompiler requests and the edits made from decompiler output.
//! - `memory`: the memory map, including region edits and the memory overview.

pub mod analysis;
pub mod assembly;
pub mod classification;
pub mod commands;
pub mod context;
pub mod decompile;
pub mod diagnostics;
pub mod goto;
pub mod identity;
pub mod inventory;
pub mod keybindings;
pub mod knowledge;
pub mod linkage;
pub mod memory;
pub mod navigation;
pub mod preferences;
pub mod program_view;
pub mod project;
pub mod recent;
pub mod reference_listing;
pub mod references;
pub mod scratch;
pub mod search;
pub mod session;
pub mod strings;
pub mod symbols;
pub mod text;
pub mod types;

/// Folders where Kirin keeps its files.
pub use kirin_analysis::{paths, raw_guess};
