//! Dominance-based scalar optimization. All proofs refer to SSA ids, never
//! register spellings. The machine graph is retained by the caller.
use super::*;
use crate::structure::dominance::Sets;

fn targets(exit: &Exit) -> Vec<u64> {
    match exit {
        Exit::Jump(x) => vec![*x],
        Exit::Branch(_, x, y) => vec![*x, *y],
        Exit::Switch(_, xs) => xs.clone(),
        _ => vec![],
    }
}

struct FlowFacts {
    dom: Sets,
    pred: Vec<BTreeSet<usize>>,
    order: Vec<usize>,
}
impl FlowFacts {
    fn build(s: &Ssa, root: u64) -> Option<Self> {
        let n = s.blocks.len();
        if !(2..=256).contains(&n) || s.blocks[0].address != root || s.values.len() > 4096 {
            return None;
        }
        let index: BTreeMap<_, _> = s
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.address, i))
            .collect();
        let mut pred = vec![BTreeSet::new(); n];
        let mut work = vec![0];
        let mut visited = BTreeSet::new();
        while let Some(i) = work.pop() {
            if !visited.insert(i) {
                continue;
            }
            if matches!(s.blocks[i].exit, Exit::Indirect { .. }) {
                return None;
            }
            for dst in targets(&s.blocks[i].exit) {
                let j = *index.get(&dst)?;
                pred[j].insert(i);
                work.push(j);
            }
        }
        if visited.len() != n {
            return None;
        }
        let edges = pred
            .iter()
            .map(|p| p.iter().copied().collect())
            .collect::<Vec<_>>();
        let dom = Sets::solve(&edges, &BTreeSet::from([0]))?;
        let mut order: Vec<_> = (0..n).collect();
        order.sort_by_cached_key(|&i| (0..n).filter(|&j| dom.contains(i, j)).count());
        Some(Self { dom, pred, order })
    }
}

fn pure(t: &Term) -> bool {
    match t {
        Term::Value(..) | Term::Const(_) => true,
        Term::Binary("+" | "-" | "*" | "&" | "|" | "^", a, b) | Term::Compare(_, _, a, b) => {
            pure(a) && pure(b)
        }
        Term::Unary(op, x) if op == "~" || op == "-" => pure(x),
        _ => false,
    }
}

// Use a closed interval in unsigned order. For signed comparisons the
// sign bit is flipped first, which maps the minimum to zero.
#[derive(Clone, Copy)]
struct Bound {
    id: Id,
    width: u8,
    signed: bool,
    lo: u64,
    hi: u64,
    inside: bool,
}
impl Bound {
    fn read(s: &Ssa, t: &Term) -> Option<Self> {
        let t = if let Term::Value(i, 1..=64) = t {
            let Op::Assign(x) = &s.values[*i].op else {
                return None;
            };
            x
        } else {
            t
        };
        let Term::Compare(op, w, a, b) = t else {
            return None;
        };
        let (Term::Value(id, bits), Term::Const(n)) = (&**a, &**b) else {
            return None;
        };
        if *bits < *w || !matches!(w, 8 | 16 | 32 | 64) {
            return None;
        }
        let max = u64::MAX >> (64 - *w);
        let signed = matches!(*op, "<" | ">" | "<=" | ">=");
        let k = (*n as u64 & max) ^ if signed { 1 << (*w - 1) } else { 0 };
        let (lo, hi, inside) = match *op {
            "==" | "!=" => (k, k, *op == "=="),
            "<" | "u<" | ">=" | "u>=" => (k, max, matches!(*op, ">=" | "u>=")),
            ">" | "u>" | "<=" | "u<=" => (0, k, matches!(*op, "<=" | "u<=")),
            _ => return None,
        };
        Some(Self {
            id: *id,
            width: *w,
            signed,
            lo,
            hi,
            inside,
        })
    }
    fn prove(self, prior: Self, taken: bool) -> Option<bool> {
        if self.id != prior.id || self.width != prior.width || self.signed != prior.signed {
            return None;
        }
        let max = u64::MAX >> (64 - self.width);
        let (lo, hi) = if taken == prior.inside {
            (prior.lo, prior.hi)
        } else if prior.lo == 0 {
            (prior.hi.checked_add(1)?, max)
        } else if prior.hi == max {
            (0, prior.lo - 1)
        } else if self.lo == prior.lo && self.hi == prior.hi {
            return Some(!self.inside);
        } else {
            return None;
        };
        if lo > hi {
            return None;
        }
        if lo >= self.lo && hi <= self.hi {
            Some(self.inside)
        } else if hi < self.lo || lo > self.hi {
            Some(!self.inside)
        } else {
            None
        }
    }
}

// Relation bits are less, equal, greater. Reversing operands only
// swaps the outer bits. Equality is independent of signedness.
fn relation(s: &Ssa, t: &Term) -> Option<(Id, Id, u8, bool, u8)> {
    let t = match t {
        Term::Value(id, 1..=64) => match &s.values[*id].op {
            Op::Assign(x) => x,
            _ => return None,
        },
        other => other,
    };
    let Term::Compare(op, width, a, b) = t else {
        return None;
    };
    let (Term::Value(x, w), Term::Value(y, k)) = (&**a, &**b) else {
        return None;
    };
    if w < width || k < width || !matches!(width, 8 | 16 | 32 | 64) {
        return None;
    }
    let mask = match *op {
        "==" => 2,
        "!=" => 5,
        "<" | "u<" => 1,
        ">" | "u>" => 4,
        "<=" | "u<=" => 3,
        ">=" | "u>=" => 6,
        _ => return None,
    };
    let signed = op.starts_with(['<', '>']);
    if x <= y {
        Some((*x, *y, *width, signed, mask))
    } else {
        Some((
            *y,
            *x,
            *width,
            signed,
            (mask & 2) | ((mask & 1) << 2) | ((mask & 4) >> 2),
        ))
    }
}
fn implies(a: (Id, Id, u8, bool, u8), b: (Id, Id, u8, bool, u8), taken: bool) -> Option<bool> {
    let (x, y, w, s, mask) = a;
    let (u, v, k, t, goal) = b;
    if (x, y, w) != (u, v, k) || s != t && !matches!(mask, 2 | 5) && !matches!(goal, 2 | 5) {
        return None;
    }
    let possible = if taken { mask } else { mask ^ 7 };
    if possible & goal == 0 {
        Some(false)
    } else if possible & goal == possible {
        Some(true)
    } else {
        None
    }
}

impl Ssa {
    fn number_paths(&mut self, cfg: &FlowFacts) -> bool {
        let mut ids: Vec<_> = (0..self.values.len()).collect();
        let mut seen = BTreeMap::<(u8, Term), Vec<(usize, Id)>>::new();
        let mut changed = false;
        for &i in &cfg.order {
            for &id in &self.blocks[i].steps {
                let v = &mut self.values[id];
                let Op::Assign(t) = &mut v.op else { continue };
                if v.bits > 64
                    || v.clobbered
                    || matches!(v.location.as_str(), "sp" | "x29" | "rsp" | "rbp")
                    || !matches!(t, Term::Binary(..) | Term::Compare(..) | Term::Unary(..))
                    // Recomputing a simple comparison or unit stride
                    // keeps the loop predicate visible to the structurer.
                    || matches!(t,Term::Compare(..))
                    || matches!(t,Term::Binary("+"|"-",_,k) if matches!(**k,Term::Const(1|-1)))
                    || !pure(t)
                {
                    continue;
                }
                t.rewrite(&ids, &[]);
                let mut key = t.clone();
                if let Term::Binary("+" | "*" | "&" | "|" | "^", a, b)
                | Term::Compare("==" | "!=", _, a, b) = &mut key
                    && *a > *b
                {
                    std::mem::swap(a, b);
                }
                let defs = seen.entry((v.bits, key)).or_default();
                if let Some(&(_, other)) =
                    defs.iter().find(|(block, _)| cfg.dom.contains(i, *block))
                {
                    ids[id] = other;
                    changed = true;
                } else {
                    defs.push((i, id));
                }
            }
        }
        if changed {
            for v in &mut self.values {
                v.op.rewrite(&ids, &[])
            }
            for b in &mut self.blocks {
                b.exit.rewrite(&ids, &[])
            }
        }
        changed
    }

    fn prune_paths(&mut self, cfg: &FlowFacts) -> bool {
        let mut choices = vec![];
        for &i in &cfg.order {
            let Exit::Branch(ref cond, yes, no) = self.blocks[i].exit else {
                continue;
            };
            if cond.loads() {
                continue;
            }
            let mut result = match cond {
                Term::Const(n) => Some(*n != 0),
                _ if yes == no => Some(true),
                _ => None,
            };
            let query = Bound::read(self, cond);
            let rel = relation(self, cond);
            if query.is_some() || rel.is_some() {
                for &j in &cfg.order {
                    if j == i {
                        break;
                    }
                    if !cfg.dom.contains(i, j) {
                        continue;
                    }
                    let Exit::Branch(ref prior, y, n) = self.blocks[j].exit else {
                        continue;
                    };
                    if y == n {
                        continue;
                    }

                    // One incoming edge to a dominating successor proves
                    // which side ran, including when several paths rejoin.
                    let Some(taken) =
                        [(y, true), (n, false)].into_iter().find_map(|(pc, taken)| {
                            let k = self.blocks.binary_search_by_key(&pc, |b| b.address).ok()?;
                            (k != 0 && cfg.pred[k].len() == 1 && cfg.dom.contains(i, k))
                                .then_some(taken)
                        })
                    else {
                        continue;
                    };
                    if let Some(t) = query
                        .and_then(|q| q.prove(Bound::read(self, prior)?, taken))
                        .or_else(|| implies(relation(self, prior)?, rel?, taken))
                    {
                        result = Some(t);
                        break;
                    }
                }
            }
            if let Some(t) = result {
                choices.push((i, if t { yes } else { no }));
            }
        }
        if choices.is_empty() {
            return false;
        }
        for (i, dst) in choices {
            self.blocks[i].exit = Exit::Jump(dst)
        }
        let mut live = BTreeSet::new();
        let mut edges = BTreeSet::new();
        let mut todo = vec![self.blocks[0].address];
        while let Some(pc) = todo.pop() {
            if live.insert(pc) {
                let i = self
                    .blocks
                    .binary_search_by_key(&pc, |b| b.address)
                    .unwrap();
                for to in targets(&self.blocks[i].exit) {
                    edges.insert((pc, to));
                    todo.push(to);
                }
            }
        }
        self.blocks.retain(|b| live.contains(&b.address));
        for b in &self.blocks {
            for &id in &b.phis {
                if let Op::Phi(es) = &mut self.values[id].op {
                    es.retain(|e| {
                        e.predecessor
                            .is_none_or(|p| edges.contains(&(p, b.address)))
                    });
                }
            }
        }
        true
    }

    // A phi with distinct definitions can still have one bit pattern.
    // Keep its own id so no arm-local definition escapes its dominance
    // region. After rewriting it becomes a normal block-entry constant.
    fn merge_constants(&mut self) -> bool {
        let mut changed = false;
        for b in &mut self.blocks {
            let mut moved = Vec::new();
            for &id in &b.phis {
                let v = &self.values[id];
                if !matches!(v.bits, 1 | 8 | 16 | 32 | 64) {
                    continue;
                }
                let Op::Phi(edges) = &v.op else { continue };
                let mut value = None;
                if edges.iter().all(|e| {
                    let src = &self.values[e.value];
                    let Op::Assign(Term::Const(k)) = src.op else {
                        return false;
                    };
                    if !matches!(src.bits, 1 | 8 | 16 | 32 | 64) {
                        return false;
                    }
                    let bits = src.bits.min(v.bits);
                    let n = (k as u64 & (u64::MAX >> (64 - bits))) as i64;
                    *value.get_or_insert(n) == n
                }) && let Some(n) = value
                {
                    self.values[id].op = Op::Assign(Term::Const(n));
                    moved.push(id);
                }
            }
            if !moved.is_empty() {
                b.phis.retain(|id| !moved.contains(id));
                b.steps.splice(0..0, moved);
                changed = true;
            }
        }
        changed
    }

    pub(super) fn simplify_paths(&mut self, root: u64) {
        for _ in 0..4 {
            let Some(cfg) = FlowFacts::build(self, root) else {
                break;
            };
            let common = self.number_paths(&cfg);
            let pruned = self.prune_paths(&cfg);
            let constants = self.merge_constants();
            if !pruned && !common && !constants {
                break;
            }
            self.optimize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(ops: Vec<Op>, exits: Vec<Exit>) -> Ssa {
        Ssa {
            views: Default::default(),
            memory: Default::default(),
            records: Default::default(),
            result_record: None,
            convention: Default::default(),
            inputs: vec![0],
            result: Type::Unknown,
            eliminated: 0,
            values: ops
                .into_iter()
                .map(|op| Value {
                    clobbered: false,
                    location: String::new(),
                    address: 0,
                    bits: 32,
                    ty: Type::Unknown,
                    op,
                })
                .collect(),
            blocks: exits
                .into_iter()
                .enumerate()
                .map(|(i, exit)| SsaBlock {
                    address: i as u64,
                    steps: vec![],
                    phis: vec![],
                    exit,
                })
                .collect(),
        }
    }
    fn cmp(op: &'static str, n: i64) -> Term {
        Term::Compare(
            op,
            32,
            Box::new(Term::Value(0, 32)),
            Box::new(Term::Const(n)),
        )
    }
    #[test]
    fn dominated_guard_removes_only_infeasible_phi_arm() {
        let mut s = sample(
            vec![
                Op::Input,
                Op::Assign(Term::Const(2)),
                Op::Assign(Term::Const(3)),
                Op::Phi(vec![
                    Incoming {
                        predecessor: Some(1),
                        value: 1,
                    },
                    Incoming {
                        predecessor: Some(2),
                        value: 2,
                    },
                ]),
            ],
            vec![
                Exit::Branch(cmp("u<", 8), 1, 2),
                Exit::Branch(cmp("u>=", 20), 3, 4),
                Exit::Jump(3),
                Exit::Return(3),
                Exit::Return(0),
            ],
        );
        s.blocks[1].steps.push(1);
        s.blocks[2].steps.push(2);
        s.blocks[3].phis.push(3);
        s.simplify_paths(0);
        assert!(matches!(s.blocks[1].exit, Exit::Jump(4)));
        assert!(s.blocks[3].phis.is_empty());
        let Exit::Return(id) = s.blocks[3].exit else {
            panic!()
        };
        assert!(matches!(s.values[id].op, Op::Assign(Term::Const(3))));
    }
    #[test]
    fn sibling_join_and_loop_keep_ambiguous_tests() {
        for entry in [
            Exit::Branch(cmp("<", 0), 1, 2),
            Exit::Branch(cmp("u<", 5), 1, 2),
        ] {
            let mut s = sample(
                vec![Op::Input],
                vec![
                    entry,
                    Exit::Jump(2),
                    Exit::Branch(cmp("u<", 5), 3, 4),
                    Exit::Jump(2),
                    Exit::Return(0),
                ],
            );
            s.simplify_paths(0);
            assert!(matches!(s.blocks[2].exit, Exit::Branch(..)));
        }
    }
    #[test]
    fn numbering_respects_dominance_and_repeated_memory_reads() {
        let a = Term::Value(0, 32);
        let calc = Op::Assign(Term::Binary(
            "+",
            Box::new(a.clone()),
            Box::new(Term::Const(7)),
        ));
        let load = Op::Assign(Term::Unary("load32".into(), Box::new(a)));
        let mut s = sample(
            vec![
                Op::Input,
                calc.clone(),
                calc.clone(),
                calc,
                load.clone(),
                load,
            ],
            vec![
                Exit::Branch(cmp("==", 0), 1, 2),
                Exit::Jump(3),
                Exit::Return(2),
                Exit::Return(3),
            ],
        );
        s.blocks[1].steps = vec![1, 4];
        s.blocks[2].steps = vec![2];
        s.blocks[3].steps = vec![3, 5];
        s.simplify_paths(0);
        assert_eq!(s.values.len(), 5);
        assert!(matches!(s.blocks[3].exit, Exit::Return(1)));
        assert!(matches!(s.blocks[2].exit, Exit::Return(2)));
        assert_eq!(
            s.values
                .iter()
                .filter(|v| matches!(&v.op,Op::Assign(t) if t.loads()))
                .count(),
            2
        );
    }
    #[test]
    fn identical_constants_survive_a_diamond_without_sibling_aliases() {
        let mut s = sample(
            vec![
                Op::Input,
                Op::Assign(Term::Const(3)),
                Op::Assign(Term::Const(3)),
                Op::Phi(vec![
                    Incoming {
                        predecessor: Some(1),
                        value: 1,
                    },
                    Incoming {
                        predecessor: Some(2),
                        value: 2,
                    },
                ]),
            ],
            vec![
                Exit::Branch(cmp("==", 0), 1, 2),
                Exit::Jump(3),
                Exit::Jump(3),
                Exit::Return(3),
            ],
        );
        s.blocks[1].steps.push(1);
        s.blocks[2].steps.push(2);
        s.blocks[3].phis.push(3);
        s.simplify_paths(0);
        assert!(s.blocks[3].phis.is_empty());
        assert_eq!(s.blocks[3].steps.len(), 1);
        assert_eq!(s.values.len(), 2);
    }

    #[test]
    fn relation_keeps_signedness_and_reverses_operands() {
        let a = (0, 1, 32, true, 1);
        assert_eq!(implies(a, (0, 1, 32, false, 4), true), None);
        assert_eq!(implies(a, (0, 1, 32, false, 2), true), Some(false));
        assert_eq!(implies(a, (0, 1, 64, true, 1), true), None);
        let rev = Term::Compare(
            ">",
            32,
            Box::new(Term::Value(1, 32)),
            Box::new(Term::Value(0, 32)),
        );
        assert_eq!(relation(&sample(vec![], vec![]), &rev), Some(a));
    }
}
