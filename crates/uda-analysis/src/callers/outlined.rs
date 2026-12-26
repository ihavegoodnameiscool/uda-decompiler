//! Some small helpers operate directly on the calling function's frame.
//! Keep this evidence local to the listing, outside ordinary ABI signatures.
use super::*;

#[derive(Clone, Copy, Default)]
struct State {
    bytes: i64,
    defined: u32,
}

impl State {
    fn meet(&mut self, rhs: State) -> bool {
        let old = (self.bytes, self.defined);
        self.bytes = self.bytes.min(rhs.bytes);
        self.defined &= rhs.defined;
        old != (self.bytes, self.defined)
    }
}

fn bit(r: &str) -> u32 {
    r.strip_prefix('x')
        .and_then(|n| n.parse::<u8>().ok())
        .filter(|n| (8..=28).contains(n))
        .map_or(0, |n| 1 << (n - 8))
}

#[derive(Default)]
pub(super) struct Evidence {
    common: Option<State>,
    sites: usize,
    predicate: Option<&'static str>,
    conflict: bool,
    consumed: u32,
    any_consumed: u32,
    scalar_observable: bool,
    slice_conflict: bool,
    second_observable: bool,
    second_dependencies: BTreeSet<u64>,
    payload_observable: bool,
    guarded_owners: BTreeSet<u64>,
}

impl Index {
    // Intersect at CFG joins and again across direct calls. Record a zero
    // bound on tail transfers or when a caller has no proved allocation.
    pub(super) fn record_context(&mut self, g: &Graph, session: &Session<'_, '_>) {
        let states = caller_states(g).unwrap_or_default();
        for c in &g.calls {
            let Some(t) = c.target else { continue };
            let Some(observed) = self.targets.get_mut(&t) else {
                continue;
            };
            let e = &mut observed.context;
            let state = states.get(&c.address).copied().unwrap_or_default();
            if !e.scalar_observable {
                e.scalar_observable =
                    c.tail || c.inferred || !results::discards_register(g, c.address, "x0", None);
            }
            if !e.second_observable {
                e.second_observable = c.tail
                    || c.inferred
                    || !results::discards_register(
                        g,
                        c.address,
                        "x1",
                        Some(&mut e.second_dependencies),
                    );
            }
            e.conflict |= c.tail || c.inferred;
            e.common.get_or_insert(state).meet(state);
            let mut predicate = None;
            let mut reads = 0;
            let block = g
                .blocks
                .partition_point(|b| b.address <= c.address)
                .checked_sub(1);
            if let Some(n) = block
                && let Ok(pos) = g.blocks[n]
                    .instructions
                    .binary_search_by_key(&c.address, |i| i.address)
            {
                if !e.slice_conflict {
                    e.slice_conflict = !session.supplies_slice(&g.blocks[n].instructions[..pos]);
                }
                let mut live = u32::MAX;
                let mut flags = true;
                // Only follow the sequential path. A conditional can
                // skip a register use but cannot invent a reaching write.
                let mut next = c.address.checked_add(4);
                for i in g.blocks[n..]
                    .iter()
                    .flat_map(|b| &b.instructions)
                    .skip(pos + 1)
                    .take(10)
                {
                    if next != Some(i.address) {
                        break;
                    }
                    next = Some(i.next);
                    if let Flow::If(Expr::Condition(cc), _) = i.flow
                        && flags
                    {
                        predicate = Some(cc);
                    }
                    for effect in &i.effects {
                        match effect {
                            Effect::Set(r, _, v) => {
                                reads |= live & uses(v);
                                live &= !bit(r);
                            }
                            Effect::Compare(a, b, _) => {
                                reads |= live & (uses(a) | uses(b));
                                flags = false;
                            }
                            Effect::Store(_, a, b) => reads |= live & (uses(a) | uses(b)),
                            Effect::ZeroTest(..) | Effect::WriteNzcv(..) | Effect::UnknownFlags => {
                                flags = false
                            }
                            _ => {
                                live = 0;
                                flags = false;
                            }
                        }
                    }
                    if matches!(i.flow, Flow::If(..)) {
                        flags = false;
                    } else if !matches!(i.flow, Flow::Next) {
                        break;
                    }
                }
            } else {
                e.slice_conflict = true;
            }
            e.payload_observable |= c.tail || c.inferred || e.guarded_owners.len() >= 32;
            if !e.payload_observable {
                match results::skips_payload(g, c.address, &[], &BTreeMap::new()) {
                    None => e.payload_observable = true,
                    Some(true) => {
                        e.guarded_owners.insert(g.function.address);
                    }
                    Some(false) => {}
                }
            }
            e.any_consumed |= reads;
            if e.sites == 0 {
                e.consumed = reads;
                e.predicate = predicate;
            } else {
                e.consumed &= reads;
                e.conflict |= predicate != e.predicate;
            }
            e.sites += 1;
        }
    }
}

fn uses(e: &Expr) -> u32 {
    match e {
        Expr::Reg(r, _) => bit(r),
        Expr::Unary(_, a) => uses(a),
        Expr::Binary(_, a, b) => uses(a) | uses(b),
        Expr::Select(a, b, c) => uses(a) | uses(b) | uses(c),
        _ => 0,
    }
}

fn caller_states(g: &Graph) -> Option<BTreeMap<u64, State>> {
    let (bytes, last) = ssa::local_region::allocation(g)?;
    let mut pending = VecDeque::from([g.function.address]);
    let mut entry = BTreeMap::from([(g.function.address, State { bytes, defined: 0 })]);
    let mut sites = BTreeMap::new();
    let mut fuel = 12 * g.count();
    while let Some(pc) = pending.pop_front() {
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        let mut state = entry[&pc];
        fuel = fuel.checked_sub(b.instructions.len())?;
        for i in &b.instructions {
            if i.address <= last {
                continue;
            }
            for e in &i.effects {
                match e {
                    Effect::Set(r, _, _) if r == "sp" => state.bytes = 0,
                    Effect::Set(r, _, v) => {
                        let mask = bit(r);
                        if mask != 0 && (uses(v) & !state.defined & !((1 << 11) - 1)) == 0 {
                            state.defined |= mask;
                        } else {
                            state.defined &= !mask;
                        }
                    }
                    Effect::Ordered(Some(r), _) => state.defined &= !bit(r),
                    Effect::Opaque => state = State::default(),
                    _ => {}
                }
            }
            if matches!(i.flow, Flow::Call(Some(_))) && i.indirect.is_none() && state.bytes > 0 {
                sites.insert(i.address, state);
            } else {
                sites.remove(&i.address);
            }
            if matches!(i.flow, Flow::Call(_)) {
                state.defined &= !((1 << 11) - 1);
            }
        }
        for &to in &b.successors {
            // A terminal BL can retain its fallthrough in the initial
            // decode even when the next address is outside the graph.
            // Its incoming state is still known at the call itself.
            if b.instructions
                .last()
                .is_some_and(|i| matches!(i.flow, Flow::Call(Some(_))) && i.next == to)
                && g.blocks.binary_search_by_key(&to, |b| b.address).is_err()
            {
                continue;
            }
            let changed = if let Some(old) = entry.get_mut(&to) {
                old.meet(state)
            } else {
                entry.insert(to, state);
                true
            };
            if changed {
                pending.push_back(to);
            }
        }
    }
    Some(sites)
}

fn fits(p: &Expr, width: u8, bytes: i64) -> bool {
    !frame::references(p, "sp")
        || frame::offset(p, "sp").is_some_and(|k| {
            k >= 0
                && k.checked_add(i64::from(width.div_ceil(8)))
                    .is_some_and(|end| end <= bytes)
        })
}

// Machine results have a separate proof in helper_outputs.
// A plain returning helper must actually write the caller's storage.
fn supported(g: &Graph, bytes: i64) -> bool {
    let [block] = g.blocks.as_slice() else {
        return false;
    };
    let Some((last, body)) = block.instructions.split_last() else {
        return false;
    };
    let mut store = false;
    if body.is_empty()
        || body.len() > 10
        || !g.warnings.is_empty()
        || last.indirect.is_some()
        || !last.effects.is_empty()
    {
        return false;
    }
    // Only direct SP accesses have a checked displacement. Do not
    // dereference a derived pointer through a second register here.
    let mut derived = BTreeSet::<String>::new();
    for i in body {
        if !matches!(i.flow, Flow::Next) {
            return false;
        }
        for e in &i.effects {
            match e {
                Effect::Ordered(None, op) if op.kind == Access::Barrier => {}
                Effect::Set(r, _, v) if r != "sp" && !Abi::Arm64.preserved(r) && r != "x30" => {
                    if derived.iter().any(|reg| frame::references(v, reg)) {
                        return false;
                    }
                    derived.remove(r);
                    if frame::offset(v, "sp").is_some() {
                        derived.insert(r.clone());
                    }
                    let valid = match v {
                        Expr::Unary(op, p) if op.starts_with("load") => {
                            op[4..].parse().is_ok_and(|w| fits(p, w, bytes))
                        }
                        _ => fits(v, 8, bytes),
                    };
                    if !valid {
                        return false;
                    }
                }
                Effect::Store(w, p, v)
                    if frame::references(p, "sp") && fits(p, *w, bytes) && fits(v, 8, bytes) =>
                {
                    store = true
                }
                _ => return false,
            }
        }
    }
    matches!(last.flow, Flow::Tail(_)) || matches!(last.flow, Flow::Return) && store
}

impl Session<'_, '_> {
    pub(crate) fn observes_slices(&self, addr: u64) -> bool {
        self.callers.read().is_ok_and(|index| {
            index.targets.get(&addr).is_some_and(|o| {
                let e = &o.context;
                e.sites > 0 && !e.conflict && !e.slice_conflict
            })
        })
    }

    pub(crate) fn callers_skip_payload(&self, addr: u64) -> bool {
        self.callers.read().is_ok_and(|index| {
            index.targets.get(&addr).is_some_and(|o| {
                let e = &o.context;
                !e.payload_observable
                    && e.sites > 0
                    && e.guarded_owners.iter().all(|&owner| {
                        index.targets.get(&owner).is_some_and(|o| {
                            o.context.sites > 0
                                && !o.context.second_observable
                                && o.context
                                    .second_dependencies
                                    .is_subset(&index.unread_second)
                        })
                    })
            })
        })
    }

    pub(crate) fn callers_discard_scalar(&self, addr: u64) -> bool {
        self.callers.read().is_ok_and(|index| {
            index
                .targets
                .get(&addr)
                .is_some_and(|o| o.context.sites > 0 && !o.context.scalar_observable)
        })
    }

    pub(crate) fn recover_context(&self, g: &Graph, s: &mut ssa::Ssa) {
        if self.abi != Abi::Arm64
            || self.names.len() > 1024
            || g.count() > 11
            || g.blocks.len() != 1
        {
            return;
        }
        if matches!(s.blocks[0].exit, ssa::Exit::Machine(_))
            && let Some((_, inputs)) = packed_word(g)
        {
            for (id, v) in s.values.iter_mut().enumerate() {
                if matches!(v.op, ssa::Op::Unknown) && !v.clobbered && inputs.contains(&v.location)
                {
                    v.op = ssa::Op::Input;
                    v.location = format!("caller_{}", v.location);
                    v.ty = Type::Pointer { access_bits: None };
                    s.inputs.push(id);
                }
            }
            return;
        }
        let Ok(index) = self.callers.read() else {
            return;
        };
        let Some(e) = index.targets.get(&g.function.address).map(|o| &o.context) else {
            return;
        };
        let Some(state) = e.common else { return };
        // A single observed caller can supply explicit context inputs for
        // a tail adapter. Do not infer their values or allow dereferences.
        let address_only = !e.conflict
            && e.sites == 1
            && g.blocks[0].instructions.split_last().is_some_and(|(last, body)| {
                matches!(last.flow, Flow::Tail(_)) && body.iter().all(|i| match i.effects.as_slice() {
                    [Effect::Ordered(None, op)] => op.kind == Access::Barrier,
                    [Effect::Set(dst, 64, v)] if Abi::Arm64.args().contains(&dst.as_str()) => {
                        frame::offset(v, "sp").is_some_and(|k| k >= 0 && k <= state.bytes - 8 && k % 8 == 0)
                        || matches!(v, Expr::Reg(src, 64) if Abi::Arm64.args().contains(&src.as_str()))
                        || (19..=28).any(|n| {
                            let src = format!("x{n}");
                            state.defined & bit(&src) != 0 && frame::offset(v, &src)
                                .is_some_and(|k| (0..=4096).contains(&k) && k % 8 == 0)
                        })
                    }
                    _ => false,
                })
            });
        if state.bytes == 0
            || (e.sites < 2 && !address_only)
            || !(matches!(s.blocks[0].exit, ssa::Exit::Machine(_)) || supported(g, state.bytes))
        {
            return;
        }
        let mut ids = vec![];
        for (id, v) in s.values.iter().enumerate() {
            match &v.op {
                ssa::Op::Input if v.location == "sp" => ids.push(id),
                ssa::Op::Unknown
                    if !v.clobbered
                        && v.address == g.function.address
                        && bit(&v.location) & state.defined != 0 =>
                {
                    ids.push(id)
                }
                ssa::Op::Unknown | ssa::Op::UnspecifiedEntry => return,
                _ => {}
            }
        }
        // Match the implicit operand order used at each call.
        ids.sort_by_key(|&id| bit(&s.values[id].location));
        for id in ids {
            let v = &mut s.values[id];
            v.op = ssa::Op::Input;
            if v.location == "sp" {
                v.ty = Type::Pointer { access_bits: None };
            } else if v.ty == Type::Unknown {
                v.ty = Type::Bits(64);
            }
            v.location = format!("caller_{}", v.location);
            s.inputs.push(id);
        }
    }
}

// Identify short, straight-line helpers only when independent direct
// uses agree on the branch predicate or consume a changed saved register.
impl Session<'_, '_> {
    pub(crate) fn helper_outputs(&self, g: &Graph) -> Option<(Vec<String>, Vec<String>)> {
        if self.abi != Abi::Arm64
            || self.names.len() > 1024
            || !g.warnings.is_empty()
            || g.count() > 11
        {
            return None;
        }
        let [b] = g.blocks.as_slice() else {
            return None;
        };
        let (ret, body) = b.instructions.split_last()?;
        if ret.indirect.is_some() || !ret.effects.is_empty() {
            return None;
        }
        if let Some(io) = packed_word(g) {
            return Some(io);
        }
        let index = self.callers.read().ok()?;
        let e = &index.targets.get(&g.function.address)?.context;
        let state = e.common?;
        if e.sites < 2 || e.conflict {
            return None;
        }
        // Pure saved-register initializers cannot read caller memory.
        // A stack budget is irrelevant for this closed instruction set.
        if state.bytes == 0 {
            let initializer = matches!(ret.flow, Flow::Return)
                && body.iter().all(|i| {
                    let [Effect::Set(r, 32 | 64, Expr::Imm(_))] = i.effects.as_slice() else {
                        return false;
                    };
                    matches!(i.flow, Flow::Next)
                        && i.arm_flags.is_none()
                        && bit(r) != 0
                        && Abi::Arm64.preserved(r)
                });
            if !initializer {
                return None;
            }
        }
        // A tail copy can also return the destination in a saved
        // register. Keep both results and the original memory operation.
        if let Flow::Tail(t) = ret.flow {
            let [save, source, length] = body else {
                return None;
            };
            let [Effect::Set(dst, 64, Expr::Reg(src, 64))] = save.effects.as_slice() else {
                return None;
            };
            let [Effect::Set(a, 64, ptr)] = source.effects.as_slice() else {
                return None;
            };
            let [Effect::Set(b, 32 | 64, Expr::Imm(len))] = length.effects.as_slice() else {
                return None;
            };
            let off = frame::offset(ptr, "sp")?;
            if !body.iter().all(|i| matches!(i.flow, Flow::Next))
                || !matches!(
                    self.known_signature(t)?.symbol.as_str(),
                    "_memcpy" | "_memmove" | "memcpy" | "memmove"
                )
                || src != "x0"
                || !Abi::Arm64.preserved(dst)
                || e.any_consumed & bit(dst) == 0
                || a != "x1"
                || b != "x2"
                || off < 0
                || *len <= 0
                || off.checked_add(*len)? > state.bytes
            {
                return None;
            }
            return Some((vec!["x0".into(), dst.clone()], vec!["sp".into()]));
        }
        if !matches!(ret.flow, Flow::Return) {
            return None;
        }
        // A bounded store into the caller frame is an observable effect
        // even when all scratch results are dead. Preserve each clobber
        // and leave X0 alone instead of inventing an identity return.
        let writer = supported(g, state.bytes);
        let mut inputs_sp = false;
        let mut saved_write = false;
        let mut input_mask = 0;
        let mut local = 0;
        let mut written = BTreeSet::new();
        let mut available = state.defined;
        let mut flags = false;
        let mut frame = false;
        let mut observed = false;
        for i in body {
            if !matches!(i.flow, Flow::Next) {
                return None;
            }
            for effect in &i.effects {
                let mut valid = |v: &Expr| {
                    input_mask |= uses(v) & !local;
                    !frame::references(v, "sp")
                        && !frame::references(v, "x29")
                        && !frame::references(v, "x30")
                        && uses(v) & !available == 0
                };
                match effect {
                    Effect::Set(r, 32 | 64, v)
                        if r.strip_prefix('x')?
                            .parse::<u8>()
                            .ok()
                            .is_some_and(|n| (8..=28).contains(&n)) =>
                    {
                        saved_write |= Abi::Arm64.preserved(r);
                        if writer && frame::offset(v, "sp").is_some() {
                            inputs_sp = true;
                        } else if let Expr::Unary(op, p) = v
                            && let Some(width) = op.strip_prefix("load")
                        {
                            if frame::offset(p, "sp").is_none()
                                || !fits(p, width.parse().ok()?, state.bytes)
                            {
                                return None;
                            }
                            frame = true;
                        } else if !valid(v) {
                            return None;
                        }
                        observed |= e.consumed & bit(r) != 0;
                        local |= bit(r);
                        available |= bit(r);
                        written.insert(r.clone());
                    }
                    Effect::Store(_, _, v)
                        if writer && (frame::offset(v, "sp").is_some() || valid(v)) =>
                    {
                        inputs_sp = true;
                    }
                    Effect::Compare(a, b, _) if valid(a) && valid(b) => flags = true,
                    Effect::ZeroTest(v, _)
                        if valid(v) && i.arm_flags.as_ref().is_some_and(|a| a.guard.is_none()) =>
                    {
                        flags = true
                    }
                    _ => return None,
                }
            }
        }
        // A leaf changing callee-saved registers outside its own
        // frame has an explicit machine interface even if the first
        // use is beyond the caller's straight-line observation window.
        if (!frame && !writer && !saved_write) || written.is_empty() {
            return None;
        }
        let mut out = written.into_iter().collect::<Vec<_>>();
        out.sort_by_key(|r| bit(r));
        if flags {
            out.push(format!("flag_{}", e.predicate?));
        } else if (!observed && !writer && (frame || !saved_write)) || e.predicate.is_some() {
            return None;
        }
        let mut inputs = Vec::new();
        if frame || inputs_sp {
            inputs.push("sp".to_owned());
        }
        inputs.extend(
            (8..=28)
                .map(|n| format!("x{n}"))
                .filter(|r| input_mask & bit(r) != 0),
        );
        Some((out, inputs))
    }
}

// A packed-word loader has an explicit machine interface even when
// caller indexing stopped before its uses. Require every byte exactly
// once, no external operands, and a final write back to the address
// register. Return every changed scratch register as well.
fn packed_word(g: &Graph) -> Option<(Vec<String>, Vec<String>)> {
    let [block] = g.blocks.as_slice() else {
        return None;
    };
    let (ret, body) = block.instructions.split_last()?;
    let last = body.last()?;
    let [Effect::Set(base, 64, _)] = last.effects.as_slice() else {
        return None;
    };
    if !matches!(ret.flow, Flow::Return)
        || !ret.effects.is_empty()
        || ret.indirect.is_some()
        || bit(base) == 0
        || !Abi::Arm64.preserved(base)
    {
        return None;
    }
    let mut defined = BTreeSet::new();
    let mut bytes = 0u16;
    let mut loads = 0;
    fn closed(v: &Expr, defined: &BTreeSet<String>) -> bool {
        match v {
            Expr::Imm(_) => true,
            Expr::Reg(r, _) => defined.contains(r),
            Expr::Binary("<<" | ">>" | "|" | "&", a, b) => closed(a, defined) && closed(b, defined),
            _ => false,
        }
    }
    for i in body {
        let [Effect::Set(dst, 32 | 64, v)] = i.effects.as_slice() else {
            return None;
        };
        if !matches!(i.flow, Flow::Next) || i.arm_flags.is_some() || i.indirect.is_some() {
            return None;
        }
        if i.address != last.address && (bit(dst) == 0 || Abi::Arm64.preserved(dst)) {
            return None;
        }
        if let Expr::Unary(op, p) = v {
            let n = match op.as_str() {
                "load8" => 1,
                "load16" => 2,
                "load32" => 4,
                _ => return None,
            };
            let k = frame::offset(p, base)?;
            if !(0..=8 - n).contains(&k) {
                return None;
            }
            let mask = ((1u16 << n) - 1) << k;
            if bytes & mask != 0 {
                return None;
            }
            bytes |= mask;
            loads += 1;
        } else if !closed(v, &defined) {
            return None;
        }
        defined.insert(dst.clone());
    }
    if bytes != 255
        || loads < 2
        || !matches!(
            last.effects.first(),
            Some(Effect::Set(_, _, Expr::Binary(..)))
        )
    {
        return None;
    }
    Some((defined.into_iter().collect(), vec![base.clone()]))
}
