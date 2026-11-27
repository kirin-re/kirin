//! Explicit, reviewable loader settings for headerless images.
use crate::*;
use gpui_kit::component::{
    IndexPath, WindowExt,
    checkbox::Checkbox,
    input::{Input, InputState},
    select::{SearchableVec, Select, SelectState},
};
use kirin_domain::raw_image::{RawImage, TARGETS};

impl Workspace {
    pub(crate) fn choose_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import raw binary".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.raw_import_form(path, window, cx);
                    }
                }
                Ok(Ok(None)) => {}
                error => {
                    this.status = format!("Cannot open file picker: {error:?}");
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(crate) fn raw_import_form(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let length = match std::fs::metadata(&path) {
            Ok(meta) => meta.len(),
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        let target = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(
                    TARGETS
                        .iter()
                        .map(|(label, _, _)| label.to_string())
                        .collect::<Vec<_>>(),
                ),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let fields = ["0", "", "image"]
            .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)));
        let workspace = cx.weak_entity();
        let form = cx.new(|_| ImportForm {
            path,
            length,
            target,
            fields,
            workspace,
            writable: false,
            error: None,
        });
        window.open_dialog(cx, move |dialog, _, _| {
            let apply = form.clone();
            let button = form.clone();
            dialog
                .title("Import raw binary")
                .overlay_closable(false)
                .on_ok(move |_, window, cx| {
                    apply.update(cx, |form, cx| form.apply(window, cx));
                    false
                })
                .child(form.clone())
                .footer(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("raw-import-apply")
                                .primary()
                                .label("Import")
                                .on_click(move |_, window, cx| {
                                    button.update(cx, |form, cx| form.apply(window, cx))
                                }),
                        )
                        .child(
                            Button::new("raw-import-cancel")
                                .ghost()
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
        });
    }
}
struct ImportForm {
    path: PathBuf,
    length: u64,
    target: Entity<SelectState<SearchableVec<String>>>,
    fields: [Entity<InputState>; 3],
    workspace: WeakEntity<Workspace>,
    writable: bool,
    error: Option<String>,
}
fn address(text: &str) -> Result<u64, String> {
    u64::from_str_radix(text.trim().strip_prefix("0x").unwrap_or(text.trim()), 16)
        .map_err(|_| "Enter a hexadecimal address".into())
}
impl ImportForm {
    fn settings(&self, cx: &App) -> Result<RawImage, String> {
        let base = address(self.fields[0].read(cx).value().as_ref())?;
        let entry = self.fields[1].read(cx).value();
        let entry = if entry.trim().is_empty() {
            base
        } else {
            address(entry.as_ref())?
        };
        let index = self
            .target
            .read(cx)
            .selected_index(cx)
            .ok_or("Choose an architecture")?
            .row;
        let raw = RawImage {
            target: TARGETS[index].1.into(),
            isa: TARGETS[index].2.map(str::to_owned),
            base,
            entry,
            block_name: self.fields[2].read(cx).value().trim().into(),
            writable: self.writable,
            source_identity: String::new(),
        };
        raw.validate(self.length)?;
        if self.length > 256 * 1024 * 1024 {
            return Err("Inputs larger than 256 MiB are not yet supported".into());
        }
        Ok(raw)
    }
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.settings(cx) {
            Ok(raw) => {
                let path = self.path.clone();
                let _ = self.workspace.update(cx, |workspace, cx| {
                    workspace.open_with_raw(path, Some(raw), window, cx)
                });
                window.close_dialog(cx);
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }
}
impl Render for ImportForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut form = div()
            .flex()
            .flex_col()
            .gap_2()
            .text_sm()
            .child(div().text_color(cx.theme().muted_foreground).child(format!(
                "{} · {} bytes",
                self.path.file_name().unwrap_or_default().to_string_lossy(),
                self.length
            )))
            .child("Architecture")
            .child(Select::new(&self.target).w_full())
            .child("Initial memory block");
        for (i, label) in [
            "Base address (hex)",
            "Entry point (hex, blank uses base)",
            "Block name",
        ]
        .into_iter()
        .enumerate()
        {
            form = form
                .child(div().text_color(cx.theme().muted_foreground).child(label))
                .child(Input::new(&self.fields[i]));
        }
        form.child(
            Checkbox::new("raw-writable")
                .checked(self.writable)
                .label("Writable memory")
                .on_click(cx.listener(|this, checked, _, cx| {
                    this.writable = *checked;
                    cx.notify();
                })),
        )
        .child(div().text_color(cx.theme().muted_foreground).child(
            "Maps the entire file as readable, executable memory. Use Memory regions → Edit in the Explorer to split blocks or change permissions.",
        ))
        .children(self.error.clone().map(|error| div().text_color(cx.theme().danger).child(error)))
    }
}
