//! Recover local guards and loop latches from unique-target direct branches.
//! The interval must be closed to other entries and end at the same depth.
//! Cross-scope jumps and loop transfers retain the original labels.
use std::collections::BTreeMap;

fn depth(s: &str) -> usize {
    s.len() - s.trim_start().len()
}
fn target(s: &str) -> Option<&str> {
    let name = s.strip_prefix("loc_")?;
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_hexdigit())).then_some(s)
}
fn single_entry(lines: &[String], lo: usize, hi: usize, d: usize) -> bool {
    if hi <= lo + 1 || hi - lo > 56 {
        return false;
    }
    let mut level = d;
    for l in &lines[lo + 1..hi] {
        let t = l.trim();
        if t.ends_with(':')
            || t.starts_with("case ")
            || t.contains("continue;")
            || t.contains("break;")
            || t.starts_with("switch (")
            || t.starts_with("do {")
            || t.starts_with("} while")
        {
            return false;
        }
        if t.starts_with('}') {
            if level <= d {
                return false;
            }
            level -= 4;
        }
        if level != depth(l) {
            return false;
        }
        // Never shorten the scope of a declaration. Only simple writes
        // and calls, plus nested structured regions, may move inward.
        if level == d
            && !t.starts_with("if (")
            && !t.starts_with("while (")
            && !t.starts_with('}')
            && !t.starts_with("return ")
            && !t.starts_with("goto ")
            && !t.starts_with("/*")
            && !t.starts_with("(*")
            && !t.starts_with("store")
            && !t.split_once('(').is_some_and(|(n, _)| !n.contains(' '))
            && !t.split_once(' ').is_some_and(|(_, r)| {
                ["= ", "+= ", "-= ", "|= ", "^= ", "&= "]
                    .iter()
                    .any(|p| r.starts_with(p))
            })
        {
            return false;
        }
        if t.ends_with('{') {
            level += 4
        }
    }
    level == d
}

// A transfer to the label immediately after an enclosing loop is an
// exit. Only replace it inside that loop, never through another loop or
// switch. A pre-test loop can similarly absorb jumps to its header.
fn transfers(lines: &mut Vec<String>) -> bool {
    let mut changed = false;
    let mut touched = std::collections::BTreeSet::new();
    for start in 1..lines.len() {
        let head = lines[start].trim();
        if !head.starts_with("while (") && head != "do {" {
            continue;
        }
        let d = depth(&lines[start]);
        let Some(end) = (start + 1..lines.len()).find(|&k| depth(&lines[k]) <= d) else {
            continue;
        };
        if depth(&lines[end]) != d || !lines[end].trim_start().starts_with('}') {
            continue;
        }
        let after = lines
            .get(end + 1)
            .and_then(|s| s.strip_suffix(':'))
            .and_then(target)
            .map(str::to_owned);
        let before = if head.starts_with("while (") {
            lines[start - 1]
                .strip_suffix(':')
                .and_then(target)
                .map(str::to_owned)
        } else {
            None
        };
        for (name, action) in [(after, "break;"), (before, "continue;")] {
            let Some(name) = name else { continue };
            let suffix = format!("goto {name};");
            let mut skip = None;
            for l in &mut lines[start + 1..end] {
                if let Some(level) = skip {
                    if depth(l) == level && l.trim_start().starts_with('}') {
                        skip = None
                    }
                    continue;
                }
                let t = l.trim_start();
                if t.starts_with("switch (")
                    || t.starts_with("while (")
                    || t.starts_with("for (")
                    || t == "do {"
                {
                    skip = Some(depth(l));
                    continue;
                }
                if let Some(prefix) = l.strip_suffix(&suffix)
                    && (prefix.trim().is_empty()
                        || prefix.trim_start().starts_with("if (") && prefix.ends_with(") "))
                {
                    *l = format!("{prefix}{action}");
                    touched.insert(name.clone());
                    changed = true;
                }
            }
        }
    }
    if changed {
        for l in lines.iter() {
            for token in l
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .filter_map(target)
            {
                if l.strip_suffix(':') != Some(token) {
                    touched.remove(token);
                }
            }
        }
        lines.retain(|s| !s.strip_suffix(':').is_some_and(|n| touched.contains(n)))
    }
    changed
}

// Fold a closed backward interval ending in an unconditional jump. Extra
// edges into the header from inside become continues. The body may still
// transfer to other regions, but must have an actual exit.
fn back_edge(v: &mut [String]) -> bool {
    let mut changed = false;
    let mut last = 0;
    for hi in 1..v.len() {
        let Some(n) = v[hi]
            .strip_prefix("    goto ")
            .and_then(|s| s.strip_suffix(';'))
            .and_then(target)
        else {
            continue;
        };
        let Some(lo) = (last..hi)
            .rev()
            .find(|&j| v[j].strip_suffix(':') == Some(n))
        else {
            continue;
        };
        if !single_entry(v, lo, hi, 4)
            || v[lo + 1..hi]
                .iter()
                .any(|l| l.trim().starts_with("while (") || l.trim().starts_with("for ("))
        {
            continue;
        }
        let jump = format!("goto {n};");
        if v[..lo]
            .iter()
            .chain(&v[hi + 1..])
            .any(|s| s.contains(&jump))
            || !v[lo + 1..hi]
                .iter()
                .any(|s| s.contains("return ") || s.contains("goto ") && !s.ends_with(&jump))
            || v[lo + 1..hi].iter().any(|s| {
                s.contains(&jump)
                    && !(s.trim() == jump
                        || s.trim_start().starts_with("if (") && s.ends_with(&jump))
            })
        {
            continue;
        }
        v[lo] = "    while (true) {".into();
        for l in &mut v[lo + 1..hi] {
            if let Some(prefix) = l.strip_suffix(&jump) {
                *l = format!("{prefix}continue;");
            }
            l.insert_str(0, "    ");
        }
        v[hi] = "    }".into();
        changed = true;
        last = hi + 1;
    }
    changed
}

pub(crate) fn recover(text: String) -> String {
    super::reconstruct::pseudocode(local(text))
}

fn local(text: String) -> String {
    if !text.contains("goto loc_") || text.len() > 240_000 || text.contains("asm goto") {
        return text;
    }
    let mut v: Vec<_> = text.lines().map(str::to_owned).collect();
    let mut changed = transfers(&mut v);
    changed |= back_edge(&mut v);
    for _ in 0..16 {
        let mut labels = BTreeMap::new();
        let mut counts = BTreeMap::new();
        for (i, line) in v.iter().enumerate() {
            if let Some(label) = line.trim().strip_suffix(':').and_then(target) {
                labels.insert(label, i);
            }
            for token in line
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .filter_map(target)
            {
                *counts.entry(token).or_insert(0usize) += 1;
            }
        }
        let mut rewrite = None;
        for (i, line) in v.iter().enumerate() {
            let Some((cond, label)) = line
                .trim()
                .strip_prefix("if (")
                .and_then(|s| s.strip_suffix(';'))
                .and_then(|s| s.rsplit_once(") goto "))
            else {
                continue;
            };
            let Some(&j) = labels.get(label) else {
                continue;
            };
            if counts.get(label) != Some(&2) || cond.contains([';', '"', '\'']) || cond.len() > 420
            {
                continue;
            }
            let d = depth(line);
            if d != 4 || !single_entry(&v, i.min(j), i.max(j), d) {
                continue;
            }
            let (start, last) = if i < j {
                (format!("    if (!({cond})) {{"), "    }".to_owned())
            } else {
                ("    do {".to_owned(), format!("    }} while ({cond});"))
            };
            rewrite = Some((i.min(j), i.max(j), start, last));
            break;
        }
        let Some((lo, hi, first, last)) = rewrite else {
            break;
        };
        changed = true;
        v[lo] = first;
        v[hi] = last;
        for l in &mut v[lo + 1..hi] {
            l.insert_str(0, "    ")
        }
    }
    if changed { v.join("\n") + "\n" } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn label_scope_and_external_entries() {
        let one = "    if (a) goto loc_1;\n    r = 7;\nloc_1:\n    return r;\n";
        assert_eq!(
            recover(one.into()),
            "    if (!(a)) {\n        r = 7;\n    }\n    return r;\n"
        );
        let back = "loc_2:\n    r -= 1;\n    if (r) goto loc_2;\n";
        assert!(recover(back.into()).contains("} while (r);"));
        for bad in [
            format!("    goto loc_1;\n{one}"),
            one.replace("r =", "bits64 r ="),
            one.replace("r = 7;", "continue;"),
            one.replace("r = 7;", "loc_2:"),
        ] {
            assert_eq!(recover(bad.clone()), bad);
        }
    }
}
