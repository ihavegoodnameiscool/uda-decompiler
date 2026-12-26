use super::*;

#[test]
fn deep_forwarding_preserves_holes_and_widths() {
    let mut asm = String::from(".text\n");
    for n in 0..96 {
        asm.push_str(&format!(".globl _f{n}\n_f{n}:\n b _f{}\n", n + 1));
    }
    asm.push_str(".globl _f96\n_f96:\n add w0,w0,w4\n ret\n");
    let d = signature_case(&asm, "_f0");
    assert_eq!(d.inputs, ["x0", "x4"]);
    let site = &d.call_inputs[0];
    assert!(!site.partial);
    assert_eq!(site.arguments.as_ref().unwrap()[1].read_width, Some(32));
}

#[test]
fn result_hints_follow_copies_and_stop_at_overwrites() {
    let src = SIGNATURES.replace(
        "    ldr w0, [x0",
        "    mov x9,x0\n    mov x0,#7\n    ldr w0, [x9",
    );
    let d = signature_case(&src, "_first");
    assert_eq!(
        d.call_inputs[0].result_view,
        Some(Type::Pointer {
            access_bits: Some(32)
        })
    );
    let d = signature_case(
        &src.replace("    ldr w0, [x9", "    mov x9,x1\n    ldr w0, [x9"),
        "_first",
    );
    assert_eq!(d.call_inputs[0].result_view, Some(Type::Bits(64)));
}

fn framed() -> String {
    SIGNATURES
        .replace(
            "    mov x9, #73\n    stp x8,x9,[sp]",
            "    str x8,[sp]\n    mov x9,#73\n    str x9,[sp,#8]",
        )
        .replace(
            "    ldp x8,x9,[sp]",
            r#"    stp x29,x30,[sp,#-16]!
    mov x29,sp
    cbz x0,Lzero
    ldr x8,[x29,#16]
    b Lcommon
Lzero:
    ldr x8,[sp,#16]
Lcommon:
    ldr x9,[sp,#24]
    ldp x29,x30,[sp],#16"#,
        )
}

#[test]
fn framed_stack_inputs_survive_a_join_and_interleaved_setup() {
    let bytes = compile(&framed(), "arm64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let root = s.resolve(Some("_with_stack")).unwrap();
    let leaf = s.resolve(Some("_ten")).unwrap();
    let a = s.decompile(root).unwrap();
    let b = s.decompile(leaf).unwrap();
    assert_eq!(b.inputs.len(), 10, "{}", b.pseudocode);
    assert_eq!(
        a.call_inputs[0].stack_arguments.len(),
        2,
        "{}",
        a.pseudocode
    );
    let programs = [(root, a.ssa.unwrap()), (leaf, b.ssa.unwrap())].into();
    for x in [0, 1, 808, u64::MAX, u64::MAX - 27] {
        let got = interpreter::run(
            &programs,
            root,
            &[x, 1, 2, 3, 4, 5, 6, 7],
            &mut Default::default(),
            0,
        );
        assert_eq!(got, x.wrapping_sub(3));
    }
}

#[test]
fn stack_recovery_rejects_mutation_holes_and_changed_store_sources() {
    for change in [
        "str x0,[sp,#16]\n    ldr x9,[sp,#24]",
        "ldr x9,[sp,#32]",
        "ldr w9,[sp,#24]",
    ] {
        let d = signature_case(&framed().replace("ldr x9,[sp,#24]", change), "_ten");
        assert!(
            !d.inputs.iter().any(|r| r.starts_with("stack_")),
            "{}",
            d.pseudocode
        );
    }
    let d = signature_case(
        &framed().replace("mov x9,#73", "mov x8,#3\n    mov x9,#73"),
        "_with_stack",
    );
    assert!(d.call_inputs[0].stack_arguments.is_empty());
    assert!(d.call_inputs[0].partial);
}

#[test]
fn recursive_forwarding_reaches_a_fixed_point_and_keeps_unresolved_inputs() {
    let src = r#"
.text
.globl _start_here
_start_here:
    b _left
.globl _left
_left:
    cbz w0,Lone
    sub w0,w0,#1
    b _right
Lone:
    mov x0,x5
    ret
.globl _right
_right:
    cbz w2,Ltwo
    sub w2,w2,#1
    b _left
Ltwo:
    mov x0,x4
    ret
"#;
    let d = signature_case(src, "_start_here");
    assert_eq!(d.inputs, ["x0", "x2", "x4", "x5"]);
    assert!(!d.call_inputs[0].partial);
    let d = signature_case(&src.replace("mov x0,x4\n    ret", "br x8"), "_start_here");
    assert_eq!(d.inputs, ["x0", "x2", "x5"]);
    assert!(d.call_inputs[0].partial);
}

#[test]
fn dynamic_format_fields_match_their_own_stack_slots() {
    let src = SIGNATURES
        .replace("items: %lld", "items: %*.*s")
        .replace("    str x0,[sp]", "    stp x1,x2,[sp]\n    str x3,[sp,#16]")
        .replace("    stp x29,x30,[sp,#16]", "    stp x29,x30,[sp,#32]")
        .replace("    ldp x29,x30,[sp,#16]", "    ldp x29,x30,[sp,#32]")
        .replace("sp,sp,#32", "sp,sp,#48");
    let d = signature_case(&src, "_display");
    let site = &d.call_inputs[0];
    assert!(site.partial);
    assert_eq!(
        site.stack_arguments
            .iter()
            .map(|s| (s.offset, s.inferred_type))
            .collect::<Vec<_>>(),
        [(0, "i32"), (8, "i32"), (16, "cstr")],
        "{}",
        d.pseudocode
    );
}

#[test]
fn fixed_stack_inputs_across_a_verified_register_only_call() {
    let src = framed().replace(
        "    cbz x0,Lzero",
        r#"    mov x1,#0
    mov x2,#0
    mov x3,#0
    mov x4,#0
    mov x5,#0
    mov x6,#0
    mov x7,#0
    bl _increment
    cbz x0,Lzero"#,
    ) + "\n.text\n.globl _increment\n_increment:\n    add x0,x0,#1\n    ret\n";
    let bytes = compile(&src, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let addr = |n| s.resolve(Some(n)).unwrap();
    let root = addr("_with_stack");
    let callee = addr("_ten");
    let inc = addr("_increment");
    let a = s.decompile(root).unwrap();
    let b = s.decompile(callee).unwrap();
    let c = s.decompile(inc).unwrap();
    assert_eq!(b.inputs.len(), 10, "{}", b.pseudocode);
    assert_eq!(
        a.call_inputs[0].stack_arguments.len(),
        2,
        "{}",
        a.pseudocode
    );
    let programs = [
        (root, a.ssa.unwrap()),
        (callee, b.ssa.unwrap()),
        (inc, c.ssa.unwrap()),
    ]
    .into();
    for x in [0, 1, 808, u64::MAX, u64::MAX - 28] {
        let got = interpreter::run(
            &programs,
            root,
            &[x, 1, 2, 3, 4, 5, 6, 7],
            &mut Default::default(),
            0,
        );
        assert_eq!(got, x.wrapping_sub(2));
    }
}

const GUARDED_PATH: &str = r#"
.text
.globl _top
_top:
    b _relay
.globl _relay
_relay:
    mov x0,#0
    b _gate
.globl _gate
_gate:
    cbnz x0,Ldispatch
    mov x0,x1
    ret
Ldispatch:
    b _unknown
.globl _unknown
_unknown:
    mov x8,x0
    mov x0,x1
    br x8
"#;

#[test]
fn constant_gate_bounds_forwarding_without_changing_the_other_path() {
    let bytes = compile(GUARDED_PATH, "arm64");
    let image = Image::parse(&bytes).unwrap();
    let session = Session::new(&image).unwrap();
    for name in ["_top", "_relay"] {
        let d = session
            .decompile(session.resolve(Some(name)).unwrap())
            .unwrap();
        let c = &d.call_inputs[0];
        assert!(!c.partial, "{}", d.pseudocode);
        assert!(c.site_evidence.unwrap().contains("constant argument"));
        assert!(!d.pseudocode.contains("..."), "{}", d.pseudocode);
    }
    let gate = session
        .decompile(session.resolve(Some("_gate")).unwrap())
        .unwrap();
    assert!(gate.call_inputs[0].partial);
    for src in [
        GUARDED_PATH.replace("mov x0,#0", "mov x0,#1"),
        GUARDED_PATH.replace("mov x0,#0", "mov x0,#0\n mov x0,x1"),
        GUARDED_PATH.replace("cbnz x0", "mov x0,x1\n cbnz x0"),
        GUARDED_PATH.replace("cbnz x0", "cbz x0"),
        GUARDED_PATH.replace("mov x0,#0", "cbz x1,Lskip\n mov x0,#0\nLskip:"),
        GUARDED_PATH.replace("mov x0,x1\n    ret", "b _unknown"),
    ] {
        let d = signature_case(&src, "_top");
        assert!(d.call_inputs[0].partial, "{src}\n{}", d.pseudocode);
    }
}

#[test]
fn guarded_calls_are_distinct_before_the_join_and_follow_register_width() {
    let src = GUARDED_PATH
        .replace(
            "mov x0,#0\n    b _gate",
            "
    cbz x1,Lsecond
    mov x0,#0x100000000
    b _gate
Lsecond:
    mov x0,#1
    b _gate",
        )
        .replace("cbnz x0", "cbnz w0");
    let d = signature_case(&src, "_relay");
    assert_eq!(d.call_inputs.len(), 2);
    assert!(
        !d.call_inputs[0].partial && d.call_inputs[1].partial,
        "{}",
        d.pseudocode
    );
    let top = signature_case(&src, "_top");
    assert!(top.call_inputs[0].partial, "{}", top.pseudocode);
    let d = signature_case(&src.replace("cbnz w0", "cbnz x0"), "_relay");
    assert!(d.call_inputs.iter().all(|c| c.partial));
}

#[test]
fn a_nonreturning_branch_cannot_supply_a_value_to_the_shared_call() {
    let src = r#"
.text
.globl _fork
_fork:
    cbnz x0,Lfinish
    bl _die
Lfinish:
    bl _finish
.globl _die
_die:
    bl _abort
.globl _finish
_finish:
    add x0,x0,x1
    bl _abort
"#;
    let d = signature_case(src, "_fork");
    assert_eq!(d.call_inputs.len(), 2);
    assert!(
        !d.pseudocode.contains("unknown_after_call"),
        "{}",
        d.pseudocode
    );
    assert!(d.graph.blocks.iter().any(|b| {
        b.instructions
            .last()
            .is_some_and(|i| i.inferred_no_return && i.address == d.call_inputs[0].address)
            && b.successors.is_empty()
    }));
    let d = signature_case(
        &src.replace(
            "_die:\n    bl _abort",
            "_die:\n    cbnz x0,Lret\n bl _abort\nLret:\n ret",
        ),
        "_fork",
    );
    assert!(
        !d.graph
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .any(|i| i.address == d.call_inputs[0].address && i.no_return)
    );
}

#[test]
fn a_cycle_only_closes_when_all_open_exits_are_excluded() {
    let src = GUARDED_PATH.replace(
        "_relay:\n    mov x0",
        "_relay:\n    cbz x1,Lbase\n    b _back\nLbase:\n    mov x0",
    );
    let src = format!("{src}\n.globl _back\n_back:\n sub x1,x1,#1\n b _relay\n");
    let d = signature_case(&src, "_top");
    assert!(!d.call_inputs[0].partial, "{}", d.pseudocode);
    let open = src.replace("_back:\n", "_back:\n cbz x0,Lother\n") + "Lother:\n b _unknown\n";
    let d = signature_case(&open, "_top");
    assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
}

#[test]
fn interior_join_requires_a_terminal_callee_and_independent_path() {
    let src = format!(
        ".text\n.globl _join\n_join:\n cbz x0,Lother\n bl _fail\nLmerge:\n add x0,x0,x1\n ret\nLother:\n mov x1,#2\n b Lmerge\n{}\n.globl _fail\n_fail:\n bl _abort",
        " nop\n".repeat(80)
    );
    let terminal = |src: &str| {
        let d = signature_case(src, "_join");
        d.graph.blocks.iter().any(|b| {
            b.instructions
                .last()
                .is_some_and(|i| i.address == d.call_inputs[0].address && i.inferred_no_return)
                && b.successors.is_empty()
        })
    };
    assert!(terminal(&src));
    assert!(!terminal(&src.replace("bl _abort", "ret")));
    assert!(!terminal(
        &src.replace("cbz x0,Lother", "nop")
            .replace("add x0,x0,x1", "cbz x0,Lmerge")
    ));
}
