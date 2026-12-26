.text
.p2align 2
.globl _counter
_counter:
    ldaddal x1, x8, [x0]
    dmb ishld
    ldar x9, [x0]
    add x0, x8, x9
    ret
.globl _replace
_replace:
    casal w1, w2, [x0]
    mov w0, w1
    ret
.globl _exchange
_exchange:
    swpab w1, w8, [x0]
    mov w0, w8
    ret
.globl _publish
_publish:
    stlrh w1, [x0]
    staddlh w1, [x0]
    ldarh w0, [x0]
    ret
.globl _vector
_vector:
    ldr q0, [x0]
    dup v1.16b, w1
    add v0.16b, v0.16b, v1.16b
    str q0, [x0]
    mov w0, #0
    ret
.globl _shift
_shift:
    ldp q0, q1, [x0]
    ushl v2.2d, v0.2d, v1.2d
    ushr v2.2d, v2.2d, #6
    mvn v2.16b, v2.16b
    str q2, [x0]
    mov w0, #0
    ret
.globl _high
_high:
    ldr q0, [x0]
    ushll2 v1.8h, v0.16b, #3
    shrn v2.8b, v1.8h, #2
    fmov x0, d2
    ret
.globl _checked
_checked:
    cbz x0, Ltrap
    add x0, x0, #1
    ret
Ltrap:
    brk #1
.globl _chain
_chain:
    adr x8, Lnext
Lbranch:
    br x8
    mov x0, #13
    ret
Lnext:
    adr x9, Lend
    br x9
    mov x0, #23
    ret
Lend:
    mov x0, #42
    ret
.globl _gather
_gather:
    ld4 {v30.2d, v31.2d, v0.2d, v1.2d}, [x0], #64
    stp q30, q31, [x0]
    stp q0, q1, [x0, #32]
    ret
.globl _insert
_insert:
    ldr q0, [x0]
    ld1 {v0.d}[1], [x0]
    mov v0.d[0], x1
    str q0, [x0]
    mov w0, #0
    ret
.globl _reduce
_reduce:
    ldr q0, [x0]
    ext v1.16b, v0.16b, v0.16b, #8
    zip1 v2.16b, v0.16b, v1.16b
    addv h2, v2.8h
    fmov w0, s2
    ret
.globl _pair
_pair:
    ldp x0, x1, [x0, #8]
    add x0, x0, x1
    ret
.globl _pair32
_pair32:
    ldp w0, w1, [x0, #8]
    add w0, w0, w1
    ret
.globl _max
_max:
    ldp q0, q1, [x0]
    umaxp v2.16b, v0.16b, v1.16b
    umaxv b2, v2.16b
    fmov w0, s2
    ret
.globl _above
_above:
    ldp q0, q1, [x0]
    cmhi v0.4s, v0.4s, v1.4s
    umaxv s0, v0.4s
    fmov w0, s0
    ret
.globl _clear
_clear:
    ldr d0, [x0]
    bic v0.4h, #0xc0
    fmov x0, d0
    ret
