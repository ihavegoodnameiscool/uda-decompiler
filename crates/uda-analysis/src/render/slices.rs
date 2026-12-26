//! Data and length passed straight through a receiver adapter may never
//! appear in its explicit reads. Check both sides of the call.
use super::*;

impl Session<'_, '_> {
    pub(crate) fn supplies_slice(&self, code: &[Inst]) -> bool {
        // Require fresh definitions of the full prefix, no eighth word,
        // and a contiguous immutable byte range, even for packed strings.
        let mut mask = 0;
        let mut facts = BTreeMap::new();
        let tail = &code[code.len().saturating_sub(16)..];
        let start = tail
            .iter()
            .rposition(|i| !matches!(i.flow, Flow::Next))
            .map_or(0, |n| n + 1);
        for i in &tail[start..] {
            for e in &i.effects {
                match e {
                    Effect::Set(dst, _, _) => mask |= arg(Abi::Arm64, dst),
                    Effect::Store(..) => {}
                    _ => return false,
                }
            }
            pointers::transfer(self.image, self.abi, &mut facts, i);
        }
        mask == 0x7f
            && facts
                .get("x1")
                .zip(facts.get("x2"))
                .is_some_and(|(&p, &n)| self.slice_literal(p, n).is_some())
    }

    pub(super) fn bind_slices(
        &self,
        g: &Graph,
        nearby: &[Graph],
        calls: &mut [CallInputs],
        unknown: &Signatures,
        protos: &mut ssa::Prototypes,
    ) {
        for site in calls.iter_mut().filter(|s| {
            s.partial
                && s.site_evidence.is_none()
                && s.prototype.is_none()
                && s.stack_arguments.is_empty()
                && s.fixed_stack_slots == 0
        }) {
            let Some(t) = site.target else {
                continue;
            };
            if !site.dispatch_candidate
                || unknown.get(&t) != Some(&0x86)
                || !self.observes_slices(t)
                || !nearby
                    .iter()
                    .any(|child| child.function.address == t && adapter(child).is_some())
            {
                continue;
            }
            let [ptr, len] = site.possible.as_mut_slice() else {
                continue;
            };
            if ptr.register != "x1"
                || len.register != "x2"
                || !matches!(ptr.sources.as_slice(), [Source::Write(_)])
                || !matches!(len.sources.as_slice(), [Source::Write(_)])
            {
                continue;
            }
            let Some(lit) = ptr
                .value
                .zip(len.value)
                .and_then(|(p, n)| self.slice_literal(p, n))
            else {
                continue;
            };
            let Some(args) = &mut site.arguments else {
                continue;
            };
            if !args
                .iter()
                .map(|a| a.register)
                .eq(["x0", "x3", "x4", "x5", "x6"])
                || args
                    .iter()
                    .any(|a| !matches!(a.sources.as_slice(), [Source::Write(_)]))
            {
                continue;
            }
            ptr.literal = Some(lit);
            args.splice(1..1, std::mem::take(&mut site.possible));
            // Sparse prototypes would now assign X3's type to X1.
            if let Some(p) = protos.get_mut(&t) {
                p.params.clear();
            }
            site.unread &= !6;
            site.partial = false;
            site.partial_reason = None;
            site.site_evidence = Some(callers::SLICE);
        }
        if self.observes_slices(g.function.address)
            && let Some(pc) = adapter(g)
            && let Some(site) = calls.iter_mut().find(|s| s.address == pc)
            && site.clean_callback
            && site.callback_setup == ["x0"]
            && site.possible.len() == 1
            && site.partial_reason == Some("indirect target")
            && site.callback_load.as_ref().is_some_and(|l| l.offset == 24)
        {
            let index = self.candidates.for_function(self, g.function.address);
            if !index.at(self, g, site).is_empty() {
                return;
            }
            let mut args = std::mem::take(&mut site.possible);
            args.extend(["x1", "x2"].map(|register| Argument {
                register,
                sources: vec![Source::Entry],
                caller_width: None,
                read_width: None,
                value: None,
                literal: None,
            }));
            site.arguments = Some(args);
            site.callback_setup.clear();
            site.unread &= !6;
            site.partial = false;
            site.partial_reason = None;
            site.site_evidence = Some(callers::SLICE);
        }
    }
}

// The receiver is the data half of an incoming pair. The other four
// arguments are saved for later use, leaving the string words untouched.
fn adapter(g: &Graph) -> Option<u64> {
    let b = g.blocks.first()?;
    let (_, end) = ssa::local_region::allocation(g)?;
    let start = b.instructions.iter().position(|i| i.address == end)? + 1;
    let body = b.instructions.get(start..)?;
    let (saves, rest) = body.split_at_checked(5)?;
    let mut saved = BTreeMap::new();
    for i in saves {
        let [Effect::Set(dst, 64, Expr::Reg(src, 64))] = i.effects.as_slice() else {
            return None;
        };
        if !matches!(i.flow, Flow::Next)
            || !Abi::Arm64.preserved(dst)
            || matches!(dst.as_str(), "sp" | "x29")
            || saved.values().any(|r| r == dst)
        {
            return None;
        }
        saved.insert(src.as_str(), dst.clone());
    }
    if !saved.keys().copied().eq(["x0", "x3", "x4", "x5", "x6"]) {
        return None;
    }
    let [first, second, third, call, ..] = rest else {
        return None;
    };
    let Expr::Reg(target, 64) = call.indirect.as_ref()? else {
        return None;
    };
    if !matches!(call.flow, Flow::Call(None))
        || !rest[..3].iter().all(|i| matches!(i.flow, Flow::Next))
    {
        return None;
    }
    let (table, method) = match (
        first.effects.as_slice(),
        second.effects.as_slice(),
        third.effects.as_slice(),
    ) {
        (
            [
                Effect::Set(data, 64, Expr::Unary(a, p)),
                Effect::Set(table, 64, Expr::Unary(b, q)),
            ],
            [method],
            [Effect::Set(dst, 64, Expr::Reg(src, 64))],
        ) if a == "load64"
            && b == "load64"
            && data == src
            && dst == "x0"
            && data != table
            && data != target
            && frame::offset(p, "x0") == Some(0)
            && frame::offset(q, "x0") == Some(8) =>
        {
            (table, method)
        }
        (
            [Effect::Set(data, 64, Expr::Unary(a, p))],
            [Effect::Set(table, 64, Expr::Unary(b, q))],
            [method],
        ) if a == "load64"
            && b == "load64"
            && data == "x0"
            && table != "x0"
            && frame::offset(p, "x0") == Some(0)
            && frame::offset(q, &saved["x0"]) == Some(8) =>
        {
            (table, method)
        }
        _ => return None,
    };
    if rest[..3].iter().flat_map(|i| &i.effects).any(
        |e| matches!(e,Effect::Set(dst,..) if matches!(dst.as_str(),"x1"|"x2"|"x7"|"sp"|"x29")),
    ) {
        return None;
    }
    matches!(method,Effect::Set(r,64,Expr::Unary(op,p)) if r==target && r!="x0" && op=="load64" && frame::offset(p,table)==Some(24)).then_some(call.address)
}

// A receiver pair can live in private spills across a loop. Check once
// that the two words come from the same object and cannot be rewritten.
// One use supplies a checked literal, the other a subrange [start,end).
fn spill_pair(g: &Graph) -> Option<(i64, i64)> {
    ssa::local_region::isolated_entry(g, 0)?;
    let entry = &g.blocks.first()?.instructions;
    let (_, end) = ssa::local_region::allocation(g)?;
    let body = entry.get(entry.iter().position(|i| i.address == end)? + 1..)?;
    let pos = body
        .iter()
        .position(|i| i.effects.iter().any(|e| matches!(e, Effect::Store(..))))?;
    let [pair, data, table] = body.get(pos.checked_sub(1)?..=pos + 1)? else {
        return None;
    };
    let [
        Effect::Set(d, 64, Expr::Unary(a, p)),
        Effect::Set(t, 64, Expr::Unary(b, q)),
    ] = pair.effects.as_slice()
    else {
        return None;
    };
    let [
        Effect::Store(64, x, Expr::Reg(u, 64)),
        Effect::Store(64, extra, _),
    ] = data.effects.as_slice()
    else {
        return None;
    };
    let [Effect::Store(64, y, Expr::Reg(v, 64))] = table.effects.as_slice() else {
        return None;
    };
    let (dx, tx) = (frame::offset(x, "sp")?, frame::offset(y, "sp")?);
    if d != u
        || t != v
        || d == t
        || a != "load64"
        || b != "load64"
        || frame::offset(p, "x0") != Some(0)
        || frame::offset(q, "x0") != Some(8)
        || frame::offset(extra, "sp") != dx.checked_add(8)
        || tx < 8
        || tx.checked_add(8)? != dx
        || body[..pos].iter().any(|i| {
            !matches!(i.flow, Flow::Next)
                || i.effects
                    .iter()
                    .any(|e| matches!(e,Effect::Set(d,..) if d=="x0"))
        })
    {
        return None;
    }
    for i in g
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .filter(|i| i.address > end)
    {
        for e in &i.effects {
            match e {
                Effect::Store(_, p, v)
                    if frame::references(v, "sp")
                        || frame::references(v, "x29")
                        || (frame::references(p, "sp")
                            && i.address != data.address
                            && i.address != table.address) =>
                {
                    return None;
                }
                Effect::Opaque | Effect::Ordered(..) => return None,
                _ => {}
            }
        }
    }
    Some((dx, tx))
}

fn subrange(first: &Inst, last: &Inst) -> Option<()> {
    let [Effect::Set(len, 64, Expr::Binary("-", end, start))] = first.effects.as_slice() else {
        return None;
    };
    let [Effect::Set(ptr, 64, Expr::Binary("+", base, index))] = last.effects.as_slice() else {
        return None;
    };
    (len == "x2"
        && ptr == "x1"
        && index == start
        && end != start
        && [start, base]
            .iter()
            .all(|e| matches!(&***e,Expr::Reg(r,64) if r!="x2" && r!="x0")))
    .then_some(())
}

impl Session<'_, '_> {
    pub(super) fn spilled_slices(&self, g: &Graph) -> Option<()> {
        if g.calls.len() != 2
            || g.count() > 256
            || g.calls
                .iter()
                .any(|c| c.target.is_some() || c.tail || c.inferred)
        {
            return None;
        }
        let (data, table) = spill_pair(g)?;
        let reads = reads(g, self.abi, false);
        if reads.observed != 7 || reads.unsupported != 0 || !reads.forwards.is_empty() {
            return None;
        }
        let mut literal = false;
        let mut range = false;
        for c in &g.calls {
            let b = g
                .blocks
                .iter()
                .find(|b| b.instructions.iter().any(|i| i.address == c.address))?;
            let n = b.instructions.iter().position(|i| i.address == c.address)?;
            let Expr::Reg(dst, 64) = b.instructions[n].indirect.as_ref()? else {
                return None;
            };
            if arg(self.abi, dst) != 0 || matches!(dst.as_str(), "sp" | "x29") {
                return None;
            }
            let mut facts = BTreeMap::new();
            let mut loads = BTreeMap::new();
            let mut method = None;
            let mut diff = None;
            let mut add = None;
            for i in &b.instructions[n.saturating_sub(7)..n] {
                if !matches!(i.flow, Flow::Next) {
                    return None;
                }
                pointers::transfer(self.image, self.abi, &mut facts, i);
                for e in &i.effects {
                    let Effect::Set(r, w, v) = e else { continue };
                    if arg(self.abi, r) > 4 {
                        return None;
                    }
                    if r == dst {
                        method = match v {
                            Expr::Unary(op, p)
                                if *w == 64
                                    && op == "load64"
                                    && frame::offset(p, dst) == Some(24)
                                    && loads.get(dst) == Some(&table) =>
                            {
                                Some(i.address)
                            }
                            _ => None,
                        }
                    }
                    if r == "x2" {
                        diff = Some(i)
                    }
                    if r == "x1" {
                        add = Some(i)
                    }
                    loads.remove(r);
                    if let Expr::Unary(op, p) = v
                        && op == "load64"
                        && let Some(k) = frame::offset(p, "sp")
                    {
                        loads.insert(r.clone(), k);
                    }
                }
            }
            method?;
            if loads.get("x0") != Some(&data) {
                return None;
            }
            if let (Some(&p), Some(&n)) = (facts.get("x1"), facts.get("x2")) {
                self.slice_literal(p, n)?;
                literal = true;
            } else {
                let (a, b) = (diff?, add?);
                subrange(a, b)?;
                let [Effect::Set(_, _, Expr::Binary(_, _, index))] = a.effects.as_slice() else {
                    return None;
                };
                if a.address >= b.address
                    || b.address.checked_add(4)? != c.address
                    || b.address - a.address > 24
                    || g.blocks
                        .iter()
                        .flat_map(|b| &b.instructions)
                        .filter(|i| i.address > a.address && i.address < b.address)
                        .flat_map(|i| &i.effects)
                        .any(|e| matches!(e,Effect::Set(d,..) if frame::references(index,d)))
                {
                    return None;
                }
                range = true;
            }
        }
        (range && literal).then_some(())
    }
}
