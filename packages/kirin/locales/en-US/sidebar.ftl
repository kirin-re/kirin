# The bound panels: Inventory, Context, and References.

panels-no-program-open = No program open
panels-no-program-open-detail = Import a binary to explore its contents.
panels-program-unavailable-detail = Reopen its program or choose Follow program view.

## Inventory

inventory-filter = Filter Inventory…
inventory-indexing = Indexing program…
inventory-updating = Updating Inventory…
inventory-no-matches-detail = Try a different name or address.
# $group is the title of a group with its count, such as "Types (12)".
inventory-expand-group = Expand { $group }
inventory-collapse-group = Collapse { $group }
inventory-edit-memory-regions = Edit memory regions
inventory-edit-types = Edit types
# Button in a group header that opens the editor of the group, as a verb.
inventory-edit-button = Edit
inventory-edit-types-ellipsis = Edit types…
inventory-edit-memory-regions-ellipsis = Edit memory regions…
inventory-expand-all-sections = Expand all sections
inventory-collapse-all-sections = Collapse all sections
inventory-new-structure = New structure
inventory-new-union = New union
inventory-new-enumeration = New enumeration
inventory-new-typedef = New typedef
# $kind is the C keyword of a type kind: struct, union, enum, typedef, function, or opaque.
inventory-edit-type =
    { $kind ->
        [struct] Edit structure…
        [union] Edit union…
        [enum] Edit enumeration…
        [typedef] Edit typedef…
       *[other] Edit type…
    }
inventory-copy-type =
    { $kind ->
        [struct] Copy structure as C
        [union] Copy union as C
        [enum] Copy enumeration as C
        [typedef] Copy typedef as C
       *[other] Copy type as C
    }
inventory-delete-type =
    { $kind ->
        [struct] Delete structure
        [union] Delete union
        [enum] Delete enumeration
        [typedef] Delete typedef
       *[other] Delete type
    }
# Accessible name of an Inventory entry. $name is a symbol name. $address is a hexadecimal address.
inventory-go-to = Go to { $name } at { $address }
inventory-go-to-selected = Go to { $name } at { $address }, contains current selection
inventory-name-not-saved-busy = The project is busy, so the name was not saved.

## Context

# $start and $end are hexadecimal addresses.
context-selected-range =
    { $length ->
        [one] { $start }–{ $end }, 1 byte
       *[other] { $start }–{ $end }, { $length } bytes
    }
context-selected-ranges =
    { $ranges ->
        [one] 1 range
       *[other] { $ranges } ranges
    }, { $length ->
        [one] 1 byte
       *[other] { $length } bytes
    }
# Heading of the function that contains the selection.
context-function = Function
context-linkage = Linkage
# The selection is outside every memory region.
context-unmapped = Unmapped
# Start address of the instruction that contains the selection.
context-starts-at = Starts at
# Heading of the data item at the selection, as a noun.
context-data = Data
context-edit-name = Edit name
context-edit-comment = Edit comment
context-no-annotations = No name or comment at this address.
# Heading of the facts about the program.
context-program = Program
# The file name of the program.
context-image = Image

## References

# $address is a hexadecimal address outside every memory region.
references-address-unmapped = { $address } (unmapped)
references-footer = { $incoming } incoming, { $outgoing } outgoing
references-footer-filtered =
    { $total ->
        [one] { $shown } of 1 reference
       *[other] { $shown } of { $total } references
    }
references-none = No references
references-none-detail = Nothing refers to this address directly.
references-no-matches = No matching references
references-filter = Filter references…

## Stack frame

stack-frame-no-program = No program open
stack-frame-no-program-detail = Open a program to inspect its stack frame.
stack-frame-no-function = No function selected
stack-frame-no-function-detail = Move the cursor into a function to see its stack frame.
stack-frame-no-source = Binary file unavailable
stack-frame-no-source-detail = The binary file is needed to decompile this function's stack frame.
stack-frame-loading = Loading stack frame…
stack-frame-failed = Stack frame unavailable
stack-frame-empty = No stack variables
stack-frame-empty-detail = This function has no stack-allocated variables or parameters.
stack-frame-col-offset = Offset
stack-frame-col-size = Size
stack-frame-col-type = Type
stack-frame-col-name = Name
stack-frame-bar-hover = Hover a slot to inspect its offset and type.
stack-frame-bar-summary = { $size } frame ({ $slots } { $slots ->
        [one] slot
       *[other] slots
    })
stack-frame-footer-count = { $count } { $count ->
        [one] stack slot
       *[other] stack slots
    }

## Call graph
call-graph-fit = Fit
call-graph-center = Center
call-graph-empty = No function selected
call-graph-empty-detail = Move the cursor into a function to see its call graph.
call-graph-laying-out = Laying out call graph…
call-graph-role-caller = caller
call-graph-role-callee = callee
call-graph-role-both = caller / callee
