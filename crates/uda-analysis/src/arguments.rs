//! Last definitions reaching each inferred integer argument at each call.
//! Search backwards from the instruction, revisiting the full block when a
//! back edge reaches it. Opaque operations and caller-saved registers kill facts.
use super::*;

/// All reaching function-pointer loads use this byte displacement.
/// Their bases need not be the same object or even a virtual table.
#[derive(Debug, Serialize)]
pub struct CallbackLoad {
    pub offset: u64,
    pub instructions: Vec<u64>,
}

#[derive(Debug, Serialize)]
pub struct CallInputs {
    #[serde(skip)]
    pub(crate) pointer_inputs: Vec<(u8,u8)>,
    /// Contextual or installed table candidates. Never a direct target.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub machine_outputs: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub machine_inputs: Vec<String>,
    #[serde(skip)]
    pub(crate) clean_callback: bool,
    /// Registers excluded by the body read analysis before caller hints.
    #[serde(skip)]
    pub(crate) unread: u16,
    #[serde(skip)]
    pub(crate) displaced_setup: bool,
    #[serde(skip)]
    pub(crate) result_index: Option<(u64, i64)>,
    pub address: u64,
    pub partial: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table_offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_load: Option<CallbackLoad>,
    #[serde(skip)]
    pub(crate) forwarding_candidate: bool,
    #[serde(skip)]
    pub(crate) frame_pair: bool,
    #[serde(skip)]
    pub(crate) dispatch_candidate: bool,
    #[serde(skip)]
    pub(crate) scalar_local: bool,
    #[serde(skip)]
    pub(crate) record: Option<Record>,
    /// Address-taken local definitions ignored only for the ABI setup check.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub private_stores: Vec<u64>,
    /// Secondary register inferred only on this call's nonzero path.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub guarded_second: bool,
    /// The status producer defines the payload on zero instead.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub zero_payload: bool,
    /// The caller rules out -1, the consumer independently rules out 0.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub split_guard: bool,
    /// Additional register inputs excluded at this call only.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub excluded: Vec<&'static str>,
    /// Why this individual invocation can have a shorter argument list
    /// than the open prototype. No authority to remove memory accesses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site_evidence: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partial_reason: Option<&'static str>,
    /// Reaching writes to registers that the callee might consume.
    /// Kept separate from observed reads, including during SSA pruning.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub possible: Vec<Argument>,
    /// Extra setup supported by two or more independent callers.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub corroborated: Vec<&'static str>,
    /// Contiguous register setup on every path to an unresolved callback.
    /// These are displayed as possibilities, never as observed reads.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub callback_setup: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_view: Option<ssa::Type>,
    /// Agreement among observed implementations, not a closed target set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub virtual_result: Option<ssa::Type>,
    #[serde(skip_serializing_if = "ReturnConvention::scalar")]
    pub convention: ReturnConvention,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub output_sources: Vec<Source>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prototype: Option<KnownSignature>,
    pub target: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stack_arguments: Vec<StackArgument>,
    /// Contiguous integer stack slots read by the callee at its entry.
    pub fixed_stack_slots: usize,
    /// None when no signature could be recovered.
    pub arguments: Option<Vec<Argument>>,
    /// For a shared call in a simple if/else, literals on each incoming edge.
    /// Neither path is an unconditional fact about the call.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub branch_literals: BTreeMap<u64, BTreeMap<&'static str, uda_core::StringLiteral>>,
}

#[derive(Debug, Serialize)]
pub struct Argument {
    pub register: &'static str,
    pub sources: Vec<Source>,
    /// Consistent setup width across independent callers, separate from
    /// the callee's own use of this register.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caller_width: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_width: Option<u8>,
    /// Constant register bits immediately before this call, if all paths agree.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub literal: Option<uda_core::StringLiteral>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Source {
    Entry,
    Write(u64),
    CallResult(u64),
    Clobbered(u64),
    Unknown(u64),
    Truncated,
}

struct Search<'a> {
    graph: &'a Graph,
    results: &'a results::Results,
    abi: Abi,
    predecessors: Vec<Vec<usize>>,
    fuel: usize,
    stack_fuel: usize,
    private: BTreeSet<u64>,
    saves: Option<(BTreeSet<u64>, bool)>,
}
impl<'a> Search<'a> {
    fn new(graph: &'a Graph, abi: Abi, results: &'a results::Results) -> Self {
        let mut predecessors = vec![vec![]; graph.blocks.len()];
        for (idx, b) in graph.blocks.iter().enumerate() {
            for t in &b.successors {
                if let Ok(n) = graph.blocks.binary_search_by_key(t, |b| b.address) {
                    predecessors[n].push(idx);
                }
            }
        }
        Search {
            results,
            graph,
            abi,
            predecessors,
            fuel: 65536,
            stack_fuel: 65536,
            private: BTreeSet::new(),
            saves: None,
        }
    }

    /// Look for potential outgoing stack data on any predecessor since
    /// its last normal call. A TLV access does not reset argument setup.
    // A store in a different arm cannot prepare this invocation. When
    // the global alias check fails, require a store-free path on every
    // incoming edge back to an ordinary call. Never exempt a spill.
    fn clean_setup(&self, block: usize, before: usize) -> bool {
        let mut todo = vec![(block, before)];
        let mut seen = BTreeSet::new();
        let mut fuel = 256;
        'path: while let Some((idx, limit)) = todo.pop() {
            for i in self.graph.blocks[idx].instructions[..limit].iter().rev() {
                if fuel == 0 {
                    return false;
                }
                fuel -= 1;
                if matches!(i.flow, Flow::Call(_)) && !i.tlv {
                    continue 'path;
                }
                if i.effects
                    .iter()
                    .any(|e| matches!(e, Effect::Store(..) | Effect::Opaque | Effect::Ordered(..)))
                {
                    return false;
                }
            }
            if idx == 0 || self.predecessors[idx].is_empty() {
                return false;
            }
            for &p in &self.predecessors[idx] {
                if seen.insert(p) {
                    todo.push((p, self.graph.blocks[p].instructions.len()));
                }
            }
        }
        true
    }
    // A literal slice can have unrelated temporaries in the frame.
    // Require every reaching store to be a direct, displaced local and
    // the low outgoing word to remain untouched on all paths.
    fn displaced_setup(&self, block: usize, before: usize) -> Option<()> {
        let layout = ssa::local_region::entry_layout(self.graph)?;
        if !layout.released {
            return None;
        }
        let mut todo = vec![(block, before)];
        let mut seen = BTreeSet::new();
        let mut fuel = 512usize;
        'path: while let Some((idx, end)) = todo.pop() {
            if !seen.insert((idx, end)) {
                continue;
            }
            for i in self.graph.blocks[idx].instructions[..end].iter().rev() {
                fuel = fuel.checked_sub(1)?;
                if matches!(i.flow, Flow::Call(_)) && !i.tlv {
                    continue 'path;
                }
                if layout.saves.contains(&i.address) {
                    continue;
                }
                for e in &i.effects {
                    match e {
                        Effect::Store(_, p, _) if frame::offset(p, "sp")? < 8 => return None,
                        Effect::Ordered(..) | Effect::Opaque => return None,
                        _ => {}
                    }
                }
            }
            todo.extend(
                self.predecessors[idx]
                    .iter()
                    .map(|&p| (p, self.graph.blocks[p].instructions.len())),
            );
        }
        Some(())
    }
    // A paired vector spill followed by an immediate, exact reload
    // around this call is local save storage. Preserve both memory ops.
    fn saved_vectors(&self, block: usize, before: usize) -> Option<u64> {
        let code = &self.graph.blocks[block].instructions;
        let call = code.get(before)?;
        if !matches!(call.flow, Flow::Call(Some(_))) || call.indirect.is_some() {
            return None;
        }
        let reload = code.get(before + 1)?;
        if reload.effects.len() != 2 || !matches!(reload.flow, Flow::Next) {
            return None;
        }
        let (bytes, _) = ssa::local_region::allocation(self.graph)?;
        if !ssa::local_region::entry_layout(self.graph)?.released
            || ssa::local_region::indirect_stack_write(self.graph)?
        {
            return None;
        }
        for inst in code[..before].iter().rev().take(16) {
            if !matches!(inst.flow, Flow::Next) {
                return None;
            }
            let exact = |(store, load): (&Effect, &Effect)| {
                let (
                    Effect::Store(128, p, Expr::Reg(r, 128)),
                    Effect::Set(dst, 128, Expr::Unary(op, q)),
                ) = (store, load)
                else {
                    return false;
                };
                r == dst
                    && op == "load128"
                    && p == &**q
                    && frame::offset(p, "sp").is_some_and(|k| k > 0 && k <= bytes - 16)
            };
            if inst.effects.len() == 2 && inst.effects.iter().zip(&reload.effects).all(exact) {
                return Some(inst.address);
            }
            if inst.effects.iter().any(|e| match e {
                Effect::Set(r, _, _) => r == "sp",
                Effect::Store(_, p, _) => frame::references(p, "sp") || frame::references(p, "x29"),
                Effect::Ordered(..) | Effect::Opaque => true,
                _ => false,
            }) {
                return None;
            }
        }
        None
    }
    // A pair of distinct address-taken locals followed by a readback
    // of the first record. Keep this weaker evidence separate from a
    // clean setup: the target also needs independent bounded callers.
    fn frame_pair(&self, idx: usize, pos: usize) -> Option<()> {
        let code = &self.graph.blocks[idx].instructions;
        let layout = ssa::local_region::entry_layout(self.graph)?;
        if !layout.released {
            return None;
        }
        let addr = |i: &Inst, dst: &str| {
            let [Effect::Set(r, 64, v)] = i.effects.as_slice() else {
                return None;
            };
            let k = frame::offset(v, "sp")?;
            (r == dst
                && matches!(i.flow, Flow::Next)
                && k >= 16
                && k % 8 == 0
                && k.checked_add(8)? <= layout.local_bytes)
                .then_some(k)
        };
        let x = addr(code.get(pos.checked_sub(2)?)?, "x0")?;
        let y = addr(&code[pos - 1], "x1")?;
        if x == y
            || !matches!(code.get(pos+1)?.effects.as_slice(),[Effect::Set(_,64,Expr::Unary(op,p)),..] if op=="load64" && frame::offset(p,"sp")==Some(x))
        {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut todo = vec![(idx, pos)];
        let mut fuel = 4096usize;
        let mut aliases = Search::new(self.graph, self.abi, self.results);
        'path: while let Some((block, end)) = todo.pop() {
            if !seen.insert((block, end)) {
                continue;
            }
            for (n, inst) in self.graph.blocks[block].instructions[..end]
                .iter()
                .enumerate()
                .rev()
            {
                fuel = fuel.checked_sub(1)?;
                if matches!(inst.flow, Flow::Call(_)) && !inst.tlv {
                    continue 'path;
                }
                for e in &inst.effects {
                    match e {
                        Effect::Store(bits, p, _) => {
                            let extent = i64::from(bits.div_ceil(8));
                            let inside = |k: i64| {
                                k >= 16
                                    && k.checked_add(extent)
                                        .is_some_and(|end| end <= layout.local_bytes)
                            };
                            if let Some(k) = frame::offset(p, "sp") {
                                if !inside(k) {
                                    return None;
                                }
                                continue;
                            }
                            // A saved register can name a different local in
                            // each arm. Check every reaching base separately.
                            let (reg, delta) = (19..=28).find_map(|k| {
                                let reg = format!("x{k}");
                                Some((reg.clone(), frame::offset(p, &reg)?))
                            })?;
                            let sources = aliases.reaching(&reg, block, n);
                            if sources.is_empty() {
                                return None;
                            }
                            for source in sources {
                                let Source::Write(pc) = source else {
                                    return None;
                                };
                                let bs = &self.graph.blocks;
                                let b =
                                    &bs[bs.partition_point(|b| b.address <= pc).checked_sub(1)?];
                                let inst = &b.instructions[b
                                    .instructions
                                    .binary_search_by_key(&pc, |i| i.address)
                                    .ok()?];
                                if !inside(addr(inst, &reg)?.checked_add(delta)?) {
                                    return None;
                                }
                            }
                        }
                        Effect::Opaque | Effect::Ordered(..) => return None,
                        _ => {}
                    }
                }
            }
            for &pred in &self.predecessors[block] {
                todo.push((pred, self.graph.blocks[pred].instructions.len()));
            }
        }
        Some(())
    }
    fn stack_setup(&mut self, block: usize, before: usize, private: &mut BTreeSet<u64>) -> bool {
        let tail = matches!(
            self.graph.blocks[block].instructions[before].flow,
            Flow::Tail(_)
        );
        let vectors = self.saved_vectors(block, before);
        let mut todo = vec![(block, before)];
        let mut seen = BTreeSet::new();
        'path: while let Some((idx, limit)) = todo.pop() {
            for i in self.graph.blocks[idx].instructions[..limit].iter().rev() {
                if self.stack_fuel == 0 {
                    return true;
                }
                self.stack_fuel -= 1;
                if matches!(i.flow, Flow::Call(_)) && !i.tlv {
                    continue 'path;
                }
                if i.effects.iter().any(|e| matches!(e, Effect::Store(..))) {
                    let (saves, released) = self.saves.get_or_insert_with(|| {
                        ssa::local_region::entry_layout(self.graph)
                            .map(|layout| (layout.saves, layout.released))
                            .unwrap_or_else(|| (frame::hidden(self.graph, self.abi), false))
                    });
                    // Every direct local store is below the outgoing SP
                    // after a matched tail epilogue. Normal calls still
                    // have a live allocation and must check these stores.
                    if !tail && (self.private.contains(&i.address) || vectors == Some(i.address)) {
                        private.insert(i.address);
                        continue;
                    }
                    if saves.contains(&i.address) || tail && *released {
                        continue;
                    }
                }
                if i.effects.iter().any(|e| match e {
                    Effect::Store(_, p, _) => {
                        frame::references(p, "sp") || frame::references(p, "x29")
                    }
                    Effect::Opaque => true,
                    _ => false,
                }) {
                    return true;
                }
            }
            for &p in &self.predecessors[idx] {
                if seen.insert(p) {
                    todo.push((p, self.graph.blocks[p].instructions.len()));
                }
            }
        }
        false
    }
    // Retry with only the stores of one observed object exempted. A
    // tagged record still needs independent displaced witnesses later.
    fn dispatch_storage(
        &mut self,
        idx: usize,
        pos: usize,
        mask: u16,
        limit: &mut Option<i64>,
        aggregate: &mut Option<Record>,
        private: &mut BTreeSet<u64>,
    ) -> bool {
        let block = &self.graph.blocks[idx];
        let tagged = (mask == 0xfc)
            .then(|| record(&block.instructions, pos))
            .flatten();
        if let Some(rec) = tagged
            && ssa::local_region::isolated_record(block, pos, rec.base)
        {
            *aggregate = Some(rec);
            return true;
        }
        let limit = *limit.get_or_insert_with(|| {
            ssa::local_region::entry_layout(self.graph)
                .filter(|l| l.released)
                .map(|l| l.local_bytes)
                .unwrap_or(0)
        });
        let stores = if let Some(rec) = tagged {
            rec.base
                .checked_add(16)
                .filter(|end| *end <= limit)
                .map(|_| BTreeSet::from(rec.stores))
        } else {
            inout(&block.instructions, pos, limit)
        };
        let Some(stores) = stores else { return false };
        let saved = std::mem::replace(&mut self.private, stores);
        let clear = !self.stack_setup(idx, pos, private);
        self.private = saved;
        if !clear || tagged.is_some() {
            private.clear();
        }
        if clear {
            *aggregate = tagged;
        }
        clear
    }
    fn reaching(&mut self, reg: &str, block: usize, before: usize) -> Vec<Source> {
        let mut todo = vec![(block, before)];
        let mut seen = BTreeSet::new();
        let mut result = BTreeSet::new();
        'path: while let Some((idx, limit)) = todo.pop() {
            let b = &self.graph.blocks[idx];
            for i in b.instructions[..limit].iter().rev() {
                if self.fuel == 0 || result.len() >= 32 {
                    result.insert(Source::Truncated);
                    break 'path;
                }
                self.fuel -= 1;
                if let Flow::Call(target) = i.flow
                    && !self.abi.preserved(reg)
                    && !(i.tlv && self.abi.tlv_saved(reg))
                {
                    let conv = target
                        .and_then(|t| self.results.get(&t))
                        .copied()
                        .unwrap_or_default();
                    let primary = reg == self.abi.result() && conv != ReturnConvention::Indirect;
                    let second = Some(reg) == self.abi.second_result()
                        && matches!(conv, ReturnConvention::Pair { .. });
                    result.insert(if primary || second {
                        Source::CallResult(i.address)
                    } else {
                        Source::Clobbered(i.address)
                    });
                    continue 'path;
                }
                for e in i.effects.iter().rev() {
                    let source = match e {
                        Effect::Set(r, _, _) | Effect::Ordered(Some(r), _) if r == reg => {
                            Source::Write(i.address)
                        }
                        Effect::Opaque => Source::Unknown(i.address),
                        _ => continue,
                    };
                    result.insert(source);
                    continue 'path;
                }
            }
            if b.address == self.graph.function.address {
                result.insert(Source::Entry);
            }
            for &p in &self.predecessors[idx] {
                if seen.insert(p) {
                    todo.push((p, self.graph.blocks[p].instructions.len()));
                }
            }
        }
        result.into_iter().collect()
    }
}

// A tag and a pointer-sized field are initialized together, then the
// field address (not the tag) is passed in X0. Record even displaced
// instances so independent functions can corroborate the layout.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Record {
    pub base: i64,
    pub tag: i64,
    pub stores: [u64; 2],
}

fn record(code: &[Inst], pos: usize) -> Option<Record> {
    relative_record(code, pos, "sp")
}

fn relative_record(code: &[Inst], pos: usize, reg: &str) -> Option<Record> {
    let window = code.get(pos.checked_sub(5)?..pos)?;
    // Scheduling the address calculation after both stores permits reuse
    // of the tag register. Only accept these two straight-line orders.
    let (base, field, value, tag, arg) = match window {
        [field, value, tag, base, arg]
            if matches!(field.effects.as_slice(), [Effect::Store(..)]) =>
        {
            (base, field, value, tag, arg)
        }
        [base, field, value, tag, arg] => (base, field, value, tag, arg),
        _ => return None,
    };
    if !matches!(code[pos].flow, Flow::Call(Some(_)))
        || code[pos - 5..pos]
            .iter()
            .any(|i| !matches!(i.flow, Flow::Next))
    {
        return None;
    }
    let [Effect::Set(tmp, 64, addr)] = base.effects.as_slice() else {
        return None;
    };
    let [Effect::Store(64, p, Expr::Reg(_, 64))] = field.effects.as_slice() else {
        return None;
    };
    let [Effect::Set(t, 32, Expr::Imm(v))] = value.effects.as_slice() else {
        return None;
    };
    let [Effect::Store(8, q, Expr::Reg(src, _))] = tag.effects.as_slice() else {
        return None;
    };
    let [Effect::Set(dst, 64, ptr)] = arg.effects.as_slice() else {
        return None;
    };
    let k = frame::offset(addr, reg)?;
    if (reg == "sp" && k < 0)
        || (reg == "x29" && k >= 0)
        || k % 8 != 0
        || (t == tmp && base.address < tag.address)
        || t != src
        || dst != "x0"
        || !(0..=255).contains(v)
        || matches!(tmp.as_str(), "sp" | "x29")
        || frame::offset(ptr, tmp)? != 8
        || frame::offset(q, reg)? != k
        || frame::offset(p, reg)? != k.checked_add(8)?
    {
        return None;
    }
    Some(Record {
        base: k,
        tag: *v,
        stores: [field.address, tag.address],
    })
}

// Recognize an in/out aggregate by its lifetime, including when its
// address is SP itself. Require contiguous initialization, passing the
// base in X0, and reading a non-leading field back after this exact call.
fn inout(code: &[Inst], pos: usize, limit: i64) -> Option<BTreeSet<u64>> {
    if !matches!(code[pos].flow, Flow::Call(Some(_))) || code[pos].no_return {
        return None;
    }
    let (address, setup) = code[..pos].split_last()?;
    let [Effect::Set(r, 64, v)] = address.effects.as_slice() else {
        return None;
    };
    let base = frame::offset(v, "sp")?;
    if r != "x0" || base < 0 || base % 8 != 0 || base.checked_add(16)? > limit {
        return None;
    }
    let mut fields = BTreeMap::new();
    for i in setup.iter().rev().take(12) {
        if !matches!(i.flow, Flow::Next) {
            break;
        }
        for e in &i.effects {
            match e {
                Effect::Store(64, p, Expr::Reg(_, 64) | Expr::Imm(_)) => {
                    let k = frame::offset(p, "sp")?;
                    if k < base
                        || k % 8 != 0
                        || k.checked_add(8)? > limit
                        || fields.insert(k, i.address).is_some()
                    {
                        return None;
                    }
                }
                Effect::Set(dst, _, _) if dst != "sp" && dst != "x29" => {}
                _ => return None,
            }
        }
        if fields.contains_key(&base) {
            break;
        }
    }
    if fields.len() < 2
        || fields
            .keys()
            .copied()
            .ne((0..fields.len()).map(|k| base + 8 * k as i64))
    {
        return None;
    }
    for i in code[pos + 1..].iter().take(4) {
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        for e in &i.effects {
            let Effect::Set(dst, _, v) = e else {
                return None;
            };
            if dst == "sp" || dst == "x29" {
                return None;
            }
            if let Expr::Unary(op, p) = v
                && matches!(op.as_str(), "load64" | "load128")
                && let Some(k) = frame::offset(p, "sp")
            {
                let last = k.checked_add(if op == "load128" { 8 } else { 0 })?;
                if last > base && fields.contains_key(&k) && fields.contains_key(&last) {
                    return Some(fields.into_values().collect());
                }
                return None;
            }
        }
    }
    None
}

#[derive(Default)]
pub(super) struct CallerFacts {
    pub widths: [u8; 8],
    pub written: u16,
    pub conflicts: u16,
    pub prefix: Option<usize>,
    pub local_pair: bool,
    pub record: Option<Record>,
    pub forwarded: u16,
    pub live: u16,
}

fn local_offset(code: &[Inst]) -> Option<i64> {
    for i in code.iter().rev().take(2) {
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        match i.effects.as_slice() {
            [Effect::Set(r, 64, v)] if r == "x0" => {
                return frame::offset(v, "sp").filter(|k| *k > 0);
            }
            [Effect::Set(r, 64, _)] if r == "x1" => {}
            _ => return None,
        }
    }
    None
}

// The actual address passed here must match a retained word store.
// An optional register assigned in the call block is fresh evidence
// even if another route through the caller would have killed it.
fn scalar_setup(
    g: &Graph,
    b: &Block,
    pos: usize,
    private: &BTreeSet<u64>,
    possible: &[Argument],
) -> bool {
    let Some(k) = local_offset(&b.instructions[..pos]) else {
        return false;
    };
    if possible
        .iter()
        .flat_map(|a| &a.sources)
        .any(|s| matches!(s,Source::Write(pc) if *pc>=b.address))
    {
        return false;
    }
    private.iter().any(|pc| {
        let next = g.blocks.partition_point(|b| b.address <= *pc);
        let Some(idx) = next.checked_sub(1) else { return false };
        let code = &g.blocks[idx].instructions;
        let Ok(n) = code.binary_search_by_key(pc, |i| i.address) else { return false };
        matches!(code[n].effects.as_slice(), [Effect::Store(32, p, _)] if frame::offset(p, "sp") == Some(k))
    })
}

/// Keep precise setup across block boundaries. Only unanimous reaching
/// writes support a width. Even one possible higher write vetoes a bound.
pub(super) fn caller_facts(graph: &Graph) -> BTreeMap<u64, CallerFacts> {
    let mut out = BTreeMap::new();
    let results = results::Results::default();
    let mut search = Search::new(graph, Abi::Arm64, &results);
    search.fuel = 65536;
    search.stack_fuel = 16384;
    let width = |pc: u64, reg: &str| -> Option<u8> {
        let b = &graph.blocks[graph
            .blocks
            .partition_point(|b| b.address <= pc)
            .checked_sub(1)?];
        let i = &b.instructions[b
            .instructions
            .binary_search_by_key(&pc, |i| i.address)
            .ok()?];
        i.effects.iter().rev().find_map(|e| match e {
            Effect::Set(dst, w, _) if dst == reg => Some(*w),
            _ => None,
        })
    };
    for (idx, b) in graph.blocks.iter().enumerate() {
        for (pos, i) in b.instructions.iter().enumerate() {
            if !matches!(i.flow, Flow::Call(Some(_)) | Flow::Tail(_))
                || i.indirect.is_some()
                || i.tlv
            {
                continue;
            }
            let mut facts = CallerFacts::default();
            let mut killed = 0u16;
            for (k, &reg) in Abi::Arm64.args().iter().enumerate() {
                let sources = search.reaching(reg, idx, pos);
                if sources.contains(&Source::Entry) {
                    facts.live |= 1 << k;
                }
                if matches!(sources.as_slice(), [Source::Entry]) {
                    facts.forwarded |= 1 << k;
                }
                if sources.is_empty()
                    || sources.iter().any(|s| {
                        matches!(s, Source::Write(_) | Source::Unknown(_) | Source::Truncated)
                    })
                {
                    facts.written |= 1 << k;
                }
                let mut writes = sources.iter().filter_map(|s| match s {
                    Source::Write(pc) => width(*pc, reg),
                    _ => None,
                });
                if let Some(bits) = writes.next() {
                    if writes.any(|w| w != bits) {
                        facts.conflicts |= 1 << k;
                    } else if sources
                        .iter()
                        .all(|s| matches!(s,Source::Write(pc) if width(*pc,reg)==Some(bits)))
                    {
                        facts.widths[k] = bits;
                    }
                } else if k >= 2
                    && !sources.is_empty()
                    && sources.iter().all(|s| matches!(s, Source::Clobbered(_)))
                {
                    killed |= 1 << k;
                }
            }
            let n = facts.widths.iter().take_while(|&&w| w != 0).count();
            if matches!(i.flow, Flow::Call(Some(_)))
                && (2..8).contains(&n)
                && killed == (0xff << n) & 0xff
                && !search.stack_setup(idx, pos, &mut BTreeSet::new())
            {
                facts.prefix = Some(n);
            }
            // X2 can be overwritten by a method pointer. Track
            // independent setups with all *higher* registers killed.
            facts.local_pair = matches!(i.flow, Flow::Call(Some(_)))
                && facts.widths[..2] == [64, 64]
                && killed & 0xf8 == 0xf8
                && local_offset(&b.instructions[..pos]).is_some();
            facts.record = record(&b.instructions, pos);
            out.insert(i.address, facts);
        }
    }
    out
}

impl Search<'_> {
    // Follow copies of the target separately from its arguments. Require
    // every incoming definition to reach a load with the same displacement.
    fn callback_load(&mut self, idx: usize, pos: usize, target: &Expr) -> Option<CallbackLoad> {
        let Expr::Reg(reg, 64) = target else {
            return None;
        };
        let mut work = vec![(reg.clone(), idx, pos)];
        let mut instructions = BTreeSet::new();
        let mut offset = None;
        let mut budget = 32usize;
        while let Some((r, b, k)) = work.pop() {
            let sources = self.reaching(&r, b, k);
            if sources.is_empty() {
                return None;
            }
            for src in sources {
                budget = budget.checked_sub(1)?;
                let Source::Write(pc) = src else { return None };
                let block = self
                    .graph
                    .blocks
                    .partition_point(|b| b.address <= pc)
                    .checked_sub(1)?;
                let code = &self.graph.blocks[block].instructions;
                let n = code.binary_search_by_key(&pc, |i| i.address).ok()?;
                let value = code[n].effects.iter().rev().find_map(|e| match e {
                    Effect::Set(dst, 64, v) if *dst == r => Some(v),
                    _ => None,
                })?;
                match value {
                    Expr::Reg(source, 64) => work.push((source.clone(), block, n)),
                    Expr::Unary(load, p) if load == "load64" => {
                        let base = match &**p {
                            Expr::Reg(r, 64) => r,
                            Expr::Binary("+", x, _) => {
                                let Expr::Reg(r, 64) = &**x else { return None };
                                r
                            }
                            _ => return None,
                        };
                        if matches!(base.as_str(), "sp" | "x29") {
                            return None;
                        }
                        let off = u64::try_from(frame::offset(p, base)?).ok()?;
                        if off > 4096
                            || off % 8 != 0
                            || offset.replace(off).is_some_and(|prev| prev != off)
                        {
                            return None;
                        }
                        instructions.insert(pc);
                    }
                    _ => return None,
                }
            }
        }
        Some(CallbackLoad {
            offset: offset?,
            instructions: instructions.into_iter().collect(),
        })
    }

    // Intersect fresh writes across short branch arms. Exhaustion, loops
    // and stores stop a path. Writes closer to the call remain usable.
    fn callback_setup(
        &self,
        idx: usize,
        pos: usize,
        target: &Expr,
        possible: &[Argument],
    ) -> Vec<&'static str> {
        let mut todo = vec![(idx, pos, 12u8, 0u16)];
        let mut common = 0xffu16;
        let mut budget = 96usize;
        while let Some((block, end, mut left, mut mask)) = todo.pop() {
            let b = &self.graph.blocks[block];
            for i in b.instructions[..end].iter().rev() {
                if left == 0 {
                    break;
                }
                if budget == 0 {
                    return vec![];
                }
                budget -= 1;
                left -= 1;
                if !matches!(i.flow, Flow::Next | Flow::Jump(_) | Flow::If(..))
                    || i.effects.iter().any(|e| {
                        !matches!(
                            e,
                            Effect::Set(_, 32 | 64, _) | Effect::Compare(..) | Effect::ZeroTest(..)
                        )
                    })
                {
                    left = 0;
                    break;
                }
                for e in &i.effects {
                    if let Effect::Set(r, _, _) = e
                        && let Some(k) = Abi::Arm64.args().iter().position(|&a| a == r)
                    {
                        mask |= 1 << k;
                    }
                }
            }
            let preds = &self.predecessors[block];
            if left == 0 || b.address == self.graph.function.address || preds.is_empty() {
                common &= mask;
            } else {
                if preds.len() + todo.len() > 32 {
                    return vec![];
                }
                for &p in preds {
                    todo.push((p, self.graph.blocks[p].instructions.len(), left, mask));
                }
            }
        }
        Abi::Arm64
            .args()
            .iter()
            .copied()
            .zip(possible)
            .enumerate()
            .take_while(|(k, (r, a))| {
                common & (1 << k) != 0
                    && *r == a.register
                    && !frame::references(target, r)
                    && !a.sources.is_empty()
                    && a.sources.iter().all(|s| matches!(s, Source::Write(_)))
            })
            .map(|(_, (r, _))| r)
            .collect()
    }
}

pub(crate) fn recover(
    graph: &Graph,
    abi: Abi,
    signatures: &BTreeMap<u64, u16>,
    uncertain: &BTreeMap<u64, u16>,
    results: &results::Results,
    site_masks: &BTreeMap<u64, u16>,
    apple_children: Option<&[Graph]>,
) -> Vec<CallInputs> {
    let apple = apple_children.is_some();
    let mut isolated = BTreeMap::new();
    let mut confined = BTreeMap::new();
    if graph.calls.is_empty() {
        return Vec::new();
    }
    let mut search = Search::new(graph, abi, results);
    if apple
        && graph
            .calls
            .iter()
            .any(|c| c.target.is_some_and(|t| uncertain.contains_key(&t)))
    {
        search.private = ssa::local_region::private_spills(graph, signatures).unwrap_or_default();
    }
    let mut possible_fuel = 65536;
    let mut record_limit = None;
    let mut no_alias_stores = None;
    let mut callback_stack = 16384;
    let mut callback_fuel = 16384;
    let mut calls = Vec::new();
    for (idx, b) in graph.blocks.iter().enumerate() {
        for (pos, i) in b.instructions.iter().enumerate() {
            let target = match i.flow {
                Flow::Call(t) => t,
                Flow::Tail(t) => Some(t),
                Flow::Indirect if graph.indirect_tail(i) => None,
                _ => continue,
            };
            let incomplete = !i.tlv
                && target
                    .is_none_or(|t| uncertain.contains_key(&t) || !signatures.contains_key(&t));
            let local = site_masks.get(&i.address);
            let arguments = local
                .or_else(|| target.and_then(|t| signatures.get(&t)))
                .or(i.tlv.then_some(&1))
                .filter(|&&m| !incomplete || m != 0)
                .map(|mask| {
                    abi.args()
                        .iter()
                        .enumerate()
                        .filter(|(n, _)| *mask & (1 << n) != 0)
                        .map(|(_, &register)| Argument {
                            register,
                            sources: search.reaching(register, idx, pos),
                            caller_width: None,
                            read_width: None,
                            value: None,
                            literal: None,
                        })
                        .collect()
                });
            let mut excluded = vec![];
            let mut possible = vec![];
            let mut private = BTreeSet::new();
            let mut forwarding_candidate = false;
            let mut frame_pair = false;
            let mut dispatch_candidate = false;
            let mut aggregate = None;
            if incomplete {
                // Optional evidence must not consume the budget reserved
                // for observed reads at subsequent calls.
                std::mem::swap(&mut search.fuel, &mut possible_fuel);
                let mask = target
                    .and_then(|t| uncertain.get(&t))
                    .copied()
                    .unwrap_or(u16::MAX)
                    & !local.copied().unwrap_or_default();
                forwarding_candidate = abi == Abi::Arm64
                    && mask != 0
                    && mask & 3 == 0
                    && target.is_some()
                    && i.indirect.is_none();
                dispatch_candidate =
                    apple && target.is_some() && i.indirect.is_none() && mask != 0 && mask & 1 == 0;
                for (n, &register) in abi.args().iter().enumerate() {
                    if mask & (1 << n) == 0 {
                        continue;
                    }
                    let sources = search.reaching(register, idx, pos);
                    dispatch_candidate &= !sources.is_empty()
                        && sources.iter().all(|s| {
                            matches!(s, Source::Entry | Source::Clobbered(_) | Source::Write(_))
                        });
                    forwarding_candidate &= !sources.is_empty()
                        && sources
                            .iter()
                            .all(|s| matches!(s, Source::Entry | Source::Clobbered(_)));
                    // X0 and X1 might hold a returned aggregate even if
                    // result inference failed to recognise its producer.
                    if abi == Abi::Arm64
                        && n >= 2
                        && !sources.is_empty()
                        && sources.iter().all(|s| matches!(s, Source::Clobbered(_)))
                    {
                        excluded.push(register);
                    }
                    if sources.iter().any(|s| {
                        matches!(
                            s,
                            Source::Write(_) | Source::CallResult(_) | Source::Truncated
                        )
                    }) {
                        possible.push(Argument {
                            register,
                            sources,
                            caller_width: None,
                            read_width: None,
                            value: None,
                            literal: None,
                        });
                    }
                }
                // Derive alignment from a fresh, immediate SP-relative
                // definition only. Cache separately for each argument mask.
                let aligned = b.instructions[..pos]
                    .last()
                    .and_then(|prev| {
                        let [Effect::Set(r, 64, v)] = prev.effects.as_slice() else {
                            return None;
                        };
                        let k = frame::offset(v, "sp")?;
                        (k >= 0 && k % 2 == 0 && matches!(prev.flow, Flow::Next))
                            .then(|| crate::render::arg(abi, r))
                    })
                    .unwrap_or(0);
                let isolated_entry = i.indirect.is_none()
                    && target.is_some_and(|t| {
                        *isolated.entry((t, aligned)).or_insert_with(|| {
                            apple_children
                                .and_then(|gs| gs.iter().find(|g| g.function.address == t))
                                .and_then(|g| ssa::local_region::isolated_entry(g, aligned))
                                .is_some()
                        })
                    });
                // A record in a split or shrink-wrapped frame can be
                // isolated locally even when unrelated arms use aliases.
                let state_record = apple
                    && mask == 0xe0
                    && excluded.len() == 3
                    && possible.is_empty()
                    && target
                        .and_then(|t| apple_children?.iter().find(|c| c.function.address == t))
                        .is_some_and(|child| {
                            flag_record(graph, &b.instructions[..pos], child).is_some()
                        });
                let isolated_record = if dispatch_candidate
                    && mask == 0xfc
                    && possible.is_empty()
                    && let Some(mut rec) = record(&b.instructions, pos)
                        .or_else(|| relative_record(&b.instructions, pos, "x29"))
                    && let Some(base) = ssa::local_region::live_record(
                        graph,
                        &search.predecessors,
                        idx,
                        pos - 5,
                        rec.base,
                    )
                    && (search.clean_setup(idx, pos - 5)
                        || (base >= 8 && search.displaced_setup(idx, pos - 5).is_some()))
                {
                    rec.base = base;
                    // A register kill alone cannot establish ownership
                    // of these stores. Require independent record witnesses.
                    excluded.clear();
                    aggregate = Some(rec);
                    true
                } else {
                    false
                };
                if dispatch_candidate && !isolated_record && !isolated_entry {
                    dispatch_candidate = *no_alias_stores.get_or_insert_with(|| {
                        ssa::local_region::indirect_stack_write(graph) == Some(false)
                    }) || (matches!(i.flow, Flow::Call(_))
                        && possible.len() == 2
                        && search.clean_setup(idx, pos));
                }
                if apple
                    && !dispatch_candidate
                    && matches!(i.flow, Flow::Call(Some(_)))
                    && mask != 0
                    && possible.is_empty()
                    && forwarding_candidate
                    && let Some(stores) = target
                        .and_then(|t| signatures.get(&t))
                        .and_then(|&m| ssa::local_region::indexed_stores(graph, m))
                {
                    search.private.extend(&stores);
                    private.extend(stores);
                    dispatch_candidate = true;
                }
                if (forwarding_candidate
                    || dispatch_candidate
                    || !excluded.is_empty() && excluded.len() == mask.count_ones() as usize)
                    && !isolated_record
                    && !state_record
                    && search.stack_setup(idx, pos, &mut private)
                    && !isolated_entry
                {
                    let local = forwarding_candidate
                        && possible.is_empty()
                        && matches!(i.flow, Flow::Call(Some(_)))
                        && apple_children.zip(target).is_some_and(|(children, t)| {
                            *confined.entry(t).or_insert_with(|| {
                                children
                                    .iter()
                                    .find(|g| g.function.address == t)
                                    .is_some_and(|g| {
                                        ssa::local_region::local_stack_only(g, children)
                                    })
                            })
                        });
                    if !local {
                        frame_pair = apple
                            && forwarding_candidate
                            && mask == 0xfc
                            && excluded.len() == 6
                            && matches!(i.flow, Flow::Call(Some(_)))
                            && search.frame_pair(idx, pos).is_some();
                        forwarding_candidate = false;
                        excluded.clear();
                        private.clear();
                        dispatch_candidate = dispatch_candidate
                            && possible.is_empty()
                            && search.dispatch_storage(
                                idx,
                                pos,
                                mask,
                                &mut record_limit,
                                &mut aggregate,
                                &mut private,
                            );
                    }
                }
                std::mem::swap(&mut search.fuel, &mut possible_fuel);
            }
            let convention = target
                .and_then(|t| results.get(&t))
                .copied()
                .unwrap_or_default();
            let output_sources = if convention.buffer() {
                search.reaching("x8", idx, pos)
            } else {
                vec![]
            };
            let mut callback_load = None;
            let callback_setup = match &i.indirect {
                Some(expr) if abi == Abi::Arm64 && incomplete && target.is_none() => {
                    if i.table_offset.is_none() {
                        std::mem::swap(&mut search.fuel, &mut callback_fuel);
                        callback_load = search.callback_load(idx, pos, expr);
                        std::mem::swap(&mut search.fuel, &mut callback_fuel);
                    }
                    search.callback_setup(idx, pos, expr, &possible)
                }
                _ => vec![],
            };
            let clean_callback = apple
                && !callback_setup.is_empty()
                && callback_setup.len() == possible.len()
                && (search.clean_setup(idx, pos)
                    || *no_alias_stores.get_or_insert_with(|| {
                        ssa::local_region::indirect_stack_write(graph) == Some(false)
                    }))
                && {
                    std::mem::swap(&mut search.stack_fuel, &mut callback_stack);
                    let clean = !search.stack_setup(idx, pos, &mut BTreeSet::new());
                    std::mem::swap(&mut search.stack_fuel, &mut callback_stack);
                    clean
                };
            let scalar_local = dispatch_candidate
                && !private.is_empty()
                && scalar_setup(graph, b, pos, &private, &possible);
            calls.push(CallInputs {
                pointer_inputs: vec![],
                unread: target
                    .and_then(|t| {
                        signatures.get(&t).map(|known| {
                            !(known
                                | uncertain.get(&t).copied().unwrap_or_default()
                                | local.copied().unwrap_or_default())
                        })
                    })
                    .unwrap_or_default(),
                result_index: None,
                displaced_setup: apple
                    && !clean_callback
                    && callback_setup == ["x0", "x1", "x2"]
                    && possible.len() == 3
                    && excluded == ["x3", "x4", "x5", "x6", "x7"]
                    && search.displaced_setup(idx, pos).is_some(),
                clean_callback,
                candidates: vec![],
                machine_outputs: vec![],
                machine_inputs: vec![],
                private_stores: private.into_iter().collect(),
                guarded_second: false,
                zero_payload: false,
                split_guard: false,
                forwarding_candidate,
                frame_pair,
                scalar_local,
                dispatch_candidate,
                record: aggregate,
                callback_setup,
                callback_load,
                table_offset: i.table_offset,
                convention,
                output_sources,
                possible,
                excluded,
                site_evidence: None,
                corroborated: vec![],
                result_view: None,
                virtual_result: None,
                partial_reason: None,
                address: i.address,
                partial: incomplete,
                prototype: i.tlv.then(KnownSignature::tlv),
                target,
                arguments,
                branch_literals: BTreeMap::new(),
                stack_arguments: vec![],
                fixed_stack_slots: 0,
            });
        }
    }
    calls
}

// Blocks and instructions are ordered by virtual address. Use the site, never
// the callee name: two calls to the same function can pass different strings.
// Preserve integer ABI positions without adding reads to a sparse mask.
// A gap describes an unobserved register, never an inferred value or type.
pub(crate) fn positioned<'a>(
    abi: Abi,
    values: impl Iterator<Item = (&'a str, String)>,
    declaration: bool,
) -> impl Iterator<Item = String> {
    let mut cursor = 0;
    values.flat_map(move |(reg, value)| {
        let pos = abi.args().iter().position(|&r| r == reg);
        let gap = cursor..pos.unwrap_or(cursor);
        if let Some(i) = pos {
            cursor = cursor.max(i + 1);
        }
        gap.map(move |i| {
            let r = abi.args()[i];
            if declaration {
                format!("unknown _{r} /* unobserved */")
            } else {
                format!("_ /* {r} */")
            }
        })
        .chain(std::iter::once(value))
    })
}

pub(crate) fn at(calls: &[CallInputs], address: u64) -> Option<&CallInputs> {
    calls
        .binary_search_by_key(&address, |c| c.address)
        .ok()
        .map(|i| &calls[i])
}

impl CallInputs {
    pub(crate) fn inline_hint(&self, r: &str) -> bool {
        self.corroborated.contains(&r) || self.callback_setup.contains(&r)
    }

    /// Every *possible extra* argument must trace exclusively to call
    /// clobbers on all predecessors. Entry values, unknown effects, loops
    /// without a source, and truncated searches cannot close a site.
    pub(super) fn check_clobbers(&mut self, missing: u16) {
        if missing == 0
            || missing.count_ones() as usize != self.excluded.len()
            || !matches!(
                self.partial_reason,
                Some("forwarded uncertainty" | "incomplete callee reads")
            )
            || !self.possible.is_empty()
            || !self.stack_arguments.is_empty()
            || self.arguments.as_ref().is_none_or(|args| {
                args.is_empty()
                    || args.iter().any(|arg| {
                        arg.sources.is_empty()
                            || arg.sources.iter().any(|s| {
                                !matches!(
                                    s,
                                    Source::Entry | Source::CallResult(_) | Source::Write(_)
                                )
                            })
                    })
            })
        {
            return;
        }
        self.partial = false;
        self.partial_reason = None;
        self.site_evidence = Some("extra registers clobbered on every incoming path");
    }

    /// Darwin ARM64 passes unnamed operands on the stack. Only commands
    /// with no optional argument can close without identifying a store.
    pub(super) fn check_darwin_variadic(&mut self, graph: &Graph) {
        let Some(proto) = &self.prototype else { return };
        let Some(flag) = self.arguments.as_ref().and_then(|a| a.get(1)) else {
            return;
        };
        if proto.symbol == "_open"
            && matches!(self.stack_arguments.as_slice(),[a] if a.offset==0 && a.predecessor.is_none() && a.inferred_type=="i32")
        {
            self.site_evidence = Some("open with supplied mode");
            self.partial = false;
            self.partial_reason = None;
            return;
        }
        let Some(value) = flag.value else { return };
        let [Source::Write(pc)] = flag.sources.as_slice() else {
            return;
        };
        // A file-backed pointer or mutable load is not a constant command.
        let Some(b) = graph
            .blocks
            .partition_point(|b| b.address <= *pc)
            .checked_sub(1)
            .map(|k| &graph.blocks[k])
        else {
            return;
        };
        if !self.stack_arguments.is_empty()
            || !b.instructions.iter().any(|i| {
                i.address == *pc
                    && matches!(i.effects.as_slice(), [Effect::Set(r,_,Expr::Imm(_))] if r=="x1")
            })
        {
            return;
        }
        match proto.symbol.as_str() {
            "_open" if value & 0x200 == 0 => self.site_evidence = Some("open without O_CREAT"),
            "_fcntl" if matches!(value, 1 | 3 | 5) => self.site_evidence = Some("fcntl getter"),
            _ => return,
        }
        self.partial = false;
        self.partial_reason = None;
    }

    pub fn literal_for<'a>(
        &'a self,
        arg: &'a Argument,
        path: Option<u64>,
    ) -> Option<&'a uda_core::StringLiteral> {
        arg.literal
            .as_ref()
            .or_else(|| self.branch_literals.get(&path?)?.get(arg.register))
    }

    pub(crate) fn branch_args(&self, abi: Abi, path: u64) -> String {
        self.format_branch(abi, path, self.stack_values(Some(path)))
    }
    pub(crate) fn format_branch(
        &self,
        abi: Abi,
        path: u64,
        stack: impl Iterator<Item = String>,
    ) -> String {
        positioned(
            abi,
            self.arguments.as_ref().unwrap().iter().map(|arg| {
                (arg.register, {
                    if let Some(literal) = self.literal_for(arg, Some(path)) {
                        literal.quoted()
                    } else {
                        let n = arg.value.expect("path split requires constant arguments");
                        if n > 4096 {
                            format!("{n:#x}")
                        } else {
                            n.to_string()
                        }
                    }
                })
            }),
            false,
        )
        .chain(stack)
        .chain(self.partial.then(|| "...".into()))
        .collect::<Vec<_>>()
        .join(", ")
    }
}
impl CallInputs {
    pub(crate) fn candidate_note(&self) -> Option<String> {
        if self.candidates.is_empty() {
            return self
                .site_evidence
                .filter(|_| self.target.is_none())
                .map(|reason| format!("/* {reason} */"));
        }
        let targets = self
            .candidates
            .iter()
            .map(|t| format!("{t:#x}"))
            .collect::<Vec<_>>()
            .join(", ");
        let suffix = if self.partial {
            ""
        } else if self.virtual_result.is_some() {
            ", inferred arguments and return type"
        } else {
            ", inferred arguments"
        };
        Some(format!("/* possible targets: {targets}{suffix} */"))
    }
}

// Two invocations on the very same receiver/table pair. Require identical
// scalar setup and an independent invocation where every extra register
// was clobbered. This bounds forwarded registers only, never stack inputs.
pub(super) fn repeated_methods(g: &Graph, results: &results::Results) -> BTreeSet<u64> {
    let mut search = Search::new(g, Abi::Arm64, results);
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for (idx, b) in g.blocks.iter().enumerate() {
        for (pos, i) in b.instructions.iter().enumerate().skip(3) {
            if !matches!(i.flow, Flow::Call(None)) || i.tlv {
                continue;
            }
            let Some(Expr::Reg(target, 64)) = &i.indirect else {
                continue;
            };
            let [load, scalar, receiver] = &b.instructions[pos - 3..pos] else {
                continue;
            };
            let [Effect::Set(dst, 64, Expr::Unary(op, p))] = load.effects.as_slice() else {
                continue;
            };
            let [Effect::Set(x, 64, Expr::Reg(data, 64))] = receiver.effects.as_slice() else {
                continue;
            };
            let [Effect::Set(y, 32, v)] = scalar.effects.as_slice() else {
                continue;
            };
            if dst != target
                || op != "load64"
                || x != "x0"
                || y != "x1"
                || !Abi::Arm64.preserved(data)
                || !matches!(
                    target.as_str(),
                    "x8" | "x9" | "x10" | "x11" | "x12" | "x13" | "x14" | "x15" | "x16" | "x17"
                )
                || !matches!(v,Expr::Binary("&",a,b) if matches!(&**a,Expr::Reg(r,32) if Abi::Arm64.preserved(r)) && matches!(&**b,Expr::Imm(_)))
            {
                continue;
            }
            let [Source::Write(def)] = search.reaching(data, idx, pos - 3)[..] else {
                continue;
            };
            let Some(pair) = g
                .blocks
                .iter()
                .flat_map(|b| &b.instructions)
                .find(|i| i.address == def)
            else {
                continue;
            };
            let [
                Effect::Set(first, 64, Expr::Unary(a, left)),
                Effect::Set(table, 64, Expr::Unary(b, right)),
            ] = pair.effects.as_slice()
            else {
                continue;
            };
            let Expr::Reg(base, 64) = &**left else {
                continue;
            };
            let Some(slot) = frame::offset(p, table) else {
                continue;
            };
            if data != first
                || first == table
                || !Abi::Arm64.preserved(table)
                || a != "load64"
                || b != "load64"
                || frame::offset(right, base) != Some(8)
                || slot < 0
                || slot % 8 != 0
                || search.reaching(table, idx, pos - 3) != [Source::Write(def)]
            {
                continue;
            }
            let mut killed = true;
            let clean = Abi::Arm64.args()[2..].iter().all(|reg| {
                let sources = search.reaching(reg, idx, pos);
                killed &= sources.iter().all(|s| matches!(s, Source::Clobbered(_)));
                !sources.is_empty()
                    && sources
                        .iter()
                        .all(|s| matches!(s, Source::Entry | Source::Clobbered(_)))
            });
            groups
                .entry((def, slot))
                .or_default()
                .push((i.address, v, clean, killed));
        }
    }
    let mut out = BTreeSet::new();
    for sites in groups.values() {
        if sites.len() > 1
            && sites.iter().any(|s| s.3)
            && sites.iter().all(|s| s.2 && s.1 == sites[0].1)
        {
            out.extend(sites.iter().map(|s| s.0));
        }
    }
    out
}

// A pointer followed by two status bytes, initialized immediately
// after a call, can be passed by address in X0. Match the actual fields
// read and written by the child. Never elide any of these stores.
fn flag_record(g: &Graph, before: &[Inst], child: &Graph) -> Option<()> {
    let prev = before
        .iter()
        .rposition(|i| matches!(i.flow, Flow::Call(_)) && !i.tlv)?;
    let [ptr, status, zero, setup @ ..] = before.get(prev + 1..)? else {
        return None;
    };
    if setup.len() > 12
        || ![ptr, status, zero]
            .iter()
            .all(|i| matches!(i.flow, Flow::Next))
    {
        return None;
    }
    let [Effect::Store(64, p, Expr::Reg(src, 64))] = ptr.effects.as_slice() else {
        return None;
    };
    let base = frame::offset(p, "sp")?;
    let layout = ssa::local_region::entry_layout(g)?;
    if !layout.released
        || base < 0
        || base % 8 != 0
        || base.checked_add(10)? > layout.local_bytes
        || !Abi::Arm64.preserved(src)
        || src == "sp"
        || src == "x29"
        || !matches!(status.effects.as_slice(),[Effect::Store(8,p,Expr::Reg(r,_))] if r=="x0" && frame::offset(p,"sp")==Some(base+8))
        || !matches!(zero.effects.as_slice(),[Effect::Store(8,p,Expr::Imm(0))] if frame::offset(p,"sp")==Some(base+9))
    {
        return None;
    }
    let mut supplied = 0;
    for i in setup {
        let [Effect::Set(r, _, v)] = i.effects.as_slice() else {
            return None;
        };
        if !matches!(i.flow, Flow::Next)
            || !render::pure(v)
            || render::arg(Abi::Arm64, r) == 0
            || (r == "x0" && frame::offset(v, "sp") != Some(base))
        {
            return None;
        }
        supplied |= render::arg(Abi::Arm64, r);
    }
    if supplied != 31 || child.count() > 256 || !ssa::local_region::entry_layout(child)?.released {
        return None;
    }
    let (_, end) = ssa::local_region::allocation(child)?;
    let entry = &child.blocks.first()?.instructions;
    let [save, read, ..] = entry.get(entry.iter().position(|i| i.address == end)? + 1..)? else {
        return None;
    };
    let [Effect::Set(alias, 64, Expr::Reg(src, 64))] = save.effects.as_slice() else {
        return None;
    };
    if src != "x0"
        || !matches!(read.effects.as_slice(),[Effect::Set(_,_,Expr::Unary(op,p))] if op=="load8" && frame::offset(p,"x0")==Some(8))
    {
        return None;
    }
    // Follow the early status branch directly to the two updates.
    // A later reuse of the same register does not identify this record.
    let Flow::If(_, dest) = entry.last()?.flow else {
        return None;
    };
    if entry
        .iter()
        .skip_while(|i| i.address != read.address)
        .any(|i| {
            matches!(i.flow, Flow::Call(_))
                || i.effects.iter().any(|e| {
                    matches!(e, Effect::Opaque | Effect::Ordered(..))
                        || matches!(e,Effect::Set(d,..) if d==alias)
                })
        })
    {
        return None;
    }
    let exit = child.blocks.iter().find(|b| b.address == dest)?;
    for (n, i) in exit.instructions.get(..2)?.iter().enumerate() {
        if !matches!(i.effects.as_slice(),[Effect::Store(8,p,_)] if frame::offset(p,alias)==Some(8+n as i64))
        {
            return None;
        }
    }
    Some(())
}

// The same method appears as an ordinary call between two scalar
// callbacks and as a tail jump after restoring the frame. Require the
// same two saved inputs, dispatch displacement and receiver layout.
pub(super) fn paired_tail(
    g: &Graph,
    results: &results::Results,
    masks: &mut BTreeMap<u64, u16>,
) -> Option<()> {
    let mut search = Search::new(g, Abi::Arm64, results);
    let mut jumps = g.blocks.iter().filter(|b| {
        b.instructions
            .last()
            .is_some_and(|i| matches!(i.flow, Flow::Indirect))
    });
    let b = jumps.next()?;
    if jumps.next().is_some() {
        return None;
    }
    let (jump, body) = b.instructions.split_last()?;
    let [pair, load, receiver, first, second, rest @ ..] = body else {
        return None;
    };
    let [
        Effect::Set(d, 64, Expr::Unary(a, p)),
        Effect::Set(t, 64, Expr::Unary(c, q)),
    ] = pair.effects.as_slice()
    else {
        return None;
    };
    let copy = |i: &Inst, x: &str| match i.effects.as_slice() {
        [Effect::Set(dst, 64, Expr::Reg(r, 64))] if dst == x => Some(r.clone()),
        _ => None,
    };
    let (u, v) = (copy(first, "x1")?, copy(second, "x2")?);
    let slot = |i: &Inst, target: &str, table: &str| match i.effects.as_slice() {
        [Effect::Set(dst, 64, Expr::Unary(op, p))] if dst == target && op == "load64" => {
            frame::offset(p, table)
        }
        _ => None,
    };
    let k = slot(load, "x3", t)?;
    if a != "load64"
        || c != "load64"
        || frame::offset(p, "x0") != Some(0)
        || frame::offset(q, "x0") != Some(8)
        || d == t
        || copy(receiver, "x0")? != *d
        || k < 0
        || k % 8 != 0
        || !Abi::Arm64.preserved(&u)
        || !Abi::Arm64.preserved(&v)
        || u == v
        || !matches!(&jump.indirect,Some(Expr::Reg(r,64)) if r=="x3")
        || rest.is_empty()
        || rest.iter().any(|i| {
            !matches!(i.flow, Flow::Next)
            || i.effects.iter().any(
                |e| !matches!(e,Effect::Set(r,_,_) if Abi::Arm64.preserved(r)||r=="x30"||r=="sp"),
            )
        })
    {
        return None;
    }
    for (idx, b) in g.blocks.iter().enumerate() {
        let [load, recv, x, y, call, ..] = b.instructions.as_slice() else {
            continue;
        };
        let Some(Expr::Reg(target, 64)) = &call.indirect else {
            continue;
        };
        if !matches!(call.flow, Flow::Call(None))
            || copy(x, "x1").as_ref() != Some(&u)
            || copy(y, "x2").as_ref() != Some(&v)
        {
            continue;
        }
        let data = copy(recv, "x0")?;
        let [Source::Write(pc)] = search.reaching(&data, idx, 0)[..] else {
            continue;
        };
        let def = g
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .find(|i| i.address == pc)?;
        let [
            Effect::Set(r, 64, Expr::Unary(op, p)),
            Effect::Set(table, 64, Expr::Unary(op2, q)),
        ] = def.effects.as_slice()
        else {
            continue;
        };
        if *r == data
            && op == "load64"
            && op2 == "load64"
            && frame::offset(p, "x0") == Some(0)
            && frame::offset(q, "x0") == Some(8)
            && slot(load, target, table) == Some(k)
            && search.reaching(table, idx, 0) == [Source::Write(pc)]
            && masks.keys().any(|&a| pc < a && a < call.address)
            && masks.keys().any(|&a| a > call.address)
        {
            masks.insert(call.address, 7);
            masks.insert(jump.address, 7);
            return Some(());
        }
    }
    None
}
