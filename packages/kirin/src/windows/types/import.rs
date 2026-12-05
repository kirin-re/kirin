//! Provides the Import C page, where a header is pasted or opened and its types previewed.

use super::*;

impl TypesWindow {
    pub(super) fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.import.is_some() {
            return;
        }
        let code = cx.new(|cx| EditorState::new(window, cx).language("c"));
        let subscription = cx.subscribe_in(&code, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.preview_import(cx);
                cx.notify();
            }
        });
        code.update(cx, |code, cx| code.focus(window, cx));
        self.import = Some(Import {
            code,
            source: "pasted C".into(),
            preview: Ok(Default::default()),
            _subscription: subscription,
        });
        self.error = None;
        cx.notify();
    }

    fn preview_import(&mut self, cx: &mut Context<Self>) {
        let table = self.table(cx);
        let layout = self.layout();
        let Some(import) = &mut self.import else {
            return;
        };
        let text = import.code.read(cx).value().to_string();
        import.preview = c::parse(
            &text,
            &table,
            layout,
            Provenance::Imported(import.source.clone()),
        )
        .map_err(|error| error.to_string());
    }

    fn open_header(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import header".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = selection.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let read = cx
                .background_executor()
                .spawn(async move { std::fs::read(&path) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let text = match read {
                    Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                    Err(error) => {
                        this.error = Some(format!("Could not read {name}: {error}"));
                        cx.notify();
                        return;
                    }
                };

                if let Some(import) = &mut this.import {
                    import.source = name;
                    import
                        .code
                        .update(cx, |code, cx| code.set_value(text, window, cx));
                }
                this.error = None;
                this.preview_import(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // Returns the program's own file and its archive member, if the program can carry debug
    // information. Raw images cannot.
    fn debug_source(&self, cx: &App) -> Option<(std::path::PathBuf, Option<String>)> {
        let program = &self.context.program;
        if program.raw_image.is_some() {
            return None;
        }
        let path = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(&self.image)?
            .sources
            .get(&self.image)?
            .clone();
        let member = program.member.as_ref().map(|m| m.selector.clone());
        Some((path, member))
    }

    // Fills the page with the types that the debug information of the program defines.
    fn open_debug_info(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, member)) = self.debug_source(cx) else {
            return;
        };
        let read = cx.background_executor().spawn(async move {
            // Reads DWARF, or otherwise the PDB of a PE image.
            kirin_app::types::debug::declarations(&path, member.as_deref()).map(|(found, _)| found)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(found) if found.count == 0 => {
                        this.error = Some("The debug info defines no types".into());
                    }
                    Ok(found) => {
                        if let Some(import) = &mut this.import {
                            import.source = "debug info".into();
                            import
                                .code
                                .update(cx, |code, cx| code.set_value(found.text, window, cx));
                        }
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
                this.preview_import(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn finish_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Import {
            preview: Ok(parsed),
            source,
            ..
        }) = &self.import
        else {
            return;
        };

        if parsed.types.is_empty() {
            return;
        }
        let first = parsed
            .types
            .iter()
            .filter(|(_, def)| !def.name.starts_with("__anon_"))
            .map(|(id, _)| *id)
            .next();
        let label = format!("Import {} from {source}", count(parsed.types.len(), "type"));
        let edits = parsed
            .types
            .iter()
            .map(|(id, def)| TypeEdit::Set(*id, def.clone()))
            .collect();
        self.import = None;
        self.view = View::Layout;

        // The import editor held focus, so refocus the window to keep Escape and the
        // shortcuts working.
        window.focus(&self.focus, cx);
        self.save(label, edits, first, window, cx);
    }
    pub(super) fn import_view(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let Some(import) = &self.import else {
            return div();
        };
        let table = self.table(cx);
        let ready = self.ready(cx);
        let (tone, summary, importable) = match &import.preview {
            Err(error) => (alerts::Tone::Error, error.clone(), false),
            Ok(parsed) if parsed.types.is_empty() => (
                alerts::Tone::Info,
                "Paste C declarations or open a header. Structures, unions, enumerations, typedefs and prototypes are imported.".into(),
                false,
            ),
            Ok(parsed) => {
                let names: Vec<_> = parsed.types.iter().map(|(_, d)| d.name.as_str()).collect();
                let replaced: Vec<_> = parsed
                    .types
                    .iter()
                    .filter(|(id, _)| table.get(*id).is_some())
                    .map(|(_, d)| d.name.as_str())
                    .collect();
                let mut text = format!("{}: {}", count(names.len(), "type"), preview_list(&names));

                if !replaced.is_empty() {
                    text.push_str(&format!(". Replaces {}", preview_list(&replaced)));
                }
                if !parsed.warnings.is_empty() {
                    text.push_str(&format!(
                        ". {}: {}",
                        count(parsed.warnings.len(), "note"),
                        parsed.warnings[0]
                    ));
                }
                (
                    if parsed.warnings.is_empty() {
                        alerts::Tone::Info
                    } else {
                        alerts::Tone::Warning
                    },
                    text,
                    true,
                )
            }
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .h_9()
                    .px_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Import C"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("from {}", import.source)),
                    )
                    .child(div().flex_1())
                    .when(self.debug_source(cx).is_some(), |bar| {
                        bar.child(
                            Button::new("types-import-debug")
                                .small()
                                .ghost()
                                .label("From debug info…")
                                .tooltip("Import the types the program's debug info (DWARF or PDB) defines")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_debug_info(window, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new("types-import-open")
                            .small()
                            .ghost()
                            .label("Open header…")
                            .on_click(cx.listener(|this, _, window, cx| this.open_header(window, cx))),
                    ),
            )
            .when_some(self.error.clone(), |page, error| {
                page.child(alerts::strip(
                    alerts::Tone::Error,
                    None,
                    error,
                    alerts::Density::Compact,
                    cx,
                ))
            })
            .child(alerts::strip(tone, None, summary, alerts::Density::Compact, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(Editor::new(&import.code).h_full().bordered(false)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Not a preprocessor: run one first for headers built from macros. Types with an existing name replace it."),
                    )
                    .child(
                        Button::new("types-import-cancel")
                            .small()
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.import = None;
                                this.error = None;
                                window.focus(&this.focus, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("types-import-apply")
                            .small()
                            .primary()
                            .label("Import")
                            .disabled(!ready || !importable)
                            .on_click(cx.listener(|this, _, window, cx| this.finish_import(window, cx))),
                    ),
            )
    }
}

// Lists up to five names, then how many more there are.
fn preview_list(names: &[&str]) -> String {
    match names.len() {
        0..=5 => names.join(", "),
        n => format!("{} and {} more", names[..5].join(", "), n - 5),
    }
}
