.text
.p2align 2
.globl _select_item
_select_item:
    sub w8, w0, #2
    cmp w8, #3
    b.ls Ldispatch
    mov w0, #99
    b Ljoin
Ldispatch:
    adrp x9, Ltable@PAGE
    add x9, x9, Ltable@PAGEOFF
    adr x10, Lmiddle
    ldrsw x11, [x9, w8, uxtw #2]
    add x10, x10, x11
    br x10
    mov w0, #31
    b Ljoin
Lmiddle:
    mov w0, #41
    b Ljoin
    mov w0, #59
    b Ljoin
Ljoin:
    ret
.section __TEXT,__const
.p2align 2
Ltable:
    .long -8, 0, -8, 8
