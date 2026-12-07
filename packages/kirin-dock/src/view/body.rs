//! Places a panel's content under its group's tab bar.

use zgui::prelude::*;
use zgui::{component, view};

use crate::PanelId;
use crate::model::geometry::STRIP;
use crate::view::area::{Area, flag};

/// Shows the content of `panel` under its group's tab bar.
///
/// The host builds the content once, and after that it is only moved. It is placed over its group's
/// frame and hidden while another tab of the group is shown. A press anywhere in it focuses the
/// panel before the content receives the press.
#[component]
pub fn PanelBody(area: Area, panel: PanelId) -> impl IntoView {
    let dock = area.dock;
    let host = dock.host().expect("a dock area has a host");
    let size = area.size;
    let place = Memo::new(move |_| {
        let size = size.get();
        dock.arranged.with(|a| {
            a.group_of(panel).map(|g| {
                (
                    g.rect.below(STRIP).css(size),
                    g.active == panel,
                    g.collapsed,
                    g.region.key(),
                )
            })
        })
    });
    let side = move |edge: usize| place.with(|p| p.as_ref().map(|p| p.0[edge].clone()));
    let label = {
        let host = host.clone();
        move || (host.title)(panel)
    };
    let content = (host.content)(panel);

    view! {
        column(
            class = "kd-body",
            a11y:role = {Role::TabPanel},
            a11y:label = label,
            style:left = move || side(0),
            style:top = move || side(1),
            style:width = move || side(2),
            style:height = move || side(3),
            attr:data-shown = move || flag(place.with(|p| p.as_ref().is_some_and(|p| p.1))),
            attr:data-collapsed = move || flag(place.with(|p| p.as_ref().is_some_and(|p| p.2))),
            attr:data-region = move || place.with(|p| p.as_ref().map(|p| p.3.to_owned())),
            on:pointer_down:capture = move |_| dock.focus(panel)
        ) {
            {content}
        }
    }
}
