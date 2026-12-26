//! Last stage of C rendering. Narrow operations and pointer casts can carry
//! semantics, so only strip a word cast when the operand already has that type.
use super::{control::indent, id};
use std::collections::BTreeSet;
use std::fmt::Write;

fn word_set(code: &str) -> BTreeSet<&str> {
    let mut words = BTreeSet::new();
    let mut conflicts = BTreeSet::new();
    for l in code.lines() {
        let s = l
            .trim_start()
            .strip_prefix("extern ")
            .unwrap_or(l.trim_start());
        if let Some(decl) = s.strip_prefix("unsigned long long ") {
            let name = decl.split([' ', ';']).next().unwrap_or("");
            if id(name) {
                words.insert(name);
            }
        } else if s.starts_with("signed ") || s.starts_with("unsigned ") || s.starts_with("_Bool ")
        {
            if let Some(name) = s
                .split([';', '='])
                .next()
                .and_then(|s| s.split_whitespace().last())
            {
                conflicts.insert(name);
            }
        }
    }
    words.retain(|n| !conflicts.contains(n));
    words
}
fn shorten(s: &str, words: &BTreeSet<&str>) -> String {
    const CAST: &str = "(unsigned long long)(";
    if !s.contains(CAST) || s.contains(['"', '\'', '#']) || s.contains("/*") && !s.ends_with(" */")
    {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((left, right)) = rest.split_once(CAST) {
        out.push_str(left);
        if left.contains("/*") {
            out.push_str(CAST);
            out.push_str(right);
            return out;
        }
        let field = right.strip_prefix('(');
        if let Some((body, tail)) = field.unwrap_or(right).split_once(')')
            && (field.is_none() || tail.starts_with(')'))
            && body.len() <= 128
            && (words.contains(body)
                || field.is_some()
                    && body.split_once(" + ").is_some_and(|(base, offset)| {
                        words.contains(base)
                            && offset
                                .split(" + ")
                                .all(|part| words.contains(part) || part.parse::<u32>().is_ok())
                    }))
        {
            if field.is_some() {
                write!(out, "({body})").unwrap();
                rest = &tail[1..]
            } else {
                out.push_str(body);
                rest = tail
            }
        } else {
            out.push_str(CAST);
            rest = right;
        }
    }
    out.push_str(rest);
    out
}

// Break only at existing whitespace outside literals, comments and types.
// Keep assignment, condition and argument continuation visually distinct.
fn write_line(out: &mut String, s: &str) {
    if s.len() <= 116
        || !s.is_ascii()
        || s.contains(['"', '\'', '#', '\\'])
        || s.contains("//")
        || s.trim_start().starts_with("/*")
        || s.ends_with(':')
    {
        writeln!(out, "{s}").unwrap();
        return;
    }
    let d = indent(s);
    let pad = " ".repeat(d + 4);
    let mut comment = false;
    let mut splits = Vec::new();
    let mut level = 0usize;
    for (i, b) in s.bytes().enumerate() {
        if s[i..].starts_with("/*") {
            comment = true;
        }
        if s[i..].starts_with("*/") {
            comment = false;
            continue;
        }
        if comment {
            continue;
        }
        match b {
            b'(' => level += 1,
            b')' => level = level.saturating_sub(1),
            b' ' if i > d
                && (s[..i].ends_with(',')
                    || s[..i].ends_with(';')
                    || [
                        " + ", " - ", " * ", " = ", " == ", " != ", " ^ ", " | ", " & ", " && ",
                        " || ", " << ", " >> ", " ? ", " : ",
                    ]
                    .iter()
                    .any(|op| s[..=i].ends_with(op))) =>
            {
                splits.push((i, level))
            }
            _ => {}
        }
    }
    let mut start = 0;
    while s.len() - start + if start > 0 { pad.len() } else { 0 } > 116 {
        let min = if start == 0 { d + 20 } else { start + 18 };
        let max = start + 112usize.saturating_sub(if start > 0 { pad.len() } else { 0 });
        let Some(&(i, _)) = splits
            .iter()
            .filter(|&&(i, _)| i >= min && i <= max)
            .min_by_key(|&&(i, k)| (k, usize::MAX - i))
        else {
            break;
        };
        writeln!(out, "{}", &s[start..i]).unwrap();
        out.push_str(&pad);
        start = i + 1;
    }
    writeln!(out, "{}", &s[start..]).unwrap();
}

pub(super) fn format(code: &str) -> String {
    let words = word_set(code);
    let mut raw = String::with_capacity(code.len());
    for line in code.lines() {
        writeln!(raw, "{}", shorten(line, &words)).unwrap();
    }
    let mut out = String::with_capacity(code.len());
    for line in crate::structure::reconstruct::recover(&raw).lines() {
        write_line(&mut out, line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn type_and_literal_boundaries() {
        let c = "    unsigned long long base;\n    unsigned int narrow;\n    x = (*(unsigned int *)(unsigned long long)((base + 12)));\n    y = ((unsigned long long)(narrow));\n    log(\"(unsigned long long)(base)\");\n";
        let out = format(c);
        assert!(out.contains("*(unsigned int *)(base + 12)"));
        assert!(out.contains("((unsigned long long)(narrow))"));
        assert!(out.contains("\"(unsigned long long)(base)\""));
        let long = "    v = ".to_owned() + &"x + ".repeat(54) + "a; /* call */\n";
        assert_eq!(
            long.split_whitespace().collect::<Vec<_>>(),
            format(&long).split_whitespace().collect::<Vec<_>>()
        );
    }
}
