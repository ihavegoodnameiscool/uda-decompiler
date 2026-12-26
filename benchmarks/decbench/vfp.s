// Synthetic bit transfers, conversions and arithmetic with mixed register numbers.
.syntax unified
.thumb
.fpu fpv4-sp-d16
.text
.globl scale
.type scale,%function
.thumb_func
scale:
    vmov s7, r0
    vmov s14, r1
    vcvt.f32.s32 s11, s7
    vcvt.f32.u32 s12, s14
    vmul.f32 s5, s11, s12
    vdiv.f32 s9, s5, s12
    vcvt.s32.f32 s4, s9
    vmov r0, s4
    bx lr
.size scale, .-scale
