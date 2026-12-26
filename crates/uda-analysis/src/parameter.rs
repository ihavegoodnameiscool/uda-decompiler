//! Track argument origins through copies, spills and constant address
//! adjustments. Evidence is collected only after the must-alias fixed point.
use super::*;
use ssa::Type;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Frame(i64),
    Index,
    Input(usize, u8),
}
#[derive(Clone, Default, PartialEq, Eq)]
struct State {
    regs: BTreeMap<String, Origin>,
    slots: BTreeMap<(i64, u8), Origin>,
}
impl State {
    fn merge(&mut self, rhs: &Self) -> bool {
        let before = self.regs.len() + self.slots.len();
        self.regs.retain(|r, v| rhs.regs.get(r) == Some(v));
        self.slots.retain(|k, v| rhs.slots.get(k) == Some(v));
        before != self.regs.len() + self.slots.len()
    }
    fn origin(&self, e: &Expr, bits: u8) -> Option<Origin> {
        use Expr::*;
        match e {
            Reg(r, w) if *w == bits => self.regs.get(r).copied(),
            Binary(op @ ("+" | "-"), a, b) if matches!(**b, Imm(_)) => {
                let Imm(n) = **b else { return None };
                match self.origin(a, bits)? {
                    Origin::Frame(k) => Some(Origin::Frame(if *op == "+" {
                        k.checked_add(n)?
                    } else {
                        k.checked_sub(n)?
                    })),
                    // A large displacement could instead be an integer
                    // offset into a fixed global table.
                    Origin::Input(..) if n.unsigned_abs() > 65536 => None,
                    x => Some(x),
                }
            }
            Unary(op, _)
                if bits == 64
                    && matches!(op.as_str(), "i32" | "u32" | "i16" | "u16" | "u8" | "i8") =>
            {
                Some(Origin::Index)
            }
            Binary("<<" | "*", _, n) if matches!(**n, Imm(1..=16)) => Some(Origin::Index),
            Binary("+", a, b) => match (self.origin(a, bits), self.origin(b, bits)) {
                (Some(v @ Origin::Input(..)), Some(Origin::Index))
                | (Some(Origin::Index), Some(v @ Origin::Input(..))) => Some(v),
                _ => None,
            },
            Unary(op, a) if op.strip_prefix("load")?.parse::<u8>().ok()? == bits => {
                match self.origin(a, bits)? {
                    Origin::Frame(k) => self.slots.get(&(k, bits)).copied(),
                    Origin::Input(i, n) if n < 3 => Some(Origin::Input(i, n + 1)),
                    _ => None,
                }
            }
            Select(_, a, b) if self.origin(a, bits) == self.origin(b, bits) => self.origin(a, bits),
            _ => None,
        }
    }
    fn apply(&mut self, op: &Effect, bits: u8) {
        match op {
            Effect::Set(r, w, x) => {
                let v = self.origin(x, bits);
                self.regs.remove(r);
                if *w == bits
                    && let Some(v) = v
                {
                    self.regs.insert(r.clone(), v);
                }
            }
            Effect::Store(w, addr, x) => {
                if let Some(Origin::Frame(k)) = self.origin(addr, bits) {
                    let end = k.saturating_add(i64::from(w.div_ceil(8)));
                    self.slots.retain(|(pos, w), _| {
                        *pos >= end || pos.saturating_add(i64::from(w.div_ceil(8))) <= k
                    });
                    if *w == bits
                        && self.slots.len() < 128
                        && let Some(v) = self.origin(x, bits)
                    {
                        self.slots.insert((k, *w), v);
                    }
                } else {
                    self.slots.clear()
                }
            }
            Effect::Opaque | Effect::Ordered(..) => *self = Self::default(),
            _ => {}
        }
    }
}
#[derive(Default, Clone)]
struct Facts {
    string: bool,
    width: u8,
    sign: Option<bool>,
    conflict: bool,
    depth: u8,
    access: u8,
}
impl Facts {
    fn address(&mut self, n: u8, width: u8) {
        if n + 1 > self.depth {
            self.depth = n + 1;
            self.access = width
        } else if n + 1 == self.depth && width != 0 {
            if self.access == 0 {
                self.access = width
            } else if self.access != width {
                self.access = 255
            }
        }
    }
    fn scalar(&mut self, width: u8, signed: Option<bool>) {
        self.width = self.width.max(width);
        if let Some(s) = signed {
            self.conflict |= self.sign.is_some_and(|old| old != s);
            self.sign = Some(s);
        }
    }
    fn ty(&self) -> String {
        if self.string && self.depth == 1 && self.access == 8 {
            return "ptr<char>".into();
        }
        if self.depth != 0 {
            let mut t = if matches!(self.access, 0 | 255) {
                "ptr".to_string()
            } else {
                format!("ptr<bits{}>", self.access)
            };
            for _ in 1..self.depth {
                t = format!("ptr<{t}>")
            }
            return t;
        }
        if self.width == 0 {
            return "unknown".into();
        }
        let prefix = match (self.sign, self.conflict) {
            (Some(true), false) => "i",
            (Some(false), false) => "u",
            _ => "bits",
        };
        format!("{prefix}{}", self.width)
    }
}
fn access(state: &State, x: &Expr, w: u8, bits: u8, f: &mut [Facts]) {
    if let Some(Origin::Input(i, n)) = state.origin(x, bits) {
        f[i].address(n, w);
    } else if let Expr::Binary("+", base, index) = x
        && matches!(**index, Expr::Binary("*" | "<<", _, _))
    {
        access(state, base, w, bits, f)
    }
}
fn inspect(state: &State, x: &Expr, bits: u8, f: &mut [Facts]) {
    match x {
        Expr::Reg(r, w) => {
            if let Some(Origin::Input(i, 0)) = state.regs.get(r) {
                f[*i].scalar(*w, None)
            }
        }
        Expr::Unary(op, a) => {
            if let Some(w) = op.strip_prefix("load").and_then(|w| w.parse().ok()) {
                access(state, a, w, bits, f)
            } else if let Expr::Reg(r, _) = a.as_ref()
                && let Some(Origin::Input(i, 0)) = state.regs.get(r)
                && let Some(w) = op.strip_prefix(['i', 'u']).and_then(|w| w.parse().ok())
            {
                f[*i].scalar(w, Some(op.starts_with('i')));
                return;
            }
            inspect(state, a, bits, f)
        }
        Expr::Binary(_, a, b) => {
            inspect(state, a, bits, f);
            inspect(state, b, bits, f)
        }
        Expr::Select(c, a, b) => {
            inspect(state, c, bits, f);
            inspect(state, a, bits, f);
            inspect(state, b, bits, f)
        }
        _ => {}
    }
}
// Per-register depth and leaf width, deliberately separate from argument
// existence and ABI contracts. Missing evidence must never add an argument.
type Hints = BTreeMap<u64, Vec<(u8, u8)>>;
fn walk(
    mut state: State,
    block: &Block,
    abi: Abi,
    calls: &[CallInputs],
    hints: &Hints,
    mut facts: Option<&mut [Facts]>,
) -> State {
    let bits = if matches!(abi, Abi::Aapcs32 | Abi::I386) {
        32
    } else {
        64
    };
    for (idx, ins) in block.instructions.iter().enumerate() {
        for e in &ins.effects {
            if let Some(f) = facts.as_deref_mut() {
                match e {
                    Effect::Set(_, _, v) | Effect::ZeroTest(v, _) | Effect::WriteNzcv(v) => {
                        inspect(&state, v, bits, f)
                    }
                    Effect::Store(w, p, v) => {
                        access(&state, p, *w, bits, f);
                        inspect(&state, p, bits, f);
                        inspect(&state, v, bits, f)
                    }
                    Effect::Compare(a, b, w) => {
                        for x in [a, b] {
                            inspect(&state, x, bits, f);
                            if let Expr::Reg(r, _) = x
                                && let Some(Origin::Input(i, 0)) = state.regs.get(r)
                                && let Some(Flow::If(Expr::Condition(op), _)) =
                                    block.instructions.get(idx + 1).map(|i| &i.flow)
                                && matches!(
                                    *op,
                                    "<" | ">" | "<=" | ">=" | "u<" | "u>" | "u<=" | "u>="
                                )
                            {
                                f[*i].scalar(*w, Some(!op.starts_with('u')))
                            }
                        }
                    }
                    _ => {}
                }
            }
            state.apply(e, bits);
        }
        if matches!(ins.flow, Flow::Call(_) | Flow::Tail(_)) {
            if let Some(f) = facts.as_deref_mut()
                && let Flow::Call(Some(target)) | Flow::Tail(target) = ins.flow
                && let Some(types) = hints.get(&target).or_else(|| {
                    arguments::at(calls, ins.address)
                        .filter(|c| c.prototype.is_none() && c.target == Some(target))
                        .map(|c| &c.pointer_inputs)
                })
            {
                for (reg, &(depth, width)) in abi.args().iter().zip(types) {
                    if depth > 0
                        && let Some(&Origin::Input(i, d)) = state.regs.get(*reg)
                        && d + depth <= 4
                    {
                        f[i].address(d + depth - 1, width);
                    }
                }
            }
            if let Some(f) = facts.as_deref_mut()
                && let Some(site) = arguments::at(calls, ins.address)
            {
                for (n, r) in abi.args().iter().enumerate() {
                    let Some(Origin::Input(i, d)) = state.regs.get(*r).copied() else {
                        continue;
                    };
                    if let Some(t) = site.prototype.as_ref().and_then(|p| p.parameters.get(n)) {
                        match t {
                            Type::Pointer { access_bits } => {
                                let bytes = match site.prototype.as_ref().map(|p| p.symbol.as_str())
                                {
                                    Some(
                                        "strlen" | "strnlen" | "puts" | "getenv" | "strdup"
                                        | "strchr" | "strrchr" | "perror" | "printf" | "open"
                                        | "fputs" | "fputs_unlocked",
                                    ) => n == 0,
                                    Some(
                                        "strcmp" | "strncmp" | "strcpy" | "strncpy" | "strcat"
                                        | "strncat" | "strstr" | "strcasecmp" | "strncasecmp"
                                        | "fopen",
                                    ) => n < 2,
                                    Some("fprintf" | "__printf_chk") => n == 1,
                                    Some("__fprintf_chk" | "snprintf") => n == 2,
                                    _ => false,
                                };
                                f[i].address(d, access_bits.unwrap_or(if bytes { 8 } else { 0 }));
                                if bytes && d == 0 {
                                    f[i].string = true;
                                }
                            }
                            Type::Signed(w) | Type::Unsigned(w) if d == 0 => {
                                f[i].scalar(*w, Some(matches!(t, Type::Signed(_))))
                            }
                            _ => {}
                        }
                    }
                }
            }
            state.regs.retain(|r, _| abi.preserved(r));
            state.slots.clear();
        }
    }
    state
}

pub(crate) fn infer(graph: &Graph, abi: Abi, calls: &[CallInputs]) -> BTreeMap<String, String> {
    let facts = analyze(graph, abi, calls, &Hints::new());
    abi.args()
        .iter()
        .zip(facts)
        .map(|(r, f)| ((*r).into(), f.ty()))
        .collect()
}

// Solve in dependency order. Omit back edges instead of synthesizing ever
// deeper recursive types. Limit work independently of the main SSA budget.
pub(crate) fn propagate(graphs: &[Graph], abi: Abi, calls: &mut [CallInputs]) {
    if !matches!(abi, Abi::SysV | Abi::Win64 | Abi::Aapcs32 | Abi::Arm64) || calls.is_empty() {
        return;
    }
    let mut pending: BTreeMap<_, _> = graphs
        .iter()
        .filter(|g| g.count() <= 384 && g.warnings.is_empty())
        .map(|g| (g.function.address, g))
        .collect();
    let mut hints = Hints::new();
    let mut budget = 4096;
    for _ in 0..8 {
        let ready: Vec<_> = pending
            .iter()
            .filter_map(|(&a, g)| {
                (!g.calls
                    .iter()
                    .any(|c| c.target.is_some_and(|t| pending.contains_key(&t))))
                .then_some(a)
            })
            .collect();
        if ready.is_empty() {
            break;
        }
        for a in ready {
            let g = pending.remove(&a).unwrap();
            if g.count() > budget {
                continue;
            }
            budget -= g.count();
            let evidence = analyze(g, abi, &[], &hints);
            if evidence.iter().any(|f| f.depth > 0) {
                hints.insert(a, evidence.iter().map(|f| (f.depth, f.access)).collect());
            }
        }
    }
    for site in calls {
        if let Some(types) = site.target.and_then(|a| hints.get(&a))
            && let Some(args) = site.arguments.as_ref()
        {
            site.pointer_inputs = abi
                .args()
                .iter()
                .zip(types)
                .map(|(r, &ty)| {
                    if args.iter().any(|a| a.register == *r) {
                        ty
                    } else {
                        (0, 0)
                    }
                })
                .collect();
        }
    }
}

fn analyze(graph: &Graph, abi: Abi, calls: &[CallInputs], hints: &Hints) -> Vec<Facts> {
    if !matches!(abi, Abi::SysV | Abi::Aapcs32 | Abi::Win64 | Abi::Arm64)
        || graph.blocks.len() > 1024
    {
        return Vec::new();
    }
    let blocks: BTreeMap<_, _> = graph.blocks.iter().map(|b| (b.address, b)).collect();
    let mut start = State::default();
    for (i, r) in abi.args().iter().enumerate() {
        start.regs.insert((*r).into(), Origin::Input(i, 0));
    }
    start.regs.insert(
        if matches!(abi, Abi::Aapcs32 | Abi::Arm64) {
            "sp".into()
        } else {
            "rsp".into()
        },
        Origin::Frame(0),
    );
    let root = graph.function.address;
    let mut states = BTreeMap::from([(root, start)]);
    let mut work = VecDeque::from([root]);
    let mut fuel = graph.blocks.len() * 16;
    while let Some(a) = work.pop_front() {
        if fuel == 0 {
            return Vec::new();
        }
        fuel -= 1;
        let Some(block) = blocks.get(&a) else {
            continue;
        };
        let out = walk(states[&a].clone(), block, abi, calls, hints, None);
        for &to in &block.successors {
            if !blocks.contains_key(&to) {
                continue;
            }
            if let Some(prev) = states.get_mut(&to) {
                if !prev.merge(&out) {
                    continue;
                }
            } else {
                states.insert(to, out.clone());
            }
            work.push_back(to);
        }
    }
    let mut facts = vec![Facts::default(); abi.args().len()];
    for (a, state) in states {
        if let Some(block) = blocks.get(&a) {
            walk(state, block, abi, calls, hints, Some(&mut facts));
        }
    }
    facts
}

// For validated i386 frames the incoming arguments live at [ebp+8]
// and above. Gather dereference widths from direct reloads within each
// block. Forget copies at every call, overwrite and block boundary.
pub(super) fn stack_pointers(graph: &Graph, count: usize) -> Vec<String> {
    let mut facts = vec![Facts::default(); count];
    for block in &graph.blocks {
        let mut st = State::default();
        for ins in &block.instructions {
            for effect in &ins.effects {
                match effect {
                    Effect::Set(_, _, v) => inspect(&st, v, 32, &mut facts),
                    Effect::Store(w, p, v) => {
                        access(&st, p, *w, 32, &mut facts);
                        inspect(&st, v, 32, &mut facts)
                    }
                    _ => {}
                }
                st.apply(effect, 32);
                if let Effect::Set(reg, 32, Expr::Unary(op, p)) = effect
                    && op == "load32"
                    && let Expr::Binary("+", a, b) = &**p
                    && matches!(&**a,Expr::Reg(r,32) if r=="ebp")
                    && let Expr::Imm(off) = **b
                    && off >= 8
                    && off % 4 == 0
                {
                    let i = (off / 4 - 2) as usize;
                    if i < count {
                        st.regs.insert(reg.clone(), Origin::Input(i, 0));
                    }
                }
            }
            if matches!(ins.flow, Flow::Call(_)) {
                st = State::default()
            }
        }
    }
    facts
        .into_iter()
        .map(|f| {
            if f.depth == 0 {
                "bits32".into()
            } else {
                f.ty()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Expr::*;
    fn r(s: &str) -> Expr {
        Reg(s.into(), 64)
    }
    #[test]
    fn spill_aliases_are_width_sensitive_and_killed_on_overlap() {
        let mut st = State::default();
        st.regs.insert("rdi".into(), Origin::Input(0, 0));
        st.regs.insert("rsp".into(), Origin::Frame(0));
        let p = r("rsp").bin("-", Imm(8));
        st.apply(&Effect::Store(64, p.clone(), r("rdi")), 64);
        let reload = p.clone().unary("load64");
        let mut facts = vec![Facts::default()];
        inspect(
            &st,
            &reload.clone().unary("load64").unary("load8"),
            64,
            &mut facts,
        );
        assert_eq!(facts[0].ty(), "ptr<ptr<bits8>>");
        st.apply(&Effect::Store(8, p.bin("+", Imm(7)), Imm(0)), 64);
        assert!(st.origin(&reload, 64).is_none());
    }
    #[test]
    fn joins_keep_only_common_origins() {
        let mut a = State::default();
        a.regs.insert("rdi".into(), Origin::Input(0, 0));
        let mut b = a.clone();
        assert!(!a.merge(&b));
        b.regs.insert("rdi".into(), Origin::Input(1, 0));
        assert!(a.merge(&b));
        assert!(a.regs.is_empty());
        let mut f = Facts::default();
        f.scalar(32, Some(true));
        f.scalar(32, Some(false));
        assert_eq!(f.ty(), "bits32");
    }

    #[test]
    fn indexed_address_requires_evidence_for_the_index() {
        let mut st = State::default();
        st.regs.insert("rdi".into(), Origin::Input(0, 0));
        st.regs.insert("rsi".into(), Origin::Input(1, 0));
        let addr = r("rdi").bin("+", r("rsi"));
        assert_eq!(st.origin(&addr, 64), None);
        st.apply(&Effect::Set("rsi".into(), 64, r("rsi").unary("i32")), 64);
        assert_eq!(st.origin(&addr, 64), Some(Origin::Input(0, 0)));
        assert_eq!(st.origin(&r("rdi").bin("+", Imm(0x400000)), 64), None);
    }
}
