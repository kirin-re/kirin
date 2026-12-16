# Kirin interface

This document describes how the Kirin interface is built today: which shared parts exist, where each is used, and the conventions the existing screens follow. New interface work stays consistent by reusing these parts. Paths are relative to `packages/`.

## Layers

The interface is assembled from three layers. Each layer covers what the layer above it lacks.

1. **zgui-ui components** (`zgui_ui::prelude`) provide standard controls: `Button`, `Input`, `Select`, `Checkbox`, `Dialog`, `AlertDialog`, `DropdownMenu`, `ContextMenu`, `Menubar`, `Popover`, `Tooltip`, `Tabs`, `Toaster` and the settings layout. Code text uses `zgui-editor`.
2. **Shared parts** in `kirin/src/widgets` combine those components into the parts that several Kirin screens use. They hold no application state.
3. **Screens** live in the other modules of `kirin/src`: dock panels (`panels`), windows of their own (`windows`), forms and import flows (`forms`), and the main windows around them (`workspace`).

Each screen module registers its panel kinds, commands and windows in a `register()` function, which `main` calls at startup. Modules call each other directly. Code reaches shared state through `App::get()`, not an `App` parameter.

A read that a view tracks, such as `running(image)`, has an `_untracked` counterpart for listeners, tasks and event handlers, as zgui's own reads do (`get_untracked`). A name ending in `_now` acts at once, such as `zoom_now`, and is not a read.

## Shared parts

| Part | Provides | Used by |
| --- | --- | --- |
| `kirin/src/widgets/alerts` | Strips (`AlertStrip`) and toasts in four tones. | Workspace banners, panel notices, action outcomes. |
| `kirin/src/widgets/dialogs/form.rs` | Form popovers (`show_form`): a popover that opens a form at the item it edits. Panels name that item with `provide_anchor`. | Every form in `kirin/src/forms`. |
| `kirin/src/state/dialog_windows.rs` | Single-instance windows for tables and reference sheets (`app.dialogs.open`). | Preferences, About. |
| `kirin/src/widgets/dialogs/modal.rs` | Modal dialogs over a window (`show_modal`). | Confirmations, import wizards, Analysis options, recovery. |
| `kirin/src/widgets/icon.rs` | `Icon` and the bundled icons (`icons::*`). | Everything with an icon. |
| `kirin/src/widgets/panel_state.rs` | `Loading`, `EmptyState` and `Notice` states for a panel. | Every panel that waits for content or has none. |
| `kirin/src/widgets/window/` | The frame of every Kirin window. Every window draws its own title bar. On macOS, `options` keeps the desktop frame, shadow and window buttons. Elsewhere it opens a window with no desktop decorations, and `WindowFrame` draws the rounded border and resize edges. `WindowFrame`'s child column takes `kirin-window__body`. `WindowBar` is the title bar of a window without a menubar. `WindowControls` shows the window buttons on the side the desktop's `button-layout` puts them, or on macOS the room the desktop buttons take. | Every window. The main title bar and the corners of a detached dock use `WindowControls` directly. |
| `kirin/src/widgets/filter.rs` | The compact search field (`Filter`), an input group with a search icon. | Inventory, Strings, References, the Keyboard shortcuts page of Preferences and the import pickers. |
| `kirin/src/widgets/warnings.rs` | A warning-colored button with a popover that lists notes or warnings and copies them (`WarningsButton`). | The program view's analysis notes and the decompiler's warnings. |
| `kirin/src/widgets/search_popover.rs` | A search field over a list of rows in a popover. | The status bar file picker. |
| `kirin/src/widgets/settings.rs` | `SettingsCard`: a titled settings group drawn as a bordered card. | Preferences pages, Analysis options. |
| `kirin/src/widgets/location_menu.rs` | The context menu for an address or symbol. | Inventory, Context, Strings and References rows. |
| `kirin/src/widgets/master_list.rs` | The list of items beside the selected item (`MasterList`): a header with a summary and the panel's actions, a virtual list, and a context menu per row. Clicking or right-clicking a row selects it. | The Types panel and the region editor. |
| `kirin/src/widgets/sidebar_row.rs` | The layout of a sidebar list row: icon, kind, name, value. | The Inventory and the Types panel list. |
| `kirin/src/widgets/source_menu.rs` | Follow and Unfollow program view. | The Inventory, Context and Decompiler toolbars. |
| `kirin/src/widgets/type_input` | Completion of type names in a text field (`TypeInput`). | Every field that takes a type. |
| `kirin/src/panels/program/graph/assembly.css` | Theme colors for assembly tokens. | The linear listing, the graph and hover cards. |
| `kirin/src/widgets/region_editor` | The memory region list, overview and editing pages. | The Memory regions panel and the raw-import wizard. |
| `kirin/src/widgets/controls` | A segmented choice, a toolbar icon button with a tooltip (`ToolButton`), a tooltip wrapper, an error line (`ErrorLine`) and the shared dialog layouts. | Panel toolbars, forms, Preferences, import dialogs and the region editor. |
| `kirin/src/widgets/table.rs` | A virtualized, sortable table, with its toolbar (`kirin-table__toolbar`) and footer classes. | Strings and References. |
| `kirin/src/desktop.rs` | Opening files and folders with the desktop and revealing them in the file manager. | Show logs, recovery, Preferences, the welcome screen. |

## Where things appear

- **Dock panels** hold content that the user keeps open while working: the program view, the decompiler, and the panels bound to a program view: Inventory, Context, References, Strings, Follow target, Memory regions, and Types. A panel's state is its model in `app.panels`. Its view keeps nothing, because the dock mounts a new view whenever the panel moves. The `placement` of a panel kind decides where `workspace::shell::show_or_open` opens a new panel of that kind: in the dock, or in a new detached window, as References, Strings, Follow target, Memory regions, and Types do.
- **Bound panels** follow a program view through `panels::bound::Bound`. Some show the selection of the view (Context, References) and others its program (Inventory, Strings, Types). Every bound panel has the same link toggle (`BoundToggle`) and Follow items in its ⋯ menu. A linked panel follows the active view, and an unlinked one keeps its selection and program revision. A panel that edits one image at a time, such as Memory regions or Types, keeps its model in an `ImageModel`, which builds the model again only when the image changes.
- **A kind of bound panel** has its own module under `panels` and describes itself with a `bound::Kind`: its title, its placement, and closures that create its model, build its view, and save and restore its state. `bound::register` adds the binding, the frame with the empty states, the Follow menu items, and the saved binding. `bound::reveal` and `bound::show_for` open the panel of a kind in a window, and `bound::add` adds another one. A new bound panel needs only its module and a `Kind`.
- **Windows** hold Preferences (which includes the keyboard shortcut editor) and About, which belong to the application.
- **Form popovers** hold a form that edits a single thing, such as a name, a comment, a type or a function. The popover opens below the item it edits: the cursor row of the listing or the graph, the caret line of the decompiler, or the right-clicked row of a menu. A panel without an item to point at opens it near its top. Escape and a press outside close it, except while it saves, and focus then returns where it was. A form saves through a `Submission` (`forms/frame/submission.rs`) with its `CancelButton` and `SaveButton`, and edits knowledge through `project::knowledge::edit`.
- **Modal dialogs** are used when the workspace cannot continue without an answer, such as confirmations, the import wizards, the analysis options and the recovery of unsaved work.
- **Popovers** hold short searchable lists.

A form labels each field beside it, with a muted hint below. Errors appear as a compact error strip under the fields. The footer holds Cancel and the primary action at the end, and an optional secondary action, such as "New structure", at the start.

## Feedback

All alerts share four tones with fixed icons and colors: Progress (spinner), Info, Warning and Error.

- **Strips** sit above content and persist until the condition ends or the user dismisses them. Workspace banners (`kirin/src/workspace/chrome/banners.rs`) use the regular density. Notices inside a panel use the compact density.
- **Toasts** report the outcome of a user action, including why a command could not run. They go to the window the action concerns and hide themselves.
- **The status bar** (`kirin/src/workspace/chrome/status.rs`, `kirin/src/workspace/chrome/activity.rs`) shows ambient state: the program, its architecture, the current address, background analysis and running tasks. Its segments size to their content and appear only while occupied. Errors do not appear there.
- **Panel states** replace the content of a panel while it loads or has nothing to show.

## Commands, keys and menus

- **Commands** are defined once in `kirin_app::commands`, as statics such as `commands::SAVE` with their titles, menus and `Requirement`s. Code names a command through its static, never by an ID string. Each screen module registers the handler it implements with `app.commands.register` or `register_with_state`; the state closure covers only conditions that the requirements cannot state. `kirin/src/workspace/availability.rs` checks requirements and handler state, and menus, the command palette, keys and toolbar buttons all run commands through `kirin/src/workspace/dispatch.rs`.
- **Shortcuts** are defined once in `kirin_app::keybindings::DEFAULTS`. Menus, tooltips, the palette and the shortcuts editor read the effective table (`app.keymap`), which includes user overrides. Never write a shortcut string by hand.
- **Menus** list only the items that apply where the menu opens. An item that applies but cannot run now is disabled and states its reason. Delete items use the `destructive` style of zgui-ui. A menu holds at most 20 entries, separators included.
- **The listing context menu** (`kirin/src/panels/program/menu.rs`) groups its items with separators: navigation, copying, naming and comments, classification, then a Function submenu.

## Wording

- Labels use sentence case: "Import binary…", "Edit function…".
- A label ends with "…" when the command opens a form or asks for more input before it acts.
- One action has one name everywhere. Setting a type is "Change type…" in the listing, the decompiler and the Inventory. A function's name, signature and extent are all edited with "Edit function…".
- Paired toggles name the action that a click performs: "Follow program view" and "Unfollow program view".
- A disabled item or a refused action states the reason in plain words.
- Text that mentions a shortcut shows the current binding from the keymap. Users can rebind keys, so text never names a key directly.
- English text uses American spelling, no contractions (except the "Don't save" button), and the Oxford comma. Quotes around user input are curly (“name”), and ranges use an en dash (`0x1000–0x2000`). An error or toast of one sentence has no final period. Text of two or more sentences ends each one with a period.

## Translation

All text that the user reads goes through Fluent catalogs. `kirin-app/src/i18n` describes the mechanism.

- `kirin` keeps its messages in `kirin/locales/<locale>/*.ftl` and `kirin-app` in `kirin-app/locales/<locale>/*.ftl`. Each crate looks them up with `tr!("id", name = value)`. Shared words, such as button labels and column headers, are in `kirin/locales/en-US/common.ftl`. The desktop catalog also contains the messages of `kirin-app`, so desktop code uses a `kirin-app` message (or `commands::X.label()` for a command's own text) instead of a copy of it. The catalog test reports an ID that both crates define.
- `main` selects the language once, before anything looks up a message. Tests never select one, so they see English.
- Each sentence or label is one message. Code never builds a sentence from pieces, adds an "s" for a plural, or changes the case of translated text. Plurals use Fluent selectors, and every varying value is a variable.
- `kirin-core`, `kirin-analysis`, and `kirin-project` return typed errors and notes, and `kirin-app` formats them. Text that the engine reports, and errors that indicate a bug in Kirin, stay English inside a translated sentence.
- Log text, technical tokens (addresses, mnemonics, C types, format names), and the text that a listing copies are not translated.
- The language is chosen at startup from Preferences, the system, or `KIRIN_LANGUAGE`. `KIRIN_LANGUAGE=en-XA` shows a pseudo-translation, which makes untranslated text and layouts too narrow for longer text easy to spot.
- Adding a locale means adding a folder of `.ftl` files to both crates, with `language-name` in the `kirin` one. The desktop also needs translated `GenericName`, `Comment`, and `Keywords` entries (e.g. `Comment[de]=`) in `packaging/linux/sh.tropical.kirin.desktop`, and translated `summary` and `description` elements (`xml:lang`) in the metainfo file.
- The test `i18n::tests::catalog_has_no_problems` in each crate checks that every `tr!` ID exists, that every message is used, and that translations use only the variables of the English message.

## Visual style

- **Styles** are CSS. Each module embeds its sheets with `include_str!` or `style!`, beside its code, and interaction states use pseudo-classes. Kirin's base sheet is `kirin/src/theme/base.css`.
- **Shared classes** in the base sheet cover what many screens need. Use them instead of a new rule:
  - `kirin-list-row` gives a list or table row its hover, selection (`data-selected`) and focus ring.
  - `kirin-hint` is muted secondary text, `kirin-muted` mutes a color, and `kirin-mono` sets the code font.
  - `kirin-spacer` fills a row, pushing what follows to the end, and `kirin-actions` lays out a row of buttons.
  - `kirin-toolbar` is the bar of controls at the top of a panel, as in the program view, the graph and the decompiler.
  - `kirin-item-list` puts hairlines between the items of an `ItemGroup`, and `kirin-item-text` keeps the lines of an `ItemContent` to one line each.
  - `kirin-view-switch` makes a `TabsList` that switches a view compact, as in the program view and the Types panel.
  - `kirin-syntax-*` colors code tokens from the theme.
- **Settings** are `SettingsItem` rows inside a `SettingsCard`, both in Preferences and in dialogs such as Analysis options. Do not use zgui-ui's `SettingsGroup` directly. The card replaces its divided rows.
- **A component of zgui-ui comes first.** Before writing markup and CSS for a control, check `zgui_ui::prelude` (for example `Field`, `Separator`, `Kbd`, `Empty`, `Item`, `InputGroup` and the popover header parts). Override its look only where Kirin's density needs it, and double the class when the component's own sheet installs later.
- **Colors** come from theme tokens only: `--zui-*` for zgui-ui's roles and `--kirin-*` for Kirin's own (syntax, listing, graph, minimap). Screens never write literal colors. Colored text uses a class whose rule reads a token, so a theme switch recolors it without a rebuild.
- **Type** uses the theme's size and weight tokens (`--zui-type-size-*`, `--zui-type-weight-*`), 12 to 13 px for content. Addresses, bytes, assembly and code use the code font (`kirin-mono`).
- **Spacing** uses zgui-ui's spacing tokens (`--zui-space-*`). Rows and bars are about 26 to 30 px tall.
- **Control sizes** come from Kirin's control scale in `theme/base.css`, which overrides zgui-ui's heights. Controls are 28 px at the default size and 24 px at `Sm` and `Xs`. Use `Sm` or `Xs` in toolbars, rows and settings, and the default for a dialog's main actions. Do not set a control's height in a stylesheet.
- **Icons** are Lucide SVG files in `kirin/icons`, which `kirin/build.rs` turns into `icons::*` constants. Add a file there for a new icon. Sidebar rows carry an icon colored by kind: function, data, string or label.
- **Selection** uses the same color in the listing, the decompiler and the sidebars. The program view and the decompiler share one address selection.
- **Themes** are stylesheets in `kirin/themes`, embedded by `kirin/build.rs`, plus any in the user's themes folder. Their `:root` rules set the tokens and `color-scheme`, and `theme/source.rs` describes the format. `ThemeRoot` applies the chosen theme and fonts to every window.

## Sizing and scrolling

- The main window has a minimum size of 400 × 320, and its content must stay usable at that size. The menu bar collapses into a single button when the title bar is too narrow.
- Long lists are virtualized: the listing, the Inventory, Strings and References.
- Listing rows have a height in whole device pixels, and sizes inside them scale with the listing zoom.

## Checking a change

Run the interface headless under a script and look at the screenshots. `BINARY` is any executable to open. `agents/README.md` describes the tool and the script commands.

```sh
agents/tools/ui --fresh SCRIPT -- BINARY
```

Check the minimum window size, a light theme and a dark theme, and keyboard access to anything new.
