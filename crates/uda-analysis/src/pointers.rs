//! Bounded forward must-analysis. A pointer reaches a call only when every
//! incoming path agrees. File slots are hypotheses, never runtime observations.
use super::*;
use objects::Context;
pub(crate) mod candidates;

pub(super) type Facts = BTreeMap<String, u64>;
pub(super) fn eval(image: &Image<'_>, facts: &Facts, e: &Expr) -> Option<u64> {
    match e {
        Expr::Imm(n) => Some(*n as u64),
        Expr::Reg(name, 64) => facts.get(name).copied(),
        Expr::Reg(name, 32) => Some(*facts.get(name)? & 0xffff_ffff),
        Expr::Binary(op, a, b) => {
            let a = eval(image, facts, a)?;
            let b = eval(image, facts, b)?;
            match *op {
                "+" => Some(a.wrapping_add(b)),
                "-" => Some(a.wrapping_sub(b)),
                "&" => Some(a & b),
                "|" => Some(a | b),
                "^" => Some(a ^ b),
                "<<" if b < 64 => Some(a << b),
                _ => None,
            }
        }
        Expr::Select(_, yes, no) => {
            let v = eval(image, facts, yes)?;
            (eval(image, facts, no)? == v).then_some(v)
        }
        Expr::Unary(op, v) if op == "~" => Some(!eval(image, facts, v)?),
        Expr::Unary(op, p) if op == "load64" => {
            let slot = eval(image, facts, p)?;
            image
                .table_pointer(slot)
                .or_else(|| image.linked_pointer(slot))
        }
        _ => None,
    }
}
pub(super) fn transfer(image: &Image<'_>, abi: Abi, facts: &mut Facts, i: &Inst) {
    for e in &i.effects {
        match e {
            Effect::Set(r, width @ (32 | 64), value) => {
                // Wn and 32-bit x86 GPR writes zero the upper half.
                if let Some(v) = eval(image, facts, value) {
                    facts.insert(r.clone(), if *width == 32 { v & 0xffff_ffff } else { v });
                } else {
                    facts.remove(r);
                }
            }
            Effect::Set(r, _, _) => {
                facts.remove(r);
            }
            Effect::Ordered(Some(reg), _) => {
                facts.remove(reg);
            }
            Effect::Opaque => facts.clear(),
            _ => {}
        }
    }
    if matches!(i.flow, Flow::Call(_)) {
        facts.retain(|r, _| abi.preserved(r) || i.tlv && abi.tlv_saved(r));
    }
}

impl Session<'_, '_> {
    /// Keep the address indirect. The descriptor establishes the calling
    /// convention, not the dyld-selected destination. Do not use values
    /// from mutable linker slots to identify the descriptor.
    fn recognize_tlv(&self, g: &mut Graph) -> bool {
        let mut changed = false;
        let mut incoming = self.incoming_facts(g, false);
        for b in &mut g.blocks {
            let Some(mut facts) = incoming.remove(&b.address) else {
                continue;
            };
            let mut loaded = BTreeMap::<String, u64>::new();
            for i in &mut b.instructions {
                if matches!(i.flow, Flow::Call(None) | Flow::Indirect)
                    && let Some(Expr::Reg(r, 64)) = &i.indirect
                    && let Some(desc) = loaded.get(r)
                    && facts.get("x0") == Some(desc)
                {
                    changed |= !i.tlv;
                    i.tlv = true;
                }
                if !matches!(i.flow, Flow::Next) {
                    loaded.clear();
                }
                for e in &i.effects {
                    match e {
                        Effect::Set(dst, w, v) => {
                            let source = match v {
                                Expr::Unary(op, p)
                                    if *w == 64 && op == "load64" && render::pure(p) =>
                                {
                                    eval(self.image, &facts, p)
                                        .filter(|&a| self.image.is_tlv_descriptor(a))
                                }
                                Expr::Reg(src, 64) if *w == 64 => loaded.get(src).copied(),
                                _ => None,
                            };
                            loaded.remove(dst);
                            if let Some(a) = source {
                                loaded.insert(dst.clone(), a);
                            }
                        }
                        Effect::Opaque | Effect::Ordered(..) | Effect::Store(..) => loaded.clear(),
                        _ => {}
                    }
                }
                transfer(self.image, self.abi, &mut facts, i);
                for e in &i.effects {
                    if let Effect::Set(r, _, v) = e
                        && !render::pure(v)
                    {
                        facts.remove(r);
                    }
                }
            }
        }
        changed
    }

    pub(crate) fn pointers(&self, g: &mut Graph, end: u64) {
        if !g.calls.iter().any(|s| s.target.is_none())
            && !g
                .blocks
                .iter()
                .any(|b| matches!(b.instructions.last().map(|i| &i.flow), Some(Flow::Indirect)))
        {
            return;
        }
        if self.abi == Abi::Arm64 && self.image.info().format == "MachO" {
            // Earlier descriptor calls can preserve the base of another
            // descriptor across an edge. Recompute must-facts after each
            // refinement, with bounded work on long chains.
            for _ in 0..4 {
                if !self.recognize_tlv(g) {
                    break;
                }
            }
        }
        // A load through a receiver followed by a bounded slot load.
        // This is also used by hand-written dispatch tables, so describe
        // the slot without inventing a class or method name.
        if self.abi == Abi::Arm64 {
            for b in &mut g.blocks {
                for k in 2..b.instructions.len() {
                    let (prefix, rest) = b.instructions.split_at_mut(k);
                    let call = &mut rest[0];
                    if !matches!(call.flow, Flow::Call(None) | Flow::Indirect) || call.tlv {
                        continue;
                    }
                    let Some(Expr::Reg(dst, 64)) = &call.indirect else {
                        continue;
                    };
                    let [Effect::Set(r, 64, Expr::Unary(load, p))] =
                        prefix[k - 1].effects.as_slice()
                    else {
                        continue;
                    };
                    let [Effect::Set(base, 64, Expr::Unary(first, obj))] =
                        prefix[k - 2].effects.as_slice()
                    else {
                        continue;
                    };
                    if dst == r
                        && load == "load64"
                        && first == "load64"
                        && matches!(&**obj, Expr::Reg(name,64) if name!="sp" && name!="x29")
                        && let Some(off @ 0..=4096) = frame::offset(p, base)
                        && off % 8 == 0
                    {
                        call.table_offset = Some(off as u64);
                    }
                }
            }
        }
        self.resolve_dispatch(g, end, &Facts::new(), &BTreeMap::new());
    }

    pub(super) fn specialize(&self, g: &mut Graph, args: &Context) {
        if !g
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .any(|i| matches!(i.flow, Flow::Call(None) | Flow::Indirect))
        {
            return;
        }
        let end = g
            .blocks
            .iter()
            .filter_map(|b| b.instructions.last().map(|i| i.next))
            .max()
            .unwrap_or_default();
        g.warnings
            .retain(|w| !w.starts_with("unresolved indirect "));
        let targets = self.object_flow(g, args).targets;
        self.resolve_dispatch(g, end, &args.addresses, &targets);
    }

    fn resolve_dispatch(
        &self,
        g: &mut Graph,
        end: u64,
        args: &Facts,
        targets: &BTreeMap<u64, u64>,
    ) {
        let root = g.function.address;
        let mut incoming = self.seeded(g, true, args);
        let mut tails = vec![];
        for b in &mut g.blocks {
            let Some(mut facts) = incoming.remove(&b.address) else {
                continue;
            };
            for i in &mut b.instructions {
                if !i.tlv && matches!(i.flow, Flow::Call(None) | Flow::Indirect) {
                    let jump = matches!(i.flow, Flow::Indirect);
                    let resolved = i
                        .indirect
                        .as_ref()
                        .and_then(|v| eval(self.image, &facts, v))
                        .or_else(|| targets.get(&i.address).copied())
                        .filter(|&a| {
                            (!jump || !(root..end).contains(&a))
                                && self.names.contains_key(&a)
                                && self.image.code_bytes(a).is_ok()
                        });
                    if jump {
                        if let Some(target) = resolved {
                            i.flow = Flow::Tail(target);
                            tails.push(Site {
                                caller: root,
                                address: i.address,
                                target: Some(target),
                                tail: true,
                                inferred: true,
                                instruction: i.text.clone(),
                            });
                        } else {
                            g.warnings
                                .push(format!("unresolved indirect branch at {:#x}", i.address));
                        }
                    } else if let Some(target) = resolved {
                        i.flow = Flow::Call(Some(target));
                        let idx = g
                            .calls
                            .binary_search_by_key(&i.address, |s| s.address)
                            .unwrap();
                        g.calls[idx].target = Some(target);
                        g.calls[idx].inferred = true;
                    } else {
                        g.warnings
                            .push(format!("unresolved indirect call at {:#x}", i.address));
                    }
                }
                transfer(self.image, self.abi, &mut facts, i);
            }
        }
        if !tails.is_empty() {
            g.calls.extend(tails);
            g.calls.sort_by_key(|s| s.address);
        }
    }
}

impl Session<'_, '_> {
    fn incoming(&self, g: &Graph) -> BTreeMap<u64, Facts> {
        self.incoming_facts(g, true)
    }
    pub(super) fn incoming_facts(&self, g: &Graph, allow_slots: bool) -> BTreeMap<u64, Facts> {
        self.seeded(g, allow_slots, &Facts::new())
    }

    fn seeded(&self, g: &Graph, allow_slots: bool, args: &Facts) -> BTreeMap<u64, Facts> {
        let root = g.function.address;
        let mut incoming = BTreeMap::from([(root, args.clone())]);
        let mut work = VecDeque::from([root]);
        while let Some(a) = work.pop_front() {
            let Ok(idx) = g.blocks.binary_search_by_key(&a, |b| b.address) else {
                continue;
            };
            let b = &g.blocks[idx];
            let mut state = incoming[&a].clone();
            for i in &b.instructions {
                transfer(self.image, self.abi, &mut state, i);
                if !allow_slots {
                    // Jump tables must never rely on an unresolved linker slot.
                    for effect in &i.effects {
                        if let Effect::Set(reg, _, value) = effect
                            && !render::pure(value)
                        {
                            state.remove(reg);
                        }
                    }
                }
            }
            for &succ in &b.successors {
                if let Some(old) = incoming.get_mut(&succ) {
                    let size = old.len();
                    old.retain(|k, v| state.get(k) == Some(v));
                    if size == old.len() {
                        continue;
                    }
                } else {
                    incoming.insert(succ, state.clone());
                }
                work.push_back(succ);
            }
        }

        incoming
    }

    /// Recheck a single-call wrapper chain against a requested reverse
    /// destination. Stop on ambiguity or a budget boundary.
    pub(super) fn conflicting_dispatch(
        &self,
        mut addr: u64,
        seed: &Context,
        root: u64,
        contextual: &BTreeSet<(u64, u64)>,
        fuel: &mut usize,
    ) -> bool {
        let mut args = seed.clone();
        for _ in 0..5 {
            if *fuel == 0 || args.is_empty() || self.is_import(addr) {
                break;
            }
            let Ok(mut g) = self.graph_limit(addr, (*fuel).min(2048)) else {
                break;
            };
            *fuel = fuel.saturating_sub(g.count().max(1));
            self.specialize(&mut g, &args);
            let [site] = g.calls.as_slice() else { break };
            if !g.warnings.is_empty() {
                break;
            }
            let Some(t) = site.target else { break };
            if t == root {
                break;
            }
            if site.inferred {
                return contextual.contains(&(site.caller, site.address));
            }
            let Some(next) = self.dispatch_args(&g, &args).remove(&site.address) else {
                break;
            };
            addr = t;
            args = next;
        }
        false
    }

    /// Export only function addresses and pointers backed by a verified
    /// immutable rebase. Constants are scoped to the individual invocation.
    pub(super) fn dispatch_address(&self, v: u64) -> bool {
        // Some tables begin with metadata or a null destructor.
        self.names.contains_key(&v)
            || (v.is_multiple_of(8)
                && (0..8).any(|n| {
                    v.checked_add(8 * n)
                        .and_then(|slot| self.image.table_pointer(slot))
                        .is_some()
                }))
    }

    pub(super) fn dispatch_args(&self, g: &Graph, args: &Context) -> BTreeMap<u64, Context> {
        if g.calls.is_empty() || self.abi != Abi::Arm64 {
            return BTreeMap::new();
        }
        let mut out = self.object_flow(g, args).calls;
        let mut incoming = self.seeded(g, true, &args.addresses);
        for b in &g.blocks {
            let Some(mut state) = incoming.remove(&b.address) else {
                continue;
            };
            for i in &b.instructions {
                if matches!(i.flow, Flow::Call(Some(_)) | Flow::Tail(_)) {
                    let values: Facts = self
                        .abi
                        .args()
                        .iter()
                        .filter_map(|&r| {
                            let v = *state.get(r)?;
                            self.dispatch_address(v).then(|| (r.to_owned(), v))
                        })
                        .collect();
                    if !values.is_empty() {
                        out.entry(i.address).or_default().addresses.extend(values);
                    }
                }
                transfer(self.image, self.abi, &mut state, i);
            }
        }
        out
    }

    pub(super) fn slice_literal(
        &self,
        address: u64,
        length: u64,
    ) -> Option<uda_core::StringLiteral> {
        if !(1..=4096).contains(&length) {
            return None;
        }
        let bytes = self.image.constant_data(address, length as usize)?;
        let text = std::str::from_utf8(bytes).ok()?;
        if text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
        {
            return None;
        }
        Some(uda_core::StringLiteral {
            address,
            text: text.to_owned(),
            wide: false,
        })
    }

    /// Resolve each call before the call itself invalidates argument registers.
    /// Use the fixed point, not a provisional state from the first predecessor.
    pub(super) fn resolve_arguments(
        &self,
        g: &Graph,
        calls: &mut [CallInputs],
        ssa: Option<&ssa::Ssa>,
    ) {
        if calls.is_empty() {
            return;
        }
        let mut incoming = self.incoming(g);
        let mut predecessors: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        let mut exits = BTreeMap::new();
        let mut sites = calls.iter_mut();
        for b in &g.blocks {
            for &succ in &b.successors {
                predecessors.entry(succ).or_default().push(b.address);
            }
            let mut facts = incoming.remove(&b.address).unwrap_or_default();
            for i in &b.instructions {
                if matches!(i.flow, Flow::Call(_) | Flow::Tail(_)) {
                    let site = sites.next().expect("one input record per call");
                    debug_assert_eq!(site.address, i.address);
                    for arg in site
                        .arguments
                        .iter_mut()
                        .flatten()
                        .chain(&mut site.possible)
                    {
                        arg.value = facts.get(arg.register).copied();
                    }
                }
                transfer(self.image, self.abi, &mut facts, i);
            }
            if b.successors.len() == 1 {
                facts.retain(|r, _| self.abi.args().contains(&r.as_str()));
                exits.insert(b.address, facts);
            }
        }
        // SSA may also prove a value after promoting a spill slot. Argument
        // order is the ABI mask order, even when some registers are skipped.
        if let Some(ssa) = ssa {
            for v in &ssa.values {
                if let ssa::Op::Call {
                    arguments,
                    possible,
                    ..
                } = &v.op
                    && let Ok(n) = calls.binary_search_by_key(&v.address, |c| c.address)
                {
                    let site = &mut calls[n];
                    let args = site.arguments.as_deref_mut().unwrap_or_default();
                    if args.len() != arguments.len() || site.possible.len() != possible.len() {
                        continue;
                    }
                    for (arg, &id) in args
                        .iter_mut()
                        .zip(arguments)
                        .chain(site.possible.iter_mut().zip(possible))
                    {
                        if let ssa::Op::Assign(ssa::Term::Const(value)) = ssa.values[id].op {
                            let bits = value as u64;
                            arg.value = match arg.value {
                                Some(old) if old != bits => None,
                                _ => Some(bits),
                            };
                        }
                    }
                }
            }
        }
        for site in calls.iter_mut() {
            for arg in site.arguments.iter_mut().flatten() {
                if (site.target.is_none() || site.site_evidence == Some(callers::SLICE))
                    && site.site_evidence.is_some()
                    && arg
                        .literal
                        .as_ref()
                        .is_some_and(|s| Some(s.address) == arg.value)
                {
                    continue;
                }
                arg.literal = arg.value.and_then(|v| self.image.string_at(v));
            }
            // Tentative setup can point into packed read-only data.
            // Require a consecutive, independently constant length for
            // that case. Never scan into the next Rust string.
            for k in 0..site.possible.len() {
                let arg = &site.possible[k];
                if !site.inline_hint(arg.register) {
                    continue;
                }
                let Some(address) = arg.value else { continue };
                let literal = if self.image.constant_data(address, 1).is_some() {
                    let length = site
                        .possible
                        .get(k + 1)
                        .filter(|a| {
                            let regs = self.abi.args();
                            regs.windows(2)
                                .any(|pair| pair == [arg.register, a.register])
                                && a.sources.iter().all(|s| matches!(s, Source::Write(_)))
                        })
                        .and_then(|a| a.value);
                    length.and_then(|n| self.slice_literal(address, n))
                } else {
                    self.image.string_at(address)
                };
                site.possible[k].literal = literal;
            }
        }

        // A compiler can merge the two calls at the end of an if/else.
        // Only distribute a direct call over two mutually exclusive arms.
        // No loads, stores, flag writes or intervening calls may move.
        for block in &g.blocks {
            let Some(parents) = predecessors.get(&block.address) else {
                continue;
            };
            let &[left, right] = parents.as_slice() else {
                continue;
            };
            if [left, right, block.address].contains(&g.function.address)
                || left == right
                || left == block.address
                || right == block.address
                || !exits.contains_key(&left)
                || !exits.contains_key(&right)
            {
                continue;
            }
            let Some(fork) = predecessors.get(&left) else {
                continue;
            };
            if fork.len() != 1 || fork[0] == block.address || predecessors.get(&right) != Some(fork)
            {
                continue;
            }
            let Some((pos, ins)) = block
                .instructions
                .iter()
                .enumerate()
                .find(|(_, i)| matches!(i.flow, Flow::Call(Some(_))))
            else {
                continue;
            };
            if ins.indirect.is_some() || !ins.effects.is_empty() {
                continue;
            }
            let Ok(n) = calls.binary_search_by_key(&ins.address, |site| site.address) else {
                continue;
            };
            let site = &mut calls[n];
            let Some(args) = site.arguments.as_ref() else {
                continue;
            };
            let constant_setup = |i: &Inst| {
                let [Effect::Set(reg, 32 | 64, Expr::Imm(_))] = i.effects.as_slice() else {
                    return false;
                };
                matches!(i.flow, Flow::Next)
                    && args.iter().any(|a| a.register == reg && a.value.is_some())
            };
            if args.iter().all(|a| a.value.is_some())
                || !block.instructions[..pos].iter().all(constant_setup)
            {
                continue;
            }
            // Fail closed if even one missing value is unknown on either arm.
            let paths = [left, right]
                .into_iter()
                .map(|pred| {
                    let strings = args
                        .iter()
                        .filter(|a| a.value.is_none())
                        .map(|arg| {
                            let addr = *exits[&pred].get(arg.register)?;
                            Some((arg.register, self.image.string_at(addr)?))
                        })
                        .collect::<Option<BTreeMap<_, _>>>()?;
                    Some((pred, strings))
                })
                .collect::<Option<BTreeMap<_, _>>>();
            if let Some(paths) = paths {
                site.branch_literals = paths;
            }
        }
    }

    /// Candidate data addresses formed by address instructions and explicit
    /// memory operations. Consumers decide which ranges are navigable.
    pub fn data_references(&self, g: &Graph) -> Vec<(u64, u64)> {
        let mut incoming = self.incoming(g);
        let mut result = Vec::new();
        for b in &g.blocks {
            let Some(mut facts) = incoming.remove(&b.address) else {
                continue;
            };
            for i in &b.instructions {
                let mut add = |expr: &Expr| {
                    if let Some(address) = eval(self.image, &facts, expr) {
                        result.push((i.address, address));
                    }
                };
                for e in &i.effects {
                    match e {
                        Effect::Set(_, 64, v) if i.address_source => add(v),
                        Effect::Ordered(_, op) => {
                            if let Some(addr) = op.operands.first()
                                && !matches!(op.kind,Access::Barrier|Access::Divide)
                            {
                                add(addr);
                            }
                        }
                        Effect::Store(_, addr, v) => {
                            add(addr);
                            loads(v, &mut add);
                        }
                        Effect::Set(_, _, v) | Effect::ZeroTest(v, _) => loads(v, &mut add),
                        Effect::Compare(a, b, _) => {
                            loads(a, &mut add);
                            loads(b, &mut add);
                        }
                        _ => {}
                    }
                }
                transfer(self.image, self.abi, &mut facts, i);
            }
        }
        result.sort_unstable();
        result.dedup();
        result
    }
}

fn loads(e: &Expr, add: &mut impl FnMut(&Expr)) {
    match e {
        Expr::Unary(op, a) if op.starts_with("load") => add(a),
        Expr::Unary(_, a) => loads(a, add),
        Expr::Binary(_, a, b) => {
            loads(a, add);
            loads(b, add);
        }
        Expr::Select(c, a, b) => {
            loads(c, add);
            loads(a, add);
            loads(b, add);
        }
        _ => {}
    }
}

/// Supplemental references from known receivers. Keep these outside the
/// generic function graph: a site may have several valid implementations.
pub struct DispatchIndex {
    remaining: usize,
    visited: BTreeMap<(u64, Context), usize>,
    emitted: BTreeSet<(u64, u64, u64)>,
}
impl Default for DispatchIndex {
    fn default() -> Self {
        Self {
            remaining: 262144,
            visited: Default::default(),
            emitted: Default::default(),
        }
    }
}
impl DispatchIndex {
    pub fn exhausted(&self) -> bool {
        self.remaining == 0 || self.visited.len() >= 16384
    }
    // Replay the first dispatch after a join once per predecessor.
    // Keep whole states together: a receiver from one path and a slot
    // from another must never produce a synthetic edge. These are
    // reverse-index candidates only, never graph rewrites.
    fn alternatives(
        &mut self,
        session: &Session<'_, '_>,
        g: &Graph,
        args: &Context,
        mut push: impl FnMut(u64, Context),
        found: &mut Vec<Site>,
    ) {
        if g.blocks.len() < 3 || g.count() > 2048 {
            return;
        }
        let mut predecessors = BTreeMap::<u64, Vec<&Block>>::new();
        for b in &g.blocks {
            for &to in &b.successors {
                predecessors.entry(to).or_default().push(b);
            }
        }
        let mut incoming = None;
        let mut fuel = 2048usize;
        for b in &g.blocks {
            let Some(preds) = predecessors.get(&b.address) else {
                continue;
            };
            if !(2..=8).contains(&preds.len()) {
                continue;
            }
            let Some((pos, call)) =
                b.instructions.iter().take(32).enumerate().find(|(_, i)| {
                    matches!(i.flow, Flow::Call(_) | Flow::Tail(_) | Flow::Indirect)
                })
            else {
                continue;
            };
            if call.tlv
                || matches!(call.flow,Flow::Call(Some(t))|Flow::Tail(t) if session.is_import(t))
            {
                continue;
            }
            let facts = incoming.get_or_insert_with(|| session.seeded(g, true, &args.addresses));
            for pred in preds {
                let Some(mut state) = facts.get(&pred.address).cloned() else {
                    continue;
                };
                let Some(left) = fuel.checked_sub(pred.instructions.len() + pos + 1) else {
                    return;
                };
                fuel = left;
                for i in pred.instructions.iter().chain(&b.instructions[..pos]) {
                    transfer(session.image, session.abi, &mut state, i);
                }
                if let Flow::Call(Some(t)) | Flow::Tail(t) = call.flow {
                    let mut ctx = Context::default();
                    for &r in session.abi.args() {
                        if let Some(&v) = state.get(r)
                            && session.dispatch_address(v)
                        {
                            ctx.addresses.insert(r.to_owned(), v);
                        }
                    }
                    if !ctx.is_empty() {
                        push(t, ctx);
                    }
                } else if let Some(t) = call
                    .indirect
                    .as_ref()
                    .and_then(|e| eval(session.image, &state, e))
                    && session.names.contains_key(&t)
                    && session.image.code_bytes(t).is_ok()
                    && !g.blocks.iter().any(|b| b.address == t)
                    && self.emitted.insert((g.function.address, call.address, t))
                {
                    found.push(Site {
                        caller: g.function.address,
                        address: call.address,
                        target: Some(t),
                        inferred: true,
                        tail: matches!(call.flow, Flow::Indirect),
                        instruction: call.text.clone(),
                    });
                }
            }
        }
    }

    pub fn observe(&mut self, session: &Session<'_, '_>, root: &Graph) -> Vec<Site> {
        let mut found = vec![];
        if self.exhausted() || session.abi != Abi::Arm64 {
            return found;
        }
        let mut pending = VecDeque::new();
        let push = |idx: &mut Self,
                    g: &Graph,
                    args: &Context,
                    level: usize,
                    queue: &mut VecDeque<_>,
                    found: &mut Vec<Site>| {
            let mut seeds = session.dispatch_args(g, args);
            for site in &g.calls {
                if let Some(t) = site.target
                    && !session.is_import(t)
                    && let Some(ctx) = seeds.remove(&site.address)
                    && queue.len() < 256
                {
                    queue.push_back((t, ctx, level));
                }
            }
            idx.alternatives(
                session,
                g,
                args,
                |t, ctx| {
                    if queue.len() < 256 {
                        queue.push_back((t, ctx, level));
                    }
                },
                found,
            );
        };
        push(self, root, &Context::default(), 1, &mut pending, &mut found);
        let mut budget = 8192;
        while let Some((t, args, level)) = pending.pop_front() {
            if self.exhausted() || budget == 0 {
                break;
            }
            // A context reached at the depth limit may still have
            // unexplored children when reached from a shallower root.
            if self
                .visited
                .get(&(t, args.clone()))
                .is_some_and(|&old| old <= level)
            {
                continue;
            }
            let Ok(mut g) = session.graph_limit(t, 2048.min(self.remaining).min(budget)) else {
                continue;
            };
            let count = g.count().max(1);
            self.remaining = self.remaining.saturating_sub(count);
            budget = budget.saturating_sub(count);
            if g.warnings.iter().any(|w| {
                !w.starts_with("unresolved indirect") && !w.starts_with("control stops at ")
            }) {
                continue;
            }
            // A truncated predecessor query must not prevent a later
            // root from retrying this context with a fresh local budget.
            self.visited.insert((t, args.clone()), level);
            let prior: BTreeSet<_> = g
                .calls
                .iter()
                .filter(|s| s.target.is_some())
                .map(|s| s.address)
                .collect();
            session.specialize(&mut g, &args);
            for s in &g.calls {
                if s.inferred
                    && !prior.contains(&s.address)
                    && let Some(target) = s.target
                    && self.emitted.insert((t, s.address, target))
                {
                    found.push(s.clone());
                }
            }
            if level < 5 {
                push(self, &g, &args, level + 1, &mut pending, &mut found);
            }
        }
        found
    }
}
