//! Distribute a small terminal continuation through structured branches.
//! Never cross an entry label, switch, live loop or rebinding of the tail.
use super::control::{indent, restore};
use super::id;

fn token(s: &str, n: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|x| x == n)
}

fn reload(l: &str) -> bool {
    let Some((lhs, rhs)) = l.trim().split_once(" = ") else {
        return false;
    };
    let Some(name) = lhs.strip_prefix("unsigned long long ") else {
        return false;
    };
    name.strip_prefix("loaded")
        .is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit()))
        && rhs.starts_with("(*(unsigned long long *)(unsigned long long)(")
        && (rhs.contains("stack_ptr") || rhs.contains("frame + ") || rhs.contains("entry_sp"))
        && !rhs.contains("/*")
        && rhs.ends_with(");")
}
// Fixed-register loads in a scalar epilogue often precede the frame
// teardown. They must execute exactly once per path and in the same order.
fn epilogue(line: &str) -> bool {
    let s = line.trim();
    if restore(s) || reload(s) {
        return true;
    }
    if s.strip_prefix("rsp += ")
        .and_then(|s| s.strip_suffix(';'))
        .is_some_and(|v| v.parse::<u32>().is_ok())
    {
        return true;
    }
    let Some((reg, rhs)) = s.split_once(" = ") else {
        return false;
    };
    if !matches!(
        reg,
        "rax" | "rbx" | "rcx" | "r12" | "r13" | "r14" | "r15" | "rdx"
    ) {
        return false;
    }
    rhs.ends_with(';')
        && !rhs.contains("/*")
        && !rhs.contains(" = ")
        && !rhs
            .as_bytes()
            .windows(2)
            .any(|p| p[1] == b'(' && (p[0].is_ascii_alphanumeric() || p[0] == b'_'))
        && (rhs.starts_with("(*(unsigned ")
            || rhs.starts_with("((unsigned ")
            || rhs.starts_with("((rax & -256)")
            || rhs.starts_with("var_"))
}
fn unsafe_region(lines: &[String], tail: &str) -> bool {
    lines.iter().any(|l|{
        let t=l.trim();
        t.ends_with(':') || t.contains("goto ") || t.starts_with("case ") ||
        t.contains("uda_indirect_jump") || t.starts_with("switch ") ||
        // A new declaration must not capture a name in the continuation.
        (["unsigned ","signed ","_Bool ","char ","void ","__typeof__","struct ","union "].iter().any(|p| t.starts_with(p)) &&
            t.split(['=',';','[']).next().and_then(|s|s.split_whitespace().last()).is_some_and(|n|token(tail,n)))
    })
}
fn block_start(lines: &[String], end: usize, d: usize) -> Option<(usize, Option<usize>)> {
    let mut mid = None;
    for i in (0..end).rev() {
        let l = &lines[i];
        if indent(l) > d {
            continue;
        }
        if indent(l) != d {
            return None;
        }
        if l.trim() == "} else {" && mid.is_none() {
            mid = Some(i);
            continue;
        }
        if l.trim().starts_with("if (") && l.ends_with(") {") || l.trim() == "do {" && mid.is_none()
        {
            return Some((i, mid));
        }
        return None;
    }
    None
}
fn copy_tail(tail: &[String], extra: usize) -> Vec<String> {
    let pad = " ".repeat(extra);
    tail.iter().map(|s| format!("{pad}{s}")).collect()
}
fn distribute(lines: &mut Vec<String>, ret: usize) -> bool {
    let d = indent(&lines[ret]);
    let Some(expr) = lines[ret]
        .trim()
        .strip_prefix("return ")
        .and_then(|s| s.strip_suffix(';'))
    else {
        return false;
    };
    if !id(expr) && !expr.strip_suffix(" & 1").is_some_and(id) {
        return false;
    }
    let Some(end) = (0..ret)
        .rev()
        .find(|&k| indent(&lines[k]) != d || !epilogue(&lines[k]))
    else {
        return false;
    };
    if indent(&lines[end]) != d
        || ret - end > 10
        || !matches!(lines[end].trim(), "}" | "} while (0);")
    {
        return false;
    }
    let Some((start, mid)) = block_start(lines, end, d) else {
        return false;
    };
    let tail = lines[end + 1..=ret].to_vec();
    let region = &lines[start + 1..end];
    if region.len() > 180 || unsafe_region(region, &tail.join(" ")) {
        return false;
    }
    if lines[end].trim() == "} while (0);" && lines[start].trim() == "do {" {
        // A break inside a nested loop belongs to that loop. A flattened
        // declaration must not collide with or hide another binding.
        for l in region.iter().filter(|l| indent(l) == d + 4) {
            let t = l.trim();
            if ["unsigned ", "signed ", "char ", "_Bool ", "void "]
                .iter()
                .any(|p| t.starts_with(p))
                && let Some(n) = t
                    .split(['=', ';', '['])
                    .next()
                    .and_then(|v| v.split_whitespace().last())
                && (lines[..start]
                    .iter()
                    .chain(lines[end + 1..].iter())
                    .any(|v| token(v, n))
                    || !id(n))
            {
                return false;
            }
        }
        let mut out = vec![];
        let mut loop_depth = None;
        let mut breaks = 0;
        for l in region {
            if indent(l) < d + 4 || !l.starts_with("    ") {
                return false;
            }
            let t = l.trim();
            if let Some(level) = loop_depth {
                if indent(l) == level && t.starts_with('}') {
                    loop_depth = None
                }
            } else if t.starts_with("while (") || t.starts_with("for (") || t == "do {" {
                if !t.ends_with('{') {
                    return false;
                }
                loop_depth = Some(indent(l))
            } else if t.contains("continue;") {
                return false;
            } else if t.contains("break;") {
                breaks += 1;
                let extra = indent(l) - d - 4;
                if t == "break;" {
                    if extra == 0 {
                        return false;
                    }
                    out.extend(copy_tail(&tail, extra));
                } else if let Some(test) = t
                    .strip_suffix(" break;")
                    .filter(|v| v.starts_with("if (") && v.ends_with(')'))
                {
                    let pad = " ".repeat(d + extra);
                    out.push(format!("{pad}{test} {{"));
                    out.extend(copy_tail(&tail, extra + 4));
                    out.push(format!("{pad}}}"));
                } else {
                    return false;
                }
                continue;
            }
            out.push(l[4..].to_owned());
        }
        if breaks == 0 || breaks * tail.len() > 20 || loop_depth.is_some() {
            return false;
        }
        lines.splice(start..=end, out);
        return true;
    }
    let Some(mid) = mid else { return false };
    if lines[end].trim() != "}" || mid <= start + 1 || mid + 1 >= end {
        return false;
    }
    // The result may have been assigned in a nested arm. Push the return
    // through each layer independently. Keep block scopes on both sides.
    if tail.len() == 1
        && !region
            .iter()
            .any(|l| token(l, expr.split_whitespace().next().unwrap()))
    {
        return false;
    }
    let exits = |l: &String| {
        l.trim().starts_with("return ") || matches!(l.trim(), "break;" | "continue;" | "return;")
    };
    if exits(&lines[mid - 1]) || exits(&lines[end - 1]) {
        return false;
    }
    let copy = copy_tail(&tail, 4);
    lines.drain(end + 1..=ret);
    lines.splice(end..end, copy.clone());
    lines.splice(mid..mid, copy);
    true
}

// Expose terminal status choices as guard returns. A ternary has an
// implicit common conversion, so only split same-type small integers.
fn status(lines: &mut Vec<String>, i: usize) {
    let l = &lines[i];
    let Some((prefix, expr)) = l.split_once("return (") else {
        return;
    };
    if prefix.trim().is_empty() && lines[..i].iter().any(|s| s.contains("return ")) {
        return;
    }
    if !prefix.trim().is_empty()
        && !(prefix.trim().starts_with("if (")
            && prefix.ends_with(") ")
            && !prefix.contains([';', '"', '{']))
    {
        return;
    }
    let Some((test, arms)) = expr.strip_suffix(");").and_then(|s| s.split_once(" ? ")) else {
        return;
    };
    let Some((yes, no)) = arms.split_once(" : ") else {
        return;
    };
    if test.contains(['?', ':', ';', '"'])
        || yes.parse::<i32>().is_err()
        || no.parse::<i32>().is_err()
    {
        return;
    }
    let pad = " ".repeat(indent(l));
    let out = if prefix.trim().is_empty() {
        vec![
            format!("{pad}if ({test}) return {yes};"),
            format!("{pad}return {no};"),
        ]
    } else {
        vec![
            format!("{prefix}{{"),
            format!("{pad}    if ({test}) return {yes};"),
            format!("{pad}    return {no};"),
            format!("{pad}}}"),
        ]
    };
    lines.splice(i..=i, out);
}

pub(super) fn simplify(lines: &mut Vec<String>) {
    if lines.len() > 2400 || lines.iter().any(|l| l.contains("asm goto")) {
        return;
    }
    rotate(lines);
    defaults(lines);
    values(lines);
    default_arm(lines);
    let mut fuel = 32;
    for _ in 0..8 {
        let mut changed = false;
        for i in (0..lines.len()).rev() {
            if lines[i].trim().starts_with("return ") && fuel > 0 && distribute(lines, i) {
                fuel -= 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for i in (0..lines.len()).rev() {
        status(lines, i)
    }
}

// A pure arm binding followed by more work is a value selection. Retain
// lazy evaluation of a guarded dereference and the destination's width.
fn values(lines: &mut Vec<String>) {
    let mut i = 0;
    while i + 5 < lines.len() {
        let d = indent(&lines[i]);
        let at = i;
        i += 1;
        let Some(test) = lines[at]
            .trim()
            .strip_prefix("if (")
            .and_then(|v| v.strip_suffix(") {"))
        else {
            continue;
        };
        if lines[at + 2].trim() != "} else {"
            || lines[at + 4].trim() != "}"
            || indent(&lines[at + 2]) != d
            || indent(&lines[at + 4]) != d
            || indent(&lines[at + 1]) != d + 4
            || indent(&lines[at + 3]) != d + 4
        {
            continue;
        }
        let split = |i: usize| lines[i].trim().strip_suffix(';')?.split_once(" = ");
        let (Some((a, y)), Some((b, n))) = (split(at + 1), split(at + 3)) else {
            continue;
        };
        if a != b
            || !id(a)
            || y.len() + n.len() + test.len() > 190
            || !test.contains(" == 0")
            || lines[at + 5].trim().starts_with("return ")
            || indent(&lines[at + 5]) != d
            || !lines[at + 5].contains(" = ")
            || lines[at + 5]
                .trim()
                .starts_with("unsigned long long loaded")
        {
            continue;
        }
        // Both operands are unsigned loads or integer zero. Unlike signed
        // mixed-width expressions their conversions do not sign extend.
        if y != "0"
            || !n.starts_with("(*(unsigned ")
            || !n.ends_with(')')
            || n.contains("/*")
            || n.contains(';')
        {
            continue;
        }
        let new = format!("{:d$}{a} = ({test}) ? 0 : {n};", "");
        lines.splice(at..at + 5, [new]);
    }
}

// A pretested loop followed by the exact same latch is a while loop.
// Handle only complete guards with no outer else or outside entry.
fn rotate(lines: &mut Vec<String>) {
    for start in (0..lines.len()).rev() {
        if start + 3 >= lines.len() {
            continue;
        }
        let d = indent(&lines[start]);
        let Some(test) = lines[start]
            .trim()
            .strip_prefix("if (")
            .and_then(|v| v.strip_suffix(") {"))
        else {
            continue;
        };
        if lines[start + 1].trim() != "do {"
            || indent(&lines[start + 1]) != d + 4
            || test.contains([';', '"'])
        {
            continue;
        }
        let Some(end) = (start + 2..lines.len()).find(|&k| indent(&lines[k]) <= d) else {
            continue;
        };
        if end < start + 4
            || lines[end].trim() != "}"
            || indent(&lines[end]) != d
            || lines[end - 1].trim() != format!("}} while ({test});")
            || lines[start + 2..end - 1]
                .iter()
                .any(|l| indent(l) < d + 8 || l.ends_with(':') || l.contains("goto "))
            || unsafe_region(&lines[start + 2..end - 1], test)
        {
            continue;
        }
        lines[start] = format!("{:d$}while ({test}) {{", "");
        lines.remove(end - 1);
        lines.remove(start + 1);
        for l in &mut lines[start + 1..end - 2] {
            l.drain(..4);
        }
    }
}

// Preserve the default arm of a numeric clamp as the initializer.
// Only non-address-taken integer temporaries, never stores or volatile reads.
fn defaults(lines: &mut Vec<String>) {
    let mut i = 0;
    while i < lines.len() {
        let j = i;
        i += 1;
        let l = &lines[j];
        let Some((lhs, expr)) = l
            .trim()
            .strip_suffix(");")
            .and_then(|s| s.split_once(" = ("))
        else {
            continue;
        };
        let Some((cond, arms)) = expr.split_once(" ? ") else {
            continue;
        };
        let Some((a, b)) = arms.split_once(" : ") else {
            continue;
        };
        let Some((x, op)) = cond
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.split_once(' '))
        else {
            continue;
        };
        if !id(x) || op.starts_with(['=', '!']) {
            continue;
        }
        let n = lhs.split_whitespace().last().unwrap_or("");
        if !id(n)
            || n == x
            || !n.starts_with("selected")
            || token(cond, n)
            || !op.split_once(' ').is_some_and(|(cmp, rhs)| {
                matches!(cmp, "==" | "!=" | ">=" | "<=" | "<" | ">") && rhs.parse::<i32>().is_ok()
            })
        {
            continue;
        }
        let literal = |s: &str| {
            s.parse::<u64>().is_ok()
                || s.strip_prefix("0x")
                    .is_some_and(|v| u64::from_str_radix(v, 16).is_ok())
        };
        let (base, override_val) = if a == x && literal(b) || literal(a) && b == x {
            (b, a)
        } else {
            continue;
        };
        if !lines.iter().any(|v| {
            v.trim().starts_with(&format!("unsigned int {n};"))
                || v.trim().starts_with(&format!("signed int {n};"))
        }) && !matches!(
            lhs.rsplit_once(' ').map(|p| p.0),
            Some("unsigned long long" | "unsigned int" | "signed int")
        ) {
            continue;
        }
        let pad = " ".repeat(indent(l));
        let out = [
            format!("{pad}{lhs} = {base};"),
            format!("{pad}if {cond} {n} = {override_val};"),
        ];
        lines.splice(j..=j, out);
        i += 1;
    }
}

// A single phi choosing between an unchanged argument and a replacement
// can be initialized once. Do not speculate a load or repeat an expression.
fn default_arm(lines: &mut Vec<String>) {
    let mut i = 0;
    while i + 5 < lines.len() {
        let j = i;
        i += 1;
        let Some(c) = lines[j]
            .trim()
            .strip_prefix("if (")
            .and_then(|s| s.strip_suffix(") {"))
        else {
            continue;
        };
        let Some(x) = c
            .strip_suffix(" == 0")
            .or_else(|| c.strip_suffix(" != 0"))
            .filter(|v| id(v))
        else {
            continue;
        };
        let d = indent(&lines[j]);
        if lines[j + 2].trim() != "} else {"
            || lines[j + 4].trim() != "}"
            || indent(&lines[j + 2]) != d
            || indent(&lines[j + 4]) != d
            || indent(&lines[j + 1]) != d + 4
            || indent(&lines[j + 3]) != d + 4
            || !lines[j + 5].trim().starts_with("(*(")
        {
            continue;
        }
        let bind = |k: usize| lines[k].trim().strip_suffix(';')?.split_once(" = ");
        let (Some((a, y)), Some((b, n))) = (bind(j + 1), bind(j + 3)) else {
            continue;
        };
        if a != b || !id(a) || a == x || !a.starts_with("merged") {
            continue;
        }
        let replacement = if c.ends_with(" == 0") && n == x {
            y
        } else if c.ends_with(" != 0") && y == x {
            n
        } else {
            continue;
        };
        if !replacement
            .strip_prefix("0x")
            .is_some_and(|v| u64::from_str_radix(v, 16).is_ok())
        {
            continue;
        }
        let pad = " ".repeat(d);
        let out = [
            format!("{pad}{a} = {x};"),
            format!("{pad}if ({x} == 0) {a} = {replacement};"),
        ];
        lines.splice(j..j + 5, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lower(s: &str) -> String {
        let mut lines = s.lines().map(String::from).collect();
        simplify(&mut lines);
        lines.join("\n")
    }
    #[test]
    fn retains_external_entries_and_shadowing() {
        for s in [
            "if (x) {\n    int y;\n    y = 2;\n    r = y;\n} else {\n    label:\n    r = 3;\n}\nreturn r;",
            "if (x) {\n    unsigned int r = 2;\n} else {\n    r = 3;\n}\nreturn r;",
            "do {\n    if (x) continue;\n    if (y) break;\n} while (0);\nreturn r;",
            "do {\n    switch (x) {\n        case 0: break;\n    }\n    if (y) break;\n} while (0);\nreturn r;",
            "if (x) {\n    r = 1;\n} else {\n    r = 0;\n}\nrelease();\nreturn r;",
            "return (test ? -1 : 0xffffffffu);",
            "if (x) {\n    do {\n        x--;\n    } while (y);\n}",
        ] {
            assert_eq!(lower(s), s);
        }
    }
    #[test]
    fn compare_exits_and_effects() {
        use std::{fmt::Write, fs, process::Command};
        let cases = [
            (
                "do {\n    while (n) {\n        if (mark(n)) break;\n        n--;\n    }\n    if (mark(x)) break;\n    r = 5;\n} while (0);\nreturn r;",
                "while (n)",
            ),
            (
                "if (mark(x)) {\n    if (mark(n)) {\n        r = 2;\n    } else {\n        r = 1;\n    }\n} else {\n    r = 3;\n}\nreturn r;",
                "return r;",
            ),
            (
                "if (n) {\n    do {\n        n--;\n        if (mark(n)) continue;\n        r += n;\n    } while (n);\n}\nreturn r;",
                "while (n) {",
            ),
            ("return (mark(n) ? 2 : -1);", "if (mark(n))"),
            (
                "unsigned int selected = ((x >= 2) ? x : 2);\nreturn selected;",
                "if (x >= 2)",
            ),
            (
                "if (x == 0) {\n    r = 0;\n} else {\n    r = (*(unsigned int *)p);\n}\np = 0;\nreturn r;",
                "? 0 :",
            ),
        ];
        let mut program = String::from(
            "static unsigned trace; static int mark(unsigned n){trace = trace * 31u + n;return n & 1u;}\n",
        );
        let mut main = String::from("int main(void){for(unsigned i=0;i<65536;i++){unsigned a,b,t;");
        for (k, (s, expected)) in cases.into_iter().enumerate() {
            let after = lower(s);
            assert_ne!(after, s);
            assert!(after.contains(expected), "{after}");
            for (prefix, body) in [("before", s), ("after", after.as_str())] {
                writeln!(program,"unsigned {prefix}{k}(unsigned x){{unsigned n=x%17,r=9; unsigned *p=x?&n:0;\n{body}\n}}").unwrap();
            }
            writeln!(main,"trace=0;a=before{k}(i);t=trace;trace=0;b=after{k}(i);if(a!=b || trace!=t)return {};",k+1).unwrap();
        }
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("exits.c");
        let exe = tmp.path().join("exits");
        fs::write(&src, program + &main + "}return 0;}").unwrap();
        for opt in ["-O0", "-O2"] {
            assert!(
                Command::new("cc")
                    .arg(opt)
                    .arg(&src)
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
