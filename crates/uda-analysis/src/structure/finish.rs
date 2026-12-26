//! Normalize only complete constructs emitted by the region printer.
//! Work from the inside out, leaving labelled or unusually indented
//! arms alone. Never move an expression across a test.
fn indent(l: &str) -> usize {
    l.len() - l.trim_start().len()
}

fn transfer(line: &str) -> bool {
    matches!(line, "break;" | "continue;" | "return;")
        || (line.ends_with(';') && (line.starts_with("return ") || line.starts_with("goto ")))
}

pub(super) fn write(out: &mut String, body: &str) {
    if !body.contains("if (") && !body.contains(" = ") {
        out.push_str(body);
        return;
    }
    let mut lines: Vec<_> = body.lines().map(String::from).collect();
    for i in (1..lines.len()).rev() {
        if lines[i].trim_start() != "} else {" {
            continue;
        }
        let depth = indent(&lines[i]);
        let then_exit = indent(&lines[i - 1]) == depth + 4 && transfer(lines[i - 1].trim_start());
        let Some(end) = (i + 1..lines.len().min(i + 130))
            .find(|&j| !lines[j].is_empty() && indent(&lines[j]) <= depth)
        else {
            continue;
        };
        if indent(&lines[end]) != depth || lines[end].trim_start() != "}" || end == i + 1 {
            continue;
        }
        let arm = &lines[i + 1..end];
        if arm
            .iter()
            .any(|l| !l.is_empty() && (indent(l) < depth + 4 || l.trim_end().ends_with(':')))
        {
            continue;
        }
        // Inner rewrites leave holes to keep the scan linear. Match
        // only the surviving lines of a complete nested conditional.
        let arm: Vec<_> = arm.iter().filter(|l| !l.is_empty()).collect();
        let Some(first) = arm.first() else { continue };
        let first = first.trim_start();
        let chain = first.starts_with("if (")
            && first.ends_with(") {")
            && indent(arm[0]) == depth + 4
            && arm.last().unwrap().trim_start() == "}"
            && indent(arm.last().unwrap()) == depth + 4
            && arm.len() >= 2
            && arm[1..arm.len() - 1].iter().all(|l| {
                indent(l) > depth + 4
                    || (indent(l) == depth + 4
                        && (l.trim_start() == "} else {"
                            || l.trim_start().starts_with("} else if (")))
            });
        if then_exit {
            lines[i].truncate(depth + 1);
            for l in &mut lines[i + 1..end] {
                if !l.is_empty() {
                    l.drain(..4);
                }
            }
            lines[end].clear();
        } else if chain {
            let header = format!("{:depth$}}} else ", "");
            lines[i] = header + first;
            lines[i + 1].clear();
            for l in &mut lines[i + 2..end] {
                if !l.is_empty() {
                    l.drain(..4);
                }
            }
            lines[end].clear();
        }
    }
    super::readable::simplify(&mut lines);
    lines.retain(|l| !l.is_empty());
    super::predicates::compact(&mut lines);
    if body.contains("switch (") {
        flatten_cases(&mut lines);
        lines.retain(|l| !l.is_empty());
    }
    let mut iter = lines.as_slice();
    while let [line, rest @ ..] = iter {
        if let [exit, close, tail @ ..] = rest
            && line.trim_start().starts_with("if (")
            && let Some(test) = line.strip_suffix(" {")
            && indent(exit) == indent(line) + 4
            && indent(close) == indent(line)
            && close.trim_start() == "}"
            && transfer(exit.trim_start())
            && test.len() + 1 + exit.trim_start().len() <= 104
        {
            out.push_str(test);
            out.push(' ');
            out.push_str(exit.trim_start());
            iter = tail;
        } else {
            out.push_str(line);
            iter = rest;
        }
        out.push('\n');
    }
}

// A transfer at the very end of an if arm is redundant when the
// enclosing construct already takes that edge. Only descend through
// matched if/else pairs, never across a loop, switch or label.
pub(super) fn fallthrough(lines: &mut [String], action: &str, depth: usize) {
    let Some((end, prefix)) = lines.split_last_mut() else {
        return;
    };
    if indent(end) != depth || depth > 40 {
        return;
    }
    if end.trim_start() == action {
        if !prefix.is_empty() && !prefix.last().unwrap().ends_with(':') {
            end.clear();
        }
        return;
    }
    if end.trim_start() != "}" {
        return;
    }
    let Some(pos) = prefix.iter().rposition(|l| indent(l) <= depth) else {
        return;
    };
    if indent(&prefix[pos]) != depth {
        return;
    }
    let (left, right) = prefix.split_at_mut(pos);
    let head = right[0].trim_start();
    if head.starts_with("if (") && head.ends_with(") {") {
        fallthrough(&mut right[1..], action, depth + 4);
    } else if head == "} else {" {
        let Some(start) = left.iter().rposition(|l| indent(l) <= depth) else {
            return;
        };
        if indent(&left[start]) != depth || !left[start].trim_start().starts_with("if (") {
            return;
        }
        fallthrough(&mut left[start + 1..], action, depth + 4);
        fallthrough(&mut right[1..], action, depth + 4);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_exit_flattens_only_its_own_continuation() {
        let mut text = String::new();
        write(
            &mut text,
            "    if (bad) {\n        return 1;\n    } else {\n        use_item();\n    }\n    done();\n",
        );
        assert_eq!(
            text,
            "    if (bad) return 1;\n    use_item();\n    done();\n"
        );
        let labelled = "    if (bad) {\n        return 1;\n    } else {\n    loc_d:\n        use_item();\n    }\n";
        text.clear();
        write(&mut text, labelled);
        assert_eq!(text, labelled);
    }

    #[test]
    fn chain_requires_a_complete_arm() {
        let mut text = String::new();
        let input = "    if (one) {\n        first();\n    } else {\n        if (two) {\n            second();\n        }\n    }\n";
        write(&mut text, input);
        assert!(text.contains("} else if (two) {\n        second();"));
        let extra = input.replace("        }\n", "        }\n        always();\n");
        text.clear();
        write(&mut text, &extra);
        assert_eq!(text, extra);
    }

    #[test]
    fn only_implicit_tail_transfers_disappear() {
        let mut lines = vec![
            "if (test) {",
            "    work();",
            "    break;",
            "} else {",
            "    while (true) {",
            "        more();",
            "        break;",
            "    }",
            "}",
        ]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
        fallthrough(&mut lines, "break;", 0);
        assert!(lines[2].is_empty());
        assert_eq!(lines[6], "        break;");
    }
}

// A case needs a separate scope for declarations. Allow only familiar
// statement forms at its outer depth. Leave unfamiliar syntax alone.
fn case_statement(line: &str) -> bool {
    let t = line.trim();
    if matches!(
        t,
        "break;" | "continue;" | "return;" | "}" | "} else {" | "/* fall through */"
    ) || ["if (", "} else if (", "goto ", "return "]
        .iter()
        .any(|prefix| t.starts_with(prefix))
    {
        return true;
    }
    let n = t
        .bytes()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
        .count();
    n > 0
        && t.ends_with(';')
        && (t[n..].starts_with('(')
            || [" = ", " += ", " -= ", " *= ", " ^= ", " |= ", " &= "]
                .iter()
                .any(|op| t[n..].starts_with(op)))
}
fn flatten_cases(lines: &mut [String]) {
    for i in 1..lines.len() {
        let d = indent(&lines[i]);
        if lines[i].trim_start() != "{"
            || indent(&lines[i - 1]) != d
            || !lines[i - 1].trim_start().starts_with("case ")
            || !lines[i - 1].ends_with(':')
        {
            continue;
        }
        let Some(end) = (i + 1..lines.len()).find(|&k| indent(&lines[k]) <= d) else {
            continue;
        };
        if end <= i + 1 || indent(&lines[end]) != d || lines[end].trim_start() != "}" {
            continue;
        }
        if lines[i + 1..end]
            .iter()
            .all(|l| indent(l) > d + 4 || (indent(l) == d + 4 && case_statement(l)))
        {
            lines[i].clear();
            lines[end].clear();
        }
    }
}

#[test]
fn only_statement_cases_lose_their_scope() {
    for (body, scoped) in [
        ("save(x);", false),
        ("x += 3;", false),
        ("bits32 x = read();", true),
        ("ptr<item> p;", true),
        ("struct object o;", true),
    ] {
        let mut lines =
            ["case 1:", "{", &format!("    {body}"), "    break;", "}"].map(str::to_owned);
        flatten_cases(&mut lines);
        assert_eq!(lines[1] == "{", scoped);
        assert_eq!(lines[4] == "}", scoped);
    }
}
