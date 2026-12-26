//! Conservative register analysis and C-like rendering. Unsupported operations
//! remain visible and are barriers to expression propagation.
use super::structure::{Exit, Region};
use super::*;

mod callbacks;
pub(crate) mod dependencies;
mod forwarded;
mod methods;
pub(crate) const VIRTUAL: &str = "inferred receiver and argument from repeated virtual dispatch";
mod outlined;
mod outcomes;
pub(crate) const TABLE_PAIR: &str = "inferred receiver and table from observed callers";
mod records;
pub(crate) const RANGE_METHOD: &str = "inferred receiver and byte range from matching method calls";
mod slices;
type Signatures = BTreeMap<u64, u16>;
pub(crate) fn arg(abi: Abi, r: &str) -> u16 {
    abi.args()
        .iter()
        .position(|&a| a == r)
        .map_or(0, |n| 1 << n)
}
// Record the widest actual incoming view, including reads before a later
// barrier. Caller setup alone cannot narrow the value the callee consumes.
fn uses(e: &Expr, abi: Abi, live: u16, widths: &mut [u8; 8]) -> u16 {
    match e {
        Expr::Reg(r, w) => {
            let mask = arg(abi, r) & live;
            if mask != 0 {
                let slot = &mut widths[mask.trailing_zeros() as usize];
                *slot = (*slot).max(*w);
            }
            mask
        }
        Expr::Binary(_, a, b) => uses(a, abi, live, widths) | uses(b, abi, live, widths),
        Expr::Unary(_, a) => uses(a, abi, live, widths),
        Expr::Select(c, t, f) => {
            uses(c, abi, live, widths) | uses(t, abi, live, widths) | uses(f, abi, live, widths)
        }
        _ => 0,
    }
}

// A register is an input if there exists a reachable read before its first
// definition. At a join, union the sets of still-unwritten registers.
#[derive(Default)]
pub(super) struct Reads {
    pub(super) observed: u16,
    pub(super) widths: [u8; 8],
    pub(super) uncertain: u16,
    // Uncertainty due to lost instructions/effects cannot be narrowed
    // with a caller-side ABI argument bound.
    unsupported: u16,
    pub(super) forwards: BTreeMap<u64, u16>,
}
pub(crate) fn reads(g: &Graph, abi: Abi, indirect: bool) -> Reads {
    reads_with_sites(g, abi, indirect, |_, _, _| {})
}
fn reads_with_sites(
    g: &Graph,
    abi: Abi,
    indirect: bool,
    on_call: impl FnMut(u64, u64, u16),
) -> Reads {
    walk(g, abi, indirect, None, None, on_call)
}
pub(super) fn walk(
    g: &Graph,
    abi: Abi,
    indirect: bool,
    selected: Option<u64>,
    bounded_methods: Option<&Signatures>,
    mut on_call: impl FnMut(u64, u64, u16),
) -> Reads {
    let mut facts = Reads::default();
    let mut pending = VecDeque::from([(g.function.address, (1u16 << abi.args().len()) - 1)]);
    let mut visited = BTreeMap::<u64, u16>::new();
    let mut result = 0;
    while let Some((addr, mut live)) = pending.pop_front() {
        let seen = visited.entry(addr).or_default();
        live &= !*seen;
        if live == 0 {
            continue;
        }
        *seen |= live;
        let Ok(index) = g.blocks.binary_search_by_key(&addr, |b| b.address) else {
            facts.uncertain |= live;
            facts.unsupported |= live;
            continue;
        };
        let block = &g.blocks[index];
        for ins in &block.instructions {
            for e in &ins.effects {
                match e {
                    Effect::Set(r, _, v) => {
                        result |= uses(v, abi, live, &mut facts.widths);
                        live &= !arg(abi, r);
                    }
                    Effect::Store(_, a, b) | Effect::Compare(a, b, _) => {
                        result |= uses(a, abi, live, &mut facts.widths)
                            | uses(b, abi, live, &mut facts.widths)
                    }
                    Effect::ZeroTest(e, _) | Effect::WriteNzcv(e) => {
                        result |= uses(e, abi, live, &mut facts.widths)
                    }
                    Effect::Ordered(dst, op) => {
                        for a in &op.operands {
                            result |= uses(a, abi, live, &mut facts.widths);
                        }
                        if let Some(r) = dst {
                            live &= !arg(abi, r);
                        }
                    }
                    Effect::UnknownFlags => {}
                    Effect::Opaque if ins.opaque_args.is_some() => {
                        let (read, written) = ins.opaque_args.unwrap();
                        result |= live & read;
                        live &= !written;
                    }
                    Effect::Opaque => {
                        facts.uncertain |= live;
                        facts.unsupported |= live;
                        live = 0;
                    }
                }
            }
            if let Some(v) = &ins.indirect {
                result |= uses(v, abi, live, &mut facts.widths);
            }
            match &ins.flow {
                Flow::If(c, _) => result |= uses(c, abi, live, &mut facts.widths),
                Flow::Switch(table) => result |= uses(&table.index, abi, live, &mut facts.widths),
                Flow::Call(Some(target)) | Flow::Tail(target) => {
                    if live != 0 {
                        on_call(ins.address, *target, live);
                        *facts.forwards.entry(*target).or_default() |= live;
                    }
                    live = 0;
                }
                Flow::Stop if abi == Abi::Arm64 && ins.text.starts_with("brk ") => live = 0,
                Flow::Call(None) | Flow::Indirect if ins.tlv => {
                    result |= live & 1;
                    live &= !1;
                }
                Flow::Call(None) | Flow::Indirect
                    if bounded_methods.is_some_and(|s| s.contains_key(&ins.address)) =>
                {
                    facts.uncertain |= live & bounded_methods.unwrap()[&ins.address];
                    live = 0;
                }
                Flow::Call(None) | Flow::Indirect | Flow::Stop => {
                    if matches!(ins.flow, Flow::Stop) {
                        facts.unsupported |= live;
                    }
                    facts.uncertain |= live;
                    live = 0;
                }
                Flow::Return if !indirect => result |= arg(abi, abi.result()) & live,
                _ => {}
            }
        }
        for &t in &block.successors {
            if addr != g.function.address || selected.is_none_or(|to| to == t) {
                pending.push_back((t, live));
            }
        }
    }
    facts.observed = result;
    facts
}

// Propagate reads, widths and uncertainty together. Evidence only crosses
// a forwarding edge for registers which still hold incoming values.
// Reads observed on another path take precedence over lack of evidence.
fn solve(
    summaries: &mut BTreeMap<u64, Reads>,
    prototypes: &ssa::Prototypes,
    signatures: &mut Signatures,
    partial: &mut BTreeSet<u64>,
    all: u16,
    apple_stack_variadics: bool,
) -> (Signatures, Signatures) {
    let mut unknown = Signatures::new();
    let mut unsupported = Signatures::new();
    for &addr in partial.iter() {
        // At this point the only seeded partials are known variadics.
        // On Darwin ARM64 their optional arguments live on the stack.
        unknown.insert(addr, if apple_stack_variadics { 0 } else { all });
    }
    let mut parents = BTreeMap::<u64, Vec<(u64, u16)>>::new();
    for (&addr, r) in summaries.iter() {
        signatures.insert(addr, r.observed);
        unknown.insert(addr, r.uncertain);
        unsupported.insert(addr, r.unsupported);
        for (&t, &live) in &r.forwards {
            parents.entry(t).or_default().push((addr, live));
        }
    }
    // Reverse edges let a deep chain settle without repeatedly scanning
    // unrelated callees. Only new bits or wider observations enqueue work.
    let mut pending: VecDeque<_> = parents.keys().copied().collect();
    let mut queued: BTreeSet<_> = parents.keys().copied().collect();
    while let Some(t) = pending.pop_front() {
        queued.remove(&t);
        let known = signatures.get(&t).copied().unwrap_or_default();
        let fallback = if signatures.contains_key(&t) { 0 } else { all };
        let missing = unknown.get(&t).copied().unwrap_or(fallback);
        let lost = unsupported.get(&t).copied().unwrap_or(fallback);
        let widths = if let Some(r) = summaries.get(&t) {
            r.widths
        } else if let Some(p) = prototypes.get(&t) {
            std::array::from_fn(|i| p.params.get(i).and_then(|t| t.width()).unwrap_or(0))
        } else {
            [0; 8]
        };
        for &(caller, live) in &parents[&t] {
            let mut changed = false;
            for (map, mask) in [
                (&mut *signatures, known),
                (&mut unknown, missing),
                (&mut unsupported, lost),
            ] {
                let current = map.get_mut(&caller).unwrap();
                let new = mask & live & !*current;
                changed |= new != 0;
                *current |= new;
            }
            let r = summaries.get_mut(&caller).unwrap();
            for (i, &w) in widths.iter().enumerate() {
                if live & (1 << i) != 0 && w > r.widths[i] {
                    r.widths[i] = w;
                    changed = true;
                }
            }
            if changed && parents.contains_key(&caller) && queued.insert(caller) {
                pending.push_back(caller);
            }
        }
    }
    for &addr in summaries.keys() {
        if unknown[&addr] & !signatures[&addr] != 0 {
            partial.insert(addr);
        }
    }
    unknown.retain(|a, mask| {
        *mask &= !signatures.get(a).copied().unwrap_or_default();
        partial.contains(a)
    });
    (unknown, unsupported)
}
fn regs(abi: Abi, mask: u16) -> Vec<String> {
    abi.args()
        .iter()
        .enumerate()
        .filter(|(n, _)| mask & (1 << n) != 0)
        .map(|(_, r)| r.to_string())
        .collect()
}
fn parameter_types(body: &ssa::Ssa, abi: Abi, mask: u16) -> Vec<ssa::Type> {
    regs(abi, mask)
        .iter()
        .map(|reg| {
            body.inputs
                .iter()
                .map(|&id| &body.values[id])
                .find(|v| v.location == *reg)
                .map_or(ssa::Type::Unknown, |v| v.ty)
        })
        .collect()
}

impl Session<'_, '_> {
    // A bounded proof for context-specific forwarding paths. Never cache a receiver
    // on a function, and never generalise a single caller to other entries.
    fn dispatch_reads(
        &self,
        addr: u64,
        args: &objects::Context,
        fuel: &mut usize,
        depth: u8,
        path: &mut BTreeSet<(u64, objects::Context)>,
    ) -> Option<(Reads, bool)> {
        // Each edge only intersects the live mask. Re-entering an identical
        // context cannot add reads beyond the simple paths already explored.
        // Never reuse this cutoff for siblings or different receiver values.
        let key = (addr, args.clone());
        if !path.insert(key.clone()) {
            return Some((Reads::default(), false));
        }
        if depth == 0 || *fuel == 0 || self.is_import(addr) {
            return None;
        }
        let mut graph = self.graph_limit(addr, (*fuel).min(1024)).ok()?;
        *fuel = fuel.checked_sub(graph.count().max(1))?;
        let unresolved = graph.calls.iter().filter(|s| s.target.is_none()).count();
        let before = graph.calls.len();
        self.specialize(&mut graph, args);
        if !graph.warnings.is_empty() {
            return None;
        }
        let mut resolved = before < graph.calls.len()
            || unresolved > graph.calls.iter().filter(|s| s.target.is_none()).count();
        // Each call instruction has its own incoming live mask and
        // receiver. Two branches can reach the same wrapper with different
        // callback values. Combining by target first would cross the paths.
        let mut edges = BTreeMap::<(u64, u64), u16>::new();
        let mut facts = reads_with_sites(&graph, self.abi, false, |pc, t, live| {
            *edges.entry((pc, t)).or_default() |= live;
        });
        if facts.uncertain != 0 || edges.len() > 8 {
            return None;
        }
        if !edges.is_empty() {
            let mut seeds = self.dispatch_args(&graph, args);
            for ((pc, target), live) in edges {
                let seed = seeds.remove(&pc).unwrap_or_default();
                let (child, found) = self.dispatch_reads(target, &seed, fuel, depth - 1, path)?;
                resolved |= found;
                facts.observed |= child.observed & live;
                for (i, w) in child.widths.into_iter().enumerate() {
                    if live & (1 << i) != 0 {
                        facts.widths[i] = facts.widths[i].max(w);
                    }
                }
            }
            facts.forwards.clear();
        }
        path.remove(&key);
        Some((facts, resolved))
    }

    fn refine_dispatch(
        &self,
        root: &Graph,
        context: Option<&objects::Context>,
        summaries: &mut BTreeMap<u64, Reads>,
        by_site: &mut BTreeMap<u64, Reads>,
    ) -> BTreeSet<u64> {
        let mut refined = BTreeSet::new();
        if self.abi != Abi::Arm64 || root.calls.is_empty() {
            return refined;
        }
        let seeds = self.dispatch_args(root, context.unwrap_or(&Default::default()));
        // A wrapper can build a receiver locally even when the caller
        // supplies no known addresses. Keep a separate budget so these
        // probes cannot starve calls with concrete incoming contexts.
        let mut local_fuel = 2048;
        let mut fuel = 8192;
        let mut grouped = BTreeMap::<u64, Vec<_>>::new();
        for site in &root.calls {
            if let Some(t) = site.target {
                grouped.entry(t).or_default().push(site);
            }
        }
        let internal: BTreeSet<_> = summaries
            .iter()
            .filter(|(a, _)| **a != root.function.address)
            .flat_map(|(_, r)| r.forwards.keys().copied())
            .collect();
        for (target, sites) in grouped {
            if target == root.function.address
                || !summaries.contains_key(&target)
                || sites.len() > 8
            {
                continue;
            }
            let mut local = BTreeMap::new();
            for site in &sites {
                let empty = objects::Context::default();
                let (ctx, budget) = if let Some(ctx) = seeds.get(&site.address) {
                    (ctx, &mut fuel)
                } else if summaries[&target].forwards.len() == 1
                    && summaries[&target].unsupported == 0
                {
                    (&empty, &mut local_fuel)
                } else {
                    continue;
                };
                if let Some((r, true)) =
                    self.dispatch_reads(target, ctx, budget, 8, &mut BTreeSet::new())
                {
                    local.insert(site.address, r);
                }
            }
            // Agreement permits a shared summary. When only some receiver
            // contexts resolve, preserve their reads at their exact PCs.
            if !internal.contains(&target)
                && local.len() == sites.len()
                && let Some(first) = local.values().next()
                && local.values().all(|r| r.observed == first.observed)
            {
                let mut agreed = Reads {
                    observed: first.observed,
                    ..Reads::default()
                };
                for r in local.values() {
                    for (a, b) in agreed.widths.iter_mut().zip(r.widths) {
                        *a = (*a).max(b);
                    }
                }
                summaries.insert(target, agreed);
                refined.insert(target);
            } else {
                by_site.extend(local);
            }
        }
        refined
    }
    pub fn decompile(&self, entry: u64) -> Result<Decompilation> {
        self.decompile_in(entry, None)
    }
    pub(super) fn decompile_in(
        &self,
        entry: u64,
        context: Option<&objects::Context>,
    ) -> Result<Decompilation> {
        self.prefer_layouts(entry);
        self.decompile_body(entry, context, true)
    }

    pub(crate) fn decompile_body(
        &self,
        entry: u64,
        context: Option<&objects::Context>,
        specialize_arguments: bool,
    ) -> Result<Decompilation> {
        self.interactive(entry, context, specialize_arguments, &|| false)
    }

    pub fn decompile_cancellable(
        &self,
        entry: u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Decompilation> {
        self.prefer_layouts(entry);
        self.interactive(entry, None, true, cancelled)
    }

    fn interactive(
        &self,
        entry: u64,
        context: Option<&objects::Context>,
        specialize_arguments: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Decompilation> {
        let check = || {
            if cancelled() {
                Err(crate::Error::Cancelled)
            } else {
                Ok(())
            }
        };
        check()?;
        let entry = if self.abi == Abi::Aapcs32 {
            entry & !1
        } else {
            entry
        };
        if self.is_import(entry) {
            let function = self.function(entry);
            let name = safe(&function.name);
            let (pseudocode, inputs, warnings) = if let Some(p) = self.known_signature(entry) {
                let params = p
                    .parameters
                    .iter()
                    .map(ToString::to_string)
                    .chain(p.variadic.then(|| "...".to_owned()))
                    .collect::<Vec<_>>()
                    .join(", ");
                (
                    format!("extern {} {name}({params});\n", p.result),
                    regs(self.abi, (1u16 << p.parameters.len()) - 1),
                    vec![],
                )
            } else {
                (
                    format!("extern unknown {name}(...);\n"),
                    vec![],
                    vec!["external prototype unknown".into()],
                )
            };
            return Ok(Decompilation {
                rendering: Rendering::Declaration,
                ssa: None,
                call_inputs: vec![],
                abi: self.abi,
                expression: None,
                graph: Graph {
                    function,
                    blocks: vec![],
                    calls: vec![],
                    warnings,
                },
                pseudocode,
                inputs,
            });
        }
        let mut graph = self.graph(entry)?;
        crate::fp::normalize(&mut graph, self.abi);
        if let Some(ctx) = context {
            self.specialize(&mut graph, ctx);
        }
        if self.abi == Abi::Arm64 && self.image.info().format == "MachO" {
            methods::repeated_tail(&mut graph);
        }
        check()?;
        let mut signatures = Signatures::new();
        let mut prototypes = ssa::Prototypes::new();
        let mut partial = BTreeSet::new();
        let mut nearby = vec![];
        let mut hints = BTreeMap::new();
        let mut summaries = BTreeMap::from([(entry, reads(&graph, self.abi, false))]);
        // Frame-only chains often overwrite every argument before
        // calling a shared helper. The result type still depends on it.
        let scalar_chain = self.abi == Abi::Arm64
            && graph.calls.len() >= 2
            && !graph
                .blocks
                .iter()
                .flat_map(|b| &b.instructions)
                .any(|i| i.no_return)
            && graph
                .blocks
                .iter()
                .flat_map(|b| &b.instructions)
                .flat_map(|i| &i.effects)
                .all(|e| {
                    let frame_address =
                        |a: &Expr| frame::references(a, "sp") || frame::references(a, "x29");
                    match e {
                        Effect::Store(_, a, _) => frame_address(a),
                        Effect::Set(_, _, Expr::Unary(op, a)) if op.starts_with("load") => {
                            frame_address(a)
                        }
                        Effect::Ordered(..) | Effect::Opaque => false,
                        _ => true,
                    }
                })
            && graph.calls.iter().all(|c| c.target.is_some());
        let mut pending: VecDeque<_> = graph.calls.iter().filter_map(|s| s.target).collect();
        let mut seen = BTreeSet::from([entry]);
        // Count distinct callees and decoded instructions independently.
        // Small tail wrappers can form long chains even on small images.
        let mut fuel = 131_072;
        let mut unavailable = BTreeSet::new();
        while let Some(t) = pending.pop_front() {
            check()?;
            if seen.len() >= 256 || fuel == 0 {
                break;
            }
            if !seen.insert(t) {
                continue;
            }
            if let Some(p) = self.known_signature(t) {
                signatures.insert(t, (1u16 << p.parameters.len()) - 1);
                if p.variadic {
                    partial.insert(t);
                }
                prototypes.insert(
                    t,
                    ssa::Prototype {
                        params: p.parameters.into(),
                        result: p.result,
                        register_only: false,
                        private_stack_safe: self.is_import(t)
                            && !p.variadic
                            && p.parameters.len() <= self.abi.args().len(),
                        read_only: false,
                        writes: None,
                        output_bytes: None,
                        output_limit: None,
                        output_lengths: BTreeMap::new(),
                    },
                );
                continue;
            }
            if self.imports.contains_key(&t) {
                continue;
            }
            if let Ok(child) = self.graph_limit(t, MAX_INST.min(fuel)) {
                fuel = fuel.saturating_sub(child.count());
                let reads = self
                    .copy_dispatch_reads(&child)
                    .unwrap_or_else(|| reads(&child, self.abi, false));
                if let Some(hint) = child.function.formatting_hint(self.abi, reads.observed) {
                    signatures.insert(t, reads.observed);
                    prototypes.insert(
                        t,
                        ssa::Prototype {
                            params: hint.parameters.to_vec(),
                            result: hint.result,
                            register_only: false,
                            private_stack_safe: false,
                            read_only: false,
                            writes: None,
                            output_bytes: None,
                            output_limit: None,
                            output_lengths: BTreeMap::new(),
                        },
                    );
                    hints.insert(t, hint);
                    continue;
                }
                // Prefer dependencies that can change the register signature.
                pending.extend(reads.forwards.keys().copied());
                pending.extend(results::forwarded(&child, self.abi));
                // A wrapper can save its argument across a library call,
                // then restore it into a different slot on just one tail
                // path. The live-register walk stops at that first call.
                if self.abi == Abi::Arm64
                    && child.count() <= 128
                    && child.calls.len() <= 8
                    && child.calls.iter().any(|c| c.tail)
                    && child.calls.iter().all(|c| {
                        !c.inferred && c.target.is_some_and(|a| c.tail || self.is_import(a))
                    })
                {
                    pending.extend(child.calls.iter().filter_map(|c| c.target));
                }
                // Even calls that replace every incoming register can affect
                // the stack summary of their caller. Include small SysV chains.
                if (self.abi == Abi::SysV || scalar_chain)
                    && child.count() <= 128
                    && child.calls.len() <= 8
                {
                    pending.extend(child.calls.iter().filter_map(|c| c.target));
                }
                // For a potential ninth parameter, a nested call's memory
                // effects matter even when every argument was rewritten.
                if self.abi == Abi::Arm64
                    && reads.observed == 0xff
                    && !child.calls.is_empty()
                    && child
                        .blocks
                        .iter()
                        .flat_map(|b| &b.instructions)
                        .flat_map(|i| &i.effects)
                        .any(|e| {
                            matches!(e, Effect::Set(_,64,Expr::Unary(op,p))
                            if op == "load64" && (frame::offset(p,"sp").is_some() || frame::offset(p,"x29").is_some()))
                        })
                {
                    pending.extend(child.calls.iter().filter_map(|site| site.target));
                }
                summaries.insert(t, reads);
                nearby.push(child);
            } else {
                unavailable.insert(t);
            }
        }
        let results = self.results(&graph, &nearby);
        for g in std::iter::once(&graph).chain(&nearby) {
            if results.get(&g.function.address) == Some(&ReturnConvention::Indirect) {
                summaries.insert(g.function.address, reads(g, self.abi, true));
            }
        }
        let apple = self.abi == Abi::Arm64 && self.image.info().format == "MachO";
        let mut by_site = BTreeMap::new();
        let refined = self.refine_dispatch(&graph, context, &mut summaries, &mut by_site);
        let (uncertain, unsupported) = solve(
            &mut summaries,
            &prototypes,
            &mut signatures,
            &mut partial,
            (1u16 << self.abi.args().len()) - 1,
            apple,
        );
        let mut private_copies = BTreeSet::new();
        if apple {
            let mut prior = BTreeMap::new();
            for g in std::iter::once(&graph).chain(&nearby) {
                let addr = g.function.address;
                if let Some(facts) = summaries.get_mut(&addr)
                    && facts.uncertain == 0
                    && !partial.contains(&addr)
                    && let Some((bit, copies)) = ssa::recursive_passthrough(
                        g,
                        signatures[&addr],
                        &signatures,
                        &partial,
                        self,
                    )
                {
                    if addr == entry {
                        private_copies = copies;
                    }
                    prior.insert(addr, signatures[&addr]);
                    facts.observed &= !bit;
                    signatures.entry(addr).and_modify(|m| *m &= !bit);
                }
            }
            // Replay only complete direct adapters. An input must disappear
            // specifically because the downstream recursive mask changed.
            let mut budget = 4096usize;
            for _ in 0..6 {
            check()?;
                let count = prior.len();
                if count == 0 {
                    break;
                }
                for g in std::iter::once(&graph).chain(&nearby) {
                    let addr = g.function.address;
                    if !g.calls.iter().any(|site| {
                        site.tail && site.target.is_some_and(|t| prior.contains_key(&t))
                    }) || g.calls.iter().any(|site| {
                        site.inferred
                            || site.target.is_none_or(|t| {
                                partial.contains(&t)
                                    || results.contains_key(&t)
                                    || !signatures.contains_key(&t)
                            })
                    }) || prior.contains_key(&addr)
                        || partial.contains(&addr)
                        || !g.warnings.is_empty()
                        || g.count() > budget
                        || !summaries.contains_key(&addr)
                        || results.contains_key(&addr)
                    {
                        continue;
                    }
                    budget -= g.count();
                    let live = |previous: bool| -> Option<u16> {
                        let masks = g
                            .calls
                            .iter()
                            .filter_map(|c| c.target)
                            .map(|t| {
                                let mask = if previous {
                                    prior.get(&t).copied().unwrap_or(signatures[&t])
                                } else {
                                    signatures[&t]
                                };
                                (t, mask)
                            })
                            .collect();
                        let body = ssa::build(
                            g,
                            self.abi,
                            &masks,
                            &ssa::Prototypes::new(),
                            &[],
                            None,
                            &results,
                        )?;
                        Some(body.inputs.iter().fold(0, |bits, &id| {
                            bits | arg(self.abi, &body.values[id].location)
                        }))
                    };
                    if let (Some(before), Some(after)) = (live(true), live(false)) {
                        let removed = before & !after & signatures[&addr];
                        if removed != 0 {
                            prior.insert(addr, signatures[&addr]);
                            *signatures.get_mut(&addr).unwrap() &= !removed;
                            summaries.get_mut(&addr).unwrap().observed &= !removed;
                        }
                    }
                }
                if prior.len() == count {
                    break;
                }
            }
        }
        let bounds = if apple {
            dependencies::bounded_sites(
                self,
                &graph,
                &nearby,
                &summaries,
                &uncertain,
                &signatures,
                &results,
            )
        } else {
            dependencies::Bounds::default()
        };
        let mut masks = Signatures::new();
        if !by_site.is_empty() {
            for site in &graph.calls {
                if let Some(t) = site.target
                    && uncertain.contains_key(&t)
                    && let Some(facts) = by_site.get(&site.address)
                {
                    masks.insert(site.address, signatures[&t] | facts.observed);
                }
            }
            // A context-specific read is an incoming parameter of the
            // caller only when that register is still live at this PC.
            reads_with_sites(&graph, self.abi, false, |pc, _, live| {
                if let Some(mask) = masks.get(&pc) {
                    *signatures.entry(entry).or_default() |= live & mask;
                }
            });
        }
        let mut args = regs(self.abi, signatures[&entry]);
        let mut slice_tail = false;
        let mut evidence = signatures.clone();
        if !refined.is_empty() {
            let seeds = self.dispatch_args(&graph, context.unwrap_or(&Default::default()));
            let mut fuel = 4096usize;
            for child in &mut nearby {
            check()?;
                let t = child.function.address;
                if !refined.contains(&t)
                    || child.calls.len() != 1
                    || child.calls[0].target.is_some()
                {
                    continue;
                }
                let contexts = graph
                    .calls
                    .iter()
                    .filter(|c| c.target == Some(t))
                    .map(|c| seeds.get(&c.address))
                    .collect::<BTreeSet<_>>();
                if contexts.len() != 1 {
                    continue;
                }
                let Some(Some(ctx)) = contexts.first() else {
                    continue;
                };
                self.specialize(child, ctx);
                let Some(method) = child.calls[0].target else {
                    continue;
                };
                if signatures.contains_key(&method) || fuel == 0 {
                    continue;
                }
                let Ok(leaf) = self.graph_limit(method, fuel.min(512)) else {
                    continue;
                };
                fuel = fuel.saturating_sub(leaf.count().max(1));
                if !leaf.calls.is_empty() || !leaf.warnings.is_empty() {
                    continue;
                }
                let r = reads(&leaf, self.abi, false);
                if r.uncertain != 0 || r.unsupported != 0 {
                    continue;
                }
                let local = Signatures::from([(method, r.observed)]);
                if let Some(body) =
                    ssa::build(&leaf, self.abi, &local, &prototypes, &[], None, &results)
                {
                    let params = parameter_types(&body, self.abi, r.observed);
                    signatures.insert(method, r.observed);
                    prototypes.insert(
                        method,
                        ssa::Prototype {
                            params,
                            result: body.result,
                            register_only: false,
                            private_stack_safe: false,
                            read_only: false,
                            writes: None,
                            output_bytes: None,
                            output_limit: None,
                            output_lengths: BTreeMap::new(),
                        },
                    );
                }
            }
        }
        signatures.retain(|a, _| !partial.contains(a));
        let unknown = graph
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter(|ins| ins.effects.iter().any(|e| matches!(e, Effect::Opaque)))
            .count();
        if unknown > 0 {
            graph.warnings.push(format!("{unknown} unlifted instructions retained as asm; inferred arguments may be incomplete"));
        }
        let mut fixed_stack = BTreeMap::new();
        // Match types by ABI register even when optimization drops a parameter.
        let mut ordered = nearby.iter().rev().collect::<Vec<_>>();
        // A forwarded pointer can cross more than one wrapper, including
        // wrappers that also have their own stack frame.
        dependencies::children_first(&mut ordered);
        for g in ordered
            .into_iter()
            .filter(|g| signatures.contains_key(&g.function.address))
        {
            if let Some(child) =
                ssa::build(g, self.abi, &signatures, &prototypes, &[], None, &results)
            {
                // Use exactly the inputs proved by the callee's stack walk.
                // Ignoring a failed promotion here could fold real stores.
                let slots = child
                    .inputs
                    .iter()
                    .filter(|&&v| child.values[v].location.starts_with("stack_"))
                    .count();
                if slots > 0 {
                    fixed_stack.insert(g.function.address, slots);
                }
                let params = parameter_types(&child, self.abi, signatures[&g.function.address]);
                prototypes.insert(
                    g.function.address,
                    ssa::Prototype {
                        params,
                        result: child.result,
                        register_only: child.register_only(&prototypes),
                        private_stack_safe: child.private_stack_safe(&prototypes),
                        read_only: child.read_only(&prototypes),
                        writes: child.writes(
                            self.abi,
                            signatures[&g.function.address],
                            &prototypes,
                            &signatures,
                        ),
                        output_bytes: child.output_extent(&prototypes),
                        output_limit: ssa::local_region::output_limit(g, child.convention),
                        output_lengths: BTreeMap::new(),
                    },
                );
            }
        }
        let mut call_inputs = arguments::recover(
            &graph,
            self.abi,
            &evidence,
            &uncertain,
            &results,
            &masks,
            apple.then_some(nearby.as_slice()),
        );
        for site in &mut call_inputs {
            check()?;
            site.fixed_stack_slots = site
                .target
                .and_then(|t| fixed_stack.get(&t).copied())
                .unwrap_or_default();
            if masks.contains_key(&site.address) {
                site.site_evidence = Some("context-specific reads; wrapper signature remains open");
            }
            if site.target.is_some_and(|t| refined.contains(&t)) {
                site.site_evidence = Some("resolved dispatch through caller arguments");
            }
            if site.prototype.is_some() {
                continue;
            }
            site.prototype = site
                .target
                .and_then(|t| hints.get(&t).cloned().or_else(|| self.known_signature(t)));
            if site.partial {
                site.partial_reason = Some(match site.target {
                    None => "indirect target",
                    Some(_) if site.prototype.as_ref().is_some_and(|p| p.variadic) => {
                        "variadic arguments"
                    }
                    Some(t) if self.is_import(t) => "unknown import",
                    Some(t) if unavailable.contains(&t) => "unavailable callee",
                    Some(t) if !summaries.contains_key(&t) => "signature budget",
                    Some(t) if summaries[&t].uncertain != 0 => "incomplete callee reads",
                    Some(_) => "forwarded uncertainty",
                });
            }
        }
        if apple {
            results::guarded_status(&graph, &nearby, &mut call_inputs, &uncertain);
            results::guarded_payloads(
                self,
                &graph,
                &nearby,
                &mut call_inputs,
                &uncertain,
                &evidence,
            );
        }
        self.caller_hints(&mut call_inputs, &mut prototypes);
        // Partial callees need not have printable bodies to supply width
        // information. Keep the prototype's original sparse register order.
        for site in &mut call_inputs {
            let Some(t) = site.target else { continue };
            let (Some(facts), Some(inputs)) = (summaries.get(&t), site.arguments.as_mut()) else {
                continue;
            };
            if inputs.is_empty() || site.prototype.is_some() {
                continue;
            }
            if masks.contains_key(&site.address) {
                for a in inputs {
                    let index = arg(self.abi, a.register).trailing_zeros() as usize;
                    let w = by_site[&site.address].widths[index].max(facts.widths[index]);
                    a.read_width = (w != 0).then_some(w);
                }
                continue;
            }
            let proto = prototypes.entry(t).or_insert_with(|| ssa::Prototype {
                params: vec![],
                result: ssa::Type::Unknown,
                register_only: false,
                private_stack_safe: false,
                read_only: false,
                writes: None,
                output_bytes: None,
                output_limit: None,
                output_lengths: BTreeMap::new(),
            });
            if site.convention.buffer()
                && let Some(&limit) = bounds.outputs.get(&t)
            {
                proto.output_limit = Some(limit);
            }
            if proto.params.is_empty() {
                proto.params.resize(inputs.len(), ssa::Type::Unknown);
            }
            for (a, ty) in inputs.iter_mut().zip(&mut proto.params) {
                let index = arg(self.abi, a.register).trailing_zeros() as usize;
                let w = facts.widths[index];
                if w > 0 {
                    a.read_width = Some(w);
                }
                if *ty == ssa::Type::Unknown && (w == 64 || (w == 32 && a.caller_width == Some(32)))
                {
                    *ty = ssa::Type::Bits(w);
                }
            }
        }
        let mut hidden = None;
        if self.abi == Abi::Arm64
            && call_inputs
                .iter()
                .any(|site| site.fixed_stack_slots != 0 || apple && site.partial)
        {
            self.resolve_arguments(&graph, &mut call_inputs, None);
            stack_args::recover(&graph, &mut call_inputs, apple);
            hidden = Some(frame::listing_hidden(&graph, self.abi, &mut call_inputs));
            for site in &mut call_inputs {
                if site.fixed_stack_slots > 0 && site.stack_arguments.is_empty() {
                    site.partial = true;
                    site.partial_reason = Some("unresolved stack arguments");
                }
            }
        }
        if apple {
            self.bind_slices(
                &graph,
                &nearby,
                &mut call_inputs,
                &uncertain,
                &mut prototypes,
            );
        }
        // Keep the public input list in sync with the two untouched
        // entry words used by this adapter, without changing a global
        // prototype or another call site's evidence.
        if call_inputs
            .iter()
            .any(|s| s.target.is_none() && s.site_evidence == Some(callers::SLICE))
        {
            args = regs(
                self.abi,
                args.iter().fold(0b110, |mask, r| mask | arg(self.abi, r)),
            );
        }
        let mut callback_budget = 4096usize;
        // Output bounds can be checked independently of parameter
        // recovery, even if a site uses a context-specific register mask.
        if self.abi == Abi::Arm64 {
            let mut checked = BTreeSet::new();
            for site in &call_inputs {
                if site.convention.buffer()
                    && let Some(t) = site.target
                    && checked.insert(t)
                    && let Some(child) = nearby.iter().find(|g| g.function.address == t)
                    && let Some(proto) = prototypes.get_mut(&t)
                {
                    if proto.output_limit.is_none() {
                        proto.output_limit =
                            ssa::local_region::output_limit(child, site.convention)
                                .or_else(|| ssa::local_region::output::nested(child, self));
                    }
                    if proto.output_limit.is_some() {
                        proto.output_lengths =
                            ssa::local_region::lengths::summary(child, site.convention)
                                .unwrap_or_default();
                    }
                }
            }
        }
        // Resolve ELF scan formats before SSA consumes the final argument
        // masks. Waiting for its post-pass leaves destinations speculative.
        if hidden.is_none() && call_inputs.iter().any(CallInputs::scan_candidate) {
            self.resolve_arguments(&graph, &mut call_inputs, None);
        }
        // Refine individual call sites only after recovering possible stack
        // arguments. These decisions never feed back into callee summaries.
        for site in &mut call_inputs {
            if apple && site.partial_reason == Some("indirect target") {
                let index = self.candidates.for_function(self, graph.function.address);
                site.candidates = index.at(self, &graph, site);
                if (!index.limited || site.candidates.is_empty())
                    && let Some(reason) = self.callback_contract(&graph, site, &mut callback_budget)
                {
                    site.accept_callback(reason);
                }
            }
            if apple {
                self.closure_site(&graph, site, &mut callback_budget);
            }
            if apple && site.partial_reason == Some("variadic arguments") {
                site.check_darwin_variadic(&graph);
            } else if site.partial_reason == Some("variadic arguments") {
                site.check_scan_operands(self.abi, self.image);
            }
            if self.abi == Abi::Arm64
                && let Some(t) = site.target
                && !masks.contains_key(&site.address)
                && let Some(&missing) = uncertain.get(&t)
                && unsupported.get(&t).is_some_and(|u| u & missing == 0)
                && let Some(child) = std::iter::once(&graph)
                    .chain(&nearby)
                    .find(|g| g.function.address == t)
                && child.warnings.iter().all(|w| {
                    w.starts_with("unresolved indirect") || w.starts_with("control stops at ")
                })
            {
                site.check_clobbers(missing);
                bounds.apply(site);
                if apple {
                    if site.partial
                        && site.dispatch_candidate
                        && missing == 0xf8
                        && site.possible.is_empty()
                        && site.prototype.is_none()
                        && site.fixed_stack_slots == 0
                        && site.stack_arguments.is_empty()
                        && site.arguments.as_ref().is_some_and(|args| {
                            args.iter().map(|a| a.register).eq(["x0", "x1", "x2"])
                        })
                        && self.spilled_slices(child).is_some()
                    {
                        site.partial = false;
                        site.partial_reason = None;
                        site.site_evidence = Some(dependencies::SPILLED);
                    }
                    self.infer_dispatch(entry, entry, child, site, missing);
                    if site.partial {
                        bounds.recover_record(self, &graph, child, site, missing);
                    }
                    self.infer_forwarded_slice(&graph, child, &nearby, site, missing);
                    if self.slice_tail(&graph, child, site, missing).is_some() {
                        slice_tail = true;
                        args = regs(self.abi, 7);
                    }
                    self.infer_boundary(&graph, child, site, missing);
                }
                if t != entry {
                    self.infer_forwarded(entry, child, site, missing);
                }
            }
            if self.abi == Abi::Arm64
                && !site.partial
                && site.convention.scalar()
                && site.prototype.is_none()
                && let Some(t) = site.target
                && ssa::local_region::output::possible_frame_input(self, &graph, site.address, t)
            {
                site.machine_inputs.push("x8".into());
                site.partial = true;
                site.partial_reason = Some("possible frame argument");
            }
        }
        if apple && graph.calls.iter().any(|c| c.tail && c.target.is_none()) {
            self.virtual_arguments(&graph, &mut call_inputs, &mut callback_budget);
        }
        if apple
            && call_inputs.iter().any(|s| s.partial && s.target.is_none())
            && self.candidates.complete(self, graph.function.address).is_some()
        {
            self.entry_pair_result(&graph, &mut call_inputs);
            self.method_contracts(&graph, &mut call_inputs, &mut callback_budget);
            callbacks::contexts(&graph, &mut call_inputs);
            self.sequences(&graph, &mut call_inputs);
            if call_inputs.len() == 2
                && call_inputs.iter().all(|s| {
                    s.partial_reason == Some("indirect target")
                        && s.candidates.is_empty()
                        && s.possible.iter().map(|a| a.register).eq(["x0", "x1", "x2"])
                })
                && self.spilled_slices(&graph).is_some()
            {
                for s in &mut call_inputs {
                    s.accept_callback("inferred spilled receiver and matching slices");
                }
            }
        }
        if apple {
            outlined::bind(&graph, &nearby, &mut call_inputs);
            self.packed_release(&graph, &mut call_inputs);
            self.forwarded_tables(&graph, &nearby, &mut call_inputs, &mut args);
            if args.iter().any(|r| r == "x0") {
                *evidence.entry(entry).or_default() |= 1;
            }
            results::guarded_status(&graph, &nearby, &mut call_inputs, &uncertain);
        }
        if self.abi == Abi::I386 {
            graph
                .warnings
                .push("i386 stack parameters are not yet reconstructed".into());
            for site in &mut call_inputs {
                site.partial = true;
                site.partial_reason = Some("unresolved stack arguments");
            }
        }
        if call_inputs.iter().any(|s| s.partial && s.target.is_some()) {
            graph
                .warnings
                .push("incomplete callee arguments marked with ...".into());
        }
        let (outputs, _) = self.helper_outputs(&graph).unwrap_or_default();
        let reads_x0 = |child: &Graph| {
            child
                .blocks
                .iter()
                .flat_map(|b| &b.instructions)
                .flat_map(|i| &i.effects)
                .any(|e| match e {
                    Effect::Set(_, _, v) | Effect::ZeroTest(v, _) => frame::references(v, "x0"),
                    Effect::Compare(a, b, _) | Effect::Store(_, a, b) => {
                        frame::references(a, "x0") || frame::references(b, "x0")
                    }
                    _ => false,
                })
        };
        if !outputs.is_empty() && !reads_x0(&graph) {
            args.retain(|r| r != "x0");
        }
        for site in &mut call_inputs {
            if !site.partial
                && site.convention.scalar()
                && site.prototype.is_none()
                && let Some(t) = site.target
                && let Some(child) = nearby.iter().find(|g| g.function.address == t)
                && let Some((fields, inputs)) = self.helper_outputs(child)
            {
                site.machine_outputs = fields;
                site.machine_inputs = inputs;
                // A leaf that never reads or defines X0 does not take a
                // scalar passthrough argument just because it ends in RET.
                if !reads_x0(child)
                    && let Some(args) = &mut site.arguments
                {
                    args.retain(|a| a.register != "x0");
                }
            }
        }
        if self.abi == Abi::Arm64 {
            ssa::local_region::ranges::returned_indices(&graph, &nearby, &mut call_inputs);
        }
        self.refine_prototypes(&call_inputs, &evidence, &mut prototypes);
        let mut ssa = ssa::build_outputs(
            &graph,
            self.abi,
            &evidence,
            &prototypes,
            &call_inputs,
            hidden.as_ref(),
            &results,
            &outputs,
            &private_copies,
            true,
        );
        if let Some(s) = &mut ssa {
            if self.abi == Abi::Arm64 && s.uncertain_results() != 0 {
                s.refine_unused_results(
                    &nearby,
                    &mut call_inputs,
                    &prototypes,
                    self.callers_discard_scalar(entry)
                        && !graph
                            .warnings
                            .iter()
                            .any(|w| w.starts_with("control stops")),
                    graph.warnings.is_empty() && self.callers_skip_payload(entry),
                );
            }
            self.refine_parameter_types(entry, s);
            let observed = self.virtual_contract(s, &graph, &mut call_inputs, context);
            check()?;
        self.apply_records(s, &graph, observed.as_ref().or(context), &call_inputs);
            if s.convention.scalar() && matches!(s.result, ssa::Type::Unknown | ssa::Type::Bits(64))
            {
                let previous = s.result;
                s.refresh_result();
                if previous != ssa::Type::Unknown && s.result == ssa::Type::Unknown {
                    s.result = previous;
                }
            }
            self.recover_context(&graph, s);
            // A register at a jump is not evidence of an object return.
            if s.open_transfer() {
                s.result_record = None;
                s.result = ssa::Type::Unknown;
            }
            args.extend(
                s.inputs
                    .iter()
                    .map(|&id| &s.values[id].location)
                    .filter(|r| r.starts_with("stack_") || *r == "x8")
                    .cloned(),
            );
        }
        self.resolve_arguments(&graph, &mut call_inputs, ssa.as_ref());
        parameter::propagate(&nearby, self.abi, &mut call_inputs);
        if apple && let Some(s) = ssa.as_mut() {
            s.mark_inactive();
            s.terminal_arguments(&nearby, &call_inputs, &evidence, &uncertain);
            if specialize_arguments {
                s.guarded_arguments(self, &call_inputs, &nearby);
            }
        }
        if call_inputs.iter().any(|s| !s.stack_arguments.is_empty()) {
            graph.warnings.push(
                "stack arguments inferred from outgoing stores and callee or format evidence"
                    .into(),
            );
        }
        let vector_ops = crate::fp::active(&graph);
        let expression = if vector_ops || results.contains_key(&entry) {
            None
        } else {
            formula::recover(&graph, self.abi)
        };
        for site in &mut call_inputs {
            if site.convention.buffer() {
                site.branch_literals.clear();
            }
        }
        // Wait until caller and guard inference have consumed the raw
        // unknowns. An unexplained scratch read is not a new parameter.
        if self.abi == Abi::Arm64
            && let Some(s) = ssa.as_mut()
            && !matches!(s.convention, ReturnConvention::Pair { .. })
        {
            for v in &mut s.values {
                if matches!(v.op, ssa::Op::Unknown)
                    && !v.clobbered
                    && v.address == graph.function.address
                    && (v
                        .location
                        .strip_prefix('x')
                        .and_then(|r| r.parse::<u8>().ok())
                        .is_some_and(|r| (8..=17).contains(&r))
                        || v.bits == 128
                            && v.location
                                .strip_prefix('v')
                                .and_then(|n| n.parse::<u8>().ok())
                                .is_some_and(|n| n < 32))
                {
                    v.op = ssa::Op::UnspecifiedEntry;
                }
            }
        }
        if let Some(pseudocode) = ssa.as_ref().and_then(|s| {
            s.render(
                self,
                &safe(&graph.function.name),
                &call_inputs,
                &graph,
                uncertain.contains_key(&entry) && !bounds.closed_entry && !slice_tail,
                &Default::default(),
            )
        }) {
            let pseudocode =
                structure::local_edges::recover(void_wrapper(pseudocode, &call_inputs, &graph));
            let pseudocode = outcomes::recover(pseudocode, &graph, self.abi);
            let clobbers = ssa.as_ref().map_or(0, ssa::Ssa::live_clobbers);
            let conditions = ssa.as_ref().map_or(0, ssa::Ssa::unresolved_conditions);
            let preserved = ssa.as_ref().map_or(0, |s| s.unresolved_preserved(self.abi));
            if conditions > 0 {
                graph.warnings.push(format!(
                    "unresolved flag dependencies in {conditions} condition values"
                ));
            }
            if preserved > 0 {
                graph.warnings.push(format!(
                    "{preserved} unproven entry registers retained as unknown_entry values"
                ));
            }
            if clobbers != 0 {
                graph.warnings.push(format!(
                    "{clobbers} register values unavailable after calls, marked unknown_after_call"
                ));
            }
            return Ok(Decompilation {
                rendering: if clobbers + conditions + preserved != 0
                    || call_inputs.iter().any(|s| s.partial)
                    || ssa.as_ref().is_some_and(|s| {
                        s.open_transfer() || s.explicit_frame() || s.uncertain_results() > 0
                    }) {
                    Rendering::PartialSsa
                } else {
                    Rendering::Ssa
                },
                ssa,
                call_inputs,
                abi: self.abi,
                expression,
                graph,
                pseudocode,
                inputs: args,
            });
        }
        let formal =
            arguments::positioned(self.abi, args.iter().map(|r| (r.as_str(), r.clone())), true)
                .collect::<Vec<_>>();
        let math = if vector_ops && graph.calls.len() == 1 {
            graph.calls[0]
                .target
                .and_then(|a| self.imports.get(&a))
                .and_then(|import| crate::fp::math_tail::imported(&graph, self.abi, import))
        } else {
            None
        };
        if math.is_some() {
            for warning in &mut graph.warnings {
                if warning == "incomplete callee arguments marked with ..." {
                    *warning="libm square root reconstructed from hardware and fallback paths; raw call arguments remain incomplete".into();
                }
            }
        }
        let view = math.as_ref().map_or(&graph, |root| &root.graph);
        if vector_ops
            && let Some((pseudocode, inputs)) =
                crate::fp::propagate::render(view, self.abi, &safe(&graph.function.name))
        {
            return Ok(Decompilation {
                rendering: Rendering::FloatingSsa,
                ssa,
                call_inputs,
                abi: self.abi,
                expression: None,
                graph,
                pseudocode,
                inputs,
            });
        }
        let leaf = if vector_ops {
            crate::fp::leaf(view, self.abi)
        } else {
            None
        };
        if vector_ops && leaf.is_none() {
            graph.warnings.push("FP/SIMD operations lifted with register state; parameter, call and result types may be incomplete".into());
        }
        let leaf = if let Some(root) = &math {
            let mut l = leaf.unwrap_or_else(|| crate::fp::Leaf {
                args: formal.clone(),
                result: String::new(),
                setup: String::new(),
                value: String::new(),
            });
            l.result = format!("f{}", root.width);
            l.value = format!("fp_value{}({})", root.width, root.reg);
            Some(l)
        } else {
            leaf
        };
        let mut text = if let Some(l) = &leaf {
            format!(
                "{} {}({}) {{\n{}",
                l.result,
                safe(&graph.function.name),
                l.args.join(", "),
                l.setup
            )
        } else {
            format!("{}({}) {{\n", safe(&graph.function.name), formal.join(", "))
        };
        if let Some(expression) = expression {
            let state = State::default();
            let rendered = match &expression {
                Expr::Select(c, t, f) => format!(
                    "    if ({}) {{\n        return {};\n    }} else {{\n        return {};\n    }}\n",
                    state.expr(c),
                    state.expr(t),
                    state.expr(f)
                ),
                _ => format!("    return {};\n", state.expr(&expression)),
            };
            text.push_str(&rendered);
            text.push_str("}\n");
            return Ok(Decompilation {
                rendering: Rendering::Formula,
                ssa,
                call_inputs,
                abi: self.abi,
                expression: Some(expression),
                graph,
                pseudocode: text,
                inputs: args,
            });
        }
        let hidden =
            hidden.unwrap_or_else(|| frame::listing_hidden(&graph, self.abi, &mut call_inputs));
        let mut edges = BTreeMap::new();
        for site in &call_inputs {
            for &pred in site.branch_literals.keys() {
                edges.insert(pred, site);
            }
        }
        let display = math
            .as_ref()
            .map_or(&graph.blocks, |root| &root.graph.blocks);
        let mut flag_edges =
            crate::fp::propagate::FlagEdges::new(if vector_ops { display } else { &[] }, entry);
        let mut bodies = BTreeMap::new();
        for b in display {
            let fold = !vector_ops
                && call_inputs.iter().all(|c| c.convention.scalar())
                && graph.blocks.len() == 1
                && matches!(
                    b.instructions.last().map(|i| &i.flow),
                    Some(Flow::Return | Flow::Tail(_))
                )
                && b.successors.is_empty()
                && !b.instructions.iter().flat_map(|i| &i.effects).any(|e| {
                    matches!(
                        e,
                        Effect::Ordered(..)
                            | Effect::WriteNzcv(..)
                            | Effect::Set(_, 128, _)
                            | Effect::Store(128, ..)
                    ) || matches!(e, Effect::Set(r,_,_) if r.starts_with('v'))
                })
                && unknown == 0
                && graph
                    .calls
                    .iter()
                    .all(|site| site.target.is_some_and(|t| signatures.contains_key(&t)));
            let mut printer = Printer::new(
                self,
                &call_inputs,
                fold,
                results.get(&entry).copied().unwrap_or_default(),
            );
            let mut copies = BTreeMap::new();
            let mut inlined = if fold {
                BTreeSet::new()
            } else {
                inlined_setup(b, &call_inputs, &mut copies)
            };
            if let Some(site) = edges.get(&b.address) {
                // Only the trailing pure writes feeding this call are redundant.
                let regs = &site.branch_literals[&b.address];
                for i in b
                    .instructions
                    .iter()
                    .rev()
                    .skip_while(|i| matches!(i.flow, Flow::Jump(_)))
                {
                    if !matches!(i.flow, Flow::Next)
                        || !matches!(i.effects.as_slice(),
                       [Effect::Set(r, _, value)] if regs.contains_key(r.as_str()) && pure(value))
                    {
                        break;
                    }
                    inlined.insert(i.address);
                }
            }
            // Install aliases at the original write, never before it.
            let result = self.abi.result();
            let last_value = b.instructions.split_last().and_then(|(last, body)| {
                if fold || !matches!(last.flow, Flow::Return) {
                    return None;
                }
                let i = body.iter().rev().find(|i| !hidden.contains(&i.address))?;
                if let [Effect::Set(r, w @ (32 | 64), Expr::Imm(n))] = i.effects.as_slice()
                    && r == result
                    && matches!(i.flow, Flow::Next)
                {
                    Some((i.address, if *w == 32 { *n & 0xffff_ffff } else { *n }))
                } else {
                    None
                }
            });
            for ins in &b.instructions {
                if matches!(ins.flow, Flow::Return)
                    && let Some(l) = &leaf
                {
                    printer.lines.push(format!("return {};", l.value));
                } else if matches!(ins.flow, Flow::Return) && graph.function.is_drop_glue() {
                    printer.lines.push("return;".into());
                } else if let Some((_, n)) = last_value.filter(|(pc, _)| *pc == ins.address) {
                    printer
                        .state
                        .values
                        .insert(result.into(), State::default().expr(&Expr::Imm(n)));
                } else if let Some((reg, src)) = copies.get(&ins.address) {
                    printer.state.values.insert(reg.clone(), src.clone());
                } else if !hidden.contains(&ins.address) && !inlined.contains(&ins.address) {
                    printer.instruction(ins);
                }
            }
            if let Some(site) = edges.get(&b.address) {
                let target = self.function(site.target.unwrap());
                printer.lines.push(format!(
                    "{} = {}({}); /* via {:#x} {:#x} */",
                    self.abi.result(),
                    safe(&target.name),
                    site.branch_args(self.abi, b.address),
                    b.address,
                    site.address
                ));
            }
            let last = b.instructions.last().unwrap();
            let exit = match &last.flow {
                Flow::If(Expr::Condition(cc), t)
                    if vector_ops
                        && last.effects.is_empty()
                        && let [.., cmp, _] = b.instructions.as_slice()
                        && let Some(branch) = flag_edges.direct_branch(
                            *t,
                            last.next,
                            &mut printer.lines,
                            cmp,
                            cc,
                            |v| printer.state.expr(v),
                        ) =>
                {
                    branch
                }
                Flow::If(c, t) => Exit::Branch(printer.state.expr(c), *t, last.next),
                Flow::Jump(t) => Exit::Next(*t),
                Flow::Switch(table) => {
                    Exit::Switch(printer.state.expr(&table.index), table.targets.clone())
                }
                Flow::Next | Flow::Call(_) if !last.no_return => Exit::Next(last.next),
                _ => Exit::Done,
            };
            bodies.insert(
                b.address,
                Region {
                    lines: printer.lines,
                    exit,
                },
            );
        }
        flag_edges.finish(&mut bodies);
        structure::guards::summarize(self, &graph, &mut bodies);
        structure::emit(&mut text, entry, bodies);
        text.push_str("}\n");
        if text.contains("flags(") {
            graph
                .warnings
                .push("unresolved flag dependencies retained as flags(...)".into());
        }
        let text = structure::local_edges::recover(void_wrapper(text, &call_inputs, &graph));
        let text = outcomes::recover(text, &graph, self.abi);
        Ok(Decompilation {
            rendering: Rendering::Registers,
            ssa,
            call_inputs,
            abi: self.abi,
            expression: None,
            graph,
            pseudocode: text,
            inputs: args,
        })
    }
}

pub(super) fn pure(value: &Expr) -> bool {
    match value {
        Expr::Reg(..) | Expr::Imm(_) => true,
        Expr::Unary(op, a) if op == "~" => pure(a),
        Expr::Binary("+" | "-" | "|" | "&" | "^" | "<<", a, b) => pure(a) && pure(b),
        _ => false,
    }
}

// In the register fallback only elide an uninterrupted run of pure
// argument writes immediately before a direct call. Their final values
// appear in the call and their registers are caller-saved on every ABI.
// In particular never elide memory reads, flag writes or an indirect target.
fn inlined_setup(
    b: &Block,
    calls: &[CallInputs],
    copies: &mut BTreeMap<u64, (String, String)>,
) -> BTreeSet<u64> {
    let mut hidden = BTreeSet::new();
    for (pos, ins) in b.instructions.iter().enumerate() {
        if !matches!(ins.flow, Flow::Call(Some(_)) | Flow::Tail(_)) || ins.indirect.is_some() {
            continue;
        }
        let Some(site) = arguments::at(calls, ins.address) else {
            continue;
        };
        let Some(args) = site.arguments.as_ref() else {
            continue;
        };
        if !site.branch_literals.is_empty() {
            hidden.insert(ins.address);
        }
        for prev in b.instructions[..pos].iter().rev() {
            // Only full-width copies of untouched registers are stable
            // across the remaining (constant) argument writes.
            if !site.partial
                && site.site_evidence.is_none()
                && matches!(prev.flow, Flow::Next)
                && let [Effect::Set(r, 64, Expr::Reg(src, 64))] = prev.effects.as_slice()
                && args.iter().any(|a| a.register == r && a.value.is_none())
                && !args.iter().any(|a| a.register == src)
                && site.branch_literals.is_empty()
            {
                copies.insert(prev.address, (r.clone(), src.clone()));
                break;
            }
            let [Effect::Set(reg, _, v)] = prev.effects.as_slice() else {
                break;
            };
            if !matches!(prev.flow, Flow::Next)
                || !pure(v)
                || !args.iter().any(|a| a.register == reg && a.value.is_some())
            {
                break;
            }
            hidden.insert(prev.address);
        }
    }
    hidden
}

fn safe(s: &str) -> String {
    s.chars().flat_map(char::escape_debug).collect()
}
#[derive(Default)]
struct State {
    values: BTreeMap<String, String>,
    flags: Option<(String, String, u8)>,
    zero_only: bool,
    predicate: Option<(String, String)>,
}
// A W-register assignment zero-extends. Skip the explicit conversion
// only when the expression itself proves its upper bits are clear.
fn fits_word(e: &Expr) -> bool {
    match e {
        Expr::Imm(n) => u32::try_from(*n).is_ok(),
        Expr::Reg(_, 32) => true,
        Expr::Unary(op, _) => matches!(
            op.as_str(),
            "load8" | "load16" | "load32" | "u8" | "u16" | "u32"
        ),
        Expr::Binary("&", a, b) => fits_word(a) || fits_word(b),
        Expr::Binary("|" | "^", a, b) => fits_word(a) && fits_word(b),
        Expr::Binary(">>", a, _) => fits_word(a),
        Expr::Select(_, a, b) => fits_word(a) && fits_word(b),
        _ => false,
    }
}
impl State {
    fn get(&self, r: &str) -> String {
        self.values.get(r).cloned().unwrap_or_else(|| r.to_owned())
    }
    fn expr(&self, e: &Expr) -> String {
        match e {
            Expr::Imm(v) if v.unsigned_abs() > 4096 => format!("{:#x}", *v as u64),
            Expr::Imm(v) => v.to_string(),
            Expr::Reg(r, bits) => {
                let s = self.get(r);
                if (*bits == 64 && !r.starts_with('v'))
                    || *bits == 128
                    || s.starts_with(&format!("u{bits}("))
                    || s.parse::<u32>().is_ok()
                {
                    s
                } else {
                    format!("u{bits}({s})")
                }
            }
            Expr::Binary("fp_args", a, b) => format!("{}, {}", self.expr(a), self.expr(b)),
            Expr::Unary(op, a) if op == "u32" && matches!(&**a, Expr::Reg(_, 32)) => self.expr(a),
            Expr::Unary(op, a) => format!("{op}({})", self.expr(a)),
            Expr::Binary(op, a, b)
                if op.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                    && *op != "asr"
                    && !op.starts_with("u<")
                    && !op.starts_with("u>") =>
            {
                format!("{op}({}, {})", self.expr(a), self.expr(b))
            }
            // A low mask discards every bit the register view truncates.
            Expr::Binary("&", a, b)
                if let Expr::Reg(r, 32) = &**a
                    && !r.starts_with('v')
                    && matches!(**b, Expr::Imm(0..=4294967295)) =>
            {
                format!("({} & {})", self.get(r), self.expr(b))
            }
            Expr::Binary("asr", a, b) => format!("({} >> {})", self.expr(a), self.expr(b)),
            Expr::Binary(op, a, b) => format!("({} {op} {})", self.expr(a), self.expr(b)),
            Expr::Select(c, t, f) => {
                format!("({} ? {} : {})", self.expr(c), self.expr(t), self.expr(f))
            }
            Expr::Condition(op) => {
                if let Some((cc, result)) = &self.predicate
                    && cc == op
                {
                    return result.clone();
                }
                if let Some((r, _, _)) = &self.flags
                    && let Some(test) = crate::fp::test(r, op)
                {
                    return test;
                }
                // Sign is the high bit of a width-truncated difference,
                // including on signed overflow. It is distinct from SF != OF.
                if let Some((a, b, w)) = &self.flags
                    && *w > 1
                    && matches!(*op, "mi" | "pl")
                {
                    let op = if *op == "mi" { "<" } else { ">=" };
                    let diff = if b == "0" {
                        a.clone()
                    } else {
                        format!("({a} - {b})")
                    };
                    return format!("i{w}({diff}) {op} 0");
                }
                if let Some((a, b, w)) = &self.flags
                    && (!self.zero_only || matches!(*op, "==" | "!="))
                {
                    if *w == 1 && self.zero_only {
                        return if *op == "!=" {
                            a.clone()
                        } else {
                            format!("!({a})")
                        };
                    }
                    match *op {
                        "==" | "!=" => return format!("{a} {op} {b}"),
                        ">" | "<" | ">=" | "<=" => return format!("i{w}({a}) {op} i{w}({b})"),
                        "u>" | "u<" | "u>=" | "u<=" => {
                            let cast = |x: &str| {
                                if (x.starts_with(&format!("u{w}(")) && x.ends_with(')'))
                                    || x.parse::<u64>().is_ok_and(|n| {
                                        n.checked_shr(u32::from(*w)).unwrap_or(0) == 0
                                    })
                                {
                                    x.to_owned()
                                } else {
                                    format!("u{w}({x})")
                                }
                            };
                            return format!("{} {} {}", cast(a), &op[1..], cast(b));
                        }
                        _ => {}
                    }
                }
                format!("flags(\"{op}\")")
            }
        }
    }
}
struct Printer<'s, 'i, 'a> {
    convention: ReturnConvention,
    session: &'s Session<'i, 'a>,
    calls: &'s [CallInputs],
    lines: Vec<String>,
    state: State,
    fold: bool,
    temp: usize,
}
impl<'s, 'i, 'a> Printer<'s, 'i, 'a> {
    fn new(
        session: &'s Session<'i, 'a>,
        calls: &'s [CallInputs],
        fold: bool,
        convention: ReturnConvention,
    ) -> Self {
        Self {
            convention,
            session,
            calls,
            lines: vec![],
            state: State::default(),
            fold,
            temp: 0,
        }
    }
    fn call(&self, pc: u64, target: Option<u64>) -> String {
        let Some(t) = target else {
            return "indirect_call(...)".into();
        };
        let args = arguments::at(self.calls, pc)
            .map(|site| {
                let args = site.arguments.as_deref().unwrap_or_default();
                arguments::positioned(
                    self.session.abi,
                    args.iter().map(|arg| {
                        (arg.register, {
                            if let Some(literal) = &arg.literal {
                                literal.quoted()
                            } else if let Some(value) = arg.value {
                                self.state.expr(&Expr::Imm(value as i64))
                            } else {
                                self.state.get(arg.register)
                            }
                        })
                    }),
                    false,
                )
                .chain(
                    site.convention
                        .buffer()
                        .then(|| format!("out = {}", self.state.get("x8"))),
                )
                .chain(site.stack_values(None))
                .chain(site.partial.then(|| "...".into()))
                .collect::<Vec<_>>()
                .join(", ")
            })
            .unwrap_or_else(|| "...".into());
        let call = format!("{}({args})", safe(&self.session.function(t).name));
        if arguments::at(self.calls, pc).is_some_and(|s| s.site_evidence == Some(callers::DISPATCH))
        {
            format!("/* {} */ {call}", callers::DISPATCH)
        } else {
            call
        }
    }
    fn bind(&mut self, r: &str, mut v: String) {
        if self.fold {
            if v.len() > 112 || v.contains("load") {
                self.temp += 1;
                // v0..v31 already name physical ARM SIMD registers.
                let temp = if self.session.abi == Abi::Arm64 {
                    "tmp"
                } else {
                    "v"
                };
                self.lines.push(format!("let {temp}{} = {v};", self.temp));
                v = format!("{temp}{}", self.temp);
            }
            self.state.values.insert(r.to_owned(), v);
        } else {
            self.lines.push(format!("{r} = {v};"));
        }
    }
    fn instruction(&mut self, ins: &Inst) {
        if matches!(ins.flow, Flow::Call(_))
            || ins.effects.iter().any(|e| {
                matches!(
                    e,
                    Effect::Compare(..)
                        | Effect::ZeroTest(..)
                        | Effect::WriteNzcv(..)
                        | Effect::UnknownFlags
                        | Effect::Opaque
                )
            })
        {
            self.state.predicate = None;
        }
        if let Flow::Call(Some(t)) = ins.flow
            && let Some(site) = arguments::at(self.calls, ins.address)
            && !site.machine_outputs.is_empty()
        {
            let args = site
                .arguments
                .iter()
                .flatten()
                .map(|a| self.state.get(a.register))
                .chain(
                    site.machine_inputs
                        .iter()
                        .map(|r| format!("caller_{r} = {}", self.state.get(r))),
                )
                .collect::<Vec<_>>()
                .join(", ");
            let fields = site
                .machine_outputs
                .iter()
                .map(|r| {
                    if let Some(cc) = r.strip_prefix("flag_") {
                        let res = format!("condition_{:x}", ins.address);
                        self.state.predicate = Some((cc.into(), res.clone()));
                        res
                    } else {
                        self.state.values.remove(r);
                        r.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            self.lines.push(format!(
                "({fields}) = {}({args}); /* inferred results {:#x} */",
                safe(&self.session.function(t).name),
                ins.address
            ));
            self.state.flags = None;
            return;
        }
        for effect in &ins.effects {
            match effect {
                Effect::WriteNzcv(src) => {
                    self.lines
                        .push(format!("write_nzcv({});", self.state.expr(src)));
                    self.state.flags = None;
                }
                Effect::UnknownFlags => self.state.flags = None,
                Effect::ZeroTest(Expr::Select(guard, diff, otherwise), width)
                    if matches!(**otherwise, Expr::Imm(0 | 1)) =>
                {
                    let condition = self.state.expr(guard);
                    let test = match &**diff {
                        Expr::Binary("-", a, b) => {
                            format!("{} != {}", self.state.expr(a), self.state.expr(b))
                        }
                        v => format!("u{width}({}) != 0", self.state.expr(v)),
                    };
                    let predicate = if **otherwise == Expr::Imm(0) {
                        format!("({condition}) && ({test})")
                    } else {
                        format!("!({condition}) || ({test})")
                    };
                    // The combined predicate is already Boolean.
                    self.state.flags = Some((predicate, "0".into(), 1));
                    self.state.zero_only = true;
                }
                Effect::ZeroTest(e, w) => {
                    self.state.flags =
                        Some((format!("u{w}({})", self.state.expr(e)), "0".to_owned(), *w));
                    self.state.zero_only = true;
                }
                Effect::Compare(a, b, w) => {
                    self.state.zero_only = false;
                    self.state.flags = Some((self.state.expr(a), self.state.expr(b), *w))
                }
                Effect::Set(r, w, v) => {
                    let mut val = self.state.expr(v);
                    // A later branch must not re-evaluate a comparison using a rewritten operand.
                    if !self.fold
                        && let Some((left, right, _)) = &self.state.flags
                        && [left, right].iter().any(|s| {
                            s.split(|c: char| !c.is_ascii_alphanumeric())
                                .any(|name| name == r)
                        })
                    {
                        self.state.flags = None;
                    }
                    if *w == 32
                        && !fits_word(v)
                        && val.parse::<u32>().is_err()
                        && !val.starts_with("u32(")
                    {
                        val = format!("u32({val})");
                    }
                    self.bind(r, val);
                }
                Effect::Ordered(dst, op) => {
                    let call = op.format(|v| self.state.expr(v));
                    if let Some(r) = dst {
                        self.state.values.remove(r);
                        if self.state.flags.as_ref().is_some_and(|(x, y, _)| {
                            [x, y].iter().any(|s| {
                                s.split(|c: char| !c.is_ascii_alphanumeric())
                                    .any(|n| n == r)
                            })
                        }) {
                            self.state.flags = None;
                        }
                        self.lines.push(format!("{r} = {call};"));
                    } else {
                        self.lines.push(format!("{call};"));
                    }
                }
                Effect::Store(w, p, v) => self.lines.push(format!(
                    "store{w}({}, {});",
                    self.state.expr(p),
                    self.state.expr(v)
                )),
                Effect::Opaque => {
                    for (r, val) in &self.state.values {
                        self.lines.push(format!("{r} := {val};"));
                    }
                    self.state = State::default();
                    self.fold = false;
                    self.lines
                        .push(format!("asm({:?}); /* {:#x} */", ins.text, ins.address));
                }
            }
        }
        if !self.fold
            && let [Effect::ZeroTest(_, w), Effect::Set(r, _, _)] = ins.effects.as_slice()
        {
            self.state.flags = Some((r.clone(), "0".into(), *w));
        }
        // A destructive subtraction invalidates its inputs, but ZF still
        // describes the truncated destination. Other flags need the old inputs.
        if !self.fold
            && let [
                Effect::Compare(a, b, w),
                Effect::Set(r, bits, Expr::Binary("-", x, y)),
            ] = ins.effects.as_slice()
            && w == bits
            && a == x.as_ref()
            && b == y.as_ref()
            && self.state.flags.is_none()
        {
            self.state.flags = Some((r.clone(), "0".into(), *w));
            self.state.zero_only = true;
        }
        let abi = self.session.abi;
        match ins.flow {
            Flow::Call(t) => {
                let mut call = match (&ins.indirect, t) {
                    (Some(expr), None) if ins.tlv => format!(
                        "(*{})({}) /* thread local */",
                        self.state.expr(expr),
                        self.state.get("x0")
                    ),
                    (Some(expr), None)
                        if arguments::at(self.calls, ins.address).is_some_and(|s| !s.partial) =>
                    {
                        let args = arguments::at(self.calls, ins.address)
                            .into_iter()
                            .flat_map(|s| s.arguments.iter().flatten())
                            .map(|a| {
                                a.literal
                                    .as_ref()
                                    .map_or_else(|| self.state.get(a.register), |l| l.quoted())
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        format!("(*{})({args})", self.state.expr(expr))
                    }
                    (Some(expr), None) => {
                        let setup = arguments::at(self.calls, ins.address)
                            .into_iter()
                            .flat_map(|s| &s.callback_setup)
                            .map(|r| format!("{r}? = {}, ", self.state.get(r)))
                            .collect::<String>();
                        format!("indirect_call({}, {setup}...)", self.state.expr(expr))
                    }
                    _ => self.call(ins.address, t),
                };
                if let Some(note) =
                    arguments::at(self.calls, ins.address).and_then(CallInputs::candidate_note)
                {
                    call.push(' ');
                    call.push_str(&note);
                }
                if ins.indirect.is_some() && t.is_some() {
                    call.push_str(" /* inferred target */");
                }
                self.state.flags = None;
                self.state
                    .values
                    .retain(|r, _| abi.preserved(r) || ins.tlv && abi.tlv_saved(r));
                if ins.no_return {
                    self.lines
                        .push(format!("{call}; /* noreturn {:#x} */", ins.address));
                } else if arguments::at(self.calls, ins.address)
                    .is_some_and(|c| matches!(c.convention, ReturnConvention::Pair { .. }))
                {
                    self.lines.push(format!(
                        "({}, {}) = {call}; /* {:#x} */",
                        abi.result(),
                        abi.second_result().expect("pair ABI"),
                        ins.address
                    ));
                } else if arguments::at(self.calls, ins.address)
                    .is_some_and(|c| c.convention == ReturnConvention::Indirect)
                    || t.and_then(|t| self.session.known_signature(t))
                        .is_some_and(|p| p.result == ssa::Type::Void)
                {
                    self.lines.push(format!("{call}; /* {:#x} */", ins.address));
                } else if self.fold {
                    self.temp += 1;
                    let name = format!("result{}", self.temp);
                    self.lines
                        .push(format!("let {name} = {call}; /* {:#x} */", ins.address));
                    self.bind(abi.result(), name);
                } else {
                    self.lines.push(format!(
                        "{} = {call}; /* {:#x} */",
                        abi.result(),
                        ins.address
                    ));
                }
            }
            Flow::Tail(t) if ins.no_return => self.lines.push(format!(
                "{}; /* noreturn tail {:#x} */",
                self.call(ins.address, Some(t)),
                ins.address
            )),
            Flow::Tail(t)
                if self.convention == ReturnConvention::Indirect
                    || self
                        .session
                        .known_signature(t)
                        .is_some_and(|p| p.result == ssa::Type::Void) =>
            {
                self.lines.push(format!(
                    "{}; /* tail {:#x} */",
                    self.call(ins.address, Some(t)),
                    ins.address
                ));
                self.lines.push("return;".into());
            }
            Flow::Tail(t) => self.lines.push(format!(
                "return {}; /* {}tail {:#x} */",
                self.call(ins.address, Some(t)),
                if ins.indirect.is_some() {
                    "inferred "
                } else {
                    ""
                },
                ins.address
            )),
            Flow::Return if self.convention == ReturnConvention::Indirect => {
                self.lines.push("return;".into())
            }
            Flow::Return if matches!(self.convention, ReturnConvention::Pair { .. }) => {
                self.lines.push(format!(
                    "return ({}, {});",
                    self.state.get(abi.result()),
                    self.state.get(abi.second_result().expect("pair ABI"))
                ));
            }
            Flow::Return => self
                .lines
                .push(format!("return {};", self.state.get(abi.result()))),
            Flow::Stop => self.lines.push(format!("stop({:?});", ins.text)),
            Flow::Indirect => {
                let dest = ins
                    .indirect
                    .as_ref()
                    .map_or_else(|| format!("{:?}", ins.text), |e| self.state.expr(e));
                self.lines
                    .push(format!("indirect_jump({dest}); /* {:#x} */", ins.address));
            }
            _ => {}
        }
    }
}

#[test]
fn word_masks_and_compare_literals_respect_register_width() {
    let mut state = State::default();
    let masked = |mask| {
        Expr::Binary(
            "&",
            Box::new(Expr::Reg("x2".into(), 32)),
            Box::new(Expr::Imm(mask)),
        )
    };
    assert_eq!(state.expr(&masked(255)), "(x2 & 255)");
    assert_eq!(state.expr(&masked(1 << 32)), "(u32(x2) & 0x100000000)");
    assert!(!fits_word(&Expr::Binary(
        "+",
        Box::new(masked(255)),
        Box::new(Expr::Imm(1 << 32))
    )));
    state.flags = Some(("x2".into(), "255".into(), 8));
    assert_eq!(state.expr(&Expr::Condition("u<")), "u8(x2) < 255");
    state.flags = Some(("x2".into(), "256".into(), 8));
    assert_eq!(state.expr(&Expr::Condition("u<")), "u8(x2) < u8(256)");
}

#[test]
fn sign_tests_use_wrapped_differences() {
    let state = State {
        flags: Some(("a".into(), "b".into(), 32)),
        ..State::default()
    };
    assert_eq!(state.expr(&Expr::Condition("mi")), "i32((a - b)) < 0");
    assert_eq!(state.expr(&Expr::Condition("pl")), "i32((a - b)) >= 0");
    assert_eq!(state.expr(&Expr::Condition("<")), "i32(a) < i32(b)");
}

// A single, verified void import followed only by a return or frame
// teardown cannot supply the caller with a scalar. Reject nontrivial
// bypass paths, explicit result expressions and opaque transfers.
fn void_wrapper(text: String, calls: &[CallInputs], graph: &Graph) -> String {
    let ([call], [site]) = (calls, graph.calls.as_slice()) else {
        return text;
    };
    let Some(proto) = &call.prototype else {
        return text;
    };
    if proto.result != ssa::Type::Void
        || call.target.is_none()
        || call.target != site.target
        || site.inferred
        || graph.blocks.len() > 5
        || graph
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .any(|i| i.effects.iter().any(|e| matches!(e, Effect::Opaque)))
    {
        return text;
    }
    let name = proto.display_name();
    let lines: Vec<_> = text.lines().collect();
    let Some(k) = lines
        .iter()
        .position(|l| l.trim_start().starts_with(&format!("{name}(")))
    else {
        return text;
    };
    // An early return can carry a scalar even though the call cannot.
    // Only recognize a conditional deallocation when the same pointer
    // is tested for null and passed to the deallocator. Keep mixed
    // results for other conditional calls unless SSA proved them void.
    if graph.blocks.iter().any(|b| {
        b.instructions
            .iter()
            .any(|i| matches!(i.flow, Flow::If(..)))
    }) {
        let deallocator = matches!(
            (proto.library.as_str(), proto.symbol.as_str()),
            ("libc.so.6", "free") | ("libstdc++.so.6", "_ZdlPv" | "_ZdaPv")
        );
        let Some(ptr) = lines[k]
            .trim_start()
            .strip_prefix(name)
            .and_then(|s| s.strip_prefix('('))
            .and_then(|s| s.split_once(");"))
            .map(|(p, _)| p)
        else {
            return text;
        };
        if !deallocator
            || ptr.is_empty()
            || !ptr.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || k != 2
            || !lines[1]
                .trim_start()
                .starts_with(&format!("if ({ptr} == 0) return "))
            || lines[k..].iter().any(|l| l.contains("if ("))
        {
            return text;
        }
    }
    let Some((prefix, args)) = lines[0].split_once('(') else {
        return text;
    };
    if prefix.contains(',')
        || lines.iter().any(|l| {
            l.contains("goto ") || l.contains("while ") || l.contains("switch ") || l.ends_with(':')
        })
    {
        return text;
    }
    let mut out = vec![format!(
        "void {}({args}",
        prefix.split_whitespace().last().unwrap_or(prefix)
    )];
    for (i, line) in lines.iter().enumerate().skip(1) {
        let s = line.trim();
        if i > k && s.starts_with("bits64 unspecified_") && s.contains(" = unknown_after_call(") {
            continue;
        }
        if let Some((guard, value)) = line.split_once("return ") {
            let Some(v) = value.strip_suffix(';') else {
                return text;
            };
            if !(v == "rax"
                || v == "unspecified_x0"
                || v == "unspecified_rax"
                || v.strip_prefix("arg")
                    .is_some_and(|n| n.parse::<u32>().is_ok()))
            {
                return text;
            }
            if !guard.trim().is_empty()
                && !(guard.trim().starts_with("if (") && guard.ends_with(") "))
            {
                return text;
            }
            out.push(format!("{guard}return;"));
            continue;
        }
        if i > k
            && !(matches!(s, "return;" | "}" | "rsp = rbp;" | "rbp = load64(rsp);")
                || s.starts_with("rsp += "))
        {
            return text;
        }
        out.push(line.to_string())
    }
    out.join("\n") + "\n"
}

impl Session<'_, '_> {
    /// Render a second view from the same SSA so comparisons share identical control flow.
    pub fn reviewed_listing(
        &self,
        d: &Decompilation,
        bindings: &crate::reconstruction::Bindings,
        inputs: &[crate::reconstruction::Input],
    ) -> Option<String> {
        if bindings.is_empty() || !matches!(d.rendering, Rendering::Ssa | Rendering::PartialSsa) {
            return None;
        }
        let entry = d.graph.function.address;
        let mut active = crate::reconstruction::Bindings::new();
        for (k, b) in bindings {
            if k.0 == entry {
                if !inputs
                    .iter()
                    .any(|i| i.register == k.1 && b.validate(i).is_ok())
                {
                    continue;
                }
            } else if !d
                .graph
                .calls
                .iter()
                .any(|c| c.target == Some(k.0) && !c.inferred)
            {
                continue;
            }
            active.insert(k.clone(), b.clone());
        }
        if active.is_empty() {
            return None;
        }
        crate::reconstruction::forwarded(d, inputs, &mut active);
        let s = d.ssa.as_ref()?;
        let render = |partial, bindings: &crate::reconstruction::Bindings| {
            let text = s.render(
                self,
                &safe(&d.graph.function.name),
                &d.call_inputs,
                &d.graph,
                partial,
                bindings,
            )?;
            let text =
                structure::local_edges::recover(void_wrapper(text, &d.call_inputs, &d.graph));
            Some(outcomes::recover(text, &d.graph, d.abi))
        };
        let partial = [false, true]
            .into_iter()
            .find(|&p| render(p, &Default::default()).as_ref() == Some(&d.pseudocode))?;
        render(partial, &active).filter(|text| text != &d.pseudocode)
    }
}
