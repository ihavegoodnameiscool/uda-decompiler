#![cfg(all(
    any(target_arch = "aarch64", target_arch = "x86_64"),
    any(target_os = "macos", target_os = "linux")
))]
use serde_json::Value;
use std::process::Command;
#[test]
fn optimized_rust_call_chain() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ledger");
    let compile = Command::new("rustc")
        .args([
            "--edition=2024",
            "-C",
            "opt-level=2",
            "../uda-analysis/examples/ledger.rs",
            "-o",
        ])
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let query = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_uda"))
            .arg(&file)
            .arg("--json")
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let diag = query(&["diagnostics"]);
    assert!(diag["candidates"].as_u64().unwrap() >= 3);
    assert!(diag["instruction_visits"].as_u64().unwrap() > 0);
    assert!(diag["renderers"].as_object().unwrap().is_empty());
    assert!(diag["incomplete"].as_u64().unwrap() <= diag["candidates"].as_u64().unwrap());
    let d = query(&["decompile", "ledger::invoice"]);
    let text = d["pseudocode"].as_str().unwrap();
    assert_eq!(text.matches("ledger::adjust(").count(), 2, "{text}");
    assert!(
        !text.contains("adjust()") && !text.contains("adjust(...)"),
        "{text}"
    );
    assert!(text.contains("+ 10"), "{text}");
    let report = query(&["decompile", "ledger::total"]);
    assert!(report["pseudocode"].as_str().unwrap().contains("while"));
    let trace = query(&[
        "trace",
        "ledger::total",
        "--to",
        "ledger::adjust",
        "--arguments",
    ]);
    assert_eq!(trace["code"].as_array().unwrap().len(), 3);
    let loop_call = &trace["code"][0]["call_inputs"][0];
    assert_eq!(loop_call["address"], trace["edges"][0]["address"]);
    let sources = loop_call["arguments"][0]["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2, "{loop_call}");
    assert!(sources.iter().all(|s| s["Write"].is_u64()));
    let edges = trace["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 3);
    assert_ne!(edges[1]["address"], edges[2]["address"]);
    assert_eq!(edges[1]["target"], edges[2]["target"]);
    let callers = query(&[
        "trace",
        "ledger::adjust",
        "--callers",
        "--to",
        "ledger::total",
    ]);
    assert_eq!(callers["edges"].as_array().unwrap().len(), 3);
    let callback = query(&["trace", "ledger::apply"]);
    assert!(callback["edges"][0]["target"].is_null());
    assert!(!callback["warnings"].as_array().unwrap().is_empty());
    #[cfg(target_os = "macos")]
    {
        let address = trace["root"].as_u64().unwrap().to_string();
        assert!(
            Command::new("strip")
                .arg("-x")
                .arg(&file)
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(query(&["trace", &address])["edges"], trace["edges"]);
    }
}

// Evaluate the returned expression tree independently of its text printer.
// The oracle below is the original Rust function, never the loaded binary.
#[path = "../../uda-analysis/examples/ledger.rs"]
#[allow(dead_code)]
mod ledger;
fn evaluate(expr: &uda_analysis::Expr, args: &[(&str, i32)]) -> i64 {
    use uda_analysis::Expr::*;
    let eval = |e: &uda_analysis::Expr| evaluate(e, args);
    match expr {
        Imm(n) => *n,
        Reg(name, _) => i64::from(args.iter().find(|(n, _)| *n == name).unwrap().1),
        Unary(op, e) => match op.as_str() {
            "u32" => i64::from(eval(e) as u32),
            "i32" => i64::from(eval(e) as i32),
            "-" => eval(e).wrapping_neg(),
            other => panic!("unexpected unary {other}"),
        },
        Binary(op, a, b) => {
            let (a, b) = (eval(a), eval(b));
            match *op {
                "+" => a.wrapping_add(b),
                "-" => a.wrapping_sub(b),
                ">" => (a > b) as i64,
                "<" => (a < b) as i64,
                ">=" => (a >= b) as i64,
                "<=" => (a <= b) as i64,
                "==" => (a == b) as i64,
                "!=" => (a != b) as i64,
                other => panic!("unexpected operator {other}"),
            }
        }
        Select(c, t, f) => {
            if eval(c) != 0 {
                eval(t)
            } else {
                eval(f)
            }
        }
        Condition(c) => panic!("unresolved condition {c}"),
    }
}
#[test]
fn recovered_expression_matches_source() {
    for optimization in ["0", "2"] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ledger");
        let result = Command::new("rustc")
            .args([
                "--edition=2024",
                "-C",
                &format!("opt-level={optimization}"),
                "../uda-analysis/examples/ledger.rs",
                "-o",
            ])
            .arg(&file)
            .status()
            .unwrap();
        assert!(result.success());
        let bytes = std::fs::read(file).unwrap();
        let image = uda_core::Image::parse(&bytes).unwrap();
        let session = uda_analysis::Session::new(&image).unwrap();
        let report = session
            .decompile(session.resolve(Some("ledger::adjust")).unwrap())
            .unwrap();
        let expr = report
            .expression
            .as_ref()
            .unwrap_or_else(|| panic!("{}", report.pseudocode));
        let regs = report.abi.args();
        let values = [i32::MIN, -110, -1, 0, 1, 99, 100, 101, 102, i32::MAX];
        for a in values {
            for b in values {
                let got = evaluate(expr, &[(regs[0], a), (regs[1], b)]) as i32;
                assert_eq!(
                    got,
                    ledger::adjust(a, b),
                    "adjust({a}, {b}) at opt-level={optimization}"
                );
            }
        }
    }
}
