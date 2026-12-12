## Inventory panel. $address is a hexadecimal address, and $range is a range of addresses such as
## 0x1000–0x1040.

inventory-imports = Imports
inventory-exports = Exports
inventory-code = Code
inventory-data = Data
inventory-types = Types
inventory-annotations = Annotations
inventory-regions = Regions
# Parent group of Imports, Exports, Code, and Data.
inventory-symbols = Symbols

# Detail of an imported function. The stub is the code that jumps to the import. $library is the
# file name of a shared library.
inventory-import-stub-from = Imported from { $library }, stub at { $address }
inventory-import-stub = Imported, stub at { $address }
# Detail of imported data. The slot is the pointer that the loader fills in.
inventory-import-slot-from = Imported from { $library }, slot at { $address }
inventory-import-slot = Imported, slot at { $address }
# $name is the exported symbol name.
inventory-export-detail = Exported as { $name } at { $address }
# $function is the name of the function that contains the label.
inventory-label-in-function = Label at { $address } in { $function }
inventory-label = Label at { $address }
# $name is the name that analysis gave the function.
inventory-function-detail = { $range }, analysis name { $name }
# $file is the signature file that matched the function, such as libc.sig.
inventory-function-detail-matched = { $range }, analysis name { $name }, matched by { $file }
# $value is the text of the annotation.
inventory-name-detail = Name annotation at { $address }: { $value }
inventory-comment-detail = Comment annotation at { $address }: { $value }
inventory-function-comment-detail = Function comment annotation at { $address }: { $value }
