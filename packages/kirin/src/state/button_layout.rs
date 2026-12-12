//! Window button layout.
//!
//! The desktop places window buttons on each side of a title bar, and Kirin follows that layout.
//!
//! On Linux, the layout is the `button-layout` setting of `org.gnome.desktop.wm.preferences`. Kirin
//! reads it through the desktop portal, which also works inside a sandbox. The portal maps the
//! setting of some desktops other than GNOME onto this key.

use zgui::prelude::*;

/// Button in a title bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TitleButton {
    Minimize,
    Maximize,
    Close,
}

/// Window buttons of a title bar, split between its start and its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ButtonLayout {
    /// Buttons at the start of the title bar in order.
    pub start: Vec<TitleButton>,
    /// Buttons at the end of the title bar in order.
    pub end: Vec<TitleButton>,
}

impl Default for ButtonLayout {
    // Used when the desktop reports no layout (e.g. without a portal or outside Linux). All
    // three buttons go at the end.
    fn default() -> Self {
        Self::parse(":minimize,maximize,close")
    }
}

impl ButtonLayout {
    /// Parses a layout such as `appmenu:minimize,maximize,close`.
    ///
    /// The colon separates the start from the end. Without a colon, every button is at the start.
    /// Entries other than the three buttons (e.g. `appmenu`, `icon`, and `spacer`) are
    /// skipped.
    pub fn parse(layout: &str) -> Self {
        let side = |part: &str| {
            part.split(',')
                .filter_map(|entry| match entry.trim() {
                    "minimize" => Some(TitleButton::Minimize),
                    "maximize" => Some(TitleButton::Maximize),
                    "close" => Some(TitleButton::Close),
                    _ => None,
                })
                .collect()
        };
        let (start, end) = layout.split_once(':').unwrap_or((layout, ""));
        Self {
            start: side(start),
            end: side(end),
        }
    }

    /// Reads the desktop layout on a worker thread and sets `layout` once it is known.
    ///
    /// Leaves `layout` unchanged when the desktop reports no layout.
    pub fn load(layout: RwSignal<Self, LocalStorage>) {
        spawn_local(async move {
            if let Some(found) = zgui::reactive::blocking(read).await {
                layout.set(found);
            }
        });
    }
}

#[cfg(target_os = "linux")]
fn read() -> Option<ButtonLayout> {
    use zbus::zvariant::Value;

    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    const PATH: &str = "/org/freedesktop/portal/desktop";
    const SETTINGS: &str = "org.freedesktop.portal.Settings";
    const SETTING: (&str, &str) = ("org.gnome.desktop.wm.preferences", "button-layout");

    // `Read` wraps the value in a variant twice, and `ReadOne` once.
    fn text(value: &Value<'_>) -> Option<String> {
        match value {
            Value::Str(text) => Some(text.as_str().to_owned()),
            Value::Value(inner) => text(inner),
            _ => None,
        }
    }

    let read = || -> zbus::Result<zbus::zvariant::OwnedValue> {
        let connection = zbus::blocking::Connection::session()?;
        let proxy = zbus::blocking::Proxy::new(&connection, PORTAL, PATH, SETTINGS)?;
        // Older portals have only `Read`.
        proxy
            .call("ReadOne", &SETTING)
            .or_else(|_| proxy.call("Read", &SETTING))
    };
    match read() {
        Ok(value) => text(&value).map(|layout| ButtonLayout::parse(&layout)),
        Err(error) => {
            log::debug!(target: "kirin::ui", "No title bar button layout from the desktop: {error}");
            None
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn read() -> Option<ButtonLayout> {
    None
}

#[cfg(test)]
mod tests {
    use super::{ButtonLayout, TitleButton::*};

    #[test]
    fn layouts_split_at_the_colon_and_skip_unknown_entries() {
        let gnome = ButtonLayout::parse("appmenu:close");
        assert_eq!((gnome.start, gnome.end), (vec![], vec![Close]));
        let mac = ButtonLayout::parse("close,minimize,maximize:");
        assert_eq!(
            (mac.start, mac.end),
            (vec![Close, Minimize, Maximize], vec![])
        );
        let spaced = ButtonLayout::parse("icon: minimize, spacer ,maximize,close");
        assert_eq!(spaced.end, vec![Minimize, Maximize, Close]);
        assert_eq!(ButtonLayout::parse("close").start, vec![Close]);
    }
}
