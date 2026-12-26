//! Independent caller observations are hints, never declarations. They do
//! not shrink the uncertainty masks or authorise dead-store elimination.
use super::*;
mod boundary;
mod outlined;
mod types;
use ssa::Type;

#[derive(Default)]
pub(super) struct Index {
    pointers: types::Pointers,
    targets: BTreeMap<u64, Observations>,
    unread_second: BTreeSet<u64>,
    // A call may preserve only some argument registers. Result edges
    // are restricted to wrappers returning the entire value unchanged.
    edges: BTreeMap<u64, BTreeMap<u64, u16>>,
    returns: BTreeMap<u64, u64>,
}
#[derive(Default, Clone, Copy, PartialEq)]
struct Agreement<T> {
    first: Option<(u64, T)>,
    repeated: bool,
    conflict: bool,
}
impl<T: Copy + PartialEq> Agreement<T> {
    fn add(&mut self, owner: u64, value: T) {
        let (first, expected) = *self.first.get_or_insert((owner, value));
        self.conflict |= expected != value;
        self.repeated |= first != owner;
    }
    fn merge(&mut self, other: Self) -> bool {
        let before = *self;
        if let Some((owner, value)) = other.first {
            self.add(owner, value);
        }
        self.conflict |= other.conflict;
        self.repeated |= other.repeated;
        *self != before
    }
    fn hint(&self) -> Option<T> {
        (self.repeated && !self.conflict).then_some(self.first?.1)
    }
}
#[derive(Default)]
struct Observations {
    context: outlined::Evidence,
    incoming: BTreeMap<u64, u16>,
    unpackers: BTreeSet<u64>,
    // Only actual definitions supply evidence. A forwarding caller can
    // lack a local write without contradicting other callers.
    setup: [Agreement<u8>; 8],
    // Up to six independent owners allow exclusion of the current caller.
    bounded: Vec<(u64, usize)>,
    local_pairs: BTreeSet<u64>,
    fields: Vec<(u64, i64, Option<i64>, bool)>,
    // Distinct functions with a dense, fully written register prefix.
    // These never vote in the stronger all-path clobber analysis.
    prepared: Vec<(u64, usize)>,
    records: Vec<(u64, i64, i64)>,
    written: u16,
    conflict: bool,
    result: Agreement<Option<Type>>,
    second: bool,
    forwarded_by: Vec<u64>,
}

fn setup(code: &[Inst], abi: Abi) -> [u8; 8] {
    let mut widths = [0; 8];
    for i in code.iter().rev().take(12) {
        if !matches!(i.flow, Flow::Next)
            || i.effects
                .iter()
                .any(|e| matches!(e, Effect::Opaque | Effect::Ordered(..)))
        {
            break;
        }
        for e in i.effects.iter().rev() {
            if let Effect::Set(r, w, _) = e
                && let Some(n) = abi.args().iter().position(|&a| a == r)
                && widths[n] == 0
            {
                widths[n] = *w;
            }
        }
    }
    widths
}

// Follow a full-width copy within the same block. Stop on an overwrite,
// an unmodelled effect or a transfer. A discarded result is not proof of
// void, and an untouched return does not establish a width.
fn result_view(code: &[Inst], abi: Abi) -> Option<Type> {
    let mut result = abi.result();
    let mut copied = None;
    for i in code.iter().take(8) {
        if !matches!(i.flow, Flow::Next | Flow::If(..)) {
            break;
        }
        if let [Effect::Set(dst, 64, Expr::Reg(src, 64))] = i.effects.as_slice()
            && src == result
            && !matches!(dst.as_str(), "sp" | "rsp")
        {
            result = dst;
            copied = Some(Type::Bits(64));
            continue;
        }
        if let Some(view) = first_use(i, result) {
            return Some(view);
        }
        if !i.effects.iter().all(|e| match e {
            Effect::Set(r, _, v) => r != result && !frame::references(v, result),
            Effect::Compare(a, b, _) | Effect::Store(_, a, b) => {
                !frame::references(a, result) && !frame::references(b, result)
            }
            Effect::ZeroTest(x, _) | Effect::WriteNzcv(x) => !frame::references(x, result),
            Effect::UnknownFlags => true,
            _ => false,
        }) || !matches!(i.flow, Flow::Next)
        {
            break;
        }
    }
    copied
}

fn first_use(i: &Inst, result: &str) -> Option<Type> {
    let ty = |r: &Expr| match r {
        Expr::Reg(name, w) if name == result => Some(Type::Bits(*w)),
        _ => None,
    };
    match i.effects.as_slice() {
        [Effect::Set(_, _, Expr::Unary(load, p))]
            if load.starts_with("load") && frame::offset(p, result).is_some() =>
        {
            Some(Type::Pointer {
                access_bits: Some(load[4..].parse().ok()?),
            })
        }
        [Effect::Store(w, p, _)] if frame::offset(p, result).is_some() => Some(Type::Pointer {
            access_bits: Some(*w),
        }),
        [Effect::Set(_, _, x)] | [Effect::ZeroTest(x, _)] | [Effect::Store(_, _, x)] => ty(x),
        [Effect::Compare(a, b, _)] => ty(a).or_else(|| ty(b)),
        _ => None,
    }
}
pub(super) fn is_shuffle(child: &Graph) -> bool {
    let [block] = child.blocks.as_slice() else {
        return false;
    };
    let Some((tail, body)) = block.instructions.split_last() else {
        return false;
    };
    let shuffle = |i: &Inst| {
        matches!(i.flow, Flow::Next)
            && matches!(i.effects.as_slice(),[Effect::Set(r,64,Expr::Reg(src,64))] if r!="sp" && src!="sp")
    };
    if !matches!(tail.flow,Flow::Tail(t) if t!=child.function.address)
        || tail.indirect.is_some()
        || !tail.effects.is_empty()
        || body.is_empty()
        || !body.iter().all(shuffle)
    {
        return false;
    }
    true
}

impl Index {
    // Under the index write lock each fact grows from absent to
    // single-owner to corroborated or conflicting. Cycles cannot create
    // independent witnesses because merges preserve the original owner.
    fn propagate(&mut self, mut work: BTreeSet<u64>) {
        while let Some(owner) = work.pop_first() {
            let Some(src) = self.targets.get(&owner) else {
                continue;
            };
            let widths = src.setup;
            let result = src.result;
            let second = src.second;
            if let Some(&dst) = self.returns.get(&owner) {
                let child = self.targets.entry(dst).or_default();
                if child.result.merge(result) || second && !child.second {
                    child.second |= second;
                    work.insert(dst);
                }
            }
            for (&target, &mask) in self.edges.get(&owner).into_iter().flatten() {
                let child = self.targets.entry(target).or_default();
                for (j, width) in widths.iter().enumerate() {
                    if mask & (1 << j) != 0 && child.setup[j].merge(*width) {
                        work.insert(target);
                    }
                }
            }
        }
    }

    fn uses_second(&self, addr: u64) -> bool {
        let mut pending = vec![addr];
        let mut seen = BTreeSet::new();
        while let Some(t) = pending.pop() {
            if seen.len() == 64 {
                break;
            }
            if seen.insert(t)
                && let Some(entry) = self.targets.get(&t)
            {
                if entry.second {
                    return true;
                }
                pending.extend(entry.forwarded_by.iter().copied());
            }
        }
        false
    }

    fn record(&mut self, g: &Graph, abi: Abi) {
        if abi == Abi::Arm64 {
            self.pointers.record(g);
        }
        if let Some(target) = results::forwarded(g, abi)
            && target != g.function.address
            && (self.targets.len() < 100_000 || self.targets.contains_key(&target))
        {
            self.returns.insert(g.function.address, target);
            let wrappers = &mut self.targets.entry(target).or_default().forwarded_by;
            if wrappers.len() < 16 && !wrappers.contains(&g.function.address) {
                wrappers.push(g.function.address);
            }
        }
        let witnesses = if abi == Abi::Arm64 && !g.calls.is_empty() {
            arguments::caller_facts(g)
        } else {
            BTreeMap::new()
        };
        for b in &g.blocks {
            for (k, i) in b.instructions.iter().enumerate() {
                let t = match i.flow {
                    Flow::Call(Some(t)) | Flow::Tail(t) => t,
                    _ => continue,
                };
                if i.indirect.is_some() || t == g.function.address {
                    continue;
                }
                if self.targets.len() >= 100_000 && !self.targets.contains_key(&t) {
                    continue;
                }
                let entry = self.targets.entry(t).or_default();
                if let Some(facts) = witnesses.get(&i.address) {
                    *entry.incoming.entry(g.function.address).or_default() |= facts.live;
                    if entry.unpackers.len() < 4 && boundary::unpacks_pair(g, i) {
                        entry.unpackers.insert(g.function.address);
                    }
                    if facts.forwarded != 0 {
                        *self
                            .edges
                            .entry(g.function.address)
                            .or_default()
                            .entry(t)
                            .or_default() |= facts.forwarded;
                    }
                    if facts.local_pair && entry.local_pairs.len() < 8 {
                        entry.local_pairs.insert(g.function.address);
                    }
                    if abi == Abi::Arm64
                        && entry.fields.len() < 8
                        && let Some((field, other)) = field_setup(&b.instructions[..k])
                    {
                        entry.fields.push((
                            g.function.address,
                            field,
                            other,
                            facts.prefix == Some(4),
                        ));
                    }
                    entry.written |= facts.written;
                    if let Some(rec) = facts.record
                        && rec.base > 0
                        && entry.records.len() < 12
                        && !entry
                            .records
                            .iter()
                            .any(|&(f, _, _)| f == g.function.address)
                    {
                        entry.records.push((g.function.address, rec.base, rec.tag));
                    }
                    let n = facts.widths.iter().take_while(|&&w| w != 0).count();
                    if (1..8).contains(&n)
                        && facts.written == (1 << n) - 1
                        && entry.prepared.len() < 6
                        && !entry
                            .prepared
                            .iter()
                            .any(|&(owner, _)| owner == g.function.address)
                    {
                        entry.prepared.push((g.function.address, n));
                    }
                    for (j, (seen, w)) in entry.setup.iter_mut().zip(facts.widths).enumerate() {
                        seen.conflict |= facts.conflicts & (1 << j) != 0;
                        if w != 0 {
                            seen.add(g.function.address, w);
                        }
                    }
                }
                if let Some(n) = witnesses.get(&i.address).and_then(|facts| facts.prefix) {
                    entry.conflict |= entry.bounded.iter().any(|&(_, old)| old != n);
                    if entry.bounded.len() < 6
                        && !entry
                            .bounded
                            .iter()
                            .any(|&(owner, _)| owner == g.function.address)
                    {
                        entry.bounded.push((g.function.address, n));
                    }
                }
                if let Some(reg) = abi.second_result()
                    && !i.no_return
                    && matches!(i.flow, Flow::Call(_))
                    && !entry.second
                {
                    entry.second = results::reads_second(g, b, k + 1, reg);
                }
                for (seen, width) in entry.setup.iter_mut().zip(setup(&b.instructions[..k], abi)) {
                    if width != 0 {
                        seen.add(g.function.address, width);
                    }
                }
                if !i.no_return
                    && matches!(i.flow, Flow::Call(_))
                    && let Some(view) = result_view(&b.instructions[k + 1..], abi)
                {
                    entry.result.add(g.function.address, Some(view));
                }
            }
        }
    }
}
impl Session<'_, '_> {
    /// Large projects reuse the graphs visited during normal background indexing.
    pub fn observe_callers(&self, g: &Graph) {
        if self.names.len() > 1024
            && let Ok(mut index) = self.callers.write()
        {
            if g.calls.is_empty() {
                if self.abi == Abi::Arm64 {
                    index.pointers.record(g);
                }
                return;
            }
            index.record(g, self.abi);
            // New observations can arrive before or after their wrappers.
            let seeds = std::iter::once(g.function.address)
                .chain(g.calls.iter().filter_map(|c| c.target))
                .collect();
            index.propagate(seeds);
        }
    }
    fn prepare_callers(&self) {
        if self.names.len() > 1024 {
            // Standalone decompilation has no background observer. Prime
            // only the type graph for mid-sized images. Keep the general
            // caller observations incremental and never replace them.
            if self.abi == Abi::Arm64 && self.names.len() <= 4096 {
                self.caller_pass.get_or_init(|| {
                    let mut fuel = 96_000;
                    for f in self.functions() {
                        if fuel == 0 {
                            break;
                        }
                        if let Ok(g) =
                            self.decode_graph(f.address, fuel.min(2048), &BTreeMap::new(), false)
                        {
                            fuel -= g.count();
                            if let Ok(mut index) = self.callers.write() {
                                index.pointers.record(&g);
                            }
                        }
                    }
                });
            }
            return;
        }
        self.caller_pass.get_or_init(|| {
            let mut index = Index::default();
            let mut fuel = 96_000;
            for f in self.functions() {
                if fuel == 0 {
                    break;
                }
                // Large callers can have a shared result overwrite just
                // beyond the last call. Keep the session-wide budget fixed.
                let cap = if self.abi == Abi::Arm64 { 4096 } else { 2048 };
                if let Ok(g) = self.decode_graph(f.address, fuel.min(cap), &BTreeMap::new(), false)
                {
                    fuel -= g.count();
                    index.record(&g, self.abi);
                    if self.abi == Abi::Arm64 {
                        if !g.calls.is_empty() {
                            index.record_context(&g, self);
                        }
                        if g.warnings.is_empty() {
                            let reads = render::reads(&g, self.abi, false);
                            if (reads.observed | reads.uncertain) & 2 == 0
                                && reads.forwards.values().all(|live| live & 2 == 0)
                            {
                                index.unread_second.insert(f.address);
                            }
                        }
                    }
                }
            }
            index.propagate(index.targets.keys().copied().collect());
            if let Ok(mut slot) = self.callers.write() {
                *slot = index;
            }
        });
    }
    pub(super) fn second_uses(&self, root: &Graph, nearby: &[Graph]) -> BTreeSet<u64> {
        self.prepare_callers();
        let Ok(index) = self.callers.read() else {
            return BTreeSet::new();
        };
        std::iter::once(root)
            .chain(nearby)
            .map(|g| g.function.address)
            .filter(|a| index.uses_second(*a))
            .collect()
    }
    // A wide, fully materialized prefix can also be corroborated by a
    // clobber bound and independent full setups. Never let a partial
    // setup or a conflicting suffix establish the bound by itself.
    pub(super) fn wide_prefix(&self, owner: u64, root: u64, t: u64, n: usize) -> bool {
        if !(4..8).contains(&n) || t == owner || t == root {
            return false;
        }
        let Ok(index) = self.callers.read() else {
            return false;
        };
        let Some(f) = index.targets.get(&t) else {
            return false;
        };
        f.has_wide_prefix(owner, root, t, n)
    }

    /// Arity evidence for forwarding chains. Keep two spare owners
    /// so neither the requesting caller nor the forwarding edge votes.
    pub(super) fn forwarding_bounds(
        &self,
        root: u64,
        unknown: &BTreeMap<u64, u16>,
        known: &BTreeMap<u64, u16>,
    ) -> BTreeMap<u64, (BTreeSet<u64>, bool)> {
        let Ok(index) = self.callers.read() else {
            return BTreeMap::new();
        };
        let mut bounds = BTreeMap::new();
        for (&t, &missing) in unknown {
            let Some(info) = index.targets.get(&t) else {
                continue;
            };
            let Some(&read) = known.get(&t) else {
                continue;
            };
            let n = read.trailing_ones() as usize;
            if !(2..8).contains(&n)
                || read | missing != 0xff
                || missing != (0xff << n) & 0xff
                || info.conflict
                || info.written & missing != 0
                || info.setup[n..].iter().any(|s| s.first.is_some())
            {
                continue;
            }
            let owners: BTreeSet<_> = info
                .bounded
                .iter()
                .filter_map(|&(owner, k)| (owner != root && k == n).then_some(owner))
                .collect();
            if owners.len() >= 4 {
                bounds.insert(
                    t,
                    (owners, info.setup[..n].iter().all(|s| s.hint().is_some())),
                );
            }
        }
        bounds
    }
    /// Apply a tentative fixed prefix to a single direct call site. Keep its own open signature and every underlying callback.
    pub(super) fn infer_forwarded(
        &self,
        owner: u64,
        child: &Graph,
        site: &mut CallInputs,
        missing: u16,
    ) {
        if !(site.forwarding_candidate || site.frame_pair)
            || site.partial_reason != Some("forwarded uncertainty")
            || site.prototype.is_some()
            || site.fixed_stack_slots != 0
            || !site.stack_arguments.is_empty()
            || !site.possible.is_empty()
            || site.site_evidence.is_some()
        {
            return;
        }
        let Some(args) = &site.arguments else { return };
        let n = args.len();
        if !(2..8).contains(&n)
            || missing != (0xff << n) & 0xff
            || args.iter().enumerate().any(|(j, a)| {
                a.register != Abi::Arm64.args()[j]
                    || a.sources.is_empty()
                    || !a
                        .sources
                        .iter()
                        .all(|s| matches!(s, Source::Write(_) | Source::CallResult(_)))
            })
        {
            return;
        }
        // For a general body require three other independent, fully
        // bounded sites and a complete, conflict-free prefix.
        let required = if !site.frame_pair && is_shuffle(child) {
            2
        } else {
            3
        };
        let Ok(index) = self.callers.read() else {
            return;
        };
        let Some(info) = index.targets.get(&child.function.address) else {
            return;
        };
        if info.conflict
            || required == 3 && info.setup[..n].iter().any(|s| s.hint().is_none())
            || info.written & missing != 0
            || info.setup[n..].iter().any(|s| s.first.is_some())
            || info
                .bounded
                .iter()
                .filter(|&&(f, k)| f != owner && k == n)
                .count()
                < required
        {
            return;
        }
        site.partial = false;
        site.partial_reason = None;
        site.site_evidence = Some(FORWARDED);
    }
    // Only bound this invocation. The callback may remain unidentified,
    // and the callee may still accept additional registers in other contexts.
    pub(super) fn infer_dispatch(
        &self,
        owner: u64,
        root: u64,
        child: &Graph,
        site: &mut CallInputs,
        missing: u16,
    ) {
        if !site.dispatch_candidate
            || site.partial_reason != Some("incomplete callee reads")
            || site.prototype.is_some()
            || site.site_evidence.is_some()
            || site.fixed_stack_slots != 0
            || !site.stack_arguments.is_empty()
            || !site.branch_literals.is_empty()
            || owner == child.function.address
            || !child
                .warnings
                .iter()
                .any(|w| w.starts_with("unresolved indirect"))
        {
            return;
        }
        let Some(args) = site.arguments.as_mut() else {
            return;
        };
        let regs = Abi::Arm64.args();
        // A mixed entry/clobber at a join is weak evidence for a
        // fourth argument. Require two other callers passing the same
        // shape, and keep the callee signature open.
        if owner == root
            && missing == 0xf8
            && args.len() == 2
            && args.iter().enumerate().all(|(k, a)| {
                a.register == regs[k] && matches!(a.sources.as_slice(), [Source::Write(_)])
            })
            && site.scalar_local
            && matches!(site.possible.as_slice(),[a] if a.register=="x3" && a.sources.iter().any(|s|matches!(s,Source::Clobbered(_))) && a.sources.contains(&Source::Entry))
            && let Ok(index) = self.callers.read()
            && let Some(info) = index.targets.get(&child.function.address)
            && !info.conflict
            && info
                .prepared
                .iter()
                .chain(&info.bounded)
                .all(|&(_, k)| k <= 2)
            && info.local_pairs.iter().filter(|&&f| f != owner).count() >= 2
            && boundary::scalar_method(child)
        {
            site.possible.clear();
            site.corroborated.clear();
            site.partial = false;
            site.partial_reason = None;
            site.site_evidence = Some(DISPATCH);
            return;
        }
        let n = args.len() + site.possible.len();
        if !(1..8).contains(&n)
            || args.is_empty()
            || args.iter().chain(&site.possible).enumerate().any(|(k, a)| {
                a.register != regs[k]
                    || a.sources.is_empty()
                    || a.sources.iter().any(|s| {
                        !matches!(s, Source::Write(_))
                            && !(k == 0 && n > 1 && matches!(s, Source::Entry))
                    })
            })
        {
            return;
        }
        let Ok(index) = self.callers.read() else {
            return;
        };
        let Some(info) = index.targets.get(&child.function.address) else {
            return;
        };
        // Clobbers after a previous call independently bound this exact
        // invocation when a paired receiver adapter consumes the next slot.
        // Require a second owner with the same complete prefix.
        if (2..=3).contains(&n)
            && args.len() == 1
            && (site.excluded == regs[n + 1..]
                || (site.excluded.is_empty()
                    && n == 2
                    && info.bounded.iter().any(|&(f, k)| f == owner && k == n)
                    && info.setup[n + 1..].iter().all(|a| a.first.is_none())
                    && site.possible[0].value.is_some()))
            && missing == (0xff & !1 & !(1 << n))
            && !info.conflict
            && info.written & (0xff << n) == 0
            && info
                .bounded
                .iter()
                .any(|&(f, k)| f != owner && f != root && k == n)
            && boundary::receiver_adapter(child, n)
            && site
                .possible
                .iter()
                .all(|a| a.sources.iter().all(|s| matches!(s, Source::Write(_))))
        {
            args.append(&mut site.possible);
            site.corroborated.clear();
            site.partial = false;
            site.partial_reason = None;
            site.site_evidence = Some(DISPATCH);
            return;
        }
        // The adapter overwrites the register immediately after the
        // prefix. Several independent post-call setups must agree on that
        // boundary, even when this caller has mixed entry/clobber paths.
        if n == 3
            && !site.private_stores.is_empty()
            && args.len() == 1
            && missing == 0xf6
            && !info.conflict
            && info.prepared.iter().all(|&(_, k)| k <= n)
            && info
                .bounded
                .iter()
                .filter(|&&(f, k)| f != owner && f != root && k == n)
                .count()
                >= 4
            && boundary::receiver_adapter(child, n)
        {
            args.append(&mut site.possible);
            site.corroborated.clear();
            site.partial = false;
            site.partial_reason = None;
            site.site_evidence = Some(DISPATCH);
            return;
        }
        if let Some(rec) = site.record {
            let offsets: BTreeSet<_> = info
                .records
                .iter()
                .filter_map(|&(f, base, tag)| {
                    (f != owner && f != root && tag == rec.tag).then_some(base)
                })
                .collect();
            if n != 1 || offsets.len() < 2 {
                return;
            }
        }
        let suffix = (0xff << n) & 0xff;
        if info.conflict
            || info.bounded.iter().any(|&(_, k)| k != n)
            || info
                .prepared
                .iter()
                .filter(|&&(f, k)| f != owner && f != root && k == n)
                .count()
                < 4
        {
            return;
        }
        if n == 1 || !site.possible.is_empty() {
            // A compact adapter loads the branch address into Xn. Incoming
            // Xn cannot reach the callback. Supply untouched X1..X(n-1)
            // only when clobber-bounded callers also establish this prefix.
            let gap = (1 << n) - (1 << args.len());
            if missing != (suffix & !(1 << n)) | gap
                || !tail_dispatch(child, regs[n])
                || gap != 0
                    && info
                        .bounded
                        .iter()
                        .filter(|&&(f, k)| f != owner && f != root && k == n)
                        .count()
                        < 3
                || info.setup[n + 1..].iter().any(|s| s.first.is_some())
            {
                return;
            }
        } else {
            // A propagated width from a different forwarding path need
            // not reach this call. Check the current owner's live edges.
            let live = index
                .edges
                .get(&owner)
                .and_then(|edges| edges.get(&child.function.address))
                .copied()
                .unwrap_or(0);
            let forwarded = index.targets.get(&owner).is_some_and(|caller| {
                caller
                    .setup
                    .iter()
                    .enumerate()
                    .any(|(k, s)| live & suffix & (1 << k) != 0 && s.first.is_some())
            });
            if missing != suffix || info.written & suffix != 0 || forwarded {
                return;
            }
        }
        if let Some(rec) = site.record {
            site.private_stores.extend(rec.stores);
        }
        args.append(&mut site.possible);
        site.corroborated.clear();
        site.partial = false;
        site.partial_reason = None;
        site.site_evidence = Some(DISPATCH);
    }
    pub(super) fn caller_hints(&self, calls: &mut [CallInputs], prototypes: &mut ssa::Prototypes) {
        if calls.is_empty() {
            return;
        }
        self.prepare_callers();
        let Ok(index) = self.callers.read() else {
            return;
        };
        for c in calls {
            let Some(target) = c.target else { continue };
            if c.prototype.is_some() || self.is_import(target) {
                continue;
            }
            let Some(info) = index.targets.get(&target) else {
                continue;
            };
            if let Some(Some(view)) = info.result.hint() {
                c.result_view = Some(view);
                // A narrow caller view is not an upper bound on the return
                // width. Only a pointer use can refine an unknown full word.
                if matches!(view, Type::Pointer { .. }) {
                    let p = prototypes.entry(target).or_insert_with(|| ssa::Prototype {
                        params: vec![],
                        result: Type::Unknown,
                        register_only: false,
                        private_stack_safe: false,
                        read_only: false,
                        writes: None,
                        output_bytes: None,
                        output_limit: None,
                        output_lengths: BTreeMap::new(),
                    });
                    if p.result == Type::Unknown {
                        p.result = view;
                    }
                }
            }
            // Require repeated setup for each proposed extra argument.
            // Stop at a hole, a clobber or a conflicting width. A proven
            // register read may be supplied by forwarding in one caller and
            // an explicit write in another.
            let mut prefix = true;
            for (&r, seen) in self.abi.args().iter().zip(&info.setup) {
                let width = seen.hint().filter(|w| matches!(w, 32 | 64));
                if let Some(arg) = c.arguments.iter_mut().flatten().find(|a| a.register == r) {
                    if matches!(arg.sources.as_slice(), [Source::Write(_)]) {
                        arg.caller_width = width;
                    }
                    continue;
                }
                if prefix
                    && width.is_some()
                    && let Some(arg) = c.possible.iter_mut().find(|a| {
                        a.register == r && matches!(a.sources.as_slice(), [Source::Write(_)])
                    })
                {
                    arg.caller_width = width;
                    c.corroborated.push(r);
                } else {
                    prefix = false;
                }
            }
        }
    }
}

pub(crate) const BOUNDARY: &str = "argument bound inferred across direct callers";
pub(crate) const SLICE: &str = "inferred forwarded string slice";
pub(crate) const DISPATCH: &str = "dispatch arguments inferred from independent callers";

fn tail_dispatch(child: &Graph, target: &str) -> bool {
    let [b] = child.blocks.as_slice() else {
        return false;
    };
    let Some((branch, body)) = b.instructions.split_last() else {
        return false;
    };
    if !matches!(branch.flow, Flow::Indirect)
        || !matches!(&branch.indirect,Some(Expr::Reg(r,64)) if r==target)
        || body.len() > 8
    {
        return false;
    }
    let mut loaded = false;
    for i in body {
        if !matches!(i.flow, Flow::Next) {
            return false;
        }
        for e in &i.effects {
            let Effect::Set(dst, 64, v) = e else {
                return false;
            };
            if frame::references(v, "sp") || frame::references(v, "x29") {
                return false;
            }
            if dst == target {
                loaded = matches!(v,Expr::Unary(op,_) if op=="load64");
            }
        }
    }
    loaded
}

pub(crate) const FORWARDED: &str = "argument count inferred from independent callers";

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cycle_needs_two_original_owners_and_propagates_conflict() {
        let mut index = Index::default();
        for (from, to) in [(1, 2), (2, 3), (3, 1)] {
            index.edges.entry(from).or_default().insert(to, 1);
            index.returns.insert(from, to);
        }
        let obs = index.targets.entry(1).or_default();
        obs.setup[0].add(10, 32);
        obs.setup[1].add(10, 64);
        obs.result.add(10, Some(Type::Bits(32)));
        index.propagate(index.targets.keys().copied().collect());
        for obs in index.targets.values() {
            assert_eq!(obs.setup[0].hint(), None);
            assert_eq!(obs.result.hint(), None);
        }
        let obs = index.targets.get_mut(&2).unwrap();
        obs.setup[0].add(11, 32);
        obs.result.add(11, Some(Type::Bits(32)));
        index.propagate(index.targets.keys().copied().collect());
        assert_eq!(index.targets[&3].setup[0].hint(), Some(32));
        assert_eq!(index.targets[&3].setup[1].first, None);
        assert_eq!(index.targets[&3].result.hint(), Some(Some(Type::Bits(32))));
        index.targets.get_mut(&3).unwrap().setup[0].add(12, 64);
        index.propagate(index.targets.keys().copied().collect());
        assert!(index.targets.values().all(|o| o.setup[0].hint().is_none()));
    }
}

impl Observations {
    fn has_wide_prefix(&self, owner: u64, root: u64, t: u64, n: usize) -> bool {
        let independent =
            |&(addr, k): &(u64, usize)| addr != owner && addr != root && addr != t && k == n;
        !self.conflict
            && self.written == (1 << n) - 1
            && self.setup[n..].iter().all(|s| s.first.is_none())
            && self.bounded.iter().any(independent)
            && self.prepared.iter().filter(|v| independent(v)).count() >= 4
            && self.setup[0].hint() == Some(64)
            && self.setup[n - 1].hint().is_some()
    }
}

#[test]
fn wide_prefix_requires_independent_agreement() {
    let mut f = Observations {
        written: 63,
        bounded: vec![(1, 6)],
        ..Default::default()
    };
    for owner in 1..=4 {
        f.prepared.push((owner, 6));
        for reg in &mut f.setup[..6] {
            reg.add(owner, 64);
        }
    }
    assert!(f.has_wide_prefix(10, 11, 12, 6));
    assert!(!f.has_wide_prefix(1, 11, 12, 6));
    assert!(!f.has_wide_prefix(10, 2, 12, 6));
    assert!(!f.has_wide_prefix(10, 11, 3, 6));
    f.conflict = true;
    assert!(!f.has_wide_prefix(10, 11, 12, 6));
    f.conflict = false;
    f.bounded.clear();
    assert!(!f.has_wide_prefix(10, 11, 12, 6));
    f.bounded.push((2, 6));
    f.setup[6].add(8, 32);
    assert!(!f.has_wide_prefix(10, 11, 12, 6));
}

// An adapter overwriting the next argument register with its branch
// destination supplies a boundary only with independent caller evidence.
impl Session<'_, '_> {
    pub(crate) fn adapter_prefix(&self, g: &Graph, owner: u64) -> Option<usize> {
        let t = g.function.address;
        if t == owner {
            return None;
        }
        let index = self.callers.read().ok()?;
        let info = index.targets.get(&t)?;
        if info.conflict {
            return None;
        }
        let n = if boundary::receiver_adapter(g, 3)
            && info
                .bounded
                .iter()
                .filter(|&&(f, k)| f != owner && k == 3)
                .count()
                >= 4
        {
            3
        } else if boundary::scalar_method(g)
            && info.local_pairs.iter().filter(|&&f| f != owner).count() >= 2
        {
            2
        } else {
            return None;
        };
        info.prepared
            .iter()
            .chain(&info.bounded)
            .all(|&(_, k)| k <= n)
            .then_some(n)
    }
}

// Two field addresses derived from the same object, with the object
// itself in X2. Another owner must reproduce both offsets and a third
// must independently kill all registers above the four-word prefix.
fn field_setup(code: &[Inst]) -> Option<(i64, Option<i64>)> {
    let mut field = None;
    let mut first = None;
    let mut object = "x2";
    let mut arg1 = false;
    for i in code.iter().rev().take(10) {
        if !matches!(i.flow, Flow::Next) {
            break;
        }
        let [Effect::Set(r, 64, v)] = i.effects.as_slice() else {
            break;
        };
        match r.as_str() {
            "x2" if object == "x2" => {
                let Expr::Reg(base, 64) = v else { break };
                object = base;
            }
            "x3" if field.is_none() => {
                let Expr::Binary("+", base, k) = v else {
                    return None;
                };
                let Expr::Imm(n) = **k else { return None };
                if n <= 0 || n % 8 != 0 {
                    return None;
                }
                field = Some((n, &**base));
            }
            "x1" if !arg1 => arg1 = true,
            "x0" => {
                first = Some(v);
                break;
            }
            _ if render::arg(Abi::Arm64, r) != 0 || r == object => return None,
            _ => {}
        }
    }
    let (k, base) = field?;
    let same = arg1 && frame::offset(base, object) == Some(0);
    Some((
        k,
        first
            .and_then(|v| frame::offset(v, object))
            .filter(|&n| same && n > k),
    ))
}
impl Session<'_, '_> {
    pub(crate) fn shared_fields(&self, g: &Graph, pc: u64, t: u64) -> bool {
        let Some((b, n)) = g.blocks.iter().find_map(|b| {
            b.instructions
                .binary_search_by_key(&pc, |i| i.address)
                .ok()
                .map(|n| (b, n))
        }) else {
            return false;
        };
        let Some((k, Some(other))) = field_setup(&b.instructions[..n]) else {
            return false;
        };
        let Ok(idx) = self.callers.read() else {
            return false;
        };
        let Some(info) = idx.targets.get(&t) else {
            return false;
        };
        !info.conflict
            && info.written & 0xf0 == 0
            && info.fields.iter().any(|&(owner, a, c, _)| {
                owner != g.function.address
                    && a == k
                    && c == Some(other)
                    && info.fields.iter().any(|&(w, x, _, bounded)| {
                        bounded && x == k && w != owner && w != g.function.address
                    })
            })
    }
}

#[test]
fn field_addresses_must_share_the_forwarded_object() {
    let set = |dst: &str, base: &str, n| {
        let mut i = Inst::new(0, 4, String::new()).unwrap();
        i.effects.push(Effect::Set(
            dst.into(),
            64,
            Expr::Reg(base.into(), 64).bin("+", Expr::Imm(n)),
        ));
        i
    };
    let mut code = vec![
        set("x0", "x19", 48),
        set("x1", "x8", 8),
        set("x3", "x19", 16),
        set("x2", "x19", 0),
    ];
    assert_eq!(field_setup(&code), Some((16, Some(48))));
    code[2] = set("x3", "x20", 16);
    assert_eq!(field_setup(&code), Some((16, None)));
    code[2] = set("x3", "x19", 16);
    code.insert(1, set("x19", "x20", 0));
    assert_eq!(field_setup(&code), None);
}

impl Session<'_, '_> {
    pub(crate) fn observed_owners(&self, t: u64) -> Option<Vec<u64>> {
        if self.names.len() > 1024 {
            return None;
        }
        let idx = self.callers.read().ok()?;
        let owners = &idx.targets.get(&t)?.incoming;
        (1..=4)
            .contains(&owners.len())
            .then(|| owners.keys().copied().collect())
    }
}
