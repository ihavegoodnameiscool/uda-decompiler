//! Evidence for AAPCS64 and System V integer results. An X8 output is a separate operand, never
//! integer argument nine. Both sides must support a two-register result.
use super::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub enum ReturnConvention {
    #[default]
    Scalar,
    /// The function writes through the incoming X8 on each normal path.
    Indirect,
    /// Keep an independent X0 definition alongside the output buffer.
    BufferAndValue,
    /// The second register is defined on every returning path and consumed by a caller.
    Pair { second_bits: u8 },
}
impl ReturnConvention {
    pub fn buffer(self) -> bool {
        matches!(self, Self::Indirect | Self::BufferAndValue)
    }
    pub(crate) fn scalar(&self) -> bool {
        *self == Self::Scalar
    }
}
pub(super) type Results = BTreeMap<u64, ReturnConvention>;

/// Stop each path on an overwrite, another call or an unsupported effect.
/// A branch testing the first result can guard a use of the second result.
pub(super) fn reads_second(g: &Graph, b: &Block, start: usize, reg: &str) -> bool {
    let uses = |v: &Expr| frame::references(v, reg);
    let mut pending = vec![(b, start)];
    let mut seen = BTreeSet::new();
    let mut fuel = 64;
    'path: while let Some((block, offset)) = pending.pop() {
        if !seen.insert((block.address, offset)) {
            continue;
        }
        for i in &block.instructions[offset..] {
            if fuel == 0 {
                return false;
            }
            fuel -= 1;
            for e in &i.effects {
                match e {
                    Effect::Set(r, _, v) => {
                        if uses(v) {
                            return true;
                        }
                        if r == reg {
                            continue 'path;
                        }
                    }
                    Effect::Compare(a, b, _) | Effect::Store(_, a, b) if uses(a) || uses(b) => {
                        return true;
                    }
                    Effect::ZeroTest(v, _) | Effect::WriteNzcv(v) if uses(v) => return true,
                    Effect::Ordered(out, op) => {
                        if op.operands.iter().any(uses) {
                            return true;
                        }
                        if out.as_deref() == Some(reg) {
                            continue 'path;
                        }
                    }
                    Effect::Opaque => continue 'path,
                    _ => {}
                }
            }
            match &i.flow {
                Flow::If(c, _) if uses(c) => return true,
                Flow::Call(None) if i.tlv => {}
                Flow::Next | Flow::If(..) | Flow::Jump(_) => {}
                _ => continue 'path,
            }
        }
        for dest in &block.successors {
            if let Ok(k) = g.blocks.binary_search_by_key(dest, |b| b.address) {
                pending.push((&g.blocks[k], 0));
            }
        }
    }
    false
}

/// Walk back from every returning exit to the defining direct call.
/// A shared epilogue is transparent only if all incoming paths forward
/// the same target without consuming either result register.
pub(super) fn forwarded(g: &Graph, abi: Abi) -> Option<u64> {
    let second = abi.second_result()?;
    if ssa::exceeds_limits(g) {
        return None;
    }
    let mut pred = BTreeMap::<u64, Vec<usize>>::new();
    let mut todo = vec![];
    for (n, b) in g.blocks.iter().enumerate() {
        for &next in &b.successors {
            pred.entry(next).or_default().push(n)
        }
        let last = b.instructions.last()?;
        if b.successors.is_empty() && !last.no_return {
            if !matches!(last.flow, Flow::Tail(_) | Flow::Return) {
                return None;
            }
            todo.push(n);
        }
    }
    let mut target = None;
    let mut seen = BTreeSet::new();
    'block: while let Some(n) = todo.pop() {
        if !seen.insert(n) {
            continue;
        }
        let b = &g.blocks[n];
        for i in b.instructions.iter().rev() {
            if i.no_return || i.indirect.is_some() {
                return None;
            }
            match i.flow {
                Flow::Call(Some(t)) | Flow::Tail(t) => {
                    if target.replace(t).is_some_and(|old|old!=t){return None}
                    continue 'block;
                }
                Flow::Jump(_) | Flow::Return if i.effects.is_empty()=>{},
                Flow::Next if i.effects.iter().all(|e|matches!(e,Effect::Set(r,_,v) if (abi.preserved(r)||r=="x30") && !frame::references(v,second) && !frame::references(v,abi.result())))=>{},
                _=>return None,
            }
        }
        if b.address == g.function.address {
            return None;
        }
        todo.extend(pred.get(&b.address)?);
    }
    target
}

fn bit(r: &str) -> u32 {
    r.strip_prefix('x')
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| *n < 31)
        .map_or(0, |n| 1 << n)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct State {
    aliases: u32,
    stored: bool,
    scalar: bool,
    second: u8,
}
impl State {
    fn join(self, b: Self) -> Self {
        Self {
            aliases: self.aliases & b.aliases,
            stored: self.stored && b.stored,
            scalar: self.scalar || b.scalar,
            second: if self.second == 0 || b.second == 0 {
                0
            } else {
                self.second.max(b.second)
            },
        }
    }
    fn alias(&self, v: &Expr) -> bool {
        matches!(v,Expr::Reg(r,64) if self.aliases&bit(r)!=0)
    }
    fn destination(&self, v: &Expr) -> bool {
        self.alias(v)
            || matches!(v,Expr::Binary("+",base,n) if self.alias(base)&&matches!(**n,Expr::Imm(0..=1048576)))
    }
    fn write(&mut self, r: &str, w: u8, alias: bool, second: &str) {
        self.aliases &= !bit(r);
        if alias {
            self.aliases |= bit(r);
        }
        if r == "x0" {
            self.scalar = true
        }
        if r == second {
            self.second = w.max(32)
        }
    }
}

/// Monotone must-analysis at joins. No evidence from paths ending in traps.
/// Bound work independently of the caller and type-propagation budgets.
pub(super) fn infer(
    g: &Graph,
    pair_use: bool,
    known: &Results,
    second: &str,
) -> Option<ReturnConvention> {
    if ssa::exceeds_limits(g)
        || g.blocks.is_empty()
        || g.warnings.iter().any(|w| {
            !w.starts_with("control stops at ") && !w.starts_with("unresolved indirect call at ")
        })
    {
        return None;
    }
    let mut entries = vec![None; g.blocks.len()];
    entries[0] = Some(State {
        aliases: if second == "x1" { 1 << 8 } else { 0 },
        stored: false,
        scalar: false,
        second: 0,
    });
    let mut work = VecDeque::from([0]);
    let mut exits: Option<State> = None;
    let mut fuel = 8192usize;
    while let Some(idx) = work.pop_front() {
        let mut s = entries[idx]?;
        let b = &g.blocks[idx];
        fuel = fuel.checked_sub(b.instructions.len() + 1)?;
        for i in &b.instructions {
            for e in &i.effects {
                match e {
                    Effect::Set(r, w, v) => s.write(r, *w, *w == 64 && s.alias(v), second),
                    Effect::Store(_, addr, _) => s.stored |= s.destination(addr),
                    Effect::Ordered(Some(r), op) => s.write(r, op.bits, false, second),
                    Effect::Opaque => return None,
                    _ => {}
                }
            }
            match i.flow {
                Flow::Call(None) if i.tlv => {
                    s.aliases &= 0x3ff8_fffe;
                    s.scalar = false;
                }
                Flow::Call(_) | Flow::Tail(_) => {
                    let conv = match i.flow {
                        Flow::Call(Some(t)) | Flow::Tail(t) => {
                            known.get(&t).copied().unwrap_or_default()
                        }
                        _ => ReturnConvention::Scalar,
                    };
                    s.stored |= conv.buffer() && s.aliases & (1 << 8) != 0;
                    s.aliases &= 0x3ff8_0000; // X19..X29 only.
                    s.scalar = conv == ReturnConvention::BufferAndValue;
                    s.second = match conv {
                        ReturnConvention::Pair { second_bits } => second_bits,
                        _ => 0,
                    };
                }
                Flow::Indirect => return None,
                _ => {}
            }
            if !i.no_return && matches!(i.flow, Flow::Return | Flow::Tail(_)) {
                exits = Some(exits.map_or(s, |prev| prev.join(s)));
            }
        }
        for to in &b.successors {
            let next = g.blocks.binary_search_by_key(to, |b| b.address).ok()?;
            let merged = entries[next].map_or(s, |prior| prior.join(s));
            if entries[next] != Some(merged) {
                entries[next] = Some(merged);
                work.push_back(next);
            }
        }
    }
    let end = exits?;
    if end.stored {
        Some(if end.scalar {
            ReturnConvention::BufferAndValue
        } else {
            ReturnConvention::Indirect
        })
    } else if pair_use && second == "x1" && end.second == 0 && checked_span(g) {
        Some(ReturnConvention::Pair { second_bits: 64 })
    } else if pair_use && end.second != 0 {
        Some(ReturnConvention::Pair {
            second_bits: end.second,
        })
    } else {
        None
    }
}

impl Session<'_, '_> {
    pub(super) fn results(&self, root: &Graph, nearby: &[Graph]) -> Results {
        let mut out = Results::new();
        let Some(reg) = self.abi.second_result() else {
            return out;
        };
        let mut second = self.second_uses(root, nearby);
        // Include direct evidence even before desktop indexing has finished.
        for g in std::iter::once(root).chain(nearby) {
            for b in &g.blocks {
                for (n, i) in b.instructions.iter().enumerate() {
                    if let Flow::Call(Some(t)) = i.flow
                        && !i.no_return
                        && i.indirect.is_none()
                        && reads_second(g, b, n + 1, reg)
                    {
                        second.insert(t);
                    }
                }
            }
        }
        // Demand travels down wrappers, definitions back up. Process
        // children before parents even if both are also direct siblings.
        let graphs: BTreeMap<_, _> = std::iter::once(root)
            .chain(nearby)
            .map(|g| (g.function.address, g))
            .collect();
        let edges: BTreeMap<_, _> = graphs
            .iter()
            .filter_map(|(&a, g)| forwarded(g, self.abi).map(|t| (a, t)))
            .collect();
        let mut pending: Vec<_> = second.iter().copied().collect();
        while let Some(a) = pending.pop() {
            if let Some(&t) = edges.get(&a)
                && second.insert(t)
            {
                pending.push(t);
            }
        }
        let mut seen = BTreeSet::new();
        for g in nearby.iter().rev().chain([root]) {
            let mut addr = g.function.address;
            let mut path = Vec::new();
            while let Some(&child) = graphs.get(&addr)
                && seen.insert(addr)
            {
                path.push(child);
                let Some(&t) = edges.get(&addr) else { break };
                addr = t;
            }
            for child in path.into_iter().rev() {
                let addr = child.function.address;
                if let Some(conv) = infer(child, second.contains(&addr), &out, reg) {
                    out.insert(addr, conv);
                }
            }
        }
        out
    }
}

// Some ARM64 functions return a pointer and length, with no length on
// the null path. Keep the two facts together at joins: splitting them
// would lose the implication that nonzero X0 requires a defined X1.
fn conditional_pair(g: &Graph, sentinel: bool, mut nested: impl FnMut(u64) -> bool) -> bool {
    if !g.warnings.is_empty() || ssa::exceeds_limits(g) {
        return false;
    }
    let mut seen = BTreeSet::new();
    let mut todo = vec![(g.function.address, None, false)];
    let mut child_pairs = BTreeMap::new();
    let mut payload = false;
    let mut empty = false;
    while let Some((pc, mut tag, mut second)) = todo.pop() {
        if !seen.insert((pc, tag, second)) {
            continue;
        }
        let Ok(idx) = g.blocks.binary_search_by_key(&pc, |b| b.address) else {
            return false;
        };
        let b = &g.blocks[idx];
        for i in &b.instructions {
            for e in &i.effects {
                match e {
                    Effect::Set(r, w, v) if r == "x0" => {
                        tag = match v {
                            Expr::Imm(0) => Some(0),
                            Expr::Imm(-1) if sentinel && *w == 64 => Some(-1),
                            Expr::Unary(op, v)
                                if sentinel && *w == 64 && op == "~" && **v == Expr::Imm(0) =>
                            {
                                Some(-1)
                            }
                            _ => None,
                        }
                    }
                    Effect::Set(r, w, v) if r == "x1" => {
                        second = *w == 64 && (second || !frame::references(v, "x1"))
                    }
                    Effect::Opaque | Effect::Ordered(..) => return false,
                    _ => {}
                }
            }
            match i.flow {
                Flow::Call(dest) => {
                    tag = None;
                    second = i.indirect.is_none()
                        && !i.no_return
                        && dest.is_some_and(|t| {
                            t != g.function.address
                                && *child_pairs.entry(t).or_insert_with(|| nested(t))
                        });
                }
                Flow::Return if tag.is_some() => {
                    empty |= tag == Some(if sentinel { -1 } else { 0 })
                }
                Flow::Return if second => payload = true,
                Flow::Return | Flow::Tail(_) | Flow::Indirect | Flow::Stop => return false,
                _ => {}
            }
        }
        todo.extend(b.successors.iter().map(|&to| (to, tag, second)));
    }
    empty && payload
}

// A successful check reports whether the zero path can forward X1
// unchanged at a return. A producer must then check downstream uses.
pub(super) fn skips_payload(
    g: &Graph,
    pc: u64,
    sites: &[CallInputs],
    unknown: &BTreeMap<u64, u16>,
) -> Option<bool> {
    let block = &g.blocks[g
        .blocks
        .partition_point(|b| b.address <= pc)
        .checked_sub(1)?];
    let (test, body) = block.instructions.split_last()?;
    let call = body.last()?;
    if call.address != pc || call.indirect.is_some() || !matches!(call.flow, Flow::Call(Some(_))) {
        return None;
    }
    let Flow::If(Expr::Binary(op, l, r), dest) = &test.flow else {
        return None;
    };
    if !matches!(&**l,Expr::Reg(reg,64) if reg=="x0")
        || !matches!(**r, Expr::Imm(0))
        || !test.effects.is_empty()
    {
        return None;
    }
    let zero = match *op {
        "==" => *dest,
        "!=" => test.next,
        _ => return None,
    };
    payload_dead(g, zero, sites, unknown)
}

fn payload_dead(
    g: &Graph,
    zero: u64,
    sites: &[CallInputs],
    unknown: &BTreeMap<u64, u16>,
) -> Option<bool> {
    let mut forwarded = false;
    let mut seen = BTreeSet::new();
    let mut todo = vec![zero];
    let mut fuel = 512usize;
    let reads = |e: &Expr| frame::references(e, "x1");
    'path: while let Some(addr) = todo.pop() {
        if !seen.insert(addr) {
            continue;
        }
        let b = &g.blocks[g.blocks.binary_search_by_key(&addr, |b| b.address).ok()?];
        for i in &b.instructions {
            fuel = fuel.checked_sub(1)?;
            for e in &i.effects {
                match e {
                    Effect::Set(_, _, v) | Effect::WriteNzcv(v) | Effect::ZeroTest(v, _)
                        if reads(v) =>
                    {
                        return None;
                    }
                    Effect::Set(dst, _, _) if dst == "x1" => continue 'path,
                    Effect::Store(_, a, b) | Effect::Compare(a, b, _) if reads(a) || reads(b) => {
                        return None;
                    }
                    Effect::Ordered(..) | Effect::Opaque => return None,
                    _ => {}
                }
            }
            match &i.flow {
                Flow::Call(Some(_)) | Flow::Tail(_) if i.indirect.is_none() => {
                    let s = arguments::at(sites, i.address)?;
                    if s.partial && unknown.get(&s.target?).is_none_or(|m| m & 2 != 0)
                        || s.arguments.as_ref()?.iter().any(|a| a.register == "x1")
                    {
                        return None;
                    }
                    continue 'path;
                }
                Flow::Next | Flow::Jump(_) => {}
                Flow::Return => forwarded = true,
                Flow::If(c, _) if !reads(c) => {}
                _ => return None,
            }
        }
        todo.extend(b.successors.iter().copied());
    }
    Some(forwarded)
}

// Some producers return -1 on success, 0 without a payload, and
// (tag, payload) otherwise. The caller filters -1 and its terminal
// consumer must independently prove that the zero path ignores X1.
fn split_guard(
    g: &Graph,
    pc: u64,
    nearby: &[Graph],
    known: &BTreeMap<u64, u16>,
    unknown: &BTreeMap<u64, u16>,
) -> Option<()> {
    let block = |addr| {
        g.blocks
            .binary_search_by_key(&addr, |b| b.address)
            .ok()
            .map(|n| &g.blocks[n])
    };
    let b = g.blocks.get(
        g.blocks
            .partition_point(|b| b.address <= pc)
            .checked_sub(1)?,
    )?;
    let [.., call, cmp, br] = b.instructions.as_slice() else {
        return None;
    };
    let [Effect::ZeroTest(Expr::Binary("+", x, one), 64)] = cmp.effects.as_slice() else {
        return None;
    };
    let Flow::If(Expr::Condition("!="), dest) = br.flow else {
        return None;
    };
    if call.address != pc
        || call.indirect.is_some()
        || !matches!(call.flow, Flow::Call(Some(_)))
        || !matches!(&**x,Expr::Reg(r,64) if r=="x0")
        || **one != Expr::Imm(1)
        || dest == br.next
        || !br.effects.is_empty()
    {
        return None;
    }
    let success = block(br.next)?;
    let (ret, restore) = success.instructions.split_last()?;
    if !matches!(ret.flow, Flow::Return)
        || !ret.effects.is_empty()
        || restore.iter().any(|i| {
            !matches!(i.flow, Flow::Next)
                || i.effects.iter().any(
                    |e| !matches!(e, Effect::Set(r,_,v) if r!="x1" && !frame::references(v,"x1")),
                )
        })
    {
        return None;
    }
    let [consume] = block(dest)?.instructions.as_slice() else {
        return None;
    };
    let Flow::Call(Some(t)) = consume.flow else {
        return None;
    };
    if !consume.no_return || consume.indirect.is_some() || !consume.effects.is_empty() {
        return None;
    }
    let child = nearby.iter().find(|f| f.function.address == t)?;
    let branch = child.blocks.first()?.instructions.last()?;
    let Flow::If(Expr::Binary(op, l, r), target) = &branch.flow else {
        return None;
    };
    if !matches!(&**l,Expr::Reg(r,64) if r=="x0")
        || **r != Expr::Imm(0)
        || child.blocks.iter().any(|b| b.successors.contains(&t))
    {
        return None;
    }
    // The comparison must still refer to the incoming tag.
    for i in &child.blocks.first()?.instructions {
        if i.address != branch.address && !matches!(i.flow, Flow::Next)
            || i.effects.iter().any(|e| {
                matches!(e,Effect::Set(r,..) if r=="x0")
                    || matches!(e, Effect::Opaque | Effect::Ordered(..))
            })
        {
            return None;
        }
    }
    let zero = match *op {
        "==" => *target,
        "!=" => branch.next,
        _ => return None,
    };
    if !child.blocks.first()?.successors.contains(&zero) {
        return None;
    }
    let reads = render::walk(child, Abi::Arm64, false, Some(zero), None, |_, _, _| {});
    if (reads.observed | reads.uncertain) & 2 != 0 {
        return None;
    }
    for (target, live) in reads.forwards {
        if live & 2 != 0 && (known.get(&target)? | unknown.get(&target).unwrap_or(&0)) & 2 != 0 {
            return None;
        }
    }
    Some(())
}

// A status bit may guard an otherwise uninitialised x1. Track exact
// zero/one definitions separately through joins, including a late copy
// to x0 from a temporary. Never infer an unconditional pair signature.
fn status_pair(g: &Graph, zero: bool) -> bool {
    if !g.warnings.is_empty() || ssa::exceeds_limits(g) {
        return false;
    }
    let mut seen = BTreeSet::new();
    let mut work = vec![(g.function.address, 0u32, 0u32, false)];
    let mut exits = 0;
    let mut fuel = 8192usize;
    while let Some((pc, mut zeros, mut ones, mut second)) = work.pop() {
        if !seen.insert((pc, zeros, ones, second)) {
            continue;
        }
        let Ok(n) = g.blocks.binary_search_by_key(&pc, |b| b.address) else {
            return false;
        };
        let b = &g.blocks[n];
        let Some(left) = fuel.checked_sub(b.instructions.len()) else {
            return false;
        };
        fuel = left;
        for i in &b.instructions {
            for e in &i.effects {
                match e {
                    Effect::Set(r, w, v) => {
                        let m = bit(r);
                        // Both bits set denotes a Boolean whose value depends on flags.
                        let (z, o) = match v {
                            Expr::Imm(n) => (*n == 0, *n == 1),
                            Expr::Reg(src, _) => (zeros & bit(src) != 0, ones & bit(src) != 0),
                            Expr::Select(_, a, b)
                                if matches!(
                                    (&**a, &**b),
                                    (Expr::Imm(0), Expr::Imm(1)) | (Expr::Imm(1), Expr::Imm(0))
                                ) =>
                            {
                                (true, true)
                            }
                            _ => (false, false),
                        };
                        zeros = (zeros & !m) | if z { m } else { 0 };
                        ones = (ones & !m) | if o { m } else { 0 };
                        if r == "x1" {
                            second =
                                matches!(*w, 32 | 64) && (second || !frame::references(v, "x1"));
                        }
                    }
                    Effect::Ordered(Some(r), _) => {
                        zeros &= !bit(r);
                        ones &= !bit(r);
                        if r == "x1" {
                            second = false
                        }
                    }
                    Effect::Opaque => return false,
                    _ => {}
                }
            }
            match i.flow {
                Flow::Return if zeros & ones & 1 != 0 && !second => return false,
                Flow::Return if (if zero { zeros } else { ones }) & 1 != 0 && second => exits |= 2,
                Flow::Return if (if zero { ones } else { zeros }) & 1 != 0 => exits |= 1,
                Flow::Next | Flow::If(..) | Flow::Jump(_) => {}
                Flow::Call(Some(_)) if i.no_return => {}
                Flow::Call(_) => {
                    zeros = 0;
                    ones = 0;
                    second = false;
                }
                _ => return false,
            }
        }
        work.extend(b.successors.iter().map(|&to| (to, zeros, ones, second)));
    }
    exits == 3
}

// Follow moves of a status and its optional payload independently. A
// scratch copy is safe only when it dies on the empty edge, including
// at a tail transfer where X8 can carry an indirect result address.
fn scratch_dead(g: &Graph, pc: u64, reg: &str, nearby: &[Graph]) -> Option<()> {
    let mut block = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
    let mut fuel = 48usize;
    'path: loop {
        for i in &block.instructions {
            fuel = fuel.checked_sub(1)?;
            if i.indirect.is_some() || i.arm_flags.is_some() {
                return None;
            }
            for e in &i.effects {
                let Effect::Set(r, _, v) = e else { return None };
                if frame::references(v, reg) {
                    return None;
                }
                if r == reg {
                    return Some(());
                }
            }
            match i.flow {
                Flow::Next => {}
                Flow::Return => return Some(()),
                Flow::Tail(t) => {
                    let child = nearby.iter().find(|f| f.function.address == t)?;
                    block = child.blocks.first()?;
                    if block.address != t {
                        return None;
                    }
                    continue 'path;
                }
                _ => return None,
            }
        }
        return None;
    }
}

fn copied_guard(
    g: &Graph,
    nearby: &[Graph],
    rest: &[Inst],
    test: &Expr,
    success: u64,
    empty: u64,
) -> Option<()> {
    if rest.is_empty() || rest.len() > 8 {
        return None;
    }
    let Expr::Binary("&", r, mask) = test else {
        return None;
    };
    let Expr::Reg(check, 32 | 64) = &**r else {
        return None;
    };
    if **mask != Expr::Imm(1) {
        return None;
    }
    let mut status = 1u32;
    let mut payload = 2u32;
    for i in rest {
        if !matches!(i.flow, Flow::Next) || i.arm_flags.is_some() {
            return None;
        }
        let (dst, source) = match i.effects.as_slice() {
            [Effect::Set(dst, 64, Expr::Reg(src, 64))] => (dst, bit(src)),
            [Effect::Set(dst, 32 | 64, Expr::Imm(_))] => (dst, 0),
            _ => return None,
        };
        let d = bit(dst);
        if d == 0 {
            return None;
        }
        for set in [&mut status, &mut payload] {
            let copied = *set & source != 0;
            *set = (*set & !d) | if copied { d } else { 0 };
        }
    }
    if status & bit(check) == 0
        || payload.count_ones() != 1
        || !(8..=17).contains(&payload.trailing_zeros())
    {
        return None;
    }
    let reg = format!("x{}", payload.trailing_zeros());
    let b = &g.blocks[g
        .blocks
        .binary_search_by_key(&success, |b| b.address)
        .ok()?];
    reads_second(g, b, 0, &reg).then_some(())?;
    scratch_dead(g, empty, &reg, nearby)
}
fn status_guard(
    nearby: &[Graph],
    g: &Graph,
    pc: u64,
    zero: bool,
    sites: &[CallInputs],
    unknown: &BTreeMap<u64, u16>,
) -> Option<()> {
    let b = &g.blocks[g
        .blocks
        .partition_point(|b| b.address <= pc)
        .checked_sub(1)?];
    let (test, body) = b.instructions.split_last()?;
    let call = body.binary_search_by_key(&pc, |i| i.address).ok()?;
    let rest = body.get(call + 1..)?;
    let Flow::If(cond, t) = &test.flow else {
        return None;
    };
    if !test.effects.is_empty()
        || !matches!(body[call].flow, Flow::Call(Some(_)))
        || body[call].indirect.is_some()
        || *t == test.next
    {
        return None;
    }
    if let Expr::Binary(op, a, c) = cond
        && !rest.is_empty()
        && **c == Expr::Imm(0)
        && matches!(*op, "==" | "!=")
    {
        let (success, empty) = if (*op == "!=") != zero {
            (*t, test.next)
        } else {
            (test.next, *t)
        };
        return copied_guard(g, nearby, rest, a, success, empty);
    }
    let taken = match cond {
        Expr::Binary(op, a, c)
            if rest.is_empty()
                && **c == Expr::Imm(0)
                && matches!(*op, "==" | "!=")
                && matches!(&**a,Expr::Binary("&",r,k) if matches!(&**r,Expr::Reg(x,32|64) if x=="x0") && **k==Expr::Imm(1)) =>
        {
            *op == "!="
        }
        Expr::Condition(op) if matches!(*op, "==" | "!=") => {
            let (cmp, middle) = rest.split_first()?;
            let preserves_guard = |i: &Inst| {
                matches!(i.flow,Flow::Next) && !i.effects.is_empty() && i.arm_flags.is_none()
                    && i.effects.iter().all(|e|matches!(e,Effect::Set(dst,_,v) if dst!="x1" && !frame::references(v,"x1")))
            };
            if !matches!(cmp.effects.as_slice(),[Effect::Compare(Expr::Reg(r,_),Expr::Imm(1),_)] if r=="x0")
                || !middle.iter().all(preserves_guard)
            {
                return None;
            }
            *op == "=="
        }
        _ => return None,
    };
    let (success, empty) = if taken != zero {
        (*t, test.next)
    } else {
        (test.next, *t)
    };
    let b = &g.blocks[g
        .blocks
        .binary_search_by_key(&success, |b| b.address)
        .ok()?];
    reads_second(g, b, 0, "x1").then_some(())?;
    payload_dead(g, empty, sites, unknown).map(|_| ())
}

// A loop can carry both halves in preserved registers. Verify that the
// saved payload is overwritten on every empty path before any use.
fn saved_dead(g: &Graph, empty: u64, reg: &str) -> Option<()> {
    let mut todo = vec![empty];
    let mut seen = BTreeSet::new();
    let mut fuel = 256usize;
    'path: while let Some(pc) = todo.pop() {
        if !seen.insert(pc) {
            continue;
        }
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        let uses = |x: &Expr| frame::references(x, reg);
        for i in &b.instructions {
            fuel = fuel.checked_sub(1)?;
            if i.indirect.is_some()
                || i.arm_flags
                    .as_ref()
                    .and_then(|f| f.inputs.as_ref())
                    .is_some_and(|(x, y)| uses(x) || uses(y))
            {
                return None;
            }
            for e in &i.effects {
                match e {
                    Effect::Set(r, _, x) if !uses(x) => {
                        if r == reg {
                            continue 'path;
                        }
                    }
                    Effect::Store(_, x, y) | Effect::Compare(x, y, _) if !uses(x) && !uses(y) => {}
                    Effect::ZeroTest(x, _) if !uses(x) => {}
                    _ => return None,
                }
            }
            match &i.flow {
                Flow::If(c, _) if !uses(c) => {}
                Flow::Next | Flow::Jump(_) | Flow::Call(Some(_)) => {}
                _ => return None,
            }
        }
        if b.successors.is_empty() {
            return None;
        }
        todo.extend(&b.successors);
    }
    Some(())
}
fn saved_pair_guard(
    g: &Graph,
    pc: u64,
    sites: &[CallInputs],
    unknown: &BTreeMap<u64, u16>,
) -> Option<()> {
    let b = g.blocks.get(
        g.blocks
            .partition_point(|b| b.address <= pc)
            .checked_sub(1)?,
    )?;
    let (test, body) = b.instructions.split_last()?;
    let Flow::If(Expr::Binary(op, l, r), dst) = &test.flow else {
        return None;
    };
    if !matches!(&**l,Expr::Reg(r,64) if r=="x0")
        || **r != Expr::Imm(0)
        || !test.effects.is_empty()
        || *dst == test.next
    {
        return None;
    }
    let (empty, full) = match *op {
        "==" => (*dst, test.next),
        "!=" => (test.next, *dst),
        _ => return None,
    };
    let pos = body.binary_search_by_key(&pc, |i| i.address).ok()?;
    let call = &body[pos];
    if !matches!(call.flow, Flow::Call(Some(_))) || call.indirect.is_some() {
        return None;
    }
    let rest = &body[pos + 1..];
    let pair = if rest.is_empty() {
        let block = &g.blocks[g.blocks.binary_search_by_key(&full, |b| b.address).ok()?];
        block.instructions.get(..2)?
    } else {
        rest
    };
    let [first, second] = pair else { return None };
    let copy = |i: &Inst, src: &str| match i.effects.as_slice() {
        [Effect::Set(r, 64, Expr::Reg(x, 64))]
            if matches!(i.flow, Flow::Next) && x == src && r != "sp" && Abi::Arm64.preserved(r) =>
        {
            Some(r.clone())
        }
        _ => None,
    };
    let tag = copy(first, "x0")?;
    let payload = copy(second, "x1")?;
    if tag == payload {
        return None;
    }
    if !rest.is_empty() {
        saved_dead(g, empty, &payload)?;
    }
    (!payload_dead(g, empty, sites, unknown)?).then_some(())
}

pub(super) fn guarded_payloads(
    session: &Session,
    g: &Graph,
    nearby: &[Graph],
    sites: &mut [CallInputs],
    unknown: &BTreeMap<u64, u16>,
    known: &BTreeMap<u64, u16>,
) {
    let mut candidates = BTreeSet::new();
    for site in sites.iter() {
        let Some(args) = &site.arguments else {
            continue;
        };
        if site.target.is_none() || site.prototype.is_some() {
            continue;
        }
        let Some(first) = args.iter().find(|a| a.register == "x0") else {
            continue;
        };
        let Some(second) = args.iter().find(|a| a.register == "x1") else {
            continue;
        };
        for src in &second.sources {
            if let Source::Clobbered(pc) = src
                && first.sources.contains(&Source::CallResult(*pc))
            {
                candidates.insert(*pc);
            }
        }
    }
    let saved: BTreeSet<_> = sites
        .iter()
        .filter(|s| {
            s.target.is_some() && !s.partial && s.convention.scalar() && s.prototype.is_none()
        })
        .take(128)
        .filter_map(|s| saved_pair_guard(g, s.address, sites, unknown).map(|_| s.address))
        .collect();
    candidates.extend(&saved);
    let mut cache = BTreeMap::new();
    let mut valid = BTreeMap::new();
    let mut budget = 8usize;
    for pc in candidates.into_iter().take(64) {
        let Some(s) = arguments::at(sites, pc) else {
            continue;
        };
        if s.partial || !s.convention.scalar() || s.prototype.is_some() {
            continue;
        }
        let sentinel = !saved.contains(&pc) && skips_payload(g, pc, sites, unknown).is_none();
        if sentinel && split_guard(g, pc, nearby, known, unknown).is_none() {
            continue;
        }
        if let Some(t) = s.target
            && *cache.entry((t, sentinel)).or_insert_with(|| {
                nearby
                    .iter()
                    .find(|f| f.function.address == t)
                    .is_some_and(|child| {
                        conditional_pair(child, sentinel, |dest| {
                            if budget == 0 || dest == g.function.address || session.is_import(dest)
                            {
                                return false;
                            }
                            budget -= 1;
                            let decoded;
                            let c = if let Some(c) =
                                nearby.iter().find(|c| c.function.address == dest)
                            {
                                c
                            } else if let Ok(c) = session.graph_limit(dest, 512) {
                                decoded = c;
                                &decoded
                            } else {
                                return false;
                            };
                            matches!(
                                infer(c, true, &Results::new(), "x1"),
                                Some(ReturnConvention::Pair { second_bits: 64 })
                            )
                        })
                    })
            })
        {
            valid.insert(pc, sentinel);
        }
    }
    apply_guards(sites, &valid, &BTreeSet::new());
}

pub(super) fn guarded_status(
    g: &Graph,
    nearby: &[Graph],
    sites: &mut [CallInputs],
    unknown: &BTreeMap<u64, u16>,
) {
    let mut valid = BTreeMap::new();
    let mut zero_sites = BTreeSet::new();
    let mut statuses = BTreeMap::new();
    for s in sites
        .iter()
        .filter(|s| {
            !s.partial && s.convention.scalar() && s.prototype.is_none() && s.target.is_some()
        })
        .take(128)
    {
        for zero in [false, true] {
            if !valid.contains_key(&s.address)
                && status_guard(nearby, g, s.address, zero, sites, unknown).is_some()
                && let Some(t) = s.target
                && *statuses.entry((t, zero)).or_insert_with(|| {
                    nearby
                        .iter()
                        .find(|f| f.function.address == t)
                        .is_some_and(|g| status_pair(g, zero))
                })
            {
                valid.insert(s.address, false);
                if zero {
                    zero_sites.insert(s.address);
                }
            }
        }
    }
    apply_guards(sites, &valid, &zero_sites);
}

fn apply_guards(sites: &mut [CallInputs], valid: &BTreeMap<u64, bool>, zero_sites: &BTreeSet<u64>) {
    for site in sites {
        if let Some(&split) = valid.get(&site.address) {
            site.split_guard = split;
            site.zero_payload = zero_sites.contains(&site.address);
            site.guarded_second = !site.zero_payload;
            site.convention = ReturnConvention::Pair { second_bits: 64 };
        }
        for arg in site
            .arguments
            .iter_mut()
            .flatten()
            .filter(|a| a.register == "x1")
        {
            for s in &mut arg.sources {
                if let Source::Clobbered(pc) = s
                    && valid.contains_key(pc)
                {
                    *s = Source::CallResult(*pc);
                }
            }
        }
    }
}

// A leaf may leave the original length argument in X1 on failure.
// Require an actual incoming length comparison and an explicit, checked
// pointer/length construction on success. The caller still has to use X1.
fn checked_span(g: &Graph) -> bool {
    if !g.calls.is_empty() || !conditional_pair(g, false, |_| false) {
        return false;
    }
    let mut computed = false;
    for b in &g.blocks {
        for (n, i) in b.instructions.iter().enumerate() {
            for e in &i.effects {
                match e {
                    Effect::Set(r, _, v) if r == "x1" => {
                        let Expr::Binary("-", _, base) = v else {
                            return false;
                        };
                        let [cmp, select, ret] = &b.instructions[n + 1..] else {
                            return false;
                        };
                        if !matches!(e, Effect::Set(_, 64, _))
                            || i.effects.len() != 1
                            || !matches!(cmp.effects.as_slice(),[Effect::Compare(Expr::Reg(x,64),_,64)] if x=="x1")
                            || !matches!(select.effects.as_slice(),[Effect::Set(x,64,Expr::Select(c,z,p))] if x=="x0" && **c==Expr::Condition("u>") && **z==Expr::Imm(0) && p==base)
                            || !matches!(ret.flow, Flow::Return)
                        {
                            return false;
                        }
                        computed = true;
                    }
                    _ => {}
                }
            }
        }
    }
    computed
        && crate::render::reads(g, Abi::Arm64, false).observed & 2 != 0
        && g.blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .flat_map(|i| &i.effects)
            .any(|e| matches!(e,Effect::Compare(Expr::Reg(_,64),Expr::Reg(r,64),64) if r=="x1"))
}

/// Prove that the caller kills a result register before any possible observation. Absence
/// of a known read is insufficient, especially at another call or return.
pub(super) fn discards_register(
    g: &Graph,
    call: u64,
    reg: &str,
    mut pending_calls: Option<&mut BTreeSet<u64>>,
) -> bool {
    let Some(n) = g
        .blocks
        .partition_point(|b| b.address <= call)
        .checked_sub(1)
    else {
        return false;
    };
    let Ok(pos) = g.blocks[n]
        .instructions
        .binary_search_by_key(&call, |i| i.address)
    else {
        return false;
    };
    let mut pending = vec![(n, pos + 1)];
    let mut seen = BTreeSet::new();
    let mut fuel = 256;
    let reads = |v: &Expr| frame::references(v, reg);
    'path: while let Some((idx, start)) = pending.pop() {
        if !seen.insert((idx, start)) {
            continue;
        }
        let b = &g.blocks[idx];
        for i in &b.instructions[start..] {
            if fuel == 0 || i.indirect.is_some() {
                return false;
            }
            if i.arm_flags
                .as_ref()
                .and_then(|f| f.inputs.as_ref())
                .is_some_and(|(x, y)| reads(x) || reads(y))
            {
                return false;
            }
            fuel -= 1;
            for e in &i.effects {
                match e {
                    Effect::Set(_, _, v) | Effect::ZeroTest(v, _) | Effect::WriteNzcv(v)
                        if reads(v) =>
                    {
                        return false;
                    }
                    Effect::Store(_, a, b) | Effect::Compare(a, b, _) if reads(a) || reads(b) => {
                        return false;
                    }
                    Effect::Set(dst, 32 | 64, _) if dst == reg => continue 'path,
                    Effect::Ordered(dst, op) => {
                        if op.operands.iter().any(reads) {
                            return false;
                        }
                        if dst.as_deref() == Some(reg) {
                            continue 'path;
                        }
                    }
                    Effect::Opaque => return false,
                    _ => {}
                }
            }
            match &i.flow {
                // A direct call may leave the second word unchanged. Prove
                // the target ignores it and still check the continuation.
                Flow::Call(Some(t)) if !i.tlv => {
                    let Some(deps) = pending_calls.as_deref_mut() else {
                        return false;
                    };
                    if deps.len() >= 16 {
                        return false;
                    }
                    deps.insert(*t);
                }
                Flow::Next | Flow::Jump(_) => {}
                Flow::If(c, _) if !reads(c) => {}
                _ => return false,
            }
        }
        if b.successors.is_empty() {
            return false;
        }
        for dest in &b.successors {
            let Ok(next) = g.blocks.binary_search_by_key(dest, |b| b.address) else {
                return false;
            };
            pending.push((next, 0));
        }
    }
    true
}
