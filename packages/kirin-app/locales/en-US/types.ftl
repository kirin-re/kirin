## Types: debug info, completion of type names, and structures built from uses.

# $error describes where the C text of the debug info failed to parse.
debug-types-unreadable = The types of the debug info could not be read: { $error }
debug-dwarf-off = No debug info was read, because DWARF is turned off in Analysis options
# $name is the file name of a debug file, such as program.pdb.
debug-file-not-found = No debug info was read, because { $name } was not found beside the program
debug-supplementary-missing = The supplementary debug file { $name } was not found

## Completion of type names. Each note describes a built-in type name such as u32 or size_t.

type-note-unsigned = unsigned
type-note-signed = signed
type-note-float = floating point
type-note-character = character
type-note-boolean = boolean
type-note-void = no value. Use void * for an untyped pointer.
type-note-untyped-pointer = untyped pointer (void *)
type-note-unsigned-pointer-sized = unsigned, pointer-sized
type-note-signed-pointer-sized = signed, pointer-sized
type-note-utf16-character = UTF-16 character
type-note-unsigned-int = unsigned int
type-note-pointer = pointer
# $encoding is a text encoding, such as UTF-8.
type-note-string = NUL-terminated { $encoding }
# Kinds of type besides the C keywords struct, union, enum, and typedef.
type-kind-opaque = opaque
type-kind-function = function
type-kind-built-in = built-in
# $size is a hexadecimal number.
type-size-hex = { $size } bytes
# $note is one of the notes above.
type-size-note =
    { $size ->
        [one] 1 byte, { $note }
       *[other] { $size } bytes, { $note }
    }

## Structures built from how the decompiled code uses a pointer. $variable is the name of a
## variable in the decompiled code.

# $function is the name of the decompiled function.
type-uses-none = { $function } does not read or write through { $variable } at a constant offset
# Description of a new structure.
type-uses-comment = Created from how the decompiled code uses a pointer
type-uses-not-structure = { $name } is not a structure
# $offset is a hexadecimal offset. $read and $field_type are C types, and $field is a field name.
type-uses-conflict = { $offset }: read as { $read }, but { $field } is { $field_type }
# Description of a type that the decompiler recovered. $name is its name in the decompiler.
type-recovered-comment = Recovered by the decompiler as { $name }

## Problems in C text that the user imports or types. $name is a name in the C text.

# $line and $column are numbers, and $message is one of the problems below.
c-error-at = line { $line }:{ $column }: { $message }
c-function-macro-skipped = line { $line }: function-like macro { $name } skipped
c-macro-skipped = line { $line }: macro { $name } skipped
c-include-not-followed = line { $line }: #include is not followed. Import the included header as well, or run a preprocessor first.
# $directive is a preprocessor directive, such as #ifdef.
c-directive-ignored = line { $line }: { $directive } ignored
c-unterminated-comment = Unterminated comment
c-invalid-number = Invalid number { $number }
c-invalid-character-literal = Invalid character literal
c-unexpected-character = Unexpected character “{ $character }”
c-unexpected-name = Unexpected name { $name } in a type
c-unexpected-token = Unexpected “{ $token }”
c-unknown-type = Unknown type { $name }
c-declared-opaque = { $name } is used but not defined, so it is imported as an opaque type
# $expected is a punctuation mark, such as ;, and $found is the text found in its place.
c-expected-punctuation = Expected “{ $expected }”, found “{ $found }”
c-expected-punctuation-at-end = Expected “{ $expected }”, found the end
c-expected-name = Expected a name
c-variable-skipped = Variable { $name } is not a type and was skipped
c-initializer = Initializers are not supported
c-defined-twice = { $name } is defined twice
c-expected-type = Expected a type
c-array-length = Array length out of range
c-unexpected-in-declarator = Unexpected text inside a declarator
# $keyword is struct or union.
c-expected-record = Expected a { $keyword } name or body
c-unterminated-record = Unterminated { $keyword } { $name }
c-expected-member = Expected a member name
c-bit-field-width = Bit field width must be 0 to 64
c-enum-type = The type of an enumeration must be an integer
c-expected-enum = Expected an enum name or body
c-expected-enumerator = Expected an enumerator
c-division-by-zero = Division by zero
c-unknown-constant = Unknown constant { $name }
c-expected-number = Expected a number
