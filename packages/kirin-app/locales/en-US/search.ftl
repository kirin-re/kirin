## Search results of Go to or find in program, and Go to expressions.

# Kinds of user annotation that search results and the Inventory filter show.
annotation-kind-name = Name annotation
annotation-kind-comment = Comment annotation
annotation-kind-function-comment = Function comment annotation

# $address is a hexadecimal address.
search-go-to = Go to { $address }
# $space is the name of an address space, such as ram.
search-address-in = Address in { $space }
search-address-too-long = Enter a hexadecimal address of at most 64 bits
search-function = Function
# $name is the name that analysis gave the function, before the user renamed it.
search-function-renamed = Function, originally { $name }
# A loader symbol that is neither a function nor a data item.
search-label = Label

# $name is what the user typed.
goto-ambiguous-name =
    { $count ->
        [one] One place is named “{ $name }”. Enter an address.
       *[other] { $count } places are named “{ $name }”. Enter an address.
    }
goto-invalid-address = Enter a hexadecimal address or the exact name of a symbol
goto-empty = Enter an address or symbol
goto-address-overflow = The address is past the end of the 64-bit address space
