//! Monotone stacks with a persistent key base and a volatile depth.
//! Follow exact copies of the logical depth across calls and private spills.
//! All paths reaching an access must establish the same bound.
use super::*;

#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct State {
    copies: BTreeSet<String>,
    saved: bool,
    small: bool,
    multiple: bool,
    pushed: bool,
    key_base: bool,
    payload: bool,
    bounded: bool,
    saved_key: bool,
    ordered: bool,
}

pub(super) fn prove(g: &Graph, code: &BTreeMap<u64, Inst>) -> Option<Vec<(u64, String)>> {
    let mut push = None;
    let mut pop = None;
    let mut stores = vec![];
    let mut bases = BTreeMap::new();
    for b in &g.blocks {
        let seq = b
            .instructions
            .iter()
            .map(|i| &code[&i.address])
            .collect::<Vec<_>>();
        for (n, i) in seq.iter().enumerate() {
            if let Some((r, k)) = base(i) {
                bases.entry(r).or_insert_with(BTreeSet::new).insert(k);
            }
            for e in &i.effects {
                match e {
                    Effect::Store(_, _, v) if references(v, "slot_buffer") => return None,
                    Effect::Set(_, _, v)
                        if references(v, "slot_buffer")
                            && base(i).is_none()
                            && !matches!(v,Expr::Unary(op,p) if op.starts_with("load") && offset(p,"slot_buffer").is_some()) =>
                    {
                        return None;
                    }
                    Effect::Store(w, p, v) if references(p, "slot_buffer") => {
                        let k = offset(p, "slot_buffer")?;
                        stores.push((k, k.checked_add(i64::from(w.div_ceil(8)))?, v));
                    }
                    Effect::Store(8, Expr::Binary("+", a, b), Expr::Reg(key, 32)) => {
                        let (Expr::Reg(keys, 64), Expr::Reg(d, 64)) = (&**a, &**b) else {
                            return None;
                        };
                        let [.., setup, word] = &seq[..n] else {
                            return None;
                        };
                        let (tmp, data) = base(setup)?;
                        let [Effect::Store(64, p, _)] = word.effects.as_slice() else {
                            return None;
                        };
                        if push.is_some() || index(p, tmp, true)? != d || i.effects.len() != 1 {
                            return None;
                        }
                        push = Some((keys, d, key, tmp, data, word.address, i.address));
                    }
                    Effect::Ordered(..) | Effect::Opaque => return None,
                    _ => {}
                }
            }
        }
        if let [.., sub, load, cmp, br] = seq.as_slice()
            && let [Effect::Set(prev, 64, Expr::Binary("-", a, k))] = sub.effects.as_slice()
            && **k == Expr::Imm(1)
            && let Expr::Reg(d, 64) = &**a
            && let [Effect::Set(dst, 32, Expr::Unary(op, p))] = load.effects.as_slice()
            && op == "load8"
            && let Expr::Binary("+", base_reg, idx) = &**p
            && let Expr::Reg(keys, 64) = &**base_reg
            && matches!(&**idx,Expr::Reg(r,64) if r==prev)
            && let [Effect::Compare(Expr::Reg(x, 32), Expr::Reg(key, 32), 32)] =
                cmp.effects.as_slice()
            && dst == x
            && matches!(br.flow,Flow::If(Expr::Condition("u<"),to) if to!=br.next)
        {
            if pop.is_some() {
                return None;
            }
            pop = Some((
                keys,
                d,
                key,
                prev,
                dst,
                sub.address,
                load.address,
                br.address,
                br.next,
            ));
        }
    }
    let (keys, d, key, tmp, data, word_store, byte_store) = push?;
    let (r, t, k, prev, dst, sub, byte_load, guard, fall) = pop?;
    if (keys, d, key) != (r, t, k)
        || !Abi::Arm64.preserved(keys)
        || !Abi::Arm64.preserved(prev)
        || BTreeSet::from([keys.as_str(), d, key, prev, tmp]).len() != 5
        || dst.as_str() != tmp
        || bases.len() != 2
        || bases.get(tmp)?.len() != 1
        || bases.get(keys.as_str())?.len() != 1
    {
        return None;
    }
    let start = *bases[keys.as_str()].first()?;
    if data < 0 || start.checked_add(66).is_none() || data.checked_add(66 * 8)? > start {
        return None;
    }
    // The sole pop is the fallthrough of the strict comparison. Its
    // payload uses the decremented depth before any further mutation.
    let mut pred = g.blocks.iter().filter(|b| b.successors.contains(&fall));
    if pred.next()?.instructions.last()?.address != guard || pred.next().is_some() {
        return None;
    }
    let b = &g.blocks[g.blocks.binary_search_by_key(&fall, |b| b.address).ok()?];
    let [mv, setup, load, ..] = b.instructions.as_slice() else {
        return None;
    };
    let [Effect::Set(to, 64, Expr::Reg(src, 64))] = code[&mv.address].effects.as_slice() else {
        return None;
    };
    let [Effect::Set(out, 64, Expr::Unary(op, p))] = code[&load.address].effects.as_slice() else {
        return None;
    };
    if to != d
        || src != prev
        || base(&code[&setup.address]) != Some((tmp, data))
        || out != tmp
        || op != "load64"
        || index(p, tmp, true)? != prev
    {
        return None;
    }
    // A store may share a source register with unrelated earlier stores.
    // Require a matching reload and exclusive ownership of all eight bytes.
    let slot = |r: &str| -> Option<i64> {
        let reloads = code
            .values()
            .flat_map(|i| &i.effects)
            .filter_map(|e| {
                if let Effect::Set(t, 64, Expr::Unary(op, p)) = e
                    && t == r
                    && op == "load64"
                {
                    offset(p, "slot_buffer")
                } else {
                    None
                }
            })
            .collect::<BTreeSet<_>>();
        let &(a, b, _) = stores
            .iter()
            .filter(|(_, _, v)| matches!(v,Expr::Reg(x,64) if x==r))
            .find(|(n, _, _)| reloads.contains(n))?;
        (a >= 0
            && b <= data
            && b - a == 8
            && stores.iter().filter(|(l, h, _)| *l < b && a < *h).count() == 1)
            .then_some(a)
    };
    let depth_slot = slot(d)?;
    let key_slot = slot(key)?;
    if stores.iter().any(|&(a, b, _)| b > data && a < start + 66) {
        return None;
    }
    // A depth change kills every old copy, including a spill. Only an
    // adjacent strict comparison or a depth below two permits a push.
    // Keep path states separate so a reload on one arm cannot supply
    // another arm. Exhausting the work budget rejects the proof.
    let mut work = VecDeque::from([(g.function.address, State::default())]);
    let mut seen = BTreeSet::new();
    let mut fuel = g.count().saturating_mul(64).min(65536);
    let mut covered = BTreeSet::new();
    while let Some((pc, mut s)) = work.pop_front() {
        if !seen.insert((pc, s.clone())) {
            continue;
        }
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        fuel = fuel.checked_sub(b.instructions.len())?;

        for inst in &b.instructions {
            let i = &code[&inst.address];
            if s.pushed && (i.address == sub || i.address == guard) {
                return None;
            }
            if i.address == sub && (!s.multiple || !s.copies.contains(d)) {
                return None;
            }
            if i.address == word_store
                && (!s.copies.contains(d)
                    || !s.key_base
                    || !s.bounded
                    || !(s.small || s.ordered)
                    || s.pushed)
            {
                return None;
            }
            if i.address == byte_load && !s.key_base {
                return None;
            }
            if i.address == byte_store {
                s.pushed = true;
                s.ordered = false;
            }
            if [byte_load, word_store, byte_store, load.address].contains(&i.address) {
                covered.insert(i.address);
            }
            for e in &i.effects {
                let alias =
                    |v: &Expr| s.key_base && references(v, keys) || s.payload && references(v, tmp);
                match e {
                    Effect::Store(_, p, v) => {
                        if alias(v) || alias(p) && ![word_store, byte_store].contains(&i.address) {
                            return None;
                        }
                        match offset(p, "slot_buffer") {
                            Some(n) if n == depth_slot => s.saved = s.copies.contains(d),
                            Some(n) if n == key_slot => s.saved_key = s.bounded,
                            _ => {}
                        }
                    }
                    Effect::Set(r, w, v) => {
                        if alias(v) && ![byte_load, load.address].contains(&i.address) {
                            return None;
                        }
                        if r == keys {
                            s.key_base = base(i).is_some();
                        }
                        if r == tmp {
                            s.payload = base(i).is_some();
                        }
                        if r == key {
                            s.ordered = false;
                            s.bounded = match v {
                                Expr::Imm(0..=64) => true,
                                Expr::Unary(op, _) if matches!(op.as_str(), "clz32" | "clz64") => {
                                    true
                                }
                                Expr::Unary(op, p)
                                    if op == "load64"
                                        && offset(p, "slot_buffer") == Some(key_slot) =>
                                {
                                    s.saved_key
                                }
                                _ => false,
                            };
                        }
                        let copy = *w == 64
                            && match v {
                                Expr::Reg(x, 64) => s.copies.contains(x),
                                Expr::Unary(op, p)
                                    if op == "load64"
                                        && offset(p, "slot_buffer") == Some(depth_slot) =>
                                {
                                    s.saved
                                }
                                _ => false,
                            };
                        if r == d && !copy {
                            let reset = matches!(v, Expr::Imm(0 | 1));
                            let inc = s.pushed
                                && s.copies.contains(d)
                                && *w == 64
                                && offset(v, d) == Some(1);
                            if !reset && !inc && i.address != mv.address {
                                return None;
                            }
                            s.copies.clear();
                            s.saved = false;
                            s.small = reset;
                            s.multiple = false;
                            s.pushed = false;
                            s.ordered = false;
                            if i.address == mv.address {
                                s.copies.insert(prev.clone());
                            }
                        }
                        s.copies.remove(r);
                        if r == d || copy {
                            s.copies.insert(r.clone());
                        }
                    }
                    _ => {}
                }
            }
            if matches!(i.flow, Flow::Call(_)) {
                s.copies.retain(|r| Abi::Arm64.preserved(r));
                if s.payload {
                    return None;
                }
                if !Abi::Arm64.preserved(key) {
                    s.bounded = false;
                    s.ordered = false;
                }
            }
        }
        for &to in &b.successors {
            let mut next = s.clone();
            if let [.., cmp, br] = b.instructions.as_slice()
                && let Flow::If(Expr::Condition(cc), target) = br.flow
                && target != br.next
            {
                if br.address == guard && to == target {
                    next.ordered = true;
                }
                if let [Effect::Compare(Expr::Reg(r, 64), Expr::Imm(n), 64)] =
                    cmp.effects.as_slice()
                    && s.copies.contains(r)
                {
                    let high = match (cc, *n) {
                        ("u>=", 2) | ("u>", 1) => Some(to == target),
                        ("u<", 2) | ("u<=", 1) => Some(to != target),
                        _ => None,
                    };
                    if let Some(high) = high {
                        next.multiple = high;
                        next.small = !high;
                    }
                }
            }
            work.push_back((to, next));
        }
    }
    (covered.len() == 4).then(|| {
        vec![
            (byte_load, prev.clone()),
            (load.address, prev.clone()),
            (word_store, d.clone()),
            (byte_store, d.clone()),
        ]
    })
}
