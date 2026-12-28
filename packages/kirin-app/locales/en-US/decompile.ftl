## Decompiler edits and the warnings under decompiled code. $address is a hexadecimal address.
## $name is the name of a variable, function, or symbol in the decompiled code. $error and
## $detail are reasons, which can come from the decompiler engine.

edit-cancelled = Edit cancelled
decompiled-code-unparsed = The decompiled code could not be parsed
prototype-example = Write a prototype, such as long walk(struct Node *list)
declaration-example = Write a declaration, such as struct Node *list
field-deleted = The field no longer exists
name-used-by-function = That name is already used by this function
name-used-by-global = That name is already used by a function or global that this function refers to
comment-invalid = The comment is longer than 64 KiB or contains a null character

## Edits that the user makes in the decompiled code.

decompile-variable-changed = The variable changed after you started editing. Edit it again.
decompile-comment-variable-not-found = The variable for this comment could not be found in the decompiled code
decompile-type-not-structure = The type is no longer a structure
decompile-split-declined = The decompiler cannot split this variable here
decompile-union-field-missing = The union has no such field
decompile-union-field-declined = The decompiler cannot use that union field here
decompile-enumeration-member-missing = The enumeration has no member for this value
decompile-display-declined = The decompiler cannot show this constant that way
decompile-declaration-gone = The declaration is no longer in the decompiled code
decompile-function-needs-name = The function needs a name
decompile-variable-not-retypable = The type of this variable cannot be changed
decompile-prototype-unadopted-type = Adopt { $name } (or replace it with a known type such as void *) before changing the return type or parameter list
decompile-declaration-unadopted-type = Adopt { $name } before using it in a declaration
decompile-field-name-invalid = Field names are C identifiers, such as next or flags_2
# $owner is the name of a structure or union.
decompile-field-name-taken = { $owner } already has a field named { $name }
decompile-function-name-invalid = Enter a name without surrounding spaces or control characters
decompile-local-name-invalid = Enter a name without spaces or control characters
decompile-reference-not-found = This reference could not be found in the current function
decompile-name-used-by-reference = Another reference in this function already uses that name
decompile-language-not-editable = Names cannot be edited in this output language
decompile-edit-outside-field = Only the name, comment, or declaration that you are editing can change
decompile-name-one-line = A name must stay on one line

## Following a name or number in the decompiled code. $name is the text that was followed.

decompile-ambiguous-name =
    { $count ->
        [one] One place is named { $name }. Choose it with Go to or find in program.
       *[other] { $count } places are named { $name }. Choose one with Go to or find in program.
    }
decompile-name-at-unmapped = { $name } is at { $address }, which is not mapped
decompile-name-unknown = No function or data in this program is named { $name }

## Warnings under the decompiled code.

decompile-saved-name-unidentified = The saved name “{ $name }” was not applied, because its variable can no longer be identified
decompile-saved-type-unidentified = The saved type of “{ $name }” was not applied, because its variable can no longer be identified
decompile-saved-type-not-shown = The saved type of “{ $name }” was not applied, because the variable does not appear in the decompiled code
decompile-saved-name-not-applied = The saved name “{ $name }” was not applied: { $error }
decompile-saved-name-not-shown = The saved name “{ $name }” was not applied, because the variable does not appear in the decompiled code
decompile-saved-function-name-not-applied = The saved function name was not applied: { $error }
decompile-saved-symbol-name-not-applied = The saved name at { $address } was not applied: { $error }
decompile-comment-unplaced = The comment at { $address } is not shown, because no decompiled statement comes from that address. It is still saved in the project.
decompile-local-comment-unplaced = The saved comment on { $name } could not be placed in the decompiled code
# $value is a hexadecimal number.
decompile-constant-member-missing = The constant { $value } at { $address } is shown as a number, because its enumeration no longer has a member for it
# $function is the name of the called function.
decompile-signature-type-deleted = The saved signature of { $function } uses a deleted type, so calls to { $function } are decompiled without that signature
decompile-call-signature-type-deleted = The call signature at { $address } uses a deleted type, so the call is decompiled without it
# $reason explains which parts of the type were left out, in English.
decompile-type-approximated = The decompiler receives an approximation of { $name }: { $reason }
decompile-annotations-not-applied = The decompiler did not apply the saved edits: { $error }
decompile-local-names-not-applied = The saved variable names were not applied: { $error }
decompile-local-comments-not-applied = The saved variable comments were not applied: { $error }
# $bytes is a number of bytes, and $range is a range of addresses such as 0x1000–0x1040.
decompile-unclassified-bytes =
    { $bytes ->
        [one] The function includes 1 unclassified byte at { $range }. The decompiler reads it as code.
       *[other] The function includes { $bytes } unclassified bytes at { $range }. The decompiler reads them as code.
    }
# $more is the number of other ranges.
decompile-unclassified-ranges =
    { $more ->
        [one] The function includes { $bytes } unclassified bytes at { $range } and 1 other range. The decompiler reads them as code.
       *[other] The function includes { $bytes } unclassified bytes at { $range } and { $more } other ranges. The decompiler reads them as code.
    }

## Edits that the decompiler declined. $detail is the reason from the engine, in English.
## $variable is the name of a variable, and $declaration is C code.

decompile-declined-type = The decompiler did not apply the type { $name }: { $detail }
decompile-declined-local-name = The decompiler did not apply the name { $name } for { $variable }: { $detail }
decompile-declined-comment = The decompiler did not apply the comment at { $address }: { $detail }
decompile-declined-local-type = The decompiler did not apply the type “{ $declaration }” for { $variable }: { $detail }
decompile-declined-signature = The decompiler did not apply the signature “{ $declaration }”: { $detail }
decompile-declined-signature-at = The decompiler did not apply the signature “{ $declaration }” at { $address }: { $detail }
decompile-declined-global-type = The decompiler did not apply the type “{ $declaration }” at { $address }: { $detail }
decompile-declined-global-name = The decompiler did not apply the name “{ $name }” at { $address }: { $detail }
decompile-declined-split = The decompiler did not apply the split at { $address }: { $detail }
# $union is the name of a union type.
decompile-declined-union-field = The decompiler did not apply the field of { $union } forced at { $address }: { $detail }
# $names is the names of enumeration members, used when $format is "names".
decompile-declined-display =
    { $format ->
        [hex] The decompiler did not show the constant at { $address } in hexadecimal: { $detail }
        [decimal] The decompiler did not show the constant at { $address } in decimal: { $detail }
        [octal] The decompiler did not show the constant at { $address } in octal: { $detail }
        [binary] The decompiler did not show the constant at { $address } in binary: { $detail }
        [character] The decompiler did not show the constant at { $address } as a character: { $detail }
       *[names] The decompiler did not show the constant at { $address } as { $names }: { $detail }
    }
decompile-declined-call-signature = The decompiler did not apply the call signature “{ $declaration }” at { $address }: { $detail }

## Decompiler failures.

# $function and $address are hexadecimal addresses.
decompile-flow-unmapped = The code at { $function } leads to { $address }, outside mapped memory, so it probably is not a function. Check that it starts at code and uses the right instruction set, or delete the function.
decompile-flow-unmapped-thumb = The code at { $function } (decoded as Thumb) leads to { $address }, outside mapped memory, so it probably is not a function. Check that it starts at code and uses the right instruction set, or delete the function.
decompile-flow-unmapped-arm = The code at { $function } (decoded as ARM) leads to { $address }, outside mapped memory, so it probably is not a function. Check that it starts at code and uses the right instruction set, or delete the function.
# $detail is the last line of the error from the decompiler engine, in English.
decompile-engine-detail = Decompiler: { $detail }
