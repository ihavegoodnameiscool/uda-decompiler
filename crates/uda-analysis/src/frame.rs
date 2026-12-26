//! Suppress balanced stack saves only when the same registers are restored
//! from the same slots. The register view can keep disjoint stack stores
//! visible together with the original stack pointer adjustments.
use super::*;
pub(super) fn offset(e: &Expr, sp: &str) -> Option<i64> {
    match e {
        Expr::Reg(r, 64) if r == sp => Some(0),
        Expr::Binary(op, l, r) if matches!(*op, "+" | "-") => {
            let Expr::Imm(n) = **r else { return None };
            let base = offset(l, sp)?;
            if *op == "+" {
                base.checked_add(n)
            } else {
                base.checked_sub(n)
            }
        }
        _ => None,
    }
}
pub(super) fn references(e: &Expr, r: &str) -> bool {
    match e {
        Expr::Reg(name, _) => r == name,
        Expr::Binary(_, a, b) => references(a, r) || references(b, r),
        Expr::Unary(_, a) => references(a, r),
        Expr::Select(c, t, f) => references(c, r) || references(t, r) || references(f, r),
        _ => false,
    }
}
pub(crate) fn hidden(g: &Graph, abi: Abi) -> BTreeSet<u64> {
    check(g, abi, false, &BTreeSet::new()).unwrap_or_default()
}
pub(crate) fn listing_hidden(g: &Graph, abi: Abi, calls: &mut [CallInputs]) -> BTreeSet<u64> {
    let consumed = calls
        .iter()
        .flat_map(|s| s.stack_arguments.iter().map(|a| a.store))
        .collect::<BTreeSet<_>>();
    if let Some(hidden) = check(g, abi, abi == Abi::Arm64, &consumed) {
        return hidden;
    }
    // Never fold an inferred argument if its slot could alias a frame save,
    // a local read, or memory outside the allocated frame.
    for site in calls {
        site.stack_arguments.clear();
    }
    BTreeSet::new()
}
// Once the save and restore disappear, a read of a restored register
// could see its temporary value instead. Require a frameless suffix that
// does not touch those registers, even on a different successor.
pub(crate) fn independent_suffix(g: &Graph, block: &Block, start: usize) -> Option<()> {
    let mut work = vec![(block, start)];
    let mut seen = BTreeSet::new();
    let mut fuel = 256usize;
    let protected = |r: &str| Abi::Arm64.preserved(r) || r == "x30";
    fn safe(e: &Expr) -> bool {
        match e {
            Expr::Reg(r, _) => !Abi::Arm64.preserved(r) && r != "x30",
            Expr::Binary(_, a, b) => safe(a) && safe(b),
            Expr::Unary(_, a) => safe(a),
            Expr::Select(c, a, b) => safe(c) && safe(a) && safe(b),
            _ => true,
        }
    }
    while let Some((b, from)) = work.pop() {
        if !seen.insert((b.address, from)) {
            continue;
        }
        for i in &b.instructions[from..] {
            fuel = fuel.checked_sub(1)?;
            if i.indirect.is_some()
                || !matches!(
                    &i.flow,
                    Flow::Next | Flow::Jump(_) | Flow::Return | Flow::Tail(_) | Flow::If(..)
                )
                || matches!(&i.flow,Flow::If(c,_) if !safe(c))
                || !i.effects.iter().all(|e| match e {
                    Effect::Set(r, _, v) => !protected(r) && safe(v),
                    Effect::Compare(a, b, _) | Effect::Store(_, a, b) => safe(a) && safe(b),
                    Effect::ZeroTest(v, _) | Effect::WriteNzcv(v) => safe(v),
                    Effect::UnknownFlags => true,
                    _ => false,
                })
            {
                return None;
            }
        }
        for &dst in &b.successors {
            work.push((
                &g.blocks[g.blocks.binary_search_by_key(&dst, |b| b.address).ok()?],
                0,
            ));
        }
    }
    Some(())
}

fn check(
    g: &Graph,
    abi: Abi,
    allow_stores: bool,
    consumed: &BTreeSet<u64>,
) -> Option<BTreeSet<u64>> {
    let (sp, fp) = if abi == Abi::Arm64 {
        ("sp", "x29")
    } else {
        ("rsp", "rbp")
    };
    // A compiler can postpone frame allocation until a cold path.
    // At every join the incoming stack layout must agree exactly.
    #[derive(Clone, Default, PartialEq)]
    struct Layout<'a> {
        delta: i64,
        saved: BTreeMap<i64, &'a String>,
        frame_pointer: bool,
    }
    let mut skip = BTreeSet::new();
    let mut stack_adjustments = Vec::new();
    let mut stack_used = false;
    let mut exits = 0;
    let mut incoming = BTreeMap::from([(g.function.address, Layout::default())]);
    let mut queue = VecDeque::from([g.function.address]);
    if !g.warnings.iter().all(|s| {
        s.starts_with("unresolved indirect call")
            || s.starts_with("incomplete callee arguments")
            || abi == Abi::Arm64 && s.starts_with("control stops at ")
    }) || g
        .blocks
        .iter()
        .any(|b| b.successors.contains(&g.function.address))
    {
        return None;
    }
    while let Some(pc) = queue.pop_front() {
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        let Layout {
            mut delta,
            mut saved,
            mut frame_pointer,
        } = incoming[&pc].clone();
        let mut body = delta != 0 || !saved.is_empty() || frame_pointer;
        let mut restoring = false;
        let last = b.instructions.last()?;
        let returns = matches!(last.flow, Flow::Return | Flow::Tail(_)) || g.indirect_tail(last);
        for (pos, i) in b.instructions.iter().enumerate() {
            if matches!(i.flow, Flow::Return | Flow::Tail(_)) || g.indirect_tail(i) {
                if i.address != last.address
                    || i.indirect.is_some() && !g.indirect_tail(i)
                    || !saved.is_empty()
                    || delta != 0
                {
                    return None;
                }
                continue;
            }
            // The first body instruction may itself be an outgoing store.
            // Still validate every byte against the allocation and saved slots.
            if consumed.contains(&i.address) {
                body = true;
            }
            let mut frame = false;
            let mut other = false;
            for effect in &i.effects {
                match effect {
                    Effect::Store(64, p, Expr::Reg(r, 64)) if !body && offset(p, sp).is_some() => {
                        let slot = delta.checked_add(offset(p, sp)?)?;
                        if consumed.contains(&i.address)
                            || !(abi.preserved(r)
                                || (abi == Abi::Arm64 && r == "x30")
                                || (abi != Abi::Arm64 && r == "rax"))
                            || slot >= 0
                            || saved.insert(slot, r).is_some()
                        {
                            return None;
                        }
                        frame = true;
                    }
                    Effect::Set(r, 64, Expr::Unary(op, p))
                        if op == "load64" && offset(p, sp).is_some() =>
                    {
                        let slot = delta.checked_add(offset(p, sp)?)?;
                        if (!returns && abi != Abi::Arm64) || saved.remove(&slot) != Some(r) {
                            return None;
                        }
                        restoring = true;
                        frame = true;
                    }
                    Effect::Set(r, 64, e) if r == sp => {
                        stack_adjustments.push(i);
                        let off = offset(e, sp)?;
                        if off > 0 {
                            if abi != Abi::Arm64
                                && off == 8
                                && saved.get(&delta).is_some_and(|r| r.as_str() == "rax")
                            {
                                saved.remove(&delta);
                            }
                            restoring = true;
                        } else if body {
                            return None;
                        }
                        delta = delta.checked_add(off)?;
                        frame = true;
                    }
                    Effect::Set(r, 64, e) if !body && r == fp && offset(e, sp).is_some() => {
                        frame_pointer = true;
                        frame = true;
                    }
                    Effect::Compare(a, b, _)
                        if matches!(i.effects.last(),Some(Effect::Set(r,_,_)) if r==sp)
                            && (references(a, sp) || references(b, sp)) => {}
                    Effect::Set(r, _, v) => {
                        if [sp, fp]
                            .iter()
                            .filter(|&&t| t == sp || frame_pointer)
                            .any(|&t| r == t || references(v, t))
                        {
                            return None;
                        }
                        other = true;
                    }
                    Effect::Store(bits, addr, value)
                        if allow_stores && body && offset(addr, sp).is_some() =>
                    {
                        let start = delta.checked_add(offset(addr, sp)?)?;
                        let end = start.checked_add(i64::from(bits.div_ceil(8)))?;
                        if start < delta
                            || end > 0
                            || restoring
                            || references(value, sp)
                            || (frame_pointer && references(value, fp))
                            || saved.keys().any(|&slot| slot < end && slot + 8 > start)
                        {
                            return None;
                        }
                        if consumed.contains(&i.address) {
                            skip.insert(i.address);
                        } else {
                            stack_used = true;
                        }
                        other = true;
                    }
                    Effect::Store(_, a, b) | Effect::Compare(a, b, _) => {
                        if [sp, fp]
                            .iter()
                            .filter(|&&t| t == sp || frame_pointer)
                            .any(|&t| references(a, t) || references(b, t))
                        {
                            return None;
                        }
                        other = true;
                    }
                    Effect::ZeroTest(v, _)
                        if references(v, sp)
                            && !matches!(i.effects.last(),Some(Effect::Set(r,_,_)) if r==sp) =>
                    {
                        return None;
                    }
                    Effect::WriteNzcv(src) => {
                        if frame_pointer && references(src, fp) {
                            return None;
                        }
                        other = true;
                    }
                    Effect::ZeroTest(..) | Effect::UnknownFlags => {}
                    Effect::Ordered(_, op) => {
                        if op
                            .operands
                            .iter()
                            .any(|x| references(x, sp) || frame_pointer && references(x, fp))
                        {
                            return None;
                        }
                        other = true;
                    }
                    Effect::Opaque => return None,
                }
            }
            if frame {
                if other {
                    return None;
                }
                skip.insert(i.address);
                if restoring && !returns && delta == 0 && saved.is_empty() {
                    if abi != Abi::Arm64 || !matches!(i.flow, Flow::Next) {
                        return None;
                    }
                    independent_suffix(g, b, pos + 1)?;
                    frame_pointer = false;
                    restoring = false;
                }
            } else {
                if restoring {
                    return None;
                }
                body = true;
            }
        }
        if returns {
            exits += 1;
        }
        if restoring && !returns {
            return None;
        }
        if saved.len() > 64 {
            return None;
        }
        let outgoing = Layout {
            delta,
            saved,
            frame_pointer,
        };
        for &target in &b.successors {
            if let Some(prior) = incoming.get(&target) {
                if prior != &outgoing {
                    return None;
                }
            } else {
                incoming.insert(target, outgoing.clone());
                queue.push_back(target);
            }
        }
    }
    if incoming.len() != g.blocks.len() {
        return None;
    }
    if stack_used {
        for i in stack_adjustments {
            // A combined pre/post-indexed save cannot be partly hidden.
            if i.effects.len() != 1 {
                return None;
            }
            skip.remove(&i.address);
        }
    }
    (exits > 0
        || g.blocks
            .iter()
            .any(|b| b.instructions.last().is_some_and(|i| i.no_return)))
    .then_some(skip)
}
