//! Headless application layer that all windows of the desktop frontend use.
//!
//! This crate manages navigation, panel bindings, commands, project and knowledge edits, decompiler
//! interaction, and workspace persistence without exposing GUI toolkit types or Kuna engine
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
//! - `i18n` translates the text of the interface. Code in this crate looks up its messages with
//!   `tr!`.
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

// Looks up a message of this crate's catalog. See `i18n`.
macro_rules! tr {
    ($($arguments:tt)*) => {
        $crate::localize!($crate::i18n::CATALOG, $($arguments)*)
    };
}

pub mod analysis;
pub mod assembly;
pub mod call_graph;
pub mod classification;
pub mod commands;
pub mod context;
pub mod decompile;
pub mod diagnostics;
pub mod extensions;
pub mod goto;
pub mod i18n;
pub mod identity;
pub mod inventory;
pub mod keybindings;
pub mod knowledge;
pub mod linkage;
pub mod local_server;
pub mod memory;
pub mod navigation;
pub mod pcode;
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

/// Re-exported folder locations and raw import guesses from `kirin_analysis`.
pub use kirin_analysis::{paths, raw_guess};
