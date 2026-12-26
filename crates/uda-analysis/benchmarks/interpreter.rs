//! Independent test interpreter for the known-source corpus only. No calls into
//! the inspected file. Memory is a map of synthetic byte addresses.
use std::collections::BTreeMap;
use uda_analysis::Access;
use uda_analysis::ssa::{Exit, Op, Ssa, Term};

pub type Memory = BTreeMap<u64, u8>;
pub fn store(mem: &mut Memory, a: u64, w: u8, v: u64) {
    for offset in 0..w / 8 {
        mem.insert(a + u64::from(offset), (v >> (8 * offset)) as u8);
    }
}
fn load(mem: &Memory, a: u64, w: u8) -> u64 {
    (0..w / 8)
        .map(|offset| u64::from(mem[&(a + u64::from(offset))]) << (8 * offset))
        .sum()
}
fn mask(n: u64, w: u8) -> u64 {
    n & (u64::MAX >> (64 - w))
}
fn signed(n: u64, w: u8) -> i64 {
    ((n << (64 - w)) as i64) >> (64 - w)
}
fn eval(t: &Term, vars: &[Option<u64>], mem: &Memory) -> u64 {
    let get = |t| eval(t, vars, mem);
    match t {
        Term::Value(x, w) => mask(vars[*x].expect("read before definition"), *w),
        Term::Const(n) => *n as u64,
        Term::Unary(op, a) => {
            let a = get(a);
            match op.as_str() {
                "-" => a.wrapping_neg(),
                "~" => !a,
                "clz32" => (a as u32).leading_zeros().into(),
                "clz64" => a.leading_zeros().into(),
                "ctz32" => (a as u32).trailing_zeros().into(),
                "ctz64" => a.trailing_zeros().into(),
                "bswap32" => (a as u32).swap_bytes().into(),
                "bswap64" => a.swap_bytes(),
                "rbit32" => (a as u32).reverse_bits().into(),
                "rbit64" => a.reverse_bits(),
                _ if op.starts_with("sign_extend_") => signed(a, op[12..].parse().unwrap()) as u64,
                _ if op.starts_with("load") => load(mem, a, op[4..].parse().unwrap()),
                _ if op.starts_with('u') => mask(a, op[1..].parse().unwrap()),
                _ if op.starts_with('i') => signed(a, op[1..].parse().unwrap()) as u64,
                _ => panic!("unsupported test operator {op}"),
            }
        }
        Term::Binary(op, a, b) => {
            let (a, b) = (get(a), get(b));
            match *op {
                "+" => a.wrapping_add(b),
                "-" => a.wrapping_sub(b),
                "*" => a.wrapping_mul(b),
                "umulhi32" => (u64::from(a as u32) * u64::from(b as u32)) >> 32,
                "smulhi32" => ((signed(a, 32) * signed(b, 32)) >> 32) as u32 as u64,
                "umulhi64" => ((u128::from(a) * u128::from(b)) >> 64) as u64,
                "smulhi64" => ((i128::from(a as i64) * i128::from(b as i64)) >> 64) as u64,
                "udiv32" | "udiv64" => a.checked_div(b).unwrap_or(0),
                "sdiv32" if b != 0 => (a as i32).wrapping_div(b as i32) as u32 as u64,
                "sdiv64" if b != 0 => (a as i64).wrapping_div(b as i64) as u64,
                "sdiv32" | "sdiv64" => 0,
                "^" => a ^ b,
                "|" => a | b,
                "&" => a & b,
                "<<" => a << b,
                ">>" => a >> b,
                "asr" => ((a as i64) >> b) as u64,
                "ror32" => (a as u32).rotate_right(b as u32).into(),
                "rol32" => (a as u32).rotate_left(b as u32).into(),
                "ror64" => a.rotate_right(b as u32),
                "rol64" => a.rotate_left(b as u32),
                "==" => u64::from(a == b),
                "!=" => u64::from(a != b),
                _ => panic!("unsupported test operator {op}"),
            }
        }
        Term::Compare(op, w, a, b) => {
            let (a, b) = (mask(get(a), *w), mask(get(b), *w));
            let (x, y) = (signed(a, *w), signed(b, *w));
            u64::from(match *op {
                "==" => a == b,
                "!=" => a != b,
                "<" => x < y,
                "<=" => x <= y,
                ">" => x > y,
                ">=" => x >= y,
                "u<" => a < b,
                "u<=" => a <= b,
                "u>" => a > b,
                "u>=" => a >= b,
                _ => panic!("unsupported test predicate {op}"),
            })
        }
        Term::Select(c, a, b) => {
            if get(c) != 0 {
                get(a)
            } else {
                get(b)
            }
        }
    }
}

pub fn run(
    programs: &BTreeMap<u64, Ssa>,
    start: u64,
    args: &[u64],
    mem: &mut Memory,
    depth: u64,
) -> u64 {
    execute(programs, start, args, mem, depth, &mut BTreeMap::new())
        .0
        .expect("missing scalar return")
}

fn execute(
    programs: &BTreeMap<u64, Ssa>,
    start: u64,
    args: &[u64],
    mem: &mut Memory,
    depth: u64,
    outputs: &mut BTreeMap<String, u64>,
) -> (Option<u64>, Option<u64>) {
    assert!(depth < 12, "unexpected recursive call");
    let s = &programs[&start];
    let mut values = vec![None; s.values.len()];
    for (id, v) in s.values.iter().enumerate() {
        if matches!(v.op, Op::Input | Op::Unknown) {
            values[id] = match v.location.as_str() {
                "rsp" | "sp" => Some(0x100000 - depth * 4096),
                // Incoming frame and link registers may be spilled by an unoptimized prologue.
                "x29" | "x30" | "rbp" | "rbx" | "r14" | "r15" => Some(0xaaaa_5555),
                _ => None,
            };
        }
    }
    assert_eq!(args.len(), s.inputs.len());
    for (&id, &v) in s.inputs.iter().zip(args) {
        values[id] = Some(v);
    }
    let mut outgoing = BTreeMap::new();
    let mut projections = BTreeMap::<usize, BTreeMap<String, u64>>::new();
    let mut second = vec![None; s.values.len()];
    let (mut prev, mut pc) = (None, start);
    for _ in 0..256 {
        let b = &s.blocks[s.blocks.binary_search_by_key(&pc, |b| b.address).unwrap()];
        let incoming = b
            .phis
            .iter()
            .map(|&id| {
                let Op::Phi(edges) = &s.values[id].op else {
                    panic!("missing phi")
                };
                let edge = edges.iter().find(|e| e.predecessor == prev).unwrap();
                let incoming = if matches!(s.values[edge.value].op, Op::Inactive) {
                    None
                } else {
                    Some(values[edge.value].expect("undefined incoming value"))
                };
                (id, incoming)
            })
            .collect::<Vec<_>>();
        for (id, v) in incoming {
            values[id] = v;
        }
        for &id in &b.steps {
            let v = &s.values[id];
            let result = match &v.op {
                Op::LocalArray { offset, .. } => (0x100000 - depth * 4096)
                    .checked_add_signed(*offset)
                    .unwrap(),
                Op::Assign(t) => eval(t, &values, mem),
                Op::Ordered(op) => {
                    // Single-threaded memory effects only.
                    if op.kind == Access::Barrier {
                        continue;
                    }
                    let args = op
                        .operands
                        .iter()
                        .map(|t| eval(t, &values, mem))
                        .collect::<Vec<_>>();
                    if op.kind == Access::Divide {
                        let bits = op.bits;
                        let pair = (u128::from(mask(args[0], bits)) << bits)
                            | u128::from(mask(args[1], bits));
                        let q = if op.order.starts_with("x86_i") {
                            let shift = 128 - 2 * bits;
                            let dividend = ((pair << shift) as i128) >> shift;
                            let q = dividend
                                .checked_div(i128::from(signed(args[2], bits)))
                                .expect("divide fault");
                            assert_eq!(i128::from(signed(q as u64, bits)), q);
                            q as u64
                        } else {
                            let q = pair / u128::from(mask(args[2], bits));
                            assert_eq!(q >> bits, 0);
                            q as u64
                        };
                        values[id] = Some(mask(q, bits));
                        continue;
                    }
                    let ptr = args[0];
                    if op.kind == Access::Store {
                        store(mem, ptr, op.bits, args[1]);
                        continue;
                    }
                    let old = load(mem, ptr, op.bits);
                    match op.kind {
                        Access::FetchAdd => store(mem, ptr, op.bits, old.wrapping_add(args[1])),
                        Access::Exchange => store(mem, ptr, op.bits, args[1]),
                        Access::CompareExchange if old == mask(args[1], op.bits) => {
                            store(mem, ptr, op.bits, args[2])
                        }
                        Access::Load | Access::CompareExchange => {}
                        _ => unreachable!(),
                    }
                    old
                }
                Op::Store { address, value } => {
                    let a = eval(address, &values, mem);
                    let n = eval(value, &values, mem);
                    store(mem, a, v.bits, n);
                    continue;
                }
                Op::Outgoing { offset, value } => {
                    assert!(
                        outgoing
                            .insert(*offset, eval(value, &values, mem))
                            .is_none()
                    );
                    continue;
                }
                Op::Projection { call } => projections[call][&v.location],
                Op::Second { call } => {
                    // Keep absence distinct from zero. Reading the payload
                    // on a path where it is absent still fails evaluation.
                    values[id] = second[*call];
                    continue;
                }
                // Model one synthetic thread. Its base is fixed for the
                // duration of the run. Never invoke a host or image pointer.
                Op::Call {
                    tlv: true,
                    indirect: Some(fn_ptr),
                    arguments,
                    partial: false,
                    ..
                } => {
                    let [arg] = arguments.as_slice() else {
                        panic!("wrong TLS arity")
                    };
                    let descriptor = values[*arg].unwrap();
                    assert_eq!(values[*fn_ptr], Some(load(mem, descriptor, 64)));
                    0x200000 + load(mem, descriptor + 16, 64)
                }
                Op::Call {
                    output,
                    target: Some(target),
                    arguments,
                    partial: false,
                    ..
                } => {
                    let mut params = arguments
                        .iter()
                        .map(|&x| values[x].unwrap())
                        .collect::<Vec<_>>();
                    if let Some(out) = output {
                        params.push(values[*out].unwrap());
                    }
                    for (n, (offset, val)) in std::mem::take(&mut outgoing).into_iter().enumerate()
                    {
                        assert_eq!(offset, 8 * n as u64);
                        params.push(val);
                    }
                    let (v, extra) = execute(
                        programs,
                        *target,
                        &params,
                        mem,
                        depth + 1,
                        projections.entry(id).or_default(),
                    );
                    second[id] = extra;
                    values[id] = v;
                    continue;
                }
                _ => panic!("unexpected step {:?}", v.op),
            };
            values[id] = Some(mask(result, v.bits));
        }
        prev = Some(pc);
        pc = match &b.exit {
            Exit::Jump(t) => *t,
            Exit::Branch(c, t, f) => {
                if eval(c, &values, mem) != 0 {
                    *t
                } else {
                    *f
                }
            }
            Exit::Switch(t, list) => list[eval(t, &values, mem) as usize],
            Exit::Machine(fields) => {
                for (reg, id) in fields {
                    outputs.insert(reg.clone(), values[*id].unwrap());
                }
                return (None, None);
            }
            Exit::NoPayload => return (Some(0), None),
            Exit::Pair(a, b) => return (values[*a], values[*b]),
            Exit::Void => return (None, None),
            Exit::Indirect { .. } => panic!("unresolved indirect branch"),
            Exit::Trap(s) => panic!("unexpected trap {s}"),
            Exit::NoReturn => panic!("unexpected non-returning call"),
            Exit::Return(x) => return (Some(values[*x].unwrap()), None),
        }
    }
    panic!("unexpected loop trip count");
}
