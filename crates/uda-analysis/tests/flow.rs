//! Only generated local code. Never execute the imported functions or dylib.
#![cfg(target_os = "macos")]
#[path = "../benchmarks/interpreter.rs"]
mod interpreter;
use std::{collections::BTreeMap, fs, process::Command};
use uda_analysis::{Decompilation, Flow, Rendering, Session, ssa::Type};
use uda_core::Image;

const SIGNED: &str = include_str!("fixtures/signed_dispatch.s");
const SOURCE: &str = include_str!("fixtures/flow.s");
fn compile(source: &str, arch: &str) -> Vec<u8> {
    let tmp = tempfile::tempdir().unwrap();
    let asm = tmp.path().join("fixture.s");
    let image = tmp.path().join("fixture.dylib");
    fs::write(&asm, source).unwrap();
    assert!(
        Command::new("cc")
            .args(["-arch", arch, "-dynamiclib"])
            .arg(asm)
            .arg("-o")
            .arg(&image)
            .status()
            .unwrap()
            .success()
    );
    fs::read(image).unwrap()
}
fn select(source: &str) -> Decompilation {
    let bytes = compile(source, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    s.decompile(s.resolve(Some("_select_item")).unwrap())
        .unwrap()
}
#[test]
fn stubs_are_typed_and_nonreturning_edges_are_terminal() {
    let bytes = compile(SOURCE, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let get = |name| s.decompile(s.resolve(Some(name)).unwrap()).unwrap();
    let root = s.resolve(Some("_checked_length")).unwrap();
    let imported = s.resolve(Some("strlen")).unwrap();
    assert_eq!(imported, s.resolve(Some("_strlen")).unwrap());
    let mut trace = s.trace(root, 3, 10, false).unwrap();
    s.include_code(&mut trace);
    assert!(trace.warnings.is_empty(), "{:?}", trace.warnings);
    assert!(
        trace
            .code
            .iter()
            .any(|d| d.pseudocode == "extern u64 strlen(ptr);\n")
    );
    let reverse = s.trace(imported, 1, 10, true).unwrap();
    assert!(
        reverse
            .edges
            .iter()
            .any(|e| e.caller == root && e.target == Some(imported))
    );
    let d = get("_checked_length");
    assert_eq!(d.rendering, Rendering::Ssa);
    assert!(d.graph.warnings.is_empty());
    let b = d
        .graph
        .blocks
        .iter()
        .find(|b| b.instructions.last().unwrap().no_return)
        .unwrap();
    assert!(b.successors.is_empty());
    assert!(
        d.pseudocode.contains("abort();")
            && d.pseudocode.contains("strlen(arg1)")
            && !d.pseudocode.contains("42"),
        "{}",
        d.pseudocode
    );
    assert_eq!(d.graph.calls.len(), 2);
    assert_eq!(
        d.call_inputs[0].prototype.as_ref().unwrap().result,
        Type::Never
    );
    assert_eq!(d.ssa.unwrap().result, Type::Unsigned(64));
    let m = get("_reserve");
    assert_eq!(m.inputs, ["x0"]);
    assert!(
        m.pseudocode.starts_with("ptr _reserve(u64 arg1)"),
        "{}",
        m.pseudocode
    );
    let free = get("_release");
    assert!(
        free.pseudocode.starts_with("void _release(ptr arg1)")
            && !free.pseudocode.contains("= free"),
        "{}",
        free.pseudocode
    );
    let log = get("_log");
    assert!(log.call_inputs[0].partial && log.call_inputs[0].prototype.as_ref().unwrap().variadic);
    assert_eq!(log.rendering, Rendering::PartialSsa);
    assert!(log.pseudocode.contains("printf(arg1, ...)"));
    // Same final path component as a Rust panic routine, no Rust symbol.
    let local = get("_locally_named");
    assert!(local.pseudocode.contains("return 17;"));
    assert!(local.call_inputs[0].prototype.is_none());
}
#[test]
fn alternate_library_and_ordinary_local_symbols_do_not_get_system_contracts() {
    let mut bytes = compile(SOURCE, "arm64");
    let lib = b"/usr/lib/libSystem.B.dylib";
    let pos = bytes.windows(lib.len()).position(|s| s == lib).unwrap();
    bytes[pos + 12] = b'Z';
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let d = s
        .decompile(s.resolve(Some("_checked_length")).unwrap())
        .unwrap();
    assert!(
        d.call_inputs
            .iter()
            .all(|c| c.prototype.is_none() && c.partial)
    );
    assert!(
        d.graph
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .all(|i| !i.no_return)
    );
    assert!(d.pseudocode.contains("42"), "{}", d.pseudocode);
}
#[test]
fn x86_imports_use_the_sysv_register_order() {
    let bytes = compile(
        ".text\n.globl _copy_fixture\n_copy_fixture:\n jmp _memcpy\n",
        "x86_64",
    );
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let d = s
        .decompile(s.resolve(Some("_copy_fixture")).unwrap())
        .unwrap();
    assert_eq!(d.inputs, ["rdi", "rsi", "rdx"]);
    assert!(
        d.pseudocode.contains("memcpy(arg1, arg2, arg3)"),
        "{}",
        d.pseudocode
    );
    assert!(!d.call_inputs[0].partial);
}
#[test]
fn compact_dispatch_preserves_case_order_duplicates_and_default() {
    let setup = "    adrp x9, Ltable@PAGE\n    add x9, x9, Ltable@PAGEOFF\n";
    for source in [
        SOURCE.to_string(),
        signed_table(),
        signed_table().replace("w8, uxtw", "x8, lsl"),
        SIGNED.to_owned(),
        SIGNED.replace("Ljoin:", "Ljoin:\n    add w0, w0, #7"),
        SIGNED
            .replace("cmp w8, #3", "cmp w8, #4")
            .replace("b.ls", "b.lo"),
        SOURCE
            .replace("ldrb w11, [x9, x8]", "ldrh w11, [x9, x8, lsl #1]")
            .replace(".byte", ".short"),
        SOURCE
            .replace(setup, "")
            .replace("    sub w8", &format!("{setup}    sub w8")),
        SOURCE
            .replace("cmp w8, #3", "cmp w8, #4")
            .replace("b.hi", "b.hs"),
    ] {
        let d = select(&source);
        assert!(
            d.graph.warnings.is_empty(),
            "{} {:?}",
            d.pseudocode,
            d.graph.warnings
        );
        let (b, table) = d
            .graph
            .blocks
            .iter()
            .find_map(|b| match &b.instructions.last()?.flow {
                Flow::Switch(t) => Some((b, t)),
                _ => None,
            })
            .unwrap();
        let continuation = source.contains("Ljoin:\n    add");
        if continuation {
            assert_eq!(
                d.pseudocode.matches("break;").count(),
                4,
                "{}",
                d.pseudocode
            );
            assert_eq!(d.pseudocode.matches("return ").count(), 1);
        } else if source.contains("Ljoin:") {
            assert!(!d.pseudocode.contains("break;"));
            for value in [31, 41, 59, 99] {
                assert_eq!(
                    d.pseudocode.matches(&format!("return {value};")).count(),
                    1,
                    "{}",
                    d.pseudocode
                );
            }
        }
        assert_eq!(table.targets.len(), 4);
        assert_eq!(b.successors.len(), 3);
        assert_eq!(table.targets[0], table.targets[2]);
        assert_eq!(d.pseudocode.matches("case ").count(), 4, "{}", d.pseudocode);
        for label in [
            "switch (arg1)",
            "case 2:",
            "case 3:",
            "case 4:",
            "case 5:",
            "default:",
        ] {
            assert!(d.pseudocode.contains(label), "{}", d.pseudocode);
        }
        assert!(
            d.pseudocode.contains("switch (")
                && !d.pseudocode.contains("indirect_jump")
                && !d.pseudocode.contains("loaded")
        );
        let entry = d.graph.function.address;
        let programs = BTreeMap::from([(entry, d.ssa.unwrap())]);
        let mut mem = interpreter::Memory::new();
        let offsets = if table.entry_bytes == 4 {
            [(-8i32) as u64, 0, (-8i32) as u64, 8]
        } else {
            [0, 2, 0, 4]
        };
        for (k, v) in offsets.into_iter().enumerate() {
            interpreter::store(
                &mut mem,
                table.address + k as u64 * u64::from(table.entry_bytes),
                8 * table.entry_bytes,
                v,
            );
        }
        for x in (0..256).chain([u64::MAX, u32::MAX.into(), 0x1_0000_0002]) {
            let want = match x as u32 {
                2 | 4 => 31,
                3 => 41,
                5 => 59,
                _ => 99,
            } + if continuation { 7 } else { 0 };
            assert_eq!(
                interpreter::run(&programs, entry, &[x], &mut mem, 0),
                want,
                "{x}"
            );
        }
    }
}
#[test]
fn invalid_tables_keep_the_indirect_jump() {
    for source in [
        signed_table().replace("-8, 0", "-7, 0"),
        signed_table().replace("-8, 0", "-800, 0"),
        SIGNED.replace("b.ls", "b.le"),
        SOURCE.replace("b.hi", "b.gt"),
        SOURCE.replace("0, 2, 0, 4", "0, 2, 0, 250"),
        SOURCE.replace("cmp w8, #3", "cmp w8, #400"),
        SOURCE.replace("sub w8, w0, #2", "sub x8, x0, #2"),
        SOURCE.replace("Ldispatch:", "Ldispatch:\n    mov x8, x0"),
        SOURCE.replace("__TEXT,__const", "__DATA,__data"),
        // One new case jumps back into the table without the guard.
        SOURCE.replace("mov w0, #31", "b Ldispatch"),
    ] {
        let d = select(&source);
        assert!(
            d.graph
                .warnings
                .iter()
                .any(|w| w.starts_with("unresolved indirect branch")),
            "{}",
            d.pseudocode
        );
        assert!(d.pseudocode.contains("indirect_jump("));
        assert!(!d.pseudocode.contains("switch ("));
    }
}

#[test]
fn terminal_chains_need_evidence_for_every_exit() {
    let bytes = compile(
        r#"
.text
.globl _good
_good:
    bl _second
.globl _second
_second:
    cbz x0, Lvia
    bl _abort
Lvia:
    b _third
.globl _third
_third:
    b _abort
.globl _bad
_bad:
    bl _mixed
.globl _mixed
_mixed:
    cbz x0, Lreturn
    bl _abort
Lreturn:
    ret
.globl _cycle
_cycle:
    bl _loop
.globl _loop
_loop:
    b _cycle
.globl _trap_only
_trap_only:
    bl _breakpoint
.globl _breakpoint
_breakpoint:
    brk #1
    ret
.globl _end
_end:
    ret
"#,
        "arm64",
    );
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    for _ in 0..2 {
        let g = s.graph(s.resolve(Some("_good")).unwrap()).unwrap();
        assert!(g.warnings.is_empty(), "{:?}", g.warnings);
        let ins = &g.blocks[0].instructions[0];
        assert!(ins.no_return && ins.inferred_no_return);
        assert!(g.blocks[0].successors.is_empty());
        for name in ["_bad", "_cycle", "_trap_only"] {
            let g = s.graph(s.resolve(Some(name)).unwrap()).unwrap();
            assert!(!g.blocks[0].instructions[0].no_return, "{name}");
            assert!(
                g.warnings
                    .iter()
                    .any(|s| s.contains("estimated function range")),
                "{name}"
            );
        }
    }
}

#[test]
fn conditional_frames_hide_only_balanced_paths() {
    let source = r#"
.text
.globl _example
_example:
    cbz x0,Lfast
    stp x29,x30,[sp,#-16]!
    mov x29,sp
    bl _strlen
    ldp x29,x30,[sp],#16
    ret
Lfast:
    mov x0,#0
    ret
"#;
    for valid in [true, false] {
        let text = if valid {
            source.to_string()
        } else {
            source.replace("ldp x29,x30", "ldp x29,x19")
        };
        let bytes = compile(&text, "arm64");
        let img = Image::parse(&bytes).unwrap();
        let s = Session::new(&img).unwrap();
        let d = s.decompile(s.resolve(Some("_example")).unwrap()).unwrap();
        assert_eq!(d.pseudocode.contains("store64"), !valid, "{}", d.pseudocode);
        if valid {
            assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
            assert!(d.pseudocode.contains("strlen(arg1)"));
        }
    }
}

const SIGNATURES: &str = include_str!("fixtures/signatures.s");

fn signature_case(source: &str, name: &str) -> Decompilation {
    let bytes = compile(source, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    s.decompile(s.resolve(Some(name)).unwrap()).unwrap()
}

#[test]
fn independent_callers_support_but_do_not_prove_parameters() {
    let d = signature_case(SIGNATURES, "_first");
    assert_eq!(d.rendering, Rendering::PartialSsa);
    let c = &d.call_inputs[0];
    assert_eq!(c.corroborated, ["x1"]);
    let first = &c.arguments.as_ref().unwrap()[0];
    assert_eq!((first.read_width, first.caller_width), (Some(64), Some(64)));
    assert!(c.partial && c.prototype.is_none());
    assert_eq!(
        c.result_view,
        Some(Type::Pointer {
            access_bits: Some(32)
        })
    );
    assert_eq!(c.arguments.as_ref().unwrap().len(), 1);
    assert!(
        d.pseudocode.contains("_partial(4, x1? = 17, ...)"),
        "{}",
        d.pseudocode
    );
    assert_eq!(d.pseudocode.matches("_partial(").count(), 1);
    assert!(d.pseudocode.contains("load32(result)"));
}

#[test]
fn conflicting_or_single_caller_and_overwrites_do_not_certify_a_prototype() {
    for src in [
        SIGNATURES
            .replace("mov x1, #23", "mov x2, #23")
            .replace("ldr w0, [x0, #4]", "mov w0, #1"),
        SIGNATURES.replace(
            "    mov x0, #7\n    mov x1, #23\n    bl _partial",
            "    mov x0, #7",
        ),
    ] {
        let d = signature_case(&src, "_first");
        let c = &d.call_inputs[0];
        assert!(c.partial && c.result_view.is_none() && c.corroborated.is_empty());
        assert!(
            d.pseudocode.contains("possible inputs: x1 = 17"),
            "{}",
            d.pseudocode
        );
    }
    let src = SIGNATURES.replace("mov x1, #17", "mov x1, #17\n    mov x1, #28");
    let d = signature_case(&src, "_first");
    assert!(d.pseudocode.contains("x1? = 28") && !d.pseudocode.contains("= 17"));
}

#[test]
fn unresolved_callback_keeps_the_store_branch_and_result() {
    let d = signature_case(SIGNATURES, "_conditional");
    let p = &d.pseudocode;
    assert_eq!(d.rendering, Rendering::PartialSsa, "{p}");
    assert_eq!(d.call_inputs[0].partial_reason, Some("indirect target"));
    assert!(d.call_inputs[0].target.is_none());
    assert!(p.lines().next().unwrap().contains("unknown (*arg4)(...)"));
    assert_eq!(p.matches("(*arg4)(...);").count(), 1, "{p}");
    assert_eq!(p.matches("store64(").count(), 1);
    assert!(p.find("store64(").unwrap() < p.find("(*arg4)(...);").unwrap());
    assert!(p.contains("if (") && p.contains("31;") && p.contains("9;"));
    // The callback kills x1, even though it is an input on the other arm.
    let after = signature_case(
        &SIGNATURES.replace("mov w0, #31", "mov x0, x1"),
        "_conditional",
    );
    assert_eq!(after.rendering, Rendering::PartialSsa);
    assert!(
        after.pseudocode.contains("unknown_after_call(x1, "),
        "{}",
        after.pseudocode
    );
    assert!(
        after
            .graph
            .warnings
            .iter()
            .any(|w| w.contains("unknown_after_call"))
    );
    assert!(
        after
            .ssa
            .unwrap()
            .values
            .iter()
            .any(|v| v.location == "x1" && matches!(v.op, uda_analysis::ssa::Op::Unknown))
    );
}

#[test]
fn fixed_stack_inputs_match_the_stores_and_execute_in_slot_order() {
    let bytes = compile(SIGNATURES, "arm64");
    let img = Image::parse(&bytes).unwrap();
    let s = Session::new(&img).unwrap();
    let root = s.resolve(Some("_with_stack")).unwrap();
    let leaf = s.resolve(Some("_ten")).unwrap();
    let a = s.decompile(root).unwrap();
    let b = s.decompile(leaf).unwrap();
    let c = &a.call_inputs[0];
    assert_eq!(c.fixed_stack_slots, 2);
    assert_eq!(c.stack_arguments.len(), 2);
    assert!(!c.partial);
    assert!(
        a.pseudocode.contains("arg8, bits64(42), bits64(73))"),
        "{}",
        a.pseudocode
    );
    assert_eq!(b.inputs.len(), 10);
    assert!(
        b.pseudocode.contains("arg9, bits64 arg10)"),
        "{}",
        b.pseudocode
    );
    let programs = [(root, a.ssa.unwrap()), (leaf, b.ssa.unwrap())].into();
    for x in (0..256).chain([u64::MAX, u64::MAX - 114]) {
        let args = [x, 1, 2, 3, 4, 5, 6, 7];
        let got = interpreter::run(&programs, root, &args, &mut Default::default(), 0);
        assert_eq!(got, x.wrapping_sub(3));
    }
}

#[test]
fn incomplete_fixed_stack_setup_preserves_memory() {
    let d = signature_case(
        &SIGNATURES.replace("stp x8,x9,[sp]", "str x8,[sp]"),
        "_with_stack",
    );
    assert!(d.call_inputs[0].stack_arguments.is_empty());
    assert_eq!(
        d.call_inputs[0].partial_reason,
        Some("unresolved stack arguments")
    );
    assert!(
        d.pseudocode.contains("store64(") && d.pseudocode.contains("..."),
        "{}",
        d.pseudocode
    );
    let gap = signature_case(
        &SIGNATURES.replace("ldp x8,x9,[sp]", "ldp x8,x9,[sp,#8]"),
        "_ten",
    );
    assert!(!gap.pseudocode.contains("arg9"));
}

#[test]
fn atomic_return_is_used_with_release_semantics() {
    let d = signature_case(SIGNATURES, "_atomic_caller");
    assert_eq!(d.inputs, ["x0", "x2", "x3"]);
    assert!(!d.call_inputs[0].partial);
    let callee = signature_case(SIGNATURES, "_atomic");
    assert!(
        callee
            .pseudocode
            .contains("atomic_fetch_add64_release(arg3, arg1)")
            && callee.pseudocode.contains("dmb(9)"),
        "{}",
        callee.pseudocode
    );
    assert_eq!(callee.rendering, Rendering::Ssa);
}

#[test]
fn known_variadic_prefix_keeps_outgoing_stack_value() {
    let d = signature_case(SIGNATURES, "_display");
    let c = &d.call_inputs[0];
    assert!(c.prototype.as_ref().unwrap().variadic && c.partial);
    assert_eq!(c.stack_arguments.len(), 1, "{}", d.pseudocode);
    assert!(
        d.pseudocode
            .contains(r#"printf("items: %lld", i64(arg1), ...)"#),
        "{}",
        d.pseudocode
    );
    assert!(!d.pseudocode.contains("store64("));
}

fn signed_table() -> String {
    SOURCE
        .replace("ldrb w11, [x9, x8]", "ldrsw x11, [x9, w8, uxtw #2]")
        .replace("add x10, x10, x11, lsl #2", "add x10, x10, x11")
        .replace("adr x10, Lbase", "adr x10, Lbase+8")
        .replace(".byte 0, 2, 0, 4", ".long -8, 0, -8, 8")
}

#[path = "flow/coverage.rs"]
mod coverage;

#[path = "flow/results.rs"]
mod results;
#[path = "flow/signatures.rs"]
mod signatures;

#[path = "flow/dispatch.rs"]
mod dispatch;
#[path = "flow/objects.rs"]
mod objects;

#[path = "flow/memory.rs"]
mod memory;

#[path = "flow/recovery.rs"]
mod recovery;

#[path = "flow/locals.rs"]
mod locals;

#[path = "flow/expressions.rs"]
mod expressions;

#[test]
fn adjacent_cold_calls_keep_independent_entries() {
    let src = r#"
.text
.globl _root
_root:
    cbz x0,Lother
    bl _fail
    mov x0,#42
    ret
Lother:
    mov x0,#7
    ret
.globl _fail
_fail:
    b _abort
"#;
    let d = signature_case(src, "_root");
    assert!(
        d.pseudocode.contains("7") && !d.pseudocode.contains("42;"),
        "{}",
        d.pseudocode
    );
    assert!(
        d.graph
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .any(|i| i.inferred_no_return)
    );
    for dest in [
        "cbz x1,Lexit\n    b _abort\nLexit:\n    ret",
        "brk #1",
        "b _fail",
    ] {
        let d = signature_case(&src.replace("b _abort", dest), "_root");
        assert!(d.pseudocode.contains("42"), "{}", d.pseudocode);
    }
}

#[test]
fn outlined_inputs_need_independent_sites_with_live_storage() {
    let src = r#"
.text
.globl _owner
_owner:
    sub sp,sp,#64
    stp x20,x19,[sp,#32]
    stp x29,x30,[sp,#48]
    add x29,sp,#48
    mov x19,x0
    bl _shared
    bl _shared
    ldp x29,x30,[sp,#48]
    ldp x20,x19,[sp,#32]
    add sp,sp,#64
    ret
.globl _shared
_shared:
    ldr x0,[sp,#24]
    mov x1,x19
    b _sink
.globl _sink
_sink:
    add x0,x0,x1
    ret
"#;
    let d = signature_case(src, "_shared");
    assert_eq!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
    assert!(d.pseudocode.contains("caller_sp") && d.pseudocode.contains("caller_x19"));
    assert!(!d.inputs.contains(&"x19".to_string()));
    for source in [
        src.replace("mov x19,x0", "nop"),
        src.replace("mov x19,x0", "cbz x0,Ljoin\n    mov x19,x0\nLjoin:"),
        src.replace("ldr x0,[sp,#24]", "ldr x0,[sp,#32]"),
        src.replacen("    bl _shared", "    nop", 1),
        src.replace(
            "    bl _shared\n    bl _shared",
            "    bl _shared\n    add sp,sp,#16\n    bl _shared",
        ),
        format!("{src}\n.globl _another\n_another:\n    b _shared\n"),
    ] {
        let d = signature_case(&source, "_shared");
        assert_ne!(d.rendering, Rendering::Ssa, "{}", d.pseudocode);
        assert!(!d.pseudocode.contains("caller_sp"));
    }
}
#[path = "flow/contracts.rs"]
mod contracts;
