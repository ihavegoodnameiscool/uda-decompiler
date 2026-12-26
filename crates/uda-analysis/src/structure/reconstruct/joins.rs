use super::*;
// When one arm of a diamond provides a null default and the other
// reads through the tested pointer, keep the dereference conditional.
pub(super) fn null_load(v: &mut Vec<String>, i: usize) -> Option<()> {
    let d = indent(&v[i]);
    let pad = " ".repeat(d);
    if let Some(test) = guard(&v[i])
        && let [a, mid, b, end] = v.get(i + 1..i + 5)?
        && mid.trim() == "} else {"
        && end.trim() == "}"
        && indent(end) == d
        && indent(mid) == d
        && indent(a) == d + 4
        && indent(b) == d + 4
    {
        let (lhs, x) = a.trim().strip_suffix(';')?.split_once(" = ")?;
        let (other, y) = b.trim().strip_suffix(';')?.split_once(" = ")?;
        let (loaded, ptr) = if x == "0" {
            (y, test.strip_suffix(" == 0")?)
        } else if y == "0" {
            (x, test.strip_suffix(" != 0")?)
        } else {
            return None;
        };
        if lhs == other
            && id(lhs)
            && id(ptr)
            && simple(loaded)
            && uses(loaded, ptr)
            && loaded.starts_with("(*(unsigned ")
            && loaded.ends_with(')')
        {
            let line = format!("{pad}{lhs} = ({ptr} != 0) ? {loaded} : 0;");
            v.splice(i..i + 5, [line]);
            return Some(());
        }
    }
    None
}

// A compiler-generated diamond sometimes just initializes an output
// and overrides it on one arm. Only speculate initialized, pure defaults. The other
// path must overwrite it unconditionally before any possible use.
fn word_input(v: &[String], i: usize, name: &str) -> bool {
    if !id(name) {
        return false;
    }
    // Parameters and unmodified word-size copies of parameters are
    // initialized even on a path that did not previously read them.
    let mut source = name;
    let mut prefix = &v[1..i];
    if let Some(k) = prefix.iter().position(|l| {
        l.starts_with(&format!(
            "    unsigned long long {name} = (unsigned long long)"
        ))
    }) {
        let Some(n) = prefix[k]
            .split_once(" = (unsigned long long)")
            .and_then(|(_, r)| r.strip_suffix(';'))
        else {
            return false;
        };
        if !id(n) || !uses(&v[0], n) {
            return false;
        }
        source = n;
        prefix = &prefix[k + 1..];
    }
    uses(&v[0], source)
        && (source != name
            || v[0]
                .split(['(', ',', ')'])
                .any(|s| s.trim() == format!("unsigned long long {name}")))
        && !prefix.iter().any(|l| {
            uses(l, name)
                && (l.trim_start().starts_with(&format!("{name} "))
                    || l.contains(&format!("({name} = "))
                    || l.contains(&format!("&{name}")))
        })
}

pub(super) fn default_arm(v: &mut Vec<String>, i: usize) -> Option<()> {
    let test = guard(&v[i])?;
    let d = indent(&v[i]);
    let mid = (i + 1..v.len().min(i + 64)).find(|&j| indent(&v[j]) <= d)?;
    if indent(&v[mid]) != d || v[mid].trim() != "} else {" {
        return None;
    }
    let end = close(v, mid)?;
    if end - i > 64
        || !v[i + 1..mid].iter().chain(&v[mid + 1..end]).all(|s| {
            indent(s) == d + 4
                && !s.contains(['{', '}'])
                && !s.trim_start().starts_with("if (")
                && !s.contains("return ")
                && !s.ends_with(':')
                && !s.contains("break;")
                && !s.contains("continue;")
        })
    {
        return None;
    }
    let left = &v[i + 1..mid];
    let right = &v[mid + 1..end];
    let plan = |defaults: &[String], body: &[String]| -> Option<Vec<String>> {
        if !(1..=4).contains(&defaults.len()) || body.len() < defaults.len() {
            return None;
        }
        let mut names = Vec::new();
        for line in defaults {
            let (n, x) = line.trim().strip_suffix(';')?.split_once(" = ")?;
            if !id(n) || uses(test, n) || names.contains(&n) || !local(v, i, n) {
                return None;
            }
            if x != "0" {
                let src = if let Some((base, offset)) = x
                    .strip_prefix('(')
                    .and_then(|s| s.strip_suffix(')'))
                    .and_then(|s| s.split_once(" + "))
                {
                    offset.parse::<u32>().ok()?;
                    base
                } else {
                    x
                };
                if !word_input(v, i, src) {
                    return None;
                }
            }
            names.push(n);
        }
        let (prefix, writes) = body.split_at(body.len() - defaults.len());
        if prefix.iter().any(|s| names.iter().any(|n| uses(s, n))) {
            return None;
        }
        for (line, n) in writes.iter().zip(&names) {
            let rhs = line.trim().strip_prefix(&format!("{n} = "))?;
            if names.iter().any(|n| uses(rhs, n)) {
                return None;
            }
        }
        Some(defaults.iter().map(|l| l[4..].to_string()).collect())
    };
    let (mut lines, body, cond) = if let Some(lines) = plan(left, right) {
        (lines, right, opposite(test))
    } else {
        (plan(right, left)?, left, test.to_string())
    };
    let pad = " ".repeat(d);
    lines.push(format!("{pad}if ({cond}) {{"));
    lines.extend_from_slice(body);
    lines.push(format!("{pad}}}"));
    v.splice(i..=end, lines);
    Some(())
}
pub(super) fn local(v: &[String], i: usize, n: &str) -> bool {
    v[..i].iter().any(|s| {
        [
            "unsigned long long",
            "unsigned int",
            "signed int",
            "unsigned char",
            "_Bool",
            "signed long long",
        ]
        .iter()
        .any(|ty| s == &format!("    {ty} {n};"))
    }) && !v.iter().any(|s| {
        s.contains('&')
            && uses(s, n)
            && (s.contains(&format!("&{n}")) || s.contains(&format!("& {n}")) || s.contains("&("))
    })
}
// Floating point select where the original value is unchanged except
// on one edge. Keep the narrowing write even on the unchanged edge,
// unless the definition already cleared the high vector lanes.
pub(super) fn fp_update(v: &mut Vec<String>, i: usize) -> Option<()> {
    let (dst, r) = v[i].trim().split_once(" = (")?;
    let (test, rest) = r.strip_suffix(");")?.split_once(" ? ")?;
    let (a, b) = rest.split_once(" : ")?;
    let reg = |s: &str| s.strip_prefix('v').is_some_and(|n| n.parse::<u8>().is_ok());
    let mask = test
        .strip_prefix("(arm_fpcc & ")?
        .strip_suffix(") != 0")?
        .parse::<u8>()
        .ok()?;
    if !reg(dst) || !matches!(mask, 2 | 13) {
        return None;
    }
    let d = indent(&v[i]);
    let pad = " ".repeat(d);
    for ty in ["unsigned int", "unsigned long long"] {
        let cast = format!("(({ty})(");
        let Some(x) = a.strip_prefix(&cast).and_then(|s| s.strip_suffix("))")) else {
            continue;
        };
        let y = b.strip_prefix(&cast)?.strip_suffix("))")?;
        if !reg(x) || !reg(y) || x == y {
            return None;
        }
        let (base, change, cond) = if dst == y {
            (b, a, test.to_string())
        } else {
            (a, b, format!("(arm_fpcc & {mask}) == 0"))
        };
        let name = if dst == y { y } else { x };
        let prior = v[..i]
            .iter()
            .rev()
            .take_while(|s| indent(s) == d && !s.contains("goto ") && !s.ends_with(':'))
            .find(|s| s.trim_start().starts_with(&format!("{name} = ")))?;
        let mut lines = Vec::new();
        let narrowed = prior
            .trim()
            .strip_prefix(&format!("{name} = {cast}"))
            .and_then(|r| r.strip_suffix("));"))
            .is_some_and(|inner| {
                let mut depth = 0i32;
                inner.bytes().all(|b| {
                    depth += i32::from(b == b'(') - i32::from(b == b')');
                    depth >= 0
                }) && depth == 0
                    && !inner.contains(['"', '\''])
            });
        if name != dst || !narrowed {
            lines.push(format!("{pad}{dst} = {base};"));
        }
        lines.extend([
            format!("{pad}if ({cond}) {{"),
            format!("{pad}    {dst} = {change};"),
            format!("{pad}}}"),
        ]);
        v.splice(i..=i, lines);
        return Some(());
    }
    None
}

// Factor a stack spill paired with the same phi copy on both edges.
// No expression is speculated. The private word copy feeding the
// store cannot be observed via the spill location.
pub(super) fn sink_spill(v: &mut Vec<String>, i: usize) -> Option<()> {
    let [first, zero, def, mid, load, store, copy, end] = v.get(i..i + 8)? else {
        return None;
    };
    let d = indent(first);
    guard(first)?;
    if mid.trim() != "} else {"
        || end.trim() != "}"
        || indent(end) != d
        || indent(mid) != d
        || [zero, def, load, store, copy]
            .iter()
            .any(|l| indent(l) != d + 4)
    {
        return None;
    }
    let dest = zero.trim().strip_suffix(" = 0;")?;
    let offset = dest
        .strip_prefix("(*(unsigned long long *)(unsigned long long)((frame + ")?
        .strip_suffix(")))")?;
    offset.parse::<u32>().ok()?;
    let n = def.trim().strip_suffix(" = 0;")?;
    let (x, rhs) = load.trim().strip_suffix(';')?.split_once(" = ")?;
    if !id(n)
        || !id(x)
        || n == x
        || !simple(rhs)
        || !rhs.starts_with("(*(unsigned long long *)")
        || store.trim() != format!("{dest} = {x};")
        || copy.trim() != format!("{n} = {x};")
        || ![n, x].iter().all(|a| {
            v[..i]
                .iter()
                .any(|s| s == &format!("    unsigned long long {a};"))
        })
        || v.iter()
            .any(|s| s.contains('&') && (uses(s, n) || uses(s, x)))
    {
        return None;
    }
    let pad = " ".repeat(d);
    let out = [
        first.clone(),
        def.clone(),
        mid.clone(),
        load.clone(),
        copy.clone(),
        end.clone(),
        format!("{pad}{dest} = {n};"),
    ];
    v.splice(i..i + 8, out);
    Some(())
}
