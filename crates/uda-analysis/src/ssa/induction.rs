//! Distinguish an address recurrence from a byte offset recurrence. The
//! proof describes addresses only. It does not imply a trip count or bounds.
use super::*;

/// Require one entry and one full-width self update. A second seed or
/// another recurrence could change both the direction and the alignment.
pub(crate) fn step(s: &Ssa, phi: Id) -> Option<(Id, i64)> {
    step_for(s, phi, 64)
}

// Scalar counters also support 32-bit arithmetic. Keep pointer proofs
// on the full-width entry point.
pub(super) fn counter_step(s: &Ssa, phi: Id) -> Option<(Id, i64)> {
    // A W-register merge occupies an X-register slot in SSA. Narrow
    // only when the recovered type and the actual update agree.
    let bits = s.values[phi].ty.width().unwrap_or(s.values[phi].bits);
    step_for(s, phi, bits)
}

fn step_for(s: &Ssa, phi: Id, bits: u8) -> Option<(Id, i64)> {
    let Op::Phi(edges) = &s.values[phi].op else {
        return None;
    };
    let [a, b] = edges.as_slice() else {
        return None;
    };
    if a.predecessor == b.predecessor || !matches!(bits, 32 | 64) || s.values[phi].bits < bits {
        return None;
    }
    let mut result = None;
    for (update, seed) in [(a, b), (b, a)] {
        let v = &s.values[update.value];
        if let Op::Assign(Term::Binary(op @ ("+" | "-"), x, k)) = &v.op
            && **x == Term::Value(phi, bits)
            && v.bits == bits
            && let Term::Const(n) = **k
            && (1..=4096).contains(&n.unsigned_abs())
            && (s.values[seed.value].bits == bits
                || (bits == 32 && s.values[seed.value].ty.width() == Some(bits)))
            && update.predecessor.is_some()
        {
            if result.is_some() {
                return None;
            }
            result = Some((seed.value, if *op == "+" { n } else { -n }));
        }
    }
    result
}

fn aligned(seed: &Term, bytes: i64) -> bool {
    match seed {
        Term::Const(k) => k % bytes == 0,
        Term::Binary("&" | "*", _, k) => matches!(**k,Term::Const(m) if m%bytes==0),
        Term::Binary("<<", _, k) => {
            matches!(**k,Term::Const(n) if (i64::from(bytes.trailing_zeros())..64).contains(&n))
        }
        _ => false,
    }
}

// Check short producer chains, including a shift followed by a mask.
// Stop conservatively at another merge, a call or a large expression.
pub(crate) fn independent(s: &Ssa, id: Id, root: Id, fuel: &mut usize) -> bool {
    if id == root || *fuel == 0 {
        return false;
    }
    *fuel -= 1;
    match &s.values[id].op {
        Op::Input => true,
        Op::Assign(t) if !t.loads() => {
            let mut ok = true;
            t.visit(&mut |x, _| ok = ok && independent(s, x, root, fuel));
            ok
        }
        _ => false,
    }
}

pub(super) struct Offset {
    pub root: Id,
    pub base: Id,
    pub index: Id,
    pub bias: i64,
}

/// Match base + induction or (base +/- constant) + induction. Use the
/// low zero bits of the initial value and step, including across wrap.
pub(super) fn offset(s: &Ssa, addr: &Term, bits: u8) -> Option<Offset> {
    let Term::Binary("+", a, b) = addr else {
        return None;
    };
    if !matches!(bits, 8 | 16 | 32 | 64) {
        return None;
    }
    let bytes = i64::from(bits / 8);
    for (base, index) in [(a, b), (b, a)] {
        let (Term::Value(base, 64), Term::Value(index, 64)) = (&**base, &**index) else {
            continue;
        };
        let Some((seed, delta)) = step(s, *index) else {
            continue;
        };
        if delta.unsigned_abs() != bytes as u64 {
            continue;
        }
        let Op::Assign(init) = &s.values[seed].op else {
            continue;
        };
        if !aligned(init, bytes) {
            continue;
        }
        let (root, bias) = match &s.values[*base].op {
            Op::Input | Op::Call { .. } => (*base, 0),
            Op::Assign(Term::Binary(op @ ("+" | "-"), x, k)) if s.values[*base].bits == 64 => {
                let (Term::Value(id, 64), Term::Const(n)) = (&**x, &**k) else {
                    continue;
                };
                if n.unsigned_abs() > 4096
                    || n % bytes != 0
                    || !matches!(s.values[*id].op, Op::Input)
                {
                    continue;
                }
                (*id, if *op == "+" { *n } else { -n })
            }
            _ => continue,
        };
        if matches!(
            s.values[root].location.as_str(),
            "sp" | "x29" | "rsp" | "rbp"
        ) {
            continue;
        }
        if independent(s, seed, root, &mut 16) {
            return Some(Offset {
                root,
                base: *base,
                index: *index,
                bias,
            });
        }
    }
    None
}

/// For a cursor pointing inside a row, the printer can instead track the
/// start of the row if its only consumers are field addresses and the
/// update. Count all uses once, including exits, stores of the pointer
/// itself and calls. A second use of the update would expose the bias.
pub(crate) fn uses(s: &Ssa) -> Vec<usize> {
    let mut count = vec![0; s.values.len()];
    let mut add = |id: Id, _| count[id] += 1;
    for v in &s.values {
        v.op.visit(&mut add);
    }
    for b in &s.blocks {
        b.exit.visit(&mut add);
    }
    count
}

pub(crate) fn interior(s: &Ssa, phi: Id) -> Option<(Id, i64)> {
    let (seed, delta) = step(s, phi)?;
    let Op::Assign(Term::Binary("+", x, k)) = &s.values[seed].op else {
        return None;
    };
    let (Term::Value(base, 64), Term::Const(bias)) = (&**x, &**k) else {
        return None;
    };
    (matches!(s.values[*base].op, Op::Input) && *bias > 0 && *bias < delta.abs())
        .then_some((*base, *bias))
}
