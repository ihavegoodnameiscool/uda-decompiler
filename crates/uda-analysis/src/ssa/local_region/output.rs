//! A non-leaf callee can park its incoming result address in a saved
//! register while making calls with a different X8. Prove an access
//! ceiling only. Holes and conditional stores remain real memory.
use super::*;

pub(super) fn saved_result(g: &Graph) -> Option<i64> {
    checked_result(g, None)
}

pub(crate) fn checked_result(g: &Graph, callback: Option<u64>) -> Option<i64> {
    bounded(g, callback, None)
}

// Some functions leave the incoming pointer in x8 while a saved copy
// is live. Only cross a call if its incoming x8 is independently unused.
pub(crate) fn nested(g: &Graph, session: &Session<'_, '_>) -> Option<i64> {
    if !g.warnings.is_empty() || g.calls.is_empty() {
        return None;
    }
    bounded(g, None, Some(session))
}

fn bounded(g: &Graph, callback: Option<u64>, session: Option<&Session<'_, '_>>) -> Option<i64> {
    let entry = g.blocks.first()?;
    let (layout, setup) = Region::parse(&entry.instructions)
        .or_else(|| Region::parse_layout(&entry.instructions, true, false))?;
    // Keep distinct paths when the pointer is parked only on the slow
    // path. After a call x8 may still alias the buffer, but it cannot be
    // dereferenced until an explicit reload from a saved copy.
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Lifetime {
        Live,
        Clobbered,
        Replaced,
    }
    use Lifetime::*;
    let mut budget = 2048;
    let mut fuel = g.count().saturating_mul(8);
    let ranges = std::cell::OnceCell::new();
    let mut checked_targets = BTreeMap::new();
    let mut calls = BTreeMap::new();
    let mut limit = 0;
    let mut incoming = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut todo = vec![(g.function.address, Live, None::<&str>)];
    while let Some((pc, mut state, mut saved)) = todo.pop() {
        if !incoming.insert((pc, state, saved)) {
            continue;
        }
        visited.insert(pc);
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        fuel = fuel.checked_sub(b.instructions.len())?;
        let start = if pc == g.function.address {
            setup + 1
        } else {
            0
        };
        let end = match b.instructions.last()?.flow {
            Flow::Return => layout.epilogue(&b.instructions)?,
            // A matched tail epilogue restores the parked register.
            // Require independent evidence that the successor cannot
            // consume an unreplaced x8, even on a cold path.
            Flow::Tail(t) => {
                let session = session?;
                if !*checked_targets
                    .entry(t)
                    .or_insert_with(|| ignores_x8(session, t, &mut budget, 0))
                {
                    return None;
                }
                layout.epilogue(&b.instructions)?
            }
            _ => b.instructions.len(),
        };
        for i in b.instructions.get(start..end)? {
            let aliases = |v: &Expr| {
                saved.is_some_and(|r| references(v, r))
                    || (state != Replaced && references(v, "x8"))
            };
            if let Some(v) = &i.indirect
                && (callback != Some(i.address) || aliases(v))
            {
                return None;
            }
            if let Flow::If(c, _) = &i.flow
                && aliases(c)
            {
                return None;
            }
            // Copies must be independent instructions, never one part of
            // a multi-register transfer with simultaneous old operands.
            if matches!(i.flow, Flow::Next)
                && let [Effect::Set(dst, 64, Expr::Reg(src, 64))] = i.effects.as_slice()
            {
                if state == Live
                    && src == "x8"
                    && saved.is_none()
                    && dst != "x29"
                    && dst != "x30"
                    && layout.saved.values().any(|r| r == dst)
                {
                    saved = Some(dst.as_str());
                    continue;
                }
                if state == Clobbered && dst == "x8" && saved == Some(src.as_str()) {
                    state = Live;
                    continue;
                }
            }
            let mut replaced = false;
            for e in &i.effects {
                match e {
                    Effect::Set(r, _, v)
                        if r != "sp" && saved != Some(r.as_str()) && !aliases(v) =>
                    {
                        replaced |= r == "x8"
                    }
                    // A read of a fixed output field also contributes
                    // to the access ceiling. Keep this separate from the
                    // proof of initialisation used by scalar promotion.
                    Effect::Set(dst, _, Expr::Unary(op, p))
                        if session.is_some()
                            && op.starts_with("load")
                            && aliases(p)
                            && dst != "sp"
                            && dst != "x8"
                            && saved != Some(dst.as_str()) =>
                    {
                        let bits = op.strip_prefix("load")?.parse::<u8>().ok()?;
                        let reg = if state == Live && references(p, "x8") {
                            "x8"
                        } else {
                            saved?
                        };
                        let start = offset(p, reg)?;
                        if start < 0 || bits == 0 {
                            return None;
                        }
                        limit = limit.max(start.checked_add(i64::from(bits.div_ceil(8)))?);
                    }
                    Effect::Store(w, p, v) if !aliases(v) => {
                        if aliases(p) {
                            let reg = if references(p, "x8") && state == Live {
                                "x8"
                            } else {
                                saved?
                            };
                            let (lo, hi) = if let Some(k) = offset(p, reg) {
                                (k, k)
                            } else {
                                let Expr::Binary("+", base, index) = p else {
                                    return None;
                                };
                                if i.effects.len() != 1
                                    || aliases(index)
                                    || offset(base, reg) != Some(0)
                                {
                                    return None;
                                }
                                let bounds = ranges.get_or_init(|| {
                                    let code = g
                                        .blocks
                                        .iter()
                                        .flat_map(|b| &b.instructions)
                                        .map(|i| (i.address, i.clone()))
                                        .collect();
                                    ranges::Bounds::compute(g, &code)
                                });
                                bounds
                                    .as_ref()?
                                    .delta(i.address, p, reg, &BTreeMap::new())?
                            };
                            if lo < 0 {
                                return None;
                            }
                            limit = limit.max(hi.checked_add(i64::from(w.div_ceil(8)))?);
                        }
                    }
                    Effect::Compare(a, b, _) if !aliases(a) && !aliases(b) => {}
                    Effect::ZeroTest(v, _) | Effect::WriteNzcv(v) if !aliases(v) => {}
                    // Atomic accesses on unrelated storage do not extend
                    // the result. Reject address or data aliases, including
                    // overwriting the register holding the saved result.
                    Effect::Ordered(dst, op)
                        if !op.operands.iter().any(aliases)
                            && dst
                                .as_ref()
                                .is_none_or(|r| r != "sp" && saved != Some(r.as_str())) =>
                    {
                        replaced |= dst.as_deref() == Some("x8");
                    }
                    Effect::UnknownFlags => {}
                    _ => return None,
                }
            }
            if replaced {
                state = Replaced;
            }
            match i.flow {
                Flow::Next | Flow::Jump(_) | Flow::If(..) => {}
                Flow::Call(Some(t)) if i.indirect.is_none() => {
                    if !i.no_return
                        && calls
                            .insert(i.address, state == Live)
                            .is_some_and(|old| old != (state == Live))
                    {
                        return None;
                    }
                    if state != Replaced {
                        let session = session?;
                        if !*checked_targets
                            .entry(t)
                            .or_insert_with(|| ignores_x8(session, t, &mut budget, 0))
                        {
                            return None;
                        }
                        state = Clobbered;
                    }
                }
                Flow::Call(None)
                    if callback == Some(i.address) && i.indirect.is_some() && state == Replaced => {
                }
                _ => return None,
            }
        }
        for &to in &b.successors {
            if to == g.function.address {
                return None;
            }
            todo.push((to, state, saved));
        }
    }
    (limit > 0 && visited.len() == g.blocks.len()).then_some(limit)
}

// Stop each path at the first full definition. A call is not a
// definition here, because the callee may leave x8 unchanged.
fn ignores_x8(session: &Session<'_, '_>, t: u64, budget: &mut usize, depth: usize) -> bool {
    if session.is_import(t) {
        return session
            .known_signature(t)
            .is_some_and(|sig| !sig.variadic && sig.parameters.len() <= 8);
    }
    if depth >= 4 || *budget == 0 {
        return false;
    }
    let Ok(g) = session.graph_limit(t, (*budget).min(512)) else {
        return false;
    };
    *budget = budget.saturating_sub(g.count().max(1));
    if !g.warnings.is_empty() {
        return false;
    }
    let mut seen = BTreeSet::new();
    let mut work = vec![t];
    'block: while let Some(pc) = work.pop() {
        if !seen.insert(pc) {
            continue;
        }
        let Ok(n) = g.blocks.binary_search_by_key(&pc, |b| b.address) else {
            return false;
        };
        let b = &g.blocks[n];
        for i in &b.instructions {
            if i.indirect.is_some() {
                return false;
            }
            let mut killed = false;
            let safe = |v: &Expr| !references(v, "x8");
            for e in &i.effects {
                match e {
                    Effect::Set(r, _, v) if safe(v) => killed |= r == "x8",
                    Effect::Compare(a, b, _) | Effect::Store(_, a, b) if safe(a) && safe(b) => {}
                    Effect::ZeroTest(v, _) | Effect::WriteNzcv(v) if safe(v) => {}
                    Effect::Ordered(dst, op) if op.operands.iter().all(safe) => {
                        killed |= dst.as_deref() == Some("x8")
                    }
                    Effect::UnknownFlags => {}
                    _ => return false,
                }
            }
            if killed {
                continue 'block;
            }
            match &i.flow {
                Flow::Next | Flow::Jump(_) | Flow::Return => {}
                Flow::If(c, _) if safe(c) => {}
                Flow::Call(Some(next)) | Flow::Tail(next)
                    if ignores_x8(session, *next, budget, depth + 1) => {}
                _ => return false,
            }
        }
        work.extend(&b.successors);
    }
    true
}

// A mixed return path can prevent inference of the hidden result
// convention. Retain an explicit frame argument in that case instead of
// deleting its setup as dead code.
pub(crate) fn possible_frame_input(session: &Session<'_, '_>, g: &Graph, pc: u64, t: u64) -> bool {
    let Some(b) = g
        .blocks
        .partition_point(|b| b.address <= pc)
        .checked_sub(1)
        .map(|i| &g.blocks[i])
    else {
        return false;
    };
    let Ok(n) = b.instructions.binary_search_by_key(&pc, |i| i.address) else {
        return false;
    };
    if n == 0
        || !matches!(b.instructions[n].flow, Flow::Call(Some(_)))
        || b.instructions[n].indirect.is_some()
    {
        return false;
    }
    let [Effect::Set(r, 64, v)] = b.instructions[n - 1].effects.as_slice() else {
        return false;
    };
    r == "x8"
        && (offset(v, "sp").is_some() || offset(v, "x29").is_some())
        && !ignores_x8(session, t, &mut 512, 0)
}
