//! Rust bindings of Kirin's extension API.
//!
//! The API is defined in WIT under `wit/`, one frozen directory per released version. This crate
//! generates the Rust bindings of the newest version. Extensions in other languages generate
//! their own bindings from the same WIT files.
//!
//! A command-only extension implements [`Extension`] and registers it with [`export!`]:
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
//! An extension that also contributes dockable panels (RFC 0011) implements both [`Extension`] and
//! [`Panels`], and registers it with [`export_panels!`].
//!
//! Build it with `cargo build --target wasm32-wasip2`. The output is a component that Kirin can
//! load. `agents/docs/extensions.md` in the Kirin repository describes how Kirin runs it.

wit_bindgen::generate!({
    path: "wit/since_v0.1.0",
    world: "kirin-panels",
    pub_export_macro: true,
    export_macro_name: "export_panels",
    default_bindings_module: "kirin_extension_api",
});

// wit-bindgen names the trait of every exported interface `Guest`. The manifest record is
// `extension-manifest` in WIT only because a WIT interface cannot have a function and a type of
// the same name.
pub use exports::kirin::extension::extension::{
    ExtensionManifest as Manifest, Guest as Extension, MenuItem, MenuPlace,
};
pub use exports::kirin::extension::panels::{Event as PanelEvent, Guest as Panels};
pub use kirin::extension::commands::{
    AppliesTo, Command, DecompilerToken, DecompilerTokenKind, Invocation, InvocationSource, Subject,
};
pub use kirin::extension::ui::{Panel, PanelPlacement, PanelScope, WindowSize};
pub use kirin::extension::preferences::{
    ChoiceOption, ChoicePreference, DecimalPreference, NumberPreference, Preference,
    PreferenceKind, PreferenceValue,
};
pub use kirin::extension::{
    annotations, commands, common, data, decompiler, dialogs, functions, instructions, log, preferences,
    program, references, storage, types, ui,
};

/// Internal adapter used by [`export!`] so command-only extensions do not have to implement
/// [`Panels`].
#[doc(hidden)]
pub struct __CommandOnly<T>(std::marker::PhantomData<T>);

impl<T: Extension> Extension for __CommandOnly<T> {
    fn manifest() -> Manifest {
        T::manifest()
    }

    fn run_command(command: String, invocation: Invocation) -> Result<Option<String>, String> {
        T::run_command(command, invocation)
    }
}

impl<T: Extension> Panels for __CommandOnly<T> {
    fn open_panel(panel: String, _state: Option<String>) -> Result<ui::ViewTree, String> {
        Err(format!("extension does not implement panel {panel:?}"))
    }

    fn panel_event(panel: String, _event: PanelEvent) -> Result<ui::ViewTree, String> {
        Err(format!("extension does not implement panel {panel:?}"))
    }

    fn panel_rows(
        _panel: String,
        _key: String,
        _start: u32,
        _count: u32,
        _sort: Option<ui::TableSort>,
    ) -> Vec<ui::TableRow> {
        Vec::new()
    }

    fn save_panel(_panel: String) -> Option<String> {
        None
    }

    fn close_panel(_panel: String) {}
}

/// Registers a command-only extension implementing [`Extension`].
///
/// Extensions that also implement [`Panels`] should call [`export_panels!`] instead.
#[macro_export]
macro_rules! export {
    ($ty:ty) => {
        $crate::export_panels!($crate::__CommandOnly<$ty> with_types_in $crate);
    };
}
