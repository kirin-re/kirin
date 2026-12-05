//! Headless application layer shared across windows and UI frontends.
//!
//! Owns navigation, panel bindings, commands, project/knowledge editing,
//! decompiler interaction, and workspace persistence, keeping GUI toolkit
//! details and Kuna engine internals out of the public API.
pub mod data_analysis;
pub mod navigation;
pub mod recent;
pub mod registry;
pub mod session;

pub mod branch_arrows;
pub mod cursor;
pub mod preview;
pub mod program_view;
pub mod sticky;

pub mod context;

pub mod classification;
pub mod decode;
pub mod decompile;
pub mod diagnostics;
pub mod open;

pub mod graph;

pub mod commands;
pub mod search;
pub mod signature_export;
pub mod strings;

pub mod inventory;
pub mod linkage;

pub mod identity;

pub mod knowledge;
pub mod project;

pub mod assembly;

pub mod bytes;

pub mod symbols;
pub mod types;

pub mod reference_listing;
pub mod references;

pub mod goto;

pub mod minimap;
pub mod scratch;
/// Where Kirin keeps its files.
pub use kirin_analysis::paths;

pub mod keybindings;
pub mod preferences;

pub mod linear;

pub mod listing_copy;

pub mod memory_layout;

pub mod memory_overview;

pub mod memory_labels;
