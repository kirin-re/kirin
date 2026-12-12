# Messages of the memory region editor, which the Memory regions window and the raw import wizard
# share.

region-split-ellipsis = Split…
region-merge-with-next = Merge with next
# $space is the name of an address space, such as "ram".
region-address-space = Address space: { $space }
# An overlay address space is an extra space that analysis does not cover.
region-overlay-space = Overlay space: { $space } (not analyzed)
# Number of bytes of a region that come from its file.
region-from-file = From file
# Number of bytes of a region that read as zero, or a region whose bytes all read as zero.
region-zero-filled = Zero-filled
region-mmio-registers = MMIO registers
region-no-bytes = No bytes available
region-count =
    { $count ->
        [one] 1 region
       *[other] { $count } regions
    }
region-new = New region
region-create = Create region
region-save = Save region
# Title of the page that edits a region. $name is the name of the region.
region-edit-title = Edit region: { $name }
region-split = Split region
# Title of the page that splits a region in two. $name is the name of the region.
region-split-title = Split region: { $name }
region-split-at = Split at (hex)
region-split-hint = Both parts keep these permissions. Merge them to undo.
region-start-hex = Start (hex)
region-length-hex = Length (hex)
region-file-offset-hex = File offset (hex)
region-length-from-file-hex = Length from file (hex)
region-zero-past-file = Bytes past the file length read as zero.
region-mmio-hint = Memory-mapped I/O. The decompiler keeps every read and write of this region.
region-back-without-saving = Back without saving
# Label of the field that chooses the file from which a region reads its bytes.
region-file = File
region-add-file-tip = Add another file to the project so that regions can read from it
# Choices for where the bytes of a region come from.
region-backing-file = File
region-backing-mmio = MMIO
region-backing-unavailable = Unavailable
# Legend of the memory map. Each entry names the strongest permission of the regions of its color.
region-legend-executable = Executable
region-legend-writable = Writable
region-legend-read-only = Read-only
region-legend-unavailable = Unavailable
region-map-hover = Hover over the map to identify a region
region-map-finish-editing = Finish editing before selecting another region.
region-map-click = Click to select a region. Gaps are unmapped.
region-memory-map = Memory map
region-select-hint = Select a region.
# The file of the program, as a choice of the file from which a region reads.
region-original-file = Original file
# A file that the project no longer contains. $id is a short identifier of the file.
region-missing-file = Missing file { $id }
# Default name of a region that the user creates.
region-default-name = New region
region-split-none-selected = Select a region to split
region-split-address-not-hex = Enter the split address in hexadecimal
region-start-not-hex = Enter the start address in hexadecimal
region-length-not-hex = Enter the length in hexadecimal
region-file-offset-not-hex = Enter the file offset in hexadecimal
region-length-from-file-not-hex = Enter the length from the file in hexadecimal
