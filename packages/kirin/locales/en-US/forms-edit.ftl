# Forms that rename and comment items and fields, and that change the type of a local or the
# signature of a call.

# Messages that several forms share.

# Rename…, Edit comment…, and Edit function comment…

# $item is the name of the item, or its address if it has no name.
form-annotation-rename-title = Rename { $item }
form-annotation-comment-title = Comment on { $item }
form-annotation-function-comment-title = Function comment on { $item }
# $program is the name of the program, and $address is a hexadecimal address.
form-annotation-subject = { $program } at { $address }
form-annotation-name-hint = Only your project changes. Clear the field to remove the name.
form-annotation-comment-hint = Only your project changes. Clear the field to remove the comment.

# Renaming and commenting a field of a structure or union. $owner is the name of the type, and
# $field is the name of the field.
form-field-rename-title = Rename field { $owner }.{ $field }
form-field-type-title = Change type of { $owner }.{ $field }
form-field-comment-title = Comment on { $owner }.{ $field }
form-field-name = Field name
form-field-hint = This changes the type itself, so every item and function that uses it changes too.

# Changing the type of a local variable, and overriding the signature of one call.

# $local is the name of the variable in the decompiled code.
form-signature-type-title = Change type of { $local }
# $address is the hexadecimal address of the call.
form-signature-call-title = Override call signature at { $address }
form-signature-type-placeholder = Type, such as struct Node * or u32[4]
# The C declaration of a function, as a noun.
form-signature-prototype = Prototype
form-signature-type-hint = Use a built-in type such as u32 or char *, or one of your types such as struct Node *. The decompiler uses it the next time it runs.
form-signature-call-hint = Only this call uses these arguments and return type. This is useful for a call through a pointer or with variable arguments. The name in the prototype is ignored.
form-signature-use-decompiler-type = Use the decompiler's type
form-signature-remove-override = Remove override
