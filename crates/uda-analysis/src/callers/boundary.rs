//! A bound belongs to one invocation. Never add it to a prototype or
//! propagate the inferred result back into the observations that support it.
use super::*;

// A two-field adapter expands (record, context) to (first, second, context).
// Require distinct bodies to agree even when the pair has a different offset.
pub(super) fn unpacks_pair(g: &Graph, i: &Inst) -> bool {
    let [b] = g.blocks.as_slice() else {
        return false;
    };
    let [save, pair, first, tail] = b.instructions.as_slice() else {
        return false;
    };
    let copy = |i: &Inst, dst: &str, src: &str| {
        matches!(i.effects.as_slice(),
        [Effect::Set(r,64,Expr::Reg(v,64))] if r==dst && v==src)
    };
    let [
        Effect::Set(tmp, 64, Expr::Unary(a, p)),
        Effect::Set(second, 64, Expr::Unary(b, q)),
    ] = pair.effects.as_slice()
    else {
        return false;
    };
    tail.address == i.address
        && matches!(tail.flow, Flow::Tail(_))
        && tail.effects.is_empty()
        && tail.indirect.is_none()
        && g.warnings.is_empty()
        && [save, pair, first]
            .iter()
            .all(|x| matches!(x.flow, Flow::Next))
        && copy(save, "x2", "x1")
        && copy(first, "x0", tmp)
        && matches!(
            tmp.as_str(),
            "x8" | "x9" | "x10" | "x11" | "x12" | "x13" | "x14" | "x15" | "x16" | "x17"
        )
        && second == "x1"
        && a == "load64"
        && b == "load64"
        && frame::offset(p, "x0")
            .is_some_and(|k| k >= 0 && k % 8 == 0 && k.checked_add(8) == frame::offset(q, "x0"))
}

impl Index {
    // Walk back through all live predecessors. Killed registers stop here.
    // A cycle, an unobserved caller or a single reaching write cannot vote.
    fn supplied(&self, owner: u64, target: u64, missing: u16) -> bool {
        // Distinguish a back edge from two paths sharing a completed
        // predecessor. Cache by mask: proving x4 dead says nothing about x5.
        let mut todo = vec![(owner, missing, false)];
        let mut active = BTreeSet::from([target]);
        let mut done = BTreeSet::new();
        let mut witnesses = BTreeSet::new();
        while let Some((addr, mask, leaving)) = todo.pop() {
            if leaving {
                active.remove(&addr);
                done.insert((addr, mask));
                continue;
            }
            if active.contains(&addr) {
                return false;
            }
            if done.contains(&(addr, mask)) {
                continue;
            }
            if active.len() + done.len() > 32 {
                return false;
            }
            let Some(f) = self.targets.get(&addr) else {
                return false;
            };
            if f.conflict
                || f.written & mask != 0
                || f.setup
                    .iter()
                    .enumerate()
                    .any(|(i, s)| mask & (1 << i) != 0 && s.first.is_some())
            {
                return false;
            }
            active.insert(addr);
            todo.push((addr, mask, true));
            if f.bounded
                .iter()
                .filter(|&&(_, n)| mask & ((1 << n) - 1) == 0)
                .count()
                >= 4
            {
                witnesses.insert((addr, mask));
                continue;
            }
            if f.incoming.is_empty() || f.incoming.len() > 16 {
                return false;
            }
            for (&src, &live) in &f.incoming {
                if live & mask != 0 {
                    todo.push((src, live & mask, false));
                }
            }
        }
        // Exclude every participant, including siblings visited later.
        let mut participants: BTreeSet<_> = done.into_iter().map(|(a, _)| a).collect();
        participants.insert(target);
        !witnesses.is_empty()
            && witnesses.into_iter().all(|(addr, mask)| {
                self.targets[&addr]
                    .bounded
                    .iter()
                    .filter(|&&(a, n)| !participants.contains(&a) && mask & ((1 << n) - 1) == 0)
                    .count()
                    >= 4
            })
    }
}
impl Session<'_, '_> {
    pub(crate) fn infer_boundary(
        &self,
        root: &Graph,
        child: &Graph,
        site: &mut CallInputs,
        missing: u16,
    ) {
        if !site.partial
            || !site.forwarding_candidate
            || site.site_evidence.is_some()
            || site.prototype.is_some()
            || !site.possible.is_empty()
            || !site.stack_arguments.is_empty()
            || site.fixed_stack_slots != 0
            || !matches!(
                site.partial_reason,
                Some("forwarded uncertainty" | "incomplete callee reads")
            )
            || missing == 0
            || missing & 3 != 0
        {
            return;
        }
        let Some(args) = site.arguments.as_ref() else {
            return;
        };
        if args.is_empty()
            || args.iter().enumerate().any(|(n, a)| {
                a.register != Abi::Arm64.args()[n]
                    || a.sources.is_empty()
                    || a.sources.iter().any(|s| {
                        !matches!(s, Source::Write(_) | Source::Entry | Source::CallResult(_))
                    })
            })
        {
            return;
        }
        let owner = root.function.address;
        let t = child.function.address;
        if owner == t
            || !root
                .calls
                .iter()
                .any(|s| s.address == site.address && s.target == Some(t) && !s.inferred)
        {
            return;
        }
        let Ok(index) = self.callers.read() else {
            return;
        };
        let Some(info) = index.targets.get(&t) else {
            return;
        };
        let unpacked = missing == 0xf8
            && args.len() == 3
            && info.unpackers.contains(&owner)
            && info.unpackers.len() >= 3
            && !info.conflict
            && info.written == 7
            && info.setup[..3].iter().all(|v| v.hint() == Some(64))
            && info.setup[3..].iter().all(|v| v.first.is_none())
            && child
                .warnings
                .iter()
                .any(|w| w.starts_with("unresolved indirect call"));
        if unpacked || index.supplied(owner, t, missing) {
            site.partial = false;
            site.partial_reason = None;
            site.site_evidence = Some(BOUNDARY);
        }
    }
}

// In a compact receiver adapter the branch operand itself overwrites
// the first non-argument register. Check the exact data flow, not a
// particular vtable offset or symbol.
pub(super) fn receiver_adapter(g: &Graph, n: usize) -> bool {
    let [b] = g.blocks.as_slice() else {
        return false;
    };
    let [pair, slot, copy, branch] = b.instructions.as_slice() else {
        return false;
    };
    let [
        Effect::Set(data, 64, Expr::Unary(a, p)),
        Effect::Set(table, 64, Expr::Unary(b, q)),
    ] = pair.effects.as_slice()
    else {
        return false;
    };
    let target = Abi::Arm64.args()[n];
    tail_dispatch(g, target)
        && a == "load64"
        && b == "load64"
        && data != table
        && [data, table].iter().all(|r| {
            r.strip_prefix('x')
                .and_then(|x| x.parse::<u8>().ok())
                .is_some_and(|i| (8..=17).contains(&i))
        })
        && frame::offset(p, "x0") == Some(0)
        && frame::offset(q, "x0") == Some(8)
        && matches!(slot.effects.as_slice(),[Effect::Set(dst,64,Expr::Unary(op,v))] if dst==target && op=="load64" && frame::offset(v,table).is_some_and(|k|k>=0 && k%8==0))
        && matches!(copy.effects.as_slice(),[Effect::Set(dst,64,Expr::Reg(src,64))] if dst=="x0" && src==data)
        && branch.effects.is_empty()
}

// Some adapters inspect the length and forward the untouched byte pointer
// only on success. Corroborate that missing middle argument independently
// at both ends. The adapter's destination must overwrite X3 with the
// method address and have three other clobber-bounded callers.
impl Session<'_, '_> {
    pub(crate) fn infer_forwarded_slice(
        &self,
        root: &Graph,
        child: &Graph,
        nearby: &[Graph],
        site: &mut CallInputs,
        missing: u16,
    ) {
        if !site.partial
            || site.partial_reason != Some("forwarded uncertainty")
            || missing != 0xf2
            || site.prototype.is_some()
            || site.site_evidence.is_some()
            || site.fixed_stack_slots != 0
            || !site.stack_arguments.is_empty()
            || !child.warnings.is_empty()
            || child.count() > 64
            || !matches!(root.calls.as_slice(),[s] if !s.tail && !s.inferred && s.address==site.address)
            || !matches!(site.possible.as_slice(),[a] if a.register=="x1" && matches!(a.sources.as_slice(),[Source::Write(_)]))
        {
            return;
        }
        let Some(args) = site.arguments.as_mut() else {
            return;
        };
        let [receiver, len] = args.as_slice() else {
            return;
        };
        if receiver.register != "x0" || receiver.sources != [Source::Entry] || len.register != "x2"
        {
            return;
        }
        let [tail] = child.calls.as_slice() else {
            return;
        };
        let Some(t) = tail.target else {
            return;
        };
        if !tail.tail
            || tail.inferred
            || t == root.function.address
            || !nearby
                .iter()
                .any(|g| g.function.address == t && receiver_adapter(g, 3))
            || !preserves_slice(child)
        {
            return;
        }
        let Ok(index) = self.callers.read() else {
            return;
        };
        let Some(info) = index.targets.get(&t) else {
            return;
        };
        if info.conflict
            || info
                .bounded
                .iter()
                .filter(|&&(f, k)| {
                    k == 3 && ![root.function.address, child.function.address, t].contains(&f)
                })
                .count()
                < 3
            || ssa::local_region::byte_slice(root, site.address).is_none()
        {
            return;
        }
        args.insert(1, site.possible.remove(0));
        site.corroborated.clear();
        site.partial = false;
        site.partial_reason = None;
        site.site_evidence = Some(DISPATCH);
    }
}

// A scalar method adapter loads the first argument by reference,
// then dispatches through the data/table pair in the second argument.
pub(super) fn scalar_method(g: &Graph) -> bool {
    let Some(entry) = g.blocks.first() else {
        return false;
    };
    let [save, scalar, ..] = entry.instructions.as_slice() else {
        return false;
    };
    let [Effect::Set(base, 64, Expr::Reg(src, 64))] = save.effects.as_slice() else {
        return false;
    };
    let [Effect::Set(arg, 32, Expr::Unary(op, p))] = scalar.effects.as_slice() else {
        return false;
    };
    if src != "x1"
        || arg != "x1"
        || op != "load32"
        || frame::offset(p, "x0") != Some(0)
        || !matches!(base.as_str(), "x8" | "x9" | "x10" | "x11")
        || entry.instructions[2..].iter().any(|i| {
            matches!(i.flow, Flow::Call(_))
                || i.effects.iter().any(|e| match e {
                    Effect::Set(r, ..) => r == base || r == "x1",
                    Effect::Ordered(..) | Effect::Opaque => true,
                    _ => false,
                })
        })
    {
        return false;
    }
    let mut tails = g.blocks.iter().filter(|b| {
        b.instructions
            .last()
            .is_some_and(|i| matches!(i.flow, Flow::Indirect))
    });
    let Some(b) = tails.next() else { return false };
    let [pair, slot, jump] = b.instructions.as_slice() else {
        return false;
    };
    let [
        Effect::Set(data, 64, Expr::Unary(a, p)),
        Effect::Set(table, 64, Expr::Unary(c, q)),
    ] = pair.effects.as_slice()
    else {
        return false;
    };
    let [Effect::Set(target, 64, Expr::Unary(load, v))] = slot.effects.as_slice() else {
        return false;
    };
    tails.next().is_none()
        && entry.successors.contains(&b.address)
        && data == "x0"
        && table == base
        && a == "load64"
        && c == "load64"
        && frame::offset(p, base) == Some(0)
        && frame::offset(q, base) == Some(8)
        && target == "x2"
        && load == "load64"
        && frame::offset(v, base).is_some_and(|k| k >= 0 && k % 8 == 0)
        && matches!(&jump.indirect,Some(Expr::Reg(r,64)) if r=="x2")
}

#[test]
fn shared_predecessor_requires_independent_evidence_for_each_mask() {
    let mut index = Index::default();
    for (a, src, mask) in [(1, 2, 0xfc), (1, 3, 0xfc), (2, 4, 0xfc), (3, 4, 0xfc)] {
        index
            .targets
            .entry(a)
            .or_default()
            .incoming
            .insert(src, mask);
    }
    index.targets.entry(4).or_default().bounded = vec![(5, 2), (6, 2), (7, 2), (8, 2)];
    assert!(index.supplied(1, 9, 0xfc));
    index.targets.get_mut(&4).unwrap().bounded[0] = (3, 2);
    assert!(!index.supplied(1, 9, 0xfc));
    index.targets.get_mut(&4).unwrap().bounded[0] = (5, 2);
    index.targets.get_mut(&2).unwrap().incoming.insert(4, 0x8);
    index.targets.get_mut(&3).unwrap().incoming.insert(4, 0x4);
    index.targets.get_mut(&4).unwrap().written = 4;
    assert!(!index.supplied(1, 9, 0xfc));
    index.targets.get_mut(&4).unwrap().written = 0;
    index.targets.get_mut(&2).unwrap().incoming.insert(1, 0xfc);
    assert!(!index.supplied(1, 9, 0xfc));
}

// Check the same boundary from inside the forwarding wrapper. A pair of
// untouched registers alone is insufficient. Every indexed owner must
// construct a bounded byte slice, and unrelated callers must establish
// the receiver adapter's argument boundary.
fn preserves_slice(child: &Graph) -> bool {
    !child.blocks.iter().flat_map(|b| &b.instructions).any(|i| {
        i.effects.iter().any(|e| match e {
            Effect::Set(r, _, v) => {
                matches!(r.as_str(), "sp" | "x29" | "x1" | "x2")
                    || frame::references(v, "sp")
                    || frame::references(v, "x29")
            }
            Effect::Store(_, p, v) => [p, v]
                .iter()
                .any(|e| frame::references(e, "sp") || frame::references(e, "x29")),
            Effect::Opaque | Effect::Ordered(..) => true,
            _ => false,
        })
    })
}

impl Session<'_, '_> {
    pub(crate) fn slice_tail(
        &self,
        root: &Graph,
        adapter: &Graph,
        site: &mut CallInputs,
        missing: u16,
    ) -> Option<()> {
        let owner = root.function.address;
        let target = adapter.function.address;
        if missing != 0xf6
            || !site.partial
            || site.partial_reason != Some("incomplete callee reads")
            || site.prototype.is_some()
            || site.site_evidence.is_some()
            || !site.possible.is_empty()
            || !site.stack_arguments.is_empty()
            || site.fixed_stack_slots != 0
            || !site.machine_inputs.is_empty()
            || !site.branch_literals.is_empty()
            || !root.warnings.is_empty()
            || root.count() > 64
            || target == owner
            || !matches!(root.calls.as_slice(), [c] if c.tail && !c.inferred && c.address==site.address && c.target==Some(target))
            || !receiver_adapter(adapter, 3)
            || !preserves_slice(root)
            || render::reads(root, Abi::Arm64, false).observed != 5
            || !matches!(site.arguments.as_deref()?,[a] if a.register=="x0" && matches!(a.sources.as_slice(),[Source::Write(_)]))
        {
            return None;
        }
        let owners = self.observed_owners(owner)?;
        for &addr in &owners {
            if addr == owner || addr == target {
                return None;
            }
            let caller = self.graph_limit(addr, 128).ok()?;
            let [c] = caller.calls.as_slice() else {
                return None;
            };
            if c.inferred || c.tail || c.target != Some(owner) {
                return None;
            }
            ssa::local_region::byte_slice(&caller, c.address)?;
        }
        let index = self.callers.read().ok()?;
        let info = index.targets.get(&target)?;
        if info.conflict
            || info
                .bounded
                .iter()
                .filter(|&&(f, n)| n == 3 && f != owner && f != target && !owners.contains(&f))
                .count()
                < 3
        {
            return None;
        }
        let args = site.arguments.as_mut()?;
        for register in ["x1", "x2"] {
            args.push(Argument {
                register,
                sources: vec![Source::Entry],
                caller_width: None,
                read_width: None,
                value: None,
                literal: None,
            });
        }
        site.partial = false;
        site.partial_reason = None;
        site.site_evidence = Some(DISPATCH);
        site.corroborated.clear();
        Some(())
    }
}
