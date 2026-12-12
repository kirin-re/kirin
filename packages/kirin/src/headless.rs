//! Scripted runs on the headless platform of zgui.
//!
//! Kirin can run from a script on zgui's headless platform so that checks and screenshots work
//! without a display server.
//!
//! Build with the `headless` feature and set `KIRIN_HEADLESS` to the script's path. Other
//! arguments are passed to Kirin as usual.
//!
//! Windows draw offscreen on the graphics device, and input is delivered the way a compositor
//! delivers it. The clock moves only for the commands of the script (e.g. `wait`), so
//! screenshots are reproducible.
//!
//! Each line of the script is one command, and `#` starts a comment:
//!
//! - `size W H` resizes the current window to `W` by `H` CSS pixels.
//! - `wait MS` lets background work run for `MS` milliseconds and advances the clock by the same
//!   amount, one frame at a time.
//! - `shot PATH` saves the current window as a PNG.
//! - `window N` makes window `N` the current one. Windows are numbered from 0 in the order they
//!   opened.
//! - `windows` prints every window and its size.
//! - `move X Y`, `click X Y`, `rclick X Y`, `dclick X Y`, and `drag X Y X2 Y2` move and press the
//!   pointer.
//! - `scroll X Y LINES` scrolls the wheel at `X Y`. Positive `LINES` scroll down.
//! - `key CHORD` presses a key or chord (e.g. `ctrl+shift+p`, `enter`, `f5`, or `a`).
//! - `type TEXT` types the rest of the line.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use zgui::geom::{Css, CssPx, DevicePx, Point, Size};
use zgui::platform::{AppHandler, Surface, SurfaceEvent, SurfaceId};
use zgui::render::{RenderTarget, Renderer};
use zgui::vocab::{
    Key, KeyEvent, KeyLocation, KeyState, Modifiers, NamedKey, PhysicalKey, PointerAction,
    PointerButton, PointerEvent, ScrollDelta, ScrollPhase, Timestamp, WheelEvent,
};
use zgui_platform_headless::Harness;
use zgui_render_wgpu::{Builder, Pixels, WgpuRenderer, wgpu};

/// Length of one frame at 60 Hz. The clock moves in steps of this length.
const TICK: Duration = Duration::from_micros(16_667);

/// Frames that `shot` reads back. The driver and renderer of each window use them.
#[derive(Clone, Default)]
struct Captures {
    /// If true, the next frame of each window is read back.
    wanted: Arc<AtomicBool>,
    /// Frame read back for each window until `shot` takes it.
    frames: Arc<Mutex<HashMap<SurfaceId, Pixels>>>,
}

/// Renderer of one window on the graphics device. It reads the frame back when a shot is wanted.
struct Capturing {
    renderer: WgpuRenderer,
    surface: SurfaceId,
    captures: Captures,
}

impl Renderer for Capturing {
    fn capabilities(&self) -> zgui::render::RenderCapabilities {
        self.renderer.capabilities()
    }

    fn configure(&mut self, target: RenderTarget) {
        Renderer::configure(&mut self.renderer, target);
    }

    fn target(&self) -> Option<RenderTarget> {
        self.renderer.target()
    }

    fn draw(
        &mut self,
        scene: &zgui::scene::Scene,
        damage: &zgui::bits::DamageSet,
    ) -> zgui::render::FrameOutcome {
        let wanted = self.captures.wanted.load(Ordering::Relaxed);
        // A shot draws the whole scene, because a partial draw leaves the rest of the target with
        // its previous pixels.
        let outcome = if wanted {
            self.renderer.draw(scene, &zgui::bits::DamageSet::full())
        } else {
            self.renderer.draw(scene, damage)
        };
        if wanted {
            let pixels = self.renderer.read_composed();
            self.captures
                .frames
                .lock()
                .unwrap_or_else(|held| held.into_inner())
                .insert(self.surface, pixels);
        }
        outcome
    }

    fn register_external(
        &mut self,
        texture: zgui::render::ExternalTexture,
    ) -> zgui::render::TextureHandle {
        self.renderer.register_external(texture)
    }

    fn release_external(&mut self, handle: zgui::render::TextureHandle) {
        self.renderer.release_external(handle);
    }

    fn memory(&self) -> zgui::render::MemoryReport {
        self.renderer.memory()
    }

    fn texture_sink(&mut self) -> &mut dyn zgui::atlas::TextureSink {
        self.renderer.texture_sink()
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn core::any::Any> {
        self.renderer.as_any_mut()
    }

    fn as_any(&self) -> Option<&dyn core::any::Any> {
        self.renderer.as_any()
    }
}

/// Runs the application configured by `builder` under the script at `script`.
///
/// # Errors
///
/// Returns an error message in these cases:
///
/// - The script cannot be read.
/// - The application does not build.
/// - A command fails.
pub fn run(builder: zgui::App, script: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(script).map_err(|error| format!("{script}: {error}"))?;
    let captures = Captures::default();
    let factory = {
        let captures = captures.clone();
        move |surface: &Arc<dyn Surface>, target: RenderTarget| {
            let mut renderer = Builder::new()
                .offscreen(target, wgpu::TextureFormat::Bgra8Unorm, false)
                .map_err(zgui::runtime::AppError::GpuUnavailable)?;
            zgui_render_vector_vello::attach(&mut renderer, target.size);
            Ok(Box::new(Capturing {
                renderer,
                surface: surface.id(),
                captures: captures.clone(),
            }) as Box<dyn Renderer>)
        }
    };
    let handler = builder
        .with_renderer(Box::new(factory))
        .into_handler(|| ())
        .map_err(|error| format!("the application did not build: {error}"))?;
    // The loop is stepped here instead of through `App::drive`, which shuts the task executor down
    // as soon as its driver returns.
    let runtime: Box<dyn AppHandler> = Box::new(handler.into_runtime());
    let mut driver = Driver {
        harness: Harness::new(runtime),
        captures,
        window: 0,
        pointer: Point::new(CssPx(0.0), CssPx(0.0)),
        entered: false,
    };
    driver.harness.settle(256);
    driver.resize(1400.0, 900.0)?;
    // A compositor focuses the window that it opens, and an unfocused window repaints only on
    // events.
    driver.deliver(SurfaceEvent::Focused(true))?;
    for (number, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        driver
            .command(line)
            .map_err(|error| format!("{script}:{}: {error}", number + 1))?;
    }
    driver.harness.shut_down();
    drop(driver);
    zgui::reactive::shutdown();
    Ok(())
}

/// Driver that sends the commands of the script to the windows of the application.
struct Driver {
    harness: Harness<Box<dyn AppHandler>>,
    captures: Captures,
    /// Index of the window that receives input. Windows are numbered in the order in which they
    /// opened.
    window: usize,
    pointer: Point<CssPx, Css>,
    entered: bool,
}

impl Driver {
    fn command(&mut self, line: &str) -> Result<(), String> {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        let numbers = || -> Result<Vec<f32>, String> {
            rest.split_whitespace()
                .map(|word| word.parse().map_err(|_| format!("not a number: {word}")))
                .collect()
        };
        match (verb, numbers().as_deref()) {
            ("size", Ok([width, height])) => self.resize(*width, *height),
            ("wait", Ok([ms])) => {
                self.wait(Duration::from_millis(*ms as u64));
                Ok(())
            }
            ("window", Ok([n])) => {
                self.window = *n as usize;
                self.deliver(SurfaceEvent::Focused(true))
            }
            ("windows", _) => {
                for (index, surface) in self.harness.platform().offscreens().iter().enumerate() {
                    let size = surface.size();
                    let title = surface.requested_attributes().title;
                    println!(
                        "{index}: {:?} {}x{} {title:?}",
                        surface.id(),
                        size.width.0,
                        size.height.0
                    );
                }
                Ok(())
            }
            ("shot", _) => self.shot(rest.trim()),
            ("move", Ok([x, y])) => self.move_to(*x, *y),
            ("click", Ok([x, y])) => self.click(*x, *y, PointerButton::Primary),
            ("rclick", Ok([x, y])) => self.click(*x, *y, PointerButton::Secondary),
            ("dclick", Ok([x, y])) => {
                self.click(*x, *y, PointerButton::Primary)?;
                self.click(*x, *y, PointerButton::Primary)
            }
            ("drag", Ok([x, y, to_x, to_y])) => self.drag((*x, *y), (*to_x, *to_y)),
            ("scroll", Ok([x, y, lines])) => {
                self.move_to(*x, *y)?;
                let event = SurfaceEvent::Wheel {
                    event: WheelEvent {
                        id: zgui::vocab::PointerId::MOUSE,
                        kind: zgui::vocab::PointerKind::Mouse,
                        position: self.pointer,
                        delta: ScrollDelta::Lines { x: 0.0, y: *lines },
                        phase: ScrollPhase::Discrete,
                    },
                    modifiers: Modifiers::NONE,
                    timestamp: Timestamp::ORIGIN,
                };
                self.deliver(event)?;
                self.wait(Duration::from_millis(400));
                Ok(())
            }
            ("key", _) => self.key(rest.trim()),
            ("type", _) => {
                for character in rest.chars() {
                    self.press(Key::character(character.to_string()), Modifiers::NONE)?;
                }
                Ok(())
            }
            _ => Err(format!("unknown command or wrong arguments: {line}")),
        }
    }

    fn surface(&self) -> Result<SurfaceId, String> {
        self.harness
            .platform()
            .offscreens()
            .get(self.window)
            .map(|surface| surface.id())
            .ok_or_else(|| format!("there is no window {}", self.window))
    }

    fn deliver(&mut self, event: SurfaceEvent) -> Result<(), String> {
        let surface = self.surface()?;
        self.harness.deliver(surface, event);
        self.harness.settle(64);
        Ok(())
    }

    fn resize(&mut self, width: f32, height: f32) -> Result<(), String> {
        self.deliver(SurfaceEvent::Resized(Size::new(
            DevicePx(width),
            DevicePx(height),
        )))
    }

    fn wait(&mut self, total: Duration) {
        let steps = (total.as_secs_f64() / TICK.as_secs_f64()).ceil() as u32;
        for _ in 0..steps.max(1) {
            std::thread::sleep(TICK);
            self.harness.advance(TICK);
            self.harness.settle(64);
        }
    }

    fn shot(&mut self, path: &str) -> Result<(), String> {
        if path.is_empty() {
            return Err("shot needs a file name".into());
        }
        let surface = self.surface()?;
        self.captures
            .frames
            .lock()
            .unwrap_or_else(|held| held.into_inner())
            .remove(&surface);
        // A resized window redraws its whole scene, and that frame is read back. The window is made
        // a pixel wider and then resized back so that the frame is read at its own size. The window
        // is not hidden and shown for this, because that drops renderer state (e.g. glyphs).
        // The next frame would then be composed from nothing.
        let size = self
            .harness
            .platform()
            .offscreens()
            .into_iter()
            .find(|offscreen| Surface::id(offscreen.as_ref()) == surface)
            .map(|offscreen| offscreen.size())
            .ok_or("the window has no surface")?;
        for _ in 0..4 {
            let wider = Size::new(DevicePx(size.width.0 + 1.0), size.height);
            self.harness.deliver(surface, SurfaceEvent::Resized(wider));
            self.harness.settle(64);
            self.captures.wanted.store(true, Ordering::Relaxed);
            self.harness.deliver(surface, SurfaceEvent::Resized(size));
            self.harness.settle(64);
            self.harness.advance(TICK);
            self.harness.settle(64);
            if self
                .captures
                .frames
                .lock()
                .unwrap_or_else(|held| held.into_inner())
                .contains_key(&surface)
            {
                break;
            }
        }
        self.captures.wanted.store(false, Ordering::Relaxed);
        let pixels = self
            .captures
            .frames
            .lock()
            .unwrap_or_else(|held| held.into_inner())
            .remove(&surface)
            .ok_or("the window drew no frame")?;
        write_png(path, &pixels)
    }

    fn pointer_event(
        &mut self,
        action: PointerAction,
        button: Option<PointerButton>,
    ) -> Result<(), String> {
        let mut event = PointerEvent::mouse(self.pointer);
        if let Some(button) = button {
            event = event.with_button(button);
        }
        self.deliver(SurfaceEvent::Pointer {
            action,
            event,
            modifiers: Modifiers::NONE,
            timestamp: Timestamp::ORIGIN,
        })
    }

    fn move_to(&mut self, x: f32, y: f32) -> Result<(), String> {
        self.pointer = Point::new(CssPx(x), CssPx(y));
        if !self.entered {
            self.entered = true;
            self.pointer_event(PointerAction::Entered, None)?;
        }
        self.pointer_event(PointerAction::Moved, None)
    }

    fn click(&mut self, x: f32, y: f32, button: PointerButton) -> Result<(), String> {
        self.move_to(x, y)?;
        self.pointer_event(PointerAction::Pressed, Some(button))?;
        self.pointer_event(PointerAction::Released, Some(button))?;
        self.harness.advance(TICK);
        self.harness.settle(64);
        Ok(())
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) -> Result<(), String> {
        self.move_to(from.0, from.1)?;
        self.pointer_event(PointerAction::Pressed, Some(PointerButton::Primary))?;
        for step in 1..=10 {
            let t = step as f32 / 10.0;
            self.move_to(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)?;
            self.harness.advance(TICK);
            self.harness.settle(64);
        }
        self.pointer_event(PointerAction::Released, Some(PointerButton::Primary))
    }

    fn key(&mut self, chord: &str) -> Result<(), String> {
        let mut modifiers = Modifiers::NONE;
        let mut parts: Vec<&str> = chord.split('+').collect();
        let name = parts
            .pop()
            .filter(|name| !name.is_empty())
            .ok_or("key needs a key")?;
        for part in parts {
            modifiers |= match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => Modifiers::CONTROL,
                "shift" => Modifiers::SHIFT,
                "alt" => Modifiers::ALT,
                "super" | "meta" => Modifiers::META,
                other => return Err(format!("unknown modifier: {other}")),
            };
        }
        let key = named(name).map_or_else(
            || {
                let text = if modifiers.contains(Modifiers::SHIFT) {
                    name.to_uppercase()
                } else {
                    name.to_owned()
                };
                Key::character(text)
            },
            Key::Named,
        );
        self.deliver(SurfaceEvent::ModifiersChanged(modifiers))?;
        self.press(key, modifiers)?;
        self.deliver(SurfaceEvent::ModifiersChanged(Modifiers::NONE))
    }

    fn press(&mut self, key: Key, modifiers: Modifiers) -> Result<(), String> {
        let event = KeyEvent {
            key: key.clone(),
            key_without_modifiers: key,
            physical: PhysicalKey::Unidentified(0),
            location: KeyLocation::Standard,
            repeat: false,
        };
        for state in [KeyState::Pressed, KeyState::Released] {
            self.deliver(SurfaceEvent::Key {
                state,
                event: event.clone(),
                modifiers,
                timestamp: Timestamp::ORIGIN,
            })?;
        }
        Ok(())
    }
}

/// Returns the named key for `name` as it is written in a chord.
fn named(name: &str) -> Option<NamedKey> {
    Some(match name.to_ascii_lowercase().as_str() {
        "enter" | "return" => NamedKey::Enter,
        "escape" | "esc" => NamedKey::Escape,
        "tab" => NamedKey::Tab,
        "space" => NamedKey::Space,
        "backspace" => NamedKey::Backspace,
        "delete" => NamedKey::Delete,
        "up" => NamedKey::ArrowUp,
        "down" => NamedKey::ArrowDown,
        "left" => NamedKey::ArrowLeft,
        "right" => NamedKey::ArrowRight,
        "home" => NamedKey::Home,
        "end" => NamedKey::End,
        "pageup" => NamedKey::PageUp,
        "pagedown" => NamedKey::PageDown,
        "f1" => NamedKey::F1,
        "f5" => NamedKey::F5,
        "f11" => NamedKey::F11,
        "f12" => NamedKey::F12,
        _ => return None,
    })
}

/// Writes `pixels` to `path` as an RGBA PNG.
fn write_png(path: &str, pixels: &Pixels) -> Result<(), String> {
    let size = pixels.size();
    let (width, height) = (size.width.max(0) as u32, size.height.max(0) as u32);
    let mut rgba = pixels.bytes().to_vec();
    if pixels.is_bgra() {
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }
    let file = std::fs::File::create(path).map_err(|error| format!("{path}: {error}"))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&rgba))
        .map_err(|error| format!("{path}: {error}"))
}
