## Problems with a type definition. $name is the name of a type, field, or member.

type-problem-invalid-type-name = The name must be a C identifier. Use letters, digits, and _, and do not start with a digit or use a C keyword
type-problem-duplicate-type-name = Another type is already named { $name }
type-problem-zero-size = Size must be at least 1 byte
type-problem-invalid-field-name = “{ $name }” is not a valid field name
type-problem-duplicate-field = Duplicate field name { $name }
type-problem-contains-itself = { $name } can contain itself only through a pointer
type-problem-union-offset = Union members start at offset 0
type-problem-bit-field-type = Bit fields need an integer or enum type
# $start and $end are bit numbers, and $bytes is the size of the field.
type-problem-bits-out-of-range =
    Bits { $start }..{ $end } do not fit in { $bytes ->
        [one] 1 byte
       *[other] { $bytes } bytes
    }
# $end and $size are hexadecimal offsets.
type-problem-past-end = { $name } ends at { $end }, past the end of the type at { $size }
# $other is the name of the earlier field, and $offset is a hexadecimal offset.
type-problem-overlap = { $name } overlaps { $other } at { $offset }
type-problem-enum-size = Enumerations are 1, 2, 4, or 8 bytes
type-problem-invalid-name = “{ $name }” is not a valid name
type-problem-duplicate-member = Duplicate member { $name }
type-problem-alias-of-itself = { $name } cannot be an alias of itself

## Reasons that a type has no size.

type-size-recursive = Type contains itself
type-size-void = void has no size
type-size-function = A function has no size. Only a pointer to it has one
type-size-named-function = { $name } is a function. Only a pointer to it has a size
# $id is the number of a type that was deleted.
type-size-missing-type = Type #{ $id } no longer exists
type-size-unknown = { $name } has no known size
type-size-too-large = Array is too large

## Problems with the spelling of a data type, such as u32[4].

data-type-unknown = Unknown type “{ $name }”. Use u8–u64, i8–i64, f32, f64, ptr, string, or utf16, and add [N] for an array.
data-type-unknown-or-user-type = Unknown type “{ $name }”. Use u8–u64, i8–i64, f32, f64, ptr, string, utf16, or one of your types, and add [N] for an array.
data-type-array-length = Array length must be a positive number, such as u32[16]
data-type-invalid-identity = Invalid type identity

## Problems with the settings of a raw image.

raw-image-unsupported-target = This architecture is not supported for raw images
raw-image-empty-file = The file is empty
raw-image-no-regions = Add a memory region
raw-image-no-executable-region = Mark at least one memory region as executable
raw-image-unnamed-region = Enter a name for every memory region
raw-image-empty-region = Memory regions must not be empty
raw-image-file-bytes-exceed-region = A region cannot read more bytes from its file than its length
raw-image-volatile-file-bytes = Only zero-filled memory regions can be volatile
raw-image-source-unavailable = The file of a memory region is unavailable
raw-image-outside-file = Region bytes must lie within the file
raw-image-outside-address-space = A memory region ends past the address space of the architecture
raw-image-overlap = Memory regions must not overlap
raw-image-entry-not-executable = The entry point must be in an executable region with bytes from a file.
raw-image-entry-misaligned = The entry point is not aligned for the instruction set.

## Errors of the project database.

# $detail is the error text of SQLite, in English.
project-error-database = Database error: { $detail }
# $detail is the error text of the operating system.
project-error-file = File error: { $detail }
project-error-not-a-project = The file is not a project of this version of Kirin
project-error-nothing-to-undo = No project edit to undo
project-error-nothing-to-redo = No project edit to redo
project-error-history-conflict = The undo history does not match the current project
project-error-duplicate-key = The edit changes the same value twice
project-error-unqualified-namespace = Extension namespaces must contain a dot, such as example.findings
# $detail is the error text of the JSON parser, in English.
project-error-payload = Invalid extension data: { $detail }
# $id is the content identity of a file, such as sha256:…
project-error-missing-source = The project has no source file { $id }
project-error-source-size-mismatch = The size of a source file does not match its bytes
project-error-source-too-large = The source file is too large
project-error-missing-file-name = A project file needs a name
project-error-revision-exhausted = The project has reached its maximum number of revisions
