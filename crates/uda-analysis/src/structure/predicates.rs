//! Collapse single-entry predicate regions while preserving evaluation order.
//! Only brace-delimited forms emitted by the structurer are eligible.
fn test(s: &str) -> Option<&str> {
    let c = s.trim_start().strip_prefix("if (")?.strip_suffix(") {")?;
    (!c.contains([';', '{', '}', '"']) && !c.contains("/*")).then_some(c)
}
fn depth(s: &str) -> usize {
    s.len() - s.trim_start().len()
}
fn transfer(s: &str) -> bool {
    let t = s.trim_start();
    matches!(t, "break;" | "continue;" | "return;")
        || (t.starts_with("return ") || t.starts_with("goto "))
            && t.ends_with(';')
            && !t.contains("/*")
}
pub(crate) fn compact(lines: &mut Vec<String>) {
    for i in (0..lines.len().saturating_sub(1)).rev() {
        // A first-statement break is tested on every entry, including continue.
        if let Some(c) = lines[i]
            .trim()
            .strip_prefix("while (")
            .and_then(|s| s.strip_suffix(") {"))
            && let Some(stop) = lines[i + 1]
                .trim()
                .strip_prefix("if (")
                .and_then(|s| s.strip_suffix(") break;"))
            && !stop.contains(';')
            && !stop.contains("/*")
            && c.len() + stop.len() < 155
            && depth(&lines[i + 1]) == depth(&lines[i]) + 4
        {
            let pad = " ".repeat(depth(&lines[i]));
            lines[i] = if matches!(c, "true" | "1") {
                format!("{pad}while (!({stop})) {{")
            } else {
                format!("{pad}while (({c}) && !({stop})) {{")
            };
            lines.remove(i + 1);
            continue;
        }
        let Some(a) = test(&lines[i]) else { continue };
        let d = depth(&lines[i]);
        // Two guards, same exit. Only the second test is conditional.
        if let Some([exit, close, next, other, end]) = lines.get(i + 1..i + 6)
            && depth(exit) == d + 4
            && transfer(exit)
            && exit == other
            && close.trim() == "}"
            && depth(close) == d
            && end == close
            && depth(next) == d
            && let Some(b) = test(next)
            && a.len() + b.len() < 192
        {
            lines[i] = format!("{:d$}if (({a}) || ({b})) {{", "");
            lines.drain(i + 3..i + 6);
            continue;
        }
        // A nested then-only region has the same false successor on both edges.
        if depth(&lines[i + 1]) != d + 4 {
            continue;
        }
        let Some(b) = test(&lines[i + 1]) else {
            continue;
        };
        if a.len() + b.len() > 192 {
            continue;
        }
        let Some(j) = (i + 2..lines.len().min(i + 130)).find(|&k| depth(&lines[k]) <= d + 4) else {
            continue;
        };
        if depth(&lines[j]) != d + 4
            || lines[j].trim() != "}"
            || !lines
                .get(j + 1)
                .is_some_and(|l| depth(l) == d && l.trim() == "}")
            || lines[i + 2..j]
                .iter()
                .any(|l| l.ends_with(':') || !l.starts_with("    "))
        {
            continue;
        }
        lines[i] = format!("{:d$}if (({a}) && ({b})) {{", "");
        for l in &mut lines[i + 2..j] {
            l.drain(..4);
        }
        lines.remove(j);
        lines.remove(i + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(s: &str) -> String {
        let mut l = s.lines().map(String::from).collect();
        compact(&mut l);
        l.join("\n")
    }
    #[test]
    fn guards_keep_order_and_distinct_exits() {
        assert_eq!(
            run("if (a) {\n    break;\n}\nif (b) {\n    break;\n}"),
            "if ((a) || (b)) {\n    break;\n}"
        );
        for s in [
            "if (a) {\n    break;\n}\nif (b) {\n    continue;\n}",
            "if (p) {\n    if (*p) {\n        work();\n    } else {\n        fail();\n    }\n}",
        ] {
            assert_eq!(run(s), s)
        }
        assert_eq!(
            run("if (p) {\n    if (*p) {\n        work();\n    }\n}"),
            "if ((p) && (*p)) {\n    work();\n}"
        );
    }
}
