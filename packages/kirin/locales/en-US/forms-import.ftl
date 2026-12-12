# Importing files, recovering unsaved changes, and exporting signatures.

form-program-analyzing = The program is being analyzed
form-import-nothing-to-add = There is nothing to add to the project

# Question of where an import goes. $file is a file name, and $project is the title of the project
# of the window.
form-import-target-title = Import { $file }
form-import-target-description = This window holds { $project }. Add { $file } to it, or import it into a new window as a project of its own.
form-import-target-add = Add to { $project }
form-import-target-new-window = New window

# Choosing the members of a static library to import. $file is the file name of the library.
form-archive-title = Import members of { $file }
form-archive-description = This is a static library. The members you choose are imported into one project, each in its own view.
form-archive-filter = Filter members…
form-archive-no-match = No member matches this filter.
form-archive-members = Members
form-archive-selected = { $selected } of { $total } selected
form-archive-not-object = Not an object file
form-archive-none-chosen = Choose at least one member to import.
# $member is the name of a member of the library, and $error says why it could not be loaded.
form-archive-member-failed = { $member }: { $error }

# Recovery of unsaved changes after Kirin stopped.
form-crash-title = Kirin quit unexpectedly
# $ago says how long ago Kirin stopped, such as "2 hours ago". $more counts the crash reports
# saved after this one.
form-crash-description =
    Kirin stopped { $ago } because of an internal error. A crash report was saved on this computer and was not sent anywhere.{ $more ->
        [0] {""}
        [one] {" "}One more report was saved since then.
       *[other] {" "}{ $more } more reports were saved since then.
    }
# $message is the error message of the crash, in English.
form-crash-description-message =
    Kirin stopped { $ago } because of an internal error: { $message }. A crash report was saved on this computer and was not sent anywhere.{ $more ->
        [0] {""}
        [one] {" "}One more report was saved since then.
       *[other] {" "}{ $more } more reports were saved since then.
    }
form-crash-copy-report = Copy report
form-crash-show-report = Show report
form-recover-title = Recover unsaved changes
form-recover-description = These projects had unsaved changes when Kirin stopped. Recover opens a project with those changes, still unsaved.
form-recover-later = Projects that you do not recover or discard are offered again next time.
# $place is the path of the project file, and $ago says how long ago it changed, such as
# "2 hours ago".
form-recover-detail = { $place } · changed { $ago }
form-recover-discard-confirm = Discard project?
form-recover-recovered = Recovered
form-recover-discarded = Discarded

# Exporting signatures from File ▸ Export.
form-export-flirt-title = Export FLIRT signatures
form-export-fid-title = Export Function ID database
form-export-no-named-functions = There are no named functions to export. Name some functions first.
# $file is the name of the file being written.
form-export-running = Exporting { $file }…
form-export-failed = Could not export { $file }: { $error }
# Summary of an export. $written, $skipped, and $alike count functions. $kind is "flirt" or "fid".
# $folder is "yes" if the file is in the signature folder, where later analyses find it.
form-export-done =
    { $written ->
        [one] Exported 1 function to { $file }
       *[other] Exported { $written } functions to { $file }
    }{ $skipped ->
        [0] {""}
        [one] . 1 function was { $kind ->
            [flirt] too short or too variable
           *[fid] too short
        }
       *[other] . { $skipped } functions were { $kind ->
            [flirt] too short or too variable
           *[fid] too short
        }
    }{ $alike ->
        [0] {""}
        [one] . 1 function was left out as identical
       *[other] . { $alike } functions were left out as identical
    }{ $folder ->
        [yes] . Later analyses match against it.
       *[no] { $skipped ->
            [0] { $alike ->
                [0] {""}
               *[other] .
            }
           *[other] .
        }
    }
