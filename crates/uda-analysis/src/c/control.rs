//! Local structured-C rewrites. Only transform complete constructs with a
//! single entry. Assignment sequencing in a while guard preserves continue.
pub(super) fn indent(s: &str) -> usize {
    s.len() - s.trim_start().len()
}
pub(super) fn assignment(l: &str) -> bool {
    l.trim()
        .strip_suffix(';')
        .and_then(|l| {
            l.split_once(" = ")
                .or_else(|| l.split_once(" += "))
                .or_else(|| l.split_once(" -= "))
        })
        .is_some_and(|(n, x)| {
            super::id(n) && !x.contains([';', '"', '{', '}']) && !x.contains("/*")
        })
}

fn header(body: &mut [String], start: usize, end: usize) {
    let d = indent(&body[start]);
    let Some(first) =
        (start + 1..end).find(|&i| !assignment(&body[i]) || indent(&body[i]) != d + 4)
    else {
        return;
    };
    if first == start + 1 || first > start + 7 || first + 1 >= end || indent(&body[first]) != d + 4
    {
        return;
    }
    let Some(test) = body[first]
        .trim_start()
        .strip_prefix("if (")
        .and_then(|s| s.strip_suffix(") break;"))
    else {
        return;
    };
    if test.contains(';') || body[start + 1..end].iter().any(|s| s.ends_with(':')) {
        return;
    }
    let mut steps = body[start + 1..first]
        .iter()
        .map(|s| format!("({})", s.trim().trim_end_matches(';')))
        .collect::<Vec<_>>();
    steps.push(format!("!({test})"));
    if steps.iter().map(String::len).sum::<usize>() > 360 {
        return;
    }
    body[start] = format!("{:d$}while ({}) {{", "", steps.join(", "));
    for line in &mut body[start + 1..=first] {
        line.clear()
    }
}

// A top-tested loop can leave through a short cleanup ending in return.
// Extract it only from a terminal loop without other breaks or entry labels.
// Keeping the assignments in the condition also handles continue correctly.
fn loop_exit(lines: &mut Vec<String>) {
    let n = lines.len();
    if n < 7 || lines[n - 2] != "    }" || lines[n - 1] != "}" {
        return;
    }
    let Some(start) = lines.iter().rposition(|s| s == "    while (1) {") else {
        return;
    };
    if lines[start + 1..n - 2]
        .iter()
        .any(|s| s.ends_with(':') || s.contains("break;") || indent(s) < 8)
    {
        return;
    }
    let Some(first) = (start + 1..n - 2).find(|&i| !assignment(&lines[i])) else {
        return;
    };
    let Some(test) = lines[first]
        .strip_prefix("        if (")
        .and_then(|s| s.strip_suffix(") {"))
    else {
        return;
    };
    if test.contains([';', '"']) {
        return;
    }
    let Some(end) = (first + 1..n - 2).find(|&i| indent(&lines[i]) <= 8) else {
        return;
    };
    if lines[end] != "        }"
        || end + 1 >= n - 2
        || !lines[end - 1].starts_with("            return ")
        || !lines[first + 1..end - 1]
            .iter()
            .all(|s| indent(s) == 12 && assignment(s))
    {
        return;
    }
    let mut out = lines[..first].to_vec();
    if first == start + 1 {
        out[start] = format!("    while (!({test})) {{");
    } else {
        out.push(format!("        if ({test}) break;"));
    }
    out.extend_from_slice(&lines[end + 1..n - 1]);
    if first != start + 1 {
        let last = out.len() - 1;
        header(&mut out, start, last);
        if out[start] == lines[start] {
            return;
        }
    }
    out.extend(lines[first + 1..end].iter().map(|s| s[8..].to_owned()));
    out.push("}".into());
    *lines = out;
}

pub(super) fn restore(line: &str) -> bool {
    let l = line.trim();
    matches!(
        l,
        "esp = ((unsigned int)(ebp));"
            | "ebp = (*(unsigned int *)(unsigned int)(((unsigned int)(esp))));"
            | "esp = ((unsigned int)((((unsigned int)(esp)) + 4)));"
            | "rsp = rbp;"
            | "rsp += 8;"
            | "rbp = (*(unsigned long long *)(unsigned long long)(rsp));"
            | "sp = ((unsigned int)(r7));"
            | "r7 = (*(unsigned int *)(unsigned int)(((unsigned int)(sp))));"
    ) || [
        "r7 = ((unsigned int)((((unsigned int)(r7)) + ",
        "sp = ((unsigned int)((((unsigned int)(sp)) + ",
    ]
    .iter()
    .any(|p| {
        l.strip_prefix(p)
            .and_then(|v| v.strip_suffix(")));"))
            .is_some_and(|v| v.parse::<u32>().is_ok())
    })
}

// Route both arms directly to a common return instead of joining only
// to read a result register. A shared epilogue may contain register
// restores; duplicate it only when every arm is a short straight line.
fn terminal(body: &mut Vec<String>) {
    let n = body.len();
    if n < 7 || body[n - 1] != "}" || !body[n - 2].starts_with("    return ") {
        return;
    }
    // Keep the shared expression after a floating-point join.
    if body[n - 2].contains("joined") {
        return;
    }
    let Some(close) = body.iter().rposition(|s| s == "    }") else {
        return;
    };
    if close >= n - 2 || close + 7 < n || !body[close + 1..n - 2].iter().all(|l| restore(l)) {
        return;
    }
    let Some(mid) = body[..close].iter().rposition(|l| l == "    } else {") else {
        return;
    };
    let Some(first) = body[..mid]
        .iter()
        .rposition(|l| l.starts_with("    if (") && l.ends_with(") {"))
    else {
        return;
    };
    if first + 1 == mid || mid + 1 == close || close - first > 36 {
        return;
    }
    if body[first + 1..close].iter().enumerate().any(|(j, l)| {
        first + 1 + j != mid
            && (indent(l) != 8
                || !l.ends_with(';') && !l.ends_with("*/")
                || l.contains("goto ")
                || l.contains("return ")
                || l.contains("noreturn")
                || l.contains('{')
                || l.contains('}'))
    }) {
        return;
    }
    if body[first + 1..close].iter().any(|l| {
        ["unsigned ", "signed ", "_Bool ", "void "]
            .iter()
            .any(|t| l.trim_start().starts_with(t))
    }) {
        return;
    }
    let mut out = body[..mid].to_vec();
    out.extend(body[close + 1..n - 1].iter().map(|l| format!("    {l}")));
    out.push("    }".into());
    out.extend(body[mid + 1..close].iter().map(|l| l[4..].into()));
    out.extend_from_slice(&body[close + 1..]);
    *body = out
}
// Recover the fallthrough path after an unconditional termination routine.
// Only invert a final two-way choice where the failure arm cannot return.
fn cold_exit(lines: &mut Vec<String>) {
    let n = lines.len();
    if n < 5 || !lines[n - 2].contains("/* noreturn 0x") || indent(&lines[n - 2]) != 4 {
        return;
    }
    let Some(start) = lines.iter().rposition(|l| l.starts_with("    if (")) else {
        return;
    };
    let Some(test) = lines[start].strip_prefix("    if (") else {
        return;
    };
    let mut success = vec![];
    let (cond, after) = if let Some((c, r)) = test.split_once(") return ") {
        if !r.ends_with(';') || r.contains('"') {
            return;
        }
        success.push(format!("    return {r}"));
        (c, start + 1)
    } else if let Some(c) = test.strip_suffix(") {") {
        let Some(end) = (start + 1..n - 1).find(|&i| indent(&lines[i]) <= 4) else {
            return;
        };
        if lines[end] != "    }"
            || !lines[end - 1].starts_with("        return ")
            || lines[start + 1..end]
                .iter()
                .any(|s| indent(s) != 8 || s.ends_with(':') || s.contains('{') || s.contains('}'))
        {
            return;
        }
        success.extend(lines[start + 1..end].iter().map(|l| l[4..].to_string()));
        (c, end + 1)
    } else {
        return;
    };
    if lines[after..n - 1].iter().any(|l| {
        indent(l) != 4
            || l.ends_with(':')
            || l.contains("goto ")
            || l.contains('{')
            || l.contains('}')
    }) {
        return;
    }
    let mut out = lines[..start].to_vec();
    out.push(format!("    if (!({cond})) {{"));
    out.extend(lines[after..n - 1].iter().map(|l| format!("    {l}")));
    out.push("    }".into());
    out.extend(success);
    out.push("}".into());
    *lines = out;
}

// A tail call shared by two straight-line arms evaluates each argument once
// after the chosen arm. Do not merge locally scoped declarations.
fn common_tail(lines: &mut Vec<String>) {
    let n = lines.len();
    if n < 7 || lines[n - 2] != "    }" {
        return;
    }
    let Some(mid) = lines.iter().rposition(|l| l == "    } else {") else {
        return;
    };
    let Some(start) = lines[..mid]
        .iter()
        .rposition(|l| l.starts_with("    if (") && l.ends_with(") {"))
    else {
        return;
    };
    if mid < start + 2 || mid >= n - 3 {
        return;
    }
    let Some((tail, _)) = lines[n - 3].split_once(" /* tail 0x") else {
        return;
    };
    if !tail.starts_with("        return ")
        || lines[mid - 1].split_once(" /* tail 0x").map(|x| x.0) != Some(tail)
    {
        return;
    }
    if !lines[start + 1..mid - 1]
        .iter()
        .chain(&lines[mid + 1..n - 3])
        .all(|l| {
            indent(l) == 8
                && (assignment(l)
                    || matches!(l.trim(), "rsp += 8;" | "esp += 4;")
                    || l.trim_start().starts_with("(*")
                    || l.contains(" = ")
                        && l.ends_with("*/")
                        && l.split_whitespace().next().is_some_and(super::id))
        })
    {
        return;
    }
    let ret = tail[4..].to_string();
    let mut a = mid - 1;
    let mut b = n - 3;
    while a > start + 1 && b > mid + 1 && lines[a - 1] == lines[b - 1] {
        a -= 1;
        b -= 1;
    }
    let mut out = lines[..a].to_vec();
    if b != mid + 1 {
        out.extend_from_slice(&lines[mid..b]);
    }
    out.push("    }".into());
    out.extend(lines[a..mid - 1].iter().map(|l| l[4..].to_string()));
    out.push(ret);
    out.push("}".into());
    *lines = out;
}

// A one-shot block at function end represents jumps to a shared epilogue.
// Inline only a small restore sequence. A real nested loop, switch, label,
// or block-local declaration could change the target or scope of a break.
fn terminal_guards(lines: &mut Vec<String>) {
    let n = lines.len();
    if n < 6 || lines[n - 1] != "}" || !lines[n - 2].starts_with("    return ") {
        return;
    }
    let Some(end) = lines.iter().rposition(|s| s == "    } while (0);") else {
        return;
    };
    let Some(start) = lines[..end].iter().rposition(|s| s == "    do {") else {
        return;
    };
    if end >= n - 2 || n - end > 7 || !lines[end + 1..n - 2].iter().all(|s| restore(s)) {
        return;
    }
    let inner = &lines[start + 1..end];
    if inner.iter().any(|s| {
        let t = s.trim_start();
        indent(s) < 8
            || t.ends_with(':')
            || t.contains("goto ")
            || t.contains("continue;")
            || [
                "while ",
                "switch ",
                "do {",
                "for ",
                "unsigned ",
                "signed ",
                "_Bool ",
                "void ",
                "extern ",
            ]
            .iter()
            .any(|p| t.starts_with(p))
            || (t.contains("break;")
                && t != "break;"
                && !(t.starts_with("if (") && t.ends_with(") break;")))
    }) {
        return;
    }
    let count = inner.iter().filter(|s| s.ends_with("break;")).count();
    if count == 0 || count * (n - end - 2) > 16 {
        return;
    }
    let mut out = lines[..start].to_vec();
    for s in inner {
        if let Some(prefix) = s[4..].strip_suffix("break;") {
            let conditional = !prefix.trim().is_empty();
            if conditional {
                out.push(format!("{prefix}{{"));
            }
            let extra = indent(s) - 8 + if conditional { 4 } else { 0 };
            out.extend(
                lines[end + 1..n - 1]
                    .iter()
                    .map(|l| format!("{:extra$}{l}", "")),
            );
            if conditional {
                out.push(format!("{:width$}}}", "", width = indent(s) - 4));
            }
        } else {
            out.push(s[4..].into());
        }
    }
    out.extend_from_slice(&lines[end + 1..]);
    *lines = out;
}

// A one-shot scope with a single guarded escape is a short-circuit
// condition. Evaluate any loads in the right operand only on that path.
fn short_guard(lines: &mut Vec<String>) {
    let mut i = 0;
    while i < lines.len() {
        let start = i;
        i += 1;
        if lines[start] != "    do {" {
            continue;
        }
        let Some(end) = (i..lines.len()).find(|&k| indent(&lines[k]) <= 4) else {
            continue;
        };
        if lines[end] != "    } while (0);" {
            continue;
        }
        let Some(open) = (i..end).find(|&k| lines[k].starts_with("        if (")) else {
            continue;
        };
        let Some(lhs) = lines[open]
            .strip_prefix("        if (")
            .and_then(|v| v.strip_suffix(") {"))
        else {
            continue;
        };
        let Some(close) = (open + 1..end).find(|&k| indent(&lines[k]) <= 8) else {
            continue;
        };
        if close < open + 2 || close > open + 5 || close + 1 >= end || lines[close] != "        }" {
            continue;
        }
        let Some(rhs) = lines[close - 1]
            .strip_prefix("            if (")
            .and_then(|v| v.strip_suffix(") break;"))
        else {
            continue;
        };
        if !lines[open + 1..close - 1].iter().all(|s| assignment(s))
            || !lines[i..open]
                .iter()
                .chain(&lines[close + 1..end])
                .all(|s| {
                    indent(s) == 8
                        && (assignment(s) || s.trim_start().starts_with("(*") && s.ends_with(';'))
                })
            || lhs.contains(['"', ';'])
            || rhs.contains(['"', ';'])
        {
            continue;
        }
        let mut cond = lines[open + 1..close - 1]
            .iter()
            .map(|s| format!("({})", s.trim().trim_end_matches(';')))
            .collect::<Vec<_>>();
        cond.push(format!("!({rhs})"));
        let test = format!("    if (!({lhs}) || ({})) {{", cond.join(", "));
        if test.len() > 360 {
            continue;
        }
        let mut out = lines[i..open]
            .iter()
            .map(|s| s[4..].to_owned())
            .collect::<Vec<_>>();
        out.push(test);
        out.extend_from_slice(&lines[close + 1..end]);
        out.push("    }".to_owned());
        lines.splice(start..=end, out);
    }
}

pub(super) fn simplify(mut lines: Vec<String>) -> String {
    super::predicates::boolean_joins(&mut lines);
    super::decisions::simplify(&mut lines);
    short_guard(&mut lines);
    terminal_guards(&mut lines);
    super::decisions::select_tail(&mut lines);
    loop_exit(&mut lines);
    for i in 0..lines.len() {
        if lines[i].trim_start() != "while (1) {" {
            continue;
        }
        let d = indent(&lines[i]);
        if let Some(end) = (i + 1..lines.len()).find(|&j| indent(&lines[j]) <= d)
            && lines[end].trim_start() == "}"
        {
            header(&mut lines, i, end)
        }
    }
    lines.retain(|l| !l.is_empty());
    terminal(&mut lines);
    cold_exit(&mut lines);
    common_tail(&mut lines);
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_order_and_bypasses() {
        let lines = [
            "    while (1) {",
            "        a = b;",
            "        c = a;",
            "        if (c == 0) break;",
            "        continue;",
            "    }",
        ];
        let result = simplify(lines.map(String::from).into());
        assert!(result.contains("while ((a = b), (c = a), !(c == 0))"));
        let mut nested = lines.map(String::from);
        nested[4] = "    loc_1:".into();
        assert!(simplify(nested.into()).contains("if (c == 0) break;"));
    }

    #[test]
    fn shared_tail_is_moved_once_and_only_for_matching_targets() {
        let input = [
            "    if (x) {",
            "        x = 1;",
            "        y = x;",
            "        return f(y); /* tail 0x10 */",
            "    } else {",
            "        y = x;",
            "        return f(y); /* tail 0x20 */",
            "    }",
            "}",
        ];
        let out = simplify(input.map(String::from).into());
        assert_eq!(
            out,
            "    if (x) {\n        x = 1;\n    }\n    y = x;\n    return f(y);\n}\n"
        );
        let mut other = input.map(String::from);
        other[6] = other[6].replace("f(y)", "g(y)");
        assert_eq!(simplify(other.clone().into()), other.join("\n") + "\n");
    }
    #[test]
    fn cold_exit_needs_a_proven_termination() {
        let input = [
            "    x = 1;",
            "    if (x) return y;",
            "    log();",
            "    stop(); /* noreturn 0x44 */",
            "}",
        ];
        let out = simplify(input.map(String::from).into());
        assert!(out.contains("if (!(x)) {") && out.ends_with("    return y;\n}\n"));
        let mut other = input.map(String::from);
        other[3] = "    stop();".into();
        assert_eq!(simplify(other.clone().into()), other.join("\n") + "\n");
    }

    #[test]
    fn cleanup_runs_after_the_only_loop_exit() {
        let input = [
            "    while (1) {",
            "        x = next();",
            "        if (x == 0) {",
            "            rsp = rbp;",
            "            return x;",
            "        }",
            "        use_value(x);",
            "    }",
            "}",
        ];
        let result = simplify(input.map(String::from).into());
        assert!(result.contains("while ((x = next()), !(x == 0))"));
        assert!(result.ends_with("    }\n    rsp = rbp;\n    return x;\n}\n"));
        let mut other = input.map(String::from);
        other[6] = "        if (skip) break;".into();
        assert_eq!(simplify(other.clone().into()), other.join("\n") + "\n");
    }

    #[test]
    fn terminal_guards_preserve_restore_and_nested_breaks() {
        let input = [
            "    do {",
            "        if (x) break;",
            "        x = 1;",
            "    } while (0);",
            "    rsp += 8;",
            "    return x;",
            "}",
        ];
        let result = simplify(input.map(String::from).into());
        assert_eq!(result.matches("rsp += 8;").count(), 2);
        assert!(!result.contains("break;"));
        let mut nested = input.map(String::from).to_vec();
        nested.splice(
            1..2,
            [
                "        while (x) {",
                "            if (y) break;",
                "        }",
            ]
            .map(String::from),
        );
        assert_eq!(simplify(nested.clone()), nested.join("\n") + "\n");
    }
}
