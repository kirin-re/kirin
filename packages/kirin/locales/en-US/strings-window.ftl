# Messages of the Strings window, which lists the strings of a program.

# Title of the Strings window. $program is the name of the program.
strings-title = Strings: { $program }
strings-filter = Filter strings…
strings-none = No strings
# $command is the name of the Define string command, followed by its key if it has one.
strings-none-detail = Analysis found no strings, and none are defined. Use { $command } at an address to define one.
strings-no-matches = No matching strings
strings-count =
    { $total ->
        [one] 1 string
       *[other] { $total } strings
    }
# $count strings of $total match the filter.
strings-count-filtered =
    { $total ->
        [one] { $count } of 1 string
       *[other] { $count } of { $total } strings
    }
