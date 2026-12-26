//! Infer element views from the byte stride and fields used on the
//! computed pointer. Keep the underlying SSA arithmetic unchanged.
use super::*;
use ssa::{Id, Term};

pub(crate) fn indexed(s: &Ssa, t: &Term) -> Option<(Id, Term, u64)> {
    let Term::Binary("+", left, right) = t else {
        return None;
    };
    for (base, scale) in [(left, right), (right, left)] {
        let Term::Value(id, 64) = **base else {
            continue;
        };
        // A folded shift-and-mask leaves a byte offset. Keep its SSA
        // value in the subscript so we never re-evaluate its producer.
        if let Term::Value(off, 64) = **scale
            && off != id
            && s.values[off].bits == 64
            && let Op::Assign(Term::Binary("&", x, mask)) = &s.values[off].op
            && matches!(**x,Term::Value(src,64) if src!=id)
            && let Term::Const(m @ 1..=65535) = **mask
            && m.count_ones() >= 2
            && (2..=12).contains(&m.trailing_zeros())
        {
            let shift = m.trailing_zeros();
            let idx = Term::Binary(">>", scale.clone(), Box::new(Term::Const(shift.into())));
            return Some((id, idx, 1u64 << shift));
        }
        let Term::Binary(op, index, k) = &**scale else {
            continue;
        };
        let Term::Const(n) = **k else { continue };
        let stride = match *op {
            "<<" if (2..=12).contains(&n) => 1u64 << n,
            "*" if (4..=4096).contains(&n) => n as u64,
            _ => continue,
        };
        if matches!(**index, Term::Value(x, 64) if x!=id) {
            return Some((id, index.as_ref().clone(), stride));
        }
    }
    None
}

#[derive(Default)]
struct Array {
    stride: u64,
    layout: Layout,
    elements: Vec<Id>,
    row_evidence: bool,
}

pub(super) fn recover(s: &mut Ssa) {
    let mut arrays = BTreeMap::<Id, Array>::new();
    let mut owners = BTreeMap::new();
    let mut interior = BTreeMap::new();
    let mut uses = None;
    for (id, v) in s.values.iter().enumerate() {
        let (base, stride, row_evidence) = match &v.op {
            Op::Assign(t) => {
                let Some((base, index, stride)) = indexed(s, t) else {
                    continue;
                };
                let row_evidence = match index {
                    Term::Binary(">>", ..) => true,
                    Term::Value(i, 64) => {
                        matches!(&s.values[i].op,Op::Assign(Term::Binary("&",_,k)) if matches!(**k,Term::Const(1..=65535)))
                            && ssa::induction::independent(s, i, base, &mut 16)
                    }
                    _ => false,
                };
                (base, stride, row_evidence)
            }
            Op::Phi(_) => {
                let Some((seed, step)) = ssa::induction::step(s, id) else {
                    continue;
                };
                if step.unsigned_abs() < 4 {
                    continue;
                }
                let seed = if let Some((root, bias)) = ssa::induction::interior(s, id) {
                    let count = uses.get_or_insert_with(|| ssa::induction::uses(s));
                    let Op::Phi(edges) = &v.op else {
                        unreachable!()
                    };
                    if edges.iter().any(|e| count[e.value] != 1) {
                        continue;
                    }
                    interior.insert(id, (bias, 1usize));
                    root
                } else if matches!(s.values[seed].op, Op::Input | Op::Call { .. }) {
                    seed
                } else {
                    continue;
                };
                // The loop advances an actual pointer by a whole record.
                // A literal seed is a counter and cannot be the array base.
                (seed, step.unsigned_abs(), true)
            }
            _ => continue,
        };
        let src = &s.values[base];
        if !matches!(
            &src.op,
            Op::Input | Op::Call { .. } | Op::Assign(Term::Unary(..))
        ) || [base, id].iter().any(|&i| {
            let v = &s.values[i];
            v.bits != 64
                || !matches!(v.ty, Type::Bits(64) | Type::Pointer { .. } | Type::Unknown)
                || s.records.contains_key(&i)
                || matches!(v.location.as_str(), "sp" | "x29")
        }) {
            continue;
        }
        let a = arrays.entry(base).or_default();
        a.layout.conflict |= a.stride != 0 && stride != a.stride;
        a.stride = stride;
        // Equal-sized fields need independent evidence for a row.
        a.row_evidence = row_evidence && (a.elements.is_empty() || a.row_evidence);
        a.elements.push(id);
        owners.insert(id, base);
    }
    if arrays.is_empty() {
        return;
    }
    for v in &s.values {
        let (addr, bits, read) = match &v.op {
            Op::Assign(Term::Unary(op, p)) => {
                let Some(bits) = op.strip_prefix("load").and_then(|n| n.parse::<u8>().ok()) else {
                    continue;
                };
                (p.as_ref(), bits, true)
            }
            Op::Store { address, .. } => (address, v.bits, false),
            _ => continue,
        };
        let (id, off) = match addr {
            Term::Value(id, 64) => (*id, 0),
            Term::Binary("+", a, b) => {
                let (Term::Value(id, 64), Term::Const(k)) = (&**a, &**b) else {
                    continue;
                };
                (*id, *k)
            }
            _ => continue,
        };
        let off = if let Some((bias, seen)) = interior.get_mut(&id) {
            *seen += 1;
            off.saturating_add(*bias)
        } else {
            off
        } as u64;
        let base = owners.get(&id).copied().unwrap_or(id);
        let Some(a) = arrays.get_mut(&base) else {
            continue;
        };
        if off.saturating_add(u64::from(bits.div_ceil(8))) > a.stride
            || !matches!(bits, 8 | 16 | 32 | 64)
        {
            a.layout.conflict = true;
        } else if base != id {
            a.layout.observe(off, bits, read, !read);
        } else {
            // Fixed indexing on the original pointer can describe a header.
            a.layout.conflict = true;
        }
    }
    for (base, a) in arrays {
        if let Some(count) = &uses
            && a.elements.iter().any(|id| {
                interior
                    .get(id)
                    .is_some_and(|(_, seen)| *seen != count[*id])
            })
        {
            continue;
        }
        let aligned = a.layout.fields.values().all(|f| {
            let bytes = u64::from(f.bits / 8);
            f.offset % bytes == 0 && a.stride % bytes == 0
        });
        let uniform_ok = aligned && (a.row_evidence || a.layout.fields.len() >= 3);
        let Some(mut r) = a.layout.record_view(None, None, false, uniform_ok) else {
            continue;
        };
        r.stride = Some(a.stride);
        r.name.push_str(&format!("_s{:x}", a.stride));
        for id in a.elements.into_iter().chain([base]) {
            s.values[id].ty = Type::Pointer { access_bits: None };
            s.records.insert(id, r.clone());
        }
    }
}
