//! Follow a data/table pair from concrete callers through saved registers
//! and private spills. Observed implementations constrain this invocation
//! only. Never replace the jump or assign a signature to a slot.
use super::*;
use callbacks::copy;
use methods::before;

fn saved(r: &str) -> bool {
    Abi::Arm64.preserved(r) && !matches!(r, "sp" | "x29")
}

// Walk every predecessor back to the original entry value. Reject
// ambiguous writes, exposed spill addresses and unbalanced stack changes.
fn origin(g: &Graph, pc: u64, r: &str, input: &str) -> Option<()> {
    let (b, n) = before(g, pc)?;
    let mut work = vec![(b, n, r.to_owned(), None::<i64>)];
    let mut seen = BTreeSet::new();
    let mut entry = false;
    let mut fuel = 4096usize;
    'path: while let Some((b, n, mut reg, mut spill)) = work.pop() {
        if !seen.insert((b.address, n, reg.clone(), spill)) {
            continue;
        }
        for i in b.instructions[..n].iter().rev() {
            fuel = fuel.checked_sub(1)?;
            if spill.is_none() && matches!(i.flow, Flow::Call(_)) && !saved(&reg) {
                return None;
            }
            for e in i.effects.iter().rev() {
                match e {
                    Effect::Opaque => return None,
                    Effect::Ordered(dst, op)
                        if spill.is_none() && dst.as_ref() == Some(&reg)
                            || spill.is_some()
                                && op.kind != crate::ordered::Access::Load
                                && op.operands.iter().any(|v| {
                                    frame::references(v, "sp") || frame::references(v, "x29")
                                }) =>
                    {
                        return None;
                    }
                    Effect::Set(d, _, _) if d == "sp" && spill.is_some() => return None,
                    Effect::Set(d, w, v) if spill.is_none() && *d == reg => {
                        if *w != 64 {
                            return None;
                        }
                        match v {
                            Expr::Reg(src, 64) => reg = src.clone(),
                            Expr::Unary(op, p) if op == "load64" => {
                                let k = frame::offset(p, "sp")?;
                                if k < 0 || k % 8 != 0 {
                                    return None;
                                }
                                spill = Some(k);
                            }
                            _ => return None,
                        }
                    }
                    Effect::Set(_, _, v)
                        if spill.is_some()
                            && frame::references(v, "sp")
                            && !matches!(v, Expr::Unary(..)) =>
                    {
                        if frame::offset(v, "sp")? < spill?.checked_add(8)? {
                            return None;
                        }
                    }
                    Effect::Store(w, p, v) if spill.is_some() => {
                        if frame::references(p, "x29") || frame::references(v, "sp") {
                            return None;
                        }
                        if !frame::references(p, "sp") {
                            continue;
                        }
                        let k = frame::offset(p, "sp")?;
                        if k < spill?.checked_add(8)?
                            && k.checked_add(i64::from(w.div_ceil(8)))? > spill?
                        {
                            if k != spill?
                                || *w != 64
                                || !matches!(v,Expr::Reg(x,64) if x==input)
                                || b.address != g.function.address
                            {
                                return None;
                            }
                            spill = None;
                            reg = input.to_owned();
                        }
                    }
                    _ => {}
                }
            }
        }
        if b.address == g.function.address {
            if reg != input
                || spill.is_some()
                || g.blocks.iter().any(|p| p.successors.contains(&b.address))
            {
                return None;
            }
            entry = true;
            continue 'path;
        }
        let mut parents = g
            .blocks
            .iter()
            .filter(|p| p.successors.contains(&b.address))
            .peekable();
        parents.peek()?;
        work.extend(parents.map(|p| (p, p.instructions.len(), reg.clone(), spill)));
    }
    entry.then_some(())
}

fn slot<'a>(i: &'a Inst, target: &str) -> Option<(&'a str, i64)> {
    let [Effect::Set(d, 64, Expr::Unary(op, p))] = i.effects.as_slice() else {
        return None;
    };
    let Expr::Binary("+", b, k) = &**p else {
        return None;
    };
    let (Expr::Reg(r, 64), Expr::Imm(n)) = (&**b, &**k) else {
        return None;
    };
    (op == "load64" && d == target && *n >= 0 && *n % 8 == 0).then_some((r, *n))
}

fn only_pair_setup(code: &[Inst]) -> bool {
    code.iter().all(|i| {
        i.effects.iter().all(|e| match e {
            Effect::Set(r, _, _) => !matches!(r.as_str(), "x2" | "x3" | "x4" | "x5" | "x6" | "x7"),
            Effect::Store(..) => true,
            _ => false,
        })
    })
}

// A conditional branch may separate the last call from the two moves.
// Cross only unique predecessors, stopping at a caller-save clobber.
fn pair_after_call(g: &Graph, pc: u64) -> Option<()> {
    let (mut b, mut n) = before(g, pc)?;
    for _ in 0..4 {
        let code = &b.instructions[..n];
        if let Some(j) = code.iter().rposition(|i| matches!(i.flow, Flow::Call(_))) {
            return only_pair_setup(&code[j + 1..]).then_some(());
        }
        if !only_pair_setup(code) || b.address == g.function.address {
            return None;
        }
        let mut pred = g
            .blocks
            .iter()
            .filter(|p| p.successors.contains(&b.address));
        let parent = pred.next()?;
        if pred.next().is_some() {
            return None;
        }
        b = parent;
        n = b.instructions.len();
    }
    None
}

fn direct_method(g: &Graph) -> Option<i64> {
    let [site, ..] = g.calls.as_slice() else {
        return None;
    };
    let (b, n) = before(g, site.address)?;
    if b.address != g.function.address || site.target.is_some() {
        return None;
    }
    let call = &b.instructions[n];
    let Expr::Reg(target, 64) = call.indirect.as_ref()? else {
        return None;
    };
    let (base, k) = slot(b.instructions.get(n.checked_sub(1)?)?, target)?;
    if !only_pair_setup(&b.instructions[..n])
        || base != "x1"
        || !matches!(call.flow, Flow::Call(None))
        || !results::reads_second(g, b, n + 1, "x1")
    {
        return None;
    }
    origin(g, site.address, "x0", "x0")?;
    origin(g, site.address, "x1", "x1")?;
    Some(k)
}

fn forwarded_method(g: &Graph, nearby: &[Graph]) -> Option<i64> {
    if let Some(k) = direct_method(g) {
        return Some(k);
    }
    let s = g.calls.first()?;
    let (b, n) = before(g, s.address)?;
    if b.address != g.function.address || !only_pair_setup(&b.instructions[..n]) {
        return None;
    }
    let child = nearby
        .iter()
        .find(|c| Some(c.function.address) == s.target)?;
    origin(g, s.address, "x0", "x0")?;
    origin(g, s.address, "x1", "x1")?;
    direct_method(child)
}

impl Session<'_, '_> {
    fn tables_at(&self, g: &Graph, pc: u64, depth: u8) -> Option<BTreeSet<u64>> {
        let mut state = self.incoming_facts(g, false);
        let (b, n) = before(g, pc)?;
        let mut facts = state.remove(&b.address)?;
        for i in &b.instructions[..n] {
            pointers::transfer(self.image, self.abi, &mut facts, i);
        }
        if let Some(&t) = facts.get("x1") {
            return self.dispatch_address(t).then_some(BTreeSet::from([t]));
        }
        origin(g, pc, "x1", "x1")?;
        origin(g, pc, "x0", "x0")?;
        self.entry_tables(g.function.address, depth)
    }

    fn entry_tables(&self, entry: u64, depth: u8) -> Option<BTreeSet<u64>> {
        if depth == 0 {
            return None;
        }
        let mut tables = BTreeSet::new();
        for owner in self.observed_owners(entry)? {
            let g = self.graph_limit(owner, 512).ok()?;
            let mut found = false;
            for site in g.calls.iter().filter(|s| s.target == Some(entry)) {
                if site.inferred
                    || owner == entry
                    || g.warnings.iter().any(|w| {
                        !w.starts_with("control stops at ")
                            && !w.starts_with("unresolved indirect call at ")
                    })
                {
                    return None;
                }
                if depth > 1 {
                    pair_after_call(&g, site.address)?;
                }
                found = true;
                tables.extend(self.tables_at(&g, site.address, depth - 1)?);
            }
            if !found {
                return None;
            }
        }
        (2..=8).contains(&tables.len()).then_some(tables)
    }

    fn methods_agree(&self, tables: &BTreeSet<u64>, offset: i64, want_pair: bool) -> Option<()> {
        let mut seen = BTreeSet::new();
        let mut receiver = false;
        for &table in tables {
            let t = self
                .image
                .table_pointer(table.checked_add_signed(offset)?)?;
            if !seen.insert(t) {
                continue;
            }
            let g = self.graph_limit(t, 128).ok()?;
            let facts = reads(&g, Abi::Arm64, false);
            if !g.warnings.is_empty()
                || facts.observed & !1 != 0
                || facts.uncertain != 0
                || facts.forwards.iter().any(|(&dest, &m)| {
                    m & 0xe != 0
                        && !self.graph_limit(dest, 2).is_ok_and(|g| {
                            g.count() == 1
                                && matches!(g.blocks[0].instructions[0].flow, Flow::Return)
                        })
                })
            {
                return None;
            }
            receiver |= facts.observed == 1;
            if want_pair
                && results::infer(&g, true, &results::Results::new(), "x1")
                    != Some(ReturnConvention::Pair { second_bits: 64 })
            {
                return None;
            }
        }
        (seen.len() >= 2 && receiver).then_some(())
    }

    pub(super) fn forwarded_tables(
        &self,
        g: &Graph,
        nearby: &[Graph],
        calls: &mut [CallInputs],
        args: &mut Vec<String>,
    ) {
        if g.count() > 512 || self.names.len() > 1024 {
            return;
        }
        for site in calls.iter_mut().filter(|c| {
            c.partial
                && matches!(
                    c.partial_reason,
                    Some("incomplete callee reads" | "forwarded uncertainty")
                )
                && c.target.is_some()
                && c.prototype.is_none()
                && c.fixed_stack_slots == 0
                && c.stack_arguments.is_empty()
                && c.site_evidence.is_none()
        }) {
            let Some(child) = nearby
                .iter()
                .find(|c| Some(c.function.address) == site.target)
            else {
                continue;
            };
            let Some((b, n)) = before(g, site.address) else {
                continue;
            };
            if b.instructions[n].indirect.is_some() {
                continue;
            }
            if site.arguments.is_none() && site.excluded == ["x2", "x3", "x4", "x5", "x6", "x7"] {
                // X1 can carry stale values across a join, but a fresh
                // setup or an unknown source prevents narrowing the call.
                if site.possible.iter().any(|a| {
                    a.register != "x1"
                        || !a.sources.iter().any(|s| matches!(s, Source::Clobbered(_)))
                        || a.sources.iter().any(|s| match s {
                            Source::Clobbered(_) => false,
                            Source::Write(pc) => {
                                b.instructions[..n].iter().any(|i| i.address == *pc)
                            }
                            _ => true,
                        })
                }) {
                    continue;
                }
                let [block] = child.blocks.as_slice() else {
                    continue;
                };
                let [mov, jump] = block.instructions.as_slice() else {
                    continue;
                };
                let Some(data) = copy(mov, "x0") else {
                    continue;
                };
                let Some(Expr::Reg(target, 64)) = &jump.indirect else {
                    continue;
                };
                let [.., load] = &b.instructions[..n] else {
                    continue;
                };
                let Some((table, k)) = slot(load, target) else {
                    continue;
                };
                if !saved(&data)
                    || !saved(table)
                    || data == table
                    || target != "x8"
                    || !matches!(jump.flow, Flow::Indirect)
                    || origin(g, load.address, &data, "x0").is_none()
                    || origin(g, load.address, table, "x1").is_none()
                {
                    continue;
                }
                let Some(tables) = self.entry_tables(g.function.address, 1) else {
                    continue;
                };
                let pair = results::reads_second(g, b, n + 1, "x1");
                if self.methods_agree(&tables, k, pair).is_none() {
                    continue;
                }
                site.arguments = Some(vec![]);
                site.machine_inputs = vec![target.clone(), data];
                if pair {
                    site.convention = ReturnConvention::Pair { second_bits: 64 };
                }
            } else if site
                .arguments
                .as_ref()
                .is_some_and(|a| a.len() == 1 && a[0].register == "x1")
            {
                let Some(k) = forwarded_method(child, nearby) else {
                    continue;
                };
                let depth = if site.possible.is_empty() { 2 } else { 1 };
                let Some(tables) = self.tables_at(g, site.address, depth) else {
                    continue;
                };
                if self.methods_agree(&tables, k, true).is_none() {
                    continue;
                }
                let x0 = if site.possible.is_empty()
                    && b.address == g.function.address
                    && only_pair_setup(&b.instructions[..n])
                    && origin(g, site.address, "x0", "x0").is_some()
                {
                    if !args.iter().any(|r| r == "x0") {
                        args.insert(0, "x0".into());
                    }
                    Argument {
                        register: "x0",
                        sources: vec![Source::Entry],
                        caller_width: None,
                        read_width: None,
                        value: None,
                        literal: None,
                    }
                } else if site.excluded == ["x2", "x3", "x4", "x5", "x6", "x7"]
                    && matches!(site.possible.as_slice(),[a] if a.register=="x0" && matches!(a.sources.as_slice(),[Source::Write(_)]))
                {
                    site.possible.remove(0)
                } else {
                    continue;
                };
                site.arguments.as_mut().unwrap().insert(0, x0);
            } else {
                continue;
            }
            site.possible.clear();
            site.corroborated.clear();
            site.partial = false;
            site.partial_reason = None;
            site.site_evidence = Some(TABLE_PAIR);
        }
    }
}

impl Session<'_, '_> {
    // The same evidence used at the outer wrapper also constrains the
    // actual call through the table. Require agreement at every owner.
    pub(super) fn entry_pair_result(&self, g: &Graph, sites: &mut [CallInputs]) -> Option<()> {
        let offset = direct_method(g)?;
        let site = sites.first_mut()?;
        if site.address != g.calls[0].address
            || site.partial_reason != Some("indirect target")
            || !site.possible.is_empty()
            || !site.convention.scalar()
            || !site.stack_arguments.is_empty()
            || !site.machine_outputs.is_empty()
        {
            return None;
        }
        let mut tables = BTreeSet::new();
        for owner in self.observed_owners(g.function.address)? {
            let parent = self.graph_limit(owner, 512).ok()?;
            let mut found = false;
            for call in parent
                .calls
                .iter()
                .filter(|s| s.target == Some(g.function.address))
            {
                if call.inferred || owner == g.function.address {
                    return None;
                }
                tables.extend(self.tables_at(&parent, call.address, 2)?);
                found = true;
            }
            if !found || tables.len() > 8 {
                return None;
            }
        }
        self.methods_agree(&tables, offset, true)?;
        let targets = tables
            .iter()
            .map(|a| self.image.table_pointer(a.checked_add_signed(offset)?))
            .collect::<Option<BTreeSet<_>>>()?;
        if site.candidates.iter().any(|t| !targets.contains(t)) {
            return None;
        }
        site.candidates = targets.into_iter().collect();
        site.possible.push(Argument {
            register: "x0",
            sources: vec![Source::Entry],
            caller_width: None,
            read_width: Some(64),
            value: None,
            literal: None,
        });
        site.convention = ReturnConvention::Pair { second_bits: 64 };
        site.accept_callback("inferred receiver and two results from observed method tables");
        Some(())
    }
}

// A release adapter invokes a packed (data, context, function) record
// before freeing that very allocation. Constrain this invocation only.
impl Session<'_, '_> {
    pub(super) fn packed_release(&self, g: &Graph, sites: &mut [CallInputs]) -> Option<()> {
        let [call, release] = g.calls.as_slice() else {
            return None;
        };
        let [site, _] = sites else { return None };
        if call.tail
            || !release.tail
            || call.inferred
            || release.inferred
            || !g.warnings.is_empty()
            || site.address != call.address
            || site.partial_reason != Some("incomplete callee reads")
            || !site.possible.is_empty()
            || !site.stack_arguments.is_empty()
            || !site.machine_inputs.is_empty()
            || site.fixed_stack_slots != 0
            || site.prototype.is_some()
            || !matches!(site.arguments.as_deref()?,[a] if a.register=="x0" && a.sources==[Source::Entry])
        {
            return None;
        }
        let (b, n) = before(g, call.address)?;
        if b.address != g.function.address {
            return None;
        }
        let keep = copy(b.instructions.get(n + 1)?, "x0")?;
        if !saved(&keep)
            || copy(b.instructions.get(n.checked_sub(1)?)?, &keep)? != "x0"
            || !only_pair_setup(&b.instructions[..n])
        {
            return None;
        }
        let (end, last) = before(g, release.address)?;
        if end.address != b.address
            || last <= n + 1
            || b.instructions[n + 2..last].iter().any(|i| {
                i.effects
                    .iter()
                    .any(|e| !matches!(e,Effect::Set(r,_,_) if r!="x0"))
            })
        {
            return None;
        }
        let mut dest = release.target?;
        for _ in 0..3 {
            if self.is_import(dest) {
                break;
            }
            let thunk = self.graph_limit(dest, 2).ok()?;
            let [block] = thunk.blocks.as_slice() else {
                return None;
            };
            let [jump] = block.instructions.as_slice() else {
                return None;
            };
            let Flow::Tail(t) = jump.flow else {
                return None;
            };
            if !jump.effects.is_empty() || jump.indirect.is_some() {
                return None;
            }
            dest = t;
        }
        if self.imports.get(&dest)?.name.trim_start_matches('_') != "free" {
            return None;
        }
        let child = self.graph_limit(call.target?, 8).ok()?;
        let [block] = child.blocks.as_slice() else {
            return None;
        };
        let [pair, first, mov, jump] = block.instructions.as_slice() else {
            return None;
        };
        let [
            Effect::Set(second, 64, Expr::Unary(x, p)),
            Effect::Set(target, 64, Expr::Unary(y, q)),
        ] = pair.effects.as_slice()
        else {
            return None;
        };
        let temp = copy(mov, "x0")?;
        if !matches!(pair.flow, Flow::Next)
            || !matches!(jump.flow, Flow::Indirect)
            || !jump.text.starts_with("br ")
            || second != "x1"
            || target != "x2"
            || x != "load64"
            || y != "load64"
            || frame::offset(p, "x0") != Some(8)
            || frame::offset(q, "x0") != Some(16)
            || arg(self.abi, &temp) != 0
            || !callbacks::load(first, &temp, "x0", 0)
            || !matches!(&jump.indirect,Some(Expr::Reg(r,64)) if r==target)
        {
            return None;
        }
        site.partial = false;
        site.partial_reason = None;
        site.site_evidence = Some("inferred packed callback record before release");
        Some(())
    }
}
