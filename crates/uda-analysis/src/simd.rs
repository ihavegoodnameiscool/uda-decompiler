//! Integer SIMD intrinsics. A lane calculation must not carry into adjacent
//! lanes. Bit moves between SIMD and integer registers have no FP conversion.
use super::*;
use yaxpeax_arm::armv8::a64::{Opcode, Opcode::*, Operand as O, SIMDSizeCode as S, SizeCode};

fn bits(s: S) -> u8 {
    match s {
        S::B => 8,
        S::H => 16,
        S::S => 32,
        S::D => 64,
        S::Q => 128,
    }
}
pub(super) fn vector(o: O) -> Option<(Expr, u8, u8)> {
    let O::SIMDRegisterElements(size, n, lane) = o else {
        return None;
    };
    let w = bits(size);
    Some((Expr::Reg(format!("v{n}"), w), w, bits(lane)))
}
pub(super) fn decode(op: Opcode, [a, b, c, d]: [O; 4]) -> Option<(Expr, Expr)> {
    use Expr::*;
    if op == FMOV {
        let scalar = |o| match o {
            O::Register(sz, n) => {
                let w = if sz == SizeCode::X { 64 } else { 32 };
                Some((
                    if n == 31 {
                        Imm(0)
                    } else {
                        Reg(format!("x{n}"), w)
                    },
                    w,
                ))
            }
            O::SIMDRegister(sz, n) => Some((Reg(format!("v{n}"), bits(sz)), bits(sz))),
            _ => None,
        };
        let (dst, w) = scalar(a)?;
        let (src, k) = scalar(b)?;
        return (w == k && matches!(w, 32 | 64)).then_some((dst, src));
    }
    // Lane loads and inserts preserve the other half of the destination.
    let insert = |n, lane, value| {
        let dst = Reg(format!("v{n}"), 128);
        let op = match lane {
            0 => "set_low64",
            1 => "set_high64",
            _ => return None,
        };
        Some((dst.clone(), dst.bin(op, value)))
    };
    match (op, a, b) {
        (LD1, O::SIMDRegisterGroupLane(n, S::D, 1, lane), O::RegPreIndex(r, 0, false)) => {
            return insert(n, lane, arm::base(r).unary("load64"));
        }
        (INS, O::SIMDRegisterElementsLane(S::Q, n, S::D, lane), O::Register(SizeCode::X, r)) => {
            return insert(
                n,
                lane,
                if r == 31 {
                    Imm(0)
                } else {
                    Reg(format!("x{r}"), 64)
                },
            );
        }
        (UMAXV | ADDV, O::SIMDRegister(size, n), _) => {
            let (x, 128, lane) = vector(b)? else {
                return None;
            };
            let name = match (op, size, lane) {
                (UMAXV, S::B, 8) => "umax_16x8",
                (UMAXV, S::S, 32) => "umax_4x32",
                (ADDV, S::H, 16) => "sum_8x16",
                _ => return None,
            };
            return Some((Reg(format!("v{n}"), lane), x.unary(name)));
        }
        _ => {}
    }
    if let (ADDP, O::SIMDRegister(S::D, n)) = (op, a) {
        let (x, 128, 64) = vector(b)? else {
            return None;
        };
        return Some((Reg(format!("v{n}"), 64), x.unary("sum_2x64")));
    }
    let (dst, w, l) = vector(a)?;
    let same = |o| {
        let (r, x, y) = vector(o)?;
        (x == w && y == l).then_some(r)
    };
    let result = match op {
        MOVI | DUP => {
            let v = match (op, b) {
                (DUP, O::Register(sz, n)) => {
                    if n == 31 {
                        Imm(0)
                    } else {
                        Reg(format!("x{n}"), if sz == SizeCode::X { 64 } else { 32 })
                    }
                }
                (MOVI, O::ImmShift(x, shift)) if shift < l => {
                    Imm((x as i64).checked_shl(shift.into())?)
                }
                (MOVI, O::Imm64(x)) if l == 64 => Imm(x as i64),
                _ => return None,
            };
            v.unary(format!("splat_{}x{l}", w / l))
        }
        ADD | SUB | CMEQ | CMGT => {
            let name = match (op, w, l) {
                (ADD, 128, 64) => "add_2x64",
                (ADD, 128, 32) => "add_4x32",
                (ADD, 128, 16) => "add_8x16",
                (ADD, 128, 8) => "add_16x8",
                (SUB, 128, 64) => "sub_2x64",
                (SUB, 128, 32) => "sub_4x32",
                (SUB, 128, 16) => "sub_8x16",
                (SUB, 128, 8) => "sub_16x8",
                (CMEQ, 128, 8) => "eq_mask_16x8",
                (CMEQ, 64, 8) => "eq_mask_8x8",
                (CMGT, 128, 8) => "sgt_mask_16x8",
                (CMGT, 64, 8) => "sgt_mask_8x8",
                _ => return None,
            };
            let rhs = if matches!(c, O::Imm64(0) | O::Immediate(0)) {
                Imm(0)
            } else {
                same(c)?
            };
            same(b)?.bin(name, rhs)
        }
        EXT if (w, l) == (128, 8) && matches!(d, O::Imm16(8)) => {
            same(b)?.bin("extract_bytes_8", same(c)?)
        }
        ZIP1 if (w, l) == (128, 8) => same(b)?.bin("zip_low_16x8", same(c)?),
        UMAXP if (w, l) == (128, 8) => same(b)?.bin("pair_umax_16x8", same(c)?),
        CMHI if (w, l) == (128, 32) => same(b)?.bin("ugt_mask_4x32", same(c)?),
        BIC if (w, l) == (64, 16) => {
            let O::ImmShift(x, shift @ (0 | 8)) = b else {
                return None;
            };
            let mask = Imm((x as i64) << shift).unary("splat_4x16");
            dst.clone().bin("&", mask.unary("~"))
        }
        USHL if (w, l) == (128, 64) => same(b)?.bin("ushl_2x64", same(c)?),
        USHR if (w, l) == (128, 64) => {
            let O::Immediate(n @ 1..=64) = c else {
                return None;
            };
            same(b)?.unary(format!("ushr_2x64_{n}"))
        }
        NOT if l == 8 => same(b)?.unary("~"),
        AND | ORR | EOR => same(b)?.bin(
            match op {
                AND => "&",
                ORR => "|",
                _ => "^",
            },
            same(c)?,
        ),
        USHLL | USHLL2 if w == 128 => {
            let (src, width, lane) = vector(b)?;
            let O::Immediate(shift) = c else { return None };
            if l != 2 * lane
                || shift >= u32::from(lane)
                || width != if op == USHLL { 64 } else { 128 }
            {
                return None;
            }
            let half = if op == USHLL { "low" } else { "high" };
            src.unary(format!("widen_{half}_u{lane}_lsl{shift}"))
        }
        SHRN if w == 64 => {
            let (src, 128, lane) = vector(b)? else {
                return None;
            };
            let O::Immediate(shift) = c else { return None };
            if lane != 2 * l || shift == 0 || shift > u32::from(l) {
                return None;
            }
            src.unary(format!("narrow_u{lane}_lsr{shift}"))
        }
        _ => return None,
    };
    Some((dst, result))
}

// LD4 .2d reads two consecutive structures of four 64-bit elements.
// Preserve memory order and perform any writeback after all eight reads.
pub(super) fn load_four(i: &mut Inst, group: O, addr: O) -> Option<()> {
    use Expr::*;
    let O::SIMDRegisterGroup(S::Q, first, S::D, 4) = group else {
        return None;
    };
    let (base, advance) = match addr {
        O::RegPreIndex(n, 0, false) => (arm::base(n), false),
        O::RegPostIndex(n, 64) => (arm::base(n), true),
        _ => return None,
    };
    let temp = |n| Reg(format!("element_{n}"), 64);
    for k in 0..8 {
        i.assign(temp(k), base.clone().bin("+", Imm(8 * k)).unary("load64"));
    }
    for k in 0..4 {
        let dst = Reg(format!("v{}", (first + k) % 32), 128);
        let n = i64::from(k);
        i.assign(dst, temp(n).bin("pack_2x64", temp(n + 4)));
    }
    if advance {
        i.assign(base.clone(), base.bin("+", Imm(64)));
    }
    Some(())
}
