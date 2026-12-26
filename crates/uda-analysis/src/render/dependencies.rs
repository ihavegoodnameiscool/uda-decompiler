//! Re-evaluate open register dependencies per instruction, before merging
//! calls to the same destination. Keep the unconditional signature intact.
use super::*;

pub(crate) const INFERRED: &str = "forwarded argument count inferred from independent callers";
pub(crate) const TABLE: &str = "forwarded registers bounded by caller callback table";
pub(crate) const METHOD: &str = "forwarded registers inferred from repeated receiver calls";
#[derive(Default)]
pub(super) struct Bounds {
    guarded: BTreeSet<u64>,
    inferred: BTreeSet<u64>,
    contextual: BTreeMap<u64, &'static str>,
    callback: BTreeSet<u64>,
    wide: BTreeSet<u64>,
    empty: BTreeSet<u64>,
    pub(super) settled: BTreeSet<u64>,
    pub closed_entry: bool,
    pub outputs: BTreeMap<u64, i64>,
}
pub(crate) const WIDE: &str = "argument prefix inferred from independent setups and clobbers";
pub(crate) const SPILLED: &str = "inferred from paired slice callbacks";
pub(crate) const CALLBACK: &str = "argument bound inferred from nested receiver and slice";
pub(crate) const REPLAY: &str = "argument prefix inferred from nested callback contracts";
const GUARDED: &str = "constant argument selects a bounded forwarding path";

impl Bounds {
    // Preserve the ordinary evidence and all memory effects. Inferred
    // bounds additionally require no outgoing stack setup and no
    // reaching write to any register in the open suffix.
    pub(super) fn apply(&self, site: &mut CallInputs) {
        // An empty observed mask normally has no argument vector.
        // Only materialise it when every forwarded bit has been bounded.
        let empty = self.empty.contains(&site.address)
            && site.arguments.is_none()
            && site.forwarding_candidate
            && site.partial_reason == Some("forwarded uncertainty");
        let wide = self.wide.contains(&site.address) && site.forwarding_candidate;
        let proven = self.guarded.contains(&site.address);
        let callback = self.callback.contains(&site.address) && site.dispatch_candidate;
        if ((proven || site.forwarding_candidate && self.inferred.contains(&site.address))
            && site.partial_reason == Some("forwarded uncertainty")
            || wide
                && matches!(
                    site.partial_reason,
                    Some("incomplete callee reads" | "forwarded uncertainty")
                )
            || callback && site.partial_reason == Some("incomplete callee reads"))
            && site.site_evidence.is_none()
            && site.prototype.is_none()
            && site.possible.is_empty()
            && site.fixed_stack_slots == 0
            && site.stack_arguments.is_empty()
            && (empty
                || site.arguments.as_ref().is_some_and(|args| {
                    !args.is_empty()
                        && args.iter().all(|a| {
                            !a.sources.is_empty()
                                && a.sources.iter().all(|s| {
                                    matches!(
                                        s,
                                        Source::Entry | Source::Write(_) | Source::CallResult(_)
                                    )
                                })
                        })
                }))
        {
            if empty {
                site.arguments = Some(Vec::new());
            }
            site.partial = false;
            site.partial_reason = None;
            site.site_evidence = Some(if let Some(&reason) = self.contextual.get(&site.address) {
                reason
            } else if wide {
                WIDE
            } else if proven {
                GUARDED
            } else if callback {
                CALLBACK
            } else {
                INFERRED
            });
        }
    }
}

fn immediate(block: &Block, pc: u64, reg: &str) -> Option<u64> {
    let pos = block
        .instructions
        .binary_search_by_key(&pc, |i| i.address)
        .ok()?;
    if block.instructions[pos].indirect.is_some() {
        return None;
    }
    for i in block.instructions[..pos].iter().rev().take(16) {
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        for e in i.effects.iter().rev() {
            match e {
                Effect::Set(dst, w, v) if dst == reg => {
                    let Expr::Imm(n) = v else {
                        return None;
                    };
                    return match w {
                        32 => Some(*n as u32 as u64),
                        64 => Some(*n as u64),
                        _ => None,
                    };
                }
                Effect::Ordered(..) | Effect::Opaque => return None,
                _ => {}
            }
        }
    }
    None
}

fn selected(owner: &Graph, pc: u64, child: &Graph) -> Option<u64> {
    let entry = child.blocks.first()?;
    let (branch, body) = entry.instructions.split_last()?;
    let Flow::If(Expr::Binary(op, l, r), dest) = &branch.flow else {
        return None;
    };
    let Expr::Reg(reg, width) = &**l else {
        return None;
    };
    if !matches!(**r, Expr::Imm(0))
        || !matches!(*op, "==" | "!=")
        || !Abi::Arm64.args().contains(&reg.as_str())
        || !branch.effects.is_empty()
        || body.iter().any(|i| {
            !matches!(i.flow, Flow::Next)
                || i.effects.iter().any(|e| match e {
                    Effect::Set(dst, ..) => dst == reg,
                    Effect::Ordered(..) | Effect::Opaque => true,
                    _ => false,
                })
        })
    {
        return None;
    }
    let b = &owner.blocks[owner
        .blocks
        .partition_point(|b| b.address <= pc)
        .checked_sub(1)?];
    let value = immediate(b, pc, reg)?;
    let zero = match width {
        32 => value as u32 == 0,
        64 => value == 0,
        _ => return None,
    };
    let to = if zero == (*op == "==") {
        *dest
    } else {
        branch.next
    };
    entry.successors.contains(&to).then_some(to)
}

// Each bit travels only on edges where that entry register can reach
// the destination. A cycle cannot supply its own reason for uncertainty.
pub(super) fn bounded_sites(
    session: &Session,
    root: &Graph,
    nearby: &[Graph],
    summaries: &BTreeMap<u64, Reads>,
    unknown: &Signatures,
    known: &Signatures,
    results: &results::Results,
) -> Bounds {
    let mut sites = Bounds::default();
    if !root
        .calls
        .iter()
        .any(|s| s.target.is_some_and(|t| unknown.contains_key(&t)))
    {
        return sites;
    }
    let graphs: BTreeMap<_, _> = std::iter::once(root)
        .chain(nearby)
        .map(|g| (g.function.address, g))
        .collect();
    let consensus = session.forwarding_bounds(root.function.address, unknown, known);
    let mut inferred = BTreeSet::new();
    let mut paths = BTreeMap::new();
    let mut masks = BTreeMap::new();
    let mut fuel = 16384usize;
    // Replay a complete, single callback wrapper before propagating its
    // open suffix. The callback setup overwrites every inferred input.
    let mut bounded = BTreeSet::new();
    for (&t, &child) in &graphs {
        if t == root.function.address
            || !unknown.contains_key(&t)
            || child.count() > 128
            || child.count() > fuel
            || child.calls.len() != 1
            || child.calls[0].target.is_some()
            || child
                .warnings
                .iter()
                .any(|w| !w.starts_with("unresolved indirect call"))
            || !summaries
                .get(&t)
                .is_some_and(|r| r.unsupported == 0 && r.uncertain != 0 && r.forwards.is_empty())
        {
            continue;
        }
        fuel -= child.count();
        let mut calls = arguments::recover(
            child,
            Abi::Arm64,
            known,
            unknown,
            results,
            &Signatures::new(),
            Some(nearby),
        );
        session.resolve_arguments(child, &mut calls, None);
        let [site] = calls.as_mut_slice() else {
            continue;
        };
        if !site.clean_callback || !session.paired_slice(child, site) {
            continue;
        }
        let Some(index) = session.candidates.complete(session, t) else {
            continue;
        };
        site.candidates = index.at(session, child, site);
        if !site.candidates.contains(&root.function.address)
            && session.callback_contract(child, site, &mut fuel).is_some()
        {
            if let Some(limit) =
                ssa::local_region::output::checked_result(child, Some(site.address))
            {
                sites.outputs.insert(t, limit);
            }
            bounded.insert(t);
        }
    }
    for (&owner, &g) in &graphs {
        if owner != root.function.address && !unknown.contains_key(&owner) {
            continue;
        }
        // Replay individual calls. A callee may be shared by multiple
        // forwarding paths, each with its own reaching registers.
        if g.count() <= 1024
            && g.count() <= fuel
            && summaries
                .get(&owner)
                .is_some_and(|r| r.forwards.keys().any(|t| unknown.contains_key(t)))
        {
            fuel -= g.count();
            for mut site in arguments::recover(
                g,
                Abi::Arm64,
                known,
                unknown,
                results,
                &Signatures::new(),
                Some(nearby),
            ) {
                let Some(t) = site.target else {
                    continue;
                };
                let (Some(&child), Some(&missing), Some(facts)) =
                    (graphs.get(&t), unknown.get(&t), summaries.get(&t))
                else {
                    continue;
                };
                if t == root.function.address
                    || t == owner
                    || !site.partial
                    // A local write kills the incoming value before the
                    // adapter reads it. Replay only complete local setups.
                    || site.possible.iter().any(|a|a.sources.is_empty() || !a.sources.iter().all(|s|matches!(s,Source::Write(_))))
                    || facts.unsupported != 0
                    || !child.warnings.iter().all(|w| {
                        w.starts_with("unresolved indirect") || w.starts_with("control stops at ")
                    })
                {
                    continue;
                }
                if owner != root.function.address
                    && missing == 0xf6
                    && session.adapter_prefix(child, root.function.address) == Some(3)
                    && site.possible.iter().map(|a| a.register).eq(["x1", "x2"])
                    && site.dispatch_candidate
                    && site
                        .arguments
                        .as_ref()
                        .is_some_and(|a| a.len() == 1 && a[0].register == "x0")
                {
                    inferred.insert((owner, site.address));
                }
                let n = site.arguments.as_ref().map_or(0, Vec::len);
                if site.forwarding_candidate
                    && site.possible.is_empty()
                    && missing == (0xff << n) & 0xff
                    && known.get(&t) == Some(&((1 << n) - 1))
                    && session.wide_prefix(owner, root.function.address, t, n)
                {
                    inferred.insert((owner, site.address));
                    if owner == root.function.address {
                        sites.wide.insert(site.address);
                    }
                    continue;
                }
                if owner == root.function.address {
                    continue;
                }
                site.partial_reason = Some(if facts.uncertain == 0 {
                    "forwarded uncertainty"
                } else {
                    "incomplete callee reads"
                });
                site.check_clobbers(missing);
                if site.partial && facts.uncertain != 0 {
                    session.infer_dispatch(owner, root.function.address, child, &mut site, missing);
                }
                if !site.partial {
                    inferred.insert((owner, site.address));
                }
            }
        }
        for s in &g.calls {
            if s.inferred {
                continue;
            }
            let Some(t) = s.target else {
                continue;
            };
            let Some(&missing) = unknown.get(&t) else {
                continue;
            };
            let Some(&child) = graphs.get(&t) else {
                continue;
            };
            if missing == 0xf0
                && known.get(&t) == Some(&15)
                && session.shared_fields(g, s.address, t)
            {
                inferred.insert((owner, s.address));
                if owner == root.function.address {
                    sites.settled.insert(s.address);
                    sites.inferred.insert(s.address);
                }
            }
            if bounded.contains(&t) {
                inferred.insert((owner, s.address));
                if owner == root.function.address {
                    sites.callback.insert(s.address);
                }
            }
            // A register bound can break a forwarding dependency
            // without identifying the callback or removing stack writes.
            // For returning non-shuffles also require width agreement.
            if owner != t
                && let Some((voters, widths)) = consensus.get(&t)
                && voters.iter().filter(|&&v| v != owner).count() >= 4
                && let Some(idx) = g
                    .blocks
                    .partition_point(|b| b.address <= s.address)
                    .checked_sub(1)
                && let Some(i) = g.blocks[idx]
                    .instructions
                    .binary_search_by_key(&s.address, |i| i.address)
                    .ok()
                    .map(|k| &g.blocks[idx].instructions[k])
                && i.indirect.is_none()
                && (i.no_return || *widths || callers::is_shuffle(child))
                && child.warnings.iter().all(|w| {
                    w.starts_with("unresolved indirect") || w.starts_with("control stops at ")
                })
            {
                inferred.insert((owner, s.address));
                if owner == root.function.address && i.no_return {
                    sites.inferred.insert(s.address);
                }
            }
            if missing == 0 || child.blocks.len() < 2 || child.blocks[0].instructions.len() > 32 {
                continue;
            }
            let Some(to) = selected(g, s.address, child) else {
                continue;
            };
            if child.blocks.iter().any(|b| b.successors.contains(&t)) {
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(slot) = paths.entry((t, to)) {
                let Some(left) = fuel.checked_sub(child.count()) else {
                    continue;
                };
                fuel = left;
                let r = walk(child, Abi::Arm64, false, Some(to), None, |_, _, _| {});
                let mut open = r.uncertain;
                for (dst, live) in r.forwards {
                    open |= live
                        & unknown
                            .get(&dst)
                            .copied()
                            .unwrap_or(if known.contains_key(&dst) { 0 } else { 0xff });
                }
                slot.insert(open);
            }
            let open = paths[&(t, to)] & missing;
            if open != missing {
                masks.insert((owner, s.address), open);
                if owner == root.function.address && open == 0 {
                    sites.guarded.insert(s.address);
                }
            }
        }
    }
    if !masks.is_empty() {
        let remaining = propagate(&graphs, summaries, unknown, known, &masks, &BTreeMap::new());
        sites.closed_entry = unknown.get(&root.function.address).is_some_and(|m| *m != 0)
            && remaining.get(&root.function.address) == Some(&0);
        for s in &root.calls {
            if s.target.is_some_and(|t| {
                unknown.get(&t).is_some_and(|&m| m != 0) && remaining.get(&t) == Some(&0)
            }) {
                sites.guarded.insert(s.address);
            }
        }
    }
    let mut method_bounds = BTreeMap::new();
    for (&t, &g) in &graphs {
        if t == root.function.address
            || !unknown.contains_key(&t)
            || !summaries
                .get(&t)
                .is_some_and(|r| r.uncertain != 0 && r.unsupported == 0)
            || g.count() > fuel.min(512)
        {
            continue;
        }
        fuel -= g.count();
        let mut methods: Signatures = arguments::repeated_methods(g, results)
            .into_iter()
            .map(|pc| (pc, 3))
            .collect();
        if methods.len() >= 2 {
            arguments::paired_tail(g, results, &mut methods);
        }
        if g.calls.iter().any(|c| c.target.is_none()) {
            let mut calls = arguments::recover(
                g,
                Abi::Arm64,
                known,
                unknown,
                results,
                &Signatures::new(),
                Some(nearby),
            );
            session.resolve_arguments(g, &mut calls, None);
            session.replay_callbacks(g, &mut calls, &mut fuel, &mut methods);
        }
        if let Some(n @ 2) = session.adapter_prefix(g, root.function.address) {
            for b in &g.blocks {
                if let Some(i) = b.instructions.last()
                    && matches!(i.flow, Flow::Indirect)
                {
                    methods.insert(i.address, (1 << n) - 1);
                }
            }
        }
        if !methods.is_empty() {
            let r = walk(g, Abi::Arm64, false, None, Some(&methods), |_, _, _| {});
            method_bounds.insert(t, r.uncertain);
        }
    }
    if !inferred.is_empty()
        || !method_bounds.is_empty()
        || graphs
            .values()
            .any(|g| g.calls.len() == 1 && g.calls[0].tail && g.count() <= 8)
    {
        for &(owner, pc) in &inferred {
            masks.insert((owner, pc), 0);
        }
        let prior = (!method_bounds.is_empty())
            .then(|| propagate(&graphs, summaries, unknown, known, &masks, &BTreeMap::new()));
        let remaining = propagate(&graphs, summaries, unknown, known, &masks, &method_bounds);
        let mut proof = ContextProof {
            session,
            known,
            remaining: &remaining,
            fuel: 4096,
        };
        if let [tail] = root.calls.as_slice()
            && tail.tail
            && !tail.inferred
            && root.count() <= 8
            && let Some(t) = tail.target
            && let Some(&mask) = remaining.get(&t)
            && mask != 0
            && mask & 3 == 0
            && proof
                .incoming_tables(root, nearby, t, tail.address, mask)
                .is_some()
        {
            sites.contextual.insert(tail.address, TABLE);
            sites.wide.insert(tail.address);
        }
        let mut changed = false;
        for (&owner, &g) in &graphs {
            if proof.fuel == 0 {
                break;
            }
            if !remaining.contains_key(&owner)
                || g.count() > 256
                || !g.calls.iter().any(|s| {
                    s.target.is_some_and(|t| {
                        remaining.get(&t).is_some_and(|m| *m != 0)
                            && graphs
                                .get(&t)
                                .is_some_and(|c| matches!(c.calls.as_slice(),[call] if call.tail))
                    })
                })
            {
                continue;
            }
            let mut seeds = session.dispatch_args(g, &objects::Context::default());
            for s in &g.calls {
                if let Some(t) = s.target
                    && !s.inferred
                    && t != root.function.address
                    && let Some(&mask) = remaining.get(&t)
                    && mask != 0
                    && mask & 3 == 0
                    && let Some(ctx) = seeds.remove(&s.address)
                    && !ctx.addresses.is_empty()
                    && proof.check(t, &ctx, mask, 6) == Some(true)
                {
                    masks.insert((owner, s.address), 0);
                    changed = true;
                    if owner == root.function.address {
                        sites.contextual.insert(s.address, TABLE);
                        sites.inferred.insert(s.address);
                    }
                }
            }
        }
        let refined =
            changed.then(|| propagate(&graphs, summaries, unknown, known, &masks, &method_bounds));
        let final_bounds = refined.as_ref().unwrap_or(&remaining);
        for s in &root.calls {
            if s.target.is_some_and(|t| {
                unknown.get(&t).is_some_and(|&m| m != 0) && final_bounds.get(&t) == Some(&0)
            }) {
                if let Some(t) = s.target {
                    if remaining.get(&t) != Some(&0) {
                        sites.contextual.insert(s.address, TABLE);
                    } else if prior.as_ref().is_some_and(|p| p.get(&t) != Some(&0)) {
                        sites.contextual.insert(
                            s.address,
                            if summaries[&t].uncertain != 0 {
                                REPLAY
                            } else {
                                METHOD
                            },
                        );
                        if summaries[&t].uncertain != 0 {
                            sites.callback.insert(s.address);
                        }
                    }
                }
                sites.inferred.insert(s.address);
                sites.settled.insert(s.address);
                if s.target.is_some_and(|t| {
                    known.get(&t) == Some(&0)
                        && t != root.function.address
                        && summaries
                            .get(&t)
                            .is_some_and(|r| r.unsupported == 0 && r.uncertain == 0)
                }) {
                    sites.empty.insert(s.address);
                }
            }
        }
    }
    sites
}

fn propagate(
    graphs: &BTreeMap<u64, &Graph>,
    summaries: &BTreeMap<u64, Reads>,
    unknown: &Signatures,
    known: &Signatures,
    masks: &BTreeMap<(u64, u64), u16>,
    method_bounds: &Signatures,
) -> Signatures {
    let mut parents = BTreeMap::<u64, Vec<(u64, u16)>>::new();
    let mut residual = unknown.clone();
    for (&owner, &missing) in unknown {
        let Some(r) = summaries.get(&owner) else {
            continue;
        };
        let Some(&g) = graphs.get(&owner) else {
            continue;
        };
        let mut edges = BTreeMap::<u64, u16>::new();
        // Most owners have no changed edges. Their existing union is
        // exact. Replay only those with a context-specific edge.
        if masks.range((owner, 0)..=(owner, u64::MAX)).next().is_some() {
            reads_with_sites(g, Abi::Arm64, false, |pc, t, live| {
                *edges.entry(t).or_default() |=
                    live & masks.get(&(owner, pc)).copied().unwrap_or(0xff);
            });
        }
        let mut seed =
            (method_bounds.get(&owner).copied().unwrap_or(r.uncertain) | r.unsupported) & missing;
        for (&t, &live) in &r.forwards {
            if !known.contains_key(&t) {
                seed |= live & missing;
                continue;
            }
            let pass = edges.get(&t).copied().unwrap_or(live) & live & missing;
            if pass != 0 {
                parents.entry(t).or_default().push((owner, pass));
            }
        }
        residual.insert(owner, seed);
    }
    let mut work: BTreeSet<_> = residual.keys().copied().collect();
    while let Some(t) = work.pop_first() {
        let open = residual[&t];
        for &(owner, pass) in parents.get(&t).into_iter().flatten() {
            let dst = residual.get_mut(&owner).unwrap();
            if open & pass & !*dst != 0 {
                *dst |= open & pass;
                work.insert(owner);
            }
        }
    }
    residual
}

// A breadth-first decode can encounter a shared child before its other
// parents. Visit it once before building their transitive stack summaries.
// A back edge never supplies its own register-only proof.
pub(super) fn children_first(graphs: &mut Vec<&Graph>) {
    let index: BTreeMap<_, _> = graphs.iter().map(|&g| (g.function.address, g)).collect();
    let mut seen = BTreeSet::new();
    let mut ordered = Vec::new();
    for &root in graphs.iter() {
        let mut pending = vec![(root, false)];
        while let Some((g, done)) = pending.pop() {
            if done {
                ordered.push(g);
                continue;
            }
            if !seen.insert(g.function.address) {
                continue;
            }
            pending.push((g, true));
            pending.extend(
                g.calls
                    .iter()
                    .filter_map(|c| Some((*index.get(&c.target?)?, false))),
            );
        }
    }
    *graphs = ordered;
}

// Re-evaluate just the registers still uncertain after ordinary forwarding.
// A resolved callback can depend on a table supplied several calls above it.
// Never install this evidence on the shared target.
struct ContextProof<'a, 's, 'i> {
    session: &'a Session<'s, 'i>,
    known: &'a Signatures,
    remaining: &'a Signatures,
    fuel: usize,
}
impl ContextProof<'_, '_, '_> {
    fn check(&mut self, target: u64, ctx: &objects::Context, mask: u16, depth: u8) -> Option<bool> {
        if self.known.get(&target).is_some_and(|n| n & mask != 0) {
            return None;
        }
        if self.known.contains_key(&target)
            && self.remaining.get(&target).copied().unwrap_or(0) & mask == 0
        {
            return Some(false);
        }
        if depth == 0 || self.fuel == 0 || self.session.is_import(target) {
            return None;
        }
        let mut g = self.session.graph_limit(target, self.fuel.min(1024)).ok()?;
        self.fuel = self.fuel.checked_sub(g.count().max(1))?;
        let unresolved = g.calls.iter().filter(|c| c.target.is_none()).count();
        self.session.specialize(&mut g, ctx);
        if g.warnings
            .iter()
            .any(|w| !w.starts_with("control stops at ") && !w.starts_with("unresolved indirect"))
        {
            return None;
        }
        let mut resolved = unresolved > g.calls.iter().filter(|c| c.target.is_none()).count();
        let mut edges = BTreeMap::new();
        let facts = reads_with_sites(&g, Abi::Arm64, false, |pc, t, live| {
            if live & mask != 0 {
                *edges.entry((pc, t)).or_insert(0u16) |= live & mask;
            }
        });
        if (facts.observed | facts.uncertain | facts.unsupported) & mask != 0 || edges.len() > 8 {
            return None;
        }
        if !edges.is_empty() {
            let mut seeds = self.session.dispatch_args(&g, ctx);
            for ((pc, t), live) in edges {
                resolved |=
                    self.check(t, &seeds.remove(&pc).unwrap_or_default(), live, depth - 1)?;
            }
        }
        Some(resolved)
    }
}

// Replay local evidence only to cap the set of surviving entry registers.
// Never feed a guessed target or a stack effect into the signature solver.
impl Session<'_, '_> {
    fn replay_callbacks(
        &self,
        g: &Graph,
        calls: &mut [CallInputs],
        fuel: &mut usize,
        masks: &mut Signatures,
    ) {
        let Some(idx) = self.candidates.complete(self, g.function.address) else {
            return;
        };
        for c in calls.iter_mut().filter(|c| c.target.is_none() && c.partial) {
            c.partial_reason = Some("indirect target");
            c.candidates = idx.at(self, g, c);
            if c.candidates.is_empty()
                && let Some(reason) = self.callback_contract(g, c, fuel)
            {
                c.accept_callback(reason);
            }
        }
        if calls.iter().any(|c| c.target.is_none() && c.partial) {
            self.method_contracts(g, calls, fuel);
            callbacks::contexts(g, calls);
            self.sequences(g, calls);
        }
        if calls.len() == 2
            && calls.iter().all(|s| {
                s.partial_reason == Some("indirect target")
                    && s.candidates.is_empty()
                    && s.possible.iter().map(|a| a.register).eq(["x0", "x1", "x2"])
            })
            && self.spilled_slices(g).is_some()
        {
            for s in calls.iter() {
                masks.insert(s.address, 7);
            }
        }
        for c in calls {
            if c.target.is_some()
                || c.partial
                || c.site_evidence.is_none()
                || !c.candidates.is_empty()
            {
                continue;
            }
            if let Some(args) = &c.arguments {
                let mask = args.iter().fold(0, |m, a| m | arg(Abi::Arm64, a.register));
                if mask != 0 && mask == (1 << args.len()) - 1 {
                    masks.insert(c.address, mask);
                }
            }
        }
    }
}

// A small tail adapter can receive its table from a concrete caller.
// Replay each observed context separately. An unresolved owner vetoes
// the inference even if the other callers have identical tables.
impl ContextProof<'_, '_, '_> {
    fn incoming_tables(
        &mut self,
        root: &Graph,
        nearby: &[Graph],
        target: u64,
        pc: u64,
        mask: u16,
    ) -> Option<()> {
        let entry = root.function.address;
        // One concrete caller cannot close a generic forwarding wrapper.
        // Require separate corroboration at the destination through another
        // owner with a fully written prefix and a clobbered suffix.
        let mut independent = false;
        let prefix = 0xff_u16.checked_sub(mask)?;
        if prefix < 3 || !(prefix + 1).is_power_of_two() {
            return None;
        }
        for owner in self.session.observed_owners(target)? {
            if owner == entry {
                continue;
            }
            if owner == target {
                return None;
            }
            let parent = self.session.graph_limit(owner, 1024).ok()?;
            self.fuel = self.fuel.checked_sub(parent.count())?;
            let calls = arguments::recover(
                &parent,
                Abi::Arm64,
                &BTreeMap::from([(target, prefix)]),
                &BTreeMap::from([(target, mask)]),
                &Default::default(),
                &Default::default(),
                Some(nearby),
            );
            for call in calls.iter().filter(|s| s.target == Some(target)) {
                if call.excluded.len() != mask.count_ones() as usize
                    || !call.stack_arguments.is_empty()
                    || !call.possible.is_empty()
                    || !call.arguments.as_ref().is_some_and(|a| {
                        a.len() == prefix.count_ones() as usize
                            && a.iter()
                                .all(|v| matches!(v.sources.as_slice(), [Source::Write(_)]))
                    })
                {
                    return None;
                }
                independent = true;
            }
        }
        if !independent {
            return None;
        }
        let owners = self.session.observed_owners(entry)?;
        for owner in owners {
            if owner == entry || owner == target {
                return None;
            }
            let parent = self.session.graph_limit(owner, 512).ok()?;
            self.fuel = self.fuel.checked_sub(parent.count())?;
            let mut contexts = self
                .session
                .dispatch_args(&parent, &objects::Context::default());
            let mut found = false;
            for site in parent.calls.iter().filter(|s| s.target == Some(entry)) {
                let ctx = contexts.remove(&site.address)?;
                if site.inferred || ctx.addresses.is_empty() {
                    return None;
                }
                let seed = self.session.dispatch_args(root, &ctx).remove(&pc)?;
                if seed.addresses.is_empty() || !self.check(target, &seed, mask, 6)? {
                    return None;
                }
                found = true;
            }
            if !found {
                return None;
            }
        }
        Some(())
    }
}
