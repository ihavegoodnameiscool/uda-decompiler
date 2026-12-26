//! Track the last safe use of a read separately from arithmetic inlining.
//! A named SSA value can cross effects, an expression containing a read cannot.
use super::*;

fn eager(t: &Term) -> bool {
    match t {
        Term::Select(c, a, b) => {
            matches!((&**a, &**b), (Term::Const(_), Term::Const(_))) && eager(c)
        }
        Term::Compare(_, _, a, b) => eager(a) && eager(b),
        Term::Binary(_, a, b) => eager(a) && eager(b),
        Term::Unary(_, a) => eager(a),
        _ => true,
    }
}

// A branch always evaluates its condition once. Keep calls out of
// lazy arms and never combine independent effects in the same test.
pub(super) fn tests_value(exit: &Exit, id: Id) -> bool {
    let Exit::Branch(t, y, n) = exit else {
        return false;
    };
    if y == n || !eager(t) || t.loads() {
        return false;
    }
    let mut occurs = false;
    t.visit(&mut |x, _| occurs |= x == id);
    occurs
}

impl Printer<'_> {
    // Reverse a typed integer comparison before printing the operands.
    // Reuse the normal cast logic, including the unsigned comparison width.
    pub(super) fn negated(&self, t: &Term) -> String {
        let predicate = match t {
            Term::Value(id, _) if self.inline.contains(id) => match &self.s.values[*id].op {
                Op::Assign(c @ Term::Compare(..)) => c,
                _ => t,
            },
            _ => t,
        };
        if let Term::Compare(op, width, a, b) = predicate {
            let inverse = match *op {
                "==" => "!=",
                "!=" => "==",
                "<" => ">=",
                ">=" => "<",
                ">" => "<=",
                "<=" => ">",
                "u<" => "u>=",
                "u>=" => "u<",
                "u>" => "u<=",
                "u<=" => "u>",
                _ => return format!("!({})", self.term(t)),
            };
            return self.term(&Term::Compare(inverse, *width, a.clone(), b.clone()));
        }
        format!("!({})", self.term(t))
    }

    // A call may replace its temporary only along a straight chain of
    // eager arithmetic ending at the return. No effect may intervene.
    pub(super) fn returned_call(&self, b: &SsaBlock) -> Option<Id> {
        let Exit::Return(mut value) = b.exit else {
            return None;
        };
        for (pos, &id) in b.steps.iter().enumerate().rev().take(6) {
            if id != value || !self.local[id] || self.uses[id] != 1 {
                return None;
            }
            match &self.s.values[id].op {
                Op::Call { .. } => return (Some(&id) != b.steps.last()).then_some(id),
                Op::Assign(t) if !t.loads() && eager(t) => {
                    // The immediately preceding definition must feed
                    // this operation exactly once. Other operands may
                    // already be available, but cannot introduce a
                    // second delayed read, call or lazy evaluation.
                    let prev = *b.steps.get(pos.checked_sub(1)?)?;
                    let mut occurrences = 0;
                    let mut safe = true;
                    t.visit(&mut |x, _| {
                        if x == prev {
                            occurrences += 1;
                        } else if self.inline.contains(&x)
                            || self.fold_reads.contains(&x)
                            || !matches!(
                                self.s.values[x].op,
                                Op::Input | Op::Phi(_) | Op::Assign(_) | Op::Call { .. }
                            )
                        {
                            safe = false;
                        }
                    });
                    if occurrences != 1 || !safe {
                        return None;
                    }
                    value = prev;
                }
                _ => return None,
            }
        }
        None
    }

    // Find the last possible evaluation point, accounting for inlined
    // arithmetic. Never move through conditional arms, a parallel copy,
    // an argument list, another block, or a call. Bound expression growth.
    fn schedule_independent(
        &mut self,
        calls: &[CallInputs],
        b: &SsaBlock,
        edge_copies: bool,
        returned: Option<Id>,
    ) {
        let mut sinks = BTreeMap::new();
        let end = b.steps.len();
        if let Some(x) = returned {
            sinks.insert(x, end);
        }
        match &b.exit {
            Exit::Jump(dest) if edge_copies => {
                if let Ok(i) = self.s.blocks.binary_search_by_key(dest, |b| b.address) {
                    for &phi in &self.s.blocks[i].phis {
                        if !self.inlined_phis.contains(&phi)
                            && let Op::Phi(edges) = &self.s.values[phi].op
                            && let Some(edge) =
                                edges.iter().find(|e| e.predecessor == Some(b.address))
                        {
                            sinks.insert(edge.value, end);
                        }
                    }
                }
            }
            Exit::Indirect { target, writes, .. } => {
                sinks.insert(*target, end);
                for (_, v) in writes {
                    sinks.insert(*v, end);
                }
            }
            Exit::Pair(x, y) => {
                sinks.insert(*x, end);
                sinks.insert(*y, end);
            }
            Exit::Return(x) => {
                sinks.insert(*x, end);
            }
            Exit::Branch(t, y, n) if y != n && eager(t) && !t.loads() => {
                t.visit(&mut |x, _| {
                    sinks.insert(x, end);
                });
            }
            _ => {}
        }
        for (pos, &id) in b.steps.iter().enumerate().rev() {
            match &self.s.values[id].op {
                Op::Assign(t) if t.loads() => {
                    if self.local[id]
                        && self.uses[id] == 1
                        && !self.fold_reads.contains(&id)
                        && let Some(&sink) = sinks.get(&id)
                        && sink > pos
                        && sink - pos <= 16
                        && self.s.can_delay_read(id, &b.steps[pos + 1..sink])
                    {
                        self.fold_reads.insert(id);
                    }
                }
                Op::Assign(t) if eager(t) => {
                    let sink = if self.uses[id] == 1 && self.local[id] {
                        let Some(&sink) = sinks.get(&id) else {
                            continue;
                        };
                        sink
                    } else {
                        pos
                    };
                    t.visit(&mut |x, _| {
                        sinks.insert(x, sink);
                    });
                }
                // Operand evaluation precedes the ordered operation.
                // Keep the operation itself as a hard barrier for every
                // other sink, including later uses of the previous value.
                Op::Ordered(op) if op.operands.iter().all(eager) => {
                    for operand in &op.operands {
                        operand.visit(&mut |x, _| {
                            sinks.insert(x, pos);
                        });
                    }
                }
                Op::Call {
                    arguments,
                    indirect,
                    ..
                } if let Some(site) = arguments::at(calls, self.s.values[id].address)
                    && site.branch_literals.is_empty()
                    && site.machine_inputs.is_empty()
                    && let Some(inputs) = &site.arguments
                    && inputs.len() == arguments.len() =>
                {
                    if let Some(&x) = indirect.as_ref()
                        && self.uses[x] == 1
                        && self.local[x]
                    {
                        sinks.insert(x, pos);
                    }
                    for (arg, &x) in inputs.iter().zip(arguments) {
                        if arg.literal.is_none() && self.uses[x] == 1 && self.local[x] {
                            sinks.insert(x, pos);
                        }
                    }
                }
                Op::Store { address, value } if eager(value) && !value.loads() => {
                    // An ordinary store evaluates its base exactly once.
                    // A read that supplies it is subject to the same alias
                    // barriers as a read that supplies the stored value.
                    if eager(address) && !address.loads() {
                        address.visit(&mut |x, _| {
                            sinks.insert(x, pos);
                        });
                    }
                    value.visit(&mut |x, _| {
                        sinks.insert(x, pos);
                    });
                }
                _ => {}
            }
        }
    }

    pub(super) fn schedule_reads(&mut self, calls: &[CallInputs], returns: &BTreeMap<u64, Id>) {
        // Follow single-use chains backwards from unconditional consumers.
        // A select, phi copy, switch or indirect call could duplicate,
        // omit or delay a read. A two-way test evaluates its predicate
        // before either edge, including after short-circuit structuring.
        let edge_copies = calls.iter().all(|c| c.branch_literals.is_empty());
        for b in &self.s.blocks {
            let mut safe = BTreeSet::new();
            // A jump replaced by an unconditional return consumes the
            // former phi operand right here, before any later operation.
            let returned = returns.get(&b.address).copied();
            self.schedule_independent(calls, b, edge_copies, returned);
            if let Some(id) = returned {
                safe.insert(id);
            }
            if let Exit::Return(id) = b.exit {
                safe.insert(id);
            } else if let Exit::Branch(test, yes, no) = &b.exit
                && yes != no
                && eager(test)
                && !test.loads()
            {
                test.visit(&mut |id, _| {
                    safe.insert(id);
                });
            }
            let mut pure_tail = true;
            for &id in b.steps.iter().rev() {
                pure_tail &= matches!(self.s.values[id].op, Op::Assign(_));
                match &self.s.values[id].op {
                    Op::Assign(t) if t.loads() => {
                        if self.uses[id] == 1 && self.local[id] && safe.contains(&id) {
                            self.fold_reads.insert(id);
                        }
                        // Only the separate memory dependency pass can
                        // move another ordinary read past this one.
                        safe.clear();
                        // A dependent field read always evaluates its base
                        // once. Fold only that base, never another operand
                        // across the memory access.
                        if let Term::Unary(op, addr) = t
                            && op.starts_with("load")
                        {
                            let base = match addr.as_ref() {
                                Term::Binary("+", v, k) if matches!(**k, Term::Const(_)) => {
                                    v.as_ref()
                                }
                                // A single-use pointer read can feed an indexed
                                // read. The complete suffix must be free of
                                // stores and calls, including after the child.
                                Term::Binary("+", v, index)
                                    if pure_tail
                                        && matches!(&**index,Term::Binary("<<",i,k)
                                        if matches!(**i,Term::Value(_,64)) && matches!(**k,Term::Const(0..=3))) =>
                                {
                                    v.as_ref()
                                }
                                other => other,
                            };
                            if let Term::Value(x, 64) = base
                                && matches!(&self.s.values[*x].op,Op::Assign(Term::Unary(load,_)) if load=="load64")
                            {
                                safe.insert(*x);
                            }
                        }
                    }
                    Op::Assign(t) if eager(t) => {
                        if safe.contains(&id) || self.uses[id] > 1 || !self.local[id] {
                            t.visit(&mut |i, _| {
                                safe.insert(i);
                            });
                        }
                    }
                    Op::Store { value, .. } => {
                        safe.clear();
                        if eager(value) {
                            value.visit(&mut |i, _| {
                                safe.insert(i);
                            });
                        }
                    }
                    Op::Call {
                        arguments,
                        tlv: false,
                        partial: false,
                        output: None,
                        inferred: false,
                        ..
                    } => {
                        safe.clear();
                        let Some(site) = arguments::at(calls, self.s.values[id].address) else {
                            continue;
                        };
                        if site.branch_literals.is_empty()
                            && site.machine_inputs.is_empty()
                            && site.stack_arguments.is_empty()
                            && site.possible.is_empty()
                            && let Some(args) = &site.arguments
                            && args.len() == arguments.len()
                        {
                            for (arg, &x) in args.iter().zip(arguments) {
                                if arg.literal.is_none() && self.local[x] && self.uses[x] == 1 {
                                    // Only one argument may carry reads.
                                    // Prefer the most recent definition.
                                    if matches!(self.s.values[x].op,Op::Assign(Term::Unary(ref op,_)) if op.starts_with("load"))
                                        && safe.iter().all(|&old| {
                                            self.s.values[old].address < self.s.values[x].address
                                        })
                                    {
                                        safe.clear();
                                        safe.insert(x);
                                    }
                                }
                            }
                        }
                    }
                    Op::Call { .. } | Op::Ordered(_) | Op::Outgoing { .. } => safe.clear(),
                    _ => {}
                }
            }
        }
    }

    // Keep the type of the expression tree, not the spelling of an operand,
    // as the authority on when parentheses can be omitted.
    pub(super) fn operand(&self, t: &Term, op: &str, right: bool) -> String {
        let text = self.term(t);
        let child = match t {
            Term::Value(id, _) if self.inline.contains(id) => match &self.s.values[*id].op {
                Op::Assign(t) => t,
                _ => return text,
            },
            t => t,
        };
        if let Term::Binary(sub, _, _) = child
            && (matches!(op, "+" | "-") && (*sub == "*" || !right && matches!(*sub, "+" | "-"))
                || op == "*" && *sub == "*" && !right)
        {
            return ungroup(&text).to_owned();
        }
        text
    }
}

pub(super) fn ungroup(text: &str) -> &str {
    text.strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(text)
}

impl Printer<'_> {
    // Only form a compound update for an already scheduled read of the
    // exact same lvalue. Compare SSA addresses, never coalesced names.
    pub(super) fn compound(&self, address: &Term, value: &Term, bits: u8) -> Option<String> {
        if !matches!(bits, 32 | 64) {
            return None;
        }
        let expr = match value {
            Term::Value(i, w)
                if *w >= bits && self.inline.contains(i) && self.s.values[*i].bits == bits =>
            {
                let Op::Assign(t) = &self.s.values[*i].op else {
                    return None;
                };
                t
            }
            _ => value,
        };
        let Term::Binary(op @ ("+" | "-" | "^" | "|" | "&"), a, b) = expr else {
            return None;
        };
        let Term::Value(id, w) = **a else { return None };
        if w < bits
            || !self.inline.contains(&id)
            || !self.fold_reads.contains(&id)
            || !matches!(**b, Term::Const(_) | Term::Value(..))
        {
            return None;
        }
        let Op::Assign(Term::Unary(load, addr)) = &self.s.values[id].op else {
            return None;
        };
        if *load != format!("load{bits}") || addr.as_ref() != address {
            return None;
        }
        Some(format!("{op}= {}", self.term(b)))
    }
}

// Use the value's actual width, not the destination's requested view.
// A zero-extended read fits any wider unsigned comparison; a signed
// comparison also needs a spare sign bit.
fn unsigned_bound(t: &Term) -> Option<u8> {
    match t {
        Term::Unary(op, _) => match op.as_str() {
            "load8" | "u8" => Some(8),
            "load16" | "u16" => Some(16),
            "load32" | "u32" => Some(32),
            "load64" | "u64" => Some(64),
            _ => None,
        },
        Term::Binary("&", _, mask)
            if let Term::Const(n) = **mask
                && n >= 0 =>
        {
            Some((64 - (n as u64).leading_zeros()) as u8)
        }
        Term::Compare(..) => Some(1),
        _ => None,
    }
}
impl Printer<'_> {
    pub(super) fn fits_comparison(&self, t: &Term, bits: u8, signed: bool) -> bool {
        let expr = match t {
            Term::Value(id, w) if *w >= bits && self.inline.contains(id) => {
                let v = &self.s.values[*id];
                if v.bits < bits {
                    return false;
                }
                let Op::Assign(expr) = &v.op else {
                    return false;
                };
                expr
            }
            _ => t,
        };
        unsigned_bound(expr).is_some_and(|width| width < bits || (!signed && width == bits))
    }
}

// On a conditional edge the source computation originally ran before
// testing the condition. Only move total, non-reading arithmetic. In
// particular a read nested in an inlined operand must stay unconditional.
fn movable(t: &Term) -> bool {
    match t {
        Term::Const(_) | Term::Value(..) => true,
        Term::Compare(_, _, a, b) | Term::Binary("+" | "-" | "*" | "^" | "&" | "|", a, b) => {
            movable(a) && movable(b)
        }
        _ => false,
    }
}
impl Printer<'_> {
    pub(super) fn edge_values(&mut self, def: &[Option<u64>]) {
        for b in &self.s.blocks {
            for &id in &b.phis {
                if self.inlined_phis.contains(&id) {
                    continue;
                }
                let Op::Phi(edges) = &self.s.values[id].op else {
                    continue;
                };
                for edge in edges {
                    let x = edge.value;
                    let Some(pred) = edge.predecessor else {
                        continue;
                    };
                    if self.local[x]
                        || self.uses[x] != 1
                        || def[x] != Some(pred)
                        || self.s.records.contains_key(&x)
                        || self.callbacks.contains_key(&x)
                        || self.s.values[x].location == "sp"
                    {
                        continue;
                    }
                    let Ok(pos) = self.s.blocks.binary_search_by_key(&pred, |p| p.address) else {
                        continue;
                    };
                    let Exit::Branch(_, yes, no) = self.s.blocks[pos].exit else {
                        continue;
                    };
                    if yes == no || (yes != b.address && no != b.address) {
                        continue;
                    }
                    let Op::Assign(t) = &self.s.values[x].op else {
                        continue;
                    };
                    if !movable(t) {
                        continue;
                    }
                    let mut stable = true;
                    t.visit(&mut |v, _| {
                        stable &= matches!(
                            self.s.values[v].op,
                            Op::Phi(_) | Op::Input | Op::Assign(Term::Const(_))
                        ) && !self.inlined_phis.contains(&v);
                    });
                    if stable {
                        self.local[x] = true;
                    }
                }
            }
        }
    }
}

// A paired write evaluates both values before writing either lane.
// Never advance the first store past a read. Instead delay the second
// lane's single-use load to just BEFORE the first store.
impl Printer<'_> {
    pub(super) fn paired_stores(&mut self, b: &SsaBlock) -> BTreeSet<usize> {
        let mut pairs = BTreeSet::new();
        let mut loads = BTreeMap::new();
        for (pos, &id) in b.steps.iter().enumerate() {
            let v = &self.s.values[id];
            if let Op::Assign(Term::Unary(op, _)) = &v.op
                && op.starts_with("load")
                && self.uses[id] == 1
                && self.local[id]
            {
                loads.insert(id, pos);
            }
            if pos == 0 || pairs.contains(&(pos - 1)) {
                continue;
            }
            let first = &self.s.values[b.steps[pos - 1]];
            let (
                Op::Store { address: left, .. },
                Op::Store {
                    address: right,
                    value: Term::Value(src, _),
                },
            ) = (&first.op, &v.op)
            else {
                continue;
            };
            if first.bits != v.bits
                || !matches!(v.bits, 32 | 64 | 128)
                || self.place(left, v.bits).is_some() != self.place(right, v.bits).is_some()
            {
                continue;
            }
            let slot = |t: &Term| match t {
                Term::Value(id, 64) => Some((*id, 0)),
                Term::Binary("+", base, off)
                    if let (Term::Value(id, 64), Term::Const(k)) = (&**base, &**off) =>
                {
                    Some((*id, *k))
                }
                _ => None,
            };
            let (Some((a, x)), Some((c, y)), Some(&load)) =
                (slot(left), slot(right), loads.get(src))
            else {
                continue;
            };
            if a == c
                && (x.checked_add(i64::from(v.bits / 8)) == Some(y)
                    || (self.place(left, v.bits).is_some()
                        && x.abs_diff(y) >= u64::from(v.bits / 8)))
                && load < pos - 1
                && pos - load <= 16
                && self.s.can_delay_read(*src, &b.steps[load + 1..pos - 1])
            {
                pairs.insert(pos);
                self.fold_reads.insert(*src);
            }
        }
        pairs
    }
}
