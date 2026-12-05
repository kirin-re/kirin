//! Decorative night sky painted behind the welcome screen.

use gpui_kit::component::ActiveTheme;
use gpui_kit::*;
use std::cell::Cell;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;

const FIELD: (f32, f32) = (2400., 1400.);
const STARS: usize = 240;
const SPARKLES: usize = 7;
const MOON_RADIUS: f32 = 26.;
const PLANET_RADIUS: f32 = 7.;
const MARGIN: f32 = 20.;

/// Star field with a moon, planets and a satellite placed around the welcome content.
pub struct Sky {
    content: Rc<Cell<Option<Bounds<Pixels>>>>,
    stars: Rc<Vec<Star>>,
}

impl Sky {
    /// Creates the sky with generated stars.
    pub fn new() -> Self {
        Self {
            content: Rc::default(),
            stars: Rc::new(stars()),
        }
    }

    /// Returns an invisible element that records the content bounds for the next paint.
    ///
    /// The sky uses these bounds to keep its moon and planets clear of the content.
    pub fn measure(&self) -> impl IntoElement {
        let content = self.content.clone();
        canvas(
            move |bounds, _, _| content.set(Some(bounds)),
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// Renders the sky in the colors of the current theme.
    pub fn render(&self, cx: &App) -> impl IntoElement {
        let dark = cx.theme().mode.is_dark();
        let ink = cx.theme().foreground;
        let tone = if dark {
            Tone {
                star: 0.32,
                body: 0.09,
                craft: 0.13,
            }
        } else {
            Tone {
                star: 0.20,
                body: 0.06,
                craft: 0.085,
            }
        };
        let content = self.content.clone();
        let stars = self.stars.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    paint_sky(window, bounds, content.get(), &stars, ink, tone)
                })
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

#[derive(Clone, Copy)]
struct Tone {
    star: f32,
    body: f32,
    craft: f32,
}

struct Star {
    x: f32,
    y: f32,
    size: f32,
    brightness: f32,
    sparkle: bool,
}

/// Returns the stars and sparkles from a fixed seed, so the sky looks the same every time.
fn stars() -> Vec<Star> {
    let mut state: u64 = 0x6b69_7269_6e21;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 40) as f32 / (1u64 << 24) as f32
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
                brightness: 0.35 + next() * 0.65,
                sparkle,
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Area {
    fn around(x: f32, y: f32, radius: f32) -> Self {
        Self {
            left: x - radius,
            top: y - radius,
            right: x + radius,
            bottom: y + radius,
        }
    }

    fn grown(self, by: f32) -> Self {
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
    fn new(width: f32, height: f32, content: Area) -> Self {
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

    /// Returns the first of `spots` where a body of `radius` fits, and reserves that area.
    ///
    /// A spot fits if it stays inside the panel and keeps a margin from the content and from
    /// bodies already placed.
    fn place(&mut self, radius: f32, spots: &[(f32, f32)]) -> Option<(f32, f32)> {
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

    fn clear(&self, x: f32, y: f32) -> bool {
        !self.taken.iter().any(|taken| {
            x > taken.left - 4.
                && x < taken.right + 4.
                && y > taken.top - 4.
                && y < taken.bottom + 4.
        })
    }
}

struct Spots {
    right: f32,
    left: f32,
    below: f32,
    width: f32,
    height: f32,
}

impl Spots {
    fn new(width: f32, height: f32, content: &Area) -> Self {
        Self {
            right: (content.right + width) / 2.,
            left: content.left / 2.,
            below: content.bottom,
            width,
            height,
        }
    }

    fn under(&self, share: f32) -> f32 {
        self.below + (self.height - self.below) * share
    }

    fn moon(&self) -> Vec<(f32, f32)> {
        vec![
            (self.right, 90.),
            (self.right, self.height * 0.3),
            (self.width * 0.8, self.under(0.4)),
            (self.left, 90.),
            (self.width * 0.25, self.under(0.4)),
        ]
    }

    fn ringed_planet(&self) -> Vec<(f32, f32)> {
        vec![
            (self.left, self.height * 0.4),
            (self.width * 0.18, self.under(0.3)),
            (self.right, self.height * 0.5),
            (self.width * 0.62, self.under(0.35)),
        ]
    }

    fn small_planet(&self) -> Vec<(f32, f32)> {
        vec![
            (self.right + 30., self.height * 0.42),
            (self.left - 20., self.height * 0.36),
            (self.width * 0.45, self.under(0.75)),
        ]
    }

    fn satellite(&self) -> Vec<(f32, f32)> {
        vec![
            (self.left + 10., self.height * 0.18),
            (self.right - 20., self.height * 0.55),
            (self.width * 0.4, self.under(0.3)),
            (self.width * 0.85, self.under(0.75)),
        ]
    }
}

fn paint_sky(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    content: Option<Bounds<Pixels>>,
    stars: &[Star],
    ink: Hsla,
    tone: Tone,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let origin = bounds.origin;
    let at = |x: f32, y: f32| origin + point(px(x), px(y));
    let content = content.map_or(
        Area {
            left: 0.,
            top: 0.,
            right: width,
            bottom: height,
        },
        |content| Area {
            left: f32::from(content.origin.x - origin.x),
            top: f32::from(content.origin.y - origin.y),
            right: f32::from(content.right() - origin.x),
            bottom: f32::from(content.bottom() - origin.y),
        },
    );
    let spots = Spots::new(width, height, &content);
    let mut layout = Layout::new(width, height, content);
    let moon = layout.place(MOON_RADIUS, &spots.moon());
    let ringed = layout.place(PLANET_RADIUS * 2.3, &spots.ringed_planet());
    let small = layout.place(4., &spots.small_planet());
    let satellite = layout.place(13., &spots.satellite());

    let fade = |y: f32| (1. - y / (height * 0.95)).clamp(0., 1.).powf(1.2);

    for star in stars {
        if star.x > width || star.y > height || !layout.clear(star.x, star.y) {
            continue;
        }
        let alpha = tone.star * star.brightness * fade(star.y);

        if alpha < 0.01 {
            continue;
        }
        let color = ink.opacity(alpha);

        if star.sparkle {
            paint_sparkle(window, at(star.x, star.y), star.size, color);
        } else {
            paint_disc(window, at(star.x, star.y), star.size, color);
        }
    }

    if let Some((x, y)) = moon {
        paint_crescent(window, at(x, y), MOON_RADIUS, ink.opacity(tone.body));
    }
    if let Some((x, y)) = ringed {
        paint_ringed_planet(window, at(x, y), PLANET_RADIUS, ink.opacity(tone.body));
    }
    if let Some((x, y)) = small {
        paint_disc(window, at(x, y), 3.5, ink.opacity(tone.body * 1.3));
    }
    if let Some((x, y)) = satellite {
        paint_satellite(window, at(x, y), ink.opacity(tone.craft));
    }
}

fn paint_disc(window: &mut Window, center: Point<Pixels>, radius: f32, color: Hsla) {
    let radius = px(radius);
    window.paint_quad(
        fill(
            Bounds::new(
                center - point(radius, radius),
                size(radius * 2., radius * 2.),
            ),
            color,
        )
        .corner_radii(radius),
    );
}

fn paint_polygon(window: &mut Window, points: &[Point<Pixels>], color: Hsla) {
    let mut path = PathBuilder::fill();
    path.add_polygon(points, true);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn paint_crescent(window: &mut Window, center: Point<Pixels>, radius: f32, color: Hsla) {
    let angle: f32 = -40f32.to_radians();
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
    let points: Vec<Point<Pixels>> = points
        .into_iter()
        .map(|(x, y)| center + point(px(x), px(y)))
        .collect();
    paint_polygon(window, &points, color);
}

fn arc(
    center: (f32, f32),
    radius: f32,
    from: (f32, f32),
    to: (f32, f32),
    through: (f32, f32),
) -> Vec<(f32, f32)> {
    let angle = |p: (f32, f32)| (p.1 - center.1).atan2(p.0 - center.0);
    let start = angle(from);
    let turn = |a: f32| (a - start).rem_euclid(TAU);
    let end = turn(angle(to));
    let sweep = if turn(angle(through)) < end {
        end
    } else {
        end - TAU
    };
    let steps = ((sweep.abs() / PI) * 32.).ceil().max(2.) as usize;
    (0..=steps)
        .map(|step| {
            let a = start + sweep * step as f32 / steps as f32;
            (center.0 + radius * a.cos(), center.1 + radius * a.sin())
        })
        .collect()
}

fn paint_ringed_planet(window: &mut Window, center: Point<Pixels>, radius: f32, color: Hsla) {
    let tilt: f32 = -18f32.to_radians();
    let (a, b) = (radius * 2.1, radius * 0.5);
    let ring = |t: f32| {
        let (x, y) = (a * t.cos(), b * t.sin());
        (
            x * tilt.cos() - y * tilt.sin(),
            x * tilt.sin() + y * tilt.cos(),
        )
    };
    let to_point = |(x, y): (f32, f32)| center + point(px(x), px(y));
    let stroke = |window: &mut Window, points: &[(f32, f32)]| {
        if points.len() < 2 {
            return;
        }
        let mut path = PathBuilder::stroke(px(1.2));
        path.move_to(to_point(points[0]));

        for &p in &points[1..] {
            path.line_to(to_point(p));
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    };
    const STEPS: usize = 48;
    let mut run = Vec::new();

    for step in 0..=STEPS {
        let p = ring(PI + PI * step as f32 / STEPS as f32);

        if p.0.hypot(p.1) > radius + 1.5 {
            run.push(p);
        } else {
            stroke(window, &run);
            run.clear();
        }
    }
    stroke(window, &run);
    paint_disc(window, center, radius, color);
    let near: Vec<(f32, f32)> = (0..=STEPS)
        .map(|step| ring(PI * step as f32 / STEPS as f32))
        .collect();
    stroke(window, &near);
}

fn paint_satellite(window: &mut Window, center: Point<Pixels>, color: Hsla) {
    let tilt: f32 = -28f32.to_radians();
    let turn = |(x, y): (f32, f32)| {
        center
            + point(
                px(x * tilt.cos() - y * tilt.sin()),
                px(x * tilt.sin() + y * tilt.cos()),
            )
    };
    let rectangle = |left: f32, top: f32, right: f32, bottom: f32| {
        [
            turn((left, top)),
            turn((right, top)),
            turn((right, bottom)),
            turn((left, bottom)),
        ]
    };
    paint_polygon(window, &rectangle(-2.5, -3., 2.5, 3.), color);
    paint_polygon(window, &rectangle(-12., -2.2, -4.5, 2.2), color);
    paint_polygon(window, &rectangle(4.5, -2.2, 12., 2.2), color);
    let mut strut = PathBuilder::stroke(px(1.));
    strut.move_to(turn((-4.5, 0.)));
    strut.line_to(turn((4.5, 0.)));

    if let Ok(path) = strut.build() {
        window.paint_path(path, color);
    }
}

fn paint_sparkle(window: &mut Window, center: Point<Pixels>, arm: f32, color: Hsla) {
    let waist = arm * 0.22;
    let points: Vec<Point<Pixels>> = (0..8)
        .map(|index| {
            let a = index as f32 * PI / 4. - PI / 2.;
            let length = if index % 2 == 0 { arm } else { waist };
            center + point(px(a.cos() * length), px(a.sin() * length))
        })
        .collect();
    paint_polygon(window, &points, color);
}
