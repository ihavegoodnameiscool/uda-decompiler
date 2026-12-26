//! Inferred argument contracts are local to a call. Never publish them as
//! function signatures or use them to replace the dynamic destination.
use super::*;

impl Session<'_, '_> {
    pub(super) fn callback_contract(
        &self,
        graph: &Graph,
        site: &CallInputs,
        callback_budget: &mut usize,
    ) -> Option<&'static str> {
        if site.candidates.is_empty()
            && site.callback_setup == ["x0", "x1"]
            && site.possible.len() == 2
            && local_context(graph, site).is_some()
        {
            return Some("inferred receiver and local callback context");
        }
        if site.displaced_setup && site.candidates.is_empty() && self.paired_slice(graph, site) {
            return Some("inferred paired receiver and immutable slice with displaced locals");
        }
        if site.candidates.is_empty()
            && site.possible.len() == 1
            && site.possible[0].register == "x0"
            && site.callback_load.as_ref().is_some_and(|l| l.offset == 8)
            && popped_record(graph, site.address).is_some()
        {
            return Some("inferred argument from popped callback record");
        }
        if !site.clean_callback {
            return None;
        }
        if site.candidates.is_empty() && self.joined_slices(graph, site).is_some() {
            return Some("inferred paired receiver and branch-specific slices");
        }
        let slice = self.paired_slice(graph, site);
        if !site.candidates.is_empty() {
            let agree = site.candidates.iter().all(|&t| {
                self.candidate_inputs(t, callback_budget, slice)
                    == Some((1 << site.possible.len()) - 1)
            });
            return agree.then_some("inferred from callback candidates");
        }
        if slice {
            return Some("inferred paired receiver and immutable slice");
        }
        let load = site.callback_load.as_ref()?;
        // A precise byte count into immutable UTF-8 plus no surviving
        // higher argument registers. The displacement alone says nothing.
        if site.callback_setup == ["x0", "x1", "x2"]
            && site.excluded == ["x3", "x4", "x5", "x6", "x7"]
            && load.offset.is_multiple_of(8)
            && let Some(literal) = &site.possible[1].literal
            && !literal.wide
            && !literal.text.is_empty()
            && site.possible[2].value == Some(literal.text.len() as u64)
            && self
                .image
                .constant_data(literal.address, literal.text.len())
                .is_some()
        {
            return Some("inferred receiver and string slice, higher registers clobbered");
        }
        if site.callback_setup == ["x0"]
            && load.offset == 0
            && guarded_cleanup(graph, site) == Some(())
        {
            return Some("inferred receiver from guarded cleanup");
        }
        None
    }
}

pub(super) fn copy(i: &Inst, dst: &str) -> Option<String> {
    let [Effect::Set(r, 64, Expr::Reg(src, 64))] = i.effects.as_slice() else {
        return None;
    };
    (r == dst && matches!(i.flow, Flow::Next)).then(|| src.clone())
}
pub(super) fn load(i: &Inst, dst: &str, base: &str, offset: i64) -> bool {
    matches!(i.effects.as_slice(),[Effect::Set(r,64,Expr::Unary(op,p))] if r==dst && op=="load64" && frame::offset(p,base)==Some(offset))
        && matches!(i.flow, Flow::Next)
}
fn zero(i: &Inst, reg: &str) -> Option<u64> {
    let Flow::If(Expr::Binary("==", a, b), target) = &i.flow else {
        return None;
    };
    (**a == Expr::Reg(reg.into(), 64) && **b == Expr::Imm(0)).then_some(*target)
}

// Nullable drop slot, then a nonzero size guard followed by alignment
// and the same receiver passed to a direct release call. Reject joins
// that could bypass either guard or change the saved pair.
fn guarded_cleanup(graph: &Graph, site: &CallInputs) -> Option<()> {
    let n = graph
        .blocks
        .partition_point(|b| b.address <= site.address)
        .checked_sub(1)?;
    let [before, invoke, size, release] = graph.blocks.get(n.checked_sub(1)?..=n + 2)? else {
        return None;
    };
    let [setup, call] = invoke.instructions.as_slice() else {
        return None;
    };
    let Expr::Reg(target, 64) = call.indirect.as_ref()? else {
        return None;
    };
    let [prefix @ .., slot, guard] = before.instructions.as_slice() else {
        return None;
    };
    let [length, test] = size.instructions.as_slice() else {
        return None;
    };
    let [alignment, restore, rest @ ..] = release.instructions.as_slice() else {
        return None;
    };
    let [Effect::Set(_, 64, Expr::Unary(_, addr))] = length.effects.as_slice() else {
        return None;
    };
    let Expr::Binary("+", base, _) = &**addr else {
        return None;
    };
    let Expr::Reg(table, 64) = &**base else {
        return None;
    };
    let receiver = copy(setup, "x0")?;
    let saved = |r: &str| {
        matches!(
            r,
            "x19" | "x20" | "x21" | "x22" | "x23" | "x24" | "x25" | "x26" | "x27" | "x28"
        )
    };
    if !saved(table)
        || !saved(&receiver)
        || table == &receiver
        || target == table
        || target == &receiver
        || target == "x0"
    {
        return None;
    }
    let paired = match prefix.last()?.effects.as_slice() {
        [
            Effect::Set(a, 64, Expr::Unary(op, p)),
            Effect::Set(b, 64, Expr::Unary(op2, q)),
        ] => {
            a == &receiver
                && b == table
                && op == "load64"
                && op2 == "load64"
                && frame::offset(p, "x0")
                    .and_then(|k| k.checked_add(8))
                    .is_some_and(|k| Some(k) == frame::offset(q, "x0"))
        }
        _ => false,
    };
    let source = if paired {
        table.as_str()
    } else {
        let [.., save_table, save_receiver] = prefix else {
            return None;
        };
        if copy(save_table, table)? != "x1" || copy(save_receiver, &receiver)? != "x0" {
            return None;
        }
        "x1"
    };
    if !load(slot, target, source, 0)
        || zero(guard, target)? != size.address
        || call.address != site.address
        || !load(length, "x1", table, 8)
        || zero(test, "x1")? == release.address
        || !load(alignment, "x2", table, 16)
        || copy(restore, "x0")? != receiver
    {
        return None;
    }
    for b in &graph.blocks {
        for &s in &b.successors {
            if s == invoke.address && b.address != before.address
                || s == size.address && b.address != before.address && b.address != invoke.address
                || s == release.address && b.address != size.address
            {
                return None;
            }
        }
    }
    for i in rest.iter().take(6) {
        if matches!(i.flow, Flow::Call(Some(_)) | Flow::Tail(_)) && i.indirect.is_none() {
            return Some(());
        }
        let restores = i.effects.iter().all(
            |e| matches!(e,Effect::Set(r,64,_) if saved(r)||matches!(r.as_str(),"x29"|"x30"|"sp")),
        );
        if !matches!(i.flow, Flow::Next) || !restores {
            return None;
        }
    }
    None
}

// Follow only definite direct dependencies. Solve their register masks
// together so a recursive edge can propagate a read but cannot supply one.
impl Session<'_, '_> {
    pub(super) fn candidate_inputs(
        &self,
        start: u64,
        fuel: &mut usize,
        slice: bool,
    ) -> Option<u16> {
        let mut graphs = BTreeMap::new();
        let mut todo = vec![start];
        let mut facts = BTreeMap::new();
        while let Some(t) = todo.pop() {
            if graphs.contains_key(&t) {
                continue;
            }
            if *fuel == 0 || graphs.len() >= 24 || self.is_import(t) {
                return None;
            }
            let g = self.graph_limit(t, (*fuel).min(512)).ok()?;
            *fuel = fuel.checked_sub(g.count().max(1))?;
            let r = reads(&g, self.abi, false);
            // A concrete slice and a paired table support a common
            // prefix even if a deeper callback still has no target.
            if slice
                && t == start
                && r.observed == 7
                && r.unsupported == 0
                && g.warnings
                    .iter()
                    .all(|w| w.starts_with("unresolved indirect call"))
                && r.forwards.is_empty()
                && ssa::local_region::isolated_entry(&g, 0).is_some()
            {
                return Some(7);
            }
            if !g.warnings.is_empty()
                || r.uncertain != 0
                || g.calls.iter().any(|c| c.inferred || c.target.is_none())
            {
                return None;
            }
            todo.extend(g.calls.iter().filter_map(|c| c.target));
            facts.insert(t, r);
            graphs.insert(t, g);
        }
        let mut known = Signatures::new();
        let mut partial = BTreeSet::new();
        solve(
            &mut facts,
            &Default::default(),
            &mut known,
            &mut partial,
            0xff,
            true,
        );
        if !partial.is_empty() || known.get(&start) == Some(&0) {
            return None;
        }
        for g in graphs.values() {
            let s = ssa::build(
                g,
                self.abi,
                &known,
                &Default::default(),
                &[],
                None,
                &Default::default(),
            )?;
            if s.explicit_frame()
                || s.convention.buffer()
                || s.live_clobbers() != 0
                || s.inputs
                    .iter()
                    .any(|&v| s.values[v].location.starts_with("stack_"))
            {
                return None;
            }
        }
        known.get(&start).copied()
    }

    pub(super) fn paired_slice(&self, g: &Graph, site: &CallInputs) -> bool {
        let [_, ptr, len] = site.possible.as_slice() else {
            return false;
        };
        site.callback_setup == ["x0", "x1", "x2"]
            && ptr.literal.as_ref().is_some_and(|lit| {
                !lit.wide
                    && !lit.text.is_empty()
                    && len.value == Some(lit.text.len() as u64)
                    && self
                        .image
                        .constant_data(lit.address, lit.text.len())
                        .is_some()
            })
            && paired_receiver(g, site) == Some(())
    }
}

// Prove that the receiver and method table come from adjacent words of
// the same object. Evaluate both halves of a paired load before writeback.
pub(super) fn paired_receiver(g: &Graph, site: &CallInputs) -> Option<()> {
    let load = site.callback_load.as_ref()?;
    let [pc] = load.instructions.as_slice() else {
        return None;
    };
    if load.offset % 8 != 0 {
        return None;
    }
    let b = &g.blocks[g
        .blocks
        .partition_point(|b| b.address <= site.address)
        .checked_sub(1)?];
    let end = b
        .instructions
        .binary_search_by_key(&site.address, |i| i.address)
        .ok()?;
    paired_setup(b, end, *pc, load.offset)
}

fn paired_setup(b: &Block, end: usize, pc: u64, offset_bytes: u64) -> Option<()> {
    let start = b
        .instructions
        .binary_search_by_key(&pc, |i| i.address)
        .ok()?;
    if start >= end
        || b.instructions[start]
            .effects
            .iter()
            .any(|e| matches!(e,Effect::Set(r,..) if r=="x0"))
    {
        return None;
    }
    let mut ids = BTreeMap::<String, usize>::new();
    let mut loads = BTreeMap::new();
    let mut next = 0usize;
    let mut method = None;
    for i in &b.instructions[start.saturating_sub(16)..end] {
        if !matches!(i.flow, Flow::Next) || i.effects.iter().any(|e| !matches!(e, Effect::Set(..)))
        {
            if i.address >= pc {
                return None;
            }
            ids.clear();
            loads.clear();
            continue;
        }
        let mut writes = vec![];
        for e in &i.effects {
            let Effect::Set(dst, w, v) = e else {
                return None;
            };
            let mut id = next;
            next += 1;
            if *w == 64 {
                let mut identity = |r: &String| {
                    *ids.entry(r.clone()).or_insert_with(|| {
                        next += 1;
                        next - 1
                    })
                };
                match v {
                    Expr::Reg(r, 64) => id = identity(r),
                    Expr::Unary(op, p) if op == "load64" => {
                        let (r, k) = match &**p {
                            Expr::Reg(r, 64) => (r, 0),
                            Expr::Binary("+", a, c) => {
                                let (Expr::Reg(r, 64), Expr::Imm(k)) = (&**a, &**c) else {
                                    return None;
                                };
                                (r, *k)
                            }
                            _ => return None,
                        };
                        let base = identity(r);
                        if i.address == pc {
                            let (from, offset) = loads.get(&base)?;
                            if *offset != 8 || k != i64::try_from(offset_bytes).ok()? {
                                return None;
                            }
                            method = Some((*from, dst.clone(), id));
                        }
                        loads.insert(id, (base, k));
                    }
                    _ => {}
                }
            }
            writes.push((dst.clone(), id));
        }
        ids.extend(writes);
    }
    let (object, target, definition) = method?;
    if !matches!(b.instructions[start].effects.as_slice(),[Effect::Set(_,64,Expr::Unary(op,_))] if op=="load64")
        || ids.get(&target) != Some(&definition)
        || loads.get(ids.get("x0")?) != Some(&(object, 0))
    {
        return None;
    }
    Some(())
}

// A method receives the data half of a pair and a pointer to a
// freshly initialized context. Keep both stores in the memory model.
fn local_context(g: &Graph, site: &CallInputs) -> Option<()> {
    let [b] = g.blocks.as_slice() else {
        return None;
    };
    let (limit, end) = ssa::local_region::allocation(g)?;
    let n = b.instructions.iter().position(|i| i.address == end)?;
    let [init, pair, slot, arg, call] = b.instructions.get(n + 1..n + 6)? else {
        return None;
    };
    let [
        Effect::Store(64, p, Expr::Imm(0)),
        Effect::Store(64, q, Expr::Reg(src, 64)),
    ] = init.effects.as_slice()
    else {
        return None;
    };
    let [
        Effect::Set(data, 64, Expr::Unary(a, r)),
        Effect::Set(table, 64, Expr::Unary(c, t)),
    ] = pair.effects.as_slice()
    else {
        return None;
    };
    let Expr::Reg(dst, 64) = call.indirect.as_ref()? else {
        return None;
    };
    let off = i64::try_from(site.callback_load.as_ref()?.offset).ok()?;
    (limit >= 16
        && call.address == site.address
        && src == "x0"
        && frame::offset(p, "sp") == Some(0)
        && frame::offset(q, "sp") == Some(8)
        && data == "x0"
        && table == dst
        && matches!(dst.as_str(), "x8" | "x9" | "x10" | "x11")
        && a == "load64"
        && c == "load64"
        && frame::offset(r, "x1") == Some(0)
        && frame::offset(t, "x1") == Some(8)
        && off >= 8
        && off % 8 == 0
        && load(slot, dst, table, off)
        && copy(arg, "x1").as_deref() == Some("sp"))
    .then_some(())
}

impl Session<'_, '_> {
    // Recover a call shared by two complete setups. The data and length
    // must agree on each edge separately. Leave the original phis intact.
    fn joined_slices(&self, g: &Graph, site: &CallInputs) -> Option<()> {
        if site.callback_setup != ["x0", "x1", "x2"] || site.excluded.len() != 5 {
            return None;
        }
        let load = site.callback_load.as_ref()?;
        if !(2..=8).contains(&load.instructions.len()) || load.offset % 8 != 0 {
            return None;
        }
        let join = &g.blocks[g
            .blocks
            .binary_search_by_key(&site.address, |b| b.address)
            .ok()?];
        let Expr::Reg(target, 64) = join.instructions.first()?.indirect.as_ref()? else {
            return None;
        };
        // A shared suffix can define the length before reaching the
        // final call. Expand only single-successor paths and require
        // each table load to be matched exactly once.
        let mut pending = vec![(join.address, Vec::new())];
        let mut seen = BTreeSet::new();
        let mut matched = BTreeSet::new();
        while let Some((addr, suffix)) = pending.pop() {
            if !seen.insert(addr) || seen.len() > 10 {
                return None;
            }
            let mut parents = 0;
            for b in g.blocks.iter().filter(|b| b.successors.contains(&addr)) {
                parents += 1;
                if b.successors.as_slice() != [addr] || b.address == join.address {
                    return None;
                }
                let end = b.instructions.len()
                    - usize::from(matches!(b.instructions.last()?.flow, Flow::Jump(_)));
                let body = b.instructions.get(..end)?;
                let Some(n) = body
                    .iter()
                    .rposition(|i| load.instructions.contains(&i.address))
                else {
                    if end + suffix.len() > 8 || b.address == g.function.address {
                        return None;
                    }
                    pending.push((b.address, body.iter().chain(&suffix).cloned().collect()));
                    continue;
                };
                let pc = body[n].address;
                if !matched.insert(pc)
                    || end - n + suffix.len() > 10
                    || !matches!(body[n].effects.as_slice(),[Effect::Set(dst,64,_)] if dst==target)
                {
                    return None;
                }
                paired_setup(b, end, pc, load.offset)?;
                let mut facts = BTreeMap::new();
                for i in body[n + 1..].iter().chain(&suffix) {
                    if !matches!(i.effects.as_slice(),[Effect::Set(dst,_,v)] if dst!=target && dst!="x0" && render::pure(v))
                    {
                        return None;
                    }
                    pointers::transfer(self.image, self.abi, &mut facts, i);
                }
                self.slice_literal(*facts.get("x1")?, *facts.get("x2")?)?;
            }
            if parents == 0 {
                return None;
            }
        }
        (matched.len() == load.instructions.len()).then_some(())
    }
}

// A loop pops a two-word record. Require the decrement, indexed pair,
// and loop guard on the same count. A lone LDP is insufficient.
fn popped_record(g: &Graph, pc: u64) -> Option<()> {
    let b = g
        .blocks
        .iter()
        .find(|b| b.instructions.iter().any(|i| i.address == pc))?;
    let mut parents = g
        .blocks
        .iter()
        .filter(|p| p.successors.contains(&b.address));
    let head = parents.next()?;
    let [.., count, guard] = head.instructions.as_slice() else {
        return None;
    };
    let [dec, save, array, index, pair, reset, call, reload, test] = b.instructions.as_slice()
    else {
        return None;
    };
    let Expr::Reg(idx, 64) = call.indirect.as_ref()? else {
        return None;
    };
    let [Effect::Store(64, Expr::Reg(owner, 64), Expr::Imm(0))] = reset.effects.as_slice() else {
        return None;
    };
    let [Effect::Set(base, 64, _)] = array.effects.as_slice() else {
        return None;
    };
    let [
        Effect::Set(first, 64, Expr::Unary(a, p)),
        Effect::Set(second, 64, Expr::Unary(c, q)),
    ] = pair.effects.as_slice()
    else {
        return None;
    };
    let reg = |r: &String| Expr::Reg(r.clone(), 64);
    if parents.next().is_some()
        || pc != call.address
        || !matches!(call.flow, Flow::Call(None))
        || !matches!(
            idx.as_str(),
            "x8" | "x9" | "x10" | "x11" | "x12" | "x13" | "x14" | "x15"
        )
        || base == idx
        || base == owner
        || arg(Abi::Arm64, base) != 0
        || !Abi::Arm64.preserved(owner)
        || matches!(owner.as_str(), "sp" | "x29")
        || !load(count, idx, owner, 24)
        || zero(guard, idx)? == b.address
        || !matches!(dec.effects.as_slice(),[Effect::Set(r,64,v)] if r==idx && *v==reg(idx).bin("-",Expr::Imm(1)))
        || !matches!(save.effects.as_slice(),[Effect::Store(64,p,v)] if frame::offset(p,owner)==Some(24) && *v==reg(idx))
        || !load(array, base, owner, 16)
        || !matches!(index.effects.as_slice(),[Effect::Set(r,64,v)] if r==idx && *v==reg(base).bin("+",reg(idx).bin("<<",Expr::Imm(4))))
        || first != "x0"
        || second != idx
        || a != "load64"
        || c != "load64"
        || frame::offset(p, idx) != Some(0)
        || frame::offset(q, idx) != Some(8)
        || !load(reload, idx, owner, 0)
        || zero(test, idx)? != head.address
        || b.instructions[..6]
            .iter()
            .any(|i| !matches!(i.flow, Flow::Next))
    {
        return None;
    }
    Some(())
}

// Two invocations of the same saved object and table, once with a saved
// context and once with an address inside the frame. Follow both saved
// registers back to their defining copies, including across branches.
fn origin(g: &Graph, start: &Block, pc: u64, r: &str) -> Option<(u64, u16)> {
    if !Abi::Arm64.preserved(r) || matches!(r, "sp" | "x29") {
        return None;
    }
    let mut todo = vec![start];
    let mut seen = BTreeSet::new();
    let mut result = None;
    while let Some(b) = todo.pop() {
        if !seen.insert(b.address) {
            continue;
        }
        if seen.len() > 64 {
            return None;
        }
        let end = if b.address == start.address {
            b.instructions.partition_point(|i| i.address < pc)
        } else {
            b.instructions.len()
        };
        if let Some(i) = b.instructions[..end].iter().rev().find(|i| {
            i.effects.iter().any(|e| match e {
                Effect::Set(d, ..) => d == r,
                Effect::Opaque | Effect::Ordered(..) => true,
                _ => false,
            })
        }) {
            let src = copy(i, r)?;
            let key = (i.address, arg(Abi::Arm64, &src));
            if key.1 == 0 || result.replace(key).is_some_and(|other| other != key) {
                return None;
            }
        } else {
            if b.address == g.function.address {
                return None;
            }
            for parent in g
                .blocks
                .iter()
                .filter(|p| p.successors.contains(&b.address))
            {
                if parent.address >= b.address {
                    return None;
                }
                todo.push(parent);
            }
        }
    }
    result
}
fn context_site(g: &Graph, site: &CallInputs, limit: i64) -> Option<([u64; 3], bool)> {
    if site.partial_reason != Some("indirect target")
        || site.candidates.is_empty()
        || site.callback_setup != ["x0", "x1"]
        || site.possible.len() != 2
        || site.excluded != ["x2", "x3", "x4", "x5", "x6", "x7"]
        || !site.stack_arguments.is_empty()
    {
        return None;
    }
    let b = g
        .blocks
        .iter()
        .find(|b| b.instructions.iter().any(|i| i.address == site.address))?;
    let n = b
        .instructions
        .iter()
        .position(|i| i.address == site.address)?;
    let [slot, a, c, call] = b.instructions.get(n.checked_sub(3)?..=n)? else {
        return None;
    };
    let Expr::Reg(target, 64) = call.indirect.as_ref()? else {
        return None;
    };
    let [Effect::Set(_, 64, Expr::Unary(_, p))] = slot.effects.as_slice() else {
        return None;
    };
    let Expr::Binary("+", base, _) = &**p else {
        return None;
    };
    let Expr::Reg(table, 64) = &**base else {
        return None;
    };
    let off = site.callback_load.as_ref()?.offset;
    if !off.is_multiple_of(8)
        || arg(Abi::Arm64, target) != 0
        || !load(slot, target, table, off.try_into().ok()?)
    {
        return None;
    }
    let (data, ctx) = if let Some(data) = copy(a, "x0") {
        (data, c)
    } else {
        (copy(c, "x0")?, a)
    };
    if target == table || target == &data || !matches!(ctx.flow, Flow::Next) {
        return None;
    }
    let (d, x) = origin(g, b, slot.address, &data)?;
    let (t, y) = origin(g, b, slot.address, table)?;
    if x << 1 != y || d.abs_diff(t) != 4 {
        return None;
    }
    let [Effect::Set(reg, 64, v)] = ctx.effects.as_slice() else {
        return None;
    };
    if reg != "x1" {
        return None;
    }
    let local = if let Some(r) = copy(ctx, "x1") {
        if !site.clean_callback
            || !Abi::Arm64.preserved(&r)
            || r == data
            || r == *table
            || r == *target
            || matches!(r.as_str(), "sp" | "x29")
        {
            return None;
        }
        false
    } else {
        let offset = frame::offset(v, "sp")?;
        if offset < 0 || offset % 8 != 0 || offset.checked_add(8)? > limit {
            return None;
        }
        true
    };
    Some(([d, t, off], local))
}
pub(super) fn contexts(g: &Graph, calls: &mut [CallInputs]) {
    if g.count() > 512 || !calls.iter().any(|s| s.partial && !s.candidates.is_empty()) {
        return;
    }
    let Some(layout) = ssa::local_region::entry_layout(g).filter(|l| l.released) else {
        return;
    };
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for (n, s) in calls.iter().enumerate() {
        if let Some((key, local)) = context_site(g, s, layout.local_bytes) {
            groups.entry(key).or_default().push((n, local));
        }
    }
    for entries in groups.values() {
        let [(a, first), (b, second)] = entries[..] else {
            continue;
        };
        if first == second || calls[a].candidates != calls[b].candidates {
            continue;
        }
        for n in [a, b] {
            let s = &mut calls[n];
            s.accept_callback("inferred matching saved and local context calls");
        }
    }
}

impl CallInputs {
    pub(super) fn accept_callback(&mut self, reason: &'static str) {
        self.arguments = Some(std::mem::take(&mut self.possible));
        self.callback_setup.clear();
        self.partial = false;
        self.partial_reason = None;
        self.site_evidence = Some(reason);
    }
}

impl Session<'_, '_> {
    // A selected prefix, saved payload and literal suffix are sent
    // through the same pair. Validate both correlated CSEL outcomes.
    fn selected_prefix(&self, b: &Block, pc: u64) -> Option<()> {
        let n = b
            .instructions
            .binary_search_by_key(&pc, |i| i.address)
            .ok()?;
        let body = b.instructions.get(..n)?;
        let cmp = body
            .iter()
            .rposition(|i| matches!(i.effects.as_slice(), [Effect::Compare(..)]))?;
        if n - cmp > 16 {
            return None;
        }
        let mut facts = BTreeMap::new();
        let mut choices = BTreeMap::new();
        for i in &body[cmp + 1..] {
            for e in &i.effects {
                let Effect::Set(r, w, v) = e else { return None };
                if arg(self.abi, r) > 4 {
                    return None;
                }
                choices.remove(r);
                if let Expr::Select(cond, yes, no) = v
                    && *w == 64
                {
                    let a = pointers::eval(self.image, &facts, yes)?;
                    let b = pointers::eval(self.image, &facts, no)?;
                    choices.insert(
                        r.clone(),
                        match &**cond {
                            Expr::Condition("==") => [a, b],
                            Expr::Condition("!=") => [b, a],
                            _ => return None,
                        },
                    );
                }
            }
            pointers::transfer(self.image, self.abi, &mut facts, i);
        }
        for k in 0..2 {
            self.slice_literal(choices.get("x1")?[k], choices.get("x2")?[k])?;
        }
        Some(())
    }

    fn slice_sequence(&self, g: &Graph, calls: &[CallInputs]) -> Option<()> {
        let [first, second, third] = calls else {
            return None;
        };
        if ![first, second].iter().all(|c| {
            c.partial_reason == Some("indirect target")
                && c.clean_callback
                && c.candidates.is_empty()
                && c.callback_setup == ["x0", "x1", "x2"]
                && c.possible.len() == 3
        }) || second.excluded.len() != 5
            || third.site_evidence != Some("inferred paired receiver and immutable slice")
        {
            return None;
        }
        let mut last = None;
        let mut key = None;
        for c in calls {
            let b = &g.blocks[g
                .blocks
                .partition_point(|b| b.address <= c.address)
                .checked_sub(1)?];
            if let Some(prev) = last {
                let mut parents = g
                    .blocks
                    .iter()
                    .filter(|p| p.successors.contains(&b.address));
                if parents.next()?.address != prev || parents.next().is_some() {
                    return None;
                }
            }
            last = Some(b.address);
            paired_receiver(g, c)?;
            let slot = c.callback_load.as_ref()?;
            let n = b
                .instructions
                .binary_search_by_key(&slot.instructions[0], |i| i.address)
                .ok()?;
            let [Effect::Set(d, 64, Expr::Unary(_, p)), Effect::Set(_, 64, _)] =
                b.instructions.get(n.checked_sub(1)?)?.effects.as_slice()
            else {
                return None;
            };
            let Expr::Reg(base, 64) = &**p else {
                return None;
            };
            if d != "x0"
                || !Abi::Arm64.preserved(base)
                || matches!(base.as_str(), "sp" | "x29")
                || key
                    .replace((base, slot.offset))
                    .is_some_and(|old| old != (base, slot.offset))
                || b.instructions
                    .iter()
                    .flat_map(|i| &i.effects)
                    .any(|e| matches!(e,Effect::Set(r,..) if r==base))
            {
                return None;
            }
            if c.address == first.address {
                self.selected_prefix(b, c.address)?;
            }
            if c.address == second.address {
                let src = |k, r| copy(b.instructions.get(n + k)?, r);
                let (x, y) = (src(1, "x1")?, src(2, "x2")?);
                if n != 1
                    || b.instructions.get(n + 3)?.address != c.address
                    || x == y
                    || !self.abi.preserved(&x)
                    || !self.abi.preserved(&y)
                {
                    return None;
                }
            }
        }
        Some(())
    }
    pub(super) fn sequences(&self, g: &Graph, calls: &mut [CallInputs]) {
        if g.count() > 512 {
            return;
        }
        for n in 2..calls.len() {
            if self.slice_sequence(g, &calls[n - 2..=n]).is_some() {
                for s in &mut calls[n - 2..n] {
                    s.accept_callback("inferred repeated receiver with selected and saved slices");
                }
            }
        }
    }
}

// A closure passed as (&local_function_pointer, &method_table). Require
// every invocation method to unpack the same word into the same shim.
// Evidence is local to these sites, never a replacement for the BLR.
impl Session<'_, '_> {
    // Later calls can be unresolved once all incoming registers are dead.
    // Only recurse into callees reached with live incoming values.
    fn no_closure_inputs(&self, target: u64, fuel: &mut usize) -> Option<()> {
        let body = self.graph_limit(target, 128).ok()?;
        let facts = reads(&body, self.abi, false);
        if !body.warnings.is_empty()
            || facts.observed != 0
            || facts.uncertain != 0
            || results::reads_second(&body, body.blocks.first()?, 0, "x8")
        {
            return None;
        }
        for (callee, mask) in facts.forwards {
            if self.candidate_inputs(callee, fuel, false)? & mask != 0 {
                return None;
            }
        }
        if ssa::local_region::bounded_frame(&body)
            || body.calls.is_empty()
                && body.blocks.iter().flat_map(|b| &b.instructions).all(|i| {
                    matches!(i.flow, Flow::Return)
                        || matches!(i.effects.as_slice(),[Effect::Set(r,_,Expr::Imm(_))] if r=="x0")
                })
        {
            return Some(());
        }
        None
    }
    pub(super) fn closure_site(
        &self,
        g: &Graph,
        site: &mut CallInputs,
        fuel: &mut usize,
    ) -> Option<()> {
        if !site.partial
            || g.count() > 12
            || g.calls.len() != 1
            || !site.possible.is_empty()
            || !site.stack_arguments.is_empty()
            || site.fixed_stack_slots != 0
            || !site.candidates.is_empty()
            || site.prototype.is_some()
            || site.site_evidence.is_some()
            || !matches!(
                site.partial_reason,
                Some("indirect target" | "incomplete callee reads")
            )
        {
            return None;
        }
        self.candidates.complete(self, g.function.address)?;
        let entry = self.graph_limit(self.image.info().entry?, 64).ok()?;
        let (target, table) = closure_pair(self, &entry)?;
        let mut shim = None;
        let mut methods = BTreeSet::new();
        for off in [24, 32, 40] {
            let method = self.image.table_pointer(table.checked_add(off)?)?;
            if !methods.insert(method) {
                continue;
            }
            let body = self.graph_limit(method, 12).ok()?;
            let ops = body_ops(&body)?;
            let [read, call, zero, ret] = ops.as_slice() else {
                return None;
            };
            let Flow::Call(Some(t)) = call.flow else {
                return None;
            };
            if !load(read, "x0", "x0", 0)
                || call.indirect.is_some()
                || !matches!(zero.effects.as_slice(),[Effect::Set(r,32|64,Expr::Imm(0))] if r=="x0")
                || !matches!(zero.flow, Flow::Next)
                || !matches!(ret.flow, Flow::Return)
                || shim.replace(t).is_some_and(|old| old != t)
            {
                return None;
            }
        }
        let shim = shim?;
        let indirect = g.function.address == shim;
        if !indirect
            && (!methods.contains(&g.function.address)
                || site.target != Some(shim)
                || !matches!(site.arguments.as_deref(),Some([arg]) if arg.register=="x0"))
        {
            return None;
        }
        let body = self.graph_limit(shim, 12).ok()?;
        let ops = body_ops(&body)?;
        let [call, ret] = ops.as_slice() else {
            return None;
        };
        if !matches!(call.flow, Flow::Call(None))
            || !matches!(&call.indirect,Some(Expr::Reg(r,64)) if r=="x0")
            || !matches!(ret.flow, Flow::Return)
            || self.no_closure_inputs(target, fuel).is_none()
        {
            return None;
        }
        let reason = "inferred from entry closure and matching method table";
        if indirect {
            site.candidates.push(target);
            site.accept_callback(reason);
        } else {
            site.partial = false;
            site.partial_reason = None;
            site.site_evidence = Some(reason);
        }
        Some(())
    }
}
fn body_ops(g: &Graph) -> Option<Vec<&Inst>> {
    let [b] = g.blocks.as_slice() else {
        return None;
    };
    if g.warnings
        .iter()
        .any(|w| !w.starts_with("unresolved indirect call"))
    {
        return None;
    }
    let skip = frame::hidden(g, Abi::Arm64);
    Some(
        b.instructions
            .iter()
            .filter(|i| !skip.contains(&i.address))
            .collect(),
    )
}
fn closure_pair(s: &Session, g: &Graph) -> Option<(u64, u64)> {
    if !g.warnings.is_empty() {
        return None;
    }
    let local = ssa::local_region::entry_layout(g)?.local_bytes;
    let mut facts = pointers::Facts::new();
    let mut slot = None;
    let mut receiver = None;
    for i in &g.blocks.first()?.instructions {
        if matches!(i.flow, Flow::Call(Some(_))) && i.indirect.is_none() {
            let (offset, target) = slot?;
            return (receiver == Some(offset)
                && offset >= 0
                && offset <= local - 8
                && offset % 8 == 0)
                .then_some((target, *facts.get("x1")?));
        }
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        for e in &i.effects {
            match e {
                Effect::Store(64, p, Expr::Reg(r, 64)) if slot.is_none() => {
                    if let Some(&target) = facts.get(r)
                        && s.names.contains_key(&target)
                    {
                        slot = Some((frame::offset(p, "sp")?, target));
                    }
                }
                Effect::Set(r, 64, v) if r == "x0" => receiver = frame::offset(v, "sp"),
                Effect::Set(r, _, _)
                    if r != "x0" && (r != "sp" || slot.is_none() && receiver.is_none()) => {}
                _ => return None,
            }
        }
        pointers::transfer(s.image, s.abi, &mut facts, i);
    }
    None
}
