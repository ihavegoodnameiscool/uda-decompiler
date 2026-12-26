//! Reduce single-entry regions. Shared register tests may be split on
//! one incoming edge. Keep every side effect and irreducible transfer.
pub(crate) mod dominance;
mod finish;
pub(crate) mod guards;
mod joins;
mod layout;
pub(crate) mod local_edges;
mod loops;
pub(crate) mod predicates;
mod readable;
pub(crate) mod reconstruct;
mod switches;
#[cfg(test)]
mod tests;
mod trees;
use super::*;
use std::fmt::Write;
#[derive(Clone, Hash, PartialEq, Eq)]
pub(crate) enum Exit {
    Done,
    Next(u64),
    Branch(String, u64, u64),
    Switch(String, Vec<u64>),
}
#[derive(Clone)]
pub(crate) struct Region {
    pub lines: Vec<String>,
    pub exit: Exit,
}
fn nest(dst: &mut Vec<String>, lines: Vec<String>) {
    dst.extend(lines.into_iter().map(|l| format!("    {l}")));
}
// Reuse a complete outer pair only. In (a) && (b) the two pairs
// belong to separate operands.
fn guard(c: &str) -> String {
    if let Some(inner) = c.strip_prefix('(').and_then(|c| c.strip_suffix(')')) {
        let mut level = 0;
        if inner.chars().all(|ch| {
            match ch {
                '(' => level += 1,
                ')' => level -= 1,
                _ => {}
            }
            level >= 0
        }) && level == 0
        {
            return c.to_owned();
        }
    }
    format!("({c})")
}
fn invert(c: &str) -> String {
    // Strip one enclosing pair only when it covers the complete guard.
    if let Some(inner) = c.strip_prefix('(').and_then(|s| s.strip_suffix(')'))
        && !inner.contains(['"', '\''])
        && (inner.contains(" == ") || inner.contains(" != "))
    {
        let mut depth = 0i32;
        if inner.chars().all(|ch| {
            depth += match ch {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            depth >= 0
        }) && depth == 0
        {
            return invert(inner);
        }
    }
    if let Some(inner) = c.strip_prefix("!(").and_then(|s| s.strip_suffix(')')) {
        let mut depth = 0i32;
        if inner.chars().all(|c| {
            depth += match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            depth >= 0
        }) && depth == 0
        {
            return inner.to_owned();
        }
    }
    if c.contains(" && ")
        || c.contains(" || ")
        || c.matches(" == ").count() + c.matches(" != ").count() > 1
        || c.contains(" ? ")
    {
        return format!("!{}", guard(c));
    }
    // Negating a comparison nested inside another expression would
    // change its operand, not the truth value of the whole guard.
    if c.contains(['"', '\''])
        || (c.contains(['&', '|', '^'])
            && !c
                .split_once(" == ")
                .or_else(|| c.split_once(" != "))
                .is_some_and(|(left, right)| {
                    left.starts_with('(')
                        && left.ends_with(')')
                        && guard(left) == left
                        && !right.contains(['&', '|', '^'])
                }))
        || c.split_once(" == ")
            .or_else(|| c.split_once(" != "))
            .is_some_and(|(left, _)| {
                left.matches('(').count() != left.matches(')').count()
                    || left.matches('[').count() != left.matches(']').count()
            })
    {
        return format!("!{}", guard(c));
    }
    if let Some((a, b)) = c.split_once(" == ") {
        return format!("{a} != {b}");
    }
    if let Some((a, b)) = c.split_once(" != ") {
        return format!("{a} == {b}");
    }
    format!("!{}", guard(c))
}

// Combine a second, single-entry test only if reaching it requires no
// assignments, loads, calls or phi copies. Keep the original evaluation
// order even when the second test takes the opposite edge to the join.
fn short_circuit(
    first: &str,
    yes: u64,
    no: u64,
    regions: &BTreeMap<u64, Region>,
    unique: impl Fn(&u64) -> bool,
) -> Option<(u64, Exit)> {
    if yes == no {
        return None;
    }
    for (test, common, and) in [(yes, no, true), (no, yes, false)] {
        if !unique(&test) {
            continue;
        }
        let Region {
            lines,
            exit: Exit::Branch(second, t, f),
        } = &regions[&test]
        else {
            continue;
        };
        if !lines.is_empty() || t == f || first.len() + second.len() > 180 {
            continue;
        }
        let (other, positive) = if *t == common {
            (*f, !and)
        } else if *f == common {
            (*t, and)
        } else {
            continue;
        };
        let rhs = if positive {
            second.clone()
        } else {
            invert(second)
        };
        let merged = if and {
            Exit::Branch(
                format!("{} && {}", guard(first), guard(&rhs)),
                other,
                common,
            )
        } else {
            Exit::Branch(
                format!("{} || {}", guard(first), guard(&rhs)),
                common,
                other,
            )
        };
        return Some((test, merged));
    }
    None
}

pub(crate) fn emit(text: &mut String, root: u64, mut regions: BTreeMap<u64, Region>) {
    emit_with_edges(text, root, &mut regions, &BTreeSet::new());
}
struct Search<'a> {
    synthetic: &'a BTreeSet<u64>,
    plans: layout::Cache,
    arm_depth: usize,
}
impl<'a> Search<'a> {
    fn new(synthetic: &'a BTreeSet<u64>) -> Self {
        Self {
            synthetic,
            plans: layout::Cache::default(),
            arm_depth: 0,
        }
    }
}
pub(crate) fn emit_with_edges(
    text: &mut String,
    root: u64,
    regions: &mut BTreeMap<u64, Region>,
    synthetic: &BTreeSet<u64>,
) {
    loops::unrotate(root, regions);
    let search = &mut Search::new(synthetic);
    let has_switch = regions.values().any(|r| matches!(r.exit, Exit::Switch(..)));
    if !has_switch && regions.len() < 48 {
        emit_layout(text, root, regions, search);
        return;
    }
    // Moving private branches can expose a better common exit, but also
    // hides edges from later reductions. Compare whole finished listings.
    let mut best = String::new();
    emit_layout(&mut best, root, &mut regions.clone(), search);
    for depth in [2, 6, 4] {
        if !best.contains("goto ") {
            break;
        }
        let mut candidate = String::new();
        search.arm_depth = depth;
        emit_layout(&mut candidate, root, &mut regions.clone(), search);
        if candidate.matches("goto ").count() < best.matches("goto ").count()
            && candidate.matches("case ").count() >= best.matches("case ").count()
            && readable::rank(&candidate) < readable::rank(&best)
        {
            best = candidate;
        }
    }
    text.push_str(&best);
}

fn emit_layout(
    text: &mut String,
    root: u64,
    regions: &mut BTreeMap<u64, Region>,
    search: &mut Search<'_>,
) {
    // Compare complete layouts including jumps inside lowered switches
    // and loops. The original wins ties to avoid needless duplication.
    let mut trial = regions.clone();
    let mut baseline = String::new();
    let primary_pins = lower(&mut baseline, root, regions, search, false);
    if !baseline.contains("goto ") {
        finish::write(text, &baseline);
        return;
    }
    let mut extended = trial.clone();
    let mut alternative = String::new();
    let trial_pins = lower(&mut alternative, root, &mut trial, search, true);
    let score = readable::rank;
    let max = baseline.len() + baseline.len() / 5;
    let mut chosen = if score(&alternative) < score(&baseline)
        && alternative.len() <= max
        && alternative.matches("goto ").count() <= baseline.matches("goto ").count()
    {
        alternative
    } else {
        baseline
    };
    if chosen.contains("goto ") && extended.len() <= 2048 {
        // Penalize extra exit scaffolding as well as jumps. Require a
        // strict improvement over the existing layout for this function.
        let mut consider = |other: String| {
            if other.len() <= max
                && score(&other) < score(&chosen)
                && other.matches("goto ").count() <= chosen.matches("goto ").count()
            {
                chosen = other;
            }
        };
        let before_reduction = extended.clone();
        let mut early = extended.clone();
        if joins::expand(root, &mut early, &BTreeSet::new()) {
            let mut other = String::new();
            lower(&mut other, root, &mut early, search, true);
            consider(other);
        }
        dominance::bypass(root, &mut extended);
        reduce(root, &mut extended, true);
        let mut scoped = extended.clone();
        if joins::expand(root, &mut extended, &BTreeSet::new()) {
            let mut other = String::new();
            lower(&mut other, root, &mut extended, search, true);
            consider(other);
        }
        // Try factoring convergent branch trees before switch lowering
        // hides their outgoing edges. Pin every explicit escape throughout
        // subsequent loop reduction, including outer destinations.
        if scoped.len() >= 4 {
            for (graph, depth) in [
                (&scoped, 3),
                (&scoped, 5),
                (&scoped, 8),
                (&scoped, 12),
                (&before_reduction, 4),
                (&before_reduction, 10),
            ] {
                let Some((mut map, mut pins, _)) =
                    trees::fold(root, graph, search.synthetic, &BTreeSet::new(), depth)
                else {
                    continue;
                };
                reduce_pinned(root, &mut map, false, &pins);
                loops::residual(root, &mut map, search, &mut pins, true);
                switches::lower(
                    root,
                    &mut map,
                    search.synthetic,
                    &mut pins,
                    &BTreeMap::new(),
                    true,
                    search.arm_depth,
                );
                reduce_pinned(root, &mut map, false, &pins);
                let mut other = String::new();
                render(&mut other, root, &map, search, pins.clone());
                consider(other);
                if joins::scopes(
                    root,
                    &mut map,
                    search,
                    &mut pins,
                    joins::Mode::Shared,
                    false,
                ) {
                    let mut other = String::new();
                    render(&mut other, root, &map, search, pins);
                    consider(other);
                }
            }
        }
        // Try both orders. Splitting a test early may expose a shorter
        // prefix, but can also hide a shared continuation inside a loop.
        let pins = lower_residual(root, &mut scoped, search, true);
        for (mut map, pins) in [
            (scoped, pins),
            (trial, trial_pins),
            (regions.clone(), primary_pins),
        ] {
            reduce_pinned(root, &mut map, false, &pins);
            joins::expand(root, &mut map, &pins);
            for mode in [
                joins::Mode::Breadth,
                joins::Mode::Conservative,
                joins::Mode::Reverse,
                joins::Mode::Forward,
                joins::Mode::BreadthReverse,
                joins::Mode::Local,
                joins::Mode::Shared,
                joins::Mode::Narrow,
                joins::Mode::Nested,
                joins::Mode::Large,
            ] {
                let mut candidate = map.clone();
                let mut labels = pins.clone();
                if joins::scopes(root, &mut candidate, search, &mut labels, mode, false) {
                    let mut other = String::new();
                    render(&mut other, root, &candidate, search, labels);
                    consider(other);
                }
            }
        }
    }
    finish::write(text, &chosen);
}

fn lower(
    text: &mut String,
    root: u64,
    regions: &mut BTreeMap<u64, Region>,
    search: &mut Search<'_>,
    trial: bool,
) -> BTreeSet<u64> {
    if trial {
        dominance::bypass(root, regions);
        dominance::split(root, regions);
    }
    reduce(root, regions, true);
    let pinned = lower_residual(root, regions, search, trial);
    // Loop and switch lowering may leave fresh diamonds. Embedded
    // transfers are invisible to the graph, so keep their targets rooted.
    if !pinned.is_empty() {
        reduce_pinned(root, regions, false, &pinned);
    }
    if trial && dominance::collapse(root, regions, &pinned).is_some() {
        reduce_pinned(root, regions, false, &pinned);
    }
    render(text, root, regions, search, pinned.clone());
    pinned
}

fn lower_residual(
    root: u64,
    regions: &mut BTreeMap<u64, Region>,
    search: &mut Search<'_>,
    trial: bool,
) -> BTreeSet<u64> {
    let mut pinned = BTreeSet::new();
    loops::residual(root, regions, search, &mut pinned, trial);
    switches::lower(
        root,
        regions,
        search.synthetic,
        &mut pinned,
        &BTreeMap::new(),
        trial,
        search.arm_depth,
    );
    pinned
}

fn label(a: u64, synthetic: &BTreeSet<u64>) -> String {
    if synthetic.contains(&a) {
        format!("edge_{}", u64::MAX - a)
    } else {
        format!("loc_{a:x}")
    }
}

fn render(
    text: &mut String,
    root: u64,
    regions: &BTreeMap<u64, Region>,
    search: &mut Search<'_>,
    pinned: BTreeSet<u64>,
) {
    use Exit::*;
    let synthetic = search.synthetic;
    let mut plan = search.plans.plan(root, regions, &pinned);
    let mut best = plan.cost;
    let mut selected = None;
    // A first reduction may expose another shared join. Keep all
    // embedded transfers pinned and charge their cost on every round.
    for limit in [5, 3, 7, 2, 4, 8] {
        if best < 2 {
            break;
        }
        let mut source = None;
        let mut pins = pinned.clone();
        let mut embedded = 0;
        for _ in 0..3 {
            let Some((mut map, next_pins, extra)) = trees::fold(
                root,
                source.as_ref().unwrap_or(regions),
                synthetic,
                &pins,
                limit,
            ) else {
                break;
            };
            embedded += extra;
            if embedded >= best {
                break;
            }
            reduce_pinned(root, &mut map, false, &next_pins);
            let other = search.plans.plan(root, &map, &next_pins);
            if other.cost + embedded < best {
                best = other.cost + embedded;
                plan = other;
                selected = Some(map.clone());
            }
            source = Some(map);
            pins = next_pins;
        }
    }
    let regions = selected.as_ref().unwrap_or(regions);
    let layout::Plan {
        layout,
        arms,
        guards,
        ..
    } = plan;
    let mut pieces = vec![String::new(); layout.order.len()];
    let label = |a| label(a, synthetic);
    for (i, &a) in layout.order.iter().enumerate() {
        let text = &mut pieces[i];
        let r = &regions[&a];
        let fallthrough = layout.order.get(i + 1);
        if layout.labels.contains(&a) {
            writeln!(text, "{}:", label(a)).unwrap();
        }
        for line in &r.lines {
            writeln!(text, "    {line}").unwrap();
        }
        if let Some((_, test)) = guards.get(&i) {
            writeln!(text, "    if {} {{", guard(test)).unwrap();
            continue;
        }
        let next = match &r.exit {
            Branch(c, t, f) if let Some(arm) = arms.get(&a) => {
                let (test, after) = if arm == t {
                    (c.clone(), *f)
                } else {
                    (invert(c), *t)
                };
                let branch = &regions[arm];
                let Next(dst) = branch.exit else {
                    unreachable!()
                };
                writeln!(text, "    if {} {{", guard(&test)).unwrap();
                for line in &branch.lines {
                    writeln!(text, "        {line}").unwrap();
                }
                if dst != after {
                    writeln!(text, "        goto {};", label(dst)).unwrap();
                }
                writeln!(text, "    }}").unwrap();
                after
            }
            Branch(c, t, f) if fallthrough == Some(t) => {
                writeln!(text, "    if {} goto {};", guard(&invert(c)), label(*f)).unwrap();
                continue;
            }
            Branch(c, t, f) => {
                writeln!(text, "    if {} goto {};", guard(c), label(*t)).unwrap();
                *f
            }
            Switch(selector, targets) => {
                writeln!(text, "    switch ({selector}) {{").unwrap();
                // Group by destination while keeping first-case order.
                let mut groups = BTreeMap::<u64, Vec<usize>>::new();
                for (key, &t) in targets.iter().enumerate() {
                    groups.entry(t).or_default().push(key);
                }
                for t in targets {
                    let Some(keys) = groups.remove(t) else {
                        continue;
                    };
                    let (last, rest) = keys.split_last().unwrap();
                    for key in rest {
                        writeln!(text, "        case {key}:").unwrap();
                    }
                    writeln!(text, "        case {last}: goto {};", label(*t)).unwrap();
                }
                writeln!(text, "    }}").unwrap();
                continue;
            }
            Next(t) => *t,
            Done => continue,
        };
        if fallthrough != Some(&next) {
            writeln!(text, "    goto {};", label(next)).unwrap();
        }
    }
    let mut ends = Vec::new();
    for (i, piece) in pieces.into_iter().enumerate() {
        while ends.last() == Some(&i) {
            ends.pop();
            writeln!(text, "{}    }}", "    ".repeat(ends.len())).unwrap();
        }
        let indent = "    ".repeat(ends.len());
        for line in piece.lines() {
            writeln!(text, "{indent}{line}").unwrap();
        }
        if let Some(&(end, _)) = guards.get(&i) {
            ends.push(end);
        }
    }
    for t in layout
        .labels
        .into_iter()
        .filter(|t| !regions.contains_key(t))
    {
        writeln!(text, "{}: unresolved_transfer({t:#x});", label(t)).unwrap();
    }
}

fn reduce(root: u64, regions: &mut BTreeMap<u64, Region>, allow_loops: bool) {
    reduce_pinned(root, regions, allow_loops, &BTreeSet::new());
}
fn reduce_pinned(
    root: u64,
    regions: &mut BTreeMap<u64, Region>,
    allow_loops: bool,
    pinned: &BTreeSet<u64>,
) {
    use Exit::*;
    for _ in 0..64 {
        let mut counts = BTreeMap::<u64, usize>::new();
        *counts.entry(root).or_default() += 1;
        for &label in pinned {
            *counts.entry(label).or_default() += 1;
        }
        for r in regions.values() {
            match r.exit {
                Next(t) => *counts.entry(t).or_default() += 1,
                Branch(_, a, b) => {
                    *counts.entry(a).or_default() += 1;
                    *counts.entry(b).or_default() += 1;
                }
                Switch(_, ref list) => {
                    for &t in list.iter().collect::<BTreeSet<_>>() {
                        *counts.entry(t).or_default() += 1;
                    }
                }
                Done => {}
            }
        }
        let mut changed = false;
        let keys: Vec<_> = regions.keys().copied().collect();
        let mut touched = BTreeSet::new();
        for a in keys {
            if touched.contains(&a) {
                continue;
            }
            let Some(mut r) = regions.remove(&a) else {
                continue;
            };
            let unique = |t: &u64| {
                counts.get(t) == Some(&1) && !touched.contains(t) && regions.contains_key(t)
            };
            let through =
                |t: &u64, end: u64| unique(t) && matches!(regions[t].exit,Next(n) if n==end);
            if let Branch(cond, yes, no) = &r.exit
                && let Some((test, merged)) = short_circuit(cond, *yes, *no, regions, unique)
            {
                regions.remove(&test);
                r.exit = merged;
                regions.insert(a, r);
                touched.insert(a);
                changed = true;
                continue;
            }
            let mut reduced = true;
            match r.exit.clone() {
                Switch(selector, targets)
                    if let Some(join) = switch_join(&targets, regions, unique) =>
                {
                    let mut grouped = BTreeMap::<u64, Vec<usize>>::new();
                    for (key, t) in targets.iter().enumerate() {
                        grouped.entry(*t).or_default().push(key);
                    }
                    r.lines.push(format!("switch ({selector}) {{"));
                    for (t, keys) in grouped {
                        for key in keys {
                            r.lines.push(format!("    case {key}:"));
                        }
                        r.lines.push("    {".into());
                        let falls_out = if Some(t) == join {
                            true
                        } else {
                            let arm = regions.remove(&t).unwrap();
                            r.lines
                                .extend(arm.lines.into_iter().map(|l| format!("        {l}")));
                            matches!(arm.exit, Next(_))
                        };
                        if falls_out {
                            r.lines.push("        break;".into());
                        }
                        r.lines.push("    }".into());
                    }
                    r.lines.push("}".into());
                    r.exit = join.map_or(Done, Next);
                }
                Next(t) if t == a => {
                    let body = std::mem::take(&mut r.lines);
                    r.lines.push("while (true) {".into());
                    nest(&mut r.lines, body);
                    r.lines.push("}".into());
                    r.exit = Done;
                }
                Next(t) if unique(&t) => {
                    let tail = regions.remove(&t).unwrap();
                    r.lines.extend(tail.lines);
                    r.exit = tail.exit;
                }
                Branch(c, t, f) if a == t || a == f => {
                    let (cond, after) = if t == a { (c, f) } else { (invert(&c), t) };
                    let body = std::mem::take(&mut r.lines);
                    // A do-while condition is outside the body scope.
                    // Test body-local values before leaving their block.
                    if body.iter().any(|line| loops::declares_operand(line, &cond)) {
                        r.lines.push("while (true) {".into());
                        nest(&mut r.lines, body);
                        r.lines
                            .push(format!("    if {} break;", guard(&invert(&cond))));
                        r.lines.push("}".into());
                    } else {
                        r.lines.push("do {".into());
                        nest(&mut r.lines, body);
                        r.lines.push(format!("}} while {};", guard(&cond)));
                    }
                    r.exit = Next(after);
                }
                Branch(c, t, f) if through(&t, a) || through(&f, a) => {
                    let (condition, b, after) = if through(&t, a) {
                        (c, t, f)
                    } else {
                        (invert(&c), f, t)
                    };
                    let body = regions.remove(&b).unwrap();
                    if r.lines.is_empty() {
                        r.lines.push(format!("while {} {{", guard(&condition)));
                    } else {
                        let prefix = std::mem::take(&mut r.lines);
                        r.lines.push("while (true) {".into());
                        nest(&mut r.lines, prefix);
                        r.lines
                            .push(format!("    if {} break;", guard(&invert(&condition))));
                    }
                    nest(&mut r.lines, body.lines);
                    r.lines.push("}".into());
                    r.exit = Next(after);
                }
                Branch(c, t, f) if through(&t, f) || through(&f, t) => {
                    let (condition, b, after) = if through(&t, f) {
                        (c, t, f)
                    } else {
                        (invert(&c), f, t)
                    };
                    r.lines.push(format!("if {} {{", guard(&condition)));
                    nest(&mut r.lines, regions.remove(&b).unwrap().lines);
                    r.lines.push("}".into());
                    r.exit = Next(after);
                }
                Branch(c, t, f)
                    if t != f
                        && unique(&t)
                        && unique(&f)
                        && match (&regions[&t].exit, &regions[&f].exit) {
                            (Next(x), Next(y)) => x == y,
                            (Done, Done) => true,
                            _ => false,
                        } =>
                {
                    let yes = regions.remove(&t).unwrap();
                    let no = regions.remove(&f).unwrap();
                    // Keep a short terminating guard flat when the other
                    // arm contains a substantial continuation. Never move a
                    // declaration outside a branch with a shared successor.
                    if matches!(yes.exit, Done)
                        && matches!(no.exit, Done)
                        && ((yes.lines.len() == 1 && no.lines.len() >= 3)
                            || (no.lines.len() == 1 && yes.lines.len() >= 3))
                    {
                        let (test, guarded, rest) = if yes.lines.len() == 1 {
                            (c, yes, no)
                        } else {
                            (invert(&c), no, yes)
                        };
                        r.lines.push(format!("if {} {{", guard(&test)));
                        nest(&mut r.lines, guarded.lines);
                        r.lines.push("}".into());
                        r.lines.extend(rest.lines);
                        r.exit = Done;
                    } else {
                        r.lines.push(format!("if {} {{", guard(&c)));
                        nest(&mut r.lines, yes.lines);
                        r.lines.push("} else {".into());
                        nest(&mut r.lines, no.lines);
                        r.lines.push("}".into());
                        r.exit = yes.exit;
                    }
                }
                // A single-entry terminating arm can be emitted as an
                // early exit even if the other arm flows to a shared join.
                Branch(c, t, f)
                    if t != f
                        && ((unique(&t) && matches!(regions[&t].exit, Done))
                            || (unique(&f) && matches!(regions[&f].exit, Done))) =>
                {
                    let (condition, arm, after) = if unique(&t) && matches!(regions[&t].exit, Done)
                    {
                        (c, t, f)
                    } else {
                        (invert(&c), f, t)
                    };
                    r.lines.push(format!("if {} {{", guard(&condition)));
                    nest(&mut r.lines, regions.remove(&arm).unwrap().lines);
                    r.lines.push("}".into());
                    r.exit = Next(after);
                }
                _ => reduced = false,
            }
            regions.insert(a, r);
            if reduced {
                changed = true;
                touched.insert(a);
            }
        }
        if changed {
            continue;
        }
        if allow_loops && loops::fold(root, regions) {
            continue;
        }
        // Prefer a shared return after an if/else when normal reduction works.
        // Inline shared, value-only return epilogues on unconditional edges.
        // This turns loop exits carrying different phi copies into early returns.
        let returns = regions
            .iter()
            .filter_map(|(&addr, r)| {
                if pinned.contains(&addr) {
                    return None;
                }
                let [line] = r.lines.as_slice() else {
                    return None;
                };
                if addr != root
                    && matches!(r.exit, Done)
                    && matches!(line.as_str(), "continue;" | "break;")
                {
                    return Some((addr, line.clone()));
                }
                let value = line.strip_prefix("return ")?.strip_suffix(';')?;
                (addr != root
                    && matches!(r.exit, Done)
                    && value
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_'))
                .then_some((addr, line.clone()))
            })
            .collect::<BTreeMap<_, _>>();
        for r in regions.values_mut() {
            if let Branch(c, t, f) = &r.exit
                && t != f
            {
                let arm = if let Some(line) = returns.get(t) {
                    Some((*t, *f, c.clone(), line))
                } else {
                    returns.get(f).map(|line| (*f, *t, invert(c), line))
                };
                if let Some((taken, other, condition, line)) = arm {
                    r.lines.push(format!("if {} {line}", guard(&condition)));
                    r.exit = Next(other);
                    *counts.get_mut(&taken).unwrap() -= 1;
                    changed = true;
                }
            }
            if let Next(t) = r.exit
                && let Some(line) = returns.get(&t)
            {
                changed = true;
                r.lines.push(line.clone());
                r.exit = Done;
                *counts.get_mut(&t).unwrap() -= 1;
            }
        }
        for t in returns.keys() {
            if counts[t] == 0 {
                regions.remove(t);
            }
        }
        if !changed {
            break;
        }
    }
}

// All non-terminating arms must flow to one continuation. It can be
// reached directly by a case, and may have unrelated predecessors.
fn switch_join(
    targets: &[u64],
    regions: &BTreeMap<u64, Region>,
    unique: impl Fn(&u64) -> bool,
) -> Option<Option<u64>> {
    if targets.is_empty() {
        return None;
    }
    let mut join = None;
    for t in targets {
        let next = if !unique(t) {
            if !regions.contains_key(t) {
                return None;
            }
            *t
        } else {
            match regions[t].exit {
                Exit::Done => continue,
                Exit::Next(dst) if regions.contains_key(&dst) => dst,
                _ => return None,
            }
        };
        if join.replace(next).is_some_and(|old| old != next) {
            return None;
        }
    }
    Some(join)
}
