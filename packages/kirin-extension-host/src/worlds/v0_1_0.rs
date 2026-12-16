//! Version 0.1.0 of the extension API.
//!
//! The bindings are generated from the WIT of this version in
//! `packages/kirin-extension-api/wit/since_v0.1.0`. Section host traits are implemented in
//! `crate::interfaces::*_v0_1_0` so future worlds can reuse unchanged interface adapters.

use crate::{State, connection, fail_first_request};
use kirin_extension_protocol::{
    self as protocol, Capabilities, Failure, FsAccess, Message, NetworkPolicy, Outcome, Request,
    SocketEndpoint, SocketProtocol,
    capabilities::{
        MAX_HTTP_HOSTS, MAX_SOCKET_ENDPOINTS, extract_url_authority, validate_http_host_pattern,
    },
    commands::{
        AppliesTo, Command, DecompilerToken, DecompilerTokenKind, Invocation, InvocationSource,
        Subject,
    },
};
use wasmtime::{
    Engine, Store,
    component::{Component, HasSelf, Linker},
};

wasmtime::component::bindgen!({
    path: "../kirin-extension-api/wit/since_v0.1.0",
    world: "kirin",
    imports: { default: trappable },
    exports: { default: async },
});

mod panels_world {
    wasmtime::component::bindgen!({
        path: "../kirin-extension-api/wit/since_v0.1.0",
        world: "kirin-panels",
        imports: { default: trappable },
        exports: { default: async },
    });
}

mod service_world {
    wasmtime::component::bindgen!({
        path: "../kirin-extension-api/wit/since_v0.1.0",
        world: "kirin-service",
        imports: { default: trappable },
        exports: { default: async },
    });
}

use exports::kirin::extension::extension;
use kirin::extension::{commands, common, preferences, ui as wit_panels};
use panels_world::exports::kirin::extension::panels as panel_guest;
use panels_world::kirin::extension::ui as panel_ui;
use service_world::exports::kirin::extension::service as service_guest;

/// Instantiates `component` in a store with `state` and serves requests until shutdown or trap.
pub async fn serve(engine: &Engine, component: &Component, state: State) {
    let load = |e: wasmtime::Error| Failure::Load(format!("{e:#}"));
    let mut linker = Linker::new(engine);
    if let Err(failure) = State::add_wasi(&mut linker) {
        fail_first_request(failure);
        return;
    }
    if let Err(failure) =
        Kirin::add_to_linker::<State, HasSelf<State>>(&mut linker, |state| state).map_err(load)
    {
        fail_first_request(failure);
        return;
    }
    let mut store = Store::new(engine, state);
    store.limiter(|state| &mut state.limits);
    let raw_instance = match linker
        .instantiate_async(&mut store, component)
        .await
        .map_err(load)
    {
        Ok(instance) => instance,
        Err(failure) => {
            fail_first_request(failure);
            return;
        }
    };
    let instance = match Kirin::new(&mut store, &raw_instance).map_err(load) {
        Ok(instance) => instance,
        Err(failure) => {
            fail_first_request(failure);
            return;
        }
    };
    let panels_instance = panels_world::KirinPanels::new(&mut store, &raw_instance).ok();
    let service_instance = service_world::KirinService::new(&mut store, &raw_instance).ok();
    let ext = instance.kirin_extension_extension();
    let panels = panels_instance.as_ref().map(|p| p.kirin_extension_panels());
    let service = service_instance
        .as_ref()
        .map(|s| s.kirin_extension_service());

    loop {
        let envelope = match connection::read_request() {
            Ok(Some(envelope)) => envelope,
            Ok(None) => return,
            Err(error) => {
                eprintln!("kirin-extension-host: cannot read request: {error}");
                return;
            }
        };
        if matches!(envelope.payload, Request::Shutdown) {
            return;
        }
        store.data_mut().request_id = envelope.id;
        let (result, poisoned) =
            handle_request(&mut store, ext, panels, service, envelope.payload).await;
        connection::send_message(envelope.id, Message::Done(result));
        if poisoned {
            // A Wasmtime trap poisons the instance; exit so Kirin starts a fresh host next time.
            return;
        }
    }
}

async fn handle_request(
    store: &mut Store<State>,
    ext: &extension::Guest,
    panels: Option<&panel_guest::Guest>,
    service: Option<&service_guest::Guest>,
    request: Request,
) -> (Result<Outcome, Failure>, bool) {
    match request {
        Request::Manifest => {
            store.data_mut().running = false;
            store.data().policy.end_request();
            match ext.call_manifest(&mut *store).await {
                Ok(manifest) => (
                    manifest_of(manifest, panels.is_some(), service.is_some())
                        .map(|m| Outcome::Manifest(Box::new(m))),
                    false,
                ),
                Err(error) => (Err(Failure::Trap(format!("{error:#}"))), true),
            }
        }
        Request::Run {
            command,
            invocation,
            network,
        } => {
            store.data_mut().running = true;
            store.data().policy.begin_request(network);
            let invocation = wit_invocation(invocation);
            let outcome = match ext
                .call_run_command(&mut *store, &command, &invocation)
                .await
            {
                Ok(Ok(message)) => (Ok(Outcome::Ran(message)), false),
                Ok(Err(message)) => (Err(Failure::Command(message)), false),
                Err(error) => (Err(Failure::Trap(format!("{error:#}"))), true),
            };
            if !store.data().service_active {
                store.data().policy.end_request();
                store.data_mut().running = false;
            }
            outcome
        }
        Request::OpenPanel {
            panel,
            state,
            network,
        } => {
            let Some(panels) = panels else {
                return (
                    Err(Failure::Command(
                        "Extension does not export the panels interface".into(),
                    )),
                    false,
                );
            };
            store.data_mut().running = true;
            store.data().policy.begin_request(network);
            let outcome = match panels
                .call_open_panel(&mut *store, &panel, state.as_deref())
                .await
            {
                Ok(Ok(tree)) => {
                    let tree = protocol_view_tree(tree);
                    match tree.validate() {
                        Ok(()) => (Ok(Outcome::PanelTree(tree)), false),
                        Err(reason) => (Err(Failure::Command(reason)), false),
                    }
                }
                Ok(Err(message)) => (Err(Failure::Command(message)), false),
                Err(error) => (Err(Failure::Trap(format!("{error:#}"))), true),
            };
            if !store.data().service_active {
                store.data().policy.end_request();
                store.data_mut().running = false;
            }
            outcome
        }
        Request::PanelEvent {
            panel,
            event,
            network,
        } => {
            let Some(panels) = panels else {
                return (
                    Err(Failure::Command(
                        "Extension does not export the panels interface".into(),
                    )),
                    false,
                );
            };
            store.data_mut().running = true;
            store.data().policy.begin_request(network);
            let wit_event = wit_panel_event(event);
            let outcome = match panels
                .call_panel_event(&mut *store, &panel, &wit_event)
                .await
            {
                Ok(Ok(tree)) => {
                    let tree = protocol_view_tree(tree);
                    match tree.validate() {
                        Ok(()) => (Ok(Outcome::PanelTree(tree)), false),
                        Err(reason) => (Err(Failure::Command(reason)), false),
                    }
                }
                Ok(Err(message)) => (Err(Failure::Command(message)), false),
                Err(error) => (Err(Failure::Trap(format!("{error:#}"))), true),
            };
            if !store.data().service_active {
                store.data().policy.end_request();
                store.data_mut().running = false;
            }
            outcome
        }
        Request::PanelRows {
            panel,
            key,
            start,
            count,
            sort,
            network,
        } => {
            let Some(panels) = panels else {
                return (Ok(Outcome::PanelRows(Vec::new())), false);
            };
            store.data_mut().running = true;
            store.data().policy.begin_request(network);
            let wit_sort = sort.map(|s| panel_ui::TableSort {
                column: s.column,
                descending: s.descending,
            });
            let outcome = match panels
                .call_panel_rows(&mut *store, &panel, &key, start, count, wit_sort)
                .await
            {
                Ok(rows) => (
                    Ok(Outcome::PanelRows(
                        rows.into_iter().map(protocol_table_row).collect(),
                    )),
                    false,
                ),
                Err(error) => (Err(Failure::Trap(format!("{error:#}"))), true),
            };
            if !store.data().service_active {
                store.data().policy.end_request();
                store.data_mut().running = false;
            }
            outcome
        }
        Request::SavePanel { panel } => {
            let Some(panels) = panels else {
                return (Ok(Outcome::PanelState(None)), false);
            };
            store.data_mut().running = true;
            store.data().policy.begin_request(NetworkPolicy::DenyAll);
            let outcome = match panels.call_save_panel(&mut *store, &panel).await {
                Ok(state) => (Ok(Outcome::PanelState(state)), false),
                Err(error) => (Err(Failure::Trap(format!("{error:#}"))), true),
            };
            if !store.data().service_active {
                store.data().policy.end_request();
                store.data_mut().running = false;
            }
            outcome
        }
        Request::ClosePanel { panel } => {
            let Some(panels) = panels else {
                return (Ok(Outcome::PanelClosed), false);
            };
            store.data_mut().running = true;
            store.data().policy.begin_request(NetworkPolicy::DenyAll);
            let outcome = match panels.call_close_panel(&mut *store, &panel).await {
                Ok(()) => (Ok(Outcome::PanelClosed), false),
                Err(error) => (Err(Failure::Trap(format!("{error:#}"))), true),
            };
            if !store.data().service_active {
                store.data().policy.end_request();
                store.data_mut().running = false;
            }
            outcome
        }
        Request::StartService { network } => {
            let Some(service) = service else {
                return (
                    Err(Failure::Command(
                        "Extension does not export the service interface".into(),
                    )),
                    false,
                );
            };
            store.data_mut().running = true;
            store.data_mut().service_active = true;
            store.data().policy.begin_request(network);
            match service.call_start(&mut *store).await {
                Ok(Ok(())) => (Ok(Outcome::ServiceStarted), false),
                Ok(Err(message)) => {
                    store.data_mut().service_active = false;
                    store.data().policy.end_request();
                    store.data_mut().running = false;
                    (Err(Failure::Command(message)), false)
                }
                Err(error) => {
                    store.data_mut().service_active = false;
                    store.data().policy.end_request();
                    store.data_mut().running = false;
                    (Err(Failure::Trap(format!("{error:#}"))), true)
                }
            }
        }
        Request::ServiceEvent { event } => {
            let Some(service) = service else {
                return (Ok(Outcome::ServiceEventHandled), false);
            };
            store.data_mut().running = true;
            let wit_event = match event {
                protocol::ServiceEventPayload::ProjectOpened => service_guest::Event::ProjectOpened,
                protocol::ServiceEventPayload::ProjectClosed => service_guest::Event::ProjectClosed,
                protocol::ServiceEventPayload::AnalysisCompleted => {
                    service_guest::Event::AnalysisCompleted
                }
                protocol::ServiceEventPayload::AnnotationsChanged => {
                    service_guest::Event::AnnotationsChanged
                }
                protocol::ServiceEventPayload::SelectionChanged(addr) => {
                    service_guest::Event::SelectionChanged(addr)
                }
            };
            let outcome = match service.call_on_event(&mut *store, wit_event).await {
                Ok(()) => (Ok(Outcome::ServiceEventHandled), false),
                Err(error) => (Err(Failure::Trap(format!("{error:#}"))), true),
            };
            if !store.data().service_active {
                store.data().policy.end_request();
                store.data_mut().running = false;
            }
            outcome
        }
        Request::StopService => {
            let Some(service) = service else {
                store.data_mut().service_active = false;
                store.data().policy.end_request();
                store.data_mut().running = false;
                return (Ok(Outcome::ServiceStopped), false);
            };
            let outcome = match service.call_stop(&mut *store).await {
                Ok(()) => (Ok(Outcome::ServiceStopped), false),
                Err(error) => (Err(Failure::Trap(format!("{error:#}"))), true),
            };
            store.data_mut().service_active = false;
            store.data().policy.end_request();
            store.data_mut().running = false;
            outcome
        }
        Request::SetNetworkPolicy { network } => {
            if store.data().service_active {
                store.data().policy.begin_request(network);
            }
            (Ok(Outcome::NetworkPolicyUpdated), false)
        }
        Request::Shutdown => (Ok(Outcome::Ran(None)), false),
    }
}

fn wit_panel_event(event: protocol::PanelEvent) -> panel_guest::Event {
    match event {
        protocol::PanelEvent::Button(key) => panel_guest::Event::Button(key),
        protocol::PanelEvent::TextChanged { key, value } => {
            panel_guest::Event::TextChanged((key, value))
        }
        protocol::PanelEvent::NumberChanged { key, value } => {
            panel_guest::Event::NumberChanged((key, value))
        }
        protocol::PanelEvent::CheckboxChanged { key, checked } => {
            panel_guest::Event::CheckboxChanged((key, checked))
        }
        protocol::PanelEvent::ChoiceChanged { key, value } => {
            panel_guest::Event::ChoiceChanged((key, value))
        }
        protocol::PanelEvent::CursorMoved(address) => panel_guest::Event::CursorMoved(address),
        protocol::PanelEvent::Refresh => panel_guest::Event::Refresh,
    }
}

fn protocol_view_tree(tree: panel_ui::ViewTree) -> protocol::ViewTree {
    protocol::ViewTree {
        root: tree.root,
        nodes: tree
            .nodes
            .into_iter()
            .map(|node| protocol::ViewNode {
                key: node.key,
                kind: match node.kind {
                    panel_ui::NodeKind::Column(c) => protocol::NodeKind::Column(c),
                    panel_ui::NodeKind::Row(c) => protocol::NodeKind::Row(c),
                    panel_ui::NodeKind::Heading(h) => protocol::NodeKind::Heading(h),
                    panel_ui::NodeKind::Text(t) => protocol::NodeKind::Text(protocol::TextNode {
                        text: t.text,
                        style: match t.style {
                            panel_ui::TextStyle::Normal => protocol::TextStyle::Normal,
                            panel_ui::TextStyle::Muted => protocol::TextStyle::Muted,
                            panel_ui::TextStyle::Monospace => protocol::TextStyle::Monospace,
                            panel_ui::TextStyle::Error => protocol::TextStyle::Error,
                        },
                    }),
                    panel_ui::NodeKind::AddressLink(l) => {
                        protocol::NodeKind::AddressLink(protocol::AddressLink {
                            address: l.address,
                            label: l.label,
                        })
                    }
                    panel_ui::NodeKind::Table(t) => {
                        protocol::NodeKind::Table(protocol::TableNode {
                            columns: t
                                .columns
                                .into_iter()
                                .map(|c| protocol::TableColumn {
                                    label: c.label,
                                    sortable: c.sortable,
                                })
                                .collect(),
                            row_count: t.row_count,
                            sort: t.sort.map(|s| protocol::TableSort {
                                column: s.column,
                                descending: s.descending,
                            }),
                        })
                    }
                    panel_ui::NodeKind::Tree(t) => protocol::NodeKind::Tree(protocol::TreeNode {
                        roots: t.roots,
                        items: t
                            .items
                            .into_iter()
                            .map(|item| protocol::TreeItem {
                                key: item.key,
                                label: item.label,
                                detail: item.detail,
                                address: item.address,
                                children: item.children,
                            })
                            .collect(),
                    }),
                    panel_ui::NodeKind::Button(b) => {
                        protocol::NodeKind::Button(protocol::ButtonNode {
                            label: b.label,
                            style: match b.style {
                                panel_ui::ButtonStyle::Normal => protocol::ButtonStyle::Normal,
                                panel_ui::ButtonStyle::Primary => protocol::ButtonStyle::Primary,
                                panel_ui::ButtonStyle::Destructive => {
                                    protocol::ButtonStyle::Destructive
                                }
                            },
                            disabled: b.disabled,
                        })
                    }
                    panel_ui::NodeKind::TextField(f) => {
                        protocol::NodeKind::TextField(protocol::TextInputNode {
                            label: f.label,
                            value: f.value,
                            placeholder: f.placeholder,
                        })
                    }
                    panel_ui::NodeKind::NumberField(f) => {
                        protocol::NodeKind::NumberField(protocol::NumberInputNode {
                            label: f.label,
                            value: f.value,
                            min: f.min,
                            max: f.max,
                        })
                    }
                    panel_ui::NodeKind::CheckBox(c) => {
                        protocol::NodeKind::CheckBox(protocol::CheckboxNode {
                            label: c.label,
                            checked: c.checked,
                        })
                    }
                    panel_ui::NodeKind::Select(s) => {
                        protocol::NodeKind::Select(protocol::SelectNode {
                            label: s.label,
                            value: s.value,
                            options: s
                                .options
                                .into_iter()
                                .map(|o| protocol::ui::ChoiceOption {
                                    value: o.value,
                                    label: o.label,
                                })
                                .collect(),
                        })
                    }
                    panel_ui::NodeKind::Code(c) => protocol::NodeKind::Code(c),
                    panel_ui::NodeKind::EmptyState(e) => {
                        protocol::NodeKind::EmptyState(protocol::EmptyStateNode {
                            title: e.title,
                            description: e.description,
                        })
                    }
                    panel_ui::NodeKind::Progress(p) => {
                        protocol::NodeKind::Progress(protocol::ProgressNode {
                            done: p.done,
                            total: p.total,
                            message: p.message,
                        })
                    }
                },
            })
            .collect(),
    }
}

fn protocol_table_row(row: panel_ui::TableRow) -> protocol::TableRow {
    protocol::TableRow {
        key: row.key,
        cells: row
            .cells
            .into_iter()
            .map(|cell| match cell {
                panel_ui::TableCell::Text(t) => protocol::TableCell::Text(t),
                panel_ui::TableCell::AddressLink(l) => {
                    protocol::TableCell::AddressLink(protocol::AddressLink {
                        address: l.address,
                        label: l.label,
                    })
                }
            })
            .collect(),
    }
}

fn wit_invocation(invocation: Invocation) -> commands::Invocation {
    let subject = match invocation.subject {
        Subject::None => commands::Subject::None,
        Subject::Address(address) => commands::Subject::Address(address),
        Subject::Selection(ranges) => commands::Subject::Selection(
            ranges
                .into_iter()
                .map(|range| common::AddressRange {
                    start: range.start,
                    end: range.end,
                })
                .collect(),
        ),
        Subject::DecompilerToken(DecompilerToken {
            function,
            address,
            text,
            kind,
        }) => commands::Subject::DecompilerToken(commands::DecompilerToken {
            function,
            address,
            text,
            kind: match kind {
                DecompilerTokenKind::Function => commands::DecompilerTokenKind::Function,
                DecompilerTokenKind::Global => commands::DecompilerTokenKind::Global,
                DecompilerTokenKind::Local => commands::DecompilerTokenKind::Local,
                DecompilerTokenKind::Parameter => commands::DecompilerTokenKind::Parameter,
                DecompilerTokenKind::Field => commands::DecompilerTokenKind::Field,
                DecompilerTokenKind::TypeName => commands::DecompilerTokenKind::TypeName,
                DecompilerTokenKind::Other => commands::DecompilerTokenKind::Other,
            },
        }),
    };
    let source = match invocation.source {
        InvocationSource::Palette => commands::InvocationSource::Palette,
        InvocationSource::Shortcut => commands::InvocationSource::Shortcut,
        InvocationSource::MainMenu => commands::InvocationSource::MainMenu,
        InvocationSource::ContextMenu => commands::InvocationSource::ContextMenu,
    };
    commands::Invocation { subject, source }
}

//
// MARK: Manifests
//

fn is_alnum_lower(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit()
}

/// Validates an extension ID:
/// 1 to 64 ASCII lowercase letters, digits, `-`, and `.`, starting and ending with a letter or
/// digit, without `..`, and never `kirin` or starting with `kirin.`.
pub(crate) fn valid_extension_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !is_alnum_lower(bytes[0]) || !is_alnum_lower(bytes[bytes.len() - 1]) {
        return false;
    }
    if id.contains("..") || id == "kirin" || id.starts_with("kirin.") {
        return false;
    }
    bytes
        .iter()
        .all(|&b| is_alnum_lower(b) || b == b'-' || b == b'.')
}

/// Validates a local ID (command, panel, preference, menu group):
/// 1 to 64 ASCII lowercase letters, digits, and `-`, starting and ending with a letter or digit.
pub(crate) fn valid_local_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !is_alnum_lower(bytes[0]) || !is_alnum_lower(bytes[bytes.len() - 1]) {
        return false;
    }
    bytes.iter().all(|&b| is_alnum_lower(b) || b == b'-')
}

// Checks the manifest and converts it to the protocol's form.
fn manifest_of(
    manifest: extension::ExtensionManifest,
    exports_panels: bool,
    exports_service: bool,
) -> Result<protocol::Manifest, Failure> {
    if !valid_extension_id(&manifest.id) {
        return Err(Failure::Manifest(format!(
            "The extension ID {:?} must be 1 to 64 ASCII lowercase letters, digits, `-`, and `.`, \
             starting and ending with a letter or digit, without `..`, and not reserved for `kirin`",
            manifest.id
        )));
    }
    let mut commands: Vec<Command> = Vec::with_capacity(manifest.commands.len());
    for command in manifest.commands {
        if !valid_local_id(&command.id) {
            return Err(Failure::Manifest(format!(
                "The command ID {:?} must be 1 to 64 ASCII lowercase letters, digits, and `-`, \
                 starting and ending with a letter or digit",
                command.id
            )));
        }
        if commands.iter().any(|other| other.id == command.id) {
            return Err(Failure::Manifest(format!(
                "The command ID {:?} appears twice",
                command.id
            )));
        }
        commands.push(Command {
            id: command.id,
            label: command.label,
            description: command.description,
            applies_to: match command.applies_to {
                commands::AppliesTo::Always => AppliesTo::Always,
                commands::AppliesTo::Program => AppliesTo::Program,
                commands::AppliesTo::Function => AppliesTo::Function,
                commands::AppliesTo::Selection => AppliesTo::Selection,
            },
        });
    }
    let mut permissions: Vec<_> = manifest
        .permissions
        .into_iter()
        .map(|permission| match permission {
            common::Permission::EditProject => protocol::Permission::EditProject,
            common::Permission::RunInBackground => protocol::Permission::RunInBackground,
            common::Permission::ManageProjects => protocol::Permission::ManageProjects,
        })
        .collect();
    permissions.sort();
    permissions.dedup();

    let capabilities = capabilities_of(manifest.capabilities)?;

    let mut prefs: Vec<protocol::Preference> = Vec::with_capacity(manifest.preferences.len());
    for pref in manifest.preferences {
        if !valid_local_id(&pref.key) {
            return Err(Failure::Manifest(format!(
                "The preference key {:?} must be 1 to 64 ASCII lowercase letters, digits, and `-`, \
                 starting and ending with a letter or digit",
                pref.key
            )));
        }
        if prefs.iter().any(|other| other.key == pref.key) {
            return Err(Failure::Manifest(format!(
                "The preference key {:?} appears twice",
                pref.key
            )));
        }
        let kind = match pref.kind {
            preferences::PreferenceKind::Toggle(default) => {
                protocol::PreferenceKind::Toggle(default)
            }
            preferences::PreferenceKind::Number(n) => {
                if let (Some(min), Some(max)) = (n.min, n.max)
                    && min > max
                {
                    return Err(Failure::Manifest(format!(
                        "Preference {:?} has min ({min}) greater than max ({max})",
                        pref.key
                    )));
                }
                if n.min.is_some_and(|min| n.default < min)
                    || n.max.is_some_and(|max| n.default > max)
                {
                    return Err(Failure::Manifest(format!(
                        "Preference {:?} default {} is outside its min/max bounds",
                        pref.key, n.default
                    )));
                }
                protocol::PreferenceKind::Number(protocol::NumberPreference {
                    default: n.default,
                    min: n.min,
                    max: n.max,
                    step: n.step,
                })
            }
            preferences::PreferenceKind::Decimal(d) => {
                if !d.default.is_finite() {
                    return Err(Failure::Manifest(format!(
                        "Preference {:?} default must be finite",
                        pref.key
                    )));
                }
                if let (Some(min), Some(max)) = (d.min, d.max)
                    && min > max
                {
                    return Err(Failure::Manifest(format!(
                        "Preference {:?} has min ({min}) greater than max ({max})",
                        pref.key
                    )));
                }
                if d.min.is_some_and(|min| d.default < min)
                    || d.max.is_some_and(|max| d.default > max)
                {
                    return Err(Failure::Manifest(format!(
                        "Preference {:?} default {} is outside its min/max bounds",
                        pref.key, d.default
                    )));
                }
                protocol::PreferenceKind::Decimal(protocol::DecimalPreference {
                    default: d.default,
                    min: d.min,
                    max: d.max,
                    step: d.step,
                })
            }
            preferences::PreferenceKind::Text(default) => protocol::PreferenceKind::Text(default),
            preferences::PreferenceKind::Choice(c) => {
                if !c.options.iter().any(|opt| opt.value == c.default) {
                    return Err(Failure::Manifest(format!(
                        "Preference {:?} default {:?} is not in its options",
                        pref.key, c.default
                    )));
                }
                protocol::PreferenceKind::Choice(protocol::ChoicePreference {
                    default: c.default,
                    options: c
                        .options
                        .into_iter()
                        .map(|opt| protocol::ChoiceOption {
                            value: opt.value,
                            label: opt.label,
                        })
                        .collect(),
                })
            }
            preferences::PreferenceKind::Directory(dir) => {
                protocol::PreferenceKind::Directory(protocol::DirectoryPreference {
                    access: match dir.access {
                        preferences::FsAccess::Read => FsAccess::Read,
                        preferences::FsAccess::ReadWrite => FsAccess::ReadWrite,
                    },
                    default: dir.default,
                })
            }
            preferences::PreferenceKind::Url(url) => {
                if let Some(default) = &url.default {
                    extract_url_authority(default).map_err(|reason| {
                        Failure::Manifest(format!(
                            "URL preference {:?} has invalid default {default:?}: {reason}",
                            pref.key
                        ))
                    })?;
                }
                protocol::PreferenceKind::Url(protocol::UrlPreference {
                    default: url.default,
                })
            }
        };
        prefs.push(protocol::Preference {
            key: pref.key,
            label: pref.label,
            description: pref.description,
            kind,
        });
    }
    let mut menu_items: Vec<protocol::MenuItem> = Vec::with_capacity(manifest.menu_items.len());
    for item in manifest.menu_items {
        if !commands.iter().any(|c| c.id == item.command) {
            return Err(Failure::Manifest(format!(
                "Menu item references unknown command {:?}",
                item.command
            )));
        }
        let place = match item.place {
            extension::MenuPlace::Extensions => protocol::MenuPlace::Extensions,
            extension::MenuPlace::Address => protocol::MenuPlace::Address,
            extension::MenuPlace::Function => protocol::MenuPlace::Function,
            extension::MenuPlace::Selection => protocol::MenuPlace::Selection,
            extension::MenuPlace::Decompiler => protocol::MenuPlace::Decompiler,
        };
        if menu_items
            .iter()
            .any(|existing| existing.command == item.command && existing.place == place)
        {
            return Err(Failure::Manifest(format!(
                "Duplicate menu item for command {:?} in {place:?}",
                item.command
            )));
        }
        menu_items.push(protocol::MenuItem {
            command: item.command,
            place,
        });
    }

    if !manifest.panels.is_empty() && !exports_panels {
        return Err(Failure::Manifest(
            "Extension declares panels in its manifest but does not export the panels interface"
                .into(),
        ));
    }
    let mut panels: Vec<protocol::Panel> = Vec::with_capacity(manifest.panels.len());
    for panel in manifest.panels {
        if !valid_local_id(&panel.id) {
            return Err(Failure::Manifest(format!(
                "The panel ID {:?} must be 1 to 64 ASCII lowercase letters, digits, and `-`, \
                 starting and ending with a letter or digit",
                panel.id
            )));
        }
        if panels.iter().any(|other| other.id == panel.id) {
            return Err(Failure::Manifest(format!(
                "The panel ID {:?} appears twice",
                panel.id
            )));
        }
        if panel.title.trim().is_empty() {
            return Err(Failure::Manifest(format!(
                "Panel {:?} must have a non-empty title",
                panel.id
            )));
        }
        let placement = match panel.placement {
            wit_panels::PanelPlacement::Left => protocol::PanelPlacement::Left,
            wit_panels::PanelPlacement::Right => protocol::PanelPlacement::Right,
            wit_panels::PanelPlacement::Bottom => protocol::PanelPlacement::Bottom,
            wit_panels::PanelPlacement::Center => protocol::PanelPlacement::Center,
            wit_panels::PanelPlacement::Detached(size) => {
                if size.width == 0 || size.height == 0 {
                    return Err(Failure::Manifest(format!(
                        "Detached panel {:?} must have a non-zero window size",
                        panel.id
                    )));
                }
                protocol::PanelPlacement::Detached(protocol::WindowSize {
                    width: size.width,
                    height: size.height,
                })
            }
        };
        let scope = match panel.scope {
            wit_panels::PanelScope::ProgramView => protocol::PanelScope::ProgramView,
            wit_panels::PanelScope::Application => protocol::PanelScope::Application,
        };
        panels.push(protocol::Panel {
            id: panel.id,
            title: panel.title,
            placement,
            scope,
            follows_cursor: panel.follows_cursor,
        });
    }

    let service = match manifest.service {
        None => None,
        Some(cfg) => {
            let activation = match cfg.activation {
                extension::Activation::OnDemand => protocol::Activation::OnDemand,
                extension::Activation::OnWorkspaceOpen => protocol::Activation::OnWorkspaceOpen,
                extension::Activation::OnProgramOpen => protocol::Activation::OnProgramOpen,
            };
            if activation != protocol::Activation::OnDemand {
                if !exports_service {
                    return Err(Failure::Manifest(
                        "Extension declares a background service in its manifest but does not                          export the service interface"
                           .into(),
                    ));
                }
                if !permissions.contains(&protocol::Permission::RunInBackground) {
                    return Err(Failure::Manifest(
                        "Extension declares an auto-start service without declaring                          permission `run-in-background`"
                           .into(),
                    ));
                }
            }
            let mut events: Vec<_> = cfg
                .events
                .into_iter()
                .map(|e| match e {
                    extension::ServiceEvent::ProjectOpened => protocol::ServiceEvent::ProjectOpened,
                    extension::ServiceEvent::ProjectClosed => protocol::ServiceEvent::ProjectClosed,
                    extension::ServiceEvent::AnalysisCompleted => {
                        protocol::ServiceEvent::AnalysisCompleted
                    }
                    extension::ServiceEvent::AnnotationsChanged => {
                        protocol::ServiceEvent::AnnotationsChanged
                    }
                    extension::ServiceEvent::SelectionChanged => {
                        protocol::ServiceEvent::SelectionChanged
                    }
                })
                .collect();
            events.sort();
            events.dedup();
            Some(protocol::ServiceConfig { activation, events })
        }
    };

    Ok(protocol::Manifest {
        api: "0.1.0".into(),
        id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        description: manifest.description,
        permissions,
        capabilities,
        commands,
        menu_items,
        preferences: prefs,
        panels,
        service,
    })
}

fn capabilities_of(caps: extension::Capabilities) -> Result<Capabilities, Failure> {
    if caps.http_hosts.len() > MAX_HTTP_HOSTS {
        return Err(Failure::Manifest(format!(
            "Manifest declares {} HTTP hosts, exceeding the maximum of {MAX_HTTP_HOSTS}",
            caps.http_hosts.len()
        )));
    }
    if caps.socket_endpoints.len() > MAX_SOCKET_ENDPOINTS {
        return Err(Failure::Manifest(format!(
            "Manifest declares {} socket endpoints, exceeding the maximum of {MAX_SOCKET_ENDPOINTS}",
            caps.socket_endpoints.len()
        )));
    }

    let mut http_hosts = Vec::with_capacity(caps.http_hosts.len());
    for pattern in caps.http_hosts {
        let normalized = pattern.trim().to_ascii_lowercase();
        validate_http_host_pattern(&normalized).map_err(|reason| {
            Failure::Manifest(format!("Invalid HTTP host pattern {pattern:?}: {reason}"))
        })?;
        if !http_hosts.contains(&normalized) {
            http_hosts.push(normalized);
        }
    }

    let mut socket_endpoints = Vec::with_capacity(caps.socket_endpoints.len());
    for ep in caps.socket_endpoints {
        let host = ep.host.trim().to_ascii_lowercase();
        if host.is_empty()
            || host.contains('*')
            || host.contains('/')
            || host.contains(char::is_whitespace)
        {
            return Err(Failure::Manifest(format!(
                "Invalid socket endpoint host {:?}",
                ep.host
            )));
        }
        if ep.port == Some(0) {
            return Err(Failure::Manifest(format!(
                "Socket endpoint {:?} cannot specify port 0",
                ep.host
            )));
        }
        let endpoint = SocketEndpoint {
            host,
            port: ep.port,
            protocol: match ep.protocol {
                extension::SocketProtocol::Tcp => SocketProtocol::Tcp,
                extension::SocketProtocol::Udp => SocketProtocol::Udp,
                extension::SocketProtocol::Any => SocketProtocol::Any,
            },
            allow_bind: ep.allow_bind,
        };
        if !socket_endpoints.contains(&endpoint) {
            socket_endpoints.push(endpoint);
        }
    }

    Ok(Capabilities {
        http_hosts,
        socket_endpoints,
    })
}

#[cfg(test)]
mod tests {
    use super::{valid_extension_id, valid_local_id};

    #[test]
    fn extension_id_rules() {
        assert!(valid_extension_id("example.callers"));
        assert!(valid_extension_id("a"));
        assert!(valid_extension_id("my-ext.v2"));
        assert!(!valid_extension_id(""));
        assert!(!valid_extension_id(".leading"));
        assert!(!valid_extension_id("trailing."));
        assert!(!valid_extension_id("-leading"));
        assert!(!valid_extension_id("trailing-"));
        assert!(!valid_extension_id("a..b"));
        assert!(!valid_extension_id("kirin"));
        assert!(!valid_extension_id("kirin.internal"));
        assert!(valid_extension_id("kirin-extra"));
        assert!(!valid_extension_id(&"a".repeat(65)));
    }

    #[test]
    fn local_id_rules() {
        assert!(valid_local_id("rename-thunks"));
        assert!(valid_local_id("a"));
        assert!(!valid_local_id(""));
        assert!(!valid_local_id("-bad"));
        assert!(!valid_local_id("bad-"));
        assert!(!valid_local_id("no.dots"));
        assert!(!valid_local_id(&"a".repeat(65)));
    }
}
