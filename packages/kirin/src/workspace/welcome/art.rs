//! Draws the night sky behind the welcome screen.
//!
//! Stars, some of them sparkling, a crescent moon, a ringed planet, a small planet and a satellite
//! are spread around the content without going under it. They are drawn faintly in the text colour.

use std::f64::consts::{PI, TAU};

use zgui::canvas::{Brush, ShapeBuilder};
use zgui::elements::kurbo::BezPath;

const FIELD: (f64, f64) = (2400., 1400.);
const STARS: usize = 240;
const SPARKLES: usize = 7;
const MOON_RADIUS: f64 = 26.;
const PLANET_RADIUS: f64 = 7.;
const MARGIN: f64 = 20.;

/// The opacity of each star, as a share of the text colour.
const STAR: f32 = 0.32;
const BODY: f32 = 0.09;
const CRAFT: f32 = 0.13;

struct Star {
    x: f64,
    y: f64,
    size: f64,
    brightness: f32,
    sparkle: bool,
}

fn stars() -> Vec<Star> {
    let mut state: u64 = 0x6b69_7269_6e21;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 40) as f64 / (1u64 << 24) as f64
    };
    (0..STARS + SPARKLES)
        .map(|index| {
            let sparkle = index >= STARS;
            let x = next() * FIELD.0;
            let y = next().powf(1.6) * FIELD.1;
            let size = if sparkle {
                3. + next() * 3.
            } else {
                0.6 + next().powi(3) * 1.2
            };
            Star {
                x,
                y,
                size,
                brightness: (0.35 + next() * 0.65) as f32,
                sparkle,
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Area {
    fn around(x: f64, y: f64, radius: f64) -> Self {
        Self {
            left: x - radius,
            top: y - radius,
            right: x + radius,
            bottom: y + radius,
        }
    }

    fn grown(self, by: f64) -> Self {
        Self {
            left: self.left - by,
            top: self.top - by,
            right: self.right + by,
            bottom: self.bottom + by,
        }
    }

    fn overlaps(&self, other: &Area) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    fn within(&self, outer: &Area) -> bool {
        self.left >= outer.left
            && self.top >= outer.top
            && self.right <= outer.right
            && self.bottom <= outer.bottom
    }
}

struct Layout {
    panel: Area,
    content: Area,
    taken: Vec<Area>,
}

impl Layout {
    fn new(width: f64, height: f64, content: Area) -> Self {
        Self {
            panel: Area {
                left: 0.,
                top: 0.,
                right: width,
                bottom: height,
            },
            content,
            taken: Vec::new(),
        }
    }

    fn place(&mut self, radius: f64, spots: &[(f64, f64)]) -> Option<(f64, f64)> {
        let inner = self.panel.grown(-MARGIN / 2.);
        let spot = spots.iter().copied().find(|&(x, y)| {
            let area = Area::around(x, y, radius);
            area.within(&inner)
                && !area.overlaps(&self.content.grown(MARGIN))
                && !self
                    .taken
                    .iter()
                    .any(|taken| area.overlaps(&taken.grown(MARGIN)))
        })?;
        self.taken.push(Area::around(spot.0, spot.1, radius));
        Some(spot)
    }

    fn clear(&self, x: f64, y: f64) -> bool {
        !self.taken.iter().any(|taken| {
            x > taken.left - 4.
                && x < taken.right + 4.
                && y > taken.top - 4.
                && y < taken.bottom + 4.
        })
    }
}

struct Spots {
    right: f64,
    left: f64,
    below: f64,
    width: f64,
    height: f64,
}

impl Spots {
    fn new(width: f64, height: f64, content: &Area) -> Self {
        Self {
            right: (content.right + width) / 2.,
            left: content.left / 2.,
            below: content.bottom,
            width,
            height,
        }
    }

    fn under(&self, share: f64) -> f64 {
        self.below + (self.height - self.below) * share
    }

    fn moon(&self) -> Vec<(f64, f64)> {
        vec![
            (self.right, 90.),
            (self.right, self.height * 0.3),
            (self.width * 0.8, self.under(0.4)),
            (self.left, 90.),
            (self.width * 0.25, self.under(0.4)),
        ]
    }

    fn ringed_planet(&self) -> Vec<(f64, f64)> {
        vec![
            (self.left, self.height * 0.4),
            (self.width * 0.18, self.under(0.3)),
            (self.right, self.height * 0.5),
            (self.width * 0.62, self.under(0.35)),
        ]
    }

    fn small_planet(&self) -> Vec<(f64, f64)> {
        vec![
            (self.right + 30., self.height * 0.42),
            (self.left - 20., self.height * 0.36),
            (self.width * 0.45, self.under(0.75)),
        ]
    }

    fn satellite(&self) -> Vec<(f64, f64)> {
        vec![
            (self.left + 10., self.height * 0.18),
            (self.right - 20., self.height * 0.55),
            (self.width * 0.4, self.under(0.3)),
            (self.width * 0.85, self.under(0.75)),
        ]
    }
}

/// Draws the sky behind `content`, in canvas-relative CSS pixels, on a canvas `width` × `height`.
pub fn paint(
    scene: &mut zgui::canvas::CanvasScene,
    width: f64,
    height: f64,
    content: Option<Area>,
) {
    let content = content.unwrap_or(Area {
        left: 0.,
        top: 0.,
        right: width,
        bottom: height,
    });
    let spots = Spots::new(width, height, &content);
    let mut layout = Layout::new(width, height, content);
    let moon = layout.place(MOON_RADIUS, &spots.moon());
    let ringed = layout.place(PLANET_RADIUS * 2.3, &spots.ringed_planet());
    let small = layout.place(4., &spots.small_planet());
    let satellite = layout.place(13., &spots.satellite());

    let fade = |y: f64| (1. - y / (height * 0.95)).clamp(0., 1.).powf(1.2) as f32;
    let fill = |path: BezPath, alpha: f32| {
        ShapeBuilder::new(path)
            .fill(Brush::Inherited { alpha })
            .build()
    };
    for star in stars() {
        if star.x > width || star.y > height || !layout.clear(star.x, star.y) {
            continue;
        }
        let alpha = STAR * star.brightness * fade(star.y);
        if alpha < 0.01 {
            continue;
        }
        let path = if star.sparkle {
            sparkle(star.x, star.y, star.size)
        } else {
            disc(star.x, star.y, star.size)
        };
        scene.push(fill(path, alpha));
    }
    if let Some((x, y)) = moon {
        scene.push(fill(crescent(x, y, MOON_RADIUS), BODY));
    }
    if let Some((x, y)) = ringed {
        let (body, rings) = ringed_planet(x, y, PLANET_RADIUS);
        for ring in rings {
            scene.push(
                ShapeBuilder::new(ring)
                    .stroke(Brush::Inherited { alpha: BODY }, 1.2)
                    .build(),
            );
        }
        scene.push(fill(body, BODY));
    }
    if let Some((x, y)) = small {
        scene.push(fill(disc(x, y, 3.5), BODY * 1.3));
    }
    if let Some((x, y)) = satellite {
        let (panels, strut) = satellite_parts(x, y);
        for panel in panels {
            scene.push(fill(panel, CRAFT));
        }
        scene.push(
            ShapeBuilder::new(strut)
                .stroke(Brush::Inherited { alpha: CRAFT }, 1.)
                .build(),
        );
    }
}

fn polygon(points: &[(f64, f64)]) -> BezPath {
    let mut path = BezPath::new();
    for (index, &point) in points.iter().enumerate() {
        if index == 0 {
            path.move_to(point);
        } else {
            path.line_to(point);
        }
    }
    path.close_path();
    path
}

fn disc(x: f64, y: f64, radius: f64) -> BezPath {
    let steps = 24;
    let points: Vec<(f64, f64)> = (0..steps)
        .map(|i| {
            let a = TAU * i as f64 / steps as f64;
            (x + radius * a.cos(), y + radius * a.sin())
        })
        .collect();
    polygon(&points)
}

fn crescent(x: f64, y: f64, radius: f64) -> BezPath {
    let angle: f64 = -40f64.to_radians();
    let direction = (angle.cos(), angle.sin());
    let offset = radius * 0.62;
    let cut = (direction.0 * offset, direction.1 * offset);
    let half = offset / 2.;
    let chord = (radius * radius - half * half).sqrt();
    let middle = (direction.0 * half, direction.1 * half);
    let across = (-direction.1, direction.0);
    let first = (middle.0 + across.0 * chord, middle.1 + across.1 * chord);
    let second = (middle.0 - across.0 * chord, middle.1 - across.1 * chord);
    let mut points = arc(
        (0., 0.),
        radius,
        first,
        second,
        (-direction.0, -direction.1),
    );
    let inner_far = (cut.0 - direction.0 * radius, cut.1 - direction.1 * radius);
    points.extend(arc(cut, radius, second, first, inner_far));
    let points: Vec<(f64, f64)> = points
        .into_iter()
        .map(|(px, py)| (x + px, y + py))
        .collect();
    polygon(&points)
}

fn arc(
    center: (f64, f64),
    radius: f64,
    from: (f64, f64),
    to: (f64, f64),
    through: (f64, f64),
) -> Vec<(f64, f64)> {
    let angle = |p: (f64, f64)| (p.1 - center.1).atan2(p.0 - center.0);
    let start = angle(from);
    let turn = |a: f64| (a - start).rem_euclid(TAU);
    let end = turn(angle(to));
    let sweep = if turn(angle(through)) < end {
        end
    } else {
        end - TAU
    };
    let steps = ((sweep.abs() / PI) * 32.).ceil().max(2.) as usize;
    (0..=steps)
        .map(|step| {
            let a = start + sweep * step as f64 / steps as f64;
            (center.0 + radius * a.cos(), center.1 + radius * a.sin())
        })
        .collect()
}

/// Returns the planet's disc and the runs of its ring.
///
/// The far half of the ring is broken where the disc hides it. The near half is whole.
fn ringed_planet(x: f64, y: f64, radius: f64) -> (BezPath, Vec<BezPath>) {
    let tilt: f64 = -18f64.to_radians();
    let (a, b) = (radius * 2.1, radius * 0.5);
    let ring = |t: f64| {
        let (rx, ry) = (a * t.cos(), b * t.sin());
        (
            rx * tilt.cos() - ry * tilt.sin(),
            rx * tilt.sin() + ry * tilt.cos(),
        )
    };
    let line = |points: &[(f64, f64)]| {
        let mut path = BezPath::new();
        for (index, &(px, py)) in points.iter().enumerate() {
            if index == 0 {
                path.move_to((x + px, y + py));
            } else {
                path.line_to((x + px, y + py));
            }
        }
        path
    };
    const STEPS: usize = 48;
    let mut runs = Vec::new();
    let mut run = Vec::new();
    for step in 0..=STEPS {
        let p = ring(PI + PI * step as f64 / STEPS as f64);
        if p.0.hypot(p.1) > radius + 1.5 {
            run.push(p);
        } else {
            if run.len() > 1 {
                runs.push(line(&run));
            }
            run.clear();
        }
    }
    if run.len() > 1 {
        runs.push(line(&run));
    }
    let near: Vec<(f64, f64)> = (0..=STEPS)
        .map(|step| ring(PI * step as f64 / STEPS as f64))
        .collect();
    runs.push(line(&near));
    (disc(x, y, radius), runs)
}

fn satellite_parts(x: f64, y: f64) -> (Vec<BezPath>, BezPath) {
    let tilt: f64 = -28f64.to_radians();
    let turn = |(px, py): (f64, f64)| {
        (
            x + px * tilt.cos() - py * tilt.sin(),
            y + px * tilt.sin() + py * tilt.cos(),
        )
    };
    let rectangle = |left: f64, top: f64, right: f64, bottom: f64| {
        polygon(&[
            turn((left, top)),
            turn((right, top)),
            turn((right, bottom)),
            turn((left, bottom)),
        ])
    };
    let panels = vec![
        rectangle(-2.5, -3., 2.5, 3.),
        rectangle(-12., -2.2, -4.5, 2.2),
        rectangle(4.5, -2.2, 12., 2.2),
    ];
    let mut strut = BezPath::new();
    strut.move_to(turn((-4.5, 0.)));
    strut.line_to(turn((4.5, 0.)));
    (panels, strut)
}

fn sparkle(x: f64, y: f64, arm: f64) -> BezPath {
    let waist = arm * 0.22;
    let points: Vec<(f64, f64)> = (0..8)
        .map(|index| {
            let a = index as f64 * PI / 4. - PI / 2.;
            let length = if index % 2 == 0 { arm } else { waist };
            (x + a.cos() * length, y + a.sin() * length)
        })
        .collect();
    polygon(&points)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies_never_cover_the_content() {
        let content = Area {
            left: 300.,
            top: 200.,
            right: 900.,
            bottom: 600.,
        };
        let mut layout = Layout::new(1200., 800., content);
        let spots = Spots::new(1200., 800., &content);
        let moon = layout.place(MOON_RADIUS, &spots.moon()).unwrap();
        assert!(!Area::around(moon.0, moon.1, MOON_RADIUS).overlaps(&content));
        assert_eq!(stars().len(), STARS + SPARKLES);
    }
}
