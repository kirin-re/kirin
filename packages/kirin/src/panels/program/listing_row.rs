//! Builds the parts of a linear listing row that answer the mouse: operand links and the
//! references button.

use super::{ProgramPanel, hover, listing_selection::Links};
use gpui_kit::{component::ActiveTheme, *};
use kirin_app::{knowledge::Knowledge, program_view::assembly::Line};
use kirin_core::program::Program;
use std::{ops::Range, rc::Rc};

/// Returns the links of the operands in `line` and the ranges among them that name imports.
///
/// A data row links the value that points to `data_target`. An instruction row links each
/// operand that names a target. A click follows the target, and a hover previews it.
///
/// # Returns
///
/// Returns `None` if no operand names a target.
pub(super) fn operand_links(
    program: &Program,
    knowledge: Option<&Knowledge>,
    address: u64,
    line: &Line,
    data_target: Option<u64>,
    view: WeakEntity<ProgramPanel>,
) -> Option<(Links, Vec<Range<usize>>)> {
    let ranges = match data_target {
        Some(target) => kirin_app::symbols::data_reference_ranges(program, line, target),
        None => {
            let instruction = program
                .instructions
                .binary_search_by_key(&address, |instruction| instruction.address)
                .ok()
                .map(|index| &program.instructions[index])?;
            kirin_app::symbols::reference_ranges(program, knowledge, instruction, line)
        }
    };
    if ranges.is_empty() {
        return None;
    }

    // Operands that name an import stub or slot are colored like imports in the Inventory.
    let imported = ranges
        .iter()
        .filter(|(_, target)| {
            matches!(
                kirin_app::linkage::at(program, *target),
                Some(kirin_app::linkage::Link::Import(_))
            )
        })
        .map(|(range, _)| range.clone())
        .collect();
    let hover_view = view.clone();
    let links = Links {
        hover: Some(Rc::new(move |target, rect: Bounds<Pixels>, window, cx| {
            let _ = hover_view.update(cx, |panel, cx| {
                panel.hover(
                    Some((
                        target,
                        hover::Kind::Target,
                        Some(rect),
                        point(rect.left(), rect.bottom()),
                    )),
                    window,
                    cx,
                )
            });
        })),
        ranges,
        follow: Rc::new(move |target, window, cx| {
            let _ = view.update(cx, |panel, cx| {
                window.focus(&panel.focus, cx);
                panel.navigate(target, cx);
            });
        }),
    };
    Some((links, imported))
}

/// Returns the button that lists the `count` references to `address`, drawn at the zoom
/// `scale` of the listing.
///
/// A hover previews the references and a click opens them.
pub(super) fn references_button(
    address: u64,
    count: usize,
    index: usize,
    scale: f32,
    view: WeakEntity<ProgramPanel>,
    cx: &App,
) -> impl IntoElement {
    let hover_view = view.clone();
    div()
        .id(("listing-xrefs-hover", index))
        .flex_shrink_0()
        .on_hover(move |hovered, window, cx| {
            let item = hovered.then(|| {
                let at = window.mouse_position();
                (
                    address,
                    hover::Kind::References,
                    None,
                    point(at.x, at.y + px(12.)),
                )
            });
            let _ = hover_view.update(cx, |panel, cx| panel.hover(item, window, cx));
        })
        // A ghost button drawn at the listing zoom. GPUI Kit `Button` has a fixed size.
        .child(
            div()
                .id(("listing-xrefs", index))
                .px(px(6. * scale))
                .py(px(scale))
                .rounded(px(4. * scale))
                .font_family(cx.theme().font_family.clone())
                .font_weight(FontWeight::NORMAL)
                .text_size(cx.theme().font_size * scale * 0.75)
                .text_color(cx.theme().foreground)
                .cursor_pointer()
                .hover(|label| label.bg(cx.theme().secondary_hover))
                .child(format!("Xrefs ({count})"))
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |panel, cx| panel.show_references(address, window, cx));
                }),
        )
}
