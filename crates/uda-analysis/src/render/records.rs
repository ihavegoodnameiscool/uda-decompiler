//! Per-call evidence for records and register values left over from a loop.
use super::*;
use dependencies::{Bounds, REPLAY};

impl Bounds {
    // A mixed set of old definitions in a high register need not be
    // part of the setup. Require a complete prefix, independent evidence
    // for the boundary, and no fresh high write in the setup itself.
    pub(super) fn recover_record(
        &self,
        session: &Session,
        g: &Graph,
        child: &Graph,
        site: &mut CallInputs,
        missing: u16,
    ) {
        if site.site_evidence.is_some()
            || site.prototype.is_some()
            || site.fixed_stack_slots != 0
            || !site.stack_arguments.is_empty()
            || !site.branch_literals.is_empty()
            || !matches!(
                site.partial_reason,
                Some("incomplete callee reads" | "forwarded uncertainty")
            )
        {
            return;
        }
        let Some((b, n)) = methods::before(g, site.address) else {
            return;
        };
        let inst = &b.instructions[n];
        if inst.indirect.is_some() {
            return;
        }
        let Some(args) = site.arguments.as_mut() else {
            return;
        };
        let forwarded_third = args.len()==4 && args[2].sources==[Source::Entry] &&
            b.instructions[..n].iter().rev().take(3).any(|i| {
                matches!(i.effects.as_slice(),[Effect::Set(r,64,Expr::Reg(x,64))] if x=="x2" && Abi::Arm64.preserved(r))
            });
        if args.is_empty()
            || args.iter().enumerate().any(|(i, a)| {
                a.register != Abi::Arm64.args()[i]
                    || a.sources.is_empty()
                    || !(i == 2 && forwarded_third
                        || a.sources.iter().all(|s| matches!(s, Source::Write(_))))
            })
        {
            return;
        }
        let settled = self.settled.contains(&site.address);
        let code = &b.instructions[..n];
        let stale = |a: &Argument| {
            a.sources.len() > 1
                && a.sources.iter().all(|s| {
                    matches!(s, Source::Entry | Source::Clobbered(_))
                        || matches!(s,Source::Write(pc) if *pc<b.address || *pc>inst.address)
                })
        };
        if settled
            && site.possible.is_empty()
            && (3..=4).contains(&args.len())
            && missing & ((1 << args.len()) - 1) == 0
        {
            let fields = session.shared_fields(g, site.address, child.function.address)
                && ssa::local_region::unused_first_word(g);
            let frame_arg = code.iter().rev().take(4).any(|i| {
                let [Effect::Set(r, 64, p)] = i.effects.as_slice() else {
                    return false;
                };
                args.iter()
                    .any(|a| a.register == r && a.sources == [Source::Write(i.address)])
                    && (frame::offset(p, "sp").is_some() || frame::offset(p, "x29").is_some())
            });
            let mirrored = args.len() == 4
                && args[3].value.is_some()
                && ssa::local_region::entry_layout(g).is_some_and(|layout| {
                    layout.released && mirrored_save(g, b, n, layout.local_bytes).is_some()
                });
            if fields || mirrored || frame_arg && ssa::local_region::bounded_frame(child) {
                site.partial = false;
                site.partial_reason = None;
                site.site_evidence = Some(REPLAY);
                return;
            }
        }
        let mut extra = 0;
        match (args.len(), missing) {
            (1, 0xf6) if session.adapter_prefix(child, g.function.address) == Some(3) => {
                let [ptr, len, rest @ ..] = site.possible.as_slice() else {
                    return;
                };
                if ptr.register != "x1"
                    || len.register != "x2"
                    || ![ptr, len].iter().all(|a| {
                        !a.sources.is_empty()
                            && a.sources.iter().all(|s| matches!(s, Source::Write(_)))
                    })
                {
                    return;
                }
                let literal = ptr
                    .value
                    .zip(len.value)
                    .and_then(|(p, n)| session.slice_literal(p, n))
                    .is_some();
                let restored_tail = matches!(inst.flow, Flow::Tail(_))
                    && rest.is_empty()
                    && ssa::local_region::entry_layout(g).is_some_and(|l| l.released);
                let fresh_literal = literal && code.len()>=4 && code.iter().rev().take(4).all(|i|{
                    matches!(i.effects.as_slice(),[Effect::Set(r,_,_)] if ["x0","x1","x2"].contains(&r.as_str()))
                });
                if !rest.iter().all(stale) || !(restored_tail || fresh_literal) {
                    return;
                }
                extra = 2;
            }
            (2, 0xf8) if settled && site.possible.iter().all(stale) => {
                if !(ssa::local_region::record_limit(g, b, n)
                    .and_then(|limit| record_setup(code, limit))
                    .is_some()
                    || session.adapter_prefix(child, g.function.address) == Some(2)
                        && (site.scalar_local || local_word(code)))
                {
                    return;
                }
            }
            (3, 0xf0)
                if settled
                    && matches!(site.possible.as_slice(),[a] if a.register=="x4" && stale(a)) =>
            {
                if !saved_across(b, n, "x4") {
                    return;
                }
            }
            (5, 0xe0)
                if settled
                    && site.possible.is_empty()
                    && ssa::local_region::entry_layout(child).is_some_and(|l| l.released) =>
            {
                if !session.record_slice(code, args) {
                    return;
                }
            }
            _ => return,
        }
        args.extend(site.possible.drain(..extra));
        site.possible.clear();
        site.corroborated.clear();
        site.partial = false;
        site.partial_reason = None;
        site.site_evidence = Some(if extra > 0 { callers::DISPATCH } else { REPLAY });
    }
}

// Require a record initialized from its base through the final status
// word. Permit only the alignment gap between a word and the next
// doubleword. This never licenses removal of the underlying stores.
fn record_setup(code: &[Inst], limit: i64) -> Option<()> {
    let [body @ .., ptr, flag] = code else {
        return None;
    };
    let [Effect::Set(x, 64, p)] = ptr.effects.as_slice() else {
        return None;
    };
    let base = frame::offset(p, "sp")?;
    if x != "x0"
        || !(0..=4096).contains(&base)
        || !matches!(flag.effects.as_slice(),[Effect::Set(d,32,Expr::Imm(0|1))] if d=="x1")
    {
        return None;
    }
    let mut end = None;
    let mut fields = 0;
    for i in body.iter().rev().take(8) {
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        for e in i.effects.iter().rev() {
            match e {
                Effect::Store(w, p, _) if matches!(w, 32 | 64 | 128) => {
                    let k = frame::offset(p, "sp")?;
                    let high = k.checked_add(i64::from(w / 8))?;
                    if k < base || high > limit || k % 4 != 0 {
                        return None;
                    }
                    match end {
                        None if *w != 32 => return None,
                        Some(next)
                            if next != high && !(*w == 32 && next % 8 == 0 && next - high == 4) =>
                        {
                            return None;
                        }
                        _ => {}
                    }
                    fields += 1;
                    end = Some(k);
                }
                _ => return None,
            }
        }
        if end == Some(base) {
            return (fields >= 5).then_some(());
        }
    }
    None
}
impl Session<'_, '_> {
    fn record_slice(&self, code: &[Inst], args: &[Argument]) -> bool {
        let Some((p, n)) = args[1].value.zip(args[2].value) else {
            return false;
        };
        if self.slice_literal(p, n).is_none() || args[4].value.is_none() {
            return false;
        }
        let mut slots = [None; 2];
        for (j, k) in [0, 3].into_iter().enumerate() {
            let [Source::Write(pc)] = args[k].sources.as_slice() else {
                return false;
            };
            let Some(i) = code.iter().rev().take(10).find(|i| i.address == *pc) else {
                return false;
            };
            let [Effect::Set(_, 64, v)] = i.effects.as_slice() else {
                return false;
            };
            slots[j] = frame::offset(v, "sp");
        }
        matches!(slots,[Some(a),Some(b)] if b>=0 && a>b)
    }
}

fn local_word(code: &[Inst]) -> bool {
    let [.., load, store, addr, copy] = code else {
        return false;
    };
    let [Effect::Store(32, p, Expr::Reg(r, 32))] = store.effects.as_slice() else {
        return false;
    };
    let [Effect::Set(a, 64, q)] = addr.effects.as_slice() else {
        return false;
    };
    a == "x0"
        && frame::offset(p, "x29").is_some_and(|k| k <= -4 && frame::offset(q, "x29") == Some(k))
        && load
            .effects
            .iter()
            .any(|e| matches!(e,Effect::Set(v,32,Expr::Unary(op,_)) if op=="load32" && v==r))
        && matches!(copy.effects.as_slice(),[Effect::Set(b,64,Expr::Reg(s,64))] if b=="x1" && Abi::Arm64.preserved(s))
}

fn saved_across(b: &Block, n: usize, reg: &str) -> bool {
    let Some([save, _, restore]) = n.checked_sub(1).and_then(|p| b.instructions.get(p..=n + 1))
    else {
        return false;
    };
    matches!((save.effects.as_slice(),restore.effects.as_slice()),([Effect::Set(a,64,Expr::Reg(x,64))],[Effect::Set(y,64,Expr::Reg(c,64))]) if a==c && x==reg && y==reg && Abi::Arm64.preserved(a) && a!="sp" && a!="x29")
}

// A vector saved at SP is also copied into a distinct record passed by
// address. Require a readback of the original spill after the call.
fn mirrored_save(g: &Graph, b: &Block, n: usize, limit: i64) -> Option<()> {
    let code = &b.instructions[..n];
    let [load, save, copy, rest @ ..] = code.get(n.checked_sub(10)?..)? else {
        return None;
    };
    let [Effect::Set(v, 128, Expr::Unary(op, _))] = load.effects.as_slice() else {
        return None;
    };
    let at = |i: &Inst| match i.effects.as_slice() {
        [Effect::Store(128, p, Expr::Reg(x, 128))] if x == v => frame::offset(p, "sp"),
        _ => None,
    };
    let start = at(copy)?;
    if op != "load128" || at(save) != Some(0) || start < 32 || start.checked_add(16)? > limit {
        return None;
    }
    let mut record = false;
    for i in rest {
        for e in &i.effects {
            match e {
                Effect::Store(w, p, _) => {
                    let k = frame::offset(p, "sp")?;
                    if k < start + 16 || k.checked_add(i64::from(w / 8))? > limit {
                        return None;
                    }
                }
                Effect::Set(r, 64, p) if r == "x2" => {
                    record = frame::offset(p, "sp") == Some(start - 16)
                }
                Effect::Set(..) => {}
                _ => return None,
            }
        }
    }
    if !record {
        return None;
    }
    for &addr in &b.successors {
        let next = &g.blocks[g.blocks.binary_search_by_key(&addr, |b| b.address).ok()?];
        if matches!(next.instructions.first()?.effects.as_slice(),[Effect::Set(_,128,Expr::Unary(op,p))] if op=="load128" && frame::offset(p,"sp")==Some(0))
        {
            return Some(());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instruction(e: Effect) -> Inst {
        let mut i = Inst::new(0, 4, String::new()).unwrap();
        i.effects.push(e);
        i
    }

    #[test]
    fn stack_record_needs_complete_fields_inside_the_frame() {
        let at = |n| Expr::Reg("sp".into(), 64).bin("+", Expr::Imm(n));
        let store = |n, w| instruction(Effect::Store(w, at(n), Expr::Imm(0)));
        let mut code = vec![
            store(8, 64),
            store(16, 64),
            store(24, 32),
            store(32, 64),
            store(40, 32),
            instruction(Effect::Set("x0".into(), 64, at(8))),
            instruction(Effect::Set("x1".into(), 32, Expr::Imm(1))),
        ];
        assert!(record_setup(&code, 48).is_some());
        assert!(record_setup(&code, 43).is_none());
        for bad in [store(20, 64), store(28, 32), store(16, 32)] {
            code[2] = bad;
            assert!(record_setup(&code, 48).is_none());
        }
    }
}
