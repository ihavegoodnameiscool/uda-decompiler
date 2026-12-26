//! Pruned register SSA. A read with no local definition creates an incomplete
//! phi. Once block exits are known, fill incoming values on demand, including
//! back edges. A synthetic predecessor (None) supplies function entry values.
use super::*;
mod guarded_args;
mod guards;
mod paths;
pub(crate) mod induction;
mod lifetime;
pub(crate) mod local_region;
mod memory;
pub use memory::MemoryStats;
mod nzcv;
mod optimize;
pub(crate) use optimize::recursive_passthrough;
mod print;
mod simplify;
mod stack;
mod types;
pub use types::Type;

pub type Id = usize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum Term {
    Value(Id, u8),
    Const(i64),
    Unary(String, Box<Term>),
    Binary(&'static str, Box<Term>, Box<Term>),
    Compare(&'static str, u8, Box<Term>, Box<Term>),
    Select(Box<Term>, Box<Term>, Box<Term>),
}

#[derive(Debug, Clone, Serialize)]
pub struct Incoming {
    pub predecessor: Option<u64>,
    pub value: Id,
}

#[derive(Debug, Clone, Serialize)]
pub enum Op {
    Input,
    LocalArray {
        offset: i64,
        bytes: i64,
    },
    Unknown,
    /// The register after a void or indirect result call has no promised scalar
    /// value. Preserve the uncertainty if it reaches a mixed return merge.
    UnspecifiedResult,
    UnspecifiedEntry,
    /// Sole consumer skips this argument under a proven constant guard.
    UnusedArgument,
    /// This phi operand is never consumed on its incoming path.
    Inactive,
    Phi(Vec<Incoming>),
    Assign(Term),
    Ordered(Ordered<Term>),
    /// Projection from a single call. Never re-evaluate the callee.
    Projection {
        call: Id,
    },
    Second {
        call: Id,
    },
    Call {
        #[serde(skip_serializing_if = "Option::is_none")]
        output: Option<Id>,
        target: Option<u64>,
        /// Unresolved function pointer, evaluated before the call clobbers registers.
        indirect: Option<Id>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        tlv: bool,
        arguments: Vec<Id>,
        partial: bool,
        possible: Vec<Id>,
        inferred: bool,
        tail: bool,
    },
    /// An outgoing argument captured at its original store, before any
    /// later changes to the source register. Offset is relative to call SP.
    Outgoing {
        offset: u64,
        value: Term,
    },
    Store {
        address: Term,
        value: Term,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct Value {
    /// An unavailable register value at a call boundary. Its address
    /// identifies the clobber even if the call is the first instruction.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub clobbered: bool,
    pub location: String,
    pub address: u64,
    pub bits: u8,
    pub ty: Type,
    pub op: Op,
}

#[derive(Debug, Clone, Serialize)]
pub enum Exit {
    /// Unresolved jump with simultaneous last writes, not inferred call arguments.
    Indirect {
        pc: u64,
        target: Id,
        register: String,
        writes: Vec<(String, Id)>,
    },
    Trap(String),
    NoReturn,
    Void,
    Switch(Term, Vec<u64>),
    Return(Id),
    Pair(Id, Id),
    /// A pair with zero tag. The secondary word is unobserved.
    NoPayload,
    Machine(Vec<(String, Id)>),
    Jump(u64),
    Branch(Term, u64, u64),
}
#[derive(Debug, Clone, Serialize)]
pub struct SsaBlock {
    pub address: u64,
    pub phis: Vec<Id>,
    pub steps: Vec<Id>,
    pub exit: Exit,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InheritedField {
    pub class: String,
    pub descriptor: u64,
    pub base_offset: u64,
    pub field_offset: u64,
    pub bits: u8,
}
#[derive(Debug, Default, Clone, Serialize, PartialEq, Eq)]
pub struct ParameterView {
    /// Matching inherited fields by absolute displacement, with relative base offset.
    pub inherited: BTreeMap<u64, InheritedField>,
    /// Observed access widths from outermost pointer to scalar storage.
    pub dereferences: Vec<u8>,
    /// Widths seen at exactly the same offset. A possible union or partial access.
    pub overlays: BTreeMap<u64, Vec<u8>>,
    /// Constant byte offsets in homogeneous storage, not an inferred length.
    pub elements: Vec<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Ssa {
    /// Additional bounded layout evidence for parameters. Does not change ABI widths.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub views: BTreeMap<Id, ParameterView>,
    #[serde(skip_serializing_if = "MemoryStats::empty")]
    pub memory: MemoryStats,
    /// Inferred storage views, keyed by value ID. Never change byte accesses.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub records: BTreeMap<Id, Record>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_record: Option<Record>,
    #[serde(skip_serializing_if = "ReturnConvention::scalar")]
    pub convention: ReturnConvention,
    pub values: Vec<Value>,
    pub blocks: Vec<SsaBlock>,
    pub inputs: Vec<Id>,
    pub result: Type,
    pub eliminated: usize,
}

#[derive(Default)]
struct Env {
    first: BTreeMap<String, Id>,
    last: BTreeMap<String, Id>,
    predecessors: Vec<usize>,
    killed: Option<(u64, bool)>,
}

struct Builder<'a> {
    graph: &'a Graph,
    calls: &'a [CallInputs],
    results: &'a results::Results,
    signatures: &'a BTreeMap<u64, u16>,
    abi: Abi,
    env: Vec<Env>,
    queue: VecDeque<(usize, Id)>,
    pending: BTreeMap<String, Id>,
    ssa: Ssa,
    block: usize,
    pc: u64,
    conditions: BTreeSet<&'static str>,
    loads: Vec<(Expr, Id)>,
    context_buffer: bool,
}

impl Builder<'_> {
    fn push(&mut self, location: &str, bits: u8, op: Op) -> Id {
        let id = self.ssa.values.len();
        self.ssa.values.push(Value {
            clobbered: false,
            location: location.into(),
            address: self.pc,
            bits,
            ty: Type::Unknown,
            op,
        });
        id
    }

    fn read(&mut self, block: usize, r: &str) -> Id {
        if let Some(&id) = self.env[block].last.get(r) {
            return id;
        }
        if let Some((pc, tlv_only)) = self.env[block].killed
            && !(tlv_only && self.abi.tlv_saved(r))
            && !self.abi.preserved(r)
            && !stack::promoted_name(r)
        {
            let id = self.push(r, 64, Op::Unknown);
            self.ssa.values[id].address = pc;
            self.ssa.values[id].clobbered = true;
            self.env[block].last.insert(r.into(), id);
            return id;
        }
        if let Some(&id) = self.env[block].first.get(r) {
            return id;
        }
        let id = self.push(
            r,
            if r.starts_with('v') || r.starts_with("slot_") {
                128
            } else {
                64
            },
            Op::Phi(vec![]),
        );
        self.ssa.values[id].address = self.graph.blocks[block].address;
        self.env[block].first.insert(r.into(), id);
        self.ssa.blocks[block].phis.push(id);
        self.queue.push_back((block, id));
        id
    }

    fn complete(&mut self) -> Option<()> {
        let mut budget = 65536usize;
        while let Some((b, id)) = self.queue.pop_front() {
            let name = self.ssa.values[id].location.clone();
            let mut edges = vec![];
            if b == 0 {
                let value = if let Some(&v) = self.pending.get(&name) {
                    v
                } else {
                    self.pc = self.graph.function.address;
                    let kind = if self.abi.args().contains(&name.as_str())
                        || (name == "x8" && self.ssa.convention.buffer())
                        || name.starts_with("stack_")
                        || matches!(name.as_str(), "rsp" | "sp")
                    {
                        Op::Input
                    } else {
                        Op::Unknown
                    };
                    let bits = if name.starts_with('v') { 128 } else { 64 };
                    let v = self.push(&name, bits, kind);
                    self.pending.insert(name.clone(), v);
                    v
                };
                edges.push(Incoming {
                    predecessor: None,
                    value,
                });
            }
            budget = budget.checked_sub(self.env[b].predecessors.len() + 1)?;
            for p in self.env[b].predecessors.clone() {
                edges.push(Incoming {
                    predecessor: Some(self.graph.blocks[p].address),
                    value: self.read(p, &name),
                });
            }
            if edges.is_empty() {
                return None;
            }
            self.ssa.values[id].op = Op::Phi(edges);
        }
        for r in self.abi.args() {
            if let Some(&id) = self.pending.get(*r) {
                self.ssa.inputs.push(id);
            }
        }
        if self.ssa.convention.buffer()
            && let Some(&id) = self.pending.get("x8")
        {
            self.ssa.inputs.push(id);
        }
        for (name, &id) in &self.pending {
            if name.starts_with("stack_") {
                self.ssa.inputs.push(id);
            }
        }
        Some(())
    }

    fn define(&mut self, reg: &str, width: u8, op: Op) -> Id {
        let id = self.push(reg, width, op);
        if !reg.is_empty() {
            self.env[self.block].last.insert(reg.into(), id);
        }
        self.ssa.blocks[self.block].steps.push(id);
        id
    }

    fn term(&mut self, e: &Expr) -> Term {
        match e {
            Expr::Reg(r, w) => {
                let id = self.read(self.block, r);
                // A following read of the low byte needs no definition for
                // the untouched upper bits of the register.
                if *w == 8
                    && let Op::Assign(Term::Binary("|", high, low)) = &self.ssa.values[id].op
                    && matches!(&**high,Term::Binary("&",_,mask) if **mask==Term::Const(-256))
                    && let Term::Value(x, 8) = **low
                {
                    return Term::Value(x, 8);
                }
                Term::Value(id, *w)
            }
            Expr::Imm(n) => Term::Const(*n),
            Expr::Unary(op, a) if op.starts_with("load") => {
                // A read/modify/write can use one memory operand in the flag
                // and destination expressions. Read it once at the original PC.
                let bits = op[4..].parse().unwrap_or(64);
                if let Some((_, id)) = self.loads.iter().find(|(src, _)| src == e) {
                    return Term::Value(*id, bits);
                }
                let address = self.term(a);
                let id = self.define(
                    "",
                    bits,
                    Op::Assign(Term::Unary(op.clone(), Box::new(address))),
                );
                self.loads.push((e.clone(), id));
                Term::Value(id, bits)
            }
            Expr::Unary(op, a) => Term::Unary(op.clone(), Box::new(self.term(a))),
            Expr::Binary(op, a, b) => {
                Term::Binary(op, Box::new(self.term(a)), Box::new(self.term(b)))
            }
            Expr::Condition(op) => Term::Value(self.read(self.block, &format!("flag_{op}")), 1),
            Expr::Select(c, a, b) => Term::Select(
                Box::new(self.term(c)),
                Box::new(self.term(a)),
                Box::new(self.term(b)),
            ),
        }
    }

    fn flags(&mut self, cmp: Option<(Term, Term, u8)>, zero: bool) {
        for op in self.conditions.clone() {
            let def = match &cmp {
                Some((a, Term::Const(0), w)) if matches!(op, "mi" | "pl") && *w > 1 => {
                    Op::Assign(Term::Compare(
                        if op == "mi" { "<" } else { ">=" },
                        *w,
                        Box::new(a.clone()),
                        Box::new(Term::Const(0)),
                    ))
                }
                Some((a, b, w))
                    if matches!(op, "==" | "!=")
                        || (!zero
                            && matches!(
                                op,
                                "<" | ">" | "<=" | ">=" | "u<" | "u>" | "u<=" | "u>="
                            )) =>
                {
                    Op::Assign(Term::Compare(
                        op,
                        *w,
                        Box::new(a.clone()),
                        Box::new(b.clone()),
                    ))
                }
                _ => Op::Unknown,
            };
            self.define(&format!("flag_{op}"), 1, def);
        }
    }

    fn finish_return(&mut self) {
        let exit = match self.ssa.convention {
            ReturnConvention::Indirect => Exit::Void,
            ReturnConvention::Pair { .. } => Exit::Pair(
                self.read(self.block, self.abi.result()),
                self.read(self.block, self.abi.second_result().expect("pair ABI")),
            ),
            _ => Exit::Return(self.read(self.block, self.abi.result())),
        };
        self.ssa.blocks[self.block].exit = exit;
    }

    fn instruction(&mut self, i: &Inst) -> Option<()> {
        self.pc = i.address;
        self.loads.clear();
        for effect in &i.effects {
            match effect {
                Effect::Set(r, w, v)
                    if *w <= 64
                        || (*w == 128 && (r.starts_with('v') || r.starts_with("slot_"))) =>
                {
                    let mut expr = self.term(v);
                    if let Term::Binary("|", high, low) = &mut expr
                        && matches!(&**high,Term::Binary("&",_,mask) if **mask==Term::Const(-256))
                        && let Term::Unary(op, value) = &**low
                        && op == "u8"
                    {
                        let byte = self.define("low_byte", 8, Op::Assign(*value.clone()));
                        **low = Term::Value(byte, 8);
                    }
                    self.define(r, *w, Op::Assign(expr));
                }
                Effect::Store(w, a, v) if *w <= 128 => {
                    let address = self.term(a);
                    let value = self.term(v);
                    self.define("", *w, Op::Store { address, value });
                }
                Effect::Ordered(dst, op) => {
                    let operands = op.map(|v| self.term(v));
                    self.define(dst.as_deref().unwrap_or(""), op.bits, Op::Ordered(operands));
                }
                Effect::Compare(a, b, w) => {
                    let cmp = (self.term(a), self.term(b), *w);
                    if self.abi == Abi::Arm64 {
                        self.arm_compare(cmp.0, cmp.1, *w);
                    } else {
                        self.flags(Some(cmp), false);
                    }
                }
                Effect::ZeroTest(v, w) if i.arm_flags.is_some() => {
                    self.arm_flags(i.arm_flags.as_deref().unwrap(), v, *w)
                }
                Effect::ZeroTest(v, w) => {
                    let cmp = (self.term(v), Term::Const(0), *w);
                    self.flags(Some(cmp), true);
                }
                Effect::WriteNzcv(src) => self.write_nzcv(src),
                Effect::UnknownFlags => self.flags(None, false),
                _ => return None,
            }
        }
        match &i.flow {
            Flow::Call(_) | Flow::Tail(_) | Flow::Indirect => {
                let (target, indirect) = match &i.flow {
                    Flow::Call(Some(t)) | Flow::Tail(t) => (Some(*t), None),
                    Flow::Call(None) | Flow::Indirect
                        if self.abi == Abi::Arm64
                            && (matches!(i.flow, Flow::Call(None))
                                || self.graph.indirect_tail(i)) =>
                    {
                        let Expr::Reg(reg, 64) = i.indirect.as_ref()? else {
                            return None;
                        };
                        (None, Some(self.read(self.block, reg)))
                    }
                    _ => return None,
                };
                let site = arguments::at(self.calls, i.address);
                let partial = site.is_some_and(|s| s.partial);
                let mut possible = Vec::new();
                if let Some(site) = site {
                    for a in &site.possible {
                        if a.sources.contains(&Source::Truncated) {
                            return None;
                        }
                        possible.push(self.read(self.block, a.register));
                    }
                }
                let mut arguments = vec![];
                if partial
                    || site.is_some_and(|s| !s.machine_outputs.is_empty())
                    || target.is_none() && !i.tlv
                    || site.is_some_and(|s| {
                        matches!(
                            s.site_evidence,
                            Some(
                                crate::callers::DISPATCH
                                    | crate::callers::SLICE
                                    | crate::render::TABLE_PAIR
                                    | crate::imports::SCAN_DESTINATIONS
                            )
                        )
                    })
                {
                    // One wrapper may have different callback reads at
                    // each invocation. Use the exact site order.
                    for arg in site?.arguments.iter().flatten() {
                        arguments.push(self.read(self.block, arg.register));
                    }
                } else {
                    let mask = target
                        .and_then(|t| self.signatures.get(&t).copied())
                        .or(i.tlv.then_some(1))?;
                    for (index, r) in self.abi.args().iter().enumerate() {
                        if mask & (1 << index) != 0 {
                            arguments.push(self.read(self.block, r));
                        }
                    }
                }
                if let Some(site) = site {
                    for r in &site.machine_inputs {
                        arguments.push(self.read(
                            self.block,
                            if r == "sp" && self.context_buffer {
                                "slot_buffer"
                            } else {
                                r
                            },
                        ));
                    }
                }
                let conv = site
                    .map(|s| s.convention)
                    .or_else(|| target.and_then(|t| self.results.get(&t)).copied())
                    .unwrap_or_default();
                let output = conv.buffer().then(|| self.read(self.block, "x8"));
                if let Some(site) = site
                    && !site.machine_outputs.is_empty()
                {
                    // The complete straight-line leaf is known. A projection
                    // overwrites each register it defines, including saved ones.
                    self.define("x30", 64, Op::Unknown);
                    if site.machine_outputs.iter().any(|r| r.starts_with("flag_")) {
                        self.flags(None, false);
                    }
                } else {
                    let env = &mut self.env[self.block];
                    // A TLV call never resurrects values clobbered by an
                    // earlier ordinary call in the same block.
                    if !i.tlv || env.killed.is_none() {
                        env.killed = Some((i.address, i.tlv));
                    }
                    env.last.retain(|r, _| {
                        self.abi.preserved(r)
                            || i.tlv && self.abi.tlv_saved(r)
                            || stack::promoted_name(r)
                    });
                }
                let tail = matches!(i.flow, Flow::Tail(_) | Flow::Indirect);
                let fields = site.map_or(&[][..], |s| s.machine_outputs.as_slice());
                let result = self.define(
                    if fields.is_empty() {
                        self.abi.result()
                    } else {
                        ""
                    },
                    64,
                    Op::Call {
                        output,
                        target,
                        indirect,
                        tlv: i.tlv,
                        arguments,
                        partial,
                        possible,
                        inferred: target.is_some() && i.indirect.is_some(),
                        tail,
                    },
                );
                for r in fields {
                    self.define(
                        r,
                        if r.starts_with("flag_") { 1 } else { 64 },
                        Op::Projection { call: result },
                    );
                }
                if !i.no_return
                    && (conv == ReturnConvention::Indirect
                        || self.abi == Abi::Arm64
                            && site
                                .and_then(|s| s.prototype.as_ref())
                                .is_some_and(|p| p.result == Type::Void))
                {
                    self.define("x0", 64, Op::UnspecifiedResult);
                }
                if let ReturnConvention::Pair { second_bits } = conv {
                    self.define(
                        self.abi.second_result()?,
                        second_bits,
                        Op::Second { call: result },
                    );
                }
                if i.no_return {
                    self.ssa.blocks[self.block].exit = Exit::NoReturn;
                } else if tail {
                    self.finish_return();
                }
            }
            Flow::Return => {
                self.finish_return();
            }
            Flow::If(c, t) => {
                let condition = self.term(c);
                self.ssa.blocks[self.block].exit = Exit::Branch(condition, *t, i.next);
            }
            Flow::Switch(table) => {
                let term = self.term(&table.index);
                self.ssa.blocks[self.block].exit = Exit::Switch(term, table.targets.clone());
            }
            Flow::Stop if self.abi == Abi::Arm64 && i.text.starts_with("brk ") => {
                self.ssa.blocks[self.block].exit = Exit::Trap(i.text.clone());
            }
            Flow::Jump(t) => self.ssa.blocks[self.block].exit = Exit::Jump(*t),
            Flow::Next => {}
            _ => return None,
        }
        Some(())
    }
}

fn conditions(e: &Expr, set: &mut BTreeSet<&'static str>) {
    match e {
        Expr::Condition(c) => {
            set.insert(*c);
        }
        Expr::Unary(_, v) => conditions(v, set),
        Expr::Binary(_, a, b) => {
            conditions(a, set);
            conditions(b, set);
        }
        Expr::Select(c, a, b) => {
            conditions(c, set);
            conditions(a, set);
            conditions(b, set);
        }
        _ => {}
    }
}

pub(crate) struct Prototype {
    pub params: Vec<Type>,
    pub result: Type,
    pub register_only: bool,
    /// No incoming stack access. This says nothing about writes through
    /// pointers and must never be used to forward general memory loads.
    pub private_stack_safe: bool,
    /// Proven from a fully lifted body, never inferred from a prototype hint.
    pub read_only: bool,
    pub writes: Option<memory::Writes>,
    pub output_bytes: Option<i64>,
    /// Upper bound only. Does not establish initialization of any byte.
    pub output_limit: Option<i64>,
    pub output_lengths: BTreeMap<i64, BTreeSet<u8>>,
}
pub(crate) type Prototypes = BTreeMap<u64, Prototype>;
impl Ssa {
    pub(crate) fn open_transfer(&self) -> bool {
        self.blocks
            .iter()
            .any(|b| matches!(b.exit, Exit::Indirect { .. }))
    }
    pub(crate) fn unresolved_conditions(&self) -> usize {
        self.values
            .iter()
            .filter(|v| matches!(v.op, Op::Unknown) && v.location.starts_with("flag_"))
            .count()
    }
    pub(crate) fn unresolved_preserved(&self, abi: Abi) -> usize {
        if self.explicit_frame() {
            return 0;
        }
        self.values
            .iter()
            .filter(|v| {
                matches!(v.op, Op::Unknown)
                    && !v.clobbered
                    && (abi.preserved(&v.location) || v.location == "x30")
            })
            .count()
    }
    pub(crate) fn live_clobbers(&self) -> usize {
        self.values
            .iter()
            .filter(|v| {
                v.clobbered && !v.location.starts_with("flag_") && matches!(v.op, Op::Unknown)
            })
            .count()
    }
    pub(crate) fn explicit_frame(&self) -> bool {
        self.values
            .iter()
            .any(|v| matches!(v.op, Op::Input) && v.location == "sp")
    }
    pub(crate) fn read_only(&self, protos: &Prototypes) -> bool {
        self.values.iter().all(|v| match &v.op {
            Op::Input => {
                !matches!(v.location.as_str(), "sp" | "rsp") && !v.location.starts_with("stack_")
            }
            Op::Assign(_) | Op::Phi(_) | Op::Second { .. } => true,
            Op::Call {
                target: Some(t),
                partial: false,
                indirect: None,
                inferred: false,
                output: None,
                ..
            } => protos.get(t).is_some_and(|p| p.read_only),
            _ => false,
        })
    }
    pub(crate) fn private_stack_safe(&self, protos: &Prototypes) -> bool {
        self.values.iter().all(|v| match &v.op {
            Op::Input => {
                !matches!(v.location.as_str(), "sp" | "rsp" | "x8")
                    && !v.location.starts_with("stack_")
            }
            Op::Assign(_) | Op::Phi(_) | Op::Second { .. } | Op::Store { .. } => true,
            Op::Call {
                target: Some(t),
                partial: false,
                indirect: None,
                inferred: false,
                output: None,
                ..
            } => protos.get(t).is_some_and(|p| p.private_stack_safe),
            _ => false,
        })
    }
    pub(crate) fn register_only(&self, protos: &Prototypes) -> bool {
        self.values.iter().all(|v| match &v.op {
            Op::Input => {
                !matches!(v.location.as_str(), "sp" | "rsp") && !v.location.starts_with("stack_")
            }
            Op::Call {
                target: Some(t),
                partial: false,
                output: None,
                indirect: None,
                ..
            } => protos.get(t).is_some_and(|p| p.register_only),
            Op::Phi(_) | Op::Second { .. } => true,
            Op::Assign(t) => !t.loads(),
            _ => false,
        })
    }
}
pub(crate) fn exceeds_limits(g: &Graph) -> bool {
    g.blocks.len() > 512 || g.count() > 2048
}

pub(crate) fn build(
    graph: &Graph,
    abi: Abi,
    signatures: &BTreeMap<u64, u16>,
    prototypes: &Prototypes,
    calls: &[CallInputs],
    frame_mask: Option<&BTreeSet<u64>>,
    results: &results::Results,
) -> Option<Ssa> {
    build_outputs(
        graph,
        abi,
        signatures,
        prototypes,
        calls,
        frame_mask,
        results,
        &[],
        &BTreeSet::new(),
        false,
    )
}

// An unresolved branch is an open exit, not a tail call. Retain the
// reaching scalar writes, including those from earlier blocks. Never
// feed an open graph into signature inference.
fn open_exits(graph: &Graph, abi: Abi) -> Option<BTreeMap<u64, (String, BTreeSet<String>)>> {
    let mut exits = BTreeMap::new();
    for block in &graph.blocks {
        let last = block.instructions.last()?;
        if !matches!(last.flow, Flow::Indirect) || graph.indirect_tail(last) {
            continue;
        }
        let Expr::Reg(r, 64) = last.indirect.as_ref()? else {
            return None;
        };
        if !last.effects.is_empty() || !last.text.starts_with("br ") {
            return None;
        }
        exits.insert(last.address, (r.clone(), BTreeSet::new()));
    }
    if exits.is_empty() {
        return None;
    }
    let mut incoming = vec![BTreeSet::<String>::new(); graph.blocks.len()];
    let mut work = (0..graph.blocks.len()).collect::<BTreeSet<_>>();
    let mut fuel = 65536usize;
    while let Some(i) = work.pop_first() {
        let block = &graph.blocks[i];
        let mut state = incoming[i].clone();
        for ins in &block.instructions {
            fuel = fuel.checked_sub(1)?;
            for effect in &ins.effects {
                match effect {
                    Effect::Set(r, _, _) | Effect::Ordered(Some(r), _) => {
                        if r == "sp" || r.starts_with(['x', 'v']) {
                            state.insert(r.clone());
                        }
                    }
                    Effect::Opaque => return None,
                    Effect::Store(..) if graph.blocks.len() == 1 => return None,
                    _ => {}
                }
            }
            if matches!(ins.flow, Flow::Call(_)) {
                state.retain(|r| r == "sp" || abi.preserved(r));
                state.insert("x0".into());
            }
        }
        if let Some((target, writes)) = exits.get_mut(&block.instructions.last()?.address) {
            state.remove(target);
            writes.clone_from(&state);
        }
        for addr in &block.successors {
            let j = graph
                .blocks
                .binary_search_by_key(addr, |b| b.address)
                .ok()?;
            let old = incoming[j].len();
            incoming[j].extend(state.iter().cloned());
            if incoming[j].len() != old {
                work.insert(j);
            }
        }
    }
    Some(exits)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_outputs(
    graph: &Graph,
    abi: Abi,
    signatures: &BTreeMap<u64, u16>,
    prototypes: &Prototypes,
    calls: &[CallInputs],
    frame_mask: Option<&BTreeSet<u64>>,
    results: &results::Results,
    outputs: &[String],
    private_copies: &BTreeSet<u64>,
    display: bool,
) -> Option<Ssa> {
    // The scalar SSA model does not track live upper lanes. Use the
    // register renderer until partial vector writes are representable.
    if crate::fp::active(graph) {
        return None;
    }
    // The interactive pass handles one requested graph. Leave the
    // smaller limit in place for transitive inference and summaries.
    if exceeds_limits(graph)
        && !(display && abi == Abi::Arm64 && graph.blocks.len() <= 512 && graph.count() <= 3072)
    {
        return None;
    }
    let jump = (display && abi == Abi::Arm64 && outputs.is_empty() && private_copies.is_empty())
        .then(|| open_exits(graph, abi))
        .flatten();
    if graph.warnings.iter().any(|w| {
        !(jump.is_some() && w.starts_with("unresolved indirect branch at ")
            || w.starts_with("incomplete callee arguments")
            || abi == Abi::Arm64
                && (w.starts_with("unresolved indirect call at ")
                    || w.starts_with("control stops at ")))
    }) {
        return None;
    }
    let mut b = Builder {
        graph,
        results,
        calls,
        abi,
        signatures,
        conditions: BTreeSet::new(),
        loads: vec![],
        context_buffer: false,
        pc: 0,
        block: 0,
        env: (0..graph.blocks.len()).map(|_| Env::default()).collect(),
        queue: VecDeque::new(),
        pending: BTreeMap::new(),
        ssa: Ssa {
            memory: Default::default(),
            records: Default::default(),
            views: Default::default(),
            result_record: None,
            convention: results
                .get(&graph.function.address)
                .copied()
                .unwrap_or_default(),
            values: vec![],
            blocks: vec![],
            inputs: vec![],
            result: Type::Unknown,
            eliminated: 0,
        },
    };
    for (idx, block) in graph.blocks.iter().enumerate() {
        for to in &block.successors {
            let n = graph.blocks.binary_search_by_key(to, |b| b.address).ok()?;
            if b.env[n].predecessors.last() != Some(&idx) {
                b.env[n].predecessors.push(idx);
            }
        }
        let last = block.instructions.last()?;
        b.ssa.blocks.push(SsaBlock {
            address: block.address,
            phis: vec![],
            steps: vec![],
            exit: Exit::Jump(last.next),
        });
        if let Flow::If(c, _) = &last.flow {
            conditions(c, &mut b.conditions);
        }
        for i in &block.instructions {
            for e in &i.effects {
                if let Effect::Set(_, _, v) | Effect::ZeroTest(v, _) = e {
                    conditions(v, &mut b.conditions);
                }
            }
        }
    }
    for r in outputs {
        if let Some(cc) = r.strip_prefix("flag_") {
            let op = [
                "==", "!=", "u>=", "u<", "u>", "u<=", "<", ">=", "<=", ">", "mi", "pl", "vs", "vc",
            ]
            .into_iter()
            .find(|k| *k == cc)?;
            b.conditions.insert(op);
        }
    }
    let implicit = jump.is_some() || calls.iter().any(|c| !c.machine_outputs.is_empty());
    let hidden = if implicit {
        BTreeSet::new()
    } else {
        frame_mask
            .cloned()
            .unwrap_or_else(|| frame::hidden(graph, abi))
    };
    let outgoing = calls
        .iter()
        .flat_map(|s| &s.stack_arguments)
        .map(|a| a.store)
        .collect::<BTreeSet<_>>();
    let promoted = if !implicit
        && hidden.is_empty()
        && !calls.iter().any(|c| c.partial || c.site_evidence.is_some())
    {
        stack::promote(
            graph,
            abi,
            prototypes,
            abi == Abi::Arm64
                && graph.warnings.is_empty()
                && signatures.get(&graph.function.address) == Some(&0xff),
        )
        .or_else(|| stack::spilled_address(graph, abi))
    } else {
        None
    };
    // A call-site bound does not justify scalarising slots. The region
    // pass keeps their memory effects and only strips ABI scaffolding.
    let promoted = promoted.or_else(|| {
        // Hiding only saves can leave the SP adjustment visible
        // for a store-only local. A complete region proof can still
        // retain that store in a properly sized local buffer.
        let visible_allocation = outgoing.is_empty()
            && graph.blocks.iter().any(|block| {
                block.instructions.iter().any(|i| {
                    !hidden.contains(&i.address)
                        && i.effects
                            .iter()
                            .any(|e| matches!(e,Effect::Set(r,64,_) if r=="sp"))
                })
            });
        if jump.is_none()
            && (hidden.is_empty() || visible_allocation)
            && !calls.iter().any(|c| c.partial)
        {
            local_region::recover(graph, abi, calls, prototypes)
        } else {
            None
        }
    });
    if let Some(array) = promoted.as_ref().and_then(|p| p.array) {
        b.context_buffer = true;
        b.pc = array.setup;
        b.define(
            "slot_buffer",
            64,
            Op::LocalArray {
                offset: array.start,
                bytes: array.end - array.start,
            },
        );
    }
    for (idx, block) in graph.blocks.iter().enumerate() {
        b.block = idx;
        for i in &block.instructions {
            if let Some((reg, modified)) = jump.as_ref().and_then(|j| j.get(&i.address))
                && matches!(i.flow, Flow::Indirect)
            {
                let target = b.read(idx, reg);
                let writes = modified
                    .iter()
                    .map(|r| (r.clone(), b.read(idx, r)))
                    .collect();
                b.ssa.blocks[idx].exit = Exit::Indirect {
                    register: reg.to_string(),
                    pc: i.address,
                    target,
                    writes,
                };
                continue;
            }
            if private_copies.contains(&i.address) {
                if outgoing.contains(&i.address) {
                    return None;
                }
                continue;
            }
            if outgoing.contains(&i.address) {
                if !hidden.contains(&i.address) {
                    return None;
                }
                b.pc = i.address;
                for e in &i.effects {
                    let Effect::Store(64, addr, value) = e else {
                        return None;
                    };
                    let offset = u64::try_from(frame::offset(addr, "sp")?).ok()?;
                    let value = b.term(value);
                    b.define("", 64, Op::Outgoing { offset, value });
                }
            } else if hidden.contains(&i.address) {
                if i.effects.iter().any(|e| {
                    matches!(
                        e,
                        Effect::Compare(..) | Effect::ZeroTest(..) | Effect::UnknownFlags
                    )
                }) {
                    b.pc = i.address;
                    b.flags(None, false);
                }
            } else {
                b.instruction(
                    promoted
                        .as_ref()
                        .and_then(|p| p.code.get(&i.address))
                        .unwrap_or(i),
                )?;
            }
        }
    }
    // A compiler-generated drop routine has no return value. Leaving
    // the volatile result register live here creates spurious merge inputs.
    if graph.function.is_drop_glue() {
        for block in &mut b.ssa.blocks {
            if matches!(block.exit, Exit::Return(_)) {
                block.exit = Exit::Void;
            }
        }
    }
    if !outputs.is_empty() {
        let fields = outputs.iter().map(|r| (r.clone(), b.read(0, r))).collect();
        b.ssa.blocks[0].exit = Exit::Machine(fields);
    }
    b.complete()?;
    b.ssa.optimize();
    // A bare return after a void or output-buffer call has no scalar result.
    // Keep an explicit unknown only if it flows elsewhere (e.g. a phi).
    let mut remove = false;
    for block in &mut b.ssa.blocks {
        if let Exit::Return(id) = block.exit
            && matches!(b.ssa.values[id].op, Op::UnspecifiedResult)
        {
            block.exit = Exit::Void;
            remove = true;
        }
    }
    if remove {
        b.ssa.optimize();
    }
    // A known void call feeding a return supplies no register value.
    for block in &mut b.ssa.blocks {
        if let Exit::Return(id) = block.exit
            && let Op::Call {
                target: Some(target),
                ..
            } = b.ssa.values[id].op
            && (results.get(&target) == Some(&ReturnConvention::Indirect)
                || prototypes
                    .get(&target)
                    .is_some_and(|p| p.result == Type::Void))
        {
            block.exit = Exit::Void;
        }
    }
    b.ssa.promote_memory(graph, prototypes, signatures);
    if b.ssa.prune_masked_edges() {
        b.ssa.optimize();
    }
    if b.ssa.thread_empty_paths() {
        b.ssa.optimize();
    }
    if b.ssa.combine_indices() {
        b.ssa.optimize();
    }
    b.ssa.simplify_paths(graph.function.address);
    b.ssa.mark_unspecified_payload(graph.function.address);
    b.ssa.infer(prototypes);
    Some(b.ssa)
}

impl Ssa {
    /// A secondary word may be unspecified on an error path. Only mark an
    /// entry value if it reaches that word through copies/phis alone and
    /// cannot affect a branch, address, argument, store or primary return.
    fn mark_unspecified_payload(&mut self, entry: u64) {
        if !matches!(self.convention, ReturnConvention::Pair { .. }) {
            return;
        }
        let mut work = vec![];
        let mut required = vec![false; self.values.len()];
        for v in &self.values {
            if !matches!(v.op, Op::Phi(_)) {
                v.op.visit(&mut |x, _| work.push(x));
            }
        }
        for b in &self.blocks {
            if let Exit::Pair(a, _) = b.exit {
                work.push(a)
            } else {
                b.exit.visit(&mut |x, _| work.push(x))
            }
        }
        while let Some(id) = work.pop() {
            if !std::mem::replace(&mut required[id], true) {
                self.values[id].op.visit(&mut |x, _| work.push(x));
            }
        }
        for (v, needed) in self.values.iter_mut().zip(required) {
            if !needed
                && !v.clobbered
                && matches!(v.op, Op::Unknown)
                && v.address == entry
                && v.location
                    .strip_prefix('x')
                    .and_then(|s| s.parse::<u8>().ok())
                    .is_some_and(|n| (8..=17).contains(&n))
            {
                v.op = Op::UnspecifiedEntry;
            }
        }
    }
    pub(crate) fn uncertain_results(&self) -> usize {
        self.values
            .iter()
            .filter(|v| matches!(v.op, Op::UnspecifiedResult | Op::UnspecifiedEntry))
            .count()
    }
}

impl Ssa {
    /// Match two full-width loads, retaining the SSA identity of both bases.
    pub(crate) fn slot_load(&self, id: Id) -> Option<(Id, Id, u64)> {
        let load = |i: Id| match &self.values[i].op {
            Op::Assign(Term::Unary(op, addr)) if op == "load64" => Some(&**addr),
            _ => None,
        };
        let (table, off) = match load(id)? {
            Term::Value(t, 64) => (*t, 0),
            Term::Binary("+", a, b) => {
                let (Term::Value(t, 64), Term::Const(k)) = (&**a, &**b) else {
                    return None;
                };
                (*t, u64::try_from(*k).ok()?)
            }
            _ => return None,
        };
        let Term::Value(base, 64) = load(table)? else {
            return None;
        };
        (off % 8 == 0).then_some((*base, table, off))
    }
}
