//! Final lowering for the generated C subset. Keep label targets and
//! simultaneous copies intact unless the independence checks below succeed.
use super::{control::indent, id};
use std::collections::BTreeSet;

fn uses(s: &str, n: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|x| x == n)
}
fn negate(s: &str) -> String {
    for (before, after) in [(" == 0", " != 0"), (" != 0", " == 0")] {
        if let Some(n) = s.strip_suffix(before)
            && id(n)
        {
            return format!("{n}{after}");
        }
    }
    format!("!({s})")
}

// Direct copies are legal only if no later RHS reads a destination which
// was just written. Evaluate cycles and expressions via the original temps.
fn copies(line: &str) -> Option<Vec<String>> {
    let body = line.trim().strip_prefix("{ ")?.strip_suffix(" }")?;
    let fields: Vec<_> = body.strip_suffix(';')?.split("; ").collect();
    if fields.len() < 4 || fields.len() % 2 != 0 {
        return None;
    }
    let (init, commit) = fields.split_at(fields.len() / 2);
    let mut destinations = BTreeSet::new();
    let mut out = vec![];
    let pad = " ".repeat(indent(line));
    for (i, (a, b)) in init.iter().zip(commit).enumerate() {
        let (n, value) = a
            .strip_prefix("__typeof__(")?
            .split_once(&format!(") uda_tmp{i} = "))?;
        // An offset from a scalar has the same dependency as its base.
        let base = value
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.split_once(" + "))
            .filter(|(base, k)| id(base) && k.parse::<u32>().is_ok())
            .map(|(base, _)| base);
        if !id(n)
            || !(id(value)
                || base.is_some()
                || value.parse::<u64>().is_ok()
                || value
                    .strip_prefix("0x")
                    .is_some_and(|s| u64::from_str_radix(s, 16).is_ok()))
            || *b != format!("{n} = uda_tmp{i}")
            || destinations.contains(base.unwrap_or(value))
            || !destinations.insert(n)
        {
            return None;
        }
        out.push(format!("{pad}{n} = {value};"));
    }
    Some(out)
}

fn counted(v: &mut Vec<String>, i: usize) -> Option<()> {
    if i == 0 || v[i].trim() != "do {" {
        return None;
    }
    let d = indent(&v[i]);
    let end = (i + 1..v.len()).find(|&j| indent(&v[j]) <= d)?;
    if end < i + 3 || indent(&v[end]) != d || indent(&v[i - 1]) != d || indent(&v[end - 1]) != d + 4
    {
        return None;
    }
    let (n, first) = v[i - 1].trim().strip_suffix(';')?.split_once(" = ")?;
    let start = first.parse::<u16>().ok()?;
    let cond = v[end]
        .trim()
        .strip_prefix("} while (")?
        .strip_suffix(");")?;
    let limit = cond
        .strip_prefix(&format!("{n} != "))?
        .parse::<u16>()
        .ok()?;
    let step = v[end - 1].trim().strip_suffix(';')?;
    let op = if start < limit { "+=" } else { "-=" };
    let delta = step
        .strip_prefix(&format!("{n} {op} "))?
        .parse::<u16>()
        .ok()?;
    if !id(n)
        || delta == 0
        || limit == start
        || start.abs_diff(limit) % delta != 0
        || !v[..i - 1].iter().any(|s| {
            s == &format!("    unsigned int {n};") || s == &format!("    unsigned long long {n};")
        })
        || v[i + 1..end - 1].iter().any(|s| {
            s.contains("continue;")
                || s.contains("break;")
                || s.contains(['{', '}'])
                || (uses(s, n)
                    && (s.trim().starts_with(&format!("{n} "))
                        || s.contains(&format!("&{n}"))
                        || s.contains(&format!("({n} = "))))
        })
    {
        return None;
    }
    let pad = " ".repeat(d);
    let header = format!("{pad}for ({n} = {start}; {cond}; {step}) {{");
    v.splice(end - 1..=end, [format!("{pad}}}")]);
    v.splice(i - 1..=i, [header]);
    Some(())
}

fn terminal_void(v: &mut Vec<String>) {
    if !v[0].starts_with("void ") || v.len() < 5 || v[v.len() - 2] != "    return;" {
        return;
    }
    let n = v.len();
    if let Some(test) = v[n - 4]
        .strip_prefix("    if (")
        .and_then(|s| s.strip_suffix(") return;"))
        && !test.contains([';', '"'])
        && indent(&v[n - 3]) == 4
        && v[n - 3].split_once('(').is_some_and(|(a, _)| id(a.trim()))
    {
        v[n - 4] = format!("    if ({}) {{", negate(test));
        v[n - 3].insert_str(0, "    ");
        v[n - 2] = "    }".into();
    } else {
        v.remove(n - 2);
    }
}

// A boolean join may have been split across several duplicate epilogues.
// Move the zero default above the guard only for an unaliased local. The
// other branch must overwrite it before any use.
fn boolean_join(v: &mut Vec<String>, i: usize) -> Option<()> {
    let d = indent(&v[i]);
    let test = v[i].trim().strip_prefix("if (")?.strip_suffix(") {")?;
    let mid = (i + 1..v.len()).find(|&j| indent(&v[j]) <= d)?;
    if v[mid].trim() != "} else {" || mid < i + 3 || mid > i + 8 {
        return None;
    }
    let end = (mid + 1..v.len()).find(|&j| indent(&v[j]) <= d)?;
    if v[end].trim() != "}" || end - mid < mid - i || indent(&v[end]) != d {
        return None;
    }
    let name = v[i + 1].trim().strip_suffix(" = 0;")?;
    if !id(name)
        || uses(test, name)
        || v[mid - 1].trim() != format!("return {name} & 1;")
        || !v[..i].iter().any(|l| {
            l == &format!("    unsigned int {name};")
                || l == &format!("    unsigned long long {name};")
        })
        || v.iter().any(|l| l.contains(&format!("&{name}")))
    {
        return None;
    }
    let tail = &v[i + 2..mid];
    let k = end - tail.len();
    if &v[k..end] != tail
        || !v[k - 1].trim_start().starts_with(&format!("{name} = "))
        || uses(v[k - 1].split_once(" = ")?.1, name)
        || v[mid + 1..k - 1]
            .iter()
            .any(|l| uses(l, name) || l.contains(['{', '}']))
        || tail[..tail.len() - 1].iter().any(|l| {
            !l.trim().starts_with("unsigned long long loaded")
                || v[..i]
                    .iter()
                    .chain(&v[end + 1..])
                    .any(|x| uses(x, l.split_whitespace().nth(3).unwrap_or("")))
        })
    {
        return None;
    }
    let pad = " ".repeat(d);
    let mut out = vec![
        format!("{pad}{name} = 0;"),
        format!("{pad}if ({}) {{", negate(test)),
    ];
    out.extend_from_slice(&v[mid + 1..k]);
    out.push(format!("{pad}}}"));
    out.extend(tail.iter().map(|l| format!("{pad}{}", l.trim())));
    v.splice(i..=end, out);
    Some(())
}

// Finish with a common expression on both arms when only the value of a
// single register differs. Keep the branch when either arm has effects.
fn select(v: &mut Vec<String>, i: usize) -> Option<()> {
    if i + 5 >= v.len() || v[i + 2].trim() != "} else {" || v[i + 4].trim() != "}" {
        return None;
    }
    let test = v[i].trim().strip_prefix("if (")?.strip_suffix(") {")?;
    let (a, x) = v[i + 1].trim().strip_suffix(';')?.split_once(" = ")?;
    let (b, y) = v[i + 3].trim().strip_suffix(';')?.split_once(" = ")?;
    let (dest, source) = v[i + 5].trim().strip_suffix(';')?.split_once(" = ")?;
    if !id(a)
        || a != b
        || a != source
        || !id(dest)
        || x.len() + y.len() + test.len() > 124
        || !v.iter().any(|s| s == &format!("    unsigned int {a};"))
        || !v.iter().any(|s| s == &format!("    unsigned int {dest};"))
        || [x, y].iter().any(|s| {
            s.contains(['"', '?', ';', '*', '/', '[', ','])
                || s.contains(" = ")
                || s.contains("++")
                || s.contains("--")
                || s.contains("_call")
        })
        || !x.contains(" >> ")
        || !y.contains(" >> ")
    {
        return None;
    }
    let pad = " ".repeat(indent(&v[i]));
    let line = format!("{pad}{a} = ({test}) ? {x} : {y};");
    v.splice(i..=i + 4, [line]);
    Some(())
}

pub(super) fn finish(code: &str) -> String {
    let mut v = vec![];
    for l in code.lines() {
        if let Some(lines) = copies(l) {
            v.extend(lines)
        } else {
            v.push(l.to_owned())
        }
    }
    if v.len() > 2
        && v.len() < 1600
        && !v
            .iter()
            .any(|l| l.contains("goto ") || l.ends_with(':') || l.contains("uda_opaque"))
    {
        terminal_void(&mut v);
        for i in (1..v.len()).rev() {
            if i >= v.len() {
                continue;
            }
            counted(&mut v, i);
            if i >= v.len() {
                continue;
            }
            boolean_join(&mut v, i);
            select(&mut v, i);
        }
    }
    v.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fmt::Write, fs, process::Command};

    #[test]
    fn parallel_cycle_is_not_linearized() {
        let s = "    { __typeof__(x) uda_tmp0 = y; __typeof__(y) uda_tmp1 = x; x = uda_tmp0; y = uda_tmp1; }";
        assert!(copies(s).is_none());
        assert!(copies(&s.replace("uda_tmp1 = x", "uda_tmp1 = (x + 4)")).is_none());
        let offset = s.replace("uda_tmp1 = x", "uda_tmp1 = (z + 4)");
        assert_eq!(copies(&offset).unwrap(), ["    x = y;", "    y = (z + 4);"]);
        let straight = s.replace("uda_tmp1 = x", "uda_tmp1 = 2");
        assert_eq!(copies(&straight).unwrap(), ["    x = y;", "    y = 2;"]);
    }
    #[test]
    fn continue_and_zero_trip_exclude_rotation() {
        let s = "void f(void) {\n    unsigned int i;\n    i = 0;\n    do {\n        consume(i);\n        i += 1;\n    } while (i != 8);\n}\n";
        assert!(finish(s).contains("for (i = 0; i != 8; i += 1)"));
        for bad in [
            s.replace("consume(i);", "if (i) continue;"),
            s.replace("!= 8", "!= 0"),
            s.replace("+= 1", "+= 3"),
        ] {
            assert_eq!(finish(&bad), bad)
        }
    }
    #[test]
    fn generated_c_preserves_paths_and_effects() {
        let tests = [
            (
                "    unsigned int i;\n    i = 8;\n    do {\n        r ^= mark(x + i);\n        i -= 1;\n    } while (i != 0);\n    return r;",
                "for (",
            ),
            (
                "    if (x == 0) {\n        r = 0;\n        return r & 1;\n    } else {\n        r = mark(x);\n        return r & 1;\n    }",
                "if (x != 0)",
            ),
            (
                "    if (x & 4) goto loc_12;\n    r = mark(x);\nloc_12:\n    return r;",
                "if (!(",
            ),
            (
                "    r = (x & 15) + 1;\nloc_c:\n    mark(r);\n    r -= 1;\n    if (r) goto loc_c;\n    return r;",
                "do {",
            ),
            (
                "    r = x & 31;\nloc_2:\n    if (r == 0) return mark(x);\n    r -= 1;\n    goto loc_2;",
                "while (r != 0) {",
            ),
            (
                "    while (x) {\n        if (x & 1) goto loc_4;\n        x >>= 1;\n    }\nloc_4:\n    return mark(x);",
                "break;",
            ),
            (
                "    unsigned int a;\n    if (x & 2) {\n        a = x >> 1;\n    } else {\n        a = ((x >> 1) ^ 63);\n    }\n    r = a;\n    return r;",
                " ? ",
            ),
            (
                "    if ((mark(x) == 1) || (mark(x + 1) == 2)) return 0;\n    return 1;",
                "return !(",
            ),
            (
                "    unsigned int saved;\n    saved = mark(x);\n    if (x == 0) {\n        r = saved;\n    } else {\n        r = mark(x + 1);\n    }\n    return r;",
                "if (x != 0)",
            ),
            (
                "    if (mark(x) == 5) {\n    } else {\n        r = mark(x + 1);\n    }\n    return r;",
                "if (!(",
            ),
            (
                "    extern signed int check(unsigned);\n    if (x < 7) return 0;\n    if (x != 23) {\n        signed int a = check(x); /* 0x42 */\n        if (a != 0) return 0;\n    }\n    return 7;",
                "&& (check(x) != 0)",
            ),
        ];
        let mut code = String::from(
            "#include <stdbool.h>\nstatic unsigned trace; static unsigned mark(unsigned n){trace=trace*17+n;return n^3;}\nint check(unsigned x){return (int)(mark(x)&7);}\n",
        );
        let mut main = String::from("int main(void){for(unsigned i=0;i<65536;i++){unsigned x,y,t;");
        for (k, (body, needle)) in tests.iter().enumerate() {
            let before =
                format!("unsigned f(unsigned x) {{\n    unsigned int r;\n    r = 0;\n{body}\n}}\n");
            let after = super::super::layout::format(&super::super::predicates::recover(&finish(
                &crate::structure::local_edges::recover(before.clone()),
            )));
            assert!(after.contains(needle), "{after}");
            code.push_str(&before.replacen(" f(", &format!(" before{k}("), 1));
            code.push_str(&after.replacen(" f(", &format!(" after{k}("), 1));
            writeln!(
                main,
                "trace=0;x=before{k}(i);t=trace;trace=0;y=after{k}(i);if(x!=y||t!=trace)return {};",
                k + 1
            )
            .unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let c = dir.path().join("rewrite.c");
        let exe = dir.path().join("run");
        fs::write(&c, code + &main + "}return 0;}").unwrap();
        for opt in ["-O0", "-O2"] {
            assert!(
                Command::new("cc")
                    .arg(opt)
                    .arg(&c)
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
