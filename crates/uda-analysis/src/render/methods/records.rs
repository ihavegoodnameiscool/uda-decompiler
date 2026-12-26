use super::*;

// Two alternatives for the same saved receiver. One passes a checked
// byte count and frame buffer, the other reuses a complete direct call's
// descriptor and argument record. Require both before inferring either.
pub(super) fn buffered_alternatives(g: &Graph, calls: &[CallInputs]) -> Option<[usize; 2]> {
    let mut indices = calls.iter().enumerate().filter(|(_, s)| open(s));
    let (a, record) = indices.next()?;
    let (b, bytes) = indices.next()?;
    if indices.next().is_some()
        || ![record, bytes].iter().all(|s| {
            s.candidates.is_empty()
                && s.callback_setup == ["x0", "x1", "x2"]
                && s.possible.len() == 3
                && s.excluded == ["x3", "x4", "x5", "x6", "x7"]
        })
    {
        return None;
    }
    let layout = ssa::local_region::entry_layout(g)?;
    if !layout.released {
        return None;
    }
    let (path, n) = before(g, bytes.address)?;
    let [method, ptr, arg, invoke] = path.instructions.get(..=n)? else {
        return None;
    };
    let Expr::Reg(target, 64) = invoke.indirect.as_ref()? else {
        return None;
    };
    let data = copy(arg, "x0")?;
    let [Effect::Set(_, 64, Expr::Unary(_, p))] = method.effects.as_slice() else {
        return None;
    };
    let Expr::Binary("+", base, _) = &**p else {
        return None;
    };
    let Expr::Reg(table, 64) = &**base else {
        return None;
    };
    let [Effect::Set(v, 64, addr)] = ptr.effects.as_slice() else {
        return None;
    };
    let start = frame::offset(addr, "sp")?;
    let k = bytes.callback_load.as_ref()?.offset;
    if !saved(table)
        || !saved(&data)
        || table == &data
        || !shared_pair(g, &data, table, [record.address, bytes.address])
        || !load(method, target, table, k.try_into().ok()?)
        || v != "x1"
        || start < 0
        || k.checked_add(16)? != record.callback_load.as_ref()?.offset
    {
        return None;
    }
    let mut parents = g
        .blocks
        .iter()
        .filter(|p| p.successors.contains(&path.address));
    let parent = parents.next()?;
    let [.., count, cmp, guard] = parent.instructions.as_slice() else {
        return None;
    };
    let [Effect::Compare(Expr::Reg(r, 64), Expr::Imm(bound), _)] = cmp.effects.as_slice() else {
        return None;
    };
    if parents.next().is_some()
        || r != "x2"
        || *bound <= 1
        || start.checked_add(*bound - 1)? > layout.local_bytes
        || !matches!(guard.flow,Flow::If(Expr::Condition("u>="),t) if t!=path.address&&guard.next==path.address)
        || !matches!(count.effects.as_slice(),[Effect::Set(d,64,Expr::Unary(op,p))] if d=="x2"&&op=="load64"&&frame::offset(p,"x29").is_some())
    {
        return None;
    }
    let (arm, m) = before(g, record.address)?;
    let [.., rec, receiver, call] = arm.instructions.get(..=m)? else {
        return None;
    };
    let Expr::Reg(dst, 64) = call.indirect.as_ref()? else {
        return None;
    };
    let [source] = record.callback_load.as_ref()?.instructions[..] else {
        return None;
    };
    let def = arm.instructions.iter().find(|i| i.address == source)?;
    if !load(def, dst, table, (k + 16).try_into().ok()?) || copy(receiver, "x0")? != data {
        return None;
    }
    let [Effect::Set(d, 64, addr)] = rec.effects.as_slice() else {
        return None;
    };
    if d != "x2" || frame::offset(addr, "x29")? >= 0 {
        return None;
    }
    let desc = record.possible[1].value?;
    for s in calls
        .iter()
        .filter(|s| s.target.is_some() && !s.partial && s.address < record.address)
    {
        let Some([_, arg, context]) = s.arguments.as_deref() else {
            continue;
        };
        let [Source::Write(pc)] = context.sources.as_slice() else {
            continue;
        };
        let (blk, j) = before(g, *pc)?;
        if arg.value == Some(desc)
            && matches!(blk.instructions[j].effects.as_slice(),[Effect::Set(r,64,v)] if r=="x2"&&v==addr)
        {
            return Some([a, b]);
        }
    }
    None
}

// Match a register holding a freshly assembled record by the actual
// byte positions stored. Preserve the stores, even when two branches
// supply the same record to different callees.
fn stores(body: &[Inst], start: i64) -> Option<Vec<(i64, u8)>> {
    let mut fields = Vec::new();
    for i in body {
        for e in &i.effects {
            match e {
                Effect::Store(w, p, _) => {
                    let k = frame::offset(p, "sp")?.checked_sub(start)?;
                    if k < 0 {
                        return None;
                    }
                    fields.push((k, *w));
                }
                Effect::Set(..) => {}
                _ => return None,
            }
        }
    }
    Some(fields)
}
pub(super) fn parallel_record(g: &Graph, s: &CallInputs) -> Option<()> {
    if s.callback_setup != ["x0", "x1"]
        || s.excluded.len() != 6
        || s.possible.len() != 2
        || callbacks::paired_receiver(g, s).is_none()
    {
        return None;
    }
    let (b, n) = before(g, s.address)?;
    let [Effect::Set(d, 64, v)] = b.instructions.get(n.checked_sub(1)?)?.effects.as_slice() else {
        return None;
    };
    let start = frame::offset(v, "sp")?;
    // A terminal function can have no returning epilogue. Only
    // establish the live allocation here, never elide a store.
    let (local, end) = ssa::local_region::allocation(g)?;
    if d != "x1"
        || start < 8
        || start.checked_add(26)? > local
        || g.blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter(|i| i.address > end || i.address < g.function.address)
            .flat_map(|i| &i.effects)
            .any(|e| matches!(e,Effect::Set(r,..) if r=="sp"))
    {
        return None;
    }
    let i = b.instructions[..n]
        .iter()
        .rposition(|i| matches!(i.flow, Flow::Call(Some(_))))?;
    let fields = stores(&b.instructions[i + 1..n], start)?;
    if fields != [(0, 64), (8, 64), (16, 64), (24, 8), (25, 8)] {
        return None;
    }
    let mut parents = g
        .blocks
        .iter()
        .filter(|p| p.successors.contains(&b.address));
    let parent = parents.next()?;
    if parents.next().is_some() || parent.successors.len() != 2 {
        return None;
    }
    let other = *parent.successors.iter().find(|&&k| k != b.address)?;
    let alt = g.blocks.iter().find(|p| p.address == other)?;
    let setup = alt.instructions.get(..i + 8)?;
    let (Flow::Call(Some(x)), Flow::Call(Some(y))) = (&b.instructions[i].flow, &setup[i].flow)
    else {
        return None;
    };
    if x != y
        || !matches!(setup[i + 7].flow, Flow::Call(Some(_)))
        || !matches!(setup[i+6].effects.as_slice(),[Effect::Set(r,64,addr)] if r=="x0"&&addr==v)
        || stores(&setup[i + 1..i + 6], start)? != fields
    {
        return None;
    }
    Some(())
}

pub(super) fn copied_context(g: &Graph, s: &CallInputs) -> Option<()> {
    if !s.possible.iter().map(|p| p.register).eq(["x0", "x1", "x2"]) || s.excluded.len() != 5 {
        return None;
    }
    let (b, n) = before(g, s.address)?;
    let [
        pair,
        context,
        save,
        base,
        wide,
        write,
        last,
        tail,
        method,
        addr,
        call,
    ] = b.instructions.get(n.checked_sub(10)?..=n)?
    else {
        return None;
    };
    let [
        Effect::Set(d, 64, Expr::Unary(a, p)),
        Effect::Set(t, 64, Expr::Unary(c, q)),
    ] = pair.effects.as_slice()
    else {
        return None;
    };
    let Expr::Reg(target, 64) = call.indirect.as_ref()? else {
        return None;
    };
    let [Effect::Set(_, 64, Expr::Unary(_, object))] = context.effects.as_slice() else {
        return None;
    };
    let Expr::Reg(owner, 64) = &**object else {
        return None;
    };
    let [Effect::Set(tmp, 64, local)] = base.effects.as_slice() else {
        return None;
    };
    let start = frame::offset(local, "sp")?;
    let layout = ssa::local_region::entry_layout(g)?;
    if !saved(owner)
        || [tmp, t, target]
            .iter()
            .any(|r| matches!(r.as_str(), "x0" | "x1"))
        || tmp == t
        || target == tmp
        || target == "x2"
        || d != "x0"
        || a != "load64"
        || c != "load64"
        || frame::offset(p, owner) != Some(8)
        || frame::offset(q, owner) != Some(16)
        || !load(context, "x1", owner, 0)
        || !load(
            method,
            target,
            t,
            s.callback_load.as_ref()?.offset.try_into().ok()?,
        )
        || start < 8
        || !layout.released
        || start.checked_add(32)? > layout.local_bytes
        || !matches!(save.effects.as_slice(),[Effect::Store(64,p,Expr::Reg(x,64))] if x=="x1"&&p==local)
        || !matches!(addr.effects.as_slice(),[Effect::Set(r,64,p)] if r=="x2"&&frame::offset(p,tmp)==Some(8))
    {
        return None;
    }
    let [Effect::Set(vec, 128, Expr::Unary(op, src))] = wide.effects.as_slice() else {
        return None;
    };
    let Expr::Reg(from, 64) = &**src else {
        return None;
    };
    let [Effect::Set(word, 64, _)] = last.effects.as_slice() else {
        return None;
    };
    if op != "load128"
        || !saved(from)
        || !load(last, word, from, 16)
        || matches!(word.as_str(), "x0" | "x1")
        || tmp == from
        || t == from
        || word == tmp
        || word == t
        || !matches!(write.effects.as_slice(),[Effect::Store(128,p,Expr::Reg(v,128))] if v==vec&&frame::offset(p,"sp")==Some(start+8))
        || !matches!(tail.effects.as_slice(),[Effect::Store(64,p,Expr::Reg(v,64))] if v==word&&frame::offset(p,"sp")==Some(start+24))
    {
        return None;
    }
    Some(())
}

// A narrow value surviving a method call is used by address in the
// following call and reloaded afterwards. No intervening writes to it.
pub(super) fn reused_word(b: &Block, n: usize) -> Option<()> {
    let [spill, setup @ ..] = b.instructions.get(n.checked_sub(6)?..n)? else {
        return None;
    };
    if !matches!(spill.effects.as_slice(),[Effect::Store(32,p,_)] if frame::offset(p,"sp")==Some(0))
        || !setup.iter().all(|i| {
            matches!(i.flow, Flow::Next) && i.effects.iter().all(|e| matches!(e, Effect::Set(..)))
        })
    {
        return None;
    }
    let rest = b.instructions.get(n + 1..)?;
    let j = rest
        .iter()
        .take(16)
        .position(|i| !matches!(i.flow, Flow::Next))?;
    if !matches!(rest[j].flow, Flow::Call(Some(_))) {
        return None;
    }
    let mut passed = false;
    for e in rest[..j].iter().flat_map(|i| &i.effects) {
        match e {
            Effect::Set(r, 64, v) if r == "x3" => passed = frame::offset(v, "sp") == Some(0),
            Effect::Set(r, ..) if r != "x3" && r != "sp" => {}
            Effect::Store(_, p, _) if frame::offset(p, "sp")? >= 8 => {}
            _ => return None,
        }
    }
    let reload = rest.get(j + 1..)?.iter().take(6).find(|i| {
        !matches!(i.flow, Flow::Next)
            || i.effects
                .iter()
                .any(|e| !matches!(e,Effect::Set(d,..) if d!="x0"&&d!="sp"))
    })?;
    (passed&&matches!(reload.effects.as_slice(),[Effect::Set(d,32,Expr::Unary(op,p))] if d=="x0"&&op=="load32"&&frame::offset(p,"sp")==Some(0))).then_some(())
}

// A first record invocation may precede all clobbers. Cross-check the
// receiver pair and local address against later complete invocations.
fn record_call(g: &Graph, s: &CallInputs) -> Option<(u64, i64)> {
    let t = s.target?;
    if !s
        .arguments
        .as_ref()?
        .iter()
        .map(|a| a.register)
        .eq(["x0", "x1", "x2", "x3"])
        || !s.stack_arguments.is_empty()
        || s.fixed_stack_slots != 0
        || s.prototype.is_some()
        || s.arguments.as_ref()?[2].value.is_none()
    {
        return None;
    }
    let (b, n) = before(g, s.address)?;
    let [pair, _, _, addr] = b.instructions.get(n.checked_sub(4)?..n)? else {
        return None;
    };
    let [
        Effect::Set(a, 64, Expr::Unary(x, p)),
        Effect::Set(c, 64, Expr::Unary(y, q)),
    ] = pair.effects.as_slice()
    else {
        return None;
    };
    let Expr::Reg(base, 64) = &**p else {
        return None;
    };
    let [Effect::Set(r, 64, v)] = addr.effects.as_slice() else {
        return None;
    };
    let off = frame::offset(v, "sp")?;
    if off < 8
        || a != "x0"
        || c != "x1"
        || x != "load64"
        || y != "load64"
        || frame::offset(q, base) != Some(8)
        || r != "x3"
    {
        return None;
    }
    Some((t, off))
}
pub(super) fn corroborate_records(g: &Graph, calls: &mut [CallInputs]) {
    let mut counts = BTreeMap::new();
    for s in calls
        .iter()
        .filter(|s| !s.partial && s.excluded == ["x4", "x5", "x6", "x7"])
    {
        if let Some(k) = record_call(g, s) {
            *counts.entry(k).or_insert(0) += 1;
        }
    }
    for s in calls.iter_mut().filter(|s| {
        s.partial_reason == Some("incomplete callee reads")
            && s.dispatch_candidate
            && s.possible.is_empty()
            && s.machine_inputs.is_empty()
    }) {
        let Some(key) = record_call(g, s) else {
            continue;
        };
        if counts.get(&key).copied().unwrap_or(0) < 3 {
            continue;
        }
        let Some((b, n)) = before(g, s.address) else {
            continue;
        };
        let mut parents = g
            .blocks
            .iter()
            .filter(|p| p.successors.contains(&b.address));
        let Some(parent) = parents.next() else {
            continue;
        };
        if parents.next().is_some()
            || stores(&b.instructions[..n], key.1) != Some(vec![(0, 64), (8, 64)])
        {
            continue;
        }
        let mut saved_inputs = 0;
        for i in &parent.instructions {
            if let [Effect::Set(d, 64, Expr::Reg(r, 64))] = i.effects.as_slice()
                && saved(d)
            {
                saved_inputs |= arg(Abi::Arm64, r);
            }
        }
        if saved_inputs & 0xf0 == 0xf0
            && parent
                .instructions
                .iter()
                .chain(&b.instructions[..n])
                .flat_map(|i| &i.effects)
                .all(|e| !matches!(e,Effect::Set(r,..) if arg(Abi::Arm64,r)>=16))
        {
            s.partial = false;
            s.partial_reason = None;
            s.site_evidence = Some("inferred from repeated receiver and local record arguments");
        }
    }
}

// Every incoming path must reach the same paired load before any
// redefinition of either saved register. Ignore unrelated exit restores.
fn shared_pair(g: &Graph, data: &str, table: &str, sites: [u64; 2]) -> bool {
    let mut todo = sites.to_vec();
    let mut seen = std::collections::BTreeSet::new();
    let mut source = None;
    while let Some(pc) = todo.pop() {
        if !seen.insert(pc) {
            continue;
        }
        let Some((block, n)) = before(g, pc) else {
            return false;
        };
        if let Some(i) = block.instructions[..=n].iter().rev().find(|i| {
            i.effects
                .iter()
                .any(|e| matches!(e, Effect::Set(r,_,_) if r==data || r==table))
        }) {
            let [
                Effect::Set(d, 64, Expr::Unary(a, p)),
                Effect::Set(t, 64, Expr::Unary(b, q)),
            ] = i.effects.as_slice()
            else {
                return false;
            };
            if d != data
                || t != table
                || a != "load64"
                || b != "load64"
                || !Abi::Arm64.args().iter().any(|r| {
                    frame::offset(p, r)
                        .and_then(|v| v.checked_add(8))
                        .is_some_and(|v| frame::offset(q, r) == Some(v))
                })
                || source
                    .replace(i.address)
                    .is_some_and(|old| old != i.address)
            {
                return false;
            }
        } else {
            if block.address == g.function.address {
                return false;
            }
            let count = todo.len();
            todo.extend(
                g.blocks
                    .iter()
                    .filter(|b| b.successors.contains(&block.address))
                    .filter_map(|b| b.instructions.last().map(|i| i.address)),
            );
            if count == todo.len() {
                return false;
            }
        }
    }
    source.is_some()
}
