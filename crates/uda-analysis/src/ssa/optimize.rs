use super::*;

impl Term {
    pub(super) fn visit(&self, f: &mut impl FnMut(Id, u8)) {
        match self {
            Self::Value(id, w) => f(*id, *w),
            Self::Const(_) => {}
            Self::Unary(_, t) => t.visit(f),
            Self::Binary(_, a, b) | Self::Compare(_, _, a, b) => {
                a.visit(f);
                b.visit(f);
            }
            Self::Select(c, a, b) => {
                c.visit(f);
                a.visit(f);
                b.visit(f);
            }
        }
    }
    pub(super) fn loads(&self) -> bool {
        match self {
            Self::Unary(op, t) => op.starts_with("load") || t.loads(),
            Self::Binary(_, a, b) | Self::Compare(_, _, a, b) => a.loads() || b.loads(),
            Self::Select(c, a, b) => c.loads() || a.loads() || b.loads(),
            _ => false,
        }
    }
    pub(super) fn rewrite(&mut self, ids: &[Id], constants: &[Option<i64>]) {
        use Term::*;
        match self {
            Value(id, w) => {
                *id = ids[*id];
                if let Some(Some(v)) = constants.get(*id) {
                    *self = Const(narrow(*v, *w));
                }
            }
            Const(_) => {}
            Unary(op, t) => {
                t.rewrite(ids, constants);
                if op == "~"
                    && let Unary(inner, x) = &**t
                    && inner == "~"
                {
                    *self = (**x).clone();
                    return;
                }
                if let Const(v) = **t {
                    match op.as_str() {
                        "-" => *self = Const(v.wrapping_neg()),
                        "~" => *self = Const(!v),
                        _ => {}
                    }
                }
            }
            Binary(op, l, r) => {
                l.rewrite(ids, constants);
                r.rewrite(ids, constants);
                match (&**l, &**r) {
                    (Const(a), Const(b)) => {
                        let v = match *op {
                            "+" => a.wrapping_add(*b),
                            "-" => a.wrapping_sub(*b),
                            "*" => a.wrapping_mul(*b),
                            "^" => a ^ b,
                            "&" => a & b,
                            "|" => a | b,
                            "==" => i64::from(a == b),
                            "!=" => i64::from(a != b),
                            "<<" if (0..64).contains(b) => a.wrapping_shl(*b as u32),
                            ">>" if (0..64).contains(b) => ((*a as u64) >> *b) as i64,
                            _ => return,
                        };
                        *self = Const(v);
                    }
                    (_, Const(0)) if matches!(*op, "+" | "-" | "|" | "^" | "<<" | ">>") => {
                        *self = *l.clone()
                    }
                    (Const(0), _) if matches!(*op, "+" | "|" | "^") => *self = *r.clone(),
                    (_, Const(1)) if *op == "*" => *self = *l.clone(),
                    (Const(1), _) if *op == "*" => *self = *r.clone(),
                    (_, Const(-1)) if *op == "&" => *self = *l.clone(),
                    (Const(-1), _) if *op == "&" => *self = *r.clone(),
                    (Value(_, w), Const(mask)) if *op == "&" && narrow(-1, *w) == *mask => {
                        *self = *l.clone()
                    }
                    (Binary(sub, x, y), Const(b))
                        if sub == op
                            && matches!(*op, "&" | "|" | "^")
                            && let Const(a) = **y =>
                    {
                        let mask = match *op {
                            "&" => a & b,
                            "|" => a | b,
                            _ => a ^ b,
                        };
                        *self = Binary(op, x.clone(), Box::new(Const(mask)));
                    }
                    (a, b) if matches!(*op, "|" | "&") && a == b && !a.loads() => *self = a.clone(),
                    _ => {}
                }
            }
            Compare(op, w, l, r) => {
                l.rewrite(ids, constants);
                r.rewrite(ids, constants);
                if let (Const(a), Const(b)) = (&**l, &**r) {
                    let (a, b) = (narrow(*a, *w), narrow(*b, *w));
                    let sign = |x: i64| (x << (64 - *w)) >> (64 - *w);
                    let v = match *op {
                        "==" => a == b,
                        "!=" => a != b,
                        "<" => sign(a) < sign(b),
                        ">" => sign(a) > sign(b),
                        "<=" => sign(a) <= sign(b),
                        ">=" => sign(a) >= sign(b),
                        "u<" => (a as u64) < b as u64,
                        "u>" => (a as u64) > b as u64,
                        "u<=" => (a as u64) <= b as u64,
                        "u>=" => (a as u64) >= b as u64,
                        _ => return,
                    };
                    *self = Const(i64::from(v));
                }
            }
            Select(c, a, b) => {
                c.rewrite(ids, constants);
                a.rewrite(ids, constants);
                b.rewrite(ids, constants);
                if a == b && !c.loads() {
                    *self = *a.clone();
                } else if let Const(v) = **c {
                    *self = if v == 0 { *b.clone() } else { *a.clone() };
                }
            }
        }
    }
}
fn narrow(n: i64, w: u8) -> i64 {
    if w >= 64 { n } else { n & ((1i64 << w) - 1) }
}

impl Op {
    pub(super) fn visit(&self, f: &mut impl FnMut(Id, u8)) {
        match self {
            Self::Projection { call } | Self::Second { call } => f(*call, 0),
            Self::Ordered(op) => op.operands.iter().for_each(|a| a.visit(f)),
            Self::Phi(edges) => edges.iter().for_each(|e| f(e.value, 0)),
            Self::Assign(t) | Self::Outgoing { value: t, .. } => t.visit(f),
            Self::Store { address, value } => {
                address.visit(f);
                value.visit(f);
            }
            Self::Call {
                output,
                arguments,
                possible,
                indirect,
                ..
            } => arguments
                .iter()
                .chain(possible)
                .chain(indirect)
                .chain(output)
                .for_each(|&id| f(id, 0)),
            _ => {}
        }
    }
    pub(super) fn rewrite(&mut self, ids: &[Id], constants: &[Option<i64>]) {
        match self {
            Self::Projection { call } | Self::Second { call } => *call = ids[*call],
            Self::Ordered(op) => op
                .operands
                .iter_mut()
                .for_each(|a| a.rewrite(ids, constants)),
            Self::Phi(edges) => edges.iter_mut().for_each(|e| e.value = ids[e.value]),
            Self::Assign(t) | Self::Outgoing { value: t, .. } => t.rewrite(ids, constants),
            Self::Store { address, value } => {
                address.rewrite(ids, constants);
                value.rewrite(ids, constants);
            }
            Self::Call {
                output,
                arguments,
                possible,
                indirect,
                ..
            } => arguments
                .iter_mut()
                .chain(possible)
                .chain(indirect)
                .chain(output)
                .for_each(|id| *id = ids[*id]),
            _ => {}
        }
    }
}
impl Exit {
    pub(super) fn visit(&self, f: &mut impl FnMut(Id, u8)) {
        match self {
            Self::Indirect { target, writes, .. } => {
                f(*target, 64);
                for (_, v) in writes {
                    f(*v, 0);
                }
            }
            Self::Machine(fields) => fields.iter().for_each(|(_, id)| f(*id, 0)),
            Self::Return(id) => f(*id, 0),
            Self::Pair(a, b) => {
                f(*a, 64);
                f(*b, 0);
            }
            Self::Branch(t, ..) | Self::Switch(t, _) => t.visit(f),
            _ => {}
        }
    }
    pub(super) fn rewrite(&mut self, ids: &[Id], constants: &[Option<i64>]) {
        match self {
            Self::Indirect { target, writes, .. } => {
                *target = ids[*target];
                for (_, v) in writes {
                    *v = ids[*v];
                }
            }
            Self::Machine(fields) => fields.iter_mut().for_each(|(_, id)| *id = ids[*id]),
            Self::Return(id) => *id = ids[*id],
            Self::Pair(a, b) => {
                *a = ids[*a];
                *b = ids[*b];
            }
            Self::Branch(t, ..) | Self::Switch(t, _) => t.rewrite(ids, constants),
            _ => {}
        }
    }
}

impl Ssa {
    pub(super) fn optimize(&mut self) {
        self.combine_offsets();
        let len = self.values.len();
        let mut ids: Vec<_> = (0..len).collect();
        let mut constants = vec![None; len];
        // A round can expose further trivial phis. Keeping extra definitions
        // after the iteration cap is safe. Never alias a narrowing conversion.
        for _ in 0..24 {
            let mut changed = false;
            for (i, v) in self.values.iter().enumerate() {
                if ids[i] != i {
                    continue;
                }
                let alias = match &v.op {
                    Op::Phi(edges) => {
                        let mut incoming = edges.iter().map(|e| ids[e.value]).filter(|&x| x != i);
                        incoming
                            .next()
                            .filter(|&x| incoming.all(|other| other == x))
                    }
                    Op::Assign(Term::Value(x, w)) => {
                        let src = ids[*x];
                        let limit = v.bits.min(*w);
                        // Register phis initially span a full register. A
                        // reload of a narrower promoted slot is a copy if
                        // every actual definition already fits that width.
                        let fits = self.values[src].bits <= limit
                            || matches!(&self.values[src].op,
                            Op::Phi(edges) if !edges.is_empty() && edges.len()<=64
                                && edges.iter().all(|e|self.values[ids[e.value]].bits<=limit));
                        fits.then_some(src)
                    }
                    _ => None,
                };
                if let Some(other) = alias
                    && other != i
                {
                    ids[i] = other;
                    changed = true;
                }
            }
            for _ in 0..16 {
                let mut done = true;
                for i in 0..len {
                    let x = ids[ids[i]];
                    if x != ids[i] {
                        ids[i] = x;
                        done = false;
                    }
                }
                if done {
                    break;
                }
            }
            for (i, v) in self.values.iter_mut().enumerate() {
                if ids[i] != i {
                    continue;
                }
                v.op.rewrite(&ids, &constants);
                if let Op::Assign(Term::Const(n)) = v.op
                    && constants[i].is_none()
                {
                    constants[i] = Some(narrow(n, v.bits));
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // Value numbering within a block after copy/constant propagation.
        // Only immutable arithmetic participates. Identical loads still need
        // an independent proof from the memory pass.
        let mut common = false;
        for b in &self.blocks {
            let mut seen = BTreeMap::new();
            for &id in &b.steps {
                if ids[id] != id {
                    continue;
                }
                let v = &mut self.values[id];
                v.op.rewrite(&ids, &constants);
                if let Op::Assign(t @ (Term::Unary(..) | Term::Binary(..) | Term::Compare(..))) =
                    &v.op
                    && !t.loads()
                    && v.bits <= 64
                    && !matches!(v.location.as_str(), "sp" | "rsp" | "x29" | "rbp")
                {
                    let first = *seen.entry((v.bits, t.clone())).or_insert(id);
                    if first != id {
                        ids[id] = first;
                        common = true;
                    }
                }
            }
        }
        if common {
            for v in &mut self.values {
                v.op.rewrite(&ids, &constants);
            }
        }
        // Copy propagation can reveal a shared multiplicand. Run before
        // marking liveness so the replaced shift can die in this pass.
        self.simplify_products();
        let mut live = vec![false; len];
        let mut work = vec![];
        for b in &mut self.blocks {
            b.exit.rewrite(&ids, &constants);
            b.exit.visit(&mut |id, _| work.push(id));
            for &id in &b.steps {
                match &self.values[id].op {
                    Op::Ordered(_) | Op::Store { .. } | Op::Call { .. } | Op::Outgoing { .. } => {
                        work.push(id)
                    }
                    Op::Assign(t) if t.loads() => work.push(id),
                    _ => {}
                }
            }
        }
        while let Some(id) = work.pop() {
            if std::mem::replace(&mut live[id], true) {
                continue;
            }
            self.values[id].op.visit(&mut |x, _| work.push(x));
        }
        let mut compact = vec![0; len];
        let mut kept = vec![];
        for (id, v) in std::mem::take(&mut self.values).into_iter().enumerate() {
            if live[id] {
                compact[id] = kept.len();
                kept.push(v);
            }
        }
        self.eliminated += len - kept.len();
        self.values = kept;
        for v in &mut self.values {
            v.op.rewrite(&compact, &[]);
        }
        let remap = |v: &mut Vec<Id>| {
            v.retain(|&id| live[id]);
            v.iter_mut().for_each(|id| *id = compact[*id]);
        };
        remap(&mut self.inputs);
        for b in &mut self.blocks {
            remap(&mut b.phis);
            remap(&mut b.steps);
            b.exit.rewrite(&compact, &[]);
        }
    }
}

// The least input set of a recursive function excludes a register
// forwarded unchanged to its own slot, with no other observable use.
// Keep every slot live on the recursive edge. Other direct calls use
// their solved read masks, retaining all slots on uncertainty.
// Stores, memory reads, arithmetic and cross-slot uses all veto removal.
pub(crate) fn recursive_passthrough(
    g: &Graph,
    mask: u16,
    known: &BTreeMap<u64, u16>,
    partial: &BTreeSet<u64>,
    session: &Session<'_, '_>,
) -> Option<(u16, BTreeSet<u64>)> {
    let entry = g.function.address;
    if mask < 2
        || !g.calls.iter().any(|c| c.target == Some(entry))
        || g.calls.iter().any(|c| c.inferred || c.target.is_none())
        || g.warnings.iter().any(|warning| {
            !g.blocks
                .iter()
                .filter_map(|b| b.instructions.last())
                .any(|i| {
                    matches!(i.flow, Flow::Stop)
                        && i.text.starts_with("brk ")
                        && *warning == format!("control stops at {:#x}", i.address)
                })
        })
        || g.count() > 1024
    {
        return None;
    }
    let mut signatures: BTreeMap<u64, u16> = g
        .calls
        .iter()
        .map(|c| {
            let t = c.target.unwrap();
            (
                t,
                if t == entry || partial.contains(&t) {
                    0xff
                } else {
                    known.get(&t).copied().unwrap_or(0xff)
                },
            )
        })
        .collect();
    let n = mask.ilog2() as usize;
    let reg = Abi::Arm64.args()[n];
    if let Some(copies) = local_region::recursive_spill(g, reg, session) {
        // Remove both sides in a trial graph. Every use outside the
        // recursive slot, including stores or branch tests, must be dead.
        signatures.insert(entry, 0xff & !(1 << n));
        let trial = build_outputs(
            g,
            Abi::Arm64,
            &signatures,
            &Prototypes::new(),
            &[],
            None,
            &results::Results::new(),
            &[],
            &copies,
            false,
        )?;
        if trial
            .inputs
            .iter()
            .all(|&x| trial.values[x].location != reg)
        {
            return Some((1 << n, copies));
        }
        return None;
    }
    let s = build(
        g,
        Abi::Arm64,
        &signatures,
        &Prototypes::new(),
        &[],
        None,
        &results::Results::new(),
    )?;
    let &input = s
        .inputs
        .iter()
        .find(|&&id| s.values[id].location == Abi::Arm64.args()[n])?;
    let mut seen = false;
    let mut other = false;
    for v in &s.values {
        if let Op::Call {
            target: Some(t),
            arguments,
            indirect: None,
            output: None,
            ..
        } = &v.op
            && *t == entry
            && arguments.get(n) == Some(&input)
            && arguments.iter().filter(|&&x| x == input).count() == 1
        {
            seen = true;
            continue;
        }
        v.op.visit(&mut |x, _| other |= x == input);
    }
    for b in &s.blocks {
        b.exit.visit(&mut |x, _| other |= x == input);
    }
    (seen && !other).then_some((1 << n, BTreeSet::new()))
}
