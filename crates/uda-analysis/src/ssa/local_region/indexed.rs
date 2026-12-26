//! Bounded abstract execution for a local byte buffer consumed as a
//! pointer/length pair. Keep paths separate so the pointer, byte writes
//! and count always describe the same loop iteration.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    Frame(i64),
    Number(i64),
    AtMost(u64),
}
use self::Value::*;

impl Value {
    fn max(self) -> Option<u64> {
        match self {
            Frame(_) => None,
            Number(n) => Some(n as u64),
            AtMost(n) => Some(n),
        }
    }
    fn narrow(self, bits: u8) -> Option<Self> {
        if bits == 64 {
            return Some(self);
        }
        let mask = 1u64.checked_shl(bits.into())? - 1;
        Some(match self {
            Frame(_) => return None,
            Number(n) => Number((n as u64 & mask) as i64),
            AtMost(m) => AtMost(m.min(mask)),
        })
    }
}

#[derive(Clone, Default)]
struct State {
    regs: BTreeMap<String, Value>,
    bytes: BTreeSet<i64>,
    called: bool,
    // A producer bounds the returned slice but does not prove that
    // every byte was written. Never add inferred stores to bytes.
    returned: Option<(i64, i64)>,
    // A copy or conditional negation preserves the zero test up to
    // the operation width. Matching upper bounds alone prove nothing.
    same_zero: Option<(String, String, u8)>,
}
impl State {
    fn eval(&self, e: &Expr) -> Option<Value> {
        let unknown = AtMost(u64::MAX);
        Some(match e {
            Expr::Imm(n) => Number(*n),
            Expr::Reg(r, w) => self.regs.get(r).copied().unwrap_or(unknown).narrow(*w)?,
            Expr::Unary(op, a) => {
                let v = self.eval(a)?;
                v.max()?;
                if let Some(bits) = op.strip_prefix("load") {
                    unknown.narrow(bits.parse().ok()?)?
                } else if op == "u32" {
                    v.narrow(32)?
                } else {
                    unknown
                }
            }
            Expr::Binary(op, a, b) => {
                let (l, r) = (self.eval(a)?, self.eval(b)?);
                match (*op, l, r) {
                    ("+", Frame(x), Number(y)) | ("+", Number(y), Frame(x)) => {
                        Frame(x.checked_add(y)?)
                    }
                    ("-", Frame(x), Number(y)) => Frame(x.checked_sub(y)?),
                    (_, Frame(_), _) | (_, _, Frame(_)) => return None,
                    ("+", Number(x), Number(y)) => Number(x.wrapping_add(y)),
                    ("-", Number(x), Number(y)) => Number(x.wrapping_sub(y)),
                    (">>", x, Number(y)) => AtMost(x.max()?.checked_shr(y.try_into().ok()?)?),
                    ("&", Number(x), Number(y)) => Number(x & y),
                    ("|", Number(x), Number(y)) => Number(x | y),
                    ("*", x, y) => AtMost(x.max()?.saturating_mul(y.max()?)),
                    ("&", x, y) => AtMost(x.max()?.min(y.max()?)),
                    _ => unknown,
                }
            }
            Expr::Condition(_) => unknown,
            Expr::Select(c, a, b) => {
                self.eval(c)?.max()?;
                AtMost(self.eval(a)?.max()?.max(self.eval(b)?.max()?))
            }
        })
    }
    fn apply(&mut self, e: &Effect, limit: i64, pc: u64, stores: &mut BTreeSet<u64>) -> Option<()> {
        match e {
            Effect::Set(r, w, v) => {
                if self
                    .same_zero
                    .as_ref()
                    .is_some_and(|(a, b, _)| r == a || r == b)
                {
                    self.same_zero = None;
                }
                let source = match v {
                    Expr::Reg(src, bits) => Some((src, *bits)),
                    Expr::Select(_, a, b) if matches!(&**b, Expr::Unary(op,x) if op=="-" && x==a) => {
                        if let Expr::Reg(src, bits) = &**a {
                            Some((src, *bits))
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some((src, bits)) = source {
                    self.same_zero = Some((r.clone(), src.clone(), bits.min(*w)));
                }
                let value = self.eval(v)?.narrow(*w)?;
                self.regs.insert(r.clone(), value);
            }
            Effect::Store(w, p, v) => {
                self.eval(v)?.max()?;
                if let Frame(k) = self.eval(p)? {
                    let end = k.checked_add(i64::from(w.div_ceil(8)))?;
                    if self.returned.is_some()
                        || k < 0
                        || end > limit
                        || self.called
                        || !matches!(w, 8 | 16 | 32 | 64)
                    {
                        return None;
                    }
                    for off in k..end {
                        if !self.bytes.insert(off) {
                            return None;
                        }
                    }
                    stores.insert(pc);
                }
            }
            Effect::Compare(a, b, _) => {
                self.eval(a)?.max()?;
                self.eval(b)?.max()?;
            }
            Effect::ZeroTest(a, _) | Effect::WriteNzcv(a) => {
                self.eval(a)?.max()?;
            }
            Effect::UnknownFlags => {}
            _ => return None,
        }
        Some(())
    }
    // Only inspect adjacent flag producers. A lost flag makes both
    // successors feasible, including any path into a saved register.
    fn branch(&self, op: &str, prefix: &[Inst]) -> Option<bool> {
        let (prev, rest) = prefix.split_last()?;
        match prev.effects.as_slice() {
            [Effect::Compare(a, b, w)] => {
                let left = self.eval(a)?.narrow(*w)?.max()?;
                let Number(right) = self.eval(b)?.narrow(*w)? else {
                    return None;
                };
                match op {
                    "u>" | "u<=" if left <= right as u64 => Some(op == "u<="),
                    "u>=" | "u<" if left < (right as u64) => Some(op == "u<"),
                    _ => None,
                }
            }
            [Effect::ZeroTest(Expr::Select(c, t, f), bits)] if matches!(op, "==" | "!=") => {
                // (a != 0 ? b : 1) cannot be zero when a and b agree on zero.
                let [Effect::Compare(Expr::Reg(a, w), Expr::Imm(0), width)] =
                    rest.last()?.effects.as_slice()
                else {
                    return None;
                };
                let Expr::Reg(b, bw) = &**t else { return None };
                if w == width
                    && w == bits
                    && w == bw
                    && matches!(**c, Expr::Condition("!="))
                    && matches!(**f, Expr::Imm(1))
                    && self
                        .same_zero
                        .as_ref()
                        .is_some_and(|(dst, src, bits)| dst == b && src == a && bits >= w)
                {
                    Some(op == "!=")
                } else {
                    None
                }
            }
            _ => None,
        }
    }
    fn pair(&self, mask: u16) -> bool {
        let (base, len) = if let Some(pair) = self.returned {
            pair
        } else {
            let Some(&base) = self.bytes.first() else {
                return false;
            };
            let len = self.bytes.len() as i64;
            if self.bytes.last() != Some(&(base + len - 1)) {
                return false;
            }
            (base, len)
        };
        if Abi::Arm64.args().iter().enumerate().any(|(i, &r)| {
            mask & (1 << i) != 0 && matches!(self.regs.get(r),Some(Frame(k)) if *k!=base)
        }) {
            return false;
        }
        Abi::Arm64.args().windows(2).enumerate().any(|(k, regs)| {
            mask & (3 << k) == 3 << k
                && self.regs.get(regs[0]) == Some(&Frame(base))
                && self.regs.get(regs[1]) == Some(&Number(len))
        })
    }
}

pub(super) fn prove(
    g: &Graph,
    code: &BTreeMap<u64, Inst>,
    limit: i64,
    mask: u16,
    producer: Option<&CallInputs>,
) -> Option<BTreeSet<u64>> {
    // Constant-offset accesses use the ordinary stack and alias checks.
    if limit > 4096
        || !code.values().any(|i| {
            i.effects.iter().any(|e| {
                matches!(e,
            Effect::Set(_,_,Expr::Binary("+",_,r)) | Effect::Store(_,Expr::Binary("+",_,r),_)
            if matches!(**r,Expr::Reg(_,64)))
            })
        })
        || g.count() > 256
        || g.calls.iter().filter(|c| !c.tail).count() != 1 + usize::from(producer.is_some())
    {
        return None;
    }
    let mut state = State::default();
    state.regs.insert("slot_buffer".into(), Frame(0));
    let mut pending = vec![(g.function.address, 0, state)];
    let mut fuel = 4096usize;
    let mut stores = BTreeSet::new();
    'path: while let Some((pc, start, mut s)) = pending.pop() {
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        let mut skip = None;
        for (pos, ins) in b.instructions.iter().enumerate().skip(start) {
            fuel = fuel.checked_sub(1)?;
            let i = code.get(&ins.address)?;
            if i.indirect.is_some() {
                return None;
            }
            for e in &i.effects {
                s.apply(e, limit, i.address, &mut stores)?;
            }
            match &i.flow {
                Flow::If(Expr::Binary(op, l, r), to)
                    if matches!(*op, "==" | "!=")
                        && **r == Expr::Imm(0)
                        && s.eval(l)?.max()? == 0 =>
                {
                    skip = Some(if *op == "!=" { *to } else { i.next });
                }
                Flow::If(Expr::Condition(op), to) => {
                    if let Some(taken) = s.branch(op, &b.instructions[..pos]) {
                        skip = Some(if taken { i.next } else { *to });
                    }
                }
                Flow::If(c, _) => {
                    s.eval(c)?.max()?;
                }
                Flow::Call(Some(_)) if producer.is_some_and(|c| c.address == i.address) => {
                    if s.called || s.returned.is_some() || !s.bytes.is_empty() {
                        return None;
                    }
                    let (_, high) = producer?.result_index?;
                    let (Frame(base), Number(cap)) = (*s.regs.get("x1")?, *s.regs.get("x2")?)
                    else {
                        return None;
                    };
                    if base < 0
                        || cap <= 0
                        || base.checked_add(cap)? > limit
                        || high >= cap
                        || high > 63
                    {
                        return None;
                    }
                    s.same_zero = None;
                    s.regs
                        .retain(|r, _| r == "slot_buffer" || Abi::Arm64.preserved(r));
                    // Split at the producer, preserving start/length correlation
                    // through joins with other encoders.
                    for index in 0..=high {
                        if pending.len() >= 64 {
                            return None;
                        }
                        let mut path = s.clone();
                        path.regs.insert("x0".into(), Number(index));
                        path.returned = Some((base + index, cap - index));
                        pending.push((pc, pos + 1, path));
                    }
                    continue 'path;
                }
                Flow::Call(Some(_)) if !s.called && s.pair(mask) => {
                    s.called = true;
                    s.same_zero = None;
                    s.regs
                        .retain(|r, _| r == "slot_buffer" || Abi::Arm64.preserved(r));
                }
                Flow::Tail(_)
                    if !s.called
                        && s.bytes.is_empty()
                        && !s
                            .regs
                            .iter()
                            .any(|(r, v)| r != "slot_buffer" && matches!(v, Frame(_))) => {}
                Flow::Return if s.called => {}
                Flow::Next | Flow::Jump(_) => {}
                _ => return None,
            }
        }
        if b.successors.is_empty()
            && !matches!(b.instructions.last()?.flow, Flow::Return | Flow::Tail(_))
        {
            return None;
        }
        for &to in &b.successors {
            if Some(to) != skip || b.successors.len() == 1 {
                if pending.len() >= 64 {
                    return None;
                }
                pending.push((to, 0, s.clone()));
            }
        }
    }
    (!stores.is_empty()).then_some(stores)
}
