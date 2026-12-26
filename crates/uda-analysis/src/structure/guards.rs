//! Recover compiler-generated guard checks in the presentation graph only.
//! The original branch, call site and effects remain in the machine graph.
use super::*;

pub(crate) fn summarize(
    session: &Session<'_, '_>,
    graph: &Graph,
    regions: &mut BTreeMap<u64, Region>,
) {
    if session.abi != Abi::SysV {
        return;
    }
    let mut uses = BTreeMap::<u64, usize>::new();
    for b in &graph.blocks {
        for &dst in &b.successors {
            *uses.entry(dst).or_default() += 1
        }
    }
    let failures: BTreeSet<_> = graph
        .blocks
        .iter()
        .filter_map(|b| {
            let [instruction] = b.instructions.as_slice() else {
                return None;
            };
            let Flow::Call(Some(target)) = instruction.flow else {
                return None;
            };
            let stub = session.imports.get(&target)?;
            (instruction.no_return
                && stub.name == "__stack_chk_fail"
                && stub.library.as_deref() == Some("libc.so.6")
                && b.address != graph.function.address)
                .then_some(b.address)
        })
        .collect();
    if failures.is_empty() {
        return;
    }
    for block in &graph.blocks {
        let [.., load, sub, jump] = block.instructions.as_slice() else {
            continue;
        };
        let Flow::If(Expr::Condition(op), dest) = jump.flow else {
            continue;
        };
        let (fail, ok) = match op {
            "!=" => (dest, jump.next),
            "==" => (jump.next, dest),
            _ => continue,
        };
        if !failures.contains(&fail) || !regions.contains_key(&ok) || fail == ok {
            continue;
        }
        let [Effect::Set(reg, 64, Expr::Unary(read, p))] = load.effects.as_slice() else {
            continue;
        };
        if read != "load64"
            || !(frame::offset(p, "rsp").is_some() || frame::offset(p, "rbp").is_some())
        {
            continue;
        }
        let [
            Effect::Compare(Expr::Reg(lhs, 64), Expr::Unary(op, addr), 64),
            Effect::Set(dst, 64, Expr::Binary("-", _, _)),
        ] = sub.effects.as_slice()
        else {
            continue;
        };
        if lhs != reg
            || dst != reg
            || op != "load64"
            || **addr != Expr::Reg("fs_base".into(), 64).bin("+", Expr::Imm(40))
        {
            continue;
        }
        let Some(region) = regions.get_mut(&block.address) else {
            continue;
        };
        if !matches!(region.exit, Exit::Branch(..)) {
            continue;
        }
        // The subtraction stays explicit, including the result register
        // when the successful path later reads it.
        region.lines.push(format!("uda_verify_stack_guard({reg});"));
        region.exit = Exit::Next(ok);
        if let Some(n) = uses.get_mut(&fail) {
            *n -= 1;
            if *n == 0 {
                regions.remove(&fail);
            }
        }
    }
}
