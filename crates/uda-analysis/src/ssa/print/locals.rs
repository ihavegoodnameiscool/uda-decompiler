//! Reuse a declaration only for compatible values with disjoint lifetimes.
//! The allocation affects the listing only. SSA IDs remain independent.
use super::*;

#[derive(Default)]
struct Group {
    members: Vec<Id>,
    live: BTreeSet<(usize, usize)>,
}

impl Printer<'_> {
    // Expressions depending only on immutable inputs can cross an edge,
    // even a back edge. Precompute the text before walking blocks in PC order.
    // Never move a load, a call or an expression using a mutable join name.
    pub(super) fn fold_immutable(&mut self) {
        // Only pre-render local arithmetic if it contributes to a
        // cross-block expression. Leave other choices to the local pass.
        let mut wanted = BTreeSet::new();
        for b in &self.s.blocks {
            for &id in b.steps.iter().rev() {
                if (!self.local[id] || wanted.contains(&id))
                    && self.uses[id] == 1
                    && let Op::Assign(t) = &self.s.values[id].op
                    && !t.loads()
                {
                    t.visit(&mut |x, _| {
                        wanted.insert(x);
                    });
                }
            }
        }
        let mut pure = BTreeSet::new();
        for block in &self.s.blocks {
            for &id in &block.steps {
                let v = &self.s.values[id];
                let Op::Assign(t) = &v.op else { continue };
                if (self.local[id] && !wanted.contains(&id))
                    || self.uses[id] != 1
                    || self.inline.contains(&id)
                    || self.s.records.contains_key(&id)
                    || self.callbacks.contains_key(&id)
                    || v.location == "sp"
                    || t.loads()
                    || !matches!(
                        t,
                        Term::Binary("+" | "-" | "&" | "|" | "^" | "*" | "<<" | ">>", ..)
                            | Term::Compare(..)
                            | Term::Value(..)
                    )
                {
                    continue;
                }
                let mut safe = true;
                t.visit(&mut |x, _| {
                    safe &= pure.contains(&x)
                        || (matches!(self.s.values[x].op, Op::Input) && !self.names[x].is_empty())
                });
                if safe {
                    let mut lines = Vec::new();
                    let local = self.local[id];
                    self.local[id] = true;
                    self.assignment(id, t, &mut lines);
                    self.local[id] = local;
                    if self.inline.contains(&id) {
                        pure.insert(id);
                    }
                }
            }
        }
    }

    pub(super) fn reuse(&self) -> Option<BTreeMap<Id, Id>> {
        let blocks = &self.s.blocks;
        if blocks.len() < 2 || self.s.values.len() > 8192 {
            return None;
        }
        let mut predecessors = vec![vec![]; blocks.len()];
        // Outgoing operands are displayed at the call, potentially much
        // later than their store. Exclude the entire inlinable expression
        // from coalescing, while keeping unrelated live ranges eligible.
        let mut deferred = BTreeSet::new();
        let mut pending = Vec::new();
        for v in &self.s.values {
            if let Op::Outgoing { value, .. } = &v.op {
                value.visit(&mut |x, _| pending.push(x));
            }
        }
        while let Some(x) = pending.pop() {
            if deferred.insert(x)
                && let Op::Assign(t) = &self.s.values[x].op
            {
                t.visit(&mut |y, _| pending.push(y));
            }
        }
        let mut defs = BTreeMap::new();
        let mut uses = BTreeMap::<Id, BTreeSet<(usize, usize)>>::new();
        let index = |pc| blocks.binary_search_by_key(&pc, |b| b.address).ok();
        for (i, b) in blocks.iter().enumerate() {
            let mut edge = |pc| {
                predecessors[index(pc)?].push(i);
                Some(())
            };
            match &b.exit {
                Exit::Jump(to) => edge(*to)?,
                Exit::Branch(_, t, f) => {
                    edge(*t)?;
                    edge(*f)?;
                }
                Exit::Switch(_, targets) => {
                    for &t in targets {
                        edge(t)?;
                    }
                }
                _ => {}
            }
            for &id in &b.phis {
                defs.insert(id, (i, 0));
                let Op::Phi(edges) = &self.s.values[id].op else {
                    return None;
                };
                for e in edges {
                    // A parallel copy reads on the incoming edge, before
                    // the successor's phis acquire their new values.
                    if let Some(pc) = e.predecessor {
                        let pred = index(pc)?;
                        uses.entry(e.value)
                            .or_default()
                            .insert((pred, blocks[pred].steps.len()));
                    }
                }
            }
            b.exit.visit(&mut |x, _| {
                uses.entry(x).or_default().insert((i, b.steps.len()));
            });
            // Keep inputs alive until their last possible printed use.
            // A single-use assignment can disappear into a later expression.
            for (pos, &id) in b.steps.iter().enumerate().rev() {
                defs.insert(id, (i, pos + 1));
                let op = &self.s.values[id].op;
                let at = if self.local[id] && self.uses[id] == 1 && matches!(op, Op::Assign(_)) {
                    uses.get(&id)
                        .and_then(|u| u.iter().find(|(b, _)| *b == i))
                        .map_or(b.steps.len(), |&(_, p)| p.max(pos))
                } else {
                    pos
                };
                op.visit(&mut |x, _| {
                    uses.entry(x).or_default().insert((i, at));
                });
            }
        }
        // Retain already proven groups if a later candidate exceeds
        // the budget. Only complete live ranges enter the allocation.
        let mut fuel = 400_000usize;
        let mut groups: Vec<Group> = vec![];
        let mut result = BTreeMap::new();
        for (id, def) in defs {
            let v = &self.s.values[id];
            if self.local[id]
                || self.inline.contains(&id)
                || deferred.contains(&id)
                || self.inlined_phis.contains(&id)
                || self.s.records.contains_key(&id)
                || self.callbacks.contains_key(&id)
                || v.location == "sp"
                || !matches!(
                    v.ty,
                    Type::Signed(_)
                        | Type::Unsigned(_)
                        | Type::Bits(8 | 16 | 32 | 64)
                        | Type::Bool
                        | Type::Pointer { .. }
                )
            {
                continue;
            }
            match &v.op {
                Op::Phi(_) if v.location != "memory" => {}
                Op::Assign(
                    Term::Binary(..) | Term::Select(..) | Term::Unary(..) | Term::Compare(..),
                ) => {}
                _ => continue,
            }
            let mut live = BTreeSet::new();
            let Some(sites) = uses.remove(&id) else {
                continue;
            };
            let mut todo = sites.into_iter().collect::<Vec<_>>();
            while let Some((i, last)) = todo.pop() {
                let start = if i == def.0 { def.1 } else { 0 };
                if last < start {
                    return None;
                }
                for pos in (start..=last).rev() {
                    if fuel == 0 {
                        return Some(result);
                    }
                    fuel -= 1;
                    if !live.insert((i, pos)) {
                        break;
                    }
                    if pos == 0 && i != def.0 {
                        todo.extend(predecessors[i].iter().map(|&p| (p, blocks[p].steps.len())));
                    }
                }
            }
            let mut chosen = None;
            let mut alternative = None;
            for (k, g) in groups.iter().enumerate() {
                if fuel < g.members.len() {
                    return Some(result);
                }
                fuel -= g.members.len();
                let first = &self.s.values[g.members[0]];
                // Phi nodes can use the full register as storage for
                // a narrower value. Compare the recovered type used for
                // declarations, retaining the width of every SSA use.
                if first.ty != v.ty || !live.is_disjoint(&g.live) {
                    continue;
                }
                // Prefer a compatible source role over a disjoint scratch slot.
                if matches!(v.op, Op::Phi(_))
                    && matches!(first.op, Op::Phi(_))
                    && v.bits == first.bits
                {
                    alternative.get_or_insert(k);
                }
                // Prefer the same register role, a repeated operation or
                // a value flowing directly into the next definition.
                let mut compatible = false;
                let mut feeds_join = false;
                for &other in &g.members {
                    let prior = &self.s.values[other];
                    let mut connected = false;
                    v.op.visit(&mut |x, _| connected |= x == other);
                    prior.op.visit(&mut |x, _| connected |= x == id);
                    if connected && (matches!(v.op, Op::Phi(_)) || matches!(prior.op, Op::Phi(_))) {
                        feeds_join = true;
                        break;
                    }
                    compatible |= connected
                        || (!v.location.is_empty() && v.location == prior.location)
                        || match (&v.op, &prior.op) {
                            (Op::Assign(Term::Unary(a, _)), Op::Assign(Term::Unary(b, _))) => {
                                a == b && a.starts_with("load")
                            }
                            (Op::Assign(Term::Binary(a, ..)), Op::Assign(Term::Binary(b, ..))) => {
                                a == b
                            }
                            (Op::Assign(Term::Select(..)), Op::Assign(Term::Select(..))) => true,
                            _ => false,
                        };
                }
                if feeds_join {
                    chosen = Some(k);
                    break;
                }
                if compatible && chosen.is_none() {
                    chosen = Some(k);
                }
            }
            let k = chosen.or(alternative).unwrap_or_else(|| {
                groups.push(Group::default());
                groups.len() - 1
            });
            let group = &mut groups[k];
            group.live.extend(live);
            group.members.push(id);
            result.insert(id, group.members[0]);
        }
        Some(result)
    }
}

impl Printer<'_> {
    // A call ending an unconditional predecessor can write the join
    // variable directly. A sibling phi might still read its old value.
    pub(super) fn join_calls(&self, groups: &mut BTreeMap<Id, Id>, calls: &[CallInputs]) {
        let mut members = BTreeMap::new();
        for &group in groups.values() {
            *members.entry(group).or_insert(0usize) += 1;
        }
        for b in &self.s.blocks {
            let [phi] = b.phis.as_slice() else { continue };
            let dest = &self.s.values[*phi];
            if self.inlined_phis.contains(phi)
                || self.s.records.contains_key(phi)
                || self.callbacks.contains_key(phi)
                || !matches!(
                    dest.ty,
                    Type::Bits(32 | 64)
                        | Type::Unsigned(32 | 64)
                        | Type::Signed(32 | 64)
                        | Type::Bool
                )
                || groups.get(phi).is_some_and(|k| members[k] > 1)
            {
                continue;
            }
            let Op::Phi(edges) = &dest.op else { continue };
            for edge in edges {
                let Some(pc) = edge.predecessor else { continue };
                let Ok(idx) = self.s.blocks.binary_search_by_key(&pc, |b| b.address) else {
                    continue;
                };
                let pred = &self.s.blocks[idx];
                let x = edge.value;
                let src = &self.s.values[x];
                if self.uses[x] != 1
                    || self.local[x]
                    || src.ty != dest.ty
                    || self.s.records.contains_key(&x)
                    || self.callbacks.contains_key(&x)
                    || pred.steps.last() != Some(&x)
                    || !matches!(pred.exit,Exit::Jump(k) if k==b.address)
                    || !matches!(
                        src.op,
                        Op::Call {
                            partial: false,
                            output: None,
                            tail: false,
                            ..
                        }
                    )
                    || !arguments::at(calls, src.address).is_some_and(|c| {
                        c.machine_outputs.is_empty() && c.convention == ReturnConvention::Scalar
                    })
                {
                    continue;
                }
                groups.insert(*phi, *phi);
                groups.insert(x, *phi);
            }
        }
    }
}

// Only derive a role from a resolved library contract. Do not rename
// values shared between different lifetimes or conflicting argument roles.
pub(super) fn import_roles(s: &Ssa, calls: &[CallInputs]) -> BTreeMap<Id, &'static str> {
    let mut roles = BTreeMap::new();
    for (id, v) in s.values.iter().enumerate() {
        let Op::Call {
            arguments,
            partial: false,
            inferred: false,
            indirect: None,
            ..
        } = &v.op
        else {
            continue;
        };
        let Some(site) = arguments::at(calls, v.address) else {
            continue;
        };
        let Some(sig) = &site.prototype else { continue };
        let (args, result): (&[&str], &str) = match sig.symbol.trim_start_matches('_') {
            "memcpy" | "memmove" => (&["destination", "source", "byte_count"], "destination"),
            "memset" => (&["destination", "fill_byte", "byte_count"], "destination"),
            "memcmp" => (&["left", "right", "byte_count"], "cmp"),
            "strlen" => (&["text_ptr"], "length"),
            "malloc" => (&["byte_count"], "allocation"),
            "calloc" => (&["element_count", "element_size"], "allocation"),
            "free" => (&["allocation"], ""),
            "pthread_mutex_lock" | "pthread_mutex_unlock" => (&["mutex"], "lock_status"),
            "read" | "write" => (&["descriptor", "data_ptr", "byte_count"], "transferred"),
            "close" => (&["descriptor"], "close_status"),
            _ => continue,
        };
        if sig.parameters.len() != args.len()
            || site
                .arguments
                .as_ref()
                .is_none_or(|a| a.len() != args.len())
            || arguments.len() != args.len()
        {
            continue;
        }
        for (x, role) in arguments
            .iter()
            .copied()
            .zip(args.iter().copied())
            .chain([(id, result)])
        {
            if role.is_empty() {
                continue;
            }
            roles
                .entry(x)
                .and_modify(|old| {
                    if *old != role {
                        *old = ""
                    }
                })
                .or_insert(role);
        }
    }
    roles.retain(|_, r| !r.is_empty());
    roles
}
