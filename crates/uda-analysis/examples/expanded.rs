//! ARM64 macOS known-source stress suite. Compile once per optimization level,
//! then inspect identical code with and without symbols. No fixture is executed.
#[path = "../benchmarks/interpreter.rs"]
mod interpreter;
use serde_json::json;
use std::{collections::BTreeMap, fmt::Write, fs, process::Command};
use uda_analysis::{Rendering, Session};
use uda_core::Image;

const GROUPS: usize = 160;
const FAMILIES: [&str; 10] = [
    "leaf", "relay", "join", "loop", "spill", "branch", "nested", "chain", "guarded", "carry",
];
fn source() -> String {
    let mut s =
        String::from("typedef unsigned long U;\n#define F __attribute__((used,noinline)) U\n");
    for i in 0..GROUPS {
        let k = 3 + 2 * i;
        writeln!(
            s,
            r#"
F leaf{i}(U a,U b) {{return a*{k}UL+b;}}
F relay{i}(U a,U b) {{return leaf{i}(b,a+{k});}}
F join{i}(U a,U b) {{if(a<b) return leaf{i}(a,b); return relay{i}(a,b);}}
F loop{i}(U a,U b) {{for(U j=0;j<(b&7);j++) a=(a^{k}UL)+b; return a;}}
F spill{i}(U a,U b) {{volatile U v=a+{k}; if (b&1) v=b; return v+a;}}
F branch{i}(U a,U b) {{return a>{k}UL ? b-a : a+b;}}
F nested{i}(U a,U b) {{return leaf{i}(relay{i}(a,b),b);}}
F guarded{i}(U a,U b) {{if(a==0 || b>{k}UL) return b; if(a==b) return a+1; return a^{k}UL;}}
F carry{i}(U a,U b) {{U y=b;for(U j=0;j<(b&7);j++){{U x=a;a=y+{k}UL;y=x^j;}}return a+y;}}
F chain{i}(U a,U b) {{return join{i}(a,b) ^ branch{i}(b,a);}}
"#
        )
        .unwrap();
    }
    s
}
fn expected(i: usize, f: usize, a: u64, b: u64) -> u64 {
    let k = (3 + 2 * i) as u64;
    let leaf = |x: u64, y: u64| x.wrapping_mul(k).wrapping_add(y);
    let relay = leaf(b, a.wrapping_add(k));
    let join = if a < b { leaf(a, b) } else { relay };
    let branch = |x: u64, y: u64| {
        if x > k {
            y.wrapping_sub(x)
        } else {
            x.wrapping_add(y)
        }
    };
    match f {
        0 => leaf(a, b),
        1 => relay,
        2 => join,
        3 => (0..(b & 7)).fold(a, |v, _| (v ^ k).wrapping_add(b)),
        4 => a.wrapping_add(if b & 1 != 0 { b } else { a.wrapping_add(k) }),
        5 => branch(a, b),
        6 => leaf(relay, b),
        7 => join ^ branch(b, a),
        8 => {
            if a == 0 || b > k {
                b
            } else if a == b {
                a.wrapping_add(1)
            } else {
                a ^ k
            }
        }
        9 => {
            let (mut x, mut y) = (a, b);
            for j in 0..(b & 7) {
                (x, y) = (y.wrapping_add(k), x ^ j);
            }
            x.wrapping_add(y)
        }
        _ => unreachable!(),
    }
}
fn main() {
    let dir = tempfile::tempdir().unwrap();
    let c = dir.path().join("generated.c");
    let binary = dir.path().join("generated.dylib");
    fs::write(&c, source()).unwrap();
    let mut rows = vec![];
    for opt in 0..=3 {
        assert!(
            Command::new("clang")
                .args([
                    "-arch",
                    "arm64",
                    "-dynamiclib",
                    "-fvisibility=hidden",
                    "-fno-stack-protector"
                ])
                .arg(format!("-O{opt}"))
                .arg(&c)
                .arg("-o")
                .arg(&binary)
                .status()
                .unwrap()
                .success()
        );
        let mut labels = BTreeMap::new();
        for stripped in [false, true] {
            if stripped {
                assert!(
                    Command::new("strip")
                        .arg("-x")
                        .arg(&binary)
                        .status()
                        .unwrap()
                        .success()
                );
            }
            let data = fs::read(&binary).unwrap();
            let image = Image::parse(&data).unwrap();
            let session = Session::new(&image).unwrap();
            if !stripped {
                for f in session.functions() {
                    labels.insert(f.name.clone(), f.address);
                }
            }
            let mut programs = BTreeMap::new();
            let mut cases = vec![];
            let mut calls = 0;
            let mut incomplete = 0;
            let mut typed = 0;
            let mut partial = 0;
            let mut checked = 0;
            let mut frames = 0;
            for i in 0..GROUPS {
                for (kind, f) in FAMILIES.iter().enumerate() {
                    let a = labels[&format!("_{f}{i}")];
                    let d = session.decompile(a).unwrap();
                    assert_eq!(d.graph.function.address, a);
                    if stripped {
                        assert!(d.graph.function.symbol.is_none());
                    }
                    calls += d.call_inputs.len();
                    incomplete += d.call_inputs.iter().filter(|c| c.partial).count();
                    typed += usize::from(d.rendering == Rendering::Ssa);
                    partial += usize::from(d.rendering == Rendering::PartialSsa);
                    let body = d
                        .ssa
                        .unwrap_or_else(|| panic!("missing {f}{i} opt {opt} {}", d.pseudocode));
                    frames += usize::from(body.values.iter().any(|v| {
                        matches!(v.op, uda_analysis::ssa::Op::Input) && v.location == "sp"
                    }));
                    assert_eq!(body.inputs.len(), 2, "{f}{i} {}", d.pseudocode);
                    programs.insert(a, body);
                    cases.push((a, i, kind));
                }
            }
            assert_eq!(programs.len(), GROUPS * FAMILIES.len());
            for &(addr, i, kind) in &cases {
                for (a, b) in [
                    (0, 0),
                    (1, 2),
                    (7, 3),
                    (3, 3),
                    (0, 2),
                    (i as u64 * 2 + 3, 9),
                    (u64::MAX, 5),
                    (17, u64::MAX),
                    (1 << 63, 1 << 63),
                    (0xabcd0123456789, 0x123456789ab),
                ] {
                    let result =
                        interpreter::run(&programs, addr, &[a, b], &mut Default::default(), 0);
                    assert_eq!(
                        result,
                        expected(i, kind, a, b),
                        "{}{} opt {opt} args {a} {b}",
                        FAMILIES[kind],
                        i
                    );
                    checked += 1;
                }
            }
            rows.push(json!({"optimization":opt,"stripped":stripped,"functions":cases.len(),"typed":typed,"partial":partial,"calls":calls,"open_calls":incomplete,"frames":frames,"checked_returns":checked}));
            eprintln!("{}", rows.last().unwrap());
        }
    }
    println!("{}",serde_json::to_string_pretty(&json!({"target":"aarch64-apple-darwin","families":FAMILIES,"variants_per_family":GROUPS,"runs":rows})).unwrap());
}
