# Names of undo steps. They follow "Undo" and "Redo" in menus and tooltips (e.g. "Undo rename
# local variable"), so they start in lowercase.

action-unknown = edit
action-edit-name = edit name
action-edit-comment = edit comment
action-edit-function-comment = edit function comment
action-edit-local-comment = edit local comment
action-rename-local = rename local variable
action-edit-prototype = edit prototype
action-edit-local-declaration = edit local declaration
action-change-local-type = change local variable type
action-clear-local-type = clear local variable type
action-split-variable = split variable
action-force-union-field = force union field
action-clear-union-field = clear forced union field
action-override-call-signature = override call signature
action-remove-call-signature = remove call signature override
action-display-constant = change constant display
action-disassemble = disassemble
action-edit-memory-blocks = edit memory regions
action-restore-memory-layout = restore loader layout
action-disassemble-bytes = disassemble bytes
action-undefine-bytes = undefine bytes
action-define-data = define data
action-restore-analysis = restore automatic analysis
action-create-function = create function
action-edit-function = edit function
action-delete-function = delete function
action-restore-function = restore analyzed function
action-decompile-automatic = decompile in the automatic language
action-decompile-as = decompile as { $language }
action-use-type = use type { $name }
action-adopt-type = adopt type { $name }
action-add-type = add type
action-create-type = create type { $name }
action-duplicate-type = duplicate { $name }
action-delete-type =
    { $untyped ->
        [0] delete type { $name }
        [one] delete type { $name } and untype 1 item
       *[other] delete type { $name } and untype { $untyped } items
    }
action-edit-type = edit type { $name }
action-rename-type = rename type to { $name }
action-resize-type = resize { $name }
action-describe-type = describe { $name }
action-truncate-type = truncate { $name }
action-pack-type = pack { $name }
action-edit-type-as-c = edit { $name } as C
action-edit-types-as-c = edit { $count } types as C
action-import-types =
    { $count ->
        [one] import 1 type from { $source }
       *[other] import { $count } types from { $source }
    }
action-fill-type = fill { $name } from { $function }
action-add-field = add field { $name }
action-move-field = move field { $name }
action-retype-field = change type of field { $name }
action-rename-field = rename field { $from } to { $to }
action-comment-field = comment field { $name }
action-add-member = add member { $name }
action-edit-member = edit member { $name }
action-remove-item = remove { $name }
action-remove-fields =
    { $count ->
        [one] remove 1 field
       *[other] remove { $count } fields
    }
action-remove-members =
    { $count ->
        [one] remove 1 member
       *[other] remove { $count } members
    }
# The changes that one command of an extension made. $command is the label of the command, such as
# "Comment on callers", and $extension is the name of the extension. Unlike the other actions, the
# label keeps the capitalization that the extension gave it.
action-run-extension = { $command } ({ $extension })
