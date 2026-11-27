.text
.global _start
.type _start,@function
_start:
  call read_line.part.0
  ret
.size _start, .-_start
.global read_line.part.0
.type read_line.part.0,@function
read_line.part.0:
  mov %edi,%eax
  ret
.size read_line.part.0, .-read_line.part.0
