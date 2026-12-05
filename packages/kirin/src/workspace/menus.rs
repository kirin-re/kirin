//! Builds the menubar from the Kirin command menus in `kirin_app::commands::MENUS`.
//!
//! On Linux and Windows, the in-window menubar of GPUI Kit draws the menus. On macOS, they
//! go to the system menubar, which adds an application menu (About, Preferences, Services,
//! Hide, Quit) and a Window menu. macOS asks GPUI whether each item can run, and a window
//! listens only for the commands it can run (`command_actions::listen`), so the rest grey out.
//!
//! The system menubar belongs to the app, not to a window. The workspace of the active
//! window publishes its menus with [`publish`] whenever they change or it becomes active.

use crate::{command_actions, workspace::Workspace};
use gpui_kit::*;
use kirin_app::{
    commands::MENUS,
    keybindings::{Scope, takes_modifier},
};

/// If true, the system draws the menubar, which is the case on macOS.
pub const NATIVE: bool = cfg!(target_os = "macos");

/// Commands that macOS shows in the application menu instead of where `MENUS` puts them.
const APPLICATION_MENU: &[&str] = &["kirin.about", "kirin.preferences", "kirin.quit"];

actions!(menubar, [HideKirin, HideOthers, ShowAll, Minimize, Zoom]);

/// Registers the actions and keys for macOS menu items that are not Kirin commands.
pub fn init(cx: &mut App) {
    if !NATIVE {
        return;
    }
    cx.on_action(|_: &HideKirin, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| window.minimize_window());
        }
    });
    cx.on_action(|_: &Zoom, cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| window.zoom_window());
        }
    });
    cx.bind_keys([
        KeyBinding::new("cmd-h", HideKirin, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
    ]);
}

impl Workspace {
    /// Returns the menus in the form this platform shows them.
    pub(super) fn menus(&self, cx: &App) -> Vec<OwnedMenu> {
        let mut menus: Vec<OwnedMenu> = MENUS
            .iter()
            .map(|menu| {
                let ids: Vec<&'static str> = menu
                    .commands
                    .iter()
                    .copied()
                    .filter(|id| !NATIVE || !APPLICATION_MENU.contains(id))
                    .collect();
                self.command_menu(menu.title, &ids, cx)
            })
            .collect();
        if NATIVE {
            menus.insert(0, self.application_menu(cx));

            // macOS places the Window menu just before Help.
            let help = menus.len() - 1;
            menus.insert(help, window_menu());

            for menu in &mut menus {
                keyless(&mut menu.items, cx);
            }
        }
        for menu in &mut menus {
            tidy(&mut menu.items);
        }
        menus
    }

    fn application_menu(&self, cx: &App) -> OwnedMenu {
        let mut about = self.command_menu("Kirin", &["kirin.about"], cx).items;
        let preferences = self.command_menu("Kirin", &["kirin.preferences"], cx).items;
        let mut quit = self.command_menu("Kirin", &["kirin.quit"], cx).items;

        for item in &mut quit {
            if let OwnedMenuItem::Action { name, .. } = item {
                *name = "Quit Kirin".into();
            }
        }
        about.push(OwnedMenuItem::Separator);
        about.extend(preferences);
        about.extend([
            OwnedMenuItem::Separator,
            OwnedMenuItem::SystemMenu(OwnedOsMenu {
                name: "Services".into(),
                menu_type: SystemMenuType::Services,
            }),
            OwnedMenuItem::Separator,
            item("Hide Kirin", HideKirin),
            item("Hide Others", HideOthers),
            item("Show All", ShowAll),
            OwnedMenuItem::Separator,
        ]);
        about.extend(quit);
        OwnedMenu {
            name: "Kirin".into(),
            items: about,
            disabled: false,
        }
    }
}

fn window_menu() -> OwnedMenu {
    OwnedMenu {
        name: "Window".into(),
        items: vec![item("Minimize", Minimize), item("Zoom", Zoom)],
        disabled: false,
    }
}

fn item(name: &str, action: impl Action) -> OwnedMenuItem {
    OwnedMenuItem::Action {
        name: name.into(),
        action: Box::new(action),
        os_action: None,
        checked: false,
        disabled: false,
    }
}

/// Removes shortcuts that a text field could type from the native menu items.
///
/// macOS lets a menu take a key before the focused text field does, so such shortcuts
/// would make the keys untypeable.
fn keyless(items: &mut [OwnedMenuItem], cx: &App) {
    for item in items {
        match item {
            OwnedMenuItem::Action { action, .. } => {
                if let Some(id) = command_actions::id(&**action)
                    && !shows_key(id, cx)
                    && let Some(keyless) = command_actions::keyless(id)
                {
                    *action = keyless;
                }
            }
            OwnedMenuItem::Submenu(menu) => keyless(&mut menu.items, cx),
            _ => {}
        }
    }
}

/// Returns `true` if the key macOS would show for `id` cannot be typed into a text field.
///
/// macOS shows the first binding that applies outside program views, or otherwise the
/// first binding. Also returns `true` for a command without bindings.
fn shows_key(id: &str, cx: &App) -> bool {
    let bindings: Vec<_> = crate::keybindings::bindings(cx)
        .effective()
        .into_iter()
        .filter(|binding| binding.command == id)
        .collect();
    bindings
        .iter()
        .find(|binding| binding.scope != Scope::Program)
        .or(bindings.first())
        .is_none_or(|binding| takes_modifier(&binding.key))
}

/// Removes leading, trailing, and repeated separators from a menu and its submenus.
///
/// Separators become stray once commands that do not apply have been left out.
fn tidy(items: &mut Vec<OwnedMenuItem>) {
    let mut kept: Vec<OwnedMenuItem> = Vec::with_capacity(items.len());

    for mut item in items.drain(..) {
        if let OwnedMenuItem::Submenu(menu) = &mut item {
            tidy(&mut menu.items);
        }
        let separator = matches!(item, OwnedMenuItem::Separator);
        if separator
            && kept
                .last()
                .is_none_or(|last| matches!(last, OwnedMenuItem::Separator))
        {
            continue;
        }
        kept.push(item);
    }
    if matches!(kept.last(), Some(OwnedMenuItem::Separator)) {
        kept.pop();
    }
    *items = kept;
}

/// Summary of what a menubar shows, as `(label, disabled, checked)` for every item.
///
/// A change in the signature reloads the system menubar.
pub type Signature = Vec<(String, bool, bool)>;

/// Computes the signature of `menus`, including menu titles, submenus and separators.
pub fn signature(menus: &[OwnedMenu]) -> Signature {
    fn walk(items: &[OwnedMenuItem], out: &mut Signature) {
        for item in items {
            match item {
                OwnedMenuItem::Action {
                    name,
                    disabled,
                    checked,
                    ..
                } => out.push((name.clone(), *disabled, *checked)),
                OwnedMenuItem::Submenu(menu) => {
                    out.push((menu.name.to_string(), false, false));
                    walk(&menu.items, out);
                }
                OwnedMenuItem::Separator => out.push((String::new(), false, false)),
                OwnedMenuItem::SystemMenu(menu) => out.push((menu.name.to_string(), false, false)),
            }
        }
    }
    let mut out = Signature::new();

    for menu in menus {
        out.push((menu.name.to_string(), menu.disabled, false));
        walk(&menu.items, &mut out);
    }
    out
}

/// Menus shown by the system menubar and the window that published them.
#[derive(Default)]
struct Published {
    window: Option<WindowId>,
    signature: Signature,
}
impl Global for Published {}

/// Publishes `menus` to the macOS system menubar if `window` is active and they changed.
pub fn publish(menus: &[OwnedMenu], signature: &Signature, window: &Window, cx: &mut App) {
    if !NATIVE || !window.is_window_active() {
        return;
    }
    let id = window.window_handle().window_id();
    let published = cx.default_global::<Published>();
    if published.window == Some(id) && published.signature == *signature {
        return;
    }
    published.window = Some(id);
    published.signature = signature.clone();
    cx.set_menus(menus.iter().cloned().map(native));
}

fn native(menu: OwnedMenu) -> Menu {
    Menu {
        name: menu.name,
        disabled: menu.disabled,
        items: menu
            .items
            .into_iter()
            .map(|item| match item {
                OwnedMenuItem::Separator => MenuItem::Separator,
                OwnedMenuItem::Submenu(menu) => MenuItem::Submenu(native(menu)),
                OwnedMenuItem::SystemMenu(menu) => MenuItem::SystemMenu(OsMenu {
                    name: menu.name,
                    menu_type: menu.menu_type,
                }),
                OwnedMenuItem::Action {
                    name,
                    action,
                    os_action,
                    checked,
                    disabled,
                } => MenuItem::Action {
                    name: name.into(),
                    action,
                    os_action,
                    checked,
                    disabled,
                },
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[OwnedMenuItem]) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                OwnedMenuItem::Action { name, .. } => name.clone(),
                OwnedMenuItem::Separator => "-".into(),
                OwnedMenuItem::Submenu(menu) => format!(">{}", menu.name),
                OwnedMenuItem::SystemMenu(menu) => menu.name.to_string(),
            })
            .collect()
    }

    #[core::prelude::v1::test]
    fn tidy_leaves_no_stray_separators() {
        let mut items = vec![
            OwnedMenuItem::Separator,
            item("A", Zoom),
            OwnedMenuItem::Separator,
            OwnedMenuItem::Separator,
            OwnedMenuItem::Submenu(OwnedMenu {
                name: "S".into(),
                items: vec![item("B", Zoom), OwnedMenuItem::Separator],
                disabled: false,
            }),
            OwnedMenuItem::Separator,
        ];
        tidy(&mut items);
        assert_eq!(names(&items), ["A", "-", ">S"]);
        let OwnedMenuItem::Submenu(menu) = &items[2] else {
            unreachable!()
        };
        assert_eq!(names(&menu.items), ["B"]);
    }

    #[core::prelude::v1::test]
    fn application_menu_commands_are_in_the_menus() {
        let ids: Vec<&str> = MENUS.iter().flat_map(|menu| menu.ids()).collect();

        for id in APPLICATION_MENU {
            assert!(ids.contains(id), "{id}");
        }
    }
}
