## Program view: the listing, the graph, and their previews. $address is a hexadecimal address.

program-view-nothing-mapped = The program has no mapped memory
program-view-several-targets = This has more than one target. Choose a reference.
program-view-no-target = Nothing to follow here
program-view-target-unmapped = The target is not mapped

# Shown after a label in the listing. $sources is a list of hexadecimal addresses that refer to it.
listing-label-sources = from { $sources }
# A row of repeated padding bytes. $byte is a hexadecimal byte, and $size is a size such as
# "12 bytes".
listing-padding-byte = Padding: { $byte } × { $size }
# A row of repeated padding instructions. $mnemonic is an instruction, such as nop.
listing-padding-code = Padding: { $mnemonic } × { $count } · { $size }
listing-bytes-unavailable =
    { $total ->
        [one] { $unavailable } of 1 byte unavailable
       *[other] { $unavailable } of { $total } bytes unavailable
    }
# $end is the hexadecimal address where the unmapped range ends.
listing-unmapped =
    { $count ->
        [one] Unmapped to { $end } (1 byte)
       *[other] Unmapped to { $end } ({ $count } bytes)
    }
listing-more-references =
    { $count ->
        [one] +1 more
       *[other] +{ $count } more
    }
listing-reference-count =
    { $count ->
        [one] 1 reference
       *[other] { $count } references
    }
# Title of a block in the graph that has no name.
graph-block = Block { $address }

## Kinds of reference from one address to another. They are nouns, shown in the References panel
## and in previews.

# A read of the memory at the address.
reference-kind-read = Read
# A write to the memory at the address.
reference-kind-write = Write
# An instruction takes the address as a value.
reference-kind-address = Address
# Data contains a pointer to the address.
reference-kind-pointer = Pointer
reference-kind-call = Call
reference-kind-branch = Branch
reference-kind-conditional-branch = Conditional branch
reference-kind-direct-target = Direct target
# $mnemonic is the instruction, such as bl.
reference-kind-direct-target-of = Direct target ({ $mnemonic })
# A reference to a place inside the selected item. $kind is one of the kinds above, and $offset is
# a hexadecimal offset such as +0x8.
reference-kind-offcut = { $kind } (offcut { $offset })
