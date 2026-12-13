//! Reactive registry of menu contributions by [`MenuPlace`] (RFC 0008).
//!
//! Extensions declare `menu-items` in their manifest naming a command ID and a [`MenuPlace`].
//! Kirin's menu bar (the Extensions menu) and context menus read their place from [`Menus`] so
//! enabling, disabling, or reloading an extension updates every menu without restarting Kirin.

use std::collections::BTreeMap;

use kirin_app::extensions::MenuPlace;
use zgui::prelude::*;

use crate::state::owner::Owner;

/// Maximum number of items one extension may place directly in a menu place before Kirin groups
/// them into a submenu named after the extension (RFC 0008).
pub const SUBMENU_THRESHOLD: usize = 4;

/// One command placed into a [`MenuPlace`] by an [`Owner`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuContribution {
    pub owner: Owner,
    /// Display name of the extension (used for sorting and submenu grouping).
    pub extension_name: String,
    /// Full registered command ID (e.g. `extension.example.callers.summary`).
    pub command_id: String,
    /// Label shown in the menu (the command's own label, without the extension prefix when inside
    /// a submenu).
    pub label: String,
    pub place: MenuPlace,
}

/// Resolved entry for one [`MenuPlace`], ready to render.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaceEntry {
    Command {
        command_id: String,
        label: String,
    },
    Submenu {
        title: String,
        items: Vec<(String, String)>,
    },
}

/// Reactive registry of menu contributions shared through [`App`](crate::state::App).
#[derive(Copy, Clone)]
pub struct Menus {
    contributions: RwSignal<Vec<MenuContribution>, LocalStorage>,
}

impl Menus {
    pub fn new() -> Self {
        Self {
            contributions: RwSignal::new_local(Vec::new()),
        }
    }

    /// Registers multiple menu contributions in one reactive update.
    pub fn extend(self, items: impl IntoIterator<Item = MenuContribution>) {
        self.contributions.update(|list| list.extend(items));
    }

    /// Removes every contribution belonging to `owner`. Returns the number removed.
    pub fn remove_owner(self, owner: &Owner) -> usize {
        let mut removed = 0;
        self.contributions.update(|list| {
            let before = list.len();
            list.retain(|item| &item.owner != owner);
            removed = before - list.len();
        });
        removed
    }

    /// Returns the resolved entries for `place`, ordered by extension name and manifest order.
    ///
    /// If one extension contributes more than [`SUBMENU_THRESHOLD`] items to `place`, its items
    /// are grouped into a [`PlaceEntry::Submenu`] titled with the extension's name.
    ///
    /// Reading this inside a reactive scope subscribes to changes.
    pub fn for_place(self, place: MenuPlace) -> Vec<PlaceEntry> {
        self.contributions.with(|list| resolve_place(list, place))
    }
}

impl Default for Menus {
    fn default() -> Self {
        Self::new()
    }
}

fn resolve_place(list: &[MenuContribution], place: MenuPlace) -> Vec<PlaceEntry> {
    // Group by (extension_name, owner) so extensions sort alphabetically by display name while
    // keeping each extension's items in manifest declaration order.
    let mut by_extension: BTreeMap<(&str, &Owner), Vec<&MenuContribution>> = BTreeMap::new();
    for item in list.iter().filter(|item| item.place == place) {
        by_extension
            .entry((item.extension_name.as_str(), &item.owner))
            .or_default()
            .push(item);
    }

    let mut out = Vec::new();
    for ((extension_name, _), items) in by_extension {
        if items.len() > SUBMENU_THRESHOLD {
            out.push(PlaceEntry::Submenu {
                title: extension_name.to_owned(),
                items: items
                    .into_iter()
                    .map(|item| (item.command_id.clone(), item.label.clone()))
                    .collect(),
            });
        } else {
            for item in items {
                out.push(PlaceEntry::Command {
                    command_id: item.command_id.clone(),
                    label: item.label.clone(),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrib(ext: &str, name: &str, cmd: &str, place: MenuPlace) -> MenuContribution {
        MenuContribution {
            owner: Owner::Extension(ext.into()),
            extension_name: name.into(),
            command_id: format!("extension.{ext}.{cmd}"),
            label: cmd.into(),
            place,
        }
    }

    #[test]
    fn sorts_by_extension_name_and_groups_more_than_four_items() {
        let items = vec![
            contrib("z.ext", "Zeta", "one", MenuPlace::Address),
            contrib("a.ext", "Alpha", "c1", MenuPlace::Address),
            contrib("a.ext", "Alpha", "c2", MenuPlace::Address),
            contrib("a.ext", "Alpha", "c3", MenuPlace::Address),
            contrib("a.ext", "Alpha", "c4", MenuPlace::Address),
            contrib("a.ext", "Alpha", "c5", MenuPlace::Address),
            contrib("z.ext", "Zeta", "two", MenuPlace::Address),
            contrib("z.ext", "Zeta", "other", MenuPlace::Extensions),
        ];
        let resolved = resolve_place(&items, MenuPlace::Address);
        assert_eq!(resolved.len(), 3);
        assert!(matches!(
            &resolved[0],
            PlaceEntry::Submenu { title, items } if title == "Alpha" && items.len() == 5
        ));
        assert_eq!(
            resolved[1],
            PlaceEntry::Command {
                command_id: "extension.z.ext.one".into(),
                label: "one".into(),
            }
        );
        assert_eq!(
            resolved[2],
            PlaceEntry::Command {
                command_id: "extension.z.ext.two".into(),
                label: "two".into(),
            }
        );
    }
}
