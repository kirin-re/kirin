# Analysis options dialog.

# $program is the name of a program.
form-analysis-options-title = Analysis of { $program }
form-analyze-title = Analyze { $program }
form-analyze-many-title = Analyze { $count } programs
form-analysis-intro = Analysis finds the code and data in the program. These settings also apply when you analyze again from the Analysis menu.
form-analysis-intro-analyzed = Apply changes how functions are named from now on. Reanalyze runs the whole analysis again.

form-analysis-entry-description = The address where analysis starts, in hexadecimal. If it is empty, analysis starts where you disassemble.
form-analysis-entry-reanalyze = Reanalyze to use the new entry point.
form-entry-point-invalid = Enter the entry point in hexadecimal.

form-analysis-debug = Debug information
form-analysis-debug-reading = Reading debug information…
form-analysis-no-debug = No debug information is available for this program.
form-analysis-no-debug-many = No debug information is available for these programs.
form-analysis-debug-reanalyze = Reanalyze to apply debug information changes.
form-analysis-dwarf-description = Import types, function signatures, and labels from the DWARF debug information of the program.
# $file is the name of a debug file.
form-analysis-debug-file-description = Import types, function signatures, and labels from { $file }.
form-analysis-pdb-missing = This program was linked with { $file }, which was not found beside it. Choose it to import its types, function signatures, and labels.
form-analysis-debug-file-missing = The debug information of this program is in a separate file, { $file }, which was not found. Install its debug package or choose the file.
form-choose-pdb = Choose PDB
form-choose-debug-file = Choose debug file

form-analysis-signature-folder-tip = Open the signature folder to add files to it
form-analysis-program-signatures = Files of this program
form-analysis-program-signatures-description = FLIRT .sig and Function ID .fid files that are matched against this program only.
form-add-signature-files = Add signature files
# $place is the path of the signature folder.
form-signature-folder-reading = Reading { $place }…
form-signature-folder-empty = No .sig or .fid files in { $place } yet.
form-signature-folder-flirt =
    { $flirt ->
        [one] 1 FLIRT signature in { $place }
       *[other] { $flirt } FLIRT signatures in { $place }
    }
form-signature-folder-fid =
    { $fid ->
        [one] 1 Function ID database in { $place }
       *[other] { $fid } Function ID databases in { $place }
    }
form-signature-folder-both =
    { $flirt ->
        [one] 1 FLIRT signature
       *[other] { $flirt } FLIRT signatures
    } and { $fid ->
        [one] 1 Function ID database
       *[other] { $fid } Function ID databases
    } in { $place }
# $files lists the names of the files.
form-signature-files-refused =
    { $count ->
        [one] { $files } is not a signature file (FLIRT .sig or Function ID .fid).
       *[other] { $files } are not signature files (FLIRT .sig or Function ID .fid).
    }

form-analysis-peripherals = Peripherals
form-analysis-svd-file = SVD file
form-analysis-svd-description = Name and type memory-mapped peripheral registers from the CMSIS-SVD file of the device.
# $file is the name of the SVD file.
form-analysis-svd-chosen = Peripheral registers are named and typed from { $file }.
form-analysis-svd-unavailable = The SVD file is unavailable. Choose it again.
form-analysis-svd-remove = Remove the SVD file
form-choose-svd = Choose SVD file

form-analysis-discovery = Function discovery
# Number of parallel workers that discover functions.
form-analysis-lanes = Lanes
form-analysis-lanes-description = Function discovery analyzes code in parallel. Fewer lanes use less memory but are slower.
form-analysis-lanes-range = From 1 to 256.
form-lanes-invalid = Discovery lanes must be a whole number from 1 to 256.
form-analysis-apply-unavailable = Reanalyze to apply debug information and entry point changes
