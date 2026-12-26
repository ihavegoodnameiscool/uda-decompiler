//! Recover short-circuit regions in the generated C. Work inside single-entry
//! intervals only. Prefix computations on the second edge must stay lazy.
fn depth(s: &str) -> usize {
    s.len() - s.trim_start().len()
}
fn ident(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
fn uses(s: &str, n: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|x| x == n)
}
fn guard(l: &str) -> Option<&str> {
    l.trim().strip_prefix("if (")?.strip_suffix(") {")
}
fn boundary(v: &[String], i: usize) -> Option<usize> {
    let d = depth(&v[i]);
    (i + 1..v.len())
        .find(|&k| depth(&v[k]) <= d)
        .filter(|&k| depth(&v[k]) == d)
}
fn seq(v: &[String], start: usize, end: usize, condition: &str) -> Option<(Vec<String>, String)> {
    if end - start > 10 || condition.contains(" = ") || condition.contains(['"', ';']) {
        return None;
    }
    let mut decls = vec![];
    let mut ops = vec![];
    for (index, line) in v[start..end].iter().enumerate() {
        let l = line.trim();
        if l.starts_with("/*")
            && l.ends_with("*/")
            && l.len() >= 4
            && !l[2..l.len() - 2].contains("*/")
        {
            decls.push(l.to_owned());
            continue;
        }
        let (stmt, comment) = l.split_once(';')?;
        if !comment.is_empty()
            && !(comment.starts_with(" /* 0x")
                && comment.ends_with(" */")
                && !comment[4..comment.len() - 3].contains("*/"))
        {
            return None;
        }
        let (lhs, rhs) = stmt.split_once(" = ")?;
        if rhs.contains(['{', '}', '"', '\'']) {
            return None;
        }
        let name = if let Some((ty, name)) = lhs.rsplit_once(' ') {
            if !matches!(
                ty,
                "unsigned long long" | "unsigned int" | "unsigned char" | "unsigned short"
            ) || !ident(name)
                || v[..start + index].iter().any(|s| uses(s, name))
                || v[end + 1..].iter().any(|s| uses(s, name))
                || uses(rhs, name)
                || decls.iter().any(|s| uses(s, name))
            {
                return None;
            }
            decls.push(format!("{ty} {name};"));
            name
        } else if ident(lhs) || lhs.starts_with("(*(unsigned ") && lhs.ends_with(')') {
            lhs
        } else {
            return None;
        };
        ops.push(format!("({name} = {rhs}){comment}"));
    }
    if ops.len() > 5 {
        return None;
    }
    ops.push(format!("({condition})"));
    let mut test = ops.join(", ");
    if test.len() >= 640 {
        return None;
    }
    if test.len() > 110 && ops.len() > 1 {
        let indent = " ".repeat(depth(&v[start]) + 4);
        test = format!("\n{indent}{}", ops.join(&format!(",\n{indent}")));
    }
    Some((decls, test))
}
// The false paths must postdominate both guards at the same point. No
// sibling statements can be skipped by merging the two conditions.
fn chain(v: &mut Vec<String>, i: usize) -> Option<()> {
    let lhs = guard(&v[i])?;
    if depth(&v[i]) > 12 || lhs.len() > 340 {
        return None;
    }
    let d = depth(&v[i]);
    let end = boundary(v, i)?;
    if v[end].trim() != "}" || end < i + 4 || v[end - 1].trim() != "}" {
        return None;
    }
    let j = (i + 1..end - 1).find(|&k| guard(&v[k]).is_some())?;
    if depth(&v[j]) != d + 4
        || boundary(v, j)? != end - 1
        || v[i + 1..j].iter().any(|s| depth(s) != d + 4)
    {
        return None;
    }
    let (decls, test) = seq(v, i + 1, j, guard(&v[j])?)?;
    let pad = " ".repeat(d);
    let mut out: Vec<_> = decls.iter().map(|s| format!("{pad}{s}")).collect();
    out.push(format!("{pad}if (({lhs}) && ({test})) {{"));
    out.extend(v[j + 1..end - 1].iter().map(|l| l[4..].to_owned()));
    v.splice(i..end, out);
    Some(())
}
// Convert a synthetic single-iteration loop with one guarded break into a
// diamond. Retain block scope around declarations that lived in the loop.
fn diamond(v: &mut Vec<String>, i: usize) -> Option<()> {
    if v[i].trim() != "do {" {
        return None;
    }
    let d = depth(&v[i]);
    let end = boundary(v, i)?;
    if v[end].trim() != "} while (0);"
        || v[i + 1..end]
            .iter()
            .any(|s| s.contains("continue;") || s.contains("switch ("))
    {
        return None;
    }
    let j = (i + 1..end).find(|&k| v[k].contains("break;"))?;
    if v[j].trim() != "break;"
        || j + 2 >= end
        || v[j + 1].trim() != "}"
        || depth(&v[j]) != d + 8
        || v[j + 1..end].iter().any(|s| s.contains("break;"))
    {
        return None;
    }
    let k = (i + 1..j).rev().find(|&k| depth(&v[k]) <= d + 4)?;
    guard(&v[k])?;
    if boundary(v, k)? != j + 1 || v[i + 1..k].iter().any(|l| l.contains(['{', '}'])) {
        return None;
    }
    let pad = " ".repeat(d);
    let scoped = v[i + 1..k]
        .iter()
        .any(|l| l.trim().starts_with("unsigned ") || l.trim().starts_with("signed "));
    let mut out = vec![];
    if scoped {
        out.push(format!("{pad}{{"))
    }
    let skip = if scoped { 0 } else { 4 };
    out.extend(v[i + 1..j].iter().map(|l| l[skip..].to_owned()));
    out.push(format!("{}}} else {{", " ".repeat(d + 4 - skip)));
    out.extend(v[j + 2..end].iter().map(|l| format!("    {}", &l[skip..])));
    out.push(format!("{}}}", " ".repeat(d + 4 - skip)));
    if scoped {
        out.push(format!("{pad}}}"))
    }
    v.splice(i..=end, out);
    Some(())
}
// Replace arithmetic encodings of binary status values with explicit
// success and failure returns. Restrict to a single comparison of a
// call result, with a constant non-overflowing scale.
fn status(v: &mut Vec<String>, i: usize) -> Option<()> {
    let s = v[i].strip_prefix("    return (")?;
    let (test, scale) = s.strip_suffix(';')?.split_once(')')?;
    let (n, r) = test.split_once(" ")?;
    if !ident(n)
        || !matches!(r, "== 1" | "!= 1" | "== 0" | "!= 0")
        || !v[..i].iter().any(|l| {
            let Some((left, right)) = l.trim().split_once(" = ") else {
                return false;
            };
            let Some((callee, _)) = right.split_once('(') else {
                return false;
            };
            // An import resolved late in analysis is still a call. Require
            // the same extern declaration the C writer emitted for it.
            left.split_whitespace().last() == Some(n)
                && super::id(callee)
                && (callee.starts_with("sub_")
                    || v[..i].iter().any(|decl| {
                        decl.trim_start().starts_with("extern ")
                            && decl.split_once('(').is_some_and(|(prefix, _)| {
                                prefix.split_whitespace().last() == Some(callee)
                            })
                    }))
        })
    {
        return None;
    }
    let value = if scale.is_empty() && matches!(r, "== 1" | "!= 1") {
        1
    } else {
        1i32.checked_shl(scale.strip_prefix(" << ")?.parse().ok()?)
            .filter(|&k| k > 0)?
    };
    if v[..i]
        .iter()
        .any(|l| l.contains("return ") || l.trim().starts_with("if ("))
    {
        return None;
    }
    let out = format!("    if ({test}) return {value};");
    v.splice(i..=i, [out, "    return 0;".into()]);
    Some(())
}
pub(super) fn recover(code: &str) -> String {
    let mut v: Vec<_> = code.lines().map(str::to_owned).collect();
    if v.len() > 1500 || !code.is_ascii() {
        return code.to_owned();
    }
    cases(&mut v);
    shared_exit(&mut v);
    if v.iter().any(|s| {
        s.ends_with(':')
            || s.contains("goto ")
            || s.contains("uda_opaque")
            || s.contains("uda_indirect_jump")
    }) {
        return v.join("\n") + "\n";
    }
    super::spills::promote(&mut v);
    for i in (1..v.len()).rev() {
        loop_exits(&mut v, i);
        object_join(&mut v, i);
        partial_status(&mut v, i);
        status(&mut v, i);
        chain(&mut v, i);
        diamond(&mut v, i);
        nullable(&mut v, i);
    }
    if v.len() > 4 {
        let i = v.len() - 2;
        scaled_byte(&mut v, i);
    }
    v.join("\n") + "\n"
}

// When both arms construct an object in the same stack storage, the load
// of the completed object postdominates the choice of constructor.
fn object_join(v: &mut Vec<String>, i: usize) -> Option<()> {
    guard(&v[i])?;
    let d = depth(&v[i]);
    let mid = boundary(v, i)?;
    let has_else = v[mid].trim() == "} else {";
    let end = if has_else {
        boundary(v, mid)?
    } else {
        (mid + 1..v.len()).find(|&k| depth(&v[k]) <= d && v[k].trim().starts_with("return "))? + 1
    };
    if has_else && v[end].trim() != "}"
        || !has_else && v[mid].trim() != "}"
        || mid <= i + 2
        || end <= mid + 2
    {
        return None;
    }
    let mut a = mid;
    let mut b = end;
    while a > i + 1 && b > mid + 1 && v[a - 1].trim() == v[b - 1].trim() {
        a -= 1;
        b -= 1
    }
    if mid - a > 7 || a == mid || !v[mid - 1].trim().starts_with("return ") {
        return None;
    }
    let tail = &v[a..mid];
    let load = tail.first()?.trim();
    let address = load
        .strip_prefix("return ")
        .or_else(|| load.strip_prefix("rax = "))?
        .strip_prefix("(*(unsigned long long *)(unsigned long long)(")?
        .strip_suffix("));")?;
    if !address
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" ()_+-".contains(&b))
        || !(address.starts_with("(stack_ptr + ") || address.starts_with("(rbp + -"))
        || !address.ends_with(')')
        || tail[1..].iter().any(|l| {
            !matches!(
                l.trim(),
                "rsp = rbp;"
                    | "rbp = (*(unsigned long long *)(unsigned long long)(rsp));"
                    | "rsp += 8;"
                    | "return rax;"
            )
        })
    {
        return None;
    }
    for arm in [&v[i + 1..a], &v[mid + 1..b]] {
        if arm.iter().any(|s| {
            s.contains(['{', '}'])
                || s.trim().starts_with("return")
                || s.trim().starts_with("unsigned ")
                || s.contains("break;")
                || s.contains("continue;")
        }) || !arm.iter().any(|s| s.contains("sub_"))
            || !arm.iter().any(|s| s.contains(address))
        {
            return None;
        }
    }
    let pad = " ".repeat(d);
    let mut out = vec![format!("{pad}}} else {{")];
    out.extend(
        v[mid + 1..b]
            .iter()
            .map(|s| format!("{pad}    {}", s.trim())),
    );
    out.push(format!("{pad}}}"));
    out.extend(tail.iter().map(|s| format!("{pad}{}", s.trim())));
    v.splice(a..end + usize::from(has_else), out);
    Some(())
}

// A setcc into AL leaves all upper bits unchanged. If the test accepts
// exactly one low-word value, its low byte is already one on success.
fn partial_status(v: &mut Vec<String>, i: usize) -> Option<()> {
    let expr = v[i].strip_prefix("    return (")?;
    let (x, rest) = expr.split_once(" & -256) | ")?;
    if !ident(x)
        || rest != format!("(((unsigned int)({x})) == 1);")
        || !v[..i]
            .iter()
            .any(|s| s.starts_with(&format!("    unsigned long long {x} = ")))
    {
        return None;
    }
    v.splice(
        i..=i,
        [
            format!("    if ((unsigned int){x} == 1) return {x};"),
            format!("    return {x} & -256;"),
        ],
    );
    Some(())
}
// GCC materializes a condition in the low byte, zero extends it and
// scales it by two for a status code. The zero extension kills the high
// bits, so only the comparison is live into the return.
fn scaled_byte(v: &mut Vec<String>, i: usize) -> Option<()> {
    if i < 3
        || v[i]
            != "    return ((unsigned long long)(((unsigned int)((((unsigned int)(rax)) + ((unsigned int)(rax)))))));"
        || v[i - 1] != "    rax = ((unsigned char)(((unsigned char)(rax))));"
    {
        return None;
    }
    let test = v[i - 2]
        .strip_prefix("    rax = ((rax & -256) | ((unsigned char)((")?
        .strip_suffix(" ? 1 : 0))));")?;
    if !["==", "!=", "<", ">", "<=", ">="].iter().any(|op| {
        test.strip_prefix(&format!("((unsigned int)(rax)) {op} "))
            .is_some_and(|s| s.parse::<u32>().is_ok())
    }) {
        return None;
    }
    let cond = format!("    if ({test}) return 2;");
    v.splice(i - 2..=i, [cond, "    return 0;".into()]);
    Some(())
}

// A zero fallback and a guarded word load are a nullable value selection.
// C's conditional operator must preserve the lazy dereference and width.
fn nullable(v: &mut Vec<String>, i: usize) -> Option<()> {
    if i + 1 >= v.len()
        || !v[0].starts_with("unsigned long long ")
        || v[0].starts_with("unsigned long long *")
    {
        return None;
    }
    let (test, y) = v[i]
        .strip_prefix("    if (")?
        .strip_suffix(';')?
        .split_once(") return ")?;
    let n = v[i + 1].strip_prefix("    return ")?.strip_suffix(';')?;
    let load = if y == "0" {
        n
    } else if n == "0" {
        y
    } else {
        return None;
    };
    if !test.starts_with("(*(unsigned ")
        || test.contains(['?', '"'])
        || !load.starts_with("(*(unsigned long long *)(unsigned long long)(")
        || load.contains(['?', ',', '"'])
        || !test.ends_with(" 0")
        || test.contains(';')
    {
        return None;
    }
    let line = format!("    return ({test}) ? {y} : {n};");
    v.splice(i..=i + 1, [line]);
    Some(())
}

// Look for a small common postdominator consisting of restores and a
// scalar return. Every operand must refer to the same enclosing binding.
fn epilogue(v: &[String], start: usize) -> Option<&[String]> {
    let end = v.len().checked_sub(1)?;
    if start >= end || end - start > 6 || v[end] != "}" {
        return None;
    }
    let name = v[end - 1].strip_prefix("    return ")?.strip_suffix(';')?;
    if !ident(name) {
        return None;
    }
    let mut names = vec![name];
    for l in &v[start..end - 1] {
        let s = l.strip_prefix("    ")?;
        if matches!(
            s,
            "rsp = rbp;"
                | "rbp = (*(unsigned long long *)(unsigned long long)(rsp));"
                | "rsp += 8;"
        ) || s
            .strip_prefix("rsp += ")
            .and_then(|r| r.strip_suffix(';'))
            .is_some_and(|n| n.parse::<u32>().is_ok())
        {
            names.extend(["rsp", "rbp"]);
        } else if let Some(t) = s.strip_prefix("unsigned long long loaded") {
            let (suffix, load) = t.split_once(" = ")?;
            if !suffix.bytes().all(|c| c.is_ascii_digit())
                || !load.starts_with("(*(unsigned long long *)(unsigned long long)(")
                || !load.ends_with("));")
                || !matches!(
                    load,
                    "(*(unsigned long long *)(unsigned long long)(stack_ptr));"
                        | "(*(unsigned long long *)(unsigned long long)((stack_ptr + 8)));"
                )
                || load.contains([',', '/', '"'])
                || v[..start]
                    .iter()
                    .any(|x| uses(x, &format!("loaded{suffix}")))
                || name == format!("loaded{suffix}")
            {
                return None;
            }
            names.push("stack_ptr");
        } else {
            return None;
        }
    }
    if v[..start].iter().any(|l| {
        depth(l) > 4
            && ["unsigned ", "signed ", "char ", "void "]
                .iter()
                .any(|p| l.trim().starts_with(p))
            && names.iter().any(|n| uses(l.split('=').next().unwrap(), n))
    }) {
        return None;
    }
    Some(&v[start..end])
}
fn shared_exit(v: &mut Vec<String>) -> Option<()> {
    let k = v
        .iter()
        .rposition(|l| l.starts_with("loc_") && l.ends_with(':'))?;
    let label = v[k].strip_suffix(':')?;
    if !ident(label) {
        return None;
    }
    let tail = epilogue(v, k + 1)?;
    let jump = format!("goto {label};");
    let sites: Vec<_> = v[..k]
        .iter()
        .enumerate()
        .filter(|(_, l)| uses(l, label))
        .collect();
    if (sites.len() > 1 && tail.iter().any(|l| l.contains("unsigned long long loaded")))
        || sites.is_empty()
        || sites.len() * tail.len() > 16
        || sites.iter().any(|(_, l)| l.trim() != jump || depth(l) < 8)
    {
        return None;
    }
    let mut out = vec![];
    for l in &v[..k] {
        if l.trim() == jump {
            out.extend(
                tail.iter()
                    .map(|t| format!("{}{}", " ".repeat(depth(l) - 4), t)),
            );
        } else {
            out.push(l.clone())
        }
    }
    out.extend_from_slice(tail);
    out.push("}".to_owned());
    *v = out;
    Some(())
}
// Only breaks owned by this terminal loop reach its cleanup. Keep the
// header's normal exit and replace later failure edges with early returns.
fn loop_exits(v: &mut Vec<String>, i: usize) -> Option<()> {
    if v[i] != "    while (1) {" {
        return None;
    }
    let end = boundary(v, i)?;
    if v[end] != "    }" {
        return None;
    }
    let tail = epilogue(v, end + 1)?.to_vec();
    let mut sites = vec![];
    let mut k = i + 1;
    while k < end {
        let l = v[k].trim();
        if l.starts_with("while (")
            || l.starts_with("for (")
            || l == "do {"
            || l.starts_with("switch (")
        {
            k = boundary(v, k)? + 1;
            continue;
        }
        if l == "break;" || l.ends_with(") break;") {
            if depth(&v[k]) < 8 {
                return None;
            }
            sites.push(k);
        }
        k += 1;
    }
    if sites.len() < 2 || sites.len() * tail.len() > 20 {
        return None;
    }
    let name = tail
        .last()?
        .trim()
        .strip_prefix("return ")?
        .strip_suffix(';')?;
    let set = format!("{name} = ");
    for &k in sites[1..].iter().rev() {
        if (depth(&v[k]) < 12 && tail.iter().any(|l| l.contains("unsigned long long loaded")))
            || v[k].trim() != "break;"
            || !v[k - 1].trim().starts_with(&set)
            || depth(&v[k]) != depth(&v[k - 1])
        {
            continue;
        }
        let pad = " ".repeat(depth(&v[k]) - 4);
        v.splice(k..=k, tail.iter().map(|l| format!("{pad}{l}")));
    }
    Some(())
}
// Merge adjacent switch cases only when both have identical complete
// blocks ending in an unconditional transfer. Preserve all case labels.
fn cases(v: &mut Vec<String>) {
    for i in (1..v.len()).rev() {
        if !v[i].trim_start().starts_with("case ")
            || !v[i].ends_with(':')
            || !v.get(i + 1).is_some_and(|s| s.trim() == "{")
        {
            continue;
        }
        let Some(k) = boundary(v, i + 1) else {
            continue;
        };
        if k < i + 3
            || k - i > 14
            || v[k].trim() != "}"
            || v.get(k + 1).is_none_or(|s| {
                !s.trim().starts_with("case ") || !s.ends_with(':') || depth(s) != depth(&v[i])
            })
        {
            continue;
        }
        let last = v[k - 1].trim();
        if !(matches!(last, "break;" | "return;" | "continue;")
            || last.starts_with("return ")
            || last.starts_with("goto "))
            || v[i + 2..k]
                .iter()
                .any(|s| s.ends_with(':') || s.contains(['{', '}']) || s.contains("static "))
        {
            continue;
        }
        if v.get(k + 2..k + 2 + k - i) == Some(&v[i + 1..=k]) {
            v.drain(i + 1..=k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fmt::Write, fs, process::Command};

    fn function(body: &str) -> String {
        format!(
            "unsigned long long test(unsigned long long x) {{\n    unsigned long long r = 0;\n{}\n}}\n",
            body.lines()
                .map(|s| format!("    {s}"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    }
    #[test]
    fn named_call_status_keeps_the_same_shape_as_an_unresolved_call() {
        let code =
            function("extern int check();\nint value = check(x);\nreturn (value != 1) << 1;");
        assert!(recover(&code).contains("if (value != 1) return 2;"));
        let plain = function("int value = (x);\nreturn (value != 1) << 1;");
        assert_eq!(recover(&plain), plain);
    }

    #[test]
    fn reject_unsafe_joins() {
        for body in [
            "if (x) {\n    if (r) {\n        r++;\n    }\n    r++;\n}\nreturn r;",
            "if (x) {\n    unsigned int x = 1;\n    if (x) {\n        r++;\n    }\n}\nreturn r;",
            "do {\n    if (x) {\n        break;\n    }\n    continue;\n} while (0);\nreturn r;",
            "while (1) {\n    if (x) break;\n    if (r) {\n        unsigned int r = 0;\n        r = x;\n        break;\n    }\n}\nreturn r;",
            "switch (x) {\n    case 1:\n    {\n        r++;\n    }\n    case 2:\n    {\n        r++;\n    }\n}\nreturn r;",
        ] {
            let src = function(body);
            assert_eq!(recover(&src), src);
        }
    }

    #[test]
    fn evaluate_recovered_regions() {
        let cases = [
            (
                "if (mark(x)) {\n    unsigned int y = mark(x >> 1);\n    if (y != 0) {\n        r = mark(x >> 3);\n    }\n}\nreturn r;",
                "&&",
            ),
            (
                "do {\n    if (mark(x)) {\n        if (mark(x >> 1)) {\n            r = mark(x >> 2);\n            break;\n        }\n    }\n    r = mark(x >> 3);\n} while (0);\nreturn r;",
                "else",
            ),
            (
                "unsigned int result = sub_probe(x);\nreturn (result != 1) << 4;",
                "return 16;",
            ),
            (
                "unsigned long long result = (x << 32) | x;\nreturn (result & -256) | (((unsigned int)(result)) == 1);",
                "return result;",
            ),
            (
                "while (1) {\n    if (!x) break;\n    while (x > 16) {\n        x >>= 1;\n        if (mark(x)) break;\n    }\n    if (mark(x)) {\n        r = x;\n        break;\n    }\n    x--;\n}\nreturn r;",
                "            return r;",
            ),
            (
                "switch (x & 3) {\n    case 1:\n    {\n        r = mark(x);\n        break;\n    }\n    case 2:\n    {\n        r = mark(x);\n        break;\n    }\n}\nreturn r;",
                "case 1:\n        case 2:",
            ),
            (
                "unsigned long long rax = x;\nrax = ((rax & -256) | ((unsigned char)((((unsigned int)(rax)) != 1 ? 1 : 0))));\nrax = ((unsigned char)(((unsigned char)(rax))));\nreturn ((unsigned long long)(((unsigned int)((((unsigned int)(rax)) + ((unsigned int)(rax)))))));",
                "return 2;",
            ),
        ];
        let mut c = String::from(
            "static unsigned trace; static unsigned mark(unsigned n){trace=trace*31+n; return n&1;} static unsigned sub_probe(unsigned n){return mark(n);}\n",
        );
        let mut main = String::from(
            "int main(void){for(unsigned x=0;x<65536;x++){unsigned long long a,b; unsigned t;",
        );
        for (k, (body, needle)) in cases.iter().enumerate() {
            let src = function(body);
            let new = recover(&src);
            assert_ne!(src, new);
            assert!(new.contains(needle), "{new}");
            c.push_str(&src.replacen("test(", &format!("before{k}("), 1));
            c.push_str(&new.replacen("test(", &format!("after{k}("), 1));
            writeln!(
                main,
                "trace=0;a=before{k}(x);t=trace;trace=0;b=after{k}(x);if(a!=b||t!=trace)return {};",
                k + 1
            )
            .unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("regions.c");
        let exe = dir.path().join("regions");
        fs::write(&file, c + &main + "}return 0;}").unwrap();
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
