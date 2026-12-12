//! Resize grips on the edges and corners of a window.
//!
//! A window that draws its own frame has grips on its edges and corners for resizing.

use zgui::prelude::*;

const EDGES: [(ResizeEdge, &str); 8] = [
    (ResizeEdge::North, "kirin-grip kirin-grip--n"),
    (ResizeEdge::South, "kirin-grip kirin-grip--s"),
    (ResizeEdge::West, "kirin-grip kirin-grip--w"),
    (ResizeEdge::East, "kirin-grip kirin-grip--e"),
    (ResizeEdge::NorthWest, "kirin-grip kirin-grip--nw"),
    (ResizeEdge::NorthEast, "kirin-grip kirin-grip--ne"),
    (ResizeEdge::SouthWest, "kirin-grip kirin-grip--sw"),
    (ResizeEdge::SouthEast, "kirin-grip kirin-grip--se"),
];

/// Shows every edge and corner grip. The grips are hidden while the window is maximized or
/// fullscreen.
#[component]
pub fn Grips() -> impl IntoView {
    let window = use_window();
    let framed = {
        let window = window.clone();
        move || !window.maximized().get() && window.fullscreen().get().is_none()
    };
    view! {
        if move || framed() {
            {EDGES
                .into_iter()
                .map(|(edge, class)| view! { Grip(edge = edge, class = class) }.into_view())
                .collect::<Vec<_>>()}
        }
    }
}

#[component]
fn Grip(edge: ResizeEdge, class: &'static str) -> impl IntoView {
    let window = use_window();
    let cursor = cursor_for(edge);
    view! {
        box(
            class = class,
            on:pointer_down = window.resize_drag_handler(edge),
            on:pointer_enter = {
                let window = window.clone();
                move |_| window.set_cursor(cursor)
            },
            on:pointer_leave = {
                let window = window.clone();
                move |_| window.set_cursor(CursorStyle::Default)
            }
        ) {}
    }
}

fn cursor_for(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::North | ResizeEdge::South => CursorStyle::ResizeNorthSouth,
        ResizeEdge::East | ResizeEdge::West => CursorStyle::ResizeEastWest,
        ResizeEdge::NorthWest | ResizeEdge::SouthEast => CursorStyle::ResizeNorthWestSouthEast,
        _ => CursorStyle::ResizeNorthEastSouthWest,
    }
}
