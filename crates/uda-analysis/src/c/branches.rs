//! Structured, single-entry C regions. Only accept complete lines from the
//! exporter. Never cross a label or duplicate a side-effecting tail.
pub(super) fn depth(l: &str) -> usize {
    l.len() - l.trim_start().len()
}
pub(super) fn end(v: &[String], i: usize) -> Option<usize> {
    let d = depth(&v[i]);
    (i + 1..v.len())
        .find(|&k| depth(&v[k]) <= d)
        .filter(|&k| depth(&v[k]) == d)
}
fn guard(s: &str) -> Option<&str> {
    s.trim().strip_prefix("if (")?.strip_suffix(") {")
}
pub(super) fn ident(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && s.bytes().all(|x| x.is_ascii_alphanumeric() || x == b'_')
}
pub(super) fn token(s: &str, x: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|k| k == x)
}
fn atom(s: &str) -> &str {
    let mut t = s.trim();
    while let Some(inner) = t.strip_prefix('(').and_then(|a| a.strip_suffix(')')) {
        let mut d = 0;
        if !inner.bytes().all(|c| {
            d += i32::from(c == b'(') - i32::from(c == b')');
            d >= 0
        }) || d != 0
        {
            break;
        }
        t = inner.trim()
    }
    t
}
// A guarded lower or upper bound where the tested value is the alternative
// to a literal. Keep each arm's conversion at its assignment.
fn clamp(v: &mut Vec<String>, i: usize) -> Option<()> {
    let l = v[i].trim().strip_suffix(';')?;
    let (dst, rhs) = l.split_once(" = ")?;
    if !ident(dst) || rhs.contains(['"', ';', '{', ',', '[']) {
        return None;
    }
    let (test, arms) = atom(rhs).split_once(" ? ")?;
    let (yes, no) = arms.split_once(" : ")?;
    let (val, k) = if no.parse::<u64>().is_ok() {
        (yes, no)
    } else {
        return None;
    };
    let test = atom(test);
    if !ident(val)
        || !token(test, val)
        || ![" < ", " > ", " >= ", " <= "]
            .iter()
            .any(|op| test.contains(op))
        || test.contains(" = ")
        || test.contains("++")
        || test.contains("--")
    {
        return None;
    }
    let pad = " ".repeat(depth(&v[i]));
    // Both operands are plain integer values. Do not change the order
    // of any loads, updates or calls, or write dst before a dependent test.
    if !test
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|x| ident(x))
        .all(|x| x == val || matches!(x, "unsigned" | "signed" | "long" | "int" | "short" | "char"))
        || test.contains(['*', '/', '%', '&', '|', '!'])
        || dst == val
        || token(test, dst)
    {
        return None;
    }
    if !v[..i].iter().any(|l| matches!(l.trim().strip_suffix(';').and_then(|s|s.rsplit_once(' ')),Some(("unsigned int"|"unsigned long long"|"signed int"|"signed long long",x)) if x==dst)){return None}
    v.splice(
        i..=i,
        [
            format!("{pad}{dst} = {k};"),
            format!("{pad}if ({test}) {dst} = {val};"),
        ],
    );
    Some(())
}
pub(super) fn declaration(l: &str) -> Option<&str> {
    let t = l.trim();
    if ![
        "unsigned ",
        "signed ",
        "int ",
        "char ",
        "short ",
        "long ",
        "float ",
        "double ",
        "void ",
        "_Bool ",
        "__typeof__",
        "struct ",
        "union ",
        "extern ",
        "typedef ",
    ]
    .iter()
    .any(|pre| t.starts_with(pre))
    {
        return None;
    }
    t.split(['=', ';', '[']).next()?.split_whitespace().last()
}
// Copy a short return path into the smaller arm and flatten the
// larger one only if it cannot capture a binding in the continuation.
fn exits(v: &mut Vec<String>, i: usize) -> Option<()> {
    let test = guard(&v[i])?;
    let m = end(v, i)?;
    if v[m].trim() != "} else {" {
        return None;
    }
    let e = end(v, m)?;
    if v[e].trim() != "}" || depth(&v[i]) != 4 {
        return None;
    }
    let tail = terminal_tail(v, e)?;
    let ret = tail.join(" ");
    if !v[i + 1..e]
        .iter()
        .any(|x| guard(x).is_some() || x.trim().starts_with("while ("))
    {
        return None;
    }
    if tail
        .last()?
        .trim()
        .strip_prefix("return ")?
        .strip_suffix(';')?
        .parse::<u64>()
        .is_ok()
    {
        return None;
    }
    if ret.contains(['"', '{', '?']) || ret.len() > 360 {
        return None;
    }
    let short = if m - i <= 5 && e - m > m - i {
        true
    } else if e - m <= 5 && m - i > e - m {
        false
    } else {
        return None;
    };
    let (a, b, c, d) = if short {
        (i + 1, m, m + 1, e)
    } else {
        (m + 1, e, i + 1, m)
    };
    if v[a..b].iter().any(|s| {
        !s.ends_with(';') && !s.ends_with("*/")
            || s.contains("return ")
            || s.contains('{')
            || s.contains('}')
    }) {
        return None;
    }
    for l in &v[i + 1..e] {
        if l.trim().starts_with("return ")
            || l.trim().starts_with("extern ")
            || l.trim().starts_with("typedef ")
        {
            return None;
        }
        if let Some(n) = declaration(l)
            && (!ident(n) || token(&ret, n) || v[..i].iter().any(|x| token(x, n)))
        {
            return None;
        }
    }
    let test = if short {
        test.to_string()
    } else {
        format!("!({test})")
    };
    let mut out = vec![format!("    if ({test}) {{")];
    out.extend_from_slice(&v[a..b]);
    out.extend(tail.iter().map(|s| format!("    {s}")));
    out.push("    }".into());
    out.extend(v[c..d].iter().map(|s| s[4..].to_owned()));
    v.splice(i..=e, out);
    Some(())
}
// Preserve conditional execution of edge setup. The comma operator sequences
// assignments left to right, inside the RHS of &&. Only scalar bindings
// with a unique name may have their declaration lifted.
fn setup(v: &[String], start: usize, stop: usize, test: &str) -> Option<(Vec<String>, String)> {
    if stop < start || stop - start > 7 || test.contains([';', '"']) {
        return None;
    }
    let mut decl = vec![];
    let mut terms = vec![];
    for (k, l) in v[start..stop].iter().enumerate() {
        let (stmt, comment) = l.trim().split_once(';')?;
        if !comment.is_empty()
            && !(comment.starts_with(" /* 0x")
                && comment.ends_with(" */")
                && !comment[4..comment.len() - 3].contains("*/"))
        {
            return None;
        }
        let (lhs, rhs) = stmt
            .split_once(" = ")
            .or_else(|| stmt.split_once(" += "))
            .or_else(|| stmt.split_once(" *= "))?;
        if rhs.contains(['"', '\'', ';']) || rhs.contains("/*") {
            return None;
        }
        let name = if ident(lhs) {
            lhs
        } else {
            let (ty, name) = lhs.rsplit_once(' ')?;
            if !matches!(
                ty,
                "signed int"
                    | "signed long long"
                    | "unsigned int"
                    | "unsigned long long"
                    | "unsigned short"
                    | "unsigned char"
            ) || !ident(name)
                || token(rhs, name)
                || v[..start + k]
                    .iter()
                    .chain(&v[stop + 1..])
                    .any(|l| token(l, name))
            {
                return None;
            }
            decl.push(format!("{lhs};"));
            name
        };
        terms.push(format!("({name}{}){comment}", &stmt[lhs.len()..]));
    }
    if terms.is_empty() {
        return Some((decl, test.into()));
    }
    terms.push(format!("({test})"));
    let expr = terms.join(", ");
    (expr.len() <= 330).then_some((decl, expr))
}
fn nested(v: &mut Vec<String>, i: usize) -> Option<()> {
    let outer = guard(&v[i])?;
    if outer.contains(['"', ';']) {
        return None;
    }
    let e = end(v, i)?;
    if v[e].trim() != "}" || outer.len() > 360 {
        return None;
    }
    let j = (i + 1..e).find(|&j| v[j].trim().starts_with("if ("))?;
    if depth(&v[j]) != depth(&v[i]) + 4 {
        return None;
    }
    let pad = " ".repeat(depth(&v[i]));
    let (inner, tail) = if j + 1 == e {
        let s = v[j].trim().strip_prefix("if (")?;
        if s.contains('"') {
            return None;
        }
        let (t, tail) = s
            .split_once(") return ")
            .map(|(t, _)| (t, &s[t.len() + 2..]))
            .or_else(|| s.rsplit_once(") "))?;
        if !tail.starts_with("return ") && !matches!(tail, "break;" | "continue;") {
            return None;
        }
        (t, Some(tail))
    } else {
        if end(v, j)? != e - 1 || v[e - 1].trim() != "}" {
            return None;
        }
        (guard(&v[j])?, None)
    };
    // Preserve a nullable pointer walk as separate checks when both
    // predicates test the same spelling before and after a reassignment.
    // A compound test with its own setup is already a complete region.
    if outer == inner || (inner.contains(" && ") && inner.contains(" = ")) {
        return None;
    }
    if tail.is_some_and(|t| {
        t.strip_prefix("return ")
            .and_then(|x| x.strip_suffix(';'))
            .is_some_and(ident)
    }) {
        return None;
    }
    if tail.is_none()
        && !v[j + 1..e]
            .iter()
            .any(|s| s.trim().starts_with("return ") || s.trim() == "break;" || s.contains("goto "))
    {
        return None;
    }
    if tail.is_none() && j + 3 == e && v[j + 1].trim().starts_with("return ") && j > i + 2 {
        return None;
    }
    let (decl, expr) = setup(v, i + 1, j, inner)?;
    if outer.len() + expr.len() > 540 {
        return None;
    }
    let mut out: Vec<_> = decl.iter().map(|d| format!("{pad}{d}")).collect();
    let head = format!("{pad}if (({outer}) && ({expr}))");
    if let Some(tail) = tail {
        out.push(format!("{head} {tail}"));
    } else {
        out.push(format!("{head} {{"));
        out.extend(v[j + 1..e].iter().map(|s| s[4..].to_owned()));
    }
    v.splice(i..=e, out);
    Some(())
}
// Single-entry chain with one forward jump over an assignment. Each
// failed condition goes to the same fallback. Collect the tests in source
// order so setup for a later condition stays conditional.
fn fallback(v: &mut Vec<String>, i: usize) -> Option<()> {
    let outer = guard(&v[i])?;
    if outer.contains(['"', ';']) {
        return None;
    }
    let e = end(v, i)?;
    let label = v.get(e + 2)?.strip_suffix(':')?;
    let stmt = v[e + 1].trim().strip_suffix(';')?;
    let (dest, rhs) = stmt.split_once(" = ")?;
    if !label.starts_with("loc_")
        || !ident(label)
        || v[e].trim() != "}"
        || !ident(dest)
        || rhs.contains([';', '{', '}'])
        || v.iter().filter(|l| token(l, label)).count() != 2
    {
        return None;
    }
    let jump = format!("goto {label};");
    let mut tests = vec![outer.to_owned()];
    let (mut start, mut close) = (i + 1, e);
    loop {
        if start >= close || tests.len() > 4 {
            return None;
        }
        if v[close - 1].trim() == jump {
            break;
        }
        let next = (start..close).find(|&k| guard(&v[k]).is_some())?;
        if depth(&v[next]) != depth(&v[start - 1]) + 4
            || end(v, next)? != close - 1
            || v[close - 1].trim() != "}"
        {
            return None;
        }
        let (decl, expr) = setup(v, start, next, guard(&v[next])?)?;
        if !decl.is_empty() {
            return None;
        }
        tests.push(expr);
        start = next + 1;
        close -= 1;
    }
    let body = &v[start..close - 1];
    if body.is_empty()
        || body.iter().any(|s| {
            depth(s) < depth(&v[i]) + 4 * tests.len()
                || s.contains(['{', '}'])
                || s.ends_with(':')
                || s.contains("goto ")
        })
    {
        return None;
    }
    let cond = tests
        .iter()
        .map(|t| format!("({t})"))
        .collect::<Vec<_>>()
        .join(" && ");
    if cond.len() > 380 {
        return None;
    }
    let pad = " ".repeat(depth(&v[i]));
    let mut out = vec![format!("{pad}if ({cond}) {{")];
    out.extend(body.iter().map(|l| l[(tests.len() - 1) * 4..].to_owned()));
    if let Some(tail) = terminal_tail(v, e + 2)
        && depth(&v[i]) == 4
        && !body.iter().any(|s| declaration(s).is_some())
    {
        out.extend(tail.iter().map(|s| format!("    {s}")));
        out.push(v[e].clone());
        out.push(v[e + 1].clone());
    } else {
        out.push(format!("{pad}}} else {{"));
        out.push(format!("{pad}    {stmt};"));
        out.push(v[e].clone());
    }
    v.splice(i..=e + 2, out);
    Some(())
}
// A call may invalidate an earlier field load. To sink its refresh to the
// common success edge, prove the skipped-call path already read precisely
// that nonvolatile word, with no intervening store, call or base update.
// This is a C value equivalence, not an MMIO transformation.
fn stable_refresh(v: &[String], i: usize, k: usize, l: &str) -> Option<()> {
    let (name, mem) = l.trim().strip_suffix(';')?.split_once(" = ")?;
    let (base, off) = mem
        .strip_prefix("(*(unsigned long long *)(")?
        .strip_suffix("))")?
        .split_once(" + ")?;
    if !ident(name)
        || v.iter()
            .any(|s| s.contains("volatile") || s.contains("_Atomic"))
        || !ident(base)
        || base == name
        || off.parse::<u32>().is_err()
    {
        return None;
    }
    let start = (i.saturating_sub(5)..i)
        .rev()
        .find(|&p| depth(&v[p]) == depth(&v[i]) && v[p].trim() == l.trim())?;
    for (p, line) in v.iter().enumerate().take(k + 1).skip(start + 1) {
        let expr = if p == i || p == k {
            guard(line)?
        } else {
            let (lhs, r) = line.trim().strip_suffix(';')?.split_once(" = ")?;
            let x = lhs.strip_prefix("unsigned long long ").unwrap_or(lhs);
            if !ident(x) || x == base || x == name {
                return None;
            }
            r
        };
        if expr.contains([';', ',', '"', '\'', '{', '}', '/'])
            || (expr.contains('=') && p != i && p != k)
            || expr.contains(" = ")
            || expr.contains("+= ")
            || expr.contains("-= ")
            || expr.contains("++")
            || expr.contains("--")
            || expr
                .as_bytes()
                .windows(2)
                .any(|w| w[1] == b'(' && (w[0].is_ascii_alphanumeric() || w[0] == b'_'))
        {
            return None;
        }
    }
    Some(())
}
fn failure_edge(v: &mut Vec<String>, i: usize) -> Option<()> {
    let a = guard(&v[i])?;
    if a.contains(['"', ';']) {
        return None;
    }
    let e = end(v, i)?;
    let label = v.get(e + 1)?.strip_suffix(':')?;
    if !label.starts_with("loc_")
        || !ident(label)
        || v[e].trim() != "}"
        || v.iter().filter(|l| token(l, label)).count() != 2
    {
        return None;
    }
    let k = (i + 1..e).find(|&p| guard(&v[p]).is_some())?;
    let b = guard(&v[k])?;
    let j = end(v, k)?;
    if j >= e || v[j].trim() != "}" || j < k + 2 {
        return None;
    }
    let mut t = j - 1;
    let jump = format!(") goto {label};");
    let refresh = if v[t].ends_with(&jump) {
        None
    } else {
        stable_refresh(v, i, k, &v[t])?;
        t -= 1;
        Some(v[t + 1][4..].to_string())
    };
    let test = v[t].trim().strip_prefix("if (")?.strip_suffix(&jump)?;
    let (decl, expr) = setup(v, k + 1, t, test)?;
    let inner = format!("!(({b}) && ({expr}))");
    let (before, rhs) = setup(v, i + 1, k, &inner)?;
    if !before.is_empty() || rhs.len() + a.len() > 390 {
        return None;
    }
    let pad = " ".repeat(depth(&v[i]));
    let mut out: Vec<_> = decl.iter().map(|d| format!("{pad}{d}")).collect();
    out.push(format!("{pad}if (({a}) && ({rhs})) {{"));
    out.extend(refresh);
    v.remove(e + 1);
    v.splice(i..=j, out);
    Some(())
}
fn terminal_tail(v: &[String], e: usize) -> Option<&[String]> {
    let tail = v.get(e + 1..v.len().checked_sub(1)?)?;
    if tail.is_empty() || tail.len() > 7 {
        return None;
    }
    let (ret, setup) = tail.split_last()?;
    if !ret.starts_with("    return ")
        || !ret.ends_with(';')
        || ret.contains('{')
        || ret.contains('"')
    {
        return None;
    }
    for l in setup {
        let s = l.strip_prefix("    ")?.strip_suffix(';')?;
        let (name, rhs) = s.split_once(" = ").or_else(|| s.split_once(" += "))?;
        if !ident(name)
            || !(ident(rhs)
                || rhs.parse::<u32>().is_ok()
                || rhs.starts_with("(*(unsigned long long *)") && rhs.ends_with(')'))
        {
            return None;
        }
    }
    Some(tail)
}
fn header(v: &mut Vec<String>, i: usize) -> Option<()> {
    if v[i].trim() != "while (1) {" {
        return None;
    }
    let e = end(v, i)?;
    if e <= i + 2
        || v[e].trim() != "}"
        || !v[i + 2..e]
            .iter()
            .any(|l| l.contains("break;") || l.contains("continue;") || l.contains("return "))
    {
        return None;
    }
    let start = v[i + 1].trim().strip_prefix("if (")?;
    if start.contains('"') {
        return None;
    }
    let (test, ret) = if let Some(t) = start.strip_suffix(") break;") {
        (t, None)
    } else {
        if e != v.len() - 2 || depth(&v[i]) != 4 || v[i + 2..e].iter().any(|s| s.contains("break;"))
        {
            return None;
        }
        let (t, r) = start.split_once(") return ")?;
        if !r.ends_with(';') || r.contains(['"', '{']) {
            return None;
        }
        (t, Some(format!("    return {r}")))
    };
    if test.contains(';') {
        return None;
    }
    let head = format!("{}while (!({test})) {{", " ".repeat(depth(&v[i])));
    if let Some(r) = ret {
        v.insert(e + 1, r);
    }
    v.splice(i..=i + 1, [head]);
    Some(())
}

pub(super) fn recover(code: &str) -> String {
    if !code.is_ascii() || code.contains("uda_opaque") || code.contains("asm(") {
        return code.to_owned();
    }
    let has_jump = code.contains("goto ");
    let mut v: Vec<_> = code.lines().map(str::to_owned).collect();
    if v.len() < 3
        || v.len() > 1500
        || v.last().is_none_or(|x| x != "}")
        || code.contains("switch (")
    {
        return code.to_owned();
    }
    if !has_jump && v.iter().any(|s| s.ends_with(':')) {
        return code.to_owned();
    }
    for i in (1..v.len() - 1).rev() {
        if i >= v.len() {
            continue;
        }
        if has_jump {
            if failure_edge(&mut v, i).is_none() {
                fallback(&mut v, i);
            }
            continue;
        }
        if super::latches::rotate(&mut v, i).is_some() { continue; }
        header(&mut v, i);
        nested(&mut v, i);
        clamp(&mut v, i);
        exits(&mut v, i);
    }
    v.join("\n") + "\n"
}

#[cfg(test)]
mod tests;
