//! Cross-check receiver contracts against values that survive other calls.
//! These are local argument inferences. The indirect operand stays live.
use super::*;
use callbacks::{copy, load};
mod pairs;
mod records;
mod shared;
use records::{
    buffered_alternatives, copied_context, corroborate_records, parallel_record, reused_word,
};

pub(super) fn before(g: &Graph, pc: u64) -> Option<(&Block, usize)> {
    let b = g.blocks.get(
        g.blocks
            .partition_point(|b| b.address <= pc)
            .checked_sub(1)?,
    )?;
    Some((
        b,
        b.instructions
            .binary_search_by_key(&pc, |i| i.address)
            .ok()?,
    ))
}
fn saved(r: &str) -> bool {
    Abi::Arm64.preserved(r) && !matches!(r, "sp" | "x29")
}
fn open(s: &CallInputs) -> bool {
    s.partial_reason == Some("indirect target")
        && s.target.is_none()
        && s.machine_inputs.is_empty()
        && s.stack_arguments.is_empty()
        && s.prototype.is_none()
        && s.fixed_stack_slots == 0
}

impl Session<'_, '_> {
    pub(super) fn method_contracts(&self, g: &Graph, calls: &mut [CallInputs], fuel: &mut usize) {
        if g.count() > 2048 {
            return;
        }
        let mut copied = false;
        for s in calls.iter_mut().filter(|s| open(s)) {
            if self.context_prefix(g, s, fuel).is_some() {
                s.possible.truncate(2);
                s.accept_callback(
                    "inferred receiver and stack context from multiple table implementations",
                );
                continue;
            }
            if let Some(t) = self.default_pair(g, s) {
                s.candidates.push(t);
                s.accept_callback("inferred argument pair from null-selected callback default");
                continue;
            }
            if s.candidates.is_empty() && parallel_record(g, s).is_some() {
                s.accept_callback("inferred receiver and record shared by alternate direct call");
                continue;
            }
            if s.candidates.is_empty() && copied_context(g, s).is_some() {
                copied = true;
                s.accept_callback("inferred receiver, context and copied local record");
                continue;
            }
            if s.callback_setup == ["x0"]
                && s.possible.len() == 1
                && !s.candidates.is_empty()
                && s.excluded == ["x2", "x3", "x4", "x5", "x6", "x7"]
                && self.unary_wrappers(g, s, fuel).is_some()
            {
                s.accept_callback("inferred receiver from matching unary wrappers");
            }
        }
        if g.count() <= 512 && calls.iter().filter(|s| open(s)).count() >= 2 {
            self.trace_pairs(g, calls, fuel);
        }
        if g.count() <= 512 && copied {
            corroborate_records(g, calls);
        }
        if g.count() <= 512 {
            self.shared_methods(g, calls, fuel);
        }
        if let Some(indices) = buffered_alternatives(g, calls) {
            for j in indices {
                calls[j].accept_callback(
                    "inferred saved receiver with bounded bytes or argument record",
                );
            }
        }
        if result_pair(g, calls).is_some() {
            calls[0].possible.push(Argument {
                register: "x0",
                sources: vec![Source::Entry],
                caller_width: None,
                read_width: None,
                value: None,
                literal: None,
            });
            for s in calls {
                s.machine_inputs.push("x8".into());
                s.accept_callback(
                    "inferred receiver and X8 result storage from repeated pair reads",
                );
            }
        }
    }

    // A leaf thunk walking a pointer chain into a known unary import
    // cannot consume another register or the incoming stack. For a
    // nested function pointer require a preceding scalar import too.
    fn unary_wrappers(&self, g: &Graph, s: &CallInputs, fuel: &mut usize) -> Option<()> {
        let (b, n) = before(g, s.address)?;
        let prior = &b.instructions[..n];
        let mut nested = false;
        for &t in &s.candidates {
            *fuel = fuel.checked_sub(16)?;
            let child = self.graph_limit(t, 8).ok()?;
            let [block] = child.blocks.as_slice() else {
                return None;
            };
            if !child.warnings.is_empty() {
                return None;
            }
            match block.instructions.as_slice() {
                [first, second, tail] if matches!(tail.flow, Flow::Tail(_)) => {
                    let Flow::Tail(dest) = tail.flow else {
                        return None;
                    };
                    let proto = self.known_signature(dest)?;
                    let [Effect::Set(tmp, 64, _)] = first.effects.as_slice() else {
                        return None;
                    };
                    if proto.variadic
                        || proto.parameters.len() != 1
                        || tail.indirect.is_some()
                        || !load(first, tmp, "x0", 0)
                        || !load(second, "x0", tmp, 0)
                    {
                        return None;
                    }
                }
                [_, _, receiver, inner, result, _, ret] if matches!(ret.flow, Flow::Return) => {
                    ssa::local_region::isolated_entry(&child, 0)?;
                    let Flow::Call(Some(target)) = inner.flow else {
                        return None;
                    };
                    if !load(receiver, "x0", "x0", 0)
                        || !matches!(result.effects.as_slice(),[Effect::Set(d,_,Expr::Imm(_))] if d=="x0")
                    {
                        return None;
                    }
                    let helper = self.graph_limit(target, 6).ok()?;
                    ssa::local_region::isolated_entry(&helper, 0)?;
                    let [body] = helper.blocks.as_slice() else {
                        return None;
                    };
                    let [_, _, invoke, _, end] = body.instructions.as_slice() else {
                        return None;
                    };
                    if !matches!(invoke.flow, Flow::Call(None))
                        || !matches!(&invoke.indirect,Some(Expr::Reg(r,64)) if r=="x0")
                        || !matches!(end.flow, Flow::Return)
                    {
                        return None;
                    }
                    nested = true;
                }
                _ => return None,
            }
        }
        if nested {
            let [.., prev, slot, arg] = prior else {
                return None;
            };
            let Flow::Call(Some(t)) = prev.flow else {
                return None;
            };
            let proto = self.known_signature(t)?;
            let Expr::Reg(dst, 64) = b.instructions[n].indirect.as_ref()? else {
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
            let receiver = copy(arg, "x0")?;
            if !s.clean_callback
                || proto.variadic
                || !matches!(proto.result, ssa::Type::Signed(_) | ssa::Type::Unsigned(_))
                || !saved(&receiver)
                || !saved(table)
                || &receiver == table
                || !load(
                    slot,
                    dst,
                    table,
                    s.callback_load.as_ref()?.offset.try_into().ok()?,
                )
            {
                return None;
            }
        }
        Some(())
    }
}

// The same method is invoked twice on the original receiver. X8 is
// re-established before each call, and both words are read immediately
// afterwards. Keep the reloads and the machine input explicit.
fn result_pair(g: &Graph, calls: &[CallInputs]) -> Option<()> {
    let [a, b] = calls else { return None };
    if !calls.iter().all(|s| open(s) && s.candidates.is_empty())
        || !a.possible.is_empty()
        || b.callback_setup != ["x0"]
        || b.possible.len() != 1
        || b.excluded.len() != 6
        || a.callback_load.as_ref()?.instructions != b.callback_load.as_ref()?.instructions
    {
        return None;
    }
    let layout = ssa::local_region::entry_layout(g)?;
    let (bytes, end) = ssa::local_region::allocation(g)?;
    if !layout.released || bytes != 16 {
        return None;
    }
    let (entry, n) = before(g, a.address)?;
    let start = entry.instructions.iter().position(|i| i.address == end)? + 1;
    let [save, slot, out] = entry.instructions.get(start..n)? else {
        return None;
    };
    let [Effect::Set(receiver, 64, _)] = save.effects.as_slice() else {
        return None;
    };
    let Expr::Reg(target, 64) = entry.instructions[n].indirect.as_ref()? else {
        return None;
    };
    if !saved(target)
        || !saved(receiver)
        || target == receiver
        || copy(save, receiver)? != "x0"
        || !load(
            slot,
            target,
            "x1",
            a.callback_load.as_ref()?.offset.try_into().ok()?,
        )
        || copy(out, "x8")? != "sp"
    {
        return None;
    }
    let (retry, m) = before(g, b.address)?;
    if m != 2
        || !entry.successors.contains(&retry.address)
        || g.blocks
            .iter()
            .filter(|p| p.successors.contains(&retry.address))
            .count()
            != 1
        || copy(&retry.instructions[0], "x8")? != "sp"
        || copy(&retry.instructions[1], "x0")? != *receiver
        || retry.instructions[m].indirect != entry.instructions[n].indirect
    {
        return None;
    }
    for (block, pos) in [(entry, n), (retry, m)] {
        let [
            Effect::Set(_, 64, Expr::Unary(x, p)),
            Effect::Set(_, 64, Expr::Unary(y, q)),
        ] = block.instructions.get(pos + 1)?.effects.as_slice()
        else {
            return None;
        };
        if x != "load64"
            || y != "load64"
            || frame::offset(p, "sp") != Some(0)
            || frame::offset(q, "sp") != Some(8)
        {
            return None;
        }
    }
    for i in &entry.instructions[n + 1..] {
        for e in &i.effects {
            match e {
                Effect::Set(d, ..) if d == receiver || d == target || d == "sp" => return None,
                Effect::Store(..) | Effect::Opaque | Effect::Ordered(..) => return None,
                _ => {}
            }
        }
    }
    Some(())
}

// A method can tail-dispatch through the same slot it called earlier.
// Require a matched save/restore of LR and no operations between the
// target load and the branch except the verified epilogue.
pub(super) fn repeated_tail(g: &mut Graph) -> Option<()> {
    if g.count() > 512
        || !g
            .warnings
            .iter()
            .any(|w| w.starts_with("unresolved indirect branch"))
    {
        return None;
    }
    let mut jumps = g.blocks.iter().filter_map(|b| {
        let last = b.instructions.last()?;
        matches!(last.flow, Flow::Indirect).then_some((b, last))
    });
    let (block, br) = jumps.next()?;
    if jumps.next().is_some() || !br.text.starts_with("br ") || !br.effects.is_empty() {
        return None;
    }
    let Expr::Reg(dst, 64) = br.indirect.as_ref()? else {
        return None;
    };
    if !(2..=17).any(|n| *dst == format!("x{n}")) {
        return None;
    }
    let code = &block.instructions;
    let loaded = code[..code.len() - 1].iter().rposition(|i| {
        i.effects
            .iter()
            .any(|e| matches!(e,Effect::Set(r,_,_) if r==dst))
    })? + 1;
    // Size-optimized code keeps the receiver in a preserved register
    // and copies it back after loading the method pointer.
    let receiver = copy(code.get(loaded)?, "x0").filter(|r| saved(r));
    let restore = loaded + usize::from(receiver.is_some());
    let object = receiver.as_deref().unwrap_or("x0");
    if restore >= code.len() {
        return None;
    }
    if !code[restore..code.len() - 1]
        .iter()
        .flat_map(|i| &i.effects)
        .any(|e| matches!(e,Effect::Set(r,64,_) if r=="x30"))
    {
        return None;
    }
    let slot = |ops: &[Inst], target: &str| {
        let [.., table, method] = ops else {
            return None;
        };
        let [Effect::Set(r, 64, Expr::Unary(op, p))] = method.effects.as_slice() else {
            return None;
        };
        if r != target || op != "load64" || !matches!(method.flow, Flow::Next) {
            return None;
        }
        let [Effect::Set(base, 64, _)] = table.effects.as_slice() else {
            return None;
        };
        if base == object || base == "x0" || !load(table, base, object, 0) {
            return None;
        }
        let off = frame::offset(p, base)?;
        (off >= 0 && off % 8 == 0).then_some(off)
    };
    let offset = slot(&code[..loaded], dst)?;
    let repeated = g.calls.iter().any(|s| {
        let Some((b, n)) = before(g, s.address) else {
            return false;
        };
        let i = &b.instructions[n];
        let Some(Expr::Reg(reg, 64)) = &i.indirect else {
            return false;
        };
        if !matches!(i.flow, Flow::Call(None)) || i.tlv || reg == "x0" {
            return false;
        }
        (0..=4.min(n)).any(|skip| {
            let (head, middle) = b.instructions[..n].split_at(n - skip);
            if slot(head,reg)!=Some(offset){return false;}
            if receiver.is_some(){
                let [first,rest @ ..]=middle else{return false};
                return copy(first,"x0").as_deref()==Some(object) && (rest.is_empty() ||
                    matches!(rest,[arg] if reg!="x1" && copy(arg,"x1").is_some_and(|r|saved(&r))));
            }
            middle.iter().all(|i|{
                let [Effect::Set(r,64,Expr::Reg(_,64))]=i.effects.as_slice() else{return false};
                matches!(i.flow,Flow::Next) && saved(r) && r!=reg
            })
        })
    });
    if !repeated {
        return None;
    }
    let pc = br.address;
    let index = g
        .warnings
        .iter()
        .position(|w| w == &format!("unresolved indirect branch at {pc:#x}"))?;
    let old = std::mem::replace(
        &mut g.warnings[index],
        format!("unresolved indirect call at {pc:#x} (inferred tail call)"),
    );
    g.calls.push(Site {
        caller: g.function.address,
        address: pc,
        target: None,
        tail: true,
        inferred: true,
        instruction: br.text.clone(),
    });
    let hidden = frame::hidden(g, Abi::Arm64);
    if !code[restore..code.len() - 1]
        .iter()
        .all(|i| hidden.contains(&i.address))
    {
        g.warnings[index] = old;
        g.calls.pop();
        return None;
    }
    g.calls.sort_by_key(|c| c.address);
    Some(())
}

impl Session<'_, '_> {
    // Recover the receiver even when an implementation does not read
    // it. Both sites must share their entire observed implementation set.
    pub(super) fn virtual_arguments(
        &self,
        g: &Graph,
        sites: &mut [CallInputs],
        fuel: &mut usize,
    ) -> Option<()> {
        let [a, b] = sites else { return None };
        if !open(a)
            || !open(b)
            || a.callback_load.as_ref()?.offset != b.callback_load.as_ref()?.offset
        {
            return None;
        }
        let index = self.candidates.methods(self)?;
        let targets = index.at(self, g, a);
        if targets.is_empty() || targets.len() > 8 || targets != index.at(self, g, b) {
            return None;
        }
        for &t in &targets {
            if !matches!(self.candidate_inputs(t, fuel, false)?, 2 | 3) {
                return None;
            }
        }
        let masks = BTreeMap::from([(a.address, 3), (b.address, 3)]);
        let args = arguments::recover(
            g,
            self.abi,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &masks,
            None,
        );
        if args.len() != 2 {
            return None;
        }
        for (site, check) in sites.iter().zip(&args) {
            let (block, n) = before(g, site.address)?;
            let Expr::Reg(target, 64) = block.instructions[n].indirect.as_ref()? else {
                return None;
            };
            if check.address != site.address
                || check.possible.iter().any(|v| v.register != target)
                || !check.arguments.as_ref().is_some_and(|args| {
                    args.len() == 2
                        && args.iter().all(|v| {
                            !v.sources.is_empty()
                                && v.sources
                                    .iter()
                                    .all(|s| matches!(s, Source::Entry | Source::Write(_)))
                        })
                })
            {
                return None;
            }
        }
        for (site, check) in sites.iter_mut().zip(args) {
            site.candidates.clone_from(&targets);
            site.possible = check.arguments?;
            site.accept_callback(super::VIRTUAL);
        }
        Some(())
    }
}

impl Session<'_, '_> {
    // Observed targets are evidence for a prototype, never a direct call.
    pub(super) fn virtual_contract(
        &self,
        s: &mut ssa::Ssa,
        g: &Graph,
        sites: &mut [CallInputs],
        context: Option<&objects::Context>,
    ) -> Option<objects::Context> {
        use ssa::{Op, Type};
        let [a, b] = &*sites else { return None };
        if a.site_evidence != Some(VIRTUAL)
            || b.site_evidence != Some(VIRTUAL)
            || a.candidates != b.candidates
        {
            return None;
        }
        let tables = self
            .candidates
            .methods(self)?
            .receivers
            .get(&g.function.address)?;
        let mut calls = Vec::new();
        for (i, v) in s.values.iter().enumerate() {
            let Op::Call {
                target: None,
                indirect: Some(id),
                arguments,
                partial: false,
                ..
            } = &v.op
            else {
                continue;
            };
            let (base, _, off) = s.slot_load(*id)?;
            let site = arguments::at(sites, v.address)?;
            if arguments.first() != Some(&base)
                || !matches!(s.values[base].op, Op::Input)
                || s.values[base].location != "x0"
                || off != site.callback_load.as_ref()?.offset
            {
                return None;
            }
            let targets = tables
                .iter()
                .map(|t| self.image.table_pointer(t.checked_add(off)?))
                .collect::<Option<BTreeSet<_>>>()?;
            if !targets.iter().copied().eq(a.candidates.iter().copied()) {
                return None;
            }
            calls.push(i);
        }
        if calls.len() != 2 {
            return None;
        }
        let mut ctx = context.cloned().unwrap_or_default();
        if ctx.receivers.get("x0").is_some_and(|t| !tables.contains(t)) {
            return None;
        }
        if tables.len() == 1 {
            ctx.receivers.insert("x0".into(), *tables.first()?);
        }
        let mut consensus = None;
        for &t in &a.candidates {
            let Ok(leaf) = self.graph_limit(t, 256) else {
                return Some(ctx);
            };
            if !leaf.calls.is_empty() || !leaf.warnings.is_empty() {
                return Some(ctx);
            }
            let Some(body) = ssa::build(
                &leaf,
                self.abi,
                &Default::default(),
                &Default::default(),
                &[],
                None,
                &Default::default(),
            ) else {
                return Some(ctx);
            };
            if !body.convention.scalar()
                || !matches!(
                    body.result,
                    Type::Bits(32 | 64)
                        | Type::Bool
                        | Type::Unsigned(32 | 64)
                        | Type::Signed(32 | 64)
                        | Type::Pointer { .. }
                )
                || consensus.is_some_and(|old| old != body.result)
            {
                return Some(ctx);
            }
            consensus = Some(body.result);
        }
        if let Some(ty) = consensus
            && calls.iter().all(|&i| {
                matches!(s.values[i].ty, Type::Unknown | Type::Bits(64)) || s.values[i].ty == ty
            })
        {
            for site in sites {
                site.virtual_result = Some(ty);
            }
            for i in calls {
                s.values[i].ty = ty;
            }
        }
        Some(ctx)
    }
}

// A nullable callback with a local default. Keep the dynamic target live,
// even when we can corroborate its argument prefix with the default body.
impl Session<'_, '_> {
    fn default_pair(&self, g: &Graph, s: &CallInputs) -> Option<u64> {
        if s.callback_setup != ["x0", "x1"] || s.possible.len() != 2 || !s.candidates.is_empty() {
            return None;
        }
        let (b, n) = before(g, s.address)?;
        let [prefix @ .., cmp, select, pair, first] = &b.instructions[..n] else {
            return None;
        };
        let Expr::Reg(dest, 64) = b.instructions[n].indirect.as_ref()? else {
            return None;
        };
        let [Effect::Compare(Expr::Reg(r, 64), Expr::Imm(0), 64)] = cmp.effects.as_slice() else {
            return None;
        };
        let [Effect::Set(d, 64, Expr::Select(test, yes, no))] = select.effects.as_slice() else {
            return None;
        };
        let (fallback, other) = match **test {
            Expr::Condition("==") => (yes, no),
            Expr::Condition("!=") => (no, yes),
            _ => return None,
        };
        if d != dest || **other != Expr::Reg(r.clone(), 64) || arg(self.abi, d) != 0 {
            return None;
        }
        let [
            Effect::Set(a, 64, Expr::Unary(x, p)),
            Effect::Set(b, 64, Expr::Unary(y, q)),
        ] = pair.effects.as_slice()
        else {
            return None;
        };
        if x != "load64"
            || y != "load64"
            || b != "x1"
            || a == d
            || a == b
            || frame::offset(p, "x0") != Some(0)
            || frame::offset(q, "x0") != Some(8)
            || copy(first, "x0")? != *a
        {
            return None;
        }
        let mut facts = BTreeMap::new();
        for i in prefix {
            pointers::transfer(self.image, self.abi, &mut facts, i);
        }
        let t = pointers::eval(self.image, &facts, fallback)?;
        if !self.names.contains_key(&t) || self.is_import(t) {
            return None;
        }
        let (facts, _) =
            self.dispatch_reads(t, &Default::default(), &mut 1024, 6, &mut BTreeSet::new())?;
        matches!(facts.observed, 2 | 3).then_some(t)
    }
}

// A setup on just one predecessor can survive in the possible list while
// other paths kill the same register. Require a fresh receiver + stack
// context, and independent table implementations that agree on the prefix.
impl Session<'_, '_> {
    fn context_prefix(&self, g: &Graph, s: &CallInputs, fuel: &mut usize) -> Option<()> {
        let [first, second, extra] = s.possible.as_slice() else {
            return None;
        };
        if !(2..=8).contains(&s.candidates.len())
            || s.callback_setup != ["x0", "x1"]
            || first.register != "x0"
            || second.register != "x1"
            || s.callback_load.is_none()
            || !extra.sources.contains(&Source::Entry)
            || !extra
                .sources
                .iter()
                .any(|x| matches!(x, Source::Clobbered(_)))
        {
            return None;
        }
        let (block, n) = before(g, s.address)?;
        let [.., setup, receiver] = &block.instructions[..n] else {
            return None;
        };
        if !saved(&copy(receiver, "x0")?)
            || !matches!(setup.effects.as_slice(),[Effect::Set(r,64,v)] if r=="x1" && frame::offset(v,"sp").is_some_and(|d|d>=0))
            || extra.sources.iter().any(|x| match x {
                Source::Entry | Source::Clobbered(_) => false,
                Source::Write(pc) => block.instructions[..n].iter().any(|i| i.address == *pc),
                _ => true,
            })
        {
            return None;
        }
        let bit = arg(self.abi, extra.register);
        if bit < 4 {
            return None;
        }
        for &t in &s.candidates {
            let body = self.graph_limit(t, (*fuel).min(256)).ok()?;
            *fuel = fuel.checked_sub(body.count())?;
            let facts = reads(&body, self.abi, false);
            if !body.warnings.is_empty()
                || facts.observed & !3 != 0
                || facts.observed & 1 == 0
                || facts.uncertain != 0
                || facts.unsupported != 0
            {
                return None;
            }
            // A forwarded register may be consumed by a helper even if
            // the implementation never reads it directly. Check each edge,
            // including terminal calls. Keep this a local inference.
            for (&dest, &mask) in &facts.forwards {
                if mask & bit == 0 {
                    continue;
                }
                if let Some(sig) = self.known_signature(dest) {
                    if sig.variadic || sig.parameters.len() > bit.trailing_zeros() as usize {
                        return None;
                    }
                } else {
                    if self.is_import(dest) {
                        return None;
                    }
                    let helper = self.graph_limit(dest, (*fuel).min(512)).ok()?;
                    *fuel = fuel.checked_sub(helper.count())?;
                    let uses = reads(&helper, self.abi, false);
                    if (uses.observed | uses.unsupported | uses.uncertain) & bit != 0 {
                        return None;
                    }
                }
            }
        }
        Some(())
    }
}
