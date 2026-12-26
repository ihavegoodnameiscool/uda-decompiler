//! A result extent bounds writes, but says nothing about their contents.
//! Carry exact end-byte alternatives only for final, unconditional stores.
use super::*;
type Lengths = BTreeMap<i64, BTreeSet<u8>>;

pub(crate) fn summary(g: &Graph, conv: ReturnConvention) -> Option<Lengths> {
    if !conv.buffer() || !g.warnings.is_empty() || g.count() > 512 {
        return None;
    }
    let entry = g.blocks.first()?;
    if entry.address != g.function.address
        || g.blocks
            .iter()
            .any(|b| b.successors.contains(&entry.address))
    {
        return None;
    }
    let frame = Region::parse(&entry.instructions);
    let mut base = "x8";
    if let Some((layout, n)) = &frame {
        // The existing output walk rejects redefinitions, untracked
        // escapes and restores outside the verified epilogue.
        // Caller has already verified the output extent.
        for i in &entry.instructions[n + 1..] {
            if !matches!(i.flow, Flow::Next) {
                break;
            }
            if let [Effect::Set(dst, 64, Expr::Reg(src, 64))] = i.effects.as_slice()
                && src == "x8"
                && layout.saved.values().any(|r| r == dst)
                && dst != "x29"
                && dst != "x30"
            {
                base = dst;
                break;
            }
            if i.effects
                .iter()
                .any(|e| matches!(e,Effect::Set(r,..) if r=="x8"))
            {
                break;
            }
        }
        if base == "x8" {
            return None;
        }
    } else {
        output_limit(g, conv)?;
    }
    let mut common: Option<Lengths> = None;
    let mut fuel = 4096usize;
    for b in &g.blocks {
        let last = b.instructions.last()?;
        if !matches!(last.flow, Flow::Return) {
            if b.successors.is_empty() && !last.no_return {
                return None;
            }
            continue;
        }
        let end = match &frame {
            Some((layout, _)) => layout.epilogue(&b.instructions)?,
            None => b.instructions.len() - 1,
        };
        // Only a final store with no later memory effect can vote.
        let (pos, i) = b.instructions[..end]
            .iter()
            .enumerate()
            .rev()
            .take(8)
            .find(|(_, i)| !matches!(i.effects.as_slice(), [Effect::Set(..)]))?;
        let [Effect::Store(8, p, v)] = i.effects.as_slice() else {
            return None;
        };
        let field = offset(p, base)?;
        if field < 0
            || common
                .as_ref()
                .is_some_and(|fields| !fields.contains_key(&field))
        {
            return None;
        }
        let options = constants(g, b, pos, v, &mut fuel)?;
        common
            .get_or_insert_with(Lengths::new)
            .entry(field)
            .or_default()
            .extend(options);
    }
    common
}

// Stop at the first reaching definition on every path. A partial
// result, an entry register or a clobber invalidates the whole set.
fn constants(
    g: &Graph,
    exit: &Block,
    pos: usize,
    v: &Expr,
    fuel: &mut usize,
) -> Option<BTreeSet<u8>> {
    if let Expr::Imm(n) = v {
        return Some(BTreeSet::from([*n as u8]));
    }
    let Expr::Reg(r, 32 | 64) = v else {
        return None;
    };
    let mut todo = vec![(exit, pos)];
    let mut seen = BTreeSet::new();
    let mut values = BTreeSet::new();
    'path: while let Some((block, limit)) = todo.pop() {
        if !seen.insert(block.address) {
            continue;
        }
        for i in block.instructions[..limit].iter().rev() {
            *fuel = fuel.checked_sub(1)?;
            if !matches!(i.flow, Flow::Next | Flow::Jump(_) | Flow::If(..)) {
                return None;
            }
            for e in i.effects.iter().rev() {
                match e {
                    Effect::Set(dst, _, expr) if dst == r => {
                        let Expr::Imm(n) = expr else {
                            return None;
                        };
                        values.insert(*n as u8);
                        continue 'path;
                    }
                    Effect::Ordered(..) | Effect::Opaque => return None,
                    _ => {}
                }
            }
        }
        if block.address == g.function.address {
            return None;
        }
        let mut found = false;
        for pred in g
            .blocks
            .iter()
            .filter(|p| p.successors.contains(&block.address))
        {
            if pred.address == exit.address {
                return None;
            }
            todo.push((pred, pred.instructions.len()));
            found = true;
        }
        if !found {
            return None;
        }
    }
    (!values.is_empty()).then_some(values)
}

fn reg(e: &Expr, w: u8) -> Option<&str> {
    if let Expr::Reg(r, width) = e
        && *width == w
    {
        Some(r)
    } else {
        None
    }
}
fn byte(i: &Inst) -> Option<(&str, &Expr)> {
    let [Effect::Set(r, 32, Expr::Unary(op, p))] = i.effects.as_slice() else {
        return None;
    };
    (op == "load8").then_some((r, p))
}

// Straight-line consumers often use the last element without a loop.
// Require every alternative to survive the subtraction without wrapping.
// The enclosing alias proof checks the final access width and base.
fn direct(
    code: &BTreeMap<u64, Inst>,
    tail: &[Inst],
    base: i64,
    lengths: &Lengths,
) -> Option<(u64, String, i64)> {
    let (load, rest) = tail.split_first()?;
    let (mut index, field) = byte(code.get(&load.address)?)?;
    let options = lengths.get(&offset(field, "slot_buffer")?.checked_sub(base)?)?;
    let mut low = i64::from(*options.first()?);
    let mut high = i64::from(*options.last()?);
    for raw in rest.iter().take(8) {
        let i = code.get(&raw.address)?;
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        let [Effect::Set(dst, width, expr)] = i.effects.as_slice() else {
            return None;
        };
        let address = match expr {
            Expr::Unary(op, p) if op.starts_with("load") => &**p,
            _ => expr,
        };
        if matches!(address,Expr::Binary("+",_,idx) if reg(idx,64)==Some(index)) {
            return Some((i.address, index.to_owned(), high));
        }
        if let Some(delta) = offset(expr, index) {
            low = low.checked_add(delta)?;
            high = high.checked_add(delta)?;
            if low < 0 || *width != 64 {
                return None;
            }
            index = dst;
        } else if dst == index {
            return None;
        }
    }
    None
}

// Prove i < end on the body edge of a unit-stride loop with
// stop = max(start,end). A separate unsigned guard can exclude tags.
pub(super) fn consumer(
    g: &Graph,
    code: &BTreeMap<u64, Inst>,
    call: u64,
    base: i64,
    lengths: &Lengths,
) -> Option<(u64, String, i64)> {
    if lengths.is_empty() {
        return None;
    }
    let n = g
        .blocks
        .partition_point(|b| b.address <= call)
        .checked_sub(1)?;
    let pre = &g.blocks[n];
    let after = pre.instructions.partition_point(|i| i.address <= call);
    if let Some(found) = direct(code, &pre.instructions[after..], base, lengths) {
        return Some(found);
    }
    let [pre, head, guard, body, step, back] = g.blocks.get(n..n + 6)? else {
        return None;
    };

    let [len, init, middle @ .., cmp, sel] = &pre.instructions[after..] else {
        return None;
    };
    let (end, p) = byte(code.get(&len.address)?)?;
    let (index, _) = byte(code.get(&init.address)?)?;
    let options = lengths.get(&offset(p, "slot_buffer")?.checked_sub(base)?)?;
    let [Effect::Compare(a, b, 32)] = cmp.effects.as_slice() else {
        return None;
    };
    if reg(a, 32)? != index || reg(b, 32)? != end {
        return None;
    }
    let [Effect::Set(stop, 32, Expr::Select(c, l, r))] = sel.effects.as_slice() else {
        return None;
    };
    if !matches!(**c, Expr::Condition("u>")) || reg(l, 32)? != index || reg(r, 32)? != end {
        return None;
    }
    let regs = [index, end, stop.as_str()];
    if regs.iter().collect::<BTreeSet<_>>().len() != 3
        || !regs.iter().all(|r| Abi::Arm64.preserved(r))
    {
        return None;
    }
    let safe = |i: &Inst| {
        i.effects
            .iter()
            .all(|e| matches!(e,Effect::Set(dst,..) if !regs.contains(&dst.as_str())))
    };
    if !middle
        .iter()
        .all(|i| matches!(i.flow, Flow::Next) && safe(i))
    {
        return None;
    }
    let [test, exit] = head.instructions.as_slice() else {
        return None;
    };
    if !matches!(test.effects.as_slice(),[Effect::Compare(a,b,64)] if reg(a,64)==Some(stop) && reg(b,64)==Some(index))
        || !matches!(exit.flow,Flow::If(Expr::Condition("=="),t) if t!=guard.address && exit.next==guard.address)
    {
        return None;
    }
    let [prefix @ .., test, skip] = guard.instructions.as_slice() else {
        return None;
    };
    if !prefix
        .iter()
        .all(|i| matches!(i.flow, Flow::Next) && safe(i))
        || !matches!(skip.flow,Flow::If(Expr::Condition("u>"),t) if t==step.address && skip.next==body.address)
    {
        return None;
    }
    let [Effect::Compare(a, Expr::Imm(tag), 32)] = test.effects.as_slice() else {
        return None;
    };
    if reg(a, 32)? != end || *tag < 0 {
        return None;
    }
    let high = options
        .iter()
        .copied()
        .filter(|&x| i64::from(x) <= *tag)
        .max()?
        .checked_sub(1)?;
    let [load] = body.instructions.as_slice() else {
        return None;
    };
    let (_, Expr::Binary("+", _, idx)) = byte(load)? else {
        return None;
    };
    if !safe(load) || reg(idx, 64)? != index {
        return None;
    }
    let [branch] = back.instructions.as_slice() else {
        return None;
    };
    if !matches!(branch.flow,Flow::Jump(t) if t==head.address) {
        return None;
    }
    let mut inc = false;
    for i in &step.instructions {
        if matches!(i.effects.as_slice(),[Effect::Set(dst,64,v)] if dst==index && offset(v,index)==Some(1))
        {
            if inc {
                return None;
            }
            inc = true;
        } else if !safe(i) || !matches!(i.flow, Flow::Next | Flow::If(..) | Flow::Call(Some(_))) {
            return None;
        }
    }
    if !inc {
        return None;
    }
    for b in &g.blocks {
        for &to in &b.successors {
            let from = b.address;
            if (head.address..=back.address).contains(&to)
                && ![
                    (pre.address, head.address),
                    (head.address, guard.address),
                    (guard.address, body.address),
                    (guard.address, step.address),
                    (body.address, step.address),
                    (step.address, back.address),
                    (back.address, head.address),
                ]
                .contains(&(from, to))
            {
                return None;
            }
        }
    }
    Some((load.address, index.to_owned(), i64::from(high)))
}
