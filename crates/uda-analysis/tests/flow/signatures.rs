use super::*;
use uda_analysis::{Source, ssa::Op};

const TLS: &str = include_str!("../fixtures/thread_local.s");

#[test]
fn darwin_thread_local_preserves_inputs_without_inventing_a_target() {
    let d = signature_case(TLS, "_through_tls");
    let site = &d.call_inputs[0];
    assert!(site.target.is_none() && !site.partial);
    assert_eq!(
        site.prototype.as_ref().unwrap().symbol,
        "tlv_descriptor.thunk"
    );
    assert_eq!(site.arguments.as_ref().unwrap()[0].register, "x0");
    assert_eq!(d.inputs, ["x0", "x1"]);
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("arg1")
            && d.pseudocode.contains("arg2")
            && !d.pseudocode.contains("...")
    );
    let caller = signature_case(TLS, "_caller");
    assert!(!caller.call_inputs[0].partial);
    assert_eq!(caller.call_inputs[0].arguments.as_ref().unwrap().len(), 2);
    let d = signature_case(
        &TLS.replace(
            "    ldr x10,[x0]",
            "    bl _pthread_threadid_np\n    ldr x10,[x0]",
        ),
        "_through_tls",
    );
    assert_eq!(
        d.call_inputs[1].arguments.as_ref().unwrap()[1].sources,
        [Source::Entry]
    );
}

#[test]
fn unrelated_function_pointers_do_not_acquire_thread_local_prototypes() {
    for (from, to) in [
        ("ldr x9,[x0]", "ldr x9,[x0,#8]"),
        ("ldr x9,[x0]", "add x0,x0,#8\n    ldr x9,[x0]"),
        ("ldr x9,[x0]", "ldr x9,[x0]\n    mov x0,x1"),
        ("blr x9", "blr x10"),
        (
            "ldr x9,[x0]",
            "cbz x1,Llocal\n    mov x0,x1\nLlocal:\n    ldr x9,[x0]",
        ),
        ("ldr x9,[x0]", "mov x0,x1\n    ldr x9,[x0]"),
    ] {
        let d = signature_case(&TLS.replace(from, to), "_through_tls");
        assert!(
            d.call_inputs[0].partial && d.call_inputs[0].prototype.is_none(),
            "{to} {}",
            d.pseudocode
        );
    }
    let d = signature_case(
        &TLS.replace("    mov x8,x0", "    bl _pthread_self\n    mov x8,x0"),
        "_through_tls",
    );
    assert!(
        d.ssa
            .unwrap()
            .values
            .iter()
            .any(|v| v.location == "x1" && matches!(v.op, Op::Unknown))
    );
}

const BOUNDS: &str = r#"
.text
.globl _open_ended
_open_ended:
    mov x8,x0
    mov x0,x1
    br x8
.globl _from_entry
_from_entry:
    b _open_ended
.globl _after
_after:
    stp x29,x30,[sp,#-16]!
    cbz x0,Lother
    bl _pthread_self
    b Ljoin
Lother:
    bl _pthread_self
Ljoin:
    mov x1,#7
    bl _open_ended
    ldp x29,x30,[sp],#16
    ret
"#;

#[test]
fn clobbered_extras_close_only_the_specific_invocation() {
    let d = signature_case(BOUNDS, "_after");
    let c = d.call_inputs.last().unwrap();
    assert_eq!(c.excluded, ["x2", "x3", "x4", "x5", "x6", "x7"]);
    assert!(
        c.site_evidence.is_some() && !c.partial && c.partial_reason.is_none(),
        "{}",
        d.pseudocode
    );
    assert_eq!(c.arguments.as_ref().unwrap().len(), 2);
    assert!(
        !d.graph
            .warnings
            .iter()
            .any(|s| s.contains("incomplete callee"))
    );
    let d = signature_case(BOUNDS, "_from_entry");
    assert!(d.call_inputs[0].partial && d.call_inputs[0].site_evidence.is_none());
}

#[test]
fn one_unclobbered_path_rewrite_or_possible_pair_keeps_uncertainty() {
    for (from, to) in [
        ("Lother:\n    bl _pthread_self", "Lother:\n    nop"),
        (
            "Lother:\n    bl _pthread_self",
            "Lother:\n    bl _pthread_self\n    mov w3,#1",
        ),
        (
            "Ljoin:\n    mov x1,#7",
            "Ljoin:\n    mov x1,#7\n    mov x2,#2",
        ),
        ("mov x0,x1", "nop"),
    ] {
        let d = signature_case(&BOUNDS.replace(from, to), "_after");
        let site = d.call_inputs.last().unwrap();
        assert!(
            site.partial && site.site_evidence.is_none(),
            "{to} {}",
            d.pseudocode
        );
    }
}

#[test]
fn variadic_command_is_proven_at_the_call_only() {
    for (callee, setup, partial) in [
        ("_open", "mov w1,#2", false),
        ("_open", "mov w1,#0x200", true),
        ("_open", "mov w1,w2", true),
        ("_fcntl", "mov w1,#1", false),
        ("_fcntl", "mov w1,#4", true),
        ("_fcntl", "mov w1,w2", true),
    ] {
        let src = format!(
            ".text\n.globl _run\n_run:\n    stp x29,x30,[sp,#-16]!\n    {setup}\n    bl {callee}\n    ldp x29,x30,[sp],#16\n    ret\n"
        );
        let d = signature_case(&src, "_run");
        let c = &d.call_inputs[0];
        assert_eq!(c.partial, partial, "{}", d.pseudocode);
        assert_eq!(c.site_evidence.is_none(), partial);
        assert!(c.prototype.as_ref().unwrap().variadic);
        assert_eq!(d.pseudocode.contains("..."), partial, "{}", d.pseudocode);
    }
}

#[test]
fn void_prototype_in_one_arm_cannot_define_a_merged_result() {
    let src = r#"
.text
.globl _mixed
_mixed:
    stp x29,x30,[sp,#-16]!
    cbz x0,Ljoin
    bl __tlv_atexit
Ljoin:
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_mixed");
    assert_eq!(
        d.call_inputs[0].prototype.as_ref().unwrap().result,
        Type::Void
    );
    assert_eq!(d.rendering, Rendering::PartialSsa, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("unknown_after_call(x0)")
            && !d.pseudocode.contains(" = _tlv_atexit("),
        "{}",
        d.pseudocode
    );
}

#[test]
fn compiled_thread_local_results_match_source_across_calls() {
    for lang in ["c", "c++"] {
        for opt in ["-O0", "-O2"] {
            let tmp = tempfile::tempdir().unwrap();
            let file = tmp.path().join("tls.dylib");
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/thread_local.c");
            assert!(
                Command::new("cc")
                    .args(["-arch", "arm64", "-dynamiclib", "-x", lang, opt])
                    .arg(path)
                    .arg("-o")
                    .arg(&file)
                    .status()
                    .unwrap()
                    .success()
            );
            let bytes = fs::read(file).unwrap();
            let image = Image::parse(&bytes).unwrap();
            let session = Session::new(&image).unwrap();
            let lookup = session.resolve(Some("_lookup")).unwrap();
            let outer = session.resolve(Some("_outer")).unwrap();
            let d = session.decompile(lookup).unwrap();
            let c = session.decompile(outer).unwrap();
            assert_eq!(d.rendering, Rendering::Ssa, "{lang} {opt} {}", d.pseudocode);
            assert!(d.pseudocode.contains("thread local") && !d.pseudocode.contains("entry_sp"));
            assert_eq!(c.call_inputs[0].arguments.as_ref().unwrap().len(), 2);
            assert!(!c.call_inputs[0].partial);
            let descriptor = d.call_inputs[0].arguments.as_ref().unwrap()[0]
                .value
                .unwrap();
            let programs = BTreeMap::from([(lookup, d.ssa.unwrap()), (outer, c.ssa.unwrap())]);
            let mut mem = interpreter::Memory::new();
            interpreter::store(&mut mem, descriptor, 64, 0x55);
            interpreter::store(&mut mem, descriptor + 16, 64, 0x30);
            let inputs = [0u64, 1, 2, 3, 1 << 31, 1 << 32, 1 << 63, u64::MAX];
            for counter in [5, u64::MAX] {
                interpreter::store(&mut mem, 0x200030, 64, counter);
                for a in inputs {
                    for b in inputs {
                        let expected = a.wrapping_add(counter) ^ b;
                        assert_eq!(
                            interpreter::run(&programs, outer, &[a, b], &mut mem, 0),
                            expected.wrapping_add(1),
                            "{lang} {opt}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn outgoing_stack_data_and_lost_effects_block_abi_bounds() {
    for src in [
        BOUNDS.replace("Ljoin:\n    mov x1", "Ljoin:\n    str x10,[sp]\n    mov x1"),
        BOUNDS.replace(
            "Lother:\n    bl _pthread_self",
            "Lother:\n    bl _pthread_self\n    str x0,[sp,#8]",
        ),
        BOUNDS.replace("br x8", "scvtf d0,x2,#3\n    ret"),
        BOUNDS.replace(
            "br x8",
            "b _lost\n.globl _lost\n_lost:\n    scvtf d0,x2,#3\n    ret",
        ),
    ] {
        let d = signature_case(&src, "_after");
        let c = d.call_inputs.last().unwrap();
        assert!(c.partial && c.site_evidence.is_none(), "{}", d.pseudocode);
    }
}

#[test]
fn two_tail_callers_support_extra_setup_but_cannot_resolve_an_unknown_branch() {
    let src = r#"
.text
.globl _first
_first:
    mov x1, #17
    b _partial
.globl _second
_second:
    mov x1, #23
    b _partial
.globl _partial
_partial:
    add x0,x0,#16
    br x8
"#;
    let d = signature_case(src, "_first");
    assert_eq!(d.call_inputs[0].corroborated, ["x1"]);
    assert!(d.call_inputs[0].partial);
    let mixed = src.replace("mov x1, #23", "mov w1, #23");
    let d = signature_case(&mixed, "_first");
    assert!(d.call_inputs[0].corroborated.is_empty());
}

#[test]
fn forwarded_widths_cross_wrappers_but_stop_on_register_replacement() {
    let src = r#"
.text
.globl _entry
_entry:
    b _wrap
.globl _wrap
_wrap:
    cbz w0,Lwide
    b _narrow
Lwide:
    b _wide
.globl _narrow
_narrow:
    add w0,w0,w2
    ret
.globl _wide
_wide:
    add x0,x0,x2
    ret
"#;
    for (replacement, want) in [("b _wide", 64), ("mov x2,#2\n    b _wide", 32)] {
        let d = signature_case(&src.replace("b _wide", replacement), "_entry");
        let args = d.call_inputs[0].arguments.as_ref().unwrap();
        assert_eq!(args.len(), 2);
        assert_eq!(args[1].register, "x2");
        assert_eq!(args[1].read_width, Some(want));
    }
}

#[test]
fn callback_setup_is_visible_and_remains_tentative() {
    let src = r#"
.text
.globl _caller
_caller:
    stp x29,x30,[sp,#-16]!
    mov x8,x0
    mov x0,#7
    mov x1,#23
    blr x8
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_caller");
    let c = &d.call_inputs[0];
    assert!(c.partial && c.arguments.is_none() && c.prototype.is_none());
    assert_eq!(c.callback_setup, ["x0", "x1"]);
    assert!(
        d.pseudocode.contains("unknown (*arg1)(...)"),
        "{}",
        d.pseudocode
    );
    assert!(
        d.pseudocode.contains("(*arg1)(x0? = 7, x1? = 23, ...)"),
        "{}",
        d.pseudocode
    );
    for (from, to, want) in [
        ("mov x1,#23", "mov x2,#23", vec!["x0"]),
        ("blr x8", "blr x1", vec!["x0"]),
        ("blr x8", "str x1,[sp,#8]\n    blr x8", vec![]),
        ("mov x0,#7", "nop", vec![]),
    ] {
        let d = signature_case(&src.replace(from, to), "_caller");
        assert_eq!(d.call_inputs[0].callback_setup, want);
        assert!(d.call_inputs[0].partial);
    }
}

const SHUFFLE: &str = r#"
.text
.globl _relay
_relay:
    mov x8,x1
    mov x1,x0
    mov x0,x8
    b _open
.globl _open
_open:
    mov x8,x0
    mov x0,x1
    br x8
.globl _candidate
_candidate:
    mov x0,#42
    mov x1,#17
    b _relay
.globl _one
_one:
    stp x29,x30,[sp,#-16]!
    bl _pthread_self
    mov x0,#10
    mov x1,#20
    bl _relay
    ldp x29,x30,[sp],#16
    ret
.globl _two
_two:
    stp x29,x30,[sp,#-16]!
    bl _pthread_self
    mov x0,#30
    mov x1,#40
    bl _relay
    ldp x29,x30,[sp],#16
    ret
"#;

#[test]
fn independent_clobber_bounds_are_site_local() {
    let d = signature_case(SHUFFLE, "_candidate");
    let c = &d.call_inputs[0];
    assert!(!c.partial && c.excluded.is_empty(), "{}", d.pseudocode);
    assert!(d.pseudocode.contains("inferred from independent callers"));
    assert_eq!(c.arguments.as_ref().unwrap().len(), 2);
    let relay = signature_case(SHUFFLE, "_relay");
    assert!(relay.call_inputs[0].partial, "{}", relay.pseudocode);
    let open = signature_case(SHUFFLE, "_open");
    assert!(open.graph.blocks.iter().any(|b| {
        b.instructions
            .iter()
            .any(|i| matches!(i.flow, Flow::Indirect))
    }));
}

#[test]
fn no_consensus_on_conflicts_or_ambiguous_argument_sources() {
    let single = SHUFFLE.split(".globl _two").next().unwrap();
    for src in [
        single.to_owned(),
        single.replace(
            "mov x0,#10",
            "mov x0,#10\n mov x1,#12\n bl _relay\n mov x0,#10",
        ),
        SHUFFLE.replace("mov x1,#40", "mov x1,#40\n mov x2,#3"),
        SHUFFLE.replace("mov x1,#40", "mov x1,#40\n str x0,[sp]"),
        SHUFFLE.replace("mov x1,#17", "mov x1,#17\n mov x2,#3"),
        SHUFFLE.replace("mov x1,#17", "mov x1,#17\n str x9,[sp]"),
        SHUFFLE.replace("mov x1,#17", "nop"),
        SHUFFLE.replace("mov x0,x8", "add x0,x8,#1"),
    ] {
        let d = signature_case(&src, "_candidate");
        assert!(d.call_inputs[0].partial, "{src}\n{}", d.pseudocode);
    }
}

#[test]
fn prefix_inference_checks_other_blocks_and_outgoing_stack_lifetime() {
    let framed = SHUFFLE
        .replace(
            "    mov x0,#42",
            "
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    str x0,[sp,#8]
    mov x0,#42",
        )
        .replace(
            "    b _relay",
            "
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    b _relay",
        );
    let d = signature_case(&framed, "_candidate");
    assert!(!d.call_inputs[0].partial, "{}", d.pseudocode);
    for src in [
        framed.replace("str x0,[sp,#8]", "str x0,[sp,#32]"),
        framed.replace("add sp,sp,#32", "add sp,sp,#16"),
        framed.replace(
            "    ldp x29,x30,[sp,#16]",
            "    bl _relay\n    ldp x29,x30,[sp,#16]",
        ),
        format!(
            "{SHUFFLE}\n.globl _extra\n_extra:\n mov x4,#1\n cbz x0,Lok\n mov x1,#9\nLok:\n b _relay\n"
        ),
    ] {
        let d = signature_case(&src, "_candidate");
        assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
    }
}

#[test]
fn reaching_setup_width_crosses_branches_and_respects_overwrites() {
    let src = r#"
.text
.globl _use
_use:
    mov w0,#1
    b _take
.globl _other
_other:
    mov w0,#2
    cbz x1,Lshared
    mov x2,#1
Lshared:
    b _take
.globl _take
_take:
    add w0,w0,#1
    ret
"#;
    for (other, want) in [("mov w0,#2", Some(32)), ("mov x0,#2", None)] {
        let d = signature_case(&src.replace("mov w0,#2", other), "_use");
        assert_eq!(
            d.call_inputs[0].arguments.as_ref().unwrap()[0].caller_width,
            want
        );
    }
}

#[test]
fn forwarded_views_reach_the_leaf_and_conflicts_follow_them() {
    let src = SIGNATURES
        .replace("    bl _partial", "    bl _outer")
        .replace(
            ".globl _partial",
            "
.globl _outer
_outer:
    b _inner
.globl _inner
_inner:
    b _partial
.globl _partial",
        );
    let d = signature_case(&src, "_inner");
    assert_eq!(
        d.call_inputs[0].result_view,
        Some(Type::Pointer {
            access_bits: Some(32)
        })
    );
    let mixed = signature_case(
        &src.replace("ldr w0, [x0, #4]", "ldr x0, [x0, #8]"),
        "_inner",
    );
    assert_eq!(mixed.call_inputs[0].result_view, None);
}

#[test]
fn wider_bodies_require_three_independent_prefixes() {
    let src = SHUFFLE.replace("mov x0,x8", "add x0,x8,#1");
    let third = src.split_once(".globl _two").unwrap().1;
    let src = format!("{src}\n.globl _three{}", third.replace("_two:", "_three:"));
    let d = signature_case(&src, "_candidate");
    assert_eq!(
        d.call_inputs[0].site_evidence,
        Some("argument count inferred from independent callers")
    );
    for conflict in ["mov w1,#17", "mov x1,#17\n mov x2,#7"] {
        let d = signature_case(&src.replace("mov x1,#17", conflict), "_candidate");
        assert!(d.call_inputs[0].partial);
    }
}

fn chain_voters(count: usize) -> String {
    let mut src = SHUFFLE
        .split(".globl _candidate")
        .next()
        .unwrap()
        .to_owned();
    src.push_str(
        r#"
.globl _candidate
_candidate:
    mov x0,#1
    mov x1,#2
    b _bridge
.globl _bridge
_bridge:
    b _relay
"#,
    );
    for k in 0..count {
        src.push_str(&format!(
            r#"
.globl _voter{k}
_voter{k}:
    stp x29,x30,[sp,#-16]!
    bl _pthread_self
    mov x0,#10
    mov x1,#20
    bl _relay
    ldp x29,x30,[sp],#16
    ret
"#
        ));
    }
    src
}

#[test]
fn transitive_argument_bounds_require_independent_witnesses_and_a_clean_site() {
    let src = chain_voters(4);
    let d = signature_case(&src, "_candidate");
    assert!(!d.call_inputs[0].partial, "{}", d.pseudocode);
    assert!(
        d.pseudocode.contains("forwarded argument count inferred"),
        "{}",
        d.pseudocode
    );
    let d = signature_case(&src, "_bridge");
    assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
    for bad in [
        chain_voters(3),
        src.replacen("mov x1,#20", "mov x1,#20\n mov x2,#3", 1),
        src.replacen("mov x1,#20", "mov x1,#20\n str x0,[sp]", 1),
        src.replace("b _bridge", "str x0,[sp]\n b _bridge"),
        src.replace("b _bridge", "mov x2,#9\n b _bridge"),
        src.replace(
            "_bridge:\n    b _relay",
            "_bridge:\n    cbz x0,Lalt\n b _relay\nLalt:\n b _open",
        ),
    ] {
        let d = signature_case(&bad, "_candidate");
        assert!(d.call_inputs[0].partial, "{bad}\n{}", d.pseudocode);
    }
}

fn local_candidate() -> String {
    SHUFFLE.replace(
        "    mov x0,#42\n    mov x1,#17\n    b _relay",
        r#"
    sub sp,sp,#64
    stp x29,x30,[sp,#48]
    add x29,sp,#48
    strb w1,[sp,#15]
    mov x0,#42
    mov x1,#17
    bl _relay
    sub x0,x29,#33
    bl _read_byte
    ldp x29,x30,[sp,#48]
    add sp,sp,#64
    ret
.globl _read_byte
_read_byte:
    ldrb w0,[x0]
    ret"#,
    )
}

#[test]
fn private_spills_preserve_storage_and_never_supply_stack_arguments() {
    let src = local_candidate();
    for body in [
        src.clone(),
        src.replace("strb w1,[sp,#15]", "stp q0,q1,[sp,#16]")
            .replace("x29,#33", "x29,#32"),
        src.replace("strb w1,[sp,#15]", "stur w1,[x29,#-32]")
            .replace("sub x0,x29,#33", "add x0,sp,#16"),
    ] {
        let d = signature_case(&body, "_candidate");
        let c = &d.call_inputs[0];
        assert!(!c.partial, "{}", d.pseudocode);
        assert_eq!(c.private_stores.len(), 1);
        assert!(c.stack_arguments.is_empty());
        let s = d.ssa.unwrap();
        assert!(
            s.values
                .iter()
                .any(|v| v.address == c.private_stores[0] && matches!(v.op, Op::Store { .. })),
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn stack_setup_keeps_outgoing_data_dead_addresses_and_reused_slots_open() {
    let src = local_candidate();
    for body in [
        src.replace("mov x0,#42", "str x1,[sp]\n mov x0,#42"),
        src.replace("mov x0,#42", "mov x9,sp\n str x1,[x9]\n mov x0,#42"),
        src.replace("mov x0,#42", "str x1,[sp,#24]\n mov x0,#42"),
        src.replace(
            "mov x0,#42",
            "cbz x0,Lskip\n str x1,[sp]\nLskip:\n mov x0,#42",
        ),
        src.replace("sub x0,x29,#33", "add x0,sp,#14"),
        src.replace("    bl _read_byte", "    mov x0,#0\n bl _read_byte"),
        src.replace("sub x0,x29,#33", "str w1,[sp,#12]\n sub x0,x29,#33"),
        src.replace("sub x0,x29,#33", "sub x1,x29,#33"),
        src.replace("add sp,sp,#64", "add sp,sp,#48"),
        src.replace("sp,#15", "sp,#0").replace("x29,#33", "x29,#48"),
    ] {
        let d = signature_case(&body, "_candidate");
        assert!(d.call_inputs[0].partial, "{body}\n{}", d.pseudocode);
        assert!(d.call_inputs[0].private_stores.is_empty());
    }
}

fn dispatch_fixture(adapter: &str, setup: &str, voters: usize) -> String {
    let mut s = format!(
        ".text\n.globl _adapter\n_adapter:\n{adapter}\n.globl _candidate\n_candidate:\n mov x0,#9\n mov x1,#7\n {setup}\n b _adapter\n"
    );
    for i in 0..voters {
        s.push_str(&format!(".globl _vote{i}\n_vote{i}:\n stp x29,x30,[sp,#-16]!\n bl _pthread_self\n mov x0,#3\n mov x1,#5\n bl _adapter\n ldp x29,x30,[sp],#16\n ret\n"));
    }
    s
}

#[test]
fn dispatch_inputs_are_local_to_the_invocation() {
    let adapter = "ldr x2,[x0,#16]\n br x2";
    let src = dispatch_fixture(adapter, "nop", 4);
    let d = signature_case(&src, "_candidate");
    let c = &d.call_inputs[0];
    assert!(!c.partial && c.possible.is_empty(), "{}", d.pseudocode);
    assert_eq!(c.arguments.as_ref().unwrap()[1].register, "x1");
    assert!(
        d.pseudocode.contains("dispatch arguments inferred") && d.pseudocode.contains("(9, 7)"),
        "{}",
        d.pseudocode
    );
    let thunk = signature_case(&src, "_adapter");
    assert!(
        thunk
            .graph
            .warnings
            .iter()
            .any(|s| s.contains("indirect branch"))
    );
    for bad in [
        dispatch_fixture(adapter, "nop", 3),
        dispatch_fixture(adapter, "str x1,[sp]", 4),
        dispatch_fixture(adapter, "mov x9,sp\n str x1,[x9]", 4),
        dispatch_fixture(adapter, "mov x4,#1", 4),
        dispatch_fixture("ldr x3,[x0,#16]\n br x3", "nop", 4),
        dispatch_fixture("mov x2,x0\n br x2", "nop", 4),
        src.replace("mov x1,#5", "mov x1,#5\n mov x4,#1"),
        src.replace("mov x1,#7", "nop"),
    ] {
        let d = signature_case(&bad, "_candidate");
        assert!(d.call_inputs[0].partial, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn observed_dispatch_prefix_requires_independent_fresh_setups() {
    let adapter = "add x0,x0,x1\n ldr x9,[x0]\n br x9";
    let src = dispatch_fixture(adapter, "nop", 4).replace("bl _pthread_self", "nop");
    let d = signature_case(&src, "_candidate");
    assert!(!d.call_inputs[0].partial, "{}", d.pseudocode);
    for bad in [
        src.replace("mov x1,#5", "mov x1,#5\n mov x2,#2"),
        src.replace("mov x1,#7", "mov x1,#7\n str x1,[sp]"),
        src.replace("mov x1,#5", "nop"),
        src.replace("ldr x9,[x0]", "ldr x9,[x0]\n udf #0"),
    ] {
        let d = signature_case(&bad, "_candidate");
        assert!(d.call_inputs[0].partial, "{bad}\n{}", d.pseudocode);
    }
}

fn tagged_frames(offsets: [i32; 5]) -> String {
    let mut src =
        String::from(".text\n.globl _adapter\n_adapter:\n ldr x0,[x0]\n ldr x1,[x0,#24]\n br x1\n");
    for (i, base) in offsets.into_iter().enumerate() {
        let field = base + 8;
        src.push_str(&format!(
            ".globl _frame{i}
_frame{i}:
 sub sp,sp,#80
 stp x29,x30,[sp,#64]
 add x29,sp,#64
 sub x8,x0,#1
 add x9,sp,#{base}
 str x8,[sp,#{field}]
 mov w8,#6
 strb w8,[sp,#{base}]
 add x0,x9,#8
 bl _adapter
 ldp x29,x30,[sp,#64]
 add sp,sp,#80
 ret
"
        ));
    }
    src
}

#[test]
fn dispatch_record_needs_matching_displaced_layouts_and_keeps_stores() {
    let src = tagged_frames([0, 16, 32, 16, 32]);
    let d = signature_case(&src, "_frame0");
    let c = &d.call_inputs[0];
    assert!(
        !c.partial && c.private_stores.len() == 2,
        "{}",
        d.pseudocode
    );
    assert!(
        c.private_stores.iter().all(|pc| d
            .ssa
            .as_ref()
            .unwrap()
            .values
            .iter()
            .any(|v| v.address == *pc && matches!(v.op, Op::Store { .. }))),
        "{}",
        d.pseudocode
    );
    for bad in [
        tagged_frames([0, 16, 16, 16, 16]),
        src.replacen("mov w8,#6", "mov w8,#4", 1),
        src.replacen("add x0,x9,#8", "add x0,x9,#0", 1),
        src.replacen("sub x8,x0,#1", "str x0,[sp,#32]\n sub x8,x0,#1", 1),
        src.replacen("str x8,[sp,#8]", "str x8,[sp,#16]", 1),
    ] {
        let d = signature_case(&bad, "_frame0");
        assert!(
            d.call_inputs[0].partial && d.call_inputs[0].private_stores.is_empty(),
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn dispatch_frame_base_requires_readback_of_initialized_field() {
    let adapter = "add x0,x0,x1\n ldr x9,[x0]\n br x9";
    let src = dispatch_fixture(adapter, "nop", 4)
        .replace("bl _pthread_self", "nop")
        .replace(
            " mov x0,#9\n mov x1,#7\n nop\n b _adapter",
            "
 sub sp,sp,#48
 stp x29,x30,[sp,#32]
 add x29,sp,#32
 stp x0,xzr,[sp]
 mov x1,#7
 mov x0,sp
 bl _adapter
 ldr x0,[sp,#8]
 ldp x29,x30,[sp,#32]
 add sp,sp,#48
 ret",
        );
    let d = signature_case(&src, "_candidate");
    let c = &d.call_inputs[0];
    assert!(
        !c.partial && c.private_stores.len() == 1,
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("ldr x0,[sp,#8]", "nop"),
        src.replace("ldr x0,[sp,#8]", "ldr x0,[sp,#16]"),
        src.replace("mov x0,sp", "mov x0,x1"),
        src.replace("mov x1,#7", "str x1,[sp,#24]\n mov x1,#7"),
        src.replace("ldr x0,[sp,#8]", "str x1,[sp,#8]\n ldr x0,[sp,#8]"),
    ] {
        let d = signature_case(&bad, "_candidate");
        assert!(d.call_inputs[0].partial, "{}", d.pseudocode);
    }
}

#[test]
fn callback_bounds_cross_one_wrapper_without_self_corroboration() {
    let adapter = "add x0,x0,x1\n ldr x9,[x0]\n br x9";
    let make = |n| {
        format!(
            "{}\n.globl _outer\n_outer:\n mov x0,#9\n mov x1,#7\n b _candidate\n",
            dispatch_fixture(adapter, "nop", n)
                .replace("bl _pthread_self", "nop")
                .replace("mov x0,#9\n mov x1,#7", "add x0,x0,#1\n add x1,x1,#1")
        )
    };
    let src = make(4);
    let d = signature_case(&src, "_outer");
    assert!(
        !d.call_inputs[0].partial && d.pseudocode.contains("inferred from independent callers"),
        "{}",
        d.pseudocode
    );
    for bad in [
        make(3),
        src.replace("nop\n b _adapter", "str x1,[sp]\n b _adapter"),
        src.replace("mov x1,#5", "mov x1,#5\n mov x2,#7"),
    ] {
        let d = signature_case(&bad, "_outer");
        assert!(d.call_inputs[0].partial, "{bad} {}", d.pseudocode);
    }
}

#[test]
fn terminal_dispatch_wrappers_still_check_outgoing_stores() {
    let adapter = "add x0,x0,x1\n ldr x9,[x0]\n br x9";
    let src = dispatch_fixture(adapter, "nop", 4)
        .replace("bl _pthread_self", "nop")
        .replace(
            " mov x0,#9",
            " sub sp,sp,#32\n stp x29,x30,[sp,#16]\n add x29,sp,#16\n mov x0,#9",
        )
        .replace(" b _adapter", " bl _adapter\n bl _abort");
    for (extra, partial) in [("nop", false), ("str x0,[sp]", true)] {
        let d = signature_case(&src.replacen(" nop", extra, 1), "_candidate");
        assert_eq!(d.call_inputs[0].partial, partial, "{}", d.pseudocode);
    }
}

#[test]
fn thread_local_descriptor_and_thunk_survive_independent_copies() {
    let source = TLS
        .replace("adrp x0,", "adrp x11,")
        .replace("add x0,x0,", "add x11,x11,")
        .replace(
            "ldr x9,[x0]",
            "ldr x12,[x11]\n    mov x9,x12\n    mov x0,x11",
        );
    let d = signature_case(&source, "_through_tls");
    assert_eq!(
        d.call_inputs[0].prototype.as_ref().unwrap().symbol,
        "tlv_descriptor.thunk"
    );
    for clobber in ["mov x0,x1", "mov x9,x2", "mov w9,w9"] {
        let d = signature_case(
            &source.replace("blr x9", &format!("{clobber}\n    blr x9")),
            "_through_tls",
        );
        assert!(d.call_inputs[0].partial && d.call_inputs[0].prototype.is_none());
    }
}

#[test]
fn incoming_limits_cross_multiple_direct_edges() {
    let src = dispatch_fixture("b _mid", "nop", 4).replace(
        ".globl _candidate",
        r#"
.globl _mid
_mid:
    mov x8,x0
    mov x0,x1
    mov x1,x8
    b _leaf
.globl _leaf
_leaf:
    add x0,x0,x1
    ldr x9,[x0]
    br x9
.globl _candidate"#,
    );
    let d = signature_case(&src, "_mid");
    assert!(!d.call_inputs[0].partial, "{}", d.pseudocode);
    assert!(d.pseudocode.contains("across direct callers"));
    for bad in [
        src.replace("_adapter:\nb _mid", "_adapter:\nmov x4,#1\n b _mid"),
        src.replace("mov x1,#5", "mov x1,#5\n mov x3,#9"),
        src.replace("mov x1,x8", "mov x1,x8\n mov x6,#8"),
        src.replace("mov x1,x8", "mov x1,x8\n str x1,[sp]"),
        src.split(".globl _vote3").next().unwrap().to_owned(),
        format!("{src}\n.globl _other\n_other:\n b _mid\n"),
    ] {
        let d = signature_case(&bad, "_mid");
        assert!(d.call_inputs[0].partial, "{bad} {}", d.pseudocode);
    }
}

#[test]
fn unpacked_pair_and_context_require_matching_tail_adapters() {
    let mut src = String::from(
        ".text\n.globl _draw\n_draw:\n stp x29,x30,[sp,#-16]!\n add x0,x0,x1\n ldr x9,[x2]\n blr x9\n ldp x29,x30,[sp],#16\n ret\n",
    );
    for i in 0..3 {
        src.push_str(&format!(
            ".globl _wrap{i}\n_wrap{i}:\n mov x2,x1\n ldp x8,x1,[x0,#{}]\n mov x0,x8\n b _draw\n",
            i * 8
        ));
    }
    let d = signature_case(&src, "_wrap0");
    assert!(!d.call_inputs[0].partial, "{}", d.pseudocode);
    assert_eq!(d.call_inputs[0].arguments.as_ref().unwrap().len(), 3);
    for bad in [
        src.replace("[x0,#16]", "[x1,#16]"),
        src.replace("mov x2,x1", "mov x2,x0"),
        format!("{src}\n.globl _extra\n_extra:\n mov x4,#9\n b _draw\n"),
    ] {
        assert!(signature_case(&bad, "_wrap0").call_inputs[0].partial);
    }
}

#[test]
fn callee_frame_separates_local_writes_from_stack_arguments() {
    let src = r#"
.text
.globl _use
_use:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    bl _pthread_self
    mov x1,#1
    str x1,[sp]
    bl _nested
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
.globl _nested
_nested:
    stp x29,x30,[sp,#-16]!
    mov x29,sp
    add x0,x0,x1
    ldr x9,[x0]
    blr x9
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_use");
    assert!(!d.call_inputs[1].partial, "{}", d.pseudocode);
    assert!(
        d.ssa
            .unwrap()
            .values
            .iter()
            .any(|v| matches!(v.op, Op::Store { .. }))
    );
    for instr in [
        "ldr x8,[sp,#16]",
        "ldr x8,[x29,#16]",
        "mov x8,sp",
        "add x8,x29,#16",
    ] {
        let d = signature_case(
            &src.replace("ldr x9,[x0]", &format!("{instr}\n ldr x9,[x0]")),
            "_use",
        );
        assert!(d.call_inputs[1].partial, "{instr} {}", d.pseudocode);
    }
}

#[test]
fn aligned_pointer_selects_only_the_untagged_stack_contract() {
    let src = r#"
.text
.globl _use
_use:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    bl _pthread_self
    str x0,[sp]
    add x1,sp,#8
    bl _tagged
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
.globl _tagged
_tagged:
    stp x29,x30,[sp,#-16]!
    mov x29,sp
    mov x8,x1
    tbnz w8,#0,Lstack
    ldr x9,[x0]
    blr x9
    b Lend
Lstack:
    ldr x0,[sp,#16]
Lend:
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_use");
    assert!(!d.call_inputs[1].partial, "{}", d.pseudocode);
    for bad in [
        src.replace("sp,#8", "sp,#9"),
        src.replace("tbnz", "tbz"),
        src.replace("mov x8,x1", "mov x8,x0"),
        src.replace("tbnz w8,#0", "tbnz w8,#1"),
        src.replace("mov x8,x1", "mov x8,x1\n mov x8,x0"),
        src.replace("ldr x9,[x0]", "ldr x9,[x29,#16]"),
    ] {
        let d = signature_case(&bad, "_use");
        assert!(d.call_inputs[1].partial, "{bad} {}", d.pseudocode);
    }
}

#[test]
fn vector_save_needs_an_exact_reload_around_the_same_call() {
    let src = local_candidate()
        .replace("strb w1,[sp,#15]", "stp q0,q1,[sp,#16]")
        .replace("sub x0,x29,#33", "ldp q0,q1,[sp,#16]\n mov x0,#0");
    let d = signature_case(&src, "_candidate");
    let c = &d.call_inputs[0];
    assert!(
        !c.partial && c.private_stores.len() == 1,
        "{}",
        d.pseudocode
    );
    assert!(
        d.ssa
            .unwrap()
            .values
            .iter()
            .any(|v| v.address == c.private_stores[0] && matches!(v.op, Op::Store { .. }))
    );
    for bad in [
        src.replace("ldp q0,q1,[sp,#16]", "ldp q0,q1,[sp]"),
        src.replace("ldp q0,q1", "ldp q1,q0"),
        src.replace("mov x0,#42", "str x0,[sp,#24]\n mov x0,#42"),
        src.replace("q1,[sp,#16]", "q1,[sp]"),
        src.replace("ldp q0,q1", "bl _read_byte\n ldp q0,q1"),
    ] {
        let d = signature_case(&bad, "_candidate");
        assert!(d.call_inputs[0].partial, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn an_empty_forwarded_prefix_needs_a_bound_and_no_caller_setup() {
    let make = |n| {
        chain_voters(n)
            .replace(
                "    mov x0,#1\n    mov x1,#2\n    b _bridge",
                "    b _bridge",
            )
            .replace(
                "_bridge:\n    b _relay",
                "_bridge:\n    mov x0,#1\n    mov x1,#2\n    b _relay",
            )
    };
    let src = make(4);
    let d = signature_case(&src, "_candidate");
    let site = &d.call_inputs[0];
    assert!(
        !site.partial && site.arguments.as_ref().is_some_and(Vec::is_empty),
        "{}",
        d.pseudocode
    );
    for bad in [
        make(3),
        src.replace("b _bridge", "mov x2,#3\n b _bridge"),
        src.replace("b _bridge", "str x0,[sp]\n b _bridge"),
    ] {
        let d = signature_case(&bad, "_candidate");
        assert!(d.call_inputs[0].partial, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn nested_receiver_writes_need_independent_witnesses() {
    let src = chain_voters(4)
        .replace(
            "mov x8,x1\n    mov x1,x0\n    mov x0,x8\n    b _open",
            "ldp x8,x9,[x0]\n ldr x3,[x9,#24]\n mov x0,x8\n br x3",
        )
        .replace(
            "mov x1,#20\n    bl _relay",
            "mov x1,#20\n mov x2,#30\n bl _relay",
        )
        .replace(
            "mov x0,#1\n    mov x1,#2\n    b _bridge",
            "mov x0,#1\n b _bridge",
        )
        .replace(
            "_bridge:\n    b _relay",
            "_bridge:\n ldr x0,[x0]\n mov x1,#11\n mov x2,#13\n b _relay",
        );
    let d = signature_case(&src, "_candidate");
    let c = &d.call_inputs[0];
    assert!(
        !c.partial && c.arguments.as_ref().unwrap().len() == 1,
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("mov x2,#13", "nop"),
        src.replace("mov x2,#13", "mov x2,#13\n mov x4,#7"),
        src.replacen("mov x2,#30", "mov x2,#30\n mov x4,#7", 1),
    ] {
        let d = signature_case(&bad, "_candidate");
        assert!(d.call_inputs[0].partial, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn local_callee_stack_does_not_consume_pending_stores() {
    let src = BOUNDS
        .replace(
            "stp x29,x30,[sp,#-16]!",
            "sub sp,sp,#32\n stp x29,x30,[sp,#16]\n add x29,sp,#16",
        )
        .replace(
            "ldp x29,x30,[sp],#16",
            "ldp x29,x30,[sp,#16]\n add sp,sp,#32",
        )
        .replace(
            "    mov x8,x0\n    mov x0,x1\n    br x8",
            r#"    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    str x1,[sp]
    ldr x1,[sp]
    bl _relay
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
.globl _relay
_relay:
    mov x8,x0
    mov x0,x1
    br x8"#,
        )
        .replace(
            "Ljoin:\n    mov x1",
            "Ljoin:\n    str x0,[sp,#8]\n    mov x1",
        );
    let d = signature_case(&src, "_after");
    assert!(!d.call_inputs.last().unwrap().partial, "{}", d.pseudocode);
    assert!(d.pseudocode.contains("store64"), "{}", d.pseudocode);
    for bad in [
        "ldr x1,[sp,#32]",
        "ldr x1,[x29,#16]",
        "add x1,sp,#32",
        "ldr x1,[sp,#12]",
    ] {
        let d = signature_case(&src.replace("ldr x1,[sp]", bad), "_after");
        assert!(
            d.call_inputs.last().unwrap().partial,
            "{bad}\n{}",
            d.pseudocode
        );
    }
}

#[test]
fn paired_local_arguments_require_independent_witnesses_and_readback() {
    let two = SHUFFLE.replace(
        "    mov x0,#42\n    mov x1,#17\n    b _relay",
        r#"
    sub sp,sp,#80
    stp x29,x30,[sp,#64]
    add x29,sp,#64
    bl _pthread_self
    str x0,[sp,#40]
    add x0,sp,#48
    add x1,sp,#32
    bl _relay
    ldp x0,x1,[sp,#48]
    ldp x29,x30,[sp,#64]
    add sp,sp,#80
    ret"#,
    );
    let three = format!(
        "{two}\n.globl _three\n_three:\n{}",
        two.split("_two:").nth(1).unwrap()
    );
    let d = signature_case(&three, "_candidate");
    assert!(!d.call_inputs[1].partial, "{}", d.pseudocode);
    for bad in [
        two,
        three.replace("ldp x0,x1,[sp,#48]", "ldr x0,[sp,#32]"),
        three.replace("str x0,[sp,#40]", "str x0,[sp]"),
        three.replace("add x1,sp,#32", "add x1,sp,#48"),
    ] {
        let d = signature_case(&bad, "_candidate");
        assert!(d.call_inputs[1].partial, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn repeated_receiver_bounds_only_matching_method_calls() {
    let src = r#"
.text
.globl _start
_start:
    b _wrapper
.globl _wrapper
_wrapper:
    b _apply
.globl _apply
_apply:
    stp x29,x30,[sp,#-16]!
    mov x19,x1
    ldp x20,x21,[x0]
    ldr x8,[x21,#32]
    and w1,w19,#255
    mov x0,x20
    blr x8
    ldr x8,[x21,#32]
    and w1,w19,#255
    mov x0,x20
    blr x8
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_start");
    assert!(!d.call_inputs[0].partial, "{}", d.pseudocode);
    assert!(
        signature_case(src, "_apply").call_inputs[0]
            .target
            .is_none()
    );
    for bad in [
        src.replacen("x21,#32", "x21,#24", 1),
        src.replacen("w19,#255", "w19,#127", 1),
        src.replacen("blr x8", "blr x8\n mov x20,x0", 1),
        src.replacen("blr x8", "blr x8\n mov x3,#7", 1),
        src.replacen("blr x8", "blr x8\n mov x21,x0", 1),
    ] {
        let d = signature_case(&bad, "_start");
        assert!(d.call_inputs[0].partial, "{bad}\n{}", d.pseudocode);
    }
}

#[test]
fn table_bounds_stay_specific_to_the_callers_table() {
    let src = r#"
.text
.globl _source
_source:
    adrp x1,_methods@PAGE
    add x1,x1,_methods@PAGEOFF
    b _via
.globl _via
_via:
    b _invoke
.globl _invoke
_invoke:
    cbz x0,Lhalt
    stp x29,x30,[sp,#-16]!
    ldr x8,[x1]
    blr x8
    ldp x29,x30,[sp],#16
    ret
Lhalt:
    brk #1
.globl _method
_method:
    add x0,x0,#1
    ret
.section __DATA_CONST,__const
.p2align 3
_methods:
    .quad _method
"#;
    let d = signature_case(src, "_source");
    assert!(!d.call_inputs[0].partial, "{}", d.pseudocode);
    assert!(signature_case(src, "_via").call_inputs[0].partial);
    for bad in [
        src.replace("x0,x0,#1", "x0,x0,x5"),
        src.replace(".quad _method", ".quad 0"),
    ] {
        let d = signature_case(&bad, "_source");
        assert!(
            d.call_inputs[0].partial
                || d.call_inputs[0]
                    .arguments
                    .as_ref()
                    .is_some_and(|args| args.iter().any(|a| a.register == "x5")),
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn forwarded_byte_slice_needs_matching_length_and_method_witnesses() {
    let mut src = r#"
.text
.globl _encode
_encode:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    stur wzr,[x29,#-4]
    sturb w1,[x29,#-4]
    mov w2,#1
    sub x1,x29,#4
    bl _write
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
.globl _write
_write:
    cbz x2,Lskip
    ldr x0,[x0,#16]
    b _dispatch
Lskip:
    ret
.globl _dispatch
_dispatch:
    ldp x8,x9,[x0]
    ldr x3,[x9,#24]
    mov x0,x8
    br x3
"#
    .to_string();
    for n in 0..3 {
        src.push_str(&format!("\n.globl _w{n}\n_w{n}:\n stp x29,x30,[sp,#-16]!\n bl _pthread_self\n mov x0,#8\n mov x1,#16\n mov x2,#2\n bl _dispatch\n ldp x29,x30,[sp],#16\n ret\n"));
    }
    let d = signature_case(&src, "_encode");
    let c = &d.call_inputs[0];
    assert!(!c.partial, "{}", d.pseudocode);
    assert_eq!(c.arguments.as_ref().unwrap()[1].register, "x1");
    let wrapper = signature_case(&src, "_write");
    assert_eq!(wrapper.rendering, Rendering::Ssa, "{}", wrapper.pseudocode);
    assert_eq!(wrapper.inputs, ["x0", "x1", "x2"]);
    assert!(
        wrapper.call_inputs[0]
            .arguments
            .as_ref()
            .unwrap()
            .iter()
            .map(|a| a.register)
            .eq(["x0", "x1", "x2"])
    );
    let conflict = format!("{src}\n.globl _extra\n_extra:\n b _write\n");
    assert!(signature_case(&conflict, "_write").call_inputs[0].partial);
    for bad in [
        src.replace("mov w2,#1", "mov w2,#2"),
        src.replace("sturb w1,[x29,#-4]", "sturb w1,[x29,#-3]"),
        src.replace("b _dispatch", "mov x1,x2\n b _dispatch"),
        src.split(".globl _w2").next().unwrap().to_owned(),
    ] {
        assert!(
            signature_case(&bad, "_write").call_inputs[0].partial,
            "{bad}"
        );
        assert!(
            signature_case(&bad, "_encode").call_inputs[0].partial,
            "{bad}"
        );
    }
}

#[test]
fn exact_reload_supports_a_spill_but_overlapping_reuse_does_not() {
    let src = local_candidate()
        .replace("strb w1,[sp,#15]", "str x1,[sp,#16]")
        .replace("sub x0,x29,#33", "ldr x0,[sp,#16]");
    let d = signature_case(&src, "_candidate");
    assert!(
        !d.call_inputs[0].partial && d.call_inputs[0].private_stores.len() == 1,
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("ldr x0", "ldr w0"),
        src.replace("ldr x0", "strb w2,[sp,#19]\n ldr x0"),
        src.replace("[sp,#16]", "[sp]"),
    ] {
        assert!(signature_case(&bad, "_candidate").call_inputs[0].partial);
    }
}

#[test]
fn callback_with_stack_context_preserves_both_fields() {
    let src = r#".text
.globl _invoke
_invoke:
 sub sp,sp,#48
 stp x29,x30,[sp,#32]
 add x29,sp,#32
 stp xzr,x0,[sp]
 ldp x0,x8,[x1]
 ldr x8,[x8,#32]
 mov x1,sp
 blr x8
 ldp x29,x30,[sp,#32]
 add sp,sp,#48
 ret"#;
    let d = signature_case(src, "_invoke");
    let c = &d.call_inputs[0];
    assert!(
        c.target.is_none() && !c.partial && c.arguments.as_ref().unwrap().len() == 2,
        "{}",
        d.pseudocode
    );
    assert_eq!(
        d.ssa
            .unwrap()
            .values
            .iter()
            .filter(|v| matches!(v.op, Op::Store { .. }))
            .count(),
        2
    );
    for bad in [
        src.replace("mov x1,sp", "add x1,sp,#8"),
        src.replace("stp xzr,x0", "stp x0,xzr"),
        src.replace("ldr x8,[x8", "ldr x8,[x2"),
        src.replace("blr x8", "mov x2,#1\n blr x8"),
    ] {
        assert!(signature_case(&bad, "_invoke").call_inputs[0].partial);
    }
}

#[test]
fn delayed_record_address_can_reuse_the_tag_register() {
    let src = tagged_frames([0, 16, 32, 16, 32])
        .replacen("add x9,sp,#0", "nop", 1)
        .replacen("add x0,x9,#8", "add x8,sp,#0\n add x0,x8,#8", 1);
    let d = signature_case(&src, "_frame0");
    assert!(
        !d.call_inputs[0].partial && d.call_inputs[0].private_stores.len() == 2,
        "{}",
        d.pseudocode
    );
    let bad = src.replace("add x8,sp,#0", "add x8,sp,#8");
    assert!(signature_case(&bad, "_frame0").call_inputs[0].partial);
}

#[test]
fn displaced_slice_keeps_the_low_outgoing_slot_reserved() {
    let src = r#".text
.globl _invoke
_invoke:
 sub sp,sp,#48
 stp x29,x30,[sp,#32]
 add x29,sp,#32
 bl _pthread_self
 str x0,[sp,#16]
 ldp x0,x8,[x0]
 ldr x9,[x8,#24]
 adrp x1,_chars@PAGE
 add x1,x1,_chars@PAGEOFF
 mov w2,#3
 blr x9
 ldp x29,x30,[sp,#32]
 add sp,sp,#48
 ret
.section __TEXT,__const
_chars:
 .ascii "abc"
"#;
    let d = signature_case(src, "_invoke");
    assert!(
        !d.call_inputs[1].partial && d.pseudocode.contains("displaced locals"),
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("str x0,[sp,#16]", "str x0,[sp]"),
        src.replace("mov w2,#3", "mov w2,#4"),
        src.replace("str x0,[sp,#16]", "mov x9,sp\n str x0,[x9]"),
    ] {
        assert!(signature_case(&bad, "_invoke").call_inputs[1].partial);
    }
}

#[test]
fn clobbers_cannot_substitute_for_record_witnesses() {
    let src = tagged_frames([0, 16, 32, 16, 32]).replacen(
        "sub x8,x0,#1",
        "bl _pthread_self\n sub x8,x0,#1",
        1,
    );
    let d = signature_case(&src, "_frame0");
    assert!(
        !d.call_inputs[1].partial && d.call_inputs[1].private_stores.len() == 2,
        "{}",
        d.pseudocode
    );
    let bad = src.replacen("mov w8,#6", "mov w8,#4", 1);
    assert!(signature_case(&bad, "_frame0").call_inputs[1].partial);
}

#[test]
fn joined_scalar_dispatch_requires_two_other_local_callers() {
    let mut src = String::from(
        r#".text
.globl _scalar
_scalar:
 mov x8,x1
 ldr w1,[x0]
 cbz x1,Lslow
 ldp x0,x8,[x8]
 ldr x2,[x8,#32]
 br x2
Lslow:
 mov x0,x1
 ret
.globl _candidate
_candidate:
 sub sp,sp,#48
 stp x29,x30,[sp,#32]
 add x29,sp,#32
 cbz x0,Ljoin
 cbz x1,Lreset
 mov x3,#0
 b Ljoin
Lreset:
 bl _pthread_self
Ljoin:
 str w0,[sp,#8]
 add x0,sp,#8
 mov x1,x19
 bl _scalar
 ldp x29,x30,[sp,#32]
 add sp,sp,#48
 ret
"#,
    );
    for n in 0..2 {
        src.push_str(&format!(
            ".globl _vote{n}
_vote{n}:
 sub sp,sp,#48
 stp x29,x30,[sp,#32]
 add x29,sp,#32
 bl _pthread_self
 str w0,[sp,#12]
 add x0,sp,#12
 mov x1,x19
 bl _scalar
 ldp x29,x30,[sp,#32]
 add sp,sp,#48
 ret
"
        ));
    }
    let d = signature_case(&src, "_candidate");
    let c = d.call_inputs.last().unwrap();
    assert!(
        !c.partial && c.arguments.as_ref().unwrap().len() == 2,
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("_vote1:\n", "_vote1:\n mov x3,#3\n")
            .replace("add x0,sp,#12", "add x0,sp,#12\n mov x3,#1"),
        src.replacen("add x0,sp,#12", "mov x0,x19", 1),
        src.replace("cbz x1,Lslow", "mov x8,x0\n cbz x1,Lslow"),
        src.replace("ldr x2,[x8,#32]", "ldr x2,[x0,#32]"),
        src.replace("Ljoin:\n", "Ljoin:\n mov x3,#1\n"),
    ] {
        let d = signature_case(&bad, "_candidate");
        assert!(d.call_inputs.last().unwrap().partial, "{}", d.pseudocode);
    }
}

#[test]
fn frame_relative_record_requires_live_frame_and_reserved_outgoing_word() {
    let src = tagged_frames([16, 16, 32, 16, 32])
        .replacen("add x9,sp,#16", "sub x9,x29,#48", 1)
        .replacen("str x8,[sp,#24]", "stur x8,[x29,#-40]", 1)
        .replacen("strb w8,[sp,#16]", "sturb w8,[x29,#-48]", 1);
    let d = signature_case(&src, "_frame0");
    assert!(
        !d.call_inputs[0].partial && d.call_inputs[0].private_stores.len() == 2,
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replacen("sub x8,x0,#1", "mov x29,x1\n sub x8,x0,#1", 1),
        src.replacen("sub x8,x0,#1", "str x0,[sp]\n sub x8,x0,#1", 1),
        src.replace("#-40", "#-32"),
        src.replace("#48", "#80")
            .replace("#-48", "#-80")
            .replace("#-40", "#-72"),
    ] {
        let d = signature_case(&bad, "_frame0");
        assert!(
            d.call_inputs[0].partial && d.call_inputs[0].private_stores.is_empty(),
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn split_frame_keeps_page_probe_and_vector_saves_outside_record() {
    let src=tagged_frames([16,16,32,16,32])
        .replacen("sub sp,sp,#80\n stp x29,x30,[sp,#64]\n add x29,sp,#64",
        "stp d9,d8,[sp,#-32]!\n stp x29,x30,[sp,#16]\n add x29,sp,#16\n sub sp,sp,#4096\n str xzr,[sp]\n sub sp,sp,#64\n bl _pthread_self",1)
        .replacen("ldp x29,x30,[sp,#64]\n add sp,sp,#80","add sp,sp,#64\n add sp,sp,#4096\n ldp x29,x30,[sp,#16]\n ldp d9,d8,[sp],#32",1);
    let d = signature_case(&src, "_frame0");
    assert!(
        !d.call_inputs[1].partial && d.call_inputs[1].private_stores.len() == 2,
        "{}",
        d.pseudocode
    );
    let bad = src.replace("str xzr,[sp]", "str x1,[sp]");
    assert!(signature_case(&bad, "_frame0").call_inputs[1].partial);
}

#[test]
fn a_mixed_scalar_result_requires_all_observed_callers_to_overwrite_it() {
    let src = r#"
.text
.globl _caller
_caller:
    stp x29,x30,[sp,#-16]!
    bl _mixed
    mov x0,#1
    ldp x29,x30,[sp],#16
    ret
.globl _mixed
_mixed:
    stp x29,x30,[sp,#-16]!
    cbz x0,Ljoin
    bl __tlv_atexit
Ljoin:
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_mixed");
    assert!(
        d.pseudocode.starts_with("void ")
            && d.pseudocode.contains("_tlv_atexit(")
            && !d.pseudocode.contains("unknown_after_call"),
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("mov x0,#1", "add x0,x0,#1"),
        src.replace("mov x0,#1", "cbz x1,Lend\n    mov x0,#1\nLend:"),
        format!("{src}\n.globl _also\n_also:\n    b _mixed\n"),
    ] {
        let d = signature_case(&bad, "_mixed");
        assert!(
            d.pseudocode.contains("unknown_after_call"),
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn a_ret_only_leaf_forwards_x0_only_when_consumed() {
    let src = r#"
.text
.globl _owner
_owner:
    stp x29,x30,[sp,#-16]!
    bl __tlv_atexit
    bl _identity
    mov x0,#7
    ldp x29,x30,[sp],#16
    ret
.globl _identity
_identity:
    ret
"#;
    let d = signature_case(src, "_owner");
    assert!(
        d.pseudocode.contains("identity()") && !d.pseudocode.contains("unknown_after_call"),
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("mov x0,#7", "add x0,x0,#7"),
        src.replace(
            "_identity:\n    ret",
            "_identity:\n    str x0,[x1]\n    ret",
        ),
    ] {
        let d = signature_case(&bad, "_owner");
        assert!(
            d.pseudocode.contains("unknown_after_call"),
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn sparse_positions_are_preserved_in_formals_and_actuals() {
    let src = ".text\n.globl _sparse\n_sparse:\n add x0,x1,x3\n ret\n.globl _call_sparse\n_call_sparse:\n mov x1,#4\n mov x3,#9\n b _sparse";
    let callee = signature_case(src, "_sparse");
    assert_eq!(callee.inputs, ["x1", "x3"]);
    let head = callee.pseudocode.lines().next().unwrap();
    for word in [
        "_x0 /* unobserved */",
        "arg2",
        "_x2 /* unobserved */",
        "arg4",
    ] {
        assert!(head.contains(word), "{head}");
    }
    let caller = signature_case(src, "_call_sparse");
    assert!(
        caller
            .pseudocode
            .contains("_sparse(_ /* x0 */, 4, _ /* x2 */, 9)"),
        "{}",
        caller.pseudocode
    );
}

#[test]
fn recursive_forwarding_requires_no_other_use() {
    let src = ".text\n.globl _recur\n_recur:\n stp x29,x30,[sp,#-16]!\n cbz x0,Ldone\n mov x9,x1\n sub x0,x0,#1\n mov x1,x9\n bl _recur\nLdone:\n ldp x29,x30,[sp],#16\n ret";
    for (code, uses_second) in [
        (src.to_string(), false),
        (src.replace("mov x1,x9", "add x0,x0,x9\n mov x1,x9"), true),
        (src.replace("mov x1,x9", "str x9,[x0]\n mov x1,x9"), true),
    ] {
        let d = signature_case(&code, "_recur");
        assert_eq!(
            d.inputs.contains(&"x1".to_string()),
            uses_second,
            "{}",
            d.pseudocode
        );
        assert_eq!(
            d.call_inputs[0].arguments.as_ref().unwrap().len(),
            1 + usize::from(uses_second),
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn recursive_spills_require_a_closed_private_frame() {
    let src = r#".text
.globl _walk
_walk:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    str x1,[sp]
    cbz x0,Ldone
    sub x0,x0,#1
    ldr x1,[sp]
    bl _walk
Ldone:
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
"#;
    for (extra, consumed) in [
        ("", false),
        ("cbnz x0,Lok\n brk #1\nLok:", false),
        ("ldr x9,[sp]\n add x0,x0,x9", true),
        ("add x2,sp,#0\n str x2,[x0]", true),
        ("ldr x9,[sp,#32]\n add x0,x0,x9", true),
        ("str w0,[sp,#4]", true),
        ("add x9,sp,#8\n ldur x10,[x9,#-8]\n add x0,x0,x10", true),
        ("add x9,sp,#8\n ldr x10,[x9]\n add x0,x0,x10", false),
    ] {
        let d = signature_case(
            &src.replace("sub x0,x0,#1", &format!("sub x0,x0,#1\n {extra}")),
            "_walk",
        );
        assert_eq!(
            d.inputs.iter().any(|r| r == "x1"),
            consumed,
            "{extra}\n{}",
            d.pseudocode
        );
        if !consumed {
            assert!(!d.pseudocode.contains("arg2"), "{}", d.pseudocode);
        }
    }
    // A direct leaf may consume the first outgoing word even though
    // this function reloads it afterwards for its recursive call.
    let indirect = src.replace("ldr x1,[sp]", "bl _other\n ldr x1,[sp]");
    let d = signature_case(
        &format!("{indirect}\n.globl _other\n_other:\n ldr x0,[sp]\n ret"),
        "_walk",
    );
    assert!(d.inputs.iter().any(|r| r == "x1"), "{}", d.pseudocode);
}

#[test]
fn recursive_slot_removal_reaches_direct_adapters_only_when_dead() {
    let src = r#".text
.globl _parent
_parent:
    b _adapter
.globl _adapter
_adapter:
    mov x2,x1
    mov x1,#3
    b _recursive
.globl _recursive
_recursive:
    sub sp,sp,#32
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    str x2,[sp]
    cbz x0,Lout
    sub x0,x0,#1
    ldr x2,[sp]
    bl _recursive
Lout:
    add x0,x0,x1
    ldp x29,x30,[sp,#16]
    add sp,sp,#32
    ret
"#;
    for (code, expected) in [
        (src.to_owned(), 1),
        (src.replace("mov x2,x1", "add x0,x0,x1\n mov x2,x1"), 2),
    ] {
        let d = signature_case(&code, "_parent");
        assert_eq!(
            d.call_inputs[0].arguments.as_ref().unwrap().len(),
            expected,
            "{}",
            d.pseudocode
        );
    }
}
