## Edits that the user makes to the project, such as names, comments, types, and
## classifications. $address is a hexadecimal address.

address-not-mapped = { $address } is not mapped
address-not-mapped-here = This address is not mapped
name-too-long = Names can be at most 128 characters and cannot contain control characters
text-too-long = The text is longer than 64 KiB
file-changed-import-again = The file changed. Import it again.
no-function-starts-here = No function starts here
unknown-instruction-set = Unknown instruction set
select-mapped-range = Select a range of mapped bytes with no gaps
type-deleted = The type no longer exists
# $error is the reason from the JSON reader, in English.
knowledge-memory-layout-invalid = The saved memory layout is invalid: { $error }

## Functions, disassembly, and data.

knowledge-function-start-unmapped = The function start is not mapped
knowledge-function-end-before-start = A function must end after its start
knowledge-disassembly-not-executable = Disassembly needs an executable memory region
knowledge-disassembly-exists = Disassembly already starts here
knowledge-no-range = Select at least one range
# $length and $unit are sizes in bytes, and $data_type is a data type such as u32.
knowledge-data-not-divisible = { $length } bytes cannot be divided into { $data_type } items of { $unit } bytes
# $array is an array type such as u8[4096].
knowledge-data-too-many-items = This would create { $count } separate items. Define an array such as { $array } instead.
knowledge-utf16-odd-length = A UTF-16 string needs an even number of bytes

## Edits in the decompiled code.

decompiled-function-changed = The decompiled function changed. Try again.
variable-not-found = The variable could not be found in the decompiled code
variable-ambiguous = More than one variable matches in the decompiled code
name-used-by-local = This name is already used by another variable or argument in this function
knowledge-already-split = This value is already split from its variable
knowledge-comment-other-variable = The comment does not match this variable
knowledge-comment-exists = This variable already has a saved comment
knowledge-saved-comment-stale = The saved comment of this variable no longer matches the decompiled code, so it cannot be edited
knowledge-saved-name-stale = The saved name of this variable no longer matches the decompiled code, so it cannot be edited
knowledge-several-saved-names = This variable has more than one saved name
# Kirin saves data with each edit of a variable that identifies the variable later.
knowledge-evidence-too-large = The edit cannot be saved, because the data that identifies the variable is larger than 64 KiB
knowledge-parameter-name-invalid = Parameter names must be C identifiers

## Types.

# $language is a programming language, such as C++.
knowledge-debug-type-read-only = { $name } comes from the { $language } debug info of the program and cannot be edited. The decompiler reads that debug info directly.
# $user is the name of the type that refers to the type $name.
type-in-use = { $name } is used by { $user }. Change or delete { $user } first.
type-in-use-unnamed = This type is used by { $user }. Change or delete { $user } first.
knowledge-resized-data-overflow = The resized data would extend past the end of the address space
knowledge-type-has-no-size = This type has no size to apply
# $other is the address of the data that would be overlapped.
knowledge-typed-data-overlap = Typed data at { $address } would overlap data at { $other }
knowledge-typed-data-unmapped = Typed data at { $address } would extend past mapped memory
