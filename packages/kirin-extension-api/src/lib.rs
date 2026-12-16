//! Rust bindings of Kirin's extension API, organized by section module.
//!
//! The API is defined in WIT under `wit/`, one frozen directory per released version. This crate
//! generates the Rust bindings of the newest version. Extensions in other languages generate
//! their own bindings from the same WIT files.
//!
//! - Command-only extensions implement [`Extension`] and register with [`export!`].
//! - Panel extensions implement [`Extension`] + [`panels::Panels`] and register with
//!   [`export_panels!`].
//! - Background service extensions implement [`Extension`] + [`service::Service`] and register
//!   with [`export_service!`].
//! - Extensions with both panels and a background service implement all three and register with
//!   [`export_full!`].

wit_bindgen::generate!({
    path: "wit/since_v0.1.0",
    world: "kirin-full",
    pub_export_macro: true,
    export_macro_name: "__wit_export_full",
    default_bindings_module: "kirin_extension_api",
});

/// Core traits and manifest type.
pub use exports::kirin::extension::extension::{ExtensionManifest as Manifest, Guest as Extension};

/// Manifest declaration types (capabilities, menus, permissions, sockets).
pub mod manifest {
    pub use crate::exports::kirin::extension::extension::{
        Capabilities, ExtensionManifest as Manifest, MenuItem, MenuPlace, SocketEndpoint,
        SocketProtocol,
    };
    pub use crate::kirin::extension::common::Permission;
}

/// Dockable custom panels.
pub mod panels {
    pub use crate::exports::kirin::extension::panels::{Event, Guest as Panels};
    pub use crate::kirin::extension::panel_control::invalidate;
    pub use crate::kirin::extension::ui::{Panel, PanelPlacement, PanelScope, WindowSize};
}

/// Per-workspace background services.
pub mod service {
    pub use crate::exports::kirin::extension::extension::{
        Activation, ServiceConfig as Config, ServiceEvent as Trigger,
    };
    pub use crate::exports::kirin::extension::service::{Event, Guest as Service};
}

/// Commonly used traits and export macros.
pub mod prelude {
    pub use crate::panels::Panels;
    pub use crate::service::Service;
    pub use crate::{Extension, Manifest, export, export_full, export_panels, export_service};
}

/// WIT interfaces re-exported directly as Rust modules.
pub use kirin::extension::{
    annotations, commands, common, data, decompiler, dialogs, functions, instructions, log,
    notifications, preferences, program, references, storage, transactions, types, ui, workspace,
};

/// Internal adapter used by [`export!`] so command-only extensions do not have to implement
/// [`panels::Panels`] or [`service::Service`].
#[doc(hidden)]
pub struct __CommandOnly<T>(std::marker::PhantomData<T>);

impl<T: Extension> Extension for __CommandOnly<T> {
    fn manifest() -> Manifest {
        T::manifest()
    }

    fn run_command(
        command: String,
        invocation: commands::Invocation,
    ) -> Result<Option<String>, String> {
        T::run_command(command, invocation)
    }
}

impl<T: Extension> panels::Panels for __CommandOnly<T> {
    fn open_panel(panel: String, _state: Option<String>) -> Result<ui::ViewTree, String> {
        Err(format!("extension does not implement panel {panel:?}"))
    }

    fn panel_event(panel: String, _event: panels::Event) -> Result<ui::ViewTree, String> {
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

impl<T: Extension> service::Service for __CommandOnly<T> {
    fn start() -> Result<(), String> {
        Err("extension does not implement a background service".to_owned())
    }

    fn on_event(_event: service::Event) {}

    fn stop() {}
}

/// Internal adapter used by [`export_panels!`] so panel extensions do not have to implement
/// [`service::Service`].
#[doc(hidden)]
pub struct __PanelsOnly<T>(std::marker::PhantomData<T>);

impl<T: Extension + panels::Panels> Extension for __PanelsOnly<T> {
    fn manifest() -> Manifest {
        T::manifest()
    }

    fn run_command(
        command: String,
        invocation: commands::Invocation,
    ) -> Result<Option<String>, String> {
        T::run_command(command, invocation)
    }
}

impl<T: Extension + panels::Panels> panels::Panels for __PanelsOnly<T> {
    fn open_panel(panel: String, state: Option<String>) -> Result<ui::ViewTree, String> {
        T::open_panel(panel, state)
    }

    fn panel_event(panel: String, event: panels::Event) -> Result<ui::ViewTree, String> {
        T::panel_event(panel, event)
    }

    fn panel_rows(
        panel: String,
        key: String,
        start: u32,
        count: u32,
        sort: Option<ui::TableSort>,
    ) -> Vec<ui::TableRow> {
        T::panel_rows(panel, key, start, count, sort)
    }

    fn save_panel(panel: String) -> Option<String> {
        T::save_panel(panel)
    }

    fn close_panel(panel: String) {
        T::close_panel(panel)
    }
}

impl<T: Extension + panels::Panels> service::Service for __PanelsOnly<T> {
    fn start() -> Result<(), String> {
        Err("extension does not implement a background service".to_owned())
    }

    fn on_event(_event: service::Event) {}

    fn stop() {}
}

/// Internal adapter used by [`export_service!`] so service extensions do not have to implement
/// [`panels::Panels`].
#[doc(hidden)]
pub struct __ServiceOnly<T>(std::marker::PhantomData<T>);

impl<T: Extension + service::Service> Extension for __ServiceOnly<T> {
    fn manifest() -> Manifest {
        T::manifest()
    }

    fn run_command(
        command: String,
        invocation: commands::Invocation,
    ) -> Result<Option<String>, String> {
        T::run_command(command, invocation)
    }
}

impl<T: Extension + service::Service> panels::Panels for __ServiceOnly<T> {
    fn open_panel(panel: String, _state: Option<String>) -> Result<ui::ViewTree, String> {
        Err(format!("extension does not implement panel {panel:?}"))
    }

    fn panel_event(panel: String, _event: panels::Event) -> Result<ui::ViewTree, String> {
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

impl<T: Extension + service::Service> service::Service for __ServiceOnly<T> {
    fn start() -> Result<(), String> {
        T::start()
    }

    fn on_event(event: service::Event) {
        T::on_event(event)
    }

    fn stop() {
        T::stop()
    }
}

#[doc(hidden)]
#[macro_export]
macro_rules! __export_impl {
    ($ty:ty) => {
        #[doc(hidden)]
        type __KirinExport = $ty;
        #[cfg(target_arch = "wasm32")]
        $crate::__wit_export_full!(__KirinExport with_types_in $crate);
        // `wit-bindgen` emits `#[export_name = "...:..."]` symbols for the Wasm component ABI,
        // which `rust-lld` rejects in ELF version scripts when `cdylib` examples are linked on
        // Linux during `cargo test --workspace`. Keep type-checking active on host targets.
        #[cfg(not(target_arch = "wasm32"))]
        #[doc(hidden)]
        pub extern "C" fn __kirin_export_typecheck() {
            let _ = <__KirinExport as $crate::Extension>::manifest;
            let _ = <__KirinExport as $crate::Extension>::run_command;
            let _ = <__KirinExport as $crate::panels::Panels>::open_panel;
            let _ = <__KirinExport as $crate::panels::Panels>::panel_event;
            let _ = <__KirinExport as $crate::panels::Panels>::panel_rows;
            let _ = <__KirinExport as $crate::panels::Panels>::save_panel;
            let _ = <__KirinExport as $crate::panels::Panels>::close_panel;
            let _ = <__KirinExport as $crate::service::Service>::start;
            let _ = <__KirinExport as $crate::service::Service>::on_event;
            let _ = <__KirinExport as $crate::service::Service>::stop;
        }
    };
}

/// Registers a command-only extension implementing [`Extension`].
#[macro_export]
macro_rules! export {
    ($ty:ty) => {
        $crate::__export_impl!($crate::__CommandOnly<$ty>);
    };
}

/// Registers a panel extension implementing [`Extension`] and [`panels::Panels`].
#[macro_export]
macro_rules! export_panels {
    ($ty:ty) => {
        $crate::__export_impl!($crate::__PanelsOnly<$ty>);
    };
}

/// Registers a background service extension implementing [`Extension`] and [`service::Service`].
#[macro_export]
macro_rules! export_service {
    ($ty:ty) => {
        $crate::__export_impl!($crate::__ServiceOnly<$ty>);
    };
}

/// Registers a full extension implementing [`Extension`], [`panels::Panels`], and [`service::Service`].
#[macro_export]
macro_rules! export_full {
    ($ty:ty) => {
        $crate::__export_impl!($ty);
    };
}
