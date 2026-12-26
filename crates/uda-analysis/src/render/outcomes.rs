//! Recover observable exits after structuring, while the original register
//! definitions and call-site addresses are still available.
use super::*;

fn word(line: &str, name: &str) -> bool {
    line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|s| s == name)
}

// A preserved input can be a legitimate identity result on ARM. Here the
// integer result register is not an input, the body writes memory and no
// instruction supplies a result in another register class.
fn argument_address(expr: &Expr, abi: Abi) -> bool {
    match expr {
        Expr::Reg(reg, 64) => abi.args().contains(&reg.as_str()),
        Expr::Binary("+" | "-", x, y) if matches!(**y, Expr::Imm(_)) => argument_address(x, abi),
        _ => false,
    }
}
fn store_only(g: &Graph, abi: Abi) -> bool {
    if !matches!(abi, Abi::SysV | Abi::Win64) || !g.calls.is_empty() || !g.warnings.is_empty() {
        return false;
    }
    let (mut writes, mut returns) = (false, false);
    for b in &g.blocks {
        for ins in &b.instructions {
            match ins.flow {
                Flow::Return => returns = true,
                Flow::Next | Flow::Jump(_) | Flow::If(..) => {}
                _ => return false,
            }
            if ins.vector_op {
                return false;
            }
            for effect in &ins.effects {
                match effect {
                    Effect::Store(_, addr, _) => {
                        writes |= argument_address(addr, abi);
                    }
                    Effect::Set(reg, bits, _)
                        if reg != "rax" && *bits <= 64 && !reg.contains("mm") => {}
                    Effect::Compare(..) | Effect::ZeroTest(..) | Effect::UnknownFlags => {}
                    _ => return false,
                }
            }
        }
    }
    writes && returns
}

fn terminal(line: &str, sites: &BTreeSet<u64>) -> bool {
    let Some((call, tag)) = line.trim().rsplit_once("; /* noreturn ") else {
        return false;
    };
    let tag = tag.strip_prefix("tail ").unwrap_or(tag);
    let Some(pc) = tag
        .strip_prefix("0x")
        .and_then(|s| s.strip_suffix(" */"))
        .and_then(|s| u64::from_str_radix(s, 16).ok())
    else {
        return false;
    };
    sites.contains(&pc) && !call.starts_with("if (") && call.ends_with(')')
}

fn guards(v: &mut Vec<String>, sites: &BTreeSet<u64>) {
    if sites.is_empty()
        || v.len() < 4
        || v.iter()
            .any(|l| l.ends_with(':') || l.contains("goto ") || l.contains("switch ("))
    {
        return;
    }
    // A terminal assertion followed by a returning else. Restrict scope
    // promotion to the end of the function, so locals cannot leak.
    let last = v.len() - 2;
    if v[last] == "    }" {
        if let Some(m) = (1..last).rev().find(|&i| v[i].starts_with("    } else {"))
            && terminal(&v[m - 1], sites)
            && v[m - 1].starts_with("        ")
            && !v[m - 1].starts_with("         ")
            && v[m + 1..last].iter().all(|s| s.starts_with("        "))
            && v[m + 1..last].iter().all(|s| {
                !s.trim_start().starts_with("const ") && !s.trim_start().starts_with("let ")
            })
            && v[last - 1].starts_with("        return ")
        {
            v[m] = "    }".into();
            for l in &mut v[m + 1..last] {
                l.drain(..4);
            }
            v.remove(last);
        }
    } else if terminal(&v[last], sites)
        && v[last].starts_with("    ")
        && !v[last].starts_with("     ")
        && let Some((test, ret)) = v[last - 1]
            .strip_prefix("    if (")
            .and_then(|s| s.split_once(") return "))
        && !test.contains(['"', ';'])
        && ret.ends_with(';')
        && !ret.contains('"')
    {
        let out = [
            format!("    if (!({test})) {{"),
            format!("    {}", v[last]),
            "    }".into(),
            format!("    return {ret}"),
        ];
        v.splice(last - 1..=last, out);
    }
}

pub(super) fn recover(text: String, g: &Graph, abi: Abi) -> String {
    if !text.contains("/* noreturn ") && !text.contains("return rax;") {
        return text;
    }
    let mut v: Vec<_> = text.lines().map(str::to_owned).collect();
    if v.len() < 3 || v.last().is_none_or(|s| s != "}") {
        return text;
    }
    if v[v.len() - 2] == "    return rax;"
        && v[0].split_once('(').is_some_and(|(p, _)| !p.contains(' '))
        && !v[..v.len() - 2]
            .iter()
            .any(|s| word(s, "rax") || word(s, "return"))
        && store_only(g, abi)
    {
        v[0].insert_str(0, "void ");
        v.remove(v.len() - 2);
    }
    if text.contains("/* noreturn ") {
        let sites = g
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter(|i| i.no_return)
            .map(|i| i.address)
            .collect();
        guards(&mut v, &sites);
    }
    v.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proof_requires_terminal_instruction_and_matching_pc() {
        let s = "sample(x) {\n    if (x == 0) {\n        halt(); /* noreturn 0x10 */\n    } else {\n        return x;\n    }\n}";
        let mut v: Vec<_> = s.lines().map(str::to_owned).collect();
        guards(&mut v, &BTreeSet::from([0x20]));
        assert_eq!(v.join("\n"), s);
        guards(&mut v, &BTreeSet::from([0x10]));
        assert_eq!(
            v.join("\n"),
            "sample(x) {\n    if (x == 0) {\n        halt(); /* noreturn 0x10 */\n    }\n    return x;\n}"
        );
    }
    #[test]
    fn untouched_result_is_void_only_with_store_evidence() {
        let mut a = Inst::new(1, 1, "store".into()).unwrap();
        a.effects
            .push(Effect::Store(32, Expr::Reg("rdi".into(), 64), Expr::Imm(1)));
        let mut b = Inst::new(2, 1, "ret".into()).unwrap();
        b.flow = Flow::Return;
        let mut g = Graph {
            function: Function {
                address: 1,
                name: "sample".into(),
                symbol: None,
                size: 2,
                source: "test",
            },
            calls: vec![],
            warnings: vec![],
            blocks: vec![Block {
                address: 1,
                successors: vec![],
                instructions: vec![a, b],
            }],
        };
        let s = "sample(rdi) {\n    store32(rdi, 1);\n    return rax;\n}\n";
        assert_eq!(
            recover(s.into(), &g, Abi::SysV),
            "void sample(rdi) {\n    store32(rdi, 1);\n}\n"
        );
        assert_eq!(recover(s.into(), &g, Abi::Arm64), s);
        for effect in [
            Effect::Set("rax".into(), 32, Expr::Imm(0)),
            Effect::Opaque,
            Effect::Set("xmm0".into(), 64, Expr::Imm(0)),
        ] {
            g.blocks[0].instructions[0].effects.push(effect);
            assert_eq!(recover(s.into(), &g, Abi::SysV), s);
            g.blocks[0].instructions[0].effects.pop();
        }
    }
}
