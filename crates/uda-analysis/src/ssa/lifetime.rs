//! A register may outlive a call only as an unused argument to a
//! terminal adapter. Prove this per invocation, preserving argument order.
use super::*;

fn slot(r: &str) -> Option<usize> {
    Abi::Arm64.args().iter().position(|&name| name == r)
}

// Track a single unavailable word and any exact zeroes. A store, test or
// computation with that word rejects the proof. Only direct terminal
// forwarding can carry it into another body.
fn unused(
    nearby: &[Graph],
    known: &BTreeMap<u64, u16>,
    unknown: &BTreeMap<u64, u16>,
    mut target: u64,
    mut dead: u16,
    mut zero: u16,
) -> bool {
    let mut visited = BTreeSet::new();
    let mut guarded = false;
    let mut fuel = 96usize;
    'chain: for _ in 0..5 {
        let Some(g) = nearby.iter().find(|g| g.function.address == target) else {
            return false;
        };
        if !g.warnings.is_empty() {
            return false;
        }
        let mut pc = target;
        loop {
            if !visited.insert(pc) {
                return false;
            }
            let Ok(idx) = g.blocks.binary_search_by_key(&pc, |b| b.address) else {
                return false;
            };
            let b = &g.blocks[idx];
            let Some(last) = b.instructions.last() else {
                return false;
            };
            for i in &b.instructions {
                if fuel == 0 || i.indirect.is_some() {
                    return false;
                }
                fuel -= 1;
                let reads = |v: &Expr, mask: u16| {
                    Abi::Arm64
                        .args()
                        .iter()
                        .enumerate()
                        .any(|(j, r)| mask & (1 << j) != 0 && frame::references(v, r))
                };
                for e in &i.effects {
                    match e {
                        Effect::Set(dst, w, v) => {
                            let src = match v {
                                Expr::Reg(r, 64) if *w == 64 => slot(r).map_or(0, |k| 1 << k),
                                _ => 0,
                            };
                            if reads(v, dead) && (src & dead == 0 || slot(dst).is_none()) {
                                return false;
                            }
                            if let Some(k) = slot(dst) {
                                let bit = 1 << k;
                                dead = (dead & !bit) | if dead & src != 0 { bit } else { 0 };
                                zero = (zero & !bit)
                                    | if zero & src != 0 || *v == Expr::Imm(0) {
                                        bit
                                    } else {
                                        0
                                    };
                            }
                        }
                        Effect::Store(_, p, v) | Effect::Compare(p, v, _)
                            if !reads(p, dead) && !reads(v, dead) => {}
                        _ => return false,
                    }
                }
                if i.address != last.address && !matches!(i.flow, Flow::Next) {
                    return false;
                }
            }
            match &last.flow {
                Flow::If(Expr::Binary(op, l, r), dest)
                    if **r == Expr::Imm(0) && matches!(*op, "==" | "!=") =>
                {
                    let Expr::Reg(reg, 64) = &**l else {
                        return false;
                    };
                    if !slot(reg).is_some_and(|k| zero & (1 << k) != 0) {
                        return false;
                    }
                    pc = if *op == "==" { *dest } else { last.next };
                    if !b.successors.contains(&pc) {
                        return false;
                    }
                    guarded = true;
                }
                Flow::Jump(t) => pc = *t,
                Flow::Next if b.successors.as_slice() == [last.next] => pc = last.next,
                Flow::Tail(t) | Flow::Call(Some(t))
                    if last.no_return || matches!(last.flow, Flow::Tail(_)) =>
                {
                    if dead == 0
                        || (guarded
                            && known.get(t).is_some_and(|mask| {
                                (mask | unknown.get(t).copied().unwrap_or_default()) & dead == 0
                            }))
                    {
                        return guarded && last.no_return;
                    }
                    target = *t;
                    continue 'chain;
                }
                _ => return false,
            }
        }
    }
    false
}

impl Ssa {
    pub(crate) fn terminal_arguments(
        &mut self,
        nearby: &[Graph],
        sites: &[CallInputs],
        known: &BTreeMap<u64, u16>,
        unknown: &BTreeMap<u64, u16>,
    ) {
        if !self
            .values
            .iter()
            .any(|v| v.clobbered && matches!(v.op, Op::Unknown))
        {
            return;
        }
        let mut uses = vec![0usize; self.values.len()];
        for v in &self.values {
            v.op.visit(&mut |i, _| uses[i] += 1);
        }
        for b in &self.blocks {
            b.exit.visit(&mut |i, _| uses[i] += 1);
        }
        let mut edits = vec![];
        for b in &self.blocks {
            for &id in &b.steps {
                let v = &self.values[id];
                let Op::Call {
                    arguments,
                    target: Some(t),
                    partial: false,
                    indirect: None,
                    inferred: false,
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
                for (a, &x) in args.iter().zip(arguments) {
                    let val = &self.values[x];
                    let bit = crate::render::arg(Abi::Arm64, a.register);
                    if uses[x] == 1
                        && val.location == a.register
                        && val.clobbered
                        && matches!(val.op, Op::Unknown)
                        && bit != 0
                        && zero & bit == 0
                        && unused(nearby, known, unknown, *t, bit, zero)
                    {
                        edits.push(x);
                    }
                }
            }
        }
        for i in edits {
            self.values[i].op = Op::UnusedArgument;
        }
    }
}

impl Ssa {
    /// A RET-only leaf forwards X0 without observing it. A merged return
    /// with an unspecified arm needs independent evidence from callers.
    pub(crate) fn refine_unused_results(
        &mut self,
        nearby: &[Graph],
        sites: &mut [CallInputs],
        prototypes: &Prototypes,
        discarded: bool,
        skips_payload: bool,
    ) {
        let mut changed = skips_payload && self.split_empty_pair();
        let mut used = vec![false; self.values.len()];
        for v in &self.values {
            v.op.visit(&mut |id, _| used[id] = true);
        }
        for b in &self.blocks {
            b.exit.visit(&mut |id, _| used[id] = true);
        }
        for (id, &consumed) in used.iter().enumerate() {
            let v = &self.values[id];
            let Op::Call {
                target: Some(t),
                arguments,
                partial: false,
                tail: false,
                inferred: false,
                indirect: None,
                output: None,
                ..
            } = &v.op
            else {
                continue;
            };
            if consumed
                || arguments.len() != 1
                || !matches!(self.values[arguments[0]].op, Op::UnspecifiedResult)
                || !nearby.iter().any(|g| {
                    g.function.address == *t
                        && g.warnings.is_empty()
                        && g.count() == 1
                        && matches!(g.blocks[0].instructions[0].flow, Flow::Return)
                        && g.blocks[0].instructions[0].effects.is_empty()
                })
            {
                continue;
            }
            if let Some(site) = sites.iter_mut().find(|site| site.address == v.address)
                && site.prototype.is_none()
                && site.convention.scalar()
                && let Some(args) = &mut site.arguments
                && args.len() == 1
                && args[0].register == "x0"
                && let Op::Call { arguments, .. } = &mut self.values[id].op
            {
                args.clear();
                arguments.clear();
                changed = true;
            }
        }
        if discarded
            && matches!(
                self.convention,
                ReturnConvention::Scalar | ReturnConvention::BufferAndValue
            )
            && self
                .blocks
                .iter()
                .any(|b| matches!(b.exit,Exit::Return(id) if self.unspecified_arm(id)))
        {
            for b in &mut self.blocks {
                if matches!(b.exit, Exit::Return(_)) {
                    b.exit = Exit::Void;
                }
            }
            if self.convention.buffer() {
                self.convention = ReturnConvention::Indirect;
            }
            changed = true;
        }
        // An indirect result says nothing about X0. A fully decoded
        // leaf that never writes it, however, preserves the original bits.
        // Reuse the actual operand, never the call's output buffer.
        if !discarded {
            for id in 1..self.values.len() {
                if !matches!(self.values[id].op, Op::UnspecifiedResult) {
                    continue;
                }
                let call = &self.values[id - 1];
                let Op::Call {
                    target: Some(t),
                    indirect: None,
                    inferred: false,
                    partial: false,
                    tail: false,
                    output: Some(_),
                    arguments,
                    ..
                } = &call.op
                else {
                    continue;
                };
                let Some(site) = arguments::at(sites, call.address) else {
                    continue;
                };
                if call.address != self.values[id].address
                    || site.prototype.is_some()
                    || site.convention != ReturnConvention::Indirect
                    || !site.machine_inputs.is_empty()
                    || !site.arguments.as_ref().is_some_and(|args| {
                        args.len() == arguments.len()
                            && args
                                .first()
                                .is_some_and(|a| a.register == "x0" && a.read_width == Some(64))
                    })
                {
                    continue;
                }
                if nearby
                    .iter()
                    .any(|g| g.function.address == *t && preserves_x0(g))
                {
                    self.values[id].op = Op::Assign(Term::Value(arguments[0], 64));
                    changed = true;
                }
            }
        }
        if changed {
            self.optimize();
            self.infer(prototypes);
        }
    }

    fn unspecified_arm(&self, root: Id) -> bool {
        let mut todo = vec![root];
        let mut seen = BTreeSet::new();
        while let Some(id) = todo.pop() {
            if !seen.insert(id) {
                continue;
            }
            match &self.values[id].op {
                Op::Phi(edges) => todo.extend(edges.iter().map(|e| e.value)),
                Op::UnspecifiedEntry | Op::UnspecifiedResult => return true,
                _ => {}
            }
        }
        false
    }

    // Split a zero-tag edge off a pure pair return. Neither incoming
    // value can be used by any later instruction. Keep every effect in
    // the predecessor, including loads, and prune only dead copies.
    fn split_empty_pair(&mut self) -> bool {
        if !matches!(self.convention, ReturnConvention::Pair { .. })
            || !self
                .values
                .iter()
                .any(|v| matches!(v.op, Op::UnspecifiedEntry))
        {
            return false;
        }
        for j in 0..self.blocks.len() {
            let block = &self.blocks[j];
            let Exit::Pair(tag, data) = block.exit else {
                continue;
            };
            if tag == data
                || !block.steps.is_empty()
                || block.phis.len() != 2
                || !block.phis.contains(&tag)
                || !block.phis.contains(&data)
            {
                continue;
            }
            let Op::Phi(edges) = &self.values[tag].op else {
                continue;
            };
            if !(2..=32).contains(&edges.len()) {
                continue;
            }
            for edge in edges {
                let Some(pc) = edge.predecessor else { continue };
                if !matches!(self.values[edge.value].op, Op::Assign(Term::Const(0))) {
                    continue;
                }
                let Ok(k) = self.blocks.binary_search_by_key(&pc, |b| b.address) else {
                    continue;
                };
                if !matches!(self.blocks[k].exit,Exit::Jump(dest) if dest==block.address) {
                    continue;
                }
                let Op::Phi(payload) = &self.values[data].op else {
                    continue;
                };
                if !payload
                    .iter()
                    .any(|e| e.predecessor == Some(pc) && self.unspecified_arm(e.value))
                {
                    continue;
                }
                for id in [tag, data] {
                    if let Op::Phi(edges) = &mut self.values[id].op {
                        edges.retain(|e| e.predecessor != Some(pc));
                    }
                }
                self.blocks[k].exit = Exit::NoPayload;
                return true;
            }
        }
        false
    }
}

fn preserves_x0(g: &Graph) -> bool {
    g.warnings.is_empty()
        && g.calls.is_empty()
        && !g.blocks.is_empty()
        && g.blocks.iter().all(|b| {
            b.instructions.iter().all(|i| {
                i.indirect.is_none()
                    && matches!(
                        i.flow,
                        Flow::Next | Flow::If(..) | Flow::Jump(_) | Flow::Return
                    )
                    && i.effects.iter().all(|e| match e {
                        Effect::Set(r, ..) | Effect::Ordered(Some(r), _) => r != "x0",
                        Effect::Opaque => false,
                        _ => true,
                    })
            })
        })
}
