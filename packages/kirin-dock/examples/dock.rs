//! A dock with a few dummy panels in the center and every side dock, to try it by hand.
//!
//! `cargo run -p kirin-dock --example dock`

use std::rc::Rc;

use kirin_dock::{Dock, DockAreaProps, DockHost, DockState, Edge, PanelId, Place, Side};
use zgui::prelude::*;
use zgui::{component, css, view};
use zgui_ui::prelude::*;
use zgui_ui_tokens::prelude::*;

const SHEET: &str = css!(
    ":root { height: 100%; font-size: 13px; }
     .shell { height: 100%; background-color: var(--zui-color-background); color: var(--zui-color-foreground); }
     .toolbar { flex: none; gap: 6px; align-items: center; height: 36px; padding: 0 8px;
                border-bottom: 1px solid var(--zui-color-border); }
     .pane { gap: 8px; padding: 12px; overflow: hidden; }
     .pane__name { font-weight: 600; }
     .pane__note { color: var(--zui-color-muted-foreground); }
     .welcome { flex: 1 1 auto; align-items: center; justify-content: center;
                color: var(--zui-color-muted-foreground); }"
);

const TITLES: [&str; 8] = [
    "main.rs",
    "a_rather_long_file_name_that_gets_cut.rs",
    "Inventory",
    "Decompiler: sub_401000",
    "Context",
    "Console",
    "Graph",
    "Strings",
];

fn title(panel: PanelId) -> String {
    TITLES
        .get(panel as usize)
        .map_or_else(|| format!("Panel {panel}"), |t| (*t).to_owned())
}

fn layout() -> DockState {
    DockState::new()
        .with(0, Place::Center)
        .with(1, Place::Group(0))
        .with(6, Place::Split(0, Edge::Right))
        .with(2, Place::Side(Side::Left))
        .with(3, Place::Side(Side::Right))
        .with(4, Place::Group(3))
        .with(5, Place::Side(Side::Bottom))
        .with(7, Place::Group(5))
        .with_side_size(Side::Right, 320.0)
        .with_side_size(Side::Bottom, 180.0)
}

/// A panel with a counter, to show that a moved panel keeps its view.
#[component]
fn Pane(panel: PanelId) -> impl IntoView {
    let clicks = RwSignal::new_local(0);
    view! {
        column(class = "pane") {
            text(class = "pane__name") {{title(panel)}}
            text(class = "pane__note") {"Drag this panel's tab to another group, a side, or out of the window."}
            Button(size = ButtonSize::Sm, variant = ButtonVariant::Outline, on:click = move |_| clicks.update(|n| *n += 1)) {
                {move || format!("Clicked {} times", clicks.get())}
            }
        }
    }
}

#[component]
fn Example() -> impl IntoView {
    let dock = Dock::new(layout());
    let next = StoredValue::new_local(TITLES.len() as PanelId);
    let modified = RwSignal::new_local(true);
    let host = DockHost::new(
        title,
        |panel| AnyView::new(view! { Pane(panel = panel) }),
        move |panel| {
            dock.remove(panel);
        },
    )
    .with_tooltip(|panel| (panel == 1).then(|| "/src/a_rather_long_file_name_that_gets_cut.rs".to_owned()))
    .with_detail(|panel| (panel < 2).then(|| "in example.kirin".to_owned()))
    .with_modified(move |panel| panel == 1 && modified.get())
    .with_menu(move |_| {
        AnyView::new(view! {
            MenuItem(on_select = zgui::reactive::UnsyncCallback::new(move |()| modified.update(|m| *m = !*m))) {
                "Toggle unsaved changes"
            }
        })
    })
    .with_dropped_outside(|panel, at| println!("panel {panel} dropped outside at {at:?}"));

    view! {
        column(class = "shell") {
            row(class = "toolbar") {
                Button(size = ButtonSize::Sm, variant = ButtonVariant::Ghost, on:click = move |_| dock.toggle_side(Side::Left)) {"Left"}
                Button(size = ButtonSize::Sm, variant = ButtonVariant::Ghost, on:click = move |_| dock.toggle_side(Side::Bottom)) {"Bottom"}
                Button(size = ButtonSize::Sm, variant = ButtonVariant::Ghost, on:click = move |_| dock.toggle_side(Side::Right)) {"Right"}
                Button(size = ButtonSize::Sm, variant = ButtonVariant::Ghost, on:click = move |_| {
                    let panel = next.get_value();
                    next.set_value(panel + 1);
                    dock.add(panel, Place::Center);
                    dock.activate(panel);
                }) {"New panel"}
                Button(size = ButtonSize::Sm, variant = ButtonVariant::Ghost, on:click = move |_| dock.next_tab(true)) {"Next tab"}
                Button(size = ButtonSize::Sm, variant = ButtonVariant::Ghost, on:click = move |_| {
                    let _ = dock.reset(layout());
                }) {"Reset"}
            }
            DockArea(dock = dock, host = Rc::new(host), empty = || AnyView::new(view! {
                column(class = "welcome") { text {"No panels. Add one from the toolbar."} }
            }))
        }
    }
}

fn main() -> Result<(), zgui::Error> {
    app()
        .with_title("Dock")
        .with_size(1280.0, 800.0)
        .with_stylesheet(SHEET)
        .run(|| {
            view! {
                ThemeProvider {
                    Example()
                }
            }
        })
}
