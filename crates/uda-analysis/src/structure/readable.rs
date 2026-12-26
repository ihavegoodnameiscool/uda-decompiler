//! Final rewrites on complete, brace-delimited printer constructs. Never
//! move a statement past a label, a second entry, or a loop transfer.
use super::{guard, invert};

fn depth(s: &str) -> usize {
    s.len() - s.trim_start().len()
}
fn identifier(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

// Only a bare local and a single atomic RHS. This excludes width casts,
// stores, tuple copies, calls, field updates and multi-operator expressions.
fn compound(line: &str) -> Option<String> {
    let (lhs, rhs) = line.trim_start().strip_suffix(';')?.split_once(" = ")?;
    if !identifier(lhs) {
        return None;
    }
    let rhs = rhs
        .strip_prefix('(')
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or(rhs);
    let (op, operand) = rhs.strip_prefix(lhs)?.strip_prefix(' ')?.split_once(' ')?;
    if !matches!(op, "+" | "-" | "^" | "|" | "&" | "*")
        || !(identifier(operand) || operand.parse::<u64>().is_ok())
    {
        return None;
    }
    Some(format!("{}{lhs} {op}= {operand};", &line[..depth(line)]))
}

fn step(s: &str) -> Option<(&str, &str)> {
    let update = s.trim_start().strip_suffix(';')?;
    let (name, amount) = update
        .split_once(" += ")
        .or_else(|| update.split_once(" -= "))?;
    (identifier(name) && amount.parse::<u64>().ok()? > 0).then_some((name, update))
}

fn tail_loop(lines: &mut [String], start: usize, end: usize) {
    let d = depth(&lines[start]);
    if end <= start + 2
        || depth(&lines[end - 1]) != d + 4
        || lines[start + 1..end]
            .iter()
            .any(|l| l.contains("continue;") || l.trim_end().ends_with(':'))
    {
        return;
    }
    let Some((name, update)) = step(&lines[end - 1]) else {
        return;
    };
    let top = lines[start].trim_start();
    let Some(test) = top
        .strip_prefix("while (")
        .and_then(|t| t.strip_suffix(") {"))
    else {
        return;
    };
    let mut first = start + 1;
    let condition = if test == "true" {
        let Some(stop) = lines[first]
            .trim_start()
            .strip_prefix("if (")
            .and_then(|t| t.strip_suffix(") break;"))
        else {
            return;
        };
        first += 1;
        invert(stop)
    } else {
        test.to_owned()
    };
    if !condition
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|s| s == name)
        || lines[first..end - 1]
            .iter()
            // A compound update ending in the index is a use, not a binding.
            .any(|l| {
                let mut words = l.split_whitespace();
                let update = words.next().is_some_and(identifier)
                    && matches!(words.next(), Some("+=" | "-=" | "*=" | "&=" | "|=" | "^="));
                !update && super::loops::declares_operand(l, name)
            })
    {
        return;
    }
    let init = if start > 0
        && depth(&lines[start - 1]) == d
        && lines[start - 1]
            .trim_start()
            .starts_with(&format!("{name} = "))
        && lines[start - 1].ends_with(';')
        && !lines[start - 1].contains("/*")
    {
        lines[start - 1].trim().trim_end_matches(';')
    } else {
        ""
    };
    let header = format!("{}for ({init}; {condition}; {update}) {{", " ".repeat(d));
    if header.len() > 110 {
        return;
    }
    if !init.is_empty() {
        lines[start - 1].clear()
    }
    if first == start + 2 {
        lines[start + 1].clear()
    }
    lines[start] = header;
    lines[end - 1].clear();
}

// A chain of early exits guarding a short suffix is a conjunction.
// Keep left-to-right short-circuit evaluation even for calls and reads.
fn single_pass(lines: &mut [String], start: usize, end: usize) {
    let d = depth(&lines[start]);
    let body = &lines[start + 1..end];
    if body.len() > 48
        || body
            .iter()
            .any(|l| l.trim_end().ends_with(':') || l.contains("continue;"))
    {
        return;
    }
    let mut guards = Vec::new();
    for (i, line) in body.iter().enumerate() {
        if !line.contains("break;") {
            continue;
        }
        let Some(c) = line
            .trim_start()
            .strip_prefix("if (")
            .and_then(|l| l.strip_suffix(") break;"))
        else {
            return;
        };
        if depth(line) != d + 4 {
            return;
        }
        guards.push((i, guard(&invert(c))));
    }
    let Some((first, _)) = guards.first() else {
        return;
    };
    let first = start + 1 + first;
    // Two separated tests guard different suffixes. Keep the intervening
    // work inside the first condition, ahead of evaluating the second.
    if let [(a, left), (b, right)] = guards.as_slice()
        && *a + 1 < *b
    {
        let second = start + 1 + *b;
        if end <= second + 1 || end - second > 20 || d > 12 || left.len().max(right.len()) + d > 100
        {
            return;
        }
        lines[start].clear();
        for line in &mut lines[start + 1..first] {
            if !line.is_empty() {
                line.drain(..4);
            }
        }
        lines[first] = format!("{}if {left} {{", " ".repeat(d));
        lines[second] = format!("{}if {right} {{", " ".repeat(d + 4));
        for line in &mut lines[second + 1..end] {
            if !line.is_empty() {
                line.insert_str(0, "    ");
            }
        }
        lines[start..end].rotate_left(1);
        lines[end - 1] = format!("{}}}", " ".repeat(d + 4));
        lines[end] = format!("{}}}", " ".repeat(d));
        return;
    }
    if guards.windows(2).any(|w| w[0].0 + 1 != w[1].0) {
        return;
    }
    let after = first + guards.len();
    if after >= end || end - after > 18 {
        return;
    }
    let condition = guards
        .into_iter()
        .map(|(_, s)| s)
        .collect::<Vec<_>>()
        .join(" && ");
    if condition.len() + d > 106 {
        return;
    }
    let header = format!("{}if {} {{", " ".repeat(d), guard(&condition));
    lines[start].clear();
    for l in &mut lines[start + 1..first] {
        if !l.is_empty() {
            l.drain(..4);
        }
    }
    lines[first] = header;
    for l in &mut lines[first + 1..after] {
        l.clear();
    }
    lines[end] = format!("{}}}", " ".repeat(d));
}

pub(super) fn simplify(lines: &mut [String]) {
    for l in lines.iter_mut() {
        if let Some(new) = compound(l) {
            *l = new
        }
    }
    for i in (0..lines.len()).rev() {
        let top = lines[i].trim_start();
        if top != "do {" && !top.starts_with("while (") {
            continue;
        }
        let d = depth(&lines[i]);
        let Some(j) = (i + 1..lines.len().min(i + 100))
            .find(|&j| !lines[j].is_empty() && depth(&lines[j]) <= d)
        else {
            continue;
        };
        if depth(&lines[j]) != d {
            continue;
        }
        if top == "do {" && lines[j].trim_start() == "} while (false);" {
            if !terminal(lines, i, j) {
                single_pass(lines, i, j);
            }
        } else if lines[j].trim_start() == "}" && top.starts_with("while (") {
            if top == "while (true) {"
                && j > i + 2
                && depth(&lines[j - 1]) == d + 4
                && let Some(test) = lines[j - 1]
                    .trim_start()
                    .strip_prefix("if (")
                    .and_then(|v| v.strip_suffix(") break;"))
                && !test.contains(';')
                && !lines[i + 1..j - 1].iter().any(|l| {
                    l.contains("continue;")
                        || l.trim_end().ends_with(':')
                        || l.contains("goto ")
                        || super::loops::declares_operand(l, test)
                })
            {
                let close = format!("{:d$}}} while {};", "", guard(&invert(test)));
                lines[i] = format!("{:d$}do {{", "");
                lines[j - 1].clear();
                lines[j] = close;
            } else {
                tail_loop(lines, i, j);
            }
        }
    }
}

// Equivalent jump counts can conceal very different shapes. Charge a
// single-pass scope, explicit transfers and sustained deep indentation.
// A small size penalty breaks ties between otherwise similar layouts.
pub(super) fn rank(s: &str) -> (usize, std::cmp::Reverse<usize>, usize, usize) {
    let mut cost = 0;
    let mut jumps = 0;
    let mut scopes = 0;
    for l in s.lines() {
        let n = l.matches("goto ").count();
        jumps += n;
        scopes += usize::from(l.ends_with("} while (false);"));
        cost += 44 * n
            + 8 * usize::from(l.ends_with("break;") || l.ends_with("continue;"))
            + 30 * usize::from(l.ends_with("} while (false);"))
            + (depth(l) / 4).saturating_sub(4).min(5)
            + usize::from(l.len() > 120);
    }
    let loops = s
        .lines()
        .filter(|l| l.trim_start().starts_with("while (") || l.trim() == "do {")
        .count()
        .saturating_sub(scopes);
    (jumps + scopes, std::cmp::Reverse(loops), cost, s.len())
}

// Directly return a simple result on early paths when it immediately
// follows the entire block. Never duplicate a read or an effect, enter
// from a label or capture the break of an inner switch/loop.
fn terminal(lines: &mut [String], start: usize, end: usize) -> bool {
    let Some(ret) = lines.get(end + 1) else {
        return false;
    };
    if depth(ret) != depth(&lines[start]) {
        return false;
    }
    let ret = ret.trim_start();
    if ret != "return;" {
        let Some(expr) = ret
            .strip_prefix("return ")
            .and_then(|x| x.strip_suffix(';'))
        else {
            return false;
        };
        if expr.len() > 32
            || !expr
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_ (),&|^=!".contains(&c))
            || expr.contains(" = ")
            || expr.contains(" (")
            || expr.match_indices('(').any(|(i, _)| {
                let name = expr[..i]
                    .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()
                    .unwrap();
                !matches!(
                    name,
                    "" | "u8" | "u16" | "u32" | "u64" | "i8" | "i16" | "i32" | "i64"
                )
            })
        {
            return false;
        }
    }
    let ret = ret.to_owned();
    if lines[start + 1..end].iter().any(|l| {
        let t = l.trim();
        t.ends_with(':')
            || t == "do {"
            || t.starts_with("while (")
            || t.starts_with("for (")
            || t.starts_with("switch (")
            || (t.contains("break;")
                && t != "break;"
                && !(t.starts_with("if (") && t.ends_with(") break;")))
            || (!t.is_empty() && depth(l) < 4)
    }) {
        return false;
    }
    lines[start].clear();
    lines[end].clear();
    for l in &mut lines[start + 1..end] {
        if !l.is_empty() {
            l.drain(..4);
        }
        if l.ends_with("break;") {
            l.truncate(l.len() - 6);
            l.push_str(&ret);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rewrite(s: &str) -> String {
        let mut v = s.lines().map(String::from).collect::<Vec<_>>();
        simplify(&mut v);
        v.retain(|l| !l.is_empty());
        v.join("\n")
    }
    #[test]
    fn separated_conditions_preserve_order() {
        assert_eq!(
            rewrite(
                "do {\n    setup();\n    if (a == 0) break;\n    b = next();\n    if (b == 0) break;\n    use(b);\n} while (false);"
            ),
            "setup();\nif (a != 0) {\n    b = next();\n    if (b != 0) {\n        use(b);\n    }\n}"
        );
    }
    #[test]
    fn keeps_tuple_order_and_narrowing() {
        for line in [
            "(a, b) = (b, a);",
            "a = u32(a + 1);",
            "a = a + b - c;",
            "a = a + read();",
            "a[i] = a[i] + 1;",
            "a = ab + 1;",
        ] {
            assert_eq!(rewrite(line), line);
        }
        assert_eq!(rewrite("n = (n - 2);"), "n -= 2;");
    }
    #[test]
    fn step_must_execute_on_every_back_edge() {
        let input = "i = 0;\nwhile (i < n) {\n    visit(i);\n    i = i + 1;\n}";
        assert_eq!(
            rewrite(input),
            "for (i = 0; i < n; i += 1) {\n    visit(i);\n}"
        );
        for stmt in ["if (skip) continue;", "loc_14:", "bits32 i = read();"] {
            let out = rewrite(&input.replace("visit(i);", stmt));
            assert!(out.contains("while (i < n)"), "{out}");
        }
    }
    #[test]
    fn preserve_short_circuit_and_exit_binding() {
        let input = "do {\n    if (a == 0) break;\n    if (check() != 0) break;\n    run();\n} while (false);";
        assert_eq!(
            rewrite(input),
            "if ((a != 0) && (check() == 0)) {\n    run();\n}"
        );
        let guarded =
            "do {\n    if (a) {\n        break;\n    }\n    use_it();\n} while (false);\nreturn n;";
        assert_eq!(
            rewrite(guarded),
            "if (a) {\n    return n;\n}\nuse_it();\nreturn n;"
        );
        for statement in ["return call();", "return load64(p);", "return p[i];"] {
            let s = guarded.replace("return n;", statement);
            assert_eq!(rewrite(&s), s);
        }
        let inner = guarded.replace("if (a)", "while (a)");
        assert_eq!(rewrite(&inner), inner);
    }

    // Execute both sides of the rewrites with observable predicate calls.
    // Each pair checks both the returned value and the evaluation trace.
    #[test]
    fn compiled_rewrites_preserve_effect_order() {
        use std::{fmt::Write, fs, process::Command};
        let tmp = tempfile::tempdir().unwrap();
        let mut program = String::from(
            r#"#include <stdbool.h>
#include <stdint.h>
static uint32_t trace;
static uint32_t test(uint32_t x, uint32_t bit) {
    trace = trace * 31u + bit;
    return x & bit;
}
"#,
        );
        let mut main = String::from("int main(void) { for(uint32_t x=0;x<65536;x++) {");
        let cases = [
            (
                "for (",
                "i = 0;\nwhile (i < (x & 15)) {\n    if (test(x, 16)) break;\n    r = r + i;\n    i = i + 1;\n}\nreturn r;",
            ),
            (
                "&&",
                "do {\n    if (test(x, 1)) break;\n    if (test(x, 2)) break;\n    r = r ^ x;\n} while (false);\nreturn test(r, 4);",
            ),
            (
                "if (",
                "do {\n    if (test(x, 1)) break;\n    r = r + x;\n    if (test(r, 2)) break;\n    r = r * x;\n} while (false);\nreturn test(r, 4);",
            ),
            (
                "return r;",
                "do {\n    if (test(x, 1)) break;\n    r = r + x;\n    if (test(r, 2)) break;\n    r = r ^ x;\n} while (false);\nreturn r;",
            ),
        ];
        for (n, (expected, original)) in cases.iter().enumerate() {
            let mut lines = original.lines().map(String::from).collect::<Vec<_>>();
            simplify(&mut lines);
            let after = lines.join("\n");
            assert!(
                after.contains(expected) && !after.contains("while ("),
                "{after}"
            );
            for (prefix, body) in [("before", *original), ("after", after.as_str())] {
                writeln!(
                    program,
                    "static uint32_t {prefix}{n}(uint32_t x) {{ uint32_t r=3, i;\n{body}\n}}"
                )
                .unwrap();
            }
            writeln!(main,"{{trace=0; uint32_t v=before{n}(x), t=trace; trace=0; uint32_t w=after{n}(x); if(v!=w || t!=trace) return {};}}",n+1).unwrap();
        }
        let file = tmp.path().join("rewrites.c");
        let bin = tmp.path().join("rewrites");
        fs::write(&file, format!("{program}{main}}} return 0;}}")).unwrap();
        assert!(
            Command::new("cc")
                .args(["-std=c11", "-O0", "-Werror=return-type"])
                .arg(file)
                .arg("-o")
                .arg(&bin)
                .status()
                .unwrap()
                .success()
        );
        let status = Command::new(bin).status().unwrap();
        assert!(status.success(), "{status}");
    }
}
