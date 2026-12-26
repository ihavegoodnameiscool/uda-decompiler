mod corpus;
mod interpreter;
mod listings;
pub mod metrics;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use uda_analysis::{
    Rendering, Session,
    ssa::{Op, Term, Type},
};
use uda_core::Image;

type Reference = extern "C" fn(u32, u32) -> u32;
const FUNCTIONS: [(&str, Reference); 48] = [
    ("guarded_join", corpus::guarded_join),
    ("carried_pair", corpus::carried_pair),
    ("bounded_sum", corpus::bounded_sum),
    ("odd_steps", corpus::odd_steps),
    ("shared_left", corpus::shared_left),
    ("shared_right", corpus::shared_right),
    ("shared_join", corpus::shared_join),
    ("shared_fan", corpus::shared_fan),
    ("shared_loop", corpus::shared_loop),
    ("shared_root", corpus::shared_root),
    ("route_pair", corpus::route_pair),
    ("cross_pair", corpus::cross_pair),
    ("fold_pair", corpus::fold_pair),
    ("branch_pair", corpus::branch_pair),
    ("relay_pair", corpus::relay_pair),
    ("merge_pair", corpus::merge_pair),
    ("guard_pair", corpus::guard_pair),
    ("deep_pair", corpus::deep_pair),
    ("pass_pair", corpus::pass_pair),
    ("swap_pair", corpus::swap_pair),
    ("chain_pair", corpus::chain_pair),
    ("select_pair", corpus::select_pair),
    ("saved_pair", corpus::saved_pair),
    ("joined_pair", corpus::joined_pair),
    ("nested_fold", corpus::nested_fold),
    ("split_return", corpus::split_return),
    ("across_call", corpus::across_call),
    ("merged_call", corpus::merged_call),
    ("cpp_bytes", cpp_bytes),
    ("cpp_pair", cpp_pair),
    ("affine", corpus::affine),
    ("signed_min", corpus::signed_min),
    ("unsigned_max", corpus::unsigned_max),
    ("masked", corpus::masked),
    ("threshold", corpus::threshold),
    ("diamond", corpus::diamond),
    ("predicate", corpus::predicate),
    ("cascade", corpus::cascade),
    ("recurrence", corpus::recurrence),
    ("compose", corpus::compose),
    ("rotate_mix", corpus::rotate_mix),
    ("counts", corpus::counts),
    ("reverse_mix", corpus::reverse_mix),
    ("insert_field", corpus::insert_field),
    ("shift_mix", corpus::shift_mix),
    ("choose", corpus::choose),
    ("conditional_sum", corpus::conditional_sum),
    ("signed_shift", corpus::signed_shift),
];
const DYNAMIC: [&str; 6] = [
    "conditional_slot",
    "saved_slot",
    "invoke_slot",
    "select_slot",
    "repeat_slot",
    "table_slot",
];
const MEMORY_CASES: [&str; 6] = [
    "record_merge",
    "record_exchange",
    "read_field",
    "write_field",
    "record_score",
    "record_update",
];
const RANDOM_PAIRS: usize = 256;
const DATA: [u32; 14] = [
    0,
    1,
    2,
    4,
    7,
    14,
    15,
    29,
    99,
    100,
    101,
    0x7fff_ffff,
    0x8000_0000,
    u32::MAX,
];

#[derive(Default, Serialize, Debug)]
struct Output {
    surface: metrics::Metrics,
    bodies: usize,
    two_parameters: usize,
    without_goto: usize,
    pointer_parameters: usize,
    boolean_results: usize,
    switches: usize,
    loops: usize,
}
impl Output {
    // Surface measures for this fixed corpus, using simple C-like signatures.
    // These do not score semantics or infer the correctness of a prototype.
    fn record(&mut self, body: &str) {
        let Some((header, _)) = body.split_once('{') else {
            return;
        };
        let Some((ret, params)) = header.split_once('(') else {
            return;
        };
        self.surface.add(&metrics::count(body));
        self.bodies += 1;
        self.switches += usize::from(body.contains("switch ("));
        self.loops += usize::from(body.contains("while (") || body.contains("for ("));
        self.two_parameters += usize::from(params.matches(',').count() == 1);
        self.without_goto += usize::from(!body.contains("goto "));
        self.pointer_parameters += usize::from(params.contains('*') || params.contains("ptr<"));
        self.boolean_results += usize::from(ret.trim_start().starts_with("bool "));
    }
}
#[derive(Default, Serialize, Debug)]
pub struct Score {
    pub sha256: String,
    #[serde(skip)]
    pub samples: Vec<Sample>,
    uda: Output,
    #[serde(skip_serializing_if = "Option::is_none")]
    baseline: Option<Output>,
    pub forwarded_loads: usize,
    pub reused_loads: usize,
    pub joined_loads: usize,
    pub dynamic_cases: usize,
    pub dynamic_sites: usize,
    pub unknown_targets: usize,
    pub opt: u8,
    functions: usize,
    ssa: usize,
    typed_bodies: usize,
    phi_nodes: usize,
    unknown_types: usize,
    warnings: usize,
    calls: usize,
    checked_inputs: usize,
    checked_call_arguments: usize,
    pub checked_listings: usize,
    pub checked_returns: usize,
    pub checked_memory: usize,
    missing: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ida: Option<Output>,
}

#[derive(Debug, Serialize)]
pub struct Sample {
    pub name: String,
    pub address: u64,
    pub uda: String,
    pub ida: Option<String>,
    pub baseline: Option<String>,
    pub unknown_targets: usize,
}
fn command(cmd: &mut Command) -> String {
    let out = cmd.output().unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
    assert!(
        out.status.success(),
        "{cmd:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn compile(dir: &Path, target: &str, opt: u8) -> PathBuf {
    let obj = dir.join("corpus.o");
    let binary = dir.join("sample");
    command(
        Command::new("rustc")
            .args([
                "--edition=2024",
                "--crate-type=lib",
                "--emit=obj",
                "-Cpanic=abort",
                "-Cdebug-assertions=no",
                "--target",
                target,
            ])
            .args(
                target
                    .starts_with("x86_64")
                    .then_some("-Ctarget-feature=+lzcnt,+bmi1"),
            )
            .arg(format!("-Copt-level={opt}"))
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("benchmarks/corpus.rs"))
            .arg("-o")
            .arg(&obj),
    );
    let cpp = dir.join("locals.o");
    command(
        Command::new("clang++")
            .arg(format!("--target={target}"))
            .args([
                "-std=c++17",
                "-ffreestanding",
                "-fno-exceptions",
                "-fno-rtti",
                "-fno-stack-protector",
                "-c",
            ])
            .arg(format!("-O{opt}"))
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("benchmarks/locals.cpp"))
            .arg("-o")
            .arg(&cpp),
    );
    if target.ends_with("apple-darwin") {
        command(
            Command::new("cc")
                .arg("-dynamiclib")
                .arg(&obj)
                .arg(&cpp)
                .arg("-o")
                .arg(&binary),
        );
    } else {
        let sysroot = PathBuf::from(command(Command::new("rustc").args(["--print", "sysroot"])));
        let host = host();
        let lld = sysroot.join(format!("lib/rustlib/{host}/bin/rust-lld"));
        command(
            Command::new(lld)
                .env("DYLD_LIBRARY_PATH", sysroot.join("lib"))
                .args(["-flavor", "gnu", "-e", "0"])
                .arg(&obj)
                .arg(&cpp)
                .arg("-o")
                .arg(&binary),
        );
    }
    binary
}

fn measure(path: &Path, opt: u8) -> Score {
    let data = fs::read(path).unwrap();
    let image = Image::parse(&data).unwrap();
    let session = Session::new(&image).unwrap();
    let resolve = |name| session.resolve(Some(name)).unwrap();
    let mut score = Score {
        sha256: image.info().sha256.clone(),
        opt,
        ..Score::default()
    };
    let mut programs = BTreeMap::new();
    let mut globals = interpreter::Memory::new();
    for name in FUNCTIONS.iter().map(|f| f.0).chain(MEMORY_CASES) {
        let address = resolve(name);
        let d = session.decompile(address).unwrap();
        score.uda.record(&d.pseudocode);
        score.samples.push(Sample {
            name: name.into(),
            address,
            uda: d.pseudocode.clone(),
            ida: None,
            baseline: None,
            unknown_targets: d.graph.calls.iter().filter(|c| c.target.is_none()).count(),
        });
        if name == "choose" {
            for label in ["switch (", "case 4:", "case 14:", "case 29:", "default:"] {
                assert_eq!(
                    d.pseudocode.matches(label).count(),
                    1,
                    "-O{opt} {}",
                    d.pseudocode
                );
            }
        }
        if name == "recurrence" {
            assert!(
                d.pseudocode.contains("while (") && !d.pseudocode.contains("goto "),
                "-O{opt} {}",
                d.pseudocode
            );
        }
        score.functions += 1;
        score.warnings += d.graph.warnings.len();
        let targets: &[&str] = match name {
            "compose" | "across_call" | "merged_call" => &["affine", "threshold"],
            "route_pair" => &["joined_pair", "saved_pair"],
            "cross_pair" => &["route_pair", "chain_pair"],
            "fold_pair" => &["pass_pair"],
            "branch_pair" => &["swap_pair", "affine", "threshold"],
            "relay_pair" => &["branch_pair", "cross_pair"],
            "merge_pair" => &["fold_pair", "select_pair", "affine"],
            "guard_pair" => &["merge_pair", "saved_pair"],
            "shared_left" => &["bounded_sum", "pass_pair"],
            "shared_right" => &["odd_steps", "pass_pair"],
            "shared_join" | "shared_fan" => &["shared_left", "shared_right"],
            "shared_loop" => &["shared_join", "bounded_sum"],
            "shared_root" => &["shared_fan", "shared_loop"],
            "deep_pair" => &["relay_pair", "guard_pair"],
            "pass_pair" => &["affine"],
            "swap_pair" => &["pass_pair"],
            "chain_pair" | "saved_pair" => &["pass_pair", "swap_pair"],
            "select_pair" => &["chain_pair"],
            "joined_pair" => &["saved_pair", "select_pair"],
            _ => &[],
        };
        if !targets.is_empty() {
            let unrolled = if name == "fold_pair" && d.call_inputs.len() == 8 {
                8
            } else {
                1
            };
            // LLVM can duplicate the final affine call into both arms.
            let split = name == "merge_pair" && d.call_inputs.len() == 4;
            assert_eq!(
                d.call_inputs.len(),
                targets.len() * unrolled + usize::from(split),
                "{name}"
            );
            for c in &d.call_inputs {
                assert!(
                    !c.partial && c.stack_arguments.is_empty(),
                    "{name} {}",
                    d.pseudocode
                );
                let regs: Vec<_> = c.arguments.iter().flatten().map(|a| a.register).collect();
                assert!(regs == d.abi.args()[..2], "{name} {regs:?}");
                score.checked_call_arguments += regs.len();
            }
            let mut calls = d
                .graph
                .calls
                .iter()
                .filter_map(|c| c.target)
                .collect::<Vec<_>>();
            calls.sort();
            let mut expected: Vec<_> = targets
                .iter()
                .map(|t| resolve(t))
                .cycle()
                .take(targets.len() * unrolled)
                .collect();
            if split {
                expected.push(resolve("affine"));
            }
            expected.sort();
            assert_eq!(calls, expected);
            score.calls += calls.len();
        } else {
            assert!(d.graph.calls.is_empty(), "{name}");
        }
        let Some(s) = d.ssa else {
            score.missing.push(name.into());
            continue;
        };
        assert_eq!(s.inputs.len(), 2, "{name} {}", d.pseudocode);
        for (&id, &reg) in s.inputs.iter().zip(d.abi.args()) {
            assert_eq!(s.values[id].location, reg, "{name} {}", d.pseudocode);
        }
        score.checked_inputs += s.inputs.len();
        score.ssa += 1;
        score.forwarded_loads += s.memory.forwarded_loads;
        score.reused_loads += s.memory.reused_loads;
        score.joined_loads += s.memory.joined_loads;
        score.unknown_targets += score.samples.last().unwrap().unknown_targets;

        score.typed_bodies += usize::from(d.rendering == Rendering::Ssa);
        score.phi_nodes += s
            .values
            .iter()
            .filter(|v| matches!(v.op, Op::Phi(_)))
            .count();
        score.unknown_types += s
            .inputs
            .iter()
            .filter(|&&id| s.values[id].ty == Type::Unknown)
            .count();
        if matches!(name, "read_field" | "write_field") {
            assert_eq!(
                s.values[s.inputs[0]].ty,
                Type::Pointer {
                    access_bits: Some(32)
                },
                "{name}"
            );
        }
        if name == "recurrence" {
            assert!(s.blocks.iter().any(|b| !b.phis.is_empty()));
        }
        if name == "predicate" {
            assert_eq!(s.result, Type::Bool);
        }
        if name == "signed_min" || name == "unsigned_max" {
            let expected = if name == "signed_min" {
                Type::Signed(32)
            } else {
                Type::Unsigned(32)
            };
            for &input in &s.inputs {
                assert_eq!(s.values[input].ty, expected, "{name}");
            }
        }
        // Optimized ELF loops may hoist a function pointer from the GOT.
        // Model the exact slot in synthetic memory, never call the address.
        for v in &s.values {
            if let Op::Assign(Term::Unary(op, p)) = &v.op
                && op == "load64"
                && let Term::Const(slot) = **p
                && let Some(value) = image.linked_pointer(slot as u64)
            {
                interpreter::store(&mut globals, slot as u64, 64, value);
            }
        }
        programs.insert(address, s);
    }
    for name in FUNCTIONS.iter().map(|f| f.0).chain(MEMORY_CASES) {
        let address = resolve(name);
        if !programs.contains_key(&address) {
            continue;
        }
        for (x, y) in pairs() {
            let mut fields = [x.rotate_left(11), x];
            let mut mem = globals.clone();
            let ptr = 0x1000;
            interpreter::store(&mut mem, ptr, 32, u64::from(fields[0]));
            interpreter::store(&mut mem, ptr + 4, 32, u64::from(fields[1]));
            let record = name.starts_with("record_");
            let mut item = corpus::Item {
                weight: (u64::from(x) << 32) | u64::from(x.rotate_left(7)),
                count: x.rotate_right(11),
            };
            if record {
                interpreter::store(&mut mem, ptr, 64, item.weight);
                interpreter::store(&mut mem, ptr + 8, 32, item.count.into());
            }
            let (a, expected) = match name {
                "record_exchange" => (ptr, corpus::record_exchange(&mut item, y)),
                "record_merge" => (ptr, corpus::record_merge(&mut item, y)),
                "record_score" => (ptr, corpus::record_score(&item, y)),
                "record_update" => (ptr, corpus::record_update(&mut item, y)),
                "read_field" => (ptr, corpus::read_field(&fields, y).into()),
                "write_field" => (ptr, corpus::write_field(&mut fields, y).into()),
                _ => (
                    u64::from(x),
                    FUNCTIONS.iter().find(|f| f.0 == name).unwrap().1(x, y).into(),
                ),
            };
            let got = interpreter::run(&programs, address, &[a, y.into()], &mut mem, 0);
            assert_eq!(
                if record { got } else { got & 0xffff_ffff },
                expected,
                "{name}({x},{y}) at -O{opt}"
            );
            score.checked_returns += 1;
            // Only stack addresses may change outside the two-word fixture.
            mem.retain(|&p, _| !(0xf0000..0x100000).contains(&p));
            let mut want = globals.clone();
            interpreter::store(&mut want, ptr, 32, u64::from(fields[0]));
            interpreter::store(&mut want, ptr + 4, 32, u64::from(fields[1]));
            if record {
                interpreter::store(&mut want, ptr, 64, item.weight);
                interpreter::store(&mut want, ptr + 8, 32, item.count.into());
            }
            assert_eq!(mem, want, "{name}({x},{y}) at -O{opt}");
            if MEMORY_CASES.contains(&name) {
                score.checked_memory += 1;
            }
        }
    }
    // These destinations are external inputs. Count them separately:
    // no expected address exists and the interpreter never calls host pointers.
    for name in DYNAMIC {
        let address = resolve(name);
        let d = session.decompile(address).unwrap();
        let sites = d.graph.calls.len();
        assert!(
            sites > 0 && d.graph.calls.iter().all(|c| c.target.is_none()),
            "{name} {}",
            d.pseudocode
        );
        score.dynamic_cases += 1;
        score.dynamic_sites += sites;
        score.uda.record(&d.pseudocode);
        score.samples.push(Sample {
            name: name.into(),
            address,
            uda: d.pseudocode,
            ida: None,
            baseline: None,
            unknown_targets: sites,
        });
    }
    score.checked_listings = listings::verify(&score);
    score
}
fn pairs() -> impl Iterator<Item = (u32, u32)> {
    // Give every build the same full-width inputs as well as the boundary grid.
    let mut seed = 0xc4af_beef_5231_a7d9u64;
    let random = (0..RANDOM_PAIRS).map(move |_| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed as u32, (seed >> 32) as u32)
    });
    DATA.into_iter()
        .flat_map(|x| DATA.map(|y| (x, y)))
        .chain(random)
}
pub fn host() -> String {
    let v = command(Command::new("rustc").arg("-vV"));
    v.lines()
        .find_map(|s| s.strip_prefix("host: "))
        .unwrap()
        .into()
}
pub fn suite(target: &str, ida: Option<&Path>, baseline: Option<&Path>) -> Vec<Score> {
    (0..=3)
        .map(|opt| {
            let dir = tempfile::tempdir().unwrap();
            let path = compile(dir.path(), target, opt);
            let mut score = measure(&path, opt);
            if let Some(exe) = baseline {
                let mut previous = Output::default();
                for sample in &mut score.samples {
                    let txt = command(
                        Command::new(exe)
                            .arg(&path)
                            .arg("decompile")
                            .arg(format!("{:#x}", sample.address))
                            .arg("--json"),
                    );
                    let d: serde_json::Value = serde_json::from_str(&txt).expect("UDA CLI JSON");
                    assert_eq!(d["graph"]["function"]["address"], sample.address);
                    let body = d["pseudocode"].as_str().unwrap();
                    previous.record(body);
                    sample.baseline = Some(body.to_owned());
                }
                assert_eq!(previous.bodies, score.samples.len());
                score.baseline = Some(previous);
            }
            if let Some(exe) = ida {
                command(
                    Command::new(exe)
                        .current_dir(dir.path())
                        .env("TERM", "xterm")
                        .args(["-A", "-Ohexrays:-nosave:reference.c:ALL", "sample"]),
                );
                let output = fs::read_to_string(dir.path().join("reference.c")).unwrap();
                let mut reference = Output::default();
                for chunk in output.split("//----- (").skip(1) {
                    let Some((line, body)) = chunk.split_once('\n') else {
                        continue;
                    };
                    let Some(address) = line
                        .split_once(')')
                        .and_then(|(a, _)| u64::from_str_radix(a, 16).ok())
                    else {
                        continue;
                    };
                    let Some(sample) = score.samples.iter_mut().find(|s| s.address == address)
                    else {
                        continue;
                    };
                    let Some((body, _)) = body.split_once("\n}") else {
                        continue;
                    };
                    let body = format!("{}\n}}\n", body.trim());
                    assert!(sample.ida.is_none(), "duplicate IDA body at {address:#x}");
                    reference.record(&body);
                    sample.ida = Some(body);
                }
                let missed = score
                    .samples
                    .iter()
                    .filter(|s| s.ida.is_none())
                    .map(|s| (&s.name, s.address))
                    .collect::<Vec<_>>();
                assert!(
                    missed.is_empty(),
                    "unmatched IDA functions at O{opt}: {missed:?}"
                );
                score.ida = Some(reference);
            }
            score
        })
        .collect()
}
pub fn check(scores: &[Score]) {
    for score in scores {
        assert!(score.missing.is_empty(), "{score:?}");
        assert_eq!(
            score.checked_returns,
            (FUNCTIONS.len() + MEMORY_CASES.len()) * (DATA.len().pow(2) + RANDOM_PAIRS)
        );
        assert_eq!(
            score.checked_memory,
            MEMORY_CASES.len() * (DATA.len().pow(2) + RANDOM_PAIRS)
        );
        assert_eq!(
            score.checked_listings,
            listings::CASES.len() * (DATA.len().pow(2) + RANDOM_PAIRS)
        );
        assert!(matches!(score.calls, 44 | 45 | 51 | 52));
        assert_eq!(score.dynamic_cases, DYNAMIC.len());
        assert_eq!(score.checked_inputs, 2 * score.functions);
        assert_eq!(score.checked_call_arguments, 2 * score.calls);
        assert_eq!(score.typed_bodies, score.functions);
        assert_eq!(score.unknown_types, 0);
        assert_eq!(score.warnings, 0);
    }
}

// Independent reference implementations for the freestanding C++ inputs.
pub extern "C" fn cpp_bytes(x: u32, y: u32) -> u32 {
    ((x >> 8) & 255).wrapping_add((y >> 16) & 65535)
}
pub extern "C" fn cpp_pair(x: u32, y: u32) -> u32 {
    (if x < y { x.wrapping_add(y) } else { x ^ y }).wrapping_sub(y)
}
