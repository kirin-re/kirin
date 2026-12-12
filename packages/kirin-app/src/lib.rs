//! Headless application layer.
//!
//! This crate contains the headless application layer that all windows of the desktop frontend use.
//!
//! It contains navigation, panel bindings, commands, project and knowledge editing, decompiler
//! interaction, and workspace persistence. Its public API has no GUI toolkit types or Kuna engine
//! internals.
//!
//! # Top-level modules
//!
//! - `commands`, `keybindings`, `preferences`, `session`, `recent`, and `diagnostics` contain the
//!   application state.
//! - `navigation`, `context`, and `identity` track which view each panel follows.
//! - `symbols`, `references`, `linkage`, `search`, and `goto` name addresses and resolve what they
//!   refer to.
//! - `inventory`, `strings`, and `reference_listing` build the rows of panels and windows.
//! - `assembly` splits engine assembly text into syntax tokens, and `text` formats numbers, sizes,
//!   paths, and times.
//! - `scratch` creates unique temporary file names.
//!
//! # Module folders
//!
//! - `analysis` derives facts about the program. It opens programs, decodes in the background, and
//!   infers data.
//! - `project`, `knowledge`, and `types` store the facts that the user records.
//! - `classification` layers user classifications over the analysis.
//! - `program_view` builds the linear listing and graph.
//! - `decompile` sends decompiler requests and makes the edits that the user starts from decompiler
//!   output.
//! - `memory` models the memory map, its region edits, and the memory overview.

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

/// Re-exports of the folder locations and raw import guesses of `kirin_analysis`.
pub use kirin_analysis::{paths, raw_guess};
