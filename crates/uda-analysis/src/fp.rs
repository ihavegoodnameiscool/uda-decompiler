//! Explicit bit production and consumption for the SIMD register file.
//! FP results use IEEE encodings in registers. Only arithmetic reinterprets
//! the bits as numbers. Packed ops specify both element and active widths.
use super::{
    Abi, Effect,
    Expr::{self, *},
    Flow, Graph, Inst,
};
use yaxpeax_arm::armv8::a64::{Opcode, Opcode::*, Operand as O, SIMDSizeCode as S, SizeCode};

pub(crate) mod math_tail;
mod neon;
pub(crate) mod propagate;

pub(super) fn op(name: impl Into<String>, args: impl IntoIterator<Item = Expr>) -> Expr {
    args.into_iter()
        .reduce(|a, b| a.bin("fp_args", b))
        .unwrap()
        .unary(format!("fp_{}", name.into()))
}

fn scalar(o: O) -> Option<(Expr, u8)> {
    let O::SIMDRegister(s, n) = o else {
        return None;
    };
    let w = match s {
        S::S => 32,
        S::D => 64,
        _ => return None,
    };
    Some((Reg(format!("v{n}"), w), w))
}
fn integer(o: O) -> Option<(Expr, u8)> {
    let O::Register(s, n) = o else { return None };
    let w = if s == SizeCode::X { 64 } else { 32 };
    Some((
        if n == 31 {
            Imm(0)
        } else {
            Reg(format!("x{n}"), w)
        },
        w,
    ))
}

pub(super) fn compare(i: &mut Inst, arm: bool, w: u8, x: Expr, y: Expr) {
    let r = Reg(if arm { "arm_fpcc" } else { "x86_fpcc" }.into(), 64);
    i.assign(r.clone(), op(format!("cmp{w}"), [x, y]));
    i.effects.push(Effect::Compare(r, Imm(0), 32));
}

// One-hot comparison result. Keep unordered separate: x86 sets ZF, PF,
// CF together, while ARM sets C and V with Z and N clear.
pub(super) fn test(r: &str, cc: &str) -> Option<String> {
    let mask = mask(r, cc)?;
    Some(format!("({r} & {mask}) != 0"))
}
fn mask(r: &str, cc: &str) -> Option<u32> {
    // FCCMP has a full four-bit NZCV alternative, including combinations
    // no ordinary float comparison can produce. Reserve bits 4..19 for
    // that one-hot alternative, keeping bits 0..3 for comparison outcomes.
    let conditional = r == "arm_cond_fpcc";
    let mut mask = match (if conditional { "arm_fpcc" } else { r }, cc) {
        ("arm_fpcc", "==") => 2,
        ("arm_fpcc", "!=") => 13,
        ("arm_fpcc", "mi" | "u<") => 1,
        ("arm_fpcc", "pl" | "u>=") => 14,
        ("arm_fpcc", "vs") => 8,
        ("arm_fpcc", "vc") => 7,
        ("arm_fpcc", "u>") => 12,
        ("arm_fpcc", "u<=") => 3,
        ("arm_fpcc", ">=") => 6,
        ("arm_fpcc", "<") => 9,
        ("arm_fpcc", ">") => 4,
        ("arm_fpcc", "<=") => 11,
        ("x86_fpcc", "==" | "<=") => 10,
        ("x86_fpcc", "!=" | ">") => 5,
        ("x86_fpcc", "u<") => 9,
        ("x86_fpcc", "u>=") => 6,
        ("x86_fpcc", "u>") => 4,
        ("x86_fpcc", "u<=") => 11,
        ("x86_fpcc", "parity") => 8,
        ("x86_fpcc", "no_parity") => 7,
        ("x86_fpcc", "mi" | "vs" | "<") => 0,
        ("x86_fpcc", "pl" | "vc" | ">=") => 15,
        _ => return None,
    };
    if conditional {
        for flags in 0..16 {
            if crate::arm::nzcv_condition(flags, cc)? {
                mask |= 1 << (4 + flags);
            }
        }
    }
    Some(mask)
}

pub(super) fn arm(i: &mut Inst, code: Opcode, [a, b, c, d]: [O; 4]) -> Option<()> {
    if matches!(code, FCCMP | FCCMPE) {
        let (x, w) = scalar(a)?;
        let (y, k) = scalar(b)?;
        let (O::Immediate(flags @ 0..=15), O::ConditionCode(cc)) = (c, d) else {
            return None;
        };
        if w != k {
            return None;
        }
        let cmp = op(format!("cmp{w}"), [x, y]);
        let value = if cc < 14 {
            Condition(crate::arm::CC[cc as usize]).select(cmp, Imm(1 << (4 + flags)))
        } else {
            cmp
        };
        let r = Reg("arm_cond_fpcc".into(), 64);
        i.assign(r.clone(), value);
        i.effects.push(Effect::Compare(r, Imm(0), 32));
        return Some(());
    }
    if matches!(code, FCMP | FCMPE) {
        let (x, w) = scalar(a)?;
        let y = if matches!(b,O::ImmediateDouble(f) if f==0.) {
            Imm(0)
        } else {
            let (y, k) = scalar(b)?;
            if w != k {
                return None;
            }
            y
        };
        compare(i, true, w, x, y);
        return Some(());
    }
    if let Some((dst, value)) = neon::decode(code, a, b, c) {
        i.assign(dst, value);
        return Some(());
    }
    if matches!(
        code,
        FCVTZS | FCVTZU | FCVTPS | FCVTPU | FCVTMS | FCVTMU | FCVTAS | FCVTAU
    ) && matches!(c, O::Nothing)
        && scalar(b).is_some()
    {
        let (dst, k) = integer(a).or_else(|| scalar(a))?;
        let (mut src, w) = scalar(b)?;
        let signed = if matches!(code, FCVTZS | FCVTPS | FCVTMS | FCVTAS) {
            "i"
        } else {
            "u"
        };
        let round = match code {
            FCVTPS | FCVTPU => Some("ceil"),
            FCVTMS | FCVTMU => Some("floor"),
            FCVTAS | FCVTAU => Some("round"),
            _ => None,
        };
        if let Some(k) = round {
            src = op(format!("{k}{w}"), [src]);
        }
        i.assign(dst, op(format!("sat{w}_{signed}{k}"), [src]));
        return Some(());
    }
    if let (INS, O::SIMDRegisterElementsLane(_, n, s, k), O::SIMDRegisterElementsLane(_, m, t, j)) =
        (code, a, b)
    {
        let w = match s {
            S::B => 8,
            S::H => 16,
            S::S => 32,
            S::D => 64,
            _ => return None,
        };
        if s != t || k >= 128 / w || j >= 128 / w {
            return None;
        }
        let dst = Reg(format!("v{n}"), 128);
        i.assign(
            dst.clone(),
            op(
                format!("insert{w}_{k}_{j}"),
                [dst, Reg(format!("v{m}"), 128)],
            ),
        );
        return Some(());
    }
    if let Some((dst, w)) = scalar(a) {
        let read = |o| {
            let (v, k) = scalar(o)?;
            (w == k).then_some(v)
        };
        let expr = match code {
            FMOV => {
                let O::ImmediateDouble(f) = b else {
                    return None;
                };
                Imm(if w == 32 {
                    (f as f32).to_bits() as i64
                } else {
                    f.to_bits() as i64
                })
            }
            MOVI if w == 64 => {
                let O::Imm64(v) = b else { return None };
                Imm(v as i64)
            }
            USHR if w == 64 => {
                let O::Imm16(k @ 1..=64) = c else {
                    return None;
                };
                // The architectural shift by the full width yields zero.
                // Never emit a C shift by the width of its operand.
                let src = read(b)?;
                if k == 64 {
                    Imm(0)
                } else {
                    src.bin(">>", Imm(k.into()))
                }
                .unary("u64")
            }
            DUP => {
                let O::SIMDRegisterElementsLane(_, n, t, k) = b else {
                    return None;
                };
                if !matches!((t, w), (S::S, 32) | (S::D, 64)) || k >= 128 / w {
                    return None;
                }
                Reg(format!("v{n}"), 128)
                    .bin(">>", Imm((k * w).into()))
                    .unary(format!("u{w}"))
            }
            FRINTP | FRINTM | FRINTZ | FRINTA => {
                let kind = match code {
                    FRINTP => "ceil",
                    FRINTM => "floor",
                    FRINTZ => "fix",
                    _ => "round",
                };
                op(format!("{kind}{w}"), [read(b)?])
            }
            FADDP => {
                let (v, width, lane) = super::simd::vector(b)?;
                if width != 2 * w || lane != w {
                    return None;
                }
                op(format!("add{w}"), [v.clone(), v.bin(">>", Imm(w.into()))])
            }
            FMUL | FMLA | FMLS if matches!(c, O::SIMDRegisterElementsLane(..)) => {
                let O::SIMDRegisterElementsLane(_, n, s, k) = c else {
                    return None;
                };
                if !matches!((s, w), (S::S, 32) | (S::D, 64)) || k >= 128 / w {
                    return None;
                }
                let y = Reg(format!("v{n}"), 128).bin(">>", Imm((k * w).into()));
                let x = read(b)?;
                if code == FMUL {
                    op(format!("mul{w}"), [x, y])
                } else {
                    let x = if code == FMLS {
                        op(format!("neg{w}"), [x])
                    } else {
                        x
                    };
                    op(format!("fma{w}"), [x, y, dst.clone()])
                }
            }
            FMAX | FMIN | FMINNM | FMAXNM => op(
                format!(
                    "{}{w}",
                    match code {
                        FMAX => "amax",
                        FMIN => "amin",
                        FMINNM => "nmin",
                        _ => "nmax",
                    }
                ),
                [read(b)?, read(c)?],
            ),
            FABD => op(
                format!("abs{w}"),
                [op(format!("sub{w}"), [read(b)?, read(c)?])],
            ),
            FNMUL => op(
                format!("neg{w}"),
                [op(format!("mul{w}"), [read(b)?, read(c)?])],
            ),
            FADD | FSUB | FMUL | FDIV => op(
                format!(
                    "{}{w}",
                    match code {
                        FADD => "add",
                        FSUB => "sub",
                        FMUL => "mul",
                        _ => "div",
                    }
                ),
                [read(b)?, read(c)?],
            ),
            FNEG | FABS | FSQRT => op(
                format!(
                    "{}{w}",
                    match code {
                        FNEG => "neg",
                        FABS => "abs",
                        _ => "sqrt",
                    }
                ),
                [read(b)?],
            ),
            FMADD | FMSUB | FNMADD | FNMSUB => {
                let mut x = read(b)?;
                let mut z = read(d)?;
                if matches!(code, FMSUB | FNMADD) {
                    x = op(format!("neg{w}"), [x])
                }
                if matches!(code, FNMADD | FNMSUB) {
                    z = op(format!("neg{w}"), [z])
                }
                op(format!("fma{w}"), [x, read(c)?, z])
            }
            FCSEL => {
                let O::ConditionCode(cc) = d else { return None };
                if cc >= 14 {
                    read(b)?
                } else {
                    Condition(super::arm::CC[cc as usize]).select(read(b)?, read(c)?)
                }
            }
            FCVT => {
                let (src, k) = scalar(b)?;
                if w == k {
                    return None;
                }
                op(format!("convert{w}"), [src])
            }
            SCVTF | UCVTF if matches!(c, O::Nothing) => {
                let (src, k) = integer(b).or_else(|| scalar(b))?;
                op(
                    format!("from{}{k}_{w}", if code == SCVTF { "i" } else { "u" }),
                    [src],
                )
            }
            _ => return None,
        };
        i.assign(dst, expr);
        return Some(());
    }
    let (dst, width, w) = super::simd::vector(a)?;
    if code == BIC && w == 8 {
        let (x, k, 8) = super::simd::vector(b)? else {
            return None;
        };
        let (y, l, 8) = super::simd::vector(c)? else {
            return None;
        };
        if k != width || l != width {
            return None;
        }
        i.assign(dst, x.bin("&", y.unary("~")));
        return Some(());
    }
    if matches!(code, BIT | BIF | BSL) && w == 8 {
        let (x, k, _) = super::simd::vector(b)?;
        let (y, l, _) = super::simd::vector(c)?;
        if k != width || l != width {
            return None;
        }
        let (mask, yes, no) = match code {
            BIT => (y, x, dst.clone()),
            BIF => (y, dst.clone(), x),
            _ => (dst.clone(), x, y),
        };
        i.assign(
            dst,
            mask.clone()
                .bin("&", yes)
                .bin("|", mask.unary("~").bin("&", no)),
        );
        return Some(());
    }
    if !matches!((width, w), (128, 32 | 64) | (64, 32)) {
        return None;
    }
    let read = |o| {
        let (v, k, l) = super::simd::vector(o)?;
        (k == width && l == w).then_some(v)
    };
    let shape = format!("{}x{w}", width / w);
    let expr = match code {
        FMOV => {
            let O::ImmediateDouble(f) = b else {
                return None;
            };
            let value = if w == 32 {
                (f as f32).to_bits() as i64
            } else {
                f.to_bits() as i64
            };
            op(format!("dup{shape}_0"), [Imm(value)])
        }
        MVNI if w == 32 => {
            let O::ImmShift(n, k @ (0 | 8 | 16 | 24)) = b else {
                return None;
            };
            op(format!("dup{shape}_0"), [Imm(!((n as u32) << k) as i64)])
        }
        FCVTL | FCVTL2 if w == 64 => {
            let (mut src, k, 32) = super::simd::vector(b)? else {
                return None;
            };
            if k != if code == FCVTL2 { 128 } else { 64 } {
                return None;
            }
            if code == FCVTL2 {
                src = src.bin(">>", Imm(64))
            }
            op("extend4x32", [src])
        }
        FCVTN | FCVTN2 if w == 32 => {
            let (src, 128, 64) = super::simd::vector(b)? else {
                return None;
            };
            let pair = op("reduce2x64", [src]);
            if code == FCVTN2 {
                op("mergehi", [dst.clone(), pair])
            } else {
                pair
            }
        }
        FRINTM | FRINTP | FRINTA | FRINTZ => {
            let k = match code {
                FRINTM => "floor",
                FRINTP => "ceil",
                FRINTA => "round",
                _ => "trunc",
            };
            op(format!("{k}{shape}"), [read(b)?])
        }
        FMIN | FMAX | FMINNM | FMAXNM => {
            let k = match code {
                FMIN => "amin",
                FMAX => "amax",
                FMINNM => "nmin",
                _ => "nmax",
            };
            op(format!("{k}{shape}"), [read(b)?, read(c)?])
        }
        FABD => op(
            format!("abs{shape}"),
            [op(format!("sub{shape}"), [read(b)?, read(c)?])],
        ),
        REV64 if w == 32 => op(format!("rev{shape}"), [read(b)?]),
        SCVTF | UCVTF | FCVTZS | FCVTZU if matches!(c, O::Nothing) => {
            let kind = match code {
                SCVTF => "isfloat",
                UCVTF => "iufloat",
                FCVTZS => "satint",
                _ => "satuint",
            };
            op(format!("{kind}{shape}"), [read(b)?])
        }
        FCMGT | FCMGE | FCMEQ | FCMLE | FCMLT => {
            let y = if matches!(c,O::ImmediateDouble(f) if f==0.) {
                Imm(0)
            } else {
                read(c)?
            };
            let kind = match code {
                FCMGT => "gt",
                FCMGE => "ge",
                FCMEQ => "eq",
                FCMLE => "le",
                _ => "lt",
            };
            op(format!("{kind}{shape}"), [read(b)?, y])
        }
        FADD | FSUB | FMUL | FDIV | FMLA | FMLS => {
            let x = read(b)?;
            let y = match c {
                O::SIMDRegisterElementsLane(_, n, s, lane)
                    if matches!((s, w), (S::S, 32) | (S::D, 64)) && lane < 128 / w =>
                {
                    op(format!("dup{shape}_{lane}"), [Reg(format!("v{n}"), 128)])
                }
                _ => read(c)?,
            };
            if matches!(code, FMLA | FMLS) {
                op(
                    format!("{}{shape}", if code == FMLA { "fma" } else { "fms" }),
                    [x, y, dst.clone()],
                )
            } else {
                op(
                    format!(
                        "{}{shape}",
                        match code {
                            FADD => "add",
                            FSUB => "sub",
                            FMUL => "mul",
                            _ => "div",
                        }
                    ),
                    [x, y],
                )
            }
        }
        FABS | FNEG | FSQRT => op(
            format!(
                "{}{shape}",
                match code {
                    FABS => "abs",
                    FNEG => "neg",
                    _ => "sqrt",
                }
            ),
            [read(b)?],
        ),
        DUP => {
            let O::SIMDRegisterElementsLane(_, n, s, lane) = b else {
                return None;
            };
            if !matches!((s, w), (S::S, 32) | (S::D, 64)) || lane >= 128 / w {
                return None;
            }
            op(format!("dup{shape}_{lane}"), [Reg(format!("v{n}"), 128)])
        }
        _ => return None,
    };
    i.assign(dst, expr);
    Some(())
}

// Older SIMD intrinsics still have a dedicated SSA interpreter. Retain it
// on its supported graphs. Unify the spellings on register listings and
// vector-only leaves whose result would otherwise default to x0.
pub(super) fn normalize(g: &mut Graph, abi: Abi) {
    if abi != Abi::Arm64 {
        return;
    }
    let pure = g.blocks.len() == 1
        && g.blocks[0].instructions.iter().all(|i| {
            matches!(i.flow, Flow::Return | Flow::Next)
                && i.effects
                    .iter()
                    .all(|e| matches!(e,Effect::Set(r,_,_) if r.starts_with('v')))
        });
    if !pure && !active(g) {
        return;
    }
    for i in g.blocks.iter_mut().flat_map(|b| &mut b.instructions) {
        for e in &mut i.effects {
            let Effect::Set(_, _, value) = e else {
                continue;
            };
            let next = match value {
                Unary(name, x) if name.starts_with("ushr_2x64_") => {
                    let Ok(n) = name.trim_start_matches("ushr_2x64_").parse::<u8>() else {
                        continue;
                    };
                    op(format!("ishr2x64_{n}"), [(**x).clone()])
                }
                Unary(name, x) if name.starts_with("splat_") => {
                    let shape = &name[6..];
                    if !matches!(
                        shape,
                        "16x8" | "8x16" | "4x32" | "2x64" | "8x8" | "4x16" | "2x32"
                    ) {
                        continue;
                    }
                    op(format!("dup{shape}_0"), [(**x).clone()])
                }
                Binary(name, x, y) => {
                    let tag = match *name {
                        "add_16x8" | "add_8x16" | "add_4x32" | "add_2x64" | "sub_16x8"
                        | "sub_8x16" | "sub_4x32" | "sub_2x64" => {
                            format!("i{}", name.replace('_', ""))
                        }
                        "eq_mask_8x8" => "ieq8x8".into(),
                        "eq_mask_16x8" => "ieq16x8".into(),
                        "sgt_mask_16x8" => "igt16x8".into(),
                        "sgt_mask_8x8" => "igt8x8".into(),
                        "zip_low_16x8" => "iziplo16x8".into(),
                        "ugt_mask_4x32" => "iugt4x32".into(),
                        _ => continue,
                    };
                    op(tag, [(**x).clone(), (**y).clone()])
                }
                _ => continue,
            };
            *value = next;
            i.vector_op = true;
        }
    }
}

pub(super) fn active(g: &Graph) -> bool {
    g.blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .any(|i| i.vector_op)
}

// A pure register leaf can establish input widths without guessing at a
// prototype across a call. Preserve every bit for mixed scalar/packed code.
pub(super) struct Leaf {
    pub result: String,
    pub args: Vec<String>,
    pub setup: String,
    pub value: String,
}
pub(super) fn leaf(g: &Graph, abi: Abi) -> Option<Leaf> {
    use std::collections::{BTreeMap, BTreeSet};
    let prefix = match abi {
        Abi::Arm64 => "v",
        Abi::SysV => "xmm",
        _ => return None,
    };
    let [block] = g.blocks.as_slice() else {
        return None;
    };
    if !matches!(block.instructions.last()?.flow, Flow::Return) {
        return None;
    }
    let mut inputs = BTreeMap::new();
    let mut preserved = BTreeSet::new();
    let mut gprs = BTreeSet::new();
    let mut defined = BTreeSet::new();
    let mut outputs = BTreeMap::new();
    let mut wide = false;
    let mut integer = false;
    let mut raw = false;
    // Return (consumed width, produced width). MOVs retain the source's
    // known type. Unknown full-register reads require a bit carrier.
    fn widths(v: &Expr) -> Option<(u8, u8)> {
        let Unary(name, arg) = v else { return None };
        let name = name.strip_prefix("fp_")?;
        if matches!(name, "merge32" | "merge64")
            && let Binary("fp_args", _, v) = &**arg
        {
            if let Some(w) = widths(v) {
                return Some(w);
            }
        }
        if name
            .as_bytes()
            .windows(2)
            .any(|p| p[0].is_ascii_digit() && p[1] == b'x')
            || name.starts_with("insert")
            || name.starts_with("shuffle")
            || name.starts_with("unpack")
            || name.starts_with("permute")
            || name == "mergehi"
        {
            return Some((128, 128));
        }
        let w = if name.ends_with("32") { 32 } else { 64 };
        Some((
            if name.starts_with("convert") {
                96 - w
            } else if name.starts_with("sat32") || name.starts_with("trunc32") {
                32
            } else if name.starts_with("sat64") || name.starts_with("trunc64") {
                64
            } else {
                w
            },
            w,
        ))
    }
    let ret = format!("{prefix}0");
    for ins in &block.instructions {
        if !matches!(ins.flow, Flow::Return | Flow::Next) {
            return None;
        }
        for e in &ins.effects {
            if matches!(e,Effect::Compare(Reg(r,_),_,_) if r.ends_with("_fpcc")) {
                continue;
            }
            let Effect::Set(dst, bits, v) = e else {
                return None;
            };
            // Lane extracts and integer shifts preserve raw encodings.
            if dst == &ret {
                raw = matches!(v,Unary(op,_) if op=="u32"||op=="u64")
                    || matches!(v, Binary(">>", _, _));
            }
            if dst == &ret && matches!(v,Unary(name,_) if name.starts_with("fp_sat")) {
                raw = true;
            }
            let cc = dst.ends_with("_fpcc");
            if dst == abi.result() {
                integer = true
            } else if !cc && !dst.starts_with(prefix) {
                return None;
            }
            let conditional = if let Select(_, x, _) = v
                && cc
            {
                widths(x)
            } else {
                None
            };
            let (read, write) = conditional
                .or_else(|| widths(v))
                .unwrap_or_else(|| match v {
                    Reg(r, _) => {
                        let w = outputs.get(r).copied().unwrap_or(*bits);
                        (w, w)
                    }
                    _ => (*bits, *bits),
                });
            if matches!(v,Unary(name,x) if name.starts_with("fp_from") && matches!(&**x,Reg(r,_) if r.starts_with(prefix)))
            {
                wide = true;
            }
            if read == 128 && !matches!(v, Imm(_)) {
                wide = true
            }
            let mut todo = vec![v];
            while let Some(x) = todo.pop() {
                match x {
                    Unary(name, arg) if matches!(name.as_str(), "fp_merge32" | "fp_merge64") => {
                        let Binary("fp_args", old, value) = &**arg else {
                            return None;
                        };
                        let Reg(r, _) = &**old else { return None };
                        if !defined.contains(r) {
                            preserved.insert(r.strip_prefix(prefix)?.parse::<u8>().ok()?);
                        }
                        todo.push(value);
                    }
                    Reg(r, _) if !defined.contains(r) => {
                        if let Some(n) = abi.args().iter().position(|a| a == r) {
                            gprs.insert(n);
                            continue;
                        }
                        let n = r.strip_prefix(prefix)?.parse::<u8>().ok()?;
                        if n >= 8 {
                            return None;
                        }
                        let ty = inputs.entry(n).or_insert(read);
                        if *ty != read {
                            wide = true
                        }
                    }
                    Reg(..) | Imm(_) | Condition(_) => {}
                    Binary(">>", x, y) if matches!(&**x,Reg(r,_) if r.starts_with(prefix)) => {
                        wide = true;
                        todo.extend([&**x, &**y])
                    }
                    Binary(_, x, y) => todo.extend([&**x, &**y]),
                    Select(x, y, z) => todo.extend([&**x, &**y, &**z]),
                    Unary(s, value) if s == "u32" || s == "u64" => {
                        wide = true;
                        todo.push(value)
                    }
                    Unary(s, _) if s.starts_with("load") => return None,
                    Unary(_, x) => todo.push(x),
                }
            }
            defined.insert(dst.clone());
            outputs.insert(dst.clone(), write);
        }
    }
    let mut args = vec![];
    let mut setup = String::new();
    for n in preserved {
        if wide {
            if n >= 8 {
                return None;
            }
            inputs.insert(n, 128);
        } else if !inputs.contains_key(&n) {
            // Scalar-only leaf. No consumer observes preserved upper bits.
            setup.push_str(&format!("    {prefix}{n} = 0;\n"));
        }
    }
    for (n, w) in inputs {
        if n as usize != args.len() {
            return None;
        }
        if wide || w == 128 {
            args.push(format!("bits128 {prefix}{n}"))
        } else {
            args.push(format!("f{w} input{n}"));
            setup.push_str(&format!("    {prefix}{n} = fp_bits{w}(input{n});\n"))
        }
    }
    for (index, n) in gprs.into_iter().enumerate() {
        if index != n {
            return None;
        }
        args.push(abi.args()[n].into());
    }
    let (result, value) = if integer {
        ("u64".into(), abi.result().to_string())
    } else {
        let w = *outputs.get(&ret)?;
        if raw {
            (format!("bits{w}"), ret)
        } else if w == 128 {
            ("bits128".into(), ret)
        } else if matches!(w, 32 | 64) {
            (format!("f{w}"), format!("fp_value{w}({ret})"))
        } else {
            return None;
        }
    };
    Some(Leaf {
        args,
        setup,
        result,
        value,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguish_unordered_conditions() {
        for (flag, op, mask) in [
            ("arm_fpcc", "<", 9),
            ("arm_fpcc", "mi", 1),
            ("arm_fpcc", "vs", 8),
            ("arm_fpcc", "==", 2),
            ("arm_fpcc", "u>=", 14),
            ("x86_fpcc", "==", 10),
            ("x86_fpcc", "u<", 9),
            ("x86_fpcc", "parity", 8),
            ("x86_fpcc", "u>", 4),
            ("x86_fpcc", "!=", 5),
        ] {
            assert_eq!(test(flag, op), Some(format!("({flag} & {mask}) != 0")))
        }
        assert_eq!(test("x0", "=="), None);
    }
    #[test]
    fn scalar_moves_merge_only_for_register_sources() {
        let lift = |b: &[u8]| crate::x86::decode(b, 0, 64).unwrap().effects;
        let reg = lift(&[0xf3, 0x0f, 0x10, 0xc1]);
        assert!(matches!(&reg[..],[Effect::Set(_,128,Unary(op,_))] if op=="fp_merge32"));
        let mem = lift(&[0xf3, 0x0f, 0x10, 0x00]);
        assert!(matches!(&mem[..],[Effect::Set(_,128,Unary(op,_))] if op=="load32"));
        let mem = lift(&[0xf2, 0x0f, 0x11, 0x00]);
        assert!(matches!(&mem[..], [Effect::Store(64, _, Reg(_, 128))]));
        assert!(matches!(
            &lift(&[0xc5, 0xf4, 0x58, 0xc2])[..],
            [Effect::Opaque]
        ));
    }
    #[test]
    fn arm_simd_uses_the_correct_shape() {
        for (word, name) in [
            (0x1e212800u32, "fp_add32"),
            (0x1e612800, "fp_add64"),
            (0x4e21d400, "fp_add4x32"),
            (0x0e21d400, "fp_add2x32"),
        ] {
            let i = crate::arm::decode(&word.to_le_bytes(), 0).unwrap();
            assert!(i.vector_op);
            assert!(
                matches!(&i.effects[..],[Effect::Set(_,_,Unary(op,_))] if op==name),
                "{i:?}"
            );
        }
    }
}
