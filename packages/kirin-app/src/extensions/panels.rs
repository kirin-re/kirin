//! Dockable extension panel execution, event prioritization, and snapshot commit helpers
//!.

use super::{
    DialogAnswerer, Extension, RunError, Session, StagedRun, error_text, folder, preferences,
};
use crate::{knowledge::Knowledge, references::Index};
use kirin_analysis::{
    Cancellation,
    extension::{Error, Host, Report},
};
use kirin_core::program::Program;
use kirin_extension_protocol::{
    FilesystemPolicy, NetworkPolicy, Panel, PanelEvent, Permission, TableRow, TableSort, ViewTree,
};
use std::{
    collections::{BTreeMap, VecDeque},
    path::Path,
};

/// Returns the registered panel kind ID for an extension panel (`extension.<ext-id>.<panel-id>`).
pub fn panel_kind_id(extension_id: &str, panel_id: &str) -> String {
    format!("extension.{extension_id}.{panel_id}")
}

/// Returns the command ID registered for `"Show <title>"` of an extension panel.
pub fn show_panel_command_id(extension_id: &str, panel_id: &str) -> String {
    format!("extension.{extension_id}.panel.{panel_id}")
}

/// Snapshots and grants passed when running a panel handler on a worker thread.
pub struct PanelContext<'a> {
    pub extension: &'a Extension,
    pub panel: &'a Panel,
    pub program: &'a Program,
    pub references: &'a Index,
    pub knowledge: &'a Knowledge,
    pub granted: &'a [Permission],
    pub network: NetworkPolicy,
    pub filesystem: FilesystemPolicy,
    pub preferences: Option<&'a BTreeMap<String, serde_json::Value>>,
    pub storage_folder: Option<&'a Path>,
    pub dialogs: Option<DialogAnswerer<'a>>,
    pub source: Option<&'a Path>,
}

/// Output of `open-panel` or `panel-event` on a snapshot, ready to commit any staged edits.
pub struct StagedPanelTree {
    pub tree: ViewTree,
    pub staged: StagedRun,
}

fn make_session<'a>(
    ctx: PanelContext<'a>,
    default_folder: &Path,
    cancel: &Cancellation,
) -> Session<'a> {
    let manifest = &ctx.extension.manifest;
    let resolved_prefs = preferences::resolve(manifest, ctx.preferences, &ctx.filesystem);
    let storage_root = ctx.storage_folder.unwrap_or(default_folder);
    let mut session = Session::new(
        ctx.program,
        ctx.references,
        ctx.knowledge,
        &manifest.id,
        &manifest.permissions,
        ctx.granted,
        resolved_prefs,
        storage_root,
    )
    .with_source(ctx.source)
    .with_cancel(cancel.clone());
    if let Some(answerer) = ctx.dialogs {
        session = session.with_dialogs(manifest.name.clone(), cancel.clone(), answerer);
    }
    session
}

/// Runs `open-panel` on a snapshot, validates the returned [`ViewTree`], and returns any staged
/// project edits.
///
/// # Errors
///
/// Returns `RunError::Cancelled` or `RunError::Failed` if the host, panel handler, or tree
/// validation fails.
pub fn open_panel_on_snapshot(
    host: &Host,
    ctx: PanelContext<'_>,
    saved_state: Option<String>,
    cancel: &Cancellation,
    report: impl FnMut(Report),
) -> Result<StagedPanelTree, RunError> {
    let extension_path = ctx.extension.path.clone();
    let extension_name = ctx.extension.manifest.name.clone();
    let panel_id = ctx.panel.id.clone();
    let panel_title = ctx.panel.title.clone();
    let base_revision = ctx.knowledge.revision();
    let network = ctx.network.clone();
    let filesystem = ctx.filesystem.clone();
    let default_folder = folder();
    let mut session = make_session(ctx, &default_folder, cancel);
    let tree = host
        .open_panel(
            &extension_path,
            &panel_id,
            saved_state,
            network,
            &filesystem,
            cancel,
            |call| session.answer(call),
            report,
        )
        .map_err(|error| match error {
            Error::Cancelled => RunError::Cancelled,
            error => RunError::Failed(error_text(&error)),
        })?;
    tree.validate().map_err(RunError::Failed)?;
    let (batch, storage) = session.into_staged();
    Ok(StagedPanelTree {
        tree,
        staged: StagedRun {
            extension_name,
            command_label: panel_title,
            base_revision,
            message: None,
            batch,
            storage,
        },
    })
}

/// Runs `panel-event` on a snapshot, validates the returned [`ViewTree`], and returns any staged
/// project edits.
///
/// # Errors
///
/// Returns `RunError::Cancelled` or `RunError::Failed` if the host, panel handler, or tree
/// validation fails.
pub fn panel_event_on_snapshot(
    host: &Host,
    ctx: PanelContext<'_>,
    event: PanelEvent,
    cancel: &Cancellation,
    report: impl FnMut(Report),
) -> Result<StagedPanelTree, RunError> {
    let extension_path = ctx.extension.path.clone();
    let extension_name = ctx.extension.manifest.name.clone();
    let panel_id = ctx.panel.id.clone();
    let panel_title = ctx.panel.title.clone();
    let base_revision = ctx.knowledge.revision();
    let network = ctx.network.clone();
    let filesystem = ctx.filesystem.clone();
    let default_folder = folder();
    let mut session = make_session(ctx, &default_folder, cancel);
    let tree = host
        .panel_event(
            &extension_path,
            &panel_id,
            event,
            network,
            &filesystem,
            cancel,
            |call| session.answer(call),
            report,
        )
        .map_err(|error| match error {
            Error::Cancelled => RunError::Cancelled,
            error => RunError::Failed(error_text(&error)),
        })?;
    tree.validate().map_err(RunError::Failed)?;
    let (batch, storage) = session.into_staged();
    Ok(StagedPanelTree {
        tree,
        staged: StagedRun {
            extension_name,
            command_label: panel_title,
            base_revision,
            message: None,
            batch,
            storage,
        },
    })
}

/// Slice of virtualized table rows requested from an extension panel.
pub struct PanelRowsQuery<'a> {
    /// Table key within the panel's view tree.
    pub key: &'a str,
    /// Zero-based index of the first row to return.
    pub start: u32,
    /// Maximum number of rows to return.
    pub count: u32,
    /// Active sort order, if any.
    pub sort: Option<TableSort>,
}

/// Runs `panel-rows` on a snapshot to fetch `[query.start, query.start + query.count)` rows of
/// table `query.key`.
///
/// # Errors
///
/// Returns `RunError::Cancelled` or `RunError::Failed` if the host fails.
pub fn panel_rows_on_snapshot(
    host: &Host,
    ctx: PanelContext<'_>,
    query: PanelRowsQuery<'_>,
    cancel: &Cancellation,
    report: impl FnMut(Report),
) -> Result<Vec<TableRow>, RunError> {
    let extension_path = ctx.extension.path.clone();
    let panel_id = ctx.panel.id.clone();
    let network = ctx.network.clone();
    let filesystem = ctx.filesystem.clone();
    let default_folder = folder();
    let mut session = make_session(ctx, &default_folder, cancel);
    host.panel_rows(
        &extension_path,
        &panel_id,
        query.key,
        query.start,
        query.count,
        query.sort,
        network,
        &filesystem,
        cancel,
        |call| session.answer(call),
        report,
    )
    .map_err(|error| match error {
        Error::Cancelled => RunError::Cancelled,
        error => RunError::Failed(error_text(&error)),
    })
}

/// Runs `save-panel` on a snapshot to collect the panel's opaque session state.
///
/// # Errors
///
/// Returns `RunError::Cancelled` or `RunError::Failed` if the host fails.
pub fn save_panel_on_snapshot(
    host: &Host,
    ctx: PanelContext<'_>,
    cancel: &Cancellation,
    report: impl FnMut(Report),
) -> Result<Option<String>, RunError> {
    let extension_path = ctx.extension.path.clone();
    let panel_id = ctx.panel.id.clone();
    let default_folder = folder();
    let mut session = make_session(ctx, &default_folder, cancel);
    host.save_panel(
        &extension_path,
        &panel_id,
        cancel,
        |call| session.answer(call),
        report,
    )
    .map_err(|error| match error {
        Error::Cancelled => RunError::Cancelled,
        error => RunError::Failed(error_text(&error)),
    })
}

/// Runs `close-panel` on a snapshot.
///
/// # Errors
///
/// Returns `RunError::Cancelled` or `RunError::Failed` if the host fails.
pub fn close_panel_on_snapshot(
    host: &Host,
    ctx: PanelContext<'_>,
    cancel: &Cancellation,
    report: impl FnMut(Report),
) -> Result<(), RunError> {
    let extension_path = ctx.extension.path.clone();
    let panel_id = ctx.panel.id.clone();
    let default_folder = folder();
    let mut session = make_session(ctx, &default_folder, cancel);
    host.close_panel(
        &extension_path,
        &panel_id,
        cancel,
        |call| session.answer(call),
        report,
    )
    .map_err(|error| match error {
        Error::Cancelled => RunError::Cancelled,
        error => RunError::Failed(error_text(&error)),
    })
}

/// Best-effort `close-panel` notification used when a UI panel unmounts without a live program
/// snapshot.
pub fn close_panel_best_effort(host: &Host, component: &Path, panel_id: &str) {
    let _ = host.close_panel(
        component,
        panel_id,
        &Cancellation::default(),
        |_| {
            kirin_extension_protocol::Return::Annotations(
                kirin_extension_protocol::annotations::Return::Edited(Err(
                    kirin_extension_protocol::CallError::Invalid("panel closing".into()),
                )),
            )
        },
        |_| {},
    );
}

/// Queued work item for a single open panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelWork {
    /// Virtualized table row request (prioritized ahead of non-urgent events).
    Rows {
        key: String,
        start: u32,
        count: u32,
        sort: Option<TableSort>,
    },
    /// User input or refresh event.
    Event(PanelEvent),
}

/// Per-panel FIFO work queue that prioritizes `panel-rows` ahead of queued non-urgent events
/// (such as cursor moves) and coalesces consecutive cursor moves to the latest address.
#[derive(Default, Debug)]
pub struct PanelQueue {
    /// High-priority `panel-rows` requests.
    rows: VecDeque<(String, u32, u32, Option<TableSort>)>,
    /// Ordered user/refresh events.
    events: VecDeque<PanelEvent>,
    /// Coalesced latest cursor move (lowest priority, dropped in favor of newer cursor moves).
    pending_cursor: Option<Option<u64>>,
}

impl PanelQueue {
    /// Enqueues a [`PanelWork`] item.
    pub fn push(&mut self, work: PanelWork) {
        match work {
            PanelWork::Rows {
                key,
                start,
                count,
                sort,
            } => {
                // Replace any queued row fetch for the same table key so scrolling stays fresh.
                if let Some(existing) = self.rows.iter_mut().find(|(k, _, _, _)| k == &key) {
                    *existing = (key, start, count, sort);
                } else {
                    self.rows.push_back((key, start, count, sort));
                }
            }
            PanelWork::Event(PanelEvent::CursorMoved(addr)) => {
                self.pending_cursor = Some(addr);
            }
            PanelWork::Event(event) => {
                self.events.push_back(event);
            }
        }
    }

    /// Pops the next work item: `panel-rows` first, then ordered user/refresh events, then the
    /// latest coalesced cursor move.
    pub fn pop(&mut self) -> Option<PanelWork> {
        if let Some((key, start, count, sort)) = self.rows.pop_front() {
            return Some(PanelWork::Rows {
                key,
                start,
                count,
                sort,
            });
        }
        if let Some(event) = self.events.pop_front() {
            return Some(PanelWork::Event(event));
        }
        self.pending_cursor
            .take()
            .map(|addr| PanelWork::Event(PanelEvent::CursorMoved(addr)))
    }

    /// Clears all queued work (used on reload or close).
    pub fn clear(&mut self) {
        self.rows.clear();
        self.events.clear();
        self.pending_cursor = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_queue_prioritizes_rows_and_coalesces_cursor_moves() {
        let mut queue = PanelQueue::default();
        queue.push(PanelWork::Event(PanelEvent::CursorMoved(Some(0x1000))));
        queue.push(PanelWork::Event(PanelEvent::Button("scan".into())));
        queue.push(PanelWork::Event(PanelEvent::CursorMoved(Some(0x2000))));
        queue.push(PanelWork::Rows {
            key: "findings".into(),
            start: 0,
            count: 40,
            sort: None,
        });
        queue.push(PanelWork::Rows {
            key: "findings".into(),
            start: 40,
            count: 40,
            sort: Some(TableSort {
                column: 1,
                descending: true,
            }),
        });

        assert_eq!(
            queue.pop(),
            Some(PanelWork::Rows {
                key: "findings".into(),
                start: 40,
                count: 40,
                sort: Some(TableSort {
                    column: 1,
                    descending: true,
                }),
            })
        );
        assert_eq!(
            queue.pop(),
            Some(PanelWork::Event(PanelEvent::Button("scan".into())))
        );
        assert_eq!(
            queue.pop(),
            Some(PanelWork::Event(PanelEvent::CursorMoved(Some(0x2000))))
        );
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn panel_kind_and_command_ids_follow_rfc_convention() {
        assert_eq!(
            panel_kind_id("example.findings", "list"),
            "extension.example.findings.list"
        );
        assert_eq!(
            show_panel_command_id("example.findings", "list"),
            "extension.example.findings.panel.list"
        );
    }
}
