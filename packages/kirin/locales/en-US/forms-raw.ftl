# Wizard that imports a file as a raw binary.

# $file is the name of the file.
form-raw-title = Import { $file } as raw binary
form-raw-import-failed = Could not import { $file }: { $error }
form-raw-summary-headerless =
    { $bytes ->
        [one] 1 byte with no executable header. Select the processor of the file.
       *[other] { $bytes } bytes with no executable header. Select the processor of the file.
    }
form-raw-summary =
    { $bytes ->
        [one] 1 byte
       *[other] { $bytes } bytes
    }
# $processor describes the chosen processor, such as "ARM Cortex, little endian".
form-raw-summary-processor =
    { $bytes ->
        [one] 1 byte, { $processor }
       *[other] { $bytes } bytes, { $processor }
    }
form-raw-processor-step = Processor
form-raw-memory-step = Memory map

form-raw-processors = Processors
form-raw-processors-loading = Listing processors…
form-raw-processors-failed = Could not list the processors: { $error }
form-raw-no-processors = No processors are available.
form-raw-no-processor-match = No processor matches this search.
form-raw-processor-search = Search by name or language ID…
# $language is the language ID of a processor, such as "ARM:LE:32:v7:default".
form-raw-deprecated = { $language } (deprecated)
form-raw-instruction-set-hint = The instruction set to start with. Automatic detects it from the first code. Analysis finds the instruction set of each function either way.

# The file being imported, as a choice for the backing of a memory region.
form-raw-imported-file = { $file } (imported)

# The load address that the wizard guessed. $address is a hexadecimal address.
form-raw-guess-title = Likely loaded at { $address }
form-raw-guess-calls =
    { $count ->
        [one] 1 call there lands just after a return.
       *[other] { $count } calls there land just after a return.
    }
form-raw-guess-strings =
    { $count ->
        [one] 1 pointer there leads to the start of a string.
       *[other] { $count } pointers there lead to the start of a string.
    }
form-raw-guess-vectors =
    { $count ->
        [one] 1 of { $handlers } vector table handlers starts with an instruction there.
       *[other] { $count } of { $handlers } vector table handlers start with an instruction there.
    }
form-raw-guess-use = Use
