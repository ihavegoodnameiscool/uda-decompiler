//! Dominance on the residual CFG. The entry and embedded labels are roots.
//! A reverse walk from all exits computes post-dominance. Nodes with no
//! path to an exit cannot establish a shared continuation.
use super::{Exit::*, *};

pub(crate) struct Sets {
    bits: Vec<Vec<u64>>,
}
impl Sets {
    pub(crate) fn contains(&self, node: usize, candidate: usize) -> bool {
        self.bits[node][candidate / 64] & (1 << (candidate % 64)) != 0
    }
    pub(crate) fn solve(pred: &[Vec<usize>], roots: &BTreeSet<usize>) -> Option<Self> {
        let n = pred.len();
        let words = n.div_ceil(64);
        let mut sets = Self {
            bits: vec![vec![u64::MAX; words]; n],
        };
        for &i in roots {
            sets.bits[i].fill(0);
            sets.bits[i][i / 64] = 1 << (i % 64);
        }
        let mut row = vec![0; words];
        for _ in 0..64 {
            let mut changed = false;
            for (i, edges) in pred.iter().enumerate() {
                if roots.contains(&i) {
                    continue;
                }
                row.fill(u64::MAX);
                for &p in edges {
                    for (w, r) in row.iter_mut().zip(&sets.bits[p]) {
                        *w &= *r;
                    }
                }
                row[i / 64] |= 1 << (i % 64);
                if row != sets.bits[i] {
                    changed = true;
                    sets.bits[i].copy_from_slice(&row);
                }
            }
            if !changed {
                return Some(sets);
            }
        }
        None
    }
}

// Only duplicate a short register/literal test. Calls, memory, assignments
// and source annotations must retain their unique instruction identity.
pub(super) fn plain(test: &str) -> bool {
    test.len() <= 64
        && !test.contains("->")
        && !test.contains(" = ")
        && test
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_ ()<>=!&|^".contains(&b))
        && !test.contains(" (")
        && !test
            .as_bytes()
            .windows(2)
            .any(|w| w[1] == b'(' && (w[0].is_ascii_alphanumeric() || w[0] == b'_'))
}

// Splitting one incoming edge of a shared predicate lets the first test
// short circuit. The original remains reachable from its other predecessors.
pub(super) fn split(root: u64, regions: &mut BTreeMap<u64, Region>) -> bool {
    let mut incoming = BTreeMap::new();
    for r in regions.values() {
        for t in loops::successors(&r.exit) {
            *incoming.entry(t).or_insert(0usize) += 1;
        }
    }
    let mut changed = false;
    let mut fuel = 24;
    for pc in regions.keys().copied().collect::<Vec<_>>() {
        let Branch(c, y, n) = &regions[&pc].exit else {
            continue;
        };
        if let Some((test, exit)) = short_circuit(c, *y, *n, regions, |a| {
            *a != pc
                && *a != root
                && incoming.get(a) == Some(&2)
                && matches!(regions.get(a).map(|r|&r.exit),Some(Branch(c,..)) if plain(c))
        }) {
            regions.get_mut(&pc).unwrap().exit = exit;
            *incoming.get_mut(&test).unwrap() -= 1;
            changed = true;
            fuel -= 1;
            if fuel == 0 {
                break;
            }
        }
    }
    changed
}

// Find a single-entry, single-exit subgraph. Temporarily replace transfers
// to the join by a local break. Accept only if the body reduces completely,
// so no edge can bypass the scope or acquire a different loop target.
pub(super) fn collapse(
    root: u64,
    regions: &mut BTreeMap<u64, Region>,
    pins: &BTreeSet<u64>,
) -> Option<()> {
    let n = regions.len();
    if !(4..=512).contains(&n) {
        return None;
    }
    let pcs = regions.keys().copied().collect::<Vec<_>>();
    let mut prev = vec![vec![]; n];
    let mut next = vec![vec![]; n];
    let mut entries = BTreeSet::new();
    let mut exits = BTreeSet::new();
    for (i, &pc) in pcs.iter().enumerate() {
        if pc == root || pins.contains(&pc) {
            entries.insert(i);
        }
        for t in loops::successors(&regions[&pc].exit) {
            if let Ok(j) = pcs.binary_search(&t) {
                next[i].push(j);
                prev[j].push(i);
            } else {
                exits.insert(i);
            }
        }
        if next[i].is_empty() {
            exits.insert(i);
        }
    }
    // Seed disconnected components conservatively, including infinite cycles.
    for (roots, edges) in [(&mut entries, &next), (&mut exits, &prev)] {
        let mut reached = roots.clone();
        let mut work = roots.iter().copied().collect::<Vec<_>>();
        while let Some(i) = work.pop() {
            for &j in &edges[i] {
                if reached.insert(j) {
                    work.push(j);
                }
            }
        }
        roots.extend((0..n).filter(|i| !reached.contains(i)));
    }
    let dom = Sets::solve(&prev, &entries)?;
    let post = Sets::solve(&next, &exits)?;
    let mut used = BTreeSet::new();
    let mut budget = 4096usize;
    for h in 0..n {
        if next[h].len() != 2 || used.contains(&h) {
            continue;
        }
        let join = (0..n)
            .filter(|&j| j != h && prev[j].len() >= 3 && post.contains(h, j))
            .max_by_key(|&j| post.bits[j].iter().map(|x| x.count_ones()).sum::<u32>());
        let Some(j) = join else { continue };
        if used.contains(&j) {
            continue;
        }
        let mut nodes = BTreeSet::new();
        let mut todo = vec![h];
        let mut size = 0;
        let mut hits = 0;
        let mut ok = true;
        while let Some(i) = todo.pop() {
            if i == j {
                hits += 1;
                continue;
            }
            if !nodes.insert(i) {
                continue;
            }
            if budget == 0 || used.contains(&i) || !dom.contains(i, h) || !post.contains(i, j) {
                ok = false;
                break;
            }
            budget -= 1;
            let r = &regions[&pcs[i]];
            size += r.lines.len() + 1;
            if size > 60
                || !matches!(r.exit, Next(_) | Branch(..))
                || r.lines
                    .iter()
                    .any(|l| l.contains("break;") || l.contains("continue;"))
                || loops::successors(&r.exit).len() != next[i].len()
            {
                ok = false;
                break;
            }
            todo.extend(&next[i]);
        }
        if !ok
            || hits < 3
            || nodes.iter().any(|&i| {
                i != h && (entries.contains(&i) || prev[i].iter().any(|p| !nodes.contains(p)))
            })
        {
            continue;
        }
        let mut inner = BTreeMap::new();
        for &i in &nodes {
            let mut r = regions[&pcs[i]].clone();
            if let Branch(c, y, no) = &r.exit
                && (*y == pcs[j] || *no == pcs[j])
            {
                let (test, after) = if *y == pcs[j] {
                    (c.clone(), *no)
                } else {
                    (invert(c), *y)
                };
                r.lines.push(format!("if {} break;", guard(&test)));
                r.exit = Next(after);
            }
            if matches!(r.exit,Next(to) if to==pcs[j]) {
                r.lines.push("break;".into());
                r.exit = Done;
            }
            inner.insert(pcs[i], r);
        }
        // No internal cycle may capture a break introduced above.
        let mut ready = nodes
            .iter()
            .copied()
            .filter(|&i| prev[i].iter().all(|p| !nodes.contains(p)))
            .collect::<Vec<_>>();
        let mut left = nodes.clone();
        while let Some(i) = ready.pop() {
            if left.remove(&i) {
                for &k in &next[i] {
                    if left.contains(&k) && prev[k].iter().all(|p| !left.contains(p)) {
                        ready.push(k);
                    }
                }
            }
        }
        if !left.is_empty() {
            continue;
        }
        reduce(pcs[h], &mut inner, false);
        if inner.len() != 1 {
            continue;
        }
        let Some(Region {
            lines: mut body,
            exit: Done,
        }) = inner.remove(&pcs[h])
        else {
            continue;
        };
        if body.last().is_some_and(|l| l == "break;") {
            body.pop();
        }
        let mut lines = vec!["do {".into()];
        nest(&mut lines, body);
        lines.push("} while (false);".into());
        for &i in &nodes {
            regions.remove(&pcs[i]);
        }
        regions.insert(
            pcs[h],
            Region {
                lines,
                exit: Next(pcs[j]),
            },
        );
        used.extend(nodes);
    }
    (!used.is_empty()).then_some(())
}

// Redirect empty forwarding blocks before counting switch and loop entries.
// Keep cycles, the function entry and missing destinations intact.
pub(super) fn bypass(root: u64, regions: &mut BTreeMap<u64, Region>) {
    let mut targets = BTreeMap::new();
    for &pc in regions.keys() {
        if pc == root {
            continue;
        }
        let mut at = pc;
        for _ in 0..32 {
            let Some(r) = regions.get(&at) else { break };
            if at != root
                && r.lines.is_empty()
                && let Next(t) = r.exit
            {
                at = t;
            } else {
                if at != pc {
                    targets.insert(pc, at);
                }
                break;
            }
        }
    }
    if targets.is_empty() {
        return;
    }
    let retarget = |to: &mut u64| {
        if let Some(&dst) = targets.get(to) {
            *to = dst
        }
    };
    regions.retain(|pc, r| {
        if targets.contains_key(pc) {
            return false;
        }
        match &mut r.exit {
            Next(t) => retarget(t),
            Branch(_, y, n) => {
                retarget(y);
                retarget(n);
            }
            Switch(_, arms) => arms.iter_mut().for_each(retarget),
            Done => {}
        }
        true
    });
}
