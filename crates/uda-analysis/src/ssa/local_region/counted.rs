//! Bound a short countdown loop without coalescing the pointer from
//! iteration N with the pointer from iteration N+1. All early exits remain.
use super::*;

pub(super) struct Loop {
    head: u64,
    latch: u64,
    trips: u8,
}

impl Loop {
    pub(super) fn next(&self, pc: u64, to: u64, iteration: u8) -> Option<u8> {
        if pc == self.latch && to == self.head {
            return (iteration + 1 < self.trips).then_some(iteration + 1);
        }
        Some(if (self.head..=self.latch).contains(&to) {
            iteration
        } else {
            0
        })
    }
}

// Evaluate only exact definitions in a straight-line prefix. An unrelated
// write can be skipped, an unknown definition or a call ends the proof.
fn constant(code: &[Inst], reg: &str, depth: u8) -> Option<u64> {
    let depth = depth.checked_sub(1)?;
    for (pos, i) in code.iter().enumerate().rev() {
        if !matches!(i.flow, Flow::Next | Flow::Jump(_)) {
            return None;
        }
        for effect in &i.effects {
            let Effect::Set(dst, width, v) = effect else {
                if matches!(effect, Effect::Opaque | Effect::Ordered(..)) {
                    return None;
                }
                continue;
            };
            if dst != reg {
                continue;
            }
            if i.effects.len() != 1 {
                return None;
            }
            let value = match v {
                Expr::Imm(k) => *k as u64,
                Expr::Binary(op, a, b) => {
                    let (Expr::Reg(src, 64), Expr::Imm(k)) = (&**a, &**b) else {
                        return None;
                    };
                    let x = constant(&code[..pos], src, depth)?;
                    match *op {
                        "<<" if (0..64).contains(k) => x << *k,
                        "-" => x.wrapping_sub(*k as u64),
                        _ => return None,
                    }
                }
                _ => return None,
            };
            return match width {
                64 => Some(value),
                32 => Some(value as u32 as u64),
                _ => None,
            };
        }
    }
    None
}

pub(super) fn find(g: &Graph) -> Option<Loop> {
    if g.count() > 1024 {
        return None;
    }
    g.blocks.iter().enumerate().find_map(|(end, latch)| {
        let [.., step, test, branch] = latch.instructions.as_slice() else {
            return None;
        };
        let Flow::If(Expr::Condition("!="), head) = branch.flow else {
            return None;
        };
        if head > latch.address || head == g.function.address || !branch.effects.is_empty() {
            return None;
        }
        let [Effect::ZeroTest(Expr::Binary("+", a, b), 64)] = test.effects.as_slice() else {
            return None;
        };
        let (Expr::Reg(limit, 64), Expr::Reg(counter, 64)) = (&**a, &**b) else {
            return None;
        };
        let [Effect::Set(dst, 64, Expr::Binary("-", x, y))] = step.effects.as_slice() else {
            return None;
        };
        let Expr::Imm(stride) = **y else {
            return None;
        };
        if stride <= 0
            || dst != counter
            || limit == counter
            || !matches!(&**x,Expr::Reg(r,64) if r==counter)
        {
            return None;
        }
        let start = g.blocks.binary_search_by_key(&head, |b| b.address).ok()?;
        let pre = &g.blocks[start.checked_sub(1)?];
        if pre.successors.as_slice() != [head] {
            return None;
        }
        // No side entries, extra back edges or internal reinitialisations.
        for (idx, block) in g.blocks.iter().enumerate() {
            for &to in &block.successors {
                if (head..=latch.address).contains(&to)
                    && !(idx == end && to == head)
                    && !(idx >= start - 1 && idx < end && to == g.blocks[idx + 1].address)
                {
                    return None;
                }
            }
            if (start..=end).contains(&idx) {
                for i in &block.instructions {
                    if !matches!(i.flow, Flow::Next | Flow::Jump(_) | Flow::If(..))
                        || i.effects.iter().any(|e| match e {
                            Effect::Set(r, ..) => {
                                r == limit || (r == counter && i.address != step.address)
                            }
                            Effect::Opaque | Effect::Ordered(..) => true,
                            _ => false,
                        })
                    {
                        return None;
                    }
                }
            }
        }
        // Each incoming block must supply an exact multiple of the stride.
        if pre.address == g.function.address {
            return None;
        }
        let mut trips = 0;
        for src in g
            .blocks
            .iter()
            .filter(|b| b.successors.contains(&pre.address))
        {
            let code = src
                .instructions
                .iter()
                .chain(&pre.instructions)
                .cloned()
                .collect::<Vec<_>>();
            let bytes = constant(&code, limit, 6)?;
            if constant(&code, counter, 6)? != 0 || bytes == 0 || bytes % stride as u64 != 0 {
                return None;
            }
            trips = trips.max(bytes / stride as u64);
        }
        (1..=8).contains(&trips).then_some(Loop {
            head,
            latch: latch.address,
            trips: trips as u8,
        })
    })
}
