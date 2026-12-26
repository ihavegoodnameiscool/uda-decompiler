use super::*;

#[test]
fn open_mode_needs_a_full_private_outgoing_word() {
    let src = r#".text
.globl _invoke
_invoke:
 sub sp,sp,#32
 stp x29,x30,[sp,#16]
 add x29,sp,#16
 str x2,[sp]
 mov w1,#512
 bl _open
 ldp x29,x30,[sp,#16]
 add sp,sp,#32
 ret
"#;
    let d = signature_case(src, "_invoke");
    let s = &d.call_inputs[0];
    assert!(
        !s.partial && s.stack_arguments.len() == 1,
        "{}",
        d.pseudocode
    );
    for other in [
        "str w2,[sp]",
        "str x2,[sp,#8]",
        "str x2,[sp]\n mov x2,x3",
        "",
    ] {
        let d = signature_case(&src.replace("str x2,[sp]", other), "_invoke");
        assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
    }
}

#[test]
fn popped_callback_requires_count_and_matching_stride() {
    let src = r#".text
.globl _invoke
_invoke:
 stp x29,x30,[sp,#-16]!
 mov x29,sp
 mov x19,x0
Lhead:
 str x20,[x19]
 ldr x8,[x19,#24]
 cbz x8,Lexit
 sub x8,x8,#1
 str x8,[x19,#24]
 ldr x9,[x19,#16]
 add x8,x9,x8,lsl #4
 ldp x0,x8,[x8]
 str xzr,[x19]
 blr x8
 ldr x8,[x19]
 cbz x8,Lhead
Lexit:
 ldp x29,x30,[sp],#16
 ret
"#;
    let d = signature_case(src, "_invoke");
    let s = &d.call_inputs[0];
    assert!(
        !s.partial && s.target.is_none() && s.arguments.as_ref().unwrap().len() == 1,
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("lsl #4", "lsl #3"),
        src.replace("str x8,[x19,#24]", "str x8,[x19,#32]"),
        src.replace("blr x8", "mov x0,x1\n blr x8"),
    ] {
        assert!(signature_case(&bad, "_invoke").call_inputs[0].partial);
    }
}

#[test]
fn two_paths_validate_their_slices_independently() {
    let src = r#".text
.globl _invoke
_invoke:
 stp x29,x30,[sp,#-16]!
 mov x29,sp
 bl _pthread_self
 cbz x0,Lalt
 ldp x0,x8,[x19]
 ldr x9,[x8,#24]
 adrp x1,_chars@PAGE
 add x1,x1,_chars@PAGEOFF
 mov w2,#3
 b Ljoin
Lalt:
 ldp x0,x8,[x20]
 ldr x9,[x8,#24]
 adrp x1,_chars@PAGE
 add x1,x1,_chars@PAGEOFF
 add x1,x1,#1
 mov w2,#2
Ljoin:
 blr x9
 ldp x29,x30,[sp],#16
 ret
.section __TEXT,__const
_chars:
 .ascii "abc"
"#;
    let d = signature_case(src, "_invoke");
    assert!(!d.call_inputs[1].partial, "{}", d.pseudocode);
    for bad in [
        src.replace("mov w2,#2", "mov w2,#10"),
        src.replacen("ldr x9,[x8", "ldr x9,[x11", 1),
    ] {
        let d = signature_case(&bad, "_invoke");
        assert!(d.call_inputs[1].partial, "{}", d.pseudocode);
    }
}

#[test]
fn private_spilled_pair_requires_correlated_subrange_and_immutable_literal() {
    let src = r#".text
.globl _invoke
_invoke:
 sub sp,sp,#64
 stp x20,x19,[sp,#32]
 stp x29,x30,[sp,#48]
 add x29,sp,#48
 mov x19,x1
 mov x20,x2
 ldr x9,[x0,#16]
 ldp x10,x8,[x0]
 stp x10,x9,[sp,#16]
 str x8,[sp,#8]
 cbz x2,Lliteral
 mov x11,#2
 sub x2,x20,x11
 ldp x0,x9,[sp,#16]
 strb w11,[x9]
 ldr x8,[sp,#8]
 ldr x8,[x8,#24]
 add x1,x19,x11
 blr x8
 cbnz x0,Lexit
Lliteral:
 ldp x8,x0,[sp,#8]
 ldr x8,[x8,#24]
 adrp x1,_chars@PAGE
 add x1,x1,_chars@PAGEOFF
 mov w2,#3
 blr x8
Lexit:
 ldp x29,x30,[sp,#48]
 ldp x20,x19,[sp,#32]
 add sp,sp,#64
 ret
.section __TEXT,__const
_chars:
 .ascii "abc"
"#;
    let d = signature_case(src, "_invoke");
    assert!(
        d.call_inputs
            .iter()
            .all(|s| !s.partial && s.target.is_none()),
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("x19,x11", "x19,x12"),
        src.replace("mov x11,#2", "str x9,[sp,#8]\n mov x11,#2"),
        src.replace("mov w2,#3", "mov w2,#100"),
    ] {
        let d = signature_case(&bad, "_invoke");
        assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
    }
}

#[test]
fn forwarded_slice_requires_agreement_from_all_callers() {
    let src = r#".text
.globl _caller
_caller:
 sub sp,sp,#32
 stp x29,x30,[sp,#16]
 add x29,sp,#16
 mov x8,x1
 str x0,[sp,#8]
 adrp x1,_chars@PAGE
 add x1,x1,_chars@PAGEOFF
 mov x3,#3
 mov x6,#6
 add x5,sp,#8
 mov x0,x8
 mov w2,#3
 mov w4,#4
 bl _adapter
 ldp x29,x30,[sp,#16]
 add sp,sp,#32
 ret
.globl _adapter
_adapter:
 sub sp,sp,#80
 stp x24,x23,[sp,#16]
 stp x22,x21,[sp,#32]
 stp x20,x19,[sp,#48]
 stp x29,x30,[sp,#64]
 add x29,sp,#64
 mov x23,x6
 mov x22,x5
 mov x21,x4
 mov x20,x3
 mov x19,x0
 ldp x9,x8,[x0]
 ldr x8,[x8,#24]
 mov x0,x9
 blr x8
 ldp x29,x30,[sp,#64]
 ldp x20,x19,[sp,#48]
 ldp x22,x21,[sp,#32]
 ldp x24,x23,[sp,#16]
 add sp,sp,#80
 ret
.section __TEXT,__const
_chars:
 .ascii "abc"
"#;
    let d = signature_case(src, "_caller");
    let s = &d.call_inputs[0];
    assert!(
        !s.partial && s.arguments.as_ref().unwrap().len() == 7 && d.pseudocode.contains("abc"),
        "{}",
        d.pseudocode
    );
    let d = signature_case(src, "_adapter");
    assert_eq!(d.inputs, ["x0", "x1", "x2", "x3", "x4", "x5", "x6"]);
    let s = &d.call_inputs[0];
    assert!(
        !s.partial && s.arguments.as_ref().unwrap().len() == 3,
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("mov w2,#3", "mov w2,#60"),
        src.replace(
            ".globl _adapter",
            ".globl _other\n_other:\n bl _adapter\n ret\n.globl _adapter",
        ),
        src.replace("mov x0,x9", "mov x1,x9\n mov x0,x9"),
    ] {
        let d = signature_case(&bad, "_adapter");
        assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
    }
}

#[test]
fn selected_slice_checks_both_conditions_and_the_same_receiver() {
    let src = r#".text
.globl _invoke
_invoke:
 stp x29,x30,[sp,#-16]!
 mov x29,sp
 mov x21,x1
 mov x22,x2
 cmp w0,#0
 mov w8,#2
 cinc x2,x8,eq
 adrp x8,_chars@PAGE
 add x8,x8,_chars@PAGEOFF
 add x9,x8,#1
 csel x1,x9,x8,ne
 ldp x0,x8,[x20]
 ldr x8,[x8,#24]
 blr x8
 tbnz w0,#0,Lexit
 ldp x0,x8,[x20]
 ldr x8,[x8,#24]
 mov x1,x21
 mov x2,x22
 blr x8
 tbnz w0,#0,Lexit
 ldp x0,x8,[x20]
 ldr x8,[x8,#24]
 adrp x1,_chars@PAGE
 add x1,x1,_chars@PAGEOFF
 mov w2,#3
 blr x8
Lexit:
 ldp x29,x30,[sp],#16
 ret
.section __TEXT,__const
_chars:
 .ascii "abc"
"#;
    let d = signature_case(src, "_invoke");
    assert!(d.call_inputs.iter().all(|c| !c.partial), "{}", d.pseudocode);
    for bad in [
        src.replace("x9,x8,ne", "x9,x8,eq"),
        src.replacen("[x20]", "[x19]", 1),
        src.replace("mov w8,#2", "mov w8,#9"),
    ] {
        let d = signature_case(&bad, "_invoke");
        assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
    }
}

#[test]
fn descriptor_base_survives_an_earlier_tls_call_across_a_branch() {
    let src = include_str!("../fixtures/thread_local.s")
        .replace(
            "mov x8,x0",
            "adrp x8,_storage@PAGE\n    add x8,x8,_storage@PAGEOFF",
        )
        .replace(
            "ldr x10,[x0]",
            "cbz x0,Ldone\n    ldr x10,[x8]\n    mov x0,x8\n    blr x10\nLdone:\n    ldr x10,[x0]",
        );
    let d = signature_case(&src, "_through_tls");
    assert!(
        d.call_inputs[1]
            .prototype
            .as_ref()
            .is_some_and(|p| p.symbol == "tlv_descriptor.thunk"),
        "{}",
        d.pseudocode
    );
    let bad = src.replace("cbz x0,Ldone", "mov x8,x0\n    cbz x0,Ldone");
    assert!(
        signature_case(&bad, "_through_tls").call_inputs[1]
            .prototype
            .is_none()
    );
}

#[test]
fn repeated_hidden_result_requires_both_fresh_destinations() {
    let src = r#".text
.globl _invoke
_invoke:
 sub sp,sp,#48
 stp x20,x19,[sp,#16]
 stp x29,x30,[sp,#32]
 add x29,sp,#32
 mov x19,x0
 ldr x20,[x1,#24]
 mov x8,sp
 blr x20
 ldp x8,x9,[sp]
 cmp x9,x8
 b.eq Ldone
 mov x8,sp
 mov x0,x19
 blr x20
 ldp x8,x9,[sp]
Ldone:
 add x0,x8,x9
 ldp x29,x30,[sp,#32]
 ldp x20,x19,[sp,#16]
 add sp,sp,#48
 ret
"#;
    let d = signature_case(src, "_invoke");
    assert!(
        d.call_inputs.iter().all(|c| !c.partial
            && c.target.is_none()
            && c.machine_inputs == ["x8"]
            && c.arguments.as_ref().unwrap().len() == 1),
        "{}",
        d.pseudocode
    );
    assert!(d.pseudocode.contains("caller_x8"));
    for bad in [
        src.replacen("mov x8,sp", "mov x8,x1", 1),
        src.replace("mov x0,x19", "mov x0,x21"),
        src.replacen("ldp x8,x9,[sp]", "ldr x8,[sp]", 1),
        src.replace("cmp x9,x8", "mov x19,x8\n cmp x9,x8"),
    ] {
        assert!(signature_case(&bad, "_invoke").call_inputs[0].partial);
    }
}

#[test]
fn scalar_and_range_callbacks_require_compatible_receiver_and_range() {
    let src = r#".text
.globl _invoke
_invoke:
 sub sp,sp,#64
 stp x22,x21,[sp,#16]
 stp x20,x19,[sp,#32]
 stp x29,x30,[sp,#48]
 add x29,sp,#48
 ldp x19,x22,[x1]
 ldr x21,[x22,#32]
 mov x0,x19
 mov w1,#39
 blr x21
 tbnz w0,#0,Lexit
 mov x0,sp
 bl _produce
 ldrb w8,[sp,#13]
 cmp w8,#129
 b.lo Lrange
 ldr w1,[sp]
 mov x0,x19
 blr x21
 b Lend
Lrange:
 ldrb w9,[sp,#12]
 sub x2,x8,x9
 ldr x8,[x22,#24]
 mov x20,sp
 add x1,x20,x9
 mov x0,x19
 blr x8
Lend:
 mov x0,x19
 mov w1,#39
 blr x21
Lexit:
 ldp x29,x30,[sp,#48]
 ldp x20,x19,[sp,#32]
 ldp x22,x21,[sp,#16]
 add sp,sp,#64
 ret
.globl _produce
_produce:
 str w1,[x0]
 strb w1,[x0,#12]
 strb w2,[x0,#13]
 ret
"#;
    let d = signature_case(src, "_invoke");
    let indirect = |d: &Decompilation| {
        d.call_inputs
            .iter()
            .filter(|s| s.target.is_none() && !s.partial)
            .count()
    };
    assert_eq!(indirect(&d), 4, "{}", d.pseudocode);
    for bad in [
        src.replace("x20,x9", "x20,x10"),
        src.replace("sub x2,x8,x9", "sub x2,x8,x9\n ldrb w9,[sp,#13]"),
        src.replacen("mov w1,#39", "mov w1,#40", 1),
        src.replace("ldr x8,[x22,#24]", "ldr x8,[x22,#16]"),
        src.replace("Lrange:", "Lrange:\n mov x19,x23"),
    ] {
        let d = signature_case(&bad, "_invoke");
        assert_eq!(indirect(&d), 0, "{}", d.pseudocode);
    }
}

#[test]
fn shared_length_requires_valid_slices_on_all_three_paths() {
    let src = r#".text
.globl _invoke
_invoke:
 stp x29,x30,[sp,#-16]!
 mov x29,sp
 bl _pthread_self
 cbz x0,Lalt
 cbz x19,Lthird
 ldp x0,x8,[x19]
 ldr x9,[x8,#24]
 adrp x1,_chars@PAGE
 add x1,x1,_chars@PAGEOFF
 mov w2,#3
 b Ljoin
Lalt:
 ldp x0,x8,[x20]
 ldr x9,[x8,#24]
 adrp x1,_chars@PAGE
 add x1,x1,_chars@PAGEOFF
 b Llength
Lthird:
 ldp x0,x8,[x21]
 ldr x9,[x8,#24]
 adrp x1,_chars@PAGE
 add x1,x1,_chars@PAGEOFF
 add x1,x1,#1
Llength:
 mov w2,#2
Ljoin:
 blr x9
 ldp x29,x30,[sp],#16
 ret
.section __TEXT,__const
_chars:
 .ascii "abc"
"#;
    let d = signature_case(src, "_invoke");
    assert!(!d.call_inputs[1].partial, "{}", d.pseudocode);
    let bad = src.replace("add x1,x1,#1", "add x1,x1,#50");
    assert!(signature_case(&bad, "_invoke").call_inputs[1].partial);
}

#[test]
fn descriptor_tail_does_not_forward_unused_registers() {
    let fixture = include_str!("../fixtures/thread_local.s");
    let (_, data) = fixture.split_once(".section").unwrap();
    let src = format!(
        r#".text
.globl _read
_read:
    adrp x0,_storage@PAGE
    add x0,x0,_storage@PAGEOFF
    ldr x9,[x0]
    br x9
.globl _call
_call:
    stp x29,x30,[sp,#-16]!
    bl _read
    ldr x0,[x0]
    ldp x29,x30,[sp],#16
    ret
.section{data}"#
    );
    let d = signature_case(&src, "_call");
    assert!(!d.call_inputs[0].partial, "{}", d.pseudocode);
    assert!(d.call_inputs[0].arguments.as_ref().unwrap().is_empty());
    for bad in [
        src.replace("[x0]", "[x0,#8]"),
        src.replace("br x9", "mov x0,x2\n    br x9"),
    ] {
        assert!(signature_case(&bad, "_call").call_inputs[0].partial);
    }
}

#[test]
fn hidden_result_contract_bounds_nested_caller_only_with_matching_reads() {
    let src = r#".text
.globl _use
_use:
 stp x29,x30,[sp,#-16]!
 bl _visit
 ldp x29,x30,[sp],#16
 ret
.globl _visit
_visit:
 sub sp,sp,#48
 stp x20,x19,[sp,#16]
 stp x29,x30,[sp,#32]
 add x29,sp,#32
 mov x19,x0
 ldr x20,[x1,#24]
 mov x8,sp
 blr x20
 ldp x8,x9,[sp]
 cmp x9,x8
 b.eq Ldone
 mov x8,sp
 mov x0,x19
 blr x20
 ldp x8,x9,[sp]
Ldone:
 add x0,x8,x9
 ldp x29,x30,[sp,#32]
 ldp x20,x19,[sp,#16]
 add sp,sp,#48
 ret
"#;
    let d = signature_case(src, "_use");
    assert!(!d.call_inputs[0].partial, "{}", d.pseudocode);
    assert_eq!(d.call_inputs[0].arguments.as_ref().unwrap().len(), 2);
    for bad in [
        src.replace("mov x0,x19", "mov x0,x21"),
        src.replacen("ldp x8,x9,[sp]", "ldr x8,[sp]", 1),
        src.replace(" bl _visit", " mov x2,#1\n bl _visit"),
    ] {
        let d = signature_case(&bad, "_use");
        assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
    }
}

const SPILLED_TABLES: &str = r#".text
.globl _caller
_caller:
    cbz x0,Lother
    adrp x1,_left@PAGE
    add x1,x1,_left@PAGEOFF
    b _invoke
Lother:
    adrp x1,_right@PAGE
    add x1,x1,_right@PAGEOFF
    b _invoke
.globl _invoke
_invoke:
    sub sp,sp,#48
    stp x20,x19,[sp,#16]
    stp x29,x30,[sp,#32]
    add x29,sp,#32
    stp x0,x1,[sp]
    bl _clear
    ldp x19,x20,[sp]
    ldr x8,[x20,#8]
    bl _thunk
    add x0,x0,x1
    ldp x29,x30,[sp,#32]
    ldp x20,x19,[sp,#16]
    add sp,sp,#48
    ret
.globl _clear
_clear:
    ret
.globl _thunk
_thunk:
    mov x0,x19
    br x8
.globl _first
_first:
    ldr x1,[x0]
    ret
.globl _second
_second:
    ldr x1,[x0,#8]
    ret
.section __DATA_CONST,__const
.p2align 3
_left:
    .quad 0
    .quad _first
_right:
    .quad 0
    .quad _second
"#;

#[test]
fn outlined_receiver_needs_agreement_across_spilled_tables() {
    let src = SPILLED_TABLES;
    let d = signature_case(src, "_invoke");
    let s = &d.call_inputs[1];
    assert!(!s.partial, "{}", d.pseudocode);
    assert_eq!(s.machine_inputs, ["x8", "x19"]);
    assert!(
        !d.pseudocode.contains("unknown_after_call"),
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("ldr x8,[x20,#8]", "mov x1,#42\n    ldr x8,[x20,#8]"),
        src.replace("ldr x1,[x0,#8]", "ldr x1,[x2,#8]"),
        src.replace("ldr x1,[x0,#8]", "nop"),
        src.replace("bl _clear", "bl _clear\n    strb w0,[sp,#9]"),
        src.replace("ldr x8,[x20,#8]", "mov x20,x19\n    ldr x8,[x20,#8]"),
    ] {
        let d = signature_case(&bad, "_invoke");
        assert!(d.call_inputs[1].partial, "{}", d.pseudocode);
    }
}

#[test]
fn receiver_through_wrapper_requires_clean_extra_registers() {
    let src = SPILLED_TABLES
        .replace(
            "ldr x8,[x20,#8]\n    bl _thunk",
            "mov x0,x19\n    mov x1,x20\n    bl _wrapper",
        )
        .replace(
            "mov x0,x19\n    br x8",
            r#"stp x29,x30,[sp,#-16]!
    ldr x8,[x1,#8]
    blr x8
    add x0,x0,x1
    ldp x29,x30,[sp],#16
    ret
.globl _wrapper
_wrapper:
    stp x29,x30,[sp,#-16]!
    bl _thunk
    ldp x29,x30,[sp],#16
    ret"#,
        );
    let d = signature_case(&src, "_wrapper");
    let s = &d.call_inputs[0];
    assert!(!s.partial, "{}", d.pseudocode);
    assert_eq!(
        s.arguments
            .as_ref()
            .unwrap()
            .iter()
            .map(|a| a.register)
            .collect::<Vec<_>>(),
        ["x0", "x1"]
    );
    let bad = src.replace("mov x1,x20", "mov x1,x20\n    mov x4,#77");
    let d = signature_case(&bad, "_wrapper");
    assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
}
