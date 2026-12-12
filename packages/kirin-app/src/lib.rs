//! Headless application layer shared by all windows of the desktop frontend.
//!
//! The crate owns navigation, panel bindings, commands, project and knowledge editing,
//! decompiler interaction, and workspace persistence. GUI toolkit details and Kuna
//! engine internals stay out of its public API.
//!
//! # Top-level modules
//!
//! - `commands`, `keybindings`, `preferences`, `session`, `recent`, and `diagnostics` cover
//!   the application state.
//! - `navigation`, `context`, and `identity` track which view each panel follows.
//! - `symbols`, `references`, `linkage`, `search`, and `goto` name addresses and resolve
//!   what they refer to.
//! - `inventory`, `strings`, and `reference_listing` build the rows of panels and windows.
//! - `assembly` splits engine assembly text into syntax tokens, and `text` formats numbers,
//!   sizes, paths, and times.
//! - `scratch` creates unique temporary file names.
//!
//! # Module folders
//!
//! - `analysis` covers derived facts, such as opening programs, background decoding, and
//!   data inference.
//! - `project`, `knowledge`, and `types` store the facts that the user records.
//! - `classification` layers user classifications over the analysis.
//! - `program_view` covers the linear listing and the graph.
//! - `decompile` covers decompiler requests and the edits made from decompiler output.
//! - `memory` covers the memory map, including region edits and the memory overview.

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

/// Folder locations and raw import guesses, re-exported from `kirin_analysis`.
pub use kirin_analysis::{paths, raw_guess};
