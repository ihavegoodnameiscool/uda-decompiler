use super::*;
use uda_analysis::ssa::{Op, Ssa, Term};

const FIXTURE: &str = include_str!("../fixtures/memory.s");

fn loads(s: &Ssa) -> usize {
    s.values
        .iter()
        .filter(|v| matches!(&v.op,Op::Assign(Term::Unary(op,_)) if op.starts_with("load")))
        .count()
}

#[test]
fn memory_definitions_are_path_and_width_sensitive() {
    let bytes = compile(FIXTURE, "arm64");
    let image = Image::parse(&bytes).unwrap();
    let session = Session::new(&image).unwrap();
    let addr = |name| session.resolve(Some(name)).unwrap();
    let mut code = BTreeMap::new();
    for (name, expected) in [
        ("_exact", 0),
        ("_twice", 1),
        ("_overlap", 2),
        ("_indexed", 2),
        ("_alias", 1),
        ("_merge", 0),
        ("_maybe", 1),
        ("_cycle", 0),
        ("_ordered", 1),
        ("_mutate", 0),
        ("_call", 0),
        ("_inspect", 1),
        ("_readonly", 0),
        ("_private", 0),
        ("_read_then_store", 1),
        ("_arithmetic", 0),
    ] {
        let d = session.decompile(addr(name)).unwrap();
        let s = d.ssa.unwrap_or_else(|| panic!("{name}: {}", d.pseudocode));
        assert_eq!(
            loads(&s),
            expected,
            "{name}: {} {}",
            d.pseudocode,
            s.listing()
        );
        if matches!(name, "_cycle" | "_merge") {
            assert!(s.memory.joined_loads > 0);
            assert!(
                s.values
                    .iter()
                    .any(|v| v.location == "memory" && matches!(v.op, Op::Phi(_)))
            );
        }
        if name == "_read_then_store" {
            assert!(d.pseudocode.find("load64").unwrap() < d.pseudocode.find("store64").unwrap());
        }
        if name == "_private" {
            assert!(
                !d.pseudocode.contains("frame") && !d.pseudocode.contains("entry_"),
                "{}",
                d.pseudocode
            );
        }
        if name == "_arithmetic" {
            assert_eq!(d.pseudocode.matches(" * ").count(), 1, "{}", d.pseudocode);
        }
        code.insert(addr(name), s);
    }
    assert_eq!(code[&addr("_exact")].memory.forwarded_loads, 1);
    assert_eq!(code[&addr("_twice")].memory.reused_loads, 1);
    let ptr = 0x1000;
    for seed in 0..64u64 {
        let a = 0xcafe0000456789ab_u64.wrapping_mul(seed);
        let b = !a;
        let run = |name, args: &[u64], after: u64| {
            let mut mem = BTreeMap::new();
            interpreter::store(&mut mem, ptr, 64, a);
            let result = interpreter::run(&code, addr(name), args, &mut mem, 0);
            assert_eq!(
                u64::from_le_bytes(std::array::from_fn(|i| mem[&(ptr + i as u64)])),
                after,
                "{name}"
            );
            result
        };
        assert_eq!(run("_exact", &[ptr, b], a & !255 | b & 255), b & 255);
        assert_eq!(run("_twice", &[ptr, b], a), a.wrapping_mul(2));
        let overlap = (a & !0xffff0000) | ((b & 0xffff) << 16);
        assert_eq!(run("_overlap", &[ptr, b], overlap), a.wrapping_add(overlap));
        assert_eq!(run("_alias", &[ptr, ptr, b, seed], seed), seed);
        assert_eq!(run("_alias", &[ptr, ptr + 32, b, seed], b), b);
        let choice = seed & 1;
        let first = if choice == 0 { b } else { a };
        assert_eq!(
            run("_indexed", &[ptr, choice, b], first),
            a.wrapping_add(first)
        );
        let pick = if choice == 0 { seed } else { b };
        let word = |n: u64| a & !0xffffffff | n & 0xffffffff;
        assert_eq!(
            run("_merge", &[ptr, choice, b, seed], word(pick)),
            pick & 0xffffffff
        );
        let maybe = if choice == 0 { a } else { b };
        assert_eq!(run("_maybe", &[ptr, choice, b], maybe), maybe);
        let count = 1 + seed % 8;
        let n = b.wrapping_add(3 * count) & 0xffffffff;
        assert_eq!(run("_cycle", &[ptr, count, b], word(n)), n);
        assert_eq!(run("_ordered", &[ptr, b], b), b);
        assert_eq!(run("_call", &[ptr, b, seed], b), b);
        assert_eq!(run("_private", &[ptr, b], a), a.wrapping_add(b));
        assert_eq!(run("_readonly", &[ptr, b], b), b.wrapping_mul(2));
        assert_eq!(run("_read_then_store", &[ptr, b], b), a.wrapping_add(4));
        assert_eq!(
            run("_arithmetic", &[a, b], a),
            a.wrapping_mul(b).wrapping_mul(2)
        );
    }
}

#[test]
fn unknown_calls_and_conditional_uses_keep_explicit_reads() {
    let bytes = compile(FIXTURE, "arm64");
    let image = Image::parse(&bytes).unwrap();
    let session = Session::new(&image).unwrap();
    let get = |n| {
        session
            .decompile(session.resolve(Some(n)).unwrap())
            .unwrap()
    };
    let d = get("_callback");
    let text = &d.pseudocode;
    assert!(d.call_inputs[0].target.is_none());
    assert!(
        text.find("(*").unwrap() < text.find("load64(").unwrap(),
        "{text}"
    );
    let d = get("_unconditional_load");
    let text = &d.pseudocode;
    assert!(
        text.find("load64(").unwrap() < text.find("return ").unwrap(),
        "{text}"
    );
}

#[test]
fn writes_through_wrappers_preserve_only_proven_memory_versions() {
    let src = r#"
.text
.globl _set
_set:
    str x1,[x0]
    mov x0,#0
    ret
.globl _forward
_forward:
    add x0,x0,#8
    b _set
.globl _caller
_caller:
    stp x29,x30,[sp,#-32]!
    str x19,[sp,#16]
    mov x19,x0
    str x2,[x0]
    bl _forward
    ldr x8,[x19]
    ldr x9,[x19,#8]
    add x0,x8,x9
    ldr x19,[sp,#16]
    ldp x29,x30,[sp],#32
    ret
"#;
    let bytes = compile(src, "arm64");
    let image = Image::parse(&bytes).unwrap();
    let s = Session::new(&image).unwrap();
    let addr = |n| s.resolve(Some(n)).unwrap();
    let mut code = BTreeMap::new();
    for name in ["_set", "_forward", "_caller"] {
        let d = s.decompile(addr(name)).unwrap();
        let body = d.ssa.unwrap();
        if name == "_caller" {
            assert_eq!(loads(&body), 0, "{}", d.pseudocode);
            assert!(d.pseudocode.contains("_forward("));
        }
        code.insert(addr(name), body);
    }
    for n in [0, 1, 30, u64::MAX] {
        let mut mem = BTreeMap::new();
        assert_eq!(
            interpreter::run(&code, addr("_caller"), &[0x1000, n, 77], &mut mem, 0),
            n.wrapping_add(77)
        );
        for (offset, expected) in [(0, 77), (8, n)] {
            assert_eq!(
                u64::from_le_bytes(std::array::from_fn(|i| mem[&(0x1000 + offset + i as u64)])),
                expected
            );
        }
    }
    for (bad, count) in [
        (src.replace("str x1,[x0]", "str w1,[x0]"), 1),
        (
            src.replace("str x1,[x0]", "cbz x1,Lend\n str x1,[x0]\nLend:"),
            1,
        ),
        (src.replace("add x0,x0,#8", "add x0,x0,#4"), 2),
        (src.replace("    bl _forward", "mov x0,x3\n bl _forward"), 2),
    ] {
        let d = signature_case(&bad, "_caller");
        assert_eq!(loads(d.ssa.as_ref().unwrap()), count, "{}", d.pseudocode);
    }
}

#[test]
fn reused_slot_requires_matching_definition_through_loop_and_join() {
    let src = r#"
.text
.globl _reuse
_reuse:
    sub sp,sp,#16
    str x0,[sp,#8]
    ldr x8,[sp,#8]
    cbz x1,Lother
    str w1,[sp,#8]
    b Lread
Lother:
    str w0,[sp,#8]
Lread:
    ldr w9,[sp,#8]
    add x0,x8,x9
    add sp,sp,#16
    ret
"#;
    let d = signature_case(src, "_reuse");
    assert!(
        !d.pseudocode.contains("frame") && !d.pseudocode.contains("store"),
        "{}",
        d.pseudocode
    );
    let a = d.graph.function.address;
    let code = BTreeMap::from([(a, d.ssa.unwrap())]);
    for x in [0x1234_5678_ffff_ffffu64, 7] {
        for y in [0u64, 0x1234_0000_0001] {
            assert_eq!(
                interpreter::run(&code, a, &[x, y], &mut Default::default(), 0),
                x.wrapping_add((if y == 0 { x } else { y }) as u32 as u64)
            );
        }
    }
    let loop_src = src.replace(
        "    add x0,x8,x9",
        "    add x8,x8,x9\n    sub x1,x1,#1\n    cbnz x1,Lread\n    mov x0,x8",
    );
    let loop_body = signature_case(&loop_src, "_reuse");
    assert!(
        !loop_body.pseudocode.contains("frame"),
        "{}",
        loop_body.pseudocode
    );
    let entry = loop_body.graph.function.address;
    let code = BTreeMap::from([(entry, loop_body.ssa.unwrap())]);
    assert_eq!(
        interpreter::run(&code, entry, &[8, 3], &mut Default::default(), 0),
        17
    );
    for bad in [
        src.replace("str w1", "str x1"),
        src.replace("ldr w9", "ldr x9"),
        src.replace("str w0,[sp,#8]", "str w0,[sp,#12]"),
    ] {
        let d = signature_case(&bad, "_reuse");
        assert!(
            d.pseudocode.contains("store") || d.pseudocode.contains("frame"),
            "{}",
            d.pseudocode
        );
    }
}
