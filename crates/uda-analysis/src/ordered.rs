//! An ordered operation stays one effect, even if its result is discarded.
//! For memory operations operands are address first, then expected (CAS only), then input data.
use super::*;
use yaxpeax_arm::armv8::a64::{Opcode, Opcode::*, Operand as O, SizeCode};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub enum Access {
    /// Faulting x86 divide. Inputs are the high word, low word and divisor.
    Divide,
    Load,
    Store,
    FetchAdd,
    Exchange,
    CompareExchange,
    Barrier,
}
#[derive(Debug, Clone, Serialize)]
pub struct Ordered<T> {
    pub kind: Access,
    pub bits: u8,
    pub order: &'static str,
    pub operands: Vec<T>,
}
impl<T> Ordered<T> {
    pub(super) fn map<U>(&self, f: impl FnMut(&T) -> U) -> Ordered<U> {
        Ordered {
            kind: self.kind,
            bits: self.bits,
            order: self.order,
            operands: self.operands.iter().map(f).collect(),
        }
    }
    pub(super) fn format(&self, f: impl FnMut(&T) -> String) -> String {
        let op = match self.kind {
            Access::Barrier | Access::Divide => {
                return format!(
                    "{}({})",
                    self.order,
                    self.operands.iter().map(f).collect::<Vec<_>>().join(", ")
                );
            }
            Access::Load => "load",
            Access::Store => "store",
            Access::FetchAdd => "fetch_add",
            Access::Exchange => "exchange",
            Access::CompareExchange => "compare_exchange",
        };
        let args = self.operands.iter().map(f).collect::<Vec<_>>().join(", ");
        format!("atomic_{op}{}_{}({args})", self.bits, self.order)
    }
}

pub(super) fn decode(op: Opcode, [a, b, c, _]: [O; 4]) -> Option<Effect> {
    use Expr::*;
    let reg = |operand| match operand {
        O::Register(s, n) => Some(if n == 31 {
            Imm(0)
        } else {
            Reg(format!("x{n}"), if s == SizeCode::X { 64 } else { 32 })
        }),
        _ => None,
    };
    let base = |operand| match operand {
        O::RegPreIndex(n, off, false) => Some(
            Reg(
                if n == 31 {
                    "sp".into()
                } else {
                    format!("x{n}")
                },
                64,
            )
            .bin("+", Imm(i64::from(off))),
        ),
        _ => None,
    };
    let bits = match op {
        DMB(_) | ISB | DSB(_) => 0,
        CASB(_) | LDADDB(_) | SWPB(_) | LDARB | LDAPRB | LDAPURB | STLRB | STLURB => 8,
        CASH(_) | LDADDH(_) | SWPH(_) | LDARH | LDAPRH | LDAPURH | STLRH | STLURH => 16,
        _ if matches!(a, O::Register(SizeCode::X, _)) => 64,
        _ => 32,
    };
    let dst = |operand| match reg(operand)? {
        Reg(r, _) => Some(Some(r)),
        Imm(0) => Some(None),
        _ => None,
    };
    let order = |ar: u8, discard: bool| match if discard { ar & 1 } else { ar } {
        0 => "relaxed",
        1 => "release",
        2 => "acquire",
        _ => "acq_rel",
    };
    let (kind, order, out, operands) = match op {
        LDADD(ar) | LDADDB(ar) | LDADDH(ar) | SWP(ar) | SWPB(ar) | SWPH(ar) => {
            let out = dst(b)?;
            let kind = if matches!(op, SWP(_) | SWPB(_) | SWPH(_)) {
                Access::Exchange
            } else {
                Access::FetchAdd
            };
            (kind, order(ar, out.is_none()), out, vec![base(c)?, reg(a)?])
        }
        CAS(ar) | CASB(ar) | CASH(ar) => {
            let out = dst(a)?;
            (
                Access::CompareExchange,
                order(ar, out.is_none()),
                out,
                vec![base(c)?, reg(a)?, reg(b)?],
            )
        }
        LDAR | LDARB | LDARH | LDAPR | LDAPRB | LDAPRH | LDAPUR | LDAPURB | LDAPURH => {
            let mode = if matches!(op, LDAR | LDARB | LDARH) {
                "acquire"
            } else {
                "rcpc_acquire"
            };
            (Access::Load, mode, dst(a)?, vec![base(b)?])
        }
        STLR | STLRB | STLRH | STLUR | STLURB | STLURH => {
            (Access::Store, "release", None, vec![base(b)?, reg(a)?])
        }
        DMB(domain) | DSB(domain) => {
            let name = if matches!(op, DMB(_)) { "dmb" } else { "dsb" };
            (Access::Barrier, name, None, vec![Imm(domain.into())])
        }
        ISB => (Access::Barrier, "isb", None, vec![]),
        _ => return None,
    };
    Some(Effect::Ordered(
        out,
        Ordered {
            kind,
            order,
            bits,
            operands,
        },
    ))
}
