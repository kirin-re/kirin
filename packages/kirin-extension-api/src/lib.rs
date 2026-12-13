//! Rust bindings of Kirin's extension API.
//!
//! The API is defined in WIT under `wit/`, one frozen directory per released version. This crate
//! generates the Rust bindings of the newest version. Extensions in other languages generate
//! their own bindings from the same WIT files.
//!
//! An extension implements [`Extension`] and registers it with [`export!`]:
//!
//! ```ignore
//! use kirin_extension_api::{Extension, export};
//!
//! struct Hello;
//!
//! impl Extension for Hello {
//!     // ...
//! }
//!
//! export!(Hello);
//! ```
//!
//! Build it with `cargo build --target wasm32-wasip2`. The output is a component that Kirin can
//! load. `agents/docs/extensions.md` in the Kirin repository describes how Kirin runs it.

wit_bindgen::generate!({
    path: "wit/since_v0.1.0",
    world: "kirin",
    pub_export_macro: true,
    default_bindings_module: "kirin_extension_api",
});

// wit-bindgen names the trait of every exported interface `Guest`. The manifest record is
// `extension-manifest` in WIT only because a WIT interface cannot have a function and a type of
// the same name.
pub use exports::kirin::extension::extension::{
    ExtensionManifest as Manifest, Guest as Extension, MenuItem, MenuPlace,
};
pub use kirin::extension::commands::{
    AppliesTo, Command, DecompilerToken, DecompilerTokenKind, Invocation, InvocationSource, Subject,
};
pub use kirin::extension::preferences::{
    ChoiceOption, ChoicePreference, DecimalPreference, NumberPreference, Preference,
    PreferenceKind, PreferenceValue,
};
pub use kirin::extension::{
    annotations, commands, common, dialogs, functions, instructions, log, preferences, program,
    references, storage, ui,
};
