//! Recover the libm operation behind a hardware fast path. This is a
//! presentation graph. The caller keeps the actual branch, tail call,
//! and ABI evidence for tracing and cross-references.
use super::*;
use crate::Block;

pub(crate) struct Root {
    pub graph: Graph,
    pub width: u8,
    pub reg: &'static str,
}

pub(crate) fn imported(g: &Graph, abi: Abi, import: &uda_core::Import) -> Option<Root> {
    let symbol = match import.library.as_deref()? {
        "libm.so.6" | "libm.so" => import.name.as_str(),
        "/usr/lib/libSystem.B.dylib" | "/usr/lib/libSystem.dylib" => {
            import.name.strip_prefix('_')?
        }
        _ => return None,
    };
    let width = match symbol {
        "sqrtf" => 32,
        "sqrt" => 64,
        _ => return None,
    };
    if g.calls.first()?.target != Some(import.address) {
        return None;
    }
    let root = recognize(g, abi)?;
    (root.width == width).then_some(root)
}

fn scalar_root(i: &Inst, dst: &str, reg: &str, w: u8, arm: bool) -> bool {
    let [Effect::Set(n, k, expr)] = i.effects.as_slice() else {
        return false;
    };
    if !matches!(i.flow, Flow::Next) || n != dst {
        return false;
    }
    let input = Reg(reg.into(), *k);
    let sqrt = op(format!("sqrt{w}"), [input.clone()]);
    if arm {
        *k == w && *expr == sqrt
    } else {
        *k == 128 && *expr == op(format!("merge{w}"), [Reg(dst.into(), 128), sqrt])
    }
}

// This entry is also used to reproduce an already verified scalar SSA dump.
pub(super) fn recognize(g: &Graph, abi: Abi) -> Option<Root> {
    let arm = match abi {
        Abi::Arm64 => true,
        Abi::SysV => false,
        _ => return None,
    };
    let reg = if arm { "v0" } else { "xmm0" };
    let [site] = g.calls.as_slice() else {
        return None;
    };
    if !site.tail || site.inferred || g.blocks.len() != 3 {
        return None;
    }
    let at = |pc| g.blocks.iter().find(|b| b.address == pc);
    let entry = at(g.function.address)?;
    let [prefix @ .., cmp, branch] = entry.instructions.as_slice() else {
        return None;
    };
    let Flow::If(Condition(cc), t) = branch.flow else {
        return None;
    };
    if !branch.effects.is_empty() || !matches!(cmp.flow, Flow::Next) || t == branch.next {
        return None;
    }
    let first = at(t)?;
    let second = at(branch.next)?;
    if first.address == second.address
        || first.address == entry.address
        || second.address == entry.address
    {
        return None;
    }
    let (slow, fast, taken) = if first.instructions.last()?.address == site.address {
        (first, second, true)
    } else if second.instructions.last()?.address == site.address {
        (second, first, false)
    } else {
        return None;
    };
    let (call, setup) = slow.instructions.split_last()?;
    if !matches!(call.flow,Flow::Tail(target) if Some(target)==site.target)
        || !call.effects.is_empty()
    {
        return None;
    }
    let (ret, path) = fast.instructions.split_last()?;
    if !matches!(ret.flow, Flow::Return) || !ret.effects.is_empty() {
        return None;
    }
    let mut operand = reg;
    let mut cleanup = None;
    let mut clear = None;
    let value = match (setup, path) {
        ([], [value]) => value,
        ([mov], [zero, value]) if !arm => {
            let [Effect::Set(dst, 128, Reg(src, 128))] = mov.effects.as_slice() else {
                return None;
            };
            if !matches!(mov.flow, Flow::Next)
                || dst != reg
                || src == reg
                || !src.starts_with("xmm")
                || !matches!(zero.flow, Flow::Next)
                || !matches!(zero.effects.as_slice(),[Effect::Set(n,128,Imm(0))] if n==reg)
            {
                return None;
            }
            operand = src;
            clear = Some(zero);
            value
        }
        ([a], [value, b]) if arm => {
            // Both paths undo the exact same stack reservation.
            let adjustment = |i: &Inst| match i.effects.as_slice() {
                [Effect::Set(n, 64, Binary("+", sp, k))]
                    if matches!(i.flow, Flow::Next) && n == "sp" && **sp == Reg(n.clone(), 64) =>
                {
                    match **k {
                        Imm(bytes) if bytes > 0 => Some(bytes),
                        _ => None,
                    }
                }
                _ => None,
            };
            if adjustment(a)? != adjustment(b)? {
                return None;
            }
            cleanup = Some(b);
            value
        }
        _ => return None,
    };
    if !matches!(value.flow, Flow::Next) {
        return None;
    }
    let [
        Effect::Set(flags, _, Unary(code, args)),
        Effect::Compare(Reg(test, _), Imm(0), _),
    ] = cmp.effects.as_slice()
    else {
        return None;
    };
    if flags != test || flags != if arm { "arm_fpcc" } else { "x86_fpcc" } {
        return None;
    }
    let width = match code.as_str() {
        "fp_cmp32" => 32,
        "fp_cmp64" => 64,
        _ => return None,
    };
    let Binary("fp_args", x, y) = &**args else {
        return None;
    };
    let mask = super::mask(flags, cc)? ^ if taken { 0 } else { 15 };
    let input = Reg(operand.into(), if arm { width } else { 128 });
    let mut body = prefix.to_vec();
    let mut root;
    if arm && x == y && mask == 8 {
        // Clang compares a speculative square root to itself. Only
        // unordered reaches libm with the untouched original argument.
        let Reg(tmp, k) = &**x else { return None };
        if tmp == reg
            || *k != width
            || !matches!(value.effects.as_slice(),[Effect::Set(n,w,r)] if n==reg && *w==width && *r==**x)
        {
            return None;
        }
        root = body.pop()?;
        if !scalar_root(&root, tmp, reg, width, true) {
            return None;
        }
        let [Effect::Set(dst, _, _)] = root.effects.as_mut_slice() else {
            return None;
        };
        *dst = reg.to_owned();
    } else {
        // GCC branches on a negative argument. Some SSE sequences
        // include unordered. Verify the comparison really uses zero.
        let (zero, negative) = if **x == input {
            (&**y, 1)
        } else if **y == input {
            (&**x, 4)
        } else {
            return None;
        };
        if mask != negative && mask != negative | 8 {
            return None;
        }
        if let Reg(z, _) = zero {
            if z == operand
                || !body
                    .iter()
                    .rev()
                    .flat_map(|i| i.effects.iter().rev())
                    .find_map(|e| match e {
                        Effect::Set(n, _, v) if n == z => Some(*v == Imm(0)),
                        _ => None,
                    })
                    .unwrap_or(false)
            {
                return None;
            }
        } else if *zero != Imm(0) {
            return None;
        }
        if !scalar_root(value, reg, operand, width, arm) {
            return None;
        }
        root = value.clone();
    }
    if body.iter().any(|i| {
        !matches!(i.flow, Flow::Next)
            || !i.effects.iter().all(|e| {
                matches!(
                    e,
                    Effect::Set(..) | Effect::Store(..) | Effect::ZeroTest(..)
                )
            })
    }) {
        return None;
    }
    body.extend(clear.cloned());
    body.push(root);
    body.extend(cleanup.cloned());
    body.push(ret.clone());
    let graph = Graph {
        function: g.function.clone(),
        calls: vec![],
        warnings: vec![],
        blocks: vec![Block {
            address: entry.address,
            instructions: body,
            successors: vec![],
        }],
    };
    Some(Root { graph, width, reg })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Decompilation, Function, Rendering, Site};
    use std::{fs, process::Command};
    use uda_core::Import;

    fn fixture(w: u8, abi: Abi) -> (Graph, Import) {
        let ins = |pc| Inst::new(pc, 4, String::new()).unwrap();
        let arm = matches!(abi, Abi::Arm64);
        let mut calc = ins(if arm { 4 } else { 16 });
        let mut cmp = ins(8);
        // The instruction decoders mark arithmetic and comparisons for
        // the FP exporter before assigning their effects.
        calc.vector_op = true;
        cmp.vector_op = true;
        let mut branch = ins(12);
        let mut ret = ins(20);
        ret.flow = Flow::Return;
        let mut tail = ins(24);
        tail.flow = Flow::Tail(100);
        let (entry, fast) = if arm {
            let input = Reg("v0".into(), w);
            let temp = Reg("v1".into(), w);
            calc.assign(temp.clone(), op(format!("sqrt{w}"), [input.clone()]));
            super::super::compare(&mut cmp, true, w, temp.clone(), temp.clone());
            branch.flow = Flow::If(Condition("vs"), 24);
            let mut mov = ins(16);
            mov.assign(input, temp);
            (vec![calc, cmp, branch], vec![mov, ret])
        } else {
            let input = Reg("xmm0".into(), 128);
            let zero = Reg("xmm1".into(), 128);
            let mut clear = ins(4);
            clear.assign(zero.clone(), Imm(0));
            super::super::compare(&mut cmp, false, w, zero, input.clone());
            branch.flow = Flow::If(Condition("u>"), 24);
            let sqrt = op(format!("sqrt{w}"), [input.clone()]);
            calc.assign(input.clone(), op(format!("merge{w}"), [input, sqrt]));
            (vec![clear, cmp, branch], vec![calc, ret])
        };
        let graph = Graph {
            function: Function {
                address: 4,
                name: format!("root{w}"),
                symbol: None,
                size: 24,
                source: "fixture",
            },
            blocks: vec![
                Block {
                    address: 4,
                    instructions: entry,
                    successors: vec![16, 24],
                },
                Block {
                    address: 16,
                    instructions: fast,
                    successors: vec![],
                },
                Block {
                    address: 24,
                    instructions: vec![tail],
                    successors: vec![],
                },
            ],
            calls: vec![Site {
                caller: 4,
                address: 24,
                target: Some(100),
                tail: true,
                inferred: false,
                instruction: String::new(),
            }],
            warnings: vec![],
        };
        (
            graph,
            Import {
                address: 100,
                name: if w == 32 { "sqrtf" } else { "sqrt" }.into(),
                library: Some("libm.so.6".into()),
                size: 4,
            },
        )
    }

    #[test]
    fn require_correct_import_predicate_operands_and_effects() {
        for abi in [Abi::Arm64, Abi::SysV] {
            let (mut g, mut sym) = fixture(32, abi);
            assert!(imported(&g, abi, &sym).is_some());
            sym.name = "sqrt".into();
            assert!(imported(&g, abi, &sym).is_none());
            sym.name = "sqrtf".into();
            sym.library = None;
            assert!(imported(&g, abi, &sym).is_none());
            g.blocks[0].instructions[2].flow = Flow::If(Condition("=="), 24);
            assert!(recognize(&g, abi).is_none());
            for block in [1, 2] {
                let (mut g, _) = fixture(32, abi);
                g.blocks[block].instructions[0].assign(Reg("v0".into(), 32), Imm(1));
                assert!(recognize(&g, abi).is_none());
            }
            let (mut g, _) = fixture(32, abi);
            let Effect::Set(_, _, rhs) = &mut g.blocks[0].instructions[0].effects[0] else {
                unreachable!()
            };
            *rhs = Imm(1);
            assert!(recognize(&g, abi).is_none());
        }
    }

    #[test]
    fn recovered_roots_preserve_signed_zero_nan_and_infinities() {
        let mut source = String::from("#include <math.h>\n");
        for w in [32, 64] {
            let abi = Abi::Arm64;
            let (graph, sym) = fixture(w, abi);
            let root = imported(&graph, abi, &sym).unwrap();
            let (pseudocode, inputs) =
                super::super::propagate::render(&root.graph, abi, &graph.function.name).unwrap();
            assert!(super::super::propagate::listing(&graph, abi).is_some());
            let d = Decompilation {
                rendering: Rendering::FloatingSsa,
                ssa: None,
                call_inputs: vec![],
                abi,
                expression: None,
                graph,
                pseudocode,
                inputs,
            };
            assert_eq!(d.graph.calls[0].target, Some(100));
            source.push_str(&d.c_source().unwrap());
            source.push('\n');
        }
        source.push_str(r#"
int main(void) {
    double values[] = {0.,-0.,NAN,INFINITY,-INFINITY,-4.,1.,2.,9.,0x1p-149,0x1p-1074,0x1.fffffep127};
    for (unsigned i = 0; i < sizeof(values)/sizeof(*values); ++i) {
        volatile double d = values[i];
        volatile float f = (float)d;
        double a = root64(d), b = sqrt(d);
        float x = root32(f), y = sqrtf(f);
        if (isnan(b) ? !isnan(a) : a != b || signbit(a) != signbit(b)) return 1;
        if (isnan(y) ? !isnan(x) : x != y || signbit(x) != signbit(y)) return 2;
    }
    return 0;
}
"#);
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sqrt.c");
        let exe = tmp.path().join("sqrt");
        fs::write(&path, &source).unwrap();
        for opt in ["-O0", "-O2"] {
            assert!(
                Command::new("cc")
                    .arg(opt)
                    .arg(&path)
                    .args(["-lm", "-o"])
                    .arg(&exe)
                    .status()
                    .unwrap()
                    .success(),
                "{source}"
            );
            assert!(Command::new(&exe).status().unwrap().success(), "{source}");
        }
    }
}
