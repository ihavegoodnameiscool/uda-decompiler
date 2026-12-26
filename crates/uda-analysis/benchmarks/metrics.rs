//! Lexical counters for the two printers on the fixed scalar corpus.
//! These measure visible syntax, not correctness or the necessity of a cast.
use serde::Serialize;

#[derive(Default, Serialize, Debug)]
pub struct Metrics {
    pub locals: usize,
    pub single_use: usize,
    pub casts: usize,
    pub gotos: usize,
    pub indirect_calls: usize,
    pub lines: usize,
    pub max_depth: usize,
    pub unknown_values: usize,
    pub deep_lines: usize,
    pub long_lines: usize,
    pub deep_expressions: usize,
    pub breaks: usize,
    pub continues: usize,
    pub one_shot: usize,
    pub for_loops: usize,
    pub updates: usize,
    pub indexed: usize,
    pub fields: usize,
    pub labels: usize,
}
fn ty(s: &str) -> bool {
    let t = s.trim().trim_end_matches('*').trim();
    let t = t
        .strip_prefix("unsigned ")
        .or_else(|| t.strip_prefix("signed "))
        .unwrap_or(t);
    matches!(
        t,
        "int"
            | "long"
            | "short"
            | "char"
            | "bool"
            | "__int64"
            | "__int32"
            | "__int16"
            | "__int8"
            | "_QWORD"
            | "_DWORD"
            | "_WORD"
            | "_BYTE"
            | "_BOOL8"
            | "_BOOL4"
            | "ptr"
            | "unknown"
    ) || t.starts_with("ptr<")
        || t.starts_with("record_")
        || ["i", "u", "bits"]
            .iter()
            .any(|p| matches!(t.strip_prefix(p), Some("8" | "16" | "32" | "64" | "128")))
}
fn closes_before_call(tail: &str) -> bool {
    let mut depth = 1;
    for (i, c) in tail.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return tail[i + 1..].trim_start().starts_with('(');
                }
            }
            _ => {}
        }
    }
    false
}
// A call PC can occur inside a condition. Resume counting after its
// closing delimiter, keeping newlines and ignoring quoted text.
fn syntax(body: &str) -> String {
    let mut text = String::with_capacity(body.len());
    let mut it = body.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '/' if it.peek() == Some(&'/') => {
                if it.by_ref().any(|x| x == '\n') {
                    text.push('\n');
                }
            }
            '/' if it.peek() == Some(&'*') => {
                it.next();
                text.push(' ');
                while let Some(x) = it.next() {
                    if x == '*' && it.peek() == Some(&'/') {
                        it.next();
                        break;
                    }
                    if x == '\n' {
                        text.push(x);
                    }
                }
            }
            '"' | '\'' => {
                text.push('0');
                while let Some(x) = it.next() {
                    if x == c {
                        break;
                    }
                    if x == '\\' {
                        it.next();
                    }
                    if x == '\n' {
                        text.push(x);
                        break;
                    }
                }
            }
            _ => text.push(c),
        }
    }
    text
}
pub fn count(body: &str) -> Metrics {
    let mut result = Metrics::default();
    let mut locals = Vec::new();
    let mut words = std::collections::BTreeMap::<&str, usize>::new();
    let mut writes = std::collections::BTreeMap::<&str, usize>::new();
    let body = syntax(body);
    let Some((_, code)) = body.split_once('{') else {
        return result;
    };
    let mut braces = 0usize;
    let mut parens = 0usize;
    for line in code.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut deep = false;
        for c in line.chars() {
            match c {
                '{' => braces += 1,
                '}' => braces = braces.saturating_sub(1),
                '(' => {
                    parens += 1;
                    deep |= parens >= 5;
                }
                ')' => parens = parens.saturating_sub(1),
                _ => {}
            }
        }
        result.lines += 1;
        result.max_depth = result.max_depth.max(braces);
        result.deep_lines += usize::from(braces >= 4);
        result.deep_expressions += usize::from(deep);
        result.long_lines += usize::from(line.chars().count() > 120);
        result.fields += line.matches("->").count();
        result.indexed += line.matches('[').count();
        result.labels +=
            usize::from(line.ends_with(':') && !line.starts_with("case ") && line != "default:");
        result.one_shot += usize::from(matches!(
            line,
            "} while (false);" | "} while (0);" | "} while ( 0 );"
        ));
        result.updates += usize::from(
            [" += ", " -= ", " *= ", " ^= ", " |= ", " &= ", "++", "--"]
                .iter()
                .any(|op| line.contains(op)),
        );
        let lhs = line.split('=').next().unwrap().trim().trim_end_matches(';');
        if let Some((t, var)) = lhs.rsplit_once(' ')
            && ty(t)
        {
            locals.push(var.trim_start_matches('*'));
        }
        // Include separate assignments in IDA, whose declarations typically
        // have no initializer. A read-modify-write still counts as a read.
        if let Some((left, _)) = line.split_once(" = ") {
            let dest = left
                .split_whitespace()
                .last()
                .unwrap_or("")
                .trim_start_matches('*');
            *writes.entry(dest).or_default() += 1;
        }
        for word in line
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .filter(|s| !s.is_empty())
        {
            *words.entry(word).or_default() += 1;
            result.unknown_values += usize::from(
                word.starts_with("unknown_entry_")
                    || matches!(
                        word,
                        "unknown_condition" | "unknown_after_call" | "indirect_jump" | "flags"
                    ),
            );
            result.gotos += usize::from(word == "goto");
            result.breaks += usize::from(word == "break");
            result.continues += usize::from(word == "continue");
            result.for_loops += usize::from(word == "for");
        }
        for (i, _) in line.match_indices('(') {
            let before = line[..i]
                .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            let tail = &line[i + 1..];
            if ty(before) || tail.split_once(')').is_some_and(|(kind, _)| ty(kind)) {
                result.casts += 1;
            }
            if tail.trim_start().starts_with('*') && closes_before_call(tail) {
                result.indirect_calls += 1;
            }
        }
    }
    result.locals = locals.len();
    result.single_use = locals
        .into_iter()
        .filter(|n| {
            let definitions = writes.get(n).copied().unwrap_or(0);
            // One assignment, one read. In UDA the assignment may also be
            // the declaration. Exclude counters and other repeatedly written names.
            let initialized = code.lines().any(|l| {
                l.trim().split_once(" = ").is_some_and(|(lhs, _)| {
                    lhs.rsplit_once(' ')
                        .is_some_and(|(t, v)| ty(t) && v.trim_start_matches('*') == *n)
                })
            });
            definitions == 1 && words.get(n).copied() == Some(if initialized { 2 } else { 3 })
        })
        .count();
    result
}
impl Metrics {
    pub fn add(&mut self, n: &Self) {
        self.locals += n.locals;
        self.single_use += n.single_use;
        self.casts += n.casts;
        self.gotos += n.gotos;
        self.indirect_calls += n.indirect_calls;
        self.lines += n.lines;
        self.max_depth = self.max_depth.max(n.max_depth);
        self.unknown_values += n.unknown_values;
        self.deep_lines += n.deep_lines;
        self.long_lines += n.long_lines;
        self.deep_expressions += n.deep_expressions;
        self.breaks += n.breaks;
        self.continues += n.continues;
        self.one_shot += n.one_shot;
        self.for_loops += n.for_loops;
        self.updates += n.updates;
        self.indexed += n.indexed;
        self.fields += n.fields;
        self.labels += n.labels;
    }
}
#[cfg(test)]
#[test]
fn declarations_comments_and_conversions() {
    let a =
        count("u32 test(ptr a) {\n bits32 loaded = load32(a); /* goto */\n return i32(loaded);\n}");
    let b = count("int test(int *a) {\n int v2; // eax\n v2 = *a;\n return (unsigned int)v2;\n}");
    for m in [a, b] {
        assert_eq!((m.locals, m.single_use, m.casts, m.gotos), (1, 1, 1, 0));
    }
    let deref = count("int f() { return (unsigned int)(*(_DWORD *)(a1 + 4) + a2); }");
    assert_eq!(deref.indirect_calls, 0);
    let c = count("int f() {\n goto done;\n return (*fn)(x);\n}");
    assert_eq!((c.indirect_calls, c.gotos), (1, 1));
}

#[test]
fn code_survives_inline_pc_comments() {
    let sample = count(
        r#"int f() {
        int value = 1;
        if (call("goto /* test */") /* 0x123 */ == value) goto done;
        /* goto
           target; */ done: return 0;
    }"#,
    );
    assert_eq!((sample.gotos, sample.locals, sample.single_use), (1, 1, 1));
}

#[test]
fn layout_metrics_ignore_literals_and_comments() {
    let m = count(
        r#"int f() {
        /* break; { x += 1; */ log("goto loc; ((((( continue; {");
        for (int i = 0; i < 9; i++) {
            if (a[b[c]]) break;
            x = f(g(h(j(k(i)))));
        }
    }"#,
    );
    assert_eq!(
        (m.gotos, m.breaks, m.continues, m.for_loops, m.updates),
        (0, 1, 0, 1, 1)
    );
    assert_eq!((m.indexed, m.deep_expressions, m.deep_lines), (2, 1, 0));
}

#[test]
fn counts_visible_uncertainty_and_maximum_nesting() {
    let x = count("f() {\nif (a) {\nif (b) {\nreturn unknown_entry_x9; /* flags() */\n}\n}\n}");
    let mut sum = Metrics::default();
    sum.add(&x);
    sum.add(&x);
    assert_eq!((sum.max_depth, sum.unknown_values), (2, 2));
}
