//! Last-stage switch layout. Exclusive arms can move into the switch.
//! Shared tails stay at their original labels. One common continuation
//! can use a break, while other destinations remain explicit transfers.
use super::{Exit::*, *};

pub(super) fn lower(
    root: u64,
    regions: &mut BTreeMap<u64, Region>,
    synthetic: &BTreeSet<u64>,
    pinned: &mut BTreeSet<u64>,
    actions: &BTreeMap<u64, String>,
    trial: bool,
    arm_depth: usize,
) {
    let mut counts = BTreeMap::<u64, usize>::new();
    let mut switches = vec![];
    for (&pc, r) in regions.iter() {
        for t in loops::successors(&r.exit) {
            *counts.entry(t).or_default() += 1;
        }
        if matches!(r.exit, Switch(..)) {
            switches.push(pc);
        }
    }
    for pc in switches {
        let Some(Region {
            exit: Switch(selector, targets),
            ..
        }) = regions.get(&pc)
        else {
            continue;
        };
        let mut groups = BTreeMap::<u64, Vec<usize>>::new();
        for (n, &t) in targets.iter().enumerate() {
            groups.entry(t).or_default().push(n);
        }
        if groups.is_empty() {
            continue;
        }
        let mut exclusive = BTreeSet::new();
        let mut votes = BTreeMap::<u64, usize>::new();
        for &t in groups.keys() {
            let arm = regions.get(&t).filter(|r| {
                t!=pc && t!=root && !pinned.contains(&t) && !actions.contains_key(&t)
                && counts[&t]==1 && !matches!(r.exit,Switch(..))
                // A break generated for a surrounding loop would bind to this switch.
                && !r.lines.iter().any(|l|l.contains("break;"))
            });
            if arm.is_some() {
                exclusive.insert(t);
            }
            let destinations = arm.map_or_else(|| vec![t], |r| loops::successors(&r.exit));
            for d in destinations {
                if !actions.contains_key(&d) && regions.contains_key(&d) {
                    *votes.entry(d).or_default() += 1;
                }
            }
        }
        // One exclusive case can fall through into a second case
        // when those two edges account for every entry into the latter.
        // Keep both case labels and print the shared body exactly once.
        let mut falls = BTreeMap::new();
        if trial {
            for a in exclusive.clone() {
                let Next(t) = regions[&a].exit else { continue };
                if t == pc
                    || t == root
                    || !groups.contains_key(&t)
                    || counts.get(&t) != Some(&2)
                    || actions.contains_key(&t)
                    || pinned.contains(&t)
                {
                    continue;
                }
                let Some(r) = regions.get(&t) else { continue };
                if matches!(r.exit, Switch(..)) || r.lines.iter().any(|l| l.contains("break;")) {
                    continue;
                }
                falls.insert(a, t);
                exclusive.insert(t);
                for d in loops::successors(&r.exit) {
                    if !actions.contains_key(&d) && regions.contains_key(&d) {
                        *votes.entry(d).or_default() += 1;
                    }
                }
            }
        }
        // Recount exit votes at the leaves of the expanded case arms.
        let mut private = BTreeSet::new();
        if arm_depth > 0 {
            votes.clear();
            for &start in groups.keys() {
                let mut work = vec![(start, 0)];
                while let Some((node, depth)) = work.pop() {
                    if depth > 0
                        && depth <= arm_depth
                        && node != root
                        && node != pc
                        && !groups.contains_key(&node)
                        && !actions.contains_key(&node)
                        && !pinned.contains(&node)
                        && counts.get(&node) == Some(&1)
                        && regions.get(&node).is_some_and(|r| {
                            r.lines.len() <= 28
                                && !matches!(r.exit, Switch(..))
                                && !r.lines.iter().any(|l| l.contains("break;"))
                        })
                    {
                        private.insert(node);
                    }
                    if (depth == 0 && exclusive.contains(&node)) || private.contains(&node) {
                        if !falls.contains_key(&node) {
                            for child in loops::successors(&regions[&node].exit) {
                                work.push((child, depth + 1));
                            }
                        }
                    } else if !actions.contains_key(&node)
                        && regions.contains_key(&node)
                        && !exclusive.contains(&node)
                    {
                        *votes.entry(node).or_default() += 1;
                    }
                }
            }
        }
        // If a case leaves the surrounding loop, a switch break must
        // be followed by a second break at loop scope.
        let leave = actions
            .iter()
            .find(|(_, v)| v.as_str() == "break;")
            .map(|(&k, _)| k)
            .filter(|k| groups.contains_key(k));
        let join = leave.or_else(|| {
            votes
                .into_iter()
                .filter(|(k, _)| !exclusive.contains(k))
                .max_by_key(|(_, n)| *n)
                .map(|(t, _)| t)
        });
        let mut lines = vec![format!("switch ({selector}) {{")];
        let mut jump = |t: u64| {
            if Some(t) == join {
                "break;".into()
            } else if let Some(a) = actions.get(&t) {
                a.clone()
            } else {
                pinned.insert(t);
                format!("goto {};", label(t, synthetic))
            }
        };
        let mut groups = groups.into_iter().collect::<Vec<_>>();
        let order = groups
            .iter()
            .map(|(pc, keys)| (*pc, keys[0]))
            .collect::<BTreeMap<_, _>>();
        let followers = falls
            .iter()
            .map(|(a, t)| (*t, order[a]))
            .collect::<BTreeMap<_, _>>();
        groups.sort_by_key(|(pc, keys)| {
            (
                followers.get(pc).copied().unwrap_or(keys[0]),
                followers.contains_key(pc),
            )
        });
        for (t, keys) in groups {
            for k in keys {
                lines.push(format!("    case {k}:"));
            }
            if !exclusive.contains(&t) {
                lines.last_mut().unwrap().push_str(&format!(" {}", jump(t)));
                continue;
            }
            lines.push("    {".into());
            if falls.contains_key(&t) {
                let arm = regions.remove(&t).unwrap();
                lines.extend(arm.lines.into_iter().map(|l| format!("        {l}")));
                lines.push("        /* fall through */".into());
            } else {
                emit_arm(&mut lines, regions, &private, &mut jump, join, t, 8);
            }
            lines.push("    }".into());
        }
        lines.push("}".into());
        let r = regions.get_mut(&pc).unwrap();
        r.lines.extend(lines);
        r.exit = if leave.is_some() {
            r.lines.push("break;".into());
            Done
        } else {
            join.map_or(Done, Next)
        };
    }
}

// Walk only single-entry descendants. A generated transfer into the
// enclosing switch must never capture an existing loop break.
fn emit_arm(
    lines: &mut Vec<String>,
    regions: &mut BTreeMap<u64, Region>,
    private: &BTreeSet<u64>,
    jump: &mut impl FnMut(u64) -> String,
    join: Option<u64>,
    pc: u64,
    depth: usize,
) {
    let arm = regions.remove(&pc).unwrap();
    let pad = " ".repeat(depth);
    lines.extend(arm.lines.into_iter().map(|l| format!("{pad}{l}")));
    match arm.exit {
        Done => {}
        Next(n) if private.contains(&n) => emit_arm(lines, regions, private, jump, join, n, depth),
        Next(n) => lines.push(format!("{pad}{}", jump(n))),
        Branch(c, y, n) => {
            let (c, y, n) = if Some(y) == join
                || (private.contains(&y) && !private.contains(&n) && Some(n) != join)
            {
                (invert(&c), n, y)
            } else {
                (c, y, n)
            };
            if private.contains(&y) {
                lines.push(format!("{pad}if {} {{", guard(&c)));
                emit_arm(lines, regions, private, jump, join, y, depth + 4);
                lines.push(format!("{pad}}}"));
            } else {
                lines.push(format!("{pad}if {} {}", guard(&c), jump(y)));
            }
            if private.contains(&n) {
                emit_arm(lines, regions, private, jump, join, n, depth);
            } else {
                lines.push(format!("{pad}{}", jump(n)));
            }
        }
        Switch(..) => unreachable!(),
    }
}

#[test]
fn private_branch_ends_at_shared_exit_and_respects_external_entries() {
    let block = |line: &str, exit| Region {
        lines: vec![line.to_owned()],
        exit,
    };
    for pin in [false, true] {
        let mut map = BTreeMap::from([
            (1, block("start();", Switch("kind".into(), vec![2, 3, 2]))),
            (2, block("check();", Branch("ok".into(), 4, 5))),
            (3, block("skip();", Next(5))),
            (4, block("write();", Next(5))),
            (5, block("return finish();", Done)),
        ]);
        let mut pins = if pin {
            BTreeSet::from([4])
        } else {
            BTreeSet::new()
        };
        lower(
            1,
            &mut map,
            &BTreeSet::new(),
            &mut pins,
            &BTreeMap::new(),
            true,
            6,
        );
        let code = map[&1].lines.join("\n");
        assert_eq!(code.matches("case ").count(), 3);
        assert!(matches!(map[&1].exit, Next(5)));
        assert_eq!(code.contains("goto loc_4;"), pin, "{code}");
        assert_eq!(map.contains_key(&4), pin);
        assert_eq!(code.matches("write();").count(), usize::from(!pin));
        assert_eq!(map[&5].lines, ["return finish();"]);
    }
}
