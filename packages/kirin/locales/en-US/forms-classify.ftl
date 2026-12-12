# Change type… and the classification edits of the listing.

form-already-automatic = These bytes already use automatic analysis.
form-replace-code-title = Replace code with data?
form-replace-code-description =
    { $count ->
        [one] The selection covers 1 instruction. Defining data removes it. You can undo this.
       *[other] The selection covers { $count } instructions. Defining data removes them. You can undo this.
    }

# Titles of Change type…. $start, $end, and $address are hexadecimal addresses.
form-change-type-ranges-title =
    { $count ->
        [one] Change type: 1 range
       *[other] Change type: { $count } ranges
    }
form-change-type-range-title = Change type: { $start }–{ $end }
form-change-type-address-title = Change type: { $address }

# Previews of what Change type… defines. $type is a C type, such as "u32" or "struct Node".
# $unit, $rest, $start, and $end are hexadecimal numbers. $fields is the number of fields of a
# structure or union, and 0 for other types.
form-type-preview-terminated = { $type } extends through its terminator.
form-type-preview-items =
    { $count } × { $type } ({ $unit } bytes each){ $fields ->
        [0] {""}
        [one] {" · "}1 field
       *[other] {" · "}{ $fields } fields
    }
form-type-preview-items-rest =
    { $count } × { $type } ({ $unit } bytes each){ $fields ->
        [0] {""}
        [one] {" · "}1 field
       *[other] {" · "}{ $fields } fields
    }. The last { $rest } bytes stay unclassified.
form-type-preview-item =
    { $type }: { $unit } bytes, { $start }–{ $end }{ $fields ->
        [0] {""}
        [one] {" · "}1 field
       *[other] {" · "}{ $fields } fields
    }
form-type-range-hint = Items of this type fill the selection. A string fills it as one item.
form-type-item-hint = Defines one item. A string extends through its terminator.
form-type-placeholder = u32, ptr, string, u8[16], or a type such as Node[4]
form-type-undo-hint = Changes can be undone. Source bytes are not modified.
# $size is a hexadecimal number of bytes.
form-new-structure = New structure of { $size } bytes
form-new-structure-tooltip = Create an empty structure the size of the selection, apply it to the selection, and open it for editing
