# 0008: Menus

**Status:** Draft. Not built. Extension commands appear only in the command palette.

## Summary

An extension places its commands in menus by naming a *menu place* in its manifest. A place is a named spot that Kirin defines, such as the Extensions menu or the context menu of an address. To make this possible, Kirin's menus are built from places that any code can contribute to. The menu bar and the context menus stop being hand-written lists. Kirin's own items become contributions of the same kind.

## Kirin today

- **The menu bar** is built from `kirin_app::commands::MENUS`, a static table of `Menu`s whose entries are `&'static Command`s, separators, and submenus. `workspace/menus.rs` renders it in the window, and `workspace/native_menu.rs` builds the macOS application menu from the same table. Nothing can be added to it at run time.
- **Context menus** are written by hand in each panel. `panels/program/menu.rs` (`ListingMenu`) builds the listing's menu from a mix of registered commands (`CommandItem` with a command ID) and inline closures, such as following a target or copying an address. The conditions for each item are written next to it. The decompiler (`panels/decompiler/view/code.rs`), the graph, and the rows of the Inventory, Context, and References sidebars (`widgets/location_menu.rs`) each have their own lists.

An extension command could only be added to these menus by editing each panel, which is exactly the kind of special case this RFC aims to avoid.

## Design

### Menu places

A menu place is a named spot in a menu. Kirin defines the places, and each place states the *subject* that its items act on:

| Place | Where | Subject |
| --- | --- | --- |
| `extensions` | The Extensions menu in the menu bar, between Analysis and Help. | The cursor of the active program view, or `none` when no program is open (for commands with `applies-to: always`). |
| `address` | Context menu of an address in the listing, the graph, and the address rows of the sidebars. | The right-clicked address. |
| `function` | Context menu of a function: its header in the listing, its name in the decompiler, and its row in the Inventory. | The function's entry address. |
| `selection` | Context menu of a selected range in the listing. | The selected byte ranges. |
| `decompiler` | Context menu of a token in the decompiler. | The right-clicked `decompiler-token` (function, global, local, parameter, field, or type, with its optional address). |

Each place ends with a group for extension items, after Kirin's own items and a separator. Within the group, items are sorted by extension name and then kept in manifest order.

### In the manifest

```wit
record menu-item {
    /// ID of a command of this extension.
    command: string,
    /// Place where the item appears.
    place: menu-place,
}

enum menu-place {
    extensions,
    address,
    function,
    selection,
    decompiler,
}
```

The manifest gains `menu-items: list<menu-item>`. A command may appear in several places. A command that is in no place is still in the palette. If an extension contributes more than four items to one place, Kirin shows them in a submenu named after the extension so that one extension cannot crowd out the others.

### The subject reaches the command

A command run from a context menu acts on the subject, not on the cursor. The `invocation` (0006) carries the typed `subject` and the `context-menu` source. Kirin's built-in commands need the same thing. Today the listing passes the right-clicked address through closures, and the command registry's `Invocation` contains only the window. The registry's `Invocation` therefore gains the subject (0002), and built-in commands read it from there.

### Kirin's menus as contributions

The static `MENUS` table and the hand-written context menus become one model:

1. `kirin_app` defines the places and Kirin's own entries for each place: commands, separators, and submenus. Entries are owned data, not `&'static` references, so entries can be added at run time.
2. A `Menus` registry in `kirin` merges Kirin's entries with the contributions of extensions, and is reactive so that enabling an extension updates the menus.
3. The menu bar, the macOS menu, and every context menu render a place from the registry. A panel's context menu no longer lists its items. It names the place and the subject.
4. Each entry's state comes from its command: whether it applies to the subject, whether it is enabled, and the reason if it is not. Conditions now written inline in `ListingMenu` move into the commands' state functions.

Inline actions in today's context menus, such as Follow target and Copy address, become registered commands. That gives them shortcuts, palette entries, and a place in the shortcut editor, which they lack today.

This is the largest change to Kirin in this RFC. It can be done one menu at a time: first the menu bar with the Extensions menu, then the listing's context menu, then the others.

## Open questions

1. Should extensions be able to add items to Kirin's existing menus, such as Edit or Analysis, or only to the Extensions menu and the context menus? Allowing it would put extension items next to related built-in items, at the cost of crowded menus.
2. Should the user be able to hide an extension's menu items without disabling the extension?
3. Toolbar buttons are another kind of place. They need icons, which extensions cannot provide yet.
