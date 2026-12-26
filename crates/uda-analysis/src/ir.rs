//! Machine-level values. Register names denote the full register, reads and
//! writes carry widths separately so Wn and Xn share the same storage.
use serde::Serialize;
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Expr {
    Reg(String, u8),
    Imm(i64),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Unary(String, Box<Expr>),
    Condition(&'static str),
    Select(Box<Expr>, Box<Expr>, Box<Expr>),
}
impl Expr {
    pub fn bin(self, op: &'static str, rhs: Self) -> Self {
        if rhs == Self::Imm(0) && matches!(op, "+" | "-" | "|" | "^" | "<<" | ">>") {
            return self;
        }
        if self == Self::Imm(0) && matches!(op, "+" | "|" | "^") {
            return rhs;
        }
        if self == rhs && matches!(op, "^" | "-") {
            return Self::Imm(0);
        }
        Self::Binary(op, Box::new(self), Box::new(rhs))
    }
    pub fn unary(self, op: impl Into<String>) -> Self {
        Self::Unary(op.into(), Box::new(self))
    }
    pub fn select(self, t: Self, f: Self) -> Self {
        Self::Select(Box::new(self), Box::new(t), Box::new(f))
    }
}
#[derive(Clone, Debug, Serialize)]
pub enum Effect {
    Set(String, u8, Expr),
    Compare(Expr, Expr, u8),
    /// Only equality with zero is known. In particular carry and overflow
    /// cannot be reconstructed by a comparison of the result against zero.
    ZeroTest(Expr, u8),
    UnknownFlags,
    WriteNzcv(Expr),
    Store(u8, Expr, Expr),
    Ordered(Option<String>, super::Ordered<Expr>),
    Opaque,
}
#[derive(Clone, Debug, Serialize)]
pub enum Flow {
    Next,
    Return,
    Stop,
    Call(Option<u64>),
    Jump(u64),
    If(Expr, u64),
    Indirect,
    Switch(Box<super::JumpTable>),
    Tail(u64),
}
/// Supplement the portable ZeroTest with the original ARM operands.
#[derive(Clone, Debug, Serialize)]
pub struct ArmFlags {
    pub inputs: Option<(Expr, Expr)>,
    pub add: bool,
    pub guard: Option<(&'static str, u8)>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Inst {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arm_flags: Option<Box<ArmFlags>>,
    pub address: u64,
    pub next: u64,
    pub text: String,
    pub indirect: Option<Expr>,
    /// Indirect call to the first word of a Darwin thread-local descriptor.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tlv: bool,
    /// Byte offset in a pointer table loaded from a receiver.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table_offset: Option<u64>,
    #[serde(skip)]
    pub(crate) address_source: bool,
    /// Argument-register reads and writes only. Opaque memory, flag and
    /// vector effects remain barriers to every other analysis.
    #[serde(skip)]
    pub(crate) opaque_args: Option<(u16, u16)>,
    #[serde(skip)]
    pub(crate) vector_op: bool,
    pub effects: Vec<Effect>,
    pub flow: Flow,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_return: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inferred_no_return: bool,
}
impl Inst {
    pub fn new(address: u64, len: usize, text: String) -> Option<Self> {
        Some(Self {
            address,
            next: address.checked_add(len as u64)?,
            text,
            indirect: None,
            tlv: false,
            table_offset: None,
            address_source: false,
            arm_flags: None,
            opaque_args: None,
            vector_op: false,
            effects: vec![],
            flow: Flow::Next,
            no_return: false,
            inferred_no_return: false,
        })
    }
    pub fn assign(&mut self, dest: Expr, value: Expr) {
        match dest {
            Expr::Reg(r, w) => self.effects.push(Effect::Set(r, w, value)),
            Expr::Imm(0) => {}
            _ => self.opaque(),
        }
    }
    pub fn opaque(&mut self) {
        self.effects.push(Effect::Opaque);
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub enum Abi {
    Aapcs32,
    I386,
    Arm64,
    SysV,
    Win64,
}
impl Abi {
    pub fn second_result(self) -> Option<&'static str> {
        match self {
            Self::Arm64 => Some("x1"),
            Self::SysV => Some("rdx"),
            Self::Aapcs32 => Some("r1"),
            Self::I386 | Self::Win64 => None,
        }
    }

    pub(crate) fn tlv_saved(self, name: &str) -> bool {
        self == Self::Arm64
            && name
                .strip_prefix('x')
                .and_then(|s| s.parse::<u8>().ok())
                .is_some_and(|n| (1..=15).contains(&n))
    }
    pub fn preserved(self, name: &str) -> bool {
        match self {
            Self::Aapcs32 => matches!(
                name,
                "sp" | "r4" | "r5" | "r6" | "r7" | "r8" | "r9" | "r10" | "r11"
            ),
            Self::I386 => matches!(name, "esp" | "ebx" | "esi" | "edi" | "ebp"),
            Self::Arm64 => {
                name == "sp"
                    || name
                        .strip_prefix('x')
                        .and_then(|s| s.parse::<u8>().ok())
                        .is_some_and(|n| (19..=29).contains(&n))
            }
            _ => {
                matches!(name, "rsp" | "rbx" | "rbp" | "r12" | "r13" | "r14" | "r15")
                    || (self == Self::Win64 && matches!(name, "rdi" | "rsi"))
            }
        }
    }
    pub fn args(self) -> &'static [&'static str] {
        match self {
            Self::Arm64 => &["x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7"],
            Self::Aapcs32 => &["r0", "r1", "r2", "r3"],
            Self::I386 => &[],
            Self::SysV => &["rdi", "rsi", "rdx", "rcx", "r8", "r9"],
            Self::Win64 => &["rcx", "rdx", "r8", "r9"],
        }
    }
    pub fn result(self) -> &'static str {
        match self {
            Self::Aapcs32 => "r0",
            Self::I386 => "eax",
            Self::Arm64 => "x0",
            _ => "rax",
        }
    }
}
