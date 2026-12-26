//! Analyst-supplied names and types are presentation constraints on SSA values.
//! Never alter machine widths, register reads, call targets or control flow.
use crate::{
    Abi, Decompilation,
    ssa::{Op, Term, Type},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub type Bindings = BTreeMap<(u64, String), Binding>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub offset: u32,
    pub size: u32,
    pub name: String,
    pub ty: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub register: String,
    pub name: String,
    pub ty: String,
    #[serde(default)]
    pub fields: Vec<Member>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<Variant>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    pub value: i64,
    pub name: String,
}
#[derive(Clone, Debug, Serialize)]
pub struct Input {
    pub slot: usize,
    pub register: String,
    pub ty: String,
    pub width: u8,
    pub accesses: Vec<Access>,
    pub pointer_type: Option<String>,
    pub comparisons: BTreeMap<i64, String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Access {
    pub pc: String,
    pub offset: u32,
    pub bits: u8,
    pub write: bool,
    pub instruction: String,
}
fn ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && !matches!(
            s,
            "return"
                | "void"
                | "if"
                | "else"
                | "switch"
                | "break"
                | "continue"
                | "goto"
                | "case"
                | "default"
                | "while"
                | "for"
                | "do"
                | "this"
                | "out"
                | "frame"
                | "locals"
                | "class"
                | "struct"
                | "union"
                | "enum"
                | "typedef"
                | "true"
                | "false"
                | "int"
                | "long"
                | "short"
                | "char"
                | "float"
                | "double"
                | "sizeof"
                | "const"
                | "static"
                | "bool"
                | "unsigned"
                | "signed"
        )
}
fn scalar(s: &str) -> Option<u8> {
    let s = s
        .strip_prefix("bits")
        .or_else(|| s.strip_prefix('u'))
        .or_else(|| s.strip_prefix('i'))?;
    match s {
        "8" => Some(8),
        "16" => Some(16),
        "32" => Some(32),
        "64" => Some(64),
        _ => None,
    }
}
impl Binding {
    pub fn declaration(&self) -> String {
        if !self.variants.is_empty() {
            format!("enum {} {}", self.ty, self.name)
        } else if self.fields.is_empty() {
            format!("{} {}", self.ty, self.name)
        } else {
            format!("{} *{}", self.ty, self.name)
        }
    }
    pub fn validate(&self, input: &Input) -> Result<(), String> {
        if !ident(&self.name) || self.register != input.register || self.fields.len() > 32 {
            return Err("Invalid name or ABI register".into());
        }
        if !self.variants.is_empty() {
            let mut names = std::collections::BTreeSet::new();
            let mut values = std::collections::BTreeSet::new();
            if !ident(&self.ty)
                || !self.fields.is_empty()
                || self.variants.len() > 32
                || !input.accesses.is_empty()
                || input.ty.starts_with("ptr")
                || input.ty == "bool"
                || input.ty == "unknown"
                || self.variants.iter().any(|v| {
                    !ident(&v.name)
                        || v.name == self.name
                        || !names.insert(&v.name)
                        || !values.insert(v.value)
                        || !input.comparisons.contains_key(&v.value)
                })
            {
                return Err(
                    "Enum labels need distinct names and values from exact-width comparisons"
                        .into(),
                );
            }
            return Ok(());
        }
        if self.fields.is_empty() {
            if input.pointer_type.as_ref() == Some(&self.ty) {
                return Ok(());
            }
            let bits = scalar(&self.ty).ok_or("Use bits8/16/32/64, i8/16/32/64 or u8/16/32/64")?;
            if input.width != bits
                || input.ty.starts_with("ptr")
                || !input.accesses.is_empty()
                || input.ty == "unknown"
                || input.ty == "bool"
            {
                return Err(format!("Conflicts with recovered {} input", input.ty));
            }
            return Ok(());
        }
        if !ident(&self.ty) || input.width != 64 {
            return Err("Expected a 64-bit structure pointer and type name".into());
        }
        let mut next = 0;
        let mut names = std::collections::BTreeSet::new();
        for f in &self.fields {
            if !ident(&f.name) || !names.insert(&f.name) || f.offset < next {
                return Err("Invalid, duplicate or overlapping field".into());
            }
            let width = scalar(&f.ty).ok_or("Expected a fixed-width field type")?;
            if f.size != u32::from(width / 8)
                || !input
                    .accesses
                    .iter()
                    .any(|a| a.offset == f.offset && a.bits == width)
            {
                return Err(format!(
                    "No matching {width}-bit SSA access at +{:#x}",
                    f.offset
                ));
            }
            next = f.offset.checked_add(f.size).ok_or("Offset overflow")?;
        }
        Ok(())
    }
}
pub(crate) fn direct(t: &Term) -> Option<(usize, u32)> {
    match t {
        Term::Value(id, 64) => Some((*id, 0)),
        Term::Binary("+", base, offset) => match (&**base, &**offset) {
            (Term::Value(id, 64), Term::Const(n)) => Some((*id, u32::try_from(*n).ok()?)),
            _ => None,
        },
        _ => None,
    }
}
fn loads(t: &Term, visit: &mut impl FnMut(&Term, u8, bool)) {
    match t {
        Term::Unary(op, a) => {
            if let Some(bits) = op.strip_prefix("load").and_then(|s| s.parse().ok()) {
                visit(a, bits, false)
            }
            loads(a, visit);
        }
        Term::Binary(_, a, b) | Term::Compare(_, _, a, b) => {
            loads(a, visit);
            loads(b, visit);
        }
        Term::Select(a, b, c) => {
            loads(a, visit);
            loads(b, visit);
            loads(c, visit);
        }
        _ => {}
    }
}
impl Decompilation {
    pub fn input_evidence(&self) -> Vec<Input> {
        let Some(s) = &self.ssa else { return vec![] };
        let mut inputs = BTreeMap::new();
        for &id in &s.inputs {
            let v = &s.values[id];
            let Some(i) = self.abi.args().iter().position(|&r| r == v.location) else {
                continue;
            };
            if !matches!(v.op, Op::Input) {
                continue;
            }
            let width = match v.ty {
                Type::Pointer { .. } if matches!(self.abi, Abi::I386 | Abi::Aapcs32) => 32,
                _ => v.ty.width().unwrap_or(v.bits),
            };
            inputs.insert(
                id,
                Input {
                    slot: i + 1,
                    register: v.location.clone(),
                    ty: v.ty.to_string(),
                    width,
                    accesses: vec![],
                    comparisons: Default::default(),
                    pointer_type: s.views.get(&id).and_then(|v| {
                        let bits = v.dereferences.last()?;
                        Some(
                            v.dereferences
                                .iter()
                                .fold(format!("bits{bits}"), |t, _| format!("ptr<{t}>")),
                        )
                    }),
                },
            );
        }
        if inputs.is_empty() {
            return vec![];
        }
        let ins: BTreeMap<_, _> = self
            .graph
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .map(|i| (i.address, &i.text))
            .collect();
        for v in &s.values {
            let mut access = |t: &Term, bits, write| {
                if let Some((id, offset)) = direct(t)
                    && let Some(input) = inputs.get_mut(&id)
                    && let Some(text) = ins.get(&v.address)
                {
                    input.accesses.push(Access {
                        offset,
                        bits,
                        write,
                        pc: format!("{:#x}", v.address),
                        instruction: (*text).clone(),
                    });
                }
            };
            match &v.op {
                Op::Assign(t) => loads(t, &mut access),
                Op::Store { address, value } => {
                    access(address, v.bits, true);
                    loads(value, &mut access);
                }
                _ => {}
            }
        }
        // Keep enum labels local to explicit equality tests on the original input.
        fn comparisons(t: &Term, pc: u64, inputs: &mut BTreeMap<usize, Input>) {
            match t {
                Term::Compare("==" | "!=", width, a, b) => {
                    if let (Term::Value(id, bits), Term::Const(n)) = (&**a, &**b)
                        && bits == width
                        && let Some(i) = inputs.get_mut(id)
                        && i.width == *width
                        && i.comparisons.len() < 64
                    {
                        i.comparisons.insert(*n, format!("{pc:#x}"));
                    }
                }
                Term::Select(c, a, b) => {
                    for t in [c, a, b] {
                        comparisons(t, pc, inputs)
                    }
                }
                Term::Unary(_, a) => comparisons(a, pc, inputs),
                Term::Binary(_, a, b) => {
                    comparisons(a, pc, inputs);
                    comparisons(b, pc, inputs);
                }
                _ => {}
            }
        }
        for v in &s.values {
            if let Op::Assign(t) = &v.op {
                comparisons(t, v.address, &mut inputs);
            }
        }
        let ends: BTreeMap<_, _> = self
            .graph
            .blocks
            .iter()
            .filter_map(|b| Some((b.address, b.instructions.last()?.address)))
            .collect();
        for b in &s.blocks {
            if let crate::ssa::Exit::Branch(t, _, _) = &b.exit {
                let pc = ends.get(&b.address).copied().unwrap_or(b.address);
                comparisons(t, pc, &mut inputs);
            }
        }
        inputs.into_values().collect()
    }
}

// Forward only when the exact SSA input reaches every corresponding known
// direct argument unchanged. Never infer a field use from a callee alone.
pub(crate) fn forwarded(d: &Decompilation, inputs: &[Input], bindings: &mut Bindings) {
    let Some(s) = &d.ssa else { return };
    let entry = d.graph.function.address;
    let mut proposals = BTreeMap::<usize, Option<Binding>>::new();
    for v in &s.values {
        let Op::Call {
            arguments,
            indirect,
            target,
            inferred,
            partial,
            ..
        } = &v.op
        else {
            continue;
        };
        let site = crate::arguments::at(&d.call_inputs, v.address);
        let args = site
            .and_then(|c| c.arguments.as_deref())
            .unwrap_or_default();
        for (i, &id) in arguments.iter().enumerate() {
            if !s.inputs.contains(&id) {
                continue;
            }
            let reg = &s.values[id].location;
            let Some(input) = inputs.iter().find(|p| p.register == *reg) else {
                continue;
            };
            if bindings.contains_key(&(entry, reg.clone())) {
                continue;
            }
            let candidate = target
                .filter(|&t| t != entry && indirect.is_none() && !*inferred && !*partial)
                .and_then(|t| bindings.get(&(t, args.get(i)?.register.to_string())))
                .filter(|b| {
                    !d.pseudocode
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .any(|t| t == b.name)
                })
                .and_then(|b| {
                    let mut b = b.clone();
                    b.register = reg.clone();
                    if b.fields.is_empty() {
                        b.validate(input).ok()?;
                    } else if input.width != 64
                        || !input.accesses.is_empty()
                        || !matches!(s.values[id].ty, Type::Pointer { .. } | Type::Bits(64))
                    {
                        return None;
                    }
                    Some(b)
                });
            proposals
                .entry(id)
                .and_modify(|prev| {
                    if *prev != candidate {
                        *prev = None
                    }
                })
                .or_insert(candidate);
        }
    }
    for b in proposals.values().flatten() {
        if proposals
            .values()
            .flatten()
            .filter(|p| p.name == b.name)
            .count()
            == 1
            && !bindings
                .iter()
                .any(|((a, _), p)| *a == entry && p.name == b.name)
        {
            bindings.insert((entry, b.register.clone()), b.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parameter() -> (Binding, Input) {
        let binding = Binding {
            register: "x0".into(),
            name: "count".into(),
            ty: "u32".into(),
            fields: vec![],
            variants: vec![],
        };
        let input = Input {
            slot: 0,
            register: binding.register.clone(),
            ty: "bits32".into(),
            width: 32,
            accesses: vec![],
            comparisons: Default::default(),
            pointer_type: None,
        };
        (binding, input)
    }

    #[test]
    fn scalar_review_respects_machine_evidence() {
        let (mut b, mut i) = parameter();
        assert!(b.validate(&i).is_ok());
        b.name = "return".into();
        assert!(b.validate(&i).is_err());
        b.name = "length".into();
        b.ty = "u64".into();
        assert!(b.validate(&i).is_err());
        b.ty = "i32".into();
        for ty in ["bool", "unknown", "ptr32"] {
            i.ty = ty.into();
            assert!(b.validate(&i).is_err());
        }
    }

    #[test]
    fn fields_require_distinct_names_nonoverlap_and_exact_access_width() {
        let (mut b, mut i) = parameter();
        i.width = 64;
        i.ty = "ptr64".into();
        b.ty = "Record".into();
        for offset in [0, 2, 4] {
            i.accesses.push(Access {
                pc: "0x100".into(),
                offset,
                bits: 32,
                write: false,
                instruction: String::new(),
            });
        }
        for (offset, name) in [(0, "flags"), (4, "count")] {
            b.fields.push(Member {
                offset,
                name: name.into(),
                size: 4,
                ty: "u32".into(),
            });
        }
        assert!(b.validate(&i).is_ok());
        b.fields[1].name = "flags".into();
        assert!(b.validate(&i).is_err());
        b.fields[1].name = "count".into();
        b.fields[1].offset = 2;
        assert!(b.validate(&i).is_err());
        b.fields[1].offset = 4;
        b.fields[1].ty = "u16".into();
        b.fields[1].size = 2;
        assert!(b.validate(&i).is_err());
    }
}

#[cfg(test)]
mod additional_validation {
    use super::*;
    #[test]
    fn reject_guessed_enum_and_pointer_depth() {
        let mut input = Input {
            slot: 1,
            register: "x0".into(),
            ty: "bits32".into(),
            width: 32,
            accesses: vec![],
            pointer_type: None,
            comparisons: [(1, "0x18".into())].into(),
        };
        let mut b = Binding {
            register: "x0".into(),
            name: "state".into(),
            ty: "Mode".into(),
            fields: vec![],
            variants: vec![Variant {
                value: 2,
                name: "Ready".into(),
            }],
        };
        assert!(b.validate(&input).is_err());
        b.variants[0].value = 1;
        assert!(b.validate(&input).is_ok());
        b.variants.push(b.variants[0].clone());
        assert!(b.validate(&input).is_err());
        b.variants.clear();
        input.ty = "ptr".into();
        input.width = 64;
        input.pointer_type = Some("ptr<ptr<bits32>>".into());
        b.ty = "ptr<ptr<bits64>>".into();
        assert!(b.validate(&input).is_err());
        b.ty = input.pointer_type.clone().unwrap();
        assert!(b.validate(&input).is_ok());
    }
}
