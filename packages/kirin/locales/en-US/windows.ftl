# Messages of the About and Memory regions windows.

about-version = Version { $version }
about-description = A graphical workbench for static analysis and reverse engineering.
# Kuna is the analysis engine. $version is its version tag.
about-engine = Powered by Kuna ({ $version })

# Title of the Memory regions window. $program is the name of the program.
memory-title = Memory regions: { $program }
# The file of the program, as a choice of the file from which a region reads. $name is a file name.
memory-program-file = { $name } (program)
memory-reopen-program = Reopen the program to edit its memory regions
memory-restore-loader-layout = Restore loader layout
memory-restore-loader-layout-tip = Discard all region edits for this program
memory-saved-hint = Edits are saved to the project. The file is never changed.

# Title of the Follow target window, which lists the targets of an address. $program is the name
# of the program.
targets-title = Follow target: { $program }
