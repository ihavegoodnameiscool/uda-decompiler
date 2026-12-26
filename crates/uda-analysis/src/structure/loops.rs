//! Recover natural loops only after the cheaper sequence and diamond
//! reductions stall. The original graph stays intact until a complete
//! single-entry body can be emitted.
use super::{Exit::*, *};

type Edges = BTreeMap<u64, Vec<u64>>;

pub(super) fn successors(exit: &Exit) -> Vec<u64> {
    match exit {
        Done => vec![],
        Next(n) => vec![*n],
        Branch(_, t, f) => vec![*t, *f],
        Switch(_, cases) => cases
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
    }
}

// An edge to an active DFS ancestor is a candidate, not a proof. The
// reverse walk below must also show that no path bypasses the header.
fn candidates(root: u64, regions: &BTreeMap<u64, Region>) -> (Edges, Edges) {
    let mut preds = Edges::new();
    for (&pc, r) in regions {
        for dst in successors(&r.exit) {
            preds.entry(dst).or_default().push(pc);
        }
    }
    let mut backs = Edges::new();
    let mut seen = BTreeSet::new();
    let mut active = BTreeSet::new();
    let mut work = vec![(root, false)];
    while let Some((pc, leave)) = work.pop() {
        if leave {
            active.remove(&pc);
            continue;
        }
        let Some(r) = regions.get(&pc) else { continue };
        if !seen.insert(pc) {
            continue;
        }
        active.insert(pc);
        work.push((pc, true));
        for dst in successors(&r.exit) {
            if active.contains(&dst) {
                backs.entry(dst).or_default().push(pc);
            } else if !seen.contains(&dst) {
                work.push((dst, false));
            }
        }
    }
    (preds, backs)
}

// Factor the entry test and all identical latch tests into a single
// header. Keep their prefixes in place: a latch may update several
// induction variables, or be reached via a nested loop or a continue.
// Only accept a body whose incoming edges are exactly these tests.
pub(super) fn unrotate(root: u64, regions: &mut BTreeMap<u64, Region>) {
    if !(3..=2048).contains(&regions.len()) {
        return;
    }
    let (preds, backs) = candidates(root, regions);
    let mut fresh = u64::MAX;
    for (body, latches) in backs {
        if body == root {
            continue;
        }
        let Some(pred) = preds.get(&body) else {
            continue;
        };
        if pred.len() != latches.len() + 1 || pred.len() > 16 {
            continue;
        }
        let Some(&entry) = pred.iter().find(|p| !latches.contains(p)) else {
            continue;
        };
        let Some(Region {
            exit: Branch(first, t, f),
            ..
        }) = regions.get(&entry)
        else {
            continue;
        };
        if t == f || (*t != body && *f != body) {
            continue;
        }
        let (guard, done) = if *t == body {
            (first.clone(), *f)
        } else {
            (invert(first), *t)
        };
        if done == entry
            || !regions.contains_key(&done)
            || guard.contains([';', '"'])
            || guard.contains("/*")
            || !pred.iter().all(|pc| {
                let Region {
                    exit: Branch(cond, t, f),
                    lines,
                } = &regions[pc]
                else {
                    return false;
                };
                ((*t == body && *f == done && *cond == guard)
                    || (*f == body && *t == done && invert(cond) == guard))
                    && !lines.iter().any(|l| declares_operand(l, &guard))
            })
        {
            continue;
        }
        while regions.contains_key(&fresh) {
            fresh -= 1;
        }
        for p in pred {
            regions.get_mut(p).unwrap().exit = Next(fresh);
        }
        regions.insert(
            fresh,
            Region {
                lines: vec![],
                exit: Branch(guard, body, done),
            },
        );
    }
}

fn members(
    root: u64,
    h: u64,
    backs: &Edges,
    preds: &Edges,
    fuel: &mut usize,
) -> Option<BTreeSet<u64>> {
    let mut nodes = BTreeSet::from([h]);
    let mut todo = backs[&h].clone();
    while let Some(pc) = todo.pop() {
        *fuel = fuel.checked_sub(1)?;
        if !nodes.insert(pc) {
            continue;
        }
        // An inner cycle must be structured first. Otherwise a 'break'
        // introduced here could bind to the wrong loop.
        if pc == root || backs.contains_key(&pc) {
            return None;
        }
        todo.extend(preds.get(&pc)?);
    }
    (nodes.len() > 1).then_some(nodes)
}

// Declarations inside braces are out of scope at a trailing test.
pub(super) fn declares_operand(line: &str, test: &str) -> bool {
    let line = line.trim();
    // An early return may end in the same identifier or literal as
    // the latch condition, but introduces no binding.
    if line.starts_with("return ") || line.starts_with("goto ") {
        return false;
    }
    let lhs = line
        .split_once(" = ")
        .map_or(line.trim_end_matches(';'), |(a, _)| a);
    if lhs.split_whitespace().count() < 2 {
        return false;
    }
    let Some(name) = lhs.split_whitespace().last() else {
        return false;
    };
    let name = name.trim_start_matches('*');
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && test
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|x| x == name)
}

fn body(
    h: u64,
    nodes: &BTreeSet<u64>,
    regions: &BTreeMap<u64, Region>,
    busiest: bool,
    mut residual: Option<(&mut Search<'_>, &mut BTreeSet<u64>)>,
) -> Option<Region> {
    let mut outside = BTreeSet::new();
    for pc in nodes {
        let r = &regions[pc];
        // A live switch could capture a newly introduced break.
        if residual.is_none() && matches!(r.exit, Switch(..)) {
            return None;
        }
        outside.extend(
            successors(&r.exit)
                .into_iter()
                .filter(|d| !nodes.contains(d)),
        );
    }
    if outside.len() > 1 && residual.is_none() {
        return None;
    }
    // Prefer the header exit. Remaining escapes keep their own targets.
    let after = successors(&regions[&h].exit)
        .into_iter()
        .find(|t| outside.contains(t))
        .or_else(|| outside.first().copied());
    let after = if busiest && outside.len() > 1 {
        let mut counts = BTreeMap::new();
        for pc in nodes {
            for t in successors(&regions[pc].exit) {
                if outside.contains(&t) {
                    *counts.entry(t).or_insert(0usize) += 1;
                }
            }
        }
        counts
            .into_iter()
            .max_by_key(|(t, n)| (*n + usize::from(Some(*t) == after), Some(*t) == after))
            .map(|(t, _)| t)
    } else {
        after
    };
    let mut escapes = BTreeMap::new();
    if let Some((search, _)) = residual.as_ref() {
        for &dst in &outside {
            if Some(dst) != after {
                escapes.insert(dst, format!("goto {};", label(dst, search.synthetic)));
            }
        }
    }
    let transfer = |dst: u64| {
        if dst == h {
            Some("continue;")
        } else if Some(dst) == after {
            Some("break;")
        } else {
            escapes.get(&dst).map(String::as_str)
        }
    };
    let mut inner = BTreeMap::new();
    let mut condition = String::from("true");
    // A continue in a do-loop runs its condition. Only move a latch
    // test when no other edge can jump straight to the header.
    let back_edges = nodes
        .iter()
        .filter(|pc| successors(&regions[pc].exit).contains(&h))
        .count();
    let mut latch = None;
    for &pc in nodes {
        let mut r = regions[&pc].clone();
        match r.exit.clone() {
            Branch(c, t, f) => {
                if let Some((cond, action, next)) = transfer(t)
                    .map(|a| (c.clone(), a, f))
                    .or_else(|| transfer(f).map(|a| (invert(&c), a, t)))
                {
                    if back_edges == 1
                        && ((t == h && Some(f) == after) || (f == h && Some(t) == after))
                    {
                        let repeat = if t == h { c.clone() } else { invert(&c) };
                        let last = if next == h { "continue;" } else { "break;" };
                        latch = Some((repeat, format!("if {} {action}", guard(&cond)), last));
                    }
                    if pc == h && action == "break;" && r.lines.is_empty() {
                        condition = invert(&cond);
                    } else {
                        r.lines.push(format!("if {} {action}", guard(&cond)));
                    }
                    r.exit = Next(next);
                }
            }
            Next(_) | Switch(..) | Done => {}
        }
        if let Next(dst) = r.exit
            && let Some(action) = transfer(dst)
        {
            r.lines.push(action.into());
            r.exit = Done;
        }
        inner.insert(pc, r);
    }
    let mut labels = BTreeSet::new();
    if inner.values().any(|r| matches!(r.exit, Switch(..))) {
        let (search, _) = residual.as_ref()?;
        let mut actions = escapes.clone();
        actions.insert(h, "continue;".into());
        if let Some(dst) = after {
            actions.insert(dst, "break;".into());
        }
        switches::lower(
            h,
            &mut inner,
            search.synthetic,
            &mut labels,
            &actions,
            busiest,
            search.arm_depth,
        );
    }
    reduce_pinned(h, &mut inner, false, &labels);
    let mut body = if inner.len() == 1 && labels.is_empty() {
        let r = inner.remove(&h)?;
        if !matches!(r.exit, Done) {
            return None;
        }
        r
    } else {
        let (search, _) = residual.as_mut()?;
        // All outward transfers are now explicit. Internal labels retain
        // their graph-wide identity even when a join survives reduction.
        let mut text = String::new();
        render(&mut text, h, &inner, search, labels.clone());
        if inner.len() <= 512 && text.matches("goto ").count() >= 2 {
            let mut expanded = joins::expand(h, &mut inner, &labels);
            // Never capture the original loop's exits inside a new scope.
            for mode in [
                joins::Mode::Breadth,
                joins::Mode::Reverse,
                joins::Mode::Forward,
                joins::Mode::BreadthReverse,
                joins::Mode::Local,
                joins::Mode::Shared,
                joins::Mode::Narrow,
                joins::Mode::Large,
            ] {
                let mut graph = inner.clone();
                let mut pins = labels.clone();
                if !joins::scopes(h, &mut graph, search, &mut pins, mode, true) {
                    if !expanded {
                        continue;
                    }
                    expanded = false;
                }
                let mut other = String::new();
                render(&mut other, h, &graph, search, pins);
                if other.matches("goto ").count() <= text.matches("goto ").count()
                    && readable::rank(&other) < readable::rank(&text)
                    && other.len() <= text.len() + text.len() / 8
                {
                    text = other;
                }
            }
        }
        Region {
            lines: text
                .lines()
                .map(|l| l.strip_prefix("    ").unwrap_or(l).to_owned())
                .collect(),
            exit: Done,
        }
    };
    if let Some((_, pinned)) = residual {
        pinned.extend(escapes.into_keys());
    }
    // Require the exact top-level transfer pair. A reduced diamond may
    // have nested this test, or another arm may still follow it.
    if condition == "true"
        && let Some((test, branch, last)) = latch
        && let [prefix @ .., check, end] = body.lines.as_slice()
        && *check == branch
        && end == last
        && !prefix
            .iter()
            .any(|l| l.contains("continue;") || declares_operand(l, &test))
    {
        body.lines.truncate(body.lines.len() - 2);
        let mut lines = vec!["do {".into()];
        nest(&mut lines, body.lines);
        lines.push(format!("}} while {};", guard(&test)));
        return Some(Region {
            lines,
            exit: after.map_or(Done, Next),
        });
    }
    if body.lines.last().is_some_and(|l| l == "continue;") {
        body.lines.pop();
    }
    finish::fallthrough(&mut body.lines, "continue;", 0);
    body.lines.retain(|l| !l.is_empty());
    let mut lines = vec![format!("while {} {{", guard(&condition))];
    nest(&mut lines, body.lines);
    lines.push("}".into());
    Some(Region {
        lines,
        exit: after.map_or(Done, Next),
    })
}

pub(super) fn fold(root: u64, regions: &mut BTreeMap<u64, Region>) -> bool {
    let (preds, backs) = candidates(root, regions);
    let mut fuel = regions.len().saturating_mul(12);
    for &h in backs.keys() {
        if fuel == 0 {
            break;
        }
        if let Some(nodes) = members(root, h, &backs, &preds, &mut fuel)
            && let Some(replacement) = body(h, &nodes, regions, false, None)
        {
            for pc in nodes {
                regions.remove(&pc);
            }
            regions.insert(h, replacement);
            return true;
        }
    }
    false
}

// Include small exit paths owned entirely by the loop. Never pull
// external entries, other loop headers or already embedded targets
// into the body. Requiring every predecessor to be inside also excludes
// cycles in the extension itself.
fn exits(
    root: u64,
    mut nodes: BTreeSet<u64>,
    preds: &Edges,
    regions: &BTreeMap<u64, Region>,
    pinned: &BTreeSet<u64>,
    used: &BTreeSet<u64>,
    mut budget: usize,
) -> BTreeSet<u64> {
    let mut work = nodes
        .iter()
        .flat_map(|p| successors(&regions[p].exit))
        .collect::<Vec<_>>();

    while let Some(t) = work.pop() {
        if nodes.contains(&t) || t == root || used.contains(&t) || pinned.contains(&t) {
            continue;
        }
        let Some(r) = regions.get(&t) else { continue };
        if r.lines.len() + 1 > budget
            || matches!(r.exit, Switch(..))
            || !preds
                .get(&t)
                .is_some_and(|v| v.iter().all(|p| nodes.contains(p)))
        {
            continue;
        }
        budget -= r.lines.len() + 1;
        nodes.insert(t);
        work.extend(successors(&r.exit));
    }
    nodes
}

// Recompute predecessors between layers. Collapsed inner loops have
// one visible continuation. Additional exits have pinned destinations
// that must not be pulled into a different loop or removed by reduction.
pub(super) fn residual(
    root: u64,
    regions: &mut BTreeMap<u64, Region>,
    search: &mut Search<'_>,
    pinned: &mut BTreeSet<u64>,
    trial: bool,
) {
    for _ in 0..12 {
        let (preds, backs) = candidates(root, regions);
        let mut fuel = regions.len().saturating_mul(12);
        let mut used = BTreeSet::new();
        for &h in backs.keys() {
            if fuel == 0 {
                break;
            }
            let Some(mut nodes) = members(root, h, &backs, &preds, &mut fuel) else {
                continue;
            };
            if trial && nodes.is_disjoint(&used) && nodes.iter().all(|p| regions.contains_key(p)) {
                let budget = if search.arm_depth > 0 {
                    match search.arm_depth {
                        2 => 256,
                        6 => 1024,
                        4 => 128,
                        _ => 48,
                    }
                } else {
                    48
                };
                nodes = exits(root, nodes, &preds, regions, pinned, &used, budget);
            }
            if nodes.is_disjoint(&used)
                && !nodes.iter().any(|n| *n != h && pinned.contains(n))
                && let Some(replacement) = body(h, &nodes, regions, trial, Some((search, pinned)))
            {
                for pc in nodes {
                    used.insert(pc);
                    regions.remove(&pc);
                }
                regions.insert(h, replacement);
            }
        }
        if used.is_empty() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reduced(last: Exit, declaration: &str, bypass: bool) -> String {
        let nodes = BTreeSet::from([1, 2, 3]);
        let graph = BTreeMap::from([
            (
                1,
                Region {
                    lines: vec!["probe();".into()],
                    exit: Branch("stop".into(), 4, 2),
                },
            ),
            (
                2,
                Region {
                    lines: vec!["visit();".into()],
                    exit: if bypass {
                        Branch("skip".into(), 1, 3)
                    } else {
                        Next(3)
                    },
                },
            ),
            (
                3,
                Region {
                    lines: vec![declaration.into()],
                    exit: last,
                },
            ),
        ]);
        let r = body(1, &nodes, &graph, false, None).unwrap();
        assert!(matches!(r.exit, Next(4)));
        r.lines.join("\n")
    }

    #[test]
    fn trailing_test_keeps_header_effects_and_early_break() {
        for exit in [Branch("more".into(), 1, 4), Branch("!(more)".into(), 4, 1)] {
            let s = reduced(exit, "step();", false);
            assert_eq!(
                s,
                "do {\n    probe();\n    if (stop) break;\n    visit();\n    step();\n} while (more);"
            );
        }
    }

    #[test]
    fn header_bypass_or_body_local_test_prevents_rotation() {
        let exit = Branch("more".into(), 1, 4);
        let local = reduced(exit.clone(), "bits64 more = read();", false);
        let skip = reduced(exit, "step();", true);
        for s in [local, skip] {
            assert!(
                s.starts_with("while (true)") && s.contains("if (more) continue;"),
                "{s}"
            );
        }
    }
}
