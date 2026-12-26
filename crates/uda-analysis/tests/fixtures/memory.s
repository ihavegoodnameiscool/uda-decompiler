.text
.globl _exact
_exact:
    strb w1,[x0]
    ldrb w0,[x0]
    ret

.globl _twice
_twice:
    ldr x8,[x0]
    str w1,[x0,#8]
    ldr x9,[x0]
    add x0,x8,x9
    ret

.globl _overlap
_overlap:
    ldr x8,[x0]
    strh w1,[x0,#2]
    ldr x9,[x0]
    add x0,x8,x9
    ret

.globl _alias
_alias:
    str x2,[x0]
    str x3,[x1]
    ldr x0,[x0]
    ret

.globl _merge
_merge:
    cbz x1,Lelse
    str w2,[x0]
    b Lend
Lelse:
    str w3,[x0]
Lend:
    ldr w0,[x0]
    ret

.globl _maybe
_maybe:
    cbz x1,Lskip
    str x2,[x0]
Lskip:
    ldr x0,[x0]
    ret

.globl _cycle
_cycle:
    str w2,[x0]
Lloop:
    ldr w8,[x0]
    add w8,w8,#3
    str w8,[x0]
    subs x1,x1,#1
    b.ne Lloop
    ldr w0,[x0]
    ret

.globl _ordered
_ordered:
    str x1,[x0]
    dmb ish
    ldr x0,[x0]
    ret

.globl _mutate
_mutate:
    str x1,[x0]
    mov x0,#0
    ret
.globl _call
_call:
    stp x29,x30,[sp,#-32]!
    str x19,[sp,#16]
    mov x19,x0
    str x2,[x0]
    bl _mutate
    ldr x0,[x19]
    ldr x19,[sp,#16]
    ldp x29,x30,[sp],#32
    ret
.globl _read_then_store
_read_then_store:
    ldr x8,[x0]
    str x1,[x0]
    add x0,x8,#4
    ret
.globl _arithmetic
_arithmetic:
    mul x8,x0,x1
    mul x9,x0,x1
    add x0,x8,x9
    ret

.globl _inspect
_inspect:
    ldr x0,[x0]
    ret
.globl _readonly
_readonly:
    stp x29,x30,[sp,#-32]!
    str x19,[sp,#16]
    mov x19,x0
    str x1,[x0]
    bl _inspect
    ldr x8,[x19]
    add x0,x0,x8
    ldr x19,[sp,#16]
    ldp x29,x30,[sp],#32
    ret

.globl _private
_private:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    str x1,[sp,#8]
    bl _inspect
    ldr x8,[sp,#8]
    add x0,x0,x8
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret

.globl _callback
_callback:
    stp x29,x30,[sp,#-32]!
    str x19,[sp,#16]
    mov x19,x0
    str x1,[x0]
    blr x2
    ldr x0,[x19]
    ldr x19,[sp,#16]
    ldp x29,x30,[sp],#32
    ret
.globl _unconditional_load
_unconditional_load:
    ldr x8,[x0]
    cmp x1,#0
    csel x0,x8,x1,eq
    ret

.globl _indexed
_indexed:
    ldr x8,[x0]
    str x2,[x0,x1,lsl #3]
    ldr x9,[x0]
    add x0,x8,x9
    ret
