//! Prepare clipboard payloads before the menu action dismisses its input context.
use super::{CopyFormat, Inspector};
use gpui_kit::component::{Sizable, WindowExt, spinner::Spinner};
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    *,
};
use std::cell::RefCell;

type Prepared = [(CopyFormat, Result<String, String>); 2];

pub(super) fn build(
    view: &WeakEntity<Inspector>,
    address: u64,
    menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Ok((selection, program, source_available)) = view.update(cx, |this, cx| {
        this.dragging = false;
        window.focus(&this.focus, cx);
        if !this.selection.contains(address) {
            this.select(address, false, cx);
        }
        (
            this.selection,
            this.context.program.clone(),
            this.source_matches(cx),
        )
    }) else {
        return menu;
    };
    let prepare = move || {
        [CopyFormat::Hex, CopyFormat::Utf8].map(|format| {
            (
                format,
                kirin_application::bytes::copy(&program, selection, format),
            )
        })
    };
    let (start, end) = selection.bounds();
    if end.saturating_sub(start) < 65536 {
        return items(
            menu,
            view.clone(),
            address,
            source_available,
            Some(prepare()),
        );
    }
    let worker = cx.background_executor().spawn(async move { prepare() });
    let source = view.clone();
    cx.spawn_in(window, async move |menu, cx| {
        let prepared = worker.await;
        let _ = menu.update_in(cx, |menu, window, cx| {
            menu.rebuild(window, cx, |menu, _, _| {
                items(menu, source, address, source_available, Some(prepared))
            });
        });
    })
    .detach();
    items(menu, view.clone(), address, source_available, None)
}

fn items(
    mut menu: PopupMenu,
    view: WeakEntity<Inspector>,
    address: u64,
    source_available: bool,
    prepared: Option<Prepared>,
) -> PopupMenu {
    menu = menu.item(
        PopupMenuItem::new("Copy address").on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(format!("0x{address:x}")))
        }),
    );
    if let Some(prepared) = prepared {
        for (format, result) in prepared {
            let label = match &result {
                Ok(_) => format!("Copy selected bytes as {}", format.label()),
                Err(error) => format!("{}: {error}", format.label()),
            };
            let disabled = result.is_err();
            let result = RefCell::new(Some(result));
            let view = view.clone();
            menu = menu.item(PopupMenuItem::new(label).disabled(disabled).on_click(
                move |_, _, cx| {
                    if let Some(result) = result.borrow_mut().take() {
                        let _ = view.update(cx, |this, cx| this.finish_copy(result, format, cx));
                    }
                },
            ));
        }
    } else {
        menu = menu.item(
            PopupMenuItem::element(|_, _| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Spinner::new().small())
                    .child("Preparing selected bytes…")
            })
            .disabled(true),
        );
    }
    menu.separator().item(
        PopupMenuItem::new("Show in program view")
            .disabled(!source_available)
            .on_click(move |_, window, cx| {
                let _ = view.update(cx, |this, cx| {
                    window.close_dialog(cx);
                    let _ = this.view.update(cx, |panel, cx| {
                        panel.navigate(address, cx);
                        window.focus(&panel.focus, cx);
                    });
                });
            }),
    )
}
