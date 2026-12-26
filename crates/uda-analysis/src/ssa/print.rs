use super::*;
mod expressions;
mod latches;
mod locals;
mod storage;
mod switch;
use crate::structure::{self, Exit as Out, Region};
use std::fmt::Write;

struct Printer<'a> {
    bindings: BTreeMap<Id, &'a crate::reconstruction::Binding>,
    s: &'a Ssa,
    compact: bool,
    names: Vec<String>,
    uses: Vec<usize>,
    local: Vec<bool>,
    inlined_phis: BTreeSet<Id>,
    inline: BTreeSet<Id>,
    fold_reads: BTreeSet<Id>,
    split_offsets: BTreeMap<Id, i64>,
    storage: BTreeMap<(Id, u64, u8), String>,
    callbacks: BTreeMap<Id, Option<(Type, Vec<Type>)>>,
}
impl Printer<'_> {
    fn declaration(&self, id: Id) -> String {
        let name = &self.names[id];
        if let Some(b) = self.bindings.get(&id) {
            return b.declaration();
        }
        if let Some(view) = self.callbacks.get(&id) {
            return match view {
                Some((result, params)) => format!(
                    "{result} (*{name})({})",
                    params
                        .iter()
                        .map(Type::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                None => format!("unknown (*{name})(...)"),
            };
        }
        if let Some(view) = self.s.views.get(&id)
            && let Some(&bits) = view.dereferences.last()
        {
            let mut ty = format!("bits{bits}");
            for _ in &view.dereferences {
                ty = format!("ptr<{ty}>");
            }
            return format!("{ty} {name}");
        }
        self.s.records.get(&id).map_or_else(
            || format!("{} {name}", self.s.values[id].ty),
            |r| format!("{} *{name}", r.name),
        )
    }
    fn place(&self, addr: &Term, bits: u8) -> Option<String> {
        if let Some((id, offset)) = crate::reconstruction::direct(addr)
            && let Some(binding) = self.bindings.get(&id)
            && let Some(field) = binding
                .fields
                .iter()
                .find(|f| f.offset == offset && f.size * 8 == u32::from(bits))
        {
            return Some(format!("{}->{}", self.names[id], field.name));
        }
        if let Some(o) = induction::offset(self.s, addr, bits)
            && matches!(self.s.values[o.root].ty,Type::Pointer{access_bits:Some(w)} if w==bits)
            && !self.s.records.contains_key(&o.root)
            && (o.base == o.root || self.inline.contains(&o.base))
        {
            let mut index = self.names[o.index].clone();
            if o.bias != 0 {
                let op = if o.bias < 0 { "-" } else { "+" };
                index = format!("({index} {op} {})", o.bias.unsigned_abs());
            }
            if bits > 8 {
                if matches!(self.s.values[o.index].ty, Type::Signed(_)) {
                    index = format!("u64({index})");
                }
                index = format!("{index} >> {}", (bits / 8).trailing_zeros());
            }
            if self.names[o.root].starts_with('(') || self.names[o.root].starts_with("locals.") {
                return None;
            }
            return Some(format!("{}[{index}]", self.names[o.root]));
        }
        // Match scaled accesses in either operand order. Require the
        // pointee width and the byte stride to agree. Never re-render an
        // inlined base as the index or change the order of two reads.
        if let Some((base, index, stride)) = crate::objects::indexed(self.s, addr)
            && stride * 8 == u64::from(bits)
            && matches!(bits, 32 | 64)
            && matches!(self.s.values[base].ty,Type::Pointer{access_bits:Some(w)} if w==bits)
            && !self.inline.contains(&base)
            && !self.s.records.contains_key(&base)
            && !self.names[base].is_empty()
        {
            if self.names[base].starts_with('(') || self.names[base].starts_with("locals.") {
                return None;
            }
            return Some(format!("{}[{}]", self.names[base], self.term(&index)));
        }
        let (id, offset) = match addr {
            Term::Value(id, 64) => (*id, 0),
            Term::Binary("+", base, off) => {
                let Term::Value(id, 64) = **base else {
                    return None;
                };
                if let Term::Binary("<<", index, shift) = &**off
                    && matches!(**shift,Term::Const(n) if (0..=3).contains(&n) && (8<<n)==bits)
                    && matches!(self.s.values[id].ty,Type::Pointer{access_bits:Some(w)} if w==bits)
                    && !self.s.records.contains_key(&id)
                {
                    if self.inline.contains(&id)
                        && let Op::Assign(Term::Binary(op @ ("+" | "-"), root, k)) =
                            &self.s.values[id].op
                        && let (Term::Value(x, 64), Term::Const(n)) = (&**root, &**k)
                        && matches!(self.s.values[*x].op, Op::Input)
                        && !self.s.records.contains_key(x)
                        && matches!(self.s.values[*x].ty,Type::Pointer{access_bits:Some(w)} if w==bits)
                        && *n == i64::from(bits / 8)
                        && matches!(**index,Term::Value(i,64) if induction::step(self.s,i).is_some())
                    {
                        return Some(format!("{}[{} {op} 1]", self.names[*x], self.term(index)));
                    }
                    // For a bare inlined pointer load there is no declaration
                    // carrying the stride. Keep non-word accesses explicit.
                    if bits != 64 && self.names[id].starts_with("load64(") {
                        return None;
                    }
                    if self.names[id].starts_with('(') || self.names[id].starts_with("locals.") {
                        return None;
                    }
                    return Some(format!("{}[{}]", self.names[id], self.term(index)));
                }
                let Term::Const(n) = **off else { return None };
                (id, n as u64)
            }
            _ => return None,
        };
        let offset = if self.s.records.get(&id).is_some_and(|r| r.stride.is_some())
            && let Some((_, bias)) = induction::interior(self.s, id)
        {
            (offset as i64).checked_add(bias)? as u64
        } else {
            offset
        };
        if let Some(name) = self.storage.get(&(id, offset, bits)) {
            return Some(name.clone());
        }
        if let Some(view) = self.s.views.get(&id)
            && view.elements.contains(&offset)
            && matches!(self.s.values[id].ty,Type::Pointer{access_bits:Some(w)} if w==bits)
            && matches!(bits, 8 | 16 | 32 | 64)
        {
            return Some(format!(
                "{}[{}]",
                self.names[id],
                offset / u64::from(bits / 8)
            ));
        }
        let record = self.s.records.get(&id)?;
        if !record
            .fields
            .iter()
            .any(|f| f.offset == offset && f.bits == bits)
        {
            return None;
        }
        let field = if offset == 0 && bits == 64 && record.table.is_some() {
            "vtable".to_owned()
        } else if let Some(owner) = self
            .s
            .views
            .get(&id)
            .and_then(|view| view.inherited.get(&offset))
            && owner.bits == bits
            && owner
                .class
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            format!("{}::field_{:x}", owner.class, owner.field_offset)
        } else {
            format!("field_{offset:x}")
        };
        // The SSA address already carries the validated stride. Only
        // shorten a pointer expression that the printer actually inlined.
        if self.inline.contains(&id)
            && let Op::Assign(t) = &self.s.values[id].op
            && let Some((base, _, stride)) = crate::objects::indexed(self.s, t)
            && record.stride == Some(stride)
            && self.s.records.get(&base) == Some(record)
            && let Some(indexed) = self.names[id]
                .strip_prefix("(&")
                .and_then(|s| s.strip_suffix(')'))
        {
            return Some(format!("{indexed}.{field}"));
        }
        Some(format!("{}->{field}", self.names[id]))
    }
    fn term(&self, t: &Term) -> String {
        if let Term::Binary(op @ ("+" | "-"), a, b) = t
            && let (Term::Value(base, 64), Term::Const(k)) = (&**a, &**b)
            && let Some(&offset) = self.split_offsets.get(base)
            && let Some(sum) = if *op == "+" {
                offset.checked_add(*k)
            } else {
                offset.checked_sub(*k)
            }
            && sum >= 0
        {
            return if sum == 0 {
                "frame".into()
            } else {
                format!("(frame + {sum})")
            };
        }
        match t {
            Term::Const(n) => {
                if n.unsigned_abs() > 4096 {
                    format!("{:#x}", *n as u64)
                } else {
                    n.to_string()
                }
            }
            Term::Value(id, w) => {
                let s = &self.names[*id];
                let v = &self.s.values[*id];
                if v.ty.width().unwrap_or(v.bits) <= *w {
                    s.clone()
                } else {
                    format!("u{w}({s})")
                }
            }
            // A signed cast to the exact same width already selects
            // those low bits. Preserve narrower intermediate truncations.
            Term::Unary(op, v)
                if let Term::Value(id, w) = **v
                    && *op == format!("i{w}")
                    && self.s.values[id]
                        .ty
                        .width()
                        .unwrap_or(self.s.values[id].bits)
                        > w =>
            {
                format!("{op}({})", self.names[id])
            }
            Term::Unary(op, v) if matches!(**v,Term::Value(_,w) if *op==format!("u{w}")) => {
                self.term(v)
            }
            Term::Unary(op, v)
                if let Term::Unary(inner, _) = &**v
                    && matches!(
                        (op.as_str(), inner.as_str()),
                        ("u32", "load8" | "load16" | "load32")
                            | ("u16", "load8" | "load16")
                            | ("u8", "load8")
                    ) =>
            {
                self.term(v)
            }
            Term::Unary(op, v) => op
                .strip_prefix("load")
                .and_then(|s| s.parse().ok())
                .and_then(|bits| self.place(v, bits))
                .unwrap_or_else(|| format!("{op}({})", self.term(v))),
            // Only the bits under the mask are observed. A narrower view
            // still matters whenever even one selected bit exceeds it.
            Term::Binary("&", a, b)
                if let Term::Value(id, width) = **a
                    && self.s.values[id]
                        .ty
                        .width()
                        .unwrap_or(self.s.values[id].bits)
                        > width
                    && let Term::Const(n) = **b
                    && n >= 0
                    && (n as u64).checked_shr(u32::from(width)).unwrap_or(0) == 0 =>
            {
                format!("({} & {})", self.names[id], self.term(b))
            }
            Term::Binary("&", a, b)
                if let Term::Const(mask) = **b
                    && let Term::Unary(load, _) = &**a
                    && matches!(
                        (load.as_str(), mask),
                        ("load8", 255) | ("load16", 65535) | ("load32", 4294967295)
                    ) =>
            {
                self.term(a)
            }
            Term::Binary("&", a, b)
                if **b == Term::Const(1)
                    && matches!(**a,Term::Value(id,_) if self.s.values[id].ty==Type::Bool) =>
            {
                self.term(a)
            }
            Term::Binary(op, a, b)
                if op.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                    && *op != "asr"
                    && !op.starts_with("u<")
                    && !op.starts_with("u>") =>
            {
                format!("{op}({}, {})", self.term(a), self.term(b))
            }
            Term::Binary("+", a, b) if matches!(**b, Term::Const(-2147483647..=-1)) => {
                let Term::Const(n) = **b else { unreachable!() };
                format!("({} - {})", self.term(a), self.term(&Term::Const(-n)))
            }
            Term::Binary("asr", a, b) => format!("({} >> {})", self.term(a), self.term(b)),
            Term::Binary(op, a, b) => format!(
                "({} {op} {})",
                self.operand(a, op, false),
                self.operand(b, op, true)
            ),
            Term::Compare(op @ ("==" | "!="), _, a, b)
                if matches!(&**a,Term::Value(i,_) if self.s.values[*i].ty==Type::Bool)
                    && matches!(**b, Term::Const(0 | 1)) =>
            {
                if (*op == "==") == (**b == Term::Const(1)) {
                    self.term(a)
                } else {
                    self.negated(a)
                }
            }
            Term::Compare(op @ ("==" | "!="), w, a, b)
                if **b == Term::Const(0)
                    && matches!(&**a,Term::Select(_,_,f) if matches!(**f,Term::Const(0|1))) =>
            {
                let Term::Select(cond, yes, fallback) = &**a else {
                    unreachable!()
                };
                let test = self.term(&Term::Compare("!=", *w, yes.clone(), b.clone()));
                let both = if **fallback == Term::Const(0) {
                    format!("{} && {test}", self.term(cond))
                } else {
                    format!("!{} || {test}", self.term(cond))
                };
                if *op == "==" {
                    format!("!({both})")
                } else {
                    format!("({both})")
                }
            }
            Term::Compare(op, w, a, b) => {
                if matches!(*op,"=="|"!=")
                    && let (Term::Value(id,width),Term::Const(n))=(&**a,&**b)
                    && width==w
                    && let Some(binding)=self.bindings.get(id)
                    && let Some(case)=binding.variants.iter().find(|v|v.value==*n){
                    return format!("({} {op} {}::{})",self.term(a),binding.ty,case.name);
                }
                let cast = |x: &Term| {
                    // A signed read of the same low bits already truncates
                    // the operand. Preserve an intervening narrower view.
                    if !matches!(*op, "==" | "!=")
                        && !op.starts_with('u')
                        && let Term::Value(id, view) = x
                        && view == w
                        && self.s.values[*id]
                            .ty
                            .width()
                            .unwrap_or(self.s.values[*id].bits)
                            > *view
                    {
                        return format!("i{w}({})", self.names[*id]);
                    }
                    let s = self.term(x);
                    let kind = if op.starts_with('u') {
                        Type::Unsigned(*w)
                    } else {
                        Type::Signed(*w)
                    };
                    let equality = matches!(*op, "==" | "!=");
                    let exact = self.fits_comparison(x, *w, !equality && !op.starts_with('u'))
                        || match x {
                            Term::Value(id, view) => {
                                let v = &self.s.values[*id];
                                // term() already emits an unsigned cast on a narrower read.
                                let narrowed =
                                    *view == *w && v.ty.width().unwrap_or(v.bits) > *view;
                                narrowed && (equality || op.starts_with('u'))
                                    || self.s.values[*id].ty == kind
                                    || (equality && self.s.values[*id].ty.width() == Some(*w))
                            }
                            Term::Binary("&", _, mask)
                                if op.starts_with('u')
                                    && matches!(**mask,Term::Const(n) if n>=0 && (n as u64).leading_zeros()>64-u32::from(*w)) =>
                            {
                                true
                            }
                            Term::Binary("&", _, mask)
                                if equality
                                    && matches!(**mask,Term::Const(n) if n>=0 && (n as u64).leading_zeros()>=64-u32::from(*w)) =>
                            {
                                true
                            }
                            Term::Const(n) => {
                                *n >= 0 && (*w == 64 || (*n as u64) < (1u64 << (*w - 1)))
                            }
                            _ => false,
                        };
                    // The C exporter represents even signed bindings as
                    // unsigned register words. Preserve the comparison's
                    // signed interpretation on both nonliteral operands.
                    if !equality && !op.starts_with('u') && !matches!(x, Term::Const(_)) {
                        format!("i{w}({s})")
                    } else if exact {
                        s
                    } else if equality {
                        format!("u{w}({s})")
                    } else {
                        format!("{kind}({s})")
                    }
                };
                format!("({} {} {})", cast(a), op.trim_start_matches('u'), cast(b))
            }
            Term::Select(c, a, b) => match (&**a, &**b) {
                (Term::Const(1), Term::Const(0)) => self.term(c),
                (Term::Const(0), Term::Const(1)) => self.negated(c),
                // Short circuit only a known predicate. An integer arm
                // would be coerced to 0/1 and lose its actual value.
                (Term::Value(x, _), Term::Const(1)) if self.s.values[*x].ty == Type::Bool => {
                    format!("({} || {})", self.negated(c), self.term(a))
                }
                (Term::Value(x, _), Term::Const(0)) if self.s.values[*x].ty == Type::Bool => {
                    format!("({} && {})", self.term(c), self.term(a))
                }
                (Term::Const(1), Term::Value(x, _)) if self.s.values[*x].ty == Type::Bool => {
                    format!("({} || {})", self.term(c), self.term(b))
                }
                (Term::Const(0), Term::Value(x, _)) if self.s.values[*x].ty == Type::Bool => {
                    format!("({} && {})", self.negated(c), self.term(b))
                }
                _ => format!("({} ? {} : {})", self.term(c), self.term(a), self.term(b)),
            },
        }
    }
    fn assignment(&mut self, id: Id, t: &Term, lines: &mut Vec<String>) {
        let mut rhs = if self.callbacks.contains_key(&id)
            && let Some((receiver, table, offset)) = self.s.slot_load(id)
            && self.inline.contains(&table)
            && self
                .s
                .records
                .get(&receiver)
                .is_some_and(|r| r.table.is_some())
        {
            format!("{}->vtable->slot_{}", self.names[receiver], offset / 8)
        } else if let Term::Binary("+" | "-", x, _) = t
            && let Term::Value(phi, 64) = **x
            && let Some((_, delta)) = induction::step(self.s, phi)
            && let Op::Phi(edges) = &self.s.values[phi].op
            && edges.iter().any(|e| e.value == id)
            && let Some(r) = self.s.records.get(&phi)
            && r.stride == Some(delta.unsigned_abs())
        {
            format!("(&{}[{}])", self.names[phi], delta.signum())
        } else if let Some((base, index, stride)) = crate::objects::indexed(self.s, t)
            && let Some(r) = self.s.records.get(&id)
            && r.stride == Some(stride)
            && self.s.records.get(&base) == Some(r)
        {
            format!("(&{}[{}])", self.names[base], self.term(&index))
        } else {
            self.term(t)
        };
        let v = &self.s.values[id];
        if v.bits < 64 && v.ty != Type::Bool {
            let wider = match t {
                Term::Unary(op, _) if op.starts_with("load") => false,
                Term::Value(x, w) => {
                    *w > v.bits && self.s.values[*x].ty.width().unwrap_or(64) > v.bits
                }
                Term::Const(n) => *n < 0 || (*n as u64) >= (1u64 << v.bits),
                _ => {
                    let mut wide = false;
                    t.visit(&mut |x, w| {
                        wide |= w > v.bits && self.s.values[x].ty.width().unwrap_or(64) > v.bits
                    });
                    wide
                }
            };
            if wider {
                rhs = format!("u{}({rhs})", v.bits);
            }
        }
        if (!t.loads() || self.fold_reads.contains(&id))
            && v.location != "sp"
            && (rhs.len() <= 90
                || (self.compact
                    && rhs.len() <= 112
                    && matches!(t, Term::Select(..) | Term::Compare(..))
                    && !t.loads()))
            && (self.uses[id] == 1 && self.local[id] || matches!(t, Term::Const(_)))
        {
            self.inline.insert(id);
            self.names[id] = rhs;
        } else {
            let lhs = if self.local[id] {
                self.declaration(id)
            } else {
                self.names[id].clone()
            };
            let rhs = if matches!(t, Term::Binary(..)) {
                expressions::ungroup(&rhs)
            } else {
                &rhs
            };
            lines.push(format!("{lhs} = {rhs};"));
        }
    }
    fn copy_pairs(&self, b: &SsaBlock, from: Option<u64>) -> Option<Vec<(Id, Id)>> {
        let mut pairs = vec![];
        for &id in &b.phis {
            if self.inlined_phis.contains(&id) {
                continue;
            }
            let Op::Phi(edges) = &self.s.values[id].op else {
                unreachable!()
            };
            let mut x = edges.iter().find(|e| e.predecessor == from)?.value;
            if self.s.records.get(&id).is_some_and(|r| r.stride.is_some())
                && let Some((root, _)) = induction::interior(self.s, id)
                && induction::step(self.s, id)?.0 == x
            {
                x = root;
            }
            if x != id
                && self.names[x] != self.names[id]
                && !matches!(self.s.values[x].op, Op::Inactive)
            {
                pairs.push((id, x));
            }
        }
        Some(pairs)
    }
    fn copies(&self, b: &SsaBlock, from: Option<u64>) -> Option<String> {
        let pairs = self.copy_pairs(b, from)?;
        let (lhs, rhs): (Vec<_>, Vec<_>) = pairs
            .into_iter()
            .map(|(id, x)| (self.names[id].as_str(), self.names[x].as_str()))
            .unzip();
        match lhs.len() {
            0 => None,
            1 => Some(format!("{} = {};", lhs[0], rhs[0])),
            _ => Some(format!("({}) = ({});", lhs.join(", "), rhs.join(", "))),
        }
    }
}

impl Ssa {
    /// SSA IDs are positions in values. Keep the machine location and address
    /// beside each definition so a text listing can be checked against the CFG.
    pub fn listing(&self) -> String {
        let mut s = String::new();
        let def = |id: Id, s: &mut String| {
            let v = &self.values[id];
            writeln!(
                s,
                "  %{id}  {}  {}  @ {:#x}  {:?}",
                v.ty, v.location, v.address, v.op
            )
            .unwrap();
        };
        for (id, v) in self.values.iter().enumerate() {
            if matches!(
                v.op,
                Op::Input | Op::Unknown | Op::UnspecifiedEntry | Op::UnusedArgument | Op::Inactive
            ) {
                def(id, &mut s);
            }
        }
        for b in &self.blocks {
            writeln!(s, "block {:#x}", b.address).unwrap();
            for &id in b.phis.iter().chain(&b.steps) {
                if !matches!(self.values[id].op, Op::Unknown) {
                    def(id, &mut s);
                }
            }
            writeln!(s, "  {:?}", b.exit).unwrap();
        }
        s
    }

    pub(crate) fn render(
        &self,
        session: &Session<'_, '_>,
        name: &str,
        calls: &[CallInputs],
        graph: &Graph,
        partial_inputs: bool,
        reviewed: &crate::reconstruction::Bindings,
    ) -> Option<String> {
        // A shorter expression can help structuring, but folding an
        // edge copy can also hide a natural loop. Compare final output.
        let render = |compact| {
            self.render_layout(
                session,
                name,
                calls,
                graph,
                partial_inputs,
                reviewed,
                compact,
            )
        };
        let Some(short) = render(true) else {
            return render(false);
        };
        if !short.contains("goto ") || self.blocks.len() < 2 {
            return Some(short);
        }
        if let Some(explicit) = render(false)
            && explicit.matches("goto ").count() < short.matches("goto ").count()
        {
            return Some(explicit);
        }
        Some(short)
    }

    fn render_layout(
        &self,
        session: &Session<'_, '_>,
        name: &str,
        calls: &[CallInputs],
        graph: &Graph,
        partial_inputs: bool,
        reviewed: &crate::reconstruction::Bindings,
        compact: bool,
    ) -> Option<String> {
        // An escaping frame is real memory. Preserve the loads and stores,
        // including unpaired saves. Entry register values are not parameters.
        let array = if session.abi == Abi::Arm64 && self.explicit_frame() {
            stack::array(self, graph)
        } else {
            None
        };
        let frame = session.abi == Abi::Arm64 && self.explicit_frame();
        let n = self.values.len();
        let mut p = Printer {
            bindings: BTreeMap::new(),
            s: self,
            compact,
            names: (0..n).map(|i| format!("v{i}")).collect(),
            uses: vec![0; n],
            local: vec![true; n],
            inlined_phis: BTreeSet::new(),
            inline: BTreeSet::new(),
            fold_reads: BTreeSet::new(),
            storage: BTreeMap::new(),
            split_offsets: BTreeMap::new(),
            callbacks: BTreeMap::new(),
        };
        for (id, v) in self.values.iter().enumerate() {
            match &v.op {
                Op::Input if matches!(v.location.as_str(), "sp" | "rsp") => {
                    if !frame {
                        return None;
                    }
                    p.names[id] = "entry_sp".into();
                }
                // A caller-saved register is neither an argument nor a
                // surviving value from before the call. Preserve its SSA
                // identity, including when referenced by a merge copy.
                Op::Unknown if v.location.starts_with("flag_") => {
                    p.names[id] = format!(
                        "unknown_condition({:?}, {:#x})",
                        &v.location[5..],
                        v.address
                    );
                    p.inline.insert(id);
                }
                Op::Unknown if v.clobbered => {
                    p.names[id] = format!("unknown_after_call({}, {:#x})", v.location, v.address);
                }
                Op::Unknown
                    if v.address == graph.function.address
                        && (session.abi.preserved(&v.location) || v.location == "x30") =>
                {
                    p.names[id] = if frame {
                        format!("entry_{}", v.location)
                    } else {
                        format!("unknown_entry_{}", v.location)
                    };
                }
                Op::Inactive => p.names[id] = "_".into(),
                Op::UnusedArgument => p.names[id] = format!("unused({})", v.location),
                Op::UnspecifiedEntry => p.names[id] = format!("unknown_entry_{}", v.location),
                Op::Unknown => return None,
                _ => {}
            }
        }
        let mut def_block = vec![None; n];
        for b in &self.blocks {
            for &id in &b.steps {
                def_block[id] = Some(b.address);
            }
        }
        for b in &self.blocks {
            let mut count = |id: Id, _| {
                p.uses[id] += 1;
                p.local[id] &= def_block[id] == Some(b.address);
            };
            for &id in &b.steps {
                self.values[id].op.visit(&mut count);
            }
            b.exit.visit(&mut count);
            for &id in &b.phis {
                self.values[id].op.visit(&mut |x, _| {
                    p.uses[x] += 1;
                    p.local[x] = false;
                });
            }
        }
        // Only the taken back edge consumes this pure constant step.
        // Emit it in the parallel copy, keeping the old phi for the test.
        for b in &self.blocks {
            for &phi in &b.phis {
                if let Some((seed, _)) = induction::counter_step(self, phi)
                    && let Op::Phi(edges) = &self.values[phi].op
                    && let Some(e) = edges.iter().find(|e| e.value != seed)
                    && let Some(pred)=e.predecessor
                    && def_block[e.value] == Some(pred)
                    && p.uses[e.value] == 1
                    // Record cursors have dedicated storage. A scalar
                    // shared with other locals must stay in its block.
                    && (self.records.get(&phi).is_some_and(|r|r.stride.is_some())
                        || (pred==b.address && matches!(b.exit,Exit::Branch(..))))
                {
                    p.local[e.value] = true;
                }
            }
        }
        // A function pointer declaration is only justified when every use
        // is an indirect call. Never turn a tentative argument into a fixed
        // parameter or infer a target from a matching signature.
        let mut invoked = BTreeMap::<Id, usize>::new();
        for v in &self.values {
            let Op::Call {
                indirect: Some(id),
                tlv: false,
                arguments,
                partial,
                possible,
                output,
                ..
            } = &v.op
            else {
                continue;
            };
            if !matches!(self.values[*id].ty, Type::Pointer { access_bits: None })
                || self.records.contains_key(id)
            {
                continue;
            }
            *invoked.entry(*id).or_default() += 1;
            let shape = (!partial
                && possible.is_empty()
                && output.is_none()
                && arguments::at(calls, v.address).is_some_and(|site| {
                    site.stack_arguments.is_empty()
                        && site.machine_inputs.is_empty()
                        && site.machine_outputs.is_empty()
                        && (site.site_evidence.is_none() || site.virtual_result == Some(v.ty))
                }))
            .then(|| {
                (
                    v.ty,
                    arguments
                        .iter()
                        .map(|&a| self.values[a].ty)
                        .collect::<Vec<_>>(),
                )
            });
            p.callbacks
                .entry(*id)
                .and_modify(|old| {
                    if *old != shape {
                        *old = None
                    }
                })
                .or_insert(shape);
        }
        p.callbacks.retain(|&id, _| invoked[&id] == p.uses[id]);
        // A single-use pure value feeding a phi on an unconditional edge
        // can be emitted directly inside the predecessor's parallel copy.
        for b in &self.blocks {
            if let Exit::Jump(to) = b.exit
                && let Ok(idx) = self.blocks.binary_search_by_key(&to, |b| b.address)
            {
                for &phi in &self.blocks[idx].phis {
                    if let Op::Phi(edges) = &self.values[phi].op
                        && let Some(edge) = edges.iter().find(|e| e.predecessor == Some(b.address))
                    {
                        let x = edge.value;
                        if p.uses[x] == 1
                            && def_block[x] == Some(b.address)
                            && matches!(self.values[x].op, Op::Assign(_))
                        {
                            p.local[x] = true;
                        }
                    }
                }
            }
        }
        // A call printed on two incoming edges needs a common result
        // variable. Its single-use argument phis are now folded into it.
        for (id, v) in self.values.iter().enumerate() {
            if let Op::Call {
                arguments,
                possible,
                ..
            } = &v.op
                && !arguments::at(calls, v.address)?.branch_literals.is_empty()
            {
                if p.uses[id] > 0 {
                    p.local[id] = false;
                }
                let call_block = def_block[id]?;
                for &arg in arguments.iter().chain(possible) {
                    if p.uses[arg] == 1
                        && self.values[arg].address == call_block
                        && matches!(self.values[arg].op, Op::Phi(_))
                    {
                        p.inlined_phis.insert(arg);
                    }
                }
            }
        }
        // A join whose only job is to return one phi need not introduce a
        // mutable local. End its unconditional incoming edges with a return.
        let root = self.blocks.first()?.address;
        let mut returned = BTreeMap::new();
        let mut edge_returns = BTreeMap::new();
        let mut omitted = BTreeSet::new();
        for b in &self.blocks {
            if b.address == root || !b.steps.is_empty() {
                continue;
            }
            let ([id], Exit::Return(x)) = (b.phis.as_slice(), &b.exit) else {
                continue;
            };
            if id != x || p.uses[*id] != 1 {
                continue;
            }
            let Op::Phi(edges) = &self.values[*id].op else {
                continue;
            };
            if edges.is_empty()
                || !edges.iter().all(|e| {
                    e.predecessor.is_some_and(|a| {
                        self.blocks
                            .binary_search_by_key(&a, |b| b.address)
                            .is_ok_and(
                                |i| matches!(self.blocks[i].exit,Exit::Jump(to) if to==b.address) || matches!(self.blocks[i].exit,Exit::Branch(_,t,f) if t==b.address || f==b.address),
                            )
                    })
                })
            {
                continue;
            }
            for e in edges {
                if let Some(a) = e.predecessor {
                    let pred =
                        &self.blocks[self.blocks.binary_search_by_key(&a, |b| b.address).ok()?];
                    if matches!(pred.exit, Exit::Jump(_)) {
                        returned.insert(a, e.value);
                        // The only use now belongs to this block. Its
                        // outgoing edge no longer has any parallel copies.
                        if p.uses[e.value] == 1 && def_block[e.value] == Some(a) {
                            p.local[e.value] = true;
                        }
                    } else {
                        edge_returns.insert((a, b.address), e.value);
                    }
                }
            }
            p.inlined_phis.insert(*id);
            omitted.insert(b.address);
        }
        p.schedule_reads(calls, &returned);
        let mut params = vec![];
        let mut context = vec![];
        for &id in &self.inputs {
            if self.values[id].location.starts_with("caller_") {
                p.names[id] = self.values[id].location.clone();
                context.push(p.declaration(id));
                continue;
            }
            let v = &self.values[id];
            if v.location == "x8" && self.convention.buffer() {
                p.names[id] = "out".into();
                params.push(("x8", "ptr out /* x8 */".into()));
                continue;
            }
            let index = if let Some(n) = v.location.strip_prefix("stack_") {
                session.abi.args().len() + n.parse::<usize>().ok()?
            } else {
                session.abi.args().iter().position(|&r| r == v.location)?
            };
            p.names[id] = if self.records.get(&id).is_some_and(|r| r.receiver) {
                "this".into()
            } else if self
                .views
                .get(&id)
                .is_some_and(|v| !v.dereferences.is_empty())
            {
                format!("indirect{}", index + 1)
            } else {
                format!("arg{}", index + 1)
            };
            if let Some(binding) = reviewed.get(&(graph.function.address, v.location.clone())) {
                p.names[id] = binding.name.clone();
                p.bindings.insert(id, binding);
            }
            params.push((v.location.as_str(), p.declaration(id)));
        }
        // An executable entry has an external caller. Preserve observed
        // input reads even when the next callee ignores the forwarded
        // arguments and optimization removes their final SSA use.
        if session.abi == Abi::Arm64
            && session.image.info().entry == Some(graph.function.address)
            && graph.warnings.is_empty()
            && !partial_inputs
        {
            let reads = crate::render::reads(graph, session.abi, false);
            for (i, &reg) in session.abi.args().iter().enumerate() {
                if reads.observed & (1 << i) != 0
                    && reads.widths[i] != 0
                    && !params.iter().any(|(r, _)| *r == reg)
                {
                    let pos = params.partition_point(|(r, _)| {
                        session
                            .abi
                            .args()
                            .iter()
                            .position(|v| v == r)
                            .is_some_and(|n| n < i)
                    });
                    params.insert(
                        pos,
                        (
                            reg,
                            format!("bits{} arg{} /* entry */", reads.widths[i], i + 1),
                        ),
                    );
                }
            }
        }
        let mut params =
            arguments::positioned(session.abi, params.into_iter(), true).collect::<Vec<_>>();
        if partial_inputs || self.open_transfer() {
            params.push("...".into());
        }
        let result = self
            .result_record
            .as_ref()
            .map_or_else(|| format!("{} ", self.result), |r| format!("{} *", r.name));
        let result = if matches!(self.blocks.first()?.exit, Exit::Machine(_)) {
            "machine_results ".into()
        } else {
            result
        };
        let mut s = format!("{result}{name}({}) {{\n", params.join(", "));
        let mut shown = BTreeSet::new();
        for &id in &self.inputs {
            if let Some(view) = self.views.get(&id) {
                for (&offset, field) in &view.inherited {
                    writeln!(
                        s,
                        "    /* {}->field_{offset:x} matches {}::field_{:x} at base +{:#x} */",
                        p.names[id], field.class, field.field_offset, field.base_offset
                    )
                    .ok()?;
                }
                for (offset, widths) in &view.overlays {
                    let arms = widths
                        .iter()
                        .map(|w| format!("bits{w}"))
                        .collect::<Vec<_>>()
                        .join(" | ");
                    writeln!(s,"    /* {} + {offset:#x} has overlapping views ({arms}), possible union or partial access */",p.names[id]).ok()?;
                }
            }
            if let Some(record) = self.records.get(&id)
                && !record.bases.is_empty()
                && shown.insert(record.table)
            {
                let bases = record
                    .bases
                    .iter()
                    .map(|b| {
                        let access = if b.public { "public" } else { "non-public" };
                        if let Some(slot) = b.virtual_slot {
                            format!("{access} virtual {} (slot {slot})", b.name)
                        } else {
                            format!("{access} {} (+{})", b.name, b.offset.unwrap_or_default())
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(s, "    /* {} inherits {} */", record.name, bases).ok()?;
            }
        }
        if !context.is_empty() {
            s.push_str(&format!(
                "    /* inferred caller inputs: {} */\n",
                context.join(", ")
            ));
        }
        if let Some((base, size)) = array {
            let decl = local_region::entry_layout(graph)
                .filter(|layout| {
                    layout.local_bytes < size
                        && !calls
                            .iter()
                            .any(|site| site.prototype.as_ref().is_some_and(|p| p.variadic))
                })
                .and_then(|layout| p.storage_view(base, size, layout.local_bytes))
                .unwrap_or_else(|| format!("u8 frame[{size}];"));
            writeln!(s, "    {decl}").unwrap();
            p.names[base] = "frame".into();
            p.inline.insert(base);
        } else if frame && let Some(decl) = p.split_storage(graph) {
            writeln!(s, "    {decl}").unwrap();
        }
        let table_keys = self
            .blocks
            .iter()
            .filter_map(|b| match b.exit {
                Exit::Switch(Term::Value(id, _), _) => Some(id),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        let seconds: BTreeMap<_, _> = self
            .values
            .iter()
            .enumerate()
            .filter_map(|(id, v)| {
                if let Op::Second { call } = v.op {
                    Some((call, id))
                } else {
                    None
                }
            })
            .collect();
        for (i, v) in self.values.iter().enumerate() {
            if matches!(v.op, Op::Call { .. })
                && p.uses[i] > 0
                && arguments::at(calls, v.address)
                    .is_some_and(|s| matches!(s.convention, ReturnConvention::Pair { .. }))
            {
                p.local[i] = false;
            }
        }
        let mut projections = BTreeMap::new();
        for (id, v) in self.values.iter().enumerate() {
            if let Op::Projection { call } = v.op {
                p.local[id] = false;
                projections.insert((call, v.location.as_str()), id);
            }
        }
        for (&call, &second) in &seconds {
            p.local[call] = false;
            p.local[second] = false;
        }
        if compact && calls.iter().all(|c| c.branch_literals.is_empty()) {
            p.edge_values(&def_block);
        }
        p.fold_immutable();
        let groups = if calls.iter().any(|c| !c.branch_literals.is_empty()) {
            BTreeMap::new()
        } else {
            let mut groups = p.reuse().unwrap_or_default();
            p.join_calls(&mut groups, calls);
            groups
        };
        let callbacks: BTreeSet<_> = self
            .values
            .iter()
            .filter_map(|v| match v.op {
                Op::Call {
                    indirect: Some(id),
                    tlv: false,
                    ..
                } => Some(id),
                _ => None,
            })
            .collect();
        let mut declared = BTreeMap::<Id, String>::new();
        let imported = if compact {
            locals::import_roles(self, calls)
        } else {
            BTreeMap::new()
        };
        let mut roles = BTreeMap::new();
        let mut fresh = |base: &str| {
            let k = roles.entry(base.to_owned()).or_insert(0);
            *k += 1;
            if *k == 1 {
                base.to_string()
            } else {
                format!("{base}{k}")
            }
        };
        let mut offsets = BTreeSet::new();
        for v in &self.values {
            let (addr, w) = match &v.op {
                Op::Assign(Term::Unary(op, addr)) if op.starts_with("load") => {
                    (addr.as_ref(), op[4..].parse().unwrap_or(0))
                }
                Op::Store { address, .. } => (address, v.bits),
                _ => continue,
            };
            if let Some(o) = induction::offset(self, addr, w) {
                offsets.insert(o.index);
            }
        }
        for b in &self.blocks {
            for &id in &b.phis {
                let v = &self.values[id];
                if p.inlined_phis.contains(&id) {
                    continue;
                }
                let mut role = if v.location == "memory" {
                    "stored"
                } else if v.location.starts_with("slot_") {
                    "local"
                } else {
                    "merged"
                };
                if let Op::Phi(edges) = &v.op {
                    for e in edges {
                        if let Op::Assign(Term::Binary("+", _, r)) = &self.values[e.value].op
                            && matches!(**r,Term::Value(x,_) if x==id)
                        {
                            role = "accumulator";
                        }
                        if let Op::Assign(Term::Binary("+" | "-", l, r)) = &self.values[e.value].op
                            && matches!(**l,Term::Value(x,_) if x==id)
                        {
                            role = if matches!(**r, Term::Const(1)) {
                                "counter"
                            } else {
                                "accumulator"
                            };
                        }
                    }
                }
                if offsets.contains(&id) {
                    role = "byte_offset";
                } else if matches!(v.ty, Type::Pointer { .. })
                    && induction::step(self, id).is_some()
                {
                    role = "cursor";
                }
                if callbacks.contains(&id) {
                    role = "callback";
                }
                if let Some(key) = groups.get(&id) {
                    if let Some(existing) = declared.get(key) {
                        p.names[id] = existing.clone();
                        continue;
                    }
                    let name = fresh(role);
                    declared.insert(*key, name.clone());
                    p.names[id] = name;
                } else {
                    p.names[id] = fresh(role);
                }
                writeln!(s, "    {};", p.declaration(id)).unwrap();
            }
            for &id in &b.steps {
                if p.inline.contains(&id) {
                    continue;
                }
                // A copy of an immutable parameter with no change in width
                // can use its original name even across block boundaries.
                let v = &self.values[id];
                if matches!(v.op, Op::Store { .. } | Op::Outgoing { .. }) {
                    continue;
                }
                if let Op::LocalArray { bytes, .. } = v.op {
                    p.names[id] = fresh("buffer");
                    let decl = p
                        .array_view(id, bytes)
                        .or_else(|| p.storage_view(id, bytes, bytes))
                        .unwrap_or_else(|| format!("u8 {}[{bytes}];", p.names[id]));
                    writeln!(s, "    {decl}").unwrap();
                    p.inline.insert(id);
                    continue;
                }
                if table_keys.contains(&id)
                    && let Some((x, offset)) = p.table_offset(id)
                {
                    p.names[id] = format!("u{}({} - {offset})", v.bits, p.term(x));
                    p.inline.insert(id);
                    continue;
                }
                if let Op::Assign(Term::Value(source, w)) = v.op
                    && matches!(self.values[source].op, Op::Input)
                    && self.values[source]
                        .ty
                        .width()
                        .is_some_and(|bits| bits <= w.min(v.bits))
                {
                    p.names[id] = p.names[source].clone();
                    p.inline.insert(id);
                    continue;
                }
                if let Some(existing) = groups.get(&id).and_then(|key| declared.get(key)) {
                    p.names[id] = existing.clone();
                    continue;
                }
                p.names[id] = fresh(match &self.values[id].op {
                    Op::Assign(_) | Op::Call { .. }
                        if imported.contains_key(&id)
                            && p.local[id]
                            && !groups.contains_key(&id)
                            && !self.records.contains_key(&id)
                            && !callbacks.contains(&id) =>
                    {
                        imported[&id]
                    }
                    Op::Ordered(op) if op.kind == Access::Load => "loaded",
                    Op::Ordered(op) if op.kind == Access::Divide => "quotient",
                    Op::Ordered(_) => "previous",
                    Op::Call { .. } => "result",
                    Op::Projection { .. } if v.bits == 1 => "condition",
                    Op::Projection { .. } => "result_reg",
                    Op::Second { .. } => "result_hi",
                    Op::UnspecifiedResult => "unspecified_x0",
                    Op::Assign(_) if v.location == "sp" && frame => "stack_ptr",
                    Op::Assign(_) if v.location.starts_with("slot_") => "spill",
                    Op::Assign(_) if callbacks.contains(&id) => "callback",
                    Op::Assign(t) if t.loads() && self.records.contains_key(&id) => "child",
                    Op::Assign(t) if t.loads() => "loaded",
                    Op::Assign(_) if self.records.get(&id).is_some_and(|r| r.stride.is_some()) => {
                        "element"
                    }
                    Op::Assign(_) if v.location == "stored" => "stored",
                    Op::Assign(Term::Binary("+", _, _)) if p.uses[id] > 1 => "sum",
                    Op::Assign(Term::Binary("*", _, _)) if p.uses[id] > 1 => "product",
                    Op::Assign(Term::Binary("&", _, r)) if matches!(**r, Term::Const(_)) => {
                        "masked"
                    }
                    Op::Assign(Term::Binary("<<" | ">>" | "asr", ..)) => "shifted",
                    Op::Assign(Term::Binary("ror32" | "ror64" | "rol32" | "rol64", ..)) => {
                        "rotated"
                    }
                    Op::Assign(Term::Select(..)) if self.values[id].ty != Type::Bool => "selected",
                    _ if self.values[id].ty == Type::Bool => "condition",
                    _ => "value",
                });
                if let Some(key) = groups.get(&id) {
                    declared.insert(*key, p.names[id].clone());
                }
                // An exit can precede its sole defining predecessor in
                // address order. Publish cross-block constants now using
                // the same width rules as ordinary assignments.
                if !p.local[id]
                    && let Op::Assign(t @ Term::Const(_)) = &self.values[id].op
                    && self.values[id].location != "sp"
                {
                    p.assignment(id, t, &mut Vec::new());
                }
                if !p.local[id] && !p.inline.contains(&id) {
                    writeln!(s, "    {};", p.declaration(id)).unwrap();
                }
            }
        }
        let mut regions = BTreeMap::new();
        let mut edge_calls = Vec::new();
        let mut stores = BTreeMap::new();
        let stack = |site: &CallInputs, path, stores: &BTreeMap<(u64, u64), String>| {
            site.stack_arguments
                .iter()
                .filter(|a| a.predecessor == path)
                .map(|a| {
                    Some(format!(
                        "{}({})",
                        a.inferred_type,
                        stores.get(&(a.store, a.offset))?
                    ))
                })
                .collect::<Option<Vec<_>>>()
        };
        for b in &self.blocks {
            let mut lines = vec![];
            if omitted.contains(&b.address) {
                continue;
            }
            let pairs = p.paired_stores(b);
            let mut emitted_return = false;
            let returned_call = p.returned_call(b);
            let mut stored_call = None;
            let mut return_note = String::new();
            // A verified table lookup with no data uses is represented by
            // its ordered case list. Keep all other memory reads visible.
            for (pos, &id) in b.steps.iter().enumerate() {
                let v = &self.values[id];
                if p.uses[id] == 0
                    && matches!(b.exit, Exit::Switch(..))
                    && matches!(&v.op,Op::Assign(t) if t.loads())
                    && let Ok(i) = graph.blocks.binary_search_by_key(&b.address, |b| b.address)
                    && graph.blocks[i]
                        .instructions
                        .iter()
                        .rev()
                        .nth(2)
                        .is_some_and(|i| i.address == v.address)
                {
                    continue;
                }
                if p.inline.contains(&id) {
                    continue;
                }
                if matches!(b.exit,Exit::Return(x) if x==id)
                    && b.steps.last() == Some(&id)
                    && let Some(body) = p.select_switch(id)
                {
                    lines.extend(body);
                    emitted_return = true;
                    continue;
                }
                match &v.op {
                    Op::Ordered(op) => {
                        let call = op.format(|a| p.term(a));
                        if p.uses[id] == 0 {
                            lines.push(format!("{call};"));
                        } else if !p.local[id] {
                            lines.push(format!("{} = {call};", p.names[id]));
                        } else {
                            lines.push(format!("{} {} = {call};", v.ty, p.names[id]));
                        }
                    }
                    Op::Assign(t) => {
                        let before = lines.len();
                        p.assignment(id, t, &mut lines);
                        // A long expression can force an intermediate back
                        // into a declaration. Keep the PC on the call line.
                        if !return_note.is_empty() && lines.len() > before {
                            lines.last_mut()?.push_str(&return_note);
                            return_note.clear();
                        }
                    }
                    Op::Outgoing { offset, value } => {
                        stores.insert((v.address, *offset), p.term(value));
                    }
                    Op::Store { address, value } => {
                        if pairs.contains(&pos) {
                            continue;
                        }
                        if pairs.contains(&(pos + 1)) {
                            let Op::Store {
                                value: second,
                                address: next,
                            } = &self.values[b.steps[pos + 1]].op
                            else {
                                unreachable!()
                            };
                            if let (Some(lhs), Some(rhs)) =
                                (p.place(address, v.bits), p.place(next, v.bits))
                            {
                                lines.push(format!(
                                    "({lhs}, {rhs}) = ({}, {});",
                                    p.term(value),
                                    p.term(second)
                                ));
                            } else {
                                lines.push(format!(
                                    "store_pair{}({}, {}, {});",
                                    v.bits,
                                    p.term(address),
                                    p.term(value),
                                    p.term(second)
                                ));
                            }
                            continue;
                        }
                        let rhs = p.term(value);
                        if let Some(lhs) = p.place(address, v.bits) {
                            if let Some(update) = p.compound(address, value, v.bits) {
                                lines.push(format!("{lhs} {update};"));
                                continue;
                            }
                            let fits = match value {
                                Term::Value(x, w) => {
                                    *w <= v.bits
                                        || self.values[*x]
                                            .ty
                                            .width()
                                            .unwrap_or(self.values[*x].bits)
                                            <= v.bits
                                }
                                Term::Const(n) => {
                                    *n >= 0 && (v.bits >= 64 || (*n as u64) < (1u64 << v.bits))
                                }
                                _ => false,
                            };
                            let rhs = if v.bits < 64 && !fits {
                                format!("u{}({rhs})", v.bits)
                            } else {
                                rhs
                            };
                            lines.push(format!("{lhs} = {rhs};"));
                        } else {
                            lines.push(format!("store{}({}, {rhs});", v.bits, p.term(address)));
                        }
                        if let Some(pc) = stored_call.take() {
                            lines.last_mut()?.push_str(&format!(" /* {pc:#x} */"));
                        }
                    }
                    Op::Projection { .. } | Op::Second { .. } => continue,
                    Op::UnspecifiedResult => {
                        let decl = if p.local[id] { "bits64 " } else { "" };
                        lines.push(format!(
                            "{decl}{} = unknown_after_call(x0); /* {:#x} */",
                            p.names[id], v.address
                        ));
                    }
                    Op::Call {
                        output,
                        target,
                        indirect,
                        tlv,
                        arguments,
                        possible,
                        partial,
                        inferred,
                        tail,
                    } => {
                        let site = arguments::at(calls, v.address)?;
                        if p.uses[id] > 0 && site.convention == ReturnConvention::Indirect {
                            return None;
                        }
                        if p.uses[id] > 0
                            && site
                                .prototype
                                .as_ref()
                                .is_some_and(|s| s.result == Type::Void)
                        {
                            return None;
                        }
                        let inputs = site.arguments.as_deref().unwrap_or_default();
                        if inputs.len() + site.machine_inputs.len() != arguments.len()
                            || site.possible.len() != possible.len()
                            || *partial != site.partial
                        {
                            return None;
                        }
                        if !possible.is_empty() && site.branch_literals.is_empty() {
                            let setup = site
                                .possible
                                .iter()
                                .zip(possible)
                                .filter(|(a, _)| !site.inline_hint(a.register))
                                .map(|(arg, &x)| format!("{} = {}", arg.register, p.names[x]))
                                .collect::<Vec<_>>()
                                .join(", ");
                            if !setup.is_empty() {
                                lines.push(format!("/* possible inputs: {setup} */"));
                            }
                        }
                        let args = arguments::positioned(
                            session.abi,
                            arguments.iter().zip(inputs).map(|(&x, arg)| {
                                (arg.register, {
                                    let value = arg
                                        .literal
                                        .as_ref()
                                        .map_or_else(|| p.names[x].clone(), |s| s.quoted());
                                    if let Some(t) = target
                                        && indirect.is_none()
                                        && !*inferred
                                        && let Some(b) =
                                            reviewed.get(&(*t, arg.register.to_string()))
                                    {
                                        if value == b.name {
                                            value
                                        } else {
                                            format!("{}: {value}", b.name)
                                        }
                                    } else {
                                        value
                                    }
                                })
                            }),
                            false,
                        )
                        .chain(
                            site.possible
                                .iter()
                                .zip(possible)
                                .filter(|(a, _)| site.inline_hint(a.register))
                                .map(|(a, &x)| {
                                    let value = a
                                        .literal
                                        .as_ref()
                                        .map_or_else(|| p.names[x].clone(), |s| s.quoted());
                                    format!("{}? = {value}", a.register)
                                }),
                        )
                        .chain(
                            site.machine_inputs
                                .iter()
                                .zip(&arguments[inputs.len()..])
                                .map(|(r, &id)| format!("caller_{r} = {}", p.names[id])),
                        )
                        .chain(output.iter().map(|&id| format!("out = {}", p.names[id])))
                        .chain(stack(site, None, &stores)?)
                        .chain(site.partial.then(|| "...".to_owned()))
                        .collect::<Vec<_>>()
                        .join(", ");
                        if let Some(note) = site.candidate_note() {
                            lines.push(note);
                        }
                        let label = match (target, indirect) {
                            (Some(t), None) => session.function(*t).name.escape_debug().to_string(),
                            (None, Some(x)) => format!("(*{})", p.names[*x]),
                            _ => return None,
                        };
                        if let Some(
                            note @ (crate::callers::FORWARDED
                            | crate::callers::BOUNDARY
                            | crate::callers::SLICE
                            | crate::callers::DISPATCH
                            | crate::render::dependencies::SPILLED
                            | crate::render::dependencies::CALLBACK
                            | crate::render::dependencies::WIDE
                            | crate::render::dependencies::TABLE
                            | crate::render::TABLE_PAIR
                            | crate::render::dependencies::REPLAY
                            | crate::render::dependencies::METHOD
                            | crate::render::dependencies::INFERRED),
                        ) = site.site_evidence
                        {
                            lines.push(format!("/* {note} */"));
                        }
                        if site.split_guard {
                            lines.push(
                                "/* second result used only when the first is neither 0 nor -1 */"
                                    .into(),
                            );
                        } else if site.zero_payload {
                            lines
                                .push("/* second result inferred when the first is zero */".into());
                        } else if site.guarded_second {
                            lines.push(
                                "/* second result inferred when the first is nonzero */".into(),
                            );
                        }
                        if let Some(off) = site.table_offset {
                            lines.push(format!("/* dispatch slot {} (+{off:#x}) */", off / 8));
                        }
                        // An immediately stored scalar result has exactly one
                        // unconditional consumer. Keep the call PC on the store.
                        let store = !frame
                            && !pairs.contains(&(pos + 2))
                            && p.local[id]
                            && p.uses[id] == 1
                            && b.steps.get(pos + 1).is_some_and(|&next| {
                                matches!(
                                &self.values[next].op,Op::Store{address,value:Term::Value(src,_)}
                                if *src==id && !address.loads())
                            });
                        let predicate = p.local[id]
                            && p.uses[id] == 1
                            && b.steps.last() == Some(&id)
                            && expressions::tests_value(&b.exit, id);
                        if (returned_call == Some(id) || store || predicate)
                            && (target.is_some() != indirect.is_some())
                            && output.is_none()
                            && !*partial
                            && !*tlv
                            && !*inferred
                            && !*tail
                            && site.convention.scalar()
                            && site.branch_literals.is_empty()
                            && site.machine_outputs.is_empty()
                            && !seconds.contains_key(&id)
                            && label.len() + args.len() <= if predicate { 100 } else { 64 }
                        {
                            p.names[id] = format!("{label}({args})");
                            if predicate {
                                p.names[id].push_str(&format!(" /* {:#x} */", v.address));
                            } else if store {
                                stored_call = Some(v.address);
                            } else {
                                return_note = format!(" /* {:#x} */", v.address);
                            }
                            continue;
                        }
                        let lhs = if !site.machine_outputs.is_empty() {
                            let names = site
                                .machine_outputs
                                .iter()
                                .map(|r| {
                                    projections
                                        .get(&(id, r.as_str()))
                                        .map_or("_", |&x| p.names[x].as_str())
                                })
                                .collect::<Vec<_>>();
                            if names.iter().all(|&n| n == "_") {
                                String::new()
                            } else {
                                format!("({}) = ", names.join(", "))
                            }
                        } else if matches!(b.exit,Exit::Return(r) if r==id)
                            && p.local[id]
                            && p.uses[id] == 1
                            && b.steps.last() == Some(&id)
                            && site.branch_literals.is_empty()
                            && !*partial
                            && output.is_none()
                            && !seconds.contains_key(&id)
                            && !matches!(site.convention, ReturnConvention::Pair { .. })
                        {
                            emitted_return = true;
                            "return ".to_owned()
                        } else if let Some(&second) = seconds.get(&id) {
                            format!("({}, {}) = ", p.names[id], p.names[second])
                        } else if p.uses[id] > 0
                            && matches!(site.convention, ReturnConvention::Pair { .. })
                        {
                            format!("({}, _) = ", p.names[id])
                        } else if !p.local[id] {
                            format!("{} = ", p.names[id])
                        } else if p.uses[id] > 0 {
                            format!("{} = ", p.declaration(id))
                        } else {
                            String::new()
                        };
                        if !site.branch_literals.is_empty() {
                            for &pred in site.branch_literals.keys() {
                                // This call executes on either edge before the
                                // join's parallel copies. Read each tentative
                                // input from that edge, never its future phi.
                                let setup = site
                                    .possible
                                    .iter()
                                    .zip(possible)
                                    .map(|(arg, &x)| {
                                        let value = if b.phis.contains(&x) {
                                            let Op::Phi(edges) = &self.values[x].op else {
                                                return None;
                                            };
                                            edges
                                                .iter()
                                                .find(|e| e.predecessor == Some(pred))?
                                                .value
                                        } else {
                                            x
                                        };
                                        Some((arg.register, value))
                                    })
                                    .collect::<Option<Vec<_>>>()?;
                                edge_calls.push((pred, site, format!("{lhs}{label}"), setup));
                            }
                            continue;
                        }
                        lines.push(format!(
                            "{lhs}{label}({args}); /* {}{}{:#x} */",
                            if *tlv {
                                "thread local "
                            } else if *inferred {
                                "inferred "
                            } else {
                                ""
                            },
                            if matches!(b.exit, Exit::NoReturn) && b.steps.last() == Some(&id) {
                                "noreturn "
                            } else if *tail {
                                "tail "
                            } else {
                                ""
                            },
                            v.address
                        ));
                    }
                    _ => return None,
                }
            }
            let exit = returned.get(&b.address).copied().map(Exit::Return);
            let exit = match exit.as_ref().unwrap_or(&b.exit) {
                Exit::Machine(fields) => {
                    let args = fields
                        .iter()
                        .map(|(r, id)| {
                            let label = match r.as_str() {
                                "flag_==" => "zero",
                                "flag_!=" => "not_zero",
                                "flag_u>=" => "carry",
                                "flag_u<" => "not_carry",
                                _ if r.starts_with("flag_") => "condition",
                                _ => r,
                            };
                            format!("{label}: {}", p.names[*id])
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    lines.push(format!("return ({args});"));
                    Out::Done
                }
                Exit::NoPayload => {
                    lines.push("return (0, _); /* callers skip the second word */".into());
                    Out::Done
                }
                Exit::Pair(a, b) => {
                    lines.push(format!("return ({}, {});", p.names[*a], p.names[*b]));
                    Out::Done
                }
                Exit::Return(id) => {
                    if !emitted_return {
                        let text = &p.names[*id];
                        let rhs = if matches!(self.values[*id].op, Op::Assign(Term::Binary(..))) {
                            expressions::ungroup(text)
                        } else {
                            text
                        };
                        lines.push(format!("return {rhs};{return_note}"));
                    }
                    Out::Done
                }
                Exit::Indirect {
                    pc,
                    target,
                    register,
                    writes,
                } => {
                    let head = format!("indirect_jump({register} = {})", p.names[*target]);
                    let state = writes
                        .iter()
                        .map(|(r, id)| format!("{r} = {}", p.names[*id]))
                        .collect::<Vec<_>>();
                    if state.is_empty() {
                        lines.push(format!("{head}; /* {pc:#x} */"));
                    } else if state.len() > 1
                        && head.len() + state.iter().map(String::len).sum::<usize>() > 80
                    {
                        lines.push(format!("{head} with ("));
                        let mut row = String::new();
                        for (i, item) in state.iter().enumerate() {
                            if !row.is_empty() && row.len() + item.len() > 80 {
                                lines.push(format!("    {row}"));
                                row.clear();
                            }
                            if !row.is_empty() {
                                row.push(' ');
                            }
                            row.push_str(item);
                            if i + 1 < state.len() {
                                row.push(',');
                            }
                        }
                        lines.push(format!("    {row}"));
                        lines.push(format!("); /* {pc:#x} */"));
                    } else {
                        lines.push(format!("{head} with ({}); /* {pc:#x} */", state.join(", ")));
                    }
                    Out::Done
                }
                Exit::Trap(text) => {
                    lines.push(format!("trap({text:?});"));
                    Out::Done
                }
                Exit::NoReturn => Out::Done,
                Exit::Void => {
                    lines.push("return;".into());
                    Out::Done
                }
                Exit::Switch(t, dests) => Out::Switch(p.term(t), dests.clone()),
                Exit::Jump(t) => Out::Next(*t),
                Exit::Branch(c, t, f) => Out::Branch(p.term(c), *t, *f),
            };
            regions.insert(b.address, Region { lines, exit });
        }
        for (pred, site, label, setup) in edge_calls {
            if !setup.is_empty() {
                let text = setup
                    .iter()
                    .map(|(reg, x)| format!("{reg} = {}", p.names[*x]))
                    .collect::<Vec<_>>()
                    .join(", ");
                regions
                    .get_mut(&pred)?
                    .lines
                    .push(format!("/* possible inputs: {text} */"));
            }
            let args = site.format_branch(
                session.abi,
                pred,
                stack(site, Some(pred), &stores)?.into_iter(),
            );
            let line = format!("{label}({args}); /* via {pred:#x} {:#x} */", site.address);
            regions.get_mut(&pred)?.lines.push(line);
        }
        // Edge-local parallel copies prevent swaps and loop latches from
        // observing partially updated values. Split conditional edges.
        if let Some(line) = p.copies(&self.blocks[0], None) {
            writeln!(s, "    {line}").unwrap();
        }
        let mut key = u64::MAX;
        let mut synthetic = BTreeSet::new();
        for b in &self.blocks {
            let from = b.address;
            let mut edge = |dest: u64| -> Option<u64> {
                let to = &self.blocks[self
                    .blocks
                    .binary_search_by_key(&dest, |x| x.address)
                    .ok()?];
                if let Some(&x) = edge_returns.get(&(from, dest)) {
                    while regions.contains_key(&key) {
                        key = key.checked_sub(1)?;
                    }
                    synthetic.insert(key);
                    regions.insert(
                        key,
                        Region {
                            lines: vec![format!("return {};", p.names[x])],
                            exit: Out::Done,
                        },
                    );
                    return Some(key);
                }
                let Some(line) = p.copies(to, Some(from)) else {
                    return Some(dest);
                };
                if from == dest
                    && let Some(test) = p.post_test(b)
                {
                    let r = regions.get_mut(&from)?;
                    let Out::Branch(cond, _, _) = &mut r.exit else {
                        return None;
                    };
                    *cond = test;
                    r.lines.push(line);
                    return Some(dest);
                }
                if matches!(b.exit, Exit::Jump(_)) {
                    regions.get_mut(&from)?.lines.push(line);
                    return Some(dest);
                }
                while regions.contains_key(&key) {
                    key = key.checked_sub(1)?;
                }
                synthetic.insert(key);
                regions.insert(
                    key,
                    Region {
                        lines: vec![line],
                        exit: Out::Next(dest),
                    },
                );
                Some(key)
            };
            match b.exit {
                Exit::Switch(_, ref targets) => {
                    let mut mapped = BTreeMap::new();
                    for &dest in targets {
                        if let std::collections::btree_map::Entry::Vacant(slot) = mapped.entry(dest)
                        {
                            slot.insert(edge(dest)?);
                        }
                    }
                    if let Out::Switch(_, list) = &mut regions.get_mut(&from)?.exit {
                        for addr in list {
                            *addr = mapped[addr];
                        }
                    }
                }
                Exit::Jump(t) => {
                    edge(t)?;
                }
                Exit::Branch(_, t, f) => {
                    let (a, z) = (edge(t)?, edge(f)?);
                    if let Out::Branch(_, x, y) = &mut regions.get_mut(&from)?.exit {
                        *x = a;
                        *y = z;
                    }
                }
                _ => {}
            }
        }
        if !table_keys.is_empty() {
            p.guarded_tables(&mut regions, root);
        }
        let original = p.masked_switches(&mut regions, root);
        let layout = |text: &mut String, graph: &mut BTreeMap<u64, Region>| {
            p.branch_switches(graph, root);
            structure::emit_with_edges(text, root, graph, &synthetic);
        };
        let body = s.len();
        layout(&mut s, &mut regions);
        // A switch with several shared continuations can impede loop folding.
        // Compare complete layouts only when a tree was actually replaced.
        if let Some(mut branches) = original {
            let jumps = s[body..].matches("goto ").count();
            if jumps > 0 {
                let mut alternative = String::new();
                layout(&mut alternative, &mut branches);
                // Preserve a recovered switch when expanding it to a chain
                // would save only a handful of jumps.
                let lost = s[body..]
                    .matches("switch (")
                    .count()
                    .saturating_sub(alternative.matches("switch (").count());
                if alternative.matches("goto ").count() + lost * 4 < jumps {
                    s.truncate(body);
                    s.push_str(&alternative);
                }
            }
        }
        s.push_str("}\n");
        Some(s)
    }
}

impl Printer<'_> {
    /// Choose a typed view only for a complete set of aligned, uniform
    /// reads. The output buffer has one producer, cannot escape, and is
    /// immutable afterwards (checked by the stack pass). Never inline a
    /// discarded read or expose a pointer using scaled byte offsets.
    fn array_view(&mut self, base: Id, bytes: i64) -> Option<String> {
        let mut offsets = BTreeMap::new();
        let mut width = None;
        let mut producer = false;
        let [block] = self.s.blocks.as_slice() else {
            return None;
        };
        for &id in &block.steps {
            let v = &self.s.values[id];
            if let Op::Call {
                output: Some(x), ..
            } = v.op
                && x == base
            {
                if producer {
                    return None;
                }
                producer = true;
                continue;
            }
            let mut used = false;
            v.op.visit(&mut |x, _| used |= x == base);
            if !used {
                continue;
            }
            let Op::Assign(Term::Unary(load, addr)) = &v.op else {
                return None;
            };
            let bits = load.strip_prefix("load")?.parse::<i64>().ok()?;
            if !producer
                || !matches!(bits, 8 | 16 | 32 | 64 | 128)
                || *width.get_or_insert(bits) != bits
                || self.uses[id] != 1
            {
                return None;
            }
            let offset = match &**addr {
                Term::Value(x, 64) if *x == base => 0,
                Term::Binary("+", x, k) if **x == Term::Value(base, 64) => {
                    let Term::Const(n) = **k else { return None };
                    n
                }
                _ => return None,
            };
            if !(0..bytes).contains(&offset)
                || offset % (bits / 8) != 0
                || offsets.insert(offset, id).is_some()
            {
                return None;
            }
        }
        let bits = width?;
        let count = offsets.len() as i64;
        if count < 2 || count * (bits / 8) != bytes {
            return None;
        }
        for (index, id) in offsets.into_values().enumerate() {
            self.names[id] = format!("{}[{index}]", self.names[base]);
            self.inline.insert(id);
        }
        Some(format!("bits{bits} {}[{count}];", self.names[base]))
    }
}
