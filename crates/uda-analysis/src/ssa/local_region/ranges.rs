//! Unsigned index intervals. A missing fact is the entire machine word.
//! Loop headers widen to unknown, then edge guards can narrow again.
use super::*;
type Span = (u64, u64);
type State = BTreeMap<String, Span>;
const TOP: Span = (0, u64::MAX);

fn narrow((lo, hi): Span, w: u8) -> Span {
    if w >= 64 {
        return (lo, hi);
    }
    let mask = (1u64 << w) - 1;
    if (lo & !mask) == (hi & !mask) {
        (lo & mask, hi & mask)
    } else {
        (0, mask)
    }
}

fn eval(e: &Expr, regs: &State) -> Span {
    let val = |x: &Expr| eval(x, regs);
    match e {
        Expr::Imm(k) => (*k as u64, *k as u64),
        Expr::Reg(r, w) => narrow(regs.get(r).copied().unwrap_or(TOP), *w),
        Expr::Unary(op, a) => match op.as_str() {
            "clz32" | "clz64" => {
                let w = if op == "clz32" { 32 } else { 64 };
                let (lo, hi) = narrow(val(a), w);
                let count = |v: u64| u64::from(v.leading_zeros()) - (64 - u64::from(w));
                (count(hi), count(lo))
            }
            "u8" => narrow(val(a), 8),
            "u16" => narrow(val(a), 16),
            "u32" => narrow(val(a), 32),
            "load8" | "load16" | "load32" => narrow(TOP, op[4..].parse().unwrap_or(64)),
            _ => TOP,
        },
        Expr::Select(_, a, b) => {
            let (l, h) = val(a);
            let (x, y) = val(b);
            (l.min(x), h.max(y))
        }
        Expr::Binary(op, a, b) => {
            let (l, h) = val(a);
            let (x, y) = val(b);
            match *op {
                "umulhi64" => {
                    let high = |a: u64, b: u64| ((u128::from(a) * u128::from(b)) >> 64) as u64;
                    (high(l, x), high(h, y))
                }
                "+" if l == h && x == y => (l.wrapping_add(x), l.wrapping_add(x)),
                "-" if l == h && x == y => (l.wrapping_sub(x), l.wrapping_sub(x)),
                "+" if h.checked_add(y).is_some() => (l + x, h + y),
                "-" if l >= y => (l - y, h - x),
                "*" if h.checked_mul(y).is_some() => (l * x, h * y),
                "<<" if y < 64 && h <= u64::MAX >> y => (l << x, h << y),
                ">>" if y < 64 => (l >> y, h >> x),
                "|" if l == h && x == y => (l | x, l | x),
                "|" => (
                    l.max(x),
                    u64::MAX.checked_shr(h.max(y).leading_zeros()).unwrap_or(0),
                ),
                "&" if l == h && x == y => (l & x, l & x),
                "&" => (0, h.min(y)),
                _ => TOP,
            }
        }
        _ => TOP,
    }
}

fn constrain(b: &Block, to: u64, s: &mut State) {
    let [.., cmp, branch] = b.instructions.as_slice() else {
        return;
    };
    let Flow::If(Expr::Condition(op), target) = &branch.flow else {
        return;
    };
    if *target == branch.next {
        return;
    }
    let [Effect::Compare(Expr::Reg(r, w), Expr::Imm(k), bits)] = cmp.effects.as_slice() else {
        return;
    };
    if w != bits || *k < 0 || !matches!(w, 32 | 64) {
        return;
    }
    let (lo, hi) = s.get(r).copied().unwrap_or(TOP);
    if *w == 32 && (hi > u32::MAX as u64 || *k > u32::MAX as i64) {
        return;
    }
    let k = *k as u64;
    let next = match (*op, to == *target) {
        ("u<", true) | ("u>=", false) if k > 0 => (lo, hi.min(k - 1)),
        ("u<=", true) | ("u>", false) => (lo, hi.min(k)),
        ("u>", true) | ("u<=", false) => (lo.max(k + 1), hi),
        ("u>=", true) | ("u<", false) => (lo.max(k), hi),
        ("==", true) | ("!=", false) => (lo.max(k), hi.min(k)),
        _ => return,
    };
    if next.0 <= next.1 {
        s.insert(r.clone(), next);
        // A saved copy can outlive the compared register across a call.
        // Walk only the uninterrupted definition chain in this block.
        let mut equal = BTreeSet::from([r.clone()]);
        let mut unavailable = BTreeSet::new();
        for inst in b.instructions[..b.instructions.len() - 2].iter().rev() {
            if !matches!(inst.flow, Flow::Next) {
                break;
            }
            // Plain stores do not break a register copy. A writeback
            // has a separate Set effect and must still stop this walk.
            if inst.effects.iter().all(|e| matches!(e, Effect::Store(..))) {
                continue;
            }
            let [Effect::Set(dst, width, v)] = inst.effects.as_slice() else {
                break;
            };
            if let Expr::Reg(src, 64) = v
                && *width == 64
                && src != dst
                && !unavailable.contains(src)
            {
                if equal.contains(src) && !unavailable.contains(dst) {
                    s.insert(dst.clone(), next);
                }
                if equal.contains(dst) {
                    equal.insert(src.clone());
                    s.insert(src.clone(), next);
                }
            }
            equal.remove(dst);
            unavailable.insert(dst.clone());
        }
    }
}

fn transfer(i: &Inst, s: &mut State) {
    for e in &i.effects {
        match e {
            Effect::Set(r, w, e) => {
                let span = narrow(eval(e, s), *w);
                if span == TOP {
                    s.remove(r);
                } else {
                    s.insert(r.clone(), span);
                }
            }
            Effect::Ordered(Some(r), _) => {
                s.remove(r);
            }
            Effect::Opaque => s.clear(),
            _ => {}
        }
    }
    if matches!(i.flow, Flow::Call(_)) {
        s.retain(|r, _| Abi::Arm64.preserved(r));
    }
}

type Displacements = BTreeMap<String, (i64, i64)>;
pub(super) struct Bounds(BTreeMap<u64, State>, BTreeMap<u64, Displacements>);
impl Bounds {
    pub(super) fn compute(g: &Graph, code: &BTreeMap<u64, Inst>) -> Option<Self> {
        let mut states = BTreeMap::from([(g.function.address, State::new())]);
        let mut work = VecDeque::from([g.function.address]);
        let mut signed = BTreeMap::new();
        let mut ranges = BTreeMap::new();
        let mut fuel = g.count().saturating_mul(16).min(16384);
        while let Some(pc) = work.pop_front() {
            let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
            fuel = fuel.checked_sub(b.instructions.len())?;
            let mut s = states[&pc].clone();
            let mut offsets = Displacements::new();
            for i in &b.instructions {
                // Keep rebased offsets local to the block. A subtraction can
                // wrap in machine arithmetic yet be a small negative index.
                signed.remove(&i.address);
                if !offsets.is_empty() {
                    signed.insert(i.address, offsets.clone());
                }
                let inst = code.get(&i.address)?;
                if let [Effect::Set(dst, w, e)] = inst.effects.as_slice() {
                    offsets.remove(dst);
                    if *w == 64
                        && let Expr::Binary("-", a, b) = e
                        && let Expr::Imm(k) = **b
                        && k >= 0
                    {
                        let (l, h) = eval(a, &s);
                        if let Ok(high) = i64::try_from(h) {
                            offsets.insert(dst.clone(), (l as i64 - k, high - k));
                        }
                    }
                } else if !inst.effects.iter().all(|e| matches!(e, Effect::Store(..))) {
                    offsets.clear();
                }
                if !matches!(inst.flow, Flow::Next) {
                    offsets.clear();
                }
                ranges.insert(i.address, s.clone());
                transfer(code.get(&i.address)?, &mut s);
            }
            for &to in &b.successors {
                let mut edge = s.clone();
                // Widen the incoming edge before applying its guard. Keep
                // values from other predecessors independent of this guard.
                if to <= pc
                    && let Some(prior) = states.get(&to)
                {
                    for (r, v) in &mut edge {
                        if let Some(old) = prior.get(r) {
                            if v.0 < old.0 {
                                v.0 = 0;
                            }
                            if v.1 > old.1 {
                                v.1 = u64::MAX;
                            }
                        }
                    }
                }
                constrain(b, to, &mut edge);
                if let Some(old) = states.get_mut(&to) {
                    let prev = old.clone();
                    old.retain(|r, v| {
                        let Some(&(lo, hi)) = edge.get(r) else {
                            return false;
                        };
                        if lo < v.0 {
                            v.0 = lo;
                        }
                        if hi > v.1 {
                            v.1 = hi;
                        }
                        *v != TOP
                    });
                    if *old == prev {
                        continue;
                    }
                } else {
                    states.insert(to, edge);
                }
                work.push_back(to);
            }
        }
        if let Some(indices) = super::ordered::prove(g, code) {
            for (pc, index) in indices {
                ranges.get_mut(&pc)?.insert(index, (0, 65));
            }
        }
        Some(Self(ranges, signed))
    }
    pub(super) fn delta(
        &self,
        pc: u64,
        e: &Expr,
        reg: &str,
        aliases: &BTreeMap<String, (i64, i64)>,
    ) -> Option<(i64, i64)> {
        let Expr::Binary("+", base, index) = e else {
            return None;
        };
        let k = offset(base, reg)?;
        if aliases.keys().any(|r| references(index, r)) {
            return None;
        }
        if let Expr::Reg(r, 64) = &**index
            && let Some(&(lo, hi)) = self.1.get(&pc).and_then(|m| m.get(r))
        {
            return Some((k.checked_add(lo)?, k.checked_add(hi)?));
        }
        let (a, b) = eval(index, self.0.get(&pc)?);
        Some((
            k.checked_add(a.try_into().ok()?)?,
            k.checked_add(b.try_into().ok()?)?,
        ))
    }
}

// Keep alternative return paths separate. Merging the residual capacity
// and the loop's remaining work independently can invent an underflow.
fn return_high(g: &Graph, capacity: u64, budget: &mut usize) -> Option<i64> {
    if g.count() > 512 || !g.warnings.is_empty() {
        return None;
    }
    // Zero and nonzero inputs often take different final stores even
    // after a copy. Preserve that correlation without assuming a value.
    let mut work = [(0, 0), (1, u64::MAX)]
        .map(|input| {
            (
                g.function.address,
                State::from([("x2".into(), (capacity, capacity)), ("x0".into(), input)]),
            )
        })
        .to_vec();
    let mut upper = None;
    while let Some((pc, mut state)) = work.pop() {
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        *budget = budget.checked_sub(b.instructions.len())?;
        let last = b.instructions.last()?;
        let mut comparison = None;
        for i in &b.instructions {
            if matches!(i.flow, Flow::Call(_)) && !i.no_return || i.indirect.is_some() {
                return None;
            }
            for e in &i.effects {
                match e {
                    Effect::Compare(a, b, 64) if i.effects.len() == 1 => {
                        comparison = Some((eval(a, &state), eval(b, &state)))
                    }
                    Effect::Set(..) | Effect::Store(..) => {}
                    _ => return None,
                }
            }
            transfer(i, &mut state);
        }
        if last.no_return {
            continue;
        }
        if matches!(last.flow, Flow::Return) {
            let hi = state.get("x0")?.1;
            if hi >= capacity {
                return None;
            }
            upper = Some(upper.unwrap_or(0).max(hi));
            continue;
        }
        if b.successors.is_empty() {
            return None;
        }
        let taken = if let Flow::If(ref cond, target) = last.flow {
            let (op, ((l, h), (x, y))) = match cond {
                Expr::Condition(op) => (*op, comparison?),
                Expr::Binary(op, a, b) => (*op, (eval(a, &state), eval(b, &state))),
                _ => return None,
            };
            let (yes, no) = match op {
                "u>" => (l > y, h <= x),
                "u>=" => (l >= y, h < x),
                "u<" => (h < x, l >= y),
                "u<=" => (h <= x, l > y),
                "==" => (l == h && l == x && x == y, h < x || y < l),
                "!=" => (h < x || y < l, l == h && l == x && x == y),
                _ => (false, false),
            };
            if yes {
                Some(target)
            } else if no {
                Some(last.next)
            } else {
                None
            }
        } else {
            None
        };
        if taken.is_some_and(|to| !b.successors.contains(&to)) {
            return None;
        }
        for &to in &b.successors {
            if taken.is_none_or(|t| t == to) {
                let mut edge = state.clone();
                constrain(b, to, &mut edge);
                work.push((to, edge));
            }
        }
    }
    upper.map(|n| n as i64)
}

// Only use the result at an actual pointer addition before X0 is
// redefined. The caller's alias pass checks the entire access width.
pub(crate) fn returned_indices(g: &Graph, nearby: &[Graph], calls: &mut [CallInputs]) {
    let mut budget = 8192;
    for site in calls {
        if site.partial || !site.convention.scalar() || !site.machine_outputs.is_empty() {
            continue;
        }
        let Some(target) = site.target else {
            continue;
        };
        let Some(n) = g
            .blocks
            .partition_point(|b| b.address <= site.address)
            .checked_sub(1)
        else {
            continue;
        };
        let block = &g.blocks[n].instructions;
        let Ok(pos) = block.binary_search_by_key(&site.address, |i| i.address) else {
            continue;
        };
        let call = &block[pos];
        if call.indirect.is_some() || !matches!(call.flow, Flow::Call(Some(_))) {
            continue;
        }
        let Some(prev) = block[..pos].last() else {
            continue;
        };
        let [Effect::Set(r, 32 | 64, Expr::Imm(cap))] = prev.effects.as_slice() else {
            continue;
        };
        if r != "x2" || !(1..=1048576).contains(cap) {
            continue;
        }
        for i in block[pos + 1..].iter().take(8) {
            if !matches!(i.flow, Flow::Next) {
                break;
            }
            if matches!(i.effects.as_slice(),[Effect::Set(_,64,Expr::Binary("+",_,idx))] if offset(idx,"x0")==Some(0))
            {
                if let Some(child) = nearby.iter().find(|g| g.function.address == target)
                    && let Some(high) = return_high(child, *cap as u64, &mut budget)
                {
                    site.result_index = Some((i.address, high));
                }
                break;
            }
            if !i
                .effects
                .iter()
                .all(|e| matches!(e,Effect::Set(dst,..) if dst!="x0"))
            {
                break;
            }
        }
    }
}
