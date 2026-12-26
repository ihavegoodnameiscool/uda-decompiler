//! C11 export from the structured listing. Keep the region builder's order,
//! parse balanced expressions and lower memory accesses at their real width.
//! Unknown machine state is an external dependency, never a zero constant.
mod branches;
mod control;
mod decisions;
mod exits;
mod finish;
mod floating;
mod indirect;
mod latches;
mod layout;
mod liveness;
mod predicates;
mod records;
mod results;
mod regions;
mod slots;
mod spills;
mod varargs;
mod wide;
use super::*;
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq)]
enum Ty {
    Void,
    Char,
    Bool,
    Float(u8),
    Int(u8, bool),
    Ptr(Box<Ty>),
}
impl Ty {
    fn parse(s: &str, word: u8) -> Option<Self> {
        Some(match s {
            "" | "unknown" | "let" => Self::Int(word, false),
            "void" | "noreturn" => Self::Void,
            "f32" => Self::Float(32),
            "f64" => Self::Float(64),
            "char" => Self::Char,
            "bool" | "bits1" => Self::Bool,
            "ptr" => Self::Ptr(Box::new(Self::Void)),
            _ if s.starts_with("ptr<") => {
                Self::Ptr(Box::new(Self::parse(s.get(4..)?.strip_suffix('>')?, word)?))
            }
            _ => {
                let n = s
                    .strip_prefix("bits")
                    .or_else(|| s.strip_prefix(['i', 'u']))?
                    .parse()
                    .ok()?;
                if !matches!(n, 8 | 16 | 32 | 64 | 128) {
                    return None;
                }
                Self::Int(n, s.starts_with('i'))
            }
        })
    }
    fn c(&self) -> String {
        match self {
            Self::Float(32) => "float".into(),
            Self::Float(_) => "double".into(),
            Self::Char => "char".into(),
            Self::Void => "void".into(),
            Self::Bool => "_Bool".into(),
            Self::Ptr(x) => format!("{} *", x.c()),
            Self::Int(n, s) => format!(
                "{}{}",
                if *s { "signed " } else { "unsigned " },
                match n {
                    8 => "char",
                    16 => "short",
                    32 => "int",
                    64 => "long long",
                    128 => "__int128",
                    _ => unreachable!(),
                }
            ),
        }
    }
}
fn id(s: &str) -> bool {
    s.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
fn register(s: &str) -> bool {
    matches!(
        s,
        "arm_fpcc"
            | "arm_cond_fpcc"
            | "x86_fpcc"
            | "wide_operand"
            | "wide_quotient"
            | "sp"
            | "lr"
            | "fs_base"
            | "gs_base"
            | "_"
            | "rsp"
            | "rax"
            | "rbx"
            | "rcx"
            | "rdx"
            | "rsi"
            | "rdi"
            | "rbp"
            | "esp"
            | "eax"
            | "ebx"
            | "ecx"
            | "edx"
            | "esi"
            | "edi"
            | "ebp"
    ) || ["r", "x", "xmm", "s", "d", "v"].iter().any(|p| {
        s.strip_prefix(p)
            .is_some_and(|n| n.parse::<u8>().is_ok_and(|v| v < 32))
    })
}
#[derive(Debug)]
enum Node {
    Text(String),
    Name(String),
    Group(Vec<Node>),
    Call(String, Vec<Vec<Node>>),
    Indirect(String, Vec<Vec<Node>>),
    Cast(Ty, Vec<Node>),
    Load(Ty, Vec<Node>),
    Store(Ty, Vec<Node>, Vec<Node>),
}
fn quoted(input: &str) -> Option<usize> {
    let mut escape = false;
    for (i, b) in input.bytes().enumerate().skip(1) {
        if escape {
            escape = false
        } else if b == b'\\' {
            escape = true
        } else if b == input.as_bytes()[0] {
            return Some(i + 1);
        }
    }
    None
}
fn literal(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('u') if it.peek() == Some(&'{') => {
                    it.next();
                    let n = it.by_ref().take_while(|&v| v != '}').collect::<String>();
                    if let Ok(code) = u32::from_str_radix(&n, 16) {
                        if code < 128 {
                            let _ = write!(out, "\\{code:03o}");
                        } else {
                            let _ = write!(out, "\\U{code:08x}");
                        }
                    }
                }
                Some(ch) => {
                    out.push(c);
                    out.push(ch)
                }
                None => out.push(c),
            }
        } else {
            out.push(c)
        }
    }
    out
}
fn parse(s: &mut &str, depth: usize) -> Option<Vec<Node>> {
    if depth > 192 {
        return None;
    }
    let mut out = vec![];
    while !s.is_empty() {
        let b = s.as_bytes()[0];
        if depth > 0 && matches!(b, b')' | b',') {
            break;
        }
        if b == b'"' || b == b'\'' || s.starts_with("/*") {
            let n = if b == b'/' {
                s.find("*/")? + 2
            } else {
                quoted(s)?
            };
            out.push(Node::Text(literal(&s[..n])));
            *s = &s[n..];
            continue;
        }
        if s.starts_with("...") {
            out.push(Node::Call("uda_unknown_args".into(), vec![]));
            *s = &s[3..];
            continue;
        }
        if s.starts_with(":=") {
            out.push(Node::Text("=".into()));
            *s = &s[2..];
            continue;
        }
        if let Some((callee, rest)) = s.strip_prefix("(*").and_then(|v| v.split_once(")("))
            && (id(callee)
                || callee
                    .strip_prefix("0x")
                    .is_some_and(|x| u64::from_str_radix(x, 16).is_ok()))
        {
            *s = rest;
            out.push(Node::Indirect(
                callee.to_owned(),
                indirect::arguments(s, depth)?,
            ));
            continue;
        }
        if b == b'(' {
            *s = &s[1..];
            let inner = parse(s, depth + 1)?;
            *s = s.strip_prefix(')')?;
            out.push(Node::Group(inner));
            continue;
        }
        if b.is_ascii_alphanumeric() || b == b'_' {
            let n = s
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count();
            let name = &s[..n];
            *s = &s[n..];
            if !s.starts_with('(') {
                out.push(Node::Name(name.into()));
                continue;
            }
            *s = &s[1..];
            let mut args = indirect::arguments(s, depth)?;
            let node = if args.len() == 1
                && let Some(w) = name.strip_prefix("load")
                && let Some(ty) = Ty::parse(&format!("bits{w}"), 64)
            {
                Node::Load(ty, args.pop()?)
            } else if args.len() == 2
                && let Some(w) = name.strip_prefix("store")
                && let Some(ty) = Ty::parse(&format!("bits{w}"), 64)
            {
                let value = args.pop()?;
                Node::Store(ty, args.pop()?, value)
            } else if args.len() == 1
                && name.starts_with(['u', 'i'])
                && let Some(ty @ Ty::Int(..)) = Ty::parse(name, 64)
            {
                Node::Cast(ty, args.pop()?)
            } else {
                Node::Call(if name == "asm" { "uda_opaque" } else { name }.into(), args)
            };
            out.push(node);
            continue;
        }
        let c = s.chars().next()?;
        out.push(Node::Text(c.to_string()));
        *s = &s[c.len_utf8()..];
    }
    Some(out)
}

struct Writer {
    wide_ops: BTreeMap<String, (String, String)>,
    fp_ops: bool,
    fp_types: BTreeSet<String>,
    self_name: String,
    fixed: BTreeMap<String, (Ty, Vec<Ty>)>,
    incompatible: BTreeSet<String>,
    param_types: Vec<Ty>,
    slots: slots::Slots,
    word: u8,
    registers: BTreeSet<String>,
    calls: BTreeSet<String>,
    pairs: BTreeSet<String>,
    index_types: BTreeMap<String, String>,
    frame_union: bool,
    locals: BTreeSet<String>,
}
impl Writer {
    fn index_type(&mut self, name: &str, ty: &Ty) {
        if let Ty::Ptr(inner) = ty
            && !matches!(**inner, Ty::Void)
        {
            let element = if matches!(**inner, Ty::Ptr(_)) {
                self.unsigned()
            } else {
                inner.c()
            };
            self.index_types.insert(name.into(), element);
        }
    }
    fn unsigned(&self) -> String {
        Ty::Int(self.word, false).c()
    }
    // A tentative SSA input can outlive its definition after pruning.
    // Retain the argument slot and make the missing value explicit.
    fn argument(&mut self, nodes: &[Node]) -> String {
        let (label, value) = match nodes {
            [Node::Name(v)] => ("", v),
            [Node::Text(note), Node::Name(v)]
                if note.starts_with("/* ") && note.ends_with("? */ ") =>
            {
                (note.as_str(), v)
            }
            _ => return self.expr(nodes),
        };
        if value
            .strip_prefix("value")
            .is_some_and(|v| v.parse::<usize>().is_ok())
            && !self.locals.contains(value)
        {
            self.calls.insert("uda_unknown_arg".into());
            return format!("{label}uda_unknown_arg() /* {value} unavailable */");
        }
        self.expr(nodes)
    }
    fn expr(&mut self, nodes: &[Node]) -> String {
        let mut out = String::new();
        for (i, n) in nodes.iter().enumerate() {
            match n {
                Node::Text(t) => out.push_str(t),
                Node::Name(n) => {
                    if let Some(ty) = self.index_types.get(n)
                        && matches!(nodes.get(i+1),Some(Node::Text(t)) if t=="[")
                    {
                        let _ = write!(out, "(({ty} *){n})");
                        continue;
                    }
                    if n == "frame"
                        && (out.ends_with(" - ")
                            || matches!(nodes.get(i+2),Some(Node::Text(op)) if matches!(op.as_str(),"|"|"&"|"^")))
                    {
                        let prefix = if self.frame_union { "uda_storage." } else { "" };
                        let _ = write!(out, "(({}){prefix}frame)", self.unsigned());
                        continue;
                    }
                    if self.frame_union && matches!(n.as_str(), "frame" | "locals") {
                        out.push_str("uda_storage.");
                    }
                    if n == "pair_base"
                        || register(n)
                        || n.strip_prefix("entry_")
                            .or_else(|| n.strip_prefix("unknown_entry_"))
                            .is_some_and(register)
                    {
                        self.registers.insert(n.clone());
                    }
                    out.push_str(if n == "true" {
                        "1"
                    } else if n == "false" {
                        "0"
                    } else {
                        n
                    })
                }
                Node::Group(inner) => {
                    if out.ends_with(" - ")
                        && matches!(inner.first(),Some(Node::Name(n)) if n=="frame")
                    {
                        let _ = write!(out, "({})", self.unsigned());
                    }
                    let _ = write!(out, "({})", self.expr(inner));
                }
                Node::Indirect(name, args) => {
                    if register(name) {
                        self.registers.insert(name.clone());
                    }
                    let args = args
                        .iter()
                        .map(|x| self.argument(x))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let _ = write!(out, "(({} (*)())({name}))({args})", self.unsigned());
                }
                Node::Call(name, args) => {
                    let mut args = args.iter().map(|x| self.argument(x)).collect::<Vec<_>>();
                    if let Some(expr) =
                        wide::lower(&mut self.wide_ops, &self.self_name, name, &args)
                    {
                        out.push_str(&expr);
                        continue;
                    }
                    if self.fp_ops
                        && let Some(value) = floating::lower(&mut self.fp_types, name, &args)
                    {
                        out.push_str(&value);
                        continue;
                    }
                    self.calls.insert(name.clone());
                    if let Some((_, params)) = self.fixed.get(name) {
                        if params.len() != args.len()
                            || args.iter().any(|a| a.contains("uda_unknown_args("))
                        {
                            self.incompatible.insert(name.clone());
                        } else {
                            for (ty, value) in params.iter().zip(&mut args) {
                                if matches!(ty, Ty::Ptr(_)) {
                                    *value = format!("({})({value})", ty.c());
                                }
                            }
                        }
                    }
                    if name == &self.self_name {
                        if args.len() < self.param_types.len() {
                            self.calls.insert("uda_unknown_arg".into());
                            args.resize_with(self.param_types.len(), || "uda_unknown_arg()".into());
                        }
                        for (value, ty) in args.iter_mut().zip(&self.param_types) {
                            *value = format!("({})({value})", ty.c());
                        }
                    }
                    let _ = write!(out, "{name}({})", args.join(", "));
                }
                Node::Cast(t, x) => {
                    let _ = write!(out, "(({})({}))", t.c(), self.expr(x));
                }
                Node::Load(t, p) | Node::Store(t, p, _) => {
                    let indexed = matches!(n, Node::Load(Ty::Int(64, false), _))
                        && matches!(nodes.get(i+1),Some(Node::Text(s)) if s=="[");
                    if indexed {
                        out.push_str("((unsigned long long *)");
                    }
                    if let Some(slot) = self.slots.lookup(p, t, self.word) {
                        if !indexed && self.slots.strings.contains(&slot) {
                            if let Node::Store(_, _, v) = n {
                                let _ = write!(out, "{slot} = (char *)({})", self.expr(v));
                            } else {
                                let _ = write!(out, "(({}){slot})", self.unsigned());
                            }
                            continue;
                        }
                        out.push_str(&slot)
                    } else {
                        let _ = write!(
                            out,
                            "(*({} *)({})({}))",
                            t.c(),
                            self.unsigned(),
                            self.expr(p)
                        );
                    }
                    if indexed {
                        out.push(')');
                    }
                    if let Node::Store(_, _, v) = n {
                        let _ = write!(out, " = {}", self.expr(v));
                    }
                }
            }
        }
        out
    }
    fn line(&mut self, line: &str) -> Option<String> {
        let mut s = line.trim_start();
        let indent = &line[..line.len() - s.len()];
        if let Some((lo, hi)) = indirect::pair(s) {
            for n in [lo, hi] {
                if register(n) {
                    self.registers.insert(n.into());
                }
            }
            let wide = Ty::Int(self.word * 2, false).c();
            let word = self.unsigned();
            return Some(format!(
                "{indent}return (({wide})({word}){hi} << {}) | ({word}){lo};",
                self.word
            ));
        }
        if s.starts_with("indirect_jump(") && s.contains(") with (") {
            let lowered = indirect::jump(s)?;
            let mut input = lowered.as_str();
            return Some(format!("{indent}{}", self.expr(&parse(&mut input, 0)?)));
        }
        if self.frame_union && s == "};" && indent.len() == 4 {
            return Some(format!("{indent}}} uda_storage;"));
        }
        // Parallel copies must read both old operands before changing either.
        if let Some((lhs, rhs)) = s.strip_prefix('(').and_then(|l| l.split_once(") = ")) {
            let names = lhs.split(", ").collect::<Vec<_>>();
            if names.len() < 2 || !names.iter().all(|n| id(n)) {
                return None;
            }
            self.registers
                .extend(names.iter().filter(|n| register(n)).map(|n| n.to_string()));
            let word = self.unsigned();
            if let Some(mut pair) = rhs.strip_prefix('(').and_then(|v| v.strip_suffix(");")) {
                let mut out = format!("{indent}{{ ");
                for (i, name) in names.iter().enumerate() {
                    if i > 0 {
                        pair = pair.strip_prefix(',')?.trim_start();
                    }
                    let nodes = parse(&mut pair, 1)?;
                    if nodes.is_empty() {
                        return None;
                    }
                    let value = self.expr(&nodes);
                    write!(out, "__typeof__({name}) uda_tmp{i} = {value}; ").ok()?;
                }
                if !pair.is_empty() {
                    return None;
                }
                for (i, name) in names.iter().enumerate() {
                    write!(out, "{name} = uda_tmp{i}; ").ok()?;
                }
                out.push('}');
                return Some(out);
            }
            let [a, b] = names.as_slice() else {
                return None;
            };
            let name = rhs.split_once('(')?.0;
            if !id(name) {
                return None;
            }
            self.pairs.insert(name.to_owned());

            let mut input = rhs;
            let value = self.expr(&parse(&mut input, 0)?);
            let wide = Ty::Int(self.word * 2, false).c();
            return Some(format!(
                "{indent}{{ {wide} uda_pair = {value}\n{indent}  {a} = ({word})uda_pair; {b} = ({word})(uda_pair >> {}); }}",
                self.word
            ));
        }
        let mut decl = String::new();
        if let Some((first, tail)) = s.split_once(' ')
            && let Some(t) = Ty::parse(first, self.word)
        {
            // Pointer arithmetic in the register listing uses byte offsets.
            decl = if matches!(t, Ty::Ptr(_)) {
                self.unsigned()
            } else {
                t.c()
            };
            if let Some((name, mut rest)) = indirect::callback(tail) {
                let value = self.expr(&parse(&mut rest, 0)?);
                return Some(format!("{indent}{} {name}{value}", self.unsigned()));
            }
            decl.push(' ');
            s = tail;
        }
        let expr = self.expr(&parse(&mut s, 0)?);
        Some(format!("{indent}{decl}{expr}"))
    }
}

// A demangled C++ target may contain nested template commas. Identify
// the call by its instruction address before parsing the argument list.
// Keep the readable leaf and disambiguate overloads by target, not spelling.
fn cpp_call<'a>(line: &'a str, graph: &Graph) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    if !line.contains("::") {
        return Cow::Borrowed(line);
    }
    let resolve = || {
        let pc = line.rsplit_once("/* 0x")?.1.strip_suffix(" */")?;
        let address = u64::from_str_radix(pc, 16).ok()?;
        let target = graph.calls.iter().find(|s| s.address == address)?.target?;
        let open = line.find('(')?;
        let start = line[..open]
            .rfind(" = ")
            .map(|p| p + 3)
            .unwrap_or_else(|| line.len() - line.trim_start().len());
        let name = &line[start..open];
        if !name.contains("::") || name.contains(['"', ';', '/', '(', ')']) {
            return None;
        }
        let mut depth = 0usize;
        let mut leaf = 0;
        for (i, c) in name.char_indices() {
            match c {
                '<' => depth += 1,
                '>' => depth = depth.checked_sub(1)?,
                ':' if depth == 0 => leaf = i + 1,
                ' ' if depth == 0 => return None,
                _ => {}
            }
        }
        let n = name[leaf..].split('<').next()?;
        if depth != 0 || !id(n) {
            return None;
        }
        Some(format!(
            "{}cpp_{n}_{target:x}{}",
            &line[..start],
            &line[open..]
        ))
    };
    resolve().map(Cow::Owned).unwrap_or(Cow::Borrowed(line))
}

impl Decompilation {
    /// Render a GNU C11 translation unit for the scalar subset.
    /// Calls to unknown routines and machine state are explicitly external.
    pub fn c_source(&self) -> std::result::Result<String, &'static str> {
        self.c_function()
            .ok_or("C export does not support this listing yet")
    }
    fn c_function(&self) -> Option<String> {
        let listing = self.typed_listing();
        let listing = if listing.contains("record_")
            && let Some(ssa) = &self.ssa
            && ssa.records.values().any(|r| r.stride.is_some())
        {
            records::lower(
                &listing,
                ssa.records.values().chain(ssa.result_record.iter()),
            )?
        } else {
            listing
        };
        let mut lines = listing.lines();
        let header = lines.next()?.strip_suffix(") {")?;
        let pair_header = header
            .strip_prefix('(')
            .and_then(|h| h.split_once(") "))
            .filter(|(types, _)| matches!(*types, "bits64, bits64" | "bits64, bits32"));
        let (prefix, args) = if let Some((_, rest)) = pair_header {
            rest.split_once('(')?
        } else {
            header.split_once('(')?
        };
        let (result, name) = prefix.rsplit_once(' ').unwrap_or(("", prefix));
        if !id(name) {
            return None;
        }
        let word = if matches!(self.abi, Abi::Aapcs32 | Abi::I386) {
            32
        } else {
            64
        };
        let mut w = Writer {
            fp_ops: crate::fp::active(&self.graph),
            fp_types: BTreeSet::new(),
            wide_ops: BTreeMap::new(),
            self_name: name.to_owned(),
            incompatible: BTreeSet::new(),
            fixed: self
                .call_inputs
                .iter()
                .filter_map(|site| {
                    let sig = site.prototype.as_ref()?;
                    if sig.variadic
                        || site.partial
                        || !matches!(sig.library.as_str(), "libc.so.6" | "libstdc++.so.6")
                        || !matches!(
                            sig.result,
                            ssa::Type::Void
                                | ssa::Type::Bool
                                | ssa::Type::Signed(32)
                                | ssa::Type::Unsigned(64)
                        )
                    {
                        return None;
                    }
                    let params = sig
                        .parameters
                        .iter()
                        .map(|p| Ty::parse(&p.to_string(), word))
                        .collect::<Option<Vec<_>>>()?;
                    Some((
                        sig.display_name().to_owned(),
                        (Ty::parse(&sig.result.to_string(), word)?, params),
                    ))
                })
                .collect(),
            param_types: vec![],
            slots: slots::Slots::infer(self, &listing),
            word,
            registers: BTreeSet::new(),
            calls: BTreeSet::new(),
            pairs: BTreeSet::new(),
            index_types: BTreeMap::new(),
            frame_union: false,
            locals: BTreeSet::new(),
        };
        for l in listing.lines().skip(1) {
            let Some((t, name)) = l.trim().split_once(' ') else {
                continue;
            };
            let Some(ty) = Ty::parse(t, word) else {
                continue;
            };
            let Some(n) = name.split([' ', ';']).next().filter(|n| id(n)) else {
                continue;
            };
            w.locals.insert(n.to_owned());
            w.index_type(n, &ty);
        }
        let mut params = vec![];
        let mut bindings = BTreeMap::new();
        let mut defined = BTreeSet::new();
        for p in args.split(", ").filter(|p| !p.is_empty()) {
            if p == "..." {
                if !params.is_empty() {
                    params.push("...".into())
                }
                continue;
            }
            let p = p.split(" /*").next()?;
            // An unprototyped callback has a pointer-sized representation.
            // Preserve its declarator and let Node::Indirect emit the call.
            if let Some(n) = p
                .strip_prefix("unknown (*")
                .and_then(|s| s.strip_suffix(")(...)"))
            {
                if !id(n) {
                    return None;
                }
                params.push(format!("{} (*{n})()", w.unsigned()));
                w.locals.insert(n.to_owned());
                w.param_types.push(Ty::Int(word, false));
                defined.insert(n.to_owned());
                continue;
            }
            let (t, n) = p.split_once(' ').unwrap_or(("", p));
            if !id(n) {
                return None;
            }
            let ty = Ty::parse(t, word)?;
            w.index_type(n, &ty);
            w.locals.insert(n.into());
            w.param_types.push(ty.clone());
            if ty != Ty::Int(word, false) && !matches!(ty, Ty::Float(_) | Ty::Int(128, false)) {
                params.push(format!("{} in_{n}", ty.c()));
                bindings.insert(n.to_owned(), format!("({})in_{n}", w.unsigned()));
            } else {
                params.push(format!("{} {n}", ty.c()));
                defined.insert(n.to_owned());
            }
        }
        if params.is_empty() && w.slots.args > 0 {
            for (index, t) in parameter::stack_pointers(&self.graph, w.slots.args)
                .iter()
                .enumerate()
            {
                let n = index + 1;
                let ty = Ty::parse(t, word)?;
                if matches!(ty, Ty::Ptr(_)) && w.slots.vars.contains_key(&(4 * n as i64 + 4)) {
                    params.push(format!("{} in_arg{n}", ty.c()));
                    bindings.insert(format!("arg{n}"), format!("(unsigned int)in_arg{n}"));
                } else {
                    params.push(format!("unsigned int arg{n}"));
                }
                w.param_types.push(ty);
            }
        }
        if params.is_empty() && args != "..." {
            params.push("void".into())
        }
        let mut body = String::new();
        let mut paired = pair_header.is_some();
        while let Some(first) = lines.next() {
            let mut joined;
            let line =
                if first.trim_start().starts_with("indirect_jump(") && first.ends_with(" with (") {
                    joined = first.to_owned();
                    while !joined.contains(");") {
                        joined.push(' ');
                        joined.push_str(lines.next()?.trim_start());
                    }
                    joined.as_str()
                } else {
                    first
                };
            paired |= indirect::pair(line.trim()).is_some();
            if let Some((_, tail)) = line
                .trim_start()
                .split_once(' ')
                .filter(|(t, _)| Ty::parse(t, word).is_some())
                && let Some(var) = tail.split([' ', ';']).next().filter(|v| id(v))
            {
                defined.insert(var.into());
            }
            if line == "    };"
                && body.contains("    union {\n        unsigned char frame[")
                && body.ends_with("} locals;\n")
            {
                w.frame_union = true;
            }
            let line = cpp_call(line, &self.graph);
            if let Some((types,_))=pair_header
                && indirect::pair(line.trim()).is_none() && line.contains("return (")
                && let Some(packed)=w.pair_result(&line,if types.ends_with("bits32"){32}else{64}) {
                writeln!(body,"{packed}").ok()?;
                continue;
            }
            let mut emitted = w.line(&line)?;
            if matches!(pair_header, Some(("bits64, bits32", _)))
                && let Some((_, hi)) = indirect::pair(line.trim())
            {
                emitted = emitted.replacen(
                    &format!("(unsigned long long){hi} << 64"),
                    &format!("(unsigned int){hi} << 64"),
                    1,
                );
            }
            writeln!(body, "{emitted}").ok()?
        }
        if self
            .call_inputs
            .iter()
            .any(|s| s.target == Some(self.graph.function.address) && s.partial)
            && !params.is_empty()
            && !matches!(params.last()?.as_str(), "..." | "void")
        {
            params.push("...".into())
        }
        let sysv_spill = self.abi == Abi::SysV && varargs::summarize(&mut body, &mut w);
        let mut statements = body.lines().map(str::to_owned).collect();
        if word == 32 {
            decisions::redundant_zero(&mut statements);
        }
        let body = control::simplify(statements);
        let mut lines = body.lines().map(String::from).collect();
        exits::simplify(&mut lines);
        liveness::simplify(
            &mut lines,
            &mut w.registers,
            &w.slots,
            word,
            self.abi == Abi::SysV && !sysv_spill,
        );
        let body = lines.join("\n") + "\n";
        let ty = if paired {
            Ty::Int(word * 2, false)
        } else if result.is_empty()
            && !body
                .lines()
                .any(|l| l.trim_start().starts_with("return ") || l.contains(") return "))
        {
            Ty::Void
        } else {
            Ty::parse(result, word)?
        };
        let mut normalized = String::new();
        for line in body.lines() {
            let indent = &line[..line.len() - line.trim_start().len()];
            // A recursive call to this same void function cannot define
            // an integer result. Keep the call and its argument conversions.
            if ty == Ty::Void && let Some((dst, call))=line.trim_start().split_once(" = ")
                && dst==self.abi.result() && call.starts_with(&format!("{name}("))
                && call.contains("); /* 0x") && call.ends_with(" */") {
                writeln!(normalized,"{indent}{call}").ok()?;
            } else if ty != Ty::Void && line.trim() == "return;" {
                w.calls.insert("uda_unknown_result".into());
                writeln!(
                    normalized,
                    "{indent}return ({})uda_unknown_result();",
                    ty.c()
                )
                .ok()?;
            } else if matches!(ty, Ty::Ptr(_))
                && let Some((before, after)) = line.split_once("return ")
                && (before.trim().is_empty()
                    || before.trim_start().starts_with("if (") && before.ends_with(") "))
                && !before.contains('"')
            {
                writeln!(normalized, "{before}return ({}){after}", ty.c()).ok()?;
            } else {
                writeln!(normalized, "{line}").ok()?;
            }
        }
        let body = normalized;
        let mut out = format!("{} {name}({}) {{\n", ty.c(), params.join(", "));
        for callee in &w.calls {
            if callee == name {
                continue;
            }
            if self.call_inputs.iter().filter_map(|site|site.prototype.as_ref())
                .any(|sig|sig.display_name()==callee && sig.result==ssa::Type::Never)
                && body.lines().filter(|l|l.contains(&format!("{callee}("))).all(|l|l.trim_start().starts_with(&format!("{callee}(")) && l.contains("/* noreturn ")) {
                writeln!(out, "    extern _Noreturn void {callee}();").ok()?;
                continue;
            }
            let declared_void = self
                .call_inputs
                .iter()
                .filter_map(|site| site.prototype.as_ref())
                .any(|sig| sig.result == ssa::Type::Void && sig.display_name() == callee)
                && body
                    .lines()
                    .filter(|l| l.contains(&format!("{callee}(")))
                    .all(|l| l.trim_start().starts_with(&format!("{callee}(")));
            if let Some((result, args)) = w.fixed.get(callee)
                && !w.incompatible.contains(callee)
                && !w.pairs.contains(callee)
                && (*result != Ty::Void || declared_void)
            {
                let params = if args.is_empty() {
                    "void".to_string()
                } else {
                    args.iter().map(Ty::c).collect::<Vec<_>>().join(", ")
                };
                writeln!(out, "    extern {} {callee}({params});", result.c()).ok()?;
                continue;
            }
            let ty = if declared_void {
                "void".into()
            } else if callee == "uda_indirect_jump" {
                "_Noreturn void".to_owned()
            } else if w.pairs.contains(callee) {
                Ty::Int(word * 2, false).c()
            } else if callee == "uda_sysv_save_xmm_if_al"
                || callee == "uda_verify_stack_guard"
                || callee == "uda_opaque"
            {
                "void".into()
            } else {
                w.unsigned()
            };
            writeln!(out, "    extern {ty} {callee}();").ok()?;
        }
        let tokens: BTreeSet<_> = body
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .collect();
        for (&off, &bits) in &w.slots.vars {
            if off < 0 && tokens.contains(slots::Slots::name(off).as_str()) {
                writeln!(
                    out,
                    "    {} {};",
                    if w.slots.strings.contains(&slots::Slots::name(off)) {
                        "char *".into()
                    } else {
                        Ty::Int(bits, false).c()
                    },
                    slots::Slots::name(off)
                )
                .ok()?;
            }
        }
        for (n, init) in &bindings {
            writeln!(out, "    {} {n} = {init};", w.unsigned()).ok()?;
        }
        for n in &w.registers {
            if n.starts_with("entry_") || n.starts_with("unknown_entry_") {
                writeln!(out, "    extern {} {n};", w.unsigned()).ok()?;
                continue;
            }
            if defined.contains(n) || bindings.contains_key(n) {
                continue;
            }
            let vector = n.starts_with("xmm")
                || (self.abi == Abi::Arm64
                    && n.strip_prefix('v').is_some_and(|s| s.parse::<u8>().is_ok()));
            let ty = if vector {
                Ty::Int(128, false).c()
            } else {
                w.unsigned()
            };
            if matches!(
                n.as_str(),
                "sp" | "esp" | "rsp" | "fs_base" | "gs_base" | "lr" | "_"
            ) || sysv_spill && (n == "rax" || n.starts_with("xmm"))
                || self.abi.preserved(n)
                || (vector
                    && (w.fp_ops || self.abi == Abi::Arm64)
                    && floating::needs_entry(&body, n))
            {
                writeln!(
                    out,
                    "    extern {ty} uda_entry_{n};\n    {ty} {n} = uda_entry_{n};"
                )
                .ok()?;
            } else {
                writeln!(out, "    {ty} {n};").ok()?
            }
        }
        out.push_str(&body);
        let structured = predicates::recover(&finish::finish(&regions::recover(&out)));
        out = layout::format(&branches::recover(&structured));
        if !w.fp_types.is_empty() {
            let at = out.find(" {\n")? + 3;
            out.insert_str(at, &floating::declarations(&w.fp_types));
        }
        if !w.wide_ops.is_empty() {
            let at = out.find(" {\n")? + 3;
            for (decl, body) in w.wide_ops.values() {
                out.insert_str(at, decl);
                out.push_str(body);
            }
        }
        for warning in &self.graph.warnings {
            writeln!(out, "// warning: {}", warning.escape_default()).ok()?
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn writer() -> Writer {
        Writer {
            fp_ops: false,
            fp_types: BTreeSet::new(),
            wide_ops: BTreeMap::new(),
            self_name: String::new(),
            fixed: BTreeMap::new(),
            incompatible: BTreeSet::new(),
            param_types: vec![],
            word: 64,
            registers: BTreeSet::new(),
            calls: BTreeSet::new(),
            pairs: BTreeSet::new(),
            index_types: BTreeMap::new(),
            frame_union: false,
            locals: BTreeSet::new(),
            slots: Default::default(),
        }
    }
    #[test]
    fn pruned_call_inputs_remain_explicit() {
        let mut w = writer();
        assert!(
            w.line("    test(value9);")
                .unwrap()
                .contains("uda_unknown_arg()")
        );
        w.locals.insert("value9".into());
        assert_eq!(w.line("    test(value9);").unwrap(), "    test(value9);");
        w.line("    pair_base = x2;").unwrap();
        assert!(w.registers.contains("pair_base"));
    }
    #[test]
    fn nested_widths_and_literals() {
        let mut w = writer();
        let s = w.line("    store16(rsi, u16(load32(rdi)));").unwrap();
        assert!(
            s.contains("unsigned short *") && s.contains("unsigned int *") && !s.contains("load")
        );
        let src = r#"    report("load32(foo), ...", u8(rax));"#;
        let s = w.line(src).unwrap();
        assert!(s.contains(r#""load32(foo), ...""#) && s.contains("unsigned char"));
        assert!(!w.calls.contains("load32"));
        assert!(w.line("    foo((x);").is_none());
        let offset = w.line("    n = end - frame;").unwrap();
        assert!(offset.contains("((unsigned long long)frame)"), "{offset}");
    }
    #[test]
    fn tuple_and_unknowns() {
        let s = writer().line("    (a, b) = (b, a);").unwrap();
        assert!(s.contains("uda_tmp1 = a; a = uda_tmp0; b = uda_tmp1;"));
        assert!(
            writer()
                .line("    (a, b, c) = (0, f(a, b), u32(c));")
                .unwrap()
                .contains("uda_tmp1 = f(a, b);")
        );
        assert!(writer().line("    (a, b) = (0);").is_none());
        let s = writer().line("    rax = foo(rdi, ...);").unwrap();
        assert!(s.contains("uda_unknown_args()"));
    }

    #[test]
    fn vector_save_requires_every_lane_and_a_valid_area() {
        let mut text = String::from(
            "    rbp = rsp;\n    rsp -= 192;\n    if (((unsigned char)(rax)) != 0) {\n",
        );
        for n in 0..8 {
            writeln!(
                text,
                "        (*(unsigned __int128 *)(unsigned long long)((rbp + -{}))) = xmm{n};",
                128 - 16 * n
            )
            .unwrap();
        }
        text.push_str("    }\n    return rax;\n}\n");
        for mut bad in [
            text.replace("xmm6", "xmm7"),
            text.replace("192", "96"),
            text.replace("-112", "-104"),
        ] {
            assert!(!varargs::summarize(&mut bad, &mut writer()));
        }
        assert!(varargs::summarize(&mut text, &mut writer()));
        assert!(text.contains("uda_sysv_save_xmm_if_al(rbp - 128"));
        assert!(text.contains("return rax;"));
    }
}
