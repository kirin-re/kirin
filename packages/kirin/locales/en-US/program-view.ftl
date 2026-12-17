# The program view: its linear listing, graph, minimap, and listing menu.

## Listing menu

listing-unmapped-address = Unmapped address
listing-copy-selected-bytes = Copy selected bytes
listing-copy-bytes = Copy bytes
listing-copy-bytes-too-large = Copy bytes (selection is over 64 KiB)
listing-copy-selected-rows = Copy selected rows
listing-copy-selected-rows-too-large = Copy selected rows (selection is too large)
listing-copy-instruction = Copy instruction
listing-copy-data = Copy data
# $size is a formatted size, such as "16 bytes".
listing-collapse-padding = Collapse padding ({ $size })
listing-expand-padding = Expand padding ({ $size })
listing-collapse-array = Collapse array
listing-collapse-structure = Collapse structure
listing-collapse-union = Collapse union
listing-expand-array = Expand array
listing-expand-structure = Expand structure
listing-expand-union = Expand union
# Opens a list of the targets to choose from.
listing-follow-target-ellipsis = Follow target…
# $target is a hexadecimal address.
listing-follow-target = Follow target → { $target }
listing-follow-target-unmapped = Follow target → { $target } (unmapped)
listing-follow-target-title = Follow target
listing-follow-target-filter = Filter targets…
listing-follow-target-empty = No matching targets
# $incoming and $outgoing are the numbers of references to and from the address.
listing-show-references = Show references… ({ $incoming } in, { $outgoing } out)
listing-decompile = Decompile
listing-disassemble-selection = Disassemble selection
listing-undefine-selection = Undefine selection
# Submenu of the function at the cursor.
listing-function-menu = Function
listing-rename-field = Rename field…
listing-field-type = Change field type…
listing-field-comment = Field comment…
listing-edit-type = Edit type…
listing-retry-function-decoding = Retry function decoding
# Data types in the "Define data" submenu.
listing-define-byte = Byte (u8)
listing-define-word = Word (u16)
listing-define-dword = Dword (u32)
listing-define-qword = Qword (u64)
listing-define-pointer = Pointer
listing-define-string = String
# $encoding is the name of a text encoding, such as UTF-8.
listing-define-encoded-string = { $encoding } string

## Listing

# Shown after the size of a function in its heading, in a list of facts separated by "·".
listing-does-not-return = does not return
# Button on a listing row that lists the references of the row.
listing-references-button = References ({ $count })
listing-show-references-count =
    { $count ->
        [one] Show 1 reference
       *[other] Show { $count } references
    }
listing-minimap-scroll-to-selection = Scroll to selection
listing-minimap-hide = Hide minimap
listing-copy-too-large = The selection is too large to copy. Select at most 4,096 listing rows and 1 MiB of text.
listing-no-mapped-target = No mapped target here
listing-no-more-locations = No more locations in this direction
listing-no-control-flow = No control flow is decoded here

## Program view toolbar and notices

listing-previous-location = Previous location
listing-next-location = Next location
listing-show-graph = Show the control flow of this function
listing-decoding-functions = Decoding functions
listing-analysis-notes = Analysis notes
listing-analysis-notes-description = Show how much of this program was analyzed and what went wrong
# Label of the switch between the linear listing and the graph.
listing-presentation = Presentation
# The linear listing, as opposed to the graph.
listing-linear = Linear
listing-graph = Graph
listing-show-linear = Show the linear listing
listing-rep-assembly = Assembly
listing-rep-pcode = P-Code
listing-representation-tooltip = Switch instruction representation between Assembly and P-Code
# $error is the reason why lifting P-Code failed.
listing-pcode-failed = Could not lift P-Code: { $error }
listing-pcode-no-source = The source file is not available to lift P-Code.
# $error is a reason from the analysis.
listing-analysis-failed = Analysis failed: { $error }
listing-skip-analysis = Skip analysis for this program and label it by hand
listing-not-analyzed = This program has not been analyzed, so its listing is unclassified.

## Restoring a program view

listing-project-never-saved = The project of this program was never saved. Import the binary again.
# $project is the path of a project file.
listing-program-not-in-project = { $project } no longer contains this program.
# $error is the reason why the program could not be loaded. $project is the path of a project file.
listing-reopen-project = { $error } Open { $project } again with File → Open project…
listing-import-to-create-view = Import a binary to create a program view.

## Graph

# $kind is the kind of flow along an edge, as the analysis names it (e.g. true, false, jump, or
# fallthrough). $destination is a hexadecimal address.
graph-edge-tooltip =
    { $kind ->
        [true] True → { $destination }
        [false] False → { $destination }
        [jump] Jump → { $destination }
        [fallthrough] Fall through → { $destination }
       *[other] { $kind } → { $destination }
    }
graph-follow-edge =
    { $kind ->
        [true] Follow true edge to { $destination }
        [false] Follow false edge to { $destination }
        [jump] Follow jump to { $destination }
        [fallthrough] Follow fall-through edge to { $destination }
       *[other] Follow { $kind } edge to { $destination }
    }
# Title of the small map of the whole graph.
graph-overview = Overview
graph-hide-overview = Hide overview
graph-fit-function = Fit function
graph-center-selection = Center selection
graph-toggle-overview = Toggle graph overview
graph-toggle-overview-tooltip = Show or hide the overview. Drag its header to move it.
graph-none-here = No control-flow graph here
graph-none-here-detail = Select an address inside a function to see its graph.
graph-laying-out = Laying out control flow…
