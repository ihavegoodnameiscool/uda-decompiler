use super::{Exit::*, *};

fn listing(blocks: impl IntoIterator<Item = (u64, &'static str, Exit)>) -> String {
    let mut text = String::new();
    let graph = blocks
        .into_iter()
        .map(|(pc, line, exit)| {
            let lines = if line.is_empty() {
                vec![]
            } else {
                vec![line.to_owned()]
            };
            (pc, Region { lines, exit })
        })
        .collect();
    emit(&mut text, 1, graph);
    text
}

#[test]
fn loop_break_continue_and_header_effects_stay_on_their_paths() {
    let out = listing([
        (1, "probe();", Branch("ready".into(), 2, 5)),
        (2, "advance();", Branch("skip".into(), 1, 3)),
        (3, "record();", Branch("stop".into(), 5, 4)),
        (4, "finish();", Next(1)),
        (5, "return value;", Done),
    ]);
    assert_eq!(
        out.trim(),
        r#"while (true) {
        probe();
        if (!(ready)) break;
        advance();
        if (skip) continue;
        record();
        if (stop) break;
        finish();
    }
    return value;"#,
        "{out}"
    );
}

#[test]
fn nested_loop_recovery_never_redirects_an_outer_exit() {
    let out = listing([
        (1, "", Branch("outer".into(), 2, 7)),
        (2, "init();", Next(3)),
        (3, "", Branch("inner".into(), 4, 6)),
        (4, "step();", Branch("skip".into(), 3, 5)),
        (5, "use_item();", Branch("stop".into(), 6, 3)),
        (6, "advance();", Next(1)),
        (7, "return value;", Done),
    ]);
    assert_eq!(out.matches("while ").count(), 2, "{out}");
    assert!(!out.contains("goto "), "{out}");
    for token in [
        "init();",
        "step();",
        "use_item();",
        "advance();",
        "return value;",
    ] {
        assert_eq!(out.matches(token).count(), 1, "{out}");
    }
    assert!(out.find("use_item();") < out.find("advance();"), "{out}");
}

#[test]
fn shared_switch_join_is_emitted_once_with_grouped_cases() {
    let out = listing([
        (1, "", Switch("tag".into(), vec![2, 3, 2, 4, 5])),
        (2, "a();", Next(5)),
        (3, "b();", Next(5)),
        (4, "return 17;", Done),
        (5, "return done();", Done),
    ]);
    for token in ["a();", "b();", "return 17;", "return done();"] {
        assert_eq!(out.matches(token).count(), 1, "{out}");
    }
    assert_eq!(out.matches("break;").count(), 3, "{out}");
    assert!(out.contains("case 0:\n        case 2:"), "{out}");
    assert!(!out.contains("goto "), "{out}");
}

#[test]
fn multi_entry_cycle_and_missing_targets_keep_explicit_edges() {
    let out = listing([
        (1, "", Branch("left".into(), 2, 3)),
        (2, "a();", Branch("repeat_a".into(), 3, 99)),
        (3, "b();", Branch("repeat_b".into(), 2, 98)),
    ]);
    assert!(
        out.contains("goto loc_") && !out.contains("while "),
        "{out}"
    );
    for token in [
        "a();",
        "b();",
        "loc_62: unresolved_transfer(0x62);",
        "loc_63: unresolved_transfer(0x63);",
    ] {
        assert_eq!(out.matches(token).count(), 1, "{out}");
    }
    for line in out.lines() {
        if let Some((_, dest)) = line.split_once("goto ") {
            assert!(
                out.contains(&format!("{}:", dest.trim_end_matches(';'))),
                "{out}"
            );
        }
    }
}

#[test]
fn inversion_changes_only_the_top_level_test() {
    assert_eq!(invert("flag == 0"), "flag != 0");
    for expr in [
        "pick(a == b)",
        "(a == b) + n",
        "a == b && c",
        "mask & (x != 0)",
    ] {
        assert_eq!(invert(expr), format!("!({expr})"));
    }
}

// Exercise the emitted text itself, independently of the SSA interpreter.
// Only these generated integer fixtures, never loaded binaries, are built
// and run. A step bound makes cyclic paths deterministic.
#[cfg(target_os = "macos")]
#[test]
fn rendered_paths_match_the_graph() {
    use std::{fmt::Write, fs, process::Command};
    let tmp = tempfile::tempdir().unwrap();
    let mut src = String::from("#include <stdio.h>\n#include <stdbool.h>\n#include <stdint.h>\n");
    let mut main = String::from("int main(void) {\n");
    let mut seed = 9_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 12) as u64
    };
    for case in 0..7168 {
        let mut graph = BTreeMap::new();
        let size = if case >= 6144 {
            12 + case as u64 % 5
        } else {
            8 + case as u64 % 9
        };
        for pc in 1..=size {
            // Forward edges stress copyable shared tails and high fan-in
            // exits. Preserve the original cyclic sample and its RNG stream.
            if (3072..4608).contains(&case) {
                let mut lines = vec![format!("state = (state << 5) + state + {pc}u;")];
                let exit = if pc == size {
                    lines.push("return state;".into());
                    Done
                } else {
                    let target = pc + 1 + next() % (size - pc);
                    match next() % 5 {
                        0 => Next(target),
                        1 | 2 => Branch(format!("(state & {}) != 0", 1 << pc), size, pc + 1),
                        _ => Branch(format!("(state & {}) != 0", 1 << pc), target, pc + 1),
                    }
                };
                graph.insert(pc, Region { lines, exit });
                continue;
            }
            let t = next() % size + 1;
            let f = next() % size + 1;
            // Loop bodies with converging paths, early exits and edges
            // to the header exercise scopes nested in a real loop.
            let exit = if case >= 6144 {
                // Grouped cases, private descendants and shared tails.
                // Some paths re-enter the dispatch or escape the loop.
                let test = format!("(state & {}) != 0", 1 << pc);
                match pc {
                    1 => Switch("state % 5".into(), vec![2, 3, 4, 2, 5]),
                    2..=5 => Branch(test, pc + 4, if t % 2 == 0 { size } else { size - 1 }),
                    p if p >= size => Done,
                    p if p == size - 1 => Branch(test, if case % 2 == 0 { 1 } else { size }, size),
                    _ => Branch(
                        test,
                        if f % 3 == 0 { size } else { size - 1 },
                        pc + 1 + t % (size - pc),
                    ),
                }
            } else if case >= 4608 {
                let test = format!("(state & {}) != 0", 1 << pc);
                if pc == size {
                    Done
                } else if pc + 1 == size {
                    Branch(test, 1, size)
                } else {
                    let dst = match next() % 7 {
                        0 => 1,
                        1 => size,
                        2 | 3 => size - 1,
                        _ => pc + 1 + t % (size - pc - 1),
                    };
                    Branch(test, dst, pc + 1)
                }
            } else {
                match next() % 6 {
                    0 if pc != 1 => Done,
                    1 => Next(t),
                    2 if case >= 384 => Switch(
                        "state % 5".into(),
                        vec![t, f, next() % size + 1, t, next() % size + 1],
                    ),
                    2 => Switch("state % 3".into(), vec![t, f, t]),
                    _ => Branch(format!("(state & {}) != 0", 1 << pc), t, f),
                }
            };
            let mut lines = vec![
                format!("state = state * 33u + {pc}u;"),
                "if (--steps == 0) return state;".into(),
            ];
            if matches!(exit, Done) {
                lines.push("return state;".into());
            }
            graph.insert(pc, Region { lines, exit });
        }
        // Discard unreachable nodes as the actual graph builder does.
        let mut seen = BTreeSet::new();
        let mut work = vec![1];
        while let Some(pc) = work.pop() {
            if seen.insert(pc) {
                match &graph[&pc].exit {
                    Done => {}
                    Next(n) => work.push(*n),
                    Branch(_, t, f) => work.extend([*t, *f]),
                    Switch(_, targets) => work.extend(targets),
                }
            }
        }
        graph.retain(|a, _| seen.contains(a));
        writeln!(
            src,
            "static uint32_t f{case}(uint32_t state) {{ unsigned steps=40;"
        )
        .unwrap();
        emit(&mut src, 1, graph.clone());
        // Clang cannot infer that state % 3 exhausts all three cases.
        src.push_str("__builtin_trap(); }\n");
        for initial in 0..32u32 {
            let mut state = initial;
            let mut pc = 1;
            for _ in 0..40 {
                state = state.wrapping_mul(33).wrapping_add(pc as u32);
                pc = match &graph[&pc].exit {
                    Done => break,
                    Next(n) => *n,
                    Branch(_, t, f) => {
                        if state & (1 << pc) != 0 {
                            *t
                        } else {
                            *f
                        }
                    }
                    Switch(_, targets) => targets[state as usize % targets.len()],
                };
            }
            writeln!(
                main,
                "if (f{case}({initial}) != {state}u) {{ printf(\"{case}\"); return 1; }}"
            )
            .unwrap();
        }
    }
    let file = tmp.path().join("paths.c");
    let bin = tmp.path().join("paths");
    fs::write(&file, format!("{src}{main}return 0;}}")).unwrap();
    let build = Command::new("cc")
        .args(["-std=c11", "-O0", "-Werror=return-type"])
        .arg(file)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let result = Command::new(bin).output().unwrap();
    if !result.status.success() {
        let id = String::from_utf8_lossy(&result.stdout);
        panic!(
            "wrong path in case {id}: {}",
            src.split(&format!("uint32_t f{id}("))
                .nth(1)
                .unwrap_or("")
                .split("static")
                .next()
                .unwrap()
        );
    }
}

#[test]
fn multi_exit_loop_keeps_the_other_escape_and_its_target() {
    let out = listing([
        (1, "", Branch("enter".into(), 2, 5)),
        (2, "tick();", Branch("active".into(), 3, 5)),
        (3, "", Branch("cancel".into(), 6, 4)),
        (4, "step();", Branch("again".into(), 2, 6)),
        (5, "finish();", Next(7)),
        (6, "cancelled();", Next(7)),
        (7, "return;", Done),
    ]);
    // Cancellation returns from the loop. Skipping it or losing
    // activity reaches finish(). Only the plain return is duplicated.
    assert_eq!(
        out.trim(),
        r#"if (enter) {
        while (true) {
            tick();
            if (!(active)) break;
            if (!(cancel)) {
                step();
                if (again) continue;
            }
            cancelled();
            return;
        }
    }
    finish();
    return;"#
    );
}

#[test]
fn inner_dispatch_keeps_loop_exits_separate() {
    let out = listing([
        (1, "", Branch("outer".into(), 2, 8)),
        (2, "init();", Next(3)),
        (3, "poll();", Switch("kind".into(), vec![4, 5, 6, 3, 4, 8])),
        (4, "consume();", Next(3)),
        (5, "log();", Branch("cancel".into(), 8, 3)),
        (6, "advance();", Next(1)),
        (8, "return finalize();", Done),
    ]);
    assert_eq!(out.matches("while ").count(), 2, "{out}");
    assert_eq!(out.matches("case ").count(), 6, "{out}");
    for token in [
        "init();",
        "poll();",
        "consume();",
        "log();",
        "advance();",
        "return finalize();",
    ] {
        assert_eq!(out.matches(token).count(), 1, "{out}");
    }
    assert!(out.contains("continue;") && out.contains("break;"), "{out}");
}

#[test]
fn shared_switch_destinations_keep_one_copy_and_external_entry() {
    let out = listing([
        (1, "", Branch("fast".into(), 6, 2)),
        (2, "", Switch("select()".into(), vec![3, 4, 5, 3, 6])),
        (3, "first();", Next(6)),
        (4, "second();", Next(6)),
        (5, "third();", Next(7)),
        (6, "shared();", Next(7)),
        (7, "return finalize();", Done),
    ]);
    for token in [
        "first();",
        "second();",
        "third();",
        "shared();",
        "return finalize();",
        "select()",
    ] {
        assert_eq!(out.matches(token).count(), 1, "{out}");
    }
    assert_eq!(out.matches("case ").count(), 5, "{out}");
    assert!(
        out.contains("break;") && out.matches("goto ").count() < 4,
        "{out}"
    );
}

#[test]
fn forward_guards_keep_side_entries_and_pinned_labels() {
    let regions = BTreeMap::from([
        (
            1,
            Region {
                lines: vec![],
                exit: Branch("go".into(), 2, 4),
            },
        ),
        (
            2,
            Region {
                lines: vec!["work();".into()],
                exit: Branch("more".into(), 3, 4),
            },
        ),
        (
            3,
            Region {
                lines: vec!["again();".into()],
                exit: Next(4),
            },
        ),
        (
            4,
            Region {
                lines: vec!["return;".into()],
                exit: Done,
            },
        ),
    ]);
    let check = |regions: &BTreeMap<_, _>, pins| {
        let mut layout = layout::Layout {
            order: regions.keys().copied().collect(),
            labels: Default::default(),
        };
        layout.guards(regions, &Default::default(), pins).0
    };
    let guards = check(&regions, BTreeSet::new());
    assert_eq!(guards[&0], (3, "go".into()));
    assert_eq!(guards[&1], (3, "more".into()));
    assert!(check(&regions, BTreeSet::from([3])).is_empty());
    let mut other = regions;
    other.insert(
        5,
        Region {
            lines: vec![],
            exit: Switch("x".into(), vec![3, 4, 3]),
        },
    );
    assert!(check(&other, BTreeSet::new()).is_empty());
}

#[test]
fn late_reduction_keeps_embedded_targets_and_folds_unpinned_tails() {
    let mut r = BTreeMap::from([
        (
            1,
            Region {
                lines: vec!["if (external) goto loc_3;".into()],
                exit: Next(2),
            },
        ),
        (
            2,
            Region {
                lines: vec!["work();".into()],
                exit: Next(3),
            },
        ),
        (
            3,
            Region {
                lines: vec!["return;".into()],
                exit: Done,
            },
        ),
    ]);
    reduce_pinned(1, &mut r, false, &BTreeSet::from([3]));
    assert!(matches!(r[&1].exit, Next(3)));
    assert!(r.contains_key(&3) && !r.contains_key(&2));
}

#[test]
fn a_shared_decision_can_split_but_a_memory_read_cannot() {
    for (test, expected) in [
        ("ready", true),
        ("load32(arg)", false),
        ("this->flag", false),
        ("next()", false),
    ] {
        let mut map = BTreeMap::from([
            (
                1,
                Region {
                    lines: vec![],
                    exit: Branch("ok".into(), 2, 3),
                },
            ),
            (
                2,
                Region {
                    lines: vec![],
                    exit: Branch(test.into(), 4, 3),
                },
            ),
            (
                3,
                Region {
                    lines: vec!["finish();".into()],
                    exit: Done,
                },
            ),
            (
                4,
                Region {
                    lines: vec!["step();".into()],
                    exit: Next(2),
                },
            ),
        ]);
        assert_eq!(dominance::split(1, &mut map), expected);
        assert!(map.contains_key(&2));
        if expected {
            assert!(matches!(&map[&1].exit,Branch(t,4,3) if t.contains("&&")));
        }
    }
}

#[test]
fn dominated_join_requires_all_entries_and_no_cycle() {
    let region = |exit| Region {
        lines: vec!["touch();".into()],
        exit,
    };
    let graph = BTreeMap::from([
        (1, region(Branch("a".into(), 2, 5))),
        (2, region(Branch("b".into(), 3, 5))),
        (3, region(Branch("c".into(), 4, 5))),
        (4, region(Next(5))),
        (5, region(Done)),
    ]);
    let mut good = graph.clone();
    assert!(dominance::collapse(1, &mut good, &BTreeSet::new()).is_some());
    assert_eq!(good[&1].lines.join("\n").matches("touch();").count(), 4);
    assert!(matches!(good[&1].exit, Next(5)));
    assert!(dominance::collapse(1, &mut graph.clone(), &BTreeSet::from([3])).is_none());
    let mut cycle = graph;
    cycle.get_mut(&4).unwrap().exit = Next(2);
    assert!(dominance::collapse(1, &mut cycle, &BTreeSet::new()).is_none());
}

#[test]
fn fallthrough_never_copies_a_shared_switch_body() {
    let mut graph = BTreeMap::from([
        (
            1,
            Region {
                lines: vec![],
                exit: Switch("tag".into(), vec![2, 3, 4, 2]),
            },
        ),
        (
            2,
            Region {
                lines: vec!["prepare();".into()],
                exit: Next(3),
            },
        ),
        (
            3,
            Region {
                lines: vec!["commit();".into()],
                exit: Done,
            },
        ),
        (
            4,
            Region {
                lines: vec!["return;".into()],
                exit: Done,
            },
        ),
    ]);
    switches::lower(
        1,
        &mut graph,
        &BTreeSet::new(),
        &mut BTreeSet::new(),
        &BTreeMap::new(),
        true,
        6,
    );
    let code = graph[&1].lines.join("\n");
    assert_eq!(code.matches("commit();").count(), 1);
    assert!(
        code.contains("fall through") && code.find("prepare()") < code.find("commit()"),
        "{code}"
    );
}

#[test]
fn self_loop_tests_its_local_before_closing_the_block() {
    let text = listing([
        (
            1,
            "bits8 value = read();",
            Branch("value == 0".into(), 1, 2),
        ),
        (2, "return;", Done),
    ]);
    assert!(
        text.contains(
            "while (true) {\n        bits8 value = read();\n        if (value != 0) break;\n    }"
        ),
        "{text}"
    );
    assert_eq!(text.matches("read()").count(), 1);
    let outer = listing([
        (1, "value = read();", Branch("value == 0".into(), 1, 2)),
        (2, "return;", Done),
    ]);
    assert!(outer.contains("} while (value == 0);"), "{outer}");
}

#[test]
fn early_returns_do_not_declare_loop_operands() {
    for line in ["    return merged;", "return 1;", "goto loc_1;"] {
        assert!(!loops::declares_operand(line, "merged != 1"));
    }
    assert!(loops::declares_operand("    bits32 merged;", "merged != 1"));
}

#[test]
fn bit_test_inversion_respects_grouping() {
    assert_eq!(invert("(status & 8) == 0"), "(status & 8) != 0");
    assert_eq!(invert("status & 8 == 0"), "!(status & 8 == 0)");
    assert_eq!(invert("(a < b)"), "!(a < b)");
    assert_eq!(invert("(a < b) || (c < d)"), "!((a < b) || (c < d))");
}

#[test]
fn factor_shared_latches_without_moving_updates_or_early_exits() {
    let code = listing([
        (1, "init();", Branch("n == 0".into(), 6, 2)),
        (2, "read();", Branch("special".into(), 3, 4)),
        (3, "fast();", Branch("n != 0".into(), 2, 6)),
        (4, "slow();", Branch("stop".into(), 6, 5)),
        (5, "advance();", Branch("n == 0".into(), 6, 2)),
        (6, "return n;", Done),
    ]);
    assert!(
        code.contains("while (n != 0)") && !code.contains("goto "),
        "{code}"
    );
    for effect in ["init();", "read();", "fast();", "slow();", "advance();"] {
        assert_eq!(code.matches(effect).count(), 1, "{code}");
    }
}

#[test]
fn loop_rotation_requires_the_same_test_and_destinations() {
    let code = listing([
        (1, "", Branch("available".into(), 2, 3)),
        (2, "step();", Branch("more".into(), 2, 3)),
        (3, "return;", Done),
    ]);
    assert!(
        code.contains("available") && code.contains("more"),
        "{code}"
    );
}
