//! Registers the bundled code font, lists the installed font families for the font pickers, and
//! finds the fonts the desktop uses.

use std::process::Command;
use std::sync::Arc;

use fontique::{Collection, CollectionOptions, GenericFamily};
use kirin_app::preferences::FontChoice;

/// The bundled code face: JetBrains Mono 2.304, embedded unmodified (see `fonts/README.md`).
pub const MONO_FAMILY: &str = "JetBrains Mono";

const FACES: [&[u8]; 8] = [
    include_bytes!("../../fonts/jetbrains-mono/JetBrainsMono-Regular.ttf"),
    include_bytes!("../../fonts/jetbrains-mono/JetBrainsMono-Italic.ttf"),
    include_bytes!("../../fonts/jetbrains-mono/JetBrainsMono-Medium.ttf"),
    include_bytes!("../../fonts/jetbrains-mono/JetBrainsMono-MediumItalic.ttf"),
    include_bytes!("../../fonts/jetbrains-mono/JetBrainsMono-SemiBold.ttf"),
    include_bytes!("../../fonts/jetbrains-mono/JetBrainsMono-SemiBoldItalic.ttf"),
    include_bytes!("../../fonts/jetbrains-mono/JetBrainsMono-Bold.ttf"),
    include_bytes!("../../fonts/jetbrains-mono/JetBrainsMono-BoldItalic.ttf"),
];

/// The font families installed on this machine and the two the desktop uses, read once at startup.
#[derive(Clone, Debug, Default)]
pub struct Fonts {
    pub families: Vec<String>,
    /// The desktop's interface font, which "System default" means for the interface.
    pub sans: String,
    /// The desktop's monospace font, which "System default" means for code.
    pub mono: String,
}

impl Fonts {
    /// Registers the bundled faces with the application's collection.
    pub fn register(fonts: &zgui::app::Fonts) {
        for data in FACES {
            let data: zgui::text::FontData = Arc::new(data);
            if let Err(error) = fonts.register(data, Some(MONO_FAMILY)) {
                log::warn!(target: "kirin::ui", "Bundled font not registered: {error}");
            }
        }
    }

    /// Lists the installed families and asks the desktop which fonts it uses.
    ///
    /// The families come from fontique, which zgui draws text with, so every family listed is one
    /// zgui can find. Restart after installing a font or changing the desktop's fonts.
    pub fn installed() -> Self {
        let mut collection = Collection::new(CollectionOptions {
            shared: false,
            system_fonts: true,
        });
        // A family is listed under every name its fonts give it, such as "Montserrat Light" beside
        // "Montserrat", so each name is replaced by the name of its family.
        let names: Vec<String> = collection.family_names().map(str::to_owned).collect();
        let mut families: Vec<String> = names
            .iter()
            .filter_map(|name| {
                let id = collection.family_id(name)?;
                collection.family_name(id).map(str::to_owned)
            })
            // macOS names its hidden system families with a leading dot and keeps them out of
            // font menus.
            .filter(|name| !name.starts_with('.'))
            .collect();
        families.sort_unstable();
        families.dedup();
        // fontconfig's `system-ui` does not follow the desktop (see `desktop_fonts`), so Linux
        // falls back to its sans-serif. Elsewhere sans-serif is Helvetica or Arial, and the
        // interface font is the system one.
        let interface = if cfg!(target_os = "linux") {
            GenericFamily::SansSerif
        } else {
            GenericFamily::SystemUi
        };
        let (sans, mono) = desktop_fonts();
        // A desktop setting that names a font that is not installed would render as some other
        // font, so the platform's choice for the generic family is used instead.
        let mut pick = |named: Option<String>, generic: GenericFamily, css: &str| {
            named
                .filter(|name| families.contains(name))
                .or_else(|| {
                    let id = collection.generic_families(generic).next()?;
                    collection.family_name(id).map(str::to_owned)
                })
                .unwrap_or_else(|| css.to_owned())
        };
        let sans = pick(sans, interface, "sans-serif");
        let mono = pick(mono, GenericFamily::Monospace, "monospace");
        Self {
            families,
            sans,
            mono,
        }
    }

    /// Returns the CSS `font-family` value for `choice`.
    ///
    /// A family that is not installed falls back to the default, and stays chosen until it is
    /// installed again. The interface has no bundled face, so its bundled choice is the system's.
    pub fn family(&self, choice: &FontChoice, mono: bool) -> String {
        let system = if mono {
            format!("{}, monospace", quoted(&self.mono))
        } else {
            format!("{}, system-ui, sans-serif", quoted(&self.sans))
        };
        let default = if mono {
            format!("{}, monospace", quoted(MONO_FAMILY))
        } else {
            system.clone()
        };
        match choice {
            FontChoice::Bundled => default,
            FontChoice::System => system,
            FontChoice::Family(name) if self.families.contains(name) => {
                format!("{}, {default}", quoted(name))
            }
            FontChoice::Family(_) => default,
        }
    }
}

fn quoted(family: &str) -> String {
    format!("\"{}\"", family.replace(['"', '\\'], ""))
}

/// Runs a command and returns what it printed, or nothing when it failed or printed nothing.
fn run(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !text.is_empty()).then_some(text)
}

/// Asks the desktop for its interface and monospace fonts.
///
/// fontconfig's `system-ui` is not the desktop's font: on Fedora it prefers Cantarell while GNOME
/// uses Adwaita Sans. KDE keeps its fonts in `kdeglobals`, and GNOME and the desktops built on GTK
/// keep them in GSettings. Elsewhere, and where neither answers, the result is empty.
fn desktop_fonts() -> (Option<String>, Option<String>) {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if desktop.split(':').any(|name| name == "KDE") {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::home_dir().map(|home| home.join(".config")));
        let text = config
            .and_then(|dir| std::fs::read_to_string(dir.join("kdeglobals")).ok())
            .unwrap_or_default();
        return (kde_font(&text, "font"), kde_font(&text, "fixed"));
    }
    if cfg!(target_os = "linux") {
        let setting = |key: &str| {
            run("gsettings", &["get", "org.gnome.desktop.interface", key])
                .and_then(|value| pango_family(&value))
        };
        return (setting("font-name"), setting("monospace-font-name"));
    }
    (None, None)
}

/// Returns the family of a KDE font entry such as `font=Noto Sans,10,-1,5,400,0,0,0,0,0`, read from
/// the `[General]` group of `kdeglobals`.
fn kde_font(text: &str, key: &str) -> Option<String> {
    let mut general = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            general = line == "[General]";
        } else if general
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            let family = value.split(',').next()?.trim();
            return (!family.is_empty()).then(|| family.to_owned());
        }
    }
    None
}

/// Returns the family of a Pango font description that GSettings prints, such as
/// `'Adwaita Sans 11'`.
///
/// The description ends in its size, which is dropped. A family name that ends in a number is
/// written with a comma before the size, which is dropped too.
fn pango_family(value: &str) -> Option<String> {
    let text = value.trim().trim_matches('\'');
    let text = match text.rsplit_once(' ') {
        Some((family, size)) if size.parse::<f32>().is_ok() => family,
        _ => text,
    };
    let family = text.trim_end_matches(',').trim();
    (!family.is_empty()).then(|| family.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_desktop_font_settings() {
        assert_eq!(
            pango_family("'Adwaita Sans 11'").as_deref(),
            Some("Adwaita Sans")
        );
        assert_eq!(
            pango_family("'Source Code Pro, 10.5'").as_deref(),
            Some("Source Code Pro")
        );
        assert_eq!(pango_family("''"), None);
        let kdeglobals =
            "[KDE]\nfont=Wrong,1\n[General]\nfixed=Hack,10,-1,5,50\nfont=Noto Sans,10\n";
        assert_eq!(kde_font(kdeglobals, "font").as_deref(), Some("Noto Sans"));
        assert_eq!(kde_font(kdeglobals, "fixed").as_deref(), Some("Hack"));
        assert_eq!(kde_font("", "font"), None);
    }

    #[test]
    fn system_default_names_the_desktop_font() {
        let fonts = Fonts {
            families: vec!["Inter".into()],
            sans: "Adwaita Sans".into(),
            mono: "Adwaita Mono".into(),
        };
        assert_eq!(
            fonts.family(&FontChoice::System, false),
            "\"Adwaita Sans\", system-ui, sans-serif"
        );
        assert_eq!(
            fonts.family(&FontChoice::Bundled, true),
            "\"JetBrains Mono\", monospace"
        );
        assert_eq!(
            fonts.family(&FontChoice::Family("Inter".into()), false),
            "\"Inter\", \"Adwaita Sans\", system-ui, sans-serif"
        );
        assert_eq!(
            fonts.family(&FontChoice::Family("Gone".into()), true),
            "\"JetBrains Mono\", monospace"
        );
    }
}
