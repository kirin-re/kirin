//! Messages that Kirin exchanges with its extension host process, `kirin-extension-host`.
//!
//! Each active extension runs in a lazy-resident host process:
//!
//! 1. Immediately on startup, the host writes a [`Hello`] so Kirin can reject a host built from
//!    other message definitions.
//! 2. Kirin writes a [`Load`] specifying the `.wasm` component, compiled cache directory, and
//!    linear memory limit. The host loads and instantiates the component once.
//! 3. Kirin writes [`Envelope`]s carrying [`Request`]s, one at a time. While a request runs, the
//!    host writes [`Envelope`]s carrying [`Message`]s tagged with the same request ID. For each
//!    [`Message::Call`], Kirin writes one [`Envelope`] carrying a [`Return`].
//! 4. When the request finishes, the host writes [`Message::Done`] and waits for the next request
//!    (unless a Wasmtime trap poisoned the instance, in which case the host exits after sending
//!    [`Message::Done`]).
//! 5. Closing standard input or sending [`Request::Shutdown`] stops the host cleanly.
//!
//! The messages use the frames of `kirin_engine_protocol::frame`.
//!
//! These types are the newest version of the extension API in Rust form. The host converts the
//! calls of extensions built against older API versions into them, so Kirin handles only one
//! version.

pub mod annotations;
pub mod capabilities;
pub mod commands;
pub mod common;
pub mod data;
pub mod decompiler;
pub mod dialogs;
pub mod functions;
pub mod instructions;
pub mod notifications;
pub mod panels;
pub mod preferences;
pub mod program;
pub mod references;
pub mod service;
pub mod storage;
pub mod transactions;
pub mod types;
pub mod ui;
pub mod workspace;

pub use annotations::AnnotationKind;
pub use capabilities::{
    Capabilities, FilesystemPolicy, GrantedDirectory, MAX_HTTP_HOSTS, MAX_SOCKET_ENDPOINTS,
    NetworkPolicy, SocketEndpoint, SocketProtocol,
};
pub use commands::{
    AppliesTo, Command, DecompilerToken, DecompilerTokenKind, Invocation, InvocationSource, Subject,
};
pub use common::{CallError, Permission};
pub use data::{ArrayType, Classification as DataClassification, ClassifiedRange as DataClassifiedRange, DataType as ExtensionDataType, Scalar as DataScalar, StringEncoding, TypedData};
pub use dialogs::{ConfirmButton, DialogFile, Form as DialogForm};
pub use functions::Function;
pub use instructions::Instruction;
pub use notifications::NotificationTone;
pub use panels::{Panel, PanelEvent, PanelPlacement, PanelScope, WindowSize};
pub use preferences::{
    ChoiceOption, ChoicePreference, DecimalPreference, DirectoryPreference, FsAccess,
    NumberPreference, Preference, PreferenceKind, PreferenceValue, UrlPreference,
};
pub use program::{ProgramInfo, Region};
pub use references::Reference;
pub use service::{Activation, ServiceConfig, ServiceEvent, ServiceEventPayload};
pub use storage::Scope;
pub use workspace::{OpenedProject, ProjectState};
pub use types::{EnumBody, EnumMember, MAX_TYPE_SOURCE_BYTES, RecordBody, StructField, TypeBody, TypeDefinition, TypeKind as ExtensionTypeKind, TypeSummary};
pub use ui::{
    AddressLink, ButtonNode, ButtonStyle, CheckboxNode, ChoiceField, EmptyStateNode, Field,
    FieldKind, FieldValue, MAX_TREE_DEPTH, MAX_TREE_NODES, NodeKind, NumberField, NumberInputNode,
    ProgressNode, SelectNode, TableCell, TableColumn, TableNode, TableRow, TableSort, TextField,
    TextInputNode, TextNode, TextStyle, TreeItem, TreeNode, ViewNode, ViewTree,
};

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Version of the message definitions in this crate.
///
/// Postcard is not self-describing, so Kirin and the host must be built from the same message
/// definitions. Raise this version whenever the encoded form of a message changes, including a
/// change to a `kirin-core` type that a message carries.
pub const PROTOCOL: u32 = 11;

/// First frame the host writes. Its encoding does not change across protocol versions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// [`PROTOCOL`] version that the host was built with.
    pub protocol: u32,
}

impl Hello {
    /// Returns the hello of this build.
    pub fn current() -> Self {
        Self { protocol: PROTOCOL }
    }
}

/// Component that a host process loads on startup.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Load {
    /// Path of the `.wasm` component.
    pub component: PathBuf,

    /// Folder in which the host keeps compiled components between runs. Only Kirin writes to
    /// it.
    pub cache: PathBuf,

    /// Most bytes of linear memory the extension may grow to.
    pub memory: u64,

    /// Scoped WASI 0.3 filesystem preopens granted to this host process.
    pub filesystem: FilesystemPolicy,
}

/// Request-tagged frame exchanged between Kirin and a resident host process.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Envelope<T> {
    /// Request identifier assigned by Kirin.
    pub id: u64,
    pub payload: T,
}

//
// MARK: Requests
//

/// Work that a host process handles within one [`Envelope`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Request {
    /// Returns the extension's manifest as [`Outcome::Manifest`].
    Manifest,
    /// Runs one of the extension's commands.
    ///
    /// The outcome is [`Outcome::Ran`] with the message for the user, if the command returned
    /// one.
    Run {
        /// ID of the command within the extension.
        command: String,
        invocation: Invocation,
        /// Effective network policy for this run.
        network: NetworkPolicy,
    },
    /// Opens a dockable extension panel. Outcome is [`Outcome::PanelTree`].
    OpenPanel {
        panel: String,
        state: Option<String>,
        network: NetworkPolicy,
    },
    /// Delivers an event to an open extension panel. Outcome is [`Outcome::PanelTree`].
    PanelEvent {
        panel: String,
        event: PanelEvent,
        network: NetworkPolicy,
    },
    /// Fetches virtualized table rows `[start, start + count)`. Outcome is
    /// [`Outcome::PanelRows`].
    PanelRows {
        panel: String,
        key: String,
        start: u32,
        count: u32,
        sort: Option<TableSort>,
        network: NetworkPolicy,
    },
    /// Asks the panel for its opaque saved session state. Outcome is
    /// [`Outcome::PanelState`].
    SavePanel {
        panel: String,
    },
    /// Notifies the extension that a panel was closed. Outcome is
    /// [`Outcome::PanelClosed`].
    ClosePanel {
        panel: String,
    },
    /// Starts the extension's per-workspace background service.
    StartService {
        network: NetworkPolicy,
    },
    /// Delivers a subscribed workspace/program event to a running service.
    ServiceEvent {
        event: ServiceEventPayload,
    },
    /// Stops the extension's background service cleanly.
    StopService,
    /// Updates the active network policy of a resident host without restarting it.
    SetNetworkPolicy {
        network: NetworkPolicy,
    },
    /// Asks the resident host process to exit cleanly.
    Shutdown,
}

//
// MARK: Manifests
//

/// Named spot in a menu where an extension can place a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MenuPlace {
    Extensions,
    Address,
    Function,
    Selection,
    Decompiler,
}

/// Placement of one command in a [`MenuPlace`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuItem {
    /// Local command ID within the extension.
    pub command: String,
    pub place: MenuPlace,
}

/// Description of an extension that it returns from `manifest`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Version of the extension API that the component was built against, such as `0.1.0`.
    pub api: String,
    /// Stable identifier of the extension, such as `example.callers`.
    pub id: String,
    pub name: String,
    /// Version of the extension itself.
    pub version: String,
    pub description: String,
    /// Permissions the extension may ask for.
    pub permissions: Vec<Permission>,
    pub commands: Vec<Command>,
    /// Menu items declared by the extension.
    #[serde(default)]
    pub menu_items: Vec<MenuItem>,
    /// Preferences declared by the extension.
    #[serde(default)]
    pub preferences: Vec<Preference>,
    /// Dockable panels declared by the extension.
    #[serde(default)]
    pub panels: Vec<Panel>,
    /// Fixed WASI 0.3 network capabilities declared by the extension.
    #[serde(default)]
    pub capabilities: Capabilities,
    /// Optional per-workspace background service configuration.
    #[serde(default)]
    pub service: Option<ServiceConfig>,
}

//
// MARK: Messages
//

/// Frame that the host writes while it works on a request.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Message {
    /// Call that Kirin answers with one [`Return`].
    Call(Call),
    /// Line for Kirin's log.
    Log { level: Level, text: String },
    /// Progress of the run. `total` is zero when the amount of work is not known.
    Progress {
        done: u64,
        total: u64,
        message: String,
    },
    /// Sets or updates a named status-bar progress slot for this extension.
    ProgressSet {
        id: String,
        message: String,
        done: u64,
        total: u64,
    },
    /// Clears a previously set status-bar progress slot.
    ProgressClear { id: String },
    /// Shows a non-blocking toast in the owning workspace window.
    Notify {
        tone: NotificationTone,
        message: String,
    },
    /// Requests a live re-render of an open panel of this extension.
    InvalidatePanel { panel: String },
    /// Result of the request. It is the last frame the host writes for this request ID.
    Done(Result<Outcome, Failure>),
}

/// Importance of a log line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Debug,
    Info,
    Warning,
    Error,
}

/// Successful result of a [`Request`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Outcome {
    Manifest(Box<Manifest>),
    /// The command finished, with the message it returned for the user.
    Ran(Option<String>),
    /// View tree returned by `open-panel` or `panel-event`.
    PanelTree(ViewTree),
    /// Virtualized table rows returned by `panel-rows`.
    PanelRows(Vec<TableRow>),
    /// Opaque saved session state returned by `save-panel`.
    PanelState(Option<String>),
    /// Acknowledgement of `close-panel`.
    PanelClosed,
    /// Acknowledgement of `StartService`.
    ServiceStarted,
    /// Acknowledgement of `ServiceEvent`.
    ServiceEventHandled,
    /// Acknowledgement of `StopService`.
    ServiceStopped,
    /// Acknowledgement of `SetNetworkPolicy`.
    NetworkPolicyUpdated,
}

/// Reason a request failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    /// The component is not an extension of an API version that this host runs. The string is
    /// the reason, such as the versions it found.
    Unsupported(String),
    /// The component could not be read, compiled, or instantiated.
    Load(String),
    /// The extension trapped, such as on a panic or by passing its memory limit.
    Trap(String),
    /// The extension's manifest is malformed. The string says which field.
    Manifest(String),
    /// The command or panel handler returned an error. The string is its message for the user.
    Command(String),
}

//
// MARK: Calls
//

/// Call from the extension to Kirin, grouped by API interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Program(program::Call),
    Functions(functions::Call),
    Instructions(instructions::Call),
    References(references::Call),
    Annotations(annotations::Call),
    Preferences(preferences::Call),
    Storage(storage::Call),
    Dialogs(dialogs::Call),
    Types(types::Call),
    Data(data::Call),
    Decompiler(decompiler::Call),
    Transactions(transactions::Call),
    Workspace(workspace::Call),
}

/// Answer to a [`Call`], grouped by API interface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Return {
    Program(program::Return),
    Functions(functions::Return),
    Instructions(instructions::Return),
    References(references::Return),
    Annotations(annotations::Return),
    Preferences(preferences::Return),
    Storage(storage::Return),
    Dialogs(dialogs::Return),
    Types(types::Return),
    Data(data::Return),
    Decompiler(decompiler::Return),
    Transactions(transactions::Return),
    Workspace(workspace::Return),
}
