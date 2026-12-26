//! Single-entry blocks whose breaks share one continuation. Work before
//! wrapping long lines so a conditional transfer is always one statement.
use super::*;

fn scoped(s: &str) -> bool {
    let t = s.trim_start();
    [
        "unsigned ",
        "signed ",
        "float ",
        "double ",
        "char ",
        "_Bool ",
        "void ",
        "let ",
        "ptr",
        "bits",
        "bool ",
        "struct ",
    ]
    .iter()
    .any(|k| t.starts_with(k))
        || t.split_once(' ').is_some_and(|(k, rest)| {
            id(k) && rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        })
}
fn stop(l: &str) -> bool {
    l.trim() == "break;" || l.trim() == "continue;"
}
fn test(l: &str) -> Option<&str> {
    let t = l.trim().strip_prefix("if (")?;
    t.strip_suffix(") break;")
        .or_else(|| t.strip_suffix(") continue;"))
}
fn transfer(l: &str) -> bool {
    stop(l) || test(l).is_some()
}
fn unsafe_line(s: &str) -> bool {
    s.contains("goto ")
        || s.trim_end().ends_with(':')
        || s.contains("switch (")
        || s.contains("asm(")
        || s.contains("/*") && !s.trim_end().ends_with("*/")
}

// Consume an exit at the current depth. A preceding group of tests
// may skip the same remainder. Their order and laziness must be kept.
fn sequence(lines: &[String], d: usize, fuel: u8) -> Option<Vec<String>> {
    if !lines.iter().any(|s| transfer(s)) {
        return Some(lines.to_vec());
    }
    if fuel == 0 {
        return None;
    }
    let pad = " ".repeat(d);
    let mut out = vec![];
    let mut i = 0;
    while i < lines.len() {
        let s = &lines[i];
        if indent(s) != d {
            return None;
        }
        if stop(s) {
            return (i + 1 == lines.len()).then_some(out);
        }
        let mut guards = Vec::new();
        while let Some(l) = lines.get(i).filter(|l| indent(l) == d) {
            if let Some(t) = test(l) {
                guards.push(opposite(t));
                i += 1;
            } else if lines
                .get(i + 1)
                .is_some_and(|l| stop(l) && indent(l) == d + 4)
                && lines
                    .get(i + 2)
                    .is_some_and(|l| l.trim() == "}" && indent(l) == d)
                && let Some(t) = guard(l)
            {
                guards.push(opposite(t));
                i += 3;
            } else {
                break;
            }
        }
        if !guards.is_empty() {
            if i == lines.len() || guards.len() > 8 {
                return None;
            }
            let rest = sequence(&lines[i..], d, fuel - 1)?;
            let expr = guards
                .into_iter()
                .map(|g| format!("({g})"))
                .collect::<Vec<_>>()
                .join(" && ");
            out.push(format!("{pad}if ({expr}) {{"));
            out.extend(rest.iter().map(|l| format!("    {l}")));
            out.push(format!("{pad}}}"));
            return Some(out);
        }
        if s.ends_with(" {") {
            let j = (i + 1..lines.len()).find(|&j| indent(&lines[j]) <= d)?;
            if lines[j].trim() != "}" || indent(&lines[j]) != d {
                return None;
            }
            if lines[i + 1..j].iter().any(|l| transfer(l)) {
                if !s.trim_start().starts_with("if (") {
                    return None;
                }
                if j + 1 == lines.len() {
                    out.push(s.clone());
                    out.extend(sequence(&lines[i + 1..j], d + 4, fuel - 1)?);
                    out.push(lines[j].clone());
                } else if j > i + 1 && stop(&lines[j - 1]) && indent(&lines[j - 1]) == d + 4 {
                    out.push(s.clone());
                    out.extend(sequence(&lines[i + 1..j - 1], d + 4, fuel - 1)?);
                    out.push(format!("{pad}}} else {{"));
                    out.extend(
                        sequence(&lines[j + 1..], d, fuel - 1)?
                            .iter()
                            .map(|l| format!("    {l}")),
                    );
                    out.push(format!("{pad}}}"));
                    return Some(out);
                } else {
                    return None;
                }
            } else {
                out.extend_from_slice(&lines[i..=j]);
            }
            i = j + 1;
        } else {
            out.push(s.clone());
            i += 1;
        }
    }
    Some(out)
}

fn region(v: &mut Vec<String>, i: usize) -> Option<()> {
    let d = indent(&v[i]);
    let end = (i + 1..v.len()).find(|&j| indent(&v[j]) <= d)?;
    if !matches!(v[end].trim(), "} while (0);" | "} while (false);")
        || indent(&v[end]) != d
        || end - i > 320
    {
        return None;
    }
    let body = &v[i + 1..end];
    if body.is_empty()
        || body.iter().any(|l| {
            l.contains("switch (")
                || l.contains("asm(")
                || indent(l) < d + 4
                || l.trim() == "do {"
                || l.trim_start().starts_with("while (")
                || l.trim_start().starts_with("for (")
                || (l.contains("break;") || l.contains("continue;")) && !transfer(l)
                || l.contains('"')
                || l.contains('\'')
        })
    {
        return None;
    }
    if d == 4
        && body.iter().any(|s| transfer(s))
        && (body.iter().any(|l| unsafe_line(l)) || end + 2 < v.len())
    {
        if terminal(v, i, end).is_some() {
            return Some(());
        }
    }
    let body = &v[i + 1..end];
    if body.iter().any(|l| unsafe_line(l)) {
        return None;
    }
    let mut out = if let Some(rest) = sequence(body, d + 4, 5) {
        rest
    } else {
        // A terminal return can stand in for each edge to the join only
        // when its binding is unchanged throughout the interval.
        let ret = v.get(end + 1)?;
        let r = ret.trim().strip_prefix("return ")?.strip_suffix(';')?;
        if indent(ret) != d
            || !id(r) && r.parse::<u32>().is_err()
            || body.iter().any(|s| scoped(s) && uses(s, r))
        {
            return None;
        }
        body.iter()
            .map(|s| {
                if transfer(s) {
                    let prefix = s
                        .strip_suffix("break;")
                        .or_else(|| s.strip_suffix("continue;"))
                        .unwrap();
                    format!("{prefix}{}", ret.trim())
                } else {
                    s.clone()
                }
            })
            .collect()
    };
    if out.iter().any(|s| indent(s) == d + 4 && scoped(s)) {
        out.insert(0, format!("{}{{", " ".repeat(d)));
        out.push(format!("{}}}", " ".repeat(d)));
    } else {
        for l in &mut out {
            *l = l.strip_prefix("    ")?.to_owned();
        }
    }
    v.splice(i..=end, out);
    Some(())
}

pub(super) fn recover(v: &mut Vec<String>) {
    if v.len() > 2000 {
        return;
    }
    if v.iter().any(|l| l.contains("goto loc_")) {
        for i in (1..v.len()).rev() {
            if i < v.len() && v[i].trim_start().starts_with("if (") {
                gate(v, i);
            }
        }
    }
    if ladder(v).is_none() {
        bypass(v);
    }
    for i in (1..v.len()).rev() {
        if v[i].trim() == "do {" {
            region(v, i);
        }
    }
}

// A short return continuation can be copied to an exit. Limit this to
// straight-line copies, register restores and literal stack adjustments.
// Never evaluate a call twice or capture a declaration in another arm.
fn tail(v: &[String], start: usize) -> Option<&[String]> {
    let t = v.get(start..v.len().checked_sub(1)?)?;
    if t.is_empty() || t.len() > 6 || v.last()?.trim() != "}" {
        return None;
    }
    let (ret, setup) = t.split_last()?;
    let value = ret.strip_prefix("    return ")?.strip_suffix(';')?;
    if !id(value)
        && !(value.starts_with("(unsigned ") && value.split_once(')').is_some_and(|(_, x)| id(x)))
    {
        return None;
    }
    for l in setup {
        let s = l.strip_prefix("    ")?.strip_suffix(';')?;
        let (left, right) = s.split_once(" = ").or_else(|| s.split_once(" += "))?;
        let n = left.strip_prefix("unsigned long long ").unwrap_or(left);
        if !id(n)
            || !simple(right)
            || !(id(right)
                || right.parse::<u64>().is_ok()
                || right.starts_with("(*(unsigned long long *)")
                || right.starts_with("(*(unsigned int *)")
                || right
                    .split_once(" + ")
                    .is_some_and(|(a, b)| id(a) && b.parse::<u32>().is_ok()))
        {
            return None;
        }
    }
    Some(t)
}
fn captures(lines: &[String], t: &[String]) -> bool {
    lines.iter().any(|s| {
        let part = s.trim().split([';', '=']).next().unwrap_or("").trim();
        let Some((_, name)) = part.rsplit_once(' ') else {
            return false;
        };
        scoped(s) && t.iter().any(|l| uses(l, name.trim_start_matches('*')))
    })
}
fn terminal(v: &mut Vec<String>, i: usize, end: usize) -> Option<()> {
    let t = tail(v, end + 1)?;
    let body = &v[i + 1..end];
    if captures(body, t)
        || body.iter().filter(|l| transfer(l)).count() * t.len() > 15
        || body
            .iter()
            .any(|l| l.contains("case ") || l.contains("default:"))
    {
        return None;
    }
    let mut out = vec![];
    let mut changed = false;
    for line in body {
        let l = line.strip_prefix("    ")?;
        if !transfer(l) {
            out.push(l.to_owned());
            continue;
        }
        changed = true;
        let pad = " ".repeat(indent(l));
        if let Some(cond) = test(l) {
            out.push(format!("{pad}if ({cond}) {{"));
            out.extend(t.iter().map(|a| format!("{pad}{a}")));
            out.push(format!("{pad}}}"));
        } else if t.iter().any(|a| a.starts_with("    unsigned ")) {
            // A later label can rejoin the original epilogue in this
            // very scope. Give copied restore declarations their own block.
            out.push(format!("{pad}{{"));
            out.extend(t.iter().map(|a| format!("{pad}{a}")));
            out.push(format!("{pad}}}"));
        } else {
            out.extend(t.iter().map(|a| format!("{pad}{}", &a[4..])));
        }
    }
    if !changed {
        return None;
    }
    // Split a final return diamond after a shared failure label.
    if out.last()?.trim() == "}"
        && let Some(m) = out.iter().rposition(|s| s == "    } else {")
        && out.len() - m <= 6
        && let Some(h) = (0..m).rev().find(|&k| indent(&out[k]) <= 4)
        && h > 0
        && out[h - 1].trim().ends_with(':')
        && guard(&out[h]).is_some()
        && out[h + 1..m]
            .iter()
            .all(|l| indent(l) == 8 && !scoped(l) && l.ends_with(';'))
        && out[m + 1..out.len() - 1]
            .iter()
            .all(|l| indent(l) == 8 && (l.ends_with(';') || l.ends_with(" */")) && !scoped(l))
    {
        out.pop();
        for l in &mut out[m + 1..] {
            *l = l[4..].to_owned()
        }
        out.splice(
            m..=m,
            t.iter()
                .map(|l| format!("    {l}"))
                .chain(std::iter::once("    }".into())),
        );
    }
    if body.iter().any(|l| indent(l) == 8 && scoped(l)) {
        out = std::iter::once("    {".to_string())
            .chain(out.into_iter().map(|l| format!("    {l}")))
            .chain(std::iter::once("    }".to_string()))
            .collect();
    }
    v.splice(i..=end, out);
    Some(())
}

// A small alternative to a deeply nested success path can return first.
// Keep both assignment conversions and the shared cleanup intact.
fn ladder(v: &mut Vec<String>) -> Option<()> {
    if v.iter()
        .any(|l| l.contains("goto ") || l.ends_with(':') || l.contains("switch ("))
    {
        return None;
    }
    let mid = v.iter().rposition(|l| l == "    } else {")?;
    let end = (mid + 1..v.len()).find(|&k| indent(&v[k]) <= 4)?;
    if v[end] != "    }" || !(2..=4).contains(&(end - mid)) {
        return None;
    }
    let t = tail(v, end + 1)?;
    let i = (1..mid).rev().find(|&k| indent(&v[k]) <= 4)?;
    let cond = v[i].strip_prefix("    if (")?.strip_suffix(") {")?;
    let first = &v[i + 1..mid];
    let alt = &v[mid + 1..end];
    if first.len() < 6
        || !first.iter().any(|s| s.starts_with("        if ("))
        || cond.contains([';', '"'])
        || cond.is_empty()
        || cond.len() > 380
        || alt
            .iter()
            .any(|s| indent(s) != 8 || !s.ends_with(';') || scoped(s))
        || first.iter().any(|s| indent(s) < 8)
        || captures(first, t)
        || !first.last()?.contains(" = ") && !first.last()?.ends_with('}')
        || !alt.last()?.contains(" = ")
    {
        return None;
    }
    let mut out = vec![format!("    if (!({cond})) {{")];
    out.extend_from_slice(alt);
    out.extend(t.iter().map(|l| format!("    {l}")));
    out.push("    }".to_string());
    let mut flattened = first.to_vec();
    if flattened.last()?.trim() == "}"
        && let Some(k) = flattened.iter().rposition(|l| l == "        } else {")
        && flattened.len() - k <= 5
        && flattened[k + 1..flattened.len() - 1]
            .iter()
            .all(|l| indent(l) == 12 && l.ends_with(';') && !scoped(l))
        && let Some(j) = (0..k).rev().find(|&j| indent(&flattened[j]) == 8)
        && flattened[j].starts_with("        if (")
        && flattened[j].ends_with(") {")
        && flattened[j + 1..k].iter().all(|l| indent(l) >= 12)
    {
        let mut inner = vec![format!(
            "        if (!({})) {{",
            &flattened[j][12..flattened[j].len() - 3]
        )];
        inner.extend_from_slice(&flattened[k + 1..flattened.len() - 1]);
        inner.extend(t.iter().map(|l| format!("        {l}")));
        inner.push("        }".into());
        inner.push("        {".into());
        inner.extend_from_slice(&flattened[j + 1..k]);
        inner.push("        }".into());
        flattened.splice(j.., inner);
    }
    let first = &flattened;
    if first.iter().any(|l| indent(l) == 8 && scoped(l)) {
        out.push("    {".into());
        out.extend_from_slice(first);
        out.push("    }".into());
    } else {
        out.extend(first.iter().map(|l| l[4..].to_owned()));
    }
    v.splice(i..=end, out);
    Some(())
}

fn bypass(v: &mut Vec<String>) -> Option<()> {
    if v.iter().any(|s| unsafe_line(s)) {
        return None;
    }
    let end = v.iter().rposition(|l| l == "    }")?;
    let t = tail(v, end + 1)?;
    let i = (1..end).rev().find(|&k| indent(&v[k]) <= 4)?;
    let cond = guard(&v[i])?;
    let body = &v[i + 1..end];
    let name = t.last()?.strip_prefix("    return ")?.strip_suffix(';')?;
    if !id(name)
        || t.len() < 2
        || body.len() < 10
        || !body.last()?.trim().starts_with(&format!("{name} = "))
        || !body.iter().any(|l| l.starts_with("        if ("))
        || !uses(cond, name)
        || captures(body, t)
    {
        return None;
    }
    let mut out = vec![format!("    if ({}) {{", opposite(cond))];
    out.extend(t.iter().map(|l| format!("    {l}")));
    out.push("    }".into());
    out.push("    {".into());
    v.splice(i..=i, out);
    Some(())
}

// If the inner branch performs a check only on one path, keep the
// setup on that edge. Only simple writes to existing locals qualify.
fn lazy(lines: &[String], predicate: &str) -> Option<String> {
    if lines.len() > 7 {
        return None;
    }
    let mut terms = vec![];
    for l in lines {
        let (stmt, comment) = l.trim().split_once(';')?;
        if !comment.is_empty()
            && !(comment.starts_with(" /* 0x")
                && comment.ends_with(" */")
                && !comment[..comment.len() - 3].contains("*/"))
        {
            return None;
        }
        let (dst, rhs) = stmt.split_once(" = ")?;
        if !id(dst) || !simple(rhs) || rhs.contains(" = ") {
            return None;
        }
        terms.push(format!("({stmt}){comment}"));
    }
    terms.push(format!("({predicate})"));
    Some(format!("({})", terms.join(", ")))
}
fn gate(v: &mut Vec<String>, i: usize) -> Option<()> {
    let c = guard(&v[i])?;
    let end = close(v, i)?;
    if end <= i + 1 || v[end - 1].trim() != "break;" {
        return None;
    }
    let label = v.get(end + 1)?.trim().strip_suffix(':')?;
    if !label.starts_with("loc_") || !id(label) || v.iter().filter(|l| uses(l, label)).count() != 2
    {
        return None;
    }
    let j = (i + 1..end).find(|&k| guard(&v[k]).is_some())?;
    let check = guard(&v[j])?;
    let k = close(v, j)?;
    if k + 1 >= end
        || k <= j + 1
        || indent(&v[j]) != indent(&v[i]) + 4
        || v[i + 1..end].iter().any(|l| l.ends_with(':'))
    {
        return None;
    }
    let bad = v[k - 1]
        .trim()
        .strip_prefix("if (")?
        .strip_suffix(&format!(") goto {label};"))?;
    if !simple(bad) {
        return None;
    }
    let skip = lazy(&v[i + 1..j], &opposite(check))?;
    let pass = lazy(&v[j + 1..k - 1], &opposite(bad))?;
    let cond = format!(
        "{}if (({c}) && ({skip} || {pass})) {{",
        " ".repeat(indent(&v[i]))
    );
    if cond.len() > 580 {
        return None;
    }
    v.remove(end + 1);
    v.splice(i..=k, [cond]);
    Some(())
}

pub(super) fn native(v: &mut Vec<String>) {
    if v.len() > 2000 {
        return;
    }
    for i in (1..v.len()).rev() {
        if v[i].trim() != "do {" {
            continue;
        }
        let d = indent(&v[i]);
        let Some(end) = (i + 1..v.len()).find(|&k| indent(&v[k]) <= d) else {
            continue;
        };
        if v[end].trim() != "} while (false);" || end - i > 100 {
            continue;
        }
        let body = &v[i + 1..end];
        if body.iter().any(|s| {
            scoped(s)
                || unsafe_line(s)
                || s.trim() == "do {"
                || s.trim_start().starts_with("while (")
                || s.contains(['"', '\''])
                || (s.contains("break;") || s.contains("continue;")) && !transfer(s)
        }) {
            continue;
        }
        if let Some(out) = sequence(body, d + 4, 4)
            && out.iter().all(|s| s.starts_with("    "))
        {
            v.splice(i..=end, out.into_iter().map(|s| s[4..].to_owned()));
        }
    }
}
