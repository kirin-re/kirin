//! Listing rows that build their text once from [`RowData`].
//!
//! While the row is on screen, only its selection, the visibility of its columns, and any function
//! prototype change.

use crate::state::App;
use std::sync::Arc;

use std::rc::Rc;

use crate::panels::program::graph::Links;
use crate::panels::program::graph::assembly_style::AssemblyTextProps;
use crate::panels::program::graph::text_selection::SelectableTextProps;
use kirin_app::assembly::{Kind, Line};
use zgui::prelude::*;

use crate::panels::program::Boxed;
use crate::widgets::{IconProps, icons};

use super::cells::RawCellsProps;
use super::content::{self, RowData, Shape};
use super::hover;
use super::raw;
use super::state::Listing;

/// Returns the CSS class used to color a token kind.
pub fn token_class(kind: Option<Kind>) -> &'static str {
    match kind {
        Some(Kind::Mnemonic) => "kl-tok-mnemonic",
        Some(Kind::Register) => "kl-tok-register",
        Some(Kind::Number) => "kl-tok-number",
        Some(Kind::String) => "kl-tok-string",
        Some(Kind::Symbol) => "kl-tok-symbol",
        Some(Kind::Punctuation) => "kl-tok-punctuation",
        Some(Kind::Keyword) => "kl-tok-keyword",
        Some(Kind::Comment) => "kl-tok-comment",
        Some(Kind::Address | Kind::Type | Kind::Index) => "kl-tok-address",
        Some(Kind::Guide) => "kl-tok-guide",
        None => "",
    }
}

fn shape_class(data: &RowData) -> &'static str {
    match data.shape {
        Shape::Function | Shape::Item { .. } => "kl-heading",
        Shape::Label { automatic: true } => "kl-label kl-label-automatic",
        Shape::Label { automatic: false } => "kl-label",
        Shape::Gap { .. } => "kl-gap",
        Shape::Region { .. } => "kl-region",
        _ => "",
    }
}

/// Returns a row's fold column with the chevron for toggling its fold.
///
/// Rows without a fold render an empty column. The listing's press handler toggles the fold.
fn fold_cell(data: &RowData) -> AnyView {
    let Some(fold) = data.fold else {
        return view! { box(class = "kl-fold") {} }.boxed();
    };
    let icon = if fold.expanded {
        icons::CHEVRON_DOWN
    } else {
        icons::CHEVRON_RIGHT
    };
    view! { box(class = "kl-fold kl-fold-toggle") { Icon(icon = icon) } }.boxed()
}

/// Shows one part of a row as selectable, syntax-coloured text.
///
/// `part` is 0 for the label, 1 for the body, and 2 for the comment.
///
/// A Ctrl+click, Cmd+click, or double-click follows a link. Hovering a link previews its target.
fn run(
    listing: Listing,
    data: &RowData,
    part: u64,
    line: Line,
    links: bool,
    sticky: bool,
) -> AnyView {
    // The pinned copy of a heading is plain text, since its row owns the selection.
    if sticky {
        return view! { AssemblyText(line = line) }.boxed();
    }
    let model = listing.model;
    let timers = Timers::current();
    let links = (links && !data.links.is_empty()).then(|| Links {
        ranges: data.links.clone(),
        follow: Rc::new(move |target| {
            model.focus();
            model.navigate(target);
        }),
        hover: Some(Rc::new(
            move |target, rect: zgui::geom::Rect<zgui::geom::CssPx, zgui::geom::Css>| {
                hover::start(
                    model,
                    timers.clone(),
                    target,
                    false,
                    (
                        rect.origin.x.0,
                        rect.origin.y.0,
                        rect.size.width.0,
                        rect.size.height.0,
                    ),
                )
            },
        )),
    });
    let imported = if part == 1 {
        data.imported.clone()
    } else {
        Vec::new()
    };
    let filler = part == 1 && data.filler;
    view! {
        SelectableText(
            selection = model.text,
            order = data.index * 3 + part,
            line = line,
            links = links,
            imported = imported,
            filler = filler
        )
    }
    .boxed()
}

/// Shows the References button. Hovering previews the references, and a click lists them.
#[component]
fn Xrefs(listing: Listing, address: u64, count: usize) -> impl IntoView {
    let model = listing.model;
    let timers = Timers::current();
    let leave_timers = timers.clone();
    view! {
        control(
            class = "kl-xrefs",
            a11y:label = tr!("listing-show-references-count", count = count),
            on:pointer_down = move |ev| ev.stop_propagation(),
            on:click = move |_| {
                hover::dismiss(model);
                model.show_references(address);
            },
            on:pointer_enter = move |ev| {
                hover::start(model, timers.clone(), address, true, (ev.position.x.0, ev.position.y.0, 0.0, 12.0));
            },
            on:pointer_leave = move |_| hover::leave(model, leave_timers.clone())
        ) {
            {{tr!("listing-references-button", count = count)}}
        }
    }
}

/// Shows one row of the listing.
///
/// A `sticky` row is the pinned copy of a heading. It shows no selection, and its text cannot be
/// selected.
#[component]
pub fn ListingRow(
    listing: Listing,
    data: Arc<RowData>,
    #[prop(default = false)] sticky: bool,
) -> impl IntoView {
    let model = listing.model;
    let class = {
        let mut class = String::from("kl-row");
        for (on, name) in [
            (true, shape_class(&data)),
            (data.muted, "kl-muted"),
            (!sticky && data.closes.is_some(), "kl-closes"),
            // Runs outside functions close with a fainter rule.
            (!sticky && data.closes == Some(false), "kl-closes-run"),
        ] {
            if on && !name.is_empty() {
                class.push(' ');
                class.push_str(name);
            }
        }
        class
    };
    let selection_data = Arc::clone(&data);
    let is_selected = move || {
        !sticky
            && model
                .selection
                .with(|selection| selection_data.selected(selection))
    };
    let gutter = move || listing.columns.with(|c| c.gutter);
    let show_bytes = data.wide_bytes() || data.heading();
    let bytes_class = if data.raw() {
        "kl-bytes kl-bytes-wide"
    } else if data.span().is_some() {
        "kl-bytes kl-bytes-label"
    } else {
        "kl-bytes"
    };
    let (bytes, raw_text) = match &data.shape {
        Shape::Raw { start, end } => {
            let (hex, text) = raw::texts(&model.program.get_untracked(), *start, *end);
            (
                view! { RawCells(listing = listing, start = *start, end = *end, hex = true, text = hex) }.boxed(),
                Some(view! { RawCells(listing = listing, start = *start, end = *end, hex = false, text = text) }.boxed()),
            )
        }
        _ => (data.bytes.clone().boxed(), None),
    };
    let label = data
        .label
        .clone()
        .map(|line| run(listing, &data, 0, line, false, sticky));
    let body = data
        .body
        .clone()
        .map(|line| run(listing, &data, 1, line, !data.heading(), sticky));
    let function = data.shape == Shape::Function;
    let facts = data.facts.clone().map(|facts| {
        if !function {
            return view! { text(class = "kl-facts") {{facts}} }.boxed();
        }
        // The prototype is looked up for this heading alone. A prototype decompiled in this session
        // is preferred, and a saved one is used otherwise.
        let (app, start) = (App::get(), data.address);
        let image = model.program.with_untracked(|p| p.image.clone());
        let text = move || {
            let signature = app
                .hub
                .signatures
                .with(|s| s.get(&(image.clone(), start)).cloned())
                .or_else(|| model.saved_signatures.with(|s| s.get(&start).cloned()));
            match signature {
                Some(signature) => format!("{signature} · {facts}"),
                None => facts.clone(),
            }
        };
        view! { text(class = "kl-facts") {{text}} }.boxed()
    });
    let xrefs = (data.xrefs > 0).then(|| {
        view! { Xrefs(listing = listing, address = data.address, count = data.xrefs) }.boxed()
    });
    let comment = data.comment.clone().map(|comment| {
        let text = run(listing, &data, 2, content::plain(comment), false, sticky);
        view! { box(class = "kl-comment") {{text}} }.boxed()
    });
    let chevron = fold_cell(&data);
    let address = if data.shape == Shape::Blank || data.hide_address {
        String::new()
    } else {
        format!("{:08x}", data.address)
    };
    view! {
        row(
            class = class,
            class:kl-selected = is_selected
        ) {
            box(class = "kl-gutter-space", class:kl-hidden = move || !gutter()) {}
            {chevron}
            text(class = "kl-address") {{address}}
            box(class = bytes_class, class:kl-hidden = move || !(show_bytes || listing.columns.with(|c| c.bytes))) {{bytes}}
            box(class = "kl-body") {
                {raw_text}
                {label}
                {body}
                {facts}
                {xrefs}
                {comment}
            }
        }
    }
}
