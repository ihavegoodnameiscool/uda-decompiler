use super::*;

fn leaf(code: &str) -> Decompilation {
    signature_case(
        &format!(".text\n.globl _example\n_example:\n {code}\n ret\n"),
        "_example",
    )
}
fn parameters(d: &Decompilation) -> Vec<Type> {
    let s = d.ssa.as_ref().unwrap();
    s.inputs.iter().map(|&x| s.values[x].ty).collect()
}

#[test]
fn selected_addresses_constrain_data_arms_and_not_the_test() {
    let d = leaf("cmp w2,#0\n csel x8,x0,x1,eq\n add x9,x8,#24\n ldr w0,[x9]");
    let ptr = Type::Pointer {
        access_bits: Some(32),
    };
    assert_eq!(
        parameters(&d),
        [ptr, ptr, Type::Bits(32)],
        "{}",
        d.pseudocode
    );
    let addr = d.graph.function.address;
    let programs = [(addr, d.ssa.unwrap())].into();
    for n in [0, 1, u32::MAX] {
        let mut m = interpreter::Memory::new();
        interpreter::store(&mut m, 0x1018, 32, 55);
        interpreter::store(&mut m, 0x2018, 32, 94);
        assert_eq!(
            interpreter::run(&programs, addr, &[0x1000, 0x2000, n.into()], &mut m, 0),
            if n == 0 { 55 } else { 94 }
        );
    }
}

#[test]
fn mixed_pointer_uses_and_truncated_views_keep_their_uncertainty() {
    let mixed = leaf("add x9,x0,#16\n ldr w10,[x9]\n ldr x0,[x0]\n add x0,x0,x10");
    assert_eq!(
        parameters(&mixed),
        [Type::Pointer { access_bits: None }],
        "{}",
        mixed.pseudocode
    );
    let truncated = leaf("mov w8,w0\n ldr w0,[x8]");
    assert_eq!(
        parameters(&truncated),
        [Type::Bits(32)],
        "{}",
        truncated.pseudocode
    );
}

#[test]
fn selected_signed_comparison_keeps_the_condition_independent() {
    let d = leaf("cmp w2,#0\n csel w8,w0,w1,ne\n cmp w8,#0\n cset w0,lt");
    assert_eq!(
        parameters(&d),
        [Type::Signed(32), Type::Signed(32), Type::Bits(32)],
        "{}",
        d.pseudocode
    );
}

#[test]
fn multiplied_shift_keeps_machine_width_and_separate_uses() {
    for (text, k) in [
        ("lsl x9,x0,#3\n sub x0,x9,x0", 7),
        ("add x0,x0,x0,lsl #3", 9),
    ] {
        let d = leaf(text);
        assert!(d.pseudocode.contains(&format!("* {k}")), "{}", d.pseudocode);
        let addr = d.graph.function.address;
        let programs = [(addr, d.ssa.unwrap())].into();
        for n in [0u64, 1, 0x100000001, u64::MAX, u64::MAX >> 1] {
            assert_eq!(
                interpreter::run(&programs, addr, &[n], &mut Default::default(), 0),
                n.wrapping_mul(k)
            );
        }
    }
    let d = leaf("lsl w9,w0,#3\n sub x0,x9,x0");
    let addr = d.graph.function.address;
    let programs = [(addr, d.ssa.unwrap())].into();
    for n in [0u64, 1, 0x100000001, u64::MAX, u64::MAX >> 1] {
        let shifted = u64::from((n as u32) << 3);
        assert_eq!(
            interpreter::run(&programs, addr, &[n], &mut Default::default(), 0),
            shifted.wrapping_sub(n)
        );
    }
}

#[test]
fn overlapping_lifetimes_keep_both_values() {
    let d = leaf(
        "add w8,w0,#5\n add w9,w0,#7\n cbz w1,Ladd\n sub w0,w8,w9\n ret\nLadd:\n add w0,w8,w9",
    );
    let p = &d.pseudocode;
    assert!(
        p.contains("sum2") && p.contains("sum - sum2") && p.contains("sum + sum2"),
        "{p}"
    );
}

#[test]
fn constant_offsets_preserve_register_width_and_wrap() {
    for (code, expected) in [
        ("add x8,x0,#32\n sub x0,x8,#8", 23u64),
        ("add w8,w0,#32\n sub w0,w8,#8", 23),
        ("add w8,w0,#1\n sub x0,x8,#1", u64::MAX),
    ] {
        let d = leaf(code);
        let a = d.graph.function.address;
        let programs = [(a, d.ssa.unwrap())].into();
        assert_eq!(
            interpreter::run(
                &programs,
                a,
                &[if expected == u64::MAX {
                    u64::from(u32::MAX)
                } else {
                    u64::MAX
                }],
                &mut interpreter::Memory::new(),
                0
            ),
            expected,
            "{}",
            d.pseudocode
        );
        if expected == 23 {
            assert!(d.pseudocode.contains("+ 24"), "{}", d.pseudocode);
        }
    }
}

#[test]
fn direct_call_folds_ordinary_reads_and_respects_intervening_writes() {
    let src = r#".text
.globl _sum
_sum:
    add x0,x0,x1
    ret
.globl _feed
_feed:
    stp x29,x30,[sp,#-16]!
    ldr x1,[x0,#8]
    ldr x0,[x0]
    bl _sum
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_feed");
    let call = d.pseudocode.lines().find(|l| l.contains("_sum(")).unwrap();
    assert_eq!(
        call.matches("load64(").count() + call.matches("->field_").count(),
        2,
        "{}",
        d.pseudocode
    );
    let blocked = src.replace("    bl _sum", "    str xzr,[x2]\n    bl _sum");
    let d = signature_case(&blocked, "_feed");
    let call = d.pseudocode.lines().find(|l| l.contains("_sum(")).unwrap();
    assert!(
        !call.contains("load64(") && !call.contains("->field_"),
        "{}",
        d.pseudocode
    );
}

#[test]
fn booleans_survive_direct_wrappers_and_constant_fallbacks() {
    let src = r#".text
.globl _positive
_positive:
    cmp w0,#0
    cset w0,gt
    ret
.globl _test
_test:
    stp x29,x30,[sp,#-16]!
    cbz w1,Lfalse
    bl _positive
    b Lexit
Lfalse:
    mov w0,#0
Lexit:
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_test");
    assert_eq!(d.ssa.unwrap().result, Type::Bool, "{}", d.pseudocode);
    let d = signature_case(&src.replace("mov w0,#0", "mov w0,#2"), "_test");
    assert_ne!(d.ssa.unwrap().result, Type::Bool, "{}", d.pseudocode);
}

#[test]
fn null_exit_preserves_a_pointer_result_but_nonzero_sentinel_does_not() {
    let src = ".text\n.globl _test\n_test:\n cbz x1,Lempty\n str w1,[x0]\n ret\nLempty:\n mov x0,#0\n ret";
    let d = signature_case(src, "_test");
    assert!(
        matches!(d.ssa.unwrap().result, Type::Pointer { .. }),
        "{}",
        d.pseudocode
    );
    let d = signature_case(&src.replace("mov x0,#0", "mov x0,#3"), "_test");
    assert!(
        !matches!(d.ssa.unwrap().result, Type::Pointer { .. }),
        "{}",
        d.pseudocode
    );
}

#[test]
fn calls_can_write_a_shared_result_without_edge_temporaries() {
    let src = r#".text
.globl _first
_first:
    add x0,x0,#2
    ret
.globl _second
_second:
    add x0,x0,#3
    ret
.globl _route
_route:
    stp x29,x30,[sp,#-16]!
    cbz x1,Lalt
    bl _first
    b Lend
Lalt:
    bl _second
Lend:
    add x0,x0,#4
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(src, "_route");
    let dest = |name: &str| {
        d.pseudocode
            .lines()
            .find(|l| l.contains(name))
            .unwrap()
            .split(" = ")
            .next()
            .unwrap()
            .trim()
            .to_string()
    };
    assert_eq!(dest("_first("), dest("_second("), "{}", d.pseudocode);
    assert_eq!(d.pseudocode.matches(" = ").count(), 2, "{}", d.pseudocode);
}

#[test]
fn predicate_with_literal_exit_requires_boolean_fallback() {
    let src = "cbz x1,Lfallback\n cmp x0,#2\n cset w0,eq\n ret\nLfallback:\n mov w0,#0";
    for val in [0, 1, 2] {
        let d = leaf(&src.replace("w0,#0", &format!("w0,#{val}")));
        assert_eq!(
            d.ssa.as_ref().unwrap().result == Type::Bool,
            val < 2,
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn enum_candidates_require_consistent_exclusive_tag_uses() {
    let code = "cmp w0,#3\n b.eq La\n cmp w0,#7\n b.eq Lb\n cmp w0,#11\n b.eq Lc\n mov w0,#8\n ret\nLa:\n mov w0,#12\n ret\nLb:\n mov w0,#17\n ret\nLc:\n mov w0,#19";
    let d = leaf(code);
    let tags = d.ssa.as_ref().unwrap().enum_candidates();
    assert_eq!(
        tags.values().next(),
        Some(&[3, 7, 11].into_iter().collect()),
        "{} {:?}",
        d.pseudocode,
        d.ssa
    );
    for bad in [
        code.replace("#11", "#7"),
        code.replace("mov w0,#8", "add w0,w0,#8"),
        code.replace("w0,#11", "x0,#11"),
    ] {
        let d = leaf(&bad);
        assert!(
            d.ssa.unwrap().enum_candidates().is_empty(),
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn independent_loads_remain_distinct_when_both_reach_a_branch() {
    let d = leaf(
        "ldr x8,[x0]\n ldr x9,[x0,#8]\n cbz x1,Lsum\n sub x0,x8,x9\n ret\nLsum:\n add x0,x8,x9",
    );
    let text = &d.pseudocode;
    assert!(
        text.contains("loaded - loaded2") && text.contains("loaded + loaded2"),
        "{text}"
    );
}

#[test]
fn bounded_decision_tree_keeps_shared_cases_and_effects() {
    let tree = "and x8,x0,#7
    cmp x8,#2
    b.gt Lhigh
    cbz x8,Lshared
    cmp x8,#1
    b.eq Lone
    mov x0,#12
    ret
Lhigh:
    cmp x8,#3
    b.eq Lshared
    cmp x8,#4
    b.eq Lfour
    mov x0,#15
    ret
Lshared:
    mov x0,#10
    ret
Lone:
    mov x0,#11
    ret
Lfour:
    mov x0,#14";
    let text = leaf(tree).pseudocode;
    assert_eq!(text.matches("case ").count(), 8, "{text}");
    assert_eq!(text.matches("return 10;").count(), 1, "{text}");
    let unbounded = leaf(&tree.replace("and x8,x0,#7", "mov x8,x0")).pseudocode;
    assert!(!unbounded.contains("case 7:"), "{unbounded}");
    let effect = leaf(&tree.replace("Lhigh:", "Lhigh:\n str x0,[x1]")).pseudocode;
    assert!(
        !effect.contains("case 7:") && effect.contains("store64"),
        "{effect}"
    );
}

#[test]
fn select_preserves_predicates_only_when_both_data_arms_are_boolean() {
    let d = leaf("cmp w0,w1\n cset w8,eq\n cmp w1,#7\n csel w0,w8,wzr,gt");
    assert_eq!(
        d.ssa.as_ref().unwrap().result,
        Type::Bool,
        "{}",
        d.pseudocode
    );
    let mixed = leaf("cmp w0,w1\n cset w8,eq\n cmp w1,#7\n csel w0,w8,w1,gt");
    assert_ne!(
        mixed.ssa.as_ref().unwrap().result,
        Type::Bool,
        "{}",
        mixed.pseudocode
    );
}

#[test]
fn predicate_and_integer_returns_share_their_register_width() {
    let d = leaf(
        "cbz w1,Linteger\n cmp w0,w1\n cset w8,eq\n cmp w1,#7\n csel w0,w8,wzr,gt\n ret\nLinteger:\n add w0,w0,#7",
    );
    assert_eq!(
        d.ssa.as_ref().unwrap().result,
        Type::Bits(32),
        "{}",
        d.pseudocode
    );
    assert!(d.pseudocode.contains(" && "), "{}", d.pseudocode);
}

#[test]
fn delayed_reads_require_disjoint_byte_intervals() {
    let example = |store: &str| leaf(&format!("ldr x8,[x0]\n {store}\n add x0,x8,#3")).pseudocode;
    let safe = example("str x1,[x0,#8]");
    assert!(
        safe.contains("return load64(")
            && safe.find("store64").unwrap() < safe.find("load64").unwrap(),
        "{safe}"
    );
    for store in ["str w1,[x0,#4]", "str x1,[x2]", "stlr x1,[x0]"] {
        let blocked = example(store);
        assert!(
            blocked.contains(" = load64(") && !blocked.contains("return load64("),
            "{blocked}"
        );
    }
}

#[test]
fn single_use_call_in_a_test_keeps_one_evaluation_with_its_pc() {
    let src = ".text\n.globl _predicate\n_predicate:\n add w0,w0,#7\n ret\n.globl _caller\n_caller:\n stp x29,x30,[sp,#-16]!\n bl _predicate\n cbz w0,Lzero\n mov w0,#3\n b Ldone\nLzero:\n mov w0,#5\nLdone:\n ldp x29,x30,[sp],#16\n ret";
    let s = signature_case(src, "_caller").pseudocode;
    assert_eq!(s.matches("_predicate(").count(), 1, "{s}");
    assert!(
        s.lines()
            .any(|l| l.contains("if ") && l.contains("_predicate(") && l.contains("/* 0x")),
        "{s}"
    );
}

#[test]
fn a_field_update_requires_the_same_address_and_width() {
    let code = "ldr x8,[x0]\n add x8,x8,#7\n str x8,[x0]\n ldr x9,[x0,#8]\n ldr w10,[x0,#16]\n add x0,x9,x10";
    let s = leaf(code).pseudocode;
    assert!(s.contains("arg1->field_0 += 7;"), "{s}");
    for variant in [
        code.replace("str x8,[x0]", "str x8,[x0,#8]"),
        code.replace("str x8", "str w8"),
    ] {
        let s = leaf(&variant).pseudocode;
        assert!(!s.contains("+="), "{s}");
    }
}

#[test]
fn counted_latch_keeps_live_exit_and_signed_tests_before_the_step() {
    let src = "mov x8,#0
1:
 add x8,x8,x0
 subs x0,x0,#1
 b.ne 1b
 mov x0,x8";
    let d = leaf(src);
    assert!(
        d.pseudocode.contains("do {") && d.pseudocode.contains(" != 0);"),
        "{}",
        d.pseudocode
    );
    let addr = d.graph.function.address;
    let code = BTreeMap::from([(addr, d.ssa.unwrap())]);
    for x in 1..64 {
        assert_eq!(
            interpreter::run(&code, addr, &[x], &mut Default::default(), 0),
            x * (x + 1) / 2
        );
    }
    for bad in [
        src.replace("subs x0,x0,#1", "mov x9,x0\n subs x0,x0,#1")
            .replace("mov x0,x8", "add x0,x8,x9"),
        src.replace("b.ne", "b.gt"),
    ] {
        let text = leaf(&bad).pseudocode;
        assert!(!text.contains("} while (counter != 0);"), "{text}");
    }
}

#[test]
fn indexed_read_folding_stops_at_a_store() {
    let plain = leaf("ldr x8,[x0]\n ldr x9,[x8,x1,lsl #3]\n add x0,x9,#3");
    assert!(
        plain.pseudocode.contains("load64(arg1)[arg2]"),
        "{}",
        plain.pseudocode
    );
    let exported = plain.c_source().unwrap();
    assert!(exported.contains("((unsigned long long *)") && exported.contains("[arg2]"), "{exported}");
    let store = leaf("ldr x8,[x0]\n str x2,[x0]\n ldr x9,[x8,x1,lsl #3]\n add x0,x9,#3");
    let text = &store.pseudocode;
    assert!(!text.contains("load64(arg1)[arg2]"), "{text}");
    let addr = store.graph.function.address;
    let mut mem = interpreter::Memory::new();
    interpreter::store(&mut mem, 0x1000, 64, 0x2000);
    interpreter::store(&mut mem, 0x2008, 64, 41);
    interpreter::store(&mut mem, 0x3008, 64, 73);
    assert_eq!(
        interpreter::run(
            &[(addr, store.ssa.unwrap())].into(),
            addr,
            &[0x1000, 1, 0x3000],
            &mut mem,
            0
        ),
        44
    );
}

#[test]
fn word_countdown_and_parallel_counters_use_post_tests() {
    let word = leaf("mov w8,#0\n1:\n add w8,w8,w0\n subs w0,w0,#1\n b.ne 1b\n mov w0,w8");
    let pair = "mov x8,#0\n mov x9,#0\n1:\n add x9,x9,x8\n add x8,x8,#1\n subs x0,x0,#1\n b.ne 1b\n mov x0,x9";
    for (d, increment) in [(word, true), (leaf(pair), false)] {
        assert!(
            d.pseudocode.contains("do {") && d.pseudocode.contains(" != 0);"),
            "{}",
            d.pseudocode
        );
        let a = d.graph.function.address;
        let program = [(a, d.ssa.unwrap())].into();
        for n in 1..40u64 {
            let expected = if increment {
                n * (n + 1) / 2
            } else {
                n * (n - 1) / 2
            };
            assert_eq!(
                interpreter::run(&program, a, &[n], &mut Default::default(), 0),
                expected
            );
        }
    }
    let live = leaf(
        &pair
            .replace("add x8,x8,#1", "mov x10,x8\n add x8,x8,#1")
            .replace("mov x0,x9", "add x0,x10,x9"),
    );
    assert!(live.pseudocode.contains("break;"), "{}", live.pseudocode);
}

#[test]
fn delayed_store_base_does_not_cross_aliasing_writes() {
    let plain = leaf("ldr x8,[x0]\n str x1,[x8]\n mov x0,#0");
    assert!(
        plain
            .pseudocode
            .contains("store64(load64(indirect1), arg2)"),
        "{}",
        plain.pseudocode
    );
    let blocked = leaf("ldr x8,[x0]\n str x2,[x0]\n str x1,[x8]\n mov x0,#0");
    assert!(
        !blocked.pseudocode.contains("store64(load64("),
        "{}",
        blocked.pseudocode
    );
}

#[test]
fn paired_stores_snapshot_the_source_before_an_overlapping_copy() {
    let d = leaf("ldp x8,x9,[x1]\n stp x8,x9,[x0]\n mov x0,#0");
    assert!(d.pseudocode.contains("store_pair64("), "{}", d.pseudocode);
    let a = d.graph.function.address;
    let programs = [(a, d.ssa.unwrap())].into();
    for delta in 0..=16 {
        let mut memory = interpreter::Memory::new();
        for i in 0..32 {
            memory.insert(4096 + i, i as u8);
        }
        let mut expected = memory.clone();
        for i in 0..16 {
            expected.insert(4096 + delta + i, i as u8);
        }
        interpreter::run(&programs, a, &[4096 + delta, 4096], &mut memory, 0);
        assert_eq!(memory, expected);
    }
    let d = leaf("ldr x8,[x1]\n str x8,[x0]\n ldr x9,[x1,#8]\n str x9,[x0,#8]");
    assert!(!d.pseudocode.contains("store_pair"), "{}", d.pseudocode);
}
