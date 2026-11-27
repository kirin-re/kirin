//! Explicit range edits capture their originating program and project revision.
use crate::{knowledge_ui, panel_hub};
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, WindowExt,
        button::Button,
        input::{Input, InputState},
    },
    *,
};
use kirin_application::{
    context::ProgramContext,
    knowledge::{Classification, Knowledge},
};
use kirin_domain::data::DataType;
use std::{ops::Range, sync::Arc};
struct Form {
    context: ProgramContext,
    document: Arc<Knowledge>,
    source: Option<std::path::PathBuf>,
    kind: Option<Classification>,
    start: Entity<InputState>,
    end: Entity<InputState>,
    /// Present when defining data. Without a range selection the item's own
    /// size (or a string's terminator) determines the end address.
    data_type: Option<Entity<InputState>>,
    explicit_end: bool,
    ranges: Option<Vec<std::ops::Range<u64>>>,
    busy: bool,
    error: Option<String>,
}
pub fn open(
    context: ProgramContext,
    kind: Option<Classification>,
    source: Option<std::path::PathBuf>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(document) = knowledge_ui::snapshot(&context.program.image, cx) else {
        return;
    };
    let address = context.address();
    let object_length = context
        .program
        .instructions
        .iter()
        .find(|i| i.address == address)
        .map(|i| i.bytes.len() as u64)
        .or_else(|| {
            context
                .program
                .data
                .iter()
                .find(|d| d.address == address)
                .map(|d| d.bytes.len() as u64)
        })
        .or_else(|| {
            let listing = context.program.listing().ok()?;
            listing
                .row(listing.row_for_address(address)?)
                .map(|row| row.byte_len())
        })
        .unwrap_or(16);
    let length = match &context.selection {
        kirin_domain::Selection::Range { length, .. } => *length,
        _ => object_length,
    };
    let end = context
        .program
        .mapped_end(address, false)
        .unwrap_or(address)
        .min(address.saturating_add(length));
    let start = cx.new(|cx| InputState::new(window, cx).default_value(format!("0x{address:x}")));
    let end = cx.new(|cx| InputState::new(window, cx).default_value(format!("0x{end:x}")));
    let ranges = match &context.selection {
        kirin_domain::Selection::Ranges { .. } => context.selection.byte_ranges(),
        _ => None,
    };
    let data_type = match kind {
        Some(Classification::Data(default)) => {
            let existing = context
                .program
                .data
                .iter()
                .find(|d| d.address == address)
                .map_or(default, |d| d.kind);
            Some(cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(existing.to_string())
                    .placeholder("u32, ptr, string, utf16, u8[16]…")
            }))
        }
        _ => None,
    };
    let explicit_end = data_type.is_none() || context.selection.is_range();
    let submit_fields: Vec<_> = [Some(start.clone()), Some(end.clone()), data_type.clone()]
        .into_iter()
        .flatten()
        .collect();
    let form = cx.new(|_| Form {
        context,
        document,
        source,
        kind,
        start,
        end,
        data_type,
        explicit_end,
        ranges,
        busy: false,
        error: None,
    });
    for field in submit_fields {
        let form = form.clone();
        window
            .subscribe(&field, cx, move |_, event, window, cx| {
                if matches!(
                    event,
                    gpui_kit::component::input::InputEvent::PressEnter { .. }
                ) {
                    form.update(cx, |form, cx| form.submit(window, cx));
                }
            })
            .detach();
    }
    let first = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            let form = form.read(cx);
            let field = form
                .data_type
                .clone()
                .or_else(|| form.ranges.is_none().then(|| form.start.clone()));
            if let Some(field) = field {
                field.update(cx, |field, cx| field.focus(window, cx));
            }
        }
        dialog
            .title(match kind {
                Some(Classification::Code) => "Disassemble range",
                Some(Classification::Undefined) => "Undefine range",
                Some(Classification::Data(_)) => "Define data",
                None => "Restore automatic classification",
            })
            .keyboard(!form.read(cx).busy)
            .close_button(!form.read(cx).busy)
            .overlay_closable(false)
            .on_ok(|_, _, _| false)
            .child(form.clone())
    });
}
impl Form {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let image = self.context.program.image.clone();
        if !knowledge_ui::ready(&image, cx)
            || knowledge_ui::snapshot(&image, cx)
                .is_none_or(|d| d.revision() != self.document.revision())
        {
            self.error = Some("Project changed or is busy; reopen this dialog.".into());
            cx.notify();
            return;
        }
        let parse = |input: &Entity<InputState>| {
            let value = input.read(cx).value();
            let value = value.trim().strip_prefix("0x").unwrap_or(value.trim());
            u64::from_str_radix(value, 16).map_err(|_| "Enter hexadecimal addresses".to_owned())
        };
        let kind = match &self.data_type {
            Some(field) => match field.read(cx).value().parse::<DataType>() {
                Ok(data) => Some(Classification::Data(data)),
                Err(error) => {
                    self.error = Some(error);
                    cx.notify();
                    return;
                }
            },
            None => self.kind,
        };
        let ranges = if let Some(ranges) = &self.ranges {
            ranges.clone()
        } else if !self.explicit_end
            && let Some(Classification::Data(data)) = kind
        {
            let range = parse(&self.start).and_then(|start| {
                kirin_application::classification::item_range(&self.context.program, start, data)
            });
            match range {
                Ok(range) => vec![range],
                Err(error) => {
                    self.error = Some(error);
                    cx.notify();
                    return;
                }
            }
        } else {
            let range = match (parse(&self.start), parse(&self.end)) {
                (Ok(start), Ok(end)) if start < end => start..end,
                _ => {
                    self.error = Some(
                        "Enter a start and a larger exclusive end address, in hexadecimal.".into(),
                    );
                    cx.notify();
                    return;
                }
            };
            std::iter::once(range).collect()
        };
        let document = self.document.clone();
        let program = self.context.program.clone();
        let source = self.source.clone();
        self.busy = true;
        self.error = None;
        panel_hub::hub(cx).update(cx, |hub, cx| {
            hub.knowledge.get_mut(&image).unwrap().busy = true;
            cx.notify();
        });
        let work = cx
            .background_executor()
            .spawn(async move { apply(&document, &program, source.as_deref(), &ranges, kind) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                let error = knowledge_ui::finish(&image, result, false, cx);
                let _ = this.update(cx, |form, cx| {
                    form.busy = false;
                    form.error = error.clone();
                    cx.notify();
                });
                if error.is_none() {
                    window.close_dialog(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }
}
fn apply(
    document: &Knowledge,
    program: &kirin_domain::program::Program,
    source: Option<&std::path::Path>,
    ranges: &[Range<u64>],
    kind: Option<Classification>,
) -> Result<Knowledge, String> {
    for range in ranges {
        match kind {
            Some(Classification::Code) => {
                let source = source.ok_or("Disassembly requires the original binary")?;
                kirin_application::classification::validate_decode(source, program, range.clone())?;
            }
            Some(Classification::Undefined | Classification::Data(_)) => {
                kirin_application::classification::validate_undefine(program, range.clone())?;
            }
            None => {}
        }
    }
    document.classify_ranges(document.revision(), program, ranges, kind)
}

/// Define data immediately: each selected range is tiled with the type, or
/// without a range selection one item is placed at the selected address.
pub fn define(context: ProgramContext, kind: DataType, window: &mut Window, cx: &mut App) {
    let image = context.program.image.clone();
    if !knowledge_ui::ready(&image, cx) {
        window.push_notification("Project knowledge is busy or unavailable.", cx);
        return;
    }
    let Some(document) = knowledge_ui::snapshot(&image, cx) else {
        return;
    };
    let ranges = match context.selection.byte_ranges() {
        Some(ranges) => Ok(ranges),
        None => {
            kirin_application::classification::item_range(&context.program, context.address(), kind)
                .map(|range| vec![range])
        }
    };
    let ranges = match ranges {
        Ok(ranges) => ranges,
        Err(error) => {
            window.push_notification(error, cx);
            return;
        }
    };
    panel_hub::hub(cx).update(cx, |hub, cx| {
        hub.knowledge.get_mut(&image).unwrap().busy = true;
        cx.notify();
    });
    let program = context.program.clone();
    let work = cx.background_executor().spawn(async move {
        apply(
            &document,
            &program,
            None,
            &ranges,
            Some(Classification::Data(kind)),
        )
    });
    window
        .spawn(cx, async move |cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                if let Some(error) = knowledge_ui::finish(&image, result, false, cx) {
                    window.push_notification(error, cx);
                }
            });
        })
        .detach();
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .children(self.data_type.as_ref().map(|field| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_sm().child("Type"))
                    .child(Input::new(field).disabled(self.busy))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(if self.explicit_end || self.ranges.is_some() {
                                "Items of this type fill the range. A string fills it as one item."
                            } else {
                                "Defines one item. A string extends through its terminator."
                            }),
                    )
            }))
            .children(if let Some(ranges) = &self.ranges {
                let bytes = self.context.selection.byte_len().unwrap_or(0);
                vec![
                    div()
                        .text_sm()
                        .child(format!(
                            "{} selected ranges · {bytes} bytes (ends exclusive)",
                            ranges.len()
                        ))
                        .into_any_element(),
                    div()
                        .children(ranges.iter().take(6).map(|range| {
                            div()
                                .font_family("Noto Sans Mono")
                                .text_sm()
                                .child(format!("0x{:x}..0x{:x}", range.start, range.end))
                        }))
                        .children(
                            (ranges.len() > 6).then(|| format!("… and {} more", ranges.len() - 6)),
                        )
                        .into_any_element(),
                ]
            } else {
                vec![
                    div()
                        .text_sm()
                        .child("Start address (hex)")
                        .into_any_element(),
                    Input::new(&self.start)
                        .disabled(self.busy)
                        .into_any_element(),
                ]
                .into_iter()
                .chain(
                    self.explicit_end
                        .then(|| {
                            [
                                div()
                                    .text_sm()
                                    .child("End address, exclusive (hex)")
                                    .into_any_element(),
                                Input::new(&self.end).disabled(self.busy).into_any_element(),
                            ]
                        })
                        .into_iter()
                        .flatten(),
                )
                .collect()
            })
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Changes can be undone. Source bytes are not modified."),
            )
            .children(
                self.error
                    .clone()
                    .map(|error| div().text_sm().text_color(cx.theme().danger).child(error)),
            )
            .child(
                Button::new("apply-classification")
                    .label(if self.busy { "Applying…" } else { "Apply" })
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
            )
    }
}
