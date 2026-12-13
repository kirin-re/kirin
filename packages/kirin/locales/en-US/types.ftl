# Messages of the Types panel, which edits the data types of a program.

types-in-use-by-unknown = { $name } is used by another type. Change or delete that type first.
types-project-busy-or-closed = The project is busy or its program is closed.

types-import-c-ellipsis = Import C…
# Menu items for one type. $kind is the C keyword of the type: struct, union, enum, typedef,
# function, or opaque (a type with a name and a size but no fields).
types-rename-ellipsis =
    { $kind ->
        [struct] Rename structure…
        [union] Rename union…
        [enum] Rename enumeration…
        [typedef] Rename typedef…
        [function] Rename function type…
       *[other] Rename type…
    }
types-duplicate =
    { $kind ->
        [struct] Duplicate structure
        [union] Duplicate union
        [enum] Duplicate enumeration
        [typedef] Duplicate typedef
        [function] Duplicate function type
       *[other] Duplicate type
    }
types-copy-as-c =
    { $kind ->
        [struct] Copy structure as C
        [union] Copy union as C
        [enum] Copy enumeration as C
        [typedef] Copy typedef as C
        [function] Copy function type as C
       *[other] Copy type as C
    }
types-delete =
    { $kind ->
        [struct] Delete structure
        [union] Delete union
        [enum] Delete enumeration
        [typedef] Delete typedef
        [function] Delete function type
       *[other] Delete type
    }
types-pack-fields = Pack fields
# Tooltip of the Flags checkbox of an enumeration. "|" is the C bitwise OR operator.
types-flags-tip = Values combine members with |
# Accessible name of the switch between the Layout and C views of a type.
types-view = View
# The view that shows the fields of a type in a table.
types-layout = Layout
types-add-description = Add a description

types-none = No types yet
# "New" is the button that creates a type.
types-none-detail = Create one with New, or import a C header.
types-none-selected = No type selected
# A problem of one field of a type. $field is the field name, and $problem describes the problem.
types-field-problem = { $field }: { $problem }
# $problem describes the first problem of a type, and $count is the number of other problems.
types-problem-and-more = { $problem } ({ $count } more)
types-function-hint = Edit function signatures in the C view.
types-opaque-hint = An opaque type has a name and, optionally, a size. Give it fields in the C view.
# Number of types in the list of the Types panel.
types-count =
    { $count ->
        [one] 1 type
       *[other] { $count } types
    }
types-field-count =
    { $count ->
        [one] 1 field
       *[other] { $count } fields
    }
types-member-count =
    { $count ->
        [one] 1 member
       *[other] { $count } members
    }
# $from is the name of the type that the decompiler suggested.
types-adopted-from = Adopted from the decompiler's type { $from }
# $file is the name of a C header file.
types-imported-from = Imported from { $file }
types-imported-from-pasted-c = Imported from pasted C
types-imported-from-debug-info = Imported from debug info
types-edit-cell-hint = Start typing or double-click to edit a cell
# Label of the target type of a typedef.
types-aliases = Aliases
types-type-placeholder = Type, such as u32 or struct Node *
# A list of names followed by the number of names left out. $names is a comma-separated list.
types-list-and-more = { $names }, and { $count } more

types-import-c = Import C
# Shown beside the Import C title. $file is the name of a C header file.
types-import-origin = from { $file }
types-import-origin-pasted-c = from pasted C
types-import-origin-debug-info = from debug info
types-import-from-debug-info = From debug info…
types-import-from-debug-info-tip = Import the types defined in the program's debug info (DWARF or PDB)
types-open-header = Open header…
# Title of the file picker that opens a C header.
types-import-header = Import header
# $reason is an error from the file system.
types-file-unreadable = { $file } could not be read: { $reason }
types-debug-info-empty = The debug info contains no types
types-import-hint = Paste C declarations or open a header. Structures, unions, enumerations, typedefs, and prototypes are imported.
# $names lists the names of the types that the text defines.
types-import-summary =
    { $count ->
        [one] 1 type: { $names }.
       *[other] { $count } types: { $names }.
    }
# $names lists the types that replace existing types of the same name.
types-import-replaces = Replaces { $names }.
# $note is the first note of the C parser.
types-import-notes =
    { $count ->
        [one] 1 note: { $note }
       *[other] { $count } notes, first: { $note }
    }
types-preprocessor-hint = Kirin does not run a preprocessor, so preprocess headers that depend on macros first. An imported type replaces an existing type of the same name.

# $size is a size in hexadecimal bytes, such as "0x10".
types-truncate-title = Truncate { $name } to { $size } bytes?
# $fields lists the names of the fields.
types-truncate-description =
    { $count ->
        [one] 1 field no longer fits in { $size } bytes and will be removed: { $fields }. You can undo this.
       *[other] { $count } fields no longer fit in { $size } bytes and will be removed: { $fields }. You can undo this.
    }
types-truncate-remove =
    { $count ->
        [one] Remove field
       *[other] Remove { $count } fields
    }

# Context menu of the rows of the layout table. $count is the number of selected rows.
types-copy-fields-as-c =
    { $count ->
        [one] Copy field as C
       *[other] Copy { $count } fields as C
    }
types-copy-members-as-c =
    { $count ->
        [one] Copy member as C
       *[other] Copy { $count } members as C
    }
types-delete-fields =
    { $count ->
        [one] Delete field
       *[other] Delete { $count } fields
    }
types-delete-members =
    { $count ->
        [one] Delete member
       *[other] Delete { $count } members
    }
types-add-field = Add field
types-add-member = Add member
types-edit-cell = Edit cell

types-fields-selected =
    { $count ->
        [one] 1 field selected
       *[other] { $count } fields selected
    }
types-bar-hover = Hover over the bar to identify a field
# $undefined is the number of bytes, in hexadecimal, that no field covers.
types-bar-size-undefined = { $size } bytes, { $undefined } undefined
# Keep the C syntax "//" and "/* 0x10 */" as it is.
types-c-hint = // comments above a type describe it. /* 0x10 */ sets a field's offset.
# $name is the text that the user entered.
types-name-invalid = “{ $name }” is not a valid type name
types-text-empty = The text defines no types
# $size is the text that the user entered.
types-size-invalid = “{ $size }” is not a size
# $text is the text that the user entered.
types-offset-invalid = “{ $text }” is not an offset
types-value-invalid = “{ $text }” is not a value
types-field-needs-type = A field needs a type, such as u32 or struct Node *
types-field-needs-name = A field needs a name
types-member-needs-name = A member needs a name
types-add-field-placeholder = Add a field…
types-add-member-placeholder = Add a member…
# Accessible name of the text field that edits a cell of the layout table.
types-cell = Cell
# Accessible name of the rows of the layout table.
types-fields = Fields
