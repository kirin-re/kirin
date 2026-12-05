//! File → Export → FLIRT signatures… and Function ID database…: the
//! active program's named functions as a signature file
//! (`kirin_application::signature_export`), saved by default in the
//! signatures folder, where later analyses find it.
use crate::{panel_hub, widgets::alerts, workspace::Workspace};
use gpui_kit::*;
use kirin_application::signature_export;
use kirin_model::analysis::SignatureKind;
use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

/// Status bar activity owners, apart from panels' ids.
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1 << 62);

impl Workspace {
    pub(super) fn export_signatures(
        &mut self,
        kind: SignatureKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = {
            let hub = panel_hub::hub(cx).read(cx);
            hub.sources
                .last_active
                .get(&self.window_id)
                .and_then(|id| hub.views.get(id))
                .and_then(|view| view.upgrade())
                .and_then(|view| {
                    let panel = view.read(cx);
                    let program = panel.view.program.clone();
                    let knowledge = hub
                        .knowledge
                        .get(&program.image)
                        .and_then(|state| state.document.clone());
                    Some((program, panel.source()?.clone(), knowledge))
                })
        };
        let Some((program, source, knowledge)) = target else {
            return;
        };
        let functions = signature_export::exportable(&program, knowledge.as_deref());
        if functions.is_empty() {
            alerts::toast(
                window,
                alerts::Tone::Warning,
                "No named functions to export: name some first",
                cx,
            );
            return;
        }
        let extension = match kind {
            SignatureKind::Flirt => "sig",
            SignatureKind::Fid => "fid",
        };
        let folder = kirin_application::preferences::signature_folder();
        let _ = std::fs::create_dir_all(&folder);
        let stem = Path::new(&program.name)
            .file_stem()
            .map_or_else(|| "signatures".into(), |stem| stem.to_string_lossy());
        let selection = cx.prompt_for_new_path(&folder, Some(&format!("{stem}.{extension}")));
        cx.spawn_in(window, async move |this, cx| {
            let path = match selection.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => return,
                error => {
                    let _ = this.update_in(cx, |_, window, cx| {
                        alerts::toast(
                            window,
                            alerts::Tone::Error,
                            format!("Could not show the file picker: {error:?}"),
                            cx,
                        )
                    });
                    return;
                }
            };
            let path = if path.extension().is_none() {
                path.with_extension(extension)
            } else {
                path
            };
            let file = path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            let owner = NEXT_OWNER.fetch_add(1, Ordering::Relaxed);
            let _ = cx
                .update(|_, cx| panel_hub::activity(owner, Some(format!("Exporting {file}…")), cx));
            let written = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    signature_export::export(&program, &functions, &source, kind, &written)
                })
                .await;
            let in_folder = path
                .parent()
                .is_some_and(|parent| parent.starts_with(&folder));
            let _ = this.update_in(cx, |_, window, cx| {
                panel_hub::activity(owner, None, cx);
                match result {
                    Ok(exported) => alerts::toast(
                        window,
                        alerts::Tone::Info,
                        summary(&exported, kind, &file, in_folder),
                        cx,
                    ),
                    Err(error) => alerts::toast(
                        window,
                        alerts::Tone::Error,
                        format!("Could not export {file}: {error}"),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }
}

/// "Exported 212 functions to libfoo.sig · 9 too short · later analyses use
/// it".
fn summary(
    exported: &signature_export::Exported,
    kind: SignatureKind,
    file: &str,
    in_folder: bool,
) -> String {
    let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    let mut text = format!(
        "Exported {} to {file}",
        plural(exported.written, "function")
    );
    if !exported.skipped.is_empty() {
        let why = match kind {
            SignatureKind::Flirt => "too short or too variable",
            SignatureKind::Fid => "too short",
        };
        text.push_str(&format!(" · {} {why}", exported.skipped.len()));
    }
    let alike: usize = exported.collisions.iter().map(Vec::len).sum();
    if alike > 0 {
        text.push_str(&format!(" · {alike} left out as identical"));
    }
    if in_folder {
        text.push_str(" · later analyses use it");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn summary_says_what_was_left_out() {
        let exported = signature_export::Exported {
            written: 1,
            skipped: vec!["tiny".into(), "stub".into()],
            collisions: vec![vec!["a".into(), "b".into()]],
        };
        assert_eq!(
            summary(&exported, SignatureKind::Flirt, "mine.sig", true),
            "Exported 1 function to mine.sig · 2 too short or too variable · \
             2 left out as identical · later analyses use it"
        );
    }
}
