.text
.globl _show_messages
.p2align 2
_show_messages:
    sub sp, sp, #64
    stp x22, x21, [sp, #16]
    stp x20, x19, [sp, #32]
    stp x29, x30, [sp, #48]
    add x29, sp, #48
    mov x19, x0
    ldr w21, [x0]
    ldr x20, [x0, #8]
    cmp w1, #1
    b.lt Lsimple
    mov x0, x19
    mov w1, #-1
    mov w2, #0
    bl _name
    stp x0, x21, [sp]
    adrp x1, Lformat@PAGE
    add x1, x1, Lformat@PAGEOFF
    b Lshared
Lsimple:
    str x21, [sp]
    adrp x1, Lidentity@PAGE
    add x1, x1, Lidentity@PAGEOFF
Lshared:
    mov w0, #0
    bl _emit
    cmp w21, #5
    ccmp x20, #0, #4, eq
    b.eq Ldone
    str x20, [sp]
    adrp x1, Lasset@PAGE
    add x1, x1, Lasset@PAGEOFF
    mov w0, #0
    bl _emit
Ldone:
    mov w0, #0
    ldp x29, x30, [sp, #48]
    ldp x20, x19, [sp, #32]
    ldp x22, x21, [sp, #16]
    add sp, sp, #64
    ret
.globl _emit
_emit:
    ldrb w1,[x1]
    add w0,w0,w1
    scvtf d0, x2, #3  // Unmodelled input keeps the prototype partial.
    ret
.globl _name
_name:
    add x0,x0,x1
    add x0,x0,x2
    ret
.section __TEXT,__cstring,cstring_literals
Lformat: .asciz "%s %d"
Lidentity: .asciz "Current identity is %d"
Lasset: .asciz "Current asset id is %lld"
