# The decompiler panel.

# Tab title of the decompiler panel. $function is the name of the decompiled function.
decompiler-title = Decompiler: { $function }
decompiler-code = Decompiled code
# Accessible name of the list of type names offered while typing a declaration.
decompiler-type-suggestions = Types

## Status

decompiler-no-function-selected = No function selected
decompiler-no-function-selected-detail = Select an address inside a function to decompile it.
decompiler-marked-unclassified = Marked unclassified
decompiler-marked-unclassified-detail = These bytes are marked unclassified, so they are not decompiled. Disassemble them to treat them as code again.
# $key is the keyboard shortcut of the Disassemble command.
decompiler-marked-unclassified-detail-key = These bytes are marked unclassified, so they are not decompiled. Disassemble them ({ $key }) to treat them as code again.
decompiler-not-in-function = Not in a function
decompiler-not-in-function-detail = This code is not part of a function. Create a function where it starts to decompile it.
# $key is the keyboard shortcut of the Create function command.
decompiler-not-in-function-detail-key = This code is not part of a function. Create a function where it starts ({ $key }) to decompile it.
decompiler-binary-unavailable = Binary unavailable
decompiler-binary-unavailable-detail = Import the binary again to decompile this function.
decompiler-failed = Decompilation failed
decompiler-preview = This code is not part of a function, so it is shown as a preview. Create a function at its start to edit it.
# $key is the keyboard shortcut of the Create function command.
decompiler-preview-key = This code is not part of a function, so it is shown as a preview. Create a function at its start ({ $key }) to edit it.
decompiler-refreshing = Refreshing…
# $status is a short status title, such as "Decompilation failed".
decompiler-previous-code-shown = { $status }. The previous code is shown.
decompiler-decompiling = Decompiling…
decompiler-refreshing-activity = Refreshing… The previous code is shown until it finishes.
decompiler-decompiling-function = Decompiling function…

## Toolbar

decompiler-refresh = Refresh decompilation
decompiler-refresh-tooltip = Decompile this function again
# Label of the output language button when no language is known.
decompiler-language = Language
decompiler-language-chosen = Output language chosen for this function
decompiler-language-automatic = Output language (automatic, chosen from the program)
decompiler-language-menu = Decompile this function as
decompiler-language-c = C (also for C++)
decompiler-recovered-types =
    { $count ->
        [one] 1 recovered type
       *[other] { $count } recovered types
    }
decompiler-recovered-types-to-adopt =
    { $count ->
        [one] 1 recovered type to adopt
       *[other] { $count } recovered types to adopt
    }
decompiler-edit-statement-comment = Edit statement comment
decompiler-edit-statement-comment-tooltip = Add or edit statement comment
decompiler-warnings = Decompiler warnings
decompiler-copy-function = Copy function
decompiler-copy-function-tooltip = Copy decompiled function
decompiler-find = Find in decompiled code
# Tooltip of the button that opens the search bar.
decompiler-find-short = Find

## Search bar

# $index is the number of the current match. $total is the number of matches.
decompiler-match-position = { $index } of { $total }
decompiler-matches-found = { $total } found
decompiler-previous-match = Previous match
decompiler-next-match = Next match
decompiler-close-search = Close search

## Edit bar

decompiler-editing-comment = Editing comment
decompiler-editing-prototype = Editing prototype
# $declaration is the declaration being edited, as C code.
decompiler-editing-declaration = Editing { $declaration }
# $structure is the name of a structure. $field is the name of one of its fields.
decompiler-renaming-field = Renaming field { $structure }.{ $field }
# $engine is the name of a structure that the decompiler recovered, such as struct_2. $structure
# is the name of the project type that adopting it creates or uses.
decompiler-adopting-field = Renaming field { $engine }.{ $field }, which adopts { $engine } as { $structure }
decompiler-renaming = Renaming { $name }
decompiler-saving-declaration = Saving declaration…
decompiler-saving-comment = Saving comment…
decompiler-saving-symbol-name = Saving symbol name…
decompiler-saving-field-name = Saving field name…
decompiler-saving-function-name = Saving function name…
decompiler-saving-local-name = Saving local name…

## Identifier menu

decompiler-rename-identifier = Rename identifier
decompiler-rename = Rename { $name }
# $variable is the name of a local variable or parameter.
decompiler-change-type-of = Change type of { $variable }…
# $structure is the name of the structure that $variable points to.
decompiler-fill-structure = Fill { $structure } from the uses of { $variable }
decompiler-create-structure = Create structure from the uses of { $variable }
decompiler-split-variable = Split out as new variable
# Submenu that chooses how a constant is shown.
decompiler-display-as = Display as
decompiler-display-hexadecimal = Hexadecimal
decompiler-display-decimal = Decimal
decompiler-display-octal = Octal
# The number base 2.
decompiler-display-binary = Binary
decompiler-display-character = Character
decompiler-display-enumeration = Enumeration
# $value is a hexadecimal number.
decompiler-no-enumeration-member = No enumeration has a member with the value { $value }
# $union is the name of a union type.
decompiler-force-union-field = Force { $union } field
# $name is the name of a function or global variable.
decompiler-go-to = Go to { $name }
decompiler-show-references-to = Show references to { $name }…
decompiler-go-to-declaration = Go to declaration
# Opens the Types window at a type. $name is the name of the type.
decompiler-edit-type = Edit type { $name }…
# $field is the name of a field of a structure or union.
decompiler-field-type = Change type of field { $field }…
decompiler-field-comment = Comment on field { $field }…
decompiler-edit-named-function = Edit function { $name }…
decompiler-override-call-signature = Override call signature…

## Edits

# $failure is a sentence such as "Could not split the variable". $error is the reason.
decompiler-edit-failed = { $failure }: { $error }
decompiler-splitting-variable = Splitting variable…
decompiler-split-variable-failed = Could not split the variable
decompiler-forcing-union-field = Forcing union field…
decompiler-force-union-field-failed = Could not force the union field
decompiler-changing-constant-display = Changing how the constant is shown…
decompiler-change-constant-display-failed = Could not change how the constant is shown
decompiler-no-fields-found = No fields were found
decompiler-create-structure-failed = Could not create the structure: { $error }
decompiler-fill-structure-failed = Could not fill the structure: { $error }
decompiler-fill-report =
    { $added ->
        [0] No new fields were added. Every access matches an existing field.
        [one] Added 1 field
       *[other] Added { $added } fields
    }
# $list is the list of accesses, separated by semicolons.
decompiler-fill-report-conflicts =
    { $added ->
        [0] No new fields were added.
        [one] Added 1 field.
       *[other] Added { $added } fields.
    } { $conflicts ->
        [one] 1 access does not match an existing field: { $list }.
       *[other] { $conflicts } accesses do not match existing fields: { $list }.
    }

## Recovered types

decompiler-recovered-by-decompiler = Recovered by the decompiler
# $ours is the name of an existing type. $engine is the name that the decompiler gave the type. $size is a hexadecimal number of bytes.
decompiler-use-type = Use { $ours } for { $engine } ({ $size } bytes)
# $users lists the variables that use the type, separated by commas.
decompiler-use-type-users = Use { $ours } for { $engine } ({ $size } bytes, used by { $users })
decompiler-adopt-type = Adopt { $engine } as { $ours } ({ $size } bytes)
decompiler-adopt-type-users = Adopt { $engine } as { $ours } ({ $size } bytes, used by { $users })
decompiler-adopt-type-failed = Could not adopt the type: { $error }
