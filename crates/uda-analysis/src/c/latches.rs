//! Rotate an exit test followed by register copies into a post-tested
//! loop. The copies belong to the backedge only. Seed their sources from
//! the preheader and copy at the next iteration's entry. This leaves the
//! exit values unchanged, even when the destination remains live.
use super::branches::{depth, end, ident, token};

fn copy(line: &str) -> Option<(&str, &str)> {
    let (x, y) = line.trim().strip_suffix(';')?.split_once(" = ")?;
    (ident(x) && ident(y) && x != y).then_some((x, y))
}
fn local<'a>(v: &'a [String], name: &str) -> Option<&'a str> {
    let mut found = None;
    for l in v {
        if let Some((ty, n)) = l.trim().strip_suffix(';').and_then(|s| s.rsplit_once(' '))
            && n == name
            && matches!(
                ty,
                "unsigned int" | "unsigned long long" | "signed int" | "signed long long"
            )
        {
            if found.is_some() || depth(l) != 4 {
                return None;
            }
            found = Some(ty);
        }
    }
    found
}
pub(super) fn rotate(v: &mut Vec<String>, i: usize) -> Option<()> {
    if v[i] != "    while (1) {" {
        return None;
    }
    let e = end(v, i)?;
    if v[e] != "    }" || e < i + 3 || e - i > 96 {
        return None;
    }
    let j = (i + 1..e).rev().find(|&k| v[k].ends_with(") break;"))?;
    let test = v[j]
        .strip_prefix("        if (")?
        .strip_suffix(") break;")?;
    if test.contains([';', '"', '{', '}']) || j == i + 1 {
        return None;
    }
    let body = &v[i + 1..j];
    if body.iter().any(|l| {
        depth(l) != 8
            || l.contains("continue;")
            || l.contains("break;")
            || l.contains("return ")
            || l.contains(['{', '}', '"'])
            || l.contains("goto ")
            || l.ends_with(':')
            || !l.ends_with(';') && !l.ends_with("*/")
    }) {
        return None;
    }
    let mut names = std::collections::BTreeSet::new();
    let mut seed = vec![];
    for line in &v[j + 1..e] {
        let (dst, src) = copy(line)?;
        if !names.insert(dst)
            || !names.insert(src)
            || names.len() > 6
            || local(&v[..i], dst)? != local(&v[..i], src)?
        {
            return None;
        }
        // The prior value of src is dead. The first reference must be a
        // definite independent assignment, not a read/update or an alias.
        let first = body.iter().find(|s| token(s, src))?;
        let rhs = first.trim().strip_prefix(&format!("{src} = "))?;
        if token(rhs, src)
            || rhs.contains(" = ")
            || v.iter()
                .any(|l| l.contains(&format!("&{src}")) || l.contains(&format!("&{dst}")))
        {
            return None;
        }
        if !v[..i]
            .iter()
            .rev()
            .take(4)
            .any(|s| s.starts_with(&format!("    {dst} = ")))
        {
            return None;
        }
        seed.push(format!("    {src} = {dst};"));
    }
    // A declaration inside the loop is not visible at the closing test.
    if body
        .iter()
        .any(|l| super::branches::declaration(l).is_some())
    {
        return None;
    }
    if seed.is_empty() {
        return None;
    }
    let mut out = seed;
    out.push("    do {".into());
    out.extend_from_slice(&v[j + 1..e]);
    out.extend_from_slice(body);
    out.push(format!("    }} while (!({test}));"));
    v.splice(i..=e, out);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};
    const BODY: &str = "unsigned sample(unsigned input, unsigned *trace) {
    unsigned int current;
    unsigned int next;
    unsigned int count;
    unsigned int incremented;
    current = input;
    count = 0;
    while (1) {
        next = current >> 1;
        incremented = count + 1;
        *trace = *trace * 31 + current;
        if (next == 0) break;
        current = next;
        count = incremented;
    }
    return current + count * 4 + incremented * 64 + next;
}";
    fn run(code: &str) -> Option<String> {
        let mut v: Vec<_> = code.lines().map(str::to_owned).collect();
        let i = v.iter().position(|s| s.contains("while (1)"))?;
        rotate(&mut v, i)?;
        Some(v.join("\n"))
    }
    #[test]
    fn no_speculation_or_cyclic_updates() {
        for bad in [
            BODY.replace("next = current >> 1", "next = next >> 1"),
            BODY.replace(
                "next = current >> 1",
                "next = current >> 1;\n        if (next) continue",
            ),
            BODY.replace("count = incremented", "count = current"),
            BODY.replace("unsigned int next;", "unsigned long long next;"),
            BODY.replace("next = current >> 1", "next = read(&current)"),
            BODY.replace("next = current >> 1", "if (current) next = current >> 1"),
        ] {
            assert!(run(&bad).is_none(), "{bad}");
        }
    }
    #[test]
    fn post_test_keeps_last_iteration_values() {
        let after = run(BODY).unwrap();
        assert!(after.contains("do {") && !after.contains("break;"));
        let dir = std::env::temp_dir().join(format!("uda-latch-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let src = format!("{}\n{}\n", BODY, after.replace("sample", "rotated"))
            + "int main(void){for(unsigned i=0;i<65536;++i){unsigned a=0,b=0; unsigned x=sample(i,&a); unsigned y=rotated(i,&b); if(x!=y||a!=b)return 1;}return 0;}";
        fs::write(dir.join("check.c"), src).unwrap();
        for opt in ["-O0", "-O2"] {
            assert!(
                Command::new("clang")
                    .current_dir(&dir)
                    .args([
                        opt,
                        "-std=gnu11",
                        "-fsanitize=undefined",
                        "-fno-sanitize-recover=all",
                        "check.c",
                        "-o",
                        "check"
                    ])
                    .status()
                    .unwrap()
                    .success()
            );
            assert!(Command::new(dir.join("check")).status().unwrap().success());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
