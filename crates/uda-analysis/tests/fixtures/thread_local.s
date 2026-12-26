.text
.globl _through_tls
_through_tls:
    stp x29,x30,[sp,#-16]!
    mov x8,x0
    adrp x0,_storage@PAGE
    add x0,x0,_storage@PAGEOFF
    ldr x9,[x0]
    blr x9
    ldr x10,[x0]
    add x10,x10,x8
    add x0,x10,x1
    ldp x29,x30,[sp],#16
    ret
.globl _caller
_caller:
    b _through_tls
.section __DATA,__thread_data,thread_local_regular
.p2align 3
_init_storage:
    .quad 1
.section __DATA,__thread_vars,thread_local_variables
.p2align 3
_storage:
    .quad __tlv_bootstrap
    .quad 0
    .quad _init_storage
