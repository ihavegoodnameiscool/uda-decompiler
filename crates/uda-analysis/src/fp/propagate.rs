//! Scalar register SSA. Number all writes before resolving reads, so a
//! backedge can refer to a definition we haven't translated yet. Never
//! discard a preserved SSE lane unless every consumer is scalar.
use super::*;
use crate::structure::{self, Exit, Region};
use std::collections::{BTreeMap, BTreeSet};

type Id = usize;
type Pc = u64;
type Slot = (Pc, u8);

#[derive(Default)]
struct Values {
    root: Pc,
    width: u8,
    prefix: &'static str,
    pred: BTreeMap<Pc, Vec<Pc>>,
    end: BTreeMap<Slot, Id>,
    start: BTreeMap<Slot, Id>,
    phi: BTreeMap<Id, (Pc, Vec<(Pc, Id)>)>,
    names: Vec<String>,
    alias: BTreeMap<Id, Id>,
    inputs: BTreeSet<u8>,
    defs: BTreeMap<Pc, Id>,
    uses: Vec<Vec<Pc>>,
    // A value used by a phi must be available even when the incoming
    // branch has a second successor.
    pinned: BTreeSet<Id>,
}

impl Values {
    fn new_id(&mut self, name: String) -> Id {
        self.names.push(name);
        self.uses.push(vec![]);
        self.names.len() - 1
    }
    fn reg(&self, r: &str) -> Option<u8> {
        r.strip_prefix(self.prefix)?
            .parse()
            .ok()
            .filter(|n| *n < 32)
    }
    fn incoming(&mut self, pc: Pc, r: u8) -> Option<Id> {
        if let Some(&id) = self.start.get(&(pc, r)) {
            return Some(id);
        }
        if pc == self.root {
            if r >= 8 {
                return None;
            }
            self.inputs.insert(r);
            let id = self.new_id(format!("input{r}"));
            self.start.insert((pc, r), id);
            return Some(id);
        }
        let preds = self.pred.get(&pc)?.clone();
        let id = self.new_id(String::new());
        self.start.insert((pc, r), id);
        let mut edges = vec![];
        for p in preds {
            let v = match self.end.get(&(p, r)) {
                Some(&v) => v,
                None => self.incoming(p, r)?,
            };
            edges.push((p, v));
        }
        // Defer trivial-phi elimination until backedges are complete.
        // Even a single-predecessor forwarding block can be part of a cycle.
        if let [(p, v)] = edges.as_slice()
            && *v != id
            && *p != pc
            && !self
                .phi
                .values()
                .any(|(_, args)| args.iter().any(|&(_, v)| v == id))
            && !self.start.iter().any(|(&k, &v)| k != (pc, r) && v == id)
        {
            self.start.insert((pc, r), *v);
            return Some(*v);
        }
        for &(p, v) in &edges {
            self.uses[v].push(p);
            self.pinned.insert(v);
        }
        self.phi.insert(id, (pc, edges));
        Some(id)
    }
    // Follow cycles of forwarding phis. A cycle with just one external
    // definition is loop-invariant, even when several latches feed it.
    fn simplify(&mut self) -> Option<()> {
        let mut budget = 131072usize;
        for &id in self.phi.keys() {
            let mut todo = vec![id];
            let mut seen = BTreeSet::new();
            let mut source = None;
            while let Some(v) = todo.pop() {
                budget = budget.checked_sub(1)?;
                if !seen.insert(v) {
                    continue;
                }
                if let Some((_, args)) = self.phi.get(&v) {
                    todo.extend(args.iter().map(|&(_, v)| v));
                } else if source.is_some_and(|prev| prev != v) {
                    source = None;
                    break;
                } else {
                    source = Some(v)
                }
            }
            if let Some(v) = source {
                self.alias.insert(id, v);
                self.pinned.insert(v);
            }
        }
        self.phi.retain(|id, _| !self.alias.contains_key(id));
        for (n, id) in self.phi.keys().enumerate() {
            self.names[*id] = format!("joined{}", n + 1);
        }
        Some(())
    }
    fn name(&self, v: Id) -> &str {
        &self.names[self.alias.get(&v).copied().unwrap_or(v)]
    }
    fn read(&mut self, pc: Pc, current: &BTreeMap<u8, Id>, r: u8) -> Option<Id> {
        let v = match current.get(&r) {
            Some(&id) => id,
            None => self.incoming(pc, r)?,
        };
        self.uses[v].push(pc);
        Some(v)
    }
    fn operand(&mut self, pc: Pc, current: &BTreeMap<u8, Id>, e: &Expr) -> Option<Term> {
        match e {
            Reg(r, w) if *w == self.width || (*w == 128 && self.prefix == "xmm") => {
                Some(Term::Ref(self.read(pc, current, self.reg(r)?)?))
            }
            Imm(n) => {
                let v = if self.width == 32 {
                    f32::from_bits(*n as u32) as f64
                } else {
                    f64::from_bits(*n as u64)
                };
                if !v.is_finite() {
                    return None;
                }
                let suffix = if self.width == 32 { "f" } else { "" };
                Some(Term::Literal(format!("{v:?}{suffix}")))
            }
            Unary(name, arg) => {
                let kind = name
                    .strip_prefix("fp_")?
                    .strip_suffix(&self.width.to_string())?;
                if kind == "merge"
                    && self.prefix == "xmm"
                    && let Binary("fp_args", _, value) = &**arg
                {
                    return self.operand(pc, current, value);
                }
                let arity = match kind {
                    "add" | "sub" | "mul" | "div" | "cmp" => 2,
                    "sqrt" | "abs" | "neg" | "ceil" | "floor" | "round" | "fix" => 1,
                    "fma" => 3,
                    _ => return None,
                };
                let mut args = vec![];
                let mut rest = &**arg;
                while let Binary("fp_args", a, b) = rest {
                    args.push(self.operand(pc, current, b)?);
                    rest = a;
                }
                args.push(self.operand(pc, current, rest)?);
                args.reverse();
                (args.len() == arity).then(|| Term::Op(kind.into(), args))
            }
            _ => None,
        }
    }
}

#[derive(Clone)]
enum Term {
    Ref(Id),
    Literal(String),
    Op(String, Vec<Term>),
}

impl Term {
    fn predicate(&self, reg: &str, cc: &str) -> Option<Self> {
        let Self::Op(kind, _) = self else {
            return None;
        };
        if kind != "cmp" {
            return None;
        }
        self.outcomes(super::mask(reg, cc)?)
    }
    fn outcomes(&self, mask: u32) -> Option<Self> {
        let Self::Op(_, args) = self else { return None };
        let op = match mask {
            1 => "<",
            2 => "==",
            3 => "<=",
            4 => ">",
            5 => "lg",
            6 => ">=",
            7 => "ordered",
            8 => "unordered",
            9 => "!>=",
            10 => "!lg",
            11 => "!>",
            12 => "!<=",
            13 => "!=",
            14 => "!<",
            0 => return Some(Self::Literal("false".into())),
            15 => return Some(Self::Literal("true".into())),
            _ => return None,
        };
        Some(Self::Op(op.into(), args.clone()))
    }
    fn print(&self, s: &Values) -> String {
        match self {
            Self::Ref(i) => s.name(*i).into(),
            Self::Literal(v) => v.clone(),
            Self::Op(name, args) => {
                let a = args.iter().map(|v| v.print(s)).collect::<Vec<_>>();
                let suffix = if s.width == 32 { "f" } else { "" };
                match name.as_str() {
                    "add" | "sub" | "mul" | "div" => {
                        let sign = match name.as_str() {
                            "add" => "+",
                            "sub" => "-",
                            "mul" => "*",
                            _ => "/",
                        };
                        format!("({} {sign} {})", a[0], a[1])
                    }
                    "neg" => format!("(-{})", a[0]),
                    "select" => format!("({} ? {} : {})", a[0], a[1], a[2]),
                    "sqrt" | "abs" | "ceil" | "floor" | "round" | "fix" | "fma" => {
                        let op = match name.as_str() {
                            "fix" => "trunc",
                            "abs" => "fabs",
                            n => n,
                        };
                        format!("fp_scalar_{op}{suffix}({})", a.join(", "))
                    }
                    _ => {
                        let op = name.trim_start_matches('!');
                        let v = match op {
                            "ordered" | "unordered" => format!(
                                "{}fp_scalar_isunordered({}, {})",
                                if op == "ordered" { "!" } else { "" },
                                a[0],
                                a[1]
                            ),
                            "lg" => format!("fp_scalar_islessgreater({}, {})", a[0], a[1]),
                            _ => format!(
                                "{} {} {}",
                                a[0],
                                if name == "!=" { "!=" } else { op },
                                a[1]
                            ),
                        };
                        if name.starts_with('!') && name != "!=" {
                            format!("!({v})")
                        } else {
                            v
                        }
                    }
                }
            }
        }
    }
}

// Two branch instructions can inspect different bits of the same
// comparison (e.g. unordered, then not equal). Track the four possible
// outcomes along the actual edges. Only bypass private, effect-free
// tests and only if the final graph still has two destinations.
pub(crate) struct FlagEdges<'a> {
    private: BTreeMap<Pc, &'a Inst>,
    consumed: BTreeSet<Pc>,
}
impl<'a> FlagEdges<'a> {
    pub(crate) fn new(blocks: &'a [crate::Block], entry: Pc) -> Self {
        let mut seen = BTreeSet::from([entry]);
        let mut shared = BTreeSet::from([entry]);
        for pc in blocks.iter().flat_map(|b| &b.successors) {
            if !seen.insert(*pc) {
                shared.insert(*pc);
            }
        }
        let private = blocks
            .iter()
            .filter_map(|b| {
                let [i] = b.instructions.as_slice() else {
                    return None;
                };
                (seen.contains(&b.address)
                    && !shared.contains(&b.address)
                    && i.effects.is_empty()
                    && matches!(i.flow, Flow::If(Condition(_), _)))
                .then_some((b.address, i))
            })
            .collect();
        Self {
            private,
            consumed: BTreeSet::new(),
        }
    }
    fn chain(&self, reg: &str, mut bits: u32, mut yes: Pc, mut no: Pc) -> (u32, Pc, Pc, Vec<Pc>) {
        let mut skipped = Vec::new();
        while skipped.len() < 8 && yes != no {
            let mut step = None;
            for (pc, common, in_yes) in [(yes, no, true), (no, yes, false)] {
                let Some(i) = self.private.get(&pc) else {
                    continue;
                };
                let Flow::If(Condition(cc), t) = i.flow else {
                    continue;
                };
                let Some(m) = super::mask(reg, cc) else {
                    continue;
                };
                let (dest, keep) = if t == common {
                    (i.next, 15 ^ m)
                } else if i.next == common {
                    (t, m)
                } else {
                    continue;
                };
                if dest == common || dest == pc || skipped.contains(&dest) {
                    continue;
                }
                let new = if in_yes {
                    bits & keep
                } else {
                    bits | (15 ^ keep)
                };
                if (1..15).contains(&new) {
                    step = Some((
                        pc,
                        new,
                        if in_yes { dest } else { yes },
                        if in_yes { no } else { dest },
                    ));
                    break;
                }
            }
            let Some((pc, next, t, f)) = step else { break };
            skipped.push(pc);
            (bits, yes, no) = (next, t, f);
        }
        (bits, yes, no, skipped)
    }
    pub(crate) fn finish(self, bodies: &mut BTreeMap<Pc, Region>) {
        for pc in self.consumed {
            bodies.remove(&pc);
        }
    }

    // A single immediately consuming branch needs no four-way flags
    // temporary. Restrict this to adjacent instructions, with each operand
    // evaluated once and no intervening mutation.
    pub(crate) fn direct_branch(
        &mut self,
        yes: Pc,
        no: Pc,
        lines: &mut Vec<String>,
        i: &Inst,
        cc: &str,
        render: impl Fn(&Expr) -> String,
    ) -> Option<Exit> {
        let [
            Effect::Set(r, _, Unary(op, args)),
            Effect::Compare(Reg(source, _), Imm(0), _),
        ] = i.effects.as_slice()
        else {
            return None;
        };
        if r != source
            || !matches!(r.as_str(), "arm_fpcc" | "x86_fpcc")
            || !matches!(super::mask(r, cc)?, 1..=14)
        {
            return None;
        }
        let w = match op.as_str() {
            "fp_cmp32" => 32,
            "fp_cmp64" => 64,
            _ => return None,
        };
        let Binary("fp_args", x, y) = &**args else {
            return None;
        };
        let scalar = |v: &Expr| {
            Term::Literal(if *v == Imm(0) {
                if w == 32 { "0.0f".into() } else { "0.0".into() }
            } else {
                format!("fp_value{w}({})", render(v))
            })
        };
        let term = Term::Op("cmp".into(), vec![scalar(x), scalar(y)]);
        let assignment = format!("{r} = {op}({}, {});", render(x), render(y));
        if lines.last() != Some(&assignment) {
            return None;
        }
        let (mask, t, f, skipped) = self.chain(r, super::mask(r, cc)?, yes, no);
        let test = term.outcomes(mask)?.print(&Values::default());
        lines.pop();
        self.consumed.extend(skipped);
        Some(Exit::Branch(test, t, f))
    }
}

enum End {
    Ret(Id),
    Branch(Term, Pc, Pc),
    Next(Pc),
}

pub(crate) fn render(g: &Graph, abi: Abi, name: &str) -> Option<(String, Vec<String>)> {
    build(g, abi, name, false)
}

pub(crate) fn listing(g: &Graph, abi: Abi) -> Option<String> {
    // FloatingSsa with a tail call can only be selected after
    // validating the corresponding import and the two return paths.
    let math = (!g.calls.is_empty())
        .then(|| super::math_tail::recognize(g, abi))
        .flatten();
    build(math.as_ref().map_or(g, |root| &root.graph), abi, "", true).map(|v| v.0)
}

fn build(g: &Graph, abi: Abi, name: &str, dump: bool) -> Option<(String, Vec<String>)> {
    if !g.calls.is_empty() || !g.warnings.is_empty() || g.blocks.len() > 96 || g.count() > 512 {
        return None;
    }
    let mut s = Values {
        root: g.function.address,
        prefix: match abi {
            Abi::Arm64 => "v",
            Abi::SysV => "xmm",
            _ => return None,
        },
        ..Values::default()
    };
    let mut results = false;
    for b in &g.blocks {
        for &to in &b.successors {
            if to == s.root {
                return None;
            }
            s.pred.entry(to).or_default().push(b.address);
        }
        for i in &b.instructions {
            match i.effects.as_slice() {
                [] => {}
                [Effect::Set(r, w, v)] => {
                    let n = s.reg(r)?;
                    let width = if s.prefix == "xmm" {
                        match v {
                            Unary(op, _) if op == "fp_merge32" => 32,
                            Unary(op, _) if op == "fp_merge64" => 64,
                            _ => return None,
                        }
                    } else {
                        *w
                    };
                    if !matches!(width, 32 | 64) || (s.width != 0 && width != s.width) {
                        return None;
                    }
                    s.width = width;
                    results |= n == 0;
                    let id = s.new_id(format!("value{}", s.defs.len() + 1));
                    s.defs.insert(i.address, id);
                    s.end.insert((b.address, n), id);
                }
                [Effect::Set(r, _, _), Effect::Compare(Reg(c, _), Imm(0), _)]
                    if r == c && matches!(r.as_str(), "arm_fpcc" | "x86_fpcc") => {}
                _ => return None,
            }
        }
    }
    if !results {
        return None;
    }
    let mut blocks = vec![];
    for b in &g.blocks {
        let pc = b.address;
        let mut current = BTreeMap::new();
        let mut defs = vec![];
        let mut flags = None;
        for i in &b.instructions {
            if let Some(Effect::Set(r, _, v)) = i.effects.first() {
                if r.ends_with("_fpcc") {
                    flags = Some((r, s.operand(pc, &current, v)?));
                    continue;
                }
                let rhs = if let Select(cond, x, y) = v {
                    let Condition(cc) = &**cond else { return None };
                    let (reg, test) = flags.take()?;
                    Term::Op(
                        "select".into(),
                        vec![
                            test.predicate(reg, cc)?,
                            s.operand(pc, &current, x)?,
                            s.operand(pc, &current, y)?,
                        ],
                    )
                } else {
                    s.operand(pc, &current, v)?
                };
                let id = s.defs[&i.address];
                defs.push((id, rhs));
                current.insert(s.reg(r)?, id);
            }
        }
        let last = b.instructions.last()?;
        let end = match &last.flow {
            Flow::Return => End::Ret(s.read(pc, &current, 0)?),
            Flow::Jump(t) => End::Next(*t),
            Flow::Next => End::Next(last.next),
            Flow::If(Condition(cc), t) => {
                let (reg, test) = flags?;
                End::Branch(test.predicate(reg, cc)?, *t, last.next)
            }
            _ => return None,
        };
        blocks.push((pc, defs, end));
    }
    s.simplify()?;
    let inputs = s
        .inputs
        .iter()
        .map(|n| format!("{}{n}", s.prefix))
        .collect();
    let w = s.width;
    let mut args = vec![];
    for &n in &s.inputs {
        if n as usize != args.len() {
            return None;
        }
        args.push(format!("f{w} input{n}"))
    }
    // Address order need not match dominance order. A constant in a
    // higher-address predecessor may be read by an earlier return block.
    for (_, defs, _) in &blocks {
        for (id, rhs) in defs {
            if let Term::Literal(value) = rhs {
                s.names[*id] = value.clone();
            }
        }
    }
    if dump {
        use std::fmt::Write;
        let mut out = format!("scalar SSA f{w} ({})\n", args.join(", "));
        for (pc, defs, end) in &blocks {
            writeln!(out, "block {pc:#x}").ok()?;
            for (&id, (_, edges)) in s.phi.iter().filter(|(_, (to, _))| to == pc) {
                let incoming = edges
                    .iter()
                    .map(|&(from, v)| format!("{from:#x}: {}", s.name(v)))
                    .collect::<Vec<_>>();
                writeln!(out, "  {} = phi({})", s.name(id), incoming.join(", ")).ok()?;
            }
            for (id, rhs) in defs {
                if !matches!(rhs, Term::Literal(_)) {
                    writeln!(out, "  {} = {}", s.name(*id), rhs.print(&s)).ok()?;
                }
            }
            match end {
                End::Next(t) => writeln!(out, "  jump {t:#x}"),
                End::Branch(test, t, f) => {
                    writeln!(out, "  branch {} -> {t:#x}, {f:#x}", test.print(&s))
                }
                End::Ret(v) => writeln!(out, "  return {}", s.name(*v)),
            }
            .ok()?;
        }
        return Some((out, inputs));
    }
    let mut text = format!("f{w} {name}({}) {{\n", args.join(", "));
    let mut regions = BTreeMap::new();
    for (pc, defs, end) in blocks {
        let mut lines = vec![];
        for (id, rhs) in defs {
            let value = rhs.print(&s);
            if (matches!(rhs, Term::Literal(_))
                || s.uses[id] == [pc]
                    && (!s.pinned.contains(&id)
                        || matches!(end, End::Next(_)) && !s.alias.values().any(|v| *v == id)))
                && value.len() <= 100
            {
                s.names[id] = value;
            } else if !s.uses[id].is_empty() {
                text.push_str(&format!("    f{w} {};\n", s.names[id]));
                lines.push(format!("{} = {value};", s.names[id]));
            }
        }
        let exit = match end {
            End::Next(t) => Exit::Next(t),
            End::Branch(test, t, f) => Exit::Branch(test.print(&s), t, f),
            End::Ret(v) => {
                lines.push(format!("return {};", s.name(v)));
                Exit::Done
            }
        };
        regions.insert(pc, Region { lines, exit });
    }
    let mut copies = BTreeMap::<(Pc, Pc), Vec<(Id, Id)>>::new();
    for (&id, (to, edges)) in &s.phi {
        text.push_str(&format!("    f{w} {};\n", s.names[id]));
        for &(from, v) in edges {
            if v != id {
                copies.entry((from, *to)).or_default().push((id, v));
            }
        }
    }
    let mut synthetic = BTreeSet::new();
    let mut next = Pc::MAX;
    for ((from, to), pairs) in copies {
        while regions.contains_key(&next) {
            next = next.checked_sub(1)?
        }
        let exit = regions.get_mut(&from)?;
        let redirect = |t: &mut Pc| {
            if *t == to {
                *t = next;
            }
        };
        match &mut exit.exit {
            Exit::Next(t) => redirect(t),
            Exit::Branch(_, t, f) => {
                redirect(t);
                redirect(f);
            }
            _ => return None,
        }
        let (lhs, rhs): (Vec<_>, Vec<_>) = pairs
            .iter()
            .map(|&(a, b)| (s.names[a].as_str(), s.name(b)))
            .unzip();
        let line = if pairs.len() == 1 {
            format!("{} = {};", lhs[0], rhs[0])
        } else {
            format!("({}) = ({});", lhs.join(", "), rhs.join(", "))
        };
        regions.insert(
            next,
            Region {
                lines: vec![line],
                exit: Exit::Next(to),
            },
        );
        synthetic.insert(next);
    }
    structure::emit_with_edges(&mut text, s.root, &mut regions, &synthetic);
    text.push_str("}\n");
    Some((text, inputs))
}

#[cfg(test)]
mod branch_tests {
    use super::*;
    use crate::Block;
    fn edge(pc: Pc, cc: &'static str, t: Pc, f: Pc) -> Block {
        let mut i = Inst::new(pc, 1, "conditional".into()).unwrap();
        i.flow = Flow::If(Condition(cc), t);
        i.next = f;
        Block {
            address: pc,
            instructions: vec![i],
            successors: vec![t, f],
        }
    }
    #[test]
    fn unordered_and_not_equal_use_one_comparison() {
        let blocks = [edge(1, "parity", 4, 2), edge(2, "!=", 4, 3)];
        let mut edges = FlagEdges::new(&blocks, 1);
        let mut cmp = Inst::new(0, 1, "ucomiss".into()).unwrap();
        super::super::compare(
            &mut cmp,
            false,
            32,
            Reg("xmm0".into(), 32),
            Reg("xmm1".into(), 32),
        );
        let mut lines = vec!["x86_fpcc = fp_cmp32(xmm0, xmm1);".to_owned()];
        let branch = edges
            .direct_branch(4, 2, &mut lines, &cmp, "parity", |v| match v {
                Reg(name, _) => name.clone(),
                _ => panic!(),
            })
            .unwrap();
        assert!(matches!(branch,Exit::Branch(s,4,3) if s=="fp_value32(xmm0) != fp_value32(xmm1)"));
        assert!(lines.is_empty());
        assert_eq!(edges.consumed, BTreeSet::from([2]));
    }
    #[test]
    fn outcome_masks_follow_both_polarities() {
        for reg in ["arm_fpcc", "x86_fpcc"] {
            for cc in ["==", "!=", "u>", "u<", "u>=", "u<="] {
                let m = super::super::mask(reg, cc).unwrap();
                for (yes, no) in [(2, 4), (4, 2)] {
                    for (t, f) in [(4, 3), (3, 4)] {
                        let blocks = [edge(1, "==", yes, no), edge(2, cc, t, f)];
                        let edges = FlagEdges::new(&blocks, 1);
                        for bits in 1..15 {
                            let (mask, a, b, skipped) = edges.chain(reg, bits, yes, no);
                            for outcome in [1, 2, 4, 8] {
                                let follow = |dst| {
                                    if dst != 2 {
                                        dst
                                    } else if outcome & m != 0 {
                                        t
                                    } else {
                                        f
                                    }
                                };
                                let actual = if outcome & mask != 0 { a } else { b };
                                assert!(!skipped.contains(&actual));
                                assert_eq!(
                                    follow(actual),
                                    follow(if bits & outcome != 0 { yes } else { no })
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn retain_side_entries_effects_and_three_way_decisions() {
        let check = |blocks: &[Block], root| {
            assert!(
                FlagEdges::new(blocks, root)
                    .chain("x86_fpcc", 8, 4, 2)
                    .3
                    .is_empty()
            )
        };
        let mut blocks = vec![edge(1, "parity", 4, 2), edge(2, "!=", 4, 3)];
        check(&blocks, 2);
        blocks.push(edge(7, "==", 2, 5));
        check(&blocks, 1);
        blocks.pop();
        blocks[1].instructions[0].effects.push(Effect::Opaque);
        check(&blocks, 1);
        blocks[1] = edge(2, "!=", 5, 3);
        check(&blocks, 1);
    }
}
