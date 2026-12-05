//! Headless application layer shared across windows and UI frontends.
//!
//! Owns navigation, panel bindings, commands, project/knowledge editing,
//! decompiler interaction, and workspace persistence, keeping GUI toolkit
//! details and Kuna engine internals out of the public API.
//!
//! At the top level: what the application itself keeps (`commands`,
//! `keybindings`, `preferences`, `session`, `recent`, `diagnostics`), which
//! view each panel follows (`navigation`, `context`, `identity`), what an
//! address is called and refers to (`symbols`, `references`, `linkage`,
//! `search`, `goto`) and the rows of other panels and windows (`inventory`,
//! `strings`, `reference_listing`). Each folder holds one subject:
//! `analysis` (derived facts: opening, background decoding, data
//! inference), `project`, `knowledge` and `types` (the user's facts),
//! `classification` (the user's classifications over the analysis),
//! `program_view` (the listing and the graph), `decompile` and `memory`.
pub mod analysis;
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
pub mod types;
/// Where Kirin keeps its files.
pub use kirin_analysis::paths;
