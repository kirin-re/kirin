//! Desktop integration for Kirin's local MCP and scripting server.
//!
//! Bridges HTTP worker threads in [`kirin_app::server::ServerHandle`] onto the UI thread via an
//! `mpsc` channel driven by an async task on the main event loop.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use kirin_app::knowledge::{Batch, action::Action};
use kirin_app::preferences::ServerSettings;
use kirin_app::references::Index;
use kirin_app::server::{
    ActiveContext, CommitResult, HostBridge, NavigateResult, ProgramSnapshot, ProgramSummary,
    ServerConfig, ServerHandle, ServerInfo,
};
use zgui::prelude::*;

use crate::state::App;
use crate::state::tasks;
use crate::workspace::dock::workspaces::Workspaces;

/// Current runtime state of the local MCP/RPC server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ServerStatus {
    #[default]
    Stopped,
    Running(ServerInfo),
    Failed(String),
}

/// Application-wide handle to the local MCP/RPC server.
#[derive(Copy, Clone)]
pub struct Server {
    pub status: RwSignal<ServerStatus, LocalStorage>,
    handle: StoredValue<Option<ServerHandle>, LocalStorage>,
    configured_port: StoredValue<u16, LocalStorage>,
    tx: StoredValue<Option<mpsc::Sender<PendingRequest>>, LocalStorage>,
    workspaces: StoredValue<Option<Workspaces>, LocalStorage>,
}

impl Server {
    pub(crate) fn new() -> Self {
        Self {
            status: RwSignal::new_local(ServerStatus::Stopped),
            handle: StoredValue::new_local(None),
            configured_port: StoredValue::new_local(0),
            tx: StoredValue::new_local(None),
            workspaces: StoredValue::new_local(None),
        }
    }

    /// Attaches the global workspace registry once `Workspaces::provide` has run.
    pub(crate) fn attach_workspaces(self, workspaces: Workspaces) {
        self.workspaces.set_value(Some(workspaces));
    }

    /// Synchronizes the running server with `settings`.
    ///
    /// Toggling `read_only` updates the active server live without restarting or rotating the
    /// bearer token. Changing `enabled` or `port` starts, stops, or restarts the listener.
    pub fn sync(self, settings: &ServerSettings) {
        if !settings.enabled {
            self.stop();
            return;
        }

        let same_port = self.configured_port.get_value() == settings.port;
        let updated_live = self.handle.with_value(|slot| {
            if let Some(handle) = slot.as_ref()
                && same_port
            {
                handle.set_read_only(settings.read_only);
                Some(handle.info())
            } else {
                None
            }
        });
        if let Some(info) = updated_live {
            self.status.set(ServerStatus::Running(info));
            return;
        }

        self.stop();

        let (tx, rx) = mpsc::channel();
        self.tx.set_value(Some(tx.clone()));
        tasks::run(drive_requests(rx));

        let bridge = Arc::new(DesktopBridge { tx });
        let config = ServerConfig {
            port: settings.port,
            read_only: settings.read_only,
            ..ServerConfig::default()
        };

        match ServerHandle::start(bridge, config) {
            Ok(handle) => {
                let info = handle.info();
                log::info!(
                    target: "kirin::server",
                    "Local MCP server listening on {} (read_only={})",
                    info.mcp_url,
                    info.read_only
                );
                self.configured_port.set_value(settings.port);
                self.handle.set_value(Some(handle));
                self.status.set(ServerStatus::Running(info));
            }
            Err(err) => {
                log::error!(
                    target: "kirin::server",
                    "Failed to start local MCP server: {err}"
                );
                self.tx.set_value(None);
                self.status.set(ServerStatus::Failed(err.to_string()));
            }
        }
    }

    /// Stops the server listener, removes its discovery file, and terminates the UI bridge task.
    pub fn stop(self) {
        self.handle.update_value(|slot| {
            if let Some(mut handle) = slot.take() {
                handle.stop();
            }
        });
        self.tx.set_value(None);
        if self.status.get_untracked() != ServerStatus::Stopped {
            self.status.set(ServerStatus::Stopped);
        }
    }
}

enum PendingRequest {
    ListPrograms {
        reply: mpsc::SyncSender<Vec<ProgramSummary>>,
    },
    ActiveContext {
        reply: mpsc::SyncSender<Option<ActiveContext>>,
    },
    Snapshot {
        image: Option<String>,
        reply: mpsc::SyncSender<Result<ProgramSnapshot, String>>,
    },
    Navigate {
        image: Option<String>,
        address: u64,
        reply: mpsc::SyncSender<Result<NavigateResult, String>>,
    },
    CommitBatch {
        image: String,
        batch: Batch,
        reply: mpsc::SyncSender<Result<CommitResult, String>>,
    },
}

struct DesktopBridge {
    tx: mpsc::Sender<PendingRequest>,
}

impl DesktopBridge {
    fn roundtrip<T>(&self, build: impl FnOnce(mpsc::SyncSender<T>) -> PendingRequest) -> Result<T, String> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx
            .send(build(reply_tx))
            .map_err(|_| "Kirin UI bridge is closed".to_owned())?;
        reply_rx
            .recv_timeout(Duration::from_secs(30))
            .map_err(|_| "Timed out waiting for Kirin UI thread".to_owned())
    }
}

impl HostBridge for DesktopBridge {
    fn list_programs(&self) -> Vec<ProgramSummary> {
        self.roundtrip(|reply| PendingRequest::ListPrograms { reply })
            .unwrap_or_default()
    }

    fn active_context(&self) -> Option<ActiveContext> {
        self.roundtrip(|reply| PendingRequest::ActiveContext { reply })
            .ok()
            .flatten()
    }

    fn snapshot(&self, image: Option<&str>) -> Result<ProgramSnapshot, String> {
        let image = image.map(str::to_owned);
        self.roundtrip(|reply| PendingRequest::Snapshot { image, reply })?
    }

    fn navigate(&self, image: Option<&str>, address: u64) -> Result<NavigateResult, String> {
        let image = image.map(str::to_owned);
        self.roundtrip(|reply| PendingRequest::Navigate {
            image,
            address,
            reply,
        })?
    }

    fn commit_batch(&self, image: &str, batch: Batch) -> Result<CommitResult, String> {
        let image = image.to_owned();
        self.roundtrip(|reply| PendingRequest::CommitBatch {
            image,
            batch,
            reply,
        })?
    }
}

async fn drive_requests(rx: mpsc::Receiver<PendingRequest>) {
    loop {
        match rx.try_recv() {
            Ok(req) => handle_request(req).await,
            Err(mpsc::TryRecvError::Empty) => {
                tasks::sleep(Duration::from_millis(15)).await;
            }
            Err(mpsc::TryRecvError::Disconnected) => break,
        }
    }
}

async fn handle_request(req: PendingRequest) {
    match req {
        PendingRequest::ListPrograms { reply } => {
            let _ = reply.send(ui_list_programs());
        }
        PendingRequest::ActiveContext { reply } => {
            let _ = reply.send(ui_active_context());
        }
        PendingRequest::Snapshot { image, reply } => {
            let _ = reply.send(ui_snapshot(image.as_deref()));
        }
        PendingRequest::Navigate {
            image,
            address,
            reply,
        } => {
            let _ = reply.send(ui_navigate(image.as_deref(), address));
        }
        PendingRequest::CommitBatch {
            image,
            batch,
            reply,
        } => {
            let res = ui_commit_batch(&image, batch).await;
            let _ = reply.send(res);
        }
    }
}

fn active_workspace_context() -> Option<kirin_app::context::ProgramContext> {
    let workspaces = App::current()?.server.workspaces.get_value()?;
    let focused_key = workspaces.focused.get_untracked();
    workspaces.main.with_untracked(|list| {
        if let Some(key) = focused_key
            && let Some(ws) = list.iter().find(|w| w.key == key)
            && let Some(ctx) = ws.active_context()
        {
            return Some(ctx);
        }
        list.iter().find_map(|ws| ws.active_context())
    })
}

fn ui_list_programs() -> Vec<ProgramSummary> {
    let Some(app) = App::current() else {
        return Vec::new();
    };
    let active_image = active_workspace_context().map(|ctx| ctx.program.image.clone());
    app.hub.projects.with_untracked(|projects| {
        let mut out = Vec::new();
        for project in projects.values() {
            let project_title = project.title();
            let modified = project.modified();
            for prog in &project.programs {
                let architecture = app
                    .hub
                    .baselines
                    .with_untracked(|b| b.get(&prog.image).map(|x| x.view.program.architecture.clone()))
                    .or_else(|| {
                        app.hub.contexts.with_untracked(|ctxs| {
                            ctxs.values()
                                .find(|c| c.program.image == prog.image)
                                .map(|c| c.program.architecture.clone())
                        })
                    })
                    .unwrap_or_default();
                out.push(ProgramSummary {
                    image: prog.image.clone(),
                    name: prog.name.clone(),
                    architecture,
                    project_title: project_title.clone(),
                    active: active_image.as_deref() == Some(prog.image.as_str()),
                    modified,
                });
            }
        }
        out
    })
}

fn ui_active_context() -> Option<ActiveContext> {
    let ctx = active_workspace_context()?;
    let selection = ctx.selection.byte_ranges().and_then(|ranges| {
        let first = ranges.first()?;
        let last = ranges.last()?;
        Some((first.start, last.end))
    });
    Some(ActiveContext {
        image: ctx.program.image.clone(),
        name: ctx.program.name.clone(),
        architecture: ctx.program.architecture.clone(),
        address: ctx.address(),
        selection,
    })
}

fn resolve_target_image(requested: Option<&str>) -> Result<String, String> {
    if let Some(img) = requested {
        return Ok(img.to_owned());
    }
    if let Some(ctx) = active_workspace_context() {
        return Ok(ctx.program.image.clone());
    }
    let app = App::current().ok_or_else(|| "Kirin is not initialized".to_owned())?;
    app.hub
        .projects
        .with_untracked(|projects| projects.keys().next().cloned())
        .ok_or_else(|| "No program is currently open in Kirin".to_owned())
}

fn ui_snapshot(requested_image: Option<&str>) -> Result<ProgramSnapshot, String> {
    let app = App::current().ok_or_else(|| "Kirin is not initialized".to_owned())?;
    let image = resolve_target_image(requested_image)?;

    let (knowledge, source) = app.hub.projects.with_untracked(|projects| {
        let project = projects
            .get(&image)
            .ok_or_else(|| format!("Program `{image}` is not open"))?;
        let doc = project
            .document
            .clone()
            .ok_or_else(|| format!("Project for `{image}` is not ready yet"))?;
        Ok::<_, String>((doc, project.source.clone()))
    })?;

    let (program, references) = app.hub.contexts.with_untracked(|ctxs| {
        ctxs.values()
            .find(|c| c.program.image == image)
            .map(|c| (Arc::clone(&c.program), Arc::clone(&c.references)))
    }).or_else(|| {
        app.hub.baselines.with_untracked(|baselines| {
            baselines.get(&image).map(|b| {
                let prog = Arc::clone(&b.view.program);
                let refs = Arc::new(Index::new(&prog));
                (prog, refs)
            })
        })
    }).ok_or_else(|| format!("No loaded program snapshot available for `{image}`"))?;

    let pcode = app
        .hub
        .pcode
        .with_untracked(|cache| cache.get(&image).map(|(_, p)| Arc::clone(p)));

    Ok(ProgramSnapshot {
        image,
        program,
        references,
        knowledge,
        source,
        pcode,
    })
}

fn ui_navigate(requested_image: Option<&str>, address: u64) -> Result<NavigateResult, String> {
    let app = App::current().ok_or_else(|| "Kirin is not initialized".to_owned())?;
    let image = resolve_target_image(requested_image)?;

    let panel_id = active_workspace_context()
        .filter(|ctx| ctx.program.image == image)
        .map(|ctx| ctx.source)
        .or_else(|| {
            app.hub.contexts.with_untracked(|ctxs| {
                ctxs.values()
                    .find(|ctx| ctx.program.image == image)
                    .map(|ctx| ctx.source)
            })
        })
        .ok_or_else(|| format!("No open program view found for `{image}`"))?;

    crate::panels::program::navigate(panel_id, address);
    Ok(NavigateResult { image, address })
}

async fn ui_commit_batch(image: &str, batch: Batch) -> Result<CommitResult, String> {
    let changes = batch.len();
    let Some(latest) = crate::project::knowledge::document(image) else {
        return Err(format!("Project for `{image}` is busy or unavailable"));
    };
    let expected_revision = latest.revision();
    let result = crate::project::knowledge::edit(image, move || {
        let next = latest.commit_batch(
            expected_revision,
            Action::RunExtension {
                extension: "MCP".into(),
                command: "edit".into(),
            },
            batch,
        )?;
        let revision = next.revision();
        Ok((Arc::new(next), revision))
    })
    .await?;

    Ok(CommitResult {
        image: image.to_owned(),
        revision: result,
        changes,
    })
}
