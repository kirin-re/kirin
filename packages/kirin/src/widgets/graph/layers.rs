//! Custom-painted graph layers, one custom element per CSS color.

use std::cell::RefCell;
use std::rc::Rc;

use zgui::canvas::zgui_color::Color;
use zgui::geom::{Device, DevicePx, Point, Rect, Size};
use zgui::prelude::*;

use super::scene::{Box4, Marks};

/// Marks painted by the layers. [`PaintLayers::show`] replaces them.
pub type SharedLayers = Rc<RefCell<Vec<Marks>>>;

struct Paint {
    layers: SharedLayers,
    layer: usize,
}

fn rect([x, y, width, height]: Box4) -> Rect<DevicePx, Device> {
    Rect::new(
        Point::new(DevicePx(x), DevicePx(y)),
        Size::new(DevicePx(width), DevicePx(height)),
    )
}

impl CustomElement for Paint {
    fn layout(&mut self, cx: &mut CustomLayoutCx<'_>) -> CustomMeasured {
        CustomMeasured {
            width: cx.known_width.unwrap_or(0.),
            height: cx.known_height.unwrap_or(0.),
            ..CustomMeasured::default()
        }
    }

    fn paint(&mut self, painter: &mut ScenePainter<'_>) {
        let layers = self.layers.borrow();
        let Some(marks) = layers.get(self.layer) else {
            return;
        };
        let color: Color = painter.current_color();
        for &(area, radius) in &marks.fills {
            painter.fill(rect(area), radius, color);
        }
        for &(area, radius, width) in &marks.outlines {
            painter.stroke(rect(area), radius, width, color);
        }
        if !marks.path.elements().is_empty() {
            painter.fill_path(marks.path.clone(), color);
        }
    }

    fn custom_properties_read(&self) -> Option<&'static [&'static str]> {
        Some(&[])
    }
}

/// Stack of custom elements that paint [`Marks`] layers in their CSS `color`.
pub struct PaintLayers {
    layers: SharedLayers,
    handles: Vec<CustomHandle<Paint>>,
}

impl PaintLayers {
    /// Builds one custom element for each class suffix in `classes` and returns them in paint order.
    ///
    /// Each element receives `kirin-graph-layer kirin-graph-layer--<class>`.
    pub fn new<'a>(classes: impl IntoIterator<Item = &'a str>) -> (Self, Vec<AnyView>) {
        let classes: Vec<&str> = classes.into_iter().collect();
        let layers: SharedLayers = Rc::new(RefCell::new(
            (0..classes.len()).map(|_| Marks::default()).collect(),
        ));
        let mut handles = Vec::with_capacity(classes.len());
        let mut views = Vec::with_capacity(classes.len());
        for (layer, name) in classes.into_iter().enumerate() {
            let (element, handle) = zgui::custom::custom(Paint {
                layers: layers.clone(),
                layer,
            });
            handles.push(handle);
            views.push(AnyView::new(
                element.class(format!("kirin-graph-layer kirin-graph-layer--{name}")),
            ));
        }
        (Self { layers, handles }, views)
    }

    /// Replaces the layer marks and repaints every layer.
    pub fn show(&self, layers: Vec<Marks>) {
        *self.layers.borrow_mut() = layers;
        for handle in &self.handles {
            handle.repaint();
        }
    }
}
