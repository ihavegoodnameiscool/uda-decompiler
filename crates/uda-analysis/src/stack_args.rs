//! Conservative outgoing arguments for Apple ARM64 formatted calls.
//! A format is evidence, not a prototype. Keep the partial-call marker and
//! the original instruction addresses in the report.
use super::*;

#[derive(Debug, Serialize)]
pub struct StackArgument {
    pub predecessor: Option<u64>,
    pub store: u64,
    pub offset: u64,
    pub register: String,
    pub inferred_type: &'static str,
}

// Parse a complete, non-positional list of integer and pointer arguments.
// Each dynamic width or precision consumes a promoted int before its value.
// Reject the whole list on ambiguous lengths, wide strings, %n or floats.
fn conversions(text: &str) -> Option<Vec<&'static str>> {
    fn field(input: &mut std::iter::Peekable<std::str::Bytes<'_>>, types: &mut Vec<&'static str>) {
        if input.next_if_eq(&b'*').is_some() {
            types.push("i32");
        } else {
            while input.next_if(u8::is_ascii_digit).is_some() {}
        }
    }
    let mut input = text.bytes().peekable();
    let mut types = vec![];
    while let Some(c) = input.next() {
        if c != b'%' {
            continue;
        }
        if input.next_if_eq(&b'%').is_some() {
            continue;
        }
        while input.next_if(|c| b"-+ #0".contains(c)).is_some() {}
        field(&mut input, &mut types);
        if input.next_if_eq(&b'.').is_some() {
            field(&mut input, &mut types);
        }
        let length = input.next_if(|b| b"lhzjt".contains(b));
        if let Some(c @ (b'l' | b'h')) = length {
            input.next_if_eq(&c);
        }
        let wide = matches!(length, Some(b'l' | b'z' | b'j' | b't'));
        let ty = match (input.next()?, wide) {
            (b'd' | b'i', false) => "i32",
            (b'c', false) if length.is_none() => "i32",
            (b'd' | b'i', true) => "i64",
            (b'u' | b'x' | b'X' | b'o', false) => "u32",
            (b'u' | b'x' | b'X' | b'o', true) => "u64",
            (b's', false) if length.is_none() => "cstr",
            (b'p', false) if length.is_none() => "ptr",
            _ => return None,
        };
        types.push(ty);
        if types.len() > 8 {
            return None;
        }
    }
    (!types.is_empty()).then_some(types)
}

fn path_args(site: &CallInputs, pred: Option<u64>, before: &[Inst]) -> Option<Vec<StackArgument>> {
    let args = site.arguments.as_ref()?;
    let types = if site.fixed_stack_slots != 0 {
        vec!["bits64"; site.fixed_stack_slots]
    } else if site
        .prototype
        .as_ref()
        .is_some_and(|p| p.symbol == "_open" && p.variadic)
    {
        // Only accept a fresh flags setup and a single full outgoing
        // word. listing_hidden checks allocation, aliases and reloads.
        let [Source::Write(pc)] = args.get(1)?.sources.as_slice() else {
            return None;
        };
        if pred.is_some() || !before.iter().rev().take(8).any(|i| i.address == *pc) {
            return None;
        }
        vec!["i32"]
    } else {
        if let Some(p) = &site.prototype
            && !matches!(
                p.symbol.as_str(),
                "_printf" | "_fprintf" | "_sprintf" | "_snprintf"
            )
        {
            return None;
        }
        let format = site.literal_for(args.last()?, pred)?;
        if format.wide {
            return None;
        }
        conversions(&format.text)?
    };
    let mut slots = BTreeMap::new();
    // Independent setup may be interleaved with stores. The register
    // printer reads the source at the call, so never cross its next write.
    let mut written = BTreeSet::new();
    let mut inline_suffix = true;
    for i in before.iter().rev().take(16) {
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        if let [Effect::Set(r, _, v)] = i.effects.as_slice()
            && r != "sp"
            && r != "x29"
            && render::pure(v)
        {
            // An uninterrupted suffix of known argument writes is elided
            // in the register listing. Earlier stored values stay visible.
            inline_suffix &= slots.is_empty()
                && args.iter().any(|a| {
                    a.register == r
                        && match pred {
                            Some(p) => site.branch_literals[&p].contains_key(r.as_str()),
                            None => a.value.is_some(),
                        }
                });
            if !inline_suffix {
                written.insert(r);
            }
            continue;
        }
        for effect in &i.effects {
            let Effect::Store(64, addr, Expr::Reg(reg, 64)) = effect else {
                return None;
            };
            let offset = u64::try_from(frame::offset(addr, "sp")?).ok()?;
            if !offset.is_multiple_of(8) || !reg.starts_with('x') || written.contains(reg) {
                return None;
            }
            let inferred_type = *types.get((offset / 8) as usize)?;
            let arg = StackArgument {
                predecessor: pred,
                store: i.address,
                offset,
                register: reg.clone(),
                inferred_type,
            };
            if slots.insert(offset, arg).is_some() {
                return None;
            }
        }
        if slots.len() == types.len() {
            return Some(slots.into_values().collect());
        }
    }
    None
}

pub(super) fn recover(g: &Graph, calls: &mut [CallInputs], apple: bool) {
    for b in &g.blocks {
        for (pos, i) in b.instructions.iter().enumerate() {
            if !matches!(i.flow, Flow::Call(Some(_))) || i.indirect.is_some() {
                continue;
            }
            let Ok(n) = calls.binary_search_by_key(&i.address, |c| c.address) else {
                continue;
            };
            let site = &mut calls[n];
            let Some(args) = &site.arguments else {
                continue;
            };
            if ((!site.partial || !apple) && site.fixed_stack_slots == 0)
                || !args.iter().map(|a| a.register).eq(Abi::Arm64
                    .args()
                    .iter()
                    .copied()
                    .take(args.len()))
            {
                continue;
            }
            if site.branch_literals.is_empty() {
                site.stack_arguments =
                    path_args(site, None, &b.instructions[..pos]).unwrap_or_default();
            } else {
                // resolve_arguments has already checked the join's setup.
                let paths = site
                    .branch_literals
                    .keys()
                    .map(|&pred| {
                        let idx = g.blocks.binary_search_by_key(&pred, |p| p.address).ok()?;
                        let code = &g.blocks[idx].instructions;
                        let len =
                            code.len() - usize::from(matches!(code.last()?.flow, Flow::Jump(_)));
                        path_args(site, Some(pred), &code[..len])
                    })
                    .collect::<Option<Vec<_>>>();
                if let Some(paths) = paths {
                    site.stack_arguments = paths.into_iter().flatten().collect();
                }
            }
        }
    }
}
impl CallInputs {
    pub(crate) fn stack_values(&self, path: Option<u64>) -> impl Iterator<Item = String> {
        self.stack_arguments
            .iter()
            .filter(move |a| a.predecessor == path)
            .map(|a| format!("{}({})", a.inferred_type, a.register))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formats_fail_closed() {
        assert_eq!(
            conversions("%% %s %.3d %#08llx %zu %p").unwrap(),
            ["cstr", "i32", "u64", "u64", "ptr"]
        );
        assert_eq!(
            conversions("%*.*s %hhd %hd %jd %tu").unwrap(),
            ["i32", "i32", "cstr", "i32", "i32", "i64", "u64"]
        );
        for invalid in [
            "%%",
            "%",
            "%s %n",
            "%f",
            "%*2$d",
            "%2$d",
            "%ls",
            "%hp",
            "%*.*s%*.*s%*.*s",
            "%lld %.*",
        ] {
            assert!(conversions(invalid).is_none());
        }
    }
}
