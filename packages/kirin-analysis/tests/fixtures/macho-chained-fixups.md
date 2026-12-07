# macho-chained-fixups-arm64

An arm64 Mach-O built from `macho-chained-fixups.c`, whose pointers the linker stores as
`LC_DYLD_CHAINED_FIXUPS` chain entries rather than addresses. It is the Kuna fixture
`macho_ptrslots_arm64` (SHA-256 `c6ada51d489644071e0066eace19aef4d15492b3260e3bf3c70372970442ddf7`).

| Slot | Name | Loads as |
|---|---|---|
| `0x100004000` | `_audit_label_ptr` | `0x100000440` (`_audit_label`, rebase) |
| `0x100004008` | `_audit_func_ptr` | `0x1000003c8` (`_audit_target`, rebase) |
| `0x100004010` | `_audit_import_ptr` | `_audit_imported` (bind) |
