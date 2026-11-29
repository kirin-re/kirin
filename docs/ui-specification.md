# Kirin UI specification

Status: Draft for implementation planning  
Updated: 2026-11-26

## Product goals

Kirin is a native reverse-engineering workbench using Kuna for existing analysis and decompilation capabilities, and GPUI Kit for its interface. Its two governing goals are **base simplicity** and **extreme extensibility**.

A new user must be able to open a binary, explore assembly, follow a reference, annotate a finding, and resume work without configuring a workspace or learning a scripting API. An experienced user must be able to rearrange every working view, inspect multiple locations, automate operations, and add new workflows through extensions.

The default experience is an assembly-oriented program browser. Linear mode presents the global program listing; graph mode presents a function's control flow. Pseudocode is an optional companion or an independently docked view.

This specification defines required product behavior. It does not imply that every analysis operation is already exposed by Kuna. The adapter must report supported capabilities, and the UI must accurately represent unavailable operations.

## Project ownership and backend scope

Kirin owns a custom, versioned project format and uses Kuna as its sole analysis and decompilation backend. Ghidra project import, export, live project editing, database compatibility, and Ghidra Server integration are not product goals. Do not design a multi-backend abstraction or synchronization layer for those capabilities.

The Kuna adapter isolates engine integration from UI and extension contracts. Its purpose is to provide stable application operations and explicit capability reporting as Kuna evolves.

The project format must preserve:

- Input image identity, content hashes, and the information needed to locate or restore the original bytes.
- Memory mappings, address spaces, selected processor and ABI definitions, and analysis configuration.
- User-authored names, types, comments, bookmarks, and other supported assertions, with provenance and transactional history.
- Namespaced extension data and schema versions, including data belonging to disabled or unavailable extensions.
- Engine and processor-package versions needed to identify the context in which analysis was produced.

Keep durable user knowledge separate from replaceable analysis caches. Store workspace layouts and view state separately from semantic program data so resetting a layout or rebuilding analysis cannot discard annotations. Reopening with a different engine or processor package must detect incompatible cached results and preserve user knowledge while reporting any assertions that need reconciliation.

Version the project schema and provide explicit migrations. A newer unsupported format must produce a clear error without modifying the project. Choose the physical container and storage implementation in a separate persistence design; a custom format does not require writing a custom database engine.

SLEIGH-based processor packages remain in scope through Kuna. Reusing processor specifications does not imply compatibility with Ghidra projects, Java extensions, or its server. A new package must declare and validate its supported decoding, analysis, and decompilation capabilities.

## Design priorities

1. **Make the first useful action obvious.** Use ordinary menus, visible controls, descriptive labels, and a small default workspace.
2. **Preserve context.** Navigation, layout changes, and analysis updates retain the user's location and work.
3. **Make depth discoverable.** Expose advanced functionality through contextual actions, searchable commands, additional panels, and scripting.
4. **Apply the same rules to extensions.** Built-in and third-party features share commands, panels, results, navigation, editing, and persistence contracts.
5. **Use GPUI Kit as the visual system.** Custom rendering is reserved for domain-specific content that stock components cannot adequately express.

There is one interface, with progressive disclosure. There is no separate beginner mode with different navigation semantics. Expert customization must not be necessary to perform basic work.

## GPUI Kit foundation

Use the styled components exposed through `gpui_kit::component`. Preserve their default spacing, sizes, typography, focus treatment, menus, drag feedback, and theme behavior. The existing HTML mockups illustrate workflows and information hierarchy; their bespoke CSS is not a styling specification.

The current documentation describes Dock as supporting draggable tab groups, nested splits, collapsible edge docks, panel movement, and layout persistence. Use this as the workspace foundation. [GPUI Kit Dock](https://gpui-kit.com/component/dock/)

| Kirin surface | Starting component or infrastructure |
| --- | --- |
| Workspace and movable views | Dock, its panel interfaces, and persisted layout state |
| Application chrome | TitleBar, Toolbar, StatusBar |
| Commands and navigation search | Command, Input, Kbd |
| Symbol inventories and result sets | DataTable, List, VirtualList |
| Hierarchical program information | Tree |
| Ordinary tabbed settings inside a panel | Tabs |
| Actions and local mode selection | Button, Toggle, Menu |
| Rename, type, and configuration forms | Input, Textarea, Form, Select, Combobox, Settings |
| Previews and brief explanations | Popover, HoverCard, Tooltip |
| Loading, failures, and empty results | Progress, Spinner, Alert, Empty, Notification |
| Scripts and other editable text | Editor |
| Notes and documentation | TextView or Editor as appropriate |

Forms that edit one thing (Retype, Edit signature, Define data's type, Edit
function, names and comments, a type's field) and reference sheets
(Keyboard shortcuts) open in their own small windows, not modals over the
workspace, so the program stays usable beside them. Escape or the title bar's
close button closes them; a form cannot close while it saves. Confirmations,
panel moves and the raw-import wizard stay modal. Go to has no dialog of its
own: G and Ctrl+P open one finder that resolves addresses, exact symbols and
offsets (`name+10`, `+20` from the cursor) as you type, above or beside the
fuzzy search results. Every field a type is
typed into offers type names in a scrollable list under it that follows the
pointer and inserts on click; Down opens it, Enter inserts the chosen row and
otherwise submits.

These are component choices, not claims that the components implement Kirin's domain behavior. [GPUI Kit component catalog](https://gpui-kit.com/component/)

Custom work is expected for the semantic assembly listing, control-flow graph, address overview, graph minimap, byte-oriented views, and semantic decorations. Use stock scrolling, virtualization, focus, and menus around these surfaces. Evaluate Editor for pseudocode before choosing a custom text surface; selection mappings and semantic hit testing are acceptance criteria.

Follow the system appearance by default. Offer GPUI Kit themes rather than maintaining a parallel theme engine. Use its supplied icons and semantic colors. Use monospace for addresses and code, and the normal UI font for controls. Avoid decorative gradients, oversized headers, custom panel frames, and permanent toolbars for rarely used operations.

Pin a compatible GPUI Kit release and its GPUI dependency together. Verify APIs against that pin before implementation.

## Default workspace

When no program view is open, show a welcome screen with one Import binary action (headerless files continue into the raw-import wizard), recent files, and concise navigation guidance. Hide empty companion panes. Closing the final program view returns to this screen; reopening a recent file creates a program view tied to that binary. Recent-file history is separate from project knowledge and layout, and clearing it does not delete either. Samples are available only through the explicit development launch option.

Opening a recognized binary starts analysis and opens the program listing directly. Import options appear only when detection is ambiguous or the user chooses Open with options. A file overview is available as a panel, without becoming a mandatory landing page.

The initial layout contains:

- **Inventory on the left:** searchable symbols (imports, exports, functions and data, nested under Symbols), annotations, types and memory regions. Strings get their own window.
- **Program in the center:** a binary tab with a global linear listing and a Linear / Graph control.
- **Decompiler and Context on the right:** a shared tab group, initially showing Decompiler. Context contains selection details and references. Collapse this region first when space becomes constrained.
- **Status bar:** analysis state, active image architecture, selected address, and access to background jobs.

Pseudocode, console, diagnostics, notes, types, and extension panels open on demand. No permanently empty bottom panel is shown.

Only one navigation overview is visible by default: an image overview in linear mode or a function minimap in graph mode. Opening another program creates another program panel, not another entire application shell.

On first use, a dismissible contextual hint may identify navigation, references, and search. Opening a sample binary or tutorial is optional. No setup wizard is required to reach the listing.

## Docking model

### Every working view is a panel

All persistent working surfaces must participate in the same docking system: Program, Pseudocode, Hex, Inventory, Context, References, Search Results, Types, Notes, Bookmarks, File Overview, Image Overview, Graph Minimap, Console, Scripts, Jobs, Diagnostics, Settings, Extensions, and extension-provided views.

No working view is permanently tied to a sidebar or central region. Default positions are recommendations, not restrictions. A panel can be moved to a tab group, split horizontally or vertically, resized, collapsed through an edge dock, maximized temporarily, closed, and reopened.

The application title bar, menu access, status bar, and temporary overlays are shell controls rather than dockable documents. Their functions remain available through commands. An inline preview offers Open as panel. Overview controls embedded in a program panel offer Move to panel, then use the same binding to their source view.

### Moving and duplicating

Drag a panel's tab to move it. Display stock docking targets and a prospective placement before the drop. Canceling the gesture restores the original layout. Dragging within content selects text or pans a graph; it does not move the panel.

Every drag operation has a menu or command equivalent: Move to group, Split left/right/above/below, Move to window, and Return to main window. Provide Open panel and Reset layout in the View menu and command palette.

Duplicate view creates another panel over the same underlying program or result data, with independent navigation and viewport state. Panels that represent single workspace resources, such as extension management, may activate their existing instance instead. The panel registry declares multiplicity explicitly.

Moving a panel preserves its identity, location, selection, history, filters, editor drafts, and source binding. Closing a view does not delete project data or implicitly cancel shared analysis. Unsaved script changes are retained as drafts or receive an explicit save decision.

### Detached windows

Panels must be usable in secondary windows. Move to window and Return to main window are required product operations. Free-form dragging between native windows is optional until validated on supported platforms; it must not be assumed to follow automatically from Dock support.

GPUI supports multiple windows with separate focus and window contexts over shared application data. Kirin owns panel transfer, binding preservation, and detached-window restoration. [GPUI Kit multi-window guide](https://gpui-kit.com/docs/multi-window/)

Closing a detached window retains its panel state for reopening. If its monitor is missing at the next launch, restore panels into the main window or a visible window. Never restore them outside the available display area.

### Layout persistence and recovery

Persist layout separately from analysis and annotations. Save window geometry, tab order, splits, collapsed regions, active panels, panel instance state, and source bindings. Version this state and migrate supported older versions.

Named layouts store arrangement and panel roles; project sessions additionally store actual locations, selections, and results. Reset layout restores the default arrangement without erasing annotations, scripts, saved results, or plugin data. Provide Restore previous layout after a reset.

An unavailable extension restores as a placeholder with its panel title and recovery actions. Preserve its serialized state. Failure to restore one panel must not prevent the rest of the workspace from opening.

## Location and panel binding

Keep these concepts distinct:

| Concept | Meaning |
| --- | --- |
| Program location | Image identity, address space, and virtual address; optionally a semantic object |
| Selection | The object, occurrence, or range being examined |
| Focus | The control receiving keyboard input |
| Viewport | The visible listing range or graph position and scale |
| Panel binding | The source a dependent panel follows |

A file offset is not interchangeable with a virtual address. Show the address kind where users enter or copy addresses. Multi-image results identify their image.

Contextual panels have two linking states:

- **Linked:** follow the last active program view in the same window. Focusing a search box or console does not change the source.
- **Unlinked:** retain the selected object and analysis snapshot while the user navigates elsewhere. Linking again follows the currently active program.

Show clickable Link/Unlink icons in panel headers. Clicking toggles linking; the short tooltip names the next action. The panel menu offers the same action as “Link to program” or “Unlink from program”, depending on the current state. If the source closes, retain the last content. A linked panel follows the next program the user activates; an unlinked panel remains frozen until linked again. Older fixed-view layouts use Linked behavior once active-program restoration completes; existing pinned snapshots restore as Unlinked.

A linked update carries its source identity so it cannot circulate endlessly between panels. Receiving an update does not steal focus or create a second navigation-history entry.

## Global linear listing

Linear mode is a continuous, virtualized view over the program's mapped regions. Function selection jumps to an address in this listing. It does not replace the document with a function-only excerpt.

Display instructions, function boundaries, labels, comments, defined data, strings, alignment, undefined bytes, and references in address order. Function headers identify their signature and origin when available. A restrained sticky heading shows the region and function currently visible.

Represent unmapped gaps as explicit collapsed ranges with start and end addresses. Large repetitive data and padding may be collapsed separately and can be expanded. Distinguish unmapped space from mapped but undecoded bytes. Never imply that a UI collapse is missing analysis.

The default columns are address, mnemonic, operands, and available annotations. Raw bytes and additional metadata are optional columns. Avoid a permanent column picker in the main toolbar; use the panel menu.

The tab title identifies the binary. The panel breadcrumb identifies the selected function or data location. A visible-range heading may change as the user scrolls, while the selection breadcrumb remains stable.

The image overview shows mapped regions and the visible range. If regions use normalized sizes rather than proportional address spans, label this explicitly. Clicking a region navigates; hovering identifies its bounds. The overview may be docked separately and bound to the same program view.

Scrolling alone does not change semantic selection, navigation history, or synchronized pseudocode. Selecting an instruction or deliberately navigating does.

## Function graph

Graph mode displays the control-flow graph of the function containing the selected instruction. Each basic block displays assembly. Edges distinguish branch outcomes using labels or shapes as well as color. The graph is an alternative presentation of assembly, independent of whether a pseudocode panel is open.

Support pan, zoom, fit function, center selection, and navigation to a selected instruction. Show a function minimap with a viewport rectangle. Keyboard users can move between blocks and follow outgoing edges without dragging.

Switching Linear to Graph preserves the selected instruction and centers its block. Switching back restores that instruction in the global listing and restores the previous linear viewport when it still contains the destination. Each presentation retains its own viewport.

At data or code outside a recognized function, explain why Graph is unavailable. Following a reference from a graph to data opens that location in linear mode. Back restores the prior graph presentation and location.

Renaming, annotations, and small updates should preserve block positions where practical. A major topology change may relayout the graph while keeping the selected block anchored. Fit function is explicit; background updates must not repeatedly reset the zoom.

## Pseudocode and other representations

Pseudocode opens as a separate linked dockable panel, initially beside the active program view. It can be moved, tabbed, duplicated, unlinked, or detached. It is never inseparably embedded in an assembly panel.

Selecting an instruction highlights corresponding pseudocode when mappings exist, and selecting a mapped pseudocode object can navigate the bound program panel. A mapping may cover several instructions or expressions. Show ranges and partial matches honestly; do not simulate exact mappings through text matching.

Opening another function through deliberate navigation updates a linked pseudocode panel. Scrolling assembly does not. At a data location, show that no function pseudocode applies; unlinked panels retain their content and title.

A decompilation failure leaves the listing usable. Display the failure in the pseudocode panel with retry and diagnostics actions. Stale results are visibly marked during refresh.

### Direct annotation editing

Names and user comments are editable fields inside pseudocode, and so are
declarations: the function's prototype and each local declared alone on its
line (`long v1;`, not `int a, b;` or `int i = 0;`) are draft regions in which
types and names are edited together. Generated operators, expressions, casts and
control flow remain protected. Editing does not require
F2 or a separate mode. A click places the caret and a drag selects text as usual;
typing within a resolved name or comment starts a local draft. Hover and caret
placement expose a subtle field affordance. F2 remains an optional shortcut.

Keep the active draft in place with a subtle outline. Highlight other occurrences
of its semantic target without changing their text while typing. Cross-field text
selections remain useful for Copy; typing or pasting over one cannot edit generated
code. Do not infer symbol identity from a repeated spelling alone. An unresolved or
ambiguous token stays protected and explains why editing is unavailable.

A declaration region is one draft: typing anywhere in it, type or name, edits the
whole of it, and the other uses of its variables are highlighted. On commit it
composes what changed into one project history transaction: a local's type and
name, or the prototype's return and parameter types (the saved signature), the
function's label and the parameters' names (local names, so a parameter's name
has one home). Text is split by the output-language parser, so renaming a
variable whose type only the engine knows (`struct_2 *v1`) needs no type
knowledge; only changed type text is parsed as a Kirin type, and an unknown
type keeps the draft open with the error. Types the engine cannot apply (a
4-byte type for an 8-byte register) are reported as decompiler warnings.
While a declaration is drafted, typing a type name offers matching built-in
and project types in the editor's completion menu; Enter or a click inserts
one, and the next Enter commits.

Enter commits a name, comment or declaration; Escape restores its original text. Comments accept
newlines with Shift+Enter. At an eligible statement end, typing `//` starts a user
comment, also discoverable through a gutter action. Generated engine diagnostics
and storage comments are not user-comment fields.

Leaving a field commits a valid draft. Invalid input stays visible with a local
explanation and an explicit discard action. A failed save or engine rejection
preserves the draft. Navigation to another function, changing the source binding,
closing the pane, or closing the application must resolve a pending draft rather
than silently discarding it. Background refreshes cannot overwrite an active draft.

The local editor owns undo/redo while drafting. A successful commit creates one
project history transaction. Renaming affects all references to the resolved
symbol after commit; comments use persistent semantic/address anchors rather than
rendered line numbers. Address annotations are shared with the program listing.
If a statement has several instruction mappings, choose and retain a documented
anchor without making the user choose an address for routine commenting. Preserve
unresolved annotations for reattachment after analysis changes.

Regenerate only after commit, preserve the user's viewport and semantic caret,
and distinguish a pending result from a completed save. Other panes continue to
show committed knowledge while a draft is being edited. During the draft, caret
offsets must be translated through its changed field before using engine mappings;
the draft's text offsets are not offsets into the original decompiler output.

Implementation must be verified with typing, deletion, paste, IME input, selection
across fields, Escape, local and project undo, focus changes, engine rejection,
concurrent project changes, refresh during editing, and reopening the project.
This section is the intended interaction contract. Direct C local-name typing,
Enter/Save commit, Escape/Cancel, and retained rejected drafts are implemented.
Existing user comments can be edited directly, and typing `//` at a mapped
statement end creates a comment anchored to its lowest mapped instruction address.
Enter saves comments; clearing the body removes them. A member name in the body
(`list->next`, `cfg.mode`) that a user structure or union declares is a draft
too: typing renames that field in the type, so every item and function using
the type follows. The base's type comes from the function's declarations and
casts; failing that, a member name only one user type declares resolves to it.
Engine-made records (`struct_2`) are not renamable until adopted. Ctrl+click follows
linked names; a name the program knows but the function's native evidence
did not link (found after decompiling, a user name, a `dat_`/`sub_` label) and
an integer literal naming mapped memory are followed too. Anything else
Ctrl+clicked says why in a toast: outside mapped memory, several places with
the name, or no such name. Gutter discovery,
other output languages, complete focus/undo behavior and all the verification
cases above remain unfinished.

The decompiler toolbar provides an Add or edit statement comment action. It opens
the existing comment for the caret's mapped statement, or starts an inline draft
at that statement's end. Unmapped lines do not offer comment creation.

Hex and future intermediate-representation panels use the same location, binding, and docking contracts. Expose intermediate representations only when supported by the backend.

## Analysis after import

Importing opens the program at once with what the loader states (bytes, regions, symbols). Analysis is a separate, visible step: a modal dialog over the new view chooses how to analyze, and the analysis runs in the background with progress and Cancel in the view. Declining leaves the program usable and unanalyzed, with a notice and a menu command to analyze later or again with other options.

The dialog uses the same setting rows as Preferences: a short title and one-line description on the left, the control on the right, grouped by subject. It remembers the last choices as defaults. Whether it appears at all is a preference; without it, imports are analyzed with those defaults.

The dialog on an analyzed program starts from that program's options and offers Apply beside Reanalyze. Apply changes how functions are named from now on (turning signatures off, or adding files that then match unnamed functions) without analyzing again; debug information changes need Reanalyze. Someone who labels a program entirely by hand closes the notice of an unanalyzed program, and the project remembers that it should not ask again.

File → Export → FLIRT signatures… and Function ID database… save the program's named functions as a signature file, so other programs built from the same code are named by it. The save dialog starts in the signatures folder; a toast says how many functions were written and which were left out (too short, or identical to another).

Library signatures come from one fixed folder that the user fills (Preferences and the dialog open it) and from files added for one analysis. Names from signatures replace only placeholder names, never a loader's or the user's. A function named this way says so wherever its identity is shown: the Inventory icon, the listing heading and hover title ("matched by libc.sig"), and a Library row in Context naming the library and file.

## Navigation and selection

| Interaction | Required behavior |
| --- | --- |
| Click an instruction or semantic object | Select it and update following panels |
| Drag over code | Select text or a supported range |
| Hover a navigable object | Show a brief summary also available by keyboard |
| Follow definition or Enter on a target | Navigate the active program view |
| Peek definition | Open a temporary preview without replacing the current location |
| Open beside | Create a dockable view adjacent to the source |
| Inventory item activation | Navigate the bound program view to its address |
| Search or reference result selection | Preview context within the result panel |
| Open a result or press Enter | Commit navigation to its destination |
| Back or Forward | Restore location, presentation, selection, and viewport |
| Escape | Dismiss the nearest temporary interaction |

A single click in the Inventory is a deliberate navigation action. A single click in a result list is a preview action; distinguish these surfaces visually and document their activation behavior.

Each program panel owns navigation history. Scrolling, selection highlighting, docking, and background refresh do not create history entries. Following references, jumps, and Inventory activation do. New navigation after Back discards the forward branch. Duplicate view begins at the source location with its own subsequent history.

A context menu targets the visibly indicated object, even if it differs from the earlier selection. Text-selection copy remains ordinary text copy. Copy address and Copy bytes are separate commands.

Do not use Escape to both navigate backward and close views. Platform navigation bindings and customizable shortcuts provide Back and Forward. Commands display their current bindings through GPUI Kit controls.

Help → Keyboard shortcuts is the shortcut editor. It lists every command by menu (then other commands), with a search over names, descriptions and keys. Each binding is a key chip with a remove button; + records the next keystroke (Escape cancels; the recorded key never also runs its current command), and the undo button restores a command's defaults. One key runs one command: assigning a key that is already in use moves it and says where from, and notes when the key also has a fixed meaning in program views. Reset all clears every change. Changes save at once to `keybindings.json` and apply to menus, the palette and the welcome screen immediately. Keys that type a character without Ctrl, Alt or Super apply only in program views so they never steal typing elsewhere. Unreadable saved keys are ignored with a warning in the editor.

## Search and references

Provide Find in program and Run command as distinct searchable entry points. Command search includes built-in and extension actions, descriptions, active shortcuts, and availability reasons. Program search supports names, strings, addresses, and comments initially; advanced filters and additional providers extend it.

Show related items as readable references, such as Called by, Calls, Reads, Writes, and Other uses. Results include image, location, containing function, and a short contextual excerpt where available.

Built-in and extension result sets use a shared result panel with filtering, sorting, preview, navigation, pinning, and export. Preserve query, selection, and scroll position when returning from a result.

Distinguish no matches, partial results, analysis in progress, unsupported queries, and failed queries. Pinned result sets identify their analysis revision and can be refreshed explicitly.

## Editing and knowledge

Support names, comments, bookmarks, and supported type/signature changes through contextual commands. Use small stock forms with existing values, validation, and clear save/cancel behavior. Keep specialized analysis controls behind relevant menus.

Committed edits operate on semantic objects, not substitutions in rendered text. If Kuna cannot accept a particular edit, the interface must not imply that analysis has changed. Annotation-only operations are labeled as such.

Use project-level transactions for semantic edits, shared across windows and runtimes. Editor text uses its own local undo while focused. Label Undo with the actual operation and provide a project history view to resolve ambiguity.

Group bulk script or plugin edits into meaningful transactions. Large edits offer a preview of proposed changes and exclusions. Reject stale writes or present a conflict; never silently overwrite newer user knowledge.

Analysis updates preserve user names, comments, and explicit types. Distinguish inferred, imported, user-authored, and extension-authored information. Preserve annotations whose semantic anchors disappear, and expose them for reattachment.

## Extension contract

### Equal participation

An extension may contribute panels, commands, contextual actions, search providers, result sets, semantic decorations, data presentations, settings, import/export integrations, and background tasks. Built-in optional features must exercise these same public contracts.

Extensions cannot require changes to application code merely to add a table, form, tree, graph, or navigable finding. They also cannot depend on private GPUI entities or raw Kuna pointers as their supported API.

### Panel registration

A panel registration declares its namespaced type ID, title and icon, multiplicity, creation command, minimum useful size, default placement hint, state schema version, and supported binding modes. Each live instance has a distinct stable ID.

The host supplies tab chrome, docking, focus, menus, theme, close/reopen behavior, and persistence. Extension state is namespaced and migrated through versioned schemas. Default placement is used on first opening, not reapplied on every activation.

An extension may not introduce its own competing docking system. Installing or enabling it does not rearrange the user's layout or open a collection of panels without an explicit action.

### UI contributions

The normal extension UI path is a declarative set of host-rendered components based on GPUI Kit: forms, buttons, lists, tables, trees, descriptions, text/code views, and menus. Common address-bearing results automatically receive standard navigation and preview actions.

Provide a versioned custom visualization interface for needs that exceed those components. It must support bounded rendering, input, hit testing, keyboard alternatives, accessibility descriptions, and theme tokens. This is a required extensibility direction, not permission to expose an unstable native Rust ABI.

Extension decorations occupy declared layers or gutters. They cannot obscure the selection, silently replace instruction text, or intercept unrelated input. Users can identify and disable the source of a decoration.

### Commands and data access

Commands carry stable IDs, labels, descriptions, argument schemas, context requirements, availability explanations, and execution behavior. Menus, palette, shortcuts, scripts, and plugins invoke the same command implementation.

Expose revision-aware program queries, semantic references, batched reads, paginated results, transactional writes, and cancellable tasks. Return capability information for unsupported operations. Separate application-domain API versions from GPUI Kit and Kuna versions.

Events identify their source, project, affected objects, and revision. Coalesce high-frequency updates, bound queues, and prevent recursive event loops. Extension execution and expensive queries never run on the rendering path.

### Scripting and runtimes

The initial scripting target is Python with a dockable console, contextual variables, completion, documentation, saved scripts, and structured results. A console invocation captures its target context so a later focus change cannot redirect an asynchronous edit.

Wasmtime is a candidate for packaged isolated extensions. Runtime selection remains an implementation decision; the host UI and application APIs must not depend on it. Python and Wasm should implement the same domain contracts where supported. Do not promise that Python process isolation is equivalent to a sandbox.

Extension management exposes enable/disable, version compatibility, required capabilities, errors, and development reload. Capability grants govern program writes, filesystem access, network access, and process execution as applicable. Background tasks are cancellable and failures remain local to the extension. Disabling an extension preserves its user-authored data and panel state.

## Responsiveness and accessibility

Render only visible listing rows and table entries. Bound graph rendering and layout work, and perform expensive analysis away from UI callbacks. Prioritize an explicitly requested location over background work.

Loading updates never steal focus, reorder the selected result out from under the user, or move the viewport without a navigational reason. A cancelled or failed job preserves completed usable results. A stale result cannot replace a newer revision.

All core tasks, including docking and graph navigation, have keyboard alternatives. Use standard focus order, visible focus, meaningful accessible names, scalable text, and non-color selection and branch indicators. Tooltip information is supplementary. Graphs provide an accessible block list or linear alternative.

On constrained windows, collapse auxiliary regions using the dock system rather than shrinking text or silently destroying the layout. Resizing back restores the user's chosen arrangement.

## Acceptance scenarios

| Scenario | Passing behavior |
| --- | --- |
| Open a binary for the first time | Reach a usable assembly listing without layout configuration |
| Scroll beyond a function | See the next mapped content, including data and padding; remain in the same document |
| Jump to a string | Navigate to its actual region; Graph explains its unavailability |
| Toggle Linear and Graph | Preserve the selected instruction and each presentation's viewport |
| Scroll with linked pseudocode open | Pseudocode remains on the selected function |
| Navigate to a different function | Linked panels update; unlinked panels remain stable |
| Follow three references and go Back | Restore exact prior views without losing result-list context |
| Move every working panel | Each can join another tab group or split, including overviews and extension panels |
| Detach and restore a panel | Preserve state and source binding across windows |
| Restore with a missing display or plugin | Recover visible windows and placeholder panels without data loss |
| Reset the layout | Return to a small default workspace while retaining project work |
| Run a bulk-renaming extension | Preview and commit valid edits through the same transaction and undo path |
| Add a third-party findings panel | Receive stock chrome, docking, search, preview, and navigation without private APIs |
| Fail decompilation or an extension | Continue browsing assembly and other working panels |
| Perform core tasks by keyboard | Navigate, search, inspect references, edit, and rearrange panels without pointer-only steps |

## Implementation sequence

1. Establish the stock GPUI Kit shell, panel registry, docking, restoration, and command registry. Prove movement and persistence with a built-in panel and an extension-shaped panel.
2. Implement the global listing, semantic selection, per-view navigation, and explicit panel bindings. Use deterministic sample data before integrating live analysis.
3. Add Kuna-backed queries, function graphs, pseudocode mappings, references, and capability states. Keep sample fixtures for UI verification.
4. Add transactional edits, Python scripting, and shared result panels. Validate public APIs through a renaming script and a custom findings panel.
5. Complete detached-window behavior and a custom visualization extension, then validate accessibility, performance, recovery, and novice workflows.

Do not freeze the public extension API until the custom findings panel and visualization can be implemented without private application access. Do not treat a visually convincing mockup as proof of semantic mappings, Dock transfer behavior, or backend edit support.
