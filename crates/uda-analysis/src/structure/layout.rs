//! Plan fallthroughs for residual graphs. Only the edge to the immediately
//! following block is implicit. Switches retain all of their case edges.
use super::{Exit::*, *};

#[derive(Clone)]
pub(super) struct Layout {
    pub order: Vec<u64>,
    pub labels: BTreeSet<u64>,
}
type Guards = BTreeMap<usize, (usize, String)>;
#[derive(Clone)]
pub(super) struct Plan {
    pub layout: Layout,
    pub arms: BTreeMap<u64, u64>,
    pub guards: Guards,
    pub cost: usize,
}
impl Layout {
    pub(super) fn plan(root: u64, regions: &BTreeMap<u64, Region>, pinned: &BTreeSet<u64>) -> Plan {
        let mut orders = vec![Self::trace(root, regions, false)];
        if regions.len() > 2 {
            orders.push(paths(root, regions, false));
            orders.push(Self::trace(root, regions, true));
            orders.push(paths(root, regions, true));
            // Visit single-entry arms before common continuations. In
            // reverse postorder the last visited child comes out first.
            for reverse in [false, true] {
                orders.push(postorder(root, regions, reverse));
            }
            orders.push(
                std::iter::once(root)
                    .chain(regions.keys().copied().filter(|&a| a != root))
                    .collect(),
            );
        }
        // Rank actual emitted transfers, including the cost of moved arms.
        // Ties prefer fewer labels, then the original false-first trace.
        orders.dedup();
        let mut best = orders
            .into_iter()
            .map(|order| {
                let mut layout = Self::from_order(order, regions);
                let arms = layout.inline_arms(root, regions, pinned);
                let moved = arms.values().copied().collect::<BTreeSet<_>>();
                layout.order.retain(|pc| !moved.contains(pc));
                let (guards, cost) = layout.guards(regions, &arms, pinned.clone());
                (
                    (cost, layout.labels.len()),
                    Plan {
                        layout,
                        arms,
                        guards,
                        cost,
                    },
                )
            })
            .min_by_key(|(score, _)| *score)
            .unwrap()
            .1;
        best.refine(regions, pinned);
        best
    }
    fn trace(root: u64, regions: &BTreeMap<u64, Region>, reverse: bool) -> Vec<u64> {
        let mut pending = regions.keys().copied().collect::<BTreeSet<_>>();
        let mut order = Vec::with_capacity(pending.len());
        let mut current = Some(root);
        while let Some(&first) = pending.first() {
            let pc = current.filter(|a| pending.contains(a)).unwrap_or(first);
            pending.remove(&pc);
            order.push(pc);
            // Prefer the false successor to avoid negating a condition.
            current = match regions[&pc].exit {
                Next(n) => Some(n),
                Branch(_, t, f) => Some(
                    if pending.contains(&f) && (!reverse || !pending.contains(&t)) {
                        f
                    } else {
                        t
                    },
                ),
                _ => None,
            };
        }
        order
    }
    fn from_order(order: Vec<u64>, regions: &BTreeMap<u64, Region>) -> Self {
        let mut labels = BTreeSet::new();
        for (i, pc) in order.iter().enumerate() {
            let next = order.get(i + 1);
            match &regions[pc].exit {
                Next(t) if next != Some(t) => {
                    labels.insert(*t);
                }
                Branch(_, t, f) => {
                    if next == Some(t) {
                        labels.insert(*f);
                    } else {
                        labels.insert(*t);
                        if next != Some(f) {
                            labels.insert(*f);
                        }
                    }
                }
                Switch(_, targets) => labels.extend(targets),
                _ => {}
            }
        }
        Self { order, labels }
    }
}

// Iterative DFS keeps very deep control flow off the host stack.
// Finish each disconnected component separately so entry remains first.
fn postorder(root: u64, regions: &BTreeMap<u64, Region>, reverse: bool) -> Vec<u64> {
    let mut incoming = BTreeMap::<u64, usize>::new();
    for r in regions.values() {
        for dst in loops::successors(&r.exit) {
            *incoming.entry(dst).or_default() += 1;
        }
    }
    let mut order = Vec::with_capacity(regions.len());
    let mut seen = BTreeSet::new();
    for start in std::iter::once(root).chain(regions.keys().copied()) {
        if seen.contains(&start) {
            continue;
        }
        let begin = order.len();
        let mut pending = vec![(start, false)];
        while let Some((pc, done)) = pending.pop() {
            if done {
                order.push(pc);
                continue;
            }
            let Some(r) = regions.get(&pc) else { continue };
            if !seen.insert(pc) {
                continue;
            }
            pending.push((pc, true));
            let mut successors = loops::successors(&r.exit);
            if reverse {
                successors.reverse();
            }
            successors.sort_by_key(|t| incoming[t]);
            pending.extend(successors.into_iter().map(|t| (t, false)));
        }
        order[begin..].reverse();
    }
    order
}

// Build disjoint fallthrough paths. Give unconditional transfers first
// choice, then use the remaining incoming slots for branch arms. Only
// a path tail can be linked to a distinct path head, never to the entry.
fn paths(root: u64, regions: &BTreeMap<u64, Region>, reverse: bool) -> Vec<u64> {
    let mut next = BTreeMap::new();
    let mut heads = BTreeMap::new();
    let mut tails = BTreeMap::new();
    for &pc in regions.keys() {
        heads.insert(pc, pc);
        tails.insert(pc, pc);
    }
    let mut link = |from, to| {
        if to == root {
            return false;
        }
        let (Some(&head), Some(&tail)) = (heads.get(&from), tails.get(&to)) else {
            return false;
        };
        if head == to {
            return false;
        }
        next.insert(from, to);
        heads.remove(&from);
        tails.remove(&to);
        heads.insert(tail, head);
        tails.insert(head, tail);
        true
    };
    for (&pc, r) in regions {
        if let Next(t) = r.exit {
            link(pc, t);
        }
    }
    for (&pc, r) in regions {
        if let Branch(_, t, f) = r.exit
            && !link(pc, if reverse { t } else { f })
        {
            link(pc, if reverse { f } else { t });
        }
    }
    let mut order = Vec::with_capacity(regions.len());
    if let Some(tail) = tails.remove(&root) {
        order.extend(std::iter::successors(Some(root), |k| next.get(k).copied()));
        debug_assert_eq!(order.last(), Some(&tail));
    }
    for &start in tails.keys() {
        order.extend(std::iter::successors(Some(start), |k| next.get(k).copied()));
    }
    order
}

impl Layout {
    // A branch often needs a parallel assignment on just one edge of a
    // join. Move that small block into the branch if both transfers are
    // explicit. Never move a fallthrough or a shared/pinned destination.
    pub(super) fn inline_arms(
        &self,
        root: u64,
        regions: &BTreeMap<u64, Region>,
        pinned: &BTreeSet<u64>,
    ) -> BTreeMap<u64, u64> {
        let mut counts = BTreeMap::<u64, usize>::new();
        for r in regions.values() {
            for dst in loops::successors(&r.exit) {
                *counts.entry(dst).or_default() += 1;
            }
        }
        let mut arms = BTreeMap::new();
        for (i, &a) in self.order.iter().enumerate() {
            let r = &regions[&a];
            if let Next(dst) = r.exit
                && self.order.get(i + 1) != Some(&dst)
                && a != root
                && !pinned.contains(&a)
                && counts.get(&a) == Some(&1)
                && self.labels.contains(&a)
                && r.lines.len() <= 6
            {
                arms.insert(a, dst);
            }
        }
        let mut chosen = BTreeMap::new();
        for (&pc, r) in regions {
            if let Branch(_, t, f) = r.exit
                && t != f
                && let Some(arm) = [t, f].into_iter().find(|n| arms.contains_key(n))
            {
                chosen.insert(pc, arm);
            }
        }
        chosen
    }
}

// Recover forward guards after path placement. A range may contain internal
// joins and exits to other paths. No branch may enter it from the outside.
impl Layout {
    pub(super) fn guards(
        &mut self,
        regions: &BTreeMap<u64, Region>,
        arms: &BTreeMap<u64, u64>,
        pinned: BTreeSet<u64>,
    ) -> (Guards, usize) {
        let pos: BTreeMap<_, _> = self
            .order
            .iter()
            .enumerate()
            .map(|(i, &a)| (a, i))
            .collect();
        let mut incoming = BTreeMap::<u64, Vec<usize>>::new();
        let mut jumps = Vec::new();
        for (i, &pc) in self.order.iter().enumerate() {
            let next = self.order.get(i + 1);
            let mut edge = |dst, explicit| {
                incoming.entry(dst).or_default().push(i);
                if explicit {
                    jumps.push((i, dst));
                }
            };
            match &regions[&pc].exit {
                Branch(_, t, f) if let Some(arm) = arms.get(&pc) => {
                    let after = if arm == t { *f } else { *t };
                    let Next(dst) = regions[arm].exit else {
                        unreachable!()
                    };
                    edge(after, next != Some(&after));
                    if dst != after {
                        edge(dst, true);
                    }
                }
                Branch(_, t, f) => {
                    edge(*t, next != Some(t));
                    edge(*f, next != Some(f) || t == f);
                }
                Next(t) => edge(*t, next != Some(t)),
                Switch(_, targets) => {
                    for &dst in targets {
                        edge(dst, true);
                    }
                }
                Done => {}
            }
        }
        let mut guards = BTreeMap::new();
        let mut ends = Vec::new();
        for (i, &pc) in self.order.iter().enumerate() {
            while ends.last() == Some(&i) {
                ends.pop();
            }
            let Branch(c, t, f) = &regions[&pc].exit else {
                continue;
            };
            if arms.contains_key(&pc) || ends.len() >= 4 {
                continue;
            }
            let next = self.order.get(i + 1);
            let skip = if next == Some(t) {
                f
            } else if next == Some(f) {
                t
            } else {
                continue;
            };
            let Some(&end) = pos.get(skip) else { continue };
            if end <= i + 1 || end > i + 17 || ends.last().is_some_and(|&outer| end > outer) {
                continue;
            }
            let mut size = 0;
            if self.order[i + 1..end].iter().any(|a| {
                size += 1
                    + regions[a].lines.len()
                    + arms.get(a).map_or(0, |b| regions[b].lines.len() + 2);
                size > 48
                    || pinned.contains(a)
                    || incoming
                        .get(a)
                        .is_some_and(|src| src.iter().any(|&j| j < i || j >= end))
            }) {
                continue;
            }
            guards.insert(i, (end, if skip == f { c.clone() } else { invert(c) }));
            ends.push(end);
        }
        let cost = jumps.len() - guards.len();
        self.labels = pinned;
        self.labels.extend(
            jumps
                .into_iter()
                .filter_map(|(i, dst)| (!guards.contains_key(&i)).then_some(dst)),
        );
        (guards, cost)
    }
}

// After moving private arms, a jump may be the only entry to a run of
// blocks. Try placing the run after the branch. Recompute every guard and
// label for the candidate, including jumps embedded during prior folds.
impl Plan {
    fn refine(&mut self, regions: &BTreeMap<u64, Region>, pinned: &BTreeSet<u64>) {
        let n = self.layout.order.len();
        if !(4..=160).contains(&n) || self.cost < 2 {
            return;
        }
        let mut budget = 96;
        for _ in 0..3 {
            let before = self.cost;
            let order = self.layout.order.clone();
            let positions = order
                .iter()
                .enumerate()
                .map(|(i, &a)| (a, i))
                .collect::<BTreeMap<_, _>>();
            for (i, &pc) in order.iter().enumerate() {
                if matches!(regions[&pc].exit, Switch(..)) {
                    continue;
                }
                for dst in loops::successors(&regions[&pc].exit) {
                    let Some(&start) = positions.get(&dst) else {
                        continue;
                    };
                    if start == 0 || start == i || start == i + 1 {
                        continue;
                    }
                    let mut end = start + 1;
                    while end < n
                        && end != i
                        && end - start < 16
                        && matches!(regions[&order[end-1]].exit,Next(t) if t==order[end])
                    {
                        end += 1;
                    }
                    let mut candidate = order.clone();
                    if start < i {
                        candidate[start..=i].rotate_left(end - start);
                    } else {
                        candidate[i + 1..end].rotate_right(end - start);
                    }
                    let mut layout = Layout::from_order(candidate, regions);
                    let (guards, cost) = layout.guards(regions, &self.arms, pinned.clone());
                    if (cost, layout.labels.len()) < (self.cost, self.layout.labels.len()) {
                        self.cost = cost;
                        self.layout = layout;
                        self.guards = guards;
                    }
                    budget -= 1;
                    if budget == 0 {
                        return;
                    }
                }
            }
            if self.cost == before {
                break;
            }
        }
    }
}

// Different tree and scope trials often have the exact same layout.
// Planning reads line counts, not statements. Include complete exits
// (including predicate text), since the plan owns its guard expressions.
// One cache per function. Do not retain rendered code or image data.
#[derive(Hash, PartialEq, Eq)]
struct Key {
    root: u64,
    pinned: BTreeSet<u64>,
    blocks: Vec<(u64, usize, Exit)>,
}

#[derive(Default)]
pub(super) struct Cache {
    entries: std::collections::HashMap<Key, Plan>,
    weight: usize,
}

impl Cache {
    pub(super) fn plan(
        &mut self,
        root: u64,
        regions: &BTreeMap<u64, Region>,
        pinned: &BTreeSet<u64>,
    ) -> Plan {
        if !(3..=512).contains(&regions.len()) {
            return Layout::plan(root, regions, pinned);
        }
        let weight = regions.len()
            + pinned.len()
            + regions
                .values()
                .map(|r| match &r.exit {
                    Branch(c, ..) => c.len() / 32,
                    Switch(c, targets) => c.len() / 32 + targets.len(),
                    _ => 0,
                })
                .sum::<usize>();
        if weight > 2048 {
            return Layout::plan(root, regions, pinned);
        }
        let key = Key {
            root,
            pinned: pinned.clone(),
            blocks: regions
                .iter()
                .map(|(&pc, r)| (pc, r.lines.len(), r.exit.clone()))
                .collect(),
        };
        if let Some(plan) = self.entries.get(&key) {
            return plan.clone();
        }
        let plan = Layout::plan(root, regions, pinned);
        if self.weight + weight > 8192 {
            self.entries.clear();
            self.weight = 0;
        }
        self.weight += weight;
        self.entries.insert(key, plan.clone());
        plan
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    #[test]
    fn shared_plans_respect_predicates_entries_and_statement_counts() {
        let mut cache = Cache::default();
        let mut regions = BTreeMap::from([
            (
                1,
                Region {
                    lines: vec![],
                    exit: Branch("first".into(), 2, 3),
                },
            ),
            (
                2,
                Region {
                    lines: vec!["lhs = 1;".into()],
                    exit: Next(3),
                },
            ),
            (
                3,
                Region {
                    lines: vec!["return;".into()],
                    exit: Done,
                },
            ),
        ]);
        let mut pins = BTreeSet::new();
        cache.plan(1, &regions, &pins);
        regions.get_mut(&2).unwrap().lines[0] = "lhs = 2;".into();
        cache.plan(1, &regions, &pins);
        assert_eq!(cache.entries.len(), 1);
        regions.get_mut(&1).unwrap().exit = Branch("second".into(), 2, 3);
        cache.plan(1, &regions, &pins);
        regions.get_mut(&2).unwrap().lines.push("more();".into());
        cache.plan(1, &regions, &pins);
        pins.insert(2);
        let plan = cache.plan(1, &regions, &pins);
        assert!(plan.layout.labels.contains(&2));
        cache.plan(2, &regions, &pins);
        assert_eq!(cache.entries.len(), 5);
    }
}
