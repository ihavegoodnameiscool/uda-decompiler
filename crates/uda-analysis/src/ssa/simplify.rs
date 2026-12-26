//! Width-aware arithmetic identities. These only change pure expressions,
//! leaving memory reads and the order of observable instructions intact.
use super::*;

/// Recover multiply-by-constant idioms. If a product crossed a register
/// boundary it must still carry every bit consumed by this assignment.
fn factor(term: &Term, base: &Term, bits: u8, values: &[Value]) -> Option<i64> {
    let Term::Value(source, read) = base else {
        return None;
    };
    let product = if let Term::Value(id, w) = term {
        let v = &values[*id];
        if v.bits.min(*w) < bits {
            return None;
        }
        let Op::Assign(t) = &v.op else { return None };
        t
    } else {
        term
    };
    let Term::Binary(op, x, n) = product else {
        return None;
    };
    let (Term::Value(other, view), Term::Const(n)) = (&**x, &**n) else {
        return None;
    };
    if other != source || (view != read && (*view).min(*read) < bits) {
        return None;
    }
    match *op {
        "<<" if (1..=12).contains(n) => Some(1 << n),
        "*" if (2..=4096).contains(n) => Some(*n),
        _ => None,
    }
}

impl Ssa {
    pub(super) fn simplify_products(&mut self) {
        for id in 0..self.values.len() {
            let v = &self.values[id];
            if !matches!(v.bits, 32 | 64) {
                continue;
            }
            let Op::Assign(Term::Binary(op @ ("+" | "-"), a, b)) = &v.op else {
                continue;
            };
            let (base, k) = if let Some(n) = factor(a, b, v.bits, &self.values) {
                (b, if *op == "+" { n + 1 } else { n - 1 })
            } else if *op == "+"
                && let Some(n) = factor(b, a, v.bits, &self.values)
            {
                (a, n + 1)
            } else {
                continue;
            };
            self.values[id].op =
                Op::Assign(Term::Binary("*", base.clone(), Box::new(Term::Const(k))));
        }
    }
}

// Fold register-sized offsets without moving or duplicating a memory read.
// A 32-bit intermediate zero-extends on ARM64 and must survive a wider use.
impl Ssa {
    pub(super) fn combine_offsets(&mut self) {
        let mut uses = vec![0usize; self.values.len()];
        for v in &self.values {
            v.op.visit(&mut |id, _| uses[id] += 1);
        }
        for b in &self.blocks {
            b.exit.visit(&mut |id, _| uses[id] += 1);
        }
        let frame = |v: &Value| {
            matches!(
                v.location.as_str(),
                "sp" | "x29" | "rsp" | "rbp" | "slot_buffer"
            )
        };
        for id in 0..self.values.len() {
            let v = &self.values[id];
            if !matches!(v.bits, 32 | 64) {
                continue;
            }
            let Op::Assign(Term::Binary(op @ ("+" | "-"), a, b)) = &v.op else {
                continue;
            };
            let (Term::Value(prev, width), Term::Const(right)) = (&**a, &**b) else {
                continue;
            };
            let prior = &self.values[*prev];
            if uses[*prev] != 1
                || frame(prior)
                || frame(v)
                || *width != v.bits
                || prior.bits != v.bits
            {
                continue;
            }
            let Op::Assign(Term::Binary(first @ ("+" | "-"), base, k)) = &prior.op else {
                continue;
            };
            let (Term::Value(origin, w), Term::Const(left)) = (&**base, &**k) else {
                continue;
            };
            if *w != v.bits || frame(&self.values[*origin]) {
                continue;
            }
            let delta = |op: &str, n: i64| if op == "-" { n.wrapping_neg() } else { n };
            let mut total = delta(first, *left).wrapping_add(delta(op, *right));
            if v.bits == 32 {
                total = total as i32 as i64
            }
            self.values[id].op = Op::Assign(if total == 0 {
                (**base).clone()
            } else {
                Term::Binary("+", base.clone(), Box::new(Term::Const(total)))
            });
        }
    }
}

impl Ssa {
    // Expose a separately computed byte stride to the array and pointer
    // passes. Never move a load, cross a block, or erase a 32-bit wrap.
    pub(super) fn combine_indices(&mut self) -> bool {
        let mut uses = vec![0usize; self.values.len()];
        for v in &self.values {
            v.op.visit(&mut |i, _| uses[i] += 1);
        }
        for b in &self.blocks {
            b.exit.visit(&mut |i, _| uses[i] += 1);
        }
        let mut changed = false;
        for b in &self.blocks {
            let mut scales = BTreeMap::new();
            for &id in &b.steps {
                let v = &self.values[id];
                if v.bits != 64 {
                    continue;
                }
                let Op::Assign(Term::Binary(op, a, k)) = &v.op else {
                    continue;
                };
                if uses[id] == 1
                    && matches!(**a, Term::Value(_, 64))
                    && matches!(
                        (*op, &**k),
                        ("<<", Term::Const(1..=12)) | ("*", Term::Const(2..=4096))
                    )
                {
                    scales.insert(id, Term::Binary(op, a.clone(), k.clone()));
                } else if *op == "+"
                    && let (Term::Value(_, 64), Term::Value(index, 64)) = (&**a, &**k)
                    && let Some(scale) = scales.get(index)
                {
                    self.values[id].op =
                        Op::Assign(Term::Binary("+", a.clone(), Box::new(scale.clone())));
                    changed = true;
                }
            }
        }
        changed
    }
}
