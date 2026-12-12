## Editing the memory regions of a program.

memory-region-overflow = The region extends past the end of the address space
memory-split-outside = The split address must be inside the region
memory-merge-not-adjacent = Only adjacent regions in one address space can be merged
memory-merge-different-backing = These regions get their bytes from different kinds of sources and cannot be merged
memory-primary-space-empty = Keep at least one region in the primary address space
memory-region-name-invalid = Enter a region name of at most 256 bytes with no control characters
memory-address-space-invalid = Enter an address space name without spaces or control characters
memory-region-length-invalid = The region length must not be zero and must fit in the address space
memory-regions-overlap = Regions in the same address space must not overlap
memory-file-bytes-invalid = The bytes from the file must fit in the region and in the file
memory-binary-unavailable = This region reads from the binary, which is not available. Import it again.
memory-file-offset-too-large = The file offset is too large
# $size and $end are hexadecimal numbers.
memory-file-too-short = The file is { $size } bytes long, but this region reads up to offset { $end }
