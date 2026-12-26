//! A conventional AArch64 frame contains two distinct regions. Keep
//! address-taken locals together in memory, even when individual slots
//! cannot be promoted. Only remove the matched ABI save/restore suffix.
use super::*;
mod counted;
mod indexed;
pub(crate) mod lengths;
mod lifetime;
mod ordered;
pub(crate) mod output;
pub(crate) mod ranges;
use crate::frame::{offset, references};

// Bound writes through the unchanged hidden result pointer across all
// paths of a leaf. Other stores may update the caller's explicit inputs.
// A pointer copy, escape, unknown effect or indexed access blocks the proof.
pub(crate) fn output_limit(g: &Graph, conv: ReturnConvention) -> Option<i64> {
    if !conv.buffer() || !g.warnings.is_empty() {
        return None;
    }
    if !g.calls.is_empty() {
        return output::saved_result(g);
    }
    let mut limit = 0;
    let safe = |v: &Expr| !references(v, "x8") && !references(v, "sp");
    for i in g.blocks.iter().flat_map(|b| &b.instructions) {
        if i.indirect.is_some()
            || !matches!(
                i.flow,
                Flow::Next | Flow::Return | Flow::If(..) | Flow::Jump(_)
            )
            || matches!(&i.flow,Flow::If(c,_) if !safe(c))
        {
            return None;
        }
        for e in &i.effects {
            match e {
                Effect::Store(w, p, v) if safe(v) => {
                    if !safe(p) {
                        let k = offset(p, "x8")?;
                        if k < 0 {
                            return None;
                        }
                        limit = limit.max(k.checked_add(i64::from(w.div_ceil(8)))?);
                    }
                }
                Effect::Set(r, _, v) if r != "x8" && r != "sp" && safe(v) => {}
                Effect::Compare(a, b, _) if safe(a) && safe(b) => {}
                Effect::ZeroTest(v, _) | Effect::WriteNzcv(v) if safe(v) => {}
                Effect::UnknownFlags => {}
                _ => return None,
            }
        }
    }
    (limit > 0).then_some(limit)
}

fn frame_ref(e: &Expr) -> bool {
    references(e, "sp") || references(e, "x29")
}

struct Region {
    size: i64,
    locals: i64,
    split: bool,
    saved: BTreeMap<i64, String>,
}

fn adjustment(e: &Effect) -> Option<i64> {
    let Effect::Set(r, 64, v) = e else {
        return None;
    };
    if r != "sp" {
        return None;
    }
    offset(v, "sp")
}

fn single_adjustment(i: &Inst) -> Option<i64> {
    let [e] = i.effects.as_slice() else {
        return None;
    };
    if !matches!(i.flow, Flow::Next) {
        return None;
    }
    adjustment(e)
}

fn probe_tail(i: &Inst) -> Option<i64> {
    let [Effect::Store(64, p, Expr::Imm(0)), set] = i.effects.as_slice() else {
        return None;
    };
    let extra = adjustment(set)?.checked_neg()?;
    (matches!(i.flow, Flow::Next) && offset(p, "sp") == Some(0) && extra > 0 && extra % 16 == 0)
        .then_some(extra)
}

impl Region {
    fn parse(entry: &[Inst]) -> Option<(Self, usize)> {
        Self::parse_layout(entry, false, false)
    }
    fn parse_layout(entry: &[Inst], saves_only: bool, stack_check: bool) -> Option<(Self, usize)> {
        Self::parse_saves(entry, saves_only, stack_check, false)
    }

    fn parse_saves(
        entry: &[Inst],
        saves_only: bool,
        stack_check: bool,
        leaf: bool,
    ) -> Option<(Self, usize)> {
        let (adjust, first_saves) = entry.first()?.effects.split_last()?;
        let size = adjustment(adjust)?.checked_neg()?;
        let split = !first_saves.is_empty();
        if !(16..=1048576).contains(&size) || size % 16 != 0 {
            return None;
        }
        let mut saved = BTreeMap::new();
        let mut regs = BTreeSet::new();
        for (n, i) in entry.iter().enumerate() {
            let effects = if n == 0 {
                first_saves
            } else {
                i.effects.as_slice()
            };
            if !matches!(i.flow, Flow::Next) {
                return None;
            }
            // Some leaves save FP/LR as a pair without establishing FP.
            // Stop at the pair. The body must never address locals via FP.
            if leaf
                && !split
                && saved.get(&(size - 16)).map(String::as_str) == Some("x29")
                && saved.get(&(size - 8)).map(String::as_str) == Some("x30")
            {
                let locals = *saved.keys().next()?;
                if locals <= 0 || size - locals != saved.len() as i64 * 8 {
                    return None;
                }
                return Some((
                    Self {
                        size,
                        locals,
                        split,
                        saved,
                    },
                    n - 1,
                ));
            }
            if let [Effect::Set(r, 64, v)] = effects {
                if r != "x29"
                    || offset(v, "sp")? != size - 16
                    || saved.get(&(size - 16)).map(String::as_str) != Some("x29")
                    || saved.get(&(size - 8)).map(String::as_str) != Some("x30")
                {
                    return None;
                }
                let locals = *saved.keys().next()?;
                if size - locals != saved.len() as i64 * 8 {
                    return None;
                }
                if saves_only && locals == 0 && split {
                    return Some((
                        Self {
                            size,
                            locals,
                            split,
                            saved,
                        },
                        n,
                    ));
                }
                if split {
                    // STP pre-index writes relative to the old SP. The
                    // additional fixed-size local region is a second allocation.
                    let alloc = entry.get(n + 1)?;
                    let mut bytes = single_adjustment(alloc)?.checked_neg()?;
                    let mut end = n + 1;
                    // A page probe can also allocate the tail of the frame.
                    // Preserve the zero store at its pre-writeback offset.
                    if bytes == 4096
                        && let Some(probe) = entry.get(n + 2)
                        && let Some(extra) = probe_tail(probe)
                    {
                        bytes = bytes.checked_add(extra)?;
                        end += 1;
                    }
                    if locals != 0 || bytes <= 0 || bytes % 16 != 0 || bytes > 1048576 - size {
                        return None;
                    }
                    return Some((
                        Self {
                            size: size + bytes,
                            locals: bytes,
                            split,
                            saved,
                        },
                        end,
                    ));
                }
                if locals == 0 {
                    return None;
                }
                return Some((
                    Self {
                        size,
                        locals,
                        split,
                        saved,
                    },
                    n,
                ));
            }
            for e in effects {
                let Effect::Store(64, p, Expr::Reg(r, 64)) = e else {
                    return None;
                };
                let k = offset(p, "sp")?.checked_add(if n == 0 { size } else { 0 })?;
                if !(0..size).contains(&k)
                    || k % 8 != 0
                    || r == "sp"
                    || !(Abi::Arm64.preserved(r)
                        || r == "x30"
                        || stack_check
                            && r.strip_prefix('v')
                                .and_then(|v| v.parse::<u8>().ok())
                                .is_some_and(|n| (8..=15).contains(&n)))
                    || !regs.insert(r)
                {
                    return None;
                }
                if saved.insert(k, r.clone()).is_some() {
                    return None;
                }
            }
        }
        None
    }

    // Check the entire epilogue before removing any of it. Never let
    // a path that skipped a restore inherit another path's proof.
    fn epilogue(&self, code: &[Inst]) -> Option<usize> {
        let (ret, restores) = code.split_last()?;
        if !ret.effects.is_empty() || ret.indirect.is_some() {
            return None;
        }
        self.restores(restores)
    }

    fn restores(&self, code: &[Inst]) -> Option<usize> {
        let mut it = code.iter().enumerate().rev();
        if !self.split && single_adjustment(it.next()?.1)? != self.size {
            return None;
        }
        if self.saved.is_empty() {
            return code.len().checked_sub(1);
        }
        let mut pending = self.saved.clone();
        for (n, i) in it {
            if !matches!(i.flow, Flow::Next) {
                return None;
            }
            let mut effects = i.effects.as_slice();
            if self.split && n == code.len() - 1 {
                let (writeback, loads) = effects.split_last()?;
                if adjustment(writeback)? != self.size - self.locals {
                    return None;
                }
                effects = loads;
            }
            for e in effects {
                let Effect::Set(r, 64, Expr::Unary(op, p)) = e else {
                    return None;
                };
                if op != "load64" || pending.remove(&offset(p, "sp")?).as_ref() != Some(r) {
                    return None;
                }
            }
            if pending.is_empty() {
                if self.split && self.locals != 0 {
                    let start = n.checked_sub(1)?;
                    let last = single_adjustment(&code[start])?;
                    if last == self.locals {
                        return Some(start);
                    }
                    let prior = start.checked_sub(1)?;
                    return (last > 0
                        && last == self.locals - 4096
                        && single_adjustment(&code[prior])? == 4096)
                        .then_some(prior);
                }
                return Some(n);
            }
        }
        None
    }

    fn rewrite(&self, e: &mut Expr, width: u8) -> Option<()> {
        if !frame_ref(e) {
            return Some(());
        }
        if let Expr::Unary(op, p) = e {
            return self.rewrite(p, op.strip_prefix("load")?.parse().ok()?);
        }
        let pos = offset(e, "sp").or_else(|| (self.size - 16).checked_add(offset(e, "x29")?))?;
        if !(0..self.locals).contains(&pos)
            || pos.checked_add(i64::from(width.div_ceil(8)))? > self.locals
        {
            return None;
        }
        *e = Expr::Reg("slot_buffer".into(), 64).bin("+", Expr::Imm(pos));
        Some(())
    }

    // Track stack-derived register copies until overwritten. A pointer
    // into the last local must not provide a back door into a save slot.
    // As elsewhere, calls are assumed to respect ABI storage boundaries.
    fn check_aliases(
        &self,
        g: &Graph,
        code: &BTreeMap<u64, Inst>,
        protos: &Prototypes,
        indices: &BTreeMap<u64, (String, i64)>,
        calls: &[CallInputs],
        protected_prefix: i64,
    ) -> Option<()> {
        let bounds = std::cell::OnceCell::new();
        type Aliases = BTreeMap<String, (i64, i64)>;
        let initial = Aliases::from([("slot_buffer".to_string(), (0, 0))]);
        // None marks a pointer slot with an untrusted reaching definition.
        // It cannot establish a local address on reload.
        type Spills = BTreeMap<i64, Option<(i64, i64)>>;
        let counted = counted::find(g);
        let start = (g.function.address, 0u8);
        let mut incoming = BTreeMap::from([(start, (initial, Spills::new()))]);
        let mut todo = VecDeque::from([start]);
        // Merge incoming facts while a block is queued. A wide join
        // should pay for one traversal, not one per incoming edge.
        let mut queued = BTreeSet::from([start]);
        let mut fuel = code.len().saturating_mul(12);
        while let Some(key @ (pc, iteration)) = todo.pop_front() {
            let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
            queued.remove(&key);
            let (mut aliases, mut spills) = incoming[&key].clone();
            // Bound loop widening and repeated visits to large blocks.
            fuel = fuel.checked_sub(b.instructions.len())?;
            let mut packed = false;
            // A spill cannot be reloaded after the last call if only
            // the verified epilogue remains. Retain the actual stores.
            let final_call =
                if b.successors.is_empty() && matches!(b.instructions.last()?.flow, Flow::Return) {
                    self.epilogue(&b.instructions)
                        .and_then(|n| n.checked_sub(1))
                } else {
                    None
                };
            for (pos, inst) in b.instructions.iter().enumerate() {
                let i = code.get(&inst.address)?;
                // Once the record is passed, an uninterrupted sequence
                // of direct calls ending in a no-return call cannot reload
                // its contents in this function. Keep each call and store.
                if packed
                    && !matches!(i.flow, Flow::Next)
                    && !i.no_return
                    && !b.instructions[pos..].iter().all(|j| {
                        matches!(j.flow, Flow::Call(Some(_)))
                            && j.indirect.is_none()
                            && j.effects.is_empty()
                            && !j.tlv
                    })
                {
                    return None;
                }
                for effect in &i.effects {
                    // A local address may be packed into the argument record
                    // of a terminal call. No reload or intervening call can
                    // then reintroduce the pointer with unknown provenance.
                    if packed {
                        match effect {
                            Effect::Set(_, _, Expr::Reg(..) | Expr::Imm(_))
                            | Effect::Store(_, _, Expr::Reg(..) | Expr::Imm(_)) => {}
                            Effect::Set(_, _, Expr::Binary("+" | "-", a, b))
                                if matches!(**a, Expr::Reg(..) | Expr::Imm(_))
                                    && matches!(**b, Expr::Imm(_)) => {}
                            _ => return None,
                        }
                    }
                    let check = |e: &Expr, width: u8| -> Option<Option<(i64, i64)>> {
                        let Some((reg, base)) = aliases.iter().find(|(r, _)| references(e, r))
                        else {
                            return Some(None);
                        };
                        let (min, max) = if let Some(d) = offset(e, reg) {
                            (d, d)
                        } else {
                            // Ranges are recorded before the instruction.
                            // A preceding writeback would change the index.
                            if i.effects.len() != 1 {
                                return None;
                            }
                            if let Some((index, high)) = indices.get(&i.address)
                                && !aliases.contains_key(index)
                                && matches!(e,Expr::Binary("+",a,b) if offset(a,reg)==Some(0) && matches!(&**b,Expr::Reg(r,64) if r==index))
                            {
                                (0, *high)
                            } else {
                                bounds
                                    .get_or_init(|| ranges::Bounds::compute(g, code))
                                    .as_ref()?
                                    .delta(i.address, e, reg, &aliases)?
                            }
                        };
                        let pos = base.0.checked_add(min)?;
                        let high = base.1.checked_add(max)?;
                        if !(protected_prefix..self.locals).contains(&pos)
                            || high >= self.locals
                            || high.checked_add(i64::from(width.div_ceil(8)))? > self.locals
                        {
                            return None;
                        }
                        Some(Some((pos, high)))
                    };
                    // An overlapping load must cover exactly one pointer.
                    // Preserve all stores and loads in SSA, including slot reuse.
                    let overlap = |range: Option<(i64, i64)>, bits: u8| -> Option<Option<i64>> {
                        let Some((lo, hi)) = range else {
                            return Some(None);
                        };
                        let end = hi.checked_add(i64::from(bits.div_ceil(8)))?;
                        if let Some((&slot, _)) = spills.range((lo - 7)..end).next() {
                            return (lo == hi && lo == slot && bits == 64).then_some(Some(slot));
                        }
                        Some(None)
                    };
                    match effect {
                        Effect::Set(r, w, v) => {
                            let derived = if let Expr::Unary(op, p) = v
                                && let Some(bits) = op.strip_prefix("load")
                            {
                                let width = bits.parse().ok()?;
                                let source = check(p, width)?;
                                let slot = overlap(source, width);
                                if (slot.is_none()
                                    || slot.flatten().is_some_and(|k| spills[&k].is_none()))
                                    && offset(p, "slot_buffer").is_some()
                                    && lifetime::copy_out(g, code, b, pos).is_some()
                                {
                                    aliases.remove(r);
                                    continue;
                                }
                                match slot? {
                                    Some(k) => match spills[&k] {
                                        Some(range) => Some(range),
                                        None if width == 64
                                            && forwarded_reload(b, pos, r, calls).is_some() =>
                                        {
                                            None
                                        }
                                        None => return None,
                                    },
                                    None => None,
                                }
                            } else if *w == 64
                                && r == "x1"
                                && let Expr::Binary("+", base, index) = v
                                && matches!(&**base,Expr::Reg(src,64) if aliases.contains_key(src))
                                && matches!(&**index,Expr::Reg(idx,64) if !aliases.contains_key(idx))
                                && forwarded_reload(b, pos, r, calls).is_some_and(|c| {
                                    c.site_evidence == Some(crate::render::RANGE_METHOD)
                                })
                            {
                                // Preserve base + start as a machine expression. Only
                                // the base is a local. The offset is passed unchanged
                                // with end - start, never used for a caller access.
                                // This does not establish a bound for the callee.
                                None
                            } else if let Expr::Binary("|", base, tag) = v
                                && *w == 64
                                && i.effects.len() == 1
                                && matches!(&**base,Expr::Reg(src,64) if aliases.contains_key(src))
                                && matches!(&**tag,Expr::Reg(t,64) if !aliases.contains_key(t))
                            {
                                lifetime::published(g, b, pos, r, calls)?;
                                None
                            } else if let Expr::Select(_, a, b) = v {
                                // Either source can survive a conditional move. Keep
                                // the hull of local offsets even for a mixed pointer.
                                match (check(a, 0)?, check(b, 0)?) {
                                    (Some((lo, hi)), Some((x, y))) => Some((lo.min(x), hi.max(y))),
                                    (a, b) => a.or(b),
                                }
                            } else {
                                check(v, 0)?
                            };
                            aliases.remove(r);
                            if let Some(pos) = derived {
                                if *w != 64 {
                                    return None;
                                }
                                aliases.insert(r.clone(), pos);
                            }
                        }
                        Effect::Store(w, p, value) => {
                            let destination = check(p, *w)?;
                            let pointer = aliases.keys().any(|r| references(value, r));
                            // A subword or vector store can reuse a pointer
                            // slot. Keep each touched slot untrusted until
                            // an exact word definition replaces it. Loads
                            // still require a single, intact pointer word.
                            if let Some((lo, hi)) = destination
                                && lo == hi
                                && !pointer
                                && *w != 64
                            {
                                let end = lo.checked_add(i64::from(w.div_ceil(8)))?;
                                for (_, fact) in spills.range_mut((lo - 7)..end) {
                                    *fact = None;
                                }
                            } else if let Some(slot) = overlap(destination, *w)? {
                                spills.remove(&slot);
                            }
                            if pointer {
                                if *w != 64
                                    || destination.is_none()
                                    || !matches!(value, Expr::Reg(_, 64))
                                {
                                    return None;
                                }
                                if b.successors.is_empty() && b.instructions.last()?.no_return {
                                    packed = true;
                                } else {
                                    let (lo, hi) = destination?;
                                    if lo != hi || lo % 8 != 0 {
                                        return None;
                                    }
                                    spills.insert(lo, Some(check(value, 0)??));
                                }
                            }
                        }
                        Effect::Ordered(dst, op) => {
                            if op.operands.iter().enumerate().any(|(n, e)| {
                                // Only the address can refer to local storage.
                                if n == 0 && op.bits > 0 {
                                    check(e, op.bits).is_none()
                                } else {
                                    aliases.keys().any(|r| references(e, r))
                                }
                            }) {
                                return None;
                            }
                            // A published pointer may have escaped. Never
                            // trust a later reload without a fresh definition.
                            spills.values_mut().for_each(|slot| *slot = None);
                            if let Some(r) = dst {
                                aliases.remove(r);
                            }
                        }
                        _ => {}
                    }
                }
                if matches!(i.flow, Flow::Call(_)) {
                    if protected_prefix != 0
                        && (Abi::Arm64.args().iter().any(|r| aliases.contains_key(*r))
                            || aliases.contains_key("x8")
                            || !spills.is_empty())
                    {
                        return None;
                    }
                    if !spills.is_empty() && !i.no_return && Some(pos) != final_call {
                        let trusted = matches!(i.flow, Flow::Call(Some(t)) if i.indirect.is_none() &&
                            protos.get(&t).is_some_and(|p| p.register_only || p.read_only));
                        if !trusted {
                            spills.values_mut().for_each(|range| *range = None);
                        }
                    }
                    aliases.retain(|r, _| {
                        r == "slot_buffer"
                            || Abi::Arm64.preserved(r)
                            || i.tlv && Abi::Arm64.tlv_saved(r)
                    });
                }
            }
            for &to in &b.successors {
                let Some(next) = counted
                    .as_ref()
                    .map_or(Some(0), |loop_| loop_.next(pc, to, iteration))
                else {
                    continue;
                };
                let to = (to, next);
                // Every incoming offset must fit. Keep the interval hull
                // so even a later access through a joined pointer is checked.
                let mut changed = !incoming.contains_key(&to);
                let (facts, slots) = incoming.entry(to).or_default();
                if changed {
                    slots.clone_from(&spills);
                } else {
                    // A pointer must reach the join on every path to be
                    // used again. Retain missing and clobbered slots until
                    // an exact store starts a new lifetime.
                    for (&slot, prior) in slots.iter_mut() {
                        let merged = match (*prior, spills.get(&slot)) {
                            (Some((a, b)), Some(Some((lo, hi)))) => Some((a.min(*lo), b.max(*hi))),
                            _ => None,
                        };
                        changed |= *prior != merged;
                        *prior = merged;
                    }
                    for &slot in spills.keys() {
                        if let std::collections::btree_map::Entry::Vacant(entry) = slots.entry(slot)
                        {
                            entry.insert(None);
                            changed = true;
                        }
                    }
                }
                for (r, &(lo, hi)) in &aliases {
                    let range = facts
                        .get(r)
                        .map_or((lo, hi), |&(a, b)| (a.min(lo), b.max(hi)));
                    changed |= facts.insert(r.clone(), range) != Some(range);
                }
                if changed && queued.insert(to) {
                    todo.push_back(to);
                }
            }
        }
        Some(())
    }

    fn body(&self, i: &mut Inst) -> Option<()> {
        if i.indirect.as_ref().is_some_and(frame_ref)
            || matches!(&i.flow,Flow::If(c,_) if frame_ref(c))
            || matches!(&i.flow, Flow::Switch(table) if frame_ref(&table.index))
            || i.arm_flags
                .as_ref()
                .and_then(|f| f.inputs.as_ref())
                .is_some_and(|(x, y)| frame_ref(x) || frame_ref(y))
        {
            return None;
        }
        for e in &mut i.effects {
            match e {
                Effect::Set(r, _, v) if r != "sp" && r != "x29" => self.rewrite(v, 0)?,
                Effect::Store(w, p, v) if !frame_ref(v) => self.rewrite(p, *w)?,
                Effect::Compare(x, y, _) if !frame_ref(x) && !frame_ref(y) => {}
                Effect::ZeroTest(x, _) | Effect::WriteNzcv(x) if !frame_ref(x) => {}
                Effect::Ordered(dst, op)
                    if !matches!(dst.as_deref(), Some("sp" | "x29"))
                        && !op.operands.iter().skip(1).any(frame_ref) =>
                {
                    if let Some(p) = op.operands.first_mut() {
                        if op.bits > 0 {
                            self.rewrite(p, op.bits)?;
                        } else if frame_ref(p) {
                            return None;
                        }
                    }
                }
                Effect::UnknownFlags => {}
                _ => return None,
            }
        }
        Some(())
    }
}

// An unknown callback may have replaced a spilled pointer. Preserve
// the load as an opaque word if it goes straight into the next callback.
// No access through the word or inferred provenance is allowed.
fn forwarded_reload<'a>(
    b: &Block,
    pos: usize,
    r: &str,
    calls: &'a [CallInputs],
) -> Option<&'a CallInputs> {
    if crate::render::arg(Abi::Arm64, r) == 0 {
        return None;
    }
    let inst = b.instructions.get(pos)?;
    if inst
        .effects
        .iter()
        .any(|e| !matches!(e,Effect::Set(_,_,v) if !references(v,r)))
    {
        return None;
    }
    for i in b.instructions.get(pos + 1..)?.iter().take(10) {
        if matches!(i.flow, Flow::Call(None))
            && !i.tlv
            && i.effects.is_empty()
            && matches!(&i.indirect,Some(Expr::Reg(target,64)) if target!=r)
        {
            let call = calls
                .iter()
                .find(|c| c.address == i.address && !c.partial)?;
            return call
                .arguments
                .as_ref()?
                .iter()
                .any(|a| {
                    a.register == r
                        && matches!(a.sources.as_slice(),[Source::Write(pc)] if *pc==inst.address)
                })
                .then_some(call);
        }
        if !matches!(i.flow, Flow::Next)
            || i.effects
                .iter()
                .any(|e| !matches!(e,Effect::Set(d,_,v) if d!=r && !references(v,r)))
        {
            return None;
        }
    }
    None
}

pub(super) fn recover(
    g: &Graph,
    abi: Abi,
    calls: &[CallInputs],
    protos: &Prototypes,
) -> Option<stack::Promotion> {
    if calls.is_empty() {
        if abi != Abi::Arm64 || !g.calls.is_empty() || !g.warnings.is_empty() {
            return None;
        }
        let entry = &g.blocks.first()?.instructions;
        let (region, end) = Region::parse_saves(entry, false, false, true)?;
        if region.locals == 0 || region.split {
            return None;
        }
        // Without an installed frame pointer, no body operand may use X29
        // as a base. The suffix checker independently verifies the restores.
        if g.blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .skip(end + 1)
            .flat_map(|i| &i.effects)
            .any(|e| match e {
                Effect::Set(_, _, v) | Effect::Store(_, v, _) => references(v, "x29"),
                Effect::Ordered(_, op) => op.operands.iter().any(|v| references(v, "x29")),
                _ => false,
            })
        {
            return None;
        }
        return analyze_layout(g, abi, calls, protos, None, Some((region, end))).map(|(p, _)| p);
    }
    analyze(g, abi, calls, protos, None).map(|(promotion, _)| promotion)
}

// Check SP-relative accesses, including the bodies reached after a tail
// transfer restores the incoming SP. Pointers passed in registers can
// still refer to the caller's locals. Never scalarise stores on this basis.
pub(crate) fn local_stack_only(g: &Graph, children: &[Graph]) -> bool {
    fn visit(g: &Graph, children: &[Graph], fuel: &mut usize, depth: u8) -> Option<()> {
        if depth == 0
            || g.count() > 2048
            || g.warnings.iter().any(|w| {
                !w.starts_with("control stops at ")
                    && !w.starts_with("unresolved indirect call at ")
            })
        {
            return None;
        }
        *fuel = fuel.checked_sub(g.count().max(1))?;
        for i in g.blocks.iter().flat_map(|b| &b.instructions) {
            match i.flow {
                Flow::Tail(t) if i.indirect.is_none() => {
                    visit(
                        children.iter().find(|c| c.function.address == t)?,
                        children,
                        fuel,
                        depth - 1,
                    )?;
                }
                Flow::Indirect | Flow::Tail(_) => return None,
                Flow::Stop if !i.text.starts_with("brk ") => return None,
                _ => {}
            }
        }
        // A register-only tail adapter has no allocation of its own.
        let register_copy = |e: &Effect| match e {
            Effect::Set(r, _, v) => {
                r != "sp"
                    && r != "x29"
                    && !frame_ref(v)
                    && matches!(v, Expr::Imm(_) | Expr::Reg(..))
            }
            _ => false,
        };
        if let [b] = g.blocks.as_slice()
            && matches!(b.instructions.last()?.flow, Flow::Tail(_))
            && b.instructions.iter().all(|i| {
                matches!(i.flow, Flow::Next | Flow::Tail(_)) && i.effects.iter().all(register_copy)
            })
        {
            return Some(());
        }
        analyze(g, Abi::Arm64, &[], &Prototypes::new(), None).map(|_| ())
    }
    visit(g, children, &mut 4096, 4).is_some()
}

pub(crate) fn indexed_stores(g: &Graph, mask: u16) -> Option<BTreeSet<u64>> {
    if g.count() > 256 || g.calls.iter().filter(|c| !c.tail).count() != 1 || mask == 0 {
        return None;
    }
    analyze(g, Abi::Arm64, &[], &Prototypes::default(), Some(mask)).map(|(_, stores)| stores)
}

fn analyze(
    g: &Graph,
    abi: Abi,
    calls: &[CallInputs],
    protos: &Prototypes,
    required: Option<u16>,
) -> Option<(stack::Promotion, BTreeSet<u64>)> {
    analyze_layout(g, abi, calls, protos, required, None)
}

fn analyze_layout(
    g: &Graph,
    abi: Abi,
    calls: &[CallInputs],
    protos: &Prototypes,
    required: Option<u16>,
    leaf: Option<(Region, usize)>,
) -> Option<(stack::Promotion, BTreeSet<u64>)> {
    let stack_check = calls.is_empty() && required.is_none() && leaf.is_none();
    // A region preserves the original reads, including conditional
    // initialization. It needs containment, not full initialization.
    if abi != Abi::Arm64
        || g.blocks
            .iter()
            .any(|b| b.successors.contains(&g.function.address))
    {
        return None;
    }
    // Shrink-wrapped functions can return on a fast path before
    // allocating the frame. Require one allocation and one consistent
    // lifetime at each join, including loop headers.
    let (root, (region, end)) = if let Some(layout) = leaf {
        (g.function.address, layout)
    } else {
        g.blocks
            .iter()
            .find_map(|b| {
                Some((
                    b.address,
                    Region::parse_layout(&b.instructions, false, stack_check)?,
                ))
            })
            .or_else(|| {
                // A leaf with tail transfers can use a fixed local frame
                // without saving LR. Check the matching release on every exit.
                let first = g.blocks.first()?.instructions.first()?;
                let size = single_adjustment(first)?.checked_neg()?;
                (first.address == g.function.address
                    && matches!(first.flow, Flow::Next)
                    && (16..=1048576).contains(&size)
                    && size % 16 == 0)
                    .then(|| {
                        (
                            first.address,
                            (
                                Region {
                                    size,
                                    locals: size,
                                    split: false,
                                    saved: BTreeMap::new(),
                                },
                                0,
                            ),
                        )
                    })
            })?
    };
    if region.saved.is_empty()
        && (g.calls.iter().any(|c| !c.tail)
            || g.blocks
                .iter()
                .flat_map(|b| &b.instructions)
                .flat_map(|i| &i.effects)
                .any(|e| match e {
                    Effect::Set(r, _, v) => r == "x29" || references(v, "x29"),
                    Effect::Store(_, p, v) => references(p, "x29") || references(v, "x29"),
                    _ => false,
                }))
    {
        return None;
    }
    let mut incoming = BTreeMap::from([(g.function.address, false)]);
    let mut todo = VecDeque::from([g.function.address]);
    let mut code = BTreeMap::new();
    let mut exits = 0;
    while let Some(pc) = todo.pop_front() {
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        if pc == root && incoming[&pc] {
            return None;
        }
        let active = pc == root || incoming[&pc];
        if stack_check
            && !active
            && b.instructions
                .iter()
                .any(|i| matches!(i.flow, Flow::Call(_)))
        {
            return None;
        }
        let last = b.instructions.last()?;
        // A restored path can jump into a shared, frameless return.
        let released = if active && matches!(last.flow, Flow::Jump(_) | Flow::If(..)) {
            region.epilogue(&b.instructions)
        } else if active
            && matches!(last.flow, Flow::Next)
            && b.successors.as_slice() == [last.next]
        {
            region.restores(&b.instructions)
        } else {
            None
        };
        let mut restore_end = b.instructions.len();
        let restore = if let Some(start) = released {
            let suffix = b.instructions.len() - usize::from(!matches!(last.flow, Flow::Next));
            frame::independent_suffix(g, b, suffix)?;
            exits += 1;
            start
        } else if active && matches!(last.flow, Flow::Return | Flow::Tail(_)) {
            exits += 1;
            region.epilogue(&b.instructions).or_else(|| {
                // A helper can finish writing its output fields after
                // releasing the stack. Keep the stores in their order.
                let mut n = b.instructions.len() - 1;
                while n > 0
                    && matches!(
                        b.instructions[n - 1].effects.as_slice(),
                        [Effect::Store(..)]
                    )
                    && matches!(b.instructions[n - 1].flow, Flow::Next)
                {
                    n -= 1;
                }
                frame::independent_suffix(g, b, n)?;
                let start = region.restores(&b.instructions[..n])?;
                restore_end = n;
                Some(start)
            })?
        } else {
            if active && b.successors.is_empty() {
                if !(last.no_return
                    || matches!(last.flow, Flow::Stop) && last.text.starts_with("brk "))
                {
                    return None;
                }
                exits += 1;
            }
            b.instructions.len()
        };
        for (n, inst) in b.instructions.iter().enumerate() {
            let mut i = inst.clone();
            if pc == root
                && n == end
                && let Some(extra) = probe_tail(&i)
            {
                i.effects = vec![Effect::Store(
                    64,
                    Expr::Reg("slot_buffer".into(), 64).bin("+", Expr::Imm(extra)),
                    Expr::Imm(0),
                )];
            } else if pc == root && n <= end || (restore..restore_end).contains(&n) {
                i.effects.clear();
            } else {
                region.body(&mut i)?;
                if !active
                    && i.effects.iter().any(|e| match e {
                        Effect::Set(_, _, v) | Effect::Store(_, v, _) => {
                            references(v, "slot_buffer")
                        }
                        _ => false,
                    })
                {
                    return None;
                }
            }
            code.insert(i.address, i);
        }
        for &to in &b.successors {
            match incoming.insert(to, active && released.is_none()) {
                Some(old) if old != (active && released.is_none()) => return None,
                None => todo.push_back(to),
                _ => {}
            }
        }
    }
    if incoming.len() != g.blocks.len() {
        return None;
    }
    let mut predecessors = BTreeMap::new();
    if calls.iter().any(|c| c.convention.buffer()) {
        for block in &g.blocks {
            for &to in &block.successors {
                predecessors
                    .entry(to)
                    .or_insert_with(Vec::new)
                    .push(block.address);
            }
        }
    }
    let mut indices: BTreeMap<_, _> = calls
        .iter()
        .filter_map(|c| {
            c.result_index
                .map(|(pc, high)| (pc, ("x0".to_string(), high)))
        })
        .collect();

    for c in calls.iter().filter(|c| c.convention.buffer()) {
        let [Source::Write(pc)] = c.output_sources.as_slice() else {
            return None;
        };
        let [Effect::Set(r, 64, p)] = code.get(pc)?.effects.as_slice() else {
            return None;
        };
        let start = offset(p, "slot_buffer")?;
        let end = start.checked_add(protos.get(&c.target?)?.output_limit?)?;
        if r != "x8"
            || start < 0
            || end > region.locals
            || !matches!(code.get(&c.address)?.flow, Flow::Call(Some(_)))
            || code.get(&c.address)?.indirect.is_some()
        {
            return None;
        }
        if let Some((pc, index, high)) = lengths::consumer(
            g,
            &code,
            c.address,
            start,
            &protos.get(&c.target?)?.output_lengths,
        ) {
            indices.insert(pc, (index, high));
        }
        // Check only this definition's lifetime. Other uses of X8
        // (including the caller's own result pointer) are independent.
        let b = &g.blocks[g
            .blocks
            .partition_point(|b| b.address <= *pc)
            .checked_sub(1)?];
        let setup = b
            .instructions
            .binary_search_by_key(pc, |i| i.address)
            .ok()?;
        let call = b
            .instructions
            .binary_search_by_key(&c.address, |i| i.address)
            .ok()?;
        for inst in b.instructions.get(setup + 1..call)? {
            let i = code.get(&inst.address)?;
            if !matches!(i.flow, Flow::Next)
                || !i.effects.iter().all(|e| match e {
                    Effect::Set(r, _, v) => r != "x8" && !references(v, "x8"),
                    // A neighbouring spill is legal. The overlap walk
                    // below checks it against the entire result range.
                    Effect::Store(_, p, v) => {
                        offset(p, "slot_buffer").is_some() && !references(v, "x8")
                    }
                    _ => false,
                })
            {
                return None;
            }
        }
        // Stores in mutually exclusive arms or after the last use of
        // the output slot cannot be live on entry to this call. Follow
        // back edges too, since a later store may reach the next iteration.
        let mut incoming_blocks = BTreeSet::new();
        let mut pending = vec![b.address];
        while let Some(addr) = pending.pop() {
            for &pred in predecessors.get(&addr).into_iter().flatten() {
                if incoming_blocks.insert(pred) {
                    pending.push(pred);
                }
            }
        }
        let mut reused = BTreeSet::new();
        for i in code.values() {
            for e in &i.effects {
                if let Effect::Store(w, p, value) = e
                    && references(p, "slot_buffer")
                {
                    let k = offset(p, "slot_buffer")?;
                    if k < end && k + i64::from(w.div_ceil(8)) > start {
                        let owner = g.blocks[g
                            .blocks
                            .partition_point(|block| block.address <= i.address)
                            .checked_sub(1)?]
                        .address;
                        if !incoming_blocks.contains(&owner)
                            && (owner != b.address || i.address > c.address)
                        {
                            continue;
                        }
                        // A packed pointer record can precede a bounded
                        // result in the same bytes. Retain every memory
                        // effect. Require complete aligned pointer stores
                        // and a final copy-out with no calls or back edges.
                        if *w != 64 || k < start || k % 8 != 0 || k + 8 > end || owner == b.address
                        {
                            return None;
                        }
                        let Expr::Reg(src, 64) = value else {
                            return None;
                        };
                        let block =
                            &g.blocks[g.blocks.binary_search_by_key(&owner, |b| b.address).ok()?];
                        let j = block
                            .instructions
                            .binary_search_by_key(&i.address, |i| i.address)
                            .ok()?;
                        let mut source = None;
                        for x in block.instructions[..j].iter().rev().take(4) {
                            let [Effect::Set(d, 64, v)] = code.get(&x.address)?.effects.as_slice()
                            else {
                                return None;
                            };
                            if !matches!(x.flow, Flow::Next) {
                                return None;
                            }
                            if d == src {
                                source = offset(v, "slot_buffer");
                                break;
                            }
                        }
                        if !source.is_some_and(|p| p >= 0 && p < start) {
                            return None;
                        }
                        reused.insert(k);
                    }
                }
            }
        }
        if !reused.is_empty() {
            if reused.len() < 2 || (reused.len() as i64) * 8 != end - start {
                return None;
            }
            lifetime::copy_out(g, &code, b, call + 1)?;
        }
    }
    // Alias and range tracking across calls assumes the saved registers
    // survive. Keep an explicit frame if a leaf overrides that convention
    // and there is a derived stack pointer to track.
    if calls
        .iter()
        .any(|c| c.machine_outputs.iter().any(|r| abi.preserved(r)))
        && code.values().any(|i| {
            i.effects
                .iter()
                .any(|e| matches!(e, Effect::Set(_, _, v) if offset(v,"slot_buffer").is_some()))
        })
    {
        return None;
    }
    let stores = if required.is_some()
        || region
            .check_aliases(g, &code, protos, &indices, calls, 0)
            .is_none()
    {
        if stack_check {
            return None;
        }
        let producer = calls.iter().find(|s| s.result_index.is_some());
        let mask = required.or_else(|| {
            Some(
                calls
                    .iter()
                    .find(|s| {
                        s.result_index.is_none()
                            && g.calls.iter().any(|c| !c.tail && c.address == s.address)
                    })?
                    .arguments
                    .as_ref()?
                    .iter()
                    .fold(0, |m, a| m | crate::render::arg(abi, a.register)),
            )
        })?;
        indexed::prove(g, &code, region.locals, mask, producer)?
    } else {
        BTreeSet::new()
    };
    (exits > 0).then_some((
        stack::Promotion {
            code,
            array: Some(stack::Array {
                start: -region.size,
                end: region.locals - region.size,
                setup: root,
                call: 0,
            }),
        },
        stores,
    ))
}

/// These stores belong to the frame record, not the call's stack
/// arguments. Do not use this weaker proof to remove memory operations.
pub(crate) struct EntryLayout {
    pub saves: BTreeSet<u64>,
    pub local_bytes: i64,
    pub released: bool,
}

pub(crate) fn entry_layout(g: &Graph) -> Option<EntryLayout> {
    let entry = g.blocks.first()?;
    if entry.address != g.function.address
        || g.blocks
            .iter()
            .any(|b| b.successors.contains(&entry.address))
    {
        return None;
    }
    let (region, end) = Region::parse(&entry.instructions)?;
    let mut exits = 0;
    let mut released = true;
    for b in &g.blocks {
        let last = b.instructions.last()?;
        let limit = if matches!(last.flow, Flow::Tail(_) | Flow::Return) {
            exits += 1;
            region.epilogue(&b.instructions)?
        } else {
            // A confirmed terminal call has no returning path on which
            // to restore the frame. Still check every store before it.
            if last.no_return && b.successors.is_empty() {
                exits += 1;
            }
            b.instructions.len()
        };
        let start = if b.address == entry.address {
            end + 1
        } else {
            0
        };
        for i in b.instructions.get(start..limit)? {
            for e in &i.effects {
                match e {
                    Effect::Set(r, _, _) if r == "sp" || r == "x29" => return None,
                    Effect::Opaque => return None,
                    Effect::Store(w, p, _) if frame_ref(p) => {
                        let mut address = p.clone();
                        released &= region.rewrite(&mut address, *w).is_some();
                    }
                    Effect::Ordered(_, o) if o.operands.iter().any(frame_ref) => released = false,
                    Effect::Ordered(Some(r), _) if r == "sp" || r == "x29" => return None,
                    _ => {}
                }
            }
        }
    }
    (exits > 0).then(|| EntryLayout {
        local_bytes: region.locals,
        released,
        saves: entry.instructions[..=end]
            .iter()
            .filter(|i| probe_tail(i).is_none())
            .map(|i| i.address)
            .collect(),
    })
}

/// A saved input or temporary with a later address-taking use may be
/// private. This is a hint for register counts only, never permission to
/// erase a store or to manufacture a scalar local.
pub(crate) fn private_spills(g: &Graph, signatures: &BTreeMap<u64, u16>) -> Option<BTreeSet<u64>> {
    let entry = g.blocks.first()?;
    let (region, _) = Region::parse(&entry.instructions)?;
    let layout = entry_layout(g)?;
    if !layout.released || !g.warnings.is_empty() {
        return None;
    }
    let pos =
        |e: &Expr| offset(e, "sp").or_else(|| (region.size - 16).checked_add(offset(e, "x29")?));
    let mut candidates = Vec::new();

    let mut uses = BTreeSet::new();
    for (idx, b) in g.blocks.iter().enumerate() {
        for (n, i) in b.instructions.iter().enumerate() {
            if layout.saves.contains(&i.address) {
                continue;
            }
            let mut range = None;
            for e in &i.effects {
                match e {
                    Effect::Set(dst, 64, v) if Abi::Arm64.args().contains(&dst.as_str()) => {
                        if pos(v).is_some() && passed(&b.instructions[n + 1..], dst, signatures) {
                            uses.insert(i.address);
                        }
                    }
                    Effect::Store(w, p, _) if frame_ref(p) => {
                        let lo = pos(p)?;
                        let hi = lo.checked_add(i64::from(w.div_ceil(8)))?;
                        // Keep the entire frame conservative if the caller
                        // writes the first outgoing stack slot.
                        if lo <= 0 || hi > region.locals {
                            return None;
                        }
                        let base = match range {
                            None => lo,
                            Some((base, end)) if end == lo => base,
                            _ => return None,
                        };
                        range = Some((base, hi));
                    }
                    _ => {}
                }
            }
            if let Some((lo, hi)) = range
                && i.effects
                    .iter()
                    .all(|e| matches!(e, Effect::Store(_, _, Expr::Reg(..))))
            {
                candidates.push((idx, n, lo, hi));
            }
        }
    }
    if candidates.is_empty() || indirect_stack_write(g)? {
        return None;
    }
    let mut private = BTreeSet::new();
    let mut fuel = 8192usize;
    for (idx, n, lo, hi) in candidates {
        // The address must be formed or the entire slot reloaded while this exact definition can
        // still reach it. A new lifetime at the same offset cannot vote.
        let mut todo = vec![(idx, n + 1)];
        let mut seen = BTreeSet::new();
        'path: while let Some((k, start)) = todo.pop() {
            if !seen.insert((k, start)) {
                continue;
            }
            let b = &g.blocks[k];
            for i in &b.instructions[start..] {
                fuel = fuel.checked_sub(1)?;
                for e in &i.effects {
                    match e {
                        // Match the same byte interval before any overlapping
                        // redefinition. This evidence only bounds registers.
                        Effect::Set(_, _, Expr::Unary(op, p))
                            if pos(p) == Some(lo)
                                && matches!(
                                    (op.as_str(), hi - lo),
                                    ("load64", 8) | ("load32", 4) | ("load16", 2) | ("load8", 1)
                                ) =>
                        {
                            private.insert(g.blocks[idx].instructions[n].address);
                            break 'path;
                        }
                        Effect::Set(dst, 64, v)
                            if uses.contains(&i.address)
                                && Abi::Arm64.args().contains(&dst.as_str())
                                && pos(v) == Some(lo) =>
                        {
                            private.insert(g.blocks[idx].instructions[n].address);
                            break 'path;
                        }
                        Effect::Store(w, p, _) if frame_ref(p) => {
                            let a = pos(p)?;
                            if a < hi && a + i64::from(w.div_ceil(8)) > lo {
                                continue 'path;
                            }
                        }
                        Effect::Set(r, _, _) if r == "sp" || r == "x29" => continue 'path,
                        // The alias pass above excluded indirect frame
                        // writes. Barriers and ordered accesses to other
                        // objects cannot overwrite this private slot.
                        Effect::Ordered(dst, op)
                            if !matches!(dst.as_deref(), Some("sp" | "x29"))
                                && !op.operands.iter().any(frame_ref) => {}
                        Effect::Opaque | Effect::Ordered(..) => continue 'path,
                        _ => {}
                    }
                }
            }
            for to in &b.successors {
                todo.push((g.blocks.binary_search_by_key(to, |b| b.address).ok()?, 0));
            }
        }
    }
    Some(private)
}

// A dead address calculation is not a use. The destination must reach
// an observed register input of a direct call without a redefinition.
fn passed(code: &[Inst], dst: &str, signatures: &BTreeMap<u64, u16>) -> bool {
    let Some(n) = Abi::Arm64.args().iter().position(|&r| r == dst) else {
        return false;
    };
    for i in code.iter().take(12) {
        if i.effects.iter().any(|e| match e {
            Effect::Set(r, ..) => r == dst || r == "sp" || r == "x29",
            Effect::Opaque | Effect::Ordered(..) | Effect::Store(..) => true,
            _ => false,
        }) {
            return false;
        }
        match i.flow {
            Flow::Next => {}
            Flow::Call(Some(t)) if i.indirect.is_none() => {
                return signatures.get(&t).is_some_and(|m| m & (1 << n) != 0);
            }
            _ => return false,
        }
    }
    false
}

// A store through an SP-derived register could overlap the outgoing
// area or the candidate definition. Track possible aliases at joins.
// Failure to establish disjointness leaves the ordinary stack check in force.
pub(crate) fn indirect_stack_write(g: &Graph) -> Option<bool> {
    let mut incoming = BTreeMap::from([(g.function.address, BTreeSet::<String>::new())]);
    let mut todo = VecDeque::from([g.function.address]);
    let mut fuel = 8192usize;
    while let Some(pc) = todo.pop_front() {
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        let mut aliases = incoming.get(&pc)?.clone();
        for i in &b.instructions {
            fuel = fuel.checked_sub(1)?;
            for e in &i.effects {
                let via_alias = |v: &Expr| aliases.iter().any(|r| references(v, r));
                match e {
                    Effect::Set(dst, _, v) if dst != "sp" && dst != "x29" => {
                        let derived = !matches!(v,Expr::Unary(op,_) if op.starts_with("load"))
                            && (frame_ref(v) || via_alias(v));
                        if derived {
                            aliases.insert(dst.clone());
                        } else {
                            aliases.remove(dst);
                        }
                    }
                    Effect::Store(_, p, _) if via_alias(p) => return Some(true),
                    Effect::Ordered(_, op) if op.operands.iter().any(via_alias) => {
                        return Some(true);
                    }
                    _ => {}
                }
            }
            if matches!(i.flow, Flow::Call(_)) {
                aliases.retain(|r| Abi::Arm64.preserved(r) || i.tlv && Abi::Arm64.tlv_saved(r));
            }
        }
        for &to in &b.successors {
            let first = !incoming.contains_key(&to);
            let set = incoming.entry(to).or_default();
            let old = set.len();
            set.extend(aliases.iter().cloned());
            if first || set.len() != old {
                todo.push_back(to);
            }
        }
    }
    Some(false)
}

// A shrink-wrapped, self-contained frame. No other stores, calls or
// address aliases can be interleaved with the initialization.
pub(crate) fn isolated_record(b: &Block, pos: usize, base: i64) -> bool {
    let code = &b.instructions;
    let Some((region, end)) = Region::parse(code) else {
        return false;
    };
    base.checked_add(16).is_some_and(|k| k<=region.locals)
        && region.epilogue(code)==Some(pos+1)
        && matches!(code.last().map(|i| &i.flow),Some(Flow::Return))
        && code.get(end+1..pos.saturating_sub(5)).is_some_and(|body| body.iter().all(|i|
            matches!(i.flow, Flow::Next) && matches!(i.effects.as_slice(),[Effect::Set(r,_,v)] if r!="sp" && r!="x29" && !frame_ref(v))))
}

/// Size available below the saved registers and the final setup PC.
pub(crate) fn allocation(g: &Graph) -> Option<(i64, u64)> {
    let entry = g.blocks.first()?;
    if entry.address != g.function.address
        || g.blocks
            .iter()
            .any(|b| b.successors.contains(&entry.address))
    {
        return None;
    }
    let (region, n) = Region::parse(&entry.instructions)?;
    Some((region.locals, entry.instructions[n].address))
}

/// For an aligned pointer passed in an argument register, follow the
/// untagged edge of a low-bit test, including copies into saved registers.
fn untagged(entry: &Block, mut aligned: u16) -> Option<u64> {
    let (branch, body) = entry.instructions.split_last()?;
    let Flow::If(Expr::Binary(op, l, r), target) = &branch.flow else {
        return None;
    };
    let Expr::Binary("&", x, mask) = &**l else {
        return None;
    };
    let Expr::Reg(reg, _) = &**x else { return None };
    if **r != Expr::Imm(0)
        || **mask != Expr::Imm(1).bin("<<", Expr::Imm(0))
        || *target == branch.next
    {
        return None;
    }
    let mut copies = BTreeSet::new();
    for i in body {
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        for e in &i.effects {
            match e {
                Effect::Set(dst, _, src) => {
                    let valid = matches!(src,Expr::Reg(r,64) if copies.contains(r) || crate::render::arg(Abi::Arm64,r)&aligned!=0);
                    aligned &= !crate::render::arg(Abi::Arm64, dst);
                    if valid {
                        copies.insert(dst.clone());
                    } else {
                        copies.remove(dst);
                    }
                }
                Effect::Store(..) => {}
                _ => return None,
            }
        }
    }
    if !copies.contains(reg) && crate::render::arg(Abi::Arm64, reg) & aligned == 0 {
        return None;
    }
    let to = match *op {
        "==" => *target,
        "!=" => branch.next,
        _ => return None,
    };
    entry.successors.contains(&to).then_some(to)
}

/// A direct callee which establishes its own frame before any nested call
/// and never accesses the incoming stack area cannot consume caller stores
/// as extra ABI slots. This says nothing about memory reached via arguments.
pub(crate) fn isolated_entry(g: &Graph, aligned: u16) -> Option<()> {
    let entry = g.blocks.first()?;
    if g.count() > 2048
        || entry.address != g.function.address
        || g.blocks
            .iter()
            .any(|b| b.successors.contains(&entry.address))
        || g.warnings
            .iter()
            .any(|w| !w.starts_with("unresolved indirect"))
    {
        return None;
    }
    let (frame, end) = Region::parse(&entry.instructions)
        .or_else(|| Region::parse_layout(&entry.instructions, true, false))?;
    let selected = untagged(entry, aligned);
    let mut seen = BTreeSet::new();
    let mut todo = vec![entry.address];
    while let Some(pc) = todo.pop() {
        if !seen.insert(pc) {
            continue;
        }
        let b = &g.blocks[g.blocks.binary_search_by_key(&pc, |b| b.address).ok()?];
        if pc == entry.address
            && let Some(to) = selected
        {
            todo.push(to);
        } else {
            todo.extend(&b.successors);
        }

        let last = b.instructions.last()?;
        let limit = match last.flow {
            Flow::Return => frame.epilogue(&b.instructions)?,
            Flow::Tail(_) | Flow::Indirect | Flow::Stop => return None,
            _ if b.successors.is_empty() && !last.no_return => return None,
            _ => b.instructions.len(),
        };
        let start = if b.address == entry.address {
            end + 1
        } else {
            0
        };
        for (n, i) in b.instructions.get(start..limit)?.iter().enumerate() {
            // Permit a local passed directly as a register operand. It
            // remains an explicit memory object, not an incoming ABI slot.
            let local_argument = matches!(i.effects.as_slice(),[Effect::Set(dst,64,v)]
                if crate::render::arg(Abi::Arm64,dst)!=0 && offset(v,"sp").is_some_and(|k|k>0 && k<frame.locals))
                && b.instructions
                    .get(start + n + 1)
                    .is_some_and(|call| matches!(call.flow, Flow::Call(_)));
            if !local_argument
                && i.effects.iter().any(|e| {
                    matches!(e,Effect::Set(_,_,v) if frame_ref(v)
                && !matches!(v,Expr::Unary(op,_) if op.starts_with("load")))
                })
            {
                return None;
            }
            frame.body(&mut i.clone())?;
        }
    }
    Some(())
}

// Match a small, zero-initialized scratch area followed by byte writes.
// Follow each arm separately: a length must equal the contiguous prefix
// actually rewritten on that arm. Keep all writes in the listing.
pub(crate) fn byte_slice(g: &Graph, pc: u64) -> Option<()> {
    if g.count() > 128 || !g.warnings.is_empty() {
        return None;
    }
    let entry = g.blocks.first()?;
    let (region, last) = Region::parse(&entry.instructions)?;
    let init = entry.instructions.get(last + 1)?;
    let [Effect::Store(bits, p, Expr::Imm(0))] = init.effects.as_slice() else {
        return None;
    };
    let cap = i64::from(bits / 8);
    let addr =
        |p: &Expr| offset(p, "sp").or_else(|| (region.size - 16).checked_add(offset(p, "x29")?));
    let base = addr(p)?;
    if !(2..=8).contains(&cap) || base < 8 || base.checked_add(cap)? > region.locals {
        return None;
    }
    let mut work = vec![(entry.address, last + 2, 0u16, None)];
    let mut fuel = 512usize;
    let mut found = false;
    while let Some((a, start, mut bytes, mut len)) = work.pop() {
        let b = &g.blocks[g.blocks.binary_search_by_key(&a, |b| b.address).ok()?];
        let mut passed = false;
        for (n, i) in b.instructions.iter().enumerate().skip(start) {
            fuel = fuel.checked_sub(1)?;
            if i.address == pc {
                let [Effect::Set(r, 64, v)] =
                    b.instructions.get(n.checked_sub(1)?)?.effects.as_slice()
                else {
                    return None;
                };
                if r != "x1"
                    || addr(v) != Some(base)
                    || bytes != (1u16 << len?) - 1
                    || region.epilogue(&b.instructions)? != n + 1
                    || !matches!(b.instructions.last()?.flow, Flow::Return)
                {
                    return None;
                }
                passed = true;
                found = true;
                break;
            }
            for e in &i.effects {
                match e {
                    Effect::Store(8, p, v) if !frame_ref(v) => {
                        let k = addr(p)?.checked_sub(base)?;
                        if !(0..cap).contains(&k) || bytes & (1 << k) != 0 {
                            return None;
                        }
                        bytes |= 1 << k;
                    }
                    Effect::Set(r, _, Expr::Imm(n)) if r == "x2" && (1..=cap).contains(n) => {
                        len = Some(*n)
                    }
                    Effect::Set(r, _, v) if r == "x1" && i.next == pc && addr(v) == Some(base) => {}
                    Effect::Set(r, _, v)
                        if !Abi::Arm64.args().contains(&r.as_str())
                            && r != "sp"
                            && r != "x29"
                            && !frame_ref(v) => {}
                    Effect::Compare(..) | Effect::ZeroTest(..) => {}
                    _ => return None,
                }
            }
        }
        if !passed {
            if b.successors.is_empty() {
                return None;
            }
            for &to in &b.successors {
                work.push((to, 0, bytes, len));
            }
        }
    }
    found.then_some(())
}

/// Prove one allocation dominates the store sequence. Walk backwards
/// from the setup, rejecting alternate entries or a new stack adjustment.
pub(crate) fn live_record(
    g: &Graph,
    preds: &[Vec<usize>],
    block: usize,
    before: usize,
    base: i64,
) -> Option<i64> {
    // Negative displacements are FP-relative. Normalize only after finding
    // a unique live prologue on every path to the argument setup.
    let mut normalized = None;
    let mut todo = vec![(block, before)];
    let mut seen = BTreeSet::new();
    let mut root = None;
    let mut budget = 4096usize;
    while let Some((pc, n)) = todo.pop() {
        if !seen.insert((pc, n)) {
            continue;
        }
        let b = &g.blocks[pc];
        let mut body = &b.instructions[..n];
        // This proof only needs the live allocation, not an epilogue
        // rewrite. Accept vector saves and an explicit page touch between
        // the two decrements without suppressing either memory operation.
        let alloc = Region::parse_layout(body,false,true).and_then(|(mut region,mut end)|{
            if region.split && region.locals==4096
                && let Some(probe)=body.get(end+1)
                && matches!(probe.flow,Flow::Next)
                && matches!(probe.effects.as_slice(),[Effect::Store(64,p,Expr::Imm(0))] if offset(p,"sp")==Some(0))
                && let Some(extra)=body.get(end+2).and_then(single_adjustment).and_then(i64::checked_neg)
                && (16..4096).contains(&extra) && extra%16==0 {
                region.locals=region.locals.checked_add(extra)?;
                region.size=region.size.checked_add(extra)?;
                end+=2;
            }
            Some((region,end))
        });
        if let Some((ref r, end)) = alloc {
            let pos = if base < 0 {
                r.size.checked_sub(16)?.checked_add(base)?
            } else {
                base
            };
            if pos < 0
                || pos.checked_add(16)? > r.locals
                || root.replace(pc).is_some_and(|x| x != pc)
            {
                return None;
            }
            normalized = Some(pos);
            body = &body[end + 1..];
        }
        if body.iter().flat_map(|i| &i.effects).any(|e| {
            matches!(e, Effect::Opaque)
                || matches!(e,Effect::Set(r,_,_) if r=="sp" || (base<0 && r=="x29"))
        }) {
            return None;
        }
        if alloc.is_some() {
            continue;
        }
        if b.address == g.function.address || preds[pc].is_empty() || budget < n {
            return None;
        }
        budget -= n;
        todo.extend(
            preds[pc]
                .iter()
                .map(|&idx| (idx, g.blocks[idx].instructions.len())),
        );
    }
    normalized
}

// A register-count hint only. Check every direct frame access, including
// loads spanning the end of a local. No stores are removed by this check.
pub(crate) fn bounded_frame(g: &Graph) -> bool {
    fn check(g: &Graph) -> Option<()> {
        if g.count() > 2048 || !entry_layout(g)?.released {
            return None;
        }
        let (region, n) = Region::parse(&g.blocks.first()?.instructions)?;
        for b in &g.blocks {
            let end = match b.instructions.last()?.flow {
                Flow::Return => region.epilogue(&b.instructions)?,
                Flow::Indirect | Flow::Tail(_) => return None,
                _ => b.instructions.len(),
            };
            let start = if b.address == g.function.address {
                n + 1
            } else {
                0
            };
            for i in b.instructions.get(start..end)? {
                region.body(&mut i.clone())?;
            }
        }
        Some(())
    }
    check(g).is_some()
}

pub(crate) fn unused_first_word(g: &Graph) -> bool {
    let Some(layout) = entry_layout(g) else {
        return false;
    };
    layout.released
        && layout.local_bytes >= 8
        && g.blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter(|i| !layout.saves.contains(&i.address))
            .all(|i| {
                i.effects.iter().all(|e| match e {
                    Effect::Store(_, p, _) if frame_ref(p) => {
                        offset(p, "sp").is_some_and(|n| n >= 8)
                    }
                    Effect::Set(r, _, v)
                        if r != "sp"
                            && r != "x29"
                            && frame_ref(v)
                            && !matches!(v, Expr::Unary(..)) =>
                    {
                        offset(v, "sp").is_some_and(|n| n >= 8)
                    }
                    _ => true,
                })
            })
}

// A branch-local frame can protect a record when its allocation, only
// call and matched restore are all in the same basic block.
pub(crate) fn record_limit(g: &Graph, b: &Block, n: usize) -> Option<i64> {
    if let Some(layout) = entry_layout(g) {
        return layout.released.then_some(layout.local_bytes);
    }
    let (region, end) = Region::parse(&b.instructions)?;
    if region.epilogue(&b.instructions)? != n + 1
        || !matches!(b.instructions.last()?.flow, Flow::Return)
    {
        return None;
    }
    for i in b.instructions.get(end + 1..n)? {
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        region.body(&mut i.clone())?;
    }
    Some(region.locals)
}

// One entry spill in the first word and exact reloads immediately
// before direct recursion. Prove that the rest of the frame is disjoint,
// including accesses via derived pointers and calls to other routines.
pub(super) fn recursive_spill(
    g: &Graph,
    reg: &str,
    session: &Session<'_, '_>,
) -> Option<BTreeSet<u64>> {
    let entry = g.blocks.first()?;
    if entry.address != g.function.address
        || !entry.instructions.iter().any(
            |i| matches!(i.effects.as_slice(),[Effect::Store(64,_,Expr::Reg(src,64))] if src==reg),
        )
    {
        return None;
    }
    let (region, _) = Region::parse(&entry.instructions)?;
    if region.locals < 8 {
        return None;
    }
    let mut code = analyze(g, Abi::Arm64, &[], &Prototypes::new(), None)?
        .0
        .code;
    let mut saved = None;
    let mut copies = BTreeSet::new();
    for b in &g.blocks {
        for (idx, i) in b.instructions.iter().enumerate() {
            let inst = code.get_mut(&i.address)?;
            match inst.effects.as_slice() {
                [Effect::Store(64, p, Expr::Reg(x, 64))]
                    if x == reg && offset(p, "slot_buffer") == Some(0) =>
                {
                    if b.address != entry.address || saved.replace(i.address).is_some() {
                        return None;
                    }
                }
                [Effect::Set(x, 64, Expr::Unary(op, p))]
                    if x == reg && op == "load64" && offset(p, "slot_buffer") == Some(0) =>
                {
                    let call = b.instructions.get(idx + 1)?;
                    if saved.is_none()
                        || !matches!(call.flow, Flow::Call(Some(t)) if t==g.function.address)
                        || call.indirect.is_some()
                        || !call.effects.is_empty()
                    {
                        return None;
                    }
                }
                _ => continue,
            }
            if !matches!(i.flow, Flow::Next) || i.arm_flags.is_some() || i.indirect.is_some() {
                return None;
            }
            copies.insert(i.address);
            inst.effects.clear();
        }
    }
    if copies.len() < 2 || saved.is_none() {
        return None;
    }
    region.check_aliases(g, &code, &Prototypes::new(), &BTreeMap::new(), &[], 8)?;
    // The restored frame is no longer live on a tail edge. A normal
    // callee might read its incoming stack, including our first word.
    let imported = |t| {
        session.is_import(t)
            && session
                .known_signature(t)
                .is_some_and(|p| !p.variadic && p.parameters.len() <= 8)
    };
    let mut fuel = 2048usize;
    let mut checked = BTreeSet::new();
    for c in &g.calls {
        let t = c.target?;
        if c.inferred {
            return None;
        }
        if c.tail || t == g.function.address || imported(t) || !checked.insert(t) {
            continue;
        }
        if checked.len() > 8 || fuel == 0 {
            return None;
        }
        let child = session.graph_limit(t, fuel).ok()?;
        fuel = fuel.checked_sub(child.count())?;
        if child
            .calls
            .iter()
            .any(|site| site.inferred || site.target.is_none_or(|a| a != t && !imported(a)))
        {
            return None;
        }
        analyze(&child, Abi::Arm64, &[], &Prototypes::new(), None)?;
    }
    Some(copies)
}
