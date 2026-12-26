.text
.p2align 2
.globl _select_item
_select_item:
    sub w8, w0, #2
    cmp w8, #3
    b.hi Ldefault
Ldispatch:
    adrp x9, Ltable@PAGE
    add x9, x9, Ltable@PAGEOFF
    adr x10, Lbase
    ldrb w11, [x9, x8]
    add x10, x10, x11, lsl #2
    br x10
Lbase:
    mov w0, #31
    ret
    mov w0, #41
    ret
    mov w0, #59
    ret
Ldefault:
    mov w0, #99
    ret
.globl _reserve
_reserve:
    b _malloc
.globl _release
_release:
    b _free
.globl _checked_length
_checked_length:
    cbnz x0, Llength
    bl _abort
    mov w0, #42
    ret
Llength:
    b _strlen
.globl _log
_log:
    b _printf
.globl _locally_named
_locally_named:
    bl _panic_fmt
    mov w0, #17
    ret
.globl _panic_fmt
_panic_fmt:
    ret
.section __TEXT,__const
.p2align 2
Ltable:
    .byte 0, 2, 0, 4
