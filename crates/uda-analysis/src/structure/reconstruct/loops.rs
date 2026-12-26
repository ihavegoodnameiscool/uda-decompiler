use super::*;
fn mentions_binding(l: &str, expr: &str) -> bool {
    let lhs = l.trim().split([';', '[', '=']).next().unwrap_or("").trim();
    let mut it = lhs.split_whitespace();
    let Some(ty) = it.next() else { return false };
    if !matches!(
        ty,
        "unsigned"
            | "signed"
            | "float"
            | "double"
            | "char"
            | "void"
            | "_Bool"
            | "bool"
            | "let"
            | "struct"
            | "union"
    ) && !["bits", "ptr", "u", "i", "f"]
        .iter()
        .any(|t| ty.starts_with(t))
    {
        return false;
    }
    it.next_back()
        .is_some_and(|n| uses(expr, n.trim_start_matches('*')))
}
pub(super) fn loop_region(v: &mut Vec<String>, i: usize) -> Option<()> {
    if !matches!(v.get(i)?.trim(), "while (1) {" | "while (true) {") {
        return None;
    }
    let end = close(v, i)?;
    let d = indent(&v[i]);
    let pad = " ".repeat(d);
    let inner = &v[i + 1..end];
    if inner.len() < 2
        || inner.len() > 420
        || inner.iter().any(|l| {
            indent(l) < d + 4 || l.ends_with(':') || l.contains("goto ") || l.contains("continue;")
        })
    {
        return None;
    }
    let last = inner.last()?;
    if indent(last) != d + 4 {
        return None;
    }
    // The preheader and latch take identical exits. All other exits
    // stay inside the loop. A continue would skip the original latch.
    if i > 0
        && let Some((test, value)) = returned(last)
        && last.trim() == v[i - 1].trim()
        && indent(&v[i - 1]) == d
        && !inner
            .iter()
            .any(|l| l.contains("break;") || mentions_binding(l, last))
    {
        let head = format!("{pad}while ({}) {{", opposite(test));
        let tail = format!("{pad}return {value};");
        v.splice(end - 1..=end, [format!("{pad}}}"), tail]);
        v.splice(i - 1..=i, [head]);
        return Some(());
    }
    // A next-pointer copy on a latch can be committed before the
    // zero test only when that register is dead on the exit edge.
    if i > 0
        && let Some(test) = guard(&v[i - 1])
        && indent(&v[i - 1]) + 4 == d
        && let Some(ptr) = test.strip_suffix(" != 0").filter(|p| id(p))
        && let Some(next) = last
            .trim()
            .strip_prefix(&format!("{ptr} = "))
            .and_then(|s| s.strip_suffix(';'))
            .filter(|n| id(n))
        && next != ptr
        && v[end - 2].trim() == format!("if ({next} == 0) break;")
        && indent(&v[end - 2]) == d + 4
        && v.get(end + 1)?.trim() == "}"
        && indent(&v[end + 1]) + 4 == d
        && !v[end + 2..].iter().any(|l| uses(l, ptr))
        && d == 8
        && !v.iter().any(|l| l.contains(&format!("&{ptr}")))
        && ["unsigned long long", "unsigned int", "bits64", "bits32"]
            .iter()
            .any(|t| {
                [ptr, next]
                    .iter()
                    .all(|n| v[..i - 1].iter().any(|l| l == &format!("    {t} {n};")))
            })
        && !inner
            .iter()
            .any(|l| mentions_binding(l, ptr) || mentions_binding(l, next))
    {
        let head = format!("    while ({test}) {{");
        v.remove(end);
        v.remove(end - 2);
        for l in &mut v[i + 1..end - 1] {
            l.drain(..4);
        }
        v.splice(i - 1..=i, [head]);
        return Some(());
    }
    // A unique header return in a terminal loop is its normal
    // fallthrough. An internal break must not inherit that return.
    if d == 4
        && end + 2 == v.len()
        && !inner.iter().any(|l| l.contains("break;"))
        && let Some((test, value)) = returned(&inner[0])
        && indent(&inner[0]) == 8
    {
        let head = format!("    while ({}) {{", opposite(test));
        let tail = format!("    return {value};");
        v.insert(end + 1, tail);
        v.splice(i..=i + 1, [head]);
        return Some(());
    }
    None
}

// Recover an entry guard paired with the latch in a rotated loop.
// A continue in a do loop and a continue in a while loop both reach
// this same predicate. A break still reaches the common return.
pub(super) fn rotated(v: &mut Vec<String>, i: usize) -> Option<()> {
    let (test, val) = returned(&v[i])?;
    let d = indent(&v[i]);
    if v.get(i + 1)?.trim() != "do {" || indent(&v[i + 1]) != d {
        return None;
    }
    let j = (i + 2..v.len()).find(|&k| indent(&v[k]) <= d)?;
    let latch = v[j].trim().strip_prefix("} while (")?.strip_suffix(");")?;
    if indent(&v[j]) != d
        || indent(v.get(j + 1)?) != d
        || v[j + 1].trim() != format!("return {val};")
        || !simple(latch)
        || !(opposite(test) == latch || opposite(latch) == test)
    {
        return None;
    }
    let pad = " ".repeat(d);
    let line = format!("{pad}while ({latch}) {{");
    v[j] = format!("{pad}}}");
    v.splice(i..=i + 1, [line]);
    Some(())
}

// A shifted induction variable can be tested via the old value or
// the new value. For an unsigned word, (word >> k) != 0 is the same
// test as word > (2^k - 1). Commit the final zero only if the old
// value is dead. The accumulation still runs once per nonzero word.
pub(super) fn induction(v: &mut Vec<String>, i: usize) -> Option<()> {
    let (test, sum) = returned(&v[i])?;
    let word = test.strip_suffix(" == 0")?;
    if !id(word) || !id(sum) || word == sum || indent(&v[i]) != 4 || v.last()? != "}" {
        return None;
    }
    let mut j = i + 1;
    let mut old = word;
    if let Some(copy) = v
        .get(j)?
        .strip_prefix("    ")
        .and_then(|s| s.strip_suffix(&format!(" = {word};")))
        .filter(|n| id(n))
    {
        old = copy;
        j += 1;
    }
    if j + 5 != v.len() || v[j + 2] != "    }" || v[j + 3] != format!("    return {sum};") {
        return None;
    }
    let next = v[j + 1]
        .strip_prefix(&format!("        {old} = "))?
        .strip_suffix(';')?;
    if !id(next) || next == old || next == sum || old == sum || !(old == word || next == word) {
        return None;
    }
    let h = v[j].strip_prefix("    while (")?.strip_suffix(") {")?;
    let (a, rest) = h.split_once(", ")?;
    let (b, cond) = rest.split_once(", ")?;
    let (update, shift) = if a.starts_with(&format!("({sum} += ")) {
        (a, b)
    } else {
        (b, a)
    };
    let delta = update
        .strip_prefix(&format!("({sum} += "))?
        .strip_suffix(')')?
        .parse::<u32>()
        .ok()?;
    let k = shift
        .strip_prefix(&format!("({next} = {word} >> "))?
        .strip_suffix(')')?
        .parse::<u32>()
        .ok()?;
    if !(1..64).contains(&k)
        || delta == 0
        || ![old, next].iter().all(|n| {
            v[..i]
                .iter()
                .any(|s| s == &format!("    unsigned long long {n};"))
                && local(v, i, n)
        })
        || !local(v, i, sum)
        || !(cond == format!("!(!({old} > {}))", (1u64 << k) - 1)
            || cond == format!("!(((unsigned long long)(({old} >> {k}))) == 0)")
            || cond == format!("{next} != 0"))
    {
        return None;
    }
    let spare = if old == word { next } else { old };
    let decl = v[..i]
        .iter()
        .position(|s| s == &format!("    unsigned long long {spare};"))?;
    if v[..i].iter().filter(|l| uses(l, spare)).count() != 1 {
        return None;
    }
    let out = [
        format!("    while ({word} != 0) {{"),
        format!("        {sum} += {delta};"),
        format!("        {word} >>= {k};"),
        "    }".to_string(),
    ];
    v.splice(i..j + 3, out);
    v.remove(decl);
    Some(())
}
