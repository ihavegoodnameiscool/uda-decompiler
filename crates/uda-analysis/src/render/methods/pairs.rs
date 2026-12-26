use super::*;

// Keep only identities which agree on every path, including loop back
// edges. The starting pair must be loaded in the entry block. This avoids
// equating two executions of a load from a changing object in a loop.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Word {
    Input(u8),
    Data,
    Table,
    Method(i64),
}
#[derive(Clone, Default)]
struct State {
    regs: BTreeMap<String, Word>,
    slots: BTreeMap<i64, Word>,
}
impl State {
    fn meet(&mut self, other: &Self) -> bool {
        let n = self.regs.len() + self.slots.len();
        self.regs.retain(|k, v| other.regs.get(k) == Some(v));
        self.slots.retain(|k, v| other.slots.get(k) == Some(v));
        n != self.regs.len() + self.slots.len()
    }
    fn value(&self, v: &Expr) -> Option<Word> {
        match v {
            Expr::Reg(r, 64) => self.regs.get(r).copied(),
            Expr::Unary(op, p) if op == "load64" => {
                if let Some(k) = frame::offset(p, "sp") {
                    return self.slots.get(&k).copied();
                }
                self.regs.iter().find_map(|(r, w)| {
                    if *w != Word::Table {
                        return None;
                    }
                    let k = frame::offset(p, r)?;
                    (k >= 0 && k % 8 == 0).then_some(Word::Method(k))
                })
            }
            _ => None,
        }
    }
    fn step(&mut self, i: &Inst, entry: bool, limit: i64) -> Option<bool> {
        let pair = entry
            && matches!(i.effects.as_slice(),
            [Effect::Set(d,64,Expr::Unary(a,p)),Effect::Set(t,64,Expr::Unary(b,q))]
            if a=="load64"&&b=="load64"&&saved(d)&&saved(t)&&d!=t&&matches!(&**p,Expr::Reg(r,64)
                if matches!(self.regs.get(r),Some(Word::Input(_))) && frame::offset(q,r)==Some(8)));
        let mut writes = vec![];
        for (j, e) in i.effects.iter().enumerate() {
            match e {
                Effect::Set(r, w, v) => {
                    let fact = if pair {
                        Some(if j == 0 { Word::Data } else { Word::Table })
                    } else if *w == 64 {
                        self.value(v)
                    } else {
                        None
                    };
                    writes.push((r.clone(), fact));
                }
                Effect::Store(w, p, v) => {
                    if let Some(k) = frame::offset(p, "sp") {
                        let end = k.checked_add(i64::from(*w) / 8)?;
                        self.slots.retain(|s, _| *s >= end || *s + 8 <= k);
                        if *w == 64
                            && k >= 0
                            && k % 8 == 0
                            && end <= limit
                            && let Some(word) = self.value(v)
                        {
                            self.slots.insert(k, word);
                        }
                    } else {
                        self.slots.clear()
                    }
                }
                Effect::Opaque | Effect::Ordered(..) => return None,
                _ => {}
            }
        }
        for (r, fact) in writes {
            self.regs.remove(&r);
            if let Some(word) = fact {
                self.regs.insert(r, word);
            }
        }
        if matches!(i.flow, Flow::Call(_)) {
            self.regs.retain(|r, _| saved(r));
        }
        Some(pair)
    }
}

fn identities(g: &Graph) -> Option<BTreeMap<u64, State>> {
    let layout = ssa::local_region::entry_layout(g)?;
    if !layout.released {
        return None;
    }
    let (_, end) = ssa::local_region::allocation(g)?;
    let mut limit = layout.local_bytes;
    let mut pairs = 0;
    for i in g
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .filter(|i| i.address > end || i.address < g.function.address)
    {
        for e in &i.effects {
            match e {
                Effect::Set(d, _, v)
                    if d != "sp"
                        && d != "x29"
                        && !matches!(v,Expr::Unary(op,_) if op.starts_with("load")) =>
                {
                    if frame::references(v, "sp") {
                        limit = limit.min(frame::offset(v, "sp").unwrap_or(0));
                    }
                    if frame::references(v, "x29") {
                        limit = 0
                    }
                }
                Effect::Store(_, _, v)
                    if frame::references(v, "sp") || frame::references(v, "x29") =>
                {
                    limit = 0
                }
                _ => {}
            }
        }
    }
    let root = g.function.address;
    let mut initial = State::default();
    for (n, &r) in Abi::Arm64.args().iter().enumerate() {
        initial.regs.insert(r.into(), Word::Input(n as u8));
    }
    let mut incoming = BTreeMap::from([(root, initial)]);
    let mut sites = BTreeMap::new();
    let mut todo = VecDeque::from([root]);
    let mut fuel = g.count() * 12;
    while let Some(pc) = todo.pop_front() {
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        fuel = fuel.checked_sub(b.instructions.len())?;
        let mut state = incoming.get(&pc)?.clone();
        for i in &b.instructions {
            if pc == root && i.address <= end {
                continue;
            }
            if matches!(i.flow, Flow::Call(None)) {
                sites.insert(i.address, state.clone());
            }
            if state.step(i, pc == root, limit)? {
                pairs += 1;
            }
        }
        for &s in &b.successors {
            if let Some(old) = incoming.get_mut(&s) {
                if !old.meet(&state) {
                    continue;
                }
            } else {
                incoming.insert(s, state.clone());
            }
            todo.push_back(s);
        }
    }
    (pairs <= 1).then_some(sites)
}

// A character method emits matching delimiters and the scalar arm of
// a scratch result. Its sibling emits byte subranges from the same pair.
fn delimited(g: &Graph, calls: &mut [CallInputs], states: &BTreeMap<u64, State>) -> Option<()> {
    let mut chars = vec![];
    let mut spans = vec![];
    for (j, s) in calls.iter().enumerate().filter(|(_, s)| s.target.is_none()) {
        if !open(s) || !s.candidates.is_empty() {
            return None;
        }
        let st = states.get(&s.address)?;
        let (b, n) = before(g, s.address)?;
        let Expr::Reg(dst, 64) = b.instructions[n].indirect.as_ref()? else {
            return None;
        };
        if st.regs.get("x0") != Some(&Word::Data) {
            return None;
        }
        let Word::Method(slot) = *st.regs.get(dst)? else {
            return None;
        };
        match s.callback_setup.as_slice() {
            ["x0", "x1"] if s.clean_callback && s.possible.len() == 2 => chars.push((j, slot)),
            ["x0", "x1", "x2"] => {
                let [_, ptr, len, extra @ ..] = s.possible.as_slice() else {
                    return None;
                };
                let def = |a: &Argument| -> Option<(u64, &Expr)> {
                    let [Source::Write(pc)] = a.sources.as_slice() else {
                        return None;
                    };
                    let i = b.instructions[..n].iter().find(|i| i.address == *pc)?;
                    let [Effect::Set(d, 64, v)] = i.effects.as_slice() else {
                        return None;
                    };
                    (d == a.register).then_some((*pc, v))
                };
                let (ptr_pc, Expr::Binary("+", _, index)) = def(ptr)? else {
                    return None;
                };
                let (len_pc, len) = def(len)?;
                let same_index = |pc: u64| {
                    !b.instructions[..n].iter().any(|i| {
                        (pc.min(ptr_pc)..pc.max(ptr_pc)).contains(&i.address) &&
                    (matches!(i.flow, Flow::Call(_)) || i.effects.iter().any(|e|
                        matches!(e,Effect::Set(r,_,_) if frame::references(index,r))))
                    })
                };

                let matched = match len {
                    Expr::Binary("-", _, start) => start == index && same_index(len_pc),
                    Expr::Binary("+", tmp, _) => b.instructions[..n]
                        .iter()
                        .rev()
                        .filter(|i| i.address < len_pc)
                        .find_map(|i| {
                            i.effects.iter().find_map(|e| {
                                let Effect::Set(r, _, v) = e else { return None };
                                frame::references(tmp, r).then_some(
                                    matches!(v,Expr::Binary("-",_,start) if start==index)
                                        && same_index(i.address),
                                )
                            })
                        })?,
                    _ => false,
                };
                if !matched {
                    return None;
                }
                if !extra.is_empty() {
                    // A live end offset is consumed by the subtraction;
                    // require two independent three-word witnesses below.
                    if !matches!(extra,[a] if a.register=="x3")
                        || !matches!(len,Expr::Binary("-",r,_) if **r==Expr::Reg("x3".into(),64))
                        || b.instructions[..n].iter().any(|i| {
                            i.effects.iter().any(|e| {
                                matches!(e, Effect::Store(..) | Effect::Set(_, _, Expr::Imm(_)))
                            })
                        })
                    {
                        return None;
                    }
                } else if !s.clean_callback || s.excluded.len() != 5 {
                    return None;
                }
                spans.push((j, slot));
            }
            _ => return None,
        }
    }
    let [(a, slot), (middle, y), (z, w)] = chars[..] else {
        return None;
    };
    let quote = calls[a].possible[1].value?;
    if slot != y
        || slot != w
        || quote != calls[z].possible[1].value?
        || !(32..127).contains(&quote)
        || calls[z].excluded.len() != 6
        || calls[middle].excluded.len() != 6
        || spans.is_empty()
        || !spans
            .iter()
            .all(|&(j, k)| a < j && j < z && k.checked_add(8) == Some(slot))
    {
        return None;
    }
    let [Source::Write(pc)] = calls[middle].possible[1].sources.as_slice() else {
        return None;
    };
    let (b, n) = before(g, *pc)?;
    if !matches!(b.instructions[n].effects.as_slice(),[Effect::Set(d,_,Expr::Unary(op,p))] if d=="x1"&&op=="load32"&&frame::offset(p,"sp").is_some())
    {
        return None;
    }
    let witnesses = spans
        .iter()
        .filter(|(j, _)| calls[*j].possible.len() == 3)
        .count();
    for (j, _) in chars {
        calls[j].accept_callback("inferred receiver and scalar from repeated delimiter method");
    }
    for (j, _) in spans {
        let s = &mut calls[j];
        if s.possible.len() == 4 {
            if witnesses < 2 {
                continue;
            }
            s.possible.pop();
        }
        s.accept_callback(super::RANGE_METHOD);
    }
    Some(())
}

impl Session<'_, '_> {
    // Some dispatchers restore the table in its original argument
    // register. Require agreement on both arms, and check that every
    // target overwrites that register before forwarding it.
    fn table_contexts(
        &self,
        g: &Graph,
        calls: &mut [CallInputs],
        states: &BTreeMap<u64, State>,
        fuel: &mut usize,
    ) -> Option<()> {
        let mut sites = vec![];
        for (j, s) in calls
            .iter()
            .enumerate()
            .filter(|(_, s)| open(s) && !s.candidates.is_empty())
        {
            if s.callback_setup != ["x0", "x1"]
                || !s.possible.iter().map(|a| a.register).eq(["x0", "x1", "x2"])
            {
                continue;
            }
            let st = states.get(&s.address)?;
            if st.regs.get("x0") != Some(&Word::Input(1))
                || st.regs.get("x2") != Some(&Word::Input(2))
            {
                return None;
            }
            let (b, n) = before(g, s.address)?;
            let [slot, a, c, invoke] = b.instructions.get(n.checked_sub(3)?..=n)? else {
                return None;
            };
            let Expr::Reg(dst, 64) = invoke.indirect.as_ref()? else {
                return None;
            };
            let k = s.callback_load.as_ref()?.offset;
            if !k.is_multiple_of(8) || !load(slot, dst, "x2", k.try_into().ok()?) {
                return None;
            }
            let ctx = if copy(a, "x0").is_some() { c } else { a };
            let [Effect::Set(d, 64, v)] = ctx.effects.as_slice() else {
                return None;
            };
            if d != "x1" {
                return None;
            }
            let local = if let Some(r) = copy(ctx, "x1") {
                if !saved(&r) {
                    return None;
                }
                false
            } else {
                let off = frame::offset(v, "sp")?;
                if off <= 0 || off.checked_add(8)? > ssa::local_region::entry_layout(g)?.local_bytes
                {
                    return None;
                }
                true
            };
            sites.push((j, k, local));
        }
        let [(a, k, x), (b, m, y)] = sites[..] else {
            return None;
        };
        if x == y || k != m || calls[a].candidates != calls[b].candidates {
            return None;
        }
        let mut tails = BTreeSet::new();
        for &t in &calls[a].candidates {
            *fuel = fuel.checked_sub(32)?;
            let child = self.graph_limit(t, 32).ok()?;
            let r = reads(&child, self.abi, false);
            if !child.warnings.is_empty() || r.observed!=3 || r.unsupported!=0 || child.calls.is_empty() ||
                child.calls.iter().any(|c|!c.tail||c.inferred)||child.blocks.iter().flat_map(|b|&b.instructions).any(|i|i.effects.iter().any(|e|!matches!(e,Effect::Set(_,_,v) if !frame::references(v,"sp")&&!frame::references(v,"x29")))){return None}
            for c in &child.calls {
                tails.insert(c.target?);
            }
        }
        for t in tails {
            *fuel = fuel.checked_sub(128)?;
            let child = self.graph_limit(t, 128).ok()?;
            let r = reads(&child, self.abi, false);
            if !child.warnings.is_empty()
                || r.observed & !3 != 0
                || r.unsupported != 0
                || r.uncertain & 4 != 0
                || r.forwards.values().any(|v| v & 4 != 0)
                || !ssa::local_region::entry_layout(&child)?.released
            {
                return None;
            }
        }
        for n in [a, b] {
            calls[n].possible.pop();
            calls[n].accept_callback("inferred receiver and context, restored dispatch table");
        }
        Some(())
    }
}

impl Session<'_, '_> {
    pub(super) fn trace_pairs(&self, g: &Graph, calls: &mut [CallInputs], fuel: &mut usize) {
        if let Some(states) = identities(g) {
            delimited(g, calls, &states);
            self.table_contexts(g, calls, &states, fuel);
        }
    }
}
