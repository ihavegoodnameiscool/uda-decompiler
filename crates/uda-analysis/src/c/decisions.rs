//! Recover common compiler shapes in scalar C. Restrict captures to
//! simple statements to exclude shadowing, labels and alternate entries.
use super::control::{assignment, indent, restore};
use super::id;

fn simple(l: &str) -> bool {
    let t = l.trim_start();
    assignment(l)
        || (t.starts_with("(*") && t.ends_with(';') && !t.contains(['{', '}']))
        || (t.split_once(" = ").is_some_and(|(n, _)| id(n))
            && t.ends_with("*/")
            && !t.contains("noreturn"))
}

// Nested short-circuit test producing a boolean via a one-shot scope.
// Move each conditional load into the right operand, in machine order.
fn boolean(lines: &mut Vec<String>, start: usize, end: usize) -> bool {
    let d = indent(&lines[start]);
    if end < start + 7 || !lines[end].trim_start().eq("} while (0);") {
        return false;
    }
    let Some((dst, "0;")) = lines[end - 1].trim().split_once(" = ") else {
        return false;
    };
    if !id(dst)
        || lines[end - 2].trim() != "}"
        || lines[end - 3].trim() != "}"
        || lines[end - 4].trim() != "break;"
        || lines[end - 5].trim() != format!("{dst} = 1;")
    {
        return false;
    }
    let test = |s: &String| {
        s.trim_start()
            .strip_prefix("if (")
            .and_then(|s| s.strip_suffix(") {"))
            .filter(|s| !s.contains([';', '"']))
            .map(str::to_owned)
    };
    let Some(rhs) = test(&lines[end - 6]) else {
        return false;
    };
    let Some(open) = (start + 1..end - 6).find(|&j| test(&lines[j]).is_some()) else {
        return false;
    };
    let Some(lhs) = test(&lines[open]) else {
        return false;
    };
    if !lines[start + 1..open]
        .iter()
        .all(|s| indent(s) == d + 4 && simple(s))
        || !lines[open + 1..end - 6]
            .iter()
            .all(|s| indent(s) == d + 8 && assignment(s))
        || [8, 12, 12, 8, 4, 4]
            .iter()
            .enumerate()
            .any(|(i, k)| indent(&lines[end - 6 + i]) != d + k)
    {
        return false;
    }
    let mut rhs_steps = lines[open + 1..end - 6]
        .iter()
        .map(|s| format!("({})", s.trim().trim_end_matches(';')))
        .collect::<Vec<_>>();
    rhs_steps.push(format!("({rhs})"));
    let value = format!("{:d$}{dst} = ({lhs}) && ({});", "", rhs_steps.join(", "));
    if value.len() > 420 {
        return false;
    }
    let mut result = lines[start + 1..open]
        .iter()
        .map(|s| s[4..].to_string())
        .collect::<Vec<_>>();
    result.push(value);
    lines.splice(start..=end, result);
    true
}

// Trees of nested success checks often share an epilogue. Extract the
// short failure arms into early returns, without copying any calls.
fn failures(lines: &mut Vec<String>) {
    let n = lines.len();
    if n < 10 || lines[n - 1] != "}" || !lines[n - 2].starts_with("    return ") {
        return;
    }
    let Some(mut end) = lines.iter().rposition(|s| s == "    }") else {
        return;
    };
    if n - end > 7 || !lines[end + 1..n - 2].iter().all(|s| restore(s)) {
        return;
    }
    let epilogue = &lines[end + 1..n - 1];
    let mut guards = vec![];
    for depth in 1..=5 {
        let d = depth * 4;
        if lines[end].trim() != "}" || indent(&lines[end]) != d {
            break;
        }
        let Some(mid) = (0..end).rev().find(|&i| indent(&lines[i]) <= d) else {
            break;
        };
        if lines[mid].trim() != "} else {"
            || indent(&lines[mid]) != d
            || end - mid > 5
            || end == mid + 1
            || !lines[mid + 1..end]
                .iter()
                .all(|s| indent(s) == d + 4 && assignment(s))
        {
            break;
        }
        let Some(open) = (0..mid).rev().find(|&i| indent(&lines[i]) <= d) else {
            break;
        };
        let Some(test) = lines[open]
            .trim()
            .strip_prefix("if (")
            .and_then(|s| s.strip_suffix(") {"))
        else {
            break;
        };
        if indent(&lines[open]) != d || test.contains([';', '"']) || mid <= open + 1 {
            break;
        }
        guards.push((open, mid, end, test));
        end = mid - 1;
    }
    if guards.len() < 2 {
        return;
    }
    let mut out = vec![];
    let mut a = 0;
    for (level, &(open, mid, last, test)) in guards.iter().enumerate() {
        if a > open
            || level > 0
                && !lines[a..open]
                    .iter()
                    .all(|l| simple(l) && indent(l) == 4 + 4 * level)
        {
            return;
        }
        out.extend(lines[a..open].iter().map(|s| s[4 * level..].to_string()));
        out.push(format!("    if (!({test})) {{"));
        out.extend(
            lines[mid + 1..last]
                .iter()
                .map(|s| s[4 * level..].to_string()),
        );
        out.extend(epilogue.iter().map(|s| format!("    {s}")));
        out.push("    }".into());
        a = open + 1;
    }
    let offset = 4 * guards.len();
    if a > end
        || !lines[a..=end]
            .iter()
            .all(|s| indent(s) == offset + 4 && simple(s))
    {
        return;
    }
    out.extend(lines[a..=end].iter().map(|s| s[offset..].to_string()));
    out.extend_from_slice(epilogue);
    out.push("}".into());
    *lines = out;
}
pub(super) fn simplify(lines: &mut Vec<String>) {
    for i in (0..lines.len()).rev() {
        if lines[i].trim() != "do {" {
            continue;
        }
        if let Some(j) = (i + 1..lines.len()).find(|&j| indent(&lines[j]) <= indent(&lines[i])) {
            boolean(lines, i, j);
        }
    }
    failures(lines);
    sentinel_loop(lines);
    early_exit(lines);
    bool_assignments(lines);
    poll(lines);
}

// A terminal loop with a success path ending in continue and two constant
// result assignments. Preserve the header side effects on the last test,
// and execute the same epilogue for each return.
fn sentinel_loop(lines: &mut Vec<String>) {
    let n = lines.len();
    if n < 11 || lines[n - 2] != "    }" || lines[n - 1] != "}" {
        return;
    }
    let Some(start) = lines.iter().rposition(|s| s == "    while (1) {") else {
        return;
    };
    let Some(mid) = (start + 1..n - 2).find(|&j| lines[j] == "        } else {") else {
        return;
    };
    let Some(open) = (start + 1..mid).find(|&j| !assignment(&lines[j])) else {
        return;
    };
    if open + 3 >= mid || open > start + 5 || mid + 4 >= n - 2 || lines[mid + 2] != "        }" {
        return;
    }
    let Some(condition) = lines[open]
        .strip_prefix("        if (")
        .and_then(|s| s.strip_suffix(") {"))
    else {
        return;
    };
    let Some(again) = lines[mid - 2]
        .strip_prefix("            if (")
        .and_then(|s| s.strip_suffix(") continue;"))
    else {
        return;
    };
    let Some(result) = lines[n - 3]
        .strip_prefix("        return ")
        .and_then(|s| s.strip_suffix(';'))
    else {
        return;
    };
    if !id(result)
        || !lines[open + 1..mid - 2]
            .iter()
            .all(|s| indent(s) == 12 && simple(s))
        || !lines[mid + 3..n - 3]
            .iter()
            .all(|s| restore(s) || s.trim_start().starts_with("ebx = (*(unsigned int *)"))
        || ![&lines[mid - 1], &lines[mid + 1]].iter().all(|s| {
            s.trim()
                .strip_prefix(result)
                .and_then(|v| v.strip_prefix(" = "))
                .and_then(|v| v.strip_suffix(';'))
                .is_some_and(|v| v.parse::<u32>().is_ok())
        })
        || condition.contains([';', '"'])
        || again.contains([';', '"'])
    {
        return;
    }
    let mut steps = lines[start + 1..open]
        .iter()
        .map(|s| format!("({})", s.trim().trim_end_matches(';')))
        .collect::<Vec<_>>();
    steps.push(format!("({condition})"));
    let test = format!("    while ({}) {{", steps.join(", "));
    if test.len() > 360 {
        return;
    }
    let mut out = lines[..start].to_vec();
    out.push(test);
    out.extend(lines[open + 1..mid - 2].iter().map(|s| s[4..].to_string()));
    out.push(format!("        if (!({again})) {{"));
    out.push(lines[mid - 1].clone());
    out.extend(lines[mid + 3..n - 2].iter().map(|s| format!("    {s}")));
    out.push("        }".into());
    out.push("    }".into());
    out.push(lines[mid + 1][8..].into());
    out.extend(lines[mid + 3..n - 2].iter().map(|s| s[4..].into()));
    out.push("}".into());
    *lines = out;
}

// When the final decision has a long nested branch and a short alternative,
// bring the short alternative forward, leaving the main path unindented.
// No values declared in either arm may shadow the result or the epilogue.
fn early_exit(lines: &mut Vec<String>) {
    let n = lines.len();
    if n < 9 || lines[n - 1] != "}" || !lines[n - 2].starts_with("    return ") {
        return;
    }
    let Some(close) = lines.iter().rposition(|s| s == "    }") else {
        return;
    };
    if n - close > 7 || !lines[close + 1..n - 2].iter().all(|s| restore(s)) {
        return;
    }
    let Some(mid) = (0..close).rev().find(|&i| indent(&lines[i]) <= 4) else {
        return;
    };
    if lines[mid] != "    } else {" || mid + 2 > close || close - mid > 18 {
        return;
    }
    let Some(open) = (0..mid).rev().find(|&i| indent(&lines[i]) <= 4) else {
        return;
    };
    let Some(test) = lines[open]
        .strip_prefix("    if (")
        .and_then(|s| s.strip_suffix(") {"))
    else {
        return;
    };
    if test.contains([';', '"'])
        || mid - open < 2 * (close - mid)
        || !lines[open + 1..mid]
            .iter()
            .any(|s| s.starts_with("        if ("))
        || lines[open + 1..mid]
            .iter()
            .chain(&lines[mid + 1..close])
            .any(|l| {
                let t = l.trim_start();
                indent(l) < 8
                    || t.contains("goto ")
                    || t.contains("return ")
                    || t.ends_with(':')
                    || ["unsigned ", "signed ", "_Bool ", "void ", "extern "]
                        .iter()
                        .any(|p| t.starts_with(p))
            })
        || !lines[mid + 1..close].iter().all(|l| indent(l) == 8)
    {
        return;
    }
    let mut out = lines[..open].to_vec();
    out.push(format!("    if (!({test})) {{"));
    out.extend_from_slice(&lines[mid + 1..close]);
    out.extend(lines[close + 1..n - 1].iter().map(|l| format!("    {l}")));
    out.push("    }".into());
    out.extend(lines[open + 1..mid].iter().map(|s| s[4..].to_string()));
    out.extend_from_slice(&lines[close + 1..]);
    *lines = out;
}

fn condition(l: &str) -> Option<&str> {
    l.trim_start()
        .strip_prefix("if (")?
        .strip_suffix(") {")
        .filter(|s| !s.contains([';', '"']))
}

// A pair of tests selecting two constants with an identical cleanup.
// Keep the right-hand load conditional, preserving both early exits.
pub(super) fn select_tail(lines: &mut Vec<String>) {
    let n = lines.len();
    if n < 13 || lines[n - 1] != "}" {
        return;
    }
    let Some(dst) = lines[n - 2]
        .strip_prefix("    return ")
        .and_then(|s| s.strip_suffix(';'))
        .filter(|s| id(s))
    else {
        return;
    };
    let Some(close) = lines.iter().rposition(|l| l == "    }") else {
        return;
    };
    if close < 8
        || n - close > 8
        || close + 3 >= n
        || lines[close - 1] != "        }"
        || !lines[close + 2..n - 2].iter().all(|s| restore(s))
    {
        return;
    }
    let k = n - close - 3;
    if close < k + 5 {
        return;
    }
    let inner = close - k - 3;
    if !lines[inner + 2..close - 1]
        .iter()
        .map(|s| s.strip_prefix("        "))
        .eq(lines[close + 2..n - 1].iter().map(|s| Some(s.as_str())))
    {
        return;
    }
    let Some(rhs) = condition(&lines[inner]) else {
        return;
    };
    let Some(lhs) = condition(&lines[inner - 2]) else {
        return;
    };
    if indent(&lines[inner - 2]) != 4
        || indent(&lines[inner]) != 8
        || !assignment(&lines[inner - 1])
    {
        return;
    }
    let number = |s: &String| {
        s.trim()
            .strip_prefix(dst)?
            .strip_prefix(" = ")?
            .strip_suffix(';')
            .filter(|s| {
                s.parse::<u64>().is_ok()
                    || s.strip_prefix("0x")
                        .is_some_and(|v| u64::from_str_radix(v, 16).is_ok())
            })
            .map(str::to_owned)
    };
    let (Some(yes), Some(no)) = (number(&lines[inner + 1]), number(&lines[close + 1])) else {
        return;
    };
    let load = lines[inner - 1].trim().trim_end_matches(';');
    let mut out = lines[..inner - 2].to_vec();
    out.push(format!("    if (({lhs}) && (({load}), ({rhs}))) {{"));
    out.push(format!("        {dst} = {yes};"));
    out.extend(lines[close + 2..n - 1].iter().map(|s| format!("    {s}")));
    out.push("    }".into());
    out.push(format!("    {dst} = {no};"));
    out.extend_from_slice(&lines[close + 2..]);
    *lines = out;
}

// Extract the completed and timed-out paths of a polling loop. The test
// prefix must be straight-line, and only one back edge can remain.
fn poll(lines: &mut Vec<String>) {
    let n = lines.len();
    if n < 12 || lines[n - 2] != "    }" || lines[n - 1] != "}" {
        return;
    }
    let Some(start) = lines.iter().rposition(|s| s == "    while (1) {") else {
        return;
    };
    let Some(open) = (start + 1..n - 2).find(|&i| !assignment(&lines[i])) else {
        return;
    };
    let Some(test) = condition(&lines[open]) else {
        return;
    };
    if open > start + 7 || indent(&lines[open]) != 8 {
        return;
    }
    let Some(mid) = (open + 1..n - 2).find(|&i| indent(&lines[i]) <= 8) else {
        return;
    };
    if lines[mid] != "        } else {"
        || mid <= open + 1
        || !lines[open + 1..mid]
            .iter()
            .all(|s| indent(s) == 12 && simple(s))
    {
        return;
    }
    let Some(close) = (mid + 1..n - 2).find(|&i| indent(&lines[i]) <= 8) else {
        return;
    };
    if lines[close] != "        }" || !lines[n - 3].starts_with("        return ") || close >= n - 3
    {
        return;
    }
    let Some(back) = (mid + 1..close).find(|&i| lines[i].ends_with(") continue;")) else {
        return;
    };
    let Some(again) = lines[back]
        .strip_prefix("            if (")
        .and_then(|s| s.strip_suffix(") continue;"))
    else {
        return;
    };
    if lines[start + 1..n - 2]
        .iter()
        .filter(|s| s.contains("continue;"))
        .count()
        != 1
        || lines[start + 1..n - 2].iter().any(|s| {
            s.contains("goto ")
                || s.contains("break;")
                || s.ends_with(':')
                || s.contains("while ")
                || s.contains("switch ")
        })
        || !lines[mid + 1..back]
            .iter()
            .all(|s| indent(s) == 12 && simple(s))
        || !lines[close + 1..n - 3].iter().all(|s| assignment(s))
    {
        return;
    }
    let mut steps = lines[start + 1..open]
        .iter()
        .map(|s| format!("({})", s.trim().trim_end_matches(';')))
        .collect::<Vec<_>>();
    steps.push(format!("!({test})"));
    let guard = format!("    while ({}) {{", steps.join(", "));
    if guard.len() > 460 {
        return;
    }
    let mut out = lines[..start].to_vec();
    out.push(guard);
    out.extend(lines[mid + 1..back].iter().map(|s| s[4..].to_string()));
    out.push(format!("        if (!({again})) {{"));
    out.extend_from_slice(&lines[back + 1..close]);
    out.extend(lines[close + 1..n - 2].iter().map(|s| format!("    {s}")));
    out.push("        }".into());
    out.push("    }".into());
    out.extend(lines[open + 1..mid].iter().map(|s| s[8..].to_string()));
    out.extend(lines[close + 1..n - 2].iter().map(|s| s[4..].to_string()));
    out.push("}".into());
    *lines = out;
}

fn bool_assignments(lines: &mut Vec<String>) {
    for i in (0..lines.len().saturating_sub(4)).rev() {
        if i + 4 >= lines.len() || lines[i + 2].trim() != "} else {" || lines[i + 4].trim() != "}" {
            continue;
        }
        let Some(test) = condition(&lines[i]) else {
            continue;
        };
        let Some((dst, v)) = lines[i + 1].trim().split_once(" = ") else {
            continue;
        };
        if !id(dst)
            || !matches!(v, "0;" | "1;")
            || lines[i + 3].trim() != format!("{dst} = {};", u8::from(v == "0;"))
        {
            continue;
        }
        let d = indent(&lines[i]);
        let op = if v == "0;" { "!" } else { "!!" };
        let result = format!("{:d$}{dst} = {op}({test});", "");
        lines.splice(i..i + 5, [result]);
    }
}

// A failed full-width nonzero check already leaves the tested register
// zero. This is unsafe for subregister tests on a wider machine.
pub(super) fn redundant_zero(lines: &mut Vec<String>) {
    for mid in (0..lines.len().saturating_sub(2)).rev() {
        if mid + 2 >= lines.len() || lines[mid].trim() != "} else {" || lines[mid + 2].trim() != "}"
        {
            continue;
        }
        let Some(reg) = lines[mid + 1]
            .trim()
            .strip_suffix(" = 0;")
            .filter(|r| super::register(r))
        else {
            continue;
        };
        let d = indent(&lines[mid]);
        let Some(open) = (0..mid).rev().find(|&j| indent(&lines[j]) <= d) else {
            continue;
        };
        // Keep both exit assignments visible to the loop structurer
        // when a continue bypasses the join.
        if indent(&lines[open]) == d
            && !lines[open + 1..mid]
                .iter()
                .any(|s| s.ends_with("continue;"))
            && lines[open].trim() == format!("if (((unsigned int)({reg})) != 0) {{")
            && indent(&lines[mid + 1]) == d + 4
            && indent(&lines[mid + 2]) == d
        {
            lines.drain(mid..mid + 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(source: &str) -> String {
        let mut lines: Vec<_> = source.lines().map(str::to_owned).collect();
        simplify(&mut lines);
        lines.join("\n")
    }
    #[test]
    fn only_conditional_loads_on_right() {
        let input = "    do {
        if (p) {
            x = load(p);
            if (x) {
                ok = 1;
                break;
            }
        }
        ok = 0;
    } while (0);";
        assert_eq!(run(input), "    ok = (p) && ((x = load(p)), (x));");
        for edit in ["other = 0;", "ok = 2;"] {
            let bad = input.replace("ok = 0;", edit);
            assert_eq!(run(&bad), bad);
        }
    }
    #[test]
    fn failure_chain_keeps_success_effects_in_order() {
        let input = "    if (a) {
        x = first();
        if (x) {
            x = second();
        } else {
            x = 2;
        }
    } else {
        x = 3;
    }
    rsp += 8;
    return x;
}";
        let result = run(input);
        assert_eq!(result.matches("rsp += 8;").count(), 3);
        assert!(result.find("x = 3;") < result.find("first()"));
        assert!(result.find("first()") < result.find("x = 2;"));
        assert!(result.find("x = 2;") < result.find("second()"));
        let shadow = input.replace("x = first()", "unsigned x = first()");
        assert_eq!(run(&shadow), shadow);
    }
    #[test]
    fn poll_has_two_exits_and_one_backedge() {
        let input = "    while (1) {
        ready = sample();
        if (ready) {
            x = read();
        } else {
            t = elapsed();
            if (t < limit) continue;
            x = timeout();
        }
        rsp += 8;
        return x;
    }
}";
        let out = run(input);
        assert!(out.contains("while ((ready = sample()), !(ready))"));
        assert_eq!(out.matches("rsp += 8;").count(), 2);
        assert_eq!(out.matches("timeout()").count(), 1);
        assert!(out.find("timeout()") < out.find("read()"));
        let extra = input.replace("x = timeout();", "if (retry) continue;");
        assert_eq!(run(&extra), extra);
    }
    #[test]
    fn sentinel_restores_on_both_paths() {
        let src = "    while (1) {
        n = next();
        if (n) {
            a = fetch();
            if (a) continue;
            err = 1;
        } else {
            err = 0;
        }
        rsp += 8;
        return err;
    }
}";
        let result = run(src);
        assert!(result.contains("while ((n = next()), (n))"));
        assert_eq!(result.matches("return err;").count(), 2);
        let wrong = src.replace("err = 0;", "other = 0;");
        assert_eq!(run(&wrong), wrong);
    }
    #[test]
    fn both_truth_orders_and_mismatched_destinations() {
        let src = "    if (f()) {
        a = 1;
    } else {
        a = 0;
    }";
        assert_eq!(run(src), "    a = !!(f());");
        assert_eq!(
            run(&src.replace('1', "2").replace('0', "1").replace('2', "0")),
            "    a = !(f());"
        );
        let changed = src.replace("a = 0;", "b = 0;");
        assert_eq!(run(&changed), changed);
    }

    #[test]
    fn conditional_cleanup_requires_identical_effects() {
        let input = [
            "    x = first();",
            "    if (x) {",
            "        t = x;",
            "        if (t < 4) {",
            "            x = 3;",
            "            rsp += 8;",
            "            return x;",
            "        }",
            "    }",
            "    x = 4;",
            "    rsp += 8;",
            "    return x;",
            "}",
        ];
        let mut lines = input.map(String::from).to_vec();
        select_tail(&mut lines);
        assert!(lines[1].contains("&& ((t = x), (t < 4))"));
        let mut mismatch = input.map(String::from).to_vec();
        mismatch[5] = "            rsp += 16;".into();
        select_tail(&mut mismatch);
        assert_eq!(mismatch.len(), input.len());
    }
    #[test]
    fn zero_fallthrough_is_register_specific() {
        let mut loop_exit = [
            "    if (((unsigned int)(r0)) != 0) {",
            "        if (ok) continue;",
            "        r0 = 1;",
            "    } else {",
            "        r0 = 0;",
            "    }",
        ]
        .map(String::from)
        .to_vec();
        redundant_zero(&mut loop_exit);
        assert_eq!(loop_exit.len(), 6);
        for (reg, left) in [("r0", 3), ("r1", 5)] {
            let mut lines = vec![
                "    if (((unsigned int)(r0)) != 0) {".into(),
                "        r0 = compute();".into(),
                "    } else {".into(),
                format!("        {reg} = 0;"),
                "    }".into(),
            ];
            redundant_zero(&mut lines);
            assert_eq!(lines.len(), left);
        }
    }
}
