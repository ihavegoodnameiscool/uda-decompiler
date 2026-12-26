//! Frame pointer slots in canonical x86 and Thumb frames. Keep aliased and mixed
//! width accesses in memory. Positive EBP offsets use the i386 stack ABI.
use super::*;
#[derive(Default)]
pub(super) struct Slots {
    pub vars: BTreeMap<i64, u8>,
    pub args: usize,
    arm_size: i64,
    pub strings: BTreeSet<String>,
}
impl Slots {
    pub fn infer(d: &Decompilation, listing: &str) -> Self {
        let mut out = Self::default();
        let (fp, sp, width) = match d.abi {
            Abi::SysV => ("rbp", "rsp", 64),
            Abi::Aapcs32 => ("r7", "sp", 32),
            Abi::I386 => ("ebp", "esp", 32),
            _ => return out,
        };
        let arm = fp == "r7";
        // A low frame pointer is established after subtracting the fixed
        // allocation. Express local names relative to its high end.
        let allocation = if arm {
            let Some(first) = d.graph.blocks.first() else {
                return out;
            };
            let Some(n) = first.instructions.windows(2).find_map(|pair| {
                let [Effect::Set(r, 32, Expr::Binary("-", base, n))] = pair[0].effects.as_slice()
                else {
                    return None;
                };
                let [Effect::Set(dst, 32, Expr::Reg(src, 32))] = pair[1].effects.as_slice() else {
                    return None;
                };
                if r != sp || !matches!(&**base,Expr::Reg(b,32) if b==sp) || dst != fp || src != sp
                {
                    return None;
                }
                match **n {
                    Expr::Imm(n @ 1..=65536) => Some(n),
                    _ => None,
                }
            }) else {
                return out;
            };
            n
        } else {
            0
        };
        let mut entry = listing.lines().skip(1).take(if arm { 16 } else { 5 });
        let setup = if arm {
            "r7 = u32(sp);"
        } else if width == 64 {
            "rbp = rsp;"
        } else {
            "ebp = u32(esp);"
        };
        if !entry.any(|l| l.trim() == setup) {
            return out;
        }
        let mut seen = BTreeMap::new();
        let mut stores = BTreeSet::new();
        let mut conflicts = BTreeSet::new();
        // A fixed i386 caller area below EBP can overlap negative offsets
        // but cannot reach incoming parameters above the saved return PC.
        let mut outgoing = false;
        let mut fixed_sp = true;
        let mut frames = 0;
        for block in &d.graph.blocks {
            for ins in &block.instructions {
                if ins
                    .indirect
                    .as_ref()
                    .is_some_and(|e| frame::references(e, fp))
                {
                    return out;
                }
                for effect in &ins.effects {
                    if arm && frames == 1 && frame_teardown(block, ins, effect, allocation) {
                        continue;
                    }
                    if d.abi == Abi::I386
                        && let Effect::Set(r, _, v) = effect
                        && r == sp
                    {
                        fixed_sp &= match v {
                            Expr::Reg(base, 32) => base == fp,
                            Expr::Binary("-", base, n) => {
                                matches!(&**base,Expr::Reg(r,32) if r==sp)
                                    && matches!(**n, Expr::Imm(1..=65536))
                            }
                            Expr::Binary("+", _, _) => {
                                ins.text.starts_with("pop ") || ins.text == "leave"
                            }
                            _ => false,
                        };
                    }
                    // A second stack base or an escaped SP may alias these offsets.
                    match effect {
                        Effect::Set(r, _, v)
                            if r != fp
                                && r != sp
                                && frame::references(v, sp)
                                && !ins.text.starts_with("pop") =>
                        {
                            return out;
                        }
                        Effect::Store(w, Expr::Reg(r, 32), v)
                            if d.abi == Abi::I386
                                && frames == 1
                                && r == sp
                                && *w <= 32
                                && !frame::references(v, sp) =>
                        {
                            outgoing = true;
                        }
                        Effect::Store(_, p, v)
                            if frame::references(v, sp)
                                || frame::references(p, sp) && !ins.text.starts_with("push ") =>
                        {
                            return out;
                        }
                        Effect::Compare(Expr::Reg(r, _), Expr::Imm(_), _) if r == sp => {}
                        Effect::Compare(a, b, _)
                            if frame::references(a, sp) || frame::references(b, sp) =>
                        {
                            return out;
                        }
                        _ => {}
                    }

                    let mut record = |p: &Expr, w: u8, store: bool| {
                        let Some(off) = offset(p, fp) else {
                            return false;
                        };
                        if arm && (off < 0 || off >= allocation) {
                            return false;
                        }
                        let off = off - allocation;
                        if !matches!(w, 8 | 16 | 32 | 64) || !(-65536..=128).contains(&off) {
                            return false;
                        }
                        if seen.insert(off, w).is_some_and(|prev| prev != w) {
                            conflicts.insert(off);
                        }
                        if store {
                            stores.insert(off);
                        }
                        true
                    };
                    match effect {
                        Effect::Set(r, _, Expr::Reg(src, _)) if r == fp && src == sp => frames += 1,
                        Effect::Set(r, _, Expr::Reg(src, _)) if r == sp && src == fp => {}
                        Effect::Set(r, _, Expr::Unary(op, addr))
                            if r == fp
                                && op.starts_with("load")
                                && matches!(&**addr,Expr::Reg(n,_)if n==sp) => {}
                        Effect::Set(r, _, _) if r == fp => return out,
                        Effect::Set(_, _, v) | Effect::ZeroTest(v, _) | Effect::WriteNzcv(v) => {
                            if !walk(v, fp, &mut record) {
                                return out;
                            }
                        }
                        Effect::Compare(a, b, _) => {
                            if !walk(a, fp, &mut record) || !walk(b, fp, &mut record) {
                                return out;
                            }
                        }
                        Effect::Store(w, p, v) => {
                            if frames == 0
                                && block.address == d.graph.function.address
                                && ins.text.starts_with("push ")
                                && matches!(v,Expr::Reg(r,_)if r==fp)
                            {
                                continue;
                            }
                            if !walk(v, fp, &mut record) {
                                return out;
                            }
                            if frame::references(p, fp) && !record(p, *w, true) {
                                return out;
                            }
                        }
                        Effect::Opaque | Effect::Ordered(..) => return out,
                        _ => {}
                    }
                }
            }
        }
        if frames != 1 || outgoing && !fixed_sp {
            return out;
        }
        for (&off, &w) in &seen {
            if conflicts.contains(&off)
                || seen.iter().any(|(&other, &size)| {
                    off != other
                        && off < other + i64::from(size / 8)
                        && other < off + i64::from(w / 8)
                })
            {
                continue;
            }
            if !outgoing
                && off < 0
                && off + i64::from(w / 8) <= 0
                && stores.contains(&off)
                && conflicts.is_empty()
            {
                out.vars.insert(off, w);
            }
            if !arm && width == 32 && off >= 8 && off % 4 == 0 && w == 32 {
                out.vars.insert(off, w);
                out.args = out.args.max((off / 4 - 1) as usize);
            }
        }
        if d.abi == Abi::SysV {
            out.infer_strings(d);
        }
        out.arm_size = allocation;
        out
    }
    // A direct libc result saved before any register reuse is strong
    // evidence. Any other non-null definition of the slot vetoes it.
    fn infer_strings(&mut self, d: &Decompilation) {
        let mut strings = BTreeSet::new();
        let mut conflict = BTreeSet::new();
        for b in &d.graph.blocks {
            let mut string_return = false;
            for i in &b.instructions {
                for e in &i.effects {
                    let Effect::Store(64, p, v) = e else { continue };
                    let Some(off) = offset(p, "rbp") else {
                        continue;
                    };
                    if self.vars.get(&off) != Some(&64) || matches!(v, Expr::Imm(0)) {
                        continue;
                    }
                    if string_return
                        && matches!(v,Expr::Reg(r,64) if r=="rax")
                        && i.effects.len() == 1
                    {
                        strings.insert(off);
                    } else {
                        conflict.insert(off);
                    }
                }
                string_return = matches!(i.flow, Flow::Call(Some(_)))
                    && arguments::at(&d.call_inputs, i.address)
                        .and_then(|c| c.prototype.as_ref())
                        .is_some_and(|p| {
                            p.library == "libc.so.6"
                                && matches!(p.result, ssa::Type::Pointer { .. })
                                && matches!(
                                    p.symbol.as_str(),
                                    "strdup"
                                        | "strndup"
                                        | "setlocale"
                                        | "gettext"
                                        | "dgettext"
                                        | "dcgettext"
                                        | "strerror"
                                        | "getenv"
                                        | "ctime"
                                        | "textdomain"
                                        | "bindtextdomain"
                                )
                        });
            }
        }
        self.strings = strings
            .difference(&conflict)
            .map(|&off| Self::name(off))
            .collect();
    }

    pub fn name(off: i64) -> String {
        if off < 0 {
            format!("var_{:X}", -off)
        } else {
            format!("arg{}", off / 4 - 1)
        }
    }
    pub fn lookup(&self, addr: &[Node], ty: &Ty, word: u8) -> Option<String> {
        if self.arm_size != 0 {
            let offset = match addr {
                [Node::Cast(Ty::Int(32, false), x)] if matches!(x.as_slice(),[Node::Name(n)] if n=="r7") => {
                    0
                }
                [Node::Group(nodes)] => match nodes.as_slice() {
                    [
                        Node::Cast(Ty::Int(32, false), x),
                        Node::Text(a),
                        Node::Text(b),
                        Node::Text(c),
                        Node::Name(v),
                    ] if matches!(x.as_slice(),[Node::Name(n)] if n=="r7")
                        && a == " "
                        && b == "+"
                        && c == " " =>
                    {
                        v.parse::<i64>().ok()?
                    }
                    _ => return None,
                },
                _ => return None,
            };
            let off = offset.checked_sub(self.arm_size)?;
            return (*ty == Ty::Int(*self.vars.get(&off)?, false)).then(|| Self::name(off));
        }
        let [Node::Group(nodes)] = addr else {
            return None;
        };
        let [
            base,
            Node::Text(l),
            Node::Text(op),
            Node::Text(r),
            rest @ ..,
        ] = nodes.as_slice()
        else {
            return None;
        };
        if l != " " || r != " " || op != "+" {
            return None;
        }
        match base {
            Node::Name(n) if n == "rbp" && word == 64 => {}
            Node::Cast(Ty::Int(32, false), x)
                if word == 32 && matches!(x.as_slice(),[Node::Name(n)] if n=="ebp") => {}
            _ => return None,
        }
        let off = match rest {
            [Node::Text(minus), Node::Name(n)] if minus == "-" => -n.parse::<i64>().ok()?,
            [Node::Name(n)] => n.parse().ok()?,
            _ => return None,
        };
        (*ty == Ty::Int(*self.vars.get(&off)?, false)).then(|| Self::name(off))
    }
}
fn offset(p: &Expr, fp: &str) -> Option<i64> {
    match p {
        Expr::Reg(r, _) if r == fp => Some(0),
        Expr::Binary("+", a, b) if matches!(&**a,Expr::Reg(r,_)if r==fp) => {
            if let Expr::Imm(n) = **b {
                Some(n)
            } else {
                None
            }
        }
        _ => None,
    }
}
fn walk(v: &Expr, fp: &str, record: &mut impl FnMut(&Expr, u8, bool) -> bool) -> bool {
    match v {
        Expr::Reg(r, _) => r != fp,
        Expr::Unary(op, p) if op.starts_with("load") && frame::references(p, fp) => {
            op[4..].parse().is_ok_and(|w| record(p, w, false))
        }
        Expr::Unary(_, a) => walk(a, fp, record),
        Expr::Binary(_, a, b) => walk(a, fp, record) && walk(b, fp, record),
        Expr::Select(a, b, c) => walk(a, fp, record) && walk(b, fp, record) && walk(c, fp, record),
        _ => true,
    }
}

fn frame_teardown(block: &Block, ins: &Inst, effect: &Effect, size: i64) -> bool {
    let (Effect::Set(_, _, v) | Effect::ZeroTest(v, _)) = effect else {
        return false;
    };
    let Expr::Binary("+", a, b) = v else {
        return false;
    };
    if !matches!(&**a,Expr::Reg(r,32) if r=="r7")
        || **b != Expr::Imm(size)
        || !matches!(ins.effects.last(),Some(Effect::Set(dst,32,_)) if dst=="r7")
    {
        return false;
    }
    block.instructions.iter().find(|i|i.address==ins.next).is_some_and(|i|{
        matches!(i.effects.as_slice(),[Effect::Set(r,32,Expr::Reg(src,32))] if r=="sp" && src=="r7")
    })
}
