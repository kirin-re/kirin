//! Semantic style colors from the theme.
//!
//! The decompiler reads the theme colors of the semantic styles from the computed style.
//!
//! The editor needs literal colors, so they are read again whenever a theme switch changes them.

use std::rc::Rc;

use zgui::canvas::zgui_color::Color;
use zgui::prelude::*;

use crate::panels::decompiler::semantic_style::COLORS;

/// Empty element that reads [`COLORS`] during layout and reports them when they change.
///
/// A theme switch changes the colors on an ancestor, so the element is laid out again.
struct Probe {
    report: Rc<dyn Fn(Vec<Option<Color>>)>,
    last: Option<Vec<Option<Color>>>,
}

impl CustomElement for Probe {
    fn layout(&mut self, cx: &mut CustomLayoutCx<'_>) -> CustomMeasured {
        let colors: Vec<Option<Color>> = COLORS
            .iter()
            .map(|name| zgui_css::values::custom::color(cx.style, name))
            .collect();
        if self.last.as_ref() != Some(&colors) {
            self.last = Some(colors.clone());
            (self.report)(colors);
        }
        CustomMeasured::default()
    }

    fn paint(&mut self, _: &mut ScenePainter<'_>) {}

    fn custom_properties_read(&self) -> Option<&'static [&'static str]> {
        Some(&["kirin-decompiler-*"])
    }
}

/// Renders the probe. The probe writes the colors that it reads into `colors`.
#[component]
pub(crate) fn ThemeColors(
    colors: RwSignal<Option<Vec<Option<Color>>>, LocalStorage>,
) -> impl IntoView {
    let (element, _) = zgui::custom::custom(Probe {
        report: Rc::new(move |read| colors.set(Some(read))),
        last: None,
    });
    AnyView::new(element.class("kirin-decompiler__colors"))
}
