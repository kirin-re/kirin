# Raw data fixture

`x86_64-flat.bin` is a flat image (no object metadata) loaded at `0x8000`,
entry `0x8053`, built from `x86_64-flat.c` and `x86_64-flat.ld`:

```sh
gcc -Os -ffreestanding -fno-pic -fno-pie -nostdlib -static -no-pie \
  -fno-asynchronous-unwind-tables -Wl,-T,x86_64-flat.ld -Wl,--build-id=none \
  -o x86_64-flat.elf x86_64-flat.c
objcopy -O binary x86_64-flat.elf x86_64-flat.bin
```

Symbols from the intermediate ELF, for comparison with inferred data:
`crc_table` 0x80e0 (u32[8]), `uart` 0x8100 (pointer), `ports` 0x8108 (u16[4]),
`messages` 0x8120 (pointer[4]). Strings start at 0x80a3, 0x80b1, 0x80b9 and 0x80c6;
`"\r\n"` at 0x80a0 is shorter than the referenced-string minimum. `counter` is
in `.bss`, beyond the file.
