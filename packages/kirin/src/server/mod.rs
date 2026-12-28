//! Desktop integration for Kirin's local MCP and scripting server.
//!
//! Bridges HTTP worker threads in [`kirin_app::local_server::ServerHandle`] onto the UI thread via an
//! `mpsc` channel driven by an async task on the main event loop.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use kirin_app::knowledge::{Batch, action::Action};
use kirin_app::preferences::ServerSettings;
use kirin_app::references::Index;
use std::path::PathBuf;

use kirin_app::analysis::open::{self, OpenRequest, PreparedProgram};
use kirin_app::local_server::{
    ActiveContext, AnalysisNoteInfo, AnalysisOptionsPatch, AnalysisStatusResult,
    AnalyzeProgramRequest, ClientSessionInfo, CloseProjectResult, CommitResult, HistoryResult,
    HostBridge, ImportBinaryRequest, ImportBinaryResult, KnowledgeEditFn, NavigateResult,
    OpenProjectRequest, OpenProjectResult, ProgramSnapshot, ProgramSummary, SaveProjectResult,
    ServerConfig, ServerHandle, ServerInfo, summarize_analysis_options,
};
use kirin_core::analysis::{AnalysisOptions, Lanes};
use kirin_core::note::Note;
use kirin_core::raw_image::{RawImage, RawRegion};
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
    pub sessions: RwSignal<Vec<ClientSessionInfo>, LocalStorage>,
    handle: StoredValue<Option<ServerHandle>, LocalStorage>,
    configured_port: StoredValue<u16, LocalStorage>,
    tx: StoredValue<Option<mpsc::Sender<PendingRequest>>, LocalStorage>,
    workspaces: StoredValue<Option<Workspaces>, LocalStorage>,
}

impl Server {
    pub(crate) fn new() -> Self {
        Self {
            status: RwSignal::new_local(ServerStatus::Stopped),
            sessions: RwSignal::new_local(Vec::new()),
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

    /// Rotates the persisted Bearer token, updating the active listener and discovery file live.
    pub fn regenerate_token(self) {
        let rotated = self
            .handle
            .with_value(|slot| slot.as_ref().map(|handle| handle.regenerate_token()));
        match rotated {
            Some(Ok(info)) => {
                log::info!(target: "kirin::server", "Rotated local MCP server Bearer token");
                self.status.set(ServerStatus::Running(info));
            }
            Some(Err(err)) => {
                log::error!(target: "kirin::server", "Failed to rotate Bearer token: {err}");
            }
            None => {
                let path = kirin_app::local_server::default_token_path();
                if let Err(err) = kirin_app::local_server::regenerate_persisted_token(&path) {
                    log::error!(target: "kirin::server", "Failed to rotate Bearer token: {err}");
                }
            }
        }
    }

    /// Disconnects a tracked MCP/RPC client session by its session ID.
    pub fn disconnect_session(self, id: &str) {
        let updated = self.handle.with_value(|slot| {
            let handle = slot.as_ref()?;
            handle.disconnect_session(id);
            Some(handle.sessions())
        });
        if let Some(list) = updated {
            self.sessions.set(list);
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
        if !self.sessions.with_untracked(|s| s.is_empty()) {
            self.sessions.set(Vec::new());
        }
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
    Undo {
        image: String,
        reply: mpsc::SyncSender<Result<HistoryResult, String>>,
    },
    Redo {
        image: String,
        reply: mpsc::SyncSender<Result<HistoryResult, String>>,
    },
    OpenProject {
        request: OpenProjectRequest,
        reply: mpsc::SyncSender<Result<OpenProjectResult, String>>,
    },
    ImportBinary {
        request: ImportBinaryRequest,
        reply: mpsc::SyncSender<Result<ImportBinaryResult, String>>,
    },
    SaveProject {
        image: String,
        path: Option<PathBuf>,
        reply: mpsc::SyncSender<Result<SaveProjectResult, String>>,
    },
    CloseProject {
        image: String,
        force: bool,
        reply: mpsc::SyncSender<Result<CloseProjectResult, String>>,
    },
    AnalyzeProgram {
        image: String,
        request: AnalyzeProgramRequest,
        reply: mpsc::SyncSender<Result<AnalysisStatusResult, String>>,
    },
    AnalysisStatus {
        image: String,
        reply: mpsc::SyncSender<Result<AnalysisStatusResult, String>>,
    },
    EditKnowledge {
        image: String,
        edit: KnowledgeEditFn,
        reply: mpsc::SyncSender<Result<u64, String>>,
    },
    CancelAnalysis {
        image: String,
        reply: mpsc::SyncSender<Result<bool, String>>,
    },
    AnalysisNotes {
        image: String,
        reply: mpsc::SyncSender<Result<Vec<AnalysisNoteInfo>, String>>,
    },
}

struct DesktopBridge {
    tx: mpsc::Sender<PendingRequest>,
}

impl DesktopBridge {
    fn roundtrip<T>(
        &self,
        build: impl FnOnce(mpsc::SyncSender<T>) -> PendingRequest,
    ) -> Result<T, String> {
        self.roundtrip_timeout(Duration::from_secs(30), build)
    }

    fn roundtrip_timeout<T>(
        &self,
        timeout: Duration,
        build: impl FnOnce(mpsc::SyncSender<T>) -> PendingRequest,
    ) -> Result<T, String> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx
            .send(build(reply_tx))
            .map_err(|_| "Kirin UI bridge is closed".to_owned())?;
        reply_rx
            .recv_timeout(timeout)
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

    fn undo(&self, image: &str) -> Result<HistoryResult, String> {
        let image = image.to_owned();
        self.roundtrip(|reply| PendingRequest::Undo { image, reply })?
    }

    fn redo(&self, image: &str) -> Result<HistoryResult, String> {
        let image = image.to_owned();
        self.roundtrip(|reply| PendingRequest::Redo { image, reply })?
    }

    fn open_project(&self, request: OpenProjectRequest) -> Result<OpenProjectResult, String> {
        self.roundtrip_timeout(Duration::from_secs(600), |reply| {
            PendingRequest::OpenProject { request, reply }
        })?
    }

    fn import_binary(&self, request: ImportBinaryRequest) -> Result<ImportBinaryResult, String> {
        self.roundtrip_timeout(Duration::from_secs(600), |reply| {
            PendingRequest::ImportBinary { request, reply }
        })?
    }

    fn save_project(
        &self,
        image: &str,
        path: Option<PathBuf>,
    ) -> Result<SaveProjectResult, String> {
        let image = image.to_owned();
        self.roundtrip_timeout(Duration::from_secs(120), |reply| {
            PendingRequest::SaveProject { image, path, reply }
        })?
    }

    fn close_project(&self, image: &str, force: bool) -> Result<CloseProjectResult, String> {
        let image = image.to_owned();
        self.roundtrip(|reply| PendingRequest::CloseProject {
            image,
            force,
            reply,
        })?
    }

    fn analyze_program(
        &self,
        image: &str,
        request: AnalyzeProgramRequest,
    ) -> Result<AnalysisStatusResult, String> {
        let image = image.to_owned();
        self.roundtrip_timeout(Duration::from_secs(600), |reply| {
            PendingRequest::AnalyzeProgram {
                image,
                request,
                reply,
            }
        })?
    }

    fn analysis_status(&self, image: &str) -> Result<AnalysisStatusResult, String> {
        let image = image.to_owned();
        self.roundtrip(|reply| PendingRequest::AnalysisStatus { image, reply })?
    }

    fn edit_knowledge(&self, image: &str, edit: KnowledgeEditFn) -> Result<u64, String> {
        let image = image.to_owned();
        self.roundtrip_timeout(Duration::from_secs(120), |reply| {
            PendingRequest::EditKnowledge { image, edit, reply }
        })?
    }

    fn cancel_analysis(&self, image: &str) -> Result<bool, String> {
        let image = image.to_owned();
        self.roundtrip(|reply| PendingRequest::CancelAnalysis { image, reply })?
    }

    fn analysis_notes(&self, image: &str) -> Result<Vec<AnalysisNoteInfo>, String> {
        let image = image.to_owned();
        self.roundtrip(|reply| PendingRequest::AnalysisNotes { image, reply })?
    }
}

async fn drive_requests(rx: mpsc::Receiver<PendingRequest>) {
    let mut last_rev = u64::MAX;
    let mut ticks: u32 = 0;
    loop {
        match rx.try_recv() {
            Ok(req) => handle_request(req).await,
            Err(mpsc::TryRecvError::Empty) => {
                ticks = ticks.wrapping_add(1);
                if let Some(app) = App::current() {
                    let sync = app.server.handle.with_value(|slot| {
                        let handle = slot.as_ref()?;
                        let rev = handle.session_revision();
                        let periodic = ticks.is_multiple_of(66)
                            && !app.server.sessions.with_untracked(|s| s.is_empty());
                        if rev != last_rev || periodic {
                            Some((rev, handle.sessions()))
                        } else {
                            None
                        }
                    });
                    if let Some((rev, list)) = sync {
                        last_rev = rev;
                        app.server.sessions.set(list);
                    }
                }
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
        PendingRequest::Undo { image, reply } => {
            let _ = reply.send(ui_history(&image, true).await);
        }
        PendingRequest::Redo { image, reply } => {
            let _ = reply.send(ui_history(&image, false).await);
        }
        PendingRequest::OpenProject { request, reply } => {
            tasks::run(async move {
                let _ = reply.send(ui_open_project(request).await);
            });
        }
        PendingRequest::ImportBinary { request, reply } => {
            tasks::run(async move {
                let _ = reply.send(ui_import_binary(request).await);
            });
        }
        PendingRequest::SaveProject { image, path, reply } => {
            tasks::run(async move {
                let _ = reply.send(ui_save_project(&image, path).await);
            });
        }
        PendingRequest::CloseProject {
            image,
            force,
            reply,
        } => {
            let _ = reply.send(ui_close_project(&image, force));
        }
        PendingRequest::AnalyzeProgram {
            image,
            request,
            reply,
        } => {
            tasks::run(async move {
                let _ = reply.send(ui_analyze_program(&image, request).await);
            });
        }
        PendingRequest::AnalysisStatus { image, reply } => {
            let _ = reply.send(ui_analysis_status(&image));
        }
        PendingRequest::EditKnowledge { image, edit, reply } => {
            tasks::run(async move {
                let _ = reply.send(ui_edit_knowledge(&image, edit).await);
            });
        }
        PendingRequest::CancelAnalysis { image, reply } => {
            let _ = reply.send(ui_cancel_analysis(&image));
        }
        PendingRequest::AnalysisNotes { image, reply } => {
            let _ = reply.send(ui_analysis_notes(&image));
        }
    }
}

fn active_workspace_context() -> Option<kirin_app::context::ProgramContext> {
    let workspaces = App::current()?.server.workspaces.get_value()?;
    let focused_key = workspaces.focused.get_untracked();
    workspaces.main.with_untracked(|list| {
        if let Some(key) = focused_key
            && let Some(ws) = list.iter().find(|w| w.key == key)
            && let Some(ctx) = ws.active_context_untracked()
        {
            return Some(ctx);
        }
        list.iter().find_map(|ws| ws.active_context_untracked())
    })
}

fn ui_list_programs() -> Vec<ProgramSummary> {
    let Some(app) = App::current() else {
        return Vec::new();
    };
    let active_image = active_workspace_context().map(|ctx| ctx.program.id.clone());
    app.hub.projects.with_untracked(|projects| {
        let mut out = Vec::new();
        for project in projects.values() {
            let project_title = project.title();
            let modified = project.modified();
            for prog in &project.programs {
                let architecture = app
                    .hub
                    .baselines
                    .with_untracked(|b| {
                        b.get(&prog.image)
                            .map(|x| x.view.program.architecture.clone())
                    })
                    .or_else(|| {
                        app.hub.contexts.with_untracked(|ctxs| {
                            ctxs.values()
                                .find(|c| c.program.id == prog.image)
                                .map(|c| c.program.architecture.clone())
                        })
                    })
                    .unwrap_or_default();
                out.push(ProgramSummary {
                    program_id: prog.image.clone(),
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
        program_id: ctx.program.id.clone(),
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
        return Ok(ctx.program.id.clone());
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

    let (program, references) = app
        .hub
        .contexts
        .with_untracked(|ctxs| {
            ctxs.values()
                .find(|c| c.program.id == image)
                .map(|c| (Arc::clone(&c.program), Arc::clone(&c.references)))
        })
        .or_else(|| {
            app.hub.baselines.with_untracked(|baselines| {
                baselines.get(&image).map(|b| {
                    let prog = Arc::clone(&b.view.program);
                    let refs = Arc::new(Index::new(&prog));
                    (prog, refs)
                })
            })
        })
        .ok_or_else(|| format!("No loaded program snapshot available for `{image}`"))?;

    let pcode = app
        .hub
        .pcode
        .with_untracked(|cache| cache.get(&image).map(|(_, p)| Arc::clone(p)));

    Ok(ProgramSnapshot {
        program_id: image,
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
        .filter(|ctx| ctx.program.id == image)
        .map(|ctx| ctx.source)
        .or_else(|| {
            app.hub.contexts.with_untracked(|ctxs| {
                ctxs.values()
                    .find(|ctx| ctx.program.id == image)
                    .map(|ctx| ctx.source)
            })
        })
        .ok_or_else(|| format!("No open program view found for `{image}`"))?;

    crate::panels::program::navigate(panel_id, address);
    Ok(NavigateResult {
        program_id: image,
        address,
    })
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
        program_id: image.to_owned(),
        revision: result,
        changes,
    })
}

async fn ui_history(image: &str, is_undo: bool) -> Result<HistoryResult, String> {
    let Some(latest) = crate::project::knowledge::document(image) else {
        return Err(format!("Project for `{image}` is busy or unavailable"));
    };
    let label = if is_undo {
        latest.undo_label()
    } else {
        latest.redo_label()
    };
    if label.is_none() {
        return Err(if is_undo {
            "Nothing to undo".into()
        } else {
            "Nothing to redo".into()
        });
    }
    let expected = latest.revision();
    let revision = crate::project::knowledge::edit(image, move || {
        let next = if is_undo {
            latest.undo(expected)?
        } else {
            latest.redo(expected)?
        };
        let rev = next.revision();
        Ok((Arc::new(next), rev))
    })
    .await?;
    Ok(HistoryResult {
        program_id: image.to_owned(),
        revision,
        label,
    })
}

async fn acquire_workspace(new_window: bool) -> Result<crate::workspace::frame::Workspace, String> {
    let workspaces = App::current()
        .and_then(|app| app.server.workspaces.get_value())
        .ok_or_else(|| "Kirin workspaces are not initialized".to_owned())?;

    if !new_window {
        let empty = workspaces
            .main
            .with_untracked(|list| list.iter().find(|ws| ws.project().is_none()).copied());
        if let Some(ws) = empty {
            return Ok(ws);
        }
    }

    let (tx, rx) = mpsc::sync_channel(1);
    crate::workspace::session::startup::open_window_then(move |ws| {
        let _ = tx.send(ws);
    });
    for _ in 0..400 {
        if let Ok(ws) = rx.try_recv() {
            return Ok(ws);
        }
        tasks::sleep(Duration::from_millis(25)).await;
    }
    Err("Timed out opening a new Kirin window".into())
}

fn find_project_workspace(project_image: &str) -> Option<crate::workspace::frame::Workspace> {
    let workspaces = App::current()?.server.workspaces.get_value()?;
    let window_key = App::current()?
        .hub
        .projects
        .with_untracked(|p| p.get(project_image).map(|state| state.window))?;
    workspaces.workspace_untracked(window_key)
}

fn summaries_for_images(images: &[String]) -> Vec<ProgramSummary> {
    ui_list_programs()
        .into_iter()
        .filter(|summary| images.contains(&summary.program_id))
        .collect()
}

async fn ui_open_project(request: OpenProjectRequest) -> Result<OpenProjectResult, String> {
    if !request.path.is_file() {
        return Err(format!(
            "Project file not found: {}",
            request.path.display()
        ));
    }
    let workspace = acquire_workspace(request.new_window).await?;
    let load = crate::project::files::Load::File(request.path.clone());
    let opening = crate::project::files::open(load.clone(), OpenRequest::default()).await?;

    let _zone = zgui::reactive::enter_non_reactive_zone();
    match opening {
        crate::project::files::Opening::AlreadyOpen(image) => {
            crate::workspace::session::projects::show_open_project(
                workspace,
                &image,
                crate::workspace::session::projects::AlreadyOpen::Project,
            );
            let images = App::current()
                .map(|app| {
                    app.hub.projects.with_untracked(|p| {
                        p.get(&image)
                            .map(|state| state.programs.iter().map(|p| p.image.clone()).collect())
                            .unwrap_or_else(|| vec![image.clone()])
                    })
                })
                .unwrap_or_else(|| vec![image]);
            Ok(OpenProjectResult {
                path: request.path.display().to_string(),
                already_open: true,
                programs: summaries_for_images(&images),
            })
        }
        crate::project::files::Opening::Opened(opened) => {
            let file = load.file();
            let adopted = crate::project::files::adopt(&load, *opened, workspace.key);
            let mut images = Vec::with_capacity(adopted.len());
            for program in adopted {
                let target = crate::analysis::runs::Target::imported(&program.prepared);
                images.push(program.prepared.view.program.id.clone());
                crate::workspace::dock::views::open(workspace, program.prepared, file.clone());
                if let Some(options) = program.pending {
                    crate::workspace::session::import::analyze_again(target, options);
                }
            }
            crate::extensions::on_program_opened(workspace);
            if let Some(workspaces) = App::current().and_then(|a| a.server.workspaces.get_value()) {
                workspaces
                    .recent
                    .update(|recent| recent.opened(request.path.clone()));
                workspaces.touch();
            }
            Ok(OpenProjectResult {
                path: request.path.display().to_string(),
                already_open: false,
                programs: summaries_for_images(&images),
            })
        }
    }
}

async fn ui_import_binary(request: ImportBinaryRequest) -> Result<ImportBinaryResult, String> {
    if !request.path.is_file() {
        return Err(format!("Binary file not found: {}", request.path.display()));
    }

    let initial_options = if request.analyze {
        let mut base = AnalysisOptions::default();
        if let Some(entry) = request.raw.as_ref().and_then(|r| r.entry) {
            base.entry = Some(entry);
        }
        let (options, _) = resolve_analysis_options(base, request.analysis_options.clone()).await?;
        Some(options)
    } else {
        None
    };

    let open_images = crate::project::files::open_images();
    let adding = request.into_project.is_some();
    let source = request.path.clone();
    let raw_spec = request.raw.clone();
    let members = request.members.clone();

    let (prepared, archive_knowledge): (Vec<PreparedProgram>, Option<kirin_app::knowledge::Knowledge>) = zgui::reactive::blocking(move || {
        let open_req = OpenRequest::default();
        if let Some(spec) = raw_spec {
            let file_len = std::fs::metadata(&source)
                .map_err(|err| format!("Could not read {}: {err}", source.display()))?
                .len();
            let regions = if let Some(specs) = spec.regions.filter(|r| !r.is_empty()) {
                let mut built = Vec::with_capacity(specs.len());
                for r in specs {
                    let region_source = match r.source_path {
                        Some(ref p) => {
                            let file = kirin_app::project::identify(p)?;
                            Some(file.id)
                        }
                        None => None,
                    };
                    built.push(RawRegion {
                        name: r.name,
                        offset: r.offset,
                        length: r.length,
                        address: r.address,
                        initialized: r.initialized,
                        readable: r.readable,
                        writable: r.writable,
                        executable: r.executable,
                        volatile: r.volatile,
                        source: region_source,
                    });
                }
                built
            } else {
                vec![RawRegion::file("code", 0, file_len, spec.base_address)]
            };
            let raw = RawImage {
                target: spec.target,
                isa: spec.isa,
                source_identity: open::source_identity(&source)?,
                regions,
            };
            let loaded = open_req
                .load(open::Target::Raw {
                    file: &source,
                    raw: &raw,
                })?
                .prepare()?;
            return Ok((vec![loaded], None));
        }

        if open::needs_raw_import(&source)? {
            return Err(format!(
                "{} has no recognized executable header. Pass `raw: {{ \"target\": \"...\", \"base_address\": 0 }}` to import it as a raw binary.",
                source.display()
            ));
        }

        if open::is_archive(&source) {
            let Some(selectors) = members.filter(|m| !m.is_empty()) else {
                let available: Vec<String> = open_req
                    .members(&source)?
                    .into_iter()
                    .map(|m| m.selector)
                    .collect();
                return Err(format!(
                    "{} is a static archive. Pass `members` with one or more member names. Available members (up to 30): {}",
                    source.display(),
                    available.into_iter().take(30).collect::<Vec<_>>().join(", ")
                ));
            };
            let imported = crate::forms::import_archive::import_members(
                &open_req,
                &source,
                &selectors,
                &open_images,
                adding,
            )?;
            return Ok((imported.programs, imported.knowledge));
        }

        let loaded = open_req.load(open::Target::File(&source))?.prepare()?;
        Ok((vec![loaded], None))
    })
    .await?;

    if prepared.is_empty() {
        return Err("No programs were imported from the file.".into());
    }

    let images: Vec<String> = prepared.iter().map(|p| p.view.program.id.clone()).collect();
    let first_image = images[0].clone();

    let already_open = App::current().is_some_and(|app| {
        app.hub
            .projects
            .with_untracked(|p| p.contains_key(&first_image))
    });
    if already_open {
        return Ok(ImportBinaryResult {
            programs: summaries_for_images(&images),
            project_file: App::current().and_then(|app| {
                app.hub.projects.with_untracked(|p| {
                    p.get(&first_image)
                        .and_then(|s| s.file.as_ref().map(|f| f.display().to_string()))
                })
            }),
            analysis_started: false,
            analysis_completed: !crate::analysis::runs::running_untracked(&first_image),
            analysis_error: None,
        });
    }

    let targets: Vec<crate::analysis::runs::Target> = prepared
        .iter()
        .map(crate::analysis::runs::Target::imported)
        .collect();

    if let Some(project_id) = request.into_project.as_deref() {
        let workspace = find_project_workspace(project_id)
            .ok_or_else(|| format!("Target project `{project_id}` is not open"))?;
        let state = App::current().and_then(|app| {
            app.hub.projects.with_untracked(|p| {
                p.get(project_id)
                    .filter(|s| s.status != crate::state::hub::ProjectStatus::Busy)
                    .map(|s| (s.document.clone(), s.file.clone()))
            })
        });
        let Some((Some(document), file)) = state else {
            return Err(format!(
                "Target project `{project_id}` is busy or unavailable"
            ));
        };
        crate::project::knowledge::set_busy(project_id, true);
        let project_programs: Vec<kirin_app::project::ProjectProgram> = prepared
            .iter()
            .map(|p| {
                kirin_app::project::ProjectProgram::new(&p.view.program, Some(p.source.clone()))
            })
            .collect();
        let (added, prepared) = zgui::reactive::blocking(move || {
            let res = crate::forms::import_target::add_programs(&document, &prepared);
            (res, prepared)
        })
        .await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        match added {
            Ok(knowledge) => {
                crate::project::knowledge::add_programs(project_id, project_programs, knowledge);
                for p in prepared {
                    crate::workspace::dock::views::open(workspace, p, file.clone());
                }
            }
            Err(err) => {
                crate::project::knowledge::set_busy(project_id, false);
                return Err(err);
            }
        }
    } else {
        let workspace = acquire_workspace(false).await?;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        if let Some(knowledge) = archive_knowledge {
            let project_programs: Vec<kirin_app::project::ProjectProgram> = prepared
                .iter()
                .map(|p| {
                    kirin_app::project::ProjectProgram::new(&p.view.program, Some(p.source.clone()))
                })
                .collect();
            let title = kirin_app::text::file_name(&request.path);
            crate::project::knowledge::install(
                project_programs,
                title,
                knowledge,
                None,
                workspace.key,
            );
        }
        for p in prepared {
            crate::workspace::dock::views::open(workspace, p, None);
        }
        // Wait for `knowledge::ensure` to finish initializing the project's working copy.
        for _ in 0..600 {
            if crate::project::knowledge::ready_untracked(&first_image) {
                break;
            }
            tasks::sleep(Duration::from_millis(50)).await;
        }
    }

    let mut analysis_started = false;
    let mut analysis_completed = false;
    let mut analysis_error = None;

    if let Some(options) = initial_options {
        let scan_folder = options.folder;
        crate::analysis::runs::start(
            targets,
            crate::analysis::runs::Choice {
                options,
                scan_folder,
            },
        );
        analysis_started = true;
        if request.wait_for_analysis {
            loop {
                let mut still_running = false;
                for img in &images {
                    match crate::analysis::runs::run_untracked(img) {
                        Some(crate::analysis::runs::RunState::Running) => {
                            still_running = true;
                        }
                        Some(crate::analysis::runs::RunState::Failed(err)) => {
                            analysis_error = Some(err);
                        }
                        None => {}
                    }
                }
                if !still_running {
                    analysis_completed = analysis_error.is_none();
                    break;
                }
                tasks::sleep(Duration::from_millis(50)).await;
            }
        }
    }

    let project_file = if let Some(save_path) = request.save_as {
        let saved = ui_save_project(&first_image, Some(save_path)).await?;
        Some(saved.path)
    } else {
        App::current().and_then(|app| {
            app.hub.projects.with_untracked(|p| {
                p.get(&first_image)
                    .and_then(|s| s.file.as_ref().map(|f| f.display().to_string()))
            })
        })
    };

    Ok(ImportBinaryResult {
        programs: summaries_for_images(&images),
        project_file,
        analysis_started,
        analysis_completed,
        analysis_error,
    })
}

async fn ui_save_project(image: &str, path: Option<PathBuf>) -> Result<SaveProjectResult, String> {
    let (saved, revision) = crate::project::files::save_to_path(image.to_owned(), path).await?;
    let _zone = zgui::reactive::enter_non_reactive_zone();
    if let Some(workspaces) = App::current().and_then(|a| a.server.workspaces.get_value()) {
        workspaces.recent.update(|recent| {
            recent.opened(saved.file.clone());
            recent.set_label(
                saved.file.clone(),
                saved.title.clone(),
                saved.detail.clone(),
            );
        });
        workspaces.touch();
    }
    Ok(SaveProjectResult {
        program_id: saved.image,
        path: saved.file.display().to_string(),
        title: saved.title,
        revision,
    })
}

fn ui_close_project(image: &str, force: bool) -> Result<CloseProjectResult, String> {
    let Some((modified, title)) = crate::project::files::modified(image) else {
        return Err(format!("No open project found for `{image}`"));
    };
    if modified && !force {
        return Err(format!(
            "Project `{title}` has unsaved changes. Call `save_project` first, or pass `force: true` to discard changes."
        ));
    }
    crate::workspace::session::projects::remove_project(image);
    Ok(CloseProjectResult {
        program_id: image.to_owned(),
        title,
        closed: true,
        discarded_changes: modified,
    })
}

async fn resolve_analysis_options(
    base: AnalysisOptions,
    patch: Option<AnalysisOptionsPatch>,
) -> Result<(AnalysisOptions, bool), String> {
    let Some(patch) = patch else {
        return Ok((base, false));
    };

    let mut options = base.clone();
    if let Some(dwarf) = patch.dwarf {
        options.dwarf = dwarf;
    }
    if let Some(pdb) = patch.pdb {
        options.pdb = pdb;
    }
    if let Some(lanes) = patch.lanes {
        options.lanes = match lanes {
            None => Lanes::Automatic,
            Some(count) => Lanes::Fixed(count),
        };
    }
    if let Some(folder) = patch.folder {
        options.folder = folder;
    }
    if let Some(signatures) = patch.signatures {
        options.signatures = signatures;
    }
    if let Some(entry) = patch.entry {
        options.entry = entry;
    }
    if let Some(svd_patch) = patch.svd_path {
        options.svd = match svd_patch {
            None => None,
            Some(path) => {
                let id = zgui::reactive::blocking(move || {
                    if !path.is_file() {
                        return Err(format!("SVD file not found: {}", path.display()));
                    }
                    let file = kirin_app::project::identify(&path)?;
                    kirin_app::analysis::peripherals::check(&file.id)?;
                    Ok::<_, String>(file.id)
                })
                .await?;
                Some(id)
            }
        };
    }

    let needs_full =
        options.dwarf != base.dwarf || options.pdb != base.pdb || options.entry != base.entry;
    Ok((options, needs_full))
}

async fn ui_analyze_program(
    image: &str,
    request: AnalyzeProgramRequest,
) -> Result<AnalysisStatusResult, String> {
    if matches!(
        crate::analysis::runs::run_untracked(image),
        Some(crate::analysis::runs::RunState::Running)
    ) {
        return Err(format!("Analysis is already running for `{image}`"));
    }

    let snap = ui_snapshot(Some(image))?;
    let source = snap
        .source
        .ok_or_else(|| format!("No source binary path recorded for `{image}`"))?;

    let already_analyzed = snap.program.analysis.is_some();
    let base = snap.program.analysis.clone().unwrap_or_default();
    let (options, needs_full) = resolve_analysis_options(base, request.options).await?;

    let before_revision = snap.program.revision;
    let before_notes = App::current()
        .map(|app| {
            app.hub
                .baselines
                .with_untracked(|b| b.get(image).map(|b| b.notes.len()).unwrap_or(0))
        })
        .unwrap_or(0);

    let choice = crate::analysis::runs::Choice {
        scan_folder: options.folder,
        options,
    };
    let target = crate::analysis::runs::Target {
        image: snap.program_id.clone(),
        name: snap.program.name.clone(),
        source,
        program: snap.program,
    };

    let mode = if already_analyzed && !request.reanalyze && !needs_full {
        crate::analysis::runs::apply(vec![target], choice);
        if request.wait {
            for _ in 0..2400 {
                let advanced = crate::analysis::runs::baseline(image)
                    .is_some_and(|p| p.revision > before_revision);
                if advanced {
                    break;
                }
                let failed_reason = App::current().and_then(|app| {
                    app.hub.baselines.with_untracked(|b| {
                        let notes = &b.get(image)?.notes;
                        if notes.len() > before_notes {
                            notes[before_notes..].iter().find_map(|note| match note {
                                Note::OptionsNotApplied { reason } => Some(reason.clone()),
                                _ => None,
                            })
                        } else {
                            None
                        }
                    })
                });
                if let Some(reason) = failed_reason {
                    return Err(reason);
                }
                tasks::sleep(Duration::from_millis(50)).await;
            }
        }
        "applied"
    } else {
        crate::analysis::runs::start(vec![target], choice);
        if request.wait {
            while matches!(
                crate::analysis::runs::run_untracked(image),
                Some(crate::analysis::runs::RunState::Running)
            ) {
                tasks::sleep(Duration::from_millis(50)).await;
            }
        }
        if already_analyzed {
            "reanalyzed"
        } else {
            "analyzed"
        }
    };

    let mut status = ui_analysis_status(image)?;
    status.mode = Some(mode.to_owned());
    Ok(status)
}

fn ui_analysis_status(image: &str) -> Result<AnalysisStatusResult, String> {
    let snap = ui_snapshot(Some(image))?;
    let (running, failed) = match crate::analysis::runs::run_untracked(&snap.program_id) {
        Some(crate::analysis::runs::RunState::Running) => (true, None),
        Some(crate::analysis::runs::RunState::Failed(err)) => (false, Some(err)),
        None => (false, None),
    };
    Ok(AnalysisStatusResult {
        program_id: snap.program_id,
        running,
        failed,
        functions_count: snap.program.functions.len(),
        peripherals_count: snap.program.peripheral_registers.len(),
        mode: None,
        options: snap
            .program
            .analysis
            .as_ref()
            .map(summarize_analysis_options),
    })
}

async fn ui_edit_knowledge(image: &str, edit: KnowledgeEditFn) -> Result<u64, String> {
    let snap = ui_snapshot(Some(image))?;
    let Some(latest) = crate::project::knowledge::document(image) else {
        return Err(format!("Project for `{image}` is busy or unavailable"));
    };
    let program = snap.program;
    let source = snap.source;
    crate::project::knowledge::edit(image, move || {
        let next = edit(latest, program, source)?;
        let rev = next.revision();
        Ok((Arc::new(next), rev))
    })
    .await
}

fn ui_cancel_analysis(image: &str) -> Result<bool, String> {
    let was_running = crate::analysis::runs::running_untracked(image);
    if was_running {
        crate::analysis::runs::cancel(image);
    }
    Ok(was_running)
}

fn ui_analysis_notes(image: &str) -> Result<Vec<AnalysisNoteInfo>, String> {
    let app = App::current().ok_or_else(|| "Kirin is not initialized".to_owned())?;
    let notes = app.hub.baselines.with_untracked(|b| {
        b.get(image)
            .map(|baseline| baseline.notes.as_ref().clone())
            .unwrap_or_default()
    });
    Ok(notes
        .iter()
        .map(|note| {
            let kind = match note {
                Note::Engine(_) => "engine",
                Note::ImportsUnreadable { .. } => "imports_unreadable",
                Note::ExportsUnreadable { .. } => "exports_unreadable",
                Note::NamesNotDemangled { .. } => "names_not_demangled",
                Note::Overlays { .. } => "overlays",
                Note::FixupsIncomplete { .. } => "fixups_incomplete",
                Note::PointersIncomplete { .. } => "pointers_incomplete",
                Note::DiscoveryUnavailable { .. } => "discovery_unavailable",
                Note::LabelDecodingFailed { .. } => "label_decoding_failed",
                Note::DecodingStopped { .. } => "decoding_stopped",
                Note::OptionsNotApplied { .. } => "options_not_applied",
                _ => "note",
            };
            AnalysisNoteInfo {
                kind: kind.to_owned(),
                message: kirin_app::analysis::messages::note_text(note),
            }
        })
        .collect())
}
