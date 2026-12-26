//! Recover switches from either a tree of conditional selects or a chain
//! of single-entry blocks. Match typed SSA values, never printed text.
use super::*;

impl Printer<'_> {
    fn comparison(&self, c: &Term) -> Option<(Id, u8, i64, bool)> {
        let t = match c {
            Term::Value(id, 1) => match &self.s.values[*id].op {
                Op::Assign(t) => t,
                _ => return None,
            },
            _ => c,
        };
        let Term::Compare(op @ ("==" | "!="), w, a, b) = t else {
            return None;
        };
        let (Term::Value(id, bits), Term::Const(n)) = (&**a, &**b) else {
            return None;
        };
        if w != bits || *n < 0 || (*w < 64 && (*n as u64) >= (1u64 << w)) {
            return None;
        }
        let mut source = *id;
        if self.inline.contains(id)
            && let Op::Assign(Term::Value(x, read)) = self.s.values[*id].op
            && read >= *w
            && self.s.values[*id].bits >= *w
        {
            source = x;
        }
        Some((source, *w, *n, *op == "=="))
    }

    pub(super) fn select_switch(&self, id: Id) -> Option<Vec<String>> {
        let mut current = id;
        let mut arms = vec![];
        let mut keys = BTreeSet::new();
        let mut selector = None;
        let width = self.s.values[id].bits;
        let default = loop {
            if self.uses[current] != 1
                || !self.local[current]
                || self.s.values[current].bits != width
                || arms.len() >= 32
            {
                return None;
            }
            let Op::Assign(Term::Select(c, t, f)) = &self.s.values[current].op else {
                return None;
            };
            let (x, w, key, eq) = self.comparison(c)?;
            if *selector.get_or_insert((x, w)) != (x, w) || !keys.insert(key) {
                return None;
            }
            let (case, rest) = if eq { (t, f) } else { (f, t) };
            arms.push((key, self.term(case)));
            if let Term::Value(next, bits) = **rest
                && bits == width
                && matches!(self.s.values[next].op, Op::Assign(Term::Select(..)))
                && self.inline.contains(&next)
            {
                current = next;
            } else {
                break self.term(rest);
            }
        };
        if arms.len() < 3 {
            return None;
        }
        let (x, w) = selector?;
        let mut lines = vec![format!("switch ({}) {{", self.term(&Term::Value(x, w)))];
        for (key, value) in arms {
            lines.push(format!("    case {key}: return {value};"));
        }
        lines.push(format!("    default: return {default};"));
        lines.push("}".into());
        Some(lines)
    }

    pub(super) fn branch_switches(&self, regions: &mut BTreeMap<u64, Region>, root: u64) {
        let mut incoming = BTreeMap::from([(root, 1usize)]);
        for r in regions.values() {
            match r.exit {
                Out::Branch(_, t, f) => {
                    *incoming.entry(t).or_default() += 1;
                    *incoming.entry(f).or_default() += 1;
                }
                Out::Next(t) => *incoming.entry(t).or_default() += 1,
                Out::Switch(_, ref list) => {
                    for &t in list {
                        *incoming.entry(t).or_default() += 1;
                    }
                }
                Out::Done => {}
            }
        }
        for block in &self.s.blocks {
            let start = block.address;
            if !matches!(block.exit, Exit::Branch(..)) {
                continue;
            }
            let mut pos = start;
            let mut keys = BTreeSet::new();
            let mut cases = vec![];
            let mut selector = None;
            let mut tests = vec![];
            let mut common = None;
            while cases.len() < 32 {
                let Some(r) = regions.get(&pos) else { break };
                // O0 often routes the unequal edge through a jump-only block.
                if pos != start
                    && r.lines.is_empty()
                    && let Out::Next(next) = r.exit
                    && incoming[&next] == 1
                    && tests.len() < 64
                {
                    tests.push(pos);
                    pos = next;
                    continue;
                }
                let Out::Branch(_, t, f) = r.exit else { break };
                if pos != start && !r.lines.is_empty() {
                    break;
                }
                let Ok(i) = self.s.blocks.binary_search_by_key(&pos, |b| b.address) else {
                    break;
                };
                let Exit::Branch(c, ..) = &self.s.blocks[i].exit else {
                    break;
                };
                let Some((x, w, key, eq)) = self.comparison(c) else {
                    break;
                };
                if *selector.get_or_insert((x, w)) != (x, w)
                    || !keys.insert(key)
                    || incoming[&t] != 1
                    || incoming[&f] != 1
                {
                    break;
                }
                let (case, next) = if eq { (t, f) } else { (f, t) };
                let Some(case_region) = regions.get(&case) else {
                    break;
                };
                let exit = match case_region.exit {
                    Out::Done => None,
                    Out::Next(t) => Some(t),
                    _ => break,
                };
                if *common.get_or_insert(exit) != exit {
                    break;
                }
                tests.push(pos);
                cases.push((key, case));
                pos = next;
            }
            let Some(exit) = common else { continue };
            if cases.len() < 3
                || !matches!(
                    (exit, regions.get(&pos).map(|r| &r.exit)),
                    (None, Some(Out::Done)) | (Some(_), Some(Out::Next(_)))
                )
            {
                continue;
            }
            if let (Some(end), Out::Next(next)) = (exit, &regions[&pos].exit)
                && end != *next
            {
                continue;
            }
            let (x, w) = selector.unwrap();
            let mut lines = vec![format!("switch ({}) {{", self.term(&Term::Value(x, w)))];
            for test in tests.into_iter().skip(1) {
                regions.remove(&test);
            }
            for (label, addr) in cases
                .into_iter()
                .map(|(n, a)| (format!("case {n}"), a))
                .chain([("default".into(), pos)])
            {
                let body = regions.remove(&addr).unwrap();
                lines.push(format!("    {label}: {{"));
                lines.extend(body.lines.into_iter().map(|s| format!("        {s}")));
                if exit.is_some() {
                    lines.push("        break;".into());
                }
                lines.push("    }".into());
            }
            lines.push("}".into());
            let region = regions.get_mut(&start).unwrap();
            region.lines.extend(lines);
            region.exit = exit.map_or(Out::Done, Out::Next);
        }
    }
}

impl Printer<'_> {
    // Hoist a cheap normalisation of an immutable argument so the switch
    // can use the original case numbers. Keep explicit width on fallback.
    pub(super) fn table_offset(&self, id: Id) -> Option<(&Term, i64)> {
        let v = &self.s.values[id];
        let Op::Assign(Term::Binary("-", x, n)) = &v.op else {
            return None;
        };
        let (Term::Value(source, w), Term::Const(offset)) = (&**x, &**n) else {
            return None;
        };
        if v.bits != *w
            || !matches!(w, 32 | 64)
            || !matches!(self.s.values[*source].op, Op::Input)
            || !(1..=i32::MAX as i64 - 256).contains(offset)
        {
            return None;
        }
        Some((x, *offset))
    }

    // The guard already excludes every out-of-range index. Replace it by
    // a default arm only if the dispatch has no other effects, no extra
    // entries and the arms terminate or share one continuation.
    pub(super) fn guarded_tables(&self, regions: &mut BTreeMap<u64, Region>, root: u64) {
        let mut incoming = BTreeMap::from([(root, 1usize)]);
        for r in regions.values() {
            let mut edge = |a| *incoming.entry(a).or_default() += 1;
            match &r.exit {
                Out::Branch(_, a, b) => {
                    edge(*a);
                    edge(*b);
                }
                Out::Next(a) => edge(*a),
                Out::Switch(_, targets) => {
                    for &a in targets.iter().collect::<BTreeSet<_>>() {
                        edge(a);
                    }
                }
                Out::Done => {}
            }
        }
        for b in &self.s.blocks {
            let Exit::Branch(Term::Value(cond, 1), yes, no) = b.exit else {
                continue;
            };
            let Some(Out::Branch(_, t, f)) = regions.get(&b.address).map(|r| &r.exit) else {
                continue;
            };
            let taken = matches!(regions.get(&yes).map(|r| &r.exit), Some(Out::Switch(..)));
            let (default, dispatch) = if taken { (no, yes) } else { (yes, no) };
            if *t != yes
                || *f != no
                || incoming.get(&dispatch) != Some(&1)
                || incoming.get(&default) != Some(&1)
            {
                continue;
            }
            let Some(Region {
                lines,
                exit: Out::Switch(_, cases),
            }) = regions.get(&dispatch)
            else {
                continue;
            };
            if !lines.is_empty() || cases.contains(&default) {
                continue;
            }
            let Ok(i) = self.s.blocks.binary_search_by_key(&dispatch, |r| r.address) else {
                continue;
            };
            let Exit::Switch(Term::Value(key, _), _) = self.s.blocks[i].exit else {
                continue;
            };
            let Op::Assign(Term::Compare(op, w, a, n)) = &self.s.values[cond].op else {
                continue;
            };
            let count = cases.len() as i64;
            if **a != Term::Value(key, *w)
                || !matches!((*op,taken,&**n),
                ("u>",false,Term::Const(k))|("u<=",true,Term::Const(k)) if *k==count-1)
                    && !matches!((*op,taken,&**n),("u>=",false,Term::Const(k))|("u<",true,Term::Const(k)) if *k==count)
            {
                continue;
            }
            // All cases must finish here or converge on the same continuation.
            let join = match regions.get(&default).map(|r| &r.exit) {
                Some(Out::Done) => None,
                Some(Out::Next(t)) => Some(*t),
                _ => continue,
            };
            if !cases.iter().chain([&default]).all(|a| {
                incoming.get(a) == Some(&1)
                    && match regions.get(a).map(|r| &r.exit) {
                        Some(Out::Done) => join.is_none(),
                        Some(Out::Next(t)) => join == Some(*t),
                        _ => false,
                    }
            }) {
                continue;
            }
            let (selector, base) = self.table_offset(key).map_or_else(
                || (self.term(&Term::Value(key, *w)), 0),
                |(x, k)| (self.term(x), k),
            );
            let mut groups = BTreeMap::<u64, Vec<i64>>::new();
            for (k, &a) in cases.iter().enumerate() {
                groups.entry(a).or_default().push(k as i64 + base);
            }
            let mut body = vec![format!("switch ({selector}) {{")];
            for (a, keys) in groups.into_iter().chain([(default, vec![])]) {
                if a == default {
                    body.push("    default:".into());
                }
                for k in keys {
                    body.push(format!("    case {k}:"));
                }
                body.push("    {".into());
                body.extend(
                    regions
                        .remove(&a)
                        .unwrap()
                        .lines
                        .into_iter()
                        .map(|l| format!("        {l}")),
                );
                if join.is_some() {
                    body.push("        break;".into());
                }
                body.push("    }".into());
            }
            body.push("}".into());
            regions.remove(&dispatch);
            let region = regions.get_mut(&b.address).unwrap();
            region.lines.extend(body);
            region.exit = join.map_or(Out::Done, Out::Next);
        }
    }
}

// Clang often lowers a small switch to a mixture of range tests and
// equality branches with shared leaves. Evaluate every possible masked
// value on the original predicates, retaining edge-copy blocks as leaves.
impl Printer<'_> {
    fn masked_test(&self, pc: u64) -> Option<(Id, u8, i64, &Term)> {
        let b = &self.s.blocks[self
            .s
            .blocks
            .binary_search_by_key(&pc, |b| b.address)
            .ok()?];
        let Exit::Branch(test, ..) = &b.exit else {
            return None;
        };
        let test = match test {
            Term::Value(i, 1) if self.inline.contains(i) => {
                let Op::Assign(t) = &self.s.values[*i].op else {
                    return None;
                };
                t
            }
            t => t,
        };
        let (x, k) = match test {
            Term::Compare(_, 32 | 64, x, k) | Term::Binary("==" | "!=", x, k) => (x, k),
            _ => return None,
        };
        let (Term::Value(id, w), Term::Const(_)) = (&**x, &**k) else {
            return None;
        };
        let Op::Assign(Term::Binary("&", _, mask)) = &self.s.values[*id].op else {
            return None;
        };
        let Term::Const(n @ (3 | 7 | 15 | 31)) = **mask else {
            return None;
        };
        if *w < 8 || self.s.values[*id].bits < 8 || self.inline.contains(id) {
            return None;
        }
        Some((*id, *w, n, test))
    }
    pub(super) fn masked_switches(
        &self,
        regions: &mut BTreeMap<u64, Region>,
        root: u64,
    ) -> Option<BTreeMap<u64, Region>> {
        if regions.len() < 7
            || !self
                .s
                .blocks
                .iter()
                .any(|b| self.masked_test(b.address).is_some())
        {
            return None;
        }
        let mut original = None;
        let mut incoming = BTreeMap::<u64, usize>::from([(root, 1)]);
        for r in regions.values() {
            match &r.exit {
                Out::Branch(_, a, b) => {
                    *incoming.entry(*a).or_default() += 1;
                    *incoming.entry(*b).or_default() += 1;
                }
                Out::Next(t) => *incoming.entry(*t).or_default() += 1,
                Out::Switch(_, ts) => {
                    for &t in ts {
                        *incoming.entry(t).or_default() += 1;
                    }
                }
                Out::Done => {}
            }
        }
        let ids: Vec<_> = (0..self.s.values.len()).collect();
        let mut constants = vec![None; ids.len()];
        for b in &self.s.blocks {
            let start = b.address;
            let Some((id, w, max, _)) = self.masked_test(start) else {
                continue;
            };
            if !matches!(regions.get(&start).map(|r| &r.exit), Some(Out::Branch(..))) {
                continue;
            }
            let mut nodes = BTreeSet::new();
            let mut destinations = BTreeSet::new();
            let mut cases = Vec::new();
            for n in 0..=max {
                constants[id] = Some(n);
                let mut pc = start;
                let mut path = BTreeSet::new();
                while let Some(r) = regions.get(&pc)
                    && let Out::Branch(_, yes, no) = r.exit
                    && (pc == start || (r.lines.is_empty() && incoming.get(&pc) == Some(&1)))
                    && let Some((x, width, _, predicate)) = self.masked_test(pc)
                    && (x, width) == (id, w)
                    && path.len() < 32
                    && path.insert(pc)
                {
                    let mut t = predicate.clone();
                    t.rewrite(&ids, &constants);
                    let Term::Const(result) = t else { break };
                    nodes.insert(pc);
                    destinations.extend([yes, no]);
                    pc = if result == 0 { no } else { yes };
                }
                cases.push(pc);
            }
            constants[id] = None;
            let leaves = cases.iter().copied().collect::<BTreeSet<_>>();
            // No side entries or lost edges, including out-of-domain arms.
            if nodes.len() < 4
                || leaves.len() < 3
                || !nodes.is_disjoint(&leaves)
                || destinations
                    .difference(&nodes)
                    .copied()
                    .collect::<BTreeSet<_>>()
                    != leaves
                || leaves.iter().any(|a| !regions.contains_key(a))
            {
                continue;
            }
            original.get_or_insert_with(|| regions.clone());
            for pc in nodes {
                if pc != start {
                    regions.remove(&pc);
                }
            }
            regions.get_mut(&start).unwrap().exit =
                Out::Switch(self.term(&Term::Value(id, w)), cases);
        }
        original
    }
}
