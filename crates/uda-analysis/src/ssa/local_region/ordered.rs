//! A monotone stack of byte keys, with a parallel eight-byte payload.
//! Slot zero is a sentinel. For every live key at j >= 1, key[j] >= j-1.
//! A push at depth d >= 2 requires key[d-1] < incoming <= 64, so the
//! push index is at most 65. A pop never changes the retained prefix.
use super::*;
mod split;

fn base(i: &Inst) -> Option<(&str, i64)> {
    let [Effect::Set(r, 64, e)] = i.effects.as_slice() else {
        return None;
    };
    Some((r, offset(e, "slot_buffer")?))
}
fn index<'a>(p: &'a Expr, r: &str, scaled: bool) -> Option<&'a str> {
    let Expr::Binary("+", a, b) = p else {
        return None;
    };
    if offset(a, r) != Some(0) {
        return None;
    }
    let idx = if scaled {
        let Expr::Binary("<<", v, n) = &**b else {
            return None;
        };
        if **n != Expr::Imm(3) {
            return None;
        }
        &**v
    } else {
        &**b
    };
    let Expr::Reg(id, 64) = idx else { return None };
    Some(id)
}
#[derive(Default, Copy, Clone, PartialEq)]
struct Proof {
    initialized: bool,
    small: bool,
    multiple: bool,
    same: bool,
    ordered: bool,
    bounded: bool,
    spilled: bool,
    pushed: bool,
    base_live: bool,
}
impl Proof {
    fn meet(&mut self, r: Self) -> bool {
        let old = *self;
        self.initialized &= r.initialized;
        self.small &= r.small;
        self.multiple &= r.multiple;
        self.same &= r.same;
        self.ordered &= r.ordered;
        self.bounded &= r.bounded;
        self.spilled &= r.spilled;
        self.pushed &= r.pushed;
        self.base_live |= r.base_live;
        *self != old
    }
}

pub(super) fn prove(g: &Graph, code: &BTreeMap<u64, Inst>) -> Option<Vec<(u64, String)>> {
    if let Some(proof) = split::prove(g, code) {
        return Some(proof);
    }
    let mut push = None;
    let mut pop = None;
    let mut materialized = 0;
    let mut spill = None;
    let mut direct = vec![];
    for b in &g.blocks {
        let seq = b
            .instructions
            .iter()
            .map(|i| &code[&i.address])
            .collect::<Vec<_>>();
        for (n, i) in seq.iter().enumerate() {
            if base(i).is_some() {
                materialized += 1;
            }
            for e in &i.effects {
                match e {
                    Effect::Store(w, p, v) if references(p, "slot_buffer") => {
                        let k = offset(p, "slot_buffer")?;
                        direct.push((k, k.checked_add(i64::from(w.div_ceil(8)))?, *w, v));
                    }
                    Effect::Store(8, p, Expr::Reg(key, 32)) if !references(p, "slot_buffer") => {
                        if n < 3 || push.is_some() || i.effects.len() != 1 {
                            return None;
                        }
                        let (tmp, keys) = base(seq[n - 1])?;
                        let depth = index(p, tmp, false)?;
                        let (r, data) = base(seq[n - 3])?;
                        let [Effect::Store(64, q, _)] = seq[n - 2].effects.as_slice() else {
                            return None;
                        };
                        if r != tmp
                            || index(q, r, true)? != depth
                            || data.checked_add(66 * 8)? > keys
                        {
                            return None;
                        }
                        push = Some((
                            key.as_str(),
                            depth,
                            keys,
                            data,
                            seq[n - 2].address,
                            i.address,
                            tmp,
                        ));
                    }
                    Effect::Set(dst, 32, Expr::Unary(op, p))
                        if op == "load8" && n >= 2 && base(seq[n - 1]).is_some() =>
                    {
                        let (r, keys) = base(seq[n - 1])?;
                        let prev = index(p, r, false)?;
                        let [Effect::Set(t, 64, Expr::Binary("-", a, k))] =
                            seq[n - 2].effects.as_slice()
                        else {
                            return None;
                        };
                        let Expr::Reg(depth, 64) = &**a else {
                            return None;
                        };
                        let [cmp, br] = &seq[n + 1..] else {
                            return None;
                        };
                        let [Effect::Compare(Expr::Reg(x, 32), Expr::Reg(key, 32), 32)] =
                            cmp.effects.as_slice()
                        else {
                            return None;
                        };
                        if i.effects.len() != 1
                            || **k != Expr::Imm(1)
                            || t != prev
                            || dst != x
                            || dst != r
                            || pop.is_some()
                            || !matches!(br.flow, Flow::If(Expr::Condition("u<"), _))
                        {
                            return None;
                        }
                        pop = Some((
                            key.as_str(),
                            depth.as_str(),
                            keys,
                            prev,
                            seq[n - 2].address,
                            i.address,
                            br.address,
                        ));
                    }
                    Effect::Ordered(..) | Effect::Opaque => return None,
                    _ => {}
                }
            }
        }
    }
    let (key, d, keys, data, word_store, byte_store, tmp) = push?;
    let (other, depth, k, prev, sub, byte_load, guard) = pop?;
    if (key, d, keys) != (other, depth, k)
        || materialized != 4
        || !matches!(
            tmp,
            "x8" | "x9" | "x10" | "x11" | "x12" | "x13" | "x14" | "x15" | "x16" | "x17"
        )
        || !Abi::Arm64.preserved(d)
        || !Abi::Arm64.preserved(prev)
        || BTreeSet::from([d, prev, tmp, key]).len() != 4
    {
        return None;
    }
    for &(start, end, w, v) in &direct {
        if end > data && start < keys.checked_add(66)? {
            return None;
        }
        if w == 64 && matches!(v,Expr::Reg(r,64) if r==key) && start < data {
            spill = Some(start);
        }
    }
    let slot = spill?;
    if direct
        .iter()
        .filter(|(lo, hi, _, _)| *lo < slot + 8 && *hi > slot)
        .count()
        != 1
    {
        return None;
    }
    let mut entry = BTreeMap::from([(g.function.address, Proof::default())]);
    let mut work = VecDeque::from([g.function.address]);
    let mut fuel = 12 * g.count();
    let mut word_load = None;
    while let Some(pc) = work.pop_front() {
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        let mut s = entry[&pc];
        fuel = fuel.checked_sub(b.instructions.len())?;
        let seq = b
            .instructions
            .iter()
            .map(|i| &code[&i.address])
            .collect::<Vec<_>>();
        for (n, i) in seq.iter().enumerate() {
            // No other operation may write through an alias of the two
            // arrays, or expose their base to a call.
            if s.base_live && matches!(i.flow, Flow::Call(_) | Flow::Tail(_)) {
                return None;
            }
            if i.address == word_store
                && (s.pushed || !(s.initialized && (s.small || s.ordered) && s.bounded))
            {
                return None;
            }
            if i.address == byte_store {
                s.pushed = true;
                s.ordered = false;
            }
            for effect in &i.effects {
                if s.base_live {
                    match effect {
                        Effect::Set(_, _, v)
                            if references(v, tmp)
                                && i.address != byte_load
                                && !matches!(v,Expr::Unary(op,p) if op=="load64" && index(p,tmp,true)==Some(prev)) =>
                        {
                            return None;
                        }
                        Effect::Store(_, p, v)
                            if references(v, tmp)
                                || (references(p, tmp)
                                    && i.address != word_store
                                    && i.address != byte_store) =>
                        {
                            return None;
                        }
                        _ => {}
                    }
                }
                if let Effect::Set(r, _, _) = effect
                    && r == tmp
                {
                    s.base_live = base(i).is_some();
                }
                match effect {
                    Effect::Set(r, w, v) if r == d => {
                        let popped = matches!(v,Expr::Reg(t,64) if t==prev)
                            && *w == 64
                            && n == 0
                            && seq.get(1).and_then(|i| base(i)) == Some((tmp, data));
                        if popped {
                            // Only the failed comparison can enter the pop.
                            let mut incoming =
                                g.blocks.iter().filter(|p| p.successors.contains(&pc));
                            let pred = incoming.next()?.instructions.last()?;
                            if pred.address != guard || pred.next != pc || incoming.next().is_some()
                            {
                                return None;
                            }
                        } else if !matches!(v, Expr::Imm(0 | 1))
                            && !(s.pushed && *w == 64 && offset(v, d) == Some(1))
                        {
                            return None;
                        }
                        s.initialized = true;
                        s.multiple = false;
                        s.small = matches!(v, Expr::Imm(0 | 1));
                        s.ordered = s.small;
                        s.pushed = false;
                        s.same = popped;
                    }
                    Effect::Set(r, _, _) if r == prev => {
                        if i.address != sub || !s.initialized || !s.multiple {
                            return None;
                        }
                        s.same = false;
                    }
                    Effect::Set(r, _, v) if r == key => {
                        s.ordered = s.small;
                        s.bounded = match v {
                            Expr::Imm(0..=64) => true,
                            Expr::Unary(op, _) if op == "clz64" || op == "clz32" => true,
                            Expr::Unary(op, p)
                                if op == "load64" && offset(p, "slot_buffer") == Some(slot) =>
                            {
                                s.spilled
                            }
                            _ => false,
                        };
                    }
                    Effect::Store(64, p, _) if offset(p, "slot_buffer") == Some(slot) => {
                        s.spilled = s.bounded
                    }
                    Effect::Set(_, 64, Expr::Unary(op, p))
                        if op == "load64" && index(p, tmp, true) == Some(prev) =>
                    {
                        if n == 0 || base(seq[n - 1]) != Some((tmp, data)) || !s.same {
                            return None;
                        }
                        word_load = Some(i.address);
                    }
                    _ => {}
                }
            }
            if matches!(i.flow, Flow::Call(_)) && !Abi::Arm64.preserved(key) {
                s.bounded = false;
                s.ordered = s.small;
            }
        }
        for &to in &b.successors {
            let mut edge = s;
            if let [.., cmp, br] = &seq[..]
                && let Flow::If(Expr::Condition(cc), target) = br.flow
                && target != br.next
            {
                if br.address == guard && to == target {
                    edge.ordered = true;
                }
                if let [Effect::Compare(Expr::Reg(r, 64), Expr::Imm(n), 64)] =
                    cmp.effects.as_slice()
                {
                    let high = match (cc, *n) {
                        ("u>=", 2) | ("u>", 1) => Some(to == target),
                        ("u<", 2) | ("u<=", 1) => Some(to != target),
                        _ => None,
                    };
                    if let Some(high) = high
                        && (r == d || (r == prev && s.same))
                    {
                        edge.multiple = high;
                        edge.small = !high;
                        edge.ordered |= !high;
                    }
                }
            }
            if let Some(old) = entry.get_mut(&to) {
                if !old.meet(edge) {
                    continue;
                }
            } else {
                entry.insert(to, edge);
            }
            work.push_back(to);
        }
    }
    Some(vec![
        (byte_load, prev.into()),
        (word_load?, prev.into()),
        (word_store, d.into()),
        (byte_store, d.into()),
    ])
}
