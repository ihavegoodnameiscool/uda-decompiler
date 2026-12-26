//! Sparse memory versions for ordinary scalar accesses. Each tracked byte
//! interval gets its own def/use chain. A may-write cuts that chain, including
//! when a second pointer might refer to the same bytes. Keep every store.
//! Ordered instructions are full barriers. The decoded graph stays lossless.
use super::*;
mod effects;
pub(crate) use effects::Writes;

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct MemoryStats {
    pub forwarded_loads: usize,
    pub reused_loads: usize,
    pub joined_loads: usize,
}
impl MemoryStats {
    pub(super) fn empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Cell {
    base: Id,
    offset: i64,
    bits: u8,
}
impl Cell {
    fn new<'a>(s: &'a Ssa, mut addr: &'a Term, bits: u8) -> Option<Self> {
        if !matches!(bits, 8 | 16 | 32 | 64) {
            return None;
        }
        let mut offset = 0i64;
        // Never use a loop-varying pointer (including a phi) as a stable base.
        for _ in 0..16 {
            match addr {
                Term::Value(id, 64) => match &s.values[*id].op {
                    Op::Input | Op::LocalArray { .. } => {
                        return Some(Self {
                            base: *id,
                            offset,
                            bits,
                        });
                    }
                    Op::Assign(t) if s.values[*id].bits == 64 => addr = t,
                    _ => return None,
                },
                Term::Binary(op @ ("+" | "-"), a, b) => {
                    let Term::Const(n) = **b else { return None };
                    offset = if *op == "+" {
                        offset.checked_add(n)?
                    } else {
                        offset.checked_sub(n)?
                    };
                    addr = a;
                }
                _ => return None,
            }
        }
        None
    }
    fn disjoint(self, other: Self) -> bool {
        if self.base != other.base {
            return false;
        }
        let (a, b) = if self.offset <= other.offset {
            (self, other)
        } else {
            (other, self)
        };
        a.offset
            .checked_add(i64::from(a.bits / 8))
            .is_some_and(|end| end <= b.offset)
    }
}

#[derive(Clone, Copy)]
enum AccessKind {
    Read(Cell),
    Write(Cell),
    Call,
    Clobber,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Version {
    Entry(usize),
    Definition(Id),
    Argument(Id),
    Unknown,
}

impl Ssa {
    // The printer may delay an ordinary read across independent memory
    // operations within one block. Use the same stable base and byte
    // intervals as memory SSA. A different pointer is not a no-alias proof.
    pub(super) fn can_delay_read(&self, read: Id, between: &[Id]) -> bool {
        let Op::Assign(Term::Unary(load, addr)) = &self.values[read].op else {
            return false;
        };
        let Some(bits) = load.strip_prefix("load").and_then(|w| w.parse().ok()) else {
            return false;
        };
        // Within one straight-line block an exact SSA value has one
        // identity, even for a phi or a pointer returned by a call.
        // This local proof must not enter the cross-block memory analysis.
        let local = |t: &Term, bits: u8| {
            if !matches!(bits, 8 | 16 | 32 | 64 | 128) {
                return None;
            }
            let (base, offset) = match t {
                Term::Value(id, 64) => (*id, 0),
                Term::Binary("+", a, b)
                    if let (Term::Value(id, 64), Term::Const(n)) = (&**a, &**b) =>
                {
                    (*id, *n)
                }
                _ => return None,
            };
            Some(Cell { base, offset, bits })
        };
        let cell = Cell::new(self, addr, bits);
        between.iter().all(|&x| {
            let v = &self.values[x];
            match &v.op {
                Op::Assign(t) if !t.loads() => true,
                // Plain reads commute. Ordered and exclusive reads use
                // their own operation and are always barriers.
                Op::Assign(Term::Unary(op, _)) if op.starts_with("load") => true,
                Op::Store { address, .. } => {
                    cell.zip(Cell::new(self, address, v.bits))
                        .is_some_and(|(a, b)| a.disjoint(b))
                        || local(addr, bits)
                            .zip(local(address, v.bits))
                            .is_some_and(|(a, b)| a.disjoint(b))
                }
                _ => false,
            }
        })
    }

    fn access(&self, id: Id, prototypes: &Prototypes) -> Option<AccessKind> {
        let v = &self.values[id];
        Some(match &v.op {
            Op::Assign(Term::Unary(op, addr)) if op.starts_with("load") => {
                AccessKind::Read(Cell::new(self, addr, v.bits)?)
            }
            Op::Store { address, .. } => {
                Cell::new(self, address, v.bits).map_or(AccessKind::Clobber, AccessKind::Write)
            }
            Op::Call {
                target: Some(t),
                partial: false,
                output: None,
                inferred: false,
                indirect: None,
                ..
            } if prototypes.get(t).is_some_and(|p| p.read_only) => return None,
            Op::Call { .. } | Op::Ordered(_) | Op::Outgoing { .. } => AccessKind::Clobber,
            _ => return None,
        })
    }

    pub(super) fn promote_memory(
        &mut self,
        g: &Graph,
        prototypes: &Prototypes,
        signatures: &BTreeMap<u64, u16>,
    ) {
        let mut writes = BTreeMap::new();
        let mut reads = BTreeSet::new();
        let mut repeated = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut events = vec![Vec::new(); self.blocks.len()];
        for (i, b) in self.blocks.iter().enumerate() {
            for &id in &b.steps {
                if let Some(mut a) = self.access(id, prototypes) {
                    if matches!(a, AccessKind::Clobber)
                        && let Some(regions) =
                            self.actual_writes(&self.values[id].op, prototypes, signatures)
                    {
                        for r in &regions {
                            if r.source.is_some() && !seen.insert(r.cell) {
                                repeated.insert(r.cell);
                            }
                        }
                        writes.insert(id, regions);
                        a = AccessKind::Call;
                    }
                    if let AccessKind::Read(c) | AccessKind::Write(c) = a {
                        if !seen.insert(c) {
                            repeated.insert(c);
                        }
                        if matches!(a, AccessKind::Read(_)) {
                            reads.insert(c);
                        }
                    }
                    events[i].push((id, a));
                }
            }
        }
        if reads.is_disjoint(&repeated) {
            return;
        }
        let mut preds = vec![Vec::new(); self.blocks.len()];
        let mut succs = vec![Vec::new(); self.blocks.len()];
        let mut cost = self.blocks.len() + events.iter().map(Vec::len).sum::<usize>();
        for (n, b) in g.blocks.iter().enumerate() {
            for addr in &b.successors {
                let Ok(to) = self.blocks.binary_search_by_key(addr, |b| b.address) else {
                    return;
                };
                if preds[to].last() != Some(&n) {
                    preds[to].push(n);
                    succs[n].push(to);
                    cost += 1;
                }
            }
        }
        let mut materialized = BTreeMap::new();
        let mut changed = false;
        for &cell in reads
            .intersection(&repeated)
            .take((131072 / cost.max(1)).min(128))
        {
            let mut end = Vec::new();
            let mut uses = Vec::new();
            for (i, block) in events.iter().enumerate() {
                let mut current = Version::Entry(i);
                for &(id, event) in block {
                    match event {
                        AccessKind::Read(c) if c == cell => {
                            if current != Version::Unknown {
                                uses.push((id, current));
                            }
                            current = Version::Definition(id);
                        }
                        AccessKind::Write(c) if c == cell => current = Version::Definition(id),
                        AccessKind::Write(c) if !cell.disjoint(c) => current = Version::Unknown,
                        AccessKind::Call => {
                            let regions = &writes[&id];
                            if let [r] = regions.as_slice()
                                && r.cell == cell
                                && let Some(src) = r.source
                            {
                                current = Version::Argument(src);
                            } else if regions.iter().any(|r| !cell.disjoint(r.cell)) {
                                current = Version::Unknown;
                            }
                        }
                        AccessKind::Clobber => current = Version::Unknown,
                        _ => {}
                    }
                }
                end.push(current);
            }
            // A missing value on ANY path prevents forwarding at a merge.
            // Invalidate transparent successors to a fixed point, including
            // back edges. A later read or store starts a new version.
            let mut missing = vec![false; end.len()];
            let mut work = VecDeque::new();
            for (i, p) in preds.iter().enumerate() {
                if i == 0 || p.is_empty() || p.iter().any(|&j| end[j] == Version::Unknown) {
                    missing[i] = true;
                    work.push_back(i);
                }
            }
            while let Some(i) = work.pop_front() {
                if end[i] != Version::Entry(i) {
                    continue;
                }
                for &j in &succs[i] {
                    if !std::mem::replace(&mut missing[j], true) {
                        work.push_back(j);
                    }
                }
            }
            let mut phis = BTreeMap::new();
            let mut needed = Vec::new();
            for &(id, v) in &uses {
                if let Version::Entry(i) = v
                    && missing[i]
                {
                    continue;
                }
                let src = self.version_id(v, cell.bits, &mut materialized, &mut phis, &mut needed);
                match v {
                    Version::Argument(_) => self.memory.forwarded_loads += 1,
                    Version::Entry(_) => self.memory.joined_loads += 1,
                    Version::Definition(d) if matches!(self.values[d].op, Op::Store { .. }) => {
                        self.memory.forwarded_loads += 1
                    }
                    _ => self.memory.reused_loads += 1,
                }
                self.values[id].op = Op::Assign(Term::Value(src, cell.bits));
                changed = true;
            }
            // Only emit phis reachable from a replaced load. Allocate their
            // IDs before following edges so loop-carried values can refer back.
            while let Some(i) = needed.pop() {
                let mut edges = Vec::new();
                for &p in &preds[i] {
                    let value = self.version_id(
                        end[p],
                        cell.bits,
                        &mut materialized,
                        &mut phis,
                        &mut needed,
                    );
                    edges.push(Incoming {
                        predecessor: Some(self.blocks[p].address),
                        value,
                    });
                }
                self.values[phis[&i]].op = Op::Phi(edges);
            }
        }
        if !changed {
            return;
        }
        if !materialized.is_empty() {
            for b in &mut self.blocks {
                for id in std::mem::take(&mut b.steps) {
                    if let Some(&new) = materialized.get(&id) {
                        b.steps.push(new);
                    }
                    b.steps.push(id);
                }
            }
        }
        self.optimize();
    }

    fn version_id(
        &mut self,
        version: Version,
        bits: u8,
        stores: &mut BTreeMap<Id, Id>,
        phis: &mut BTreeMap<usize, Id>,
        needed: &mut Vec<usize>,
    ) -> Id {
        match version {
            Version::Argument(id) => id,
            Version::Unknown => unreachable!("missing predecessor excluded"),
            Version::Entry(i) => *phis.entry(i).or_insert_with(|| {
                let id = self.values.len();
                self.values.push(Value {
                    clobbered: false,
                    location: "memory".into(),
                    address: self.blocks[i].address,
                    bits,
                    ty: Type::Unknown,
                    op: Op::Phi(Vec::new()),
                });
                self.blocks[i].phis.push(id);
                needed.push(i);
                id
            }),
            Version::Definition(id) => {
                if let Some(&x) = stores.get(&id) {
                    return x;
                }
                let new = self.values.len();
                let v = &mut self.values[id];
                let Op::Store { value, .. } = &mut v.op else {
                    return id;
                };
                // Truncate exactly once, at the original store. In particular,
                // reloading a byte stored from a wide register zero extends it.
                let expr = std::mem::replace(value, Term::Value(new, bits));
                let address = v.address;
                self.values.push(Value {
                    clobbered: false,
                    location: "stored".into(),
                    address,
                    bits,
                    ty: Type::Unknown,
                    op: Op::Assign(expr),
                });
                stores.insert(id, new);
                new
            }
        }
    }
}
