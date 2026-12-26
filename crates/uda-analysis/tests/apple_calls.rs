//! Assemble and link only the local fixture. The library is never loaded.
#![cfg(target_os = "macos")]
use std::{fs, process::Command};
use uda_analysis::{Decompilation, Session};
const SOURCE: &str = include_str!("fixtures/format_calls.s");

fn fixture(source: &str) -> Decompilation {
    let tmp = tempfile::tempdir().unwrap();
    let asm = tmp.path().join("fixture.s");
    let image = tmp.path().join("fixture.dylib");
    fs::write(&asm, source).unwrap();
    assert!(
        Command::new("cc")
            .args(["-arch", "arm64", "-dynamiclib"])
            .arg(asm)
            .arg("-o")
            .arg(&image)
            .status()
            .unwrap()
            .success()
    );
    let bytes = fs::read(image).unwrap();
    let img = uda_core::Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    s.decompile(s.resolve(Some("_show_messages")).unwrap())
        .unwrap()
}
#[test]
fn apple_variadics_preserve_each_path_and_its_provenance() {
    let d = fixture(SOURCE);
    let p = &d.pseudocode;
    for expected in [
        r#"_emit(0, "Current identity is %d", i32(loaded), ...)"#,
        r#"_emit(0, "%s %d", cstr(result), i32(loaded), ...)"#,
        r#"_emit(0, "Current asset id is %lld", i64(loaded2), ...)"#,
        "return 0;",
    ] {
        assert!(p.contains(expected), "{p}");
    }
    assert!(!p.contains("store64") && !p.contains("sp ="), "{p}");
    assert_eq!(p.matches("return 0;").count(), 1, "{p}");
    let mut diag = uda_analysis::diagnostics::Report::default();
    diag.decompiled(&d);
    assert_eq!(diag.incomplete, 0);
    assert_eq!(diag.renderers["partial SSA"], 1);
    assert!(diag.fallback_reasons.is_empty());
    assert!(p.contains("(loaded == 5) && (loaded2 != 0)"), "{p}");
    assert_eq!(p.matches("_name(").count(), 1);
    assert_eq!(p.matches("_emit(").count(), 3);
    assert_eq!(
        diag.decompiler_issues["inferred stack arguments"].occurrences,
        2
    );
    let shared = &d.call_inputs[1];
    assert!(shared.partial);
    assert_eq!(shared.stack_arguments.len(), 3);
    assert_eq!(
        shared
            .stack_arguments
            .iter()
            .filter(|a| a.offset == 8)
            .count(),
        1
    );
    for a in &shared.stack_arguments {
        let b = d
            .graph
            .blocks
            .iter()
            .find(|b| Some(b.address) == a.predecessor)
            .unwrap();
        assert!(b.instructions.iter().any(|i| i.address == a.store));
    }
}
#[test]
fn ambiguous_slots_and_unknown_conversions_retain_the_stores() {
    for source in [
        SOURCE.replace("%s %d", "%s %f"),
        SOURCE.replace("stp x0, x21, [sp]", "str x0, [sp]"),
        SOURCE.replace("stp x0, x21, [sp]", "str x0, [sp]\n    str x21, [sp]"),
        SOURCE.replace("stp x0, x21, [sp]", "stp x0, x21, [sp]\n    mov x21, #0"),
        SOURCE
            .replace("stp x22, x21, [sp, #16]", "stp x22, x21, [sp]")
            .replace("ldp x22, x21, [sp, #16]", "ldp x22, x21, [sp]"),
    ] {
        let d = fixture(&source);
        assert!(
            d.call_inputs[1].stack_arguments.is_empty(),
            "{}",
            d.pseudocode
        );
        assert!(
            d.pseudocode.contains("store64(frame, result)"),
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn possible_inputs_follow_the_same_edge_as_the_format_string() {
    let src = SOURCE
        .replace("Lsimple:\n", "Lsimple:\n    mov x2, #13\n")
        .replace("    bl _name\n", "    bl _name\n    mov x2, #29\n");
    let d = fixture(&src);
    let p = &d.pseudocode;
    assert_eq!(d.rendering, uda_analysis::Rendering::PartialSsa, "{p}");
    let (yes, no) = p.split_once("} else {").unwrap();
    for (arm, n, fmt) in [(yes, 13, "Current identity is %d"), (no, 29, "%s %d")] {
        assert!(
            arm.contains(&format!("possible inputs: x2 = {n}")) && arm.contains(fmt),
            "{p}"
        );
    }
    assert_eq!(p.matches("_emit(").count(), 3);
    assert_eq!(d.call_inputs[1].stack_arguments.len(), 3);
}
