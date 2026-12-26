//! A caller may omit an optional payload when its presence word is zero.
//! Follow the callee's SSA edges for this invocation only, never changing
//! its signature. An unknown incoming value must have no other consumer.
use super::*;

impl Ssa {
    fn zero_branch(&self, t: &Term, zeros: &BTreeSet<Id>) -> Option<bool> {
        let term = match t {
            Term::Value(i, _) => {
                let Op::Assign(v) = &self.values[*i].op else {
                    return None;
                };
                v
            }
            t => t,
        };
        let (op, a, b) = match term {
            Term::Compare(op, 32 | 64, a, b) | Term::Binary(op, a, b) => (op, a, b),
            _ => return None,
        };
        let Term::Const(k) = **b else { return None };
        let mut a = &**a;
        for _ in 0..6 {
            match a {
                Term::Value(i, _) if zeros.contains(i) => {
                    return match *op {
                        "==" => Some(k == 0),
                        "!=" => Some(k != 0),
                        _ => None,
                    };
                }
                Term::Value(i, _) => {
                    let Op::Assign(v) = &self.values[*i].op else {
                        return None;
                    };
                    a = v;
                }
                Term::Binary("&", v, m) if matches!(**m, Term::Const(_)) => a = v,
                _ => return None,
            }
        }
        None
    }

    fn unobserved(&self, register: &str, zero: u16) -> bool {
        let Some(&word) = self
            .inputs
            .iter()
            .find(|&&i| self.values[i].location == register)
        else {
            return false;
        };
        let zeros = self
            .inputs
            .iter()
            .copied()
            .filter(|&i| crate::render::arg(Abi::Arm64, &self.values[i].location) & zero != 0)
            .collect();
        let mut todo = vec![self.blocks[0].address];
        let mut visited = BTreeSet::new();
        let mut narrowed = false;
        while let Some(pc) = todo.pop() {
            if !visited.insert(pc) {
                continue;
            }
            let Ok(k) = self.blocks.binary_search_by_key(&pc, |b| b.address) else {
                return false;
            };
            let b = &self.blocks[k];
            let mut used = false;
            for &id in b.phis.iter().chain(&b.steps) {
                self.values[id].op.visit(&mut |x, _| used |= x == word);
            }
            b.exit.visit(&mut |x, _| used |= x == word);
            if used {
                return false;
            }
            match &b.exit {
                Exit::Jump(t) => todo.push(*t),
                Exit::Branch(t, a, b) => match self.zero_branch(t, &zeros) {
                    Some(hit) => {
                        narrowed = true;
                        todo.push(if hit { *a } else { *b });
                    }
                    None => todo.extend([*a, *b]),
                },
                Exit::Switch(_, targets) => todo.extend(targets),
                _ => {}
            }
        }
        narrowed
    }

    pub(crate) fn guarded_arguments(
        &mut self,
        session: &Session<'_, '_>,
        sites: &[CallInputs],
        nearby: &[Graph],
    ) {
        if self.live_clobbers() == 0 {
            return;
        }
        let mut uses = vec![0usize; self.values.len()];
        for v in &self.values {
            v.op.visit(&mut |x, _| uses[x] += 1);
        }
        for b in &self.blocks {
            b.exit.visit(&mut |x, _| uses[x] += 1);
        }
        let mut edits = vec![];
        let mut cache = BTreeMap::new();
        for v in &self.values {
            let Op::Call {
                arguments,
                target: Some(t),
                indirect: None,
                inferred: false,
                partial: false,
                ..
            } = &v.op
            else {
                continue;
            };
            let Some(site) = arguments::at(sites, v.address) else {
                continue;
            };
            let Some(args) = &site.arguments else {
                continue;
            };
            if args.len() != arguments.len()
                || site.prototype.is_some()
                || site.site_evidence.is_some()
            {
                continue;
            }
            let zero = args
                .iter()
                .filter(|a| a.value == Some(0))
                .fold(0, |m, a| m | crate::render::arg(Abi::Arm64, a.register));
            if zero == 0 {
                continue;
            }
            for (a, &id) in args.iter().zip(arguments) {
                let Op::Phi(edges) = &self.values[id].op else {
                    continue;
                };
                if uses[id] != 1
                    || edges.len() < 2
                    || edges.len() > 32
                    || !edges.iter().all(|e| {
                        let x = &self.values[e.value];
                        uses[e.value] == 1
                            && x.clobbered
                            && x.location == a.register
                            && matches!(x.op, Op::Unknown)
                    })
                {
                    continue;
                }
                if !cache.contains_key(t)
                    && (cache.len() >= 2
                        || !nearby
                            .iter()
                            .any(|g| g.function.address == *t && g.count() <= 384))
                {
                    continue;
                }
                let body = cache.entry(*t).or_insert_with(|| {
                    session
                        .decompile_body(*t, None, false)
                        .ok()
                        .filter(|d| d.rendering == Rendering::Ssa)
                        .and_then(|d| d.ssa)
                });
                if body
                    .as_ref()
                    .is_some_and(|s| s.unobserved(a.register, zero))
                {
                    edits.push((id, a.register));
                }
            }
        }
        if !edits.is_empty() {
            for (id, r) in edits {
                self.values[id].op = Op::UnusedArgument;
                self.values[id].location = r.into();
            }
            for b in &mut self.blocks {
                b.phis
                    .retain(|&id| !matches!(self.values[id].op, Op::UnusedArgument));
            }
            self.optimize();
        }
    }
}
