use super::ir::{
    Effect,
    Expr::{self, *},
    Flow, Inst,
};
use iced_x86::{
    CodeSize, ConditionCode as C, Decoder, DecoderOptions, FlowControl as F, Formatter,
    Instruction, IntelFormatter, Mnemonic::*, OpKind as K, Register,
};

fn reg(ins: &Instruction, r: Register) -> Option<Expr> {
    if !r.is_gpr() || matches!(r, Register::AH | Register::BH | Register::CH | Register::DH) {
        return None;
    }
    Some(Reg(
        format!(
            "{:?}",
            if ins.code_size() == CodeSize::Code32 {
                r.full_register32()
            } else {
                r.full_register()
            }
        )
        .to_lowercase(),
        (r.size() * 8) as u8,
    ))
}
fn ptr(ins: &Instruction) -> Option<Expr> {
    let mut p = Imm(0);
    if ins.is_ip_rel_memory_operand() {
        p = Imm(ins.ip_rel_memory_address() as i64);
    } else if ins.memory_base() != Register::None {
        p = reg(ins, ins.memory_base())?;
    }
    if ins.memory_index() != Register::None {
        let index = reg(ins, ins.memory_index())?;
        let scale = ins.memory_index_scale();
        p = p.bin(
            "+",
            if scale == 1 {
                index
            } else {
                index.bin("*", Imm(scale.into()))
            },
        );
    }
    let d = if ins.is_ip_rel_memory_operand() {
        0
    } else {
        ins.memory_displacement64()
    };
    let d = if ins.code_size() == CodeSize::Code32 {
        d as i32 as i64
    } else {
        d as i64
    };
    let p = p.bin("+", Imm(d));
    match ins.segment_prefix() {
        Register::None => Some(p),
        _ if ins.mnemonic() == Lea => Some(p),
        Register::FS | Register::GS if ins.code_size() == CodeSize::Code64 => {
            let base = if ins.segment_prefix() == Register::FS {
                "fs_base"
            } else {
                "gs_base"
            };
            Some(Reg(base.into(), 64).bin("+", p))
        }
        _ => None,
    }
}
fn operand(ins: &Instruction, n: u32) -> Option<Expr> {
    match ins.op_kind(n) {
        K::Register => reg(ins, ins.op_register(n)),
        K::Immediate8
        | K::Immediate16
        | K::Immediate32
        | K::Immediate64
        | K::Immediate8to16
        | K::Immediate8to32
        | K::Immediate8to64
        | K::Immediate32to64 => Some(Imm(ins.immediate(n) as i64)),
        K::Memory => Some(ptr(ins)?.unary(format!("load{}", ins.memory_size().size() * 8))),
        _ => None,
    }
}
fn condition(cc: C) -> Expr {
    Condition(match cc {
        C::e => "==",
        C::ne => "!=",
        C::l => "<",
        C::le => "<=",
        C::g => ">",
        C::ge => ">=",
        C::a => "u>",
        C::ae => "u>=",
        C::b => "u<",
        C::be => "u<=",
        C::s => "mi",
        C::ns => "pl",
        C::o => "vs",
        C::no => "vc",
        C::p => "parity",
        C::np => "no_parity",
        _ => "special",
    })
}
fn lift(ins: &Instruction, i: &mut Inst) -> Option<()> {
    let m = ins.mnemonic();
    let get = |n| operand(ins, n);
    let width = if ins.op0_kind() == K::Register {
        ins.op0_register().size() * 8
    } else {
        ins.memory_size().size() * 8
    } as u8;
    if ins.has_lock_prefix() {
        return None;
    }
    let bits = if ins.code_size() == CodeSize::Code32 {
        32u8
    } else {
        64
    };
    let sp = || {
        Reg(
            if bits == 32 {
                "esp".into()
            } else {
                "rsp".into()
            },
            bits,
        )
    };
    let step = Imm((bits / 8).into());
    let value = match m {
        Leave if matches!(ins.code(), iced_x86::Code::Leaved | iced_x86::Code::Leaveq) => {
            let bp = Reg(
                if bits == 32 {
                    "ebp".into()
                } else {
                    "rbp".into()
                },
                bits,
            );
            i.assign(sp(), bp.clone());
            i.assign(bp, sp().unary(format!("load{bits}")));
            i.assign(sp(), sp().bin("+", step));
            return Some(());
        }
        Cdqe | Cwde | Cqo | Cdq => {
            let w = if matches!(m, Cdqe | Cqo) { 64 } else { 32 };
            let a = if bits == 32 { "eax" } else { "rax" };
            let d = if bits == 32 { "edx" } else { "rdx" };
            if matches!(m, Cdqe | Cwde) {
                i.assign(
                    Reg(a.into(), w),
                    Reg(a.into(), w / 2).unary(format!("i{}", w / 2)),
                );
            } else {
                i.assign(
                    Reg(d.into(), w),
                    Reg(a.into(), w)
                        .unary(format!("i{w}"))
                        .bin("asr", Imm((w - 1).into())),
                );
            }
            return Some(());
        }
        Pxor if ins.op0_register().is_xmm() && ins.op0_register() == ins.op1_register() => {
            i.assign(
                Reg(format!("{:?}", ins.op0_register()).to_lowercase(), 128),
                Imm(0),
            );
            return Some(());
        }
        Movaps | Movups | Movdqa | Movdqu | Movapd | Movupd => {
            let vector = |r: Register| {
                r.is_xmm()
                    .then(|| Reg(format!("{r:?}").to_lowercase(), 128))
            };
            let v = if ins.op1_kind() == K::Memory {
                get(1)?
            } else {
                vector(ins.op1_register())?
            };
            if ins.op0_kind() == K::Memory {
                i.effects.push(Effect::Store(128, ptr(ins)?, v))
            } else {
                i.assign(vector(ins.op0_register())?, v)
            }
            return Some(());
        }
        Nop | Endbr32 | Endbr64 => return Some(()),
        Mov => get(1)?,
        Bswap if matches!(width, 32 | 64) => get(0)?.unary(format!("bswap{width}")),
        Lzcnt | Tzcnt if matches!(width, 32 | 64) => {
            i.effects.push(Effect::UnknownFlags);
            get(1)?.unary(format!("{}{width}", if m == Lzcnt { "clz" } else { "ctz" }))
        }
        Rol | Ror if matches!(width, 32 | 64) => {
            i.effects.push(Effect::UnknownFlags);
            let op = match (m, width) {
                (Rol, 32) => "rol32",
                (Rol, _) => "rol64",
                (_, 32) => "ror32",
                _ => "ror64",
            };
            get(0)?.bin(op, get(1)?)
        }
        Shl | Shr | Sar => {
            let mask = if width == 64 { 63 } else { 31 };
            let operand = get(1)?;
            let count = operand.clone().bin("&", Imm(mask));
            let src = get(0)?;
            let shifted = match m {
                Shl => src.bin("<<", count),
                Shr => src.bin(">>", count),
                _ => src.unary(format!("i{width}")).bin("asr", count),
            };
            // A masked zero leaves flags untouched. A variable count can
            // take either path. Never duplicate a memory read for the test.
            match operand {
                Imm(n) if n & mask == 0 => {}
                Imm(_) if ins.op0_kind() == K::Register && matches!(width, 32 | 64) => {
                    i.effects.push(Effect::ZeroTest(shifted.clone(), width));
                }
                _ => i.effects.push(Effect::UnknownFlags),
            }
            shifted
        }
        Setp | Setnp | Sets | Setns | Seto | Setno | Seta | Setae | Setb | Setbe | Sete | Setne
        | Setg | Setge | Setl | Setle => condition(ins.condition_code()).select(Imm(1), Imm(0)),
        Lea => ptr(ins)?,
        Movzx | Movsx | Movsxd => {
            let bits = if ins.op1_kind() == K::Memory {
                ins.memory_size().size()
            } else {
                ins.op1_register().size()
            } * 8;
            get(1)?.unary(format!("{}{bits}", if m == Movzx { "u" } else { "i" }))
        }
        Mul | Imul | Div | Idiv if ins.op_count() == 1 && matches!(width, 32 | 64) => {
            // Capture before writing either half. The operand may be RDX,
            // RAX or memory addressed using either of them.
            let a = Reg(if bits == 64 { "rax" } else { "eax" }.into(), width);
            let d = Reg(if bits == 64 { "rdx" } else { "edx" }.into(), width);
            let rhs = Reg("wide_operand".into(), width);
            i.assign(rhs.clone(), get(0)?);
            i.effects.push(Effect::UnknownFlags);
            if matches!(m, Div | Idiv) {
                let name = match (m, width) {
                    (Div, 32) => "x86_udiv32",
                    (Div, _) => "x86_udiv64",
                    (Idiv, 32) => "x86_idiv32",
                    _ => "x86_idiv64",
                };
                let q = Reg("wide_quotient".into(), width);
                i.effects.push(Effect::Ordered(
                    Some("wide_quotient".into()),
                    super::Ordered {
                        kind: super::Access::Divide,
                        bits: width,
                        order: name,
                        operands: vec![d.clone(), a.clone(), rhs.clone()],
                    },
                ));
                // The low word of dividend - quotient*divisor is the
                // remainder for both signed and unsigned division.
                i.assign(d, a.clone().bin("-", q.clone().bin("*", rhs)));
                i.assign(a, q);
            } else {
                let high = match (m, width) {
                    (Mul, 32) => "umulhi32",
                    (Mul, _) => "umulhi64",
                    (Imul, 32) => "smulhi32",
                    _ => "smulhi64",
                };
                i.assign(d, a.clone().bin(high, rhs.clone()));
                i.assign(a.clone(), a.bin("*", rhs));
            }
            return Some(());
        }
        Cmp | Test => {
            let (a, b) = (get(0)?, get(1)?);
            let (a, b) = if m == Test {
                (if a == b { a } else { a.bin("&", b) }, Imm(0))
            } else {
                (a, b)
            };
            i.effects.push(Effect::Compare(a, b, width));
            return Some(());
        }
        Add | Sub | And | Or | Xor | Imul | Inc | Dec | Neg | Not => {
            let left = get(0)?;
            let v = match m {
                Neg => left.unary("-"),
                Not => left.unary("~"),
                Inc | Dec => left.bin(if m == Inc { "+" } else { "-" }, Imm(1)),
                Imul if ins.op_count() == 3 => get(1)?.bin("*", get(2)?),
                Imul if ins.op_count() == 1 => return None,
                _ => left.bin(
                    match m {
                        Add => "+",
                        Sub => "-",
                        And => "&",
                        Or => "|",
                        Xor => "^",
                        _ => "*",
                    },
                    get(1)?,
                ),
            };
            match m {
                Not => {}
                Imul => i.effects.push(Effect::UnknownFlags),
                Sub => i.effects.push(Effect::Compare(get(0)?, get(1)?, width)),
                _ => i.effects.push(Effect::ZeroTest(v.clone(), width)),
            }
            v
        }
        Cmovp | Cmovnp | Cmovs | Cmovns | Cmovo | Cmovno | Cmova | Cmovae | Cmovb | Cmovbe
        | Cmove | Cmovne | Cmovl | Cmovle | Cmovg | Cmovge => {
            condition(ins.condition_code()).select(get(1)?, get(0)?)
        }
        Push if ins.stack_pointer_increment() == -i32::from(bits / 8) => {
            let sp = sp();
            let new = sp.clone().bin("-", step);
            i.effects.push(Effect::Store(bits, new.clone(), get(0)?));
            i.assign(sp, new);
            return Some(());
        }
        Pop if width == bits
            && ins.op0_kind() == K::Register
            && ins.op0_register().full_register() != Register::RSP =>
        {
            let sp = sp();
            i.assign(get(0)?, sp.clone().unary(format!("load{bits}")));
            i.assign(sp.clone(), sp.bin("+", step));
            return Some(());
        }
        _ => return None,
    };
    if ins.op0_kind() == K::Memory {
        i.effects.push(Effect::Store(width, ptr(ins)?, value));
    } else if matches!(width, 32 | 64) {
        i.assign(get(0)?, value);
    } else if matches!(width, 8 | 16) {
        // Writing AL, DIL, etc. preserves all higher bits of the parent.
        // reg() rejects high-byte views such as AH.
        let Reg(name, 8 | 16) = get(0)? else {
            return None;
        };
        let full = Reg(name, bits);
        i.assign(
            full.clone(),
            full.bin("&", Imm(-1i64 << width))
                .bin("|", value.unary(format!("u{width}"))),
        );
    } else {
        return None;
    }
    Some(())
}
pub fn decode(bytes: &[u8], pc: u64, bits: u32) -> Option<Inst> {
    let ins = Decoder::with_ip(bits, bytes, pc, DecoderOptions::NONE).decode();
    if ins.is_invalid() {
        return None;
    }
    let mut text = String::new();
    IntelFormatter::new().format(&ins, &mut text);
    let mut i = Inst::new(pc, ins.len(), text)?;
    i.address_source = ins.mnemonic() == Lea;
    let near = matches!(ins.op0_kind(), K::NearBranch64 | K::NearBranch32);
    i.flow = match ins.flow_control() {
        F::Return => Flow::Return,
        F::UnconditionalBranch if near => Flow::Jump(ins.near_branch_target()),
        F::ConditionalBranch if near => {
            Flow::If(condition(ins.condition_code()), ins.near_branch_target())
        }
        F::Call if near => Flow::Call(Some(ins.near_branch_target())),
        F::IndirectCall => {
            i.indirect = operand(&ins, 0);
            Flow::Call(None)
        }
        F::IndirectBranch => {
            i.indirect = operand(&ins, 0);
            Flow::Indirect
        }
        F::UnconditionalBranch => Flow::Indirect,
        F::Next | F::Call => {
            if lift(&ins, &mut i).is_none() {
                i.effects.clear();
                if sse(&ins, &mut i).is_some() {
                    i.vector_op = true;
                } else {
                    i.opaque();
                }
            }
            Flow::Next
        }
        _ => Flow::Stop,
    };
    Some(i)
}

// Legacy SSE scalar register writes merge with the prior destination.
// MOVSS/MOVSD from memory, MOVD and MOVQ instead clear the upper lanes.
fn sse(ins: &Instruction, i: &mut Inst) -> Option<()> {
    use super::fp::op;
    let m = ins.mnemonic();
    let xmm = |n| {
        let r = ins.op_register(n);
        r.is_xmm()
            .then(|| Reg(format!("{r:?}").to_lowercase(), 128))
    };
    let read = |n| {
        if ins.op_kind(n) == K::Memory {
            operand(ins, n)
        } else {
            xmm(n)
        }
    };
    if ins.has_lock_prefix() {
        return None;
    }
    if m == Pextrw && ins.op1_register().is_xmm() {
        let x = xmm(1)?
            .bin(">>", Imm(i64::from(ins.immediate8() & 7) * 16))
            .unary("u16");
        if ins.op0_kind() == K::Memory {
            i.effects.push(Effect::Store(16, ptr(ins)?, x))
        } else {
            i.assign(operand(ins, 0)?, x)
        }
        return Some(());
    }
    if !ins.op0_register().is_xmm()
        && !ins.op1_register().is_xmm()
        && !matches!(m, Cvttss2si | Cvttsd2si)
    {
        return None;
    }
    let w = match m {
        Cmpss | Movss | Addss | Subss | Mulss | Divss | Minss | Maxss | Sqrtss | Comiss
        | Ucomiss | Cvtsi2ss | Cvtsd2ss | Cvttss2si | Movd => 32,
        _ => 64,
    };
    if matches!(m, Ucomiss | Comiss | Ucomisd | Comisd) {
        super::fp::compare(i, false, w, xmm(0)?, read(1)?);
        return Some(());
    }
    if matches!(
        m,
        Movss | Movsd | Movd | Movq | Movlps | Movlpd | Movhps | Movhpd
    ) && ins.op0_kind() == K::Memory
    {
        let mut x = xmm(1)?;
        if matches!(m, Movhps | Movhpd) {
            x = x.bin(">>", Imm(64))
        }
        i.effects.push(Effect::Store(w, ptr(ins)?, x));
        return Some(());
    }
    if matches!(m, Movd | Movq | Cvttss2si | Cvttsd2si) && ins.op0_register().is_gpr() {
        let dst = operand(ins, 0)?;
        let bits = ins.op0_register().size() * 8;
        let x = read(1)?;
        i.assign(
            dst,
            if matches!(m, Movd | Movq) {
                x.unary(format!("u{bits}"))
            } else {
                op(format!("trunc{w}_i{bits}"), [x])
            },
        );
        return Some(());
    }
    if matches!(m, Movmskps | Movmskpd | Pmovmskb) {
        i.assign(
            operand(ins, 0)?,
            op(
                if m == Pmovmskb {
                    "mask16x8"
                } else if m == Movmskps {
                    "mask4x32"
                } else {
                    "mask2x64"
                },
                [xmm(1)?],
            ),
        );
        return Some(());
    }
    let dst = xmm(0)?;
    let merge = |x| op(format!("merge{w}"), [dst.clone(), x]);
    let result = match m {
        Psllw | Pslld | Psllq | Psrlw | Psrld | Psrlq | Psraw | Psrad
            if ins.op1_kind() == K::Immediate8 =>
        {
            let kind = match m {
                Psllw | Pslld | Psllq => "ishl",
                Psraw | Psrad => "isar",
                _ => "ishr",
            };
            let bits = match m {
                Psllw | Psrlw | Psraw => 16,
                Psllq | Psrlq => 64,
                _ => 32,
            };
            op(
                format!("{kind}{}x{bits}_{}", 128 / bits, ins.immediate8()),
                [dst.clone()],
            )
        }
        Pslldq | Psrldq => {
            let n = ins.immediate8();
            if n >= 16 {
                Imm(0)
            } else {
                dst.clone()
                    .bin(if m == Pslldq { "<<" } else { ">>" }, Imm(8 * i64::from(n)))
            }
        }
        Pcmpeqb | Pcmpeqw | Pcmpeqd | Pcmpeqq | Pcmpgtb | Pcmpgtw | Pcmpgtd | Pcmpgtq => {
            let kind = if matches!(m, Pcmpeqb | Pcmpeqw | Pcmpeqd | Pcmpeqq) {
                "ieq"
            } else {
                "igt"
            };
            let bits = match m {
                Pcmpeqb | Pcmpgtb => 8,
                Pcmpeqw | Pcmpgtw => 16,
                Pcmpeqd | Pcmpgtd => 32,
                _ => 64,
            };
            op(
                format!("{kind}{}x{bits}", 128 / bits),
                [dst.clone(), read(1)?],
            )
        }
        Pshuflw | Pshufhw => op(
            format!(
                "iperm{}8x16_{}",
                if m == Pshuflw { "lo" } else { "hi" },
                ins.immediate8()
            ),
            [read(1)?],
        ),
        Punpcklbw | Punpckhbw | Punpcklwd | Punpckhwd | Psubusw | Psubusb | Pmuludq | Packuswb
        | Packssdw | Packsswb => {
            let tag = match m {
                Punpcklbw => "iziplo16x8",
                Punpckhbw => "iziphi16x8",
                Punpcklwd => "iziplo8x16",
                Punpckhwd => "iziphi8x16",
                Psubusw => "isubsat8x16",
                Psubusb => "isubsat16x8",
                Pmuludq => "imulwide4x32",
                Packuswb => "ipacku8x16",
                Packssdw => "ipacks4x32",
                _ => "ipacks8x16",
            };
            op(tag, [dst.clone(), read(1)?])
        }
        Pinsrw => op(
            format!("insert16_{}_0", ins.immediate8() & 7),
            [dst.clone(), operand(ins, 1)?],
        ),
        Cvtdq2ps | Cvttps2dq | Cvtps2pd | Cvtpd2ps => op(
            match m {
                Cvtdq2ps => "isfloat4x32",
                Cvttps2dq => "truncint4x32",
                Cvtps2pd => "extend4x32",
                _ => "reduce2x64",
            },
            [read(1)?],
        ),
        Movd | Movq => {
            if ins.op1_register().is_gpr() {
                operand(ins, 1)?
            } else {
                read(1)?.unary(format!("u{w}"))
            }
        }
        Movss | Movsd if ins.op1_kind() == K::Memory => read(1)?,
        Movss | Movsd | Movlps | Movlpd => merge(read(1)?),
        Movhps | Movhpd | Movlhps => op("mergehi", [dst.clone(), read(1)?]),
        Movhlps => merge(read(1)?.bin(">>", Imm(64))),
        Cvtsi2ss | Cvtsi2sd => {
            let bits = if ins.op1_kind() == K::Memory {
                ins.memory_size().size() * 8
            } else {
                ins.op1_register().size() * 8
            };
            if !matches!(bits, 32 | 64) {
                return None;
            }
            merge(op(format!("fromi{bits}_{w}"), [operand(ins, 1)?]))
        }
        Cvtss2sd | Cvtsd2ss => merge(op(format!("convert{w}"), [read(1)?])),
        Cmpss | Cmpsd | Cmpps | Cmppd => {
            let cmp = ["eq", "lt", "le", "un", "ne", "nlt", "nle", "ord"]
                [(ins.immediate8() & 7) as usize];
            let shape = match m {
                Cmpps => "4x32",
                Cmppd => "2x64",
                Cmpss => "32",
                _ => "64",
            };
            let test = op(format!("{cmp}{shape}"), [dst.clone(), read(1)?]);
            if matches!(m, Cmpss | Cmpsd) {
                merge(test)
            } else {
                test
            }
        }
        Sqrtps | Sqrtpd => op(
            if m == Sqrtps { "sqrt4x32" } else { "sqrt2x64" },
            [read(1)?],
        ),
        Minps | Minpd | Maxps | Maxpd => op(
            match m {
                Minps => "min4x32",
                Minpd => "min2x64",
                Maxps => "max4x32",
                _ => "max2x64",
            },
            [dst.clone(), read(1)?],
        ),
        Sqrtss | Sqrtsd => merge(op(format!("sqrt{w}"), [read(1)?])),
        Addss | Addsd | Subss | Subsd | Mulss | Mulsd | Divss | Divsd | Minss | Minsd | Maxss
        | Maxsd => {
            let kind = match m {
                Addss | Addsd => "add",
                Subss | Subsd => "sub",
                Mulss | Mulsd => "mul",
                Divss | Divsd => "div",
                Minss | Minsd => "min",
                _ => "max",
            };
            merge(op(format!("{kind}{w}"), [dst.clone(), read(1)?]))
        }
        Xorps | Xorpd | Pxor | Orps | Orpd | Por | Andps | Andpd | Pand | Andnps | Andnpd
        | Pandn => {
            let rhs = read(1)?;
            match m {
                Xorps | Xorpd | Pxor => dst.clone().bin("^", rhs),
                Orps | Orpd | Por => dst.clone().bin("|", rhs),
                Andps | Andpd | Pand => dst.clone().bin("&", rhs),
                _ => dst.clone().unary("~").bin("&", rhs),
            }
        }
        Addps | Addpd | Subps | Subpd | Mulps | Mulpd | Divps | Divpd | Paddb | Paddw | Paddd
        | Paddq | Psubb | Psubw | Psubd | Psubq | Pmullw | Pmulld => {
            let tag = match m {
                Addps => "add4x32",
                Addpd => "add2x64",
                Subps => "sub4x32",
                Subpd => "sub2x64",
                Mulps => "mul4x32",
                Mulpd => "mul2x64",
                Divps => "div4x32",
                Divpd => "div2x64",
                Paddb => "iadd16x8",
                Paddw => "iadd8x16",
                Paddd => "iadd4x32",
                Paddq => "iadd2x64",
                Psubb => "isub16x8",
                Psubw => "isub8x16",
                Psubd => "isub4x32",
                Psubq => "isub2x64",
                Pmullw => "imul8x16",
                _ => "imul4x32",
            };
            op(tag, [dst.clone(), read(1)?])
        }
        Shufps | Shufpd | Pshufd | Unpcklps | Unpckhps | Unpcklpd | Unpckhpd | Punpckldq
        | Punpckhdq | Punpcklqdq | Punpckhqdq => {
            let (tag, control) = match m {
                Shufps => ("shuffle32", ins.immediate8()),
                Shufpd => ("shuffle64", ins.immediate8()),
                Pshufd => ("permute32", ins.immediate8()),
                Unpcklps | Punpckldq => ("unpack32", 0),
                Unpckhps | Punpckhdq => ("unpack32", 1),
                Unpcklpd | Punpcklqdq => ("shuffle64", 0),
                _ => ("shuffle64", 3),
            };
            let arg = read(1)?;
            let name = format!("{tag}_{control}");
            if m == Pshufd {
                op(name, [arg])
            } else {
                op(name, [dst.clone(), arg])
            }
        }
        _ => return None,
    };
    i.assign(dst, result);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shift_flags_follow_the_masked_count() {
        for bytes in [
            &[0x48, 0xd1, 0xe8][..],
            &[0x48, 0xc1, 0xf8, 3],
            &[0xd1, 0xe0],
        ] {
            let op = decode(bytes, 0, 64).unwrap();
            assert!(
                matches!(&op.effects[..], [Effect::ZeroTest(x,w), Effect::Set(_,n,y)] if w==n && x==y)
            );
        }
        let noop = decode(&[0x48, 0xc1, 0xe8, 64], 0, 64).unwrap();
        assert!(matches!(&noop.effects[..], [Effect::Set(..)]));
        for bytes in [[0x48, 0xd3, 0xe8], [0x48, 0xd1, 0x28]] {
            let op = decode(&bytes, 0, 64).unwrap();
            assert!(matches!(op.effects.first(), Some(Effect::UnknownFlags)));
        }
    }
    #[test]
    fn x86_modes_and_stack_widths() {
        let push = decode(&[0x55], 0, 32).unwrap();
        assert!(
            matches!(&push.effects[..],[Effect::Store(32,_,Reg(r,32)),Effect::Set(s,32,Binary("-",_,n))] if r=="ebp"&&s=="esp"&&**n==Imm(4))
        );
        assert!(matches!(
            decode(&[0xe8, 0, 0, 0, 0], 0x1000, 32).unwrap().flow,
            Flow::Call(Some(0x1005))
        ));
        for bits in [32, 64] {
            let leave = decode(&[0xc9], 0, bits).unwrap();
            assert!(
                matches!(&leave.effects[..],[Effect::Set(_,_,_),Effect::Set(_,w,Unary(load,_)),Effect::Set(_,_,_)] if u32::from(*w)==bits&&load==&format!("load{bits}"))
            );
        }
        assert_eq!(decode(&[0x48, 0x89, 0xe5], 0, 32).unwrap().next, 1);
        assert_eq!(decode(&[0x48, 0x89, 0xe5], 0, 64).unwrap().next, 3);
    }
    #[test]
    fn x86_tls_retains_base_and_offset() {
        let mov = decode(&[0x64, 0x48, 0x8b, 4, 0x25, 0x28, 0, 0, 0], 0, 64).unwrap();
        assert!(
            matches!(&mov.effects[..],[Effect::Set(_,64,Unary(op,p))] if op=="load64"&&**p==Reg("fs_base".into(),64).bin("+",Imm(40)))
        );
        let sub = decode(&[0x64, 0x48, 0x2b, 4, 0x25, 0x28, 0, 0, 0], 0, 64).unwrap();
        assert!(matches!(
            &sub.effects[..],
            [Effect::Compare(_, _, 64), Effect::Set(_, 64, _)]
        ));
    }

    #[test]
    fn implicit_multiply_and_divide_capture_aliases() {
        for (bytes, w) in [(&[0xf7, 0xf2][..], 32), (&[0x48, 0xf7, 0xfa][..], 64)] {
            let inst = decode(bytes, 0, 64).unwrap();
            assert!(matches!(&inst.effects[..],[
                Effect::Set(_,_,Reg(d,_)),Effect::UnknownFlags,Effect::Ordered(_,op),
                Effect::Set(hi,_,_), Effect::Set(lo,_,_)
            ] if d=="rdx" && hi=="rdx" && lo=="rax" && op.bits==w && op.kind==crate::Access::Divide));
        }
        let mul = decode(&[0x48, 0xf7, 0x22], 0, 64).unwrap();
        assert!(matches!(&mul.effects[..],[
            Effect::Set(_,64,Unary(load,_)),Effect::UnknownFlags,Effect::Set(_,64,Binary("umulhi64",_,_)),Effect::Set(_,64,Binary("*",_,_))
        ] if load=="load64"));
    }
}
