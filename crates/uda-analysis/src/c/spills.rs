//! Promote private fixed-width AArch64 stack slots. Reject address escapes,
//! mixed widths, moving frames and reads without a reaching definition.
use super::liveness::edges;
use std::collections::{BTreeMap, BTreeSet};

const WORD: &str = "unsigned long long";
const WIDTHS: [(&str, usize); 4] = [
    ("unsigned char", 1),
    ("unsigned short", 2),
    ("unsigned int", 4),
    (WORD, 8),
];
fn access(ty: &str, offset: usize) -> String {
    let base = if offset == 0 {
        "stack_ptr".to_owned()
    } else {
        format!("(stack_ptr + {offset})")
    };
    format!("(*({ty} *)(unsigned long long)({base}))")
}
fn slot(l: &str) -> Option<(usize, &'static str, usize, String)> {
    let (before, after) = l.split_once("stack_ptr")?;
    let off = if let Some(s) = after.strip_prefix(" + ") {
        s.split_once(')')?.0.parse::<usize>().ok()?
    } else {
        0
    };
    for (ty, width) in WIDTHS {
        let text = access(ty, off);
        if l.contains(&text) && before.len() >= text.find("stack_ptr")? && !l.contains(['"', '\''])
        {
            return Some((off, ty, width, text));
        }
    }
    None
}
#[derive(Default)]
struct Cell {
    writes: BTreeSet<usize>,
    reads: BTreeSet<usize>,
    widths: BTreeSet<usize>,
}
fn initialized(cell: &Cell, paths: &[Vec<usize>]) -> bool {
    // Traverse only paths on which no write has happened yet. A read
    // reachable on any such path prevents promotion, including zero trips.
    let mut todo = vec![0];
    let mut seen = BTreeSet::new();
    while let Some(i) = todo.pop() {
        if i >= paths.len() || !seen.insert(i) {
            continue;
        }
        if cell.reads.contains(&i) {
            return false;
        }
        if !cell.writes.contains(&i) {
            todo.extend(paths[i].iter().copied())
        }
    }
    true
}

pub(super) fn promote(v: &mut Vec<String>) {
    let Some(setup) = v.iter().position(|l| l.contains("stack_ptr = entry_sp - ")) else {
        return;
    };
    let Some(size) = v[setup]
        .trim()
        .strip_prefix("unsigned long long ")
        .unwrap_or(v[setup].trim())
        .strip_prefix("stack_ptr = entry_sp - ")
        .and_then(|s| s.strip_suffix(';'))
        .and_then(|s| s.parse::<usize>().ok())
    else {
        return;
    };
    // The frame record at SP rules out an overlapping outgoing area.
    if !(32..=65536).contains(&size)
        || size % 16 != 0
        || setup < 3
        || !v[setup].starts_with("    s") && !v[setup].starts_with("    unsigned ")
        || v[setup - 2]
            != format!(
                "    (*(unsigned long long *)(unsigned long long)((entry_sp - {size}))) = entry_x29;"
            )
        || v[setup - 1]
            != format!(
                "    (*(unsigned long long *)(unsigned long long)((entry_sp - {}))) = entry_x30;",
                size - 8
            )
        || v[..setup - 2].iter().any(|l| {
            l.contains("entry_sp") && !l.trim().starts_with("extern ")
                || l.contains("stack_ptr") && l.trim() != "unsigned long long stack_ptr;"
                || l.contains("if (")
                || l.contains("while (")
        })
        || v.iter().any(|l| {
            l.contains("spill_") || l.contains("volatile") || l.contains("(&") || l.contains(" = &")
        })
    {
        return;
    }
    let body = &v[setup + 1..];
    let Some(paths) = edges(body) else { return };
    let mut cells = BTreeMap::<usize, Cell>::new();
    for (i, l) in body.iter().enumerate() {
        if l.contains("entry_sp") {
            return;
        }
        let mut rest = l.clone();
        while rest.contains("stack_ptr") {
            let Some((off, _, width, text)) = slot(&rest) else {
                return;
            };
            if off >= size || off + width > size || off % width != 0 {
                return;
            }
            let cell = cells.entry(off).or_default();
            cell.widths.insert(width);
            if rest.trim_start().starts_with(&format!("{text} = ")) {
                cell.writes.insert(i);
            } else {
                cell.reads.insert(i);
            }
            rest = rest.replacen(&text, "slot", 1);
        }
    }
    if cells.len() > 96 {
        return;
    }
    let mut decls = vec![];
    for (&off, cell) in &cells {
        if off < 16
            || cell.writes.is_empty()
            || cell.widths.len() != 1
            || !initialized(cell, &paths)
        {
            continue;
        }
        let width = *cell.widths.first().unwrap();
        if cells.iter().any(|(&k, other)| {
            k != off && k < off + width && k + other.widths.last().unwrap() > off
        }) {
            continue;
        }
        let ty = WIDTHS.iter().find(|(_, n)| *n == width).unwrap().0;
        let text = access(ty, off);
        let name = format!("spill_{off:x}");
        // A single dominating definition of an unchanged incoming argument
        // has no phi or truncation. Forward the scalar value across joins.
        if cell.writes.len() == 1 && width == 8 && !cell.reads.is_empty() {
            let def = setup + 1 + cell.writes.first().unwrap();
            if let Some(src) = v[def]
                .trim()
                .strip_prefix(&format!("{text} = "))
                .and_then(|s| s.strip_suffix(';'))
                .map(str::to_owned)
                && src
                    .strip_prefix("arg")
                    .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                && v[0]
                    .split([',', '(', ')'])
                    .any(|p| p.trim() == format!("unsigned long long {src}"))
                && !v.iter().any(|l| {
                    l.contains(&format!(" {src} ="))
                        || l.contains(&format!("({src} ="))
                        || l.contains(&format!("&{src}"))
                        || (l.contains(&src)
                            && [
                                "++", "--", "+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", ">>=",
                                "<<=",
                            ]
                            .iter()
                            .any(|p| l.contains(p)))
                })
            {
                for &i in &cell.reads {
                    let line = &mut v[setup + 1 + i];
                    *line = line.replace(&text, &src);
                }
                v[def].clear();
                continue;
            }
        }
        let mut used = !cell.reads.is_empty();
        for i in cell.writes.union(&cell.reads) {
            let line = &mut v[setup + 1 + i];
            if cell.reads.is_empty()
                && line
                    .trim()
                    .strip_prefix(&format!("{text} = "))
                    .and_then(|s| s.strip_suffix(';'))
                    .is_some_and(|s| {
                        !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    })
            {
                line.clear();
            } else {
                *line = line.replace(&text, &name);
                used = true;
            }
        }
        if used {
            decls.push(format!("    {ty} {name};"))
        }
    }
    v.splice(setup + 1..setup + 1, decls);
    v.retain(|l| !l.is_empty());
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lower(body: &str) -> String {
        let prologue = "unsigned long long f(unsigned long long arg1) {\n    (*(unsigned long long *)(unsigned long long)((entry_sp - 48))) = entry_x29;\n    (*(unsigned long long *)(unsigned long long)((entry_sp - 40))) = entry_x30;\n    unsigned long long stack_ptr = entry_sp - 48;";
        let mut v: Vec<_> = format!("{prologue}\n{body}\n}}")
            .replace("SLOT", &access(WORD, 24))
            .replace("PART", &access("unsigned int", 28))
            .lines()
            .map(str::to_owned)
            .collect();
        promote(&mut v);
        v.join("\n")
    }
    #[test]
    fn require_definitions_on_every_path() {
        let both = lower(
            "    if (x) {\n        SLOT = 1;\n    } else {\n        SLOT = 2;\n    }\n    return SLOT;",
        );
        assert!(both.contains("return spill_18;"));
        for s in [
            "    if (x) {\n        SLOT = 1;\n    }\n    return SLOT;",
            "    while (x) {\n        SLOT = 1;\n    }\n    return SLOT;",
            "    SLOT = 1;\n    PART = 0;\n    return SLOT;",
            "    SLOT = 1;\n    call(stack_ptr + 24);\n    return SLOT;",
            "    SLOT = SLOT + 1;\n    return SLOT;",
        ] {
            assert!(lower(s).contains("(stack_ptr + 24)"), "{s}")
        }
    }
    #[test]
    fn forward_only_stable_inputs() {
        assert!(
            lower("    SLOT = arg1;\n    if (x) {\n        call();\n    }\n    return SLOT;")
                .contains("return arg1;")
        );
        assert!(
            lower("    SLOT = arg1;\n    arg1 = 0;\n    return SLOT;").contains("return spill_18;")
        );
        assert!(lower("    SLOT = call();\n    return arg1;").contains("call()"));
    }
}
