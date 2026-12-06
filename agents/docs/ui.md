# Kirin interface

This document describes how the Kirin interface is built today: which shared parts exist, where each is used, and the conventions the existing screens follow. New interface work stays consistent by reusing these parts. Paths are relative to `packages/kirin/src`.

## Layers

The interface is assembled from three layers. Each layer covers what the layer above it lacks.

1. **GPUI Kit components** (`gpui_kit::component`) provide standard controls: `Button`, `Input`, `PopupMenu`, `Popover`, `Tooltip`, `Command`, `Empty`, `Spinner`, `Notification`, `TitleBar`, the dock, and settings fields.
2. **Shared widgets** (`widgets/`) combine GPUI Kit components into the parts that several Kirin screens use.
3. **Screens** are the dock panels (`panels/`), separate windows (`windows/`), and dialog forms (`forms/`).

## Shared widgets

| Widget | Provides | Used by |
| --- | --- | --- |
| `alerts` | Banners (`strip`) and toasts (`toast`) in four tones. | Workspace banners, panel notices, action outcomes. |
| `panel_state` | `loading`, `empty` and `notice` states for a panel. | Every panel that waits for content or has none. |
| `dialog_window` | A small window with a title bar, a close button, Escape to close and an optional footer. | The Keyboard shortcuts window. |
| `form_popover` | A popover that opens a form at the item it edits, with the `field` and `buttons` layouts for forms. | Every form in `forms/`, and the Rename and comment forms. |
| `search_popover` | A search field over a list of rows in a popover. | The tab search and the status bar file picker. |
| `location_menu` | The context menu for an address or symbol. | Inventory rows and Context entries. |
| `sidebar_row` | The layout of a sidebar list row: icon, name, detail. | The Inventory and the Types window. |
| `type_completion` | Completion of type names in a text field. | Every field that takes a type. |
| `assembly_style` | Theme colors for assembly tokens. | The linear listing, the graph and hover cards. |
| `pinch` | Touchpad pinch converted to zoom factors. | Every zoomable view. |
| `region_editor` | The memory region list, overview and editing pages. | The Memory regions window and the raw-import wizard. |

## Where things appear

- **Dock panels** hold content that the user keeps open while working: the program view, the decompiler, and the companion panels (Inventory, Context).
- **Windows** hold tables and tools that stay open beside the workspace. Types, Strings, References and Memory regions belong to one program. Preferences, Keyboard shortcuts and About belong to the application.
- **Form popovers** hold a form that edits a single thing, such as a name, a function or a signature. The popover opens below the item it edits: the cursor row of the listing, the caret line or right-clicked line of the decompiler, or the button that opened it. A panel without an item to point at opens it near its top. Moving focus out of the popover closes it.
- **Modal dialogs** are used when the workspace cannot continue without an answer, such as confirmations, the import wizards, the analysis options and the recovery of unsaved work.
- **Popovers** hold short searchable lists.

A form labels each field above it, with a muted hint below. Errors appear as a compact error strip under the fields. The footer holds Cancel and the primary action at the end, and an optional secondary action, such as "New structure", at the start.

## Feedback

All alerts share four tones with fixed icons and colors: Progress (spinner), Info, Warning and Error.

- **Strips** sit above content and persist until the condition ends or the user dismisses them. Workspace banners use the regular density. Notices inside a panel use the compact density.
- **Toasts** report the outcome of a user action, including why a command could not run. They hide themselves.
- **The status bar** (`workspace/status_segments.rs`, `workspace/status_activity.rs`) shows ambient state: the program, its architecture, the current address, background analysis and running tasks. Its segments size to their content and appear only while occupied. Errors do not appear there.
- **Panel states** replace the content of a panel while it loads or has nothing to show.

## Commands, keys and menus

- **Commands** are defined once in `kirin_app::commands`. Each has an action type in `command_actions.rs`. Menus, the command palette, keys and toolbar buttons all dispatch the same command.
- **Shortcuts** are defined once in `kirin_app::keybindings::DEFAULTS`. Menus, tooltips, the palette and the shortcuts window read the effective table, which includes user overrides.
- **Menus** list only the items that apply where the menu opens. An item that applies but cannot run now is disabled and states its reason. Destructive items use the `.danger()` style of GPUI Kit.
- **The listing context menu** (`panels/program/context_menu.rs`) groups its items with separators: navigation, copying, naming and comments, classification, then a Function submenu.

## Wording

- Labels use sentence case: "Import binary…", "Edit signature…".
- A label ends with "…" when the command opens a form or asks for more input before it acts.
- One action has one name everywhere. Setting a type is "Change type…" in the listing, the decompiler and the Inventory.
- Paired toggles name the action that a click performs: "Follow program view" and "Unfollow program view".
- A disabled item or a refused action states the reason in plain words.

## Visual style

- **Colors** come from the active theme (`cx.theme()`). Screens do not define their own colors. The roles in use are:
  - `foreground` for primary text and `muted_foreground` for secondary text.
  - `border` for dividers and `selection` for selected rows.
  - `info`, `warning`, `danger` and `success` for status.
  - `primary` for the accent.
- **Type** has two sizes: `text_sm` for content and `text_xs` for secondary detail. Addresses, bytes, assembly and code use the theme's monospace family.
- **Spacing** uses the 4-pixel spacing scale of GPUI Kit. Most rows use `gap_2` and `px_2`. Groups of controls use `gap_3`.
- **Icons** come from `IconName` in GPUI Kit. Icons that GPUI Kit lacks are registered in `assets.rs`. Sidebar rows carry an icon colored by kind: function, data, string or label.
- **Selection** uses the same color in the listing, the decompiler and the sidebars. The program view and the decompiler share one address selection.
- **Themes** are loaded by `themes.rs`. The bundled themes are in `packages/kirin/themes`, one JSON file per theme. `STARTERS` in `themes.rs` lists the files to bundle.

## Sizing and scrolling

- The main window has a minimum size of 400 × 320, and its content must stay usable at that size. The menu bar collapses into a single button when the title bar is too narrow.
- Long lists are virtualized: the listing, the Inventory, Strings and References.
- Listing rows have a height in whole device pixels, and sizes inside them scale with the listing zoom.

## Checking a change

Run the interface in a private session and look at it. `BINARY` is any executable to open. `agents/README.md` describes the tool.

```sh
agents/tools/ui start --size 1400x900 -- BINARY
agents/tools/ui shot
agents/tools/ui stop
```

Check the minimum window size, a light theme and a dark theme, and keyboard access to anything new.
