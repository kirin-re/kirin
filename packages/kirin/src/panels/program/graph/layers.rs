//! Layers in which the graph paints its marks.
//!
//! Each [`Layer`] has its own custom element, which draws the marks of the layer in the CSS `color`
//! of the element. The elements are stacked over the area for which the scene was built.

use std::cell::RefCell;
use std::rc::Rc;

use zgui::canvas::zgui_color::Color;
use zgui::geom::{Device, DevicePx, Point, Rect, Size};
use zgui::prelude::*;

use crate::panels::program::graph::scene::{Box4, LAYERS, Layer, Scene};

/// Scene from which the layers paint. [`Layers::show`] replaces it.
pub type SharedScene = Rc<RefCell<Scene>>;

struct Paint {
    scene: SharedScene,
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
        let scene = self.scene.borrow();
        let marks = &scene.layers[self.layer];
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

/// Graph layers that paint from a shared scene, with one custom element for each layer.
pub struct Layers {
    pub scene: SharedScene,
    handles: Vec<CustomHandle<Paint>>,
}

impl Layers {
    /// Builds an element for each layer and returns them in paint order.
    pub fn new() -> (Self, Vec<AnyView>) {
        let scene: SharedScene = Rc::default();
        let mut handles = Vec::with_capacity(LAYERS);
        let mut views = Vec::with_capacity(LAYERS);
        for layer in 0..LAYERS {
            let (element, handle) = zgui::custom::custom(Paint {
                scene: scene.clone(),
                layer,
            });
            handles.push(handle);
            let class = format!(
                "kirin-graph-layer kirin-graph-layer--{}",
                Layer::class(layer)
            );
            views.push(AnyView::new(element.class(class)));
        }
        (Self { scene, handles }, views)
    }

    /// Replaces the scene and repaints every layer.
    pub fn show(&self, scene: Scene) {
        *self.scene.borrow_mut() = scene;
        for handle in &self.handles {
            handle.repaint();
        }
    }
}
