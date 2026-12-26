use super::*;

// Group calls by the saved object that supplied the receiver pair and
// by method offset. A second load through a different base is unrelated.
fn receiver_key(g: &Graph, s: &CallInputs) -> Option<(String, bool, u64)> {
    let (b, n) = before(g, s.address)?;
    let slot = s.callback_load.as_ref()?;
    let [pc] = slot.instructions[..] else {
        return None;
    };
    let m = b.instructions[..n].iter().position(|i| i.address == pc)?;
    let pair = m.checked_sub(1)?;
    let [
        Effect::Set(d, 64, Expr::Unary(a, p)),
        Effect::Set(t, 64, Expr::Unary(c, q)),
    ] = b.instructions[pair].effects.as_slice()
    else {
        return None;
    };
    let Expr::Reg(base, 64) = &**p else {
        return None;
    };
    let Expr::Reg(target, 64) = b.instructions[n].indirect.as_ref()? else {
        return None;
    };
    if d != "x0"
        || a != "load64"
        || c != "load64"
        || frame::offset(q, base) != Some(8)
        || !load(&b.instructions[m], target, t, slot.offset.try_into().ok()?)
    {
        return None;
    }
    if saved(base) {
        return Some((base.clone(), false, slot.offset));
    }
    let prior = if pair == 0 {
        let mut parents = g
            .blocks
            .iter()
            .filter(|p| p.successors.contains(&b.address));
        let parent = parents.next()?;
        if parents.next().is_some() {
            return None;
        }
        let [.., prior, test] = parent.instructions.as_slice() else {
            return None;
        };
        if !test.effects.is_empty() || !matches!(test.flow, Flow::If(..)) {
            return None;
        }
        prior
    } else {
        &b.instructions[pair - 1]
    };
    let [Effect::Set(_, 64, Expr::Unary(_, p))] = prior.effects.as_slice() else {
        return None;
    };
    let Expr::Reg(r, 64) = &**p else { return None };
    (saved(r) && load(prior, base, r, 0)).then(|| (r.clone(), true, slot.offset))
}
impl Session<'_, '_> {
    pub(super) fn shared_methods(&self, g: &Graph, calls: &mut [CallInputs], fuel: &mut usize) {
        let mut witnesses = BTreeMap::new();
        for s in calls.iter().filter(|s| {
            !s.partial
                && s.target.is_none()
                && s.arguments
                    .as_ref()
                    .is_some_and(|args| args.len() == 3 && args[1].literal.is_some())
        }) {
            if let Some(key) = receiver_key(g, s) {
                *witnesses.entry(key).or_insert(0) += 1;
            }
        }
        for s in calls.iter_mut().filter(|s| open(s)) {
            if s.candidates.is_empty()
                && s.callback_setup == ["x0", "x1", "x2"]
                && s.possible.len() == 3
                && receiver_key(g, s).is_some_and(|k| witnesses.get(&k).is_some_and(|n| *n >= 2))
                && let Some((b, n)) = before(g, s.address)
            {
                let setup = if n == 5 {
                    let mut parents = g
                        .blocks
                        .iter()
                        .filter(|p| p.successors.contains(&b.address));
                    parents
                        .next()
                        .filter(|_| parents.next().is_none())
                        .map(|p| &p.instructions[..])
                } else {
                    None
                };
                let preserved = setup.is_some_and(|ins| {
                    ins.iter().fold(0u16, |mask, i| match i.effects.as_slice() {
                        [Effect::Set(r, 64, Expr::Reg(a, 64))] if saved(r) => {
                            mask | arg(self.abi, a)
                        }
                        _ => mask,
                    }) & 0xf8
                        == 0xf8
                });
                let clean = b.instructions[..n]
                    .iter()
                    .rev()
                    .take_while(|i| matches!(i.flow, Flow::Next))
                    .flat_map(|i| &i.effects)
                    .all(|e| matches!(e, Effect::Set(..)));
                let private_word = reused_word(b, n).is_some();
                if self.paired_slice(g, s)
                    && ssa::local_region::entry_layout(g).is_some_and(|l| l.released)
                    && ((clean && (s.excluded.len() == 5 || preserved)) || private_word)
                {
                    s.accept_callback("inferred repeated paired receiver and literal slice");
                } else if s.clean_callback
                    && s.excluded.len() == 5
                    && parallel_tables(b, n).is_some()
                {
                    s.accept_callback(
                        "inferred repeated receiver and parallel indexed slice tables",
                    );
                }
            }
            if s.clean_callback
                && s.callback_setup == ["x0", "x1", "x2"]
                && s.excluded.len() == 5
                && s.possible.len() == 3
            {
                if self.result_adapter(g, s, fuel).is_some() {
                    // The thunk replaces X2 before use. Only X0, X1 and
                    // the explicitly prepared X8 reach its tail call.
                    s.possible.pop();
                    s.machine_inputs.push("x8".into());
                    s.accept_callback("inferred callback with forwarded X8 storage");
                } else if (2..=8).contains(&s.candidates.len())
                    && s.possible[1].literal.as_ref().is_some_and(|l| {
                        !l.wide && s.possible[2].value == Some(l.text.len() as u64)
                    })
                    && s.candidates.iter().all(|&t| {
                        let Some(rest) = fuel.checked_sub(128) else {
                            return false;
                        };
                        *fuel = rest;
                        let Ok(child) = self.graph_limit(t, 128) else {
                            return false;
                        };
                        let r = reads(&child, self.abi, false);
                        r.observed == 7
                            && r.unsupported == 0
                            && child.warnings.is_empty()
                            && ssa::local_region::entry_layout(&child).is_some_and(|l| l.released)
                    })
                {
                    s.accept_callback("inferred immutable slice corroborated by candidate reads");
                }
            }
        }
    }

    fn result_adapter(&self, g: &Graph, s: &CallInputs, fuel: &mut usize) -> Option<()> {
        let [target] = s.candidates[..] else {
            return None;
        };
        let (b, n) = before(g, s.address)?;
        let [out, a, b1, c] = b.instructions.get(n.checked_sub(4)?..n)? else {
            return None;
        };
        if !saved(&copy(out, "x8")?)
            || !saved(&copy(a, "x0")?)
            || !saved(&copy(b1, "x1")?)
            || !saved(&copy(c, "x2")?)
        {
            return None;
        }
        *fuel = fuel.checked_sub(256)?;
        let child = self.graph_limit(target, 8).ok()?;
        let [block] = child.blocks.as_slice() else {
            return None;
        };
        let [ctx, forward, tail] = block.instructions.as_slice() else {
            return None;
        };
        let Flow::Tail(t) = tail.flow else {
            return None;
        };
        if !load(ctx, "x2", "x0", 0) || copy(forward, "x0")? != "x8" || tail.indirect.is_some() {
            return None;
        }
        let inner = self.graph_limit(t, 248).ok()?;
        let r = reads(&inner, self.abi, false);
        (r.observed == 7
            && r.unsupported == 0
            && inner
                .warnings
                .iter()
                .all(|w| w.starts_with("unresolved indirect call"))
            && r.uncertain & !7 == 0
            && ssa::local_region::isolated_entry(&inner, 0).is_some())
        .then_some(())
    }
}
fn parallel_tables(b: &Block, n: usize) -> Option<()> {
    let [a, b, c, d, e, f, _, _] = b.instructions.get(n.checked_sub(8)?..n)? else {
        return None;
    };
    let index = |start: &Inst, add: &Inst, i: &Inst, dst: &str| -> Option<Expr> {
        let [Effect::Set(base, 64, Expr::Imm(_))] = start.effects.as_slice() else {
            return None;
        };
        let [Effect::Set(r, 64, v)] = add.effects.as_slice() else {
            return None;
        };
        let [Effect::Set(x, 64, Expr::Unary(op, p))] = i.effects.as_slice() else {
            return None;
        };
        let Expr::Binary("+", origin, index) = &**p else {
            return None;
        };
        (x == dst
            && op == "load64"
            && r == base
            && arg(Abi::Arm64, r) == 0
            && frame::offset(v, r).is_some()
            && frame::offset(origin, r) == Some(0)
            && matches!(&**index,Expr::Binary("<<",_,k) if **k==Expr::Imm(3)))
        .then(|| (**index).clone())
    };
    let key = index(a, b, c, "x2")?;
    (key == index(d, e, f, "x1")? && !frame::references(&key, "x2")).then_some(())
}
