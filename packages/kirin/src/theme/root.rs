//! Applies the theme and font preferences to a window.
//!
//! Every window mounts [`ThemeRoot`] first. A preference change then restyles all windows through
//! CSS without rebuilding any view. The root also sets how long tooltips wait before they appear.

use std::time::Duration;

use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui_ui::tooltip::TooltipProviderProps;
use zgui_ui_tokens::prelude::*;

use super::{FOLLOW_SYSTEM, Mode, ThemeSource};
use crate::state::App;

const BASE: &str = include_str!("base.css");

/// Theme and fonts that preferences choose for a window.
#[derive(Clone, PartialEq)]
struct Applied {
    light: ThemeSource,
    dark: ThemeSource,
    scheme: ColorScheme,
    sans: String,
    mono: String,
}

fn applied(app: App) -> Option<Applied> {
    let (choice, ui_font, mono_font) = app
        .prefs
        .values
        .with(|p| (p.theme.clone(), p.ui_font.clone(), p.mono_font.clone()));
    let (light, dark, scheme) = app.themes.catalog.with(|catalog| {
        if choice == FOLLOW_SYSTEM {
            let light = catalog.fallback(Mode::Light)?.clone();
            let dark = catalog.fallback(Mode::Dark)?.clone();
            Some((light, dark, ColorScheme::System))
        } else {
            let theme = catalog
                .get(&choice)
                .or_else(|| catalog.fallback(Mode::Dark))?
                .clone();
            let scheme = match theme.mode {
                Mode::Light => ColorScheme::Light,
                Mode::Dark => ColorScheme::Dark,
            };
            Some((theme.clone(), theme, scheme))
        }
    })?;
    let (sans, mono) = app
        .themes
        .fonts
        .with_value(|f| (f.family(&ui_font, false), f.family(&mono_font, true)));
    Some(Applied {
        light,
        dark,
        scheme,
        sans,
        mono,
    })
}

impl Applied {
    /// Returns zgui-ui's tokens for `theme` with the chosen fonts in place of the theme's.
    ///
    /// The fonts have to travel inside the theme: the provider declares the theme's tokens on
    /// `:root` in a sheet installed after Kirin's, so a family declared anywhere else would lose.
    fn tokens(&self, base: Theme, theme: &ThemeSource) -> Theme {
        base.with_css(&theme.root).with_css(&format!(
            "--zui-type-family-sans: {};\n--zui-type-family-mono: {};",
            self.sans, self.mono
        ))
    }
}

/// Builds the stylesheet of Kirin's own tokens and the theme's other rules.
///
/// Following the desktop, each theme sits behind the media query that the token provider uses, so
/// both follow the desktop together.
fn sheet(applied: &Applied) -> String {
    let fonts = format!(":root {{\n--kirin-font-mono: {};\n}}\n", applied.mono);
    let own = |theme: &ThemeSource| {
        format!(
            ":root {{\n{}}}\n{}",
            theme.kirin_declarations(),
            theme.rules
        )
    };
    match applied.scheme {
        ColorScheme::System => format!(
            "{fonts}@media (prefers-color-scheme: light) {{\n{}}}\n@media (prefers-color-scheme: dark) {{\n{}}}\n",
            own(&applied.light),
            own(&applied.dark)
        ),
        _ => format!("{fonts}{}", own(&applied.light)),
    }
}

/// Time the pointer rests on a control before its tooltip appears.
///
/// Without it, moving the pointer across a toolbar raises a tooltip at every button it passes.
/// Once one tooltip shows, moving to a neighbouring control shows the next one at once.
const TOOLTIP_DELAY: Duration = Duration::from_millis(500);

/// Wraps a window's content in the chosen theme. Every Kirin window starts with it.
#[component]
pub fn ThemeRoot(children: Children) -> impl IntoView {
    let app = App::get();
    install_stylesheet("kirin-base", BASE);
    let current = Memo::new(move |_| applied(app));
    let light = Signal::derive_local(move || {
        current.with(|a| {
            a.as_ref()
                .map_or_else(Theme::light, |a| a.tokens(Theme::light(), &a.light))
        })
    });
    let dark = Signal::derive_local(move || {
        current.with(|a| {
            a.as_ref()
                .map_or_else(Theme::dark, |a| a.tokens(Theme::dark(), &a.dark))
        })
    });
    let scheme = Signal::derive_local(move || {
        current.with(|a| a.as_ref().map_or(ColorScheme::System, |a| a.scheme))
    });
    let effect = RenderEffect::new(move |_| {
        if let Some(applied) = current.get() {
            install_stylesheet("kirin-theme", &sheet(&applied));
        }
    });
    on_cleanup_local(move || drop(effect));
    view! {
        ThemeProvider(light = light, dark = dark, scheme = scheme) {
            TooltipProvider(delay = TOOLTIP_DELAY) {
                {children.into_view_once()}
            }
        }
    }
}
