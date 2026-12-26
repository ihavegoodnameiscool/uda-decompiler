//! Symbolic evaluation for small acyclic integer leaves. Any unknown memory,
//! escaping stack pointer, loop or unsupported operation cancels this pass.
use super::*;
use Expr::*;

#[derive(Clone, Default)]
struct State {
    vars: BTreeMap<String, Expr>,
    slots: BTreeMap<i64, (u8, Expr)>,
    path: BTreeSet<u64>,
    flags: Option<(Expr, Expr, u8)>,
    zero_only: bool,
}

fn size(e: &Expr) -> usize {
    match e {
        Unary(_, a) => 1 + size(a),
        Binary(_, a, b) => 1 + size(a) + size(b),
        Select(a, b, c) => 1 + size(a) + size(b) + size(c),
        _ => 1,
    }
}
fn cast(v: Expr, width: u8, signed: bool) -> Expr {
    let name = format!("{}{width}", if signed { "i" } else { "u" });
    match v {
        Imm(n) if width == 32 => Imm(if signed {
            n as i32 as i64
        } else {
            n as u32 as i64
        }),
        Imm(n) if width == 64 => Imm(n),
        Unary(op, inner) if op == name || op == format!("u{width}") => Unary(name, inner),
        _ if width == 64 && !signed => v,
        _ => v.unary(name),
    }
}
fn stack(e: &Expr) -> Option<i64> {
    match e {
        Reg(r, 64) if r == "stack_base" => Some(0),
        Binary(op, l, r) => {
            let Imm(n) = **r else { return None };
            match *op {
                "+" => stack(l)?.checked_add(n),
                "-" => stack(l)?.checked_sub(n),
                _ => None,
            }
        }
        _ => None,
    }
}
fn private(e: &Expr) -> bool {
    match e {
        Reg(r, _) => r == "stack_base",
        Unary(_, a) => private(a),
        Binary(_, a, b) => private(a) || private(b),
        Select(c, t, f) => private(c) || private(t) || private(f),
        _ => false,
    }
}
impl State {
    fn value(&self, e: &Expr) -> Option<Expr> {
        let result = match e {
            Imm(n) => Imm(*n),
            Reg(r, w) => cast(self.vars.get(r)?.clone(), *w, false),
            Unary(op, a) if op.starts_with("load") => {
                let off = stack(&self.value(a)?)?;
                let (width, val) = self.slots.get(&off)?;
                if op != &format!("load{width}") {
                    return None;
                }
                val.clone()
            }
            Unary(op, a) if matches!(op.as_str(), "-" | "~" | "u32" | "i32") => {
                self.value(a)?.unary(op)
            }
            Unary(_, _) => return None,
            Binary(op, a, b) => {
                let (l, r) = (self.value(a)?, self.value(b)?);
                if *op == "asr" {
                    return None;
                }
                let e = l.bin(op, r);
                if let Some(n) = stack(&e) {
                    Reg("stack_base".into(), 64).bin("+", Imm(n))
                } else {
                    e
                }
            }
            Select(c, t, f) => self.value(c)?.select(self.value(t)?, self.value(f)?),
            Condition(op) => {
                let (a, b, w) = self.flags.as_ref()?;
                if self.zero_only && !matches!(*op, "==" | "!=") {
                    return None;
                }
                let signed = matches!(*op, "<" | ">" | "<=" | ">=");
                let op = match *op {
                    "u<" => "<",
                    "u>" => ">",
                    "u>=" => ">=",
                    "u<=" => "<=",
                    "==" | "!=" | "<" | ">" | "<=" | ">=" => op,
                    _ => return None,
                };
                cast(a.clone(), *w, signed).bin(op, cast(b.clone(), *w, signed))
            }
        };
        (size(&result) <= 72).then_some(result)
    }
    fn apply(&mut self, e: &Effect) -> Option<()> {
        match e {
            Effect::Ordered(..) | Effect::Opaque => return None,
            Effect::Set(_, 128, _) | Effect::Store(128, _, _) => return None,
            Effect::Set(r, w, v) => {
                let value = cast(self.value(v)?, *w, false);
                self.vars.insert(r.clone(), value);
            }
            Effect::UnknownFlags | Effect::WriteNzcv(_) => self.flags = None,
            Effect::ZeroTest(e, w) => {
                self.flags = Some((self.value(e)?, Imm(0), *w));
                self.zero_only = true;
            }
            Effect::Compare(a, b, w) => {
                self.flags = Some((self.value(a)?, self.value(b)?, *w));
                self.zero_only = false;
            }
            Effect::Store(w, addr, v) => {
                let off = stack(&self.value(addr)?)?;
                let end = off.checked_add(i64::from(*w / 8))?;
                if end > 0 || off < -1_048_576 {
                    return None;
                }
                let value = cast(self.value(v)?, *w, false);
                if private(&value) {
                    return None;
                }
                self.slots
                    .retain(|&s, (width, _)| s + i64::from(*width / 8) <= off || s >= end);
                self.slots.insert(off, (*w, value));
            }
        }
        Some(())
    }
}
fn walk(
    g: &Graph,
    abi: Abi,
    mut state: State,
    start: u64,
    budget: &mut usize,
    depth: usize,
) -> Option<Expr> {
    if depth > 12 || !state.path.insert(start) {
        return None;
    }
    let block = &g.blocks[g.blocks.binary_search_by_key(&start, |b| b.address).ok()?];
    *budget = budget.checked_sub(block.instructions.len())?;
    for i in &block.instructions {
        for e in &i.effects {
            state.apply(e)?;
        }
    }
    let last = block.instructions.last()?;
    match &last.flow {
        Flow::Return => {
            let result = state.vars.get(abi.result())?.clone();
            (!private(&result)).then_some(result)
        }
        Flow::If(c, t) => {
            let condition = state.value(c)?;
            if private(&condition) {
                return None;
            }
            let yes = walk(g, abi, state.clone(), *t, budget, depth + 1)?;
            let no = walk(g, abi, state, last.next, budget, depth + 1)?;
            let out = condition.select(yes, no);
            (size(&out) <= 72).then_some(out)
        }
        Flow::Next | Flow::Jump(_) => {
            walk(g, abi, state, *block.successors.first()?, budget, depth + 1)
        }
        _ => None,
    }
}

pub(crate) fn recover(g: &Graph, abi: Abi) -> Option<Expr> {
    if !g.calls.is_empty() || !g.warnings.is_empty() || g.blocks.len() > 12 || g.count() > 192 {
        return None;
    }
    let mut state = State::default();
    for &r in abi.args() {
        state.vars.insert(r.into(), Reg(r.into(), 64));
    }
    let sp = if abi == Abi::Arm64 { "sp" } else { "rsp" };
    state.vars.insert(sp.into(), Reg("stack_base".into(), 64));
    walk(g, abi, state, g.function.address, &mut 384, 0)
}
