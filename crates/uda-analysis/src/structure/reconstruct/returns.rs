use super::*;
// Collapse identical return edges after a final conditional update.
pub(super) fn shared_result(v: &mut Vec<String>, i: usize) -> Option<()> {
    let (test, r) = returned(&v[i])?;
    let d = indent(&v[i]);
    let end = (i + 1..v.len().min(i + 10))
        .find(|&j| indent(&v[j]) <= d && v[j].trim().starts_with("return "))?;
    if end == i + 1
        || indent(&v[end]) != d
        || v[end].trim() != format!("return {r};")
        || v[i + 1..end].iter().any(|l| {
            indent(l) != d
                || !l.trim().starts_with("(*")
                || !l.contains(" = ")
                || !l.ends_with(';')
                || !simple(l.trim_end_matches(';'))
        })
    {
        return None;
    }
    let pad = " ".repeat(d);
    v[i] = format!("{pad}if ({}) {{", opposite(test));
    for l in &mut v[i + 1..end] {
        l.insert_str(0, "    ");
    }
    v.insert(end, format!("{pad}}}"));
    Some(())
}

// Reconstruct the nullable result of a chain of field accesses. The
// outer null edge must bypass the second load. Keep the pointer type
// on each alternative, even when the ABI transports it as a word.
pub(super) fn nullable(v: &mut Vec<String>) -> Option<()> {
    let header = v.first()?;
    if v.last()? != "}" {
        return None;
    }
    let ty = [
        "bits64",
        "ptr<bits64>",
        "unsigned long long *",
        "unsigned int *",
        "unsigned char *",
        "unsigned long long",
    ]
    .into_iter()
    .find(|ty| header.starts_with(&format!("{ty} ")) && !header[ty.len() + 1..].starts_with('*'))?;
    let native = matches!(ty, "bits64" | "ptr<bits64>");
    let cast = format!("({ty})");
    let null = format!("{cast}0");
    let load = |s: &str, p: &str| {
        simple(s)
            && (if native {
                s.starts_with("load64(")
            } else {
                s.starts_with("(*(unsigned long long *)")
            })
            && s.ends_with(')')
            && uses(s, p)
    };
    let end = v.len() - 1;
    let i = end.checked_sub(5)?;
    let tail = &v[i..end];
    if let Some(ptr) = guard(&tail[0]).and_then(|t| t.strip_suffix(" != 0"))
        && id(ptr)
        && indent(&tail[0]) == 4
        && tail[3] == "    }"
        && tail[4] == "    return 0;"
        && let Some(rhs) = tail[1]
            .strip_prefix(&format!("        {ptr} = "))
            .and_then(|s| s.strip_suffix(';'))
        && load(rhs, ptr)
        && let Some((test, val)) = returned(&tail[2])
        && indent(&tail[2]) == 8
        && test == format!("{ptr} != 0")
        && load(val, ptr)
        && (native || ty == "unsigned long long")
    {
        if native {
            v.splice(
                i..end,
                [
                    format!("    if ({ptr} == 0) return 0;"),
                    format!("    {ptr} = {rhs};"),
                    format!("    if ({ptr} == 0) return 0;"),
                    format!("    return {val};"),
                ],
            );
            return Some(());
        }
        let lines = [
            format!("    if ({ptr} == 0) return 0;"),
            format!("    {ptr} = {rhs};"),
            format!("    return {ptr} != 0 ? {val} : {null};"),
        ];
        v.splice(i..end, lines);
        return Some(());
    }

    if native {
        return None;
    }
    let [a, b, c, d] = &tail[1..] else {
        return None;
    };
    if [a, b, c, d].iter().any(|s| indent(s) != 4) {
        return None;
    }
    let (test, zero) = returned(a)?;
    let ptr = test.strip_suffix(" == 0")?;
    if !id(ptr) || !(zero == null || zero == format!("{cast}{ptr}") || zero == "0") {
        return None;
    }
    let (dst, source) = b.trim().strip_suffix(';')?.split_once(" = ")?;
    let base = dst.strip_prefix("unsigned long long ").unwrap_or(dst);
    if !id(base) || !load(source, ptr) {
        return None;
    }
    let raw = d.trim().strip_prefix("return ")?.strip_suffix(';')?;
    let result = if ty.ends_with('*') {
        raw.strip_prefix(&cast)?
    } else {
        raw
    };
    if let Some((cond, z)) = returned(c)
        && (z == null || z == "0")
        && cond == format!("{base} == 0")
        && load(result, base)
    {
        let convert = if ty.ends_with('*') { cast.as_str() } else { "" };
        let line = format!("    return {base} != 0 ? {convert}{result} : {null};");
        v.splice(end - 2..end, [line]);
        return Some(());
    }
    let (field, rhs) = c
        .trim()
        .strip_prefix("unsigned long long ")?
        .strip_suffix(';')?
        .split_once(" = ")?;
    if !id(field)
        || !load(rhs, base)
        || (result != format!("(({field} == 0) ? 0 : {base})")
            && result != format!("(({field} != 0) ? {base} : 0)")
            && result != format!("(({field} == 0) ? {field} : {base})"))
    {
        return None;
    }
    v[end - 1] = format!("    return {field} != 0 ? {cast}{base} : {null};");
    Some(())
}

// A saved status that survives an optional success-only call is
// necessarily zero on the fallthrough. Eliminate the redundant save.
pub(super) fn status_guard(v: &mut Vec<String>) -> Option<()> {
    let end = v.len().checked_sub(1)?;
    if v[end] != "}" {
        return None;
    }
    let i = end.checked_sub(5)?;
    let [copy, head, call, close, ret] = &v[i..end] else {
        return None;
    };
    let src = guard(head)?.strip_suffix(" == 0")?;
    let ty = if v[0].starts_with("bits32 ") {
        "bits32"
    } else {
        "unsigned int"
    };
    let dst = ret.strip_prefix("    return ")?.strip_suffix(';')?;
    let effect = call.strip_prefix("        ")?;
    if !id(src)
        || !id(dst)
        || src == dst
        || !id(effect.split_once('(')?.0)
        || !effect.contains(");")
        || effect.contains(['{', '}'])
        || indent(head) != 4
        || close != "    }"
        || copy != &format!("    {dst} = {src};")
        || !v[0].starts_with(&format!("{ty} "))
        || !v
            .get(i.checked_sub(1)?)?
            .starts_with(&format!("    {ty} {src} = "))
        || v.iter().filter(|l| uses(l, dst)).count() != 3
    {
        return None;
    }
    let decl = v[..i]
        .iter()
        .position(|l| l == &format!("    {ty} {dst};"))?;
    let out = [
        format!("    if ({src} != 0) return {src};"),
        format!("    {effect}"),
        "    return 0;".into(),
    ];
    v.splice(i..end, out);
    v.remove(decl);
    Some(())
}
