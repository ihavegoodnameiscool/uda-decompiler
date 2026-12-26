//! Types describe machine uses. Signedness requires evidence, never just
//! the lack of a signed instruction. A pointer records observed access size.
use super::*;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Type {
    Void,
    Pair(u8, u8),
    Never,
    Unknown,
    Bool,
    Bits(u8),
    Signed(u8),
    Unsigned(u8),
    Pointer { access_bits: Option<u8> },
}
impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pair(a, b) => write!(f, "(bits{a}, bits{b})"),
            Self::Void => write!(f, "void"),
            Self::Never => write!(f, "noreturn"),
            Self::Unknown => write!(f, "unknown"),
            Self::Bool => write!(f, "bool"),
            Self::Bits(w) => write!(f, "bits{w}"),
            Self::Signed(w) => write!(f, "i{w}"),
            Self::Unsigned(w) => write!(f, "u{w}"),
            Self::Pointer {
                access_bits: Some(w),
            } => write!(f, "ptr<bits{w}>"),
            Self::Pointer { access_bits: None } => write!(f, "ptr"),
        }
    }
}
impl Type {
    pub(crate) fn width(self) -> Option<u8> {
        match self {
            Self::Bits(w) | Self::Signed(w) | Self::Unsigned(w) => Some(w),
            Self::Bool => Some(1),
            Self::Pointer { .. } => Some(64),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq)]
struct Facts {
    width: u8,
    signed: u8,
    unsigned: u8,
    // Distinguish a generic pointer constraint from two incompatible
    // observed widths. Only the former can be refined by another use.
    generic_pointer: bool,
    pointer: u8,
    boolean: bool,
}
fn union(a: u8, b: u8) -> u8 {
    if a == 0 || a == b {
        b
    } else if b == 0 {
        a
    } else {
        u8::MAX
    }
}
impl Facts {
    fn include(&mut self, ty: Type) {
        if let Some(w) = ty.width() {
            self.width = self.width.max(w);
            match ty {
                Type::Signed(_) => self.signed = union(self.signed, w),
                Type::Unsigned(_) => self.unsigned = union(self.unsigned, w),
                Type::Pointer { access_bits } => {
                    self.generic_pointer = true;
                    if let Some(bits) = access_bits {
                        self.pointer = union(self.pointer, bits)
                    }
                }
                _ => {}
            }
        }
    }
    fn ty(self) -> Type {
        let w = self.width;
        if self.boolean {
            return Type::Bool;
        }
        if (self.generic_pointer || self.pointer != 0)
            && w == 64
            && self.signed == 0
            && self.unsigned == 0
        {
            return Type::Pointer {
                access_bits: (!matches!(self.pointer, 0 | u8::MAX)).then_some(self.pointer),
            };
        }
        if w == 0 {
            return Type::Unknown;
        }
        if self.signed == w && self.unsigned == 0 {
            Type::Signed(w)
        } else if self.unsigned == w && self.signed == 0 {
            Type::Unsigned(w)
        } else {
            Type::Bits(w)
        }
    }
}

// Accept an independently bounded offset, never an arbitrary second
// register. Only a mask or constant choice is evidence of a displacement.
fn bounded_offset(t: &Term, values: &[Value]) -> bool {
    let t = match t {
        Term::Value(x, 64) => {
            if let Op::Assign(t) = &values[*x].op {
                t
            } else {
                return false;
            }
        }
        _ => t,
    };
    match t {
        Term::Binary("&", _, k) => matches!(**k, Term::Const(1..=4095)),
        Term::Select(_, a, b) => {
            matches!((&**a, &**b), (Term::Const(0..=4096), Term::Const(0..=4096)))
        }
        _ => false,
    }
}

fn pointer(addr: &Term, w: u8, facts: &mut [Facts]) {
    if let Term::Binary("+", base, off) = addr
        && let Term::Value(id, 64) = **base
        && let Term::Binary("<<", _, shift) = &**off
        && matches!(**shift,Term::Const(n) if (0..=3).contains(&n) && (8<<n)==w)
    {
        facts[id].pointer = union(facts[id].pointer, w);
        return;
    }
    if let Term::Select(_, a, b) = addr {
        pointer(a, w, facts);
        pointer(b, w, facts);
        return;
    }
    let base = match addr {
        Term::Value(id, 64) => *id,
        Term::Binary("+" | "-", base, offset) if matches!(**offset, Term::Const(_)) => {
            pointer(base, w, facts);
            return;
        }
        _ => return,
    };
    facts[base].pointer = union(facts[base].pointer, w);
}
fn evidence(t: &Term, f: &mut [Facts]) {
    match t {
        Term::Compare(op, w, a, b) => {
            for x in [a, b] {
                if let Term::Value(id, _) = **x {
                    if op.starts_with('u') {
                        f[id].unsigned = union(f[id].unsigned, *w);
                    } else if !matches!(*op, "==" | "!=") {
                        f[id].signed = union(f[id].signed, *w);
                    }
                }
                evidence(x, f);
            }
        }
        Term::Unary(op, x) => {
            if let Some(w) = op.strip_prefix("load").and_then(|s| s.parse().ok()) {
                pointer(x, w, f);
            }
            if let Some(w) = op.strip_prefix('i').and_then(|s| s.parse::<u8>().ok())
                && let Term::Value(id, _) = **x
            {
                f[id].signed = union(f[id].signed, w);
            }
            evidence(x, f);
        }
        Term::Binary(op, a, b) => {
            if *op == "asr"
                && let Term::Value(id, w) = **a
                && matches!(**b, Term::Const(1..=63))
            {
                f[id].signed = union(f[id].signed, w);
            }
            if matches!(
                *op,
                "udiv32" | "udiv64" | "sdiv32" | "sdiv64" | "umulhi64" | "smulhi64"
            ) {
                for term in [a, b] {
                    if let Term::Value(id, w) = **term {
                        if op.starts_with('u') {
                            f[id].unsigned = union(f[id].unsigned, w);
                        } else {
                            f[id].signed = union(f[id].signed, w);
                        }
                    }
                }
            }
            evidence(a, f);
            evidence(b, f);
        }
        Term::Select(c, a, b) => {
            evidence(c, f);
            evidence(a, f);
            evidence(b, f);
        }
        _ => {}
    }
}
fn is_bool(t: &Term) -> bool {
    match t {
        Term::Compare(..) | Term::Binary("==" | "!=", ..) => true,
        Term::Select(_, a, b) => matches!(
            (&**a, &**b),
            (Term::Const(1), Term::Const(0)) | (Term::Const(0), Term::Const(1))
        ),
        _ => false,
    }
}
impl Ssa {
    pub(super) fn infer(&mut self, prototypes: &Prototypes) {
        let mut f = vec![Facts::default(); self.values.len()];
        for (id, v) in self.values.iter().enumerate() {
            let access = match &v.op {
                Op::Assign(Term::Unary(load, addr)) => load
                    .strip_prefix("load")
                    .and_then(|w| w.parse::<u8>().ok())
                    .map(|w| (addr.as_ref(), w)),
                Op::Store { address, .. } => Some((address, v.bits)),
                _ => None,
            };
            if let Some((addr, bits)) = access
                && let Some(offset) = induction::offset(self, addr, bits)
            {
                f[offset.base].pointer = union(f[offset.base].pointer, bits);
            }
            if let Some((Term::Binary("+", base, off), bits)) = access
                && let Term::Value(x, 64) = **base
                && matches!(self.values[x].op, Op::Input | Op::Call { .. })
                && bounded_offset(off, &self.values)
            {
                pointer(base, bits, &mut f);
            }
            match &v.op {
                Op::Call {
                    target: Some(target),
                    arguments,
                    output,
                    ..
                } => {
                    if let Some(&x) = output.as_ref() {
                        f[x].include(Type::Pointer { access_bits: None });
                    }
                    if let Some(proto) = prototypes.get(target) {
                        match proto.result {
                            Type::Pair(a, _) => f[id].include(Type::Bits(a)),
                            Type::Bool
                                if matches!(
                                    v.op,
                                    Op::Call {
                                        partial: false,
                                        inferred: false,
                                        ..
                                    }
                                ) =>
                            {
                                f[id].boolean = true
                            }
                            other => f[id].include(other),
                        }
                        for (&x, &param) in arguments.iter().zip(&proto.params) {
                            if matches!(self.values[x].op, Op::Input | Op::Call { .. })
                                || (param.width() == Some(self.values[x].bits)
                                    && matches!(
                                        self.values[x].op,
                                        Op::Assign(Term::Unary(ref op,_)) if op=="load64" && matches!(param,Type::Pointer{..})
                                    ))
                                || (param.width() == Some(self.values[x].bits)
                                    && matches!(
                                        self.values[x].op,
                                        Op::Assign(Term::Select(..) | Term::Binary("+" | "-", ..))
                                            | Op::Phi(_)
                                    ))
                            {
                                f[x].include(param);
                            }
                        }
                    }
                }
                Op::Call {
                    indirect: Some(x),
                    tlv,
                    ..
                } => {
                    f[*x].include(Type::Pointer { access_bits: None });
                    if *tlv {
                        f[id].include(Type::Pointer { access_bits: None });
                    }
                }
                Op::LocalArray { .. } => f[id].include(Type::Pointer { access_bits: None }),
                Op::Projection { .. }
                | Op::UnspecifiedResult
                | Op::UnspecifiedEntry
                | Op::Second { .. } => f[id].width = v.bits,
                Op::Input if v.location == "x8" && self.convention.buffer() => {
                    f[id].include(Type::Pointer { access_bits: None })
                }
                Op::Assign(t) => {
                    f[id].width = v.bits;
                    f[id].boolean = is_bool(t);
                    if let Term::Unary(op, _) = t
                        && op
                            .strip_prefix('i')
                            .and_then(|n| n.parse::<u8>().ok())
                            .is_some_and(|n| n <= v.bits)
                    {
                        f[id].signed = union(f[id].signed, v.bits);
                    }
                    if let Term::Unary(op, _) = t
                        && op
                            .strip_prefix("sign_extend_")
                            .and_then(|n| n.parse::<u8>().ok())
                            .is_some_and(|n| n > 0 && n < v.bits)
                    {
                        f[id].signed = union(f[id].signed, v.bits);
                    }
                    if let Term::Binary(op, _, _) = t {
                        match *op {
                            "sdiv32" | "sdiv64" | "smulhi64" => {
                                f[id].signed = union(f[id].signed, v.bits)
                            }
                            "udiv32" | "udiv64" | "umulhi64" => {
                                f[id].unsigned = union(f[id].unsigned, v.bits)
                            }
                            _ => {}
                        }
                    }
                    evidence(t, &mut f);
                }
                Op::Ordered(op) => {
                    if !matches!(op.kind, Access::Barrier | Access::Divide) {
                        pointer(&op.operands[0], op.bits, &mut f);
                    }
                    f[id].width = op.bits;
                    for a in &op.operands {
                        evidence(a, &mut f);
                    }
                }
                Op::Store { address, value } => {
                    pointer(address, v.bits, &mut f);
                    evidence(address, &mut f);
                    evidence(value, &mut f);
                }
                _ => {}
            }
            v.op.visit(&mut |x, w| {
                if matches!(self.values[x].op, Op::Input | Op::Call { .. }) {
                    f[x].width = f[x].width.max(w);
                }
            });
        }
        for b in &self.blocks {
            if let Exit::Branch(c, ..) = &b.exit {
                evidence(c, &mut f);
            }
            b.exit.visit(&mut |x, w| {
                if matches!(self.values[x].op, Op::Input | Op::Call { .. }) {
                    f[x].width = f[x].width.max(w);
                }
            });
        }
        // Propagate compatible constraints through joins and non-extending
        // copies. A 32-bit comparison of a 64-bit input is only a view.
        for _ in 0..24 {
            let mut changed = false;
            for (i, v) in self.values.iter().enumerate() {
                if let Op::Assign(expr) = &v.op
                    && !f[i].boolean
                {
                    let from = match expr {
                        Term::Value(id, _) => Some(*id),
                        Term::Unary(op, x) if op.starts_with('u') => match **x {
                            Term::Value(id, _) => Some(id),
                            _ => None,
                        },
                        Term::Binary("&", x, y) if **y == Term::Const(1) => match **x {
                            Term::Value(id, _) => Some(id),
                            _ => None,
                        },
                        _ => None,
                    };
                    if from.is_some_and(|id| f[id].boolean) {
                        f[i].boolean = true;
                        changed = true;
                    }
                }
                // A join is boolean only if every incoming value is a
                // predicate or its literal fallback. A lone 0/1 flag
                // in an otherwise integer switch is insufficient.
                if !f[i].boolean
                    && let Op::Phi(edges) = &v.op
                    && edges.iter().any(|e| f[e.value].boolean)
                    && edges.iter().all(|e| {
                        f[e.value].boolean
                            || matches!(self.values[e.value].op, Op::Assign(Term::Const(0 | 1)))
                    })
                {
                    f[i].boolean = true;
                    changed = true;
                }
                // Pass constraints from the selected value to its data
                // operands only. A condition is never a pointer witness.
                if let Op::Assign(expr) = &v.op {
                    let use_site = f[i];
                    changed |= constrain(expr, use_site, &mut f);
                    if let Term::Select(_, a, b) = expr {
                        let prior = f[i];
                        // A conditional selection of predicates (or a predicate
                        // and a bit literal) is boolean regardless of its
                        // physical register width. The guard is not evidence.
                        let predicate = |t: &Term| {
                            is_bool(t) || matches!(t,Term::Value(id,_) if f[*id].boolean)
                        };
                        if (predicate(a) && (predicate(b) || matches!(**b, Term::Const(0 | 1))))
                            || (predicate(b) && matches!(**a, Term::Const(0 | 1)))
                        {
                            f[i].boolean = true;
                        }
                        let arm = |x: &Term| match x {
                            Term::Value(id, w) if *w >= v.bits && f[*id].width == v.bits => {
                                Some(f[*id].ty())
                            }
                            _ => None,
                        };
                        let ty = match (arm(a), arm(b)) {
                            (Some(t), Some(u)) if t == u => Some(t),
                            (Some(Type::Pointer { .. }), Some(Type::Pointer { .. })) => {
                                Some(Type::Pointer { access_bits: None })
                            }
                            (Some(t @ Type::Pointer { .. }), _) if **b == Term::Const(0) => Some(t),
                            (_, Some(t @ Type::Pointer { .. })) if **a == Term::Const(0) => Some(t),
                            _ => None,
                        };
                        if let Some(t) = ty {
                            f[i].include(t);
                        }
                        changed |= prior != f[i];
                    }
                }
                if !matches!(v.op, Op::Phi(_) | Op::Assign(Term::Value(..))) {
                    continue;
                }
                v.op.visit(&mut |x, w| {
                    let (a, b) = (f[i], f[x]);
                    if w == 0 {
                        f[i].width = f[i].width.max(b.width);
                        if matches!(self.values[x].op, Op::Input | Op::Call { .. }) && b.width == 0
                        {
                            f[x].width = a.width;
                        }
                    }
                    if f[i].width == f[x].width && (w == 0 || w >= f[i].width) {
                        for k in [x, i] {
                            f[k].signed = union(a.signed, b.signed);
                            f[k].unsigned = union(a.unsigned, b.unsigned);
                            f[k].pointer = union(a.pointer, b.pointer);
                            f[k].generic_pointer = a.generic_pointer || b.generic_pointer;
                        }
                    }
                    changed |= f[i] != a || f[x] != b;
                });
            }
            if !changed {
                break;
            }
        }
        for (v, fact) in self.values.iter_mut().zip(f) {
            v.ty = fact.ty();
        }
        self.refresh_result();
    }

    pub(crate) fn refresh_result(&mut self) {
        if let ReturnConvention::Pair { second_bits } = self.convention {
            let first = self
                .blocks
                .iter()
                .filter_map(|b| {
                    if let Exit::Pair(a, _) = b.exit {
                        Some(self.values[a].bits)
                    } else {
                        None
                    }
                })
                .max()
                .unwrap_or(64);
            self.result = Type::Pair(first, second_bits);
            return;
        }
        if self
            .blocks
            .iter()
            .any(|b| matches!(b.exit, Exit::Machine(_) | Exit::Indirect { .. }))
        {
            self.result = Type::Unknown;
            return;
        }
        // Null exits can accompany a typed pointer on a different
        // path. Do not generalize nonzero sentinels to pointer values.
        let has_pointer = self.blocks.iter().any(
            |b| matches!(b.exit,Exit::Return(id) if matches!(self.values[id].ty,Type::Pointer{..})),
        );
        let has_predicate = self
            .blocks
            .iter()
            .any(|b| matches!(b.exit,Exit::Return(id) if self.values[id].ty == Type::Bool));
        // A predicate may occupy a full register on one exit while a
        // sibling returns arbitrary integer bits. Keep the common storage
        // width in this case without claiming that all exits are boolean.
        let mixed_integer = has_predicate
            && self.blocks.iter().any(|b| {
                let Exit::Return(id) = b.exit else {
                    return false;
                };
                let value = &self.values[id];
                matches!(
                    value.ty,
                    Type::Bits(_) | Type::Unsigned(_) | Type::Signed(_)
                ) && !matches!(value.op, Op::Assign(Term::Const(0 | 1)))
            });
        let mut result: Option<Type> = None;
        for b in &self.blocks {
            if matches!(b.exit, Exit::Return(_) | Exit::Void) {
                let t = if let Exit::Return(id) = b.exit {
                    if (has_pointer && matches!(self.values[id].op, Op::Assign(Term::Const(0))))
                        || (has_predicate
                            && !has_pointer
                            && matches!(self.values[id].op, Op::Assign(Term::Const(0 | 1))))
                    {
                        continue;
                    }
                    let value = &self.values[id];
                    if mixed_integer && value.ty == Type::Bool {
                        Type::Bits(value.bits)
                    } else {
                        value.ty
                    }
                } else {
                    Type::Void
                };
                result = Some(match result {
                    None => t,
                    Some(a) if a == t => t,
                    Some(Type::Pointer { .. }) if matches!(t, Type::Pointer { .. }) => {
                        Type::Pointer { access_bits: None }
                    }
                    Some(a) if a.width() == t.width() => {
                        t.width().map_or(Type::Unknown, Type::Bits)
                    }
                    _ => Type::Unknown,
                });
            }
        }
        self.result = result.unwrap_or_else(|| {
            if self.blocks.iter().any(|b| matches!(b.exit, Exit::NoReturn)) {
                Type::Never
            } else {
                Type::Unknown
            }
        });
    }
}

// A dereference of (base + constant) constrains the base. Do not
// propagate integer signedness through arithmetic or treat the index as
// a second pointer. Stop at every narrowing or widening boundary.
fn constrain(t: &Term, usage: Facts, f: &mut [Facts]) -> bool {
    match t {
        Term::Select(_, a, b) => constrain(a, usage, f) | constrain(b, usage, f),
        Term::Value(id, w) if *w >= usage.width && f[*id].width == usage.width => {
            let before = f[*id];
            let dst = &mut f[*id];
            if usage.width == 64 {
                dst.generic_pointer |= usage.generic_pointer;
                dst.pointer = union(dst.pointer, usage.pointer);
            }
            if usage.signed == usage.width {
                dst.signed = union(dst.signed, usage.signed)
            }
            if usage.unsigned == usage.width {
                dst.unsigned = union(dst.unsigned, usage.unsigned)
            }
            before != *dst
        }
        Term::Binary("+", base, off)
            if usage.width == 64
                && matches!(&**off,Term::Binary("<<",_,k) if matches!(**k,Term::Const(n) if (0..=3).contains(&n) && usage.pointer==(8<<n))) =>
        {
            constrain(
                base,
                Facts {
                    signed: 0,
                    unsigned: 0,
                    ..usage
                },
                f,
            )
        }
        Term::Binary("+" | "-", base, off)
            if usage.width == 64
                && matches!(**off, Term::Const(_))
                && (usage.generic_pointer || usage.pointer != 0) =>
        {
            constrain(
                base,
                Facts {
                    signed: 0,
                    unsigned: 0,
                    ..usage
                },
                f,
            )
        }
        _ => false,
    }
}

impl Ssa {
    /// Possible enum tags by input location. Values are observed comparisons,
    /// never an exhaustive domain or a license to remove the default path.
    pub fn enum_candidates(&self) -> BTreeMap<String, BTreeSet<i64>> {
        let mut tags = BTreeMap::<Id, (u8, BTreeSet<i64>)>::new();
        let mut rejected = BTreeSet::new();
        let mut inspect = |term: &Term| {
            let Term::Compare("==" | "!=", w @ (32 | 64), a, b) = term else {
                return false;
            };
            let (Term::Value(x, read), Term::Const(k)) = (&**a, &**b) else {
                return false;
            };
            if read != w
                || !matches!(self.values[*x].op, Op::Input)
                || !matches!(
                    self.values[*x].ty,
                    Type::Bits(_) | Type::Signed(_) | Type::Unsigned(_)
                )
                || (*w == 32 && u32::try_from(*k).is_err())
            {
                return false;
            }
            let (width, values) = tags.entry(*x).or_insert_with(|| (*w, BTreeSet::new()));
            if *width != *w {
                return false;
            }
            values.insert(*k);
            true
        };
        let mut reject = |x, _| {
            rejected.insert(x);
        };
        for b in &self.blocks {
            for &id in b.phis.iter().chain(&b.steps) {
                let op = &self.values[id].op;
                if !matches!(op,Op::Assign(t) if inspect(t)) {
                    op.visit(&mut reject);
                }
            }
            if !matches!(&b.exit,Exit::Branch(t,..) if inspect(t)) {
                b.exit.visit(&mut reject);
            }
        }
        tags.into_iter()
            .filter(|(x, (_, keys))| {
                keys.len() >= 3 && !rejected.contains(x) && self.inputs.contains(x)
            })
            .map(|(x, (_, keys))| (self.values[x].location.clone(), keys))
            .collect()
    }
}
