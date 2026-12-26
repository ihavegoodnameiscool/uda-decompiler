//! Prove impossible edges in loop preheaders using exact sets of low
//! input bits. This avoids inventing a value for an unreachable phi arm.
use super::*;

struct Test {
    input: Id,
    mask: u8,
    op: &'static str,
    rhs: u64,
}
impl Test {
    fn matches(&self, x: u8) -> bool {
        let v = u64::from(x & self.mask);
        match self.op {
            "==" => v == self.rhs,
            "!=" => v != self.rhs,
            "u<" => v < self.rhs,
            "u>=" => v >= self.rhs,
            "u>" => v > self.rhs,
            "u<=" => v <= self.rhs,
            _ => unreachable!(),
        }
    }
}

impl Ssa {
    fn mask_test(&self, t: &Term) -> Option<Test> {
        fn resolve<'a>(s: &'a Ssa, mut t: &'a Term) -> &'a Term {
            for _ in 0..8 {
                let Term::Value(id, w) = t else { break };
                if *w < 8 {
                    break;
                }
                let Op::Assign(x) = &s.values[*id].op else {
                    break;
                };
                t = x;
            }
            t
        }
        let t = match t {
            Term::Value(id, _) => {
                let Op::Assign(x) = &self.values[*id].op else {
                    return None;
                };
                x
            }
            _ => t,
        };
        let Term::Compare(op, 32 | 64, a, b) = t else {
            return None;
        };
        if !matches!(*op, "==" | "!=" | "u<" | "u>=" | "u>" | "u<=") {
            return None;
        }
        let Term::Const(rhs) = **b else {
            return None;
        };
        let Term::Binary("&", v, m) = resolve(self, a) else {
            return None;
        };
        let Term::Const(mask) = **m else {
            return None;
        };
        let Term::Value(input, 8..=64) = *resolve(self, v) else {
            return None;
        };
        if !matches!(self.values[input].op, Op::Input) {
            return None;
        }
        Some(Test {
            input,
            mask: mask.try_into().ok()?,
            op,
            rhs: u8::try_from(rhs).ok()?.into(),
        })
    }

    pub(super) fn prune_masked_edges(&mut self) -> bool {
        if !self.values.iter().any(|v| matches!(v.op, Op::Unknown)) {
            return false;
        }
        let mut pred = BTreeMap::<u64, Vec<usize>>::new();
        for (i, b) in self.blocks.iter().enumerate() {
            let mut add = |pc| pred.entry(pc).or_default().push(i);
            match &b.exit {
                Exit::Branch(_, a, b) => {
                    add(*a);
                    add(*b);
                }
                Exit::Jump(a) => add(*a),
                Exit::Switch(_, targets) => targets.iter().copied().for_each(add),
                _ => {}
            }
        }
        for (i, b) in self.blocks.iter().enumerate().skip(1) {
            let Exit::Branch(c, a, d) = &b.exit else {
                continue;
            };
            let Some(test) = self.mask_test(c) else {
                continue;
            };
            let mut possible = [true; 256];
            let mut at = b.address;
            for _ in 0..12 {
                if at == self.blocks[0].address {
                    break;
                }
                let Some([p]) = pred.get(&at).map(Vec::as_slice) else {
                    break;
                };
                let prev = &self.blocks[*p];
                if let Exit::Branch(t, taken, _) = &prev.exit
                    && let Some(prior) = self.mask_test(t)
                    && prior.input == test.input
                {
                    for (x, keep) in possible.iter_mut().enumerate() {
                        *keep &= prior.matches(x as u8) == (*taken == at);
                    }
                }
                at = prev.address;
            }
            let mut edges = [false; 2];
            for (x, ok) in possible.into_iter().enumerate() {
                if ok {
                    edges[test.matches(x as u8) as usize] = true;
                }
            }
            let (dead, live) = match edges {
                [true, false] => (*a, *d),
                [false, true] => (*d, *a),
                _ => continue,
            };
            if dead == live || pred[&dead].len() < 2 {
                continue;
            }
            let Ok(j) = self.blocks.binary_search_by_key(&dead, |b| b.address) else {
                continue;
            };
            let from = Some(b.address);
            if !self.blocks[j].phis.iter().any(|&id| {
                let Op::Phi(es) = &self.values[id].op else {
                    return false;
                };
                es.iter().any(|e| {
                    e.predecessor == from && matches!(self.values[e.value].op, Op::Unknown)
                })
            }) {
                continue;
            }
            for &id in &self.blocks[j].phis {
                if let Op::Phi(es) = &mut self.values[id].op {
                    es.retain(|e| e.predecessor != from);
                }
            }
            self.blocks[i].exit = Exit::Jump(live);
            return true;
        }
        false
    }
}

#[test]
fn masked_edge_requires_same_input_and_no_reachable_counterexample() {
    let value = |op| Value {
        op,
        clobbered: false,
        bits: 32,
        location: String::new(),
        address: 0,
        ty: Type::Unknown,
    };
    let branch = |id, mask, op, rhs, t, f| {
        Exit::Branch(
            Term::Compare(
                op,
                32,
                Box::new(Term::Binary(
                    "&",
                    Box::new(Term::Value(id, 32)),
                    Box::new(Term::Const(mask)),
                )),
                Box::new(Term::Const(rhs)),
            ),
            t,
            f,
        )
    };
    let block = |address, exit| SsaBlock {
        address,
        exit,
        steps: vec![],
        phis: vec![],
    };
    for (input, bound, expected) in [(0, 4, true), (1, 4, false), (0, 5, false)] {
        let mut s = Ssa {
            values: vec![
                value(Op::Input),
                value(Op::Input),
                value(Op::Unknown),
                value(Op::Phi(vec![
                    Incoming {
                        predecessor: Some(2),
                        value: 2,
                    },
                    Incoming {
                        predecessor: Some(3),
                        value: 0,
                    },
                ])),
            ],
            blocks: vec![
                block(0, branch(0, 15, "!=", 0, 1, 3)),
                block(1, branch(0, 3, "==", 0, 2, 3)),
                block(2, branch(input, 15, "u<", bound, 4, 3)),
                block(3, Exit::Jump(4)),
                block(4, Exit::Return(3)),
            ],
            memory: Default::default(),
            records: Default::default(),
            views: Default::default(),
            result_record: None,
            convention: Default::default(),
            inputs: vec![0, 1],
            result: Type::Unknown,
            eliminated: 0,
        };
        s.blocks[4].phis.push(3);
        assert_eq!(s.prune_masked_edges(), expected);
        assert!(matches!(&s.values[3].op,Op::Phi(v) if v.len()==2-usize::from(expected)));
    }
}

// A tag and an optional value can arrive together at a join. Evaluate
// the guard with just this predecessor's constants. Bypass it only when
// the selected suffix exits without reading any skipped definition.
impl Ssa {
    fn empty_path(&self, from: u64, start: usize, ids: &[Id]) -> Option<u64> {
        let mut constants = vec![None; ids.len()];
        let mut skipped = BTreeSet::new();
        let head = &self.blocks[start];
        for &id in &head.phis {
            let Op::Phi(es) = &self.values[id].op else {
                return None;
            };
            if es.len() < 2 {
                return None;
            }
            let src = es.iter().find(|e| e.predecessor == Some(from))?.value;
            if let Op::Assign(Term::Const(n)) = self.values[src].op {
                constants[id] = Some(n);
            }
            skipped.insert(id);
        }
        let mut b = head;
        let mut seen = BTreeSet::new();
        for _ in 0..8 {
            if !seen.insert(b.address) || b.address == from || b.steps.len() > 12 {
                return None;
            }
            let Exit::Branch(test, t, f) = &b.exit else {
                seen.remove(&b.address);
                break;
            };
            for &id in &b.steps {
                let Op::Assign(term) = &self.values[id].op else {
                    return None;
                };
                if term.loads() {
                    return None;
                }
                let mut v = term.clone();
                v.rewrite(ids, &constants);
                let Term::Const(n) = v else { return None };
                constants[id] = Some(n);
                skipped.insert(id);
            }
            let mut test = test.clone();
            if test.loads() {
                return None;
            }
            test.rewrite(ids, &constants);
            let Term::Const(n) = test else { return None };
            let dst = if n == 0 { *f } else { *t };
            b = &self.blocks[self.blocks.binary_search_by_key(&dst, |b| b.address).ok()?];
            if !b.phis.is_empty() {
                return None;
            }
        }
        let dest = b.address;
        if dest == head.address || dest == from || dest == self.blocks[0].address {
            return None;
        }
        let mut prev = from;
        for _ in 0..8 {
            if seen.contains(&b.address) || b.steps.len() > 32 {
                return None;
            }
            for &id in &b.phis {
                let Op::Phi(edges) = &self.values[id].op else {
                    return None;
                };
                let src = edges.iter().find(|e| e.predecessor == Some(prev))?.value;
                if skipped.contains(&src) {
                    return None;
                }
            }
            let mut reads = false;
            for &id in &b.steps {
                self.values[id]
                    .op
                    .visit(&mut |v, _| reads |= skipped.contains(&v));
            }
            b.exit.visit(&mut |v, _| reads |= skipped.contains(&v));
            if reads {
                return None;
            }
            match b.exit {
                Exit::Jump(next) => {
                    prev = b.address;
                    b = &self.blocks[self
                        .blocks
                        .binary_search_by_key(&next, |b| b.address)
                        .ok()?];
                }
                Exit::Return(_) | Exit::Void | Exit::Pair(..) | Exit::NoReturn | Exit::Trap(_) => {
                    return Some(dest);
                }
                _ => return None,
            }
        }
        None
    }

    pub(super) fn thread_empty_paths(&mut self) -> bool {
        if !self.values.iter().any(|v| matches!(v.op, Op::Unknown)) {
            return false;
        }
        let ids: Vec<_> = (0..self.values.len()).collect();
        let mut changed = false;
        let mut fuel = 64usize;
        for i in 1..self.blocks.len() {
            let b = &self.blocks[i];
            if !matches!(b.exit, Exit::Branch(..)) {
                continue;
            }
            let addr = b.address;
            let mut sources = BTreeSet::new();
            for &id in &b.phis {
                if let Op::Phi(edges) = &self.values[id].op {
                    sources.extend(
                        edges
                            .iter()
                            .filter(|e| matches!(self.values[e.value].op, Op::Unknown))
                            .filter_map(|e| e.predecessor),
                    );
                }
            }
            for from in sources {
                if fuel == 0 {
                    return changed;
                }
                fuel -= 1;
                let Some(to) = self.empty_path(from, i, &ids) else {
                    continue;
                };
                let Ok(p) = self.blocks.binary_search_by_key(&from, |b| b.address) else {
                    continue;
                };
                match &mut self.blocks[p].exit {
                    Exit::Jump(x) if *x == addr => *x = to,
                    Exit::Branch(_, x, y) if *x == addr && *y != addr => *x = to,
                    Exit::Branch(_, x, y) if *y == addr && *x != addr => *y = to,
                    _ => continue,
                }
                for &id in &self.blocks[i].phis {
                    if let Op::Phi(edges) = &mut self.values[id].op {
                        edges.retain(|e| e.predecessor != Some(from));
                    }
                }
                changed = true;
            }
        }
        changed
    }
}

// Unlike edge threading, leave all effects and branches in place. A
// missing operand can be omitted only if its sole use is this phi edge
// and every path starting on that edge avoids reading the merged value.
impl Ssa {
    fn inactive(&self, head: &SsaBlock, from: u64, phi: Id, ids: &[Id]) -> Option<()> {
        // Track the missing definition and its discriminants through
        // simultaneous edge copies. A block reached with another incoming
        // state must be checked again, including on loop back edges.
        let mut queue = vec![(head, from, BTreeSet::new(), BTreeMap::new())];
        let mut seen = BTreeSet::new();
        let mut constants = vec![None; ids.len()];
        let mut fuel = 2048usize;
        while let Some((b, pred, missing, known)) = queue.pop() {
            fuel =
                fuel.checked_sub(1 + b.phis.len() + b.steps.len() + known.len() + missing.len())?;
            let mut pending = missing.clone();
            let mut facts = known.clone();
            for &id in &b.phis {
                let Op::Phi(es) = &self.values[id].op else {
                    return None;
                };
                let src = es.iter().find(|e| e.predecessor == Some(pred))?.value;
                pending.remove(&id);
                facts.remove(&id);
                if missing.contains(&src)
                    || (b.address == head.address && pred == from && id == phi)
                {
                    pending.insert(id);
                } else if let Op::Assign(Term::Const(n)) = self.values[src].op {
                    facts.insert(id, n);
                } else if let Some(&n) = known.get(&src) {
                    facts.insert(id, n);
                }
            }
            if pending.is_empty() || !seen.insert((b.address, pending.clone(), facts.clone())) {
                continue;
            }
            let mut reads = false;
            for &id in &b.steps {
                self.values[id]
                    .op
                    .visit(&mut |v, _| reads |= pending.contains(&v));
            }
            b.exit.visit(&mut |v, _| reads |= pending.contains(&v));
            if reads {
                return None;
            }
            let next = match &b.exit {
                Exit::Branch(t, y, n) => {
                    for (&i, &value) in &facts {
                        constants[i] = Some(value)
                    }
                    let mut c = t.clone();
                    c.rewrite(ids, &constants);
                    for &i in facts.keys() {
                        constants[i] = None
                    }
                    match c {
                        Term::Const(0) => vec![*n],
                        Term::Const(_) => vec![*y],
                        _ => vec![*y, *n],
                    }
                }
                Exit::Jump(t) => vec![*t],
                Exit::Switch(_, targets) => targets.clone(),
                _ => vec![],
            };
            fuel = fuel.checked_sub(next.len() * (1 + pending.len() + facts.len()))?;
            for addr in next {
                let dst = &self.blocks[self
                    .blocks
                    .binary_search_by_key(&addr, |b| b.address)
                    .ok()?];
                queue.push((dst, b.address, pending.clone(), facts.clone()));
            }
        }
        Some(())
    }
    pub(crate) fn mark_inactive(&mut self) {
        if !self.values.iter().any(|v| matches!(v.op, Op::Unknown)) {
            return;
        }
        let ids: Vec<_> = (0..self.values.len()).collect();
        let mut uses = vec![0usize; ids.len()];
        for v in &self.values {
            v.op.visit(&mut |v, _| uses[v] += 1);
        }
        for b in &self.blocks {
            b.exit.visit(&mut |v, _| uses[v] += 1);
        }
        let mut dead = BTreeSet::new();
        let mut fuel = 64usize;
        for head in &self.blocks {
            for &phi in &head.phis {
                let Op::Phi(edges) = &self.values[phi].op else {
                    continue;
                };
                for e in edges {
                    if uses[e.value] != 1
                        || !matches!(self.values[e.value].op, Op::Unknown)
                        || fuel == 0
                    {
                        continue;
                    }
                    fuel -= 1;
                    if let Some(from) = e.predecessor
                        && self.inactive(head, from, phi, &ids).is_some()
                    {
                        dead.insert(e.value);
                    }
                }
            }
        }
        for &id in &dead {
            self.values[id].op = Op::Inactive;
        }
        for b in &mut self.blocks {
            b.steps.retain(|id| !dead.contains(id));
        }
    }
}

#[test]
fn a_missing_operand_must_be_unobservable_on_the_selected_path() {
    let val = |op| Value {
        op,
        clobbered: false,
        bits: 64,
        location: String::new(),
        address: 0,
        ty: Type::Unknown,
    };
    let phi = |a, b| {
        val(Op::Phi(vec![
            Incoming {
                predecessor: Some(1),
                value: a,
            },
            Incoming {
                predecessor: Some(2),
                value: b,
            },
        ]))
    };
    let block = |address, exit| SsaBlock {
        address,
        exit,
        phis: vec![],
        steps: vec![],
    };
    let branch = |id, y, n| {
        Exit::Branch(
            Term::Binary(
                "!=",
                Box::new(Term::Value(id, 64)),
                Box::new(Term::Const(0)),
            ),
            y,
            n,
        )
    };
    let mut s = Ssa {
        values: vec![
            val(Op::Input),
            val(Op::Unknown),
            val(Op::Assign(Term::Const(0))),
            val(Op::Assign(Term::Const(1))),
            phi(2, 3),
            phi(1, 0),
        ],
        blocks: vec![
            block(0, branch(0, 1, 2)),
            block(1, Exit::Jump(3)),
            block(2, Exit::Jump(3)),
            block(3, branch(4, 4, 5)),
            block(4, Exit::Return(5)),
            block(5, Exit::Return(0)),
        ],
        memory: Default::default(),
        records: Default::default(),
        views: Default::default(),
        result_record: None,
        convention: Default::default(),
        inputs: vec![0],
        result: Type::Unknown,
        eliminated: 0,
    };
    s.blocks[1].steps.push(2);
    s.blocks[2].steps.push(3);
    s.blocks[3].phis = vec![4, 5];
    // The second join forwards tag and payload together. Reversing
    // its branch must make the missing payload observable again.
    let mut forwarded = s.clone();
    forwarded.blocks[3].exit = Exit::Jump(6);
    forwarded.blocks.push(block(6, branch(6, 4, 5)));
    forwarded.blocks[6].phis = vec![6, 7];
    for src in [4, 5] {
        forwarded.values.push(val(Op::Phi(vec![Incoming {
            predecessor: Some(3),
            value: src,
        }])));
    }
    forwarded.blocks[4].exit = Exit::Return(7);
    let mut observable = forwarded.clone();
    observable.blocks[6].exit = branch(6, 5, 4);
    observable.mark_inactive();
    assert!(matches!(observable.values[1].op, Op::Unknown));
    forwarded.mark_inactive();
    assert!(matches!(forwarded.values[1].op, Op::Inactive));
    let mut good = s.clone();
    good.mark_inactive();
    assert!(matches!(good.values[1].op, Op::Inactive));
    assert!(s.clone().thread_empty_paths());
    for exit in [Exit::Return(5), Exit::Jump(4), branch(0, 4, 6)] {
        let mut bad = s.clone();
        bad.blocks[5].exit = exit;
        assert!(!bad.thread_empty_paths());
        bad.mark_inactive();
        assert!(matches!(bad.values[1].op, Op::Unknown));
    }
    s.values.push(val(Op::Store {
        address: Term::Value(0, 64),
        value: Term::Value(5, 64),
    }));
    s.blocks[3].steps.push(6);
    assert!(!s.thread_empty_paths());
    s.mark_inactive();
    assert!(matches!(s.values[1].op, Op::Unknown));
}
