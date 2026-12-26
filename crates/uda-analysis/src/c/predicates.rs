//! Recover ordered predicates and early exits in the final C subset.
//! No duplicated calls, speculative loads or movement across incoming edges.
use super::{control::indent, id};

fn used(s: &str, n: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|t| t == n)
}
fn inverse(test: &str) -> String {
    if let Some((a, b)) = test.split_once(" == ")
        && id(a)
        && b.parse::<u64>().is_ok()
    {
        return format!("{a} != {b}");
    }
    format!("!({test})")
}
fn guard(s: &str) -> Option<&str> {
    s.trim().strip_prefix("if (")?.strip_suffix(") {")
}
fn clean(s: &str) -> bool {
    !s.contains([';', '"', '\'', '{', '}']) && !s.contains("//") && s.len() <= 380
}
fn predicate(lines: &mut Vec<String>) -> Option<()> {
    let n = lines.len();
    let a = lines
        .get(n.checked_sub(3)?)?
        .strip_prefix("    if (")?
        .strip_suffix(") return 0;")?;
    let b = lines[n - 2]
        .strip_prefix("    return ")?
        .strip_suffix(';')?;
    if !clean(a)
        || !clean(b)
        || lines[1..n - 3]
            .iter()
            .any(|s| s.trim().starts_with("if (") || s.contains("return "))
    {
        return None;
    }
    // A compound comparison returning a literal bit, or a short-circuit
    // pointer guard returning a boolean. Preserve non-boolean RHS values.
    let expression = if b == "1" && (a.contains(" || ") || a.contains(" && ")) {
        inverse(a)
    } else if lines[0].starts_with("_Bool ") && a.ends_with(" == 0") && b.contains(" != 0") {
        format!("({}) && ({b})", inverse(a))
    } else {
        return None;
    };
    lines.splice(n - 3..n - 1, [format!("    return {expression};")]);
    Some(())
}

// Status checks also occur with a single-use result inlined. Keep the
// comparison and the original call location, evaluating it once.
fn direct_status(v: &mut Vec<String>) -> Option<()> {
    let k = v.len().checked_sub(2)?;
    let (expr, pc) = v[k].strip_prefix("    return (")?.rsplit_once("); /* ")?;
    let mut call = expr
        .strip_suffix(" == 1")
        .or_else(|| expr.strip_suffix(" != 1"))?;
    let nodes = super::parse(&mut call, 0)?;
    let [super::Node::Call(name, _)] = nodes.as_slice() else {
        return None;
    };
    if !id(name)
        || expr.len() > 380
        || !call.is_empty()
        || !pc
            .strip_prefix("0x")?
            .strip_suffix(" */")?
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
        || !v[..k]
            .iter()
            .any(|s| s.starts_with("    extern ") && s.contains(&format!(" {name}(")))
        || v[..k]
            .iter()
            .any(|s| s.contains("return ") || s.trim_start().starts_with("if ("))
    {
        return None;
    }
    let a = format!("    if ({expr}) return 1; /* {pc}");
    v.splice(k..=k, [a, String::from("    return 0;")]);
    Some(())
}

// Both guards return the same failure code. The intermediate call must
// remain conditional on *both* of the earlier predicates.
fn shared_failure(v: &mut Vec<String>, i: usize) -> Option<()> {
    if i + 4 >= v.len() || v[i + 4] != "    }" {
        return None;
    }
    let (first, code) = v[i].strip_prefix("    if (")?.split_once(") return ")?;
    let second = guard(&v[i + 1])?;
    let (name, call) = v[i + 2]
        .strip_prefix("        signed int ")?
        .split_once(" = ")?;
    let (rhs, loc) = call.split_once("; /* ")?;
    if !id(name)
        || !id(rhs.split_once('(')?.0)
        || !rhs.ends_with(')')
        || !loc.starts_with("0x")
        || !loc.ends_with(" */")
        || !clean(first)
        || !clean(second)
        || !clean(rhs)
        || code.strip_suffix(';')?.parse::<i32>().is_err()
        || used(rhs, name)
        || v[i + 3] != format!("        if ({name} != 0) return {code}")
        || !v[..i].iter().any(|l| {
            l.starts_with(&format!(
                "    extern signed int {}(",
                rhs.split_once('(').unwrap().0
            ))
        })
    {
        return None;
    }
    let line = format!("    if (({first}) || (({second}) && ({rhs} != 0))) return {code} /* {loc}");
    v.splice(i..=i + 4, [line]);
    Some(())
}

// A merge variable sometimes carries its input unchanged on one edge.
// Initialize it once, then overwrite only on the updating path.
fn default_value(v: &mut Vec<String>, i: usize) -> Option<()> {
    let test = guard(&v[i])?;
    if !clean(test) || i + 3 >= v.len() || v[i + 2].trim() != "} else {" {
        return None;
    }
    let d = indent(&v[i]);
    let (name, source) = v[i + 1].trim().strip_suffix(';')?.split_once(" = ")?;
    if !id(name)
        || !id(source)
        || name == source
        || used(test, name)
        || !test.ends_with(" == 0")
        || !id(test.strip_suffix(" == 0")?)
        || !v[..i].iter().any(|l| {
            l == &format!("    unsigned long long {name};")
                || l == &format!("    unsigned int {name};")
        })
        || v.iter().any(|l| l.contains(&format!("&{name}")))
    {
        return None;
    }
    // Restrict the default to an already initialized scalar.
    let decl = v[..i].iter().rposition(|l| {
        l.trim().starts_with(&format!("{source} = "))
            || l.trim()
                .starts_with(&format!("unsigned long long {source} = "))
    })?;
    if indent(&v[decl]) != d
        || v[decl + 1..i]
            .iter()
            .any(|l| indent(l) < d || l.contains(['{', '}']))
    {
        return None;
    }
    let end = (i + 3..v.len()).find(|&j| indent(&v[j]) <= d)?;
    if v[end].trim() != "}" || end - i > 70 {
        return None;
    }
    let mut writes = 0;
    for l in &v[i + 3..end] {
        if l.contains(['{', '}']) || indent(l) != d + 4 {
            return None;
        }
        if used(l, name) {
            let rhs = l.trim().strip_prefix(&format!("{name} = "))?;
            if used(rhs, name) {
                return None;
            }
            writes += 1;
        }
    }
    if writes != 1 {
        return None;
    }
    let pad = " ".repeat(d);
    let output = [
        format!("{pad}{name} = {source};"),
        format!("{pad}if ({}) {{", inverse(test)),
    ];
    v.splice(i..i + 3, output);
    Some(())
}

// Fold a boolean phi into its consuming branch. A skipped load or call
// must remain on the RHS of the corresponding short-circuit operator.
// Requiring exactly these four occurrences excludes aliases, shadowing,
// loop-carried reads and values still needed on an exit.
fn boolean_join(v: &mut Vec<String>, i: usize) -> Option<()> {
    let [first, a, mid, b, close, consume] = v.get(i..i + 6)? else {
        return None;
    };
    let d = indent(first);
    let cond = guard(first)?;
    if !clean(cond)
        || mid.trim() != "} else {"
        || close.trim() != "}"
        || [a, mid, b, close, consume]
            .iter()
            .map(|l| indent(l))
            .ne([d + 4, d, d + 4, d, d])
    {
        return None;
    }
    let (dst, x) = a.trim().strip_suffix(';')?.split_once(" = ")?;
    let (other, y) = b.trim().strip_suffix(';')?.split_once(" = ")?;
    if dst != other
        || !id(dst)
        || !clean(x)
        || !clean(y)
        || used(x, dst)
        || used(y, dst)
        || used(cond, dst)
    {
        return None;
    }
    let decl = v[..i]
        .iter()
        .rposition(|s| s.trim() == format!("_Bool {dst};"))?;
    if indent(&v[decl]) > d
        || v.iter()
            .enumerate()
            .any(|(j, line)| j != decl && j != i + 1 && j != i + 3 && j != i + 5 && used(line, dst))
    {
        return None;
    }
    let test = match (x, y) {
        ("0", _) => format!("({}) && ({y})", inverse(cond)),
        ("1", _) => format!("({cond}) || ({y})"),
        (_, "0") => format!("({cond}) && ({x})"),
        (_, "1") => format!("({}) || ({x})", inverse(cond)),
        _ => return None,
    };
    let rest = consume.trim().strip_prefix("if (")?;
    let (positive, suffix) = if let Some(s) = rest.strip_prefix(&format!("{dst} == 0)")) {
        (false, s)
    } else if let Some(s) = rest
        .strip_prefix(&format!("{dst} != 0)"))
        .or_else(|| rest.strip_prefix(&format!("{dst})")))
    {
        (true, s)
    } else {
        return None;
    };
    if used(suffix, dst) || test.len() > 280 {
        return None;
    }
    let test = if positive { test } else { format!("!({test})") };
    let line = format!("{:d$}if ({test}){suffix}", "");
    v.splice(i..i + 6, [line]);
    v.remove(decl);
    Some(())
}

pub(super) fn boolean_joins(lines: &mut Vec<String>) {
    if lines.len() > 1500
        || !lines.iter().any(|s| s.trim_start().starts_with("_Bool "))
        || lines
            .iter()
            .any(|s| s.ends_with(':') || s.contains("goto "))
    {
        return;
    }
    let mut i = lines.len();
    while i > 0 {
        i -= 1;
        if boolean_join(lines, i).is_some() {
            i = i.min(lines.len())
        }
    }
}

pub(super) fn recover(text: &str) -> String {
    if text.len() > 100_000
        || text.contains("goto ")
        || text.contains("uda_indirect_jump")
        || !text.is_ascii()
    {
        return text.to_owned();
    }
    let mut v: Vec<_> = text.lines().map(str::to_owned).collect();
    if v.len() < 4 || v.len() > 1200 || v.iter().any(|s| s.ends_with(':')) {
        return text.to_owned();
    }
    boolean_joins(&mut v);
    predicate(&mut v);
    direct_status(&mut v);
    for i in (1..v.len()).rev() {
        if i + 1 >= v.len() || guard(&v[i]).is_none() && !v[i].starts_with("    if (") {
            continue;
        }
        if shared_failure(&mut v, i).is_some() {
            continue;
        }
        if v[i + 1].trim() == "} else {"
            && let Some(test) = guard(&v[i])
            && clean(test)
        {
            let line = format!("{}if ({}) {{", " ".repeat(indent(&v[i])), inverse(test));
            v.splice(i..i + 2, [line]);
        } else {
            default_value(&mut v, i);
        }
    }
    // Drop empty else blocks without changing evaluation of the guard.
    for i in (1..v.len() - 1).rev() {
        if v[i].trim() == "} else {" && v[i + 1].trim() == "}" && indent(&v[i]) == indent(&v[i + 1])
        {
            v.remove(i);
        }
    }
    v.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formatted_call_is_evaluated_once() {
        let s = "_Bool f(int x) {\n    extern int check();\n    return (check(x, \"%u\") == 1); /* 0x123 */\n}\n";
        let text = recover(s);
        assert!(text.contains("if (check(x, \"%u\") == 1) return 1;"));
        assert_eq!(text.matches("check(x").count(), 1);
        let complex = s.replace(" == 1", " + check(x) == 1");
        assert_eq!(recover(&complex), complex);
    }
    #[test]
    fn boolean_returns_preserve_short_circuiting() {
        let input = "_Bool f(unsigned int x) {\n    if (x == 0) return 0;\n    return (probe(x) != 0);\n}\n";
        assert!(recover(input).contains("return (x != 0) && ((probe(x) != 0));"));
        let int = input.replace("_Bool", "unsigned int");
        assert_eq!(recover(&int), int);
        let label = input.replace("    return", "loc_1:\n    return");
        assert_eq!(recover(&label), label);
    }
    #[test]
    fn conditional_call_keeps_its_declared_result_width() {
        let input = "int f(int a) {\n    extern signed int check(int);\n    if (a < 0) return 0;\n    if (a != 2) {\n        signed int value = check(a); /* 0x12 */\n        if (value != 0) return 0;\n    }\n    return 9;\n}\n";
        assert!(recover(input).contains("(a < 0) || ((a != 2) && (check(a) != 0))"));
        let wide = input.replace("extern signed int", "extern unsigned long long");
        assert_eq!(recover(&wide), wide);
    }
    #[test]
    fn fold_only_exclusive_boolean_joins() {
        let src = "int f(int a) {\n    _Bool ready;\n    if (a == 0) {\n        ready = 0;\n    } else {\n        ready = probe();\n    }\n    if (ready == 0) return 0;\n    return 4;\n}\n";
        let result = recover(src);
        assert!(
            result.contains("(a != 0) && (probe())") && !result.contains("ready"),
            "{result}"
        );
        for other in [
            src.replace("return 4;", "return ready;"),
            src.replace("_Bool", "int"),
            src.replace("probe()", "probe(ready)"),
        ] {
            assert_eq!(recover(&other), other);
        }
    }
}
