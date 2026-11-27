.section .text
.global _start
.type _start, @function
_start:
    lea greeting(%rip), %rsi
    movb greeting(%rip), %al
    movb %al, scratch(%rip)
    mov $1, %edi
    call helper
    mov %eax, %edi
    mov $60, %eax
    syscall
.size _start, .-_start

.global helper
.type helper, @function
helper:
    test %edi, %edi
    je .zero
    mov $42, %eax
    ret
.zero:
    xor %eax, %eax
    ret
.size helper, .-helper

.section .rodata
.global greeting
greeting:
    .asciz "Kirin fixture string"

.section .data
scratch:
    .byte 0
.section .note.GNU-stack,"",@progbits
