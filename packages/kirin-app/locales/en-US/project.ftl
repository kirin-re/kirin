## Projects and their files.

# $error is the reason, which can come from SQLite or the operating system.
project-unreadable = The project could not be read: { $error }
project-has-no-program = The project contains no program
project-for-other-program = The project is for a different program
# Another edit changed the project while a form was open.
project-changed-reopen-form = The project changed. Reopen this form.
project-changed-retry = The project changed. Try again.
# $error is the reason, which can come from SQLite or the operating system.
project-not-created = The project could not be created: { $error }
project-not-saved = The project could not be saved: { $error }
# $file is the path of the file that the user opened.
project-not-a-project = { $file } is not a Kirin project: { $error }
project-older-version = This project was saved by an older version of Kirin. Import the binary again.
# $error is the reason from the JSON reader, in English.
project-import-settings-invalid = The import settings of the project are invalid: { $error }
project-archive-members-invalid = The archive members of the project are invalid: { $error }
project-analysis-options-invalid = The analysis options of the project are invalid: { $error }
# $id is the content identity of a file, such as sha256:…
project-file-unavailable = A file that the program reads is not available ({ $id })
project-missing-file = The project is missing a file that it needs
project-missing-file-of = The project is missing a file that it needs ({ $id })
project-identity-invalid = The project is damaged: a file identity is invalid
project-file-not-unpacked = A file of the project could not be unpacked: { $error }
project-file-damaged = A file embedded in the project is damaged: { $error }
project-analysis-file-not-added = A file that the analysis read could not be added to the project: { $error }
project-program-not-added = The program could not be added to the project: { $error }
project-program-last = A project must keep at least one program.
project-program-not-removed = The program could not be removed from the project: { $error }
project-file-not-added = The file could not be added to the project: { $error }
# Name of a program in a project when its file name is unknown.
project-program-name = program
project-untitled = Untitled project
project-no-home-folder = Kirin could not find your home folder, where it keeps working copies

## Files that the user chooses. $file is a path.

file-unreadable = { $file } could not be read: { $error }
file-empty = { $file } is empty
recent-unsupported = The list of recent projects was saved by another version of Kirin and could not be read
