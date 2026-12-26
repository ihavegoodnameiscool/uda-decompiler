// Local ARM64 argument and result observations. Never loaded by the tests.
.text
.p2align 2
.globl _first
_first:
    stp x29, x30, [sp, #-16]!
    mov x0, #4
    mov x1, #17
    bl _partial
    ldr w0, [x0]
    ldp x29, x30, [sp], #16
    ret
.globl _second
_second:
    stp x29, x30, [sp, #-16]!
    mov x0, #7
    mov x1, #23
    bl _partial
    ldr w0, [x0, #4]
    ldp x29, x30, [sp], #16
    ret
.globl _partial
_partial:
    add x0, x0, #16
    scvtf d0, x1, #3
    ret
.globl _conditional
_conditional:
    stp x29, x30, [sp, #-16]!
    cbz w2, Lskip
    str x1, [x0]
    blr x3
    mov w0, #31
    b Lexit
Lskip:
    mov w0, #9
Lexit:
    ldp x29, x30, [sp], #16
    ret
.globl _with_stack
_with_stack:
    sub sp, sp, #32
    stp x29,x30,[sp,#16]
    mov x8, #42
    mov x9, #73
    stp x8,x9,[sp]
    bl _ten
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
.globl _ten
_ten:
    add x0,x0,x1
    add x0,x0,x2
    add x0,x0,x3
    add x0,x0,x4
    add x0,x0,x5
    add x0,x0,x6
    add x0,x0,x7
    ldp x8,x9,[sp]
    add x0,x0,x8
    sub x0,x0,x9
    ret
.globl _atomic_caller
_atomic_caller:
    b _atomic
.globl _atomic
_atomic:
    ldaddl x0,x1,[x2]
    dmb ishld
    add x0,x1,x3
    ret
.globl _display
_display:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    str x0,[sp]
    adrp x0,Lcount@PAGE
    add x0,x0,Lcount@PAGEOFF
    bl _printf
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
.section __TEXT,__cstring,cstring_literals
Lcount: .asciz "items: %lld"
