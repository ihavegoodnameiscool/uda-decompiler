//! Backward propagation of pointer evidence over full-width argument copies.
//! This index only refines existing SSA types. It never changes ABI masks,
//! removes effects or certifies a call as complete.
use super::*;

type Parameter = (u64, u8);
#[derive(Clone, Copy, PartialEq, Eq)]
struct Origin {
    index: u8,
    displaced: bool,
}
type Origins = [Option<Origin>; 31];
// A forwarded field address proves pointer use of its base, but the
// pointed-to width belongs to the field rather than the enclosing object.
const INTERIOR: u16 = 512;
#[derive(Default)]
pub(super) struct Pointers {
    facts: BTreeMap<Parameter, u16>,
    parents: BTreeMap<Parameter, BTreeSet<(Parameter, bool)>>,
    edges: usize,
}
const CONFLICT: u16 = 256;
fn reg(r: &str) -> Option<usize> {
    r.strip_prefix('x')?
        .parse()
        .ok()
        .filter(|i: &usize| *i < 31)
}
fn source(x: &Expr, s: &Origins) -> Option<Origin> {
    match x {
        Expr::Reg(r, 64) => s[reg(r)?],
        Expr::Binary("+" | "-", base, delta) if matches!(**delta, Expr::Imm(-4096..=4096)) => {
            let mut origin = source(base, s)?;
            origin.displaced |= **delta != Expr::Imm(0);
            Some(origin)
        }
        Expr::Select(_, left, right) => {
            let a = source(left, s)?;
            let b = source(right, s)?;
            (a.index == b.index).then_some(Origin {
                index: a.index,
                displaced: a.displaced || b.displaced,
            })
        }
        _ => None,
    }
}
fn transfer(i: &Inst, s: &mut Origins, mut read: impl FnMut(u8, u16)) {
    for effect in &i.effects {
        let access = |addr: &Expr| match addr {
            Expr::Binary("+" | "-", a, b) if matches!(**b, Expr::Imm(_)) => source(a, s),
            _ => source(addr, s),
        };
        match effect {
            Effect::Set(r, w, v) => {
                if let Expr::Unary(op, p) = v
                    && let Some(bits) = op.strip_prefix("load").and_then(|n| n.parse::<u8>().ok())
                    && let Some(k) = access(p)
                {
                    read(
                        k.index,
                        if k.displaced {
                            INTERIOR
                        } else {
                            u16::from(bits)
                        },
                    );
                }
                if let Expr::Reg(src, 32) = v
                    && let Some(k) = reg(src).and_then(|j| s[j])
                {
                    read(k.index, CONFLICT);
                }
                if let Some(j) = reg(r) {
                    s[j] = if *w == 64 { source(v, s) } else { None };
                }
            }
            Effect::Store(w, p, _) => {
                if let Some(k) = access(p) {
                    read(k.index, if k.displaced { INTERIOR } else { u16::from(*w) });
                }
            }
            Effect::Ordered(Some(r), _) => {
                if let Some(j) = reg(r) {
                    s[j] = None;
                }
            }
            Effect::Opaque => s.fill(None),
            _ => {}
        }
    }
    if matches!(i.flow, Flow::Call(_)) {
        s[..19].fill(None);
        s[30] = None;
    }
}

impl Pointers {
    pub(super) fn record(&mut self, g: &Graph) {
        if !g.warnings.is_empty()
            || g.blocks.is_empty()
            || self.edges >= 250_000
            || self.facts.len() > 100_000
        {
            return;
        }
        let addr = g.function.address;
        let mut entry = Origins::default();
        for (n, v) in entry[..8].iter_mut().enumerate() {
            *v = Some(Origin {
                index: n as u8,
                displaced: false,
            });
        }
        let mut states = BTreeMap::from([(addr, entry)]);
        let mut queue = VecDeque::from([addr]);
        let mut fuel = g.count().saturating_mul(8);
        // Wait for convergence before recording evidence. A late backedge
        // or a second predecessor may invalidate a tentative copy.
        while let Some(pc) = queue.pop_front() {
            let Ok(k) = g.blocks.binary_search_by_key(&pc, |b| b.address) else {
                return;
            };
            let b = &g.blocks[k];
            let Some(left) = fuel.checked_sub(b.instructions.len() + 1) else {
                return;
            };
            fuel = left;
            let mut s = states[&pc];
            for i in &b.instructions {
                transfer(i, &mut s, |_, _| {});
            }
            for &to in &b.successors {
                if let Some(old) = states.get_mut(&to) {
                    let prior = *old;
                    for (v, x) in old.iter_mut().zip(s) {
                        if *v != x {
                            *v = None;
                        }
                    }
                    if *old == prior {
                        continue;
                    }
                } else {
                    states.insert(to, s);
                }
                queue.push_back(to);
            }
        }
        let mut pending = BTreeSet::new();
        for b in &g.blocks {
            let Some(mut s) = states.get(&b.address).copied() else {
                continue;
            };
            for i in &b.instructions {
                if let Flow::Call(Some(t)) | Flow::Tail(t) = i.flow
                    && i.indirect.is_none()
                    && i.effects.is_empty()
                {
                    for (j, &k) in s[..8].iter().enumerate() {
                        let Some(k) = k else { continue };
                        let child = (t, j as u8);
                        if self
                            .parents
                            .entry(child)
                            .or_default()
                            .insert(((addr, k.index), k.displaced))
                        {
                            self.edges += 1;
                            if self.facts.contains_key(&child) {
                                pending.insert(child);
                            }
                        }
                    }
                }
                transfer(i, &mut s, |k, bits| {
                    let id = (addr, k);
                    let old = self.facts.entry(id).or_default();
                    if *old | bits != *old {
                        *old |= bits;
                        pending.insert(id);
                    }
                });
            }
        }
        // Bitwise union is order independent. Each edge can propagate
        // each width or conflict bit once, including through recursion.
        while let Some(id) = pending.pop_first() {
            let bits = self.facts[&id];
            for &(parent, interior) in self.parents.get(&id).into_iter().flatten() {
                let bits = if interior && bits & CONFLICT == 0 {
                    INTERIOR
                } else {
                    bits
                };
                let old = self.facts.entry(parent).or_default();
                if *old | bits != *old {
                    *old |= bits;
                    pending.insert(parent);
                }
            }
        }
    }
    fn get(&self, id: Parameter) -> Option<Type> {
        let bits = *self.facts.get(&id)?;
        if bits == 0 || bits & CONFLICT != 0 {
            return None;
        }
        Some(Type::Pointer {
            access_bits: (bits < CONFLICT && bits.is_power_of_two()).then_some(bits as u8),
        })
    }
}
impl Session<'_, '_> {
    // Feed the same type back into local SSA inference at callers.
    // Reconstruct sparse ABI positions from the original argument mask.
    pub(crate) fn refine_prototypes(
        &self,
        calls: &[CallInputs],
        signatures: &BTreeMap<u64, u16>,
        protos: &mut ssa::Prototypes,
    ) {
        if self.abi != Abi::Arm64 {
            return;
        }
        let Ok(index) = self.callers.read() else {
            return;
        };
        let mut targets = BTreeMap::new();
        for c in calls {
            if let Some(t) = c.target {
                let ok = !c.partial
                    && c.prototype.is_none()
                    && c.site_evidence.is_none()
                    && c.machine_inputs.is_empty()
                    && c.fixed_stack_slots == 0
                    && c.stack_arguments.is_empty()
                    && c.arguments.as_ref().is_some_and(|args| {
                        let mask = signatures.get(&t).copied().unwrap_or_default();
                        args.iter().map(|a| a.register).eq(self
                            .abi
                            .args()
                            .iter()
                            .enumerate()
                            .filter_map(|(i, &r)| (mask & (1 << i) != 0).then_some(r)))
                    });
                *targets.entry(t).or_insert(true) &= ok;
            }
        }
        for (t, ok) in targets {
            if !ok {
                continue;
            }
            let (Some(proto), Some(&mask)) = (protos.get_mut(&t), signatures.get(&t)) else {
                continue;
            };
            if proto.params.len() != mask.count_ones() as usize {
                continue;
            }
            for (j, ty) in (0..8)
                .filter(|j| mask & (1 << j) != 0)
                .zip(&mut proto.params)
            {
                if matches!(*ty, Type::Bits(64) | Type::Unknown)
                    && let Some(hint) = index.pointers.get((t, j))
                {
                    *ty = hint;
                }
            }
        }
    }
    pub(crate) fn refine_parameter_types(&self, entry: u64, s: &mut ssa::Ssa) {
        if self.abi != Abi::Arm64 {
            return;
        }
        let Ok(index) = self.callers.read() else {
            return;
        };
        for &id in &s.inputs {
            let v = &mut s.values[id];
            if v.bits == 64
                && matches!(v.ty, Type::Unknown | Type::Bits(64))
                && !s.records.contains_key(&id)
                && let Some(j) = reg(&v.location).filter(|&i| i < 8)
                && let Some(ty) = index.pointers.get((entry, j as u8))
            {
                v.ty = ty;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reg_expr(n: u8) -> Expr {
        Expr::Reg(format!("x{n}"), 64)
    }
    fn block(pc: u64, effects: Vec<Effect>, flow: Flow, successors: Vec<u64>) -> Block {
        let mut first = Inst::new(pc, 4, String::new()).unwrap();
        first.effects = effects;
        let mut end = Inst::new(pc + 4, 4, String::new()).unwrap();
        end.flow = flow;
        Block {
            address: pc,
            instructions: vec![first, end],
            successors,
        }
    }
    fn graph(blocks: Vec<Block>) -> Graph {
        Graph {
            function: Function {
                address: blocks[0].address,
                name: String::new(),
                symbol: None,
                size: 0,
                source: "test",
            },
            blocks,
            calls: vec![],
            warnings: vec![],
        }
    }
    fn load(from: u8, bits: u8) -> Effect {
        Effect::Set("x9".into(), 64, reg_expr(from).unary(format!("load{bits}")))
    }
    #[test]
    fn renamed_parameters_propagate_across_cycles_in_either_order() {
        let a = graph(vec![block(
            10,
            vec![Effect::Set("x1".into(), 64, reg_expr(2))],
            Flow::Tail(20),
            vec![],
        )]);
        let b = graph(vec![block(
            20,
            vec![Effect::Set("x0".into(), 64, reg_expr(1))],
            Flow::Tail(30),
            vec![],
        )]);
        let c = graph(vec![block(
            30,
            vec![load(0, 32), Effect::Set("x2".into(), 64, reg_expr(0))],
            Flow::Tail(10),
            vec![],
        )]);
        for order in [[&a, &b, &c], [&c, &b, &a]] {
            let mut p = Pointers::default();
            for g in order {
                p.record(g)
            }
            assert_eq!(
                p.get((10, 2)),
                Some(Type::Pointer {
                    access_bits: Some(32)
                })
            );
            assert_eq!(p.get((10, 0)), None);
            p.record(&graph(vec![block(
                30,
                vec![load(0, 8)],
                Flow::Return,
                vec![],
            )]));
            assert_eq!(p.get((10, 2)), Some(Type::Pointer { access_bits: None }));
            p.record(&graph(vec![block(
                30,
                vec![Effect::Set("x9".into(), 32, Expr::Reg("x0".into(), 32))],
                Flow::Return,
                vec![],
            )]));
            assert_eq!(p.get((10, 2)), None);
        }
    }
    #[test]
    fn a_join_must_preserve_the_same_full_word_on_all_paths() {
        for (src, w, ok) in [(1, 64, true), (2, 64, false), (1, 32, false)] {
            let g = graph(vec![
                block(10, vec![], Flow::If(reg_expr(3), 30), vec![20, 30]),
                block(
                    20,
                    vec![Effect::Set("x0".into(), 64, reg_expr(1))],
                    Flow::Jump(40),
                    vec![40],
                ),
                block(
                    30,
                    vec![Effect::Set("x0".into(), w, reg_expr(src))],
                    Flow::Jump(40),
                    vec![40],
                ),
                block(40, vec![load(0, 16)], Flow::Return, vec![]),
            ]);
            let mut p = Pointers::default();
            p.record(&g);
            assert_eq!(p.get((10, 1)).is_some(), ok);
            assert!(p.get((10, 2)).is_none());
        }
    }

    #[test]
    fn field_forwarding_does_not_assign_field_width_to_parent() {
        for offset in [0, 24, 8192] {
            let parent = graph(vec![block(
                10,
                vec![Effect::Set(
                    "x0".into(),
                    64,
                    reg_expr(2).bin("+", Expr::Imm(offset)),
                )],
                Flow::Tail(20),
                vec![],
            )]);
            let child = graph(vec![block(20, vec![load(0, 32)], Flow::Return, vec![])]);
            for order in [[&parent, &child], [&child, &parent]] {
                let mut p = Pointers::default();
                for g in order {
                    p.record(g)
                }
                let expected = match offset {
                    0 => Some(Type::Pointer {
                        access_bits: Some(32),
                    }),
                    24 => Some(Type::Pointer { access_bits: None }),
                    _ => None,
                };
                assert_eq!(p.get((10, 2)), expected);
            }
        }
    }
}
