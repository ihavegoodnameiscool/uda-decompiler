use super::*;
use interpreter::{Memory, run, store};

const COVERAGE: &str = include_str!("../fixtures/coverage.s");

fn run_leaf(d: &Decompilation, args: &[u64], mem: &mut Memory) -> u64 {
    let root = d.graph.function.address;
    let s = d
        .ssa
        .as_ref()
        .unwrap_or_else(|| panic!("{} {:?}", d.pseudocode, d.graph.warnings));
    run(&BTreeMap::from([(root, s.clone())]), root, args, mem, 0)
}

#[test]
fn ordered_access_preserves_width_side_effects_and_old_value() {
    let bytes = compile(COVERAGE, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let get = |name: &str| s.decompile(s.resolve(Some(name)).unwrap()).unwrap();
    let mut mem = Memory::new();
    let p = 0x800;
    let counter = get("_counter");
    let text = &counter.pseudocode;
    let find = |x: &str| text.find(x).unwrap_or_else(|| panic!("{text}"));
    assert!(
        find("atomic_fetch_add64_acq_rel") < find("dmb(9)")
            && find("dmb(9)") < find("atomic_load64_acquire")
    );
    store(&mut mem, p, 64, 7);
    assert_eq!(run_leaf(&counter, &[p, 5], &mut mem), 19);
    assert_eq!(mem[&p], 12);
    let cas = get("_replace");
    assert!(
        cas.pseudocode.contains("atomic_compare_exchange32_acq_rel"),
        "{}",
        cas.pseudocode
    );
    assert_eq!(run_leaf(&cas, &[p, 11, 23], &mut mem), 12);
    assert_eq!(mem[&p], 12);
    assert_eq!(run_leaf(&cas, &[p, 12, 0x12ff], &mut mem), 12);
    let exchange = get("_exchange");
    assert!(
        exchange.pseudocode.contains("atomic_exchange8_acquire"),
        "{}",
        exchange.pseudocode
    );
    assert_eq!(run_leaf(&exchange, &[p, 0x123], &mut mem), 255);
    assert_eq!((mem[&p], mem[&(p + 1)]), (0x23, 0x12));
    let publish = get("_publish");
    assert!(
        publish.pseudocode.contains("atomic_fetch_add16_release"),
        "{}",
        publish.pseudocode
    );
    assert_eq!(run_leaf(&publish, &[p, 0xffff], &mut mem), 0xfffe);
}

#[test]
fn local_targets_are_revalidated_and_traps_have_no_fallthrough() {
    let d = signature_case(COVERAGE, "_chain");
    assert!(d.graph.warnings.is_empty(), "{}", d.pseudocode);
    assert_eq!(run_leaf(&d, &[], &mut Memory::new()), 42);
    assert_eq!(d.graph.blocks.len(), 3);
    for src in [
        COVERAGE.replace("mov x0, #42", "b Lbranch"),
        COVERAGE.replace("br x8", "br x7"),
    ] {
        let d = signature_case(&src, "_chain");
        assert!(d.pseudocode.contains("indirect_jump("), "{}", d.pseudocode);
        assert_eq!(d.graph.blocks.len(), 1);
    }
    let d = signature_case(COVERAGE, "_checked");
    assert!(
        d.pseudocode.contains("trap(\"brk") && !d.graph.warnings.is_empty(),
        "{}",
        d.pseudocode
    );
    assert_eq!(run_leaf(&d, &[12], &mut Memory::new()), 13);
}

#[test]
fn conditional_flags_match_independent_arithmetic() {
    let conditions = [
        "eq", "ne", "hs", "lo", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le",
    ];
    let mut source = String::from(".text\n.p2align 2\n");
    let mut cases = vec![];
    for (op, calc) in [("ccmp", "-"), ("ccmn", "+"), ("adds", "+"), ("ands", "&")] {
        for (i, cc) in conditions.iter().enumerate() {
            for mask in if op.starts_with('c') {
                vec![0, 5, 10, 15]
            } else {
                vec![0]
            } {
                let name = format!("_{op}_{cc}_{mask}");
                let body = if op.starts_with('c') {
                    format!("cmp w2, #0\n {op} w0, w1, #{mask}, eq")
                } else {
                    format!("{op} w0, w0, w1")
                };
                source += &format!(".globl {name}\n{name}:\n {body}\n cset w0, {cc}\n ret\n");
                cases.push((name, calc, i, mask, op.starts_with('c')));
            }
        }
    }
    let bytes = compile(&source, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let numbers = [0u32, 1, 2, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff];
    for (name, calc, i, mask, conditional) in cases {
        let root = s.resolve(Some(&name)).unwrap();
        let d = s.decompile(root).unwrap();
        let ir = d.ssa.unwrap_or_else(|| panic!("{}", d.pseudocode));
        let programs = BTreeMap::from([(root, ir)]);
        for a in numbers {
            for b in numbers {
                for skip in 0..=u64::from(conditional) {
                    let (x, y) = (i64::from(a as i32), i64::from(b as i32));
                    let (r, c) = match calc {
                        "+" => (x + y, a.checked_add(b).is_none()),
                        "-" => (x - y, a >= b),
                        _ => (x & y, false),
                    };
                    let (n, z, c, v) = if skip == 0 {
                        ((r as i32) < 0, r as i32 == 0, c, i32::try_from(r).is_err())
                    } else {
                        (mask & 8 != 0, mask & 4 != 0, mask & 2 != 0, mask & 1 != 0)
                    };
                    let want = [
                        z,
                        !z,
                        c,
                        !c,
                        n,
                        !n,
                        v,
                        !v,
                        c && !z,
                        !c || z,
                        n == v,
                        n != v,
                        !z && n == v,
                        z || n != v,
                    ][i];
                    let args = [a.into(), b.into(), skip];
                    let supplied = programs[&root]
                        .inputs
                        .iter()
                        .map(|&id| {
                            let loc = &programs[&root].values[id].location;
                            args[loc[1..].parse::<usize>().unwrap()]
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(
                        run(&programs, root, &supplied, &mut Memory::new(), 0),
                        u64::from(want),
                        "{name} {a} {b} {skip} {}",
                        d.pseudocode
                    );
                }
            }
        }
    }
}

#[test]
fn high_products_and_division_use_machine_widths() {
    let ops = [
        ("umulh", "x"),
        ("smulh", "x"),
        ("udiv", "x"),
        ("sdiv", "x"),
        ("udiv", "w"),
        ("sdiv", "w"),
    ];
    let mut src = String::from(".text\n");
    for (op, r) in ops {
        src += &format!(".globl _{op}{r}\n_{op}{r}:\n {op} {r}0, {r}0, {r}1\n ret\n");
    }
    let bytes = compile(&src, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let session = Session::new(&img).unwrap();
    let inputs = [
        0,
        1,
        2,
        1 << 31,
        (1 << 32) - 1,
        1 << 32,
        1 << 63,
        u64::MAX - 1,
        u64::MAX,
    ];
    for (op, r) in ops {
        let name = format!("_{op}{r}");
        let d = session
            .decompile(session.resolve(Some(&name)).unwrap())
            .unwrap();
        let width = if r == "x" { 64 } else { 32 };
        let mask = u64::MAX >> (64 - width);
        let sign = |n: u64| i128::from(((n << (64 - width)) as i64) >> (64 - width));
        for a in inputs {
            for b in inputs {
                let (lo, hi) = (a & mask, b & mask);
                let expected = match op {
                    "umulh" => ((u128::from(a) * u128::from(b)) >> 64) as u64,
                    "smulh" => ((sign(a) * sign(b)) >> 64) as u64,
                    _ if hi == 0 => 0,
                    "udiv" => lo / hi,
                    "sdiv" => (sign(lo) / sign(hi)) as u64 & mask,
                    _ => unreachable!(),
                };
                assert_eq!(
                    run_leaf(&d, &[a, b], &mut Memory::new()),
                    expected,
                    "{a} {b} {}",
                    d.pseudocode
                );
            }
        }
    }
}

// This small evaluator is deliberately restricted to the straight-line
// vector fixtures. A u64 test interpreter would silently lose the high lanes.
fn vector_leaf(d: &Decompilation, input: &mut [u8], args: &[u128]) -> u128 {
    use uda_analysis::ssa::{Exit, Op, Term};
    fn eval(t: &Term, vars: &[u128], mem: &[u8]) -> u128 {
        let get = |x| eval(x, vars, mem);
        match t {
            Term::Value(id, w) => vars[*id] & (u128::MAX >> (128 - w)),
            Term::Const(n) => *n as u128,
            Term::Unary(op, a) => {
                let v = get(a);
                match op.as_str() {
                    "load64" => u128::from(u64::from_le_bytes(
                        mem[v as usize..][..8].try_into().unwrap(),
                    )),
                    "sum_8x16" => (0..8).map(|i| (v >> (i * 16)) & 65535u128).sum(),
                    "splat_4x16" => v * 0x0001_0001_0001_0001,
                    "umax_16x8" => u128::from(v.to_le_bytes().into_iter().max().unwrap()),
                    "umax_4x32" => (0..4)
                        .map(|i| (v >> (i * 32)) & u128::from(u32::MAX))
                        .max()
                        .unwrap(),
                    "load128" => u128::from_le_bytes(mem[v as usize..][..16].try_into().unwrap()),
                    "splat_16x8" => u128::from_le_bytes([v as u8; 16]),
                    "widen_high_u8_lsl3" => (0..8)
                        .map(|i| ((v >> (64 + 8 * i)) & 255u128) << (16 * i + 3))
                        .sum(),
                    "narrow_u16_lsr2" => (0..8)
                        .map(|i| ((v >> (16 * i + 2)) & 255u128) << (8 * i))
                        .sum(),
                    "ushr_2x64_6" => {
                        (v >> 6) & ((u128::from(u64::MAX >> 6) << 64) | u128::from(u64::MAX >> 6))
                    }
                    "~" => !v,
                    _ => panic!("{op}"),
                }
            }
            Term::Binary(op, a, b) => {
                let (x, y) = (get(a), get(b));
                match *op {
                    "+" => x + y,
                    "&" => x & y,
                    "set_high64" | "pack_2x64" => u128::from(x as u64) | (y << 64),
                    "set_low64" => (x >> 64 << 64) | u128::from(y as u64),
                    "extract_bytes_8" => (x >> 64) | (y << 64),
                    "zip_low_16x8" => u128::from_le_bytes(std::array::from_fn(|i| {
                        if i % 2 == 0 {
                            x.to_le_bytes()[i / 2]
                        } else {
                            y.to_le_bytes()[i / 2]
                        }
                    })),
                    "pair_umax_16x8" => u128::from_le_bytes(std::array::from_fn(|i| {
                        let a = if i < 8 { x } else { y }.to_le_bytes();
                        let j = 2 * (i % 8);
                        a[j].max(a[j + 1])
                    })),
                    "ugt_mask_4x32" => (0..4)
                        .map(|i| {
                            let k = i * 32;
                            if (x >> k) as u32 > (y >> k) as u32 {
                                u128::from(u32::MAX) << k
                            } else {
                                0
                            }
                        })
                        .sum(),
                    "add_16x8" => (0..16)
                        .map(|i| {
                            ((((x >> (8 * i)) & 255u128) + ((y >> (8 * i)) & 255u128)) & 255u128)
                                << (8 * i)
                        })
                        .sum(),
                    "ushl_2x64" => (0..2)
                        .map(|i| {
                            let value = (x >> (64 * i)) as u64;
                            let shift = (y >> (64 * i)) as i8;
                            let lane = if shift >= 0 {
                                value.checked_shl(shift as u32)
                            } else {
                                value.checked_shr(shift.unsigned_abs().into())
                            };
                            u128::from(lane.unwrap_or(0)) << (64 * i)
                        })
                        .sum(),
                    _ => panic!("{op}"),
                }
            }
            _ => panic!("{t:?}"),
        }
    }
    let s = d.ssa.as_ref().unwrap_or_else(|| panic!("{}", d.pseudocode));
    assert_eq!(s.blocks.len(), 1);
    assert_eq!(s.inputs.len(), args.len());
    let mut vars = vec![0; s.values.len()];
    for (&id, &arg) in s.inputs.iter().zip(args) {
        vars[id] = arg;
    }
    for &id in &s.blocks[0].steps {
        let v = &s.values[id];
        match &v.op {
            Op::Assign(t) => vars[id] = eval(t, &vars, input) & (u128::MAX >> (128 - v.bits)),
            Op::Store { address, value } => {
                assert_eq!(v.bits, 128);
                let ptr = eval(address, &vars, input) as usize;
                let data = eval(value, &vars, input).to_le_bytes();
                input[ptr..ptr + 16].copy_from_slice(&data);
            }
            op => panic!("{op:?}"),
        }
    }
    let Exit::Return(id) = s.blocks[0].exit else {
        panic!()
    };
    vars[id]
}
#[test]
fn vectors_preserve_lane_boundaries_and_high_halves() {
    let bytes = compile(COVERAGE, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let get = |name: &str| s.decompile(s.resolve(Some(name)).unwrap()).unwrap();
    let vector = get("_vector");
    let high = get("_high");
    let shift = get("_shift");
    for d in [&vector, &high, &shift] {
        assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
        assert!(d.pseudocode.contains("load128("), "{}", d.pseudocode);
    }
    let mut input = [
        255u8, 0, 254, 1, 128, 3, 4, 7, 127, 128, 129, 250, 0, 5, 7, 255,
    ];
    let want = u64::from_le_bytes(std::array::from_fn(|i| input[8 + i].wrapping_mul(2)));
    assert_eq!(vector_leaf(&high, &mut input, &[0]), u128::from(want));
    let expected = input.map(|x| x.wrapping_add(3));
    assert_eq!(vector_leaf(&vector, &mut input, &[0, 259]), 0);
    assert_eq!(input, expected);
    let mut pair = [0u8; 32];
    for (i, v) in [0x100u64, 0x8000, 0x101, 0xff].iter().enumerate() {
        pair[8 * i..8 * i + 8].copy_from_slice(&v.to_le_bytes());
    }
    vector_leaf(&shift, &mut pair, &[0]);
    assert_eq!(&pair[..8], &(!8u64).to_le_bytes());
    assert_eq!(&pair[8..16], &(!256u64).to_le_bytes());
}

#[test]
fn short_circuit_respects_condition_polarity_and_side_effects() {
    let src = ".text
.globl _either
_either:
    cbnz w0, Lone
    cbnz w1, Lone
    mov w0, #2
    ret
Lone:
    mov w0, #1
    ret
";
    for (source, flip) in [
        (src.to_string(), false),
        (
            src.replace("cbnz w1, Lone", "cbz w1, Ltwo\n    b Lone\nLtwo:"),
            true,
        ),
    ] {
        let d = signature_case(&source, "_either");
        if !flip {
            assert!(
                d.pseudocode.contains(" || ") && !d.pseudocode.contains("goto "),
                "{}",
                d.pseudocode
            );
        }
        for a in 0..2 {
            for b in 0..2 {
                let want = if a != 0 || b != 0 { 1 } else { 2 };
                assert_eq!(run_leaf(&d, &[a, b], &mut Memory::new()), want);
            }
        }
    }
    let d = signature_case(
        &src.replace("cbnz w1, Lone", "ldr w1, [x1]\n    cbnz w1, Lone"),
        "_either",
    );
    // The read must remain on the short-circuited side of the test.
    let (left, right) = d.pseudocode.split_once(" || ").unwrap();
    assert!(left.contains("arg1 != 0") && right.starts_with("(load32(arg2) != 0)"));
    assert_eq!(d.pseudocode.matches("load32(").count(), 1);
    assert_eq!(run_leaf(&d, &[1, 0], &mut Memory::new()), 1);
}

#[test]
fn interleaved_reads_preserve_lanes_and_writeback() {
    let bytes = compile(COVERAGE, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let get = |name: &str| s.decompile(s.resolve(Some(name)).unwrap()).unwrap();
    let mut input: [u8; 128] = std::array::from_fn(|i| i as u8);
    assert_eq!(vector_leaf(&get("_gather"), &mut input, &[0]), 64);
    for i in 0..4 {
        let dst = 64 + 16 * i;
        assert_eq!(input[dst..dst + 8], input[8 * i..8 * i + 8]);
        assert_eq!(input[dst + 8..dst + 16], input[32 + 8 * i..40 + 8 * i]);
    }
    let max = get("_max");
    let above = get("_above");
    assert_eq!(vector_leaf(&max, &mut input, &[0]), 31);
    assert_eq!(vector_leaf(&above, &mut input, &[0]), 0);
    input[3] = 255;
    assert_eq!(vector_leaf(&max, &mut input, &[0]), 255);
    assert_eq!(vector_leaf(&above, &mut input, &[0]), u128::from(u32::MAX));
    let sum = (0..8)
        .map(|i| u128::from(input[i]) + 256 * u128::from(input[i + 8]))
        .sum::<u128>();
    assert_eq!(vector_leaf(&get("_reduce"), &mut input, &[0]), sum & 65535);
    let old = u64::from_le_bytes(input[..8].try_into().unwrap());
    assert_eq!(
        vector_leaf(&get("_clear"), &mut input, &[0]),
        u128::from(old & 0xff3f_ff3f_ff3f_ff3f)
    );
    vector_leaf(&get("_insert"), &mut input, &[0, 1234]);
    assert_eq!(input[..8], 1234u64.to_le_bytes());
    assert_eq!(input[8..16], old.to_le_bytes());
    for (name, w) in [("_pair", 64), ("_pair32", 32)] {
        let mut mem = Memory::new();
        let p = 0x1_0000_0000;
        store(&mut mem, p + 8, w, 4);
        store(&mut mem, p + 8 + u64::from(w / 8), w, 13);
        assert_eq!(run_leaf(&get(name), &[p], &mut mem), 17);
    }
}

#[test]
fn saved_flags_survive_a_second_comparison_and_use_all_five_register_bits() {
    let mut src = String::from(".text\n.globl _read\n_read:\n cmp w0,w1\n mrs x0,nzcv\n ret\n");
    let conditions = [
        "eq", "ne", "hs", "lo", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le",
    ];
    for cc in conditions {
        src += &format!(
            ".globl _restore_{cc}\n_restore_{cc}:\n mov x17,x0\n cmp x0,#0\n msr nzcv,x17\n cset w0,{cc}\n ret\n"
        );
    }
    src += ".globl _saved\n_saved:\n cmp w0,w1\n mrs x17,nzcv\n cmp w1,#0\n msr nzcv,x17\n cset w0,lt\n ret\n";
    let bytes = compile(&src, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let session = Session::new(&img).unwrap();
    let get = |name: &str| {
        session
            .decompile(session.resolve(Some(name)).unwrap())
            .unwrap()
    };
    let read = get("_read");
    let saved = get("_saved");
    for (a, b, want) in [
        (0, 0, 6),
        (0, 1, 8),
        (0x80000000, 1, 3),
        (0x7fffffff, 0xffffffff, 9),
        (3, 1, 2),
    ] {
        assert_eq!(run_leaf(&read, &[a, b], &mut Memory::new()), want << 28);
        assert_eq!(
            run_leaf(&saved, &[a, b], &mut Memory::new()),
            u64::from((a as i32) < b as i32)
        );
    }
    for (i, cc) in conditions.iter().enumerate() {
        let d = get(&format!("_restore_{cc}"));
        for mask in 0..16 {
            let (n, z, c, v) = (mask & 8 != 0, mask & 4 != 0, mask & 2 != 0, mask & 1 != 0);
            let want = [
                z,
                !z,
                c,
                !c,
                n,
                !n,
                v,
                !v,
                c && !z,
                !c || z,
                n == v,
                n != v,
                !z && n == v,
                z || n != v,
            ][i];
            let value = (mask << 28) | 0xffff_ffff_0fff_ffff;
            assert_eq!(
                run_leaf(&d, &[value], &mut Memory::new()),
                u64::from(want),
                "{cc} {mask} {}",
                d.pseudocode
            );
        }
    }
}

#[test]
fn returned_call_stays_single_and_never_crosses_an_effect() {
    let src = ".text
.globl _increment
_increment:
    add x0, x0, #1
    ret
.globl _test
_test:
    stp x29,x30,[sp,#-16]!
    bl _increment
    tst x0,#7
    cset w0,ne
    ldp x29,x30,[sp],#16
    ret
";
    let d = signature_case(src, "_test");
    assert_eq!(d.pseudocode.matches("_increment(").count(), 1);
    assert!(
        d.pseudocode
            .contains("return ((_increment(arg1) & 7) != 0)"),
        "{}",
        d.pseudocode
    );
    let d = signature_case(
        &src.replace("tst x0,#7", "str x0,[x0]\n    tst x0,#7"),
        "_test",
    );
    assert_eq!(d.pseudocode.matches("_increment(").count(), 1);
    assert!(
        d.pseudocode.find("_increment(").unwrap() < d.pseudocode.find("store64(").unwrap(),
        "{}",
        d.pseudocode
    );
}
