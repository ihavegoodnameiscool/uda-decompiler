//! Late reductions for complete, single-entry regions. The producer can
//! emit terminal edges as either a compact guard or a braced statement.
//! Keep conditions lazy and reject any rewrite that changes local binding.
mod bounds;
mod interval;
mod loops;
use loops::{induction, loop_region, rotated};
mod joins;
use joins::{default_arm, fp_update, local, null_load, sink_spill};
mod returns;
use returns::{nullable, shared_result, status_guard};

fn indent(s: &str) -> usize {
    s.len() - s.trim_start().len()
}
fn id(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn uses(s: &str, n: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|w| w == n)
}
fn simple(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 320
        && !s.contains([';', '"', '\'', '{', '}', '\n'])
        && !s.contains("/*")
        && !s.contains("//")
}
fn opposite(c: &str) -> String {
    for (a, b) in [(" == 0", " != 0"), (" != 0", " == 0")] {
        if let Some(n) = c.strip_suffix(a)
            && id(n)
        {
            return format!("{n}{b}");
        }
    }
    if let Some(t) = c.strip_prefix("!(").and_then(|t| t.strip_suffix(')')) {
        let mut level = 0i32;
        if t.bytes().all(|b| {
            level += i32::from(b == b'(') - i32::from(b == b')');
            level >= 0
        }) && level == 0
        {
            return t.into();
        }
    }
    format!("!({c})")
}
fn close(v: &[String], i: usize) -> Option<usize> {
    let d = indent(v.get(i)?);
    (i + 1..v.len())
        .find(|&j| indent(&v[j]) <= d)
        .filter(|&j| indent(&v[j]) == d && v[j].trim() == "}")
}
fn guard(l: &str) -> Option<&str> {
    l.trim()
        .strip_prefix("if (")?
        .strip_suffix(") {")
        .filter(|s| simple(s))
}
fn returned(l: &str) -> Option<(&str, &str)> {
    let (c, r) = l
        .trim()
        .strip_prefix("if (")?
        .strip_suffix(';')?
        .rsplit_once(") return ")?;
    (simple(c) && simple(r)).then_some((c, r))
}
// A sparse dispatch may be emitted as a series of disjoint tests.
// Require a stable integral selector and fully terminating arms.
fn dispatch(v: &mut Vec<String>, i: usize) -> Option<()> {
    if indent(&v[i]) != 4 || v.last()?.as_str() != "}" {
        return None;
    }
    let (test, _) = returned(&v[i])?;
    let (selector, _) = test.split_once(" == ")?;
    if !id(selector)
        || !v[..i].iter().any(|l| {
            [
                "unsigned long long",
                "unsigned int",
                "signed int",
                "bits64",
                "bits32",
                "unsigned char",
            ]
            .iter()
            .any(|ty| {
                l.strip_prefix(&format!("    {ty} {selector}"))
                    .is_some_and(|r| r == ";" || r.starts_with(" = "))
            })
        })
    {
        return None;
    }
    let prefix = format!("{selector} == ");
    let mut out = vec![format!("    switch ({selector}) {{")];
    let mut cases = Vec::new();
    let mut j = i;
    while indent(v.get(j)?) == 4 {
        let (cond, body, next) = if let Some((cond, r)) = returned(&v[j]) {
            (cond, vec![format!("            return {r};")], j + 1)
        } else if let Some(cond) = guard(&v[j]) {
            if !cond.starts_with(&prefix) {
                break;
            }
            let end = close(v, j)?;
            let body = &v[j + 1..end];
            if body.len() > 16
                || !body.last()?.starts_with("        return ")
                || body
                    .iter()
                    .any(|s| indent(s) != 8 || s.contains(['{', '}']) || s.ends_with(':'))
            {
                return None;
            }
            (
                cond,
                body.iter().map(|s| format!("    {s}")).collect(),
                end + 1,
            )
        } else {
            break;
        };
        let Some(k) = cond.strip_prefix(&prefix) else {
            break;
        };
        let key = k.parse::<u8>().ok()?;
        if key > 127 || key.to_string() != k || cases.contains(&key) {
            return None;
        }
        cases.push(key);
        out.push(format!("        case {key}: {{"));
        out.extend(body);
        out.push("        }".into());
        j = next;
    }
    let fallback = &v[j..v.len() - 1];
    if cases.len() < 2
        || fallback.len() > 12
        || !fallback.last()?.starts_with("    return ")
        || fallback
            .iter()
            .any(|s| indent(s) != 4 || s.contains(['{', '}']) || s.ends_with(':'))
    {
        return None;
    }
    out.push("        default: {".into());
    out.extend(fallback.iter().map(|s| format!("        {s}")));
    out.push("        }".into());
    out.push("    }".into());
    v.splice(i..v.len() - 1, out);
    Some(())
}

fn intervals(code: String) -> String {
    if !code.contains("} else {")
        && !code.contains("} while (0);")
        && !code.contains("} while (false);")
    {
        return code;
    }
    let mut v = code.lines().map(str::to_owned).collect();
    interval::recover(&mut v);
    v.join("\n") + "\n"
}
pub(crate) fn recover(code: &str) -> String {
    intervals(reduce(code, true))
}
pub(super) fn pseudocode(code: String) -> String {
    if !code.contains("if (") && !code.contains("memcpy(") {
        return code;
    }
    let text = reduce(&code, false);
    if text.contains("} while (false);") && !text.contains("goto ") {
        // The native listing is also the input to the C lowerer. It
        // cannot carry anonymous C scopes or declarations in a guard.
        let mut lines: Vec<_> = text.lines().map(str::to_owned).collect();
        interval::native(&mut lines);
        return lines.join("\n") + "\n";
    }
    text
}
fn reduce(code: &str, c: bool) -> String {
    if code.len() > 180000
        || !code.is_ascii()
        || (!code.contains("if (") && !code.contains("arm_fpcc") && !code.contains("memcpy("))
        || code.contains("goto ")
        || code.contains("switch (")
    {
        return code.into();
    }
    let mut v: Vec<_> = code.lines().map(String::from).collect();
    if !c {
        bounds::recover(&mut v);
    }
    status_guard(&mut v);
    nullable(&mut v);
    {
        for i in 1..v.len() {
            if dispatch(&mut v, i).is_some() {
                break;
            }
        }
    }
    let mut i = v.len();
    while i > 1 {
        i -= 1;
        if i >= v.len() {
            continue;
        }
        if loop_region(&mut v, i).is_some() {
            i = i.saturating_sub(1);
            continue;
        }
        if !v[i].trim_start().starts_with("if (") {
            if c {
                fp_update(&mut v, i);
            }
            continue;
        }
        if rotated(&mut v, i).is_some() {
            continue;
        }
        if !c {
            continue;
        }
        if induction(&mut v, i).is_some() {
            break;
        }
        sink_spill(&mut v, i);
        if default_arm(&mut v, i).is_some() {
            continue;
        }
        if null_load(&mut v, i).is_some() {
            continue;
        }
        shared_result(&mut v, i);
    }
    v.join("\n") + "\n"
}

#[cfg(test)]
mod tests;
