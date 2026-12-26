//! Register provenance, byte accesses, and definite effects at control-flow joins.
use super::*;

#[derive(Default, Clone)]
struct State<'g> {
    // Registers live in the graph for the whole fixed-point walk. Borrow
    // the names so copying a branch state never allocates per register.
    regs: BTreeMap<&'g str, Value>,
    tables: BTreeMap<Value, u64>,
    // Exact eight-byte spills within the current stack allocation.
    // Separate these from installed receiver tables: a callback is not
    // evidence that its stack slot contains an object.
    spills: BTreeMap<Value, Value>,
    changed: bool,
    collect_children: bool,
    summary_only: bool,
}
impl<'g> State<'g> {
    fn new(ctx: &Context) -> Self {
        let mut state = Self::default();
        for (i, &r) in Abi::Arm64.args().iter().enumerate() {
            let v = Value(Base::Arg(i as u8), 0);
            let reg = ctx
                .addresses
                .get(r)
                .map_or(v, |&a| Value(Base::Address, a as i64));
            state.regs.insert(r, reg);
            if let Some(&t) = ctx.receivers.get(r) {
                state.tables.insert(reg, t);
            }
        }
        for (&(n, path, off), &address) in &ctx.fields {
            let mut base = Base::Arg(n);
            let mut prefix = Path::default();
            for k in path.offsets() {
                prefix = prefix.push(k).expect("validated field path");
                let next = Base::Nested(n, prefix);
                state.spills.insert(Value(base, k), Value(next, 0));
                base = next;
            }
            state
                .spills
                .insert(Value(base, off), Value(Base::Address, address as i64));
        }
        state.regs.insert("sp", Value(Base::Stack, 0));
        state
    }
    fn intersect(&mut self, rhs: &Self) -> bool {
        let before = (
            self.regs.len(),
            self.tables.len(),
            self.spills.len(),
            self.changed,
        );
        self.regs.retain(|r, v| rhs.regs.get(r) == Some(v));
        self.tables.retain(|r, v| rhs.tables.get(r) == Some(v));
        self.spills.retain(|p, v| rhs.spills.get(p) == Some(v));
        self.changed |= rhs.changed;
        before
            != (
                self.regs.len(),
                self.tables.len(),
                self.spills.len(),
                self.changed,
            )
    }
    fn eval(&self, s: &Session<'_, '_>, e: &Expr) -> Option<Value> {
        match e {
            Expr::Reg(r, 64) => self.regs.get(r.as_str()).copied(),
            Expr::Imm(n) => Some(Value(Base::Address, *n)),
            Expr::Binary(op @ ("+" | "-"), a, b) => {
                let Value(base, off) = self.eval(s, a)?;
                let d = self.eval(s, b)?.address()? as i64;
                Some(Value(
                    base,
                    if *op == "+" {
                        off.checked_add(d)?
                    } else {
                        off.checked_sub(d)?
                    },
                ))
            }
            Expr::Unary(op, p) if op == "load64" => {
                let v = self.eval(s, p)?;
                if let Some(&target) = self.spills.get(&v) {
                    return Some(target);
                }
                if self.collect_children
                    && let Some((n, path)) = (match v.0 {
                        Base::Arg(n) => Some((n, Path::default())),
                        Base::Nested(n, path) => Some((n, path)),
                        _ => None,
                    })
                    && let Some(next) = path.push(v.1)
                    && !self.tables.contains_key(&v)
                {
                    return Some(Value(Base::Nested(n, next), 0));
                }
                let t = match self.tables.get(&v) {
                    Some(t) => *t,
                    None => s.image.table_pointer(v.address()?)?,
                };
                Some(Value(Base::Address, t as i64))
            }
            Expr::Select(_, a, b) => {
                let v = self.eval(s, a)?;
                (self.eval(s, b)? == v).then_some(v)
            }
            _ => None,
        }
    }
    fn access(
        &self,
        s: &Session<'_, '_>,
        entry: u64,
        out: &mut Observations,
        p: &Expr,
        bits: u8,
        read: bool,
    ) {
        if let Some(v) = self.eval(s, p) {
            if let Some(k) = v.key(entry) {
                out.layouts
                    .entry(k)
                    .or_default()
                    .observe(v.1 as u64, bits, read, !read);
            } else if self.collect_children
                && let Base::Nested(n, off) = v.0
            {
                out.children
                    .entry(((entry, n), off))
                    .or_default()
                    .observe(v.1 as u64, bits, read, !read);
            }
        }
    }
    fn reads(&self, s: &Session<'_, '_>, entry: u64, out: &mut Observations, e: &Expr) {
        match e {
            Expr::Unary(op, p) => {
                if let Some(bits) = op.strip_prefix("load").and_then(|n| n.parse().ok()) {
                    self.access(s, entry, out, p, bits, true);
                }
                self.reads(s, entry, out, p);
            }
            Expr::Binary(_, a, b) => {
                self.reads(s, entry, out, a);
                self.reads(s, entry, out, b);
            }
            Expr::Select(c, a, b) => {
                self.reads(s, entry, out, c);
                self.reads(s, entry, out, a);
                self.reads(s, entry, out, b);
            }
            _ => {}
        }
    }
    fn store(&mut self, s: &Session<'_, '_>, bits: u8, p: &Expr, e: &Expr, out: &mut Observations) {
        let dest = self.eval(s, p);
        let saved = self.eval(s, e);
        let value = saved.and_then(Value::address);
        if let Some(Value(Base::Stack, k)) = dest {
            let end = k.saturating_add(i64::from(bits.div_ceil(8)));
            self.spills.retain(|&Value(base, at), _| {
                base != Base::Stack || at.saturating_add(8) <= k || end <= at
            });
            if bits == 64
                && k % 8 == 0
                && k < 0
                && self.spills.len() < 64
                && matches!(self.regs.get("sp"),Some(Value(Base::Stack,floor)) if *floor<=k)
                && let Some(v) = saved
                && match v {
                    Value(Base::Address, a) => s.dispatch_address(a as u64),
                    Value(Base::Stack, off) => {
                        matches!(self.regs.get("sp"),Some(Value(Base::Stack,floor)) if *floor<=off && off<0)
                    }
                    Value(Base::Arg(_) | Base::Nested(..), _) => true,
                    _ => self.tables.contains_key(&v),
                }
            {
                self.spills.insert(Value(Base::Stack, k), v);
            }
        } else {
            self.spills.clear();
        }
        let table = value.filter(|&a| {
            bits == 64
                && s.image
                    .table_pointer(a)
                    .is_some_and(|t| s.names.contains_key(&t))
        });
        // Other formal pointers can alias. Only known disjoint byte ranges
        // within one base, or the private frame, preserve a prior table.
        if !matches!(dest, Some(Value(Base::Stack, _))) {
            self.changed = true;
        }
        self.tables.retain(|&Value(base, at), _| match dest {
            Some(Value(b, d)) if b == base => {
                d >= at.saturating_add(8) || d.saturating_add(i64::from(bits / 8)) <= at
            }
            Some(Value(Base::Stack, _)) => true,
            _ => false,
        });
        if let (Some(v), Some(t)) = (dest, table)
            && v.0 != Base::Address
        {
            self.tables.insert(v, t);
            out.tables.insert(t);
        }
    }
    // Only export concrete leaves, never numerical stack addresses.
    // Each hop must reach another live, initialized record.
    fn record_fields(&self, v: Value) -> impl Iterator<Item = (i64, Value)> + '_ {
        let live = v.0 != Base::Stack
            || matches!(self.regs.get("sp"),Some(Value(Base::Stack,sp)) if *sp<=v.1 && v.1<0);
        self.spills
            .range(v..=Value(v.0, v.1.saturating_add(56)))
            .filter_map(move |(&p, &value)| {
                let off = p.1.checked_sub(v.1)?;
                (live && off % 8 == 0).then_some((off, value))
            })
    }
    fn call<const EMIT: bool>(
        &mut self,
        s: &Session<'_, '_>,
        entry: u64,
        i: &Inst,
        target: Option<u64>,
        idx: &Index,
        out: &mut Observations,
    ) {
        let args = Abi::Arm64.args();
        // The transfer only needs x0's table. Argument contexts and forwarding
        // edges are observable after convergence, never on provisional paths.
        let receiver = self
            .regs
            .get("x0")
            .and_then(|v| self.tables.get(v))
            .copied();
        if EMIT && self.summary_only {
            // Specialization consumes just the receiver of a direct call.
            if let Some(table) = receiver {
                out.calls
                    .entry(i.address)
                    .or_default()
                    .receivers
                    .insert("x0".into(), table);
            }
        } else if EMIT {
            let mut ctx = Context::default();
            for (n, &reg) in args.iter().enumerate() {
                let Some(&v) = self.regs.get(reg) else {
                    continue;
                };
                if let Some(a) = v.address()
                    && s.dispatch_address(a)
                {
                    ctx.addresses.insert(reg.into(), a);
                }
                // Rebase the evidence onto the callee argument. Never pass
                // a concrete stack address or invent fields between writes.
                if !self.spills.is_empty()
                    && matches!(v.0, Base::Arg(_) | Base::Stack | Base::Nested(..))
                {
                    let mut pending = vec![(v, Path::default())];
                    let mut budget = 64usize;
                    while let Some((object, path)) = pending.pop() {
                        for (off, field) in self.record_fields(object) {
                            if ctx.fields.len() >= 32 || budget == 0 {
                                break;
                            }
                            budget -= 1;
                            if let Some(address) = field.address() {
                                ctx.fields.insert((n as u8, path, off), address);
                            } else if path.offsets().count() < 3
                                && let Some(next) = path.push(off)
                            {
                                // Keep invocation contexts shallow. Recursive stack
                                // aliases must not exhaust the sibling field budget.
                                pending.push((field, next));
                            }
                        }
                    }
                }
                if let Some(&table) = self.tables.get(&v) {
                    ctx.receivers.insert(reg.into(), table);
                }
                if self.collect_children
                    && i.indirect.is_none()
                    && let (Value(Base::Nested(parent, off), 0), Some(t)) = (v, target)
                {
                    out.child_calls
                        .insert((((entry, parent), off), (t, n as u8)));
                }
                if v.1 == 0
                    && let (Some(k), Some(t)) = (v.key(entry), target)
                {
                    out.forwards.insert((k, (t, n as u8)));
                }
            }
            if !ctx.is_empty() {
                out.calls.insert(i.address, ctx);
            }
        }
        let summary = target
            .and_then(|t| {
                receiver
                    .and_then(|r| idx.specialized.get(&(t, r)))
                    .or_else(|| idx.summaries.get(&t))
            })
            .copied()
            .unwrap_or_default();
        let alloc = target.and_then(|t| s.known_signature(t)).is_some_and(|f| {
            matches!(
                f.symbol.as_str(),
                "__Znwm" | "__Znam" | "_malloc" | "_calloc"
            )
        });
        if !summary.preserves_tables && !alloc {
            self.tables.clear();
            self.changed = true;
        }
        if let (Some(t), Some(&v)) = (summary.installs, self.regs.get("x0")) {
            self.tables.insert(v, t);
        }
        let origin = if alloc {
            Some(Origin::Fresh(None))
        } else {
            summary.returns
        };
        let ret = match origin {
            Some(Origin::Function(a)) => Some(Value(Base::Address, a as i64)),
            Some(Origin::Alias(n)) => self.regs.get(args[n as usize]).copied(),
            Some(Origin::Fresh(t)) => {
                let v = Value(Base::Heap(i.address), 0);
                self.tables.remove(&v);
                if let Some(t) = t {
                    self.tables.insert(v, t);
                }
                Some(v)
            }
            None => target.map(|t| Value(Base::Result(t, i.address), 0)),
        };
        self.spills.clear();
        self.regs.retain(|reg, _| s.abi.preserved(reg));
        if let Some(v) = ret {
            self.regs.insert("x0", v);
        }
    }
    fn step<const EMIT: bool>(
        &mut self,
        s: &Session<'_, '_>,
        g: &Graph,
        i: &'g Inst,
        idx: &Index,
        out: &mut Observations,
    ) {
        let entry = g.function.address;
        for effect in &i.effects {
            match effect {
                Effect::Set(r, w, e) => {
                    if EMIT && !self.summary_only {
                        self.reads(s, entry, out, e);
                    }
                    if r == "sp"
                        && (*w != 64 || !matches!(self.eval(s, e), Some(Value(Base::Stack, _))))
                    {
                        self.spills.clear();
                    }
                    if *w == 64
                        && let Some(v) = self.eval(s, e)
                    {
                        if r == "sp"
                            && let Value(Base::Stack, off) = v
                        {
                            self.spills.retain(|p, v| {
                                (p.0 != Base::Stack || p.1 >= off)
                                    && (v.0 != Base::Stack || v.1 >= off)
                            });
                            self.tables.retain(|p, _| p.0 != Base::Stack || p.1 >= off);
                        }
                        self.regs.insert(r.as_str(), v);
                    } else {
                        self.regs.remove(r.as_str());
                    }
                }
                Effect::Store(bits, p, e) => {
                    if EMIT && !self.summary_only {
                        self.access(s, entry, out, p, *bits, false);
                    }
                    if EMIT && !self.summary_only {
                        self.reads(s, entry, out, e);
                    }
                    self.store(s, *bits, p, e, out);
                }
                Effect::Opaque | Effect::Ordered(..) => {
                    self.regs.clear();
                    self.spills.clear();
                    self.tables.clear();
                    self.changed = true;
                }
                _ => {}
            }
        }
        if matches!(i.flow, Flow::Call(_) | Flow::Tail(_) | Flow::Indirect) {
            let target = match i.flow {
                Flow::Call(Some(t)) | Flow::Tail(t) => Some(t),
                _ if !i.tlv => i
                    .indirect
                    .as_ref()
                    .and_then(|e| self.eval(s, e))
                    .and_then(Value::address)
                    .filter(|a| s.names.contains_key(a))
                    .inspect(|&t| {
                        if EMIT {
                            out.targets.insert(i.address, t);
                        }
                    }),
                _ => None,
            };
            self.call::<EMIT>(s, entry, i, target, idx, out);
        }
        if EMIT && matches!(i.flow, Flow::Return | Flow::Tail(_)) {
            let v = self.regs.get("x0").copied();
            let returns = match v {
                Some(Value(Base::Arg(n), 0)) => Some(Origin::Alias(n)),
                Some(Value(Base::Address, a))
                    if s.names.contains_key(&(a as u64))
                        && s.image.code_bytes(a as u64).is_ok() =>
                {
                    Some(Origin::Function(a as u64))
                }
                Some(p @ Value(Base::Heap(_), 0)) => {
                    Some(Origin::Fresh(self.tables.get(&p).copied()))
                }
                _ => None,
            };
            out.result_sources
                .insert(v.filter(|v| v.1 == 0).and_then(|v| v.key(entry)));
            let destructor = g.function.name.contains("::~");
            out.exits.push(Summary {
                installs: if destructor {
                    None
                } else {
                    self.tables.get(&Value(Base::Arg(0), 0)).copied()
                },
                returns,
                preserves_tables: !self.changed && !destructor,
            });
        }
    }
}

pub(super) fn walk(s: &Session<'_, '_>, g: &Graph, idx: &Index, ctx: &Context) -> Observations {
    collect(s, g, idx, ctx, false, false)
}

// Keep speculative pointer fields out of target resolution and summaries.
pub(super) fn collect(
    s: &Session<'_, '_>,
    g: &Graph,
    idx: &Index,
    ctx: &Context,
    collect_children: bool,
    summary_only: bool,
) -> Observations {
    let entry = g.function.address;
    let mut state = State::new(ctx);
    state.collect_children = collect_children;
    state.summary_only = summary_only;
    let mut incoming = BTreeMap::from([(entry, state)]);
    // Do not emit any observations until all predecessor states agree.
    let mut fuel = 8192usize;
    if g.blocks.len() > 1 {
        let mut queue = VecDeque::from([entry]);
        while let Some(a) = queue.pop_front() {
            let Ok(n) = g.blocks.binary_search_by_key(&a, |b| b.address) else {
                continue;
            };
            let b = &g.blocks[n];
            let Some(left) = fuel.checked_sub(b.instructions.len()) else {
                return Observations::default();
            };
            fuel = left;
            // A terminal block has no outgoing state. Its observations are
            // still collected below, once all incoming states have met.
            if b.successors.is_empty() {
                continue;
            }
            let mut state = incoming[&a].clone();
            let mut tmp = Observations::default();
            for i in &b.instructions {
                state.step::<false>(s, g, i, idx, &mut tmp);
            }
            for &succ in &b.successors {
                if let Some(old) = incoming.get_mut(&succ) {
                    if !old.intersect(&state) {
                        continue;
                    }
                } else {
                    incoming.insert(succ, state.clone());
                }
                queue.push_back(succ);
            }
        }
    }
    let mut out = Observations::default();
    for b in &g.blocks {
        let Some(mut state) = incoming.remove(&b.address) else {
            continue;
        };
        for i in &b.instructions {
            state.step::<true>(s, g, i, idx, &mut out);
        }
    }
    // A return on only one path cannot give the entire function a pointer type.
    if out.result_sources.len() == 1
        && let Some(&Some(k)) = out.result_sources.first()
    {
        out.forwards.insert(((entry, RESULT), k));
        if k.0 == entry && k.1 != RESULT {
            out.forwards.insert((k, (entry, RESULT)));
        }
    }
    out
}
impl Observations {
    pub(super) fn summary(&self, g: &Graph) -> Summary {
        if g.blocks.iter().any(|b| {
            b.successors.is_empty()
                && !b
                    .instructions
                    .last()
                    .is_some_and(|i| matches!(i.flow, Flow::Return | Flow::Tail(_)) || i.no_return)
        }) {
            return Summary::default();
        }
        let Some(&first) = self.exits.first() else {
            return Summary::default();
        };
        self.exits.iter().fold(first, |mut a, b| {
            if a.installs != b.installs {
                a.installs = None;
            }
            if a.returns != b.returns {
                a.returns = None;
            }
            a.preserves_tables &= b.preserves_tables;
            a
        })
    }
}
