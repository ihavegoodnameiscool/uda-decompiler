//! Bounded alternatives for residual shared continuations. Never clone a
//! call, store, declaration, switch arm, label or embedded transfer.
use super::{Exit::*, *};

fn copyable(r: &Region) -> bool {
    if r.lines.len() > 3 || r.lines.iter().map(String::len).sum::<usize>() > 150 {
        return false;
    }
    let terminal = matches!(r.exit, Done);
    if terminal
        && !r
            .lines
            .last()
            .is_some_and(|l| l == "return;" || l.starts_with("return "))
    {
        return false;
    }
    if matches!(r.exit, Switch(..)) {
        return false;
    }
    if let Branch(c, ..) = &r.exit
        && (!r.lines.is_empty() || !dominance::plain(c))
    {
        return false;
    }
    r.lines.iter().enumerate().all(|(i, l)| {
        let Some(line) = l.strip_suffix(';') else {
            return false;
        };
        let value = if terminal && i + 1 == r.lines.len() {
            if line == "return" {
                return true;
            }
            let Some(v) = line.strip_prefix("return ") else {
                return false;
            };
            v
        } else {
            let Some((lhs, rhs)) = line.split_once(" = ") else {
                return false;
            };
            if !lhs
                .split([',', '(', ')'])
                .map(str::trim)
                .all(|x| x.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
            {
                return false;
            }
            rhs
        };
        value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_ (),+-&|^~<>!".contains(&b))
            && !value.contains(" (")
            && !value.contains("++")
            && !value.contains("--")
            && !value.contains("->")
            && !value
                .as_bytes()
                .windows(2)
                .any(|w| w[1] == b'(' && (w[0].is_ascii_alphanumeric() || w[0] == b'_'))
    })
}

// Bypass small copy blocks on unconditional edges. When a branch arm
// leads straight to the other successor we can keep its copy guarded.
pub(super) fn expand(root: u64, map: &mut BTreeMap<u64, Region>, pins: &BTreeSet<u64>) -> bool {
    let mut any = false;
    let mut fuel = (map.len() / 2 + 8).min(192);
    for _ in 0..4 {
        let mut incoming = BTreeMap::<u64, Vec<u64>>::new();
        for (&pc, r) in map.iter() {
            for t in loops::successors(&r.exit) {
                incoming.entry(t).or_default().push(pc);
            }
        }
        let mut changed = false;
        let mut touched = BTreeSet::new();
        for (dst, from) in incoming {
            if dst == root
                || pins.contains(&dst)
                || touched.contains(&dst)
                || from.contains(&dst)
                || !(2..=16).contains(&from.len())
            {
                continue;
            }
            let Some(block) = map.get(&dst) else { continue };
            if !copyable(block)
                || (from.len() > 6 && !(matches!(block.exit, Done) && block.lines.len() == 1))
            {
                continue;
            }
            let block = block.clone();
            let outgoing = loops::successors(&block.exit);
            if outgoing.iter().any(|x| touched.contains(x)) {
                continue;
            }
            let cost = block.lines.len().max(1);
            let mut remaining = from.len();
            for pc in from {
                if touched.contains(&pc) || cost > fuel {
                    continue;
                }
                let Some(src) = map.get_mut(&pc) else {
                    continue;
                };
                match &src.exit {
                    Next(t) if *t == dst => {
                        src.lines.extend(block.lines.iter().cloned());
                        src.exit = block.exit.clone();
                    }
                    Branch(c, t, f) if t != f && (*t == dst || *f == dst) => {
                        let (test, other) = if *t == dst {
                            (c.clone(), *f)
                        } else {
                            (invert(c), *t)
                        };
                        if !matches!(block.exit, Done) && !matches!(block.exit,Next(n) if n==other)
                        {
                            continue;
                        }
                        if block.lines.is_empty() {
                            continue;
                        }
                        src.lines.push(format!("if {} {{", guard(&test)));
                        nest(&mut src.lines, block.lines.clone());
                        src.lines.push("}".into());
                        src.exit = Next(other);
                    }
                    _ => continue,
                }
                fuel -= cost;
                remaining -= 1;
                changed = true;
                touched.insert(pc);
                touched.extend(outgoing.iter().copied());
                touched.insert(dst);
            }
            if remaining == 0 {
                map.remove(&dst);
            }
            if remaining < 2 {
                touched.insert(dst);
            }
        }
        if !changed {
            break;
        }
        any = true;
        reduce_pinned(root, map, false, pins);
    }
    any
}

struct Prefix {
    score: (usize, std::cmp::Reverse<usize>),
    head: u64,
    join: u64,
    nodes: Vec<u64>,
    frontier: BTreeMap<u64, usize>,
}

// The conservative DFS requires three edges to the join. The other
// searches also explore pairs and prefixes with more side exits.
// Successor order affects which frontier is available before a merge.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Conservative,
    Breadth,
    BreadthReverse,
    Local,
    Shared,
    Nested,
    Narrow,
    Large,
    Forward,
    Reverse,
}

// Acyclic prefixes can share a continuation even when some paths return
// or escape to another region. Admit a node only after all of its incoming
// edges are inside the prefix. Embedded destinations are additional roots.
pub(super) fn scopes(
    root: u64,
    map: &mut BTreeMap<u64, Region>,
    search: &mut Search<'_>,
    pins: &mut BTreeSet<u64>,
    mode: Mode,
    in_loop: bool,
) -> bool {
    let large = mode == Mode::Large;
    let wide = mode != Mode::Conservative;
    let mut changed = false;
    let mut budget = map.len().clamp(16, 512) * 64;
    for _ in 0..12 {
        let mut incoming = BTreeMap::new();
        for r in map.values() {
            for t in loops::successors(&r.exit) {
                *incoming.entry(t).or_insert(0usize) += 1;
            }
        }
        let mut best: Option<Prefix> = None;
        for (&h, r) in map.iter() {
            if !matches!(r.exit, Branch(..)) {
                continue;
            }
            let mut todo = std::collections::VecDeque::from([h]);
            let mut nodes = vec![];
            let mut frontier = BTreeMap::new();
            let mut size = 0;
            while let Some(pc) =
                if matches!(mode, Mode::Breadth | Mode::BreadthReverse | Mode::Nested) {
                    todo.pop_front()
                } else {
                    todo.pop_back()
                }
            {
                if budget == 0 {
                    break;
                }
                budget -= 1;
                let Some(r) = map.get(&pc) else { continue };
                if (mode != Mode::Nested && r.lines.iter().any(|l| l.contains("} while (false);")))
                    || (mode == Mode::Nested
                        && r.lines
                            .iter()
                            .any(|l| l.starts_with("    ") && l.trim_start() == "} while (false);"))
                    || (in_loop
                        && r.lines
                            .iter()
                            .any(|l| l.contains("break;") || l.contains("continue;")))
                    || matches!(r.exit, Switch(..))
                {
                    continue;
                }
                size += r.lines.len() + 1;
                if size
                    > if large {
                        1800
                    } else if mode == Mode::Narrow {
                        90
                    } else {
                        480
                    }
                    || nodes.len() >= if large { 240 } else { 64 }
                {
                    break;
                }
                nodes.push(pc);
                frontier.remove(&pc);
                let mut next = loops::successors(&r.exit);
                if matches!(mode, Mode::Local | Mode::Shared) {
                    next.sort_by_key(|t| incoming[t]);
                    if mode == Mode::Local {
                        next.reverse();
                    }
                }
                if matches!(mode, Mode::Reverse | Mode::BreadthReverse) {
                    next.reverse();
                }
                for t in next {
                    let n = frontier.entry(t).or_insert(0usize);
                    *n += 1;
                    if t != h && t != root && !pins.contains(&t) && *n == incoming[&t] {
                        todo.push_back(t);
                    }
                }
                if nodes.len() < 3
                    || frontier.len()
                        > if large {
                            64
                        } else if wide {
                            20
                        } else {
                            10
                        }
                    || frontier.contains_key(&h)
                {
                    continue;
                }
                for (&join, &hits) in &frontier {
                    if hits < if wide { 2 } else { 3 } || join == h || !map.contains_key(&join) {
                        continue;
                    }
                    let penalty = frontier.values().sum::<usize>() - hits;
                    if penalty
                        > if mode == Mode::Narrow {
                            hits * 3
                        } else if wide {
                            hits * 2
                        } else {
                            hits
                        }
                    {
                        continue;
                    }
                    let gain = match mode {
                        Mode::Local => (hits * 6).saturating_sub(penalty * 4 + size / 24),
                        Mode::Shared => {
                            hits * 4 - penalty + usize::from(hits == incoming[&join]) * 3
                        }
                        _ => hits * 3 - penalty,
                    };
                    let score = (gain, std::cmp::Reverse(size));
                    if best.as_ref().is_none_or(|prev| score > prev.score) {
                        best = Some(Prefix {
                            score,
                            head: h,
                            join,
                            nodes: nodes.clone(),
                            frontier: frontier.clone(),
                        });
                    }
                }
            }
            if budget == 0 {
                break;
            }
        }
        let Some(Prefix {
            head: h,
            join,
            nodes,
            frontier,
            ..
        }) = best
        else {
            break;
        };
        let mut inner = BTreeMap::new();
        for pc in nodes {
            inner.insert(pc, map.remove(&pc).unwrap());
        }
        pins.extend(frontier.keys().copied().filter(|&dst| dst != join));
        // Keep the common exit as an ordinary edge first. This lets
        // diamonds collapse without a break on each of their arms.
        for r in inner.values_mut() {
            escape(r, |dst| {
                (dst != join && frontier.contains_key(&dst))
                    .then(|| format!("goto {};", label(dst, search.synthetic)))
            });
        }
        reduce(h, &mut inner, false);
        if inner.len() == 1 && matches!(inner[&h].exit, Next(t) if t == join) {
            map.append(&mut inner);
            changed = true;
            reduce_pinned(root, map, false, pins);
            continue;
        }
        for r in inner.values_mut() {
            escape(r, |dst| (dst == join).then(|| "break;".into()));
        }
        reduce(h, &mut inner, false);
        let mut body = if inner.len() == 1 {
            inner.remove(&h).unwrap().lines
        } else {
            let mut text = String::new();
            render(&mut text, h, &inner, search, BTreeSet::new());
            text.lines()
                .map(|l| l.strip_prefix("    ").unwrap_or(l).to_owned())
                .collect()
        };
        finish::fallthrough(&mut body, "break;", 0);
        body.retain(|l| !l.is_empty());
        let mut lines = vec!["do {".into()];
        nest(&mut lines, body);
        lines.push("} while (false);".into());
        map.insert(
            h,
            Region {
                lines,
                exit: Next(join),
            },
        );
        changed = true;
        reduce_pinned(root, map, false, pins);
    }
    changed
}

fn escape(r: &mut Region, action: impl Fn(u64) -> Option<String>) {
    if let Branch(c, t, f) = &r.exit {
        if let Some(line) = action(*t) {
            r.lines.push(format!("if {} {}", guard(c), line));
            r.exit = Next(*f);
        } else if let Some(line) = action(*f) {
            r.lines.push(format!("if {} {}", guard(&invert(c)), line));
            r.exit = Next(*t);
        }
    }
    if let Next(t) = r.exit
        && let Some(line) = action(t)
    {
        r.lines.push(line);
        r.exit = Done;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn block(line: &str, exit: Exit) -> Region {
        Region {
            lines: vec![line.into()],
            exit,
        }
    }
    #[test]
    fn expansion_respects_effects_and_external_entries() {
        for line in [
            "x = read();",
            "x = read (a);",
            "store8(p, x);",
            "x = *p;",
            "x = p[0];",
            "loc_4:",
            "int x = y;",
            "x = y; /* source */",
        ] {
            assert!(!copyable(&block(line, Next(4))), "{line}");
        }
        let mut map = BTreeMap::from([
            (1, block("a();", Branch("p".into(), 2, 3))),
            (2, block("b();", Next(4))),
            (3, block("c();", Next(4))),
            (4, block("return x;", Done)),
        ]);
        assert!(!expand(1, &mut map, &BTreeSet::from([4])));
        assert!(expand(1, &mut map, &BTreeSet::new()));
        assert!(!map.contains_key(&4));
        assert_eq!(
            map[&1]
                .lines
                .iter()
                .filter(|l| l.trim() == "return x;")
                .count(),
            2
        );
    }

    #[test]
    fn shared_cleanup_preserves_pinned_escape_and_single_call() {
        let mut map = BTreeMap::from([
            (1, block("a();", Branch("p".into(), 5, 2))),
            (2, block("b();", Branch("q".into(), 5, 3))),
            (3, block("c();", Branch("r".into(), 5, 4))),
            (4, block("return 4;", Done)),
            (5, block("cleanup();", Next(4))),
        ]);
        let mut pins = BTreeSet::from([4]);
        assert!(scopes(
            1,
            &mut map,
            &mut Search::new(&BTreeSet::new()),
            &mut pins,
            Mode::Conservative,
            false
        ));
        let mut out = String::new();
        render(&mut out, 1, &map, &mut Search::new(&BTreeSet::new()), pins);
        assert_eq!(out.matches("cleanup();").count(), 1);
        assert_eq!(out.matches("loc_4:").count(), 1);
        assert!(!out.contains("goto loc_5;"));
    }
}
