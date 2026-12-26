//! Promote fixed-size, non-overlapping local slots. Abort
//! promotion as a unit if the stack escapes or incoming stack offsets differ.
use super::*;

use crate::frame::{offset as local, references as contains};

// Both kinds of names exist only after checking that callees cannot
// clobber the slots. Neither represents a caller-saved CPU register.
pub(super) fn promoted_name(name: &str) -> bool {
    name.starts_with("slot_") || name.starts_with("stack_")
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Layout {
    delta: i64,
    released: bool,
    frame: Option<i64>,
    saves: BTreeMap<i64, String>,
}

fn replace_loads(
    e: &mut Expr,
    sp: &str,
    slot: &mut impl FnMut(&Expr, u8) -> Option<String>,
) -> Option<()> {
    match e {
        Expr::Unary(op, p) if op.starts_with("load") && contains(p, sp) => {
            let w = op.strip_prefix("load")?.parse().ok()?;
            *e = Expr::Reg(slot(p, w)?, w);
        }
        Expr::Unary(_, x) => replace_loads(x, sp, slot)?,
        Expr::Binary(_, x, y) => {
            replace_loads(x, sp, slot)?;
            replace_loads(y, sp, slot)?;
        }
        Expr::Select(c, x, y) => {
            replace_loads(c, sp, slot)?;
            replace_loads(x, sp, slot)?;
            replace_loads(y, sp, slot)?;
        }
        _ => {}
    }
    Some(())
}
pub(super) fn promote(
    g: &Graph,
    abi: Abi,
    prototypes: &Prototypes,
    allow_inputs: bool,
) -> Option<Promotion> {
    // Only after all integer argument registers have been observed may
    // aligned reads above the entry SP denote fixed stack parameters.
    let mut inputs = 0u16;
    let mut array = None;
    // Self calls use the same frame layout, one allocation deeper.
    // The complete walk must reject every incoming stack access and
    // escaping reference before any slot can be considered private.
    let recursive =
        abi == Abi::Arm64 && g.calls.iter().any(|c| c.target == Some(g.function.address));
    let allow_inputs = allow_inputs && !recursive;
    if !g.calls.is_empty() {
        // Darwin's TLV thunk takes only a statically identified
        // descriptor, never a stack address or outgoing stack argument.
        let tlv: BTreeSet<_> = g
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter(|i| i.tlv)
            .map(|i| i.address)
            .collect();
        for site in &g.calls {
            if tlv.contains(&site.address) {
                continue;
            }
            if recursive && site.target == Some(g.function.address) && !site.tail && !site.inferred
            {
                continue;
            }
            let p = prototypes.get(&site.target?)?;
            if site.tail && abi != Abi::SysV {
                return None;
            }
            // The slot walk below rejects escaping SP/FP values. An ARM64
            // callee reading only through register arguments therefore
            // cannot observe these private slots as outgoing arguments.
            if !(p.register_only
                || abi == Abi::Arm64 && (p.read_only || p.private_stack_safe) && !site.inferred)
            {
                if abi != Abi::Arm64 || array.is_some() {
                    return None;
                }
                array = Some(Array::find(g, site.address, p.output_bytes?)?);
            }
        }
    }
    let sp = if abi == Abi::Arm64 { "sp" } else { "rsp" };
    let fp = if abi == Abi::Arm64 { "x29" } else { "rbp" };
    let mut offsets = BTreeMap::from([(g.function.address, Layout::default())]);
    let mut queue = VecDeque::from([0]);
    let mut slots = BTreeMap::new();
    let mut writes = BTreeMap::new();
    let mut reused = BTreeSet::new();
    let mut rewritten = BTreeMap::new();
    while let Some(idx) = queue.pop_front() {
        let b = &g.blocks[idx];
        let Layout {
            mut delta,
            mut released,
            mut frame,
            mut saves,
        } = offsets[&b.address].clone();
        for (pos, i) in b.instructions.iter().enumerate() {
            let mut out = i.clone();
            out.effects.clear();
            // Pre-indexed pairs access the new allocation before the
            // lifter emits writeback. Addresses still use the old SP.
            let floor = if let Some(Effect::Set(r, 64, v)) = i.effects.last()
                && r == sp
            {
                delta.min(delta.checked_add(local(v, sp)?)?)
            } else {
                delta
            };
            // SysV compilers often reserve eight bytes with push rax,
            // overwrite part with a scalar and discard it with pop rcx.
            // Keep the SP changes. slots_defined must independently prove
            // every surviving read without relying on the padding write.
            let padding = abi == Abi::SysV
                && match i.effects.as_slice() {
                    [
                        Effect::Store(64, p, Expr::Reg(src, 64)),
                        Effect::Set(r, 64, v),
                    ] => {
                        i.address == g.function.address
                            && src == "rax"
                            && r == "rsp"
                            && p == v
                            && local(p, sp) == Some(-8)
                    }
                    [
                        Effect::Set(dst, 64, Expr::Unary(op, p)),
                        Effect::Set(r, 64, v),
                    ] => {
                        !abi.preserved(dst)
                            && !matches!(dst.as_str(), "rax" | "rdx")
                            && op == "load64"
                            && local(p, sp) == Some(0)
                            && r == "rsp"
                            && local(v, sp) == Some(8)
                            && matches!(&b.instructions[pos+1..],[ret] if matches!(ret.flow,Flow::Return) && ret.effects.is_empty())
                    }
                    _ => false,
                };
            for e in i.effects.iter().skip(usize::from(padding)) {
                if array.is_some_and(|a| a.setup == i.address) {
                    out.effects.push(Effect::Set(
                        "x8".into(),
                        64,
                        Expr::Reg("slot_buffer".into(), 64),
                    ));
                    continue;
                }
                if let Effect::Set(r, 64, v) = e
                    && r == fp
                    && local(v, sp).is_some()
                {
                    if (abi != Abi::Arm64 && g.blocks.len() != 1) || frame.is_some() {
                        return None;
                    }
                    frame = Some(delta.checked_add(local(v, sp)?)?);
                    continue;
                }
                let mut slot = |addr: &Expr, w: u8| -> Option<String> {
                    let pos = delta.checked_add(local(addr, sp)?)?;
                    let end = pos.checked_add(i64::from(w / 8))?;
                    if allow_inputs && pos >= 0 && pos % 8 == 0 && pos < 64 && w == 64 {
                        inputs |= 1 << (pos / 8);
                        return Some(format!("stack_{:02}", pos / 8));
                    }
                    if pos < -1_048_576
                        || end > 0
                        || w > 64 && !(abi == Abi::Arm64 && w == 128)
                        || (pos < floor
                            && !(g.calls.is_empty() && abi == Abi::SysV && pos >= delta - 128))
                    {
                        return None;
                    }
                    if array.is_some_and(|a| pos < a.end && end > a.start) {
                        return None;
                    }
                    slots
                        .entry(pos)
                        .and_modify(|old: &mut i64| *old = (*old).max(end))
                        .or_insert(end);
                    Some(format!("slot_{pos}"))
                };
                let mut expr = e.clone();
                if let Some(base) = frame {
                    // Only accept simple frame-based addressing until the
                    // matching frame restore. Do not promote an escaping FP.
                    let normalize = |p: &mut Expr| -> Option<()> {
                        if contains(p, fp) {
                            let relative = base.checked_sub(delta)?.checked_add(local(p, fp)?)?;
                            *p = Expr::Reg(sp.into(), 64).bin("+", Expr::Imm(relative));
                        }
                        Some(())
                    };
                    match &mut expr {
                        Effect::Set(r, _, Expr::Unary(op, p)) if op.starts_with("load") => {
                            normalize(p)?;
                            if r == fp {
                                frame = None;
                            }
                        }
                        Effect::Store(_, p, v) if !contains(v, fp) => normalize(p)?,
                        Effect::Set(r, _, v) if r == fp || contains(v, fp) => return None,
                        Effect::Compare(a, b, _) if contains(a, fp) || contains(b, fp) => {
                            return None;
                        }
                        Effect::ZeroTest(a, _) | Effect::WriteNzcv(a) if contains(a, fp) => {
                            return None;
                        }
                        Effect::Store(..) => return None,
                        _ => {}
                    }
                }
                if let Some(a) = array
                    && let Effect::Set(_, _, Expr::Unary(op, p)) = &mut expr
                    && let Some(bits) = op.strip_prefix("load").and_then(|w| w.parse::<i64>().ok())
                    && let Some(off) = local(p, sp)
                {
                    let pos = delta.checked_add(off)?;
                    let end = pos.checked_add(bits / 8)?;
                    if pos >= a.start && end <= a.end {
                        if i.address <= a.call {
                            return None;
                        }
                        **p =
                            Expr::Reg("slot_buffer".into(), 64).bin("+", Expr::Imm(pos - a.start));
                    }
                }
                {
                    match &expr {
                        Effect::Store(w, p, v) if contains(p, sp) => {
                            let pos = delta.checked_add(local(p, sp)?)?;
                            if let Some(old) = writes.insert(pos, *w)
                                && old != *w
                            {
                                if old > 64 || *w > 64 {
                                    return None;
                                }
                                reused.insert(pos);
                                writes.insert(pos, old.max(*w));
                            }
                            if pos >= 0 || saves.contains_key(&pos) {
                                return None;
                            }
                            if let (64, Expr::Reg(r, 64)) = (*w, v)
                                && (abi.preserved(r) || r == "x30")
                                && r != sp
                                // The original save stays live until its matching
                                // reload. Subsequent spills hold ordinary locals.
                                && !saves.values().any(|saved| saved == r)
                            {
                                if saves.len() >= 64 {
                                    return None;
                                }
                                saves.insert(pos, r.clone());
                            }
                        }
                        Effect::Set(r, _, Expr::Unary(op, p))
                            if op.starts_with("load") && contains(p, sp) =>
                        {
                            let pos = delta.checked_add(local(p, sp)?)?;
                            if let Some(saved) = saves.remove(&pos)
                                && (saved != *r || op != "load64")
                            {
                                return None;
                            }
                        }
                        _ => {}
                    }
                }
                match &mut expr {
                    Effect::Set(_, _, a) | Effect::ZeroTest(a, _) => {
                        replace_loads(a, sp, &mut slot)?
                    }
                    Effect::Compare(a, b, _) => {
                        replace_loads(a, sp, &mut slot)?;
                        replace_loads(b, sp, &mut slot)?;
                    }
                    _ => {}
                }
                let e = match &expr {
                    Effect::Set(r, 64, v) if r == sp => {
                        let adjustment = local(v, sp)?;
                        // An identical offset in a later allocation starts a
                        // new lifetime. Do not carry slot definitions across it.
                        if released && adjustment < 0 {
                            return None;
                        }
                        released |= adjustment > 0;
                        delta = delta.checked_add(adjustment)?;
                        if !(-1_048_576..=0).contains(&delta) {
                            return None;
                        }
                        continue;
                    }
                    Effect::Store(w, p, v) if contains(p, sp) && !contains(v, sp) => {
                        Effect::Set(slot(p, *w)?, *w, v.clone())
                    }
                    Effect::Store(_, addr, v) if !contains(addr, sp) && !contains(v, sp) => expr,
                    Effect::Store(..) | Effect::Ordered(..) | Effect::Opaque => return None,
                    Effect::Set(r, _, v) if r == sp || contains(v, sp) => return None,
                    Effect::Compare(a, b, _) if contains(a, sp) || contains(b, sp) => {
                        Effect::UnknownFlags
                    }
                    Effect::ZeroTest(a, _) if contains(a, sp) => Effect::UnknownFlags,
                    _ => expr,
                };
                out.effects.push(e);
            }
            if matches!(i.flow, Flow::Return | Flow::Tail(_))
                && (delta != 0 || frame.is_some() || !saves.is_empty())
            {
                return None;
            }
            if let Flow::If(c, _) = &i.flow
                && (contains(c, sp) || frame.is_some() && contains(c, fp))
            {
                return None;
            }
            rewritten.insert(i.address, out);
        }
        let layout = Layout {
            delta,
            released,
            frame,
            saves,
        };
        for &to in &b.successors {
            match offsets.insert(to, layout.clone()) {
                Some(old) if old != layout => return None,
                None => queue.push_back(g.blocks.binary_search_by_key(&to, |b| b.address).ok()?),
                _ => {}
            }
        }
    }
    // A hole could mean a packed or mixed layout. Never renumber it.
    if inputs & (inputs + 1) != 0 {
        return None;
    }
    narrow_reads(&slots, &writes, &reused, &mut rewritten)?;
    if !slots_defined(g, &rewritten) {
        return None;
    }
    Some(Promotion {
        array,
        code: rewritten,
    })
}

/// Do not silently turn a read from an uninitialised path into a new
/// parameter or lose the original memory access. Intersect definitions at
/// joins, rechecking uses whenever another predecessor removes a fact.
fn slots_defined(g: &Graph, code: &BTreeMap<u64, Inst>) -> bool {
    fn valid(e: &Expr, def: &BTreeMap<&str, u8>) -> bool {
        match e {
            Expr::Reg(r, width) => {
                !r.starts_with("slot_") || r == "slot_buffer" || def.get(r.as_str()) == Some(width)
            }
            Expr::Unary(_, x) => valid(x, def),
            Expr::Binary(_, x, y) => valid(x, def) && valid(y, def),
            Expr::Select(c, t, f) => valid(c, def) && valid(t, def) && valid(f, def),
            _ => true,
        }
    }
    let mut queue = VecDeque::from([0]);
    let mut incoming = BTreeMap::from([(g.function.address, BTreeMap::new())]);
    let mut fuel = 8192;
    while let Some(idx) = queue.pop_front() {
        let b = &g.blocks[idx];
        let mut def = incoming[&b.address].clone();
        for i in &b.instructions {
            if fuel == 0 || def.len() > 256 {
                return false;
            }
            fuel -= 1;
            for e in &code[&i.address].effects {
                match e {
                    Effect::Set(r, width, v) => {
                        if !valid(v, &def) {
                            return false;
                        }
                        if r.starts_with("slot_") {
                            def.insert(r.as_str(), *width);
                        }
                    }
                    Effect::Compare(a, b, _) | Effect::Store(_, a, b)
                        if !valid(a, &def) || !valid(b, &def) =>
                    {
                        return false;
                    }
                    Effect::ZeroTest(v, _) | Effect::WriteNzcv(v) if !valid(v, &def) => {
                        return false;
                    }
                    _ => {}
                }
            }
        }
        for &pc in &b.successors {
            if let Some(prior) = incoming.get_mut(&pc) {
                let n = prior.len();
                prior.retain(|name, width| def.get(name) == Some(width));
                if n == prior.len() {
                    continue;
                }
            } else {
                incoming.insert(pc, def.clone());
            }
            let Ok(next) = g.blocks.binary_search_by_key(&pc, |b| b.address) else {
                return false;
            };
            queue.push_back(next);
        }
    }
    true
}

/// Identify one fixed allocation for the explicit-memory renderer. Keep its
/// original SSA and every load/store. Substituting a byte array for the base
/// requires a balanced allocation and no other uses of the entry SP.
pub(super) fn array(s: &Ssa, g: &Graph) -> Option<(Id, i64)> {
    let input = s
        .values
        .iter()
        .position(|v| v.location == "sp" && matches!(v.op, Op::Input))?;
    let mut uses = vec![];
    for (id, v) in s.values.iter().enumerate() {
        v.op.visit(&mut |src, _| {
            if src == input {
                uses.push(id)
            }
        });
    }
    for b in &s.blocks {
        let mut escapes = false;
        b.exit.visit(&mut |src, _| escapes |= src == input);
        if escapes {
            return None;
        }
    }
    let [id] = uses.as_slice() else { return None };
    let v = &s.values[*id];
    let Op::Assign(Term::Binary("-", a, n)) = &v.op else {
        return None;
    };
    let Term::Const(bytes @ 1..=1_048_576) = **n else {
        return None;
    };
    if v.location != "sp"
        || **a != Term::Value(input, 64)
        || bytes % 16 != 0
        || !s.blocks.first()?.steps.contains(id)
    {
        return None;
    }
    let mut incoming = BTreeMap::from([(g.function.address, 0i64)]);
    let mut q = VecDeque::from([0]);
    while let Some(idx) = q.pop_front() {
        let b = &g.blocks[idx];
        let mut d = incoming[&b.address];
        for i in &b.instructions {
            for e in &i.effects {
                if let Effect::Set(r, _, x) = e
                    && r == "sp"
                {
                    let adjust = local(x, "sp")?;
                    if (adjust < 0 && i.address != v.address)
                        || adjust.unsigned_abs() != bytes as u64
                    {
                        return None;
                    }
                    d = d.checked_add(adjust)?;
                    if d != 0 && d != -bytes {
                        return None;
                    }
                }
            }
            if matches!(i.flow, Flow::Return | Flow::Tail(_)) && d != 0 {
                return None;
            }
        }
        for to in &b.successors {
            match incoming.insert(*to, d) {
                Some(prior) if prior != d => return None,
                None => q.push_back(g.blocks.binary_search_by_key(to, |b| b.address).ok()?),
                _ => {}
            }
        }
    }
    Some((*id, bytes))
}

pub(super) struct Promotion {
    pub code: BTreeMap<u64, Inst>,
    pub array: Option<Array>,
}

#[derive(Clone, Copy)]
pub(super) struct Array {
    pub start: i64,
    pub end: i64,
    pub setup: u64,
    pub(super) call: u64,
}

impl Array {
    // Accept just one direct stack address in a straight-line caller. No
    // intervening use of the pointer, SP change or other escape is allowed.
    fn find(g: &Graph, call: u64, size: i64) -> Option<Self> {
        let [b] = g.blocks.as_slice() else {
            return None;
        };
        let mut delta = 0i64;
        let mut array = None;
        for i in &b.instructions {
            if i.address == call {
                return array;
            }
            if !matches!(i.flow, Flow::Next) {
                return None;
            }
            if let [Effect::Set(r, 64, e)] = i.effects.as_slice()
                && r == "x8"
                && let Some(off) = local(e, "sp")
            {
                let start = delta.checked_add(off)?;
                let end = start.checked_add(size)?;
                if array.is_some() || off < 0 || end > 0 {
                    return None;
                }
                array = Some(Self {
                    start,
                    end,
                    setup: i.address,
                    call,
                });
                continue;
            }
            for e in &i.effects {
                if let Effect::Set(r, 64, e) = e
                    && r == "sp"
                {
                    if array.is_some() {
                        return None;
                    }
                    delta = delta.checked_add(local(e, "sp")?)?;
                }
                if array.is_some() && !matches!(e,Effect::Set(r,_,v) if r!="x8"&&!contains(v,"x8"))
                {
                    return None;
                }
            }
        }
        None
    }
}

impl Ssa {
    /// Compute an exact, contiguous write footprint for simple producers.
    /// No hidden read, unknown store, call, or escaping copy of X8 can be
    /// ignored when using this to separate the caller's locals.
    pub(crate) fn output_extent(&self, protos: &Prototypes) -> Option<i64> {
        if self.convention != ReturnConvention::Indirect || self.blocks.len() != 1 {
            return None;
        }
        let out = self
            .inputs
            .iter()
            .copied()
            .find(|&id| self.values[id].location == "x8")?;
        let base = Term::Value(out, 64);
        let mut ranges = vec![];
        for v in &self.values {
            let mut uses = false;
            let mut check = |id, _| uses |= id == out;
            match &v.op {
                Op::Input if v.location != "sp" && !v.location.starts_with("stack_") => {}
                Op::Assign(t) if !t.loads() => t.visit(&mut check),
                Op::Store { address, value } => {
                    value.visit(&mut check);
                    let offset = match address {
                        addr if *addr == base => 0,
                        Term::Binary("+", a, n) if **a == base => {
                            let Term::Const(k @ 0..=1048576) = **n else {
                                return None;
                            };
                            k
                        }
                        _ => return None,
                    };
                    ranges.push((offset, offset + i64::from(v.bits / 8)));
                }
                Op::Call {
                    target: Some(t),
                    output: Some(id),
                    arguments,
                    partial: false,
                    tail: true,
                    ..
                } if *id == out && !arguments.contains(&out) => {
                    ranges.push((0, protos.get(t)?.output_bytes?));
                }
                _ => return None,
            }
            if uses {
                return None;
            }
        }
        ranges.sort_unstable();
        let mut size = 0;
        for (start, end) in ranges {
            if start != size {
                return None;
            }
            size = end;
        }
        (size > 0).then_some(size)
    }
}

// Little-endian scalar subloads can share a single SSA definition.
// All writes must define the entire parent independently of traversal
// order. The existing path intersection still checks initialization.
fn narrow_reads(
    slots: &BTreeMap<i64, i64>,
    writes: &BTreeMap<i64, u8>,
    reused: &BTreeSet<i64>,
    code: &mut BTreeMap<u64, Inst>,
) -> Option<()> {
    let mut end = i64::MIN;
    for (&start, &width) in writes {
        if start < end {
            return None;
        }
        end = start.checked_add(i64::from(width / 8))?;
    }
    let mut views = BTreeMap::new();
    for (&start, &limit) in slots {
        let (&base, &width) = writes.range(..=start).next_back()?;
        if limit > base + i64::from(width / 8) {
            return None;
        }
        // A new narrower lifetime cannot supply the high bytes of an old
        // variable. Require exact width on every reaching path in slots_defined.
        if reused.contains(&base) {
            if start != base {
                return None;
            }
            continue;
        }
        views.insert(format!("slot_{start}"), (base, width, (start - base) * 8));
    }
    for effect in code.values_mut().flat_map(|i| &mut i.effects) {
        match effect {
            Effect::Set(_, _, v) | Effect::ZeroTest(v, _) | Effect::WriteNzcv(v) => {
                extract(v, &views)?
            }
            Effect::Compare(a, b, _) | Effect::Store(_, a, b) => {
                extract(a, &views)?;
                extract(b, &views)?;
            }
            _ => {}
        }
    }
    Some(())
}
fn extract(e: &mut Expr, views: &BTreeMap<String, (i64, u8, i64)>) -> Option<()> {
    match e {
        Expr::Reg(r, w) if let Some(&(base, full, shift)) = views.get(r) => {
            if *w == full && shift == 0 {
                return Some(());
            }
            if full > 64 || !matches!(*w, 8 | 16 | 32) || shift + i64::from(*w) > i64::from(full) {
                return None;
            }
            *e = Expr::Reg(format!("slot_{base}"), full)
                .bin(">>", Expr::Imm(shift))
                .bin("&", Expr::Imm((1i64 << *w) - 1));
        }
        Expr::Unary(_, x) => extract(x, views)?,
        Expr::Binary(_, a, b) => {
            extract(a, views)?;
            extract(b, views)?;
        }
        Expr::Select(c, a, b) => {
            extract(c, views)?;
            extract(a, views)?;
            extract(b, views)?;
        }
        _ => {}
    }
    Some(())
}

// A pointer spilled and reloaded within a leaf can alias other locals.
// Keep one shared byte allocation and every memory operation, rather than
// treating its component slots as independent variables.
pub(super) fn spilled_address(g: &Graph, abi: Abi) -> Option<Promotion> {
    let [b] = g.blocks.as_slice() else {
        return None;
    };
    if !g.calls.is_empty()
        || !g.warnings.is_empty()
        || !matches!(b.instructions.last()?.flow, Flow::Return)
    {
        return None;
    }
    let sp = if abi == Abi::Arm64 { "sp" } else { "rsp" };
    let mut delta = 0i64;
    let mut floor = 0i64;
    let mut aliases = BTreeSet::new();
    let mut spill = false;
    let mut setup = None;
    // Require one allocation or the System V leaf red zone. Reject
    // writebacks combined with memory accesses and dynamic adjustments.
    for i in &b.instructions {
        for effect in &i.effects {
            match effect {
                Effect::Set(r, 64, v) if r == sp => {
                    if i.effects.len() != 1 {
                        return None;
                    }
                    let step = local(v, sp)?;
                    if step < 0 {
                        if floor != 0 || setup.is_some() || step < -1_048_576 {
                            return None;
                        }
                        floor = step;
                        setup = Some(i.address);
                    } else if delta >= 0 || step != -delta {
                        return None;
                    }
                    delta = delta.checked_add(step)?;
                }
                Effect::Set(r, _, v) => {
                    aliases.remove(r);
                    if local(v, sp).is_some() {
                        aliases.insert(r.clone());
                    }
                }
                Effect::Store(w, p, v) if contains(p, sp) => {
                    let pos = delta.checked_add(local(p, sp)?)?;
                    if pos.checked_add(i64::from(w.div_ceil(8)))? > 0 {
                        return None;
                    }
                    if abi == Abi::SysV && setup.is_none() && pos >= -128 {
                        floor = floor.min(pos);
                    }
                    if pos < floor {
                        return None;
                    }
                    spill |= *w == 64
                        && (local(v, sp).is_some()
                            || matches!(v,Expr::Reg(r,64) if aliases.contains(r)));
                }
                Effect::Opaque | Effect::Ordered(..) => return None,
                _ => {}
            }
        }
    }
    if !spill || delta != 0 || floor >= 0 {
        return None;
    }
    let mut code = BTreeMap::new();
    for i in &b.instructions {
        let mut out = i.clone();
        out.effects.clear();
        for effect in &i.effects {
            let mut e = effect.clone();
            match &mut e {
                Effect::Set(r, 64, v) if r == sp => {
                    delta = delta.checked_add(local(v, sp)?)?;
                    continue;
                }
                Effect::Set(_, _, v) => rebase(v, sp, delta, floor, 0)?,
                Effect::Store(w, p, v) => {
                    rebase(p, sp, delta, floor, *w)?;
                    rebase(v, sp, delta, floor, 0)?;
                }
                Effect::Compare(a, b, _) if !contains(a, sp) && !contains(b, sp) => {}
                Effect::ZeroTest(a, _) | Effect::WriteNzcv(a) if !contains(a, sp) => {}
                Effect::UnknownFlags => {}
                _ => return None,
            }
            out.effects.push(e);
        }
        code.insert(i.address, out);
    }
    Some(Promotion {
        code,
        array: Some(Array {
            start: floor,
            end: 0,
            setup: setup.unwrap_or(b.address),
            call: 0,
        }),
    })
}

fn rebase(v: &mut Expr, sp: &str, delta: i64, floor: i64, width: u8) -> Option<()> {
    if !contains(v, sp) {
        return Some(());
    }
    if let Some(off) = local(v, sp) {
        let start = delta.checked_add(off)?;
        let end = start.checked_add(i64::from(width.div_ceil(8)))?;
        if start < floor || start >= 0 || end > 0 {
            return None;
        }
        *v = Expr::Reg("slot_buffer".into(), 64).bin("+", Expr::Imm(start - floor));
        return Some(());
    }
    match v {
        Expr::Unary(op, p) if op.starts_with("load") => {
            rebase(p, sp, delta, floor, op[4..].parse().ok()?)
        }
        Expr::Unary(_, x) => rebase(x, sp, delta, floor, 0),
        Expr::Binary(_, a, b) if width == 0 => {
            rebase(a, sp, delta, floor, 0)?;
            rebase(b, sp, delta, floor, 0)
        }
        _ => None,
    }
}
