//! Move a pure latch assignment before an equality test when the old
//! induction value is dead on the exit. SSA and its edge copies stay intact.
use super::*;

impl Printer<'_> {
    pub(super) fn post_test(&self, b: &SsaBlock) -> Option<String> {
        let Exit::Branch(test, yes, no) = &b.exit else {
            return None;
        };
        if (*yes == b.address) == (*no == b.address) {
            return None;
        }
        let test = match test {
            Term::Value(i, _) if self.inline.contains(i) && self.uses[*i] == 1 => {
                let Op::Assign(t) = &self.s.values[*i].op else {
                    return None;
                };
                t
            }
            t => t,
        };
        let Term::Compare(op @ ("==" | "!="), width @ (32 | 64), a, k) = test else {
            return None;
        };
        let (Term::Value(phi, w), Term::Const(bound)) = (&**a, &**k) else {
            return None;
        };
        if width != w || Some(*width) != self.s.values[*phi].ty.width() || !b.phis.contains(phi) {
            return None;
        }
        let (_, delta) = induction::counter_step(self.s, *phi)?;
        let name = &self.names[*phi];
        let pairs = self.copy_pairs(b, Some(b.address))?;
        if pairs.len() > 8 || !pairs.iter().any(|&(dst, _)| dst == *phi) {
            return None;
        }
        // Moving a parallel assignment across the test requires proof
        // for every destination. Only independent, pure steps qualify.
        for (dst, next) in pairs {
            let v = &self.s.values[dst];
            induction::counter_step(self.s, dst)?;
            if !self.inline.contains(&next)
                || !b.steps.contains(&next)
                || !matches!(v.ty,Type::Bits(n)|Type::Unsigned(n) if n==self.s.values[next].bits)
                || !matches!(&self.s.values[next].op,Op::Assign(Term::Binary("+"|"-",x,_)) if **x==Term::Value(dst,self.s.values[next].bits))
                || self
                    .names
                    .iter()
                    .enumerate()
                    .any(|(i, n)| i != dst && n == &self.names[dst])
            {
                return None;
            }
            let mut here = 0;
            let mut count = |i: Id, _| here += usize::from(i == dst);
            for &id in &b.steps {
                self.s.values[id].op.visit(&mut count);
            }
            b.exit.visit(&mut count);
            if here != self.uses[dst] {
                return None;
            }
        }
        // Addition modulo the register width preserves equality, not order.
        let limit = bound.wrapping_add(delta) as u64;
        let limit = if *width == 32 {
            limit & 0xffff_ffff
        } else {
            limit
        };
        let limit = if limit > 4096 {
            format!("{limit:#x}")
        } else {
            limit.to_string()
        };
        Some(format!("({name} {op} {limit})"))
    }
}
