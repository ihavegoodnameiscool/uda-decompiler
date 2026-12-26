//! Recover a single-entry branch tree when several arms can share a
//! continuation. Keep external exits explicit and pin their targets.
use super::{Exit::*, *};

struct Tree<'a> {
    regions: &'a BTreeMap<u64, Region>,
    owned: BTreeSet<u64>,
    leaves: BTreeMap<u64, usize>,
    size: usize,
    limit: usize,
}
impl Tree<'_> {
    fn collect(&mut self, pc: u64, depth: usize, private: &BTreeSet<u64>) {
        if depth >= self.limit
            || self.size
                >= if self.limit > 8 {
                    160
                } else if self.limit == 8 {
                    80
                } else {
                    45
                }
            || !private.contains(&pc)
            || self.owned.contains(&pc)
            || self.regions.get(&pc).is_none_or(|r| {
                r.lines.len()
                    > (if self.limit > 8 {
                        48
                    } else if self.limit == 8 {
                        28
                    } else {
                        16
                    })
                    || matches!(r.exit, Switch(..))
            })
        {
            *self.leaves.entry(pc).or_default() += 1;
            return;
        }
        self.owned.insert(pc);
        let r = &self.regions[&pc];
        self.size += r.lines.len() + 1;
        for dst in loops::successors(&r.exit) {
            self.collect(dst, depth + 1, private);
        }
    }
    fn lines(&self, pc: u64, join: u64, synthetic: &BTreeSet<u64>) -> Vec<String> {
        if !self.owned.contains(&pc) {
            return if pc == join {
                vec![]
            } else {
                vec![format!("goto {};", label(pc, synthetic))]
            };
        }
        let r = &self.regions[&pc];
        let mut lines = r.lines.clone();
        match &r.exit {
            Next(t) => lines.extend(self.lines(*t, join, synthetic)),
            Branch(c, t, f) => {
                let (test, yes, no) = if *t == join {
                    (invert(c), *f, *t)
                } else {
                    (c.clone(), *t, *f)
                };
                lines.push(format!("if {} {{", guard(&test)));
                nest(&mut lines, self.lines(yes, join, synthetic));
                if no != join {
                    lines.push("} else {".into());
                    nest(&mut lines, self.lines(no, join, synthetic));
                }
                lines.push("}".into());
            }
            Done => {}
            Switch(..) => unreachable!(),
        }
        lines
    }
}

pub(super) fn fold(
    root: u64,
    regions: &BTreeMap<u64, Region>,
    synthetic: &BTreeSet<u64>,
    pinned: &BTreeSet<u64>,
    limit: usize,
) -> Option<(BTreeMap<u64, Region>, BTreeSet<u64>, usize)> {
    let mut counts = BTreeMap::new();
    for r in regions.values() {
        for dst in loops::successors(&r.exit) {
            *counts.entry(dst).or_insert(0) += 1;
        }
    }
    let private: BTreeSet<_> = counts
        .into_iter()
        .filter_map(|(pc, n)| (n == 1 && pc != root && !pinned.contains(&pc)).then_some(pc))
        .collect();
    let mut result = None;
    let mut pins = pinned.clone();
    let mut cost = 0;
    let mut used = BTreeSet::new();
    for (&pc, r) in regions {
        let Branch(_, t, f) = r.exit else { continue };
        if used.contains(&pc) || (!private.contains(&t) && !private.contains(&f)) {
            continue;
        }
        let mut tree = Tree {
            regions,
            owned: BTreeSet::from([pc]),
            leaves: BTreeMap::new(),
            size: 0,
            limit,
        };
        tree.collect(t, 1, &private);
        tree.collect(f, 1, &private);
        if !tree.owned.is_disjoint(&used)
            || tree
                .leaves
                .keys()
                .any(|a| tree.owned.contains(a) || used.contains(a))
            || tree.owned.iter().any(|a| *a != pc && pins.contains(a))
        {
            continue;
        }
        let Some((&join, _)) = tree
            .leaves
            .iter()
            .filter(|(_, n)| **n >= 2)
            .max_by_key(|(_, n)| **n)
        else {
            continue;
        };
        let out = result.get_or_insert_with(|| regions.clone());
        let lines = tree.lines(pc, join, synthetic);
        for (&a, &n) in &tree.leaves {
            if a != join {
                pins.insert(a);
                cost += n;
            }
        }
        for a in tree.owned {
            used.insert(a);
            out.remove(&a);
        }
        out.insert(
            pc,
            Region {
                lines,
                exit: Next(join),
            },
        );
    }
    result.map(|map| (map, pins, cost))
}
