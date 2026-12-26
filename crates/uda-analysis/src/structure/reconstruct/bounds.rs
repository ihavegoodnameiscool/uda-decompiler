//! Unsigned buffer lengths. A range check gates the subtraction and
//! a second comparison limits the amount copied. Never speculate a
//! load, or skip a zero-length call present on the original path.
use super::*;

fn limit<'a>(expr: &'a str, remaining: &str) -> Option<&'a str> {
    let (comparison, values) = expr
        .strip_prefix("((")?
        .strip_suffix(')')?
        .split_once(") ? ")?;
    let (a, b) = values.split_once(" : ")?;
    if !id(a) || !id(b) || a == b || ![a, b].contains(&remaining) {
        return None;
    }
    if ["<", "<="]
        .iter()
        .any(|op| comparison == format!("{a} {op} {b}"))
        || [">", ">="]
            .iter()
            .any(|op| comparison == format!("{b} {op} {a}"))
    {
        return Some(if a == remaining { b } else { a });
    }
    None
}
fn difference(line: &str) -> Option<(&str, &str, &str)> {
    let (temp, rhs) = line
        .trim()
        .strip_prefix("u64 ")?
        .strip_suffix(';')?
        .split_once(" = ")?;
    let (end, start) = rhs.split_once(" - ")?;
    (id(temp) && id(start) && id(end) && start != end).then_some((temp, end, start))
}
fn unsigned_argument(v: &[String], name: &str) -> bool {
    v[0].split(['(', ',', ')'])
        .any(|s| s.trim() == format!("u64 {name}"))
}
fn clamp(dst: &str, base: &str, offset: &str, max: &str, pad: &str) -> Vec<String> {
    vec![
        format!("{pad}{dst} = {base} - {offset};"),
        format!("{pad}if ({dst} > {max}) {{"),
        format!("{pad}    {dst} = {max};"),
        format!("{pad}}}"),
    ]
}
fn bounded(v: &mut Vec<String>, i: usize) -> Option<()> {
    let (temp, end, start) = difference(&v[i])?;
    let (dst, select) = v.get(i + 1)?.trim().strip_suffix(';')?.split_once(" = ")?;
    let declared = dst.strip_prefix("u64 ");
    let n = declared.unwrap_or(dst);
    if !id(n)
        || [temp, start, end].contains(&n)
        || v.iter().any(|l| l.contains('&') && uses(l, n))
        || v.iter().filter(|l| uses(l, temp)).count() != 2
    {
        return None;
    }
    let min = |e| limit(e, temp).filter(|&cap| unsigned_argument(v, cap) && cap != n);
    let copy = |s: &str| s.trim_start().starts_with("memcpy(") && s.contains(&format!(", {n});"));
    // count = in_range ? min(remaining, capacity) : 0
    if let Some(inner) = select
        .strip_prefix(&format!("(({end} > {start}) ? "))
        .and_then(|s| s.strip_suffix(" : 0)"))
        && declared.is_some()
        && indent(&v[i]) == 4
        && indent(&v[i + 1]) == 4
        && unsigned_argument(v, start)
        && v[..i]
            .iter()
            .any(|l| l.starts_with(&format!("    u64 {end} = ")))
        && copy(v.get(i + 2)?)
    {
        let mut out = vec![
            format!("    u64 {n} = 0;"),
            format!("    if ({end} > {start}) {{"),
        ];
        out.extend(clamp(n, end, start, min(inner)?, "        "));
        out.push("    }".to_string());
        v.splice(i..i + 2, out);
        return Some(());
    }
    let cap = min(select)?;
    if declared.is_some() && indent(&v[i]) == 4 && indent(&v[i + 1]) == 4 && copy(v.get(i + 2)?) {
        let mut out = clamp(n, end, start, cap, "    ");
        out[0] = format!("    u64 {}", out[0].trim());
        v.splice(i..i + 2, out);
        return Some(());
    }
    if i < 3
        || !v[..i - 3].iter().any(|l| l == &format!("    u64 {n};"))
        || indent(&v[i]) != 8
        || indent(&v[i + 1]) != 8
        || v[i - 1] != "    } else {"
        || v[i - 2] != format!("        {n} = 0;")
        || indent(&v[i - 3]) != 4
    {
        return None;
    }
    let cond = guard(&v[i - 3])?;
    if cond == format!("{start} >= {end}") && v.get(i + 2)? == "    }" && copy(v.get(i + 3)?) {
        let mut out = vec![
            format!("    {n} = 0;"),
            format!("    if ({start} < {end}) {{"),
        ];
        out.extend(clamp(n, end, start, cap, "        "));
        v.splice(i - 3..i + 2, out);
        return Some(());
    }
    // The empty path writes the output count and returns immediately.
    // Keep the copy and cursor update on the nonempty path.
    let [call, advance, close, store, ret, last] = &v[i + 2..] else {
        return None;
    };
    let output = store
        .strip_prefix("    store64(")?
        .strip_suffix(&format!(", {n});"))?;
    if !id(output)
        || output == n
        || !copy(call)
        || indent(call) != 8
        || !advance.starts_with("        store")
        || !advance.ends_with(");")
        || last != "}"
        || close != "    }"
        || ret
            .strip_prefix("    return ")?
            .strip_suffix(';')?
            .parse::<u32>()
            .is_err()
        || (cond != format!("{start} == {end}") && cond != format!("{end} == {start}"))
    {
        return None;
    }
    let mut out = vec![
        format!("        store64({output}, 0);"),
        format!("    {ret}"),
        close.clone(),
    ];
    out.extend(clamp(n, end, start, cap, "    "));
    out.push(call[4..].to_string());
    out.push(advance[4..].to_string());
    v.splice(i - 2..i + 5, out);
    Some(())
}
pub(super) fn recover(v: &mut Vec<String>) {
    if v.iter().any(|l| l.contains("memcpy(")) {
        for i in (1..v.len()).rev() {
            if bounded(v, i).is_some() {
                break;
            }
        }
    }
}
