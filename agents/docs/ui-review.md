# UI cleanup review

Scope: pause feature work and improve the existing workspace using GPUI Kit components.
Baseline: `target/ui/annotation-undo.png` (1440 × 1000, private headless Wayland).

1. [x] Application menus sit at the far right, disconnected from the working area. Group them beside the application name and add a clear boundary below the action toolbar.
2. [x] Both sidebars spend two rows on obscure binding controls. Replace these with one source menu that explains follow, link, and pin, shows the current mode, and retains recovery when the source closes.
3. [x] Explorer centers labels and highlights both a function and a region at the same address. Left-align entries, distinguish category headings, and select one matching inventory entry.
4. [x] Assembly addresses contain excessive zero padding, function headings look like instructions, and undefined bytes dominate the page. Use compact aligned addresses, separate address and code columns, emphasize function labels, mute undecoded ranges, and highlight only the actual selected row.
5. [x] Back and Forward look enabled without history; Graph always explains why it is unavailable even when usable. Show accurate availability and contextual tooltips.
6. [x] Context mixes image metadata, instructions, annotations, and references with no hierarchy. Group selection details and annotations, use code typography for addresses/instructions, and reduce the visual weight of empty references.

7. [x] Entering Graph centers the entry block and clips the rest of the function. Fit the function when switching modes; retain saved pan and zoom when restoring a workspace.

8. [x] Pseudocode repeats the old binding strip. Use the same source menu as Explorer and Context.
9. [x] Pseudocode offers Retry during work and after success. Disable it while busy and distinguish Refresh from Retry.
10. [x] Mapped-address buttons and instructional prose push code down as selections change. Use one mapped-instructions menu and a compact status line; keep stale-result warnings visible.

11. [x] Narrow windows clip the listing between two sidebars. Collapse Context first, then Explorer, while allowing manual reopening. Wrap local toolbar controls.

12. [x] The graph minimap obscures nodes in short windows. Reserve a footer outside the graph canvas, compact graph addresses, and put navigation instructions in a tooltip.

13. [x] First launch has no local action, and opening the sample leaves an empty tab. Use a stock empty-state panel with Open binary and Explore sample actions; replace it on opening.

14. [x] Search and command overlays use a fixed offset that clips them in narrow windows. Center them within the viewport and constrain result height.
15. [x] Undo uses different labels in the menu and palette; disabled toolbar actions lack explanations. Share the operation label and expose the disabled reason through tooltips.

16. [x] Context mixes annotations with incoming-reference lists. Separate Details and References using stock tabs, show a reference count, and preserve the chosen tab across sessions.

17. [x] Explorer names and addresses run together, and selection only matches symbol starts. Use separate name/address columns and highlight the containing symbol, with a memory-region fallback.

18. [x] File-opening progress and failures are easy to miss in the status bar. Show an in-progress row with Cancel and a dismissible error alert with Retry.

19. [x] Short listings cannot place navigation targets near the top because scrolling clamps at the final row. Add non-selectable blank scroll space below the listing; keep saved positions bounded to real rows.

20. [x] Open findings advertises a working feature but opens an empty development demo. Remove its command and menu entry; retain the legacy panel restore handler. Describe the optional sample in user-facing terms.

21. [x] Undo has no corresponding Redo action despite durable storage support. Expose Redo in Edit and command search with the operation name and accurate availability.

22. [x] Names and comments can be edited but are invisible to search and Explorer. Include mapped annotations as explicitly labeled results and a separate inventory category; refresh on project revision changes.

23. [x] The app starts in light mode regardless of system appearance. Synchronize GPUI Kit’s theme at startup and on appearance changes; verify dark and light rendering on a private test bus.

24. [x] Repeated Graph activation resets zoom, and toggling presentations refits an already visited function. Make active mode buttons inert and retain the existing camera when returning to the same function with the selection still visible.

25. [x] Graph keyboard movement scrolls the hidden listing, and restoring directly into Graph leaves Linear with no measured viewport. Keep scrolling local to its presentation and measure the listing before deciding whether the selected instruction needs to be revealed.

26. [x] Long annotations run off assembly rows and push Context editing controls below pages of text. Bound inline previews with ellipsis and muted styling, move edit controls above values, and show the full comment in a bounded area with a stock scrollbar.

27. [x] Annotation dialog actions scroll out of sight in small windows. Use the stock dialog footer so Save and Cancel remain visible.
28. [x] Explorer groups need independent expansion, and overlapping entries should highlight together. Add persistent disclosure states and highlight every containing entry. This replaces the single-match selection decisions in items 3 and 17.
29. [x] The Source dropdown consumes a full content row for an infrequent setting. Move binding choices to each panel's ellipsis menu and show linked/pinned state in the title. This replaces the inline controls in items 2 and 8.
30. [x] Back/Forward text buttons are too prominent. Use compact arrow controls with the existing tooltips, keyboard shortcuts and disabled states.
31. [x] Sidebar selection uses a square wrapper while hover uses a rounded button. Apply the stock button's selected state to the same control that owns hover, preserving a consistent shape and padding.

32. [x] Filtering a collapsed Explorer group hides matching rows and prevents Enter from opening them. Expand matches for each new query, permit temporary independent collapse while filtering, and restore the saved group states when the query is cleared.

33. [x] Icon navigation and custom Explorer button contents lack explicit accessible names. Name navigation actions, row destinations and expand/collapse actions without adding visible labels.

34. [x] Graph arrow-key selection recenters the whole block on every step. Keep the camera still for visible instructions and minimally pan to reveal offscreen rows without changing zoom or the linear viewport.

35. [x] Find in program scans symbols and annotations during rendering. Debounce typing, run searches on background workers, cache results by query and revisions, and reject results from replaced palettes or queries.

36. [x] Reset layout replaces open programs with a sample or welcome view. Move live panels into the default arrangement, preserve working state and create only missing default roles.

37. [x] Restore previous layout reloads old panel payloads and rewinds work done since reset. Reuse current live panel handles, omit closed panels, and retain newly opened panels alongside the restored arrangement.

38. [x] Source menus do not identify the program and address they control, and pseudocode omits its linked state. Show the retained source in the menu and share linked/pinned title suffixes across companion panels.

39. [x] Restored companions can appear empty when their program tab is inactive. Register program sources when panels join a tab group, and create the default layout only when restoration did not succeed so a temporary sample cannot become the active source.

40. [x] Entering Graph computes layout on the UI thread. Run geometry work in the background, show a loading state, discard obsolete results, and apply pending camera actions only to the current graph.

41. [x] Linear/Graph controls interrupt the navigation controls and location label. Keep the presentation switch together at the right edge, with a flexible, ellipsized location label on the left.

42. [x] The graph overview footer consumes most of the remaining canvas in very short windows. Use a smaller minimap and one help control below 520 pixels in window height, preserving the saved camera. Name the zoom controls and disable them at their limits.

43. [x] Clicking Graph instructions in a split workspace can leave follow-active companions attached to another program. Share selection handling between Linear and Graph, publish the newly selected source immediately, and activate the source for keyboard selection and history actions.

44. [x] Pinned companions do not report source closure, and retained Explorer destinations still appear actionable. Refresh the closed-source indicator for pinned snapshots and disable destination buttons while retaining filters and group disclosure.

45. [x] Restore previous layout discards unavailable-plugin placeholders that lack a built-in numeric panel ID. Preserve opaque state without modifying its schema, retain duplicate instances, and reuse their live handles through the stock placeholder hook.

46. [x] Unavailable panels appear as “Unnamed” tabs and do not explain whether saved state is safe. Identify the original panel type in the tab and use a stock Empty state to explain that its payload is retained.

47. [x] Rearranging panels requires dragging. Add Move panel to View and command search, with keyboard-accessible choices for the source, destination, tab grouping, and four split directions. Include empty dock areas and retain live working state.

48. [x] Command palette has two borders. Disable the inner CommandList border and retain one rounded, clipped outer frame.
49. [x] Technical identifiers use inconsistent fonts. Use monospace for Explorer symbols and regions, program breadcrumbs, Context symbol values, and search-result addresses; retain the UI font for prose.
50. [x] Explorer rows waste vertical space. Reduce row height from 32 to 24 pixels while retaining readable small buttons and rounded interaction states.
51. [x] Linear/Graph uses custom buttons. Replace them with GPUI Kit's segmented TabBar, keep it right-aligned, and disable Graph when no control flow is available.
52. [x] The top action strip is a custom container. Use GPUI Kit's Toolbar and retain wrapping at narrow window widths.
53. [x] Explorer selection differs from program selection. Apply the same theme selection color to selected Explorer destinations, including all groups containing the current address.
54. [x] Explorer search lacks an icon. Add the stock Search icon as the Input prefix; retain the icons already provided by command and program search.
55. [x] Enter on presentation tabs invokes the program's Follow Target shortcut. Exclude ProgramControls from listing shortcut bindings so toolbar controls retain stock keyboard activation while the panel tracks focus across all its children.

56. [x] Graph actions use an unstructured row. Use the stock Toolbar, with a monospace zoom readout and keyboard focus navigation.
57. [x] Toolbar actions lack icons. Add bundled icons for Open, Find, Commands, Fit, Center and Zoom, retaining labels or accessible names and tooltips.
58. [x] Top-level menus behave like independent dropdown buttons. Use GPUI Kit AppMenuBar for hover switching and left/right navigation; retain dynamic command labels, availability and shortcut actions. Render the wordmark as smaller, muted KIRIN.
59. [x] Explorer items overpower section headings and the panel has excessive padding. Reduce outer padding from 12 to 4 pixels, use matching small text sizes, indent items, and distinguish section headers with semibold text, compact spacing and separators.
60. [x] Standalone panels lack close buttons and cannot leave their dock region by dragging. Extend stock headers with close and drag affordances, retain stock split drop targets, and allow dropping onto a standalone header to form a tab group. Program views remain draggable. The later user instruction restores their close affordance (see verification below).

61. [x] Maximizing a standalone panel hides its close affordance. Keep close available for closable panels, restore the arrangement before removal, and continue to prevent dragging while maximized. Program views are now closable under the latest user instruction.
62. [x] A long Explorer group scrolls other headers off screen. Put each category's virtualized list in an independent scroll area below a fixed header, reserve space for every header, and retain empty and collapsed groups. Expanded groups share available space up to their content height.

Verification: build and lint, then inspect fresh headless captures of the listing, graph, binding menu, navigation, and annotation form. These changes do not complete the broader UI specification.

Completed verification:

- `cargo build -p kirin`, workspace tests (29 passed; two engine integration tests remain opt-in), and workspace Clippy with warnings denied.
- Private headless Sway captures: `target/ui/cleanup-listing.png`, `cleanup-source.png`, `cleanup-pinned.png`, `cleanup-navigation.png`, `cleanup-graph.png`, `cleanup-form.png`, and `cleanup-graph-restored.png`.
- Source menu successfully pins the selection. Navigating to helper enables Back and updates Context. The annotation form opens on the selected address.
- The graph panel's persisted state compares exactly equal before and after restoring its session, including pan and zoom.

This pass covers the default workspace and its existing controls. Further graph styling still needs its own visual review.

Pseudocode follow-up verification:

- Shared source-menu implementation now serves Explorer, Context, and Pseudocode.
- `cleanup-pseudocode.png` verifies a real Kuna result in the narrow right dock. `cleanup-pseudocode-mappings.png` verifies the selected line’s address menu; `cleanup-pseudocode-navigate.png` verifies its action.
- `cleanup-pseudocode-failure.png` verifies a missing engine produces a visible error and Retry. No blank editor is shown before a result exists; retained results remain visible on refresh failure.

Narrow-window verification:

- Added `--size WIDTH HEIGHT` and repeatable `--resize-after WIDTH HEIGHT` to the private Wayland harness. Virtual-pointer coordinates use the actual output dimensions.
- `narrow-before.png` documents clipping at 900 × 650. `narrow-after.png` and `compact-after.png` verify automatic dock collapse at 900 × 650 and 640 × 600.
- `resize-restored.session.json` confirms both automatically collapsed docks reopen after growing back to 1440 × 1000. `resize-preserve-closed.session.json` confirms a previously closed dock stays closed.
- `narrow-manual-open.session.json` confirms manually reopening Context takes precedence while the window remains narrow. `compact-graph.png` verifies graph controls remain accessible.
- The minimap overlap found in this review is addressed by item 12.

Graph cleanup verification:

- `graph-footer-compact.png` (640 × 600) and `graph-footer-wide.png` (1440 × 1000) show the minimap outside the canvas, with no node or edge occlusion.
- Graph instruction addresses now use 8 digits for smaller address spaces and retain 16 digits where needed. Address text and block headings use the theme’s muted color.
- `graph-footer-edge.session.json` confirms the true edge selects 0x1012. `graph-footer-zoom.session.json` confirms zoom increases; `graph-footer-restored.session.json` compares exactly equal after reopening.
- All 29 workspace tests, build, and workspace Clippy with warnings denied pass.

First-launch verification:

- Added a dedicated dockable Welcome panel using GPUI Kit Empty and Button components. Both actions dispatch existing workspace commands.
- `welcome.png` and `welcome-compact.png` show the empty workspace at wide and compact sizes. Empty sidebars omit source controls until there is a program to follow.
- `welcome-sample.session.json` contains one program panel and no Welcome panel after Explore sample. `welcome-restored.session.json` preserves the Welcome panel identity and state.
- The headless harness supports `--empty` to exercise first launch without a sample. Build and workspace Clippy with warnings denied pass.

Command and search verification:

- `palette-compact.png` and `search-compact.png` verify overlay bounds at 640 × 600. Results scroll within the available height; metadata uses the theme’s muted color.
- `search-compact-navigate.session.json` confirms Enter selects helper at 0x1040. `palette-dismiss-focus.session.json` confirms Escape restores program focus: Down then selects 0x1001.
- `edit-menu-label.png` verifies the menu names the specific operation to undo. Toolbar tooltips use the command’s disabled reason, or its description and shortcut when enabled.
- Build and workspace Clippy with warnings denied pass.

Context tab verification:

- `context-details.png` shows selection and annotations without the reference list. `context-references.png` shows the count and incoming call to helper.
- `context-references-restored.session.json` preserves panel state exactly, including the selected tab. `context-reference-followed.session.json` confirms clicking the call navigates to 0x1009.
- Existing sessions default to Details. Source-closed reference actions are disabled. Build and workspace Clippy with warnings denied pass.

Explorer row verification:

- `explorer-interior.png` shows separate name/address columns and main highlighted while instruction 0x1001 is selected.
- `explorer-region.png` shows .text highlighted for undecoded bytes outside a recognized function.
- Application tests cover interior function/data selection, region fallback, exclusive range ends, filtered inventories, and u64::MAX without overflow. Both inventory tests pass; build and workspace Clippy with warnings denied pass.

File-opening feedback verification:

- `open-progress.png` shows a spinner, input name, and Cancel while an intentionally delayed engine starts. `open-cancelled.png` confirms cancellation removes that row; no test engine process remained.
- `open-failure.png` verifies a missing input produces a dismissible error alert and Retry. Error titles include the input filename when available.
- A test wrapper rejected the first version check, then delegated to the real pinned Kuna engine. Clicking Retry opened the fixture successfully (`open-retried.png`) and removed the alert.
- Added `--capture-opening` to the private Wayland harness so progress and failure states can be inspected without waiting for successful analysis. Build and workspace Clippy with warnings denied pass.

Listing scroll verification:

- `listing-entry-top.png` shows the real fixture opening at 0x401000, with its entry heading at the top. `listing-helper-top.png` shows the same behavior for Explorer navigation to 0x1040.
- Saved state confirms the expected top address and selection for entry, helper, and Back to 0x1000.
- Restoring the helper session preserves its program state exactly. Clicking blank trailing space leaves that state unchanged. Blank rows have no address, selection, or navigation handler.
- Build and workspace Clippy with warnings denied pass.

Menu cleanup verification:

- View and command search no longer advertise the unfinished findings demo. Its command, handler, and creation metadata were removed together.
- `view-menu-clean.png` verifies the View menu. `legacy-panels-recovered.session.json` preserves the older working-panel payload exactly, so existing layouts remain recoverable.
- The optional sample description now explains its purpose without development terminology.
- All 30 workspace tests, build, and workspace Clippy with warnings denied pass. The two opt-in live-engine tests were not part of this run.

Redo verification:

- An isolated copy of the sample SQLite project started with an undone comment. Command search executed Redo Edit comment; the assertion was restored at revision 4 and appeared in the listing and Context (`redo-review/redone.png`).
- Reopening retained the comment. `redo-review/reopened-menu.png` shows Undo Edit comment enabled and Redo project edit disabled because the redo stack is empty.
- The application test checks redo after reopening, stale-revision rejection, restored values, revision advancement, and exhausted redo history. Build and workspace Clippy with warnings denied pass.

Annotation discovery verification:

- `redo-review/filter-name.png` shows a user-name query finding its annotation in Explorer. `redo-review/search-comment.png` shows a case-insensitive comment search with a labeled semantic destination.
- `redo-review/filter-after-undo.png` confirms undoing the comment refreshes the filtered inventory immediately and shows no matching result.
- Annotation previews are bounded to 120 Unicode characters; full values remain available in Context and the editor. Filtering searches the full value.
- Tests cover case-insensitive names/comments, result limits, current-image and mapped-address filtering, and disappearance after Undo. All 30 workspace tests, build, and Clippy with warnings denied pass.

System appearance verification:

- Kirin now calls GPUI Kit’s system appearance synchronization when a workspace opens and observes subsequent window appearance changes. No custom theme colors were added.
- Added a minimal settings-portal stub that refuses to run outside its private test D-Bus address. The headless harness owns and cleans up that bus and portal; it never changes the user’s desktop settings.
- `theme-dark.png` verifies dark startup. `theme-live-dark.png` and `theme-live-light.png` verify live transitions in both directions. Graph and real Kuna pseudocode were visually checked in dark mode (`theme-dark-graph.png`, `theme-dark-pseudocode.png`).
- Pixel checks confirm the canvas changes from the stock light background to stock dark and back. Build, Clippy with warnings denied, and Python syntax checks pass.

Graph camera verification:

- `graph-camera-baseline.png` records a manually increased zoom of 139%. Clicking the active Graph button (`graph-camera-active.png`) preserves the entire navigation state exactly.
- Switching Linear then Graph (`graph-camera-toggle.png`) also preserves the camera, scale, selection and history exactly. Returning to a different function still requests an initial fit; an offscreen selection in the same function recenters without resetting zoom.
- Build, all 30 workspace tests, and workspace Clippy with warnings denied pass. Two opt-in live-engine tests were excluded.

See [implementation status](implementation-status.md) for the broader specification audit and remaining work.

Graph-to-listing keyboard verification:

- Reproduced a restored Graph session selecting 0x1001 with Down, then returning to Linear: the old implementation unnecessarily moved the top from 0x1000 to 0x1001 (`graph-keyboard-restored.png`).
- `graph-keyboard-restored-fixed.png` preserves 0x1000 at the top and highlights 0x1001. Visibility now uses the newly measured listing height instead of stale or absent scroll bounds.
- A separate restored session placed the saved linear viewport at 0x2000 while selecting 0x1000. Returning to Linear correctly revealed 0x1000 (`graph-linear-reveal.png`). Both cases preserve empty navigation history.
- Graph arrow movement no longer schedules scrolling on the hidden linear list. Build and workspace Clippy with warnings denied pass.

Long annotation verification:

- An isolated project fixture with a long name and a 3,626-character comment reproduced clipping in the listing and edit controls below the visible Context area (`long-annotation-review/before.png`).
- Inline comments use the shared 120-character preview and fit the remaining row width with ellipsis. Assembly retains its own styling and space. Context values use the full sidebar width; editing controls precede them (`long-annotation-review/after.png`).
- The comment area is capped at 240 pixels and uses GPUI Kit's scrollbar. Scrolling to the final “End of annotation.” marker confirms the complete text remains accessible (`long-annotation-review/scrolled.png`).
- The visible Edit comment button opens the full editor; Escape dismisses it. The stored comment hash remains unchanged. Capturing an open modal requires ordinary harness cleanup because the modal captures the quit shortcut.
- Build, all 30 workspace tests and warnings-denied workspace Clippy pass; the two opt-in engine tests were excluded.

Dialog footer verification:

- `long-annotation-review/dialog-minimum-before.png` reproduces hidden actions at 320 × 320. `dialog-minimum-after.png` keeps both actions visible; `dialog-footer-wide.png` verifies normal sizing.
- In an isolated project, the footer Save stored “Footer save check” exactly. Editing again and clicking Cancel preserved that value (`dialog-review/saved.png`, `cancelled.png`).

Explorer and navigation refinement verification:

- `explorer-groups.png` shows all categories expanded and simultaneous highlights on main, its annotation, and .text. `explorer-groups-collapsed.png` collapses Functions and Memory regions while leaving Data and Annotations open.
- `explorer-groups-restored.png` restores the exact Explorer state. Application tests cover overlapping function/data/region selection, independent group collapse, address boundaries and filters. Enter uses the first visible result, excluding collapsed entries.
- `source-panel-menu.png` shows binding choices in the stock panel menu. Choosing Pin persists a pinned binding (`source-menu-pinned.png`). Explorer and Context titles identify pinned/linked state; pseudocode uses the same menu integration.
- `navigation-arrow-back.png` and `navigation-arrow-forward.png` verify the arrow controls restore the expected addresses and history.
- `explorer-row-states.png` and `explorer-row-states-light.png` show a hovered helper row beside selected main, annotation and memory-region rows. Both states use the same stock rounded button geometry. The outer row only provides spacing.
- All 30 workspace tests, build and warnings-denied workspace Clippy pass; two opt-in live-engine tests were excluded.

Collapsed-group filtering verification:

- Starting with Functions and Memory regions collapsed, filtering for helper reveals it and Enter navigates to 0x1040 (`explorer-filter-collapsed.png`).
- Clearing the filter restores both collapsed groups (`explorer-filter-cleared.png`). Saved state preserves the original collapsed categories throughout; filtering does not change navigation except for the explicit Enter action.
- Build, formatting and warnings-denied workspace Clippy pass.

Explorer keyboard verification:

- From the filter field, Tab then Space collapses Functions and persists its state (`explorer-keyboard-group.png`).
- Tab traversal to helper followed by Enter navigates to 0x1040 (`explorer-keyboard-destination.png`).
- Buttons now supply GPUI Kit accessibility labels for Previous/Next location, each destination address and whether it contains the current selection, and each group's Expand/Collapse action. These checks establish keyboard operation and explicit metadata; they do not constitute a complete screen-reader audit.
- Build, formatting and warnings-denied workspace Clippy pass.

Graph keyboard camera verification:

- Geometry tests cover unchanged visible rows, offscreen reveal with a margin, oversized row widths, repeat-call stability, missing targets and unmeasured viewports. Layout and rendering now share header/row height constants.
- `graph-keyboard-camera-before.png` and `graph-keyboard-camera-after.png` confirm Down selects 0x1001 while preserving the entire viewport and empty navigation history exactly.
- A restored camera far outside the function at 200% zoom reveals the selected instruction with minimal pan (`graph-keyboard-revealed.png`); zoom remains 200%.
- Build, formatting and warnings-denied workspace Clippy pass.

Background search verification:

- Search waits 100 milliseconds after typing, then scans immutable program/knowledge snapshots off the UI thread. Query changes drop the prior task and clear obsolete destinations. The empty state distinguishes pending search from no matches.
- Result publication checks palette identity, query and revision key. Confirmation also checks the current query so an older rendered item cannot navigate after input changes. Dropping the palette cancels its pending task; an already running synchronous scan may finish off-thread but cannot publish to the closed palette.
- `search-background-annotation.png` verifies user-name results. `search-background-navigate.png` verifies helper navigation at 0x1040. In the 5,001-function fixture, `search-background-large.png` navigates to inventory_4999 at 0x402390, matching the binary's symbol table. These functional checks are not a latency benchmark.
- `search-background-empty.png` verifies no-match feedback. Stock Escape behavior clears a nonempty query first; a second Escape closes the palette and restores program focus. Subsequent Down selects 0x1001 without adding history (`search-background-dismissed.png`).
- Build, all 31 workspace tests, formatting and warnings-denied workspace Clippy pass. Two opt-in live-engine tests were excluded.

Layout reset verification:

- Reset now uses dock movement APIs, retaining existing panel entities. Explorer panels move left, Context/pseudocode move right, and program/other working panels move to center tabs. Missing Explorer/Context roles get new panels; existing queries and bindings remain intact.
- `reset-preserved.png` starts from a program moved into the left dock, Explorer in the center, and a closed Context dock. Reset restores their default positions and opens Context. Program navigation, selection, graph camera and ID match exactly; Explorer retains its collapsed Functions group.
- `reset-working-baseline.session.json` and `reset-working-panels.session.json` contain identical working state for all five existing panels, including pseudocode and a legacy working panel. Comparing current serialized baselines avoids mistaking newly defaulted fields in old fixtures for reset changes.
- Layout code lives in `kirin-desktop/src/layout.rs`; domain, engine and storage layers remain independent of docking.
- Build, all 31 workspace tests, formatting and warnings-denied workspace Clippy pass. Two opt-in live-engine tests were excluded.

Previous-layout restore verification:

- During synchronous restore, registry builders reuse matching live panel handles. The old snapshot supplies arrangement only. A debug invariant checks that all current dock panel identities survive the load. The temporary reuse map is removed immediately afterward.
- `restore-current-navigation.png` resets a rearranged workspace, switches Graph to Linear, selects 0x1001, and restores the earlier arrangement. The program returns to the sidebar and Context returns to its closed state, while Linear and the newer selection remain intact.
- `restore-new-panel.png` duplicates a program after reset, then restores the older arrangement. Both program views survive with distinct stable IDs; the new view is kept in an additional center group.
- A unit test verifies closed-panel omission, duplicate suppression, active-tab adjustment and retained split sizes.
- Build, all 32 workspace tests, formatting and warnings-denied workspace Clippy pass. Two opt-in live-engine tests were excluded.

Source identification and startup restoration verification:

- `source-restoration-verified.png` restores a real binary with an inactive program tab. Explorer shows its functions and highlights helper and its memory region; linked pseudocode resolves helper. The serialized panel payloads, navigation history, bindings and IDs are unchanged.
- `source-restoration-menu.png` shows the program name and 0x401013 in the pseudocode source menu, with Follow this view checked. Pseudocode uses the same linked/pinned title suffixes as Explorer and Context.
- Build, all 32 workspace tests, formatting and warnings-denied workspace Clippy pass. Two opt-in live-engine tests were excluded. Captures use the private headless Wayland compositor.
- The discarded zgui experiment has been removed. GPUI Kit remains the desktop toolkit; the Cargo workspace contains no zgui dependencies or temporary migration target.

Graph responsiveness and toolbar placement verification:

- Graph layout now runs on the background executor using an immutable program snapshot. The panel holds the task handle, cancels superseded delivery, and checks the requested and current function/revision before publishing. A synchronous layout already executing on a worker can finish, but cannot publish after its task is replaced.
- Deferred center/reveal actions apply after geometry arrives. History restoration clears pending camera actions and fitting so saved navigation remains authoritative. `graph-background-restored.session.json` preserves the complete navigation and camera from `graph-keyboard-camera-before.session.json`.
- `presentation-right-wide.png` and `presentation-right-narrow.png` verify the right-aligned switch at 1440 and 480 pixels. `presentation-right-graph.png` verifies the moved Graph button and background layout render the function successfully.
- Build, all 32 workspace tests and warnings-denied Clippy pass. Two opt-in live-engine tests were excluded. These checks do not establish a large-graph latency benchmark.

Short-window graph verification:

- `graph-minimum-review.png` reproduces the overview footer consuming nearly all graph space at 320 × 320. `graph-minimum-compact.png` shows the reduced footer with both minimap and navigation help retained. The camera is not automatically reset on resize.
- The full overview remains available in taller windows. The help tooltip explains the viewport outline and keyboard/pointer controls in both layouts. Zoom buttons now have explicit accessible names and are disabled at 15% and 300%.
- Build, formatting and warnings-denied workspace Clippy pass.

Split-view selection verification:

- `graph-selection-stale-context.png` reproduces the mismatch: the left graph highlights 0x1012 while Context and Explorer still follow the right-hand helper at 0x1040.
- `graph-selection-current-context.png` repeats the click after the fix. Context shows 0x1012 and `ret`; Explorer highlights main and its containing region.
- Comparing saved sessions confirms the right-hand program is unchanged and both views retain identical Back/Forward histories. Selecting an instruction does not add a navigation visit.
- Build, all 32 workspace tests, formatting and warnings-denied workspace Clippy pass. Two opt-in live-engine tests were excluded.

Pinned-source closure verification:

- The application regression test closes a pinned source, opens another view of the same image, and verifies that the original selection and program snapshot remain pinned with the closed-source flag set. Reattaching the original source clears the flag; explicitly following active then resolves the other view.
- `pinned-source-closed.png` closes a live program through its panel menu. The pinned Explorer retains its inventory and filter, displays the source-closed message, and disables destination buttons. Groups remain expandable. Context also retains the prior selection.
- Build, all 33 workspace tests, formatting and warnings-denied workspace Clippy pass. Two opt-in live-engine tests were excluded.

Unavailable-panel recovery verification:

- `opaque-restore-input.json` contains two identical unavailable `vendor.findings` panels, each with an opaque schema and no numeric ID. Before the fix, reset followed by restore removed both (`opaque-restore-before.session.json`).
- The same actions now preserve both complete panel states exactly (`opaque-restore-after.session.json`), including their original payloads and separate tab instances. The live-panel identity invariant also passes during restore.
- A small renderer adapter delegates chrome to GPUI Kit and reuses live placeholders during arrangement restoration. Ordinary startup creates an unavailable-panel view; item 46 adds a descriptive title and stock Empty content. The temporary reuse map stores queues so identical opaque payloads are not collapsed into one instance.
- Regression tests cover duplicate opaque instances, removal of a closed instance, active-tab repair, and preservation of ordinary identified panels. Build, all 34 workspace tests, formatting and warnings-denied workspace Clippy pass; two opt-in live-engine tests were excluded.

Unavailable-panel presentation verification:

- `unavailable-panel-labelled.png` shows both unavailable tabs with their original panel type, plus a stock Empty explanation. The placeholder supplies no competing tab chrome or docking behavior.
- Repeating reset and restore keeps both original opaque payloads exactly equal to the input fixture. Presentation labels are not injected into provider-owned state.
- Build, formatting and warnings-denied workspace Clippy pass.

Keyboard panel movement verification:

- View → Move panel and command search invoke the same command. The modal uses stock Select controls, explicit accessible labels, and a fixed Move/Cancel footer. Sources include existing program, companion, pseudocode, welcome and unavailable panels; destinations include live panels and empty dock areas. Duplicate labels receive display ordinals without changing panel identity.
- `move-panel-keyboard-join.png` joins the program to Explorer's tab group using only command search, Tab and Return. `move-panel-keyboard-split.png` creates a split to the right of Explorer.
- `move-panel-empty-center.png` returns the program to the emptied center. `move-panel-empty-bottom.png` moves it into a newly created bottom dock. Destination docks open and the moved panel receives focus. The operation uses GPUI Kit's existing move/select APIs and does not reconstruct panel entities.
- Comparing all four saved sessions with the original proves that every panel's ID and complete working payload remain unchanged. `move-panel-cancel.session.json` equals the original complete layout after Escape.
- The initial 320 × 320 modal clipped its third picker. Stock small Select sizing and compact field spacing keep all three pickers and both footer actions visible (`move-panel-minimum-fixed.png`).
- Build, all 34 workspace tests, formatting and warnings-denied workspace Clippy pass. Two opt-in live-engine tests were excluded. Moving between windows still requires the unimplemented detached-window workflow.

UI component and styling verification:

- Private headless Wayland captures verify the single rounded palette frame (`ui-nits-palette.png`), search icon and monospace result address (`ui-nits-search.png`), and matching Explorer/program selection colors in dark and light themes.
- `ui-nits-graph.png` verifies switching through the stock TabBar. `ui-nits-data.png` verifies Graph is disabled for data and both the data entry and its containing region remain highlighted. The final Explorer rows retain small-button text at 24-pixel spacing.
- `ui-nits-minimum.png` verifies the Toolbar wraps and the right-aligned presentation tabs fit at 320 × 320. Keyboard-only activation of the Toolbar and presentation tabs was not established by these captures.
- Build, all 34 workspace tests, formatting and warnings-denied workspace Clippy pass. Two opt-in live-engine tests were excluded.

Presentation-tab keyboard verification:

- Before the fix, Right then Enter focused Graph but left Linear selected (`ui-nits-tabs-keyboard.png`); Right then Space successfully selected Graph (`ui-tabs-space.png`). The panel-wide Program key context intercepted Enter.
- Presentation and graph toolbars carry a ProgramControls context, excluded by listing shortcut bindings. The panel retains its outer focus handle so docking can recognize focus within toolbar controls. Right then Enter activates Graph (`ui-tabs-scoped-enter.png`); the stock TabBar owns focus movement and activation.
- Clicking the branch at 0x1007 and pressing Enter still follows its target to 0x1012 (`ui-listing-scoped-enter.png`). Both captures use the private headless Wayland compositor.
- Build, formatting and warnings-denied workspace Clippy pass.

Toolbar, menu bar, Explorer and panel-header verification:

- `ui-polish-final-light.png` and `explorer-hierarchy-dark.png` show the reduced padding, aligned text sizes, section separators, toolbar icons and muted wordmark. Additional Lucide assets are explicitly embedded alongside the toolkit defaults in `assets.rs`.
- `menubar-hover.png` opens File then moves to View without another click. `menubar-keyboard.png` moves from File to Edit with Right twice. `menubar-execute-find.png` invokes Find through Navigate with keyboard navigation. Menu snapshots reload only when command labels or availability change.
- `toolbar-icons-minimum.png` verifies both toolbars at 320 × 320. The graph row uses stock Toolbar and a monospace zoom percentage.
- `standalone-panel-drag-content.png` drags Explorer into a split; `standalone-panel-drag-tabs.png` drops it on the program header to form tabs. `program-panel-draggable.png` moves the non-closable program into the right region. All three saved sessions retain every original panel ID and complete working payload.
- `standalone-explorer-close.session.json` contains exactly one fewer panel and preserves every remaining panel payload. Stock region replacement handles last-panel removal and its lifecycle callbacks. The adapter checks that the region still contains only that panel before replacing it with an empty layout.
- `ui-polish-final-light.png` and `standalone-panel-drag-tabs.png` verify no close affordance on standalone or tabbed program views. Earlier `standalone-panel-close.png` predates the user's non-closable-program instruction and is not the final behavior.
- The headless pointer harness now supports interpolated drag gestures. Build, all 34 workspace tests and warnings-denied Clippy pass; two opt-in live-engine tests were excluded.

Fixed Explorer headers and maximized-panel verification:

- `explorer-sticky-large.png` scrolls through the 5,001-function fixture while Functions, Data, Annotations and Memory regions remain visible. Empty groups retain a zero-count header.
- `explorer-sticky-min-height.png` repeats the check at 720 × 320. Each header remains visible; content lists scroll within the space left beneath them. `explorer-sticky-short.png` verifies compact sections with the ordinary sample.
- `explorer-sticky-collapse-restore.png` collapses and reopens Functions after scrolling; its first visible entry remains inventory_0229. Each category owns its own scroll handle.
- `explorer-sticky-filter.png` filters to inventory_4999 and navigates to 0x402390 with Enter, retaining all four headers and their filtered counts.
- `zoomed-explorer-close-verified.png` opens Explorer's Zoom In menu action and closes the maximized Explorer. The program and Context remain in their original arrangement. Earlier End-key captures did not invoke Zoom In and are not evidence for that behavior.
- Build, formatting and warnings-denied workspace Clippy pass. Captures use the private headless Wayland compositor.

Explorer section scrollbar verification:

- Each section now uses the stock vertical scrollbar with a reserved gutter so its thumb does not cover addresses. `explorer-scrollbar-drag.png` drags Functions from the beginning to inventory_4368 while the other headers and Memory regions remain fixed. Build and Clippy pass.

Linear overview and revised program closure verification:

- The wordmark uses a 1-pixel gap between uppercase letters. Linear function rows have a shaded full-width band, top divider, semibold name and explicit FUNCTION marker. `linear-minimap-light.png` verifies these in the light theme.
- Program views are closable again at the user's explicit request, superseding the earlier non-closable policy and captures. `program-closable-again.png` closes the last program and verifies retained Explorer/Context source-closed behavior.
- The linear minimap shows semantic function/code/data/unknown/gap bands, a selected-row line and a draggable viewport with a visible grip. Track clicks, thumb dragging and wheel scrolling operate on the existing virtualized listing without changing its selection or adding navigation history.
- `linear-minimap-drag.png` scrolls the 5,001-function fixture to approximately inventory_2785; its saved session retains selection 0x401000 and empty history. `linear-minimap-track.png` clicks farther down to approximately inventory_3386. The latter uses the final pixel-bin aggregation, avoiding dense alpha stacking in the earlier drag capture.
- A cached application overview contains at most 2,048 bins, built from semantic runs without expanding undecoded rows. The sparse test includes a 1-TiB region and retains tiny function/data markers. Drawing merges bins to screen resolution. Selected-row lookup is cached until selection changes.
- Workspace tests passed; the subsequent interior-byte lookup fix passed all six domain tests. Build, formatting and warnings-denied workspace Clippy pass. Interior addresses now resolve to their containing instruction/data row, so navigation and minimap markers can reveal arbitrary selected bytes.

Minimap contrast adjustment:

- Unknown and unmapped spans no longer paint background bands. Code uses 12% foreground opacity; the viewport uses 6%, retaining its visible right-hand grip and selection marker. Function/data markers remain available.
- `minimap-muted-dark.png` and `minimap-muted-light.png` verify both themes in private headless Wayland captures. This changes paint styling only; cached bins and scrollbar interactions are unchanged.

Context tab styling:

- Details and References now use the stock small segmented TabBar, with equal-width tabs and accessible labels. This matches the program presentation switch without the former rectangular tab strip. `context-tabs-segmented.png` and `context-tabs-segmented-light.png` verify Details and References in dark/light themes.

Pane header typography:

- All built-in pane titles share the UI font at the toolkit extra-small size and medium weight. Binding status, pseudocode function names, and unavailable status use regular weight and the muted theme color. Titles truncate within the stock header; docking controls and header heights retain their existing layout. The same title renderer is used by dock tabs and drag previews.
- `pane-typography-dark.png` verifies Explorer, Program, and Context at 1440×1000; `pane-typography-light.png` verifies the narrower 1000×700 layout in light appearance. Both were inspected after capture in private headless Wayland. Build, formatting, and warnings-denied desktop Clippy pass.

Decompiler pane:

- Renamed the visible pane and its commands from Pseudocode to Decompiler. New panes open as central tabs; existing saved placements remain intact. Reset Layout groups it with the central documents.
- Enabled the toolkit C/Rust/Go syntax backends and uses the engine's output language. Removed the inset editor border and excessive padding; code keeps its indentation and scrolls horizontally. Line numbers, Find and Copy Function are available. Mapped-instruction navigation reveals the originating Program tab.
- Warnings live behind a small toolbar icon with a count tooltip and a scrollable non-modal popover. They no longer consume editor height. See decompiler-warning-popover.png, decompiler-warning-dismiss.png and decompiler-search.png for the final UI; earlier decompiler-main-tab.png still shows the superseded warning disclosure row.

Window frames and Preferences:

- Client-decorated floating windows use an 8-pixel default radius; custom themes can provide window_radius (including zero). Root backgrounds, the titlebar and the bottom status bar follow the toolkit's per-corner radii so tiled edges remain square. Client decoration and transparent window backgrounds are requested explicitly.
- Preferences is a focused, parented native Dialog. Its draggable custom header has a single Close control and no minimize/maximize buttons. The extra close button alongside the toolkit's automatic controls is gone. Window resizing remains available at the frame.
- `window-rounded.png` verifies all outer corners of a floating main window. `preferences-dialog.png` verifies the rounded, centered dialog and one close button. `preferences-dialog-closed.png` verifies an attempted click on the covered main window did not change its selection and closing Preferences restores the main window. Build, formatting and warnings-denied desktop Clippy pass.
- The private Wayland harness supports floating windows and client decorations. Its older border-none rule forces server decoration; use --floating or --client-decorations when checking application-drawn corners.
- The Decompiler search button is right-aligned; `decompiler-search-right.png` verifies opening search and matching text there.

Preferences Escape and Lume:

- Preferences has a window-scoped Escape action and an initial focus handle; Escape removes only the Preferences window. `preferences-escape.png` and `preferences-escape-search.png` verify dismissal immediately after opening and after keyboard focus traversal.
- Added Lume to the starter catalog using Daniel Fry's published palette, with lavender controls, rose registers/operators, sky functions, peach types, sage strings, honey numbers and italic muted comments. The MIT notice is included beside the theme assets and linked in agents/docs/themes.md. `themes/lume/linear.png` verifies the palette, sidebar/listing selection and assembly syntax using isolated preferences.
- All three theme tests pass; build, formatting and warnings-denied desktop Clippy pass.

### Linked decompiler cursor and minimap region labels

Decompiler cursor motion now selects a mapped instruction in its resolved source view without transferring focus, revealing another tab, or adding navigation history. A current instruction already mapped to the cursor line is retained; otherwise the first mapped address is used. Listing selection moves the decompiler caret to a mapped line and reveals it. Unmapped lines, stale results, closed sources, and pinned snapshots do not drive selection. The explicit Instructions menu remains available for many-to-many mappings.

Headless Wayland checks against `/usr/bin/ab`: `target/ui/decompiler-sync-listing.png` selects `0x7187` and reveals line 44; `target/ui/decompiler-sync-cursor.png` clicks line 43 and selects `0x7154` with the editor still focused. These checks cover the linear listing; graph centering uses the existing program selection reveal path.

Minimap region names are cached with the immutable overview at their listing row. Muted labels suppress vertical collisions and shorten long names in the middle; selection and viewport marks remain above the labels. `target/ui/minimap-region-labels.png` verifies sample `.text` and `.rodata` labels. Workspace tests, formatting, build, and warnings-denied Clippy pass.

### Minimap overlay and address contrast

The linear minimap is absolutely positioned over the listing's right edge, with a 78%-opaque theme background and translucent label backplates. It no longer consumes listing width or draws a separating border. Its hitbox blocks clicks through to covered rows; eight pixels at the bottom remain available for the horizontal scrollbar. Linear and Graph addresses use 65% opacity of the muted foreground.

`target/ui/minimap-overlay-dark.png` verifies underlying text and selection remain visible through the overlay at 1000×700. `target/ui/minimap-overlay-light-scroll.png` verifies clicking the overlay scrolls the listing while preserving selection at 0x1000. Build, formatting and warnings-denied workspace Clippy pass. Persistent selection across virtualized rows remains separate open work.

### Analysis diagnostics placement

Program analysis notes now live behind a compact toolbar warning icon next to Linear/Graph, rather than a permanent multiline row above the listing or graph. The bounded, scrollable popover keeps each diagnostic separate and closes with Escape. `analysis-notes-closed.png`, `analysis-notes-open.png`, and `analysis-notes-dismissed.png` verify the behavior with `/usr/bin/ls`. Build, formatting and warnings-denied workspace Clippy pass.

Startup decoding still uses a 64-KiB-per-executable-region budget. Selecting an incompletely decoded known function now requests its instructions on a background worker, updates the listing and CFG, and saves the expanded analysis cache. A toolbar spinner indicates pending work. Unknown code outside known functions still needs manual disassembly and function discovery support.

### Selection, warnings, and status segments

Lume uses its lavender accent for selection and active-list fills, accounting for the toolkit's selection opacity cap. Program-analysis and decompiler warning icons use the active theme's warning color. The status bar separates the binary name, architecture, and monospace virtual address with borders, and puts status messages in a segment at the right edge.

Background activity now has a separate status-bar segment with a spinner and descriptive message. It includes Explorer updates, decompilation, incremental decoding, and classification composition. These operations do not expose completion totals. Explorer retains its previous rows during refresh; decompiler refresh messages no longer occupy a row above its text. `status-activity-pending.png` captures an actual decompile delayed by a test wrapper.

All six starter themes now use a distinct accent background for context-menu interaction. Previously accent and popover backgrounds were identical, hiding both hover and keyboard selection. `themes/lume/menu-highlight.png` and `themes/latte/menu-highlight.png` verify the selected item against dark and light menu backgrounds.

### Explorer spacing and empty dock cleanup

Explorer section containers have a four-pixel gap matching the panel padding, including collapsed and empty categories. This replaces the earlier expanded-list-only padding, which left collapsed headers crowded. Closing the sole side panel removes its dock instead of installing an empty, width-preserving tab group; layout-change handling also removes side docks emptied through other group actions. The center remains available for opening another program.

Linear address gutters are 72/128 pixels for 32/64-bit addresses, byte previews reserve 180 pixels, and column gaps are eight pixels. This moves instruction text 56 pixels left for the sample without reducing the existing eight-byte preview or sixteen-byte raw rows. `spacing-compact.png` and `closed-side-groups.png` verify spacing and full-width expansion after closing both side groups in headless Wayland.

Further byte-column tightening:

- The ordinary byte column is now 140 pixels with six-byte previews and six-pixel inter-column gaps. Instruction text starts 44 pixels farther left. Longer instructions/data retain a visible ellipsis; the byte inspector and Copy bytes still expose full contents. Unclassified rows retain all sixteen bytes. The horizontal width estimate uses the shared byte-column width.
- `compact-byte-column.png` and `compact-byte-column-real.png` verify the sample and `/usr/bin/ab`, including six-byte instructions and longer ellipsized encodings. Build and warnings-denied desktop Clippy pass.

### Panel linking simplification

Panels have two linking states. Linked follows the active program in the same window; focusing ordinary controls keeps that source. Unlinked retains the current selection and analysis snapshot. Clicking a header Link/Unlink icon toggles the state. Its short tooltip and the single panel-menu action say “Link to program” or “Unlink from program”. Existing fixed-view layouts normalize to Linked once their active program context is ready; saved pinned snapshots retain their contents as Unlinked.

Seven focused context/navigation tests pass, including legacy restoration, source activation, freezing, relinking and window transfer. Viewed headless Wayland captures in `linking-simplified/`: `menu.png` shows the two choices, `unlinked.png` keeps Explorer at main while the program and linked Context move to helper, and `relinked.png` restores that saved snapshot then links Explorer to helper. The saved sessions confirm the frozen selection and subsequent active-program binding.

The later header-toggle interaction is verified in `linking-toggle/`: `unlinked-by-icon.png` freezes Explorer with one icon click and exposes “Link to program”; `relinked-by-icon.png` reconnects it with another click and exposes “Unlink from program”. `decompiler/unlinked-by-icon.png` keeps helper visible while the program moves to `_start`. `decompiler/draft-toggle-disabled.png` shows the shortened tooltip and confirms clicking the disabled icon during a name draft leaves its binding linked and the draft intact. Saved sessions confirm each binding transition.

## Empty workspace and recent files (2026-11-27)

Normal launch with no available program now shows a full-width welcome screen with Open binary, recent files and short navigation/annotation guidance. Empty Explorer/Context panes are hidden until a binary opens. Closing the last program view returns to this screen; opening a recent file restores a source-backed program view and focuses the listing. Existing companion layout stays available for reopening.

Recent paths are stored separately from project knowledge and workspace layout, deduplicated in most-recent-first order, and limited to 12. Clear removes history without touching binaries or annotations. A missing recent file retains its row and produces the ordinary dismissible open error with Retry. Session restoration with missing source metadata cannot silently create a sample program. Explicit `--sample` remains for testing; normal menus and command search no longer offer source-less sample views.

Private headless Wayland captures: `target/ui/welcome-new/fresh.png`, `target/ui/welcome-narrow/fresh.png`, and `target/ui/welcome-lifecycle/{opened,closed,reopened,missing}.png`. The close/reopen captures use an actual ELF fixture. Focused tests cover recent-history persistence/order/limits, source extraction from old layouts, and rejecting restoration without an available source.


Preferences layout and custom-theme folder (2026-11-27):

- Reduced the initial Preferences height from 520 to 400 pixels and removed the extra bottom inset. Shortened the Program view descriptions so all three controls fit at the default size.
- Replaced the custom-theme path block with Open themes folder and Reload themes buttons. Folder creation runs off-thread, creation failures appear inline, and GPUI opens the resulting directory with the system file manager. The path remains available as a tooltip.
- Private headless Wayland captures under `target/ui/preferences-compact/` verify Appearance, Program view and a 700-pixel-wide display. A private `xdg-open` recorder verified the folder was created and passed as the exact path without opening the user's file manager. Build and all-target desktop Clippy pass.
