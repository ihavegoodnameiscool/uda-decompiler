//! Track an encoded local pointer through publication and register kills.
//! Never use this proof to turn an encoded word into a memory address.
use super::*;

pub(super) fn published(
    g: &Graph,
    block: &Block,
    pos: usize,
    reg: &str,
    calls: &[CallInputs],
) -> Option<()> {
    let mut todo = vec![(
        block.address,
        pos + 1,
        BTreeSet::from([reg.to_owned()]),
        false,
    )];
    let mut seen = BTreeSet::new();
    let mut fuel = 256usize;
    let mut published = false;
    while let Some((pc, start, mut live, mut used)) = todo.pop() {
        if !seen.insert((pc, start, live.clone(), used)) {
            continue;
        }
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        let mut killed = false;
        for i in &b.instructions[start..] {
            fuel = fuel.checked_sub(1)?;
            let refs = |v: &Expr| live.iter().any(|r| references(v, r));
            if used
                && matches!(i.flow, Flow::Call(Some(_)) | Flow::Return)
                && i.indirect.is_none()
                && i.effects.is_empty()
            {
                let ends = if matches!(i.flow, Flow::Return) {
                    live.iter()
                        .all(|r| !Abi::Arm64.preserved(r) && r != "x0" && r != "x1")
                } else {
                    // Keep real operands. A shorter hinted signature cannot
                    // kill an argument by itself. Require an independent
                    // read mask, or a volatile non-argument scratch register.
                    arguments::at(calls, i.address).is_some_and(|s| {
                        !s.partial
                            && !i.tlv
                            && s.machine_inputs.is_empty()
                            && s.machine_outputs.is_empty()
                            && live.iter().all(|r| {
                                let arg = crate::render::arg(Abi::Arm64, r);
                                if arg != 0 {
                                    return s.unread & arg != 0
                                        || s.site_evidence.is_none()
                                            && s.arguments
                                                .iter()
                                                .flatten()
                                                .any(|a| a.register == r);
                                }
                                r.strip_prefix('x')
                                    .and_then(|n| n.parse::<u8>().ok())
                                    .is_some_and(|n| (9..=17).contains(&n))
                            })
                    })
                };
                if ends {
                    killed = true;
                    break;
                }
            }
            if i.indirect.is_some()
                || matches!(
                    i.flow,
                    Flow::Call(_) | Flow::Tail(_) | Flow::Indirect | Flow::Return
                )
                || matches!(&i.flow,Flow::If(c,_) if refs(c))
                || matches!(&i.flow,Flow::Switch(t) if refs(&t.index))
            {
                return None;
            }
            for e in &i.effects {
                let refs = |v: &Expr| live.iter().any(|r| references(v, r));
                match e {
                    Effect::Set(dst, 64, v)
                        if refs(v)
                            && !used
                            && live
                                .iter()
                                .any(|r| offset(v, r).is_some_and(|k| (0..16).contains(&k))) =>
                    {
                        if i.effects.len() != 1 {
                            return None;
                        }
                        live.insert(dst.clone());
                    }
                    Effect::Set(dst, _, v) if !refs(v) => {
                        live.remove(dst);
                        if live.is_empty() {
                            killed = true;
                            break;
                        }
                    }
                    Effect::Store(_, p, v) | Effect::Compare(p, v, _) if !refs(p) && !refs(v) => {}
                    Effect::Ordered(_, op)
                        if op.kind == crate::Access::CompareExchange
                            && op.bits == 64
                            && matches!(op.operands.as_slice(),[p,expected,Expr::Reg(v,64)] if live.contains(v) && !refs(p) && !refs(expected)) =>
                    {
                        used = true;
                        published = true;
                    }
                    Effect::Ordered(dst, op) if !op.operands.iter().any(refs) => {
                        if let Some(r) = dst {
                            live.remove(r);
                        }
                        if live.is_empty() {
                            killed = true;
                            break;
                        }
                    }
                    Effect::ZeroTest(v, _) | Effect::WriteNzcv(v) if !refs(v) => {}
                    Effect::UnknownFlags => {}
                    _ => return None,
                }
            }
            if killed {
                break;
            }
        }
        if !killed {
            for &to in &b.successors {
                todo.push((to, 0, live.clone(), used));
            }
        }
    }
    published.then_some(())
}

// After a packed argument record is reused as output, its old pointer
// words need not be intact. Only allow the final copy-out: reads from
// fixed locals, tests, and stores to locals or the same output register.
// No loaded word may become an address, even through a later reload.
pub(super) fn copy_out(
    g: &Graph,
    code: &BTreeMap<u64, Inst>,
    b: &Block,
    start: usize,
) -> Option<()> {
    let mut work = vec![(b, start)];
    let mut seen = BTreeSet::new();
    let mut fuel = 64usize;
    let mut output = false;
    while let Some((block, n)) = work.pop() {
        if !seen.insert((block.address, n)) {
            continue;
        }
        for inst in block.instructions.get(n..)? {
            fuel = fuel.checked_sub(1)?;
            let i = code.get(&inst.address)?;
            if !matches!(
                i.flow,
                Flow::Next | Flow::Return | Flow::If(..) | Flow::Jump(_)
            ) || i.indirect.is_some()
            {
                return None;
            }
            for e in &i.effects {
                match e {
                    Effect::Set(dst, _, Expr::Unary(op, p))
                        if dst != "x0"
                            && !Abi::Arm64.preserved(dst)
                            && op.starts_with("load")
                            && offset(p, "slot_buffer").is_some() => {}
                    Effect::Set(dst, 64, Expr::Reg(src, 64))
                        if dst == "x0"
                            && Abi::Arm64.preserved(src)
                            && src != "sp"
                            && src != "x29" => {}
                    Effect::Set(dst, _, Expr::Imm(_)) if dst != "x0" => {}
                    Effect::Set(dst, _, Expr::Unary(op, v))
                        if dst != "x0" && op == "~" && matches!(**v, Expr::Imm(_)) => {}
                    Effect::Store(_, p, Expr::Imm(_) | Expr::Reg(..))
                        if offset(p, "slot_buffer").is_some() => {}
                    Effect::Store(_, p, Expr::Imm(_) | Expr::Reg(..))
                        if offset(p, "x0").is_some() =>
                    {
                        output = true
                    }
                    Effect::ZeroTest(Expr::Binary("+" | "-", l, r), _)
                        if matches!((&**l, &**r), (Expr::Reg(..), Expr::Imm(_))) => {}
                    Effect::Compare(Expr::Reg(..), Expr::Imm(_), _) | Effect::UnknownFlags => {}
                    _ => return None,
                }
            }
        }
        if block.successors.is_empty() && !matches!(block.instructions.last()?.flow, Flow::Return) {
            return None;
        }
        for &pc in &block.successors {
            if pc <= block.address {
                return None;
            }
            work.push((
                &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?],
                0,
            ));
        }
    }
    output.then_some(())
}
