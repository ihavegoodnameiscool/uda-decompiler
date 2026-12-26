//! A32 and Thumb-2 integer lifting. Keep unsupported predicated effects
//! explicit: an unconditional write is never a substitute for a guarded one.
use super::{
    Effect,
    Expr::{self, *},
    Flow, Inst,
};
use std::collections::BTreeMap;
use yaxpeax_arch::{Decoder, U8Reader};
use yaxpeax_arm::armv7::{
    ConditionCode as C, InstDecoder, Instruction, Opcode::*, Operand as O, RegShiftStyle,
    ShiftStyle,
};

fn reg(n: u8) -> Expr {
    Reg(
        match n {
            13 => "sp".into(),
            14 => "lr".into(),
            15 => "pc".into(),
            _ => format!("r{n}"),
        },
        32,
    )
}
fn cc(n: u8) -> Option<Expr> {
    Some(Condition(
        [
            "==", "!=", "u>=", "u<", "mi", "pl", "vs", "vc", "u>", "u<=", ">=", "<", ">", "<=",
        ]
        .get(n as usize)?,
    ))
}
fn operand(o: O, pc: u64) -> Option<Expr> {
    Some(match o {
        O::Reg(r) if r.number() == 15 => Imm(pc as i64),
        O::Reg(r) => reg(r.number()),
        O::Imm12(n) => Imm(n.into()),
        O::Imm32(n) => Imm(n.into()),
        O::RegShift(s) => {
            let RegShiftStyle::RegImm(s) = s.into_shift() else {
                return None;
            };
            let x = reg(s.shiftee().number());
            let amt = Imm(s.imm().into());
            match s.stype() {
                ShiftStyle::LSL => x.bin("<<", amt),
                ShiftStyle::LSR => x.bin(">>", amt),
                ShiftStyle::ASR => x.unary("i32").bin("asr", amt),
                ShiftStyle::ROR => x.bin("ror32", amt),
                _ => return None,
            }
        }
        _ => return None,
    })
}
fn memory(o: O, pc: u64) -> Option<(Expr, Option<(Expr, Expr)>)> {
    let (r, offset, add, pre, wb) = match o {
        O::RegDeref(r) => (r, Imm(0), true, true, false),
        O::RegDerefPreindexOffset(r, d, a, w) => (r, Imm(d.into()), a, true, w),
        O::RegDerefPostindexOffset(r, d, a, _) => (r, Imm(d.into()), a, false, true),
        O::RegDerefPreindexReg(r, d, a, w) => (r, reg(d.number()), a, true, w),
        O::RegDerefPostindexReg(r, d, a, _) => (r, reg(d.number()), a, false, true),
        O::RegDerefPreindexRegShift(r, d, a, w) => (r, operand(O::RegShift(d), pc)?, a, true, w),
        O::RegDerefPostindexRegShift(r, d, a, _) => {
            (r, operand(O::RegShift(d), pc)?, a, false, true)
        }
        _ => return None,
    };
    let base = if r.number() == 15 {
        Imm((pc & !3) as i64)
    } else {
        reg(r.number())
    };
    let next = base.clone().bin(if add { "+" } else { "-" }, offset);
    Some((
        if pre { next.clone() } else { base.clone() },
        wb.then_some((base, next)),
    ))
}
fn lift(i: &mut Inst, d: &Instruction, raw: u16, guard: Option<Expr>) -> Option<()> {
    let op = d.opcode;
    let [a, b, c, e] = d.operands;
    let pc = i.address + if d.thumb() { 4 } else { 8 };
    let val = |x| operand(x, pc);
    let cond = guard.or_else(|| cc(d.condition as u8));
    if matches!(op, B | BL | BLX | CBZ | CBNZ) {
        let target = match if matches!(op, CBZ | CBNZ) { b } else { a } {
            O::BranchOffset(n) => i.address.wrapping_add_signed(4 * i64::from(n)),
            O::BranchThumbOffset(n) => {
                // Narrow conditional branches and CBZ include a one-halfword
                // adjustment in yaxpeax, unlike B.n, B.w and BL.
                let adj = if !d.wide() && (op != B || d.condition != C::AL) {
                    2
                } else {
                    0
                };
                (pc - adj).wrapping_add_signed(2 * i64::from(n))
            }
            O::Reg(_) if op == BLX && cond.is_none() => {
                i.indirect = Some(val(a)?);
                i.flow = Flow::Call(None);
                return Some(());
            }
            _ => return None,
        } & 0xffff_ffff;
        i.flow = match op {
            CBZ | CBNZ => Flow::If(
                val(a)?.bin(if op == CBZ { "==" } else { "!=" }, Imm(0)),
                target,
            ),
            B => {
                if let Some(test) = cond {
                    Flow::If(test, target)
                } else {
                    Flow::Jump(target)
                }
            }
            BL if cond.is_none() => Flow::Call(Some(target)),
            _ => return None,
        };
        return Some(());
    }
    if op == BX {
        if cond.is_some() {
            return None;
        }
        let t = val(a)?;
        i.flow = if t == reg(14) {
            Flow::Return
        } else {
            i.indirect = Some(t);
            Flow::Indirect
        };
        return Some(());
    }
    if matches!(op, NOP | IT) {
        return Some(());
    }
    if matches!(op, BKPT | UDF) && cond.is_none() {
        i.flow = Flow::Stop;
        return Some(());
    }
    if matches!(op, PUSH | POP | STM(..) | LDM(..)) {
        if cond.is_some() {
            return None;
        }
        let (base, mask, load, up, pre, wb) = match (op, a, b) {
            (PUSH | POP, O::RegList(m), _) => (reg(13), m, op == POP, op == POP, op == PUSH, true),
            (LDM(u, p, _, false) | STM(u, p, _, false), O::RegWBack(r, w), O::RegList(m))
                if m & (1 << r.number()) == 0 =>
            {
                (reg(r.number()), m, matches!(op, LDM(..)), u, p, w)
            }
            _ => return None,
        };
        let size = 4 * i64::from(mask.count_ones());
        let mut delta = match (up, pre) {
            (true, false) => 0,
            (true, true) => 4,
            (false, true) => -size,
            (false, false) => 4 - size,
        };
        for n in 0..16 {
            if mask & (1 << n) != 0 {
                let p = base.clone().bin("+", Imm(delta));
                delta += 4;
                if load && n == 15 {
                    if base == reg(13) {
                        i.flow = Flow::Return
                    } else {
                        i.indirect = Some(p.unary("load32"));
                        i.flow = Flow::Indirect
                    }
                } else if load {
                    i.assign(reg(n), p.unary("load32"))
                } else {
                    i.effects.push(Effect::Store(32, p, reg(n)))
                }
            }
        }
        if wb {
            i.assign(
                base.clone(),
                base.bin(if up { "+" } else { "-" }, Imm(size)),
            )
        }
        return Some(());
    }
    if matches!(op, CMP | TST | TEQ | CMN) {
        if cond.is_some() {
            return None;
        }
        i.effects.push(if op == CMP {
            Effect::Compare(val(a)?, val(b)?, 32)
        } else {
            Effect::ZeroTest(
                val(a)?.bin(
                    match op {
                        TST => "&",
                        TEQ => "^",
                        _ => "+",
                    },
                    val(b)?,
                ),
                32,
            )
        });
        return Some(());
    }
    if matches!(op, LDRD | STRD) {
        if cond.is_some() {
            return None;
        }
        let (p, wb) = memory(c, pc)?;
        if wb.is_some() {
            return None;
        }
        let q = p.clone().bin("+", Imm(4));
        let lo = val(a)?;
        let hi = val(b)?;
        if op == LDRD {
            if let Reg(ref r, _) = lo
                && super::frame::references(&q, r)
            {
                return None;
            }
            i.assign(lo, p.unary("load32"));
            i.assign(hi, q.unary("load32"));
        } else {
            i.effects.push(Effect::Store(32, p, lo));
            i.effects.push(Effect::Store(32, q, hi))
        }
        return Some(());
    }
    let dst = val(a)?;
    let mut update = None;
    let (x, y) = if c == O::Nothing { (a, b) } else { (b, c) };
    let result = match op {
        LDR | LDRH | LDRB | LDRSH | LDRSB | STR | STRB | STRH => {
            let (p, wb) = memory(b, pc)?;
            if wb.is_some() && cond.is_some() {
                return None;
            }
            update = wb;
            let width = match op {
                LDR | STR => 32,
                LDRH | LDRSH | STRH => 16,
                _ => 8,
            };
            if matches!(op, STR | STRH | STRB) {
                if cond.is_some() {
                    return None;
                }
                i.effects.push(Effect::Store(width, p, dst));
                if let Some((r, v)) = update {
                    i.assign(r, v)
                }
                return Some(());
            }
            let v = p.unary(format!("load{width}"));
            if matches!(op, LDRSB | LDRSH) {
                v.unary(format!("i{width}"))
            } else {
                v
            }
        }
        MOV => val(b)?,
        MOVT => dst
            .clone()
            .bin("&", Imm(65535))
            .bin("|", val(b)?.bin("<<", Imm(16))),
        MVN => val(b)?.unary("~"),
        ADR => Imm((pc & !3) as i64).bin("+", val(b)?),
        UXTB | UXTH | SXTB | SXTH if c == O::Nothing || c == O::Ror(0) => val(b)?.unary(match op {
            UXTB => "u8",
            UXTH => "u16",
            SXTB => "i8",
            _ => "i16",
        }),
        UBFX | SBFX => {
            let (Imm(lsb), Imm(width)) = (val(c)?, val(e)?) else {
                return None;
            };
            if !(1..=32).contains(&width) || !(0..=32 - width).contains(&lsb) {
                return None;
            }
            if op == UBFX {
                val(b)?
                    .bin(">>", Imm(lsb))
                    .bin("&", Imm((1i64 << width) - 1))
            } else {
                val(b)?
                    .bin("<<", Imm(32 - width - lsb))
                    .unary("i32")
                    .bin("asr", Imm(32 - width))
            }
        }
        REV => val(b)?.unary("bswap32"),
        CLZ => val(b)?.unary("clz32"),
        RSB => val(y)?.bin("-", val(x)?),
        BIC => val(x)?.bin("&", val(y)?.unary("~")),
        UDIV | SDIV => val(b)?.bin(if op == UDIV { "udiv32" } else { "sdiv32" }, val(c)?),
        MLA => val(b)?.bin("*", val(c)?).bin("+", val(e)?),
        ADD | SUB | MUL | AND | EOR | ORR => val(x)?.bin(
            match op {
                ADD => "+",
                SUB => "-",
                MUL => "*",
                AND => "&",
                EOR => "^",
                _ => "|",
            },
            val(y)?,
        ),
        LSL | LSR | ASR | ROR => {
            let amount = match val(y)? {
                v @ Imm(_) => v,
                v => v.unary("u8"),
            };
            let lhs = val(x)?;
            match op {
                ASR => lhs.unary("i32").bin("asr", amount),
                ROR => lhs.bin("ror32", amount),
                LSL => lhs.bin("<<", amount),
                _ => lhs.bin(">>", amount),
            }
        }
        _ => return None,
    };
    if matches!(a,O::Reg(r) if r.number()==15) {
        if cond.is_some() {
            return None;
        }
        i.flow = if result == reg(14) || op == LDR && matches!(&update,Some((r,_)) if *r==reg(13)) {
            Flow::Return
        } else {
            i.indirect = Some(result);
            Flow::Indirect
        };
    } else {
        let narrow = d.thumb() && !d.wide();
        let flags = if narrow {
            raw < 0x4400 && cond.is_none()
        } else {
            d.s()
        };
        if flags {
            if cond.is_some() {
                return None;
            }
            i.effects.push(if op == SUB {
                Effect::Compare(val(x)?, val(y)?, 32)
            } else {
                Effect::ZeroTest(result.clone(), 32)
            });
        }
        if matches!(&update,Some((r,_)) if *r==dst) {
            return None;
        }
        let v = if let Some(test) = cond {
            test.select(result, dst.clone())
        } else {
            result
        };
        i.assign(dst, v);
    }
    if let Some((r, v)) = update {
        i.assign(r, v)
    }
    Some(())
}

// VFP single-precision scalar operations. Keep the raw S-register bits
// through VMOV. Explicit helpers distinguish conversion from bit transfer
// and leave FPSCR-dependent rounding to the floating-point environment.
fn float_scalar(i: &mut Inst, a: u16, b: u16) -> Option<()> {
    let s = |n: u16| Reg(format!("s{n}"), 32);
    if a & 0xffe0 == 0xee00 && b & 0x0f7f == 0x0a10 {
        let core = (b >> 12) as u8;
        if core == 13 || core == 15 {
            return None;
        }
        let single = s(((a & 15) << 1) | ((b >> 7) & 1));
        if a & 16 == 0 {
            i.assign(single, reg(core));
        } else {
            i.assign(reg(core), single);
        }
        return Some(());
    }
    let dst = s(((b >> 12) << 1) | ((a >> 6) & 1));
    let src = s(((b & 15) << 1) | ((b >> 5) & 1));
    let value = match (a & 0xffbf, b & 0x0fd0) {
        (0xeeb8, 0x0ac0) => src.unary("vfp_i32_to_f32"),
        (0xeeb8, 0x0a40) => src.unary("vfp_u32_to_f32"),
        (0xeebd, 0x0ac0) => src.unary("vfp_f32_to_i32_rtz"),
        (0xeebc, 0x0ac0) => src.unary("vfp_f32_to_u32_rtz"),
        _ if b & 0x0f50 == 0x0a00 => {
            let left = s(((a & 15) << 1) | ((b >> 7) & 1));
            let op = match a & 0xffb0 {
                0xee20 => "vfp_mul_f32",
                0xee80 => "vfp_div_f32",
                _ => return None,
            };
            left.bin(op, src)
        }
        _ => return None,
    };
    i.assign(dst, value);
    Some(())
}

fn float_transfer(i: &mut Inst, a: u16, b: u16) -> Option<()> {
    let double = b & 0x100 != 0;
    let bit = (a >> 6) & 1;
    let start = if double {
        (bit << 4) | (b >> 12)
    } else {
        ((b >> 12) << 1) | bit
    };
    let width = if double { 64 } else { 32 };
    let base = (a & 15) as u8;
    let load = a & 16 != 0;
    let size = i64::from(b & 255) * 4;
    let fp = |n| Reg(format!("{}{n}", if double { "d" } else { "s" }), width);
    let address = i.address;
    let mut transfer = |n, p: Expr| {
        if load {
            i.assign(fp(n), p.unary(format!("load{width}")))
        } else {
            i.effects.push(Effect::Store(width, p, fp(n)))
        }
    };
    match a & 0xffbf {
        0xed2d | 0xecbd => {
            let step = i64::from(width / 8);
            let count = size / step;
            if size % step != 0 || count == 0 || i64::from(start) + count > 32 {
                return None;
            }
            for n in 0..count {
                transfer(
                    start + n as u16,
                    reg(13).bin("+", Imm(n * step - if load { 0 } else { size })),
                );
            }
            i.assign(
                reg(13),
                reg(13).bin(if load { "+" } else { "-" }, Imm(size)),
            );
        }
        _ if a & 0xff20 == 0xed00 => {
            let r = if base == 15 {
                Imm(((address + 4) & !3) as i64)
            } else {
                reg(base)
            };
            transfer(
                start,
                r.bin(if a & 128 != 0 { "+" } else { "-" }, Imm(size)),
            );
        }
        _ => return None,
    }
    Some(())
}

pub fn decode(
    data: &[u8],
    pc: u64,
    thumb: bool,
    predicates: &mut BTreeMap<u64, u8>,
) -> Option<Inst> {
    if !pc.is_multiple_of(if thumb { 2 } else { 4 }) {
        return None;
    }
    if thumb && let Some((a, b)) = uda_core::thumb_vfp(data) {
        let mut i = Inst::new(pc, 4, format!(".inst.w 0x{a:04x}{b:04x}"))?;
        if predicates.remove(&pc).is_some()
            || float_transfer(&mut i, a, b)
                .or_else(|| float_scalar(&mut i, a, b))
                .is_none()
        {
            i.opaque()
        }
        return Some(i);
    }
    let d = InstDecoder::default()
        .with_thumb_mode(thumb)
        .decode(&mut U8Reader::new(data))
        .ok()?;
    let raw = u16::from_le_bytes(data.get(..2)?.try_into().ok()?);
    let mut i = Inst::new(pc, if thumb && !d.wide() { 2 } else { 4 }, d.to_string())?;
    if d.opcode == IT {
        let mut state = raw as u8;
        let mut off = 2;
        while state & 15 != 0 {
            let h = u16::from_le_bytes(data.get(off..off + 2)?.try_into().ok()?);
            predicates.insert(pc + off as u64, state >> 4);
            off += if h >= 0xe800 { 4 } else { 2 };
            state = (state & 0xe0) | ((state << 1) & 31);
        }
    }
    if lift(&mut i, &d, raw, predicates.remove(&pc).and_then(cc)).is_none() {
        i.effects.clear();
        i.opaque();
        if matches!(d.opcode, TBB | TBH | BX | BXJ | B | LDM(..) | POP)
            && (matches!(d.opcode, TBB | TBH | BX | BXJ | B)
                || d.operands
                    .iter()
                    .any(|o| matches!(o,O::RegList(mask) if mask&0x8000!=0)))
        {
            i.flow = Flow::Indirect
        }
    }
    Some(i)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn thumb(bytes: &[u8]) -> Inst {
        decode(bytes, 0x1000, true, &mut BTreeMap::new()).unwrap()
    }

    #[test]
    fn arm32_targets_use_architectural_pc() {
        assert!(matches!(thumb(&[0xfe, 0xe7]).flow, Flow::Jump(0x1000)));
        assert!(matches!(
            thumb(&[0, 0xd1]).flow,
            Flow::If(Condition("!="), 0x1004)
        ));
        assert!(matches!(thumb(&[0, 0xb1]).flow, Flow::If(_, 0x1004)));
        assert!(matches!(
            thumb(&[0, 0xf0, 0, 0xf8]).flow,
            Flow::Call(Some(0x1004))
        ));
        let a = decode(&[0, 0, 0, 0xeb], 0x1000, false, &mut BTreeMap::new()).unwrap();
        assert!(matches!(a.flow, Flow::Call(Some(0x1008))));
        assert!(matches!(thumb(&[0x70, 0x47]).flow, Flow::Return));
        assert!(matches!(thumb(&[0x98, 0x47]).flow, Flow::Call(None)));
        assert!(decode(&[0x70, 0x47], 1, true, &mut BTreeMap::new()).is_none());
        assert!(decode(&[0, 0xf0], 0, true, &mut BTreeMap::new()).is_none());
    }

    #[test]
    fn arm32_stack_transfers_and_vfp() {
        let push = thumb(&[0x10, 0xb5]);
        assert!(
            matches!(&push.effects[..],[Effect::Store(32,_,r),Effect::Store(32,_,l),Effect::Set(s,32,_)] if r==&reg(4)&&l==&reg(14)&&s=="sp")
        );
        let pop = thumb(&[0x10, 0xbd]);
        assert!(matches!(pop.flow, Flow::Return));
        assert!(
            matches!(&pop.effects[..],[Effect::Set(r,32,_),Effect::Set(s,32,_)] if r=="r4"&&s=="sp")
        );
        assert!(
            matches!(&thumb(&[0x2d,0xed,2,0x8b]).effects[..],[Effect::Store(64,_,Reg(r,64)),Effect::Set(s,32,_)] if r=="d8"&&s=="sp")
        );
        assert!(matches!(
            &thumb(&[0x60, 0xee, 0, 0x6a]).effects[..],
            [Effect::Set(dst,32,Binary("vfp_mul_f32",_,_))] if dst=="s13"
        ));
        // VNMUL and the double-width variant have different semantics.
        for b in [[0x60, 0xee, 0x40, 0x6a], [0x60, 0xee, 0, 0x6b]] {
            assert!(matches!(thumb(&b).effects.as_slice(), [Effect::Opaque]));
        }
    }

    #[test]
    fn arm32_it_preserves_old_values() {
        let data = [0x0c, 0xbf, 1, 0x20, 2, 0x20];
        let mut states = BTreeMap::new();
        decode(&data, 0, true, &mut states).unwrap();
        for (pos, cc) in [(2, "=="), (4, "!=")] {
            let i = decode(&data[pos..], pos as u64, true, &mut states).unwrap();
            assert!(
                matches!(&i.effects[..],[Effect::Set(r,32,Select(cond,_,old))] if r=="r0"&&**cond==Condition(cc)&&**old==reg(0))
            );
        }
        assert!(states.is_empty());
    }

    #[test]
    fn thumb_division_keeps_width_and_signedness() {
        for (opcode, op) in [(0xb2, "udiv32"), (0x92, "sdiv32")] {
            let ins = thumb(&[opcode, 0xfb, 0xf3, 0xf1]);
            assert!(
                matches!(ins.effects.as_slice(),[Effect::Set(dst,32,Binary(kind,a,b))] if dst=="r1" && *kind==op && **a==reg(2) && **b==reg(3)),
                "{:?}",
                ins.effects
            );
        }
    }

    #[test]
    fn thumb_scalar_vfp_operands_are_not_integer_arithmetic() {
        let high = Reg("s31".into(), 32);
        let low = Reg("s0".into(), 32);
        for (bytes, dst, value) in [
            ([0x0f, 0xee, 0x90, 0xca], high.clone(), reg(12)),
            ([0x1f, 0xee, 0x90, 0xca], reg(12), high.clone()),
            (
                [0xf8, 0xee, 0xef, 0xfa],
                high.clone(),
                high.clone().unary("vfp_i32_to_f32"),
            ),
            (
                [0xbd, 0xee, 0xc0, 0x0a],
                low.clone(),
                low.clone().unary("vfp_f32_to_i32_rtz"),
            ),
            (
                [0xcf, 0xee, 0xaf, 0xfa],
                high.clone(),
                high.clone().bin("vfp_div_f32", high),
            ),
        ] {
            let ins = thumb(&bytes);
            assert!(
                matches!(ins.effects.as_slice(),[Effect::Set(d,32,v)] if Reg(d.clone(),32)==dst && *v==value),
                "{:?}",
                ins.effects
            );
        }
    }
}
