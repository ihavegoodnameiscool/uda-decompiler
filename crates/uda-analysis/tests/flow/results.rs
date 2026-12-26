use super::*;
use uda_analysis::{
    ReturnConvention as Conv, Source,
    ssa::{Exit, Op},
};

const SRC: &str = include_str!("../fixtures/results.s");

#[test]
fn results_cross_calls_once_and_in_register_order() {
    let bytes = compile(SRC, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let sess = Session::new(&img).unwrap();
    let addr = |name: &str| sess.resolve(Some(name)).unwrap();
    let get = |name: &str| sess.decompile(addr(name)).unwrap();
    let mut programs = BTreeMap::new();
    for name in [
        "_split",
        "_consume",
        "_branch_pair",
        "_take_second",
        "_fill",
        "_forward",
        "_use_buffer",
        "_plus",
        "_locals",
    ] {
        let d = get(name);
        assert_ne!(d.rendering, Rendering::Registers, "{}", d.pseudocode);
        programs.insert(addr(name), d.ssa.unwrap());
    }
    for (name, second_bits) in [("_split", 64), ("_branch_pair", 32)] {
        let s = &programs[&addr(name)];
        assert_eq!(s.convention, Conv::Pair { second_bits });
        assert!(s.blocks.iter().any(|b| matches!(b.exit, Exit::Pair(..))));
    }
    let d = get("_consume");
    assert_eq!(
        d.pseudocode.matches("_split(").count(),
        1,
        "{}",
        d.pseudocode
    );
    assert!(
        d.pseudocode.contains("(result, result_hi) = _split("),
        "{}",
        d.pseudocode
    );
    let d = get("_use_buffer");
    let c = &d.call_inputs[0];
    assert_eq!(c.convention, Conv::Indirect);
    assert!(matches!(&c.output_sources[..], [Source::Write(_)]));
    assert!(
        d.pseudocode.contains("out = ") && d.pseudocode.contains("u8 buffer[24]"),
        "{}",
        d.pseudocode
    );
    for name in ["_fill", "_forward", "_alias"] {
        let d = get(name);
        assert_eq!(
            d.ssa.unwrap().convention,
            Conv::Indirect,
            "{}",
            d.pseudocode
        );
        assert!(
            d.pseudocode.starts_with("void ")
                && d.pseudocode.contains("ptr out /* x8 */")
                && !d.pseudocode.contains("arg9"),
            "{}",
            d.pseudocode
        );
    }
    let local = get("_locals");
    assert_eq!(local.rendering, Rendering::Ssa, "{}", local.pseudocode);
    assert!(
        local.pseudocode.contains("local")
            && !local.pseudocode.contains("entry_")
            && !local.pseudocode.contains("store"),
        "{}",
        local.pseudocode
    );
    let numbers = [0u64, 1, 2, u32::MAX as u64, 1 << 32, 1 << 63, u64::MAX];
    for a in numbers {
        let run = |name: &str, args: &[u64]| {
            interpreter::run(&programs, addr(name), args, &mut Default::default(), 0)
        };
        assert_eq!(run("_consume", &[a]), a.wrapping_sub(3) ^ a.wrapping_add(7));
        assert_eq!(run("_take_second", &[a]), if a == 0 { 35 } else { 17 });
        for b in numbers {
            assert_eq!(run("_use_buffer", &[a, b]), a.wrapping_add(b));
            let slot = (a as u32).wrapping_add(if b == 0 { 0 } else { 5 });
            assert_eq!(
                run("_locals", &[a, b]),
                a.wrapping_add(1).wrapping_add(slot.into())
            );
        }
    }
}

#[test]
fn reject_incomplete_results_and_clobbered_registers() {
    for (from, to, name) in [
        ("mov w1,#35", "nop", "_branch_pair"),
        ("eor x0,x0,x1", "mov x1,#1\n eor x0,x0,x1", "_split"),
        ("mov x19,x8", "mov x19,x1", "_alias"),
        ("mov x19,x8", "mov x19,x8\n mov x19,x1", "_alias"),
        ("str x0,[x19]", "str x0,[x8]", "_alias"),
        (
            "str x0,[x19]",
            "cbz x0,Ldone\n str x0,[x19]\nLdone:",
            "_alias",
        ),
    ] {
        let d = signature_case(&SRC.replace(from, to), name);
        assert_eq!(
            d.ssa.unwrap().convention,
            Conv::Scalar,
            "{to} {}",
            d.pseudocode
        );
    }
}

#[test]
fn unsafe_slots_stay_in_memory() {
    for (from, to) in [
        ("str w0,[x29,#24]", "nop"),
        ("str w0,[x29,#24]", "str x0,[x29,#24]"),
        ("str w0,[x29,#24]", "str w0,[x29,#26]"),
        ("str w0,[x29,#24]", "sub x29,x29,#8\n str w0,[x29,#24]"),
        ("    bl _plus", "    bl _fill"),
        (
            "    bl _plus",
            "    add sp,sp,#32\n bl _plus\n sub sp,sp,#32",
        ),
        ("ldp x29,x30,[sp],#48", "ldp x29,x20,[sp],#48"),
    ] {
        let d = signature_case(&SRC.replace(from, to), "_locals");
        let s = d.ssa.unwrap();
        assert!(
            s.values.iter().any(|v| matches!(v.op, Op::Store { .. })),
            "{to} {}",
            d.pseudocode
        );
        assert!(s.values.iter().all(|v| !v.location.starts_with("slot_")));
    }
}

#[test]
fn compiled_records_and_locals_match_source() {
    for lang in ["c", "c++"] {
        for opt in ["-O0", "-O2"] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = tmp.path().join("records.dylib");
            let path =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/records.c");
            assert!(
                Command::new("cc")
                    .args(["-arch", "arm64", "-x", lang, opt, "-dynamiclib"])
                    .arg(path)
                    .arg("-o")
                    .arg(&lib)
                    .status()
                    .unwrap()
                    .success()
            );
            let bytes = fs::read(lib).unwrap();
            let img = Image::parse(&bytes).unwrap();
            let s = Session::new(&img).unwrap();
            let addr = |name: &str| s.resolve(Some(name)).unwrap();
            let mut programs = BTreeMap::new();
            for name in [
                "_make_pair",
                "_consume_pair",
                "_make_record",
                "_consume_record",
                "_locals",
            ] {
                let d = s.decompile(addr(name)).unwrap();
                assert_eq!(d.rendering, Rendering::Ssa, "{lang} {opt} {}", d.pseudocode);
                if name == "_consume_record" {
                    assert!(
                        d.pseudocode.contains("bits64 buffer[3]")
                            && d.pseudocode.contains("out = buffer")
                            && d.pseudocode.contains("buffer[2]")
                            && !d.pseudocode.contains("load64("),
                        "{}",
                        d.pseudocode
                    );
                }
                assert!(!d.pseudocode.contains("entry_"), "{}", d.pseudocode);
                programs.insert(addr(name), d.ssa.unwrap());
            }
            let inputs = [
                0u64,
                1,
                2,
                3,
                1 << 31,
                u32::MAX.into(),
                1 << 32,
                1 << 63,
                u64::MAX - 1,
                u64::MAX,
            ];
            for a in inputs {
                for b in inputs {
                    let sum = a.wrapping_add(b);
                    let pair = sum.wrapping_sub(a ^ b);
                    let slot = (b as u32).wrapping_add(if a & 1 == 0 { 3 } else { 0 });
                    for (name, want) in [
                        ("_consume_pair", pair),
                        ("_consume_record", (a ^ b).wrapping_add(sum)),
                        ("_locals", pair.wrapping_add(slot.into())),
                    ] {
                        assert_eq!(
                            interpreter::run(
                                &programs,
                                addr(name),
                                &[a, b],
                                &mut Default::default(),
                                0
                            ),
                            want,
                            "{lang} {opt} {name} {a} {b}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn sysv_integer_pair_keeps_both_words() {
    let src = r#"
.text
.globl _split
_split:
    mov %rdi,%rax
    add $1,%rax
    mov %rdi,%rdx
    sub $1,%rdx
    ret
.globl _consume
_consume:
    push %rbp
    call _split
    xor %rdx,%rax
    pop %rbp
    ret
"#;
    let bytes = compile(src, "x86_64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let start = s.resolve(Some("_consume")).unwrap();
    let pair = s.resolve(Some("_split")).unwrap();
    let caller = s.decompile(start).unwrap();
    let callee = s.decompile(pair).unwrap();
    assert_eq!(
        callee.ssa.as_ref().unwrap().convention,
        Conv::Pair { second_bits: 64 },
        "{}",
        callee.pseudocode
    );
    assert_eq!(caller.rendering, Rendering::Ssa, "{}", caller.pseudocode);
    let programs = BTreeMap::from([(start, caller.ssa.unwrap()), (pair, callee.ssa.unwrap())]);
    for a in [0u64, 1, 2, 3, u64::MAX] {
        assert_eq!(
            interpreter::run(&programs, start, &[a], &mut Default::default(), 0),
            a.wrapping_add(1) ^ a.wrapping_sub(1)
        );
    }
}

#[test]
fn conditional_second_word_keeps_unknown_entry_explicit() {
    let src = r#"
.text
.globl _maybe
_maybe:
    cbz x0,Ldone
    add x8,x0,#17
Ldone:
    mov x1,x8
    ret
.globl _take
_take:
    stp x29,x30,[sp,#-16]!
    bl _maybe
    cbz x0,Lempty
    mov x0,x1
Lempty:
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_maybe");
    assert_eq!(d.rendering, Rendering::PartialSsa, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("unknown_entry_x8") && d.pseudocode.contains("return ("),
        "{}",
        d.pseudocode
    );
    assert_eq!(d.inputs, ["x0"]);
    let caller = signature_case(src, "_take");
    assert_eq!(
        caller.call_inputs[0].convention,
        Conv::Pair { second_bits: 64 }
    );
    let unsafe_use = signature_case(
        &src.replace("mov x1,x8", "ldr x0,[x8]\n mov x1,x8"),
        "_maybe",
    );
    assert_eq!(
        unsafe_use.rendering,
        Rendering::Registers,
        "{}",
        unsafe_use.pseudocode
    );
}

#[test]
fn indirect_call_result_does_not_supply_scalar_on_a_join() {
    let src = SRC.replace(
        "    bl _forward\n    ldr x0,[sp,#24]",
        "    cbz x0,Lskipfill\n    bl _forward\nLskipfill:",
    );
    let d = signature_case(&src, "_use_buffer");
    assert_eq!(d.rendering, Rendering::PartialSsa, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("unknown_after_call(x0)") && !d.pseudocode.contains(" = _forward("),
        "{}",
        d.pseudocode
    );
}

#[test]
fn bounded_buffer_rejects_spill_overlap_and_incomplete_writes() {
    for (from, to) in [
        ("add x8,sp,#8", "add x8,sp,#16"),
        ("str x9,[x8,#16]", "str x9,[x8,#24]"),
        ("add x8,sp,#8", "add x8,sp,#8\n mov x2,x8"),
        ("add x8,sp,#8", "str x1,[sp,#16]\n add x8,sp,#8"),
    ] {
        let d = signature_case(&SRC.replace(from, to), "_use_buffer");
        let s = d.ssa.unwrap();
        assert!(
            !s.values
                .iter()
                .any(|v| matches!(v.op, Op::LocalArray { .. })),
            "{to} {}",
            d.pseudocode
        );
        assert!(s.values.iter().any(|v| matches!(v.op, Op::Store { .. })));
    }
}

#[test]
fn pair_evidence_crosses_tail_and_regular_wrappers_until_clobbered() {
    let src = SRC.replace("bl _split", "bl _through")
        + r#"
.globl _through
_through:
    stp x29,x30,[sp,#-16]!
    bl _tail
    ldp x29,x30,[sp],#16
    ret
.globl _tail
_tail:
    b _split
"#;
    let bytes = compile(&src, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let session = Session::new(&img).unwrap();
    let addr = |name| session.resolve(Some(name)).unwrap();
    let mut programs = BTreeMap::new();
    for name in ["_split", "_tail", "_through", "_consume"] {
        let d = session.decompile(addr(name)).unwrap();
        let s = d.ssa.unwrap_or_else(|| panic!("{}", d.pseudocode));
        if name != "_consume" {
            assert_eq!(
                s.convention,
                Conv::Pair { second_bits: 64 },
                "{}",
                d.pseudocode
            );
        }
        programs.insert(addr(name), s);
    }
    for a in [0u64, 2, 10, u64::MAX] {
        assert_eq!(
            interpreter::run(
                &programs,
                addr("_consume"),
                &[a],
                &mut Default::default(),
                0
            ),
            a.wrapping_add(7) ^ a.wrapping_sub(3)
        );
    }
    let replaced = src.replace("bl _tail", "bl _tail\n    mov x1,#9");
    for name in ["_tail", "_split"] {
        assert_eq!(
            signature_case(&replaced, name).ssa.unwrap().convention,
            Conv::Scalar
        );
    }
}

#[test]
fn output_buffer_and_explicit_scalar_survive_a_tail_wrapper() {
    let src = SRC.replace("str x9,[x8,#16]", "str x9,[x8,#16]\n    mov w0,#17");
    for name in ["_fill", "_forward"] {
        let d = signature_case(&src, name);
        let s = d.ssa.unwrap();
        assert_eq!(s.convention, Conv::BufferAndValue, "{}", d.pseudocode);
        assert!(s.blocks.iter().any(|b| matches!(b.exit, Exit::Return(_))));
        assert!(
            d.pseudocode.contains("ptr out /* x8 */") && !d.pseudocode.starts_with("void "),
            "{}",
            d.pseudocode
        );
    }
    let caller = signature_case(&src.replace("ldr x0,[sp,#24]", "mov x9,x0"), "_use_buffer");
    assert_eq!(caller.call_inputs[0].convention, Conv::BufferAndValue);
    assert!(
        caller.pseudocode.contains(" = _forward(")
            && !caller.pseudocode.contains("unknown_after_call"),
        "{}",
        caller.pseudocode
    );
}

#[test]
fn conditional_output_has_a_bound_without_claiming_every_byte_is_written() {
    let src = SRC.replace("bl _forward", "bl _fill").replace(
        "stp x0,x1,[x8]",
        "cbz x0,Lskip_pair\n stp x0,x1,[x8]\nLskip_pair:",
    );
    let bytes = compile(&src, "arm64");
    let image = Image::parse(&bytes).unwrap();
    let session = Session::new(&image).unwrap();
    let root = session.resolve(Some("_use_buffer")).unwrap();
    let fill = session.resolve(Some("_fill")).unwrap();
    let d = session.decompile(root).unwrap();
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    let programs = [
        (root, d.ssa.unwrap()),
        (fill, session.decompile(fill).unwrap().ssa.unwrap()),
    ]
    .into();
    for x in [0, 1, u64::MAX] {
        let mut mem = interpreter::Memory::new();
        let got = interpreter::run(&programs, root, &[x, 3], &mut mem, 0);
        assert_eq!(got, x.wrapping_add(3));
        assert_eq!(mem.contains_key(&(0x100000 - 40)), x != 0);
    }
    for bad in ["str x9,[x8,#24]", "mov x10,x8\n str x9,[x10,#16]"] {
        let d = signature_case(&src.replace("str x9,[x8,#16]", bad), "_use_buffer");
        assert_ne!(d.rendering, Rendering::Ssa, "{bad} {}", d.pseudocode);
    }
}

const OPTIONAL_WORD: &str = r#"
.text
.globl _maybe
_maybe:
    cbz x0,Lempty
    ldr x1,[x0,#8]
    ldr x0,[x0]
    ret
Lempty:
    mov x0,#0
    ret
.globl _use
_use:
    stp x29,x30,[sp,#-16]!
    bl _maybe
    cbz x0,Lskip
    bl _consume
Lskip:
    ldp x29,x30,[sp],#16
    ret
.globl _consume
_consume:
    add x0,x0,x1
    ret
"#;

#[test]
fn guarded_second_result_is_local_to_the_checked_invocation() {
    let d = signature_case(OPTIONAL_WORD, "_use");
    let c = &d.call_inputs[0];
    assert!(c.guarded_second, "{}", d.pseudocode);
    assert_eq!(c.convention, Conv::Pair { second_bits: 64 });
    assert_eq!(
        d.call_inputs[1].arguments.as_ref().unwrap()[1].sources,
        [Source::CallResult(c.address)]
    );
    assert!(!d.pseudocode.contains("unknown_after_call"));
    assert_eq!(d.pseudocode.matches("_maybe(").count(), 1);
    assert!(d.pseudocode.contains("second result inferred"));
    let callee = signature_case(OPTIONAL_WORD, "_maybe");
    assert_eq!(callee.ssa.unwrap().convention, Conv::Scalar);
}

#[test]
fn missing_guard_or_missing_payload_retains_clobber() {
    for body in [
        OPTIONAL_WORD.replace("cbz x0,Lskip", "nop"),
        OPTIONAL_WORD.replace("cbz x0,Lskip", "cbnz x0,Lskip"),
        OPTIONAL_WORD.replace("cbz x0,Lskip", "cbz w0,Lskip"),
        OPTIONAL_WORD.replace("cbz x0,Lskip", "cbz x2,Lskip"),
        OPTIONAL_WORD.replace("mov x0,#0", "mov x0,#1"),
        OPTIONAL_WORD.replace("ldr x1,[x0,#8]", "mov x1,x1"),
        OPTIONAL_WORD.replace("ldr x1,[x0,#8]", "ldr w1,[x0,#8]"),
        OPTIONAL_WORD.replace("Lskip:\n", "Lskip:\n mov x0,x1\n"),
    ] {
        let d = signature_case(&body, "_use");
        assert!(!d.call_inputs[0].guarded_second, "{body}\n{}", d.pseudocode);
        assert!(
            d.call_inputs[1].arguments.as_ref().unwrap()[1]
                .sources
                .iter()
                .any(|s| matches!(s, Source::Clobbered(_))),
            "{body}\n{}",
            d.pseudocode
        );
    }
}

#[test]
fn saved_output_survives_a_nested_call_without_claiming_initialization() {
    let src = SRC.replace("bl _forward", "bl _fill").replace(
        "    stp x0,x1,[x8]\n    add x9,x0,x1\n    str x9,[x8,#16]",
        r#"    sub sp,sp,#48
    stp x20,x19,[sp,#16]
    stp x29,x30,[sp,#32]
    add x29,sp,#32
    mov x19,x8
    mov x8,sp
    bl _plus
    cbz x0,Lout
    str x0,[x19]
Lout:
    str x0,[x19,#16]
    ldp x29,x30,[sp,#32]
    ldp x20,x19,[sp,#16]
    add sp,sp,#48"#,
    );
    let d = signature_case(&src, "_use_buffer");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("out = ") && d.pseudocode.contains("load64("),
        "{}",
        d.pseudocode
    );
    for (from, to) in [
        ("str x0,[x19,#16]", "str x0,[x19,#24]"),
        ("mov x8,sp", "mov x8,x19"),
        ("mov x8,sp", "mov x0,x19\n    mov x8,sp"),
        ("mov x8,sp", "cbz x0,Lnested\n    mov x8,sp\nLnested:"),
        ("str x0,[x19]", "str x19,[sp]"),
        ("str x0,[x19]", "str x0,[x19,x1]"),
    ] {
        let d = signature_case(&src.replace(from, to), "_use_buffer");
        assert_ne!(d.rendering, Rendering::Ssa, "{to} {}", d.pseudocode);
    }
}

const MACHINE: &str = r#"
.text
.globl _use_machine
_use_machine:
    sub sp,sp,#48
    stp x20,x19,[sp,#16]
    stp x29,x30,[sp,#32]
    add x29,sp,#32
    stp x0,x1,[sp]
    bl _machine
    b.lo Llow
    mov x0,x9
    b Ldone
Llow:
    bl _machine
    b.lo Ltake
    mov x0,#3
    b Ldone
Ltake:
    mov x0,x19
Ldone:
    ldp x29,x30,[sp,#32]
    ldp x20,x19,[sp,#16]
    add sp,sp,#48
    ret
.globl _machine
_machine:
    ldr x19,[sp]
    ldr x9,[sp,#8]
    cmp x19,x9
    ret
"#;
#[test]
fn machine_flags_and_results_execute_once() {
    check_machine(MACHINE, true);
}

#[test]
fn register_results_feed_a_local_comparison() {
    let src = MACHINE
        .replace("    cmp x19,x9\n", "")
        .replace("    b.lo", "    cmp x19,x9\n    b.lo");
    check_machine(&src, false);
}

fn check_machine(src: &str, flags: bool) {
    let bytes = compile(src, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let root = s.resolve(Some("_use_machine")).unwrap();
    let helper = s.resolve(Some("_machine")).unwrap();
    let d = s.decompile(root).unwrap();
    let child = s.decompile(helper).unwrap();
    assert!(
        child.pseudocode.contains("machine_results"),
        "{}",
        child.pseudocode
    );
    assert_eq!(child.pseudocode.contains("not_carry:"), flags);
    assert_eq!(
        d.pseudocode.matches("_machine(").count(),
        3,
        "{}",
        d.pseudocode
    );
    assert!(
        !d.pseudocode.contains("unknown_condition"),
        "{}",
        d.pseudocode
    );
    let programs = [(root, d.ssa.unwrap()), (helper, child.ssa.unwrap())].into();
    for (a, b) in [(3, 8), (9, 1), (0, u64::MAX), (u64::MAX, 0), (1, 1)] {
        let got = interpreter::run(&programs, root, &[a, b], &mut interpreter::Memory::new(), 0);
        assert_eq!(got, a.min(b));
    }
}

#[test]
fn ambiguous_helper_effects_remain_unresolved() {
    for src in [
        MACHINE.replace("b.lo Ltake", "b.eq Ltake"),
        MACHINE.replace("b.lo Ltake", "cmp x0,#1\n    b.lo Ltake"),
        MACHINE.replace("ldr x9,[sp,#8]", "ldr x9,[sp,#16]"),
        MACHINE.replace("cmp x19,x9", "cmp x19,x9\n    str x9,[sp]"),
        MACHINE.replace("ldr x19,[sp]", "ldr x19,[sp,x1]"),
    ] {
        let d = signature_case(&src, "_machine");
        assert!(
            !d.pseudocode.contains("machine_results"),
            "{}",
            d.pseudocode
        );
    }
}

const SPLIT_CHECK: &str = r#"
.text
.globl _produce
_produce:
    cbz x0,Lzero
    cbz x1,Lempty_tag
    ldp x0,x1,[x0]
    ret
Lzero:
    mov x0,#0
    ret
Lempty_tag:
    mov x0,#-1
    ret
.globl _use_tag
_use_tag:
    stp x29,x30,[sp,#-16]!
    bl _produce
    cmn x0,#1
    b.ne Lconsume
    ldp x29,x30,[sp],#16
    ret
Lconsume:
    bl _consume_tag
.globl _consume_tag
_consume_tag:
    cbnz x0,Lpayload
    bl _abort
Lpayload:
    add x0,x0,x1
    bl _abort
"#;

#[test]
fn payload_guard_can_be_split_across_three_functions() {
    let d = signature_case(SPLIT_CHECK, "_use_tag");
    assert!(d.call_inputs[0].split_guard && d.pseudocode.contains("neither 0 nor -1"));
    assert!(d.call_inputs[0].guarded_second, "{}", d.pseudocode);
    assert!(!d.pseudocode.contains("unknown_after_call"));
    for bad in [
        SPLIT_CHECK.replace("cmn x0,#1", "cmn w0,#1"),
        SPLIT_CHECK.replace("cbnz x0,Lpayload", "cbz x0,Lpayload"),
        SPLIT_CHECK.replace("cbnz x0,Lpayload", "mov x0,#1\n cbnz x0,Lpayload"),
        SPLIT_CHECK.replace("cbnz x0,Lpayload", "mov x8,x1\n cbnz x0,Lpayload"),
        SPLIT_CHECK.replace("mov x0,#-1", "mov x0,#-2"),
        SPLIT_CHECK.replace("ldp x0,x1,[x0]", "ldr x0,[x0]"),
    ] {
        assert!(
            !signature_case(&bad, "_use_tag").call_inputs[0].guarded_second,
            "{bad}"
        );
    }
}

#[test]
fn output_slot_reuse_requires_no_path_back_to_the_call() {
    for (edge, expected) in [("", true), ("cbnz x1,Lagain", false)] {
        let source = SRC
            .replace("add x8,sp,#8", "Lagain:\n add x8,sp,#8")
            .replace(
                "bl _forward",
                &format!("bl _fill\n str xzr,[sp,#16]\n {edge}"),
            );
        let d = signature_case(&source, "_use_buffer");
        let s = d.ssa.unwrap();
        assert_eq!(
            s.values
                .iter()
                .any(|v| matches!(v.op, Op::LocalArray { .. })),
            expected,
            "{}",
            d.pseudocode
        );
        assert!(s.values.iter().any(|v| matches!(v.op, Op::Store { .. })));
    }
}

#[test]
fn status_register_guards_second_result_across_a_copy() {
    let src = r#"
.text
.globl _status
_status:
    cbz x0,Lempty
    ldr x1,[x0,#8]
    mov w9,#1
    b Ljoin
Lempty:
    mov w9,#0
Ljoin:
    mov x0,x9
    ret
.globl _use
_use:
    stp x29,x30,[sp,#-16]!
    bl _status
    tbz w0,#0,Lskip
    str x1,[x19]
Lskip:
    ldp x29,x30,[sp],#16
    ret
"#;
    for guard in ["tbz w0,#0,Lskip", "cmp x0,#1\n mov x9,x0\n b.ne Lskip"] {
        let d = signature_case(&src.replace("tbz w0,#0,Lskip", guard), "_use");
        assert!(d.call_inputs[0].guarded_second, "{}", d.pseudocode);
        assert!(!d.pseudocode.contains("unknown_after_call"));
    }
    for bad in [
        src.replace("mov w9,#0", "mov w9,#3"),
        src.replace("ldr x1,[x0,#8]", "mov x1,x1"),
        src.replace("tbz w0,#0", "tbz w0,#1"),
        src.replace("tbz w0,#0", "tbnz w0,#0"),
        src.replace("Lskip:", "Lskip:\n str x1,[x19,#8]"),
        src.replace("tbz w0,#0,Lskip", "cmp x0,#1\n mov x2,x1\n b.ne Lskip"),
    ] {
        let d = signature_case(&bad, "_use");
        assert!(!d.call_inputs[0].guarded_second, "{bad} {}", d.pseudocode);
    }
}

#[test]
fn saved_result_pointer_can_have_a_branch_local_lifetime() {
    let src = SRC.replace("    bl _forward", "    bl _fill").replace(
        "    stp x0,x1,[x8]\n    add x9,x0,x1\n    str x9,[x8,#16]",
        r#"    stp x20,x19,[sp,#-32]!
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    cbz x0,Lstore
    mov x19,x8
    bl _plus
    mov x8,x19
Lstore:
    str x0,[x8,#16]
    ldp x29,x30,[sp,#16]
    ldp x20,x19,[sp],#32"#,
    );
    let bytes = compile(&src, "arm64");
    let image = Image::parse(&bytes).unwrap();
    let session = Session::new(&image).unwrap();
    let root = session.resolve(Some("_use_buffer")).unwrap();
    let mut programs = BTreeMap::new();
    for name in ["_use_buffer", "_fill", "_plus"] {
        let addr = session.resolve(Some(name)).unwrap();
        let d = session.decompile(addr).unwrap();
        if addr == root {
            assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
        }
        programs.insert(addr, d.ssa.unwrap());
    }
    for x in [0, 1, 42, u64::MAX] {
        let mut mem = interpreter::Memory::new();
        let result = interpreter::run(&programs, root, &[x], &mut mem, 0);
        assert_eq!(result, if x == 0 { 0 } else { x.wrapping_add(1) });
    }
    for bad in [
        src.replace("mov x8,x19", "nop"),
        src.replace("_plus:\n", "_plus:\n    str x0,[x8,#32]\n"),
        src.replace("str x0,[x8,#16]", "str x0,[x8,#24]"),
        src.replace("    bl _plus", "    mov x0,x19\n bl _plus"),
        src.replace("mov x8,x19", "mov x19,x0\n mov x8,x19"),
    ] {
        let d = signature_case(&bad, "_use_buffer");
        assert!(
            !d.ssa
                .unwrap()
                .values
                .iter()
                .any(|v| matches!(v.op, Op::LocalArray { .. })),
            "{bad} {}",
            d.pseudocode
        );
    }
}

#[test]
fn indexed_output_checks_the_largest_reaching_offset() {
    let src = SRC.replace("    bl _forward", "    bl _fill").replace(
        "    stp x0,x1,[x8]\n    add x9,x0,x1\n    str x9,[x8,#16]",
        r#"    stp x20,x19,[sp,#-32]!
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    mov x19,x8
    mov x8,sp
    bl _plus
    str x0,[x19]
    mov w10,#8
    cbz x0,Lend
    mov w10,#16
Lend:
    str x0,[x19,x10]
    ldp x29,x30,[sp,#16]
    ldp x20,x19,[sp],#32"#,
    );
    for (code, expected) in [
        (src.clone(), true),
        (
            src.replace("    bl _fill", "    str x0,[sp]\n    bl _fill"),
            true,
        ),
        (
            src.replace("    bl _fill", "    str x0,[sp,#8]\n    bl _fill"),
            false,
        ),
        (src.replace("mov w10,#16", "mov w10,#17"), false),
        (src.replace("mov w10,#8", "mov x10,x0"), false),
    ] {
        let d = signature_case(&code, "_use_buffer");
        assert_eq!(d.rendering == Rendering::Ssa, expected, "{}", d.pseudocode);
    }
}

#[test]
fn output_read_extent_includes_the_full_access_width() {
    let src = SRC.replace("    bl _forward", "    bl _fill").replace(
        "    stp x0,x1,[x8]\n    add x9,x0,x1\n    str x9,[x8,#16]",
        r#"    stp x20,x19,[sp,#-32]!
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    mov x19,x8
    mov x8,sp
    bl _plus
    ldr x10,[x19,#16]
    str x10,[x19]
    ldp x29,x30,[sp,#16]
    ldp x20,x19,[sp],#32"#,
    );
    let d = signature_case(&src, "_use_buffer");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(d.pseudocode.contains("load64"), "{}", d.pseudocode);
    for bad in [
        src.replace("ldr x10,[x19,#16]", "ldur x10,[x19,#17]"),
        src.replace("ldr x10,[x19,#16]", "ldur x10,[x19,#-1]"),
        src.replace("ldr x10,[x19,#16]", "ldr x10,[x19,x0]"),
    ] {
        let d = signature_case(&bad, "_use_buffer");
        assert_ne!(d.rendering, Rendering::Ssa, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn span_preserves_the_incoming_length_only_on_null_exit() {
    let src = r#"
.text
.globl _consume_span
_consume_span:
    stp x29,x30,[sp,#-16]!
    bl _span
    stp x0,x1,[x5]
    ldp x29,x30,[sp],#16
    ret
.globl _span
_span:
    cmp x3,x1
    b.hi Lempty
    sub x1,x3,x2
    cmp x1,x4
    csel x0,xzr,x2,hi
    ret
Lempty:
    mov x0,#0
    ret
"#;
    let d = signature_case(src, "_span");
    assert_eq!(
        d.ssa.unwrap().convention,
        Conv::Pair { second_bits: 64 },
        "{}",
        d.pseudocode
    );
    let caller = signature_case(src, "_consume_span");
    assert_eq!(
        caller.call_inputs[0].convention,
        Conv::Pair { second_bits: 64 }
    );
    for bad in [
        src.replace("cmp x3,x1", "cmp x3,x4"),
        src.replace("Lempty:\n", "Lempty:\n bl _pthread_self\n"),
        src.replace("mov x0,#0", "mov x0,#1"),
        src.replace("stp x0,x1,[x5]", "str x0,[x5]"),
    ] {
        assert_eq!(
            signature_case(&bad, "_span").ssa.unwrap().convention,
            Conv::Scalar,
            "{bad}"
        );
    }
}

#[test]
fn terminal_argument_lifetime_ends_only_on_proven_zero_path() {
    let src = r#"
.text
.globl _entry
_entry:
    stp x29,x30,[sp,#-16]!
    bl _pthread_self
    mov x0,#0
    bl _wrapper
.globl _wrapper
_wrapper:
    mov x3,x2
    mov x2,#0
    b _guard
.globl _guard
_guard:
    cbz x0,Ldone
    str x3,[x1]
Ldone:
    mov x3,#0
    bl _abort
"#;
    let d = signature_case(src, "_entry");
    assert!(d.pseudocode.contains("unused(x2)"), "{}", d.pseudocode);
    for bad in [
        src.replace("mov x0,#0", "mov x0,#1"),
        src.replace("cbz x0", "cbnz x0"),
        src.replace("mov x3,x2", "str x2,[sp]\n mov x3,x2"),
    ] {
        let d = signature_case(&bad, "_entry");
        assert!(!d.pseudocode.contains("unused(x2)"), "{}", d.pseudocode);
    }
}

#[test]
fn result_bound_requires_a_disjoint_atomic_and_a_safe_tail() {
    let src = SRC.replace("bl _forward", "bl _fill").replace(
        "    stp x0,x1,[x8]\n    add x9,x0,x1\n    str x9,[x8,#16]",
        r#"    stp x20,x19,[sp,#-32]!
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    mov x19,x8
    ldar x9,[x1]
    str x9,[x19,#16]
    cbz x9,Lreturn
    ldp x29,x30,[sp,#16]
    ldp x20,x19,[sp],#32
    b _plus
Lreturn:
    ldp x29,x30,[sp,#16]
    ldp x20,x19,[sp],#32"#,
    );
    let d = signature_case(&src, "_use_buffer");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    for bad in [
        src.replace("ldar x9,[x1]", "ldar x9,[x19]"),
        src.replace("_plus:\n", "_plus:\n    ldr x0,[x8,#32]\n"),
    ] {
        let d = signature_case(&bad, "_use_buffer");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    }
}

#[test]
fn two_word_return_through_shared_epilogue_requires_unanimous_target() {
    let src = SRC.replace("bl _split", "bl _through")
        + r#"
.globl _through
_through:
    stp x29,x30,[sp,#-16]!
    cbz x0,Laltpath
    bl _split
    b Lepi
Laltpath:
    mov x0,#5
    bl _split
Lepi:
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(&src, "_through");
    assert_eq!(
        d.ssa.unwrap().convention,
        Conv::Pair { second_bits: 64 },
        "{}",
        d.pseudocode
    );
    for edit in ["mov x1,#0", "bl _split\n mov x1,#0", "bl _branch_pair"] {
        let bad = src.replace("bl _split\nLepi:", &format!("{edit}\nLepi:"));
        assert_eq!(
            signature_case(&bad, "_through").ssa.unwrap().convention,
            Conv::Scalar
        );
    }
}

#[test]
fn missing_payload_requires_zero_tag_and_a_guard_at_every_call() {
    let src = r#"
.text
.globl _consumer
_consumer:
    stp x29,x30,[sp,#-16]!
    bl _choose
    cbz x0,Lempty
    mov x0,x1
Lempty:
    mov x1,#0
    ldp x29,x30,[sp],#16
    ret
.globl _choose
_choose:
    cbz x0,Lnone
    mov x0,#1
    mov x1,#42
    b Lreturn
Lnone:
    mov x0,#0
    mov x1,x9
Lreturn:
    ret
"#;
    let d = signature_case(src, "_choose");
    assert!(
        d.pseudocode.contains("return (0, _);") && d.pseudocode.contains("42"),
        "{}",
        d.pseudocode
    );
    assert_eq!(d.rendering, Rendering::Ssa);
    let bytes = compile(src, "arm64");
    let image = Image::parse(&bytes).unwrap();
    let session = Session::new(&image).unwrap();
    let start = session.resolve(Some("_consumer")).unwrap();
    let mut programs = BTreeMap::new();
    for name in ["_consumer", "_choose"] {
        let addr = session.resolve(Some(name)).unwrap();
        programs.insert(addr, session.decompile(addr).unwrap().ssa.unwrap());
    }
    for (arg, expected) in [(0, 0), (1, 42), (u64::MAX, 42)] {
        assert_eq!(
            interpreter::run(&programs, start, &[arg], &mut BTreeMap::new(), 0),
            expected
        );
    }
    for bad in [
        src.replace("mov x1,#0", "nop"),
        src.replace("cbz x0,Lempty", "cbnz x0,Lempty"),
        src.replace("mov x0,#0", "mov x0,#2"),
        src.replace("mov x1,x9", "str x9,[x2]\n    mov x1,x9"),
        format!("{src}\n.globl _other\n_other:\n    bl _choose\n    mov x0,x1\n    ret\n"),
    ] {
        let d = signature_case(&bad, "_choose");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    }
}

#[test]
fn forwarded_empty_payload_needs_a_downstream_overwrite() {
    let src = r#"
.text
.globl _top
_top:
    stp x29,x30,[sp,#-16]!
    bl _wrapper
    mov x1,#0
    ldp x29,x30,[sp],#16
    ret
.globl _wrapper
_wrapper:
    stp x29,x30,[sp,#-16]!
    bl _pair
    cbz x0,Ldone
    mov x0,x1
Ldone:
    ldp x29,x30,[sp],#16
    ret
.globl _pair
_pair:
    cbz x0,Lmissing
    mov x0,#1
    mov x1,#42
    b Lout
Lmissing:
    mov x0,#0
    mov x1,x9
Lout:
    ret
"#;
    let d = signature_case(src, "_pair");
    assert!(d.pseudocode.contains("return (0, _);"), "{}", d.pseudocode);
    let through = format!(
        "{}\n.globl _between\n_between:\n    mov x0,#3\n    ret\n",
        src.replace("bl _wrapper", "bl _wrapper\n    bl _between")
    );
    let d = signature_case(&through, "_pair");
    assert!(d.pseudocode.contains("return (0, _);"), "{}", d.pseudocode);
    let observed = through.replace("mov x0,#3", "str x1,[x0]");
    assert_ne!(signature_case(&observed, "_pair").rendering, Rendering::Ssa);
    for use_site in ["mov x0,x1", "cbnz x1,Ldone2\nLdone2:", "nop"] {
        let d = signature_case(&src.replace("mov x1,#0", use_site), "_pair");
        assert!(!d.pseudocode.contains("return (0, _);"), "{}", d.pseudocode);
    }
}

#[test]
fn zero_status_requires_a_fresh_payload_after_the_last_call() {
    let src = r#".text
.globl _use
_use:
    stp x29,x30,[sp,#-16]!
    bl _status
    tbnz w0,#0,Lskip
    str x1,[x19]
Lskip:
    ldp x29,x30,[sp],#16
    ret
.globl _status
_status:
    stp x29,x30,[sp,#-16]!
    cbz x0,Lmissing
    bl _produce
    ldr x1,[x0]
    mov w0,#0
    b Ldone
Lmissing:
    mov w0,#1
Ldone:
    ldp x29,x30,[sp],#16
    ret
.globl _produce
_produce:
    ret
"#;
    let d = signature_case(src, "_use");
    assert!(d.call_inputs[0].zero_payload, "{}", d.pseudocode);
    assert!(d.pseudocode.contains("first is zero"));
    for bad in [
        src.replace("tbnz", "tbz"),
        src.replace("ldr x1,[x0]", "ldr x1,[x0]\n bl _produce"),
        src.replace("Lskip:", "Lskip:\n str x1,[x19,#8]"),
    ] {
        assert!(!signature_case(&bad, "_use").call_inputs[0].zero_payload);
    }
}

#[test]
fn hidden_result_leaf_may_preserve_the_actual_operand_across_a_join() {
    let src = r#"
.text
.globl _fill
_fill:
    stp x0,x1,[x8]
    ret
.globl _join
_join:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    cbz x1,Lskip
    mov x8,sp
    bl _fill
Lskip:
    add x0,x0,#4
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
"#;
    let d = signature_case(src, "_join");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("arg1 + 4") && d.pseudocode.contains("_fill("),
        "{}",
        d.pseudocode
    );
    let bad = src.replace(
        "stp x0,x1,[x8]",
        "stp x0,x1,[x8]\n    cbz x1,Lret\n    mov w0,#4\nLret:",
    );
    let d = signature_case(&bad, "_join");
    assert!(
        d.pseudocode.contains(" = _fill(") && !d.pseudocode.contains("return arg1 + 4"),
        "{}",
        d.pseudocode
    );
}

#[test]
fn merged_clobbers_require_an_unreachable_payload_use() {
    let src = r#"
.text
.globl _use
_use:
    stp x29,x30,[sp,#-16]!
    cbz x0,Lother
    bl _one
    b Ljoin
Lother:
    bl _two
Ljoin:
    mov x2,sp
    mov w0,#0
    bl _optional
    ldp x29,x30,[sp],#16
    ret
.globl _one
_one:
    mov x0,#1
    ret
.globl _two
_two:
    mov x0,#2
    ret
.globl _optional
_optional:
    tbz w0,#0,Ldone
    str x1,[x2]
Ldone:
    ret
"#;
    let d = signature_case(src, "_use");
    assert!(d.pseudocode.contains("unused(x1)"), "{}", d.pseudocode);
    for bad in [
        src.replace("mov w0,#0", "mov w0,#1"),
        src.replace("tbz", "tbnz"),
        src.replace("tbz w0", "str x1,[x2]\n    tbz w0"),
    ] {
        let d = signature_case(&bad, "_use");
        assert!(!d.pseudocode.contains("unused(x1)"), "{}", d.pseudocode);
    }
}

#[test]
fn saved_register_initializer_has_no_scalar_passthrough() {
    let src = r#".text
.globl _parent
_parent:
    stp x19,x30,[sp,#-16]!
    bl _init_regs
    bl _init_regs
    mov x0,x19
    ldp x19,x30,[sp],#16
    ret
.globl _init_regs
_init_regs:
    mov x19,#7
    ret
"#;
    let d = signature_case(src, "_init_regs");
    assert!(
        d.pseudocode.contains("x19: 7") && d.inputs.is_empty(),
        "{}",
        d.pseudocode
    );
    let d = signature_case(&src.replace("mov x19,#7", "mov x19,x0"), "_init_regs");
    assert!(d.inputs.contains(&"x0".to_string()), "{}", d.pseudocode);
}

#[test]
fn copied_boolean_and_payload_require_the_same_live_pair() {
    let src = r#".text
.globl _produce
_produce:
    cbz x0,Lnone
    ldrb w1,[x0]
    cmp x1,#9
    cset w0,lo
    ret
Lnone:
    mov w0,#0
    ret
.globl _use
_use:
    stp x29,x30,[sp,#-16]!
    bl _produce
    mov x9,x0
    mov x8,x1
    mov x1,xzr
    tbz w9,#0,Lempty
    mov x0,x8
    b Lexit
Lempty:
    mov x8,xzr
    mov x0,xzr
Lexit:
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_use");
    assert!(d.call_inputs[0].guarded_second, "{}", d.pseudocode);
    assert!(!d.pseudocode.contains("unknown_after_call"));
    for bad in [
        src.replace("mov x9,x0", "mov x9,x2"),
        src.replace("mov x8,x1", "mov x8,x2"),
        src.replace("mov x8,xzr", "str x8,[x19]"),
        src.replace("ldrb w1,[x0]", "ldrb w2,[x0]"),
        src.replace("tbz w9,#0", "tbz w9,#1"),
        src.replace("mov w0,#0", "mov w0,#2"),
    ] {
        assert!(
            !signature_case(&bad, "_use").call_inputs[0].guarded_second,
            "{bad}"
        );
    }
}

#[test]
fn saved_optional_result_requires_an_overwrite_on_the_empty_arm() {
    let src = r#".text
.globl _produce
_produce:
    cbz x0,Lnone
    ldr x1,[x0]
    ret
Lnone:
    mov x0,#0
    ret
.globl _consumer
_consumer:
    stp x19,x20,[sp,#-32]!
    stp x29,x30,[sp,#16]
    bl _produce
    mov x19,x0
    mov x20,x1
    cbz x0,Lempty
    mov x0,x20
Lempty:
    mov x1,xzr
    ldp x29,x30,[sp,#16]
    ldp x19,x20,[sp],#32
    ret
"#;
    let d = signature_case(src, "_consumer");
    assert!(d.call_inputs[0].guarded_second, "{}", d.pseudocode);
    for bad in [
        src.replace("mov x1,xzr", "str x20,[x19]"),
        src.replace("mov x20,x1", "mov x20,x2"),
        src.replace("mov x0,#0", "mov x0,#8"),
    ] {
        assert!(
            !signature_case(&bad, "_consumer").call_inputs[0].guarded_second,
            "{bad}"
        );
    }
}

#[test]
fn unresolved_forwarder_preserves_parallel_writes_without_inventing_a_call() {
    let source =
        ".text\n.globl _send\n_send:\n ldp x8,x9,[x0]\n ldr x2,[x9,#24]\n mov x0,x8\n br x2\n";
    let d = signature_case(source, "_send");
    assert_eq!(d.rendering, Rendering::PartialSsa, "{}", d.pseudocode);
    assert!(d.call_inputs.is_empty());
    let Exit::Indirect { target, writes, .. } = &d.ssa.as_ref().unwrap().blocks[0].exit else {
        panic!("{}", d.pseudocode)
    };
    assert_eq!(
        writes.iter().map(|(r, _)| r.as_str()).collect::<Vec<_>>(),
        ["x0", "x8", "x9"]
    );
    assert!(writes.iter().all(|(_, v)| v != target));
    assert!(
        d.pseudocode.contains("indirect_jump(x2 = ")
            && !d.pseudocode.contains("return ")
            && d.pseudocode.starts_with("unknown ")
    );
    let store = signature_case(
        &source.replace("mov x0,x8", "str x8,[x0]\n mov x0,x8"),
        "_send",
    );
    assert_eq!(store.rendering, Rendering::Registers);
}

#[test]
fn open_exit_retains_conditional_writes_without_a_call() {
    let d = signature_case(
        ".text\n.globl _jump\n_jump:\n mov x9,#4\n cbz x0,Lnext\n mov x9,#5\nLnext:\n add x10,x1,x9\n br x10",
        "_jump",
    );
    assert_eq!(d.rendering, Rendering::PartialSsa, "{}", d.pseudocode);
    let s = d.ssa.as_ref().unwrap();
    assert!(s.blocks.iter().any(|b| matches!(&b.exit,Exit::Indirect{register,writes,..} if register=="x10" && writes.iter().any(|(r,_)|r=="x9"))));
    assert!(
        d.call_inputs.is_empty()
            && d.pseudocode.contains("indirect_jump(")
            && !d.pseudocode.contains("return ")
    );
}
