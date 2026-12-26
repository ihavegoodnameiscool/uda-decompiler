//! Integer components of mixed NEON kernels. Widen before multiplying.
//! Narrow after shifting and preserve the low half for *2 destinations.
use super::*;
use crate::simd::vector;

pub(super) fn decode(code: Opcode, a: O, b: O, c: O) -> Option<(Expr, Expr)> {
    if matches!(code, UMOV | SMOV) {
        let (dst, k) = integer(a)?;
        let O::SIMDRegisterElementsLane(_, n, s, j) = b else {
            return None;
        };
        let w = match s {
            S::B => 8,
            S::H => 16,
            S::S => 32,
            S::D => 64,
            _ => return None,
        };
        if j >= 128 / w || k < w {
            return None;
        }
        let value = Reg(format!("v{n}"), 128).bin(">>", Imm((w * j).into()));
        return Some((
            dst,
            value.unary(format!("{}{w}", if code == UMOV { "u" } else { "i" })),
        ));
    }
    let (dst, width, w) = vector(a)?;
    let lanes = width / w;
    let shape = format!("{lanes}x{w}");
    let read = |o| {
        let (v, bits, k) = vector(o)?;
        (bits == width && k == w).then_some(v)
    };
    let shift = || {
        if let O::Immediate(k) = c {
            u8::try_from(k).ok()
        } else {
            None
        }
    };
    let v = match code {
        SHL | USHR | SSHR => {
            let n = shift()?;
            if n > w {
                return None;
            }
            let k = match code {
                SHL => "ishl",
                USHR => "ishr",
                _ => "isar",
            };
            op(format!("{k}{shape}_{n}"), [read(b)?])
        }
        SHRN | SHRN2 | XTN | XTN2 => {
            let (x, 128, k) = vector(b)? else { return None };
            if k != w * 2 {
                return None;
            }
            let n = if matches!(code, XTN | XTN2) {
                0
            } else {
                shift()?
            };
            if n > w {
                return None;
            }
            let lower = op(format!("inarrow{}x{k}_{n}", 128 / k), [x]);
            if matches!(code, SHRN2 | XTN2) {
                op("mergehi", [dst.clone(), lower])
            } else {
                lower
            }
        }
        SSHLL | SSHLL2 | USHLL | USHLL2 | SMULL | SMULL2 | UMULL | UMULL2 | SMLAL | SMLAL2
        | UMLAL | UMLAL2 | SADDL | SADDL2 | UADDL | UADDL2 | SSUBL | SSUBL2 | USUBL | USUBL2
        | SADDW | SADDW2 | SSUBW | SSUBW2
            if width == 128 =>
        {
            let hi = matches!(
                code,
                SSHLL2
                    | USHLL2
                    | SMULL2
                    | UMULL2
                    | SMLAL2
                    | UMLAL2
                    | SADDL2
                    | UADDL2
                    | SSUBL2
                    | USUBL2
                    | SADDW2
                    | SSUBW2
            );
            let signed = matches!(
                code,
                SSHLL
                    | SSHLL2
                    | SMULL
                    | SMULL2
                    | SMLAL
                    | SMLAL2
                    | SADDL
                    | SADDL2
                    | SSUBL
                    | SSUBL2
                    | SADDW
                    | SADDW2
                    | SSUBW
                    | SSUBW2
            );
            let widen = |o| {
                let (x, bits, k) = vector(o)?;
                if w != 2 * k || bits != if hi { 128 } else { 64 } {
                    return None;
                }
                let x = if hi { x.bin(">>", Imm(64)) } else { x };
                Some(op(
                    format!("i{}wide{shape}", if signed { "s" } else { "u" }),
                    [x],
                ))
            };
            let x = if matches!(code, SADDW | SADDW2 | SSUBW | SSUBW2) {
                read(b)?
            } else {
                widen(b)?
            };
            if matches!(code, SSHLL | SSHLL2 | USHLL | USHLL2) {
                let n = shift()?;
                if n >= w / 2 {
                    return None;
                }
                if n == 0 {
                    x
                } else {
                    op(format!("ishl{shape}_{n}"), [x])
                }
            } else {
                let kind = match code {
                    SADDL | SADDL2 | UADDL | UADDL2 | SADDW | SADDW2 => "add",
                    SSUBL | SSUBL2 | USUBL | USUBL2 | SSUBW | SSUBW2 => "sub",
                    _ => "mul",
                };
                let product = op(format!("i{kind}{shape}"), [x, widen(c)?]);
                if matches!(code, SMLAL | SMLAL2 | UMLAL | UMLAL2) {
                    op(format!("iadd{shape}"), [dst.clone(), product])
                } else {
                    product
                }
            }
        }
        NEG => op(format!("ineg{shape}"), [read(b)?]),
        MUL | ADD | SUB | UQSUB | CMGT | CMEQ | CMHI | CMHS | UMAX | UMIN | SMAX | SMIN | ZIP1
        | ZIP2 | UZP1 | UZP2 | TRN1 | TRN2 => {
            let k = match code {
                MUL => "mul",
                ADD => "add",
                SUB => "sub",
                UQSUB => "subsat",
                CMGT => "gt",
                CMEQ => "eq",
                CMHI => "ugt",
                CMHS => "uge",
                UMAX => "max",
                UMIN => "min",
                SMAX => "smax",
                SMIN => "smin",
                ZIP1 => "ziplo",
                ZIP2 => "ziphi",
                UZP1 => "uzplo",
                UZP2 => "uzphi",
                TRN1 => "trnlo",
                _ => "trnhi",
            };
            let rhs = if matches!(c, O::Immediate(0) | O::Imm64(0)) {
                Imm(0)
            } else {
                read(c)?
            };
            op(format!("i{k}{shape}"), [read(b)?, rhs])
        }
        _ => return None,
    };
    Some((dst, v))
}
