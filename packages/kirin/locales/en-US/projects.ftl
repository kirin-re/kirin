# Opening, saving, and editing projects.

project-busy-reopen-form = The project is busy. Reopen this form.
project-edit-lost-on-quit = Kirin quit before the edit was saved
project-open-dialog-title = Open project
project-save-dialog-title = Save project
# Name of the file type in the file picker.
project-file-filter = Kirin projects

## Questions about unsaved changes

# $project is the name of a project.
workspace-unsaved-title = Save changes to { $project }?
workspace-unsaved-body = Your changes are lost if you do not save them.
# Asked when the user closes the last view of a project.
workspace-unsaved-last-view = This is the project's last open view. Your changes are lost if you do not save them.
# Asked after the last view of a project has closed.
workspace-unsaved-closed-last-view = That was the project's last open view. Your changes are lost if you do not save them.
workspace-unsaved-quit-title = Save changes to { $project } before quitting?
workspace-unsaved-quit-title-many =
    { $count ->
        [one] Save changes to { $count } project before quitting?
       *[other] Save changes to { $count } projects before quitting?
    }
# $first and $second are names of projects.
workspace-unsaved-quit-body-two = { $first } and { $second } have unsaved changes. Your changes are lost if you do not save them.
# $others is the number of further projects with unsaved changes.
workspace-unsaved-quit-body-more =
    { $others ->
        [one] { $first }, { $second }, and one other project have unsaved changes. Your changes are lost if you do not save them.
       *[other] { $first }, { $second }, and { $others } other projects have unsaved changes. Your changes are lost if you do not save them.
    }

## Opening projects

workspace-project-already-open = That project is already open
workspace-project-open-in-other-window = That project is already open in another window
workspace-file-already-open = That file is already open
workspace-file-open-in-other-window = That file is already open in another window
# $project is the name of a project or a file.
workspace-open-failed = Could not open { $project }
