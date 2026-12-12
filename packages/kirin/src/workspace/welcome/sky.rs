//! The welcome screen has an animated backdrop. The shader draws a black hole as a grid of 5x7
//! glyphs, one per cell. The pointer and the press ripples warp the view, and [`SkyHandle`] passes
//! the pointer and press input to the shader.

use zgui::canvas::zgui_color::{Color, ColorSpace};
use zgui::geom::{Css, CssPx, DevicePx, Point, Rect};
use zgui::prelude::*;
use zgui::view::FrameHandle;
use zgui::vocab::Timestamp;

/// Minimum time between repaints while the sky is idle. Idle repaints run at 30 Hz at most.
const CALM_FRAME: f32 = 1.0 / 30.0;

/// Seconds that a ripple lasts before it is finished.
const RIPPLE_LIFE: f32 = 2.5;
/// Number of ripple slots, one for each ripple that the sky can show at once.
const RIPPLES: usize = 8;

/// Names of the syntax colors of the theme in which the accretion disk is drawn, from its cool
/// outer edge to its hot inner edge. `layout` looks them up in the stylesheet.
const DISK_COLORS: [&str; 3] = [
    "kirin-syntax-type",
    "kirin-syntax-keyword",
    "kirin-syntax-constant",
];
/// Age value of a finished ripple. The age field is 9 bits wide, so this is its largest value.
const RIPPLE_OVER: u32 = 511;

/// Parameters that [`SKY`] reads, laid out to match the `Params` struct in its shader source.
#[repr(C)]
#[derive(Clone, Copy, Default, ShaderParams)]
struct Params {
    /// First half of the ripple slots, packed by [`Ripple::packed`].
    ripples_a: [u32; 4],
    /// Second half of the ripple slots, packed by [`Ripple::packed`].
    ripples_b: [u32; 4],
    /// Disk colors from cool to hot, each packed by [`rgba8`].
    palette: [u32; 3],
    /// Seconds of animation time.
    time: f32,
    /// Pointer position in element-local device pixels, packed by [`Pointer::packed_position`].
    pointer: u32,
    /// Pointer influence and speed in `0..=1`, packed by [`Pointer::packed_motion`].
    motion: u32,
    /// Text color, packed by [`rgba8`].
    base_color: u32,
    /// Height of the welcome content. The shader places the center of the hole below it.
    content_height: f32,
}

/// Shader that paints the sky, registered once per sky element.
static SKY: ShaderEffect<Params> = shader! {
    name: "kirin-welcome-sky",
    mode: Paint,
    params: Params,
    source: r#"
        struct Params {
            ripples_a: vec4<u32>,
            ripples_b: vec4<u32>,
            palette: vec3<u32>,
            time: f32,
            pointer: u32,
            motion: u32,
            base_color: u32,
            content_height: f32,
        }

        // Offset added to a packed pointer position so that the position remains positive while the
        // spring overshoots.
        const POINTER_BIAS: f32 = 16384.0;

        // Returns the color at `t` along the disk palette, from cool at 0 to hot at 1.
        fn disk_color(palette: vec3<u32>, t: f32) -> vec3<f32> {
            let cool = unpack4x8unorm(palette.x).rgb;
            let warm = unpack4x8unorm(palette.y).rgb;
            let hot = unpack4x8unorm(palette.z).rgb;
            return mix(mix(cool, warm, smoothstep(0.0, 0.5, t)), hot, smoothstep(0.5, 1.0, t));
        }

        const RIPPLE_LIFE: f32 = 2.5;

        const TAU: f32 = 6.2831853;

        // Aspect ratio of the disk viewed just above its plane.
        const FLATTENING: f32 = 0.24;

        fn hash(cell: vec2<i32>, seed: u32) -> f32 {
            var h = (bitcast<u32>(cell.x) * 0x9E3779B1u)
                ^ (bitcast<u32>(cell.y) * 0x85EBCA77u)
                ^ (seed * 0xC2B2AE3Du);
            h = h ^ (h >> 15u);
            h = h * 0x2C1B3C6Du;
            h = h ^ (h >> 12u);
            h = h * 0x297A2D39u;
            h = h ^ (h >> 15u);
            return f32(h >> 8u) / 16777216.0;
        }

        // Returns value noise that is periodic along x every `wrap` cells.
        fn noise(at: vec2<f32>, wrap: i32, seed: u32) -> f32 {
            let base = floor(at);
            let cell = vec2<i32>(base);
            let part = at - base;
            let ease = part * part * (3.0 - 2.0 * part);
            let left = ((cell.x % wrap) + wrap) % wrap;
            let right = (left + 1) % wrap;
            let a = hash(vec2<i32>(left, cell.y), seed);
            let b = hash(vec2<i32>(right, cell.y), seed);
            let c = hash(vec2<i32>(left, cell.y + 1), seed);
            let d = hash(vec2<i32>(right, cell.y + 1), seed);
            return mix(mix(a, b, ease.x), mix(c, d, ease.x), ease.y);
        }

        // Two layers offset by half a period are cross-faded so that differential rotation does not
        // wind the gas streaks indefinitely.
        fn gas(turn: f32, radius: f32, time: f32) -> f32 {
            let period = 24.0;
            let speed = 0.05 / pow(max(radius, 0.5), 1.5);
            var sum = 0.0;
            for (var copy = 0; copy < 2; copy++) {
                let phase = time / period + 0.5 * f32(copy);
                let cycle = floor(phase);
                let part = phase - cycle;
                let weight = 1.0 - abs(2.0 * part - 1.0);
                let seed = u32(cycle) * 2u + u32(copy);
                let wound = fract(turn - speed * (part - 0.5) * period - 0.012 * time);
                let broad = noise(vec2<f32>(wound * 9.0, radius * 3.0), 9, seed);
                let fine = noise(vec2<f32>(wound * 23.0, radius * 8.0), 23, seed + 101u);
                sum += weight * (0.65 * broad + 0.35 * fine);
            }
            return smoothstep(0.35, 0.8, sum);
        }

        // Returns the 5x7 glyph bitmap, 5 bits per row from the top. The first 4 rows are in `x`.
        fn bitmap(glyph: u32) -> vec2<u32> {
            switch glyph {
                case 1u { return vec2<u32>(0u, 6336u); }          // .
                case 2u { return vec2<u32>(6336u, 198u); }        // :
                case 3u { return vec2<u32>(458752u, 0u); }        // -
                case 4u { return vec2<u32>(31744u, 31u); }        // =
                case 5u { return vec2<u32>(1020032u, 132u); }     // +
                case 6u { return vec2<u32>(480384u, 149u); }      // *
                case 7u { return vec2<u32>(139635u, 26434u); }    // %
                case 8u { return vec2<u32>(359754u, 10591u); }    // #
                case 9u { return vec2<u32>(718382u, 14397u); }    // @
                default { return vec2<u32>(0u, 0u); }
            }
        }

        fn shade(in: ShaderInput, params: Params) -> vec4<f32> {
            // Bitmap pixels are snapped to integer device pixels.
            let pixel = max(1.0, floor(in.scale + 0.5));
            let cell = vec2<f32>(6.0, 10.0) * pixel;
            let index = floor(in.local / cell);
            let within = vec2<i32>(floor((in.local - index * cell) / pixel));
            let column = within.x;
            let row = within.y - 1;
            if column > 4 || row < 0 || row > 6 {
                return vec4<f32>(0.0);
            }

            let centre = (index + 0.5) * cell;
            let css = in.scale;
            let time = params.time;

            // Sample coordinates are warped around the pointer and active ripples.
            let pointer = vec2<f32>(
                f32(params.pointer & 0xFFFFu),
                f32(params.pointer >> 16u),
            ) - POINTER_BIAS;
            let motion = unpack2x16unorm(params.motion);
            let presence = motion.x;
            let stir = motion.y;
            let from_pointer = centre - pointer;
            let reach = 42.0 * css;
            let apart = dot(from_pointer, from_pointer);
            var at = centre - from_pointer * presence * reach * reach / (apart + 0.5 * reach * reach);
            var wave = 0.0;
            var push = vec2<f32>(0.0);
            for (var slot = 0u; slot < 8u; slot++) {
                // A packed ripple is laid out as `[age: 9][y/2: 11][x/2: 12]`.
                // An age of 511 means the ripple is finished.
                var ripple: u32;
                if slot < 4u {
                    ripple = params.ripples_a[slot];
                } else {
                    ripple = params.ripples_b[slot - 4u];
                }
                let steps = ripple >> 23u;
                if steps == 511u {
                    continue;
                }
                let age = f32(steps) * RIPPLE_LIFE / 511.0;
                let origin = 2.0 * vec2<f32>(f32(ripple & 0xFFFu), f32((ripple >> 12u) & 0x7FFu));
                let from_ripple = centre - origin;
                let crest = (length(from_ripple) - age * 560.0 * css) / (34.0 * css);
                let swell = exp(-crest * crest) * exp(-2.0 * age);
                push += normalize(from_ripple + vec2<f32>(0.001)) * swell;
                wave += swell;
            }
            wave = min(wave, 1.5);
            at -= push * 18.0 * css;

            // Distances below are in horizon radii. The center of the hole is at least 1.35r below
            // content_height, so the faint top of its glow can reach into the padding under the
            // content. The hole shrinks until its center can sit near the bottom edge. Below the
            // smallest size, the hole sinks under the edge instead.
            let shorter = min(in.size.x, in.size.y);
            let fitting = (in.size.y - params.content_height) / 1.55;
            let horizon = clamp(
                clamp(fitting, 0.12 * shorter, 0.22 * shorter),
                40.0 * css,
                240.0 * css,
            );
            let hole = vec2<f32>(
                in.size.x - 1.05 * horizon,
                max(in.size.y - 1.0 * horizon, params.content_height + 1.35 * horizon),
            );
            let p = (at - hole) / horizon;
            let r = max(length(p), 0.001);

            // The accretion disk is tilted, and the approaching side is brighter (relativistic
            // beaming).
            let lean = -0.3;
            let q = vec2<f32>(
                p.x * cos(lean) + p.y * sin(lean),
                p.y * cos(lean) - p.x * sin(lean),
            );
            let on_disk = vec2<f32>(q.x, q.y / FLATTENING);
            let orbit = max(length(on_disk), 0.001);
            let body = smoothstep(1.5, 2.0, orbit) * exp(-max(orbit - 2.0, 0.0) * 0.55);
            let beaming = 1.0 - 0.45 * on_disk.x / orbit;
            let streak = gas(atan2(on_disk.y, on_disk.x) / TAU, orbit, time);
            var disk = body * beaming * (0.22 + streak);
            // The far half is occluded behind the event horizon.
            let outside = smoothstep(0.98, 1.08, r);
            if q.y < 0.0 {
                disk *= outside;
            }

            // This is lensed light from the far side of the disk.
            let above = -q.y / r;
            let arc = r - 1.32;
            let halo = exp(-arc * arc / 0.025) * (0.5 + 0.5 * above) * (1.0 - 0.35 * p.x / r) * (0.45 + 0.75 * gas(atan2(p.y, p.x) / TAU, r * 2.0 + 7.0, time)) * outside;
            let rim = r - 1.05;
            let ring = exp(-rim * rim / 0.0025);

            let flicker = 0.07 * (hash(vec2<i32>(index), u32(time * 5.0)) - 0.5);
            let glow = disk + halo + ring;
            let lit = saturate(glow + flicker * step(0.08, glow));
            let heat = saturate(ring + 0.7 * halo + disk * exp(-max(orbit - 1.6, 0.0)));

            // Gravitational lensing smears background stars into arcs behind the hole.
            let drift = vec2<f32>(-5.0, -2.0) * css * time;
            let behind = hole + p * (1.0 - 2.2 / max(r * r, 0.2)) * horizon;
            let star_cell = vec2<i32>(floor((behind - drift) / cell));
            let near = presence * exp(-apart / pow((80.0 + 70.0 * stir) * css, 2.0));
            var star = 0.0;
            if hash(star_cell, 7u) > 0.988 {
                let size = hash(star_cell, 11u);
                let twinkle = 0.75 + 0.25 * sin(
                    time * (0.8 + 2.4 * hash(star_cell, 13u)) + TAU * hash(star_cell, 17u),
                );
                star = (0.3 + 0.7 * size * size) * twinkle * outside * (1.0 + near + 2.0 * wave);
            }

            // Dust is visible only when the pointer or a ripple lights it.
            let dust_cell = vec2<i32>(floor((at - 0.4 * drift) / cell));
            let dust = smoothstep(0.5, 1.0, hash(dust_cell, 23u)) * outside * (0.55 * near + 0.9 * wave);

            var glyph = u32(lit * 9.99);
            var alpha = 0.14 + 0.46 * lit;
            let base_color = unpack4x8unorm(params.base_color);
            // The streak value shifts the hue along the palette so that the disk mixes its colors.
            var color = disk_color(params.palette, saturate(heat + 0.5 * (streak - 0.5)));
            if glyph == 0u {
                let faint = max(star, dust);
                color = mix(base_color.rgb, disk_color(params.palette, 0.5), 0.6 * wave);
                alpha = 0.62 * saturate(faint);
                if faint < 0.08 {
                    return vec4<f32>(0.0);
                } else if star < dust {
                    glyph = select(1u, 2u, dust > 0.4);
                } else if star < 0.6 {
                    glyph = 1u;
                } else if star < 0.9 {
                    glyph = 5u;
                } else {
                    glyph = 6u;
                }
            }

            let rows = bitmap(min(glyph, 9u));
            let bit = u32(row * 5 + column);
            var lit_bit = 0u;
            if bit < 20u {
                lit_bit = (rows.x >> bit) & 1u;
            } else {
                lit_bit = (rows.y >> (bit - 20u)) & 1u;
            }
            return premultiplied(color, alpha * base_color.a * f32(lit_bit));
        }
    "#,
};

/// Pointer state to which the sky reacts. A damped spring moves the position toward the pointer.
struct Pointer {
    /// Pointer position in window CSS pixels, or `None` while the pointer is outside the window.
    target: Option<Point<CssPx, Css>>,
    /// Position of the spring in CSS pixels.
    at: [f32; 2],
    /// Velocity of the spring in CSS pixels per second.
    velocity: [f32; 2],
    /// Strength of the pointer's effect on the sky, from 0 outside the window to 1 inside it.
    presence: f32,
    /// Speed of the pointer, from 0 at rest to 1 at 1200 CSS pixels per second and above.
    stir: f32,
}

impl Pointer {
    // The spring is slightly underdamped, so the pointer overshoots its target a little.
    const STIFFNESS: f32 = 140.0;
    const DAMPING: f32 = 17.0;

    fn step(&mut self, elapsed: f32) {
        let Some(target) = self.target else {
            self.presence *= (-3.0 * elapsed).exp();
            self.stir *= (-4.0 * elapsed).exp();
            return;
        };
        let target = [target.x.0, target.y.0];
        if self.presence < 0.01 {
            // The position snaps to the cursor on re-entry instead of flying in from the last exit
            // point.
            self.at = target;
            self.velocity = [0.0; 2];
        }
        for axis in 0..2 {
            let pull = Self::STIFFNESS * (target[axis] - self.at[axis])
                - Self::DAMPING * self.velocity[axis];
            self.velocity[axis] += pull * elapsed;
            self.at[axis] += self.velocity[axis] * elapsed;
        }
        let ease = 1.0 - (-6.0 * elapsed).exp();
        self.presence += (1.0 - self.presence) * ease;
        let speed = self.velocity[0].hypot(self.velocity[1]) / 1200.0;
        self.stir += (speed.min(1.0) - self.stir) * ease;
    }

    /// Packs `at`, in element-local device pixels, into two 16-bit halves.
    ///
    /// Each half is offset by 16384 before packing, and the shader subtracts the same value
    /// (`POINTER_BIAS` there). With that offset, positions left of or above the element can still
    /// be represented. Positions beyond the 16-bit range are clamped.
    fn packed_position(at: [f32; 2]) -> u32 {
        let biased = |value: f32| (value + 16384.0).round().clamp(0.0, 65535.0) as u32;
        biased(at[0]) | biased(at[1]) << 16
    }

    /// Packs `presence` and `stir` as two 16-bit unorm values. The shader reads them with
    /// `unpack2x16unorm`.
    fn packed_motion(&self) -> u32 {
        let unorm = |value: f32| (value.clamp(0.0, 1.0) * 65535.0).round() as u32;
        unorm(self.presence) | unorm(self.stir) << 16
    }

    fn moving(&self) -> bool {
        let fading = match self.target {
            Some(_) => self.presence < 0.99,
            None => self.presence > 0.01,
        };
        fading || self.velocity[0].hypot(self.velocity[1]) > 1.0
    }
}

/// Ring that spreads out from a press.
#[derive(Clone, Copy)]
struct Ripple {
    /// Window position of the press in CSS pixels.
    origin: [f32; 2],
    /// Seconds since the press, capped at [`RIPPLE_LIFE`].
    age: f32,
}

impl Ripple {
    /// Finished ripple. Every slot starts with this value until the first press.
    const OVER: Self = Self {
        origin: [0.0; 2],
        age: RIPPLE_LIFE,
    };

    /// Packs the age and `origin` into 32 bits. `origin` is in device pixels relative to the sky.
    ///
    /// The fields run from the high bits down as `[age: 9][y/2: 11][x/2: 12]`. Each coordinate is
    /// stored halved, and the shader doubles it again.
    fn packed(self, origin: [f32; 2]) -> u32 {
        let steps = |length: f32, most: f32| (length / 2.0).round().clamp(0.0, most) as u32;
        let age = ((self.age / RIPPLE_LIFE).min(1.0) * RIPPLE_OVER as f32) as u32;
        steps(origin[0], 4095.0) | steps(origin[1], 2047.0) << 12 | age << 23
    }
}

/// Packs `color` as sRGB bytes with red in the lowest byte.
///
/// The shader reads the bytes with `unpack4x8unorm`.
fn rgba8(color: Color) -> u32 {
    let [red, green, blue] = color.to_space(ColorSpace::Srgb).components();
    u32::from_le_bytes(
        [red, green, blue, color.alpha()]
            .map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8),
    )
}

/// State of a sky element. The element advances once per frame and paints through [`SKY`].
struct Sky {
    /// Registered [`SKY`] shader with which this element paints.
    effect: ShaderHandle<Params>,
    /// Disk palette from the theme, from cool to hot. It is `None` if the theme does not define the
    /// syntax colors.
    palette: Option<[Color; 3]>,
    pointer: Pointer,
    ripples: [Ripple; RIPPLES],
    content_height: f32,
    /// Seconds of animation time. The shader uses it for all of its motion.
    clock: f64,
    /// Seconds since the last repaint. Idle repaints are capped at [`CALM_FRAME`].
    unpainted: f32,
}

impl Sky {
    /// Advances the simulation by `elapsed` seconds and returns whether a repaint is needed.
    fn advance(&mut self, elapsed: f32) -> bool {
        // A large frame delta (the one after a window is hidden, for example) is capped, because a
        // large step would make the pointer spring overshoot.
        let elapsed = elapsed.min(0.05);
        self.clock += f64::from(elapsed);
        self.unpainted += elapsed;
        self.pointer.step(elapsed);
        for ripple in &mut self.ripples {
            ripple.age = (ripple.age + elapsed).min(RIPPLE_LIFE);
        }
        let rippling = self.ripples.iter().any(|ripple| ripple.age < RIPPLE_LIFE);
        let due = rippling || self.pointer.moving() || self.unpainted >= CALM_FRAME;
        if due {
            self.unpainted = 0.0;
        }
        due
    }
}

impl CustomElement for Sky {
    fn layout(&mut self, cx: &mut CustomLayoutCx<'_>) -> CustomMeasured {
        let syntax = |name| zgui_css::values::custom::color(cx.style, name);
        self.palette = DISK_COLORS
            .iter()
            .map(|name| syntax(name))
            .collect::<Option<Vec<_>>>()
            .map(|colors| colors.try_into().expect("one color per name"));
        // The stylesheet sets the size.
        CustomMeasured {
            width: cx.known_width.unwrap_or(0.0),
            height: cx.known_height.unwrap_or(0.0),
            ..CustomMeasured::default()
        }
    }

    fn paint(&mut self, painter: &mut ScenePainter<'_>) {
        let base_color = painter.current_color();
        // Window CSS pixels are converted to element-local device pixels.
        let (scale, origin) = (painter.scale(), painter.origin());
        let local = |[x, y]: [f32; 2]| [x * scale - origin.x.0, y * scale - origin.y.0];
        let ripples = self
            .ripples
            .map(|ripple| ripple.packed(local(ripple.origin)));
        let (ripples_a, ripples_b) = ripples.split_at(RIPPLES / 2);
        self.effect.set_params(Params {
            ripples_a: ripples_a.try_into().expect("half the ripples"),
            ripples_b: ripples_b.try_into().expect("half the ripples"),
            pointer: Pointer::packed_position(local(self.pointer.at)),
            motion: self.pointer.packed_motion(),
            time: self.clock as f32,
            base_color: rgba8(base_color),
            // A user theme without syntax colors draws the disk in the text color.
            palette: self.palette.unwrap_or([base_color; 3]).map(rgba8),
            content_height: self.content_height,
        });
        let whole = Rect::new(Point::new(DevicePx(0.0), DevicePx(0.0)), painter.size());
        painter.effect(whole, 0.0, &self.effect);
    }

    fn custom_properties_read(&self) -> Option<&'static [&'static str]> {
        Some(&["kirin-syntax-*"])
    }
}

/// Handle that passes pointer movement, presses, and content height to a [`sky`].
///
/// The sky is behind the content and gets no input events of its own, so the welcome screen
/// forwards them through this handle.
#[derive(Clone)]
pub struct SkyHandle(CustomHandle<Sky>);

impl SkyHandle {
    /// Sets the pointer position that the disk follows in window CSS pixels.
    pub fn moved(&self, to: Point<CssPx, Css>) {
        self.0.update(|sky| sky.pointer.target = Some(to));
    }

    /// Clears the pointer position once the pointer leaves the window.
    pub fn left(&self) {
        self.0.update(|sky| sky.pointer.target = None);
    }

    /// Starts a ripple at `at` in window CSS pixels in place of the ripple that is furthest along.
    pub fn pressed(&self, at: Point<CssPx, Css>) {
        self.0.update(|sky| {
            let oldest = sky
                .ripples
                .iter_mut()
                .max_by(|a, b| a.age.total_cmp(&b.age))
                .expect("the sky has ripple slots");
            *oldest = Ripple {
                origin: [at.x.0, at.y.0],
                age: 0.0,
            };
        });
    }

    /// Sets the height of the welcome content.
    pub fn content_height(&self, height: f32) {
        self.0.update(|sky| sky.content_height = height);
    }
}

/// Creates the sky element and starts its animation loop for the current scope.
pub fn sky() -> (AnyView, SkyHandle) {
    let (element, handle) = zgui::custom::custom(Sky {
        effect: SKY.register(),
        palette: None,
        pointer: Pointer {
            target: None,
            at: [0.0; 2],
            velocity: [0.0; 2],
            presence: 0.0,
            stir: 0.0,
        },
        ripples: [Ripple::OVER; RIPPLES],
        content_height: 0.0,
        clock: 0.0,
        unpainted: 0.0,
    });
    animate(
        handle.clone(),
        Timers::current().expect("the welcome screen is built inside a window"),
        StoredValue::new_local(None),
        None,
    );
    (
        AnyView::new(element.class("kirin-welcome__sky")),
        SkyHandle(handle),
    )
}

/// Requests a frame that advances `sky` and then requests the frame after it.
///
/// `before` is the timestamp of the previous frame, or `None` for the first one.
fn animate(
    sky: CustomHandle<Sky>,
    timers: Timers,
    frame: StoredValue<Option<FrameHandle>, LocalStorage>,
    before: Option<Timestamp>,
) {
    let next = timers.clone();
    let handle = timers.request_frame(move |at| {
        let elapsed = before.map_or(0.0, |before| at.saturating_since(before).as_secs_f32());
        if sky.update(|sky| sky.advance(elapsed)) {
            sky.repaint();
        }
        animate(sky, next, frame, Some(at));
    });
    // Dropping the stored handle when the scope ends stops the animation.
    let _ = frame.try_set_value(Some(handle));
}
