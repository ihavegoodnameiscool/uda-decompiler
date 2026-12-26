use super::ir::{
    Effect,
    Expr::{self, *},
    Flow, Inst,
};
use yaxpeax_arch::{Arch, Decoder, U8Reader};
use yaxpeax_arm::armv8::a64::{ARMv8, Opcode::*, Operand as O, SIMDSizeCode, ShiftStyle, SizeCode};

fn reg(size: SizeCode, n: u16) -> Expr {
    if n == 31 {
        return Imm(0);
    }
    Reg(format!("x{n}"), if size == SizeCode::X { 64 } else { 32 })
}
pub(super) fn base(n: u16) -> Expr {
    if n == 31 {
        Reg("sp".into(), 64)
    } else {
        reg(SizeCode::X, n)
    }
}
fn value(o: O) -> Option<Expr> {
    Some(match o {
        O::RegisterOrSP(_, 31) => base(31),
        O::Register(s, n) | O::RegisterOrSP(s, n) => reg(s, n),
        O::RegShift(style, shift, s, n) => {
            let r = reg(s, n);
            match style {
                ShiftStyle::LSL | ShiftStyle::UXTX => r.bin("<<", Imm(shift.into())),
                ShiftStyle::LSR => r.bin(">>", Imm(shift.into())),
                ShiftStyle::ASR => r
                    .unary(if s == SizeCode::W { "i32" } else { "i64" })
                    .bin("asr", Imm(shift.into())),
                ShiftStyle::ROR => r.bin(
                    if s == SizeCode::W { "ror32" } else { "ror64" },
                    Imm(shift.into()),
                ),
                ShiftStyle::UXTB => r.bin("&", Imm(255)).bin("<<", Imm(shift.into())),
                ShiftStyle::UXTH => r.bin("&", Imm(65535)).bin("<<", Imm(shift.into())),
                ShiftStyle::UXTW => r.unary("u32").bin("<<", Imm(shift.into())),
                ShiftStyle::SXTW => r.unary("i32").bin("<<", Imm(shift.into())),
                _ => return None,
            }
        }
        O::Immediate(n) => Imm(n.into()),
        O::Imm16(n) => Imm(n.into()),
        O::Imm64(n) => Imm(n as i64),
        O::ImmShift(n, s) => Imm((n as i64).checked_shl(s.into())?),
        _ => return None,
    })
}

// Only memory transfers use vector views. Never treat a SIMD arithmetic
// opcode as a scalar operation, even when the mnemonic is shared.
fn transfer_register(o: O) -> Option<Expr> {
    match o {
        O::SIMDRegister(size, n) => {
            let width = match size {
                SIMDSizeCode::B => 8,
                SIMDSizeCode::H => 16,
                SIMDSizeCode::S => 32,
                SIMDSizeCode::D => 64,
                SIMDSizeCode::Q => 128,
            };
            Some(Reg(format!("v{n}"), width))
        }
        _ => value(o),
    }
}

pub(crate) fn nzcv_condition(mask: u8, op: &str) -> Option<bool> {
    let (n, z, c, v) = (mask & 8 != 0, mask & 4 != 0, mask & 2 != 0, mask & 1 != 0);
    Some(match op {
        "==" => z,
        "!=" => !z,
        "mi" => n,
        "pl" => !n,
        "vs" => v,
        "vc" => !v,
        "u>=" => c,
        "u<" => !c,
        "u>" => c && !z,
        "u<=" => !c || z,
        ">=" => n == v,
        "<" => n != v,
        ">" => n == v && !z,
        "<=" => n != v || z,
        _ => return None,
    })
}

pub(super) const CC: [&str; 16] = [
    "==", "!=", "u>=", "u<", "mi", "pl", "vs", "vc", "u>", "u<=", ">=", "<", ">", "<=", "always",
    "never",
];

pub fn decode(bytes: &[u8], pc: u64) -> Option<Inst> {
    if !pc.is_multiple_of(4) {
        return None;
    }
    let decoder = <ARMv8 as Arch>::Decoder::default();
    let ins = decoder.decode(&mut U8Reader::new(bytes.get(..4)?)).ok()?;
    let mut i = Inst::new(pc, 4, ins.to_string())?;
    let [a, b, c, d] = ins.operands;
    let target = |op| {
        if let O::PCOffset(delta) = op {
            pc.checked_add_signed(delta)
        } else {
            None
        }
    };
    let width = match a {
        O::Register(SizeCode::W, _) | O::RegisterOrSP(SizeCode::W, _) => 32,
        _ => 64,
    };
    let op = ins.opcode;
    // Check the whole system-register encoding. Read all five Rt bits
    // directly (the decoder truncates some MSR register numbers).
    if matches!(op, MRS | MSR) {
        let word = u32::from_le_bytes(bytes[..4].try_into().ok()?);
        let rt = reg(SizeCode::X, (word & 31) as u16);
        let name = if word & 31 == 31 {
            "xzr".to_owned()
        } else {
            format!("x{}", word & 31)
        };
        match word & !31 {
            0xd53b4200 => {
                i.text = format!("mrs {name}, nzcv");
                let packed = ["mi", "==", "u>=", "vs"]
                    .into_iter()
                    .zip((28..=31).rev())
                    .fold(Imm(0), |v, (cc, n)| {
                        v.bin("|", Condition(cc).select(Imm(1 << n), Imm(0)))
                    });
                i.assign(rt, packed);
                return Some(i);
            }
            0xd51b4200 => {
                i.text = format!("msr nzcv, {name}");
                i.effects.push(Effect::WriteNzcv(rt));
                return Some(i);
            }
            _ => {}
        }
    }
    i.address_source = matches!(op, ADR | ADD);
    if let Some((dst, src)) = super::simd::decode(op, ins.operands) {
        i.assign(dst, src);
        return Some(i);
    }
    if super::fp::arm(&mut i, op, ins.operands).is_some() {
        i.vector_op = true;
        return Some(i);
    }
    if let Some(access) = super::ordered::decode(op, ins.operands) {
        i.effects.push(access);
        return Some(i);
    }
    match op {
        RET | RETAA | RETAB | RETAASPPC | RETABSPPC | RETAASPPCR | RETABSPPCR => {
            i.flow = Flow::Return
        }
        ERET | ERETAA | ERETAB | BRK | HLT => i.flow = Flow::Stop,
        BR | BRAA | BRAB | BRAAZ | BRABZ => {
            i.indirect = value(a);
            i.flow = Flow::Indirect;
        }
        BLR | BLRAA | BLRAB | BLRAAZ | BLRABZ => {
            i.indirect = value(a);
            i.flow = Flow::Call(None);
        }
        BL => i.flow = Flow::Call(Some(target(a)?)),
        B => i.flow = Flow::Jump(target(a)?),
        Bcc(cc) | BCcc(cc) => {
            i.flow = if cc >= 14 {
                Flow::Jump(target(a)?)
            } else {
                Flow::If(Condition(CC[cc as usize]), target(a)?)
            }
        }
        CBZ | CBNZ => {
            i.flow = Flow::If(
                value(a)?.bin(if op == CBZ { "==" } else { "!=" }, Imm(0)),
                target(b)?,
            )
        }
        TBZ | TBNZ => {
            i.flow = Flow::If(
                value(a)?
                    .bin("&", Imm(1).bin("<<", value(b)?))
                    .bin(if op == TBZ { "==" } else { "!=" }, Imm(0)),
                target(c)?,
            )
        }
        _ => {
            let lifted = (|| -> Option<()> {
                match op {
                    ADD | SUB | ADDS | SUBS | AND | ANDS | ORR | EOR | MUL | BIC | BICS | ORN
                    | EON => {
                        let (lhs, rhs) = (value(b)?, value(c)?);
                        let rhs = if matches!(op, BIC | BICS | ORN | EON) {
                            rhs.unary("~")
                        } else {
                            rhs
                        };
                        let operator = match op {
                            ADD | ADDS => "+",
                            SUB | SUBS => "-",
                            AND | ANDS | BIC | BICS => "&",
                            ORR | ORN => "|",
                            MUL => "*",
                            _ => "^",
                        };
                        let result = lhs.clone().bin(operator, rhs.clone());
                        if op == SUBS {
                            i.effects
                                .push(Effect::Compare(lhs.clone(), rhs.clone(), width));
                        }
                        if matches!(op, ADDS | ANDS | BICS) {
                            i.arm_flags = Some(Box::new(super::ArmFlags {
                                inputs: (op == ADDS).then_some((lhs, rhs)),
                                add: op == ADDS,
                                guard: None,
                            }));
                            i.effects.push(Effect::ZeroTest(result.clone(), width));
                        }
                        i.assign(value(a)?, result);
                    }
                    UMULH | SMULH | UDIV | SDIV => {
                        let name = match (op, width) {
                            (UMULH, 64) => "umulhi64",
                            (SMULH, 64) => "smulhi64",
                            (UDIV, 32) => "udiv32",
                            (UDIV, 64) => "udiv64",
                            (SDIV, 32) => "sdiv32",
                            (SDIV, 64) => "sdiv64",
                            _ => return None,
                        };
                        i.assign(value(a)?, value(b)?.bin(name, value(c)?));
                    }
                    CLZ | RBIT | REV if matches!(a, O::Register(..)) => {
                        let name = match op {
                            CLZ => "clz",
                            RBIT => "rbit",
                            _ => "bswap",
                        };
                        i.assign(value(a)?, value(b)?.unary(format!("{name}{width}")));
                    }
                    LSLV | LSRV | ASRV | RORV => {
                        let count = value(c)?.bin("&", Imm(i64::from(width - 1)));
                        let src = value(b)?;
                        let out = match op {
                            LSLV => src.bin("<<", count),
                            LSRV => src.bin(">>", count),
                            ASRV => src.unary(format!("i{width}")).bin("asr", count),
                            _ => src.bin(if width == 32 { "ror32" } else { "ror64" }, count),
                        };
                        i.assign(value(a)?, out);
                    }
                    EXTR => {
                        let Imm(n) = value(d)? else { return None };
                        if !(0..i64::from(width)).contains(&n) {
                            return None;
                        }
                        let (hi, lo) = (value(b)?, value(c)?);
                        let out = if n == 0 {
                            lo
                        } else if hi == lo {
                            lo.bin(if width == 32 { "ror32" } else { "ror64" }, Imm(n))
                        } else {
                            lo.bin(">>", Imm(n))
                                .bin("|", hi.bin("<<", Imm(i64::from(width) - n)))
                        };
                        i.assign(value(a)?, out);
                    }
                    UMADDL | UMSUBL | SMADDL | SMSUBL => {
                        let ext = if matches!(op, SMADDL | SMSUBL) {
                            "i32"
                        } else {
                            "u32"
                        };
                        let product = value(b)?.unary(ext).bin("*", value(c)?.unary(ext));
                        i.assign(
                            value(a)?,
                            value(d)?.bin(
                                if matches!(op, UMADDL | SMADDL) {
                                    "+"
                                } else {
                                    "-"
                                },
                                product,
                            ),
                        );
                    }
                    MADD | MSUB => i.assign(
                        value(a)?,
                        value(d)?.bin(
                            if op == MADD { "+" } else { "-" },
                            value(b)?.bin("*", value(c)?),
                        ),
                    ),
                    UBFM | SBFM | BFM => {
                        let (O::Immediate(rotate), O::Immediate(last)) = (c, d) else {
                            return None;
                        };
                        let bits = u32::from(width);
                        let src = value(b)?;
                        if last >= bits || rotate >= bits {
                            return None;
                        }
                        // Non-wrapping fields are extracted to bit zero. Wrapping
                        // fields take the low source bits and insert them higher.
                        let (from, to, take) = if last >= rotate {
                            (rotate, 0, last - rotate + 1)
                        } else {
                            (0, bits - rotate, last + 1)
                        };
                        let mask = u64::MAX >> (64 - take);
                        let result = if op == SBFM && last == bits - 1 {
                            src.unary(format!("i{width}")).bin("asr", Imm(from.into()))
                        } else {
                            let mut field = src.bin(">>", Imm(from.into()));
                            if from + take < bits && (op != UBFM || to + take != bits) {
                                field = field.bin("&", Imm(mask as i64));
                            }
                            if op == SBFM {
                                field = field.unary(format!("sign_extend_{take}"));
                            }
                            field = field.bin("<<", Imm(to.into()));
                            if op == BFM {
                                let keep = !(mask << to) & (u64::MAX >> (64 - bits));
                                value(a)?.bin("&", Imm(keep as i64)).bin("|", field)
                            } else {
                                field
                            }
                        };
                        i.assign(value(a)?, result);
                    }
                    MOVK => {
                        let O::ImmShift(n, shift) = b else {
                            return None;
                        };
                        let mask = !(0xffffi64 << shift);
                        i.assign(
                            value(a)?,
                            value(a)?
                                .bin("&", Imm(mask))
                                .bin("|", Imm((n as i64) << shift)),
                        );
                    }
                    MOVZ | MOVN => {
                        let rhs = value(b)?;
                        i.assign(value(a)?, if op == MOVZ { rhs } else { rhs.unary("~") });
                    }
                    LD4 => super::simd::load_four(&mut i, a, b)?,
                    ADR | ADRP => {
                        let O::PCOffset(delta) = b else { return None };
                        let origin = if op == ADRP { pc & !4095 } else { pc };
                        i.assign(value(a)?, Imm(origin.checked_add_signed(delta)? as i64));
                    }
                    CCMP | CCMN => {
                        let (O::Immediate(nzcv), O::ConditionCode(cc)) = (c, d) else {
                            return None;
                        };
                        let (lhs, rhs) = (value(a)?, value(b)?);
                        i.arm_flags = Some(Box::new(super::ArmFlags {
                            inputs: Some((lhs.clone(), rhs.clone())),
                            add: op == CCMN,
                            guard: (cc < 14).then_some((CC[cc as usize], nzcv as u8)),
                        }));
                        let diff = lhs.bin(if op == CCMN { "+" } else { "-" }, rhs);
                        let test = if cc >= 14 {
                            diff
                        } else {
                            Condition(CC[cc as usize]).select(diff, Imm(i64::from(nzcv & 4 == 0)))
                        };
                        i.effects.push(Effect::ZeroTest(test, width));
                    }
                    CSEL | CSNEG | CSINC | CSINV => {
                        let O::ConditionCode(cc) = d else { return None };
                        let other = value(c)?;
                        let other = match op {
                            CSNEG => other.unary("-"),
                            CSINC => other.bin("+", Imm(1)),
                            CSINV => other.unary("~"),
                            _ => other,
                        };
                        i.assign(
                            value(a)?,
                            Condition(CC[cc as usize]).select(value(b)?, other),
                        );
                    }
                    LDRSB | LDRSH | LDRSW | LDURSB | LDURSH | LDURSW | LDR | LDRB | LDRH | LDUR
                    | LDURB | LDURH | STR | STRB | STRH | STUR | STURB | STURH | LDP | STP => {
                        let pair = matches!(op, LDP | STP);
                        let addr = if pair { c } else { b };
                        let (n, off, update) = match addr {
                            O::RegRegOffset(n, _, _, _, _) => (n, 0, None),
                            O::RegPreIndex(n, off, update) => {
                                (n, off, if update { Some(off) } else { None })
                            }
                            O::RegPostIndex(n, off) => (n, 0, Some(off)),
                            _ => return None,
                        };
                        let first = transfer_register(a)?;
                        let bits = match op {
                            LDRSB | LDURSB | LDRB | STRB | LDURB | STURB => 8,
                            LDRSH | LDURSH | LDRH | STRH | LDURH | STURH => 16,
                            LDRSW | LDURSW => 32,
                            _ => match &first {
                                Reg(_, w) => *w,
                                _ => width,
                            },
                        };
                        let signed = matches!(op, LDRSB | LDRSH | LDRSW | LDURSB | LDURSH | LDURSW);
                        let load =
                            signed || matches!(op, LDR | LDRH | LDRB | LDUR | LDURB | LDURH | LDP);
                        let mut regs = vec![first];
                        if pair {
                            regs.push(transfer_register(b)?);
                        }
                        let mut address_base = base(n);
                        if load {
                            let overlaps =
                                |r: &Expr| matches!(r,Reg(name,_) if name==&format!("x{n}"));
                            if (update.is_some() && regs.iter().any(overlaps))
                                || pair && regs[0] == regs[1]
                            {
                                return None;
                            }
                            if pair && overlaps(&regs[0]) {
                                // LDP reads both addresses from the original base,
                                // including when the first W write clears high bits.
                                let snapshot = Reg("pair_base".into(), 64);
                                i.assign(snapshot.clone(), address_base);
                                address_base = snapshot;
                            }
                        }
                        for (idx, r) in regs.into_iter().enumerate() {
                            let ptr = if let O::RegRegOffset(_, r, s, style, shift) = addr {
                                base(n).bin("+", value(O::RegShift(style, shift, s, r))?)
                            } else {
                                address_base
                                    .clone()
                                    .bin("+", Imm(off as i64 + idx as i64 * (bits / 8) as i64))
                            };
                            if load {
                                let v = ptr.unary(format!("load{bits}"));
                                i.assign(
                                    r,
                                    if signed {
                                        v.unary(format!("i{bits}"))
                                    } else {
                                        v
                                    },
                                );
                            } else {
                                i.effects.push(Effect::Store(bits, ptr, r));
                            }
                        }
                        if let Some(delta) = update {
                            i.assign(base(n), base(n).bin("+", Imm(delta.into())));
                        }
                    }
                    HINT if i.text == "nop" => {}
                    _ => return None,
                }
                Some(())
            })();
            if lifted.is_none() {
                i.effects.clear();
                i.opaque();
                i.opaque_args = argument_effects(op, a, b, c);
            }
        }
    }
    Some(i)
}

// Retain only known register dependencies of unsupported forms.
fn argument_effects(op: yaxpeax_arm::armv8::a64::Opcode, a: O, b: O, c: O) -> Option<(u16, u16)> {
    fn bit(n: u16) -> u16 {
        if n < 8 { 1 << n } else { 0 }
    }
    fn reg(o: O) -> Option<u16> {
        if let O::Register(_, n) = o {
            Some(bit(n))
        } else {
            None
        }
    }
    fn addr(o: O) -> Option<u16> {
        if let O::RegPreIndex(n, 0, false) = o {
            Some(bit(n))
        } else {
            None
        }
    }
    Some(match op {
        MOVI | CMEQ | CMGT | SHRN => (0, 0),
        AND | ORR | ADD
            if matches!(
                (a, b, c),
                (
                    O::SIMDRegisterElements(..),
                    O::SIMDRegisterElements(..),
                    O::SIMDRegisterElements(..)
                )
            ) =>
        {
            (0, 0)
        }
        MRS => (0, reg(a)?),
        LD1 | LD4 => (addr(b)?, 0),
        _ => return None,
    })
}
