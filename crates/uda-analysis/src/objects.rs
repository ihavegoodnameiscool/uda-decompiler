//! Recover receiver identities separately from numerical addresses. A virtual
//! table describes the first word of an object, never the object address.
//! The same transfer functions collect byte accesses and forwarding edges.
use super::*;
mod inheritance;
pub use inheritance::{BaseClass, Class, ClassTable, Subobject};
use ssa::{Op, Ssa, Type};
use std::sync::{Arc, Mutex};

/// Large images use overlapping neighbourhoods. Bound retained memory and
/// share the analysis across the many graph queries in one trace.
#[derive(Default)]
pub(super) struct Cache {
    // Performance hint only. Concurrent requests may replace the hint,
    // but a layout reader always requires a full index independently.
    preferred: std::sync::atomic::AtomicU64,
    hierarchy: std::sync::OnceLock<BTreeMap<u64, Class>>,
    primary: std::sync::OnceLock<Arc<index::Primary>>,
    pages: Mutex<VecDeque<(u64, Arc<Index>)>>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Context {
    pub addresses: pointers::Facts,
    pub receivers: BTreeMap<String, u64>,
    // Only concrete leaves may cross a call boundary, keyed by their full path.
    fields: BTreeMap<(u8, Path, i64), u64>,
}
impl Context {
    pub fn clear(&mut self) {
        self.addresses.clear();
        self.receivers.clear();
        self.fields.clear();
    }
    pub fn is_empty(&self) -> bool {
        self.addresses.is_empty() && self.receivers.is_empty() && self.fields.is_empty()
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Field {
    pub offset: u64,
    pub bits: u8,
    pub read: bool,
    pub written: bool,
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub fields: Vec<Field>,
    pub table: Option<u64>,
    pub receiver: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bases: Vec<BaseClass>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stride: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Base {
    Arg(u8),
    Nested(u8, Path),
    Stack,
    Heap(u64),
    Result(u64, u64), // target, call site
    Address,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Value(Base, i64);
impl Value {
    fn address(self) -> Option<u64> {
        (self.0 == Base::Address).then_some(self.1 as u64)
    }
    fn key(self, entry: u64) -> Option<Key> {
        match self.0 {
            Base::Arg(n) => Some((entry, n)),
            Base::Result(t, _) => Some((t, RESULT)),
            _ => None,
        }
    }
}
type Key = (u64, u8);
const RESULT: u8 = 8;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Summary {
    // Only definite effects present on every returning path.
    installs: Option<u64>,
    returns: Option<Origin>,
    preserves_tables: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Function(u64),
    Alias(u8),
    Fresh(Option<u64>),
}

#[derive(Default, Clone, PartialEq, Eq)]
struct Layout {
    widths: BTreeMap<u64, BTreeSet<u8>>,
    fields: BTreeMap<u64, Field>,
    conflict: bool,
}
impl Layout {
    fn observe(&mut self, offset: u64, bits: u8, read: bool, written: bool) {
        if offset <= 4096
            && matches!(bits, 8 | 16 | 32 | 64)
            && (self.widths.len() < 64 || self.widths.contains_key(&offset))
        {
            self.widths.entry(offset).or_default().insert(bits);
        }
        if self.conflict || offset > 4096 || !matches!(bits, 8 | 16 | 32 | 64) {
            return;
        }
        let end = offset + u64::from(bits / 8);
        if let Some((_, f)) = self.fields.range(..end).next_back()
            && f.offset + u64::from(f.bits / 8) > offset
        {
            if f.offset != offset || f.bits != bits {
                self.conflict = true;
            } else {
                let f = self.fields.get_mut(&offset).unwrap();
                f.read |= read;
                f.written |= written;
            }
            return;
        }
        if self.fields.len() >= 64 {
            self.conflict = true;
            return;
        }
        self.fields.insert(
            offset,
            Field {
                offset,
                bits,
                read,
                written,
            },
        );
    }
    fn merge(&mut self, other: &Self) {
        for (&off, widths) in &other.widths {
            if self.widths.len() < 64 || self.widths.contains_key(&off) {
                self.widths.entry(off).or_default().extend(widths);
            }
        }
        self.conflict |= other.conflict;
        for f in other.fields.values() {
            self.observe(f.offset, f.bits, f.read, f.written);
        }
    }
    fn record(&self, table: Option<u64>, name: Option<&str>, receiver: bool) -> Option<Record> {
        self.record_view(table, name, receiver, false)
    }

    fn record_view(
        &self,
        table: Option<u64>,
        name: Option<&str>,
        receiver: bool,
        indexed: bool,
    ) -> Option<Record> {
        if self.conflict || (indexed && self.fields.len() < 2) {
            return None;
        }
        let fields: Vec<_> = self.fields.values().cloned().collect();
        // Uniform accesses could just be constant array subscripts.
        if !indexed && table.is_none() && !fields.windows(2).any(|p| p[0].bits != p[1].bits) {
            return None;
        }
        let name = name.map(str::to_owned).unwrap_or_else(|| {
            if let Some(t) = table {
                return format!("object_{t:x}");
            }
            // Anonymous structural identity is independent of traversal order.
            let mut h = 2166136261u32;
            for f in &fields {
                h = (h ^ ((f.offset as u32) << 8 | u32::from(f.bits))).wrapping_mul(16777619);
            }
            format!("record_{h:08x}")
        });
        Some(Record {
            name,
            fields,
            table,
            receiver,
            bases: vec![],
            stride: None,
        })
    }
}
#[derive(Default)]
pub(super) struct Observations {
    pub calls: BTreeMap<u64, Context>,
    pub targets: BTreeMap<u64, u64>,
    exits: Vec<Summary>,
    result_sources: BTreeSet<Option<Key>>,
    layouts: BTreeMap<Key, Layout>,
    forwards: BTreeSet<(Key, Key)>,
    children: BTreeMap<(Key, Path), Layout>,
    child_calls: BTreeSet<((Key, Path), Key)>,
    tables: BTreeSet<u64>,
}

#[derive(Default)]
struct Index {
    dispatch_only: bool,
    summaries: BTreeMap<u64, Summary>,
    specialized: BTreeMap<(u64, u64), Summary>,
    hints: BTreeMap<Key, Hint>,
    layouts: BTreeMap<Key, Layout>,
    children: BTreeMap<(Key, Path), Layout>,
    primary: Arc<index::Primary>,
    methods: BTreeMap<u64, Option<u64>>,
    receivers: BTreeSet<u64>,
    classes: BTreeMap<u64, (String, Layout)>,
}

mod flow;
use flow::walk;

mod arrays;
mod index;
pub(crate) use arrays::indexed;
mod nested;
use index::Hint;
use nested::Path;

impl Session<'_, '_> {
    pub(super) fn prefer_layouts(&self, entry: u64) {
        self.models
            .preferred
            .store(entry & !0x7ff, std::sync::atomic::Ordering::Relaxed);
    }

    fn object_index(&self, a: u64, need_layouts: bool) -> Arc<Index> {
        let page = (self.names.len() > 4096).then_some(a & !0x7ff);
        let key = page.unwrap_or(0);
        let mut pages = self.models.pages.lock().unwrap();
        if let Some(pos) = pages.iter().position(|(p, _)| *p == key) {
            let entry = pages.remove(pos).unwrap();
            let idx = entry.1.clone();
            pages.push_front(entry);
            if !idx.dispatch_only || !need_layouts {
                return idx;
            }
        }
        drop(pages);
        // On large images most neighbourhoods reached through a callback
        // only supply call summaries. Request field layouts on first SSA use.
        let preferred = self
            .models
            .preferred
            .load(std::sync::atomic::Ordering::Relaxed);
        let idx = Arc::new(Index::build(
            self,
            page,
            page.is_some() && !need_layouts && key != preferred,
        ));
        let mut pages = self.models.pages.lock().unwrap();
        if let Some(pos) = pages.iter().position(|(p, _)| *p == key) {
            if !pages[pos].1.dispatch_only || idx.dispatch_only {
                return pages[pos].1.clone();
            }
            pages.remove(pos);
        }
        pages.push_front((key, idx.clone()));
        pages.truncate(32);
        idx
    }
    pub(super) fn object_flow(&self, g: &Graph, ctx: &Context) -> Observations {
        if self.abi != Abi::Arm64 || g.count() > 2048 {
            return Observations::default();
        }
        if ctx.is_empty()
            && g.calls.len() < 2
            && !g.blocks.iter().flat_map(|b| &b.instructions).any(|i| {
                matches!(i.flow, Flow::Indirect)
                    || i.effects
                        .iter()
                        .any(|e| matches!(e, Effect::Store(64, _, _)))
            })
        {
            return Observations::default();
        }
        // A single call without backedges cannot depend on its own
        // result. Its target and arguments are read before the transfer.
        if g.blocks
            .iter()
            .all(|b| b.successors.iter().all(|&t| t > b.address))
            && g.blocks
                .iter()
                .flat_map(|b| &b.instructions)
                .filter(|i| matches!(i.flow, Flow::Call(_) | Flow::Tail(_) | Flow::Indirect))
                .nth(1)
                .is_none()
        {
            return walk(self, g, &Index::default(), ctx);
        }
        let idx = self.object_index(g.function.address, false);
        walk(self, g, &idx, ctx)
    }
    pub(super) fn apply_records(
        &self,
        ssa: &mut Ssa,
        g: &Graph,
        ctx: Option<&Context>,
        calls: &[CallInputs],
    ) {
        if self.abi != Abi::Arm64 {
            return;
        }
        let a = g.function.address;
        let idx = self.object_index(a, true);
        idx.refine((a, RESULT), &mut ssa.result);
        for (id, v) in ssa.values.iter_mut().enumerate() {
            match v.op {
                Op::Input => {
                    if let Some(n) = self.abi.args().iter().position(|&r| r == v.location) {
                        idx.refine((a, n as u8), &mut v.ty);
                    }
                }
                Op::Call {
                    target: Some(t), ..
                } => idx.refine((t, RESULT), &mut v.ty),
                _ => {}
            }
            if !matches!(v.ty, Type::Unknown | Type::Bits(64) | Type::Pointer { .. })
                || v.bits != 64
            {
                continue;
            }
            let record = match v.op {
                Op::Input => self
                    .abi
                    .args()
                    .iter()
                    .position(|&r| r == v.location)
                    .and_then(|n| idx.record((a, n as u8), ctx)),
                Op::Call {
                    target: Some(t), ..
                } => idx.record((t, RESULT), None),
                _ => None,
            };
            if let Some(r) = record {
                v.ty = Type::Pointer { access_bits: None };
                ssa.records.insert(id, r);
            }
        }
        idx.apply_children(ssa, a);
        idx.parameter_views(ssa, a);

        arrays::recover(ssa);
        // Propagate views only through exact-width copies and unanimous phis.
        // An identity call can preserve a site-specific type without assigning
        // it to every caller of the identity function.
        for _ in 0..16 {
            let mut changed = false;
            for (id, v) in ssa.values.iter().enumerate() {
                if ssa.records.contains_key(&id)
                    || v.bits != 64
                    || !matches!(v.ty, Type::Unknown | Type::Bits(64) | Type::Pointer { .. })
                {
                    continue;
                }
                let src = match &v.op {
                    Op::Assign(ssa::Term::Value(x, 64)) => ssa.records.get(x),
                    Op::Phi(parts) => {
                        let mut sources = parts.iter().filter(|p| {
                            !matches!(ssa.values[p.value].op, Op::Assign(ssa::Term::Const(0)))
                        });
                        sources
                            .next()
                            .and_then(|p| ssa.records.get(&p.value))
                            .filter(|r| sources.all(|p| ssa.records.get(&p.value) == Some(*r)))
                    }
                    Op::Assign(ssa::Term::Select(_, left, right)) => {
                        use ssa::Term::{Const, Value};
                        match (left.as_ref(), right.as_ref()) {
                            (Value(x, 64), Const(0)) | (Const(0), Value(x, 64)) => {
                                ssa.records.get(x)
                            }
                            (Value(x, 64), Value(y, 64)) => ssa
                                .records
                                .get(x)
                                .filter(|r| ssa.records.get(y) == Some(*r)),
                            _ => None,
                        }
                    }
                    Op::Call {
                        target: Some(t),
                        arguments,
                        partial: false,
                        ..
                    } => match idx.summaries.get(t).and_then(|s| s.returns) {
                        Some(Origin::Alias(n)) => {
                            // Argument vectors are sparse. Match the physical
                            // register at this site, never a positional guess.
                            let reg = self.abi.args().get(n as usize);
                            arguments::at(calls, v.address)
                                .filter(|site| !site.partial && site.machine_inputs.is_empty())
                                .and_then(|site| site.arguments.as_ref())
                                .filter(|args| args.len() == arguments.len())
                                .and_then(|args| {
                                    args.iter().position(|arg| Some(&arg.register) == reg)
                                })
                                .and_then(|pos| ssa.records.get(&arguments[pos]))
                        }
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(r) = src.cloned() {
                    ssa.records.insert(id, r);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        idx.inherited_fields(ssa, self.classes());
        if matches!(
            ssa.result,
            Type::Bits(64) | Type::Unknown | Type::Pointer { .. }
        ) && let Some(record) = idx.record((a, RESULT), None).or_else(|| {
            g.warnings
                .is_empty()
                .then(|| returned_record(ssa))
                .flatten()
        }) {
            ssa.result = Type::Pointer { access_bits: None };
            ssa.result_record = Some(record);
        }
    }
}

// Result views must agree at every normal exit. A literal null is
// compatible with a pointer but supplies no layout on its own.
fn returned_record(s: &Ssa) -> Option<Record> {
    if !s.convention.scalar() {
        return None;
    }
    let mut found = None;
    for block in &s.blocks {
        match block.exit {
            ssa::Exit::Return(id) => {
                if matches!(s.values[id].op, Op::Assign(ssa::Term::Const(0))) {
                    continue;
                }
                let record = s.records.get(&id)?;
                if s.values[id].bits != 64 || found.is_some_and(|old| old != record) {
                    return None;
                }
                found = Some(record);
            }
            ssa::Exit::Jump(_)
            | ssa::Exit::Branch(..)
            | ssa::Exit::Switch(..)
            | ssa::Exit::NoReturn
            | ssa::Exit::Trap(_) => {}
            _ => return None,
        }
    }
    found.cloned()
}
