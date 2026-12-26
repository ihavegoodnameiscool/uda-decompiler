//! Local constant branches and bounded ARM64 switch tables. Require a unique unsigned guard
//! and re-prove it after discovery, when new predecessors may be visible.
use super::*;
use Expr::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) enum Transfer {
    Jump(u64),
    Switch(JumpTable),
}
impl Transfer {
    pub(super) fn flow(&self) -> Flow {
        match self {
            Self::Switch(t) => Flow::Switch(Box::new(t.clone())),
            Self::Jump(t) => Flow::Jump(*t),
        }
    }
    pub(super) fn destinations(&self) -> &[u64] {
        match self {
            Self::Switch(t) => &t.targets,
            Self::Jump(t) => std::slice::from_ref(t),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JumpTable {
    pub address: u64,
    pub entry_bytes: u8,
    pub index: Expr,
    /// Case order, including duplicates. CFG successors are unique.
    pub targets: Vec<u64>,
}
fn set(ins: &Inst) -> Option<(&str, u8, &Expr)> {
    let [Effect::Set(reg, w, value)] = ins.effects.as_slice() else {
        return None;
    };
    matches!(ins.flow, Flow::Next).then_some((reg, *w, value))
}
fn reg(e: &Expr) -> Option<&str> {
    if let Reg(r, 64) = e { Some(r) } else { None }
}
fn add(e: &Expr) -> Option<(&Expr, &Expr)> {
    if let Binary("+", a, b) = e {
        Some((a, b))
    } else {
        None
    }
}
fn shifted(e: &Expr, n: i64) -> Option<&str> {
    if n == 0 {
        return reg(e);
    }
    if let Binary("<<", x, y) = e
        && **y == Imm(n)
    {
        reg(x)
    } else {
        None
    }
}
fn guard(pred: &Block, block: &Block, index: &str, extended: bool) -> Option<usize> {
    let [prefix @ .., cmp, branch] = pred.instructions.as_slice() else {
        return None;
    };
    let Flow::If(Condition(cc), other) = branch.flow else {
        return None;
    };
    if (branch.next == block.address) == (other == block.address) {
        return None;
    }
    let [Effect::Compare(Reg(r, width), Imm(limit), w)] = cmp.effects.as_slice() else {
        return None;
    };
    if r != index || width != w || !matches!(w, 32 | 64) {
        return None;
    }
    // A comparison of Wn alone does not bound the upper 32 bits of Xn.
    if *w == 32 && !extended {
        let last = prefix.iter().rev().find(|i| {
            !matches!(i.flow, Flow::Next)
                || i.effects.iter().any(|e| {
                    matches!(e, Effect::Opaque | Effect::Ordered(..))
                        || matches!(e,Effect::Set(r,..) if r==index)
                })
        })?;
        if !matches!(set(last),Some((r,32,_)) if r==index) {
            return None;
        }
    }
    let n = usize::try_from(*limit)
        .ok()?
        .checked_add(match (cc, other == block.address) {
            ("u>", false) | ("u<=", true) => 1,
            ("u>=", false) | ("u<", true) => 0,
            _ => return None,
        })?;
    (2..=256).contains(&n).then_some(n)
}
impl Session<'_, '_> {
    fn compact_table(
        &self,
        b: &Block,
        pred: &Block,
        range: std::ops::Range<u64>,
        incoming: &BTreeMap<String, u64>,
    ) -> Option<JumpTable> {
        // ADRP + ADD give the table address, ADR gives the *code* base.
        // LDRB/LDRH use word units. LDRSW uses signed byte displacements.
        let [prefix @ .., base, load, sum, br] = b.instructions.as_slice() else {
            return None;
        };
        if prefix.len() > 12 {
            return None;
        }
        let (code, 64, Imm(origin)) = set(base)? else {
            return None;
        };
        let (entry, width, Unary(op, src)) = set(load)? else {
            return None;
        };
        let (bytes, src) = match (width, op.as_str(), &**src) {
            (32, "load8", e) => (1u8, e),
            (32, "load16", e) => (2, e),
            (64, "i32", Unary(inner, ptr)) if inner == "load32" => (4, &**ptr),
            _ => return None,
        };
        let (table, idx) = add(src)?;
        let raw = match (bytes, idx) {
            (1, e) => e,
            (2 | 4, Binary("<<", x, n)) if **n == Imm(i64::from(bytes.trailing_zeros())) => &**x,
            _ => return None,
        };
        let (index, extended) = match raw {
            Reg(r, 64) => (r.as_str(), false),
            Unary(op, e) if op == "u32" => {
                let Reg(r, 32) = &**e else { return None };
                (r.as_str(), true)
            }
            _ => return None,
        };
        let tab = reg(table)?;
        if code == tab || entry == code || [code, entry, tab].contains(&index) {
            return None;
        }
        let (jump, 64, expr) = set(sum)? else {
            return None;
        };
        let (a, bits) = add(expr)?;
        if jump == index
            || reg(a)? != code
            || shifted(bits, if bytes == 4 { 0 } else { 2 })? != entry
            || reg(br.indirect.as_ref()?)? != jump
            || !br.text.starts_with("br ")
        {
            return None;
        }
        // Some compilers hoist the constant base out of the dispatch
        // block. Accept it only when all known incoming paths agree.
        let mut address = incoming.get(tab).copied();
        for i in prefix {
            let (dst, width, value) = set(i)?;
            if dst == index || !render::pure(value) {
                return None;
            }
            if dst == tab {
                if width != 64 {
                    return None;
                }
                address = Some(match value {
                    Imm(n) => *n as u64,
                    Reg(r, 64) if r == tab => address?,
                    Binary("+", r, n) if reg(r) == Some(tab) => {
                        let Imm(n) = **n else { return None };
                        address?.checked_add_signed(n)?
                    }
                    _ => return None,
                });
            }
        }
        let address = address?;
        let n = guard(pred, b, index, extended)?;
        let data = self.image.constant_data(address, n * usize::from(bytes))?;
        let targets = data
            .chunks_exact(bytes.into())
            .map(|chunk| {
                let delta = match bytes {
                    1 => 4 * i64::from(chunk[0]),
                    2 => 4 * i64::from(u16::from_le_bytes(chunk.try_into().ok()?)),
                    4 => i64::from(i32::from_le_bytes(chunk.try_into().ok()?)),
                    _ => return None,
                };
                let dest = (*origin as u64).checked_add_signed(delta)?;
                (range.contains(&dest) && dest.is_multiple_of(4)).then_some(dest)
            })
            .collect::<Option<Vec<_>>>()?;
        Some(JumpTable {
            address,
            entry_bytes: bytes,
            index: Reg(index.into(), if extended { 32 } else { 64 }),
            targets,
        })
    }
    pub(super) fn transfers(&self, g: &Graph, end: u64) -> BTreeMap<u64, Transfer> {
        let mut tables = BTreeMap::new();
        let mut fuel = 2048;
        let incoming = self.incoming_facts(g, false);
        for b in &g.blocks {
            let Some(br) = b.instructions.last() else {
                continue;
            };
            // Accept only a local address created in this block. A newly
            // discovered edge to BR splits the block and invalidates the proof.
            if matches!(br.flow, Flow::Indirect | Flow::Jump(_))
                && br.text.starts_with("br ")
                && let Some(Reg(reg, 64)) = &br.indirect
                && let [.., adr, _] = b.instructions.as_slice()
                && let Some((dst, 64, Imm(pc))) = set(adr)
                && dst == reg
                && adr.text.starts_with("adr ")
                && (g.function.address..end).contains(&(*pc as u64))
                && pc % 4 == 0
                && fuel > 0
            {
                tables.insert(br.address, Transfer::Jump(*pc as u64));
                fuel -= 1;
                continue;
            }
            if !matches!(br.flow, Flow::Indirect | Flow::Switch(_))
                || b.address == g.function.address
            {
                continue;
            }
            let mut preds = g
                .blocks
                .iter()
                .filter(|p| p.successors.contains(&b.address));
            if let Some(pred) = preds.next()
                && preds.next().is_none()
                && let Some(facts) = incoming.get(&b.address)
                && let Some(table) = self.compact_table(b, pred, g.function.address..end, facts)
            {
                if table.targets.len() > fuel {
                    break;
                }
                fuel -= table.targets.len();
                tables.insert(br.address, Transfer::Switch(table));
            }
        }
        tables
    }
}

// An enum copy thunk may rely on the caller for a valid discriminant.
// Establish a common argument contract without claiming the table length.
// Every word after BR and before the next function must belong to a
// straight-line returning arm. Every arm must be witnessed in the table.
impl Session<'_, '_> {
    pub(super) fn copy_dispatch_reads(&self, g: &Graph) -> Option<render::Reads> {
        if self.abi != Abi::Arm64 || !g.calls.is_empty() || g.warnings.len() != 1 {
            return None;
        }
        let [b] = g.blocks.as_slice() else {
            return None;
        };
        let [tag, page, off, base, load, sum, br] = b.instructions.as_slice() else {
            return None;
        };
        let (index, 64, Unary(op, ptr)) = set(tag)? else {
            return None;
        };
        let (code, 64, Imm(origin)) = set(base)? else {
            return None;
        };
        let (entry, 32, Unary(read, src)) = set(load)? else {
            return None;
        };
        let (tab, idx) = add(src)?;
        let (jump, 64, expr) = set(sum)? else {
            return None;
        };
        let (a, bits) = add(expr)?;
        let table = reg(tab)?;
        if op != "load64"
            || frame::offset(ptr, "x1") != Some(0)
            || read != "load8"
            || reg(idx) != Some(index)
            || *origin as u64 != br.next
            || reg(a) != Some(code)
            || shifted(bits, 2)? != entry
            || reg(br.indirect.as_ref()?)? != jump
            || !matches!(br.flow, Flow::Indirect)
            || !br.text.starts_with("br ")
            || [index, table, code, entry]
                .into_iter()
                .collect::<BTreeSet<_>>()
                .len()
                != 4
        {
            return None;
        }
        let mut facts = BTreeMap::new();
        for i in [page, off] {
            let (dst, 64, value) = set(i)? else {
                return None;
            };
            if dst != table || !render::pure(value) {
                return None;
            }
            pointers::transfer(self.image, self.abi, &mut facts, i);
        }
        let address = *facts.get(table)?;
        let end = *self.names.range(br.next..).next()?.0;
        let len = end.checked_sub(br.next)?;
        if !(24..=512).contains(&len) || len % 4 != 0 {
            return None;
        }
        let mut arms = BTreeSet::new();
        let mut arm = br.next;
        if [index, table, code, entry, jump]
            .iter()
            .any(|r| render::arg(self.abi, r) != 0)
        {
            return None;
        }
        let mut available = BTreeSet::from([index.to_string()]);
        let mut stored = false;
        for pc in (br.next..end).step_by(4) {
            let i = arm::decode(self.image.code_bytes(pc).ok()?, pc)?;
            match i.flow {
                Flow::Next => {
                    for e in &i.effects {
                        match e {
                            Effect::Set(dst, _, Unary(op, p))
                                if op.starts_with("load")
                                    && frame::offset(p, "x1").is_some()
                                    && render::arg(self.abi, dst) == 0 =>
                            {
                                available.insert(dst.clone());
                            }
                            Effect::Store(_, p, Reg(r, _))
                                if available.contains(r) && frame::offset(p, "x0").is_some() =>
                            {
                                stored = true
                            }
                            _ => return None,
                        }
                    }
                }
                Flow::Return if stored => {
                    arms.insert((arm - br.next) / 4);
                    available.retain(|r| r == index);
                    arm = i.next;
                    stored = false;
                }
                _ => return None,
            }
        }
        if arm != end || arms.len() < 3 {
            return None;
        }
        let mut seen = BTreeSet::new();
        for j in 0..256 {
            let k = u64::from(self.image.constant_data(address.checked_add(j)?, 1)?[0]);
            if !arms.contains(&k) {
                break;
            }
            seen.insert(k);
            if seen == arms {
                break;
            }
        }
        if seen != arms {
            return None;
        }
        // No instruction may redefine either argument or use any other input.
        let mut facts = render::reads(g, self.abi, false);
        if facts.observed != 2 {
            return None;
        }
        facts.observed |= 1;
        facts.widths[0] = 64;
        facts.uncertain = 0;
        Some(facts)
    }
}
