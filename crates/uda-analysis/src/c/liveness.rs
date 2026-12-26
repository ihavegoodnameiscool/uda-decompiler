//! Local forwarding on the structured C export. Discover the successor of
//! each arm and loop before asking if an overwritten register can be read.
//! Unrecognized control transfers disable forwarding for the entire body.
use super::{control::indent, id, register};
use std::collections::BTreeSet;

fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|x| !x.is_empty())
}
fn mentions(s: &str, n: &str) -> bool {
    words(s).any(|x| x == n)
}

fn frame(lines: &mut Vec<String>) {
    const SAVE: &str = "(*(unsigned long long *)(unsigned long long)((rsp - 8))) = rbp;";
    const POP: &str = "rbp = (*(unsigned long long *)(unsigned long long)(rsp));";
    if lines.len() < 7
        || lines[0].trim() != SAVE
        || lines[1].trim() != "rsp -= 8;"
        || lines[2].trim() != "rbp = rsp;"
    {
        return;
    }
    let allocation = lines[3]
        .trim()
        .strip_prefix("rsp -= ")
        .and_then(|x| x.strip_suffix(';'))
        .and_then(|x| x.parse::<u32>().ok());
    let mut i = 3 + usize::from(allocation.is_some());
    let mut remove = vec![true; i];
    let mut returns = 0;
    while i < lines.len() {
        let t = lines[i].trim();
        if t == "rsp = rbp;" || t == POP {
            let p = i + usize::from(t != POP);
            if allocation.is_some() && p == i
                || p + 2 >= lines.len()
                || lines[p].trim() != POP
                || lines[p + 1].trim() != "rsp += 8;"
                || !lines[p + 2].trim().starts_with("return")
                || indent(&lines[i]) != indent(&lines[p + 2])
            {
                return;
            }
            remove.resize(p + 2, true);
            i = p + 2;
            returns += 1;
        }
        let l = &lines[i];
        if mentions(l, "rsp")
            || mentions(l, "rbp")
            || l.contains("uda_opaque")
            || l.contains("uda_entry_")
            || l.contains("goto ")
            || l.ends_with(':')
            || (mentions(l, "return") && !remove.last().copied().unwrap_or(false))
        {
            return;
        }
        remove.push(false);
        i += 1;
    }
    if returns > 0 {
        let mut mask = remove.into_iter();
        lines.retain(|_| !mask.next().unwrap());
    }
}

fn assignment(s: &str) -> Option<(&str, &str)> {
    let (lhs, rhs) = s.trim().strip_suffix(';')?.split_once(" = ")?;
    (id(lhs)
        && !rhs.contains([';', '"', '\'', '{', '}'])
        && !rhs.contains("/*")
        && !rhs.contains(" = "))
    .then_some((lhs, rhs))
}

// Return the complete graph or decline. The closing brace of the then
// arm jumps over the else arm. Backedges enter the original loop test.
pub(super) fn edges(lines: &[String]) -> Option<Vec<Vec<usize>>> {
    let mut paths: Vec<_> = (1..=lines.len()).map(|i| vec![i]).collect();
    let mut stack: Vec<(usize, Option<usize>)> = Vec::new();
    let mut exits = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim();
        if t.contains("goto ")
            || t.ends_with(':')
            || t.contains("switch (")
            || t.contains("for (")
            || t.contains("do {")
        {
            return None;
        }
        if t.contains("break;") || t.contains("continue;") {
            let &(head, _) = stack
                .iter()
                .rev()
                .find(|(a, _)| lines[*a].trim().starts_with("while ("))?;
            let jump = t.ends_with("continue;");
            let op = if jump { "continue;" } else { "break;" };
            if t == op {
                paths[i].clear()
            } else if !(t.starts_with("if (") && t.ends_with(op)) {
                return None;
            }
            exits.push((i, head, jump));
        } else if t.ends_with(") {") && (t.starts_with("if (") || t.starts_with("while (")) {
            stack.push((i, None));
        } else if t == "} else {" {
            let (a, b) = stack.last_mut()?;
            if b.is_some() || !lines[*a].trim().starts_with("if (") {
                return None;
            }
            *b = Some(i);
        } else if t == "}" {
            if i + 1 == lines.len() && stack.is_empty() {
                continue;
            }
            let (a, b) = stack.pop()?;
            if indent(&lines[a]) != indent(l) {
                return None;
            }
            paths[a].push(b.unwrap_or(i) + 1);
            if let Some(k) = b {
                paths[k] = vec![i + 1]
            }
            if lines[a].trim().starts_with("while (") {
                paths[i] = vec![a]
            }
        } else if t.contains(['{', '}']) {
            return None;
        } else if t.starts_with("return ") || t == "return;" {
            paths[i].clear()
        }
    }
    for (i, head, jump) in exits {
        let dest = if jump { head } else { *paths[head].get(1)? };
        paths[i].push(dest);
    }
    stack.is_empty().then_some(paths)
}

fn live(lines: &[String], paths: &[Vec<usize>], after: usize, n: &str) -> bool {
    let mut todo = paths[after].clone();
    let mut seen = BTreeSet::new();
    while let Some(i) = todo.pop() {
        if i >= lines.len() || !seen.insert(i) {
            continue;
        }
        if seen.len() > 256 {
            return true;
        }
        if let Some((lhs, rhs)) = assignment(&lines[i])
            && lhs == n
        {
            if mentions(rhs, n) {
                return true;
            }
            continue;
        }
        if mentions(&lines[i], n) {
            return true;
        }
        todo.extend(&paths[i]);
    }
    false
}

fn once(s: &str, n: &str) -> Option<usize> {
    let mut it = s.match_indices(n).filter(|(i, _)| {
        let delim = |c: char| !c.is_ascii_alphanumeric() && c != '_';
        s[..*i].chars().next_back().is_none_or(delim)
            && s[*i + n.len()..].chars().next().is_none_or(delim)
    });
    let (i, _) = it.next()?;
    it.next().is_none().then_some(i)
}

pub(super) fn simplify(
    lines: &mut Vec<String>,
    regs: &mut BTreeSet<String>,
    slots: &super::slots::Slots,
    word: u8,
    sysv: bool,
) {
    if sysv {
        frame(lines)
    }
    if lines.len() > 2400
        || lines.iter().any(|l| {
            l.contains("uda_opaque")
                || l.contains("uda_pair")
                || l.contains("uda_tmp")
                || l.contains("(&")
                || l.contains(" = &")
        })
    {
        return;
    }
    let mut candidates: BTreeSet<_> = regs
        .iter()
        .filter(|r| {
            register(r)
                && !r.starts_with("xmm")
                && !r.starts_with(['v', 's', 'd'])
                && !matches!(
                    r.as_str(),
                    "rsp" | "rbp" | "sp" | "esp" | "ebp" | "lr" | "fs_base" | "gs_base" | "_"
                )
        })
        .cloned()
        .collect();
    for (&off, &w) in &slots.vars {
        if off < 0 && w == word && !slots.strings.contains(&super::slots::Slots::name(off)) {
            candidates.insert(super::slots::Slots::name(off));
        }
    }
    for _ in 0..8 {
        let Some(paths) = edges(lines) else { break };
        let mut changed = false;
        for i in (0..lines.len().saturating_sub(1)).rev() {
            let Some((n, rhs)) = assignment(&lines[i]) else {
                continue;
            };
            if !candidates.contains(n)
                || rhs.contains("char *")
                || rhs.len() > 148
                || rhs.contains("++")
                || rhs.contains("--")
                || rhs.contains('?')
            {
                continue;
            }
            // A copy without a reachable read carries no memory or call effect.
            if (candidates.contains(rhs) || rhs.parse::<u64>().is_ok())
                && !live(lines, &paths, i, n)
            {
                lines[i].clear();
                changed = true;
                continue;
            }
            let j = i + 1;
            let next = &lines[j];
            if indent(next) != indent(&lines[i])
                || next.len() + rhs.len() > 230
                || next.contains(['"', '\''])
                || next.contains("/*")
                || next.contains("&&")
                || next.contains("||")
                || next.contains('?')
            {
                continue;
            }
            let (start, kill) = if let Some((lhs, v)) = assignment(next) {
                (next.len() - 1 - v.len(), lhs == n)
            } else if next.trim().starts_with("return ")
                || next.trim().starts_with("if (") && next.ends_with(") {")
            {
                (0, false)
            } else {
                continue;
            };
            let Some(k) = once(&next[start..], n) else {
                continue;
            };
            // Do not move calls. Avoid delaying a load across any other
            // read or call, or introducing an unsequenced update.
            let call = |x: &str| {
                x.as_bytes()
                    .windows(2)
                    .any(|p| p[1] == b'(' && (p[0].is_ascii_alphanumeric() || p[0] == b'_'))
            };
            if call(rhs)
                || call(next) && rhs.contains("(*")
                || rhs.contains("(*") && next.contains("(*")
                || next.contains("++")
                || next.contains("--")
                || next.contains(" = ") && start == 0
                || !kill && live(lines, &paths, j, n)
            {
                continue;
            }
            let value = if id(rhs) && candidates.contains(rhs) {
                rhs.to_owned()
            } else if next.trim() == "return ".to_owned() + n + ";" && rhs.parse::<u32>().is_ok() {
                rhs.to_owned()
            } else {
                format!("(({})({rhs}))", super::Ty::Int(word, false).c())
            };
            let mut v = next.clone();
            v.replace_range(start + k..start + k + n.len(), &value);
            lines[j] = v;
            lines[i].clear();
            changed = true;
        }
        if !changed {
            break;
        }
        lines.retain(|l| !l.is_empty());
    }
    super::super::structure::predicates::compact(lines);
    let used: BTreeSet<_> = lines.iter().flat_map(|l| words(l)).collect();
    regs.retain(|n| used.contains(n.as_str()));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lower(src: &str) -> String {
        let mut lines = src.lines().map(String::from).collect();
        let mut regs = ["rax", "rdi", "rdx"]
            .map(String::from)
            .into_iter()
            .collect();
        simplify(&mut lines, &mut regs, &Default::default(), 64, true);
        lines.join("\n")
    }
    #[test]
    fn liveness_at_joins_and_backedges() {
        for s in [
            "rax = rdi;\nif (rax) {\n    rax = 3;\n}\nreturn rax;\n}",
            "while (rax) {\n    rax = rdi;\n    rdx = rax;\n}\nreturn rdx;\n}",
            "rax = (*p);\nreturn rdi && rax;\n}",
            "rax = f();\nreturn rax;\n}",
            "rax = rdi;\nreturn rax + rax;\n}",
        ] {
            assert_eq!(lower(s), s)
        }
        assert_eq!(lower("rax = rdi;\nreturn rax2;\n}"), "return rax2;\n}");
        assert!(
            !lower(
                "rax = rdi;\nif (rax) {\n    rax = 3;\n} else {\n    rax = 4;\n}\nreturn rax;\n}"
            )
            .contains("rax = rdi")
        );
    }
    #[test]
    fn frame_must_be_private_and_balanced() {
        let s = "(*(unsigned long long *)(unsigned long long)((rsp - 8))) = rbp;\nrsp -= 8;\nrbp = rsp;\nrsp -= 16;\nrsp = rbp;\nrbp = (*(unsigned long long *)(unsigned long long)(rsp));\nrsp += 8;\nreturn rax;\n}";
        assert_eq!(lower(s), "return rax;\n}");
        for bad in [
            s.replace("16;", "16;\nleak(rbp);"),
            s.replace("rsp = rbp;\n", ""),
            s.replace("8;\nreturn", "16;\nreturn"),
        ] {
            assert_eq!(lower(&bad), bad)
        }
    }
    #[test]
    fn compare_synthetic_programs() {
        use std::{fs, process::Command};
        let dir = tempfile::tempdir().unwrap();
        let src = "    rax = rdi;\n    if (rax & 1) {\n        if (mark(rdi)) {\n            rdx = rdi + 1;\n            return rdx;\n        }\n    }\n    rax = rdi * 7;\n    return rax;\n}";
        let dst = lower(src);
        assert!(dst.contains("&&") && !dst.contains("rax ="), "{dst}");
        let mut c = String::from("unsigned trace; int mark(unsigned x){trace++;return x&2;}\n");
        for (name, text) in [("before", src), ("after", &dst)] {
            c.push_str(&format!("unsigned long long {name}(unsigned long long rdi) {{ unsigned long long rax,rdx;\n{text}\n"));
        }
        c.push_str("int main(void){for(unsigned i=0;i<65536;i++){unsigned long long x=i*0x9e3779b97f4a7c15ULL;trace=0;unsigned long long a=before(x);unsigned t=trace;trace=0;unsigned long long b=after(x);if(a!=b||t!=trace)return 1;}return 0;}");
        let file = dir.path().join("fixture.c");
        let exe = dir.path().join("fixture");
        fs::write(&file, c).unwrap();
        for opt in ["-O0", "-O2"] {
            assert!(
                Command::new("cc")
                    .arg(opt)
                    .arg(&file)
                    .arg("-o")
                    .arg(&exe)
                    .status()
                    .unwrap()
                    .success()
            );
            assert!(Command::new(&exe).status().unwrap().success());
        }
    }
}
