.text
.p2align 2
.globl _split
_split:
    add x1, x0, #7
    sub x0, x0, #3
    ret
.globl _consume
_consume:
    stp x29,x30,[sp,#-16]!
    bl _split
    eor x0,x0,x1
    ldp x29,x30,[sp],#16
    ret
.globl _branch_pair
_branch_pair:
    cbz x0,Lzero
    mov w1,#17
    ret
Lzero:
    mov w1,#35
    ret
.globl _take_second
_take_second:
    stp x29,x30,[sp,#-16]!
    bl _branch_pair
    mov x0,x1
    ldp x29,x30,[sp],#16
    ret
.globl _fill
_fill:
    stp x0,x1,[x8]
    add x9,x0,x1
    str x9,[x8,#16]
    ret
.globl _forward
_forward:
    b _fill
.globl _use_buffer
_use_buffer:
    sub sp,sp,#48
    stp x29,x30,[sp,#32]
    add x29,sp,#32
    add x8,sp,#8
    bl _forward
    ldr x0,[sp,#24]
    ldp x29,x30,[sp,#32]
    add sp,sp,#48
    ret
.globl _alias
_alias:
    stp x19,x30,[sp,#-16]!
    mov x19,x8
    bl _plus
    str x0,[x19]
    ldp x19,x30,[sp],#16
    ret
.globl _plus
_plus:
    add x0,x0,#1
    ret
.globl _locals
_locals:
    stp x29,x30,[sp,#-48]!
    mov x29,sp
    cbz x1,Lskip
    add x9,x0,#5
    str w9,[sp,#24]
    b Ljoin
Lskip:
    str w0,[x29,#24]
Ljoin:
    bl _plus
    ldr w8,[x29,#24]
    add x0,x0,x8
    ldp x29,x30,[sp],#48
    ret
.globl _escape
_escape:
    sub sp,sp,#16
    str x0,[sp,#8]
    add x0,sp,#8
    ret
