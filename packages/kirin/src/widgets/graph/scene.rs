//! Shared graph painting primitives for edges and layered marks.

use zgui::elements::kurbo::{BezPath, Point, Vec2};

/// Rectangle given as `[x, y, width, height]`.
pub type Box4 = [f32; 4];

/// Marks of one painted layer.
#[derive(Default)]
pub struct Marks {
    /// Filled rectangles and their corner radius.
    pub fills: Vec<(Box4, f32)>,
    /// Outlined rectangles, each with its corner radius and line width.
    pub outlines: Vec<(Box4, f32, f32)>,
    /// Filled shapes that are not rectangles (e.g. arrowheads and slanted segments).
    pub path: BezPath,
}

/// Adds the route of one directed edge to `marks`.
///
/// Axis-aligned segments are painted as rectangles. The arrowhead and any slanted segments are
/// painted as paths.
pub fn edge_marks(marks: &mut Marks, points: &[[f32; 2]], width: f32, arrow: f32) {
    let half = width / 2.;
    for pair in points.windows(2) {
        let ([ax, ay], [bx, by]) = (pair[0], pair[1]);
        if (ax - bx).abs() < 0.01 {
            let left = (ax - half).round();
            let (top, bottom) = ((ay.min(by) - half).round(), (ay.max(by) + half).round());
            marks.fills.push(([left, top, width, bottom - top], 0.));
        } else if (ay - by).abs() < 0.01 {
            let top = (ay - half).round();
            let (left, right) = ((ax.min(bx) - half).round(), (ax.max(bx) + half).round());
            marks.fills.push(([left, top, right - left, width], 0.));
        } else {
            stroke(&mut marks.path, [ax, ay], [bx, by], width);
        }
    }
    if let Some(&[tx, ty]) = points.last() {
        let tip = [tx, ty];
        stroke(&mut marks.path, [tx - arrow, ty - arrow * 1.6], tip, width);
        stroke(&mut marks.path, [tx + arrow, ty - arrow * 1.6], tip, width);
    }
}

/// Adds the line from `a` to `b` to `path` as a filled outline that is `width` wide.
pub fn stroke(path: &mut BezPath, a: [f32; 2], b: [f32; 2], width: f32) {
    let (a, b) = (
        Point::new(f64::from(a[0]), f64::from(a[1])),
        Point::new(f64::from(b[0]), f64::from(b[1])),
    );
    let along = b - a;
    let length = along.hypot();
    if length < 1e-3 {
        return;
    }
    let normal = Vec2::new(-along.y, along.x) * (f64::from(width) / 2. / length);
    path.move_to(a + normal);
    path.line_to(b + normal);
    path.line_to(b - normal);
    path.line_to(a - normal);
    path.close_path();
}
