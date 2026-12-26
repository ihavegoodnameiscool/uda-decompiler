use super::*;
use uda_analysis::ssa::Op;

const EXTRACT: &str = r#"
.text
.globl _extract
_extract:
    sub sp,sp,#16
    cbz x1,Lzero
    str x1,[sp,#8]
    b Lread
Lzero:
    str x0,[sp,#8]
Lread:
    ldrh w0,[sp,#11]
    add sp,sp,#16
    ret
"#;

#[test]
fn narrower_reads_use_the_defining_slot_on_both_arms() {
    let d = signature_case(EXTRACT, "_extract");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    let entry = d.graph.function.address;
    let programs = [(entry, d.ssa.unwrap())].into();
    for x in [0, 1, u64::MAX, 0x7ffe_fefd_fcba_9876] {
        for y in [0, 1, 0x0123456789abcdef] {
            let got = interpreter::run(&programs, entry, &[x, y], &mut Default::default(), 0);
            assert_eq!(got, ((if y == 0 { x } else { y }) >> 24) & 0xffff);
        }
    }
}

#[test]
fn partial_writes_holes_and_missing_predecessors_stay_in_memory() {
    for replacement in [
        "str w0,[sp,#8]",
        "str x0,[sp,#4]",
        "nop",
        "str x0,[sp,#8]\n strb w1,[sp,#11]",
    ] {
        let d = signature_case(&EXTRACT.replace("str x0,[sp,#8]", replacement), "_extract");
        assert!(
            d.ssa
                .unwrap()
                .values
                .iter()
                .any(|v| matches!(v.op, Op::Store { .. })),
            "{}",
            d.pseudocode
        );
    }
}

const PRIVATE: &str = r#"
.text
.globl _private_slot
_private_slot:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    str x1,[sp,#8]
    bl _writer
    ldr x0,[sp,#8]
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
.globl _writer
_writer:
    mov x9,#57
    str x9,[x0]
    ret
"#;

#[test]
fn callee_writes_external_memory_and_cannot_clobber_private_local() {
    let bytes = compile(PRIVATE, "arm64");
    let image = Image::parse(&bytes).unwrap();
    let session = Session::new(&image).unwrap();
    let root = session.resolve(Some("_private_slot")).unwrap();
    let writer = session.resolve(Some("_writer")).unwrap();
    let d = session.decompile(root).unwrap();
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    let programs = [
        (root, d.ssa.unwrap()),
        (writer, session.decompile(writer).unwrap().ssa.unwrap()),
    ]
    .into();
    let mut mem = interpreter::Memory::new();
    let got = interpreter::run(&programs, root, &[0x1000, 42], &mut mem, 0);
    assert_eq!(got, 42);
    assert_eq!(mem[&0x1000], 57);
    let d = signature_case(
        &PRIVATE.replace("    bl _writer", "add x0,sp,#8\n bl _writer"),
        "_private_slot",
    );
    assert_eq!(d.rendering, Rendering::PartialSsa, "{}", d.pseudocode);
    assert!(d.pseudocode.contains("load64("));
}

#[test]
fn independent_clobbers_keep_separate_provenance() {
    let d = signature_case(
        r#"
.text
.globl _sample
_sample:
    stp x29,x30,[sp,#-16]!
    cbz x0,Lother
    bl _a
    b Ldone
Lother:
    bl _b
Ldone:
    mov x0,x10
    ldp x29,x30,[sp],#16
    ret
.globl _a
_a:
    mov x0,#1
    ret
.globl _b
_b:
    mov x0,#2
    ret
"#,
        "_sample",
    );
    assert_eq!(d.rendering, Rendering::PartialSsa, "{}", d.pseudocode);
    assert_eq!(d.inputs, ["x0"]);
    for c in &d.call_inputs {
        assert!(
            d.pseudocode
                .contains(&format!("unknown_after_call(x10, {:#x})", c.address)),
            "{}",
            d.pseudocode
        );
    }
    assert_eq!(
        d.ssa.unwrap().values.iter().filter(|v| v.clobbered).count(),
        2
    );
}

#[test]
fn preserved_entry_is_never_promoted_to_an_abi_argument() {
    let d = signature_case(
        ".text\n.globl _entry\n_entry:\n add x0,x0,x19\n ret\n",
        "_entry",
    );
    assert_eq!(d.rendering, Rendering::PartialSsa, "{}", d.pseudocode);
    assert_eq!(d.inputs, ["x0"]);
    assert!(d.pseudocode.contains("unknown_entry_x19"));
}

const REGION: &str = r#"
.text
.globl _region
_region:
    cbz x0,Lfast
    sub sp,sp,#48
    stp x20,x19,[sp,#16]
    stp x29,x30,[sp,#32]
    add x29,sp,#32
    str x0,[sp,#8]
    sub x0,x29,#24
    bl _mutate
    ldr x0,[sp,#8]
    ldp x29,x30,[sp,#32]
    ldp x20,x19,[sp,#16]
    add sp,sp,#48
    ret
Lfast:
    ret
.globl _mutate
_mutate:
    ldr x9,[x0]
    add x9,x9,#7
    str x9,[x0]
    ret
"#;

#[test]
fn cold_frame_and_split_allocation_keep_one_shared_object() {
    let split = REGION
        .replace(
            "sub sp,sp,#48\n    stp x20,x19,[sp,#16]\n    stp x29,x30,[sp,#32]\n    add x29,sp,#32",
            "stp x20,x19,[sp,#-32]!\n stp x29,x30,[sp,#16]\n add x29,sp,#16\n sub sp,sp,#16",
        )
        .replace(
            "ldp x29,x30,[sp,#32]\n    ldp x20,x19,[sp,#16]\n    add sp,sp,#48",
            "add sp,sp,#16\n ldp x29,x30,[sp,#16]\n ldp x20,x19,[sp],#32",
        );
    for src in [REGION, &split] {
        let bytes = compile(src, "arm64");
        let image = Image::parse(&bytes).unwrap();
        let session = Session::new(&image).unwrap();
        let root = session.resolve(Some("_region")).unwrap();
        let mutate = session.resolve(Some("_mutate")).unwrap();
        let d = session.decompile(root).unwrap();
        assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
        assert!(
            !d.pseudocode.contains("entry_x") && d.pseudocode.contains("load64"),
            "{}",
            d.pseudocode
        );
        let s = d.ssa.unwrap();
        assert_eq!(
            s.values
                .iter()
                .filter(|v| matches!(
                    v.op,
                    Op::LocalArray {
                        offset: -48,
                        bytes: 16
                    }
                ))
                .count(),
            1
        );
        let programs = [
            (root, s),
            (mutate, session.decompile(mutate).unwrap().ssa.unwrap()),
        ]
        .into();
        for x in [0, 1, 37, u64::MAX] {
            let mut mem = interpreter::Memory::new();
            let got = interpreter::run(&programs, root, &[x], &mut mem, 0);
            assert_eq!(got, if x == 0 { 0 } else { x.wrapping_add(7) });
            if x == 0 {
                assert!(mem.is_empty());
            } else {
                assert_eq!(mem[&(0x100000 - 40)], got as u8);
            }
        }
    }
}

#[test]
fn invalid_frame_paths_retain_explicit_memory() {
    for (from, to) in [
        ("ldp x20,x19", "ldp x19,x20"),
        ("ldr x0,[sp,#8]", "ldr x0,[sp,#16]"),
        ("ldr x0,[sp,#8]", "ldur x0,[x29,#-20]"),
        ("ldr x0,[sp,#8]", "add x9,sp,#8\n ldr x0,[x9,#8]"),
        ("ldr x0,[sp,#8]", "cbz x0,Lfast\n ldr x0,[sp,#8]"),
        ("ldr x0,[sp,#8]", "sub sp,sp,x0\n ldr x0,[sp,#8]"),
        ("add sp,sp,#48", "add sp,sp,#32"),
    ] {
        let d = signature_case(&REGION.replace(from, to), "_region");
        assert_ne!(d.rendering, Rendering::Ssa, "{to} {}", d.pseudocode);
        assert!(
            !d.ssa.is_some_and(|s| s
                .values
                .iter()
                .any(|v| matches!(v.op, Op::LocalArray { .. }))),
            "{to} {}",
            d.pseudocode
        );
    }
}

#[test]
fn joined_local_addresses_check_each_predecessor() {
    let src = REGION
        .replace(
            "ldr x0,[sp,#8]",
            "
    cbz x0,Lsecond
    mov x9,sp
    b Lread
Lsecond:
    add x9,sp,#8
Lread:
    ldr x0,[x9]",
        )
        .replace("str x0,[sp,#8]", "stp x0,x0,[sp]");
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    let d = signature_case(&src.replace("ldr x0,[x9]", "ldr x0,[x9,#8]"), "_region");
    assert_eq!(d.rendering, Rendering::PartialSsa, "{}", d.pseudocode);
}

#[test]
fn trapping_path_keeps_stop_without_requiring_restores() {
    let src = REGION
        .replace("bl _mutate", "bl _mutate\n cbz x0,Ltrap")
        .replace("Lfast:", "Ltrap:\n brk #1\nLfast:");
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(d.pseudocode.contains("brk"), "{}", d.pseudocode);
    assert!(
        d.graph
            .warnings
            .iter()
            .any(|s| s.starts_with("control stops"))
    );
}

#[test]
fn local_views_preserve_byte_aliases_and_reject_mixed_widths() {
    let src = REGION.replace("str x0,[sp,#8]", "stp x0,x0,[sp]");
    let d = signature_case(&src, "_region");
    for part in [
        "bits64 slot_0[2]",
        "buffer.slot_0[0] =",
        "buffer.slot_0[1] =",
        "buffer.bytes + 8",
    ] {
        assert!(d.pseudocode.contains(part), "{part} {}", d.pseudocode);
    }
    let s = d.ssa.unwrap();
    assert_eq!(
        s.values
            .iter()
            .filter(|v| matches!(v.op, Op::Store { .. }))
            .count(),
        2
    );
    for extra in ["strb w0,[sp,#9]", "str w0,[sp,#8]", "stur w0,[sp,#5]"] {
        let d = signature_case(
            &src.replace("    bl _mutate", &format!("{extra}\n bl _mutate")),
            "_region",
        );
        assert!(
            !d.pseudocode.contains("union {"),
            "{extra} {}",
            d.pseudocode
        );
        assert!(d.pseudocode.contains("store64("));
    }
}

#[test]
fn terminal_argument_record_preserves_pointer_store_and_rejects_reload() {
    let src = r#"
.text
.globl _pack
_pack:
    sub sp,sp,#48
    stp x29,x30,[sp,#32]
    add x29,sp,#32
    str x0,[sp,#24]
    add x9,sp,#24
    str x9,[sp,#8]
    add x0,sp,#8
    bl _abort
"#;
    let d = signature_case(src, "_pack");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(
        d.ssa
            .unwrap()
            .values
            .iter()
            .any(|v| matches!(v.op, Op::LocalArray { bytes: 32, .. }))
    );
    let chain = src.replace("bl _abort", "bl _pthread_self\n    bl _abort");
    let d = signature_case(&chain, "_pack");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("pthread_self(") && d.pseudocode.contains("abort("),
        "{}",
        d.pseudocode
    );
    assert_eq!(
        d.ssa
            .as_ref()
            .unwrap()
            .values
            .iter()
            .filter(|v| matches!(v.op, Op::Call { .. }))
            .count(),
        2
    );
    for instr in ["ldr x8,[sp,#8]", "ldr x8,[x1]", "bl _pthread_self"] {
        let d = signature_case(
            &src.replace("    add x0,sp", &format!("    {instr}\n    add x0,sp")),
            "_pack",
        );
        assert_eq!(d.rendering, Rendering::PartialSsa, "{}", d.pseudocode);
    }
}

#[test]
fn open_calls_keep_explicit_save_slots_outside_local_views() {
    let src = REGION
        .replace("str x0,[sp,#8]", "stp x0,x0,[sp]")
        .replace("cbz x0,Lfast", "")
        .replace("    bl _mutate", "    blr x1");
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::PartialSsa);
    for part in [
        "u8 frame[48]",
        "locals.slot_0[1]",
        "store64((frame + 32), entry_x29)",
    ] {
        assert!(d.pseudocode.contains(part), "{part} {}", d.pseudocode);
    }
}

#[test]
fn pointer_spills_survive_joins_and_reject_partial_overwrite() {
    let src = REGION.replace(
        "ldr x0,[sp,#8]",
        "
    add x10,sp,#8
    cbz x0,Lother
    str x10,[sp]
    b Lreload
Lother:
    str x10,[sp]
Lreload:
    ldr x9,[sp]
    ldr x0,[x9]",
    );
    let bytes = compile(&src, "arm64");
    let image = Image::parse(&bytes).unwrap();
    let session = Session::new(&image).unwrap();
    let root = session.resolve(Some("_region")).unwrap();
    let mutate = session.resolve(Some("_mutate")).unwrap();
    let d = session.decompile(root).unwrap();
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    let programs = [
        (root, d.ssa.unwrap()),
        (mutate, session.decompile(mutate).unwrap().ssa.unwrap()),
    ]
    .into();
    for x in [0, 1, u64::MAX - 6, u64::MAX] {
        let mut mem = interpreter::Memory::new();
        let got = interpreter::run(&programs, root, &[x], &mut mem, 0);
        assert_eq!(got, if x == 0 { 0 } else { x.wrapping_add(7) });
        if x != 0 {
            for (i, byte) in (0x100000u64 - 40).to_le_bytes().into_iter().enumerate() {
                assert_eq!(mem[&(0x100000 - 48 + i as u64)], byte);
            }
        }
    }
    for bad in [
        "strb w0,[sp,#3]\n ldr x9,[sp]",
        "ldr x9,[sp,#4]",
        "ldr x9,[sp]\n add x9,x9,#8",
        "bl _mutate\n ldr x9,[sp]",
    ] {
        let d = signature_case(&src.replace("ldr x9,[sp]", bad), "_region");
        assert_ne!(d.rendering, Rendering::Ssa, "{bad} {}", d.pseudocode);
    }
}

#[test]
fn shared_return_requires_a_balanced_frame_and_independent_suffix() {
    let src = REGION.replace("    ret\nLfast:", "    b Lfast\nLfast:");
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    let d = signature_case(&src.replace("Lfast:", "Lfast:\n mov x0,x19"), "_region");
    assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
}

#[test]
fn sysv_padding_requires_an_independently_defined_slot_and_dead_pop() {
    let src = r#"
.text
.globl _padding
_padding:
    pushq %rax
    movl %edi,4(%rsp)
    movl 4(%rsp),%eax
    popq %rcx
    retq
"#;
    for (source, expected) in [
        (src.to_string(), true),
        (src.replace("movl 4(%rsp)", "movl 2(%rsp)"), false),
        (src.replace("popq %rcx", "popq %rax"), false),
        (src.replace("retq", "movq %rcx,%rax\n retq"), false),
    ] {
        let bytes = compile(&source, "x86_64");
        let image = Image::parse(&bytes).unwrap();
        let s = Session::new(&image).unwrap();
        let d = s.decompile(s.resolve(Some("_padding")).unwrap()).unwrap();
        assert_eq!(
            d.rendering == Rendering::Ssa,
            expected,
            "{source} {}",
            d.pseudocode
        );
    }
}

const INDEXED_BYTES: &str = r#"
.text
.globl _consume
_consume:
    ldrb w0,[x0]
    add x0,x0,x1
    ret
.globl _encode
_encode:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    mov x8,#0
    mov x9,sp
Lnext:
    and x11,x0,#15
    lsr x0,x0,#4
    add x12,x9,x8
    strb w11,[x12,#15]
    sub x8,x8,#1
    cbnz x0,Lnext
    add x9,x9,x8
    add x0,x9,#16
    neg x1,x8
    bl _consume
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
"#;

#[test]
fn indexed_bytes_need_a_bounded_loop_and_matching_slice() {
    let d = signature_case(INDEXED_BYTES, "_encode");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("store8") && !d.pseudocode.contains("entry_x29"),
        "{}",
        d.pseudocode
    );
    for (from, to) in [
        ("lsr x0,x0,#4", "lsr x0,x0,#3"),
        ("lsr x0,x0,#4", "mov x0,x1"),
        ("strb w11,[x12,#15]", "strb w11,[x12,#16]"),
        ("sub x8,x8,#1", "sub x8,x8,#2"),
        ("neg x1,x8", "mov x1,#1"),
        ("add x0,x9,#16", "add x0,x9,#15"),
        ("neg x1,x8", "str x1,[sp]\n neg x1,x8"),
        ("neg x1,x8", "cbz x2,Lbad\n mov x8,#1\nLbad:\n neg x1,x8"),
    ] {
        let d = signature_case(&INDEXED_BYTES.replace(from, to), "_encode");
        assert_ne!(d.rendering, Rendering::Ssa, "{to} {}", d.pseudocode);
    }
}

#[test]
fn post_restore_branch_checks_both_successors() {
    let src = REGION.replace(
        "    ret\nLfast:",
        "    cbz x0,Lfast\n    add x0,x0,#1\n    ret\nLfast:",
    );
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for source in [
        src.replace("cbz x0,Lfast\n    add", "cbz x19,Lfast\n    add"),
        src.replace("add x0,x0,#1", "mov x0,x20"),
        src.replace("Lfast:", "Lfast:\n    mov x0,x19"),
    ] {
        let d = signature_case(&source, "_region");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    }
}

#[test]
fn store_only_locals_keep_their_write_without_the_frame_record() {
    let src = REGION
        .replace("    ret\nLfast:", "    b _mutate\nLfast:")
        .replace("    sub x0,x29,#24\n", "")
        .replace("    ldr x0,[sp,#8]\n", "");
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(
        d.ssa
            .unwrap()
            .values
            .iter()
            .any(|v| matches!(v.op, Op::Store { .. }))
    );
    let d = signature_case(&src.replace("str x0,[sp,#8]", "str x0,[sp,#16]"), "_region");
    assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
}

const INDEX_LOOP: &str = r#"
.text
.globl _indexed
_indexed:
    sub sp,sp,#48
    stp x29,x30,[sp,#32]
    add x29,sp,#32
    mov x9,#0
    mov x10,sp
Lwrite:
    str x0,[x10,x9,lsl #3]
    add x9,x9,#1
    cmp x9,#4
    b.lo Lwrite
    mov x0,sp
    bl _read
    ldp x29,x30,[sp,#32]
    add sp,sp,#48
    ret
.globl _read
_read:
    ldr x0,[x0,#24]
    ret
"#;
#[test]
fn indexed_loop_checks_back_edges_and_width() {
    let d = signature_case(INDEX_LOOP, "_indexed");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(
        d.ssa
            .unwrap()
            .values
            .iter()
            .any(|v| matches!(v.op, Op::LocalArray { bytes: 32, .. }))
    );
    for src in [
        INDEX_LOOP.replace("cmp x9,#4", "cmp x9,#5"),
        INDEX_LOOP.replace("b.lo Lwrite", "b.ls Lwrite"),
        INDEX_LOOP.replace("mov x9,#0", "mov x9,x1"),
        INDEX_LOOP.replace("cmp x9,#4", "cmp w9,#4"),
        INDEX_LOOP.replace("mov x10,sp", "add x10,sp,#1"),
        INDEX_LOOP.replace("b.lo Lwrite", "b.lt Lwrite"),
        INDEX_LOOP.replace("cmp x9,#4", "cmp x9,#4\n    cmp x0,#0"),
    ] {
        let d = signature_case(&src, "_indexed");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    }
}

const ORDERED_STACK: &str = r#"
.text
.globl _order
_order:
    stp x22,x21,[sp,#-48]!
    stp x20,x19,[sp,#16]
    stp x29,x30,[sp,#32]
    add x29,sp,#32
    sub sp,sp,#624
    mov x19,#1
Lnext:
    clz x10,x0
    str x10,[sp,#8]
    cmp x19,#2
    b.lo Lpush
Ltop:
    sub x22,x19,#1
    add x8,sp,#544
    ldrb w8,[x8,x22]
    cmp w8,w10
    b.lo Lpush
    mov x19,x22
    add x8,sp,#16
    ldr x8,[x8,x22,lsl #3]
    cmp x22,#1
    b.hi Ltop
    mov x19,#1
Lpush:
    add x8,sp,#16
    str x0,[x8,x19,lsl #3]
    add x8,sp,#544
    strb w10,[x8,x19]
    mov x8,#0
    add x19,x19,#1
    lsr x0,x0,#1
    cbnz x0,Lnext
    bl _end_order
    add sp,sp,#624
    ldp x29,x30,[sp,#32]
    ldp x20,x19,[sp,#16]
    ldp x22,x21,[sp],#48
    ret
.globl _end_order
_end_order:
    mov x0,#0
    ret
"#;
#[test]
fn monotone_stack_needs_strict_order_and_disjoint_storage() {
    let d = signature_case(ORDERED_STACK, "_order");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for source in [
        ORDERED_STACK.replace("cmp w8,w10\n    b.lo", "cmp w8,w10\n    b.ls"),
        ORDERED_STACK.replace("clz x10,x0", "mov x10,x0"),
        ORDERED_STACK.replace("#544", "#536"),
        ORDERED_STACK.replace("add x19,x19,#1", "add x19,x19,#2"),
        ORDERED_STACK.replace(
            "strb w10,[x8,x19]",
            "strb w10,[x8,x19]\n    strb wzr,[x8,#2]",
        ),
    ] {
        let d = signature_case(&source, "_order");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    }
}

#[test]
fn final_call_keeps_pointer_record_and_probe_write() {
    let src = r#"
.text
.globl _record
_record:
    stp x29,x30,[sp,#-16]!
    mov x29,sp
    sub sp,sp,#4096
    str xzr,[sp],#-32
    add x8,sp,#16
    str x0,[sp,#16]
    str x8,[sp,#8]
    add x0,sp,#8
    bl _consume_record
    add sp,sp,#4096
    add sp,sp,#32
    ldp x29,x30,[sp],#16
    ret
.globl _consume_record
_consume_record:
    ldr x8,[x0]
    ldr x0,[x8]
    str x0,[x8]
    ret
"#;
    let bytes = compile(src, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let session = Session::new(&img).unwrap();
    let root = session.resolve(Some("_record")).unwrap();
    let child = session.resolve(Some("_consume_record")).unwrap();
    let d = session.decompile(root).unwrap();
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    let programs = [
        (root, d.ssa.unwrap()),
        (child, session.decompile(child).unwrap().ssa.unwrap()),
    ]
    .into();
    let mut mem = interpreter::Memory::new();
    let got = interpreter::run(&programs, root, &[123], &mut mem, 0);
    assert_eq!(got, 123);
    for addr in 0x100000 - 4112..0x100000 - 4104 {
        assert_eq!(mem.get(&addr), Some(&0));
    }
    for bad in [
        src.replace("add sp,sp,#32", "add sp,sp,#48"),
        src.replace(
            "bl _consume_record",
            "bl _consume_record\n ldr x9,[sp,#8]\n ldr x0,[x9]",
        ),
    ] {
        let d = signature_case(&bad, "_record");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    }
}

#[test]
fn local_pointer_select_checks_both_reaching_offsets() {
    let src = REGION.replace(
        "ldr x0,[sp,#8]",
        "mov x9,sp\n add x10,sp,#8\n cmp x0,#0\n csel x9,x9,x10,eq\n ldr x0,[x9]",
    );
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for bad in [
        src.replace("ldr x0,[x9]", "ldr x0,[x9,#8]"),
        src.replace("mov x9,sp", "add x9,sp,#12"),
    ] {
        let d = signature_case(&bad, "_region");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    }
}

#[test]
fn clobbered_pointer_slot_needs_a_full_new_definition_before_reload() {
    let src=REGION.replace("ldr x0,[sp,#8]","add x10,sp,#8\n str x10,[sp]\n add x0,sp,#8\n bl _mutate\n add x11,sp,#8\n str x11,[sp]\n ldr x9,[sp]\n ldr x0,[x9]");
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for bad in ["", "str w11,[sp]", "cbz x0,Lskip\n str x11,[sp]\nLskip:"] {
        let d = signature_case(&src.replace("str x11,[sp]", bad), "_region");
        assert_ne!(d.rendering, Rendering::Ssa, "{bad} {}", d.pseudocode);
    }
}

#[test]
fn shared_fallthrough_return_requires_a_complete_restore() {
    let src = REGION.replace("    ret\nLfast:", "Lfast:");
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for bad in [
        src.replace("Lfast:", "Lfast:\n mov x0,x20"),
        src.replace("add sp,sp,#48", "add sp,sp,#32"),
    ] {
        let d = signature_case(&bad, "_region");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    }
}

#[test]
fn ordered_load_must_fit_the_local_region() {
    let src = REGION.replace("ldr x0,[sp,#8]", "add x9,sp,#8\n ldar x0,[x9]");
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("atomic_load64_acquire"),
        "{}",
        d.pseudocode
    );
    let d = signature_case(&src.replace("add x9,sp,#8", "add x9,sp,#12"), "_region");
    assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
}

#[test]
fn rebased_bit_count_index_must_stay_inside_frame() {
    let src = REGION.replace("ldr x0,[sp,#8]", "orr w10,w0,#1\n clz w11,w10\n lsr x11,x11,#2\n sub x11,x11,#2\n add x9,sp,#6\n strb w0,[x9,x11]\n ldr x0,[sp,#8]");
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for bad in [
        src.replace("sp,#6", "sp,#1"),
        src.replace("sub x11,x11,#2", "sub w11,w11,#2"),
        src.replace("add x9,sp,#6", "mov x11,x0\n add x9,sp,#6"),
    ] {
        let d = signature_case(&bad, "_region");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    }
}

#[test]
fn tail_only_frame_checks_each_release_and_local_access() {
    let src = r#"
.text
.globl _leaf
_leaf:
    sub sp,sp,#16
    cbz x0,Lzero
    mov x9,sp
    b Ljoin
Lzero:
    add x9,sp,#8
Ljoin:
    str x0,[x9]
    ldr x0,[x9]
    cbz x0,Lreturn
    add sp,sp,#16
    b _sink
Lreturn:
    add sp,sp,#16
    ret
.globl _sink
_sink:
    add x0,x0,#1
    ret
"#;
    let d = signature_case(src, "_leaf");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for bad in [
        src.replacen("add sp,sp,#16", "add sp,sp,#32", 1),
        src.replace("x9,sp,#8", "x9,sp,#12"),
        src.replace("x9,sp,#8", "x9,x29,#8"),
    ] {
        let d = signature_case(&bad, "_leaf");
        assert_ne!(d.rendering, Rendering::Ssa, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn single_caller_can_supply_an_address_but_not_an_inferred_load() {
    let src = r#"
.text
.globl _owner
_owner:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    bl _adapter
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
.globl _adapter
_adapter:
    add x0,sp,#8
    b _sink
.globl _sink
_sink:
    ldr x0,[x0]
    ret
"#;
    let d = signature_case(src, "_adapter");
    assert!(d.pseudocode.contains("caller_sp"), "{}", d.pseudocode);
    for bad in ["ldr x0,[sp,#8]", "add x0,sp,#16", "add x0,sp,#9"] {
        let d = signature_case(&src.replace("add x0,sp,#8", bad), "_adapter");
        assert!(!d.pseudocode.contains("caller_sp"), "{}", d.pseudocode);
    }
}

#[test]
fn counted_pointer_walk_requires_bounded_steps_on_every_entry() {
    let src = REGION.replace(
        "ldr x0,[sp,#8]",
        r#"
    cbz x0,Lshort
    mov x1,#4
    b Lsetup
Lshort:
    mov x1,#2
Lsetup:
    mov x11,#0
    add x12,sp,#12
    lsl x13,x1,#1
    sub x13,x13,#2
Lhead:
    cbz x0,Ldone
    strb w0,[x12],#1
    sub x11,x11,#2
    cmn x13,x11
    b.ne Lhead
Ldone:
    ldr x0,[sp,#8]"#,
    );
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for bad in [
        src.replace("mov x1,#4", "mov x1,#6"),
        src.replace("mov x1,#2", "mov x1,#1"),
        src.replace("mov x1,#4", "mov x1,x0"),
        src.replace("sub x11,x11,#2", "sub x11,x11,#4"),
        src.replace("cmn x13,x11", "mov x13,x0\n cmn x13,x11"),
        src.replace("b Lsetup", "cbnz x0,Lbody\n b Lsetup")
            .replace("strb w0", "Lbody:\n strb w0"),
    ] {
        let d = signature_case(&bad, "_region");
        assert_ne!(d.rendering, Rendering::Ssa, "{bad}\n{}", d.pseudocode);
    }
}

const RETURNED_LENGTH: &str = r#"
.text
.globl _produce
_produce:
    str x0,[x8]
    mov w9,#0
    strb w9,[x8,#12]
    mov w9,#10
    cbz x0,Lstore
    mov w9,#129
Lstore:
    strb w9,[x8,#13]
    ret
.globl _consume
_consume:
    sub sp,sp,#64
    stp x24,x23,[sp,#16]
    stp x22,x21,[sp,#32]
    stp x29,x30,[sp,#48]
    add x29,sp,#48
    mov x23,sp
    mov x8,sp
    bl _produce
    ldrb w21,[sp,#13]
    ldrb w22,[sp,#12]
    mov x0,#0
    cmp w22,w21
    csel w24,w22,w21,hi
Lhead:
    cmp x24,x22
    b.eq Lend
    cmp w21,#128
    b.hi Lstep
    ldrb w0,[x23,x22]
Lstep:
    add x22,x22,#1
    cbnz x0,Lend
    b Lhead
Lend:
    mov x0,x22
    ldp x29,x30,[sp,#48]
    ldp x22,x21,[sp,#32]
    ldp x24,x23,[sp,#16]
    add sp,sp,#64
    ret
"#;

#[test]
fn guarded_output_length_needs_every_return_and_a_unit_stride() {
    let d = signature_case(RETURNED_LENGTH, "_consume");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for bad in [
        RETURNED_LENGTH.replace("w9,#10", "w9,#17"),
        RETURNED_LENGTH.replace("w9,#10", "w9,w0"),
        RETURNED_LENGTH.replace("w21,#128", "w21,#129"),
        RETURNED_LENGTH.replace("x22,x22,#1", "x22,x22,#2"),
        RETURNED_LENGTH.replace("w21,[sp,#13]", "w21,[sp,#12]"),
        RETURNED_LENGTH.replace(
            "strb w9,[x8,#13]",
            "cbz x0,Lskip\n strb w9,[x8,#13]\nLskip:",
        ),
        RETURNED_LENGTH.replace("ldrb w21", "strb w0,[sp,#13]\n ldrb w21"),
        RETURNED_LENGTH.replace("cmp w21,#128", "mov x22,x0\n cmp w21,#128"),
    ] {
        let d = signature_case(&bad, "_consume");
        assert_ne!(d.rendering, Rendering::Ssa, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn returned_index_is_bounded_at_the_call_and_killed_by_a_write() {
    let src = r#"
.text
.globl _format
_format:
    strb w0,[x1]
    cbz x0,Lzero
    sub x0,x2,#1
    ret
Lzero:
    mov x0,#0
    ret
.globl _caller
_caller:
    sub sp,sp,#48
    stp x20,x19,[sp,#16]
    stp x29,x30,[sp,#32]
    add x29,sp,#32
    add x19,sp,#4
    mov x1,x19
    mov x2,#12
    bl _format
    add x9,x19,x0
    ldrb w0,[x9]
    ldp x29,x30,[sp,#32]
    ldp x20,x19,[sp,#16]
    add sp,sp,#48
    ret
"#;
    let d = signature_case(src, "_caller");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for bad in [
        src.replace("mov x2,#12", "mov x2,#13"),
        src.replace("mov x0,#0", "mov x0,x2"),
        src.replace("sub x0,x2,#1", "sub x0,x2,#13"),
        src.replace("add x9,x19,x0", "mov x0,x20\n add x9,x19,x0"),
        src.replace("ldrb w0", "ldrh w0"),
    ] {
        let d = signature_case(&bad, "_caller");
        assert_ne!(d.rendering, Rendering::Ssa, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn returned_slice_and_reverse_fill_must_agree_at_the_consumer() {
    let src = INDEXED_BYTES
        .replace(
            "    mov x8,#0",
            r#"    cbz x0,Lreverse
    mov x1,sp
    mov x2,#16
    bl _format
    mov x9,sp
    mov x10,#16
    sub x1,x10,x0
    add x0,x9,x0
    b Lconsume
Lreverse:
    mov x8,#0"#,
        )
        .replace("    bl _consume", "Lconsume:\n    bl _consume");
    let src = format!("{src}\n.globl _format\n_format:\n sub x0,x2,#1\n strb w0,[x1,x0]\n ret\n");
    let d = signature_case(&src, "_encode");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for bad in [
        src.replace("x10,#16", "x10,#15"),
        src.replace("neg x1,x8", "mov x1,#1"),
        src.replace("x2,#16", "x2,#17"),
        src.replace("x0,x2,#1", "x0,x2,#17"),
    ] {
        let d = signature_case(&bad, "_encode");
        assert_ne!(d.rendering, Rendering::Ssa, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn output_stores_after_restore_must_survive() {
    let src = REGION.replace("    ret\nLfast:", "    strb w0,[x0,#2]\n    ret\nLfast:");
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(d.pseudocode.contains("store8"), "{}", d.pseudocode);
    for bad in [
        src.replace("[x0,#2]", "[sp,#2]"),
        src.replace("strb w0", "strb w19"),
    ] {
        let d = signature_case(&bad, "_region");
        assert_ne!(d.rendering, Rendering::Ssa, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn final_element_uses_the_length_on_every_return() {
    let src = RETURNED_LENGTH.replace("w9,#129", "w9,#16");
    let (first, _) = src.split_once("    ldrb w22,").unwrap();
    let (_, last) = src.split_once("    ldp x29,x30").unwrap();
    let src = format!("{first}    sub x21,x21,#1\n    ldrb w0,[x23,x21]\n    ldp x29,x30{last}");
    let d = signature_case(&src, "_consume");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for bad in [
        src.replace("w9,#10", "w9,#0"),
        src.replace("w9,#16", "w9,#17"),
        src.replace("ldrb w0", "ldrh w0"),
        src.replace("sub x21", "mov x21,x0\n sub x21"),
    ] {
        let d = signature_case(&bad, "_consume");
        assert_ne!(d.rendering, Rendering::Ssa, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn tagged_local_is_only_published_as_atomic_data() {
    let src = REGION.replace(
        "ldr x0,[sp,#8]",
        r#"ldr x0,[sp,#8]
    add x8,sp,#8
    and x9,x0,#3
    orr x9,x8,x9
    mov x10,#0
    casal x10,x9,[x0]
    mov x9,#0"#,
    );
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert_eq!(d.pseudocode.matches("atomic_compare_exchange64").count(), 1);
    for bad in [
        src.replace("mov x9,#0", "ldr x0,[x9]"),
        src.replace("mov x9,#0", "mov x0,x9"),
        src.replace("casal x10,x9,[x0]", "casal x10,x0,[x9]"),
    ] {
        let d = signature_case(&bad, "_region");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    }
}

#[test]
fn saved_register_context_requires_a_definition_on_every_path() {
    let src = r#"
.text
.globl _owner
_owner:
    sub sp,sp,#48
    stp x19,x20,[sp,#16]
    stp x29,x30,[sp,#32]
    add x29,sp,#32
    mov x19,x0
Lcall:
    bl _adapter
    ldp x29,x30,[sp,#32]
    ldp x19,x20,[sp,#16]
    add sp,sp,#48
    ret
.globl _adapter
_adapter:
    dmb ishld
    add x0,x19,#24
    b _consume
.globl _consume
_consume:
    ldr x0,[x0]
    ret
"#;
    let d = signature_case(src, "_adapter");
    assert!(
        d.pseudocode.contains("caller_x19") && d.pseudocode.contains("dmb("),
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("mov x19,x0", "nop"),
        src.replace("mov x19,x0", "cbz x1,Lcall\n    mov x19,x0"),
        src.replace("add x0,x19,#24", "ldr x0,[x19,#24]"),
    ] {
        let d = signature_case(&bad, "_adapter");
        assert!(!d.pseudocode.contains("caller_x19"), "{}", d.pseudocode);
    }
}

#[test]
fn saved_register_can_have_an_independent_conditional_spill() {
    let src = r#"
.text
.globl _spill
_spill:
    sub sp,sp,#48
    stp x23,x24,[sp,#16]
    stp x29,x30,[sp,#32]
    mov x23,x0
    cbz x1,Lskip
    str x23,[sp,#8]
Lskip:
    mov x0,x23
    ldp x29,x30,[sp,#32]
    ldp x23,x24,[sp,#16]
    add sp,sp,#48
    ret
"#;
    let d = signature_case(src, "_spill");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    let conditional = src.replace("mov x0,x23", "cbz x1,Lexit\n    ldr x0,[sp,#8]\nLexit:");
    let d = signature_case(&conditional, "_spill");
    assert!(
        d.pseudocode.contains("buffer[16]")
            && d.pseudocode.contains("store64")
            && d.pseudocode.contains("load64"),
        "{}",
        d.pseudocode
    );
    for bad in [
        conditional.replace("ldr x0,[sp,#8]", "ldr x0,[x29,#8]"),
        conditional.replace("ldp x23,x24", "ldp x24,x23"),
        conditional.replace("str x23,[sp,#8]", "str x23,[sp,#16]"),
    ] {
        let d = signature_case(&bad, "_spill");
        assert!(!d.pseudocode.contains("buffer[16]"), "{}", d.pseudocode);
    }
}

#[test]
fn tail_copy_keeps_both_the_destination_and_the_saved_register_result() {
    let src = r#"
.text
.globl _owner
_owner:
    sub sp,sp,#64
    stp x19,x20,[sp,#32]
    stp x29,x30,[sp,#48]
    add x29,sp,#48
    stp x1,x2,[sp,#16]
    bl _copy
    mov x0,x19
    bl _copy
    ldr x0,[x19]
    ldp x29,x30,[sp,#48]
    ldp x19,x20,[sp,#32]
    add sp,sp,#64
    ret
.globl _copy
_copy:
    mov x19,x0
    add x1,sp,#16
    mov w2,#16
    b _memcpy
"#;
    let d = signature_case(src, "_copy");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("x19:")
            && d.pseudocode.contains("x0:")
            && d.pseudocode.contains("caller_sp")
            && d.pseudocode.matches("memcpy(").count() == 1,
        "{}",
        d.pseudocode
    );
    let owner = signature_case(src, "_owner");
    assert!(
        owner
            .call_inputs
            .iter()
            .all(|s| s.machine_outputs == ["x0", "x19"] && s.machine_inputs == ["sp"]),
        "{}",
        owner.pseudocode
    );
    for bad in [
        src.replace("mov w2,#16", "mov w2,#17"),
        src.replace("mov x19,x0", "mov x19,x2"),
        src.replace("b _memcpy", "b _memset"),
    ] {
        let d = signature_case(&bad, "_copy");
        assert!(!d.pseudocode.contains("x19:"), "{}", d.pseudocode);
    }
}

#[test]
fn a_published_word_can_die_in_an_unread_argument_register() {
    let src = REGION.replace(
        "ldr x0,[sp,#8]",
        r#"ldr x0,[sp,#8]
    add x8,sp,#8
    and x9,x0,#3
    orr x1,x8,x9
    mov x10,#0
    casal x10,x1,[x0]
    bl _mutate"#,
    );
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert_eq!(d.pseudocode.matches("atomic_compare_exchange64").count(), 1);
    let bad = src.replace("casal x10,x1,[x0]", "casal x10,x1,[x0]\n    ldr x0,[x1]");
    assert_ne!(signature_case(&bad, "_region").rendering, Rendering::Ssa);
}

#[test]
fn a_fresh_word_can_replace_a_partially_overwritten_pointer() {
    let src = REGION.replace(
        "ldr x0,[sp,#8]",
        "
    add x10,sp,#8
    str x10,[sp]
    strb wzr,[sp,#2]
    str x10,[sp]
    ldr x9,[sp]
    ldr x0,[x9]",
    );
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(d.pseudocode.contains("store8("), "{}", d.pseudocode);
    for bad in ["", "strh wzr,[sp,#2]"] {
        let bad = src.replace(
            "strb wzr,[sp,#2]\n    str x10,[sp]",
            &format!("strb wzr,[sp,#2]\n    {bad}"),
        );
        assert_ne!(signature_case(&bad, "_region").rendering, Rendering::Ssa);
    }
}

#[test]
fn packed_load_reports_the_saved_register_in_both_directions() {
    let src = r#".text
.globl _packed
_packed:
    ldr w8,[x25]
    ldr w9,[x25,#4]
    orr x25,x8,x9,lsl #32
    ret
"#;
    let d = signature_case(src, "_packed");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("caller_x25") && d.pseudocode.contains("x25:"),
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("#4]", "#3]"),
        src.replace("x9,lsl", "x10,lsl"),
        src.replace("orr x25", "orr x24"),
    ] {
        assert!(
            !signature_case(&bad, "_packed")
                .pseudocode
                .contains("caller_x25")
        );
    }
}

#[test]
fn saved_index_bound_survives_plain_stores_only() {
    let src = REGION.replace(
        "str x0,[sp,#8]",
        r#"mov x19,x1
    str x0,[sp,#8]
    cmp x1,#7
    b.hi Lend
    mov x20,sp
    strb wzr,[x20,x19]
Lend:"#,
    );
    let d = signature_case(&src, "_region");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for bad in [
        src.replace("#7\n    b.hi", "#16\n    b.hi"),
        src.replace("cmp x1", "mov x19,x2\n    cmp x1"),
    ] {
        let d = signature_case(&bad, "_region");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    }
}

#[test]
fn packed_pointer_record_can_be_reused_only_for_a_terminal_copy() {
    let src = r#"
.text
.globl _copy
_copy:
    sub sp,sp,#64
    stp x20,x19,[sp,#32]
    stp x29,x30,[sp,#48]
    add x29,sp,#48
    mov x19,x0
    add x9,sp,#8
    mov x10,sp
    stp x9,x10,[sp,#16]
    cbz x1,Lfill
    mov x1,#0
Lfill:
    add x8,sp,#16
    bl _fill
    mov x0,x19
    ldr q0,[sp,#16]
    str q0,[x0]
    mov w8,#-1
    str w8,[x0,#16]
    ldp x29,x30,[sp,#48]
    ldp x20,x19,[sp,#32]
    add sp,sp,#64
    ret
.globl _fill
_fill:
    stp x0,x1,[x8]
    ret
"#;
    let d = signature_case(src, "_copy");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("load128") && d.pseudocode.contains("store128"),
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("ldr q0,[sp,#16]", "ldr x9,[sp,#16]\n    ldr q0,[x9]"),
        src.replace("mov x10,sp", "mov x10,x1"),
        src.replace("mov x0,x19", "bl _fill\n    mov x0,x19"),
    ] {
        let d = signature_case(&bad, "_copy");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    }
}

#[test]
fn split_frame_keeps_saves_when_dynamic_index_might_alias() {
    let source = r#"
.text
.globl _split
_split:
    stp x29,x30,[sp,#-16]!
    mov x29,sp
    sub sp,sp,#64
    mov x8,sp
    str x1,[x8,x0,lsl #3]
    ldr x0,[sp]
    add sp,sp,#64
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(source, "_split");
    let s = &d.pseudocode;
    assert_eq!(d.rendering, Rendering::PartialSsa, "{s}");
    assert!(
        s.contains("frame[80]") && s.contains("entry_x30") && !s.contains("entry_sp"),
        "{s}"
    );
    assert!(!s.contains(" frame = frame"), "{s}");
    let broken = signature_case(&source.replace("add sp,sp,#64", "add sp,sp,#48"), "_split");
    assert!(!broken.pseudocode.contains("frame[80]"));
}

#[test]
fn volatile_stack_depth_requires_live_copies_and_private_spills() {
    let src=ORDERED_STACK.replace("x19","x15")
        .replace("stp x20,x15","stp x20,x19").replace("ldp x20,x15","ldp x20,x19")
        .replace("mov x15,#1\nLnext:", "mov x15,#1\n    add x20,sp,#544\nLnext:")
        .replace("    add x8,sp,#544\n","")
        .replace("[x8,x22]","[x20,x22]").replace("[x8,x15]","[x20,x15]")
        .replace("str x10,[sp,#8]", "str x10,[sp,#8]\n    str x15,[sp]\n    bl _end_order\n    ldr x15,[sp]\n    ldr x10,[sp,#8]")
        .replace("cmp x22,#1","mov x19,x15\n    bl _end_order\n    mov x15,x19\n    ldr x10,[sp,#8]\n    cmp x22,#1");
    let d = signature_case(&src, "_order");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(!d.pseudocode.contains("entry_x20"));
    for bad in [
        src.replace("b.lo Lpush", "b.ls Lpush"),
        src.replace("str x15,[sp]", "str x15,[sp]\n    strb wzr,[sp,#7]"),
        src.replace("mov x19,x15", "mov x19,x0"),
        src.replace("mov x15,x19", "mov x15,x1"),
        src.replace("clz x10,x0", "mov x10,x0"),
        src.replace("#544", "#536"),
        src.replace("add x15,x15,#1", "add x15,x15,#2"),
        src.replace(
            "strb w10,[x20,x15]",
            "strb w10,[x20,x15]\n    strb wzr,[x20,#3]",
        ),
    ] {
        let d = signature_case(&bad, "_order");
        assert_ne!(d.rendering, Rendering::Ssa, "{bad}");
    }
}
