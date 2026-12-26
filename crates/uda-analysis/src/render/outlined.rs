//! An outlined sequence may split one method call between two helpers.
//! Keep the calls and the stack effects. Model the registers crossing
//! the helper boundaries separately from the ordinary ABI parameters.
use super::*;
use callbacks::copy;
use methods::before;

fn saved(r: &str) -> bool {
    Abi::Arm64.preserved(r) && !matches!(r, "sp" | "x29")
}

fn sequence(
    g: &Graph,
    nearby: &[Graph],
    sites: &[CallInputs],
    j: usize,
    bytes: i64,
) -> Option<(String, String)> {
    let call = sites.get(j)?;
    let setup = sites.get(j.checked_sub(1)?)?;
    if call.partial_reason != Some("incomplete callee reads")
        || call.arguments.is_some()
        || !call.possible.is_empty()
        || call.excluded != ["x3", "x4", "x5", "x6", "x7"]
        || setup.partial
        || [setup, call].iter().any(|s| {
            s.prototype.is_some()
                || s.fixed_stack_slots != 0
                || !s.stack_arguments.is_empty()
                || !s.machine_inputs.is_empty()
                || s.site_evidence.is_some()
        })
    {
        return None;
    }
    let body = |t: u64| {
        let child = nearby.iter().find(|g| g.function.address == t)?;
        let [b] = child.blocks.as_slice() else {
            return None;
        };
        Some(b.instructions.as_slice())
    };
    let [local, page, addr, pair, ret] = body(setup.target?)? else {
        return None;
    };
    let [base, offset, context, receiver, jump] = body(call.target?)? else {
        return None;
    };
    let Expr::Reg(target, 64) = jump.indirect.as_ref()? else {
        return None;
    };
    let data = copy(receiver, "x0")?;
    if !matches!(ret.flow, Flow::Return)
        || !matches!(jump.flow, Flow::Indirect)
        || !saved(&data)
        || !matches!(
            target.as_str(),
            "x8" | "x9" | "x10" | "x11" | "x12" | "x13" | "x14" | "x15"
        )
        || copy(context, "x2")? != "sp"
        || ![local, page, addr, pair, base, offset, context, receiver]
            .iter()
            .all(|i| matches!(i.flow, Flow::Next))
    {
        return None;
    }
    let [Effect::Set(tmp, 64, p)] = local.effects.as_slice() else {
        return None;
    };
    let k = frame::offset(p, "sp")?;
    let [Effect::Set(fun, 64, Expr::Imm(_))] = page.effects.as_slice() else {
        return None;
    };
    let scratch = |r: &str| {
        r.strip_prefix('x')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (8..=15).contains(&n))
    };
    if !scratch(tmp)
        || !scratch(fun)
        || tmp == fun
        || tmp == target
        || fun == target
        || k < 16
        || k >= bytes
        || !matches!(addr.effects.as_slice(),[Effect::Set(d,64,v)] if d==fun && frame::offset(v,fun).is_some())
        || !matches!(pair.effects.as_slice(),[Effect::Store(64,a,Expr::Reg(x,64)),Effect::Store(64,b,Expr::Reg(y,64))] if frame::offset(a,"sp")==Some(0) && frame::offset(b,"sp")==Some(8) && x==tmp && y==fun)
        || !matches!(base.effects.as_slice(),[Effect::Set(d,64,Expr::Imm(_))] if d=="x1")
        || !matches!(offset.effects.as_slice(),[Effect::Set(d,64,v)] if d=="x1" && frame::offset(v,"x1").is_some())
    {
        return None;
    }

    let (b, n) = before(g, call.address)?;
    let [load, middle @ .., prepare, invoke] = b.instructions.get(..=n)? else {
        return None;
    };
    let [Effect::Set(r, 64, Expr::Unary(op, p))] = load.effects.as_slice() else {
        return None;
    };
    let Expr::Binary("+", source, off) = &**p else {
        return None;
    };
    let (Expr::Reg(table, 64), Expr::Imm(slot)) = (&**source, &**off) else {
        return None;
    };
    let prepares_byte = |i: &Inst| {
        matches!(i.flow, Flow::Next)
            && (matches!(i.effects.as_slice(),[Effect::Store(8,p,_)] if frame::offset(p,"sp")==Some(k))
                || matches!(i.effects.as_slice(),[Effect::Set(d,32,Expr::Imm(_))] if d==tmp))
    };
    if r != target
        || op != "load64"
        || !saved(table)
        || table == &data
        || prepare.address != setup.address
        || prepare.indirect.is_some()
        || invoke.indirect.is_some()
        || !middle.iter().all(prepares_byte)
        || !middle
            .iter()
            .any(|i| matches!(i.effects.as_slice(), [Effect::Store(..)]))
    {
        return None;
    }
    // A separate inline invocation must use the same saved pair and slot.
    // Neither saved register may acquire a second value before a call.
    let entry = g.blocks.first()?;
    for reg in [&data, table] {
        let mut defs=g.blocks.iter().flat_map(|b| {
            let returning=b.instructions.last().is_some_and(|i|matches!(i.flow,Flow::Return));
            b.instructions.iter().filter(move |i|{
                i.effects.iter().any(|e|match e{
                    Effect::Set(d,_,v) if d==reg=>!(returning && matches!(v,Expr::Unary(op,p) if op=="load64" && frame::offset(p,"sp").is_some())),
                    Effect::Ordered(Some(r),_)=>r==reg,
                    Effect::Opaque=>true,
                    _=>false
                })
            })
        });
        let def = defs.next()?;
        if defs.next().is_some()
            || !entry.instructions.iter().any(|i| i.address == def.address)
            || !matches!(copy(def, reg)?.as_str(), "x0" | "x1" | "x2")
        {
            return None;
        }
    }
    sites
        .iter()
        .any(|s| {
            if s.partial || s.target.is_some() || s.candidates.is_empty() {
                return false;
            }
            let Some([a, _, _]) = s.arguments.as_deref() else {
                return false;
            };
            let [Source::Write(pc)] = a.sources.as_slice() else {
                return false;
            };
            let Some((arm, pos)) = before(g, *pc) else {
                return false;
            };
            let Some(l) = s.callback_load.as_ref() else {
                return false;
            };
            copy(&arm.instructions[pos], "x0") == Some(data.clone())
                && l.offset == *slot as u64
                && l.instructions.len() == 1
                && arm.instructions.iter().any(|i| {
                    i.address == l.instructions[0] && callbacks::load(i, target, table, *slot)
                })
        })
        .then_some((target.clone(), data))
}

pub(super) fn bind(g: &Graph, nearby: &[Graph], sites: &mut [CallInputs]) {
    if g.count() > 256
        || !sites
            .iter()
            .any(|s| s.partial && s.arguments.is_none() && s.target.is_some())
    {
        return;
    }
    let Some(layout) = ssa::local_region::entry_layout(g).filter(|l| l.released) else {
        return;
    };
    for j in 1..sites.len() {
        if let Some((target, data)) = sequence(g, nearby, sites, j, layout.local_bytes) {
            let setup = &mut sites[j - 1];
            let child = nearby
                .iter()
                .find(|g| Some(g.function.address) == setup.target)
                .unwrap();
            setup.machine_outputs = child.blocks[0]
                .instructions
                .iter()
                .flat_map(|i| &i.effects)
                .filter_map(|e| {
                    if let Effect::Set(d, _, _) = e {
                        Some(d.clone())
                    } else {
                        None
                    }
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            setup.machine_inputs.push("sp".into());
            let s = &mut sites[j];
            s.arguments = Some(vec![]);
            s.machine_inputs = vec![target, data, "sp".into()];
            s.partial = false;
            s.partial_reason = None;
            s.site_evidence = Some("outlined method with matching inline receiver and slot");
        }
    }
}
